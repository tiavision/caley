package app.caley.core

import java.time.DayOfWeek
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit
import java.util.Locale
import kotlin.math.abs

/**
 * An event as the form has it, a new one or one that exists; [fields] is what the server is sent. Its times are the
 * phone's. What the form does not show of an event goes back as it was, and so does its zone: a series kept in New York's
 * time stays there, whoever moves it.
 */
data class EventDraft(
    val title: String = "",
    val start: LocalDateTime,
    /** of an all-day event the last day, at whatever time */
    val end: LocalDateTime = start.plusHours(1),
    val allDay: Boolean = false,
    val place: String = "",
    val notes: String = "",
    val calendar: Calendar? = null,
    val guests: List<Attendee> = emptyList(),
    val alarms: List<Alarm> = emptyList(),
    val rule: Rule? = null,
    /** the event that is changed */
    val event: Event? = null,
    /** of a series: only this one of it, the rest stays */
    val onlyThis: Boolean = false,
) {
    val firstDay: LocalDate get() = start.toLocalDate()
    val lastDay: LocalDate get() = end.toLocalDate()
    val endsBeforeStart get() = if (allDay) lastDay < firstDay else end < start
    val ready get() = title.isNotBlank() && calendar != null && !endsBeforeStart

    /** Whether a change of it may be mailed: calendar servers do that for events somebody invites to (RFC 6638), Caley never does. */
    val mayMail get() = event != null && event.mayMail(event.attendees + guests)

    /** Begins at another time: the end goes along, and so do the days of the rule that came from the first. */
    fun begin(to: LocalDateTime) = copy(start = to, end = to.plus(ChronoUnit.MINUTES.between(start, end), ChronoUnit.MINUTES), rule = rule?.follow(firstDay, to.toLocalDate()))

    /** Ends at another time of the day it ends on; before the start on the same day is the next day. */
    fun endAt(time: LocalTime) = lastDay.atTime(time).let { copy(end = if (it < start && lastDay == firstDay) it.plusDays(1) else it) }

    /** An all-day event covers the days a timed one was on: not the one a night ends on. Back to times, it gets that one again. */
    fun allDay(on: Boolean): EventDraft {
        val days = ChronoUnit.DAYS.between(firstDay, lastDay)
        val night = end.toLocalTime() < start.toLocalTime()
        return when {
            on == allDay -> this
            on && days > 0 && (end.toLocalTime() == LocalTime.MIDNIGHT || (days == 1L && night)) -> copy(allDay = true, end = end.minusDays(1))
            !on && night -> copy(allDay = false, end = end.plusDays(1))
            else -> copy(allDay = on)
        }
    }

    /** the last day it repeats on */
    fun repeatsUntil(zone: ZoneId): LocalDate? = rule?.until?.let { u ->
        runCatching { if (u.length > 10) LocalDateTime.parse(u, MOMENT).atZone(ZoneOffset.UTC).withZoneSameInstant(zone).toLocalDate() else LocalDate.parse(u) }.getOrNull()
    }

    /** What POST /api/event takes (EventForm in the server's calendar/events.rs). */
    fun fields(zone: ZoneId): List<Pair<String, String>> {
        val calendar = calendar!!
        val series = event != null && event.isRecurring && !onlyThis
        // the zone it stays in; days know none
        val kept = if (series) event!!.seriesTz.ifEmpty { event.tz } else event?.tz.orEmpty()
        val own = if (event != null && !event.isAllDay && !allDay && kept in ZoneId.getAvailableZoneIds()) ZoneId.of(kept) else zone
        fun own(t: LocalDateTime) = if (own == zone) t else t.atZone(zone).withZoneSameInstant(own).toLocalDateTime()
        val from = own(start)
        val to = own(end)
        val sent = if (onlyThis) null else ruleToSend(zone, from.toLocalDate())
        val day = if (series && sent != null) seriesDay(own, from.toLocalDate(), sent) else from.toLocalDate()
        return buildList {
            add("summary" to title.trim()); add("location" to place.trim()); add("description" to notes)
            add("calendar_href" to calendar.href); add("account_id" to calendar.account)
            add("date" to "$day"); add("end_date" to "${day.plusDays(ChronoUnit.DAYS.between(from.toLocalDate(), to.toLocalDate()))}")
            add("is_all_day" to "$allDay"); add("tz" to own.id)
            if (!allDay) { add("start_time" to from.format(CLOCK)); add("end_time" to to.format(CLOCK)) }
            if (event != null) {
                add("uid" to event.uid)
                add("scope" to if (onlyThis) "this_instance" else "series")
                add("original_calendar_href" to event.calendar); add("original_account_id" to event.account)
                add("original_dtstart" to event.recurrenceId.ifEmpty { event.dtstart }); add("original_tz" to if (event.recurrenceId.isEmpty()) event.tz else event.seriesTz)
            }
            if (sent != null) add("recurrence" to json.encodeToString(Rule.serializer(), sent))
            for (a in alarms) {
                add("alarm_direction" to a.direction); add("alarm_value" to a.value); add("alarm_unit" to a.unit)
                add("alarm_datetime" to a.at?.atZone(ZoneOffset.UTC)?.withZoneSameInstant(own)?.format(MINUTE).orEmpty())
            }
            for (g in guests) { add("attendee_cn" to g.cn); add("attendee_email" to g.email); add("attendee_partstat" to g.partstat) }
        }
    }

    /** The rule in the event's own zone, where a late evening may be the next day. One nobody touched goes back as it came. */
    private fun ruleToSend(zone: ZoneId, own: LocalDate): Rule? {
        val rule = rule ?: return null
        val before = event?.takeIf { it.isRecurring }?.let { of(it, false, null, zone) }
        if (before != null && before.rule == rule && before.start == start && before.allDay == allDay) return event.recurrence
        val last = repeatsUntil(zone)
        // (the whole of the last day)
        val until = last?.let { if (allDay) "$it" else it.atTime(23, 59, 59).atZone(zone).withZoneSameInstant(ZoneOffset.UTC).format(MOMENT) } ?: rule.until
        return rule.daysLater(ChronoUnit.DAYS.between(firstDay, own), firstDay, own).copy(until = until)
    }

    /** The day the series begins when the one of it shown is on `now`: moved by as many days, to one its rule has. */
    private fun seriesDay(own: ZoneId, now: LocalDate, rule: Rule): LocalDate {
        val event = event!!
        val moved = ChronoUnit.DAYS.between(at(event.recurrenceId.ifEmpty { event.dtstart }, own).toLocalDate(), now)
        val first = at(event.seriesStart.ifEmpty { event.dtstart }, own).toLocalDate()
        if (moved == 0L && rule.copy(until = null, count = null) == event.recurrence?.copy(until = null, count = null)) return first
        val day = first.plusDays(moved)
        return (0L..366L).firstNotNullOfOrNull { n -> listOf(day.minusDays(n), day.plusDays(n)).firstOrNull(rule::has) } ?: day
    }

    companion object {
        private val CLOCK = DateTimeFormatter.ofPattern("HH:mm", Locale.ROOT)
        private val MINUTE = DateTimeFormatter.ofPattern("yyyy-MM-dd'T'HH:mm", Locale.ROOT)
        private val MOMENT = DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm:ss", Locale.ROOT)

        /** An event to change: all of a series, shown at the one it was opened at, or only that one. */
        fun of(e: Event, onlyThis: Boolean, calendar: Calendar?, zone: ZoneId): EventDraft {
            val series = e.isRecurring && !onlyThis
            var start = e.startIn(zone)
            var end = if (e.isAllDay) runCatching { LocalDate.parse(e.endDate) }.getOrDefault(start.toLocalDate()).atStartOfDay() else e.endIn(zone)
            // (one that was moved does not say when the others are)
            if (series && e.recurrenceId.isNotEmpty()) at(e.recurrenceId, zone).let { end = it.plus(ChronoUnit.MINUTES.between(start, end), ChronoUnit.MINUTES); start = it }
            val own = at((if (series) e.recurrenceId else "").ifEmpty { e.dtstart }.take(19), zone).toLocalDate()
            // (the times it gets when it is no longer all day)
            if (e.isAllDay) { start = start.withHour(9); end = end.withHour(10) }
            val days = ChronoUnit.DAYS.between(own, start.toLocalDate())
            return EventDraft(
                e.summary, start, end, e.isAllDay, e.location, e.description, calendar, e.attendees, e.alarms,
                if (series) e.recurrence?.takeIf { it.freq.isNotEmpty() }?.daysLater(days, own, start.toLocalDate()) else null, e, e.isRecurring && onlyThis,
            )
        }
    }
}

