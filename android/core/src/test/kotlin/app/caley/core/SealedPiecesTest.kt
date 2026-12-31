package app.caley.core

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.nio.ByteBuffer
import java.security.MessageDigest
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNull
import okio.Buffer

class SealedPiecesTest {
    private val key = ByteArray(32) { it.toByte() }
    private val plain = ByteArray(2 * SealedPieces.PIECE + 10) { (it % 251).toByte() }
    private val before = "caleywf2".toByteArray() + ByteBuffer.allocate(4).putInt(3).array() + byteArrayOf(7, 8, 9)
    private fun sealed(size: Long = plain.size.toLong()): ByteArray { val body = SealedPieces.Body(before, key, size, {}) { plain.inputStream() }; return Buffer().also(body::writeTo).readByteArray().also { assertEquals(body.contentLength(), it.size.toLong()) } }
    private fun open(b: ByteArray) = ByteArrayOutputStream().also { SealedPieces.open(ByteArrayInputStream(b, 15, b.size - 15), key, plain.size.toLong(), it) {} }.toByteArray()

    @Test fun `the pieces are the web's`() {
        val all = sealed()
        // (the same in sealed-files.test.ts)
        assertEquals("b1f639019b42110defab3b36230f4097048ed530636e0864afde06033b4861e0", MessageDigest.getInstance("SHA-256").digest(all.copyOfRange(15, all.size)).joinToString("") { "%02x".format(it) })
        val (head, from) = SealedPieces.head(all.copyOf(100))!!
        assertContentEquals(byteArrayOf(7, 8, 9), head); assertEquals(15, from)
        assertNull(SealedPieces.head(ByteArray(100)))
        assertContentEquals(plain, open(all))
    }

    @Test fun `pieces changed, swapped, missing or added do not open`() {
        val all = sealed(); val one = SealedPieces.PIECE + 16
        val swapped = all.copyOf().also { all.copyInto(it, 15, 15 + one, 15 + 2 * one); all.copyInto(it, 15 + one, 15, 15 + one) }
        for (b in listOf(swapped, all.copyOf(all.size - 1), all.copyOf(15 + 2 * one), all + 0, all.copyOf().also { it[20]++ })) assertFailsWith<IOException> { open(b) }
        assertFailsWith<IOException> { sealed(plain.size + 1L) }
        assertFailsWith<IOException> { sealed(plain.size - 1L) }
    }
}
