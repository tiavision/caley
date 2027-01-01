package app.caley.core

import java.io.IOException
import java.io.InputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.channels.produce
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody
import okio.BufferedSink

/**
 * Large files sent in parts, one request each, as the web's `src/lib/upload-parts.ts` (change both): a part goes out as soon
 * as it is made while the next one is being made, and a connection that breaks costs the part under way.
 */
class UploadParts(private val client: Client, private val waits: List<Long> = listOf(1, 2, 4, 8, 15, 30, 60).map { it * 1000L }) {
    /** What is sent: `size` bytes in `parts` of at most 8 MB, made of what `open` reads, called `name` there; `space` and `headers` go with every request. */
    class File(val name: String, val size: Long, val space: String, val headers: Map<String, String>, val open: () -> InputStream, val parts: (InputStream) -> Sequence<ByteArray>)

    @Serializable private class At(val id: String, val offset: Long)
    @Serializable private class Refusal(val code: String = "", val offset: Long = -1)

    /** `make` is asked again when the file has to be sent from its beginning; `sent` hears how many bytes have gone. */
    suspend fun send(sent: (Long) -> Unit, make: suspend () -> File): WikiFile {
        for (start in 1..STARTS) {
            val file = make()
            val id = patiently { json.decodeFromString<At>(client.send("POST", at(file), buildJsonObject { put("filename", file.name); put("size", file.size) }, file.headers)) }.id
            try {
                return once(file, id, sent)
            } catch (e: HttpError) {
                // (the server was restarted and knows nothing of it)
                if (e.status != 404 || start == STARTS) throw e
            }
        }
        error("never")
    }

    private fun at(file: File, rest: String = "") = client.url("${Repository.WIKI}/media/uploads$rest", "space" to file.space)

    private suspend fun once(file: File, id: String, sent: (Long) -> Unit): WikiFile = try {
        coroutineScope {
            val parts = produce(Dispatchers.IO) { file.open().use { from -> for (part in file.parts(from)) send(part) } }
            var from = 0L
            for (part in parts) {
                val begin = from; val end = from + part.size; var tried = false
                patiently {
                    // (did it arrive after all?)
                    if (tried && json.decodeFromString<At>(client.send("GET", at(file, "/$id"), null as JsonObject?, file.headers)).offset == end) return@patiently
                    tried = true
                    try {
                        client.upload(at(file, "/$id"), Part(part) { sent(begin + it) }, file.headers + ("Upload-Offset" to "$begin"), "PATCH")
                    } catch (e: HttpError) {
                        if (e.status != 409 || runCatching { json.decodeFromString<Refusal>(e.detail) }.getOrNull()?.let { it.code == "upload_offset" && it.offset == end } != true) throw e
                    }
                }
                from = end
                sent(end)
            }
            patiently { json.decodeFromString<WikiFile>(client.send("POST", at(file, "/$id/finish"), null as JsonObject?, file.headers)) }
        }
    } catch (e: Throwable) {
        // (the server forgets it by itself, an hour later)
        withContext(NonCancellable) { withTimeoutOrNull(5000) { runCatching { client.send("DELETE", at(file, "/$id"), null as JsonObject?, file.headers) } } }
        throw e
    }

    /** `work`, tried again while it fails for a reason that passes. */
    private suspend fun <T> patiently(work: suspend () -> T): T {
        for (wait in waits) try { return work() } catch (e: IOException) { delay(wait) } catch (e: HttpError) { if (e.status !in 502..504) throw e; delay(wait) }
        return work()
    }

    /** A part's bytes, handed on in small pieces, so that what has gone is known. */
    private class Part(private val bytes: ByteArray, private val sent: (Long) -> Unit) : RequestBody() {
        override fun contentType() = "application/octet-stream".toMediaType()
        override fun contentLength() = bytes.size.toLong()
        override fun writeTo(sink: BufferedSink) { for (at in bytes.indices step SOME) { val n = minOf(SOME, bytes.size - at); sink.write(bytes, at, n); sink.flush(); sent((at + n).toLong()) } }
    }

    private companion object { const val STARTS = 3; const val SOME = 256 * 1024 }
}
