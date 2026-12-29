package app.caley.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class LinkTextTest {
    private val link = "[the plan](https://x.example/p)"

    /** `|` the cursor, or both ends of what is selected; `typed` in its place, or a key: `<` backspace, `>` delete */
    private fun edit(text: String, typed: String): String {
        val from = text.indexOf('|')
        val to = text.lastIndexOf('|').let { if (it == from) from else it - 1 }
        val old = text.replace("|", "")
        val (a, b) = if (from < to || typed.length != 1 || typed !in "<>") from to to else if (typed == "<") from - 1 to from else from to from + 1
        val put = if (typed in "<>") "" else typed
        val new = old.replaceRange(a, b, put)
        val e = LinkText.edited(old, from, to, new, a + put.length) ?: LinkText.Edit(new, a + put.length)
        return e.text.substring(0, e.cursor) + "|" + e.text.substring(e.cursor)
    }

    @Test fun `a link is shown as its words`() {
        val text = "See $link, ok"
        val s = LinkText.shown(text)
        assertEquals("See the plan, ok", s.text)
        assertEquals(listOf("the plan"), s.links.map { s.text.substring(it) })
        // at its edges one is outside of it, in it within the words
        assertEquals(4, s.toSource(4))
        assertEquals(text.indexOf(","), s.toSource(12))
        assertEquals(text.indexOf("plan"), s.toSource(8))
        for (i in 0..s.text.length) assertEquals(i, s.toShown(s.toSource(i)))
        for (i in 0 until text.length) assertTrue(s.toShown(i) <= s.toShown(i + 1))
        assertEquals("Plan_[2].pdf (1 MB)", LinkText.shown(LinkText.markdown("Plan_[2].pdf", "https://x.example/f") + " (1 MB)").text)
        assertEquals("ab", LinkText.shown("[a](https://x.example)[b](https://y.example)").text)
        // no links: an image, an unfinished one, one that leads nowhere in a mail
        for (none in listOf("![a](https://x.example/a.png)", "[a](https://x.exam", "[a](entry:1)", "[ ] a", "\\[a](https://x.example)")) assertEquals(none, LinkText.shown(none).text)
        // a bare address is marked, without the full stop behind it
        LinkText.shown("At https://x.example/a.").let { b -> assertEquals(listOf("https://x.example/a"), b.links.map { b.text.substring(it) }) }
    }

    @Test fun `no edit leaves half a link`() {
        assertEquals("[the pla](https://x.example/p)|", edit("$link|", "<"))
        assertEquals("|[he plan](https://x.example/p)", edit("|$link", ">"))
        assertEquals("a |", edit("a [b](https://x.example/p)|", "<"))
        assertEquals("[a](https://x.example)|", edit("[a\\_](https://x.example)|", "<"))
        assertEquals("[the](https://x.example/p)|", edit("[the| plan|](https://x.example/p)", "<"))
        assertEquals("[the](https://x.example/p)| more", edit("[the| plan](https://x.example/p) and| more", "<"))
        assertEquals("So |[plan](https://x.example/p)", edit("So |and [the |plan](https://x.example/p)", "<"))
        assertEquals("So X|[plan](https://x.example/p)", edit("So |and [the |plan](https://x.example/p)", "X"))
        assertEquals("[a](https://x.example)|[d](https://y.example)", edit("[a|b](https://x.example) - [c|d](https://y.example)", "<"))
        assertEquals("a | b", edit("a |$link| b", "<"))
        // what is written behind it is no part of it
        assertEquals("$link!|", edit("$link|", "!"))
        // brackets that belong to no link
        assertEquals("(a|", edit("(a)|", "<"))
        assertEquals("$link|", edit("$link)|", "<"))
    }

    @Test fun `the cursor does not stop among what is hidden`() {
        val end = link.length
        assertEquals(link.indexOf("n]"), LinkText.place(link, end - 1, end))
        assertEquals(end, LinkText.place(link, end - 3, 2))
        assertEquals(3, LinkText.place(link, 3, 0))
    }

    @Test fun `a pasted address`() {
        val url = "https://x.example/p"
        assertEquals("See [the plan]($url)|.", edit("See |the plan|.", url))
        assertEquals("See $url|", edit("See |", url))
        assertEquals("$url|", edit("|https://y.example|", url))
        assertEquals("a $url and b|", edit("a |", "$url and b"))
        // signs Markdown would read
        val odd = edit("See |", "https://x.example/_a_/b*c*").replace("|", "")
        assertEquals("See https://x.example/_a_/b*c*", LinkText.shown(odd).text)
        Markdown.mail(odd).let { assertEquals("See https://x.example/_a_/b*c*" to true, it.text to it.plain) }
    }

    @Test fun `an address as one types it`() {
        assertEquals("https://example.com", LinkText.address(" example.com "))
        assertEquals("https://example.com:8080/a?b", LinkText.address("example.com:8080/a?b"))
        assertEquals("http://nas/x", LinkText.address("http://nas/x"))
        assertEquals("mailto:a@b.example", LinkText.address("a@b.example"))
        for (none in listOf("", "https://", "word", "two words.de", "javascript:alert(1)", "ftp://x.example")) assertNull(LinkText.address(none), none)
        assertEquals("[a](https://x.example/b_(c))", LinkText.markdown("a", "https://x.example/b_(c)"))
        assertEquals("[a](https://x.example/%29b)", LinkText.markdown("a", "https://x.example/)b"))
        assertEquals("[a@b.example](mailto:a@b.example)", LinkText.markdown(" ", "mailto:a@b.example"))
        assertEquals("a_b", LinkText.find(LinkText.markdown("a_b", "https://x.example")).single().words)
    }

    @Test fun `a mail with a link keeps its lines`() {
        val body = "Hi Bob,\nsee $link\n\nBest\nTia"
        val mail = Markdown.mail(body)
        assertEquals("Hi Bob,<br>\nsee <a href=\"https://x.example/p\">the plan</a>", Regex("<p[^>]*>(.*?)</p>", RegexOption.DOT_MATCHES_ALL).find(mail.html)!!.groupValues[1])
        assertEquals("Hi Bob,\nsee the plan (https://x.example/p)\n\nBest\nTia", mail.text)
        // the web has other line ends; the app's text shows none of their signs
        assertEquals("Hi Bob,\\\nsee $link\n\nBest\\\nTia", Markdown.hardLines(body))
        assertEquals(body, Markdown.bareLines(Markdown.hardLines(body)))
        assertEquals(Markdown.hardLines(body), Markdown.hardLines(Markdown.hardLines(body)))
        val other = "- a\n- b\n\n> c\n> d\n\n```\ne\nf\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |"
        assertEquals(other.replace("> c", "> c\\"), Markdown.hardLines(other))
        assertEquals(other, Markdown.bareLines(Markdown.hardLines(other)))
    }

    @Test fun `no link is sent that cannot be seen or leads nowhere`() {
        assertEquals("https://x.example/p", Markdown.mail("[](https://x.example/p)").text)
        assertTrue(">https://x.example/p</a>" in Markdown.mail("[](https://x.example/p)").html)
        assertEquals("word" to false, Markdown.mail("[word](https://)").let { it.text to ("<a" in it.html) })
        // `x.example` alone is no link in every mail program
        assertTrue("<a" in Markdown.mail("[x.example](https://x.example)").html && !Markdown.mail("[x.example](https://x.example)").plain)
        assertTrue(Markdown.mail("[https://x.example](https://x.example)").plain)
    }
}
