package app.caley.core

import java.time.DateTimeException
import java.time.DayOfWeek
import java.time.LocalDate
import java.time.LocalTime
import java.time.temporal.ChronoUnit
import java.time.temporal.TemporalAdjusters
import java.util.Locale

/** What an event's title says of when it is, and the title without it. */
data class TitleTime(
    val title: String,
    val day: LocalDate? = null, val lastDay: LocalDate? = null,
    val time: LocalTime? = null, val until: LocalTime? = null, val minutes: Long? = null,
    val allDay: Boolean = false, val repeat: Repeat? = null,
    /** where in the title it says that */
    val said: List<IntRange> = emptyList(),
) {
    /** The event with it: what the title does not say stays. */
    fun into(d: EventDraft): EventDraft {
        var e = d.copy(title = title)
        if (day != null) e = e.begin(day.atTime(e.start.toLocalTime()))
        if (time != null) {
            // (what was all day has no length in hours)
            if (e.allDay) e = e.copy(allDay = false, end = e.lastDay.atTime(e.start.toLocalTime().plusHours(1)))
            e = e.begin(e.firstDay.atTime(time))
        }
        when {
            until != null -> e = e.copy(end = (lastDay ?: e.firstDay).atTime(until)).let { if (it.endsBeforeStart) it.copy(end = it.end.plusDays(1)) else it }
            minutes != null -> e = e.copy(allDay = false, end = e.start.plusMinutes(minutes))
            lastDay != null -> e = e.copy(end = lastDay.atTime(e.end.toLocalTime()), allDay = time == null)
            allDay -> e = e.allDay(true)
        }
        if (repeat != null) e = e.copy(rule = repeat.rule(e.firstDay, e.rule?.copy(byDay = emptyList())))
        return e
    }

    companion object {
        /**
         * Reads a title, in German and English whatever the phone speaks ("Zahnarzt morgen 15 Uhr", "Lunch with Ann Fri
         * 12:30-14:00"). Several answers where it can mean several times (at 8: in the morning, in the evening), the likelier
         * first; none when it says nothing. The parts of it in `plain` are words like any other. `locale` settles what the languages write alike: 3/4, and whether "Mi" is a day.
         */
        fun read(title: String, today: LocalDate, locale: Locale, plain: List<IntRange> = emptyList()): List<TitleTime> = if (title.length > 500) emptyList() else Reader(title, today, locale, plain).read()
    }
}

private class Reader(private val title: String, private val today: LocalDate, private val locale: Locale, plain: List<IntRange>) {
    private val german = locale.language == "de"
    // what is read is taken out, so that nothing is read twice; TAKEN stands where something was
    // and PLAIN hides what is not to be read, which still is a day or a time beside another
    private var left = plain.fold(title) { t, r -> t.replaceRange(r, PLAIN.toString().repeat(r.last - r.first + 1)) }
    private val said = mutableListOf<IntRange>()

    /** The first place a pattern is at as words of its own and `read` makes something of; that is taken. */
    private fun <T : Any> take(pattern: Regex, read: (MatchResult) -> T?): T? {
        for (m in pattern.findAll(left)) {
            val value = try { read(m) } catch (_: DateTimeException) { null } ?: continue
            left = left.replaceRange(m.range, TAKEN.toString().repeat(m.value.length))
            said += m.range
            return value
        }
        return null
    }

    private var day: LocalDate? = null
    private var lastDay: LocalDate? = null
    private var repeat: Repeat? = null
    private var part: Part? = null
    private var allDay = false
    private var minutes: Long? = null
    /** the times it can mean, each with its end */
    private var times: List<Pair<LocalTime, LocalTime?>> = emptyList()

