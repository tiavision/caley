package app.caley.core

import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.add
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import java.time.temporal.ChronoUnit

/**
 * A task as the form has it, a new one or one that exists; [body] is what the server is sent: of one that exists only what
 * was changed, since a time sent back unchanged would take the phone's zone (the web's `taskBody`, src/lib/tasks.ts).
 */
data class TaskDraft(
    val title: String = "",
    val notes: String = "",
    val due: LocalDate? = null,
    val dueTime: LocalTime? = null,
    val start: LocalDate? = null,
    val startTime: LocalTime? = null,
    val priority: Priority = Priority.NONE,
    val percent: Int = 0,
    /** an RRULE's value */
    val rule: String? = null,
    val tags: List<String> = emptyList(),
    /** the UID of the task it is a part of */
    val parent: String? = null,
    /** where a new one goes, or an existing one is moved to; null for one that stays */
    val list: Calendar? = null,
    val url: String? = null,
    val task: Task? = null,
) {
    val ready get() = title.isNotBlank() && (task != null || list != null)
    /** the server repeats a task from its date: that cannot go while the rule stays */
    val needsDay get() = rule != null && start == null

    fun dueOn(day: LocalDate?) = copy(due = day, dueTime = dueTime.takeIf { day != null })
    fun startOn(day: LocalDate?) = copy(start = day, startTime = startTime.takeIf { day != null })
    /** One without a date begins to repeat today. */
    fun repeat(rule: String?, today: LocalDate) = copy(rule = rule, due = due ?: today.takeIf { rule != null && start == null })
    /** Another list has other tasks it could be a part of. */
    fun into(list: Calendar) = copy(list = list, parent = parent.takeIf { list.key == (this.list?.key ?: task?.let { "${it.account}|${it.list}" }) })

    /** Null when nothing was changed. */
    fun body(zone: ZoneId): JsonObject? {
        val o = task?.let { of(it) }
        val moved = list?.takeIf { task == null || it.key != "${task.account}|${task.list}" }
        val changes = buildJsonObject {
            if (moved != null) put("calendar_href", moved.href)
            if (title.trim() != o?.title) put("summary", title.trim())
            if (notes != (o?.notes ?: "")) put("description", notes)
            if (due != o?.due || dueTime != o?.dueTime) put("due", time(due, dueTime, task?.due, zone))
            if (start != o?.start || startTime != o?.startTime) put("dtstart", time(start, startTime, task?.dtstart, zone))
            if (priority != (o?.priority ?: Priority.NONE)) put("priority", priority.value)
            if (percent != (o?.percent ?: 0)) put("percent", percent)
            if (rule != o?.rule) put("rrule", rule?.let { JsonPrimitive(it) } ?: JsonNull)
            if (tags != (o?.tags ?: emptyList<String>())) putJsonArray("categories") { tags.forEach { add(it) } }
            if (parent != o?.parent) put("parent_uid", parent?.let { JsonPrimitive(it) } ?: JsonNull)
            if (task == null && url != null) put("url", url)
        }
        if (changes.isEmpty()) return null
        return JsonObject(changes + ("account_id" to JsonPrimitive(task?.account ?: list!!.account)) + if (task != null) mapOf("href" to JsonPrimitive(task.href)) else emptyMap())
    }

    // (a changed time keeps the zone it had: a floating one stays floating)
    private fun time(day: LocalDate?, time: LocalTime?, before: TaskTime?, zone: ZoneId) = if (day == null) JsonNull else buildJsonObject { taskTime(day, time, before, zone).let { put("date", it.date); put("time", it.time?.let { t -> JsonPrimitive(t) } ?: JsonNull); put("tz", it.tz?.let { z -> JsonPrimitive(z) } ?: JsonNull) } }
    private fun taskTime(day: LocalDate, time: LocalTime?, before: TaskTime?, zone: ZoneId) = TaskTime("$day", time?.let { "%02d:%02d".format(java.util.Locale.ROOT, it.hour, it.minute) }, if (time == null) null else if (before?.time != null) before.tz else zone.id)

    /** The task as the phone shows it until the server has answered. */
    fun applied(zone: ZoneId, today: LocalDate): Task {
        val task = task!!
        val day = due ?: start
        return task.copy(
            summary = title.trim(), description = notes, due = due?.let { taskTime(it, dueTime, task.due, zone) }, dtstart = start?.let { taskTime(it, startTime, task.dtstart, zone) },
            priority = if (priority == Priority.of(task.priority)) task.priority else priority.value, percent = percent, rrule = rule,
            repeats = if (rule == task.rrule) task.repeats else rule?.let { ruleOf(it).freq.lowercase() }, categories = tags, parent = parent,
            daysLate = if (day == null) 0 else maxOf(0, ChronoUnit.DAYS.between(day, today).toInt()),
            list = list?.href ?: task.list, listName = list?.name ?: task.listName, color = list?.color ?: task.color,
        )
    }

    companion object {
        fun of(t: Task) = TaskDraft(
            t.summary, t.description, t.due?.day, t.due?.clock, t.dtstart?.day, t.dtstart?.clock, Priority.of(t.priority), t.percent, t.rrule, t.categories, t.parent?.ifEmpty { null }, task = t,
        )

        fun tags(text: String) = text.split(',').map { it.trim() }.filter { it.isNotEmpty() }.distinct()
        /** the plain rules the form offers; any other is shown and kept */
        val RULES = listOf("FREQ=DAILY", "FREQ=WEEKLY", "FREQ=MONTHLY", "FREQ=YEARLY")
    }
}

private val TaskTime.day get() = runCatching { LocalDate.parse(date) }.getOrNull()
private val TaskTime.clock get() = time?.let { runCatching { LocalTime.parse(it.take(5)) }.getOrNull() }

/** iCalendar's priorities as Caley knows them, and what each is written as. */
enum class Priority(val value: Int) {
    NONE(0), LOW(9), MEDIUM(5), HIGH(1);
    companion object { fun of(n: Int) = when (n) { in 1..4 -> HIGH; 5 -> MEDIUM; in 6..9 -> LOW; else -> NONE } }
}

/** What an RRULE says, as far as it can be said in words. */
fun ruleOf(text: String): Rule {
    val parts = text.trim().removePrefix("RRULE:").split(';').associate { it.substringBefore('=').trim().uppercase() to it.substringAfter('=', "").trim() }
    fun numbers(name: String) = parts[name]?.split(',')?.mapNotNull { it.trim().toIntOrNull() }.orEmpty()
    val until = parts["UNTIL"]?.let { u -> runCatching { LocalDate.parse(u.take(8), java.time.format.DateTimeFormatter.BASIC_ISO_DATE) }.getOrNull() }
    return Rule(
        parts["FREQ"].orEmpty().uppercase(), parts["INTERVAL"]?.toIntOrNull() ?: 1, until?.toString(), parts["COUNT"]?.toIntOrNull(),
        parts["BYDAY"]?.split(',')?.map { it.trim().uppercase() }?.filter { it.isNotEmpty() }.orEmpty(), numbers("BYMONTHDAY"), numbers("BYMONTH"), numbers("BYSETPOS"),
    )
}

/** The tasks one may be a part of: the open ones of its list, but for itself and what is below it. */
fun List<Task>.parentsFor(task: Task?, list: Calendar): List<Task> {
    val below = hashSetOf<String>()
    if (task != null) { below += task.uid; while (true) if (!below.addAll(filter { it.parent in below }.map { it.uid })) break }
    return filter { "${it.account}|${it.list}" == list.key && it.uid !in below && !it.isDone && it.status != "cancelled" }
}
