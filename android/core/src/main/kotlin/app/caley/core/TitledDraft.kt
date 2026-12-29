package app.caley.core

import java.time.LocalDate
import java.time.LocalTime
import java.time.temporal.ChronoUnit
import java.util.Locale

/**
 * An event whose title is typed: what the title says of its time is the event's time at once ([marks] is where it says
 * so), until those words are made ordinary ones again ([plain]), which gives it back the time it had. What is set by hand
 * stays, whatever the title goes on to say, until it says something else of that.
 */
@ConsistentCopyVisibility
data class TitledDraft private constructor(
    /** the event as it is shown, with the title as it is typed */
    val draft: EventDraft,
    /** its times without what the title says */
    private val base: EventDraft,
    private val today: LocalDate, private val locale: Locale,
    private val plain: List<IntRange> = emptyList(),
    private val readings: List<TitleTime> = emptyList(),
    /** the one of the readings chosen, by its time */
    private val chosen: LocalTime? = null,
    /** what the title said of these when they were set by hand */
    private val setDay: Any? = null, private val setTime: Any? = null, private val setRepeat: Any? = null,
) {
    private val reading get() = readings.firstOrNull { it.time == chosen } ?: readings.firstOrNull()

    val marks: List<IntRange> get() = reading?.said.orEmpty()

    /** the event to save: without the words that said when it is, unless there are no others */
    val done get() = draft.copy(title = reading?.title?.ifBlank { null } ?: draft.title)

    /** what else the title can mean */
    val others: List<TitledDraft> get() = if (setTime != null) emptyList() else readings.filter { it !== reading }.map { copy(chosen = it.time).applied() }

    /** Whatever the form changed: the title is read, a time set by hand is kept. */
    fun set(new: EventDraft): TitledDraft {
        if (new.title != draft.title) return copy(draft = new, plain = plain.after(draft.title, new.title)).read(reading)
        val days = new.firstDay != draft.firstDay || new.days != draft.days
        val times = new.allDay != draft.allDay || new.start.toLocalTime() != draft.start.toLocalTime() || new.end.toLocalTime() != draft.end.toLocalTime()
        val repeats = new.rule != draft.rule?.follow(draft.firstDay, new.firstDay)
        if (!days && !times && !repeats) return copy(draft = new)
        val first = if (days) new.firstDay else base.firstDay
        val clock = if (times) new else base
        val whole = if (times || (days && reading?.lastDay != null)) new.allDay else base.allDay
        val end = first.plusDays((if (days) new else base).days).atTime(clock.end.toLocalTime())
        val start = first.atTime(clock.start.toLocalTime())
        return copy(
            draft = new,
            base = base.copy(
                start = start, end = if (!whole && end < start) end.plusDays(1) else end, allDay = whole,
                rule = if (repeats) new.rule?.follow(new.firstDay, first) else base.rule?.follow(base.firstDay, first),
            ),
            setDay = if (days) reading?.ofDay else setDay, setTime = if (times) reading?.ofTime else setTime, setRepeat = if (repeats) reading?.repeat else setRepeat,
        )
    }

    /** One of the marks is ordinary words. */
    fun plain(mark: IntRange) = copy(plain = plain + listOf(mark)).read(reading)

    private fun read(before: TitleTime?): TitledDraft {
        val new = copy(readings = TitleTime.read(draft.title, today, locale, plain)).let { if (it.readings.any { r -> r.time == chosen }) it else it.copy(chosen = null) }
        val now = new.reading
        if (now?.ofDay == before?.ofDay && now?.ofTime == before?.ofTime && now?.repeat == before?.repeat) return new
        return new.copy(setDay = setDay?.takeIf { it == now?.ofDay }, setTime = setTime?.takeIf { it == now?.ofTime }, setRepeat = setRepeat?.takeIf { it == now?.repeat }).applied()
    }

    private fun applied(): TitledDraft {
        var said = reading ?: TitleTime(draft.title)
        if (setDay != null) said = said.copy(day = null, lastDay = null)
        if (setTime != null) said = said.copy(time = null, until = null, minutes = null, allDay = false)
        if (setRepeat != null) said = said.copy(repeat = null)
        val e = said.into(base)
        return copy(draft = draft.copy(start = e.start, end = e.end, allDay = e.allDay, rule = e.rule))
    }

    companion object {
        /** An event that exists is not moved by the title it has, only by what is written into it from now on. */
        fun of(draft: EventDraft, today: LocalDate, locale: Locale): TitledDraft {
            var t = TitledDraft(draft, draft, today, locale)
            if (draft.event == null) return t.read(null)
            // (without one part, another may be read)
            for (i in 1..20) { val said = TitleTime.read(draft.title, today, locale, t.plain).firstOrNull()?.said ?: break; t = t.copy(plain = t.plain + said) }
            return t
        }
    }
}

private val TitleTime.ofDay: Any? get() = day?.let { it to lastDay }
private val TitleTime.ofTime: Any? get() = listOf(time, until, minutes, allDay.takeIf { it }).takeIf { it.any { x -> x != null } }

/** the days after the first it is on, a night not counted */
private val EventDraft.days: Long get() = ChronoUnit.DAYS.between(firstDay, lastDay).let { if (!allDay && it > 0 && end.toLocalTime() < start.toLocalTime()) it - 1 else it }

/** Where the parts of a text are once it is edited; one that was changed itself is none any more. */
internal fun List<IntRange>.after(old: String, new: String): List<IntRange> {
    val same = old.commonPrefixWith(new).length
    val rest = minOf(old.commonSuffixWith(new).length, minOf(old.length, new.length) - same)
    return mapNotNull { r ->
        val now = when { r.last < same -> r; r.first >= old.length - rest -> (r.first + new.length - old.length)..(r.last + new.length - old.length); else -> return@mapNotNull null }
        // (a word that goes on is another)
        fun joined(i: Int) = i > 0 && i < new.length && new[i - 1].isLetterOrDigit() && new[i].isLetterOrDigit()
        now.takeUnless { joined(it.first) || joined(it.last + 1) }
    }
}
