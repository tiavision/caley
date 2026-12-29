package app.caley.ui

import android.text.format.Formatter
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DatePickerDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TimePicker
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.caley.Caley
import app.caley.R
import app.caley.SignedIn
import app.caley.Topic
import app.caley.core.Attachment
import app.caley.core.Calendar
import app.caley.core.Event
import app.caley.core.Fetched
import app.caley.core.HttpError
import app.caley.core.Mail
import app.caley.core.MailContent
import app.caley.core.MailRef
import app.caley.core.Markdown
import app.caley.core.NewEvent
import app.caley.core.OutgoingMail
import app.caley.core.Page
import app.caley.core.SignedOut
import app.caley.core.Target
import app.caley.core.Task
import app.caley.core.WikiFiles
import app.caley.core.above
import app.caley.core.below
import app.caley.core.end
import app.caley.core.isSealed
import app.caley.core.isTemplate
import app.caley.core.plainInMarkdown
import app.caley.core.start
import app.caley.core.templates
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import java.io.IOException
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.ZoneOffset

@Composable fun Overs(over: Over, close: () -> Unit) {
    when (over) {
        Over.NewAny -> NewAny(close)
        is Over.NewTask -> NewTaskSheet(over, close)
        is Over.NewEvent -> NewEventSheet(over, close)
        is Over.NewPage -> NewPageSheet(over, close)
        is Over.TurnInto -> TurnInto(over.mail, over.content, close)
        is Over.ToWiki -> ToWiki(over.mail, over.content, close)
        is Over.AnotherDay -> AnotherDay(over.task, close)
        is Over.OneTask -> TaskSheet(over.task, close)
        is Over.OneEvent -> EventSheet(over.event, close)
        is Over.Place -> PlaceSheet(over, close)
    }
}

/** Asks the server for something that is not kept in line; says so when it does not work. */
fun ask(caley: Caley, scope: CoroutineScope, done: () -> Unit = {}, block: suspend () -> Unit) = scope.launch {
    try {
        block()
    } catch (_: IOException) {
        caley.say(R.string.needs_connection)
    } catch (_: HttpError) {
        caley.say(R.string.server_trouble)
    } catch (_: SignedOut) {
        caley.signedIn.value = SignedIn.AGAIN
    }
    done()
}

@Composable private fun NewAny(close: () -> Unit) {
    val nav = LocalNav.current
    val caley = LocalCaley.current
    Sheet(stringResource(R.string.new_any), close = close) {
        SheetOption(Icons.Tasks, stringResource(R.string.task)) { nav.over = Over.NewTask() }
        SheetOption(Icons.Calendar, stringResource(R.string.event)) { nav.over = Over.NewEvent() }
        SheetOption(Icons.Compose, stringResource(R.string.message)) { close(); nav.write(app.caley.Writing(OutgoingMail(identity = defaultIdentity(caley, null)))) }
        SheetOption(Icons.Wiki, stringResource(R.string.wiki_page)) { nav.over = Over.NewPage() }
    }
}

// ── From a mail ──────────────────────────────────────────────────────────────

@Composable private fun TurnInto(mail: Mail, content: MailContent?, close: () -> Unit) {
    val nav = LocalNav.current
    val server = LocalCaley.current.client.server
    val subject = mail.subject.orEmpty()
    val head = mailHead(mail)
    Sheet(stringResource(R.string.turn_into), subject, close) {
        SheetOption(Icons.Tasks, stringResource(R.string.task), stringResource(R.string.turn_task_text)) {
            nav.over = Over.NewTask(subject, LocalDate.now().plusDays(1), mail.messageId?.let { Target.mailUrl(server, it) }, head, subject)
        }
        SheetOption(Icons.Calendar, stringResource(R.string.event), stringResource(R.string.turn_event_text)) {
            nav.over = Over.NewEvent(subject, LocalDate.now().plusDays(1), LocalTime.of(10, 0), listOfNotNull(head, mail.messageId?.let { Target.mailUrl(server, it) }).joinToString("\n"), subject)
        }
        SheetOption(Icons.Wiki, stringResource(R.string.wiki_page), stringResource(R.string.turn_page_text)) { nav.over = Over.ToWiki(mail, content) }
    }
}

