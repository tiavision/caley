package app.caley.core

import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody
import okio.BufferedSink

/**
 * Large files of an encrypted wiki, encrypted and decrypted piece by piece while they are sent and read, as the web's
 * `src/lib/sealed-pieces.ts` (change both; the format is described there). The head, which only the wiki's key opens, is
 * made and read by the web's code; it has the key of the file's pieces, new for each upload.
 */
object SealedPieces {
    const val PIECE = 4 * 1024 * 1024
    private const val TAG = 16
    private val MAGIC = "caleywf2".toByteArray()
    private const val START = 12
    /** a head is within the first bytes of this many */
    const val LOOK = 64 * 1024

    private fun count(size: Long) = (size + PIECE - 1) / PIECE

    private fun cipher(mode: Int, key: SecretKeySpec, n: Long) =
        Cipher.getInstance("AES/GCM/NoPadding").apply { init(mode, key, GCMParameterSpec(TAG * 8, ByteBuffer.allocate(12).putInt(8, n.toInt()).array())) }

    /** Fills `into` up to `n`; how much there was. */
    private fun InputStream.fill(into: ByteArray, n: Int): Int { var have = 0; while (have < n) { val got = read(into, have, n - have); if (got < 0) break; have += got }; return have }

    /** What is uploaded: `before` (the head), then the `size` bytes of `open` as pieces. It is sent once only: the same key must not meet another content. */
    class Body(private val before: ByteArray, private val key: ByteArray, private val size: Long, private val sent: (Long) -> Unit, private val open: () -> InputStream) : RequestBody() {
        override fun contentType() = "application/octet-stream".toMediaType()
        override fun contentLength() = before.size + size + count(size) * TAG
        override fun isOneShot() = true
        override fun writeTo(sink: BufferedSink) = open().use { from ->
            val secret = SecretKeySpec(key, "AES"); val plain = ByteArray(PIECE)
            sink.write(before)
            for (n in 0 until count(size)) {
                val length = minOf(PIECE.toLong(), size - n * PIECE).toInt()
                if (from.fill(plain, length) != length) throw IOException("the file changed")
                val piece = cipher(Cipher.ENCRYPT_MODE, secret, n).doFinal(plain, 0, length)
                // (in small parts, so that what has gone is known)
                for (at in piece.indices step SOME) { sink.write(piece, at, minOf(SOME, piece.size - at)); sink.flush(); sent(minOf(size, n * PIECE + at + SOME)) }
            }
            if (from.read() >= 0) throw IOException("the file changed")
        }
    }
    private const val SOME = 256 * 1024

    /** The head in a file's first bytes, still encrypted, and where the pieces begin; null for a file encrypted whole. */
    fun head(first: ByteArray): Pair<ByteArray, Int>? {
        if (first.size < START || !MAGIC.indices.all { first[it] == MAGIC[it] }) return null
        val end = START + ByteBuffer.wrap(first).getInt(MAGIC.size).toLong()
        if (end < START || end > first.size) throw IOException("not the head of a file")
        return first.copyOfRange(START, end.toInt()) to end.toInt()
    }

    /** Decrypts the pieces that come from `from`; throws when they are not all of them, in their order, unchanged. `done` hears how much is, and ends it by throwing. */
    fun open(from: InputStream, key: ByteArray, size: Long, to: OutputStream, done: (Long) -> Unit) {
        val secret = SecretKeySpec(key, "AES"); val piece = ByteArray(PIECE + TAG)
        for (n in 0 until count(size)) {
            val length = minOf(PIECE.toLong(), size - n * PIECE).toInt() + TAG
            if (from.fill(piece, length) != length) throw IOException("a part of the file is missing")
            to.write(try { cipher(Cipher.DECRYPT_MODE, secret, n).doFinal(piece, 0, length) } catch (e: java.security.GeneralSecurityException) { throw IOException(e) })
            done(minOf(size, (n + 1) * PIECE))
        }
        if (from.read() >= 0) throw IOException("more than the file")
    }
}