fun Event.mayMail(guests: List<Attendee> = attendees) = guests.isNotEmpty() && organizer != ""

/** the moment (UTC) of an alarm that does not go by the event's start or end */
val Alarm.at: LocalDateTime? get() = if (direction == "absolute") runCatching { LocalDateTime.parse(datetime.removeSuffix("Z"), DateTimeFormatter.ofPattern("yyyyMMdd'T'HHmmss", Locale.ROOT)) }.getOrNull() else null

/** minutes before the start, of an alarm that is that */
val Alarm.minutesBefore: Int? get() = if (direction == "before-start" || (direction == "after-start" && value == "0")) value.toIntOrNull()?.times(unit.toIntOrNull() ?: 1) else null

fun alarmBefore(minutes: Int) = when {
    minutes > 0 && minutes % 1440 == 0 -> Alarm("before-start", "${minutes / 1440}", "1440")
    minutes > 0 && minutes % 60 == 0 -> Alarm("before-start", "${minutes / 60}", "60")
    else -> Alarm("before-start", "$minutes", "1")
}

// ── Repeating ────────────────────────────────────────────────────────────────

/** The ways to repeat the form offers; OWN is any other, which an event may have from elsewhere. */
enum class Repeat { NONE, DAILY, WEEKLY, TWO_WEEKS, MONTHLY, YEARLY, OWN }

