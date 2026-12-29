package app.caley.core

/** Something in a week of the month: on the days `first`..`last` (0 Monday, 6 Sunday) of that week. */
class WeekItem<T>(val what: T, val first: Int, val last: Int = first)

/** Where it stands: its height is `lines` lines of text, its `top` in the unit of [fitWeek]'s `room`. */
data class WeekChip<T>(val what: T, val first: Int, val last: Int, val top: Float, val lines: Int)

/** `more`: per day, how many had no room. */
class WeekFit<T>(val chips: List<WeekChip<T>>, val more: List<Int>)

/**
 * Lays a week of the month out so that it shows as much as its height has room for. What goes over several days is one bar
 * across them, at the top. What is on one day stands below, a line each; a day with room left gives it to the titles that
 * are cut, line by line in turn, so a quiet day shows its long titles whole.
 * @param items in the order they are to stand in
 * @param room the height of a day, under its number
 * @param line the height of a line of text, @param pad what a chip adds to its lines, the gap below it included
 * @param needs the lines a title takes when it is not cut
 */
fun <T> fitWeek(items: List<WeekItem<T>>, room: Float, line: Float, pad: Float, needs: (T) -> Int): WeekFit<T> {
    val row = line + pad
    // (a hair more: heights that are to fit exactly come out of divisions)
    val rows = ((room + .01f) / row).toInt().coerceAtLeast(0)
    val more = IntArray(7)
    val chips = mutableListOf<WeekChip<T>>()

    // bars: each in the first row that is free on all of its days
    val taken = List(rows) { BooleanArray(7) }
    for (bar in items.filter { it.last > it.first }.sortedWith(compareBy({ it.first }, { -it.last }))) {
        val days = bar.first..bar.last
        val at = taken.indexOfFirst { r -> days.none { r[it] } }
        if (at < 0) { for (d in days) more[d]++; continue }
        for (d in days) taken[at][d] = true
        chips += WeekChip(bar.what, bar.first, bar.last, at * row, 1)
    }

    for (day in 0..6) {
        val own = items.filter { it.first == day && it.last == day }.map { it.what }
        val used = taken.indexOfLast { it[day] } + 1
        // a row left free between bars is used only when there is no room below them
        val between = (0 until used).filter { !taken[it][day] }.take((own.size - (rows - used)).coerceAtLeast(0))
        for ((i, r) in between.withIndex()) own.getOrNull(i)?.let { chips += WeekChip(it, day, day, r * row, 1) }
        val below = own.drop(between.size)
        val shown = below.take(rows - used)
        more[day] += below.size - shown.size
        if (shown.isEmpty()) continue

        val lines = IntArray(shown.size) { 1 }
        var spare = ((room + .01f - (used + shown.size) * row) / line).toInt()
        if (spare > 0) {
            val need = shown.map(needs)
            while (spare > 0) {
                var given = false
                for (i in shown.indices) if (spare > 0 && lines[i] < need[i]) { lines[i]++; spare--; given = true }
                if (!given) break
            }
        }
        var top = used * row
        for ((i, what) in shown.withIndex()) { chips += WeekChip(what, day, day, top, lines[i]); top += lines[i] * line + pad }
    }
    return WeekFit(chips, more.toList())
}