@Composable private fun mailHead(m: Mail) = listOfNotNull(m.from?.let { stringResource(R.string.from) + ": " + it }, m.sentAt?.let { stringResource(R.string.date) + ": " + fullTime(it) }).joinToString("\n")

private fun blocks(vararg parts: String) = parts.filter { it.isNotBlank() }.joinToString("\n\n") { it.trimEnd('\n') }

/** what a page gets of a mail: where it is, who wrote it and when; and its text */
private fun aboutMail(m: Mail, head: String) = blocks(m.messageId?.let { "[${plainInMarkdown(m.subject.orEmpty().ifBlank { "…" })}](${Target.mailLink(it)})" }.orEmpty(), Markdown.ofText(head))
private fun textOf(content: MailContent?) = content?.takeIf { !it.closed }?.text?.let { Markdown.ofText(it) }.orEmpty()

/** Puts a mail's attachments into a wiki: their Markdown, and the names of those that could not be added. */
private suspend fun addFiles(caley: Caley, space: String, mail: MailRef, files: List<Attachment>): Pair<String, List<String>> {
    val failed = mutableListOf<String>()
    val added = files.mapNotNull { a ->
        try {
            val bytes = caley.client.get(caley.repo.attachmentUrl(mail, a.filename))!!.first
            WikiFiles.typeOf(bytes)?.let { WikiFiles.markdown(a.filename, caley.repo.upload(space, a.filename, it, bytes)) }
        } catch (_: IOException) { null } catch (_: HttpError) { null } ?: null.also { failed += a.filename }
    }
    return blocks(*added.toTypedArray()) to failed
}

