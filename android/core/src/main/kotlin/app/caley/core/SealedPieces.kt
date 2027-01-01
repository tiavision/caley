package app.caley.core

import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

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

    /** A file to encrypt: its random `name`, its head and the key of its pieces, which are new for each upload; `generation`: which of the wiki's keys the head takes. */
    class File(val name: String, val before: ByteArray, val key: ByteArray, val generation: Int, val size: Long, val open: () -> InputStream)

    /** How large such a file is. */
    fun size(before: ByteArray, size: Long) = before.size + size + count(size) * TAG

    /** What is uploaded, in parts: `before` (the head) with the first piece, then the other pieces of the `size` bytes that come from `from`. */
    fun parts(from: InputStream, before: ByteArray, key: ByteArray, size: Long): Sequence<ByteArray> {
        val secret = SecretKeySpec(key, "AES")
        return plain(from, size).mapIndexed { n, part -> cipher(Cipher.ENCRYPT_MODE, secret, n.toLong()).doFinal(part).let { if (n == 0) before + it else it } }
    }

    /** The same of a file that is sent as it is. */
    fun plain(from: InputStream, size: Long): Sequence<ByteArray> = sequence {
        for (n in 0 until count(size)) {
            val part = ByteArray(minOf(PIECE.toLong(), size - n * PIECE).toInt())
            if (from.fill(part, part.size) != part.size || n == count(size) - 1 && from.read() >= 0) throw IOException("the file changed")
            yield(part)
        }
    }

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
