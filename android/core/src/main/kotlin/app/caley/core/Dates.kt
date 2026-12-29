package app.caley.core

import java.time.DayOfWeek
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.OffsetDateTime
import java.time.YearMonth
import java.time.ZoneId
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

val Event.start: LocalDateTime get() = startIn(ZoneId.systemDefault())
val Event.end: LocalDateTime get() = endIn(ZoneId.systemDefault())
fun Event.startIn(zone: ZoneId): LocalDateTime = at(dtstart.ifEmpty { startDate }, zone)
fun Event.endIn(zone: ZoneId): LocalDateTime = at(dtend.ifEmpty { endDate }, zone)

/** One of the server's times in a zone: with an offset the same moment, without one the same clock, a date alone its beginning. */
internal fun at(text: String, zone: ZoneId): LocalDateTime = runCatching {
    when {
        'T' !in text -> LocalDate.parse(text.take(10)).atStartOfDay()
        text.length > 19 -> OffsetDateTime.parse(text).atZoneSameInstant(zone).toLocalDateTime()
        else -> LocalDateTime.parse(text)
    }
}.getOrDefault(LocalDate.EPOCH.atStartOfDay())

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