@Composable private fun ToWiki(listed: Mail, read: MailContent?, close: () -> Unit) {
    val caley = LocalCaley.current
    // (from a list neither the attachments nor the text are known yet)
    val loaded = load(caley.repo.mail(listed.ref))
    val mail = loaded.value ?: listed
    var looked by remember { mutableStateOf(read != null) }
    val content by produceState(read) {
        if (value == null) value = try { caley.repo.content(listed.ref) } catch (_: IOException) { null } catch (_: HttpError) { null } catch (_: SignedOut) { null }
        looked = true
    }
    val ready = looked && (loaded.value != null || loaded.looked)
    // an encrypted mail's text and files stay out of what the server can read
    val files = if (content?.closed != false) emptyList() else mail.attachments.filter { WikiFiles.takes(it.filename, it.contentType, it.size) }
    val chosen = remember { mutableStateMapOf<String, Boolean>() }
    // (a signature's logo is not chosen)
    fun isChosen(a: Attachment) = chosen[a.filename] ?: (a.contentId?.trim('<', '>') !in content?.contentIds.orEmpty())
    val nav = LocalNav.current
    val head = mailHead(mail)
    val subject = mail.subject.orEmpty()
    var q by rememberSaveable { mutableStateOf("") }
    val spaces = load(caley.repo.spaces).value?.items.orEmpty().filter { it.writable }
    val trees = load(spaces.map { caley.repo.tree(it.param) })
    Sheet(stringResource(R.string.add_to_wiki), subject, close) {
        if (!ready) { LinearProgressIndicator(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 20.dp)); return@Sheet }
        if (content == null) Note(Icons.Offline, stringResource(R.string.without_mail_text))
        else if (content?.closed == true) Note(Icons.Lock, stringResource(R.string.without_secret_text))
        if (files.isNotEmpty()) Head(stringResource(R.string.attachments))
        for (a in files) Row(
            Modifier.fillMaxWidth().toggleable(isChosen(a), role = Role.Checkbox) { chosen[a.filename] = it }.heightIn(min = 48.dp).padding(horizontal = 22.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
        ) {
            Checkbox(isChosen(a), null)
            Text(a.filename, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            Text(Formatter.formatShortFileSize(LocalContext.current, a.size), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        SheetOption(Icons.Plus, stringResource(R.string.new_page), if (textOf(content).isEmpty()) "" else stringResource(R.string.with_mail_text)) {
            nav.over = Over.NewPage(subject, start = aboutMail(mail, head), from = subject, rest = textOf(content), files = files.filter(::isChosen), mail = mail.ref)
        }
        OutlinedTextField(q, { q = it }, Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp), label = { Text(stringResource(R.string.or_to_page)) }, singleLine = true)
        val found = spaces.flatMap { s -> trees[caley.repo.tree(s.param)]?.let { t -> t.items.filter { !t.isTemplate(it.id) } }.orEmpty().map { s to it } }.filter { q.isNotBlank() && it.second.title.contains(q.trim(), ignoreCase = true) }.take(8)
        for ((space, node) in found) SheetOption(Icons.Wiki, node.title, space.name.ifBlank { stringResource(R.string.my_wiki) }) {
            close()
            ask(caley, caley.scope) {
                val (links, failed) = addFiles(caley, space.param, mail.ref, files.filter(::isChosen))
                // over the page as it is now
                val query = caley.repo.page(space.param, node.id)
                val fetched = caley.offline.refresh(query)
                if (fetched == app.caley.core.Fetched.Offline) throw IOException()
                val page = caley.offline.kept(query) ?: throw IOException()
                caley.repo.savePage(space.param, page, page.data.title, page.data.body.trimEnd() + "\n\n## ${plainInMarkdown(subject)}\n\n" + blocks(aboutMail(mail, head), textOf(content), links) + "\n")
                caley.offline.refresh(query)
                if (failed.isEmpty()) caley.say(R.string.added_to, node.title) else caley.say(R.string.added_without, node.title, failed.joinToString())
            }
        }
    }
}

// ── Tasks ────────────────────────────────────────────────────────────────────

fun Calendar.takesTasks() = isActive && hasTasks && !readOnly
fun Calendar.takesEvents() = isActive && hasEvents && !readOnly

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun Days(day: LocalDate?, none: Boolean, pick: (LocalDate?) -> Unit) {
    var choosing by remember { mutableStateOf(false) }
    val today = LocalDate.now()
    val offered = listOf(0L, 1L, 2L, 7L).map { today.plusDays(it) }
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        for (d in offered + listOfNotNull(day).filter { it !in offered }) FilterChip(day == d, { pick(d) }, { Text(dayName(d)) })
        if (none) FilterChip(day == null, { pick(null) }, { Text(stringResource(R.string.no_date)) })
        FilterChip(false, { choosing = true }, { Text(stringResource(R.string.other_day)) })
    }
    if (choosing) PickDay(day ?: today, { choosing = false }) { choosing = false; pick(it) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable fun PickDay(day: LocalDate, close: () -> Unit, pick: (LocalDate) -> Unit) {
    val state = rememberDatePickerState(day.atStartOfDay().toInstant(ZoneOffset.UTC).toEpochMilli())
    DatePickerDialog(close, { TextButton({ state.selectedDateMillis?.let { pick(Instant.ofEpochMilli(it).atZone(ZoneOffset.UTC).toLocalDate()) } }) { Text(stringResource(R.string.choose)) } }, dismissButton = { TextButton(close) { Text(stringResource(R.string.cancel)) } }) { DatePicker(state) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable private fun PickTime(time: LocalTime, close: () -> Unit, pick: (LocalTime) -> Unit) {
    val state = rememberTimePickerState(time.hour, time.minute, android.text.format.DateFormat.is24HourFormat(LocalContext.current))
    AlertDialog(close, { TextButton({ pick(LocalTime.of(state.hour, state.minute)) }) { Text(stringResource(R.string.choose)) } }, dismissButton = { TextButton(close) { Text(stringResource(R.string.cancel)) } }, text = { TimePicker(state) })
}

@Composable internal fun <T> Choices(all: List<T>, now: T?, name: (T) -> String, pick: (T) -> Unit) = Row(Modifier.horizontalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
    for (x in all) FilterChip(x == now, { pick(x) }, { Text(name(x)) })
}

@Composable private fun Title(value: String, label: Int, lines: Int = 1, change: (String) -> Unit) = OutlinedTextField(
    value, change, Modifier.fillMaxWidth().padding(horizontal = 22.dp).padding(top = 8.dp), label = { Text(stringResource(label)) }, minLines = lines, maxLines = if (lines == 1) 3 else 8,
    keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences),
)

@Composable private fun NewTaskSheet(o: Over.NewTask, close: () -> Unit) {
    val caley = LocalCaley.current
    val lists = load(caley.repo.calendars, Topic.EVENTS).value.orEmpty().filter { it.takesTasks() }
    var title by rememberSaveable { mutableStateOf(o.title) }
    var day by remember { mutableStateOf(o.day) }
    var chosen by rememberSaveable { mutableStateOf(caley.settings.taskList) }
    val list = lists.firstOrNull { it.key == chosen } ?: lists.firstOrNull { !it.shared } ?: lists.firstOrNull()
    Sheet(stringResource(R.string.new_task), if (o.from.isEmpty()) "" else stringResource(R.string.linked_to, o.from), close) {
        if (o.secret) Note(Icons.Warn, stringResource(R.string.task_unencrypted))
        Title(title, R.string.task) { title = it }
        Group(stringResource(R.string.due_label)) { Days(day, true) { day = it } }
        if (lists.size > 1) Group(stringResource(R.string.list_label)) { Choices(lists, list, { it.name }) { chosen = it.key; caley.settings.taskList = it.key } }
        SheetButton(stringResource(R.string.add_task), title.isNotBlank() && list != null) {
            close()
            // (goes in line without a connection)
            caley.scope.launch { caley.repo.addTask(list!!, title.trim(), day, o.notes, o.url); caley.say(R.string.task_added) }
        }
    }
}

@Composable private fun AnotherDay(t: Task, close: () -> Unit) {
    val caley = LocalCaley.current
    var choosing by remember { mutableStateOf(false) }
    val today = LocalDate.now()
    val set = { d: LocalDate -> close(); caley.scope.launch { caley.repo.setDay(t, d); caley.say(R.string.day_set) }; Unit }
    Sheet(stringResource(R.string.another_day), t.summary, close) {
        val weekend = today.with(java.time.temporal.TemporalAdjusters.next(java.time.DayOfWeek.SATURDAY))
        val week = today.with(java.time.temporal.TemporalAdjusters.next(java.time.DayOfWeek.MONDAY))
        for ((label, d) in listOf(R.string.today to today, R.string.tomorrow to today.plusDays(1), R.string.weekend to weekend, R.string.next_week to week)) SheetOption(Icons.Clock, stringResource(label), formatDay(d, "EEEEdMMMM")) { set(d) }
        SheetOption(Icons.Calendar, stringResource(R.string.other_day)) { choosing = true }
    }
    if (choosing) PickDay(t.day?.let { LocalDate.parse(it) } ?: today, { choosing = false }, set)
}

@Composable private fun TaskSheet(given: Task, close: () -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val t = load(caley.repo.tasks(), Topic.TASKS).value?.firstOrNull { it.key == given.key } ?: given
    val subs = load(caley.repo.tasks(done = true), Topic.TASKS).value.orEmpty().filter { it.parent == t.uid && it.account == t.account }
    val pages = load(caley.repo.linkedPages("task", t.uid)).value.orEmpty()
    var editing by rememberSaveable { mutableStateOf(false) }
    var title by rememberSaveable(t.summary) { mutableStateOf(t.summary) }
    var notes by rememberSaveable(t.description) { mutableStateOf(t.description) }
    if (editing) return Sheet(stringResource(R.string.edit_task), t.listName, close) {
        Title(title, R.string.task) { title = it }
        Title(notes, R.string.notes, 4) { notes = it }
        SheetButton(stringResource(R.string.save), title.isNotBlank()) { close(); caley.scope.launch { caley.repo.editTask(t, title.trim(), notes) } }
    }
    Sheet(t.summary, taskLine(t), close) {
        if (t.description.isNotBlank()) MarkdownView(t.description, Modifier.padding(horizontal = 22.dp, vertical = 8.dp), { close(); nav.link(it) })
        for (s in subs) Row(Modifier.fillMaxWidth().padding(start = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Ring(s.isDone, calendarColor(s.color), s.summary, !s.readOnly) { caley.scope.launch { caley.repo.tick(s, !s.isDone) } }
            Text(s.summary, textDecoration = if (s.isDone) TextDecoration.LineThrough else null)
        }
        // a mail, a page or a person the task was made from
        t.url?.let { url ->
            val target = Target.of(url, caley.client.server)
            val icon = when (target) { is Target.MailMessage, is Target.OpenMail -> Icons.Mail; is Target.WikiPage -> Icons.Wiki; is Target.Person -> Icons.Person; else -> Icons.Link }
            val label = when (target) { is Target.MailMessage, is Target.OpenMail -> stringResource(R.string.open_mail); is Target.WikiPage -> stringResource(R.string.open_page); is Target.Person -> stringResource(R.string.open_contact); else -> url }
            if (target != null) SheetOption(icon, label) { close(); nav.open(target) }
        }
        for (p in pages) SheetOption(Icons.Wiki, p.title, p.wiki) { close(); nav.page(p.space, p.id, p.title) }
        if (!t.readOnly) {
            if (!t.isDone) SheetOption(Icons.Clock, stringResource(R.string.another_day)) { nav.over = Over.AnotherDay(t) }
            SheetOption(Icons.Compose, stringResource(R.string.edit)) { editing = true }
            SheetOption(Icons.Trash, stringResource(R.string.delete)) { close(); caley.undoable(R.string.task_deleted) { caley.repo.deleteTask(t) } }
            SheetButton(stringResource(if (t.isDone) R.string.open_again else R.string.done)) { close(); caley.scope.launch { caley.repo.tick(t, !t.isDone) } }
        }
    }
}

// ── Events ───────────────────────────────────────────────────────────────────

@Composable private fun NewEventSheet(o: Over.NewEvent, close: () -> Unit) {
    val caley = LocalCaley.current
    val scope = rememberCoroutineScope()
    val calendars = load(caley.repo.calendars, Topic.EVENTS).value.orEmpty().filter { it.takesEvents() }
    var title by rememberSaveable { mutableStateOf(o.title) }
    var place by rememberSaveable { mutableStateOf("") }
    var allDay by rememberSaveable { mutableStateOf(false) }
    var chosen by rememberSaveable { mutableStateOf(caley.settings.calendar) }
    val calendar = calendars.firstOrNull { it.key == chosen } ?: calendars.firstOrNull { !it.shared } ?: calendars.firstOrNull()
    var start by remember { mutableStateOf(LocalDateTime.of(o.day, o.time ?: LocalTime.now().plusHours(1).withMinute(0).withSecond(0).withNano(0))) }
    var end by remember { mutableStateOf(start.plusHours(1)) }
    var picking by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    // the end goes with the start
    fun move(to: LocalDateTime) { val long = java.time.Duration.between(start, end); start = to; end = to.plus(long) }
    Sheet(stringResource(R.string.new_event), if (o.from.isEmpty()) "" else stringResource(R.string.from_thing, o.from), close) {
        Title(title, R.string.event) { title = it }
        Group(stringResource(R.string.day_label)) { Days(start.toLocalDate(), false) { d -> d?.let { move(LocalDateTime.of(it, start.toLocalTime())) } } }
        Row(Modifier.padding(horizontal = 22.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Text(stringResource(R.string.all_day), Modifier.weight(1f)); Switch(allDay, { allDay = it })
        }
        if (allDay) Row(Modifier.padding(horizontal = 22.dp), Arrangement.spacedBy(8.dp)) { FilterChip(false, { picking = "last" }, { Text(stringResource(R.string.until, dayName(end.toLocalDate()))) }) }
        else Row(Modifier.padding(horizontal = 22.dp), Arrangement.spacedBy(8.dp)) {
            FilterChip(true, { picking = "start" }, { Text(clock(start.toLocalTime())) })
            FilterChip(true, { picking = "end" }, { Text(stringResource(R.string.until, clock(end.toLocalTime()) + if (end.toLocalDate() != start.toLocalDate()) ", " + dayName(end.toLocalDate()) else "")) })
        }
        Title(place, R.string.place) { place = it }
        if (calendars.size > 1) Group(stringResource(R.string.calendar)) { Choices(calendars, calendar, { it.name }) { chosen = it.key; caley.settings.calendar = it.key } }
        SheetButton(stringResource(R.string.add_event), title.isNotBlank() && calendar != null && !busy) {
            busy = true
            ask(caley, scope, { busy = false }) {
                caley.repo.addEvent(NewEvent(calendar!!, title.trim(), start, if (allDay && end.toLocalDate() < start.toLocalDate()) start else end, allDay, place.trim(), o.notes))
                caley.topics.emit(Topic.EVENTS)
                caley.say(R.string.event_added)
                close()
            }
        }
    }
    when (picking) {
        "start" -> PickTime(start.toLocalTime(), { picking = null }) { move(LocalDateTime.of(start.toLocalDate(), it)); picking = null }
        "end" -> PickTime(end.toLocalTime(), { picking = null }) { t -> end = LocalDateTime.of(start.toLocalDate(), t).let { if (it <= start) it.plusDays(1) else it }; picking = null }
        "last" -> PickDay(end.toLocalDate(), { picking = null }) { d -> end = LocalDateTime.of(maxOf(d, start.toLocalDate()), end.toLocalTime()); picking = null }
    }
}

@Composable fun eventTime(e: Event): String {
    val from = e.start.toLocalDate()
    // (an all-day event's last day, which the server names itself)
    val to = runCatching { LocalDate.parse(e.endDate) }.getOrDefault(from)
    return when {
        e.isAllDay -> if (to > from) "${dayName(from)} – ${dayName(to)}" else "${dayName(from)}, ${stringResource(R.string.all_day)}"
        to > from -> "${dayName(from)}, ${clock(e.start.toLocalTime())} – ${dayName(to)}, ${clock(e.end.toLocalTime())}"
        else -> "${dayName(from)}, ${clock(e.start.toLocalTime())} – ${clock(e.end.toLocalTime())}"
    }
}

@Composable private fun EventSheet(e: Event, close: () -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val pages = load(caley.repo.linkedPages("event", e.uid)).value.orEmpty()
    val calendar = load(caley.repo.calendars).value?.firstOrNull { it.account == e.account && it.href == e.calendar }
    val mapUrl = load(caley.repo.user).value?.mapUrl.orEmpty()
    var deleting by remember { mutableStateOf(false) }
    val title = e.summary.ifBlank { stringResource(R.string.untitled) }
    val notesTitle = stringResource(R.string.notes_on, title)
    Sheet(title, listOf(eventTime(e), calendar?.name.orEmpty()).filter { it.isNotBlank() }.joinToString("\n"), close) {
        if (e.location.isNotBlank()) SheetOption(Icons.Pin, e.location, stringResource(R.string.show_on_map)) {
            if (e.location.startsWith("http")) nav.browse(e.location) else Maps.show(nav, caley, e.location, mapUrl)
        }
        for (a in e.attendees) SheetOption(Icons.Person, a.cn.ifBlank { a.email }, stringResource(when (a.partstat.uppercase()) { "ACCEPTED" -> R.string.accepted; "DECLINED" -> R.string.declined; "TENTATIVE" -> R.string.tentative; else -> R.string.no_answer })) { close(); nav.person(a.email, a.cn.ifBlank { a.email }) }
        if (e.description.isNotBlank()) MarkdownView(e.description, Modifier.padding(horizontal = 22.dp, vertical = 10.dp), { close(); nav.link(it) })
        for (p in pages) SheetOption(Icons.Wiki, p.title, p.wiki) { close(); nav.page(p.space, p.id, p.title) }
        SheetOption(Icons.Plus, stringResource(R.string.take_notes), stringResource(R.string.take_notes_text)) {
            nav.over = Over.NewPage(notesTitle, start = "[${plainInMarkdown(title)}](${Target.eventLink(e)})", from = title, own = "- ")
        }
        if (!e.readOnly) {
            SheetOption(Icons.Compose, stringResource(R.string.edit), stringResource(R.string.in_browser)) { nav.browse(caley.client.url("/calendar/", "uid" to e.uid, "on" to e.startDate).toString()) }
            SheetOption(Icons.Trash, stringResource(R.string.delete)) { if (e.isRecurring) deleting = true else { close(); caley.undoable(R.string.event_deleted) { caley.repo.deleteEvent(e, false) } } }
        }
    }
    if (deleting) AlertDialog(
        { deleting = false }, title = { Text(stringResource(R.string.delete_series_title)) }, text = { Text(stringResource(R.string.delete_series_text)) },
        confirmButton = { TextButton({ close(); caley.undoable(R.string.event_deleted) { caley.repo.deleteEvent(e, false) } }) { Text(stringResource(R.string.only_this)) } },
        dismissButton = { TextButton({ close(); caley.undoable(R.string.event_deleted) { caley.repo.deleteEvent(e, true) } }) { Text(stringResource(R.string.whole_series), color = MaterialTheme.colorScheme.error) } },
    )
}

object Maps {
    /** in the phone's map app, else in the browser at the address the server is set up with */
    fun show(nav: Nav, caley: Caley, place: String, url: String) {
        if (!nav.map(place)) if (url.contains("{q}")) nav.browse(url.replace("{q}", android.net.Uri.encode(place))) else caley.say(R.string.no_app)
    }
}

// ── Wiki ─────────────────────────────────────────────────────────────────────

@Composable private fun NewPageSheet(o: Over.NewPage, close: () -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    // an encrypted wiki gets pages from itself only: what comes from a mail or an event goes to a readable one, as on the web
    val within = o.space?.takeIf(::isSealed)
    val spaces = if (within == null) load(caley.repo.spaces).value?.items.orEmpty().filter { it.writable }
        else load(caley.repo.sealedSpaces).value.orEmpty().map { it.asSpace() }.filter { it.param == within }
    var title by rememberSaveable { mutableStateOf(o.title) }
    var space by rememberSaveable { mutableStateOf(o.space ?: caley.settings.space.takeUnless(::isSealed).orEmpty()) }
    var parent by rememberSaveable { mutableStateOf(o.parent) }
    var busy by remember { mutableStateOf(false) }
    LaunchedEffect(spaces) { if (spaces.isNotEmpty() && spaces.none { it.param == space }) { space = spaces.first().param; parent = null } }
    val tree = load(caley.repo.tree(space)).value
    // pages beside each other have addresses of their own, made from their titles
    var taken by remember { mutableStateOf(false) }
    var template by rememberSaveable(space) { mutableStateOf<String?>(null) }
    val templates = tree?.templates().orEmpty()
    val mine = stringResource(R.string.my_wiki)
    Sheet(stringResource(R.string.new_page), if (o.from.isEmpty()) "" else stringResource(R.string.linked_to, o.from), close) {
        Title(title, R.string.title) { title = it; taken = false }
        if (taken) Text(stringResource(R.string.title_taken), Modifier.padding(horizontal = 22.dp).semantics { liveRegion = LiveRegionMode.Polite }, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
        if (spaces.size > 1) Group(stringResource(R.string.wiki)) { Choices(spaces, spaces.firstOrNull { it.param == space }, { if (it.personal) mine else it.name }) { space = it.param; parent = null; taken = false } }
        Group(stringResource(R.string.below)) {
            // the chosen one, what is above it, then the top pages and those with pages below
            val top = tree?.items.orEmpty().filter { n -> n.parent == null || n.id == parent || tree!!.below(n.id).isNotEmpty() }
            Choices(listOf(null) + top.sortedByDescending { it.id == parent }, top.firstOrNull { it.id == parent }, { it?.title ?: mine.takeIf { space.isEmpty() } ?: spaces.firstOrNull { s -> s.param == space }?.name.orEmpty() }) { parent = it?.id; taken = false }
        }
        if (templates.isNotEmpty()) Group(stringResource(R.string.template)) { val none = stringResource(R.string.template_none); Choices(listOf(null) + templates, templates.firstOrNull { it.id == template }, { it?.title ?: none }) { template = it?.id } }
        if (o.files.isNotEmpty()) Group(stringResource(R.string.attachments)) { Text(o.files.joinToString { it.filename }) }
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth().padding(horizontal = 22.dp).padding(top = 16.dp))
        SheetButton(stringResource(R.string.add_page), title.isNotBlank() && !busy && spaces.isNotEmpty()) {
            if (tree?.below(parent).orEmpty().any { it.title.trim().equals(title.trim(), ignoreCase = true) } && within == null) { taken = true; return@SheetButton }
            busy = true
            ask(caley, scope, { busy = false }) {
                val pattern = templates.firstOrNull { it.id == template }?.let { t ->
                    val q = caley.repo.page(space, t.id)
                    if (caley.offline.refresh(q) == Fetched.Offline) throw IOException()
                    (caley.offline.kept(q) ?: throw IOException()).data.body
                }.orEmpty()
                val (links, failed) = if (o.mail == null) "" to emptyList() else addFiles(caley, space, o.mail, o.files)
                val before = blocks(o.start, pattern, o.rest, links)
                val page: Page = try { caley.repo.addPage(space, parent, title.trim(), if (pattern.isBlank() && o.own.isNotEmpty()) blocks(o.start) + "\n\n" + o.own else if (before.isEmpty()) "" else before + "\n\n") } catch (e: HttpError) {
                    if (e.status != 422 || "taken" !in e.detail) throw e
                    taken = true
                    return@ask
                }
                if (failed.isNotEmpty()) caley.say(R.string.files_failed, failed.joinToString())
                caley.offline.refresh(caley.repo.tree(space))
                close()
                nav.page(space, page.id, page.data.title)
                nav.controller.navigate(EditRoute(space, page.id))
            }
        }
    }
}

/** Where a page is: what is above it and what lies beside it. */
@Composable private fun PlaceSheet(o: Over.Place, close: () -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val tree = load(caley.repo.tree(o.space)).value ?: return
    val up = tree.above(o.id)
    val node = tree.items.firstOrNull { it.id == o.id }
    Sheet(stringResource(R.string.where_is), close = close) {
        SheetOption(Icons.Wiki, stringResource(R.string.all_pages)) { close(); caley.settings.space = o.space; nav.tab(WikiRoute) }
        up.forEachIndexed { i, n -> SheetOption(Icons.Wiki, n.title, indent = i + 1) { close(); nav.page(o.space, n.id, n.title) } }
        for (n in tree.below(node?.parent)) SheetOption(Icons.Wiki, n.title, if (n.id == o.id) stringResource(R.string.you_are_here) else "", indent = up.size + 1, on = n.id == o.id) { close(); if (n.id != o.id) nav.page(o.space, n.id, n.title) }
    }
}
