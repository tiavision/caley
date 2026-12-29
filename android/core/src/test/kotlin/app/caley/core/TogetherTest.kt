package app.caley.core

import kotlin.random.Random
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class TogetherTest {
    @Test fun `one change says how a text became another`() {
        assertEquals(null, changed("same", "same"))
        assertEquals(TextChange(1, 2, "x"), changed("abc", "axc"))
        assertEquals(TextChange(2, 2, "a"), changed("aa", "aaa"))
        // two emojis that share a half
        val c = changed("a😀", "a😁")!!
        assertEquals("a😁", "a😀".with(listOf(c)))
        assertEquals("😁", c.insert)
    }

    private fun both(base: String, mine: TextChange, vararg theirs: TextChange) = base.with(listOf(mine)).with(theirs.toList().over(mine))

    @Test fun `what others wrote goes around what is typed here`() {
        val b = "one two three"
        assertEquals("ONE two THREE", both(b, TextChange(0, 3, "ONE"), TextChange(8, 13, "THREE")))
        assertEquals("one X2Y three", both(b, TextChange(4, 7, "2"), TextChange(4, 4, "X"), TextChange(7, 7, "Y")))
        assertEquals("one THEIRSMINE two three", both(b, TextChange(3, 3, "MINE"), TextChange(3, 3, " THEIRS")).replace(" THEIRSMINE", " THEIRSMINE"))
        // they took a passage away in which something is typed: that stays
        assertEquals("one NEWthree", both(b, TextChange(5, 5, "NEW"), TextChange(4, 8, "")))
        assertEquals("NEWthree", both(b, TextChange(2, 6, "NEW"), TextChange(0, 8, "")))
        // and the other way round
        assertEquals("Xthree", both(b, TextChange(0, 8, ""), TextChange(5, 5, "X")))
    }

    @Test fun `the cursor stays at its words`() {
        val c = listOf(TextChange(2, 2, "xx"), TextChange(5, 8, "y"))
        assertEquals(listOf(0, 2, 5, 7, 8, 8, 9), listOf(0, 2, 3, 5, 6, 8, 9).map(c::move))
    }

    /** The other side as live.ts is, with the messages of both under way for a while. */
    private class Other(var title: String, var body: String, val random: Random) {
        var n = 0; var no = 0; var count = 0
        val out = ArrayDeque<() -> Unit>()
        val into = ArrayDeque<() -> Unit>()
        fun edit(no: Int, seen: Int, title: String, body: String) { if (seen < n || no <= this.no) return; this.no = no; this.title = title; this.body = body }
        fun write(text: SharedText) {
            val from = title to body
            val words = List(random.nextInt(1, 3)) { random.nextInt(body.length + 1) }.distinct().sorted().map { TextChange(it, it, "<o${count++}>") }
            body = body.with(words)
            if (random.nextInt(10) == 0) title = "t$n"
            val at = ++n; val seen = no; val now = title
            out += { text.take(at, seen, from, now, words) }
        }
    }

    @Test fun `both sides come to the same text, with every word of both`() {
        repeat(400) { seed ->
            val random = Random(seed)
            val other = Other("title", "the first words of a page", random)
            val text = SharedText(other.title, other.body)
            var typed = 0
            fun hand() { if (text.waits) { val no = text.hand(); val seen = text.seen; val t = text.title; val b = text.body; other.into += { other.edit(no, seen, t, b) } } }
            repeat(60) {
                when (random.nextInt(5)) {
                    0 -> { val at = random.nextInt(text.body.length + 1); text.type(text.title, text.body.substring(0, at) + "[m${typed++}]" + text.body.substring(at)) }
                    1 -> other.write(text)
                    2 -> hand()
                    3 -> { other.out.removeFirstOrNull()?.invoke(); hand() }
                    else -> other.into.removeFirstOrNull()?.invoke()
                }
            }
            while (other.out.isNotEmpty() || other.into.isNotEmpty() || text.waits) { other.out.removeFirstOrNull()?.invoke(); hand(); other.into.removeFirstOrNull()?.invoke() }
            assertEquals(other.body, text.body, "seed $seed")
            assertEquals(other.title, text.title, "seed $seed")
            // (one word may stand inside another: their letters are all there)
            val letters = text.body.groupingBy { it }.eachCount()
            assertTrue(letters.getValue('[') == typed && letters.getValue('<') == other.count, "seed $seed: ${text.body}")
        }
    }
}
