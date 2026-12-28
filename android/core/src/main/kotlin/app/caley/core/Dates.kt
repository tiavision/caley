package app.caley.core

import java.time.DayOfWeek
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.YearMonth
import java.time.temporal.TemporalAdjusters

/** The days a month's view shows: whole weeks from Monday, as Caley's web calendar does; as many rows as it takes. */
data class MonthGrid(val month: YearMonth) {
    val first: LocalDate = month.atDay(1).with(TemporalAdjusters.previousOrSame(DayOfWeek.MONDAY))
    val last: LocalDate = month.atEndOfMonth().with(TemporalAdjusters.nextOrSame(DayOfWeek.SUNDAY))
    val weeks: List<List<LocalDate>> = generateSequence(first) { it.plusDays(1) }.takeWhile { it <= last }.chunked(7).toList()
}

object Months {
    /** the month of `day` and its neighbours */
    fun around(day: LocalDate) = (-1L..1L).map { MonthGrid(YearMonth.from(day).plusMonths(it)) }
}

val Event.start: LocalDateTime get() = at(dtstart, startDate)
val Event.end: LocalDateTime get() = at(dtend, endDate)

private fun at(text: String, day: String): LocalDateTime =
    runCatching { if ('T' in text) LocalDateTime.parse(text.take(19)) else LocalDate.parse(text.ifEmpty { day }.take(10)).atStartOfDay() }
        .getOrDefault(LocalDate.EPOCH.atStartOfDay())

/** The part of an event that lies on `day`, of one that spans several. */
fun Event.on(day: LocalDate): Pair<LocalTime?, LocalTime?> =
    (if (start.toLocalDate() == day) start.toLocalTime() else null) to (if (end.toLocalDate() == day) end.toLocalTime() else null)

/** A day's events side by side: each with its column and how many share the width. */
data class Placed(val event: Event, val from: Int, val to: Int, val column: Int, val columns: Int)

/** The timed events of a day in minutes of it, those that overlap next to each other. */
fun placed(events: List<Event>, day: LocalDate): List<Placed> {
    val spans = events.filter { !it.isAllDay }.map { e ->
        val (a, b) = e.on(day)
        val from = a?.let { it.hour * 60 + it.minute } ?: 0
        // (a short event keeps a height that can be read and tapped)
        Triple(e, from, maxOf(b?.let { it.hour * 60 + it.minute } ?: 1440, from + 30))
    }.sortedWith(compareBy({ it.second }, { -it.third }))
    val out = mutableListOf<Placed>()
    var group = mutableListOf<Placed>()
    val ends = mutableListOf<Int>()
    fun close() { out += group.map { it.copy(columns = ends.size) }; group = mutableListOf(); ends.clear() }
    for ((e, from, to) in spans) {
        if (ends.isNotEmpty() && ends.all { it <= from }) close()
        val free = ends.indexOfFirst { it <= from }
        val column = if (free >= 0) free.also { ends[it] = to } else ends.size.also { ends += to }
        group += Placed(e, from, to, column, 0)
    }
    close()
    return out
}

enum class TaskGroup { OVERDUE, TODAY, NEXT, NO_DATE, DONE }

/** The tasks as the list shows them: by day, and within one by time, then importance. */
fun grouped(tasks: List<Task>, today: LocalDate): Map<TaskGroup, List<Task>> {
    val order = compareBy<Task>({ it.day ?: "9999" }, { (it.due ?: it.dtstart)?.time ?: "99" }, { if (it.priority == 0) 10 else it.priority }, { it.sortOrder ?: Long.MAX_VALUE }, { it.summary })
    return tasks.filter { it.status != "cancelled" }.sortedWith(order).groupBy {
        val day = it.day
        when {
            it.isDone -> TaskGroup.DONE
            day == null -> TaskGroup.NO_DATE
            day < "$today" -> TaskGroup.OVERDUE
            day == "$today" -> TaskGroup.TODAY
            else -> TaskGroup.NEXT
        }
    }.toSortedMap()
}
