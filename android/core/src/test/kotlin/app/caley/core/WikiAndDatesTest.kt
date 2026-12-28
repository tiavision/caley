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

    @Test fun `events that overlap stand side by side`() {
        val day = LocalDate.parse("2026-12-28")
        fun e(id: String, a: String, b: String) = Event("a", id, dtstart = "2026-12-${a}:00", dtend = "2026-12-${b}:00")
        val p = placed(listOf(e("1", "28T09:00", "28T10:00"), e("2", "28T09:30", "28T11:00"), e("3", "28T10:00", "28T10:30"), e("4", "28T12:00", "28T12:05"), e("5", "27T20:00", "28T01:00")), day)
            .associateBy { it.event.uid }
        assertEquals(listOf(0, 1, 0), listOf("1", "2", "3").map { p[it]!!.column })
        assertEquals(listOf(2, 2, 2, 1, 1), listOf("1", "2", "3", "4", "5").map { p[it]!!.columns })
        assertEquals(720 to 750, p["4"]!!.let { it.from to it.to })
        assertEquals(0 to 60, p["5"]!!.let { it.from to it.to })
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
