package app.caley.core

import java.io.IOException
import java.io.InputStream
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody
import okio.BufferedSink
import okio.source

/** `size` bytes of a stream that can be opened again; `sent` hears how much has gone. */
class SizedBody(private val size: Long, private val sent: (Long) -> Unit = {}, private val open: () -> InputStream) : RequestBody() {
    override fun contentType() = "application/octet-stream".toMediaType()
    override fun contentLength() = size
    override fun writeTo(sink: BufferedSink) = open().source().use { from ->
        var n = 0L
        while (true) { val read = from.read(sink.buffer, 64L * 1024); if (read < 0) break; sink.emitCompleteSegments(); n += read; sent(n) }
        if (n != size) throw IOException("the file changed")
    }
}
