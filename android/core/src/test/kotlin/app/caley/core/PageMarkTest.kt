package app.caley.core

import kotlin.test.Test
import kotlin.test.assertEquals

/** The cases the web's rule is tested with (frontend/src/lib/page-icons.cases.json): title, what stands beside it, the title shown. */
class PageMarkTest {
    @Test fun `a page has the mark the web gives it`() {
        val cases = json.decodeFromString<List<List<String>>>(javaClass.getResource("/page-icons.cases.json")!!.readText())
        for (c in cases) {
            val m = PageMark.of(c[0])
            assertEquals(c[1], m.emoji ?: m.icon?.name ?: m.letter ?: "book-open", c[0])
            assertEquals(c.getOrElse(2) { c[0] }, m.title, c[0])
        }
    }
}