    fun read(): List<TitleTime> {
        repeats(); days(); parts(); spans(); clocks(); lengths()
        if (times.isEmpty() && part != null && !allDay) times = listOf(part!!.usual to null)
        if (said.isEmpty()) return emptyList()
        val rest = rest()
        val found = TitleTime(rest, day, lastDay, minutes = minutes, allDay = allDay, repeat = repeat, said = said.sortedBy { it.first })
        return if (times.isEmpty()) listOf(found) else times.distinct().map { (from, to) -> found.copy(time = from, until = to, allDay = false) }
    }

    // ── Days ─────────────────────────────────────────────────────────────────

    private fun repeats() {
        take(words("(?:every|each|jede[nrs]?)\\s+($WEEKDAY)")) { weekday(it.groupValues[1]) }?.let { day = next(it); repeat = Repeat.WEEKLY; return }
        // (dienstags, on Tuesdays)
        take(words("(?:on\\s+)?(${WEEKDAYS.filterKeys { it.length > 5 }.keys.joinToString("|")})s")) { weekday(it.groupValues[1]) }?.let { day = next(it); repeat = Repeat.WEEKLY; return }
        for ((pattern, kind) in REPEATS) if (take(pattern) { kind } != null) { repeat = kind; return }
    }

    private fun days() {
        if (day != null) return
        // 12.-14.3., 12.3.-14.3., 12.-14. März; March 12-14; 2027-03-12
        val span = take(words("(?:$ON\\s+)?(\\d{1,2})\\.(?:\\s?(\\d{1,2})\\.)?$TO(\\d{1,2})\\.\\s?(\\d{1,2})\\.(\\d{4}|\\d{2}(?!:))?")) { m ->
            val (d1, m1, d2, m2, y) = m.destructured
            range(date(d2, m2, y), d1, m1)
        } ?: take(words("(?:$ON\\s+)?(\\d{1,2})\\.?$TO(\\d{1,2})(?:\\.|st|nd|rd|th)?\\s?($MONTH)\\.?(?:\\s(\\d{4}))?")) { m ->
            range(date(m.groupValues[2], month(m.groupValues[3]), m.groupValues[4]), m.groupValues[1], "")
        } ?: take(words("(?:$ON\\s+)?($MONTH)\\.?\\s(\\d{1,2})(?:st|nd|rd|th)?$TO(\\d{1,2})(?:st|nd|rd|th)?(?![:.]\\d)(?:,?\\s(\\d{4}))?")) { m ->
            range(date(m.groupValues[3], month(m.groupValues[1]), m.groupValues[4]), m.groupValues[2], "")
        }
        if (span != null) { day = span.first; lastDay = span.second }
        else day = take(words("(?:$ON\\s+)?(\\d{4})-(\\d{2})-(\\d{2})")) { m -> LocalDate.of(m.groupValues[1].toInt(), m.groupValues[2].toInt(), m.groupValues[3].toInt()) }
            ?: take(words("(?:$ON\\s+)?(\\d{1,2})\\.\\s?(\\d{1,2})\\.(\\d{4}|\\d{2}(?![:.]?\\d|\\s?(?:uhr|h\\b)))?")) { m -> date(m.groupValues[1], m.groupValues[2], m.groupValues[3]) }
            // (12.3 is a date in German; 15.30 is a time, which its month says)
            ?: (if (german) take(words("(?:$ON\\s+)?(\\d{1,2})\\.(\\d{1,2})(?!\\s?(?:uhr|h\\b))")) { m -> if (m.groupValues[2].length == 2 && m.groupValues[2].toInt() % 5 == 0) null else date(m.groupValues[1], m.groupValues[2], "") } else null)
            ?: take(words("(?:$ON\\s+)?(\\d{1,2})/(\\d{1,2})(?:/(\\d{4}|\\d{2}))?")) { m ->
                val (a, b, y) = m.destructured
                if (locale.country == "US" || (locale.language == "en" && locale.country.isEmpty())) date(b, a, y) else date(a, b, y)
            }
            ?: take(words("(?:$ON\\s+)?(\\d{1,2})(?:\\.|st|nd|rd|th)?\\s?(?:of\\s)?($MONTH)\\.?(?:\\s(\\d{4}))?")) { m -> date(m.groupValues[1], month(m.groupValues[2]), m.groupValues[3]) }
            ?: take(words("(?:$ON\\s+)?($MONTH)\\.?\\s(\\d{1,2})(?:st|nd|rd|th)?(?![:.]\\d|\\s?(?:uhr|h\\b|am\\b|pm\\b))(?:,?\\s(\\d{4}))?")) { m -> date(m.groupValues[2], month(m.groupValues[1]), m.groupValues[3]) }
        // a weekday beside a date only names it again
        if (day != null) { take(words("(?:$ON\\s+)?($WEEKDAY)[.,]?")) { m -> weekday(m.groupValues[1])?.takeIf { it == day!!.dayOfWeek } }; return }
        relative()
        if (day == null) weekdays()
        // the 12th
        if (day == null) day = take(words("(?:am\\s(\\d{1,2})\\.(?!\\d)|(?:on\\s)?the\\s(\\d{1,2})(?:st|nd|rd|th))")) { m ->
            val n = (m.groupValues[1] + m.groupValues[2]).toInt()
            if (n !in 1..31) null else generateSequence(today) { it.plusDays(1) }.first { it.dayOfMonth == n }
        }
    }

