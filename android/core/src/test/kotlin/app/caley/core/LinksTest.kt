package app.caley.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

/** The same cases as the web's src/lib/storage.test.ts. */
class LinksTest {
    private val mb = 1024L * 1024
    private val link = SharedFile("a1", "https://caley.example/f/a1", "Plan [v2]_final.pdf", 12 * mb)

    @Test fun `the largest files go as links until the rest is small`() {
        fun of(vararg sizes: Long) = Links.toLink(sizes.map { it * mb }) { it }.map { it / mb }
        assertEquals(listOf(20L), of(3, 20, 1))
        assertEquals(listOf(20L, 4L), of(3, 20, 4))
        assertEquals(emptyList(), of(2, 3))
        assertEquals(18 * mb, Links.most(encrypt = true))
    }

    @Test fun `a link stands in the text, changes and goes with its note`() {
        val text = Links.markdown(link, "12 MB, until May")
        assertEquals("[Plan \\[v2\\]\\_final.pdf](https://caley.example/f/a1) (12 MB, until May)", text)
        assertEquals("Hello\n\nBye", Links.without("Hello\n\n$text\n\nBye", link, "12 MB, until May"))
        assertEquals("See  (mine)", Links.without("See https://caley.example/f/a1 (mine)", link, "12 MB, until May"))
        assertEquals("A [other](https://caley.example/f/b2)", Links.without("A [other](https://caley.example/f/b2)", link, "x"))
        assertEquals("A\n\n" + Links.markdown(link, "12 MB, until June"), Links.changed("A\n\n$text", link, "12 MB, until May", "12 MB, until June"))
    }

    @Test fun `a problem leads to where it can be changed`() {
        fun fix(kind: String, reason: String) = Problem(kind, "1", reason = reason).fix
        assertEquals(listOf("/mail/", "/settings/", "/settings/", null, null), listOf(fix("mail", "sign_in"), fix("contacts", "unreachable"), fix("shared_files", "failed"), fix("mail", "signed_out"), fix("calendars", "failed")))
        assertNull(Problem("mail", "1", reason = "failed").fix)
    }
}
