package app.caley.core

import java.time.LocalDate
import java.time.YearMonth
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class WikiAndDatesTest {
    private val tree = Tree(listOf(
        TreeNode("t", null, "Travel", "travel", "travel"), TreeNode("p", "t", "Packing", "packing", "travel/packing"),
        TreeNode("s", "p", "Socks", "socks", "travel/packing/socks"), TreeNode("h", null, "Home", "home", "home"),
        TreeNode("m", null, "Mail templates", "mail-templates", "mail-templates"), TreeNode("m1", "m", "Thanks", "thanks", "mail-templates/thanks"),
    ))

    @Test fun `subpages unfold in place`() {
        assertEquals(listOf("t", "h", "m"), tree.rows(emptySet()).map { it.node.id })
        val rows = tree.rows(setOf("t", "p"))
        assertEquals(listOf("t" to 0, "p" to 1, "s" to 2, "h" to 0, "m" to 0), rows.map { it.node.id to it.depth })
        assertEquals(listOf(true, true, false), rows.take(3).map { it.hasBelow })
        assertEquals(listOf("t", "p"), tree.above("s").map { it.id })
        assertEquals(listOf("m1"), tree.mailTemplates().map { it.id })
        // a page whose parent is not in the answer, or a loop, hangs nothing
        assertEquals(emptyList(), Tree(listOf(TreeNode("a", "b"), TreeNode("b", "a"))).rows(setOf("a", "b")))
    }

    @Test fun `templates are the pages below a top page of that address`() {
        val t = Tree(listOf(TreeNode("v", title = "Vorlagen", slug = "vorlagen"), TreeNode("a", "v", "Protokoll", "protokoll"), TreeNode("b", "a", "Deeper", "deeper"), TreeNode("n", title = "Notes", slug = "notes"), TreeNode("x", "n", "Templates", "templates"), TreeNode("y", "x", "None", "none")))
        assertEquals(listOf("a"), t.templates().map { it.id })
        assertEquals(listOf("v", "a", "b"), t.items.filter { t.isTemplate(it.id) }.map { it.id })
    }

    @Test fun `a file goes into a paragraph of its own`() {
        assertEquals("X\n\n" to 3, withBlock("", 0, "X"))
        assertEquals("one two\n\nX\n\nthree" to 12, withBlock("one two\nthree", 3, "X"))
        assertEquals("one\n\nX\n\n" to 8, withBlock("one\n\n", 5, "X"))
        assertEquals("![a \\[b\\]](/m/1)", WikiFiles.markdown("a [b].png", WikiFile("/m/1", "image/png")))
        assertEquals("[Plan.pdf](/m/2)", WikiFiles.markdown("Plan.pdf", WikiFile("/m/2", "application/pdf")))
    }

    @Test fun `what the wiki takes is told by the bytes`() {
        assertEquals("application/pdf", WikiFiles.typeOf("%PDF-1.7".toByteArray()))
        assertEquals("image/gif", WikiFiles.typeOf("GIF89a..".toByteArray()))
        assertNull(WikiFiles.typeOf("<svg/>".toByteArray()))
        assertNull(WikiFiles.typeOf(ByteArray(0)))
        assertEquals(listOf(true, true, true, true, false), listOf(WikiFiles.takes("a", "image/png; name=a", 5), WikiFiles.takes("A.PDF", "application/octet-stream", 5), WikiFiles.takes("a.zip", "application/zip", 5), WikiFiles.takes("a.pdf", "application/pdf", WikiFiles.MAX + 1), WikiFiles.takes("a.png", "", WikiFiles.MAX + 1)))
        assertEquals(listOf("a b+c.zip", null, null), listOf("/wiki-api/media/01ARZ3NDEKTSV4RRFFQ69G5FAV/a%20b+c.zip", "/wiki-api/media/x/y/z", "/api/user").map(::wikiFileName))
        val at = "/wiki-api/media/01ARZ3NDEKTSV4RRFFQ69G5FAV/a%20b.zip"
        assertEquals(setOf(at), WikiFiles.links("See [a b.zip]($at), ![a boat](${at}x) and [a page](entry:1)."))
        assertEquals(listOf("Beach" to 300, "Beach" to null, "a|b" to 640), listOf("Beach|300", "Beach", "a|b|640x480").map(Markdown::picture))
    }

    @Test fun `code between dollar signs is a formula, as on the web, and nothing else is`() {
        fun line(source: String) = Markdown.children(Markdown.parsePage(source).firstChild).map { if (it is Markdown.InlineFormula) "[${it.text}]" else Markdown.plain(it) }
        assertEquals(listOf("Area ", "[a_1 * b_2 \\ c]", ", and ", "[x]", "."), line("Area \$`a_1 * b_2 \\ c`$, and \$`x`$."))
        assertEquals(listOf("[x]"), line("\$`x`$"))
        assertEquals(listOf("$5 and $10, ", "\$HOME", ", $", "x", " and ", "y", "$"), line("$5 and $10, `\$HOME`, \$`x` and `y`$"))
        assertEquals(
            listOf(FormulaText("x", false), FormulaText("a/b", true), FormulaText("x", true)),
            Markdown.formulas(Markdown.parsePage("- **b \$`x`$** and \$`x`$\n\n```math\na/b\n```\n\n```Math\nx\n```\n\n```js\ny\n```")),
        )
    }

    @Test fun `links lead to the app's own screens`() {
        val home = "https://caley.example"
        fun of(link: String) = Target.of(link, home, "fam")
        assertEquals(Target.WikiPage("fam", "01A", null), of("entry:01A#part"))
        assertEquals(Target.WikiPage("", null, "home/recipes"), of("/en/wiki/?path=home/recipes"))
        assertEquals(Target.WikiPage("x", "7", null), of("https://caley.example/wiki/?space=x&id=7"))
        assertEquals(Target.MailMessage("a+b@c.example"), of(Target.mailLink("<a+b@c.example>")))
        assertEquals(Target.OpenMail(MailRef("a", "INBOX", 3)), of("/mail/?account_id=a&mailbox=INBOX&uid=3"))
        assertEquals(Target.Person("u 1"), of(Target.personLink("u 1")))
        assertEquals(Target.CalendarEvent("e", "2026-12-28"), of("/calendar/?uid=e&on=2026-12-28"))
        assertEquals(Target.OneTask("t"), of("/de/tasks/?uid=t"))
        assertEquals(Target.OneTask("t/1 2"), of(Target.taskLink("t/1 2")))
        // (in a note, with the server's address before it)
        assertEquals(Target.WikiPage("a b", "7", null), of("https://caley.example" + Target.pageLink("a b", "7")))
        assertEquals("/wiki/?id=7", Target.pageLink("", "7"))
        assertEquals(Target.Web("https://caley.example/settings/"), of("/settings/"))
        assertEquals(Target.Web("https://caley.example.evil.example/mail/?mid=x"), of("https://caley.example.evil.example/mail/?mid=x"))
        assertEquals(Target.Web("mailto:a@b.example"), of("mailto:a@b.example"))
        assertNull(of("javascript:alert(1)"))
        assertNull(of("intent://x#Intent;end"))
    }

    @Test fun `a month is whole weeks from Monday`() {
        for ((month, weeks) in mapOf("2027-02" to 4, "2026-12" to 5, "2026-08" to 6)) {
            val grid = MonthGrid(YearMonth.parse(month))
            assertEquals(weeks, grid.weeks.size, month)
            assertEquals(setOf(7), grid.weeks.map { it.size }.toSet())
        }
        assertEquals(LocalDate.parse("2026-11-30"), MonthGrid(YearMonth.parse("2026-12")).first)
    }

    @Test fun `tasks by day`() {
        val today = LocalDate.parse("2026-12-28")
        fun t(id: String, day: String?, status: String = "needs-action") = Task(id, id, "a", "l", id, status = status, due = day?.let { TaskTime(it) })
        val g = grouped(listOf(t("n", null), t("x", "2026-12-30"), t("o", "2026-12-20"), t("d", "2026-12-28", "completed"), t("t", "2026-12-28")), today)
        assertEquals(listOf("o", "t", "x", "n", "d"), g.values.flatten().map { it.key })
        assertEquals(FolderKind.JUNK, folderKind("INBOX/Junk E-mail"))
        assertEquals(FolderKind.FOLDER, folderKind("Spam Rules"))
    }
}