    private fun relative() {
        day = take(words("übermorgen|uebermorgen|(?:the\\s)?day\\safter\\stomorrow")) { today.plusDays(2) }
            ?: take(words("tomorrow|tmrw?|tmw")) { today.plusDays(1) }
            // ("Dienstag morgen" and "heute morgen" are mornings, "guten Morgen" is nothing)
            ?: take(words("morgen")) { m ->
                val before = title.substring(0, m.range.first).trimEnd().substringAfterLast(' ')
                if (weekday(before) != null || before.lowercase() in setOf("heute", "guten", "am", "jeden")) null else today.plusDays(1)
            }
            ?: take(words("tonight|heute\\s(?:abend|nacht)")) { part = Part.EVENING; today }
            ?: take(words("today|heute|this(?=\\s(?:morning|afternoon|evening))")) { today }
            ?: take(words("in\\s($NUMBER)\\s(?:(days?|tage?n?)|(weeks?|wochen?)|(months?|monate?n?))")) { m ->
                val n = number(m.groupValues[1]) ?: return@take null
                if (m.groupValues[2].isNotEmpty()) today.plusDays(n) else if (m.groupValues[3].isNotEmpty()) today.plusWeeks(n) else today.plusMonths(n)
            }
            // Tuesday in a week
            ?: take(words("(?:$ON\\s+)?($WEEKDAY)\\s(?:next\\sweek|nächste\\swoche)|(?:next\\sweek|nächste\\swoche)\\s(?:$ON\\s+)?($WEEKDAY)")) { m ->
                weekday(m.groupValues[1] + m.groupValues[2])?.let { today.with(TemporalAdjusters.next(DayOfWeek.MONDAY)).with(TemporalAdjusters.nextOrSame(it)) }
            }
            ?: take(words("next\\sweek|nächste\\swoche")) { today.with(TemporalAdjusters.next(DayOfWeek.MONDAY)) }
            ?: take(words("(?:(?:at|on|this|the|am|dieses)\\s)*(?:weekend|wochenende)")) { lastDay = today.with(TemporalAdjusters.nextOrSame(DayOfWeek.SUNDAY)); today.with(TemporalAdjusters.nextOrSame(DayOfWeek.SUNDAY)).minusDays(1).coerceAtLeast(today) }
    }

