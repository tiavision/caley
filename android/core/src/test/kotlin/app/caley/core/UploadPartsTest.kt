package app.caley.core

import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertTrue
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import mockwebserver3.SocketEffect
import okio.Buffer

/** Against a stand-in for hazel-cms's uploads in parts; `trouble` may answer in its place. */
class UploadPartsTest {
    private val web = MockWebServer()
    private val asked = CopyOnWriteArrayList<String>()
    private val got = Buffer()
    private var begun = 0
    private var trouble: (String) -> MockResponse? = { null }
    private val bytes = ByteArray(9 * 1024 * 1024 + 7) { (it % 251).toByte() }

    init {
        web.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse = synchronized(got) {
                val what = request.method + if (request.url.encodedPath.endsWith("/finish")) " finish" else ""
                asked += what
                trouble(what)?.let { return it }
                assertEquals("s", request.url.queryParameter("space"))
                when (what) {
                    "POST" -> { begun++; got.clear() }
                    "PATCH" -> {
                        if (request.headers["Upload-Offset"] != "${got.size}") return MockResponse(code = 409, body = """{"code":"upload_offset","message":"","offset":${got.size}}""")
                        got.write(request.body!!)
                    }
                    "POST finish" -> return MockResponse(code = 201, body = """{"id":"x","url":"/m/x","mime_type":"application/octet-stream"}""")
                }
                MockResponse(code = 200, body = """{"id":"u$begun","offset":${got.size}}""")
            }
        }
        web.start()
    }
    @AfterTest fun stop() = web.close()

    private val parts = UploadParts(Client(MemoryVault(Tokens(web.url("/").toString().trimEnd('/'), demo = true), "id=x")), listOf(1, 1, 1))
    private var made = 0
    private suspend fun send(sent: (Long) -> Unit = {}) = parts.send(sent) { made++; UploadParts.File("a.bin", bytes.size.toLong(), "s", emptyMap(), { bytes.inputStream() }) { SealedPieces.plain(it, bytes.size.toLong()) } }

    @Test fun `a file goes in parts, one after another`() = runBlocking {
        val gone = mutableListOf<Long>()
        assertEquals("/m/x", send { gone += it }.url)
        assertEquals(listOf("POST", "PATCH", "PATCH", "PATCH", "POST finish"), asked.toList())
        assertContentEquals(bytes, got.readByteArray())
        assertEquals(gone.sorted(), gone); assertEquals(bytes.size.toLong(), gone.last())
    }

    @Test fun `a part that was lost is sent again, one whose answer was lost is not`() = runBlocking {
        var n = 0
        trouble = { if (it != "PATCH") null else when (++n) { 1 -> MockResponse(code = 502); 3 -> MockResponse.Builder().onResponseStart(SocketEffect.CloseSocket()).build().also { got.write(bytes, SealedPieces.PIECE, SealedPieces.PIECE) }; else -> null } }
        send()
        assertEquals(1, begun)
        assertContentEquals(bytes, got.readByteArray())
    }

    @Test fun `a server that was restarted gets the file from its beginning, made anew`() = runBlocking {
        var n = 0
        trouble = { if (it == "PATCH" && ++n == 2) MockResponse(code = 404) else null }
        send()
        assertEquals(2, begun); assertEquals(2, made)
        assertContentEquals(bytes, got.readByteArray())
    }

    @Test fun `what is refused, or fails for long, ends it`() = runBlocking<Unit> {
        trouble = { if (it == "PATCH") MockResponse(code = 409, body = """{"code":"wiki_key_changed"}""") else null }
        assertEquals(409, assertFailsWith<HttpError> { send() }.status)
        assertEquals(listOf("POST", "PATCH", "DELETE"), asked.toList())
        asked.clear()
        trouble = { if (it == "PATCH" || it == "GET") MockResponse(code = 503) else null }
        assertEquals(503, assertFailsWith<HttpError> { send() }.status)
        assertEquals("DELETE", asked.last())
    }

    @Test fun `one that is stopped is given up at the server`() = runBlocking {
        val first = CompletableDeferred<Unit>()
        val sending = launch(kotlinx.coroutines.Dispatchers.IO) { send { first.complete(Unit) } }
        first.await()
        sending.cancelAndJoin()
        assertEquals("DELETE", asked.last())
        assertTrue("POST finish" !in asked)
    }
}
