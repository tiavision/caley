package app.caley.core

import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertIs
import kotlin.test.assertNull
import kotlin.test.assertTrue

class OfflineTest {
    private val web = MockWebServer()
    private var clock = 1_000_000L
    private val seen = CopyOnWriteArrayList<String>()
    /** what the server answers to a write */
    private var write = 200
    private var answer = ""
    private var read = false
    private val store = MemoryStore()
    private val view = MailView("a", "INBOX")

    init {
        web.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                seen += "${request.method} ${request.url.encodedPath}"
                if (request.method != "GET") {
                    if (write == 200) read = true
                    return MockResponse.Builder().code(write).body(answer).build()
                }
                if (request.headers["If-None-Match"] == "\"$read\"") return MockResponse(code = 304)
                return MockResponse.Builder().addHeader("ETag", "\"$read\"")
                    .body("""{"messages":[{"uid":1,"account_id":"a","mailbox":"INBOX","is_read":$read,"flags":[]}],"total":1}""").build()
            }
        }
        web.start()
    }

    private val client = Client(MemoryVault(Tokens(web.url("/").toString().trimEnd('/'), demo = true), "id=x"))
    private val offline = Offline(client, store) { clock }
    private val repo = Repository(client, offline, now = { clock })
    private val mail = Mail(1, "a", "INBOX")

    @AfterTest fun stop() = web.close()

    @Test fun `a change shows at once and survives being offline`() = runBlocking {
        assertEquals(Fetched.Fresh, offline.refresh(repo.mails(view)))
        val address = web.url("/")
        web.close()
        assertEquals(Fetched.Offline, offline.refresh(repo.mails(view)))
        repo.setFlag(mail, view, Repository.SEEN, true)
        assertTrue(offline.watch(repo.mails(view)).first()!!.messages.single().isRead)
        assertEquals(1, offline.waiting.value.size)
        // another run of the app, with a connection again
        val back = MockWebServer().apply { dispatcher = web.dispatcher; start(address.port) }
        val later = Offline(client, store) { clock }
        assertEquals(1, later.waiting.value.size)
        seen.clear()
        later.refresh(repo.mails(view))
        // the change goes first, so what is read has it
        assertEquals(listOf("PATCH /api/email/message/flags", "GET /api/email/messages"), seen.toList())
        assertTrue(later.kept(repo.mails(view))!!.messages.single().isRead)
        assertEquals(emptyList(), later.waiting.value)
        back.close()
    }

    @Test fun `a mail the server could not delete is shown again, and said so`() = runBlocking {
        answer = """{"failed":[{"account_id":"a","mailbox":"INBOX","uid":2}]}"""
        repo.delete(listOf(mail.ref, MailRef("a", "INBOX", 2)))
        val said = launch(start = kotlinx.coroutines.CoroutineStart.UNDISPATCHED) { offline.refused.first() }
        clock += 10_000
        offline.send()
        assertEquals(setOf("a|INBOX|1"), offline.hidden.first())
        said.join()
    }

    @Test fun `a deletion waits until it can no longer be undone`() = runBlocking {
        val id = repo.delete(listOf(mail.ref))
        assertEquals(setOf("a|INBOX|1"), offline.hidden.first())
        offline.refresh(repo.mails(view))
        assertFalse("POST /api/email/messages/delete" in seen)
        assertTrue(offline.undo(id))
        assertEquals(emptySet(), offline.hidden.first())
        repo.delete(listOf(mail.ref))
        clock += Repository.UNDO_MS + 1
        offline.refresh(repo.mails(view))
        assertTrue("POST /api/email/messages/delete" in seen)
        // sent, and still left out: the list on the phone may name it until it is read again
        assertEquals(setOf("a|INBOX|1"), offline.hidden.first())
    }

    @Test fun `a refused change is dropped, said, and what the server has comes back`() = runBlocking {
        offline.refresh(repo.mails(view))
        write = 403
        var said: Refused? = null
        val listening = launch(kotlinx.coroutines.Dispatchers.Unconfined) { said = offline.refused.first() }
        repo.setFlag(mail, view, Repository.SEEN, true)
        listening.join()
        assertEquals(403, said!!.error.status)
        assertEquals(emptyList(), offline.waiting.value)
        assertTrue(offline.kept(repo.mails(view))!!.messages.single().isRead)
        offline.refresh(repo.mails(view))
        assertFalse(offline.kept(repo.mails(view))!!.messages.single().isRead)
    }

    @Test fun `the server's trouble keeps a change, up to a limit`() = runBlocking {
        write = 503
        repo.setFlag(mail, null, Repository.SEEN, true)
        assertEquals(1, offline.waiting.value.size)
        assertIs<Fetched.Failed>(offline.refresh(repo.mails(view)))
        repeat(Offline.MAX_TRIES) { offline.refresh(repo.mails(view)) }
        assertEquals(emptyList(), offline.waiting.value)
    }

    @Test fun `signing out leaves nothing`() = runBlocking {
        offline.refresh(repo.mails(view))
        offline.clear()
        assertNull(offline.watch(repo.mails(view)).first())
    }
}