    private fun weekdays() {
        take(words("(?:(?:from|von)\\s)?($WEEKDAY)\\.?$TO($WEEKDAY)")) { m ->
            val a = weekday(m.groupValues[1]); val b = weekday(m.groupValues[2])
            if (a == null || b == null) null else next(a).let { it to it.with(TemporalAdjusters.next(b)) }
        }?.let { (a, b) -> day = a; lastDay = b; return }
        day = take(words("(?:(?:$ON|this|next|diesen|kommenden|nächste[nrs]?)\\s+)*($WEEKDAY)(?:\\.(?=\\s|$)|,)?")) { m ->
            val word = m.groupValues[1]
            // (words of their own: "So geht's", "Do it", "Sun cream")
            val after = left.substring(m.range.last + 1)
            val sure = m.value.length > word.length + 1 || after.isBlank() || CLOCK_NEXT.containsMatchIn(after)
            if (word.lowercase() in setOf("so", "do", "sun", "sat") && !sure) null else weekday(word)?.let(::next)
        }
    }

    private fun next(d: DayOfWeek) = today.with(TemporalAdjusters.next(d))

    private fun weekday(word: String): DayOfWeek? {
        val short = SHORT[word]
        // two letters only in German, and as a day is written there
        return if (word.length == 2) short.takeIf { german } else WEEKDAYS[word.lowercase()]
    }

    /** a day without a year is the next one of that name */
    private fun date(d: String, m: String, y: String): LocalDate {
        if (y.isNotEmpty()) return LocalDate.of(y.toInt().let { if (it < 100) it + 2000 else it }, m.toInt(), d.toInt())
        // (the 29th of February may be years away)
        return (0..8).firstNotNullOfOrNull { n -> runCatching { LocalDate.of(today.year + n, m.toInt(), d.toInt()) }.getOrNull()?.takeIf { it >= today } } ?: throw DateTimeException("no such day")
    }

    private fun range(last: LocalDate, d: String, m: String): Pair<LocalDate, LocalDate>? {
        val first = LocalDate.of(last.year, if (m.isEmpty()) last.monthValue else m.toInt(), d.toInt()).let { if (it > last && m.isNotEmpty()) it.minusYears(1) else it }
        return if (first < last && ChronoUnit.DAYS.between(first, last) < 366) first to last else null
    }

    private fun month(word: String) = "${MONTHS.indexOfFirst { names -> word.lowercase() in names } + 1}"

    // ── Times ────────────────────────────────────────────────────────────────

    private enum class Part(val usual: LocalTime, val pattern: Regex) {
        MORNING(LocalTime.of(9, 0), words("(?:in\\sthe\\s|am\\s)?(?:morning|morgens|vormittags?|früh|morgen)")),
        AFTERNOON(LocalTime.of(15, 0), words("(?:in\\sthe\\s|am\\s)?(?:afternoon|nachmittags?)")),
        EVENING(LocalTime.of(19, 0), words("(?:in\\sthe\\s|am\\s)?(?:evening|abends?)")),
    }

    private fun parts() {
        if (take(words("all[\\s-]day|ganztägig|ganztags|den\\sganzen\\stag")) { true } != null) allDay = true
        if (part != null) return
        // only beside a day or a time: "Morning run" is a name
        for (p in Part.entries) take(p.pattern) { m ->
            val before = left.substring(0, m.range.first).trimEnd(); val after = left.substring(m.range.last + 1).trimStart()
            val inSentence = ' ' in m.value || m.value.lowercase().let { it.endsWith("s") && it.length > 6 }
            p.takeIf { before.lastOrNull().isRead || inSentence || CLOCK_NEXT.containsMatchIn(after) }
        }?.let { part = it; return }
    }

    /** from one time to another */
    private fun spans() {
        take(words("(?:(?:from|von|between|zwischen|um|at)\\s)?$TIME$TO$TIME")) { m ->
            val a = Clock.of(m, 1); val b = Clock.of(m, 5)
            // 3-5 alone may be anything
            val said = a.sure || b.sure || Regex("^(from|von|between|zwischen|um|at)\\s", RegexOption.IGNORE_CASE).containsMatchIn(m.value) || besideDay(m)
            if (!said) null else between(a, b)
        }?.let { times = it }
    }

