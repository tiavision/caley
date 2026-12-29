package app.caley.core

import org.junit.jupiter.api.Test
import kotlin.test.assertEquals

class MonthWeekTest {
    // rows of 15: a line of 12 and 3 around it
    private fun fit(room: Int, vararg items: WeekItem<String>) = fitWeek(items.toList(), room.toFloat(), 12f, 3f) { it.substringAfter(':', "1").toInt() }
    private fun WeekFit<String>.text() = chips.map { "${it.what.substringBefore(':')} ${it.first}-${it.last} at ${it.top.toInt()} x${it.lines}" }

    @Test fun `a full day shows what fits and counts the rest`() {
        val f = fit(45, *Array(5) { WeekItem("e$it:4", 2) })
        assertEquals(listOf("e0 2-2 at 0 x1", "e1 2-2 at 15 x1", "e2 2-2 at 30 x1"), f.text())
        assertEquals(listOf(0, 0, 2, 0, 0, 0, 0), f.more)
    }

    @Test fun `room left goes to the titles that are cut, in turn`() {
        assertEquals(listOf("a 0-0 at 0 x2", "b 0-0 at 27 x1", "c 0-0 at 42 x2"), fit(70, WeekItem("a:3", 0), WeekItem("b", 0), WeekItem("c:9", 0)).text())
        assertEquals(listOf("a 0-0 at 0 x4"), fit(70, WeekItem("a:4", 0)).text())
        assertEquals(listOf("a 0-0 at 0 x5"), fit(70, WeekItem("a:9", 0)).text())
    }

    @Test fun `several days are one bar, the days' own below it`() {
        assertEquals(listOf("trip 1-4 at 0 x1", "a 0-0 at 0 x1", "b 1-1 at 15 x1"), fit(30, WeekItem("a", 0), WeekItem("trip:3", 1, 4), WeekItem("b", 1)).text())
    }

    @Test fun `bars that meet take a row each, and a row free between them is used when it is needed`() {
        val f = fit(30, WeekItem("one", 0, 3), WeekItem("two", 2, 6), WeekItem("x", 5), WeekItem("y", 5))
        assertEquals(listOf("one 0-3 at 0 x1", "two 2-6 at 15 x1", "x 5-5 at 0 x1"), f.text())
        assertEquals(listOf(0, 0, 0, 0, 0, 1, 0), f.more)
    }

    @Test fun `a bar without room counts on each of its days, and no room at all shows nothing`() {
        assertEquals(listOf(0, 1, 1, 0, 0, 0, 0), fit(15, WeekItem("one", 0, 3), WeekItem("two", 1, 2)).more)
        assertEquals(listOf(1, 0, 0, 0, 0, 0, 0), fit(5, WeekItem("a:2", 0)).more)
    }
}