val DayOfWeek.code get() = name.take(2)
private val codes = DayOfWeek.entries.associateBy { it.code }
/** the days of the week it names, without which one of the month */
val Rule.weekdays: List<DayOfWeek> get() = byDay.mapNotNull { codes[it.takeLast(2).uppercase()] }.sorted()

/** which one of the month its weekday is (the second Tuesday: 2; the last: -1), when it says that */
val Rule.nth: Int? get() = byDay.singleOrNull()?.let { d -> if (d.length > 2) d.dropLast(2).toIntOrNull().takeIf { bySetPos.isEmpty() } else bySetPos.singleOrNull() }

/** which of the ways a rule is, of an event on `day` */
fun Rule?.kind(day: LocalDate): Repeat {
    if (this == null || freq.isEmpty()) return Repeat.NONE
    val plain = bySetPos.isEmpty() && byDay.all { it.length == 2 }
    val noDays = plain && byDay.isEmpty()
    return when (freq.uppercase()) {
        "DAILY" -> Repeat.DAILY.takeIf { interval == 1 && noDays && byMonthDay.isEmpty() && byMonth.isEmpty() }
        "WEEKLY" -> (if (interval == 1) Repeat.WEEKLY else Repeat.TWO_WEEKS).takeIf { interval in 1..2 && plain && byMonthDay.isEmpty() && byMonth.isEmpty() }
        "MONTHLY" -> Repeat.MONTHLY.takeIf { interval == 1 && noDays && byMonth.isEmpty() && (byMonthDay.isEmpty() || byMonthDay == listOf(day.dayOfMonth)) }
        "YEARLY" -> Repeat.YEARLY.takeIf { interval == 1 && noDays && (byMonth.isEmpty() || byMonth == listOf(day.monthValue)) && (byMonthDay.isEmpty() || byMonthDay == listOf(day.dayOfMonth)) }
        else -> null
    } ?: Repeat.OWN
}

/** the rule of one of the ways, ending as the one before did */
fun Repeat.rule(day: LocalDate, before: Rule?): Rule? = when (this) {
    Repeat.NONE -> null
    Repeat.OWN -> before
    Repeat.DAILY -> Rule("DAILY")
    Repeat.WEEKLY, Repeat.TWO_WEEKS -> Rule("WEEKLY", if (this == Repeat.WEEKLY) 1 else 2, byDay = before?.takeIf { it.freq.equals("WEEKLY", true) }?.byDay?.ifEmpty { null } ?: listOf(day.dayOfWeek.code))
    Repeat.MONTHLY -> Rule("MONTHLY", byMonthDay = listOf(day.dayOfMonth))
    Repeat.YEARLY -> Rule("YEARLY")
}?.copy(until = before?.until, count = before?.count)

/** The rule once the event on `from` is on `to`: what it says of the one day it says of the other. */
internal fun Rule.follow(from: LocalDate, to: LocalDate): Rule {
    if (from == to) return this
    val month = if (byMonth == listOf(from.monthValue)) listOf(to.monthValue) else byMonth
    val nth = nth
    return when {
        freq.equals("WEEKLY", true) -> if (byDay.any { it.length != 2 } || from.dayOfWeek !in weekdays) this else copy(byDay = (weekdays - from.dayOfWeek + to.dayOfWeek).distinct().sorted().map { it.code })
        // (the second Tuesday, moved to the Thursday of its week, is the second or the third Thursday)
        nth != null && from.dayOfWeek in weekdays && from.isNth(nth) -> {
            val new = if ((nth < 0 && to.isNth(-1)) || to.dayOfMonth > 28) -1 else (to.dayOfMonth - 1) / 7 + 1
            copy(byDay = listOf(if (bySetPos.isEmpty()) "$new${to.dayOfWeek.code}" else to.dayOfWeek.code), bySetPos = if (bySetPos.isEmpty()) bySetPos else listOf(new), byMonth = month)
        }
        from.dayOfMonth in byMonthDay -> copy(byMonthDay = (byMonthDay - from.dayOfMonth + to.dayOfMonth).distinct().sorted(), byMonth = month)
        else -> copy(byMonth = month)
    }
}

/** The rule in another zone, where the event on `from` is on `to`, `days` later: every one of its weekdays is. */
internal fun Rule.daysLater(days: Long, from: LocalDate, to: LocalDate): Rule = when {
    days == 0L -> this
    freq.equals("WEEKLY", true) && byDay.all { it.length == 2 } -> copy(byDay = weekdays.map { it.plus(days) }.sorted().map { it.code })
    else -> follow(from, to)
}

private fun LocalDate.isNth(n: Int) = if (n > 0) (dayOfMonth - 1) / 7 + 1 == n else (lengthOfMonth() - dayOfMonth) / 7 + 1 == abs(n)

/** whether a day is one of those its parts name (not counting the interval) */
internal fun Rule.has(day: LocalDate): Boolean {
    if (byMonth.isNotEmpty() && day.monthValue !in byMonth) return false
    if (byMonthDay.isNotEmpty() && day.dayOfMonth !in byMonthDay) return false
    if (byDay.isEmpty()) return true
    val nth = nth
    return day.dayOfWeek in weekdays && (nth == null || day.isNth(nth))
}