    private fun between(a: Clock, b: Clock): List<Pair<LocalTime, LocalTime?>>? {
        // 3-5pm: what is said of the one goes for the other, unless it would end before it began (11-1pm)
        val ends = b.copy(uhr = a.uhr || b.uhr, half = b.half ?: a.half?.takeIf { it == "pm" })
        val begins = a.copy(uhr = a.uhr || b.uhr, half = a.half ?: b.half?.takeIf { h -> a.hour % 12 <= b.hour % 12 || h == "am" })
        val all = begins.times(part).flatMap { from ->
            val to = ends.times(null)
            (to.filter { it > from }.minOrNull() ?: to.firstOrNull())?.let { listOf(from to it) }.orEmpty()
        }
        // through the night only when nothing else can be meant
        return all.filter { (from, to) -> to!! > from }.ifEmpty { all }.ifEmpty { null }
    }

    private fun clocks() {
        if (times.isNotEmpty()) return
        fun List<LocalTime>.alone() = ifEmpty { null }?.map { it to null }
        times = take(words("(?:$AT\\s)?(?:noon|midday|mittags?|12\\suhr\\smittags)")) { m -> listOf(LocalTime.NOON).takeIf { besideDay(m) || !m.value.startsWith("mittag", true) || m.value.endsWith("s", true) }?.alone() }
            ?: take(words("(?:$AT\\s)?(?:midnight|mitternacht)")) { listOf(LocalTime.MIDNIGHT).alone() }
            ?: take(words("(?:$AT\\s)?(halb|half\\spast|viertel\\snach|quarter\\spast|viertel\\svor|quarter\\sto|dreiviertel)\\s($HOUR_WORD)(?:\\s?(am|pm|a\\.m\\.|p\\.m\\.)|\\suhr)?")) { m ->
                val how = m.groupValues[1].lowercase().replace(Regex("\\s"), " ")
                val by = when (how) { "halb" -> -30; "half past" -> 30; "viertel nach", "quarter past" -> 15; else -> -15 }
                val hour = number(m.groupValues[2])?.toInt()?.takeIf { it in 1..12 } ?: return@take null
                Clock(hour, 0, half(m.groupValues[3]), false).times(part).map { it.plusMinutes(by.toLong()) }.alone()
            }
            ?: take(words("(?:$AT\\s)?$TIME")) { m ->
                val c = Clock.of(m, 1)
                val at = Regex("^$AT\\s", RegexOption.IGNORE_CASE).containsMatchIn(m.value)
                // a number alone is a time after "at", beside a day, or first in the title ("12 Lunch")
                if (!c.sure && !at && !besideDay(m) && !(m.range.first == 0 && Regex("^\\s+\\p{L}").containsMatchIn(left.substring(m.range.last + 1)) && !MEASURE.containsMatchIn(left.substring(m.range.last + 1)))) null
                else c.times(part).alone()
            }
            ?: emptyList()
    }

    private fun besideDay(m: MatchResult) = left.substring(0, m.range.first).trimEnd(' ', ',').lastOrNull().isRead || left.substring(m.range.last + 1).trimStart(' ', ',').firstOrNull().isRead
    private val Char?.isRead get() = this == TAKEN || this == PLAIN

    private fun lengths() {
        if (lastDay != null || times.any { it.second != null }) return
        val long = take(words("(?:(?:for|für|lasting)\\s)?($NUMBER|\\d+[.,]\\d+)\\s?(?:(h|hrs?|hours?|std\\.?|stunden?)|(m|min\\.?|mins|minutes?|minuten?))(?:\\s?(\\d{1,2})\\s?(?:m|min|minutes|minuten))?(?:\\slang)?")) { m ->
            val n = m.groupValues[1].replace(',', '.').toDoubleOrNull() ?: number(m.groupValues[1])?.toDouble() ?: return@take null
            val all = (if (m.groupValues[2].isNotEmpty()) n * 60 else n).toLong() + (m.groupValues[4].toLongOrNull() ?: 0)
            all.takeIf { it in 1..(7 * 1440) }
        } ?: take(words("(?:for\\s)?half\\san\\shour|(?:für\\s)?(?:eine\\s)?halbe\\sstunde")) { 30L }
        // how long says nothing of when: "Run 5 min" alone keeps its time and gets that length
        if (long != null && !allDay) minutes = long
    }

    // ── What is left ─────────────────────────────────────────────────────────

    /** The title without what was read, and without what only led to it. */
    private fun rest(): String {
        val gap = Regex("(?:\\s*[,;:–—|@-]?\\s*(?:\\b(?:$ON|um|at|from|von|ab|gegen)\\s+)?)?$TAKEN+(?:[\\s,;:–—|-]*$TAKEN+)*", RegexOption.IGNORE_CASE)
        val shown = left.indices.joinToString("") { i -> "${if (left[i] == PLAIN) title[i] else left[i]}" }
        val rest = shown.replace(gap, " ").replace(Regex("\\(\\s*\\)"), " ").replace(Regex("\\s+"), " ").replace(Regex("\\s+([,.;:!?)])"), "$1")
        return rest.trim(' ', ',', ';', ':', '–', '—', '-', '|')
    }

    /** `half`: am or pm, when it is said; `uhr`: a time of the day's 24 hours */
    private data class Clock(val hour: Int, val minute: Int, val half: String?, val uhr: Boolean, val colon: Boolean = false) {
        /** nothing but a time */
        val sure get() = colon || uhr || half != null

        /** the times it can mean, the likelier first */
        fun times(part: Part?): List<LocalTime> {
            if (hour > 24 || minute > 59 || (hour == 24 && minute > 0) || (half != null && hour !in 1..12)) return emptyList()
            val early = LocalTime.of(hour % 24, minute)
            if (half != null) return listOf(LocalTime.of(hour % 12 + if (half == "pm") 12 else 0, minute))
            if (hour !in 1..11) return listOf(early)
            val late = early.plusHours(12)
            return when {
                part == Part.MORNING -> listOf(early)
                part != null -> listOf(late)
                // (3 Uhr is said of the afternoon as well)
                uhr && hour >= 7 -> listOf(early, late)
                hour >= 7 -> listOf(early, late)
                else -> listOf(late, early)
            }
        }

        companion object {
            /** of the four groups of TIME, from the `i`th on */
            fun of(m: MatchResult, i: Int): Clock {
                val (h, min, end) = listOf(m.groupValues[i], m.groupValues[i + 1] + m.groupValues[i + 2], m.groupValues[i + 3])
                val zero = h.length == 2 && h.startsWith('0')
                return Clock(h.toInt(), min.toIntOrNull() ?: 0, half(end), end.startsWith("uhr", true) || end.equals("h", true) || zero, min.isNotEmpty()).let { if (zero) it.copy(half = it.half ?: "am".takeIf { _ -> h != "00" }) else it }
            }
        }
    }

    companion object {
        const val TAKEN = '\u0001'
        const val PLAIN = '\u0002'
        const val ON = "(?:on|am|vom|den)"
        const val AT = "(?:at|um|ab|gegen|around|from|@)"
        const val TO = "\\s?(?:-|–|—|\\bto\\b|\\bbis(?:\\szum)?\\b|\\buntil\\b|\\btill\\b|\\bthrough\\b|\\band\\b|\\bund\\b)\\s?"
        /** hour, minutes after a colon or before "Uhr" or "h", minutes after a dot, what comes after; a number that goes on is none */
        const val TIME = "(\\d{1,2})(?::(\\d{2})|\\.(\\d{2})(?=\\s?(?:uhr|h\\b|am\\b|pm\\b|a\\.m|p\\.m)|\\s?[-–—]|\\s\\D|$))?(?!\\.?\\d)(?:\\s?(uhr|h(?![\\p{L}\\p{N}])|am(?![\\p{L}\\p{N}])|pm(?![\\p{L}\\p{N}])|a\\.m\\.|p\\.m\\.))?"

        private val WEEKDAYS: Map<String, DayOfWeek> = buildMap {
            for ((day, names) in DayOfWeek.entries.zip(listOf(
                "monday mon montag", "tuesday tues tue dienstag", "wednesday wed mittwoch", "thursday thurs thur thu donnerstag", "friday fri freitag", "saturday sat samstag sonnabend", "sunday sun sonntag",
            ))) for (n in names.split(' ')) put(n, day)
        }
        private val SHORT = listOf("Mo", "Di", "Mi", "Do", "Fr", "Sa", "So").zip(DayOfWeek.entries).toMap()
        private val WEEKDAY = "(?:" + WEEKDAYS.keys.sortedByDescending { it.length }.joinToString("|") + "|(?-i:Mo|Di|Mi|Do|Fr|Sa|So))"
        private val MONTHS = listOf(
            "january januar jänner jan", "february februar feb", "march märz maerz mar mär", "april apr", "may mai", "june juni jun", "july juli jul", "august aug",
            "september sept sep", "october oktober oct okt", "november nov", "december dezember dec dez",
        ).map { it.split(' ') }
        private val MONTH = "(?:" + MONTHS.flatten().sortedByDescending { it.length }.joinToString("|") + ")"
        private val NUMBERS = mapOf(
            "a" to 1L, "an" to 1L, "one" to 1L, "ein" to 1L, "eine" to 1L, "einem" to 1L, "einer" to 1L, "eins" to 1L, "two" to 2L, "zwei" to 2L, "three" to 3L, "drei" to 3L, "four" to 4L, "vier" to 4L,
            "five" to 5L, "fünf" to 5L, "six" to 6L, "sechs" to 6L, "seven" to 7L, "sieben" to 7L, "eight" to 8L, "acht" to 8L, "nine" to 9L, "neun" to 9L, "ten" to 10L, "zehn" to 10L, "eleven" to 11L, "elf" to 11L, "twelve" to 12L, "zwölf" to 12L,
        )
        private val NUMBER = "(?:\\d{1,3}|" + NUMBERS.keys.sortedByDescending { it.length }.joinToString("|") + ")"
        private val HOUR_WORD = NUMBER
        /** what a number at the beginning counts, when it is no hour */
        private val MEASURE = Regex("^\\s+(?:x|km|kg|m|min|mins|minutes?|minuten?|h|hours?|stunden?|days?|tage?|weeks?|wochen?|years?|jahre?|people|personen|leute|%|€|euro)(?![\\p{L}\\p{N}])", RegexOption.IGNORE_CASE)
        /** a time follows, or something read already */
        private val CLOCK_NEXT = Regex("^[\\s,.]*(?:(?:at|um|ab|from|von)\\s+)?(?:\\d|[$TAKEN$PLAIN])", RegexOption.IGNORE_CASE)

        private val REPEATS = listOf(
            words("every\\sday|daily|jeden\\stag|täglich") to Repeat.DAILY,
            words("every\\s(?:two|2|other|second)\\sweeks?|biweekly|fortnightly|alle\\s(?:zwei|2)\\swochen|jede\\szweite\\swoche|zweiwöchentlich|14-tägig") to Repeat.TWO_WEEKS,
            words("every\\sweek|weekly|jede\\swoche|wöchentlich") to Repeat.WEEKLY,
            words("every\\smonth|monthly|jeden\\smonat|monatlich") to Repeat.MONTHLY,
            words("every\\syear|yearly|annually|jedes\\sjahr|jährlich") to Repeat.YEARLY,
        )

        fun words(pattern: String) = Regex("(?<![\\p{L}\\p{N}.:/-])(?:$pattern)(?![\\p{L}\\p{N}])", RegexOption.IGNORE_CASE)
        fun number(word: String): Long? = word.toLongOrNull() ?: NUMBERS[word.lowercase()]
        private fun half(end: String) = when (end.lowercase().take(1)) { "a" -> "am"; "p" -> "pm"; else -> null }
    }
}
