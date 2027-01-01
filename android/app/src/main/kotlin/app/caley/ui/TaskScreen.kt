package app.caley.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.caley.Caley
import app.caley.R
import app.caley.Topic
import app.caley.core.Calendar
import app.caley.core.Priority
import app.caley.core.Task
import app.caley.core.TaskDraft
import app.caley.core.parentsFor
import app.caley.core.ruleOf
import kotlinx.coroutines.launch
import java.time.LocalDate
import java.time.LocalTime

/** What the task form begins with and holds. */
class TaskForm(private val first: TaskDraft, /** what it is made from, and whether that is encrypted */ val from: String = "", val secret: Boolean = false) {
    var draft by mutableStateOf(first)
    /** something was typed or chosen in it; one made from a mail or a page has its title already */
    val touched get() = draft != first
    val edited get() = touched || (first.task == null && draft.title.isNotBlank())
}

/** The lists it can be in, and the one it is in: of a new one the list used last, unless one is chosen. */
@Composable private fun lists(form: TaskForm): Pair<List<Calendar>, Calendar?> {
    val caley = LocalCaley.current
    val task = form.draft.task
    // (a task stays in its account)
    val all = load(caley.repo.calendars, Topic.EVENTS).value.orEmpty().filter { it.takesTasks() && (task == null || it.account == task.account) }
    val now = form.draft.list?.key ?: task?.let { "${it.account}|${it.list}" } ?: caley.settings.taskList
    return all to (all.firstOrNull { it.key == now } ?: if (task != null) null else all.firstOrNull { !it.shared } ?: all.firstOrNull())
}

private fun save(caley: Caley, form: TaskForm, list: Calendar?) {
    val d = form.draft.let { if (it.task == null) it.copy(list = list) else it }
    // (goes in line without a connection)
    caley.scope.launch { caley.repo.saveTask(d); caley.say(if (d.task == null) R.string.task_added else R.string.task_saved) }
}

@Composable private fun ListChoice(form: TaskForm, all: List<Calendar>, now: Calendar?) {
    val caley = LocalCaley.current
    if (all.size > 1) Group(stringResource(R.string.list_label)) { Choices(all, now, { it.name }) { form.draft = form.draft.into(it); if (form.draft.task == null) caley.settings.taskList = it.key } }
}

@Composable private fun PriorityChoice(form: TaskForm) = Group(stringResource(R.string.priority)) {
    val names = mapOf(Priority.NONE to stringResource(R.string.priority_none), Priority.LOW to stringResource(R.string.priority_low), Priority.MEDIUM to stringResource(R.string.priority_medium), Priority.HIGH to stringResource(R.string.priority_high))
    Choices(Priority.entries, form.draft.priority, { names.getValue(it) }) { form.draft = form.draft.copy(priority = it) }
}

// ── A new one, quickly ───────────────────────────────────────────────────────

@Composable fun NewTaskSheet(o: Over.NewTask, close: () -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val form = remember { TaskForm(TaskDraft(o.title, o.notes, o.day, url = o.url, parent = o.parent?.uid), o.from, o.secret) }
    val d = form.draft
    val (all, own) = lists(form)
    // a part of a task is in its list
    val list = if (o.parent == null) own else all.firstOrNull { it.key == "${o.parent.account}|${o.parent.list}" }
    Sheet(stringResource(if (o.parent == null) R.string.new_task else R.string.new_subtask), if (o.from.isEmpty()) o.parent?.summary.orEmpty() else stringResource(R.string.linked_to, o.from), close, stays = true, unsaved = form.touched) {
        if (o.secret) Note(Icons.Warn, stringResource(R.string.task_unencrypted))
        Title(d.title, R.string.task) { form.draft = form.draft.copy(title = it) }
        Due(form)
        if (o.parent == null) ListChoice(form, all, list)
        SheetButton(stringResource(R.string.add_task), d.title.isNotBlank() && list != null) { close(); save(caley, form, list) }
        TextButton({ close(); form.draft = form.draft.copy(list = list); nav.task(form) }, Modifier.fillMaxWidth().padding(horizontal = 22.dp).padding(top = 4.dp).heightIn(min = 48.dp)) { Text(stringResource(R.string.more_options)) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun Due(form: TaskForm) = Group(stringResource(R.string.due_label)) {
    val d = form.draft
    Column {
        Days(d.due, !d.needsDay) { form.draft = form.draft.dueOn(it) }
        if (d.due != null) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) { AtTime(d.dueTime) { form.draft = form.draft.copy(dueTime = it) } }
    }
}

/** A time of the day, or none. */
@Composable private fun AtTime(time: LocalTime?, set: (LocalTime?) -> Unit) {
    var open by remember { mutableStateOf(false) }
    FilterChip(time == null, { set(null) }, { Text(stringResource(R.string.no_time)) })
    FilterChip(time != null, { open = true }, { Text(time?.let { clock(it) } ?: stringResource(R.string.pick_time)) })
    if (open) PickTime(time ?: LocalTime.now().plusHours(1).withMinute(0), { open = false }) { open = false; set(it) }
}

// ── The whole form ───────────────────────────────────────────────────────────

@OptIn(ExperimentalLayoutApi::class)
@Composable fun TaskScreen() {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val form = remember { nav.task }
    // (the app was gone in the meantime)
    if (form == null) { LaunchedEffect(Unit) { nav.back() }; return }
    val d = form.draft
    val (all, list) = lists(form)
    val tasks = load(caley.repo.tasks(), Topic.TASKS).value.orEmpty()
    val ready = d.copy(list = list).ready
    var leaving by remember { mutableStateOf(false) }
    val done = { save(caley, form, list); nav.back() }
    BackHandler(form.edited) { leaving = true }
    Column(Modifier.fillMaxSize().imePadding()) {
        TopBar(stringResource(if (d.task == null) R.string.new_task else R.string.edit_task), back = { if (form.edited) leaving = true else nav.back() }, closes = true) {
            TextButton(done, enabled = ready && form.edited) { Text(stringResource(R.string.save)) }
        }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).navigationBarsPadding().padding(bottom = 24.dp)) {
            if (form.secret) Note(Icons.Warn, stringResource(R.string.task_unencrypted))
            Title(d.title, R.string.task) { form.draft = form.draft.copy(title = it) }
            Title(d.notes, R.string.notes, 3) { form.draft = form.draft.copy(notes = it) }
            Due(form)
            // (the server's rule: at the time it is due, else in the morning; not where another app set when)
            if (d.due != null && d.task?.hasAlarm != true && caley.settings.notifications) Text(
                stringResource(R.string.task_reminds, clock(d.dueTime ?: LocalTime.of(9, 0))), Modifier.padding(horizontal = 22.dp, vertical = 4.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            TaskRepeats(form)
            PriorityChoice(form)
            ListChoice(form, all, list)
            Tags(form, tasks)
            if (list != null) Parent(form, tasks.parentsFor(d.task, list))
            Group(stringResource(R.string.starts_label)) {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    var open by remember { mutableStateOf(false) }
                    // (a series whose tasks only start has its days from there)
                    if (d.rule == null || d.due != null) FilterChip(d.start == null, { form.draft = form.draft.startOn(null) }, { Text(stringResource(R.string.no_date)) })
                    FilterChip(d.start != null, { open = true }, { Text(d.start?.let { dayName(it) } ?: stringResource(R.string.other_day)) })
                    if (d.start != null) AtTime(d.startTime) { form.draft = form.draft.copy(startTime = it) }
                    if (open) PickDay(d.start ?: LocalDate.now(), { open = false }) { open = false; form.draft = form.draft.startOn(it) }
                }
            }
            Group(stringResource(R.string.progress, d.percent)) {
                val label = stringResource(R.string.progress, d.percent)
                Slider(d.percent.toFloat(), { form.draft = form.draft.copy(percent = Math.round(it / 10) * 10) }, Modifier.semantics { contentDescription = label }, valueRange = 0f..100f, steps = 9)
            }
        }
    }
    if (leaving) LeaveForm(stringResource(R.string.task_leave), ready, { leaving = false }, { leaving = false; nav.back() }) { leaving = false; done() }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun TaskRepeats(form: TaskForm) = Group(stringResource(R.string.repeats)) {
    val d = form.draft
    // one the form does not offer is there as long as the form is
    val own = remember { d.rule.takeIf { it != null && it.uppercase() !in TaskDraft.RULES } }
    fun set(rule: String?) { form.draft = form.draft.repeat(rule, LocalDate.now()) }
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        FilterChip(d.rule == null, { set(null) }, { Text(stringResource(R.string.repeat_none)) })
        if (own != null) FilterChip(d.rule == own, { set(own) }, { Text(ruleText(own, d.due ?: d.start)) })
        for ((rule, name) in TaskDraft.RULES.zip(listOf(R.string.repeat_daily, R.string.repeat_weekly, R.string.repeat_monthly, R.string.repeat_yearly))) FilterChip(d.rule?.uppercase() == rule, { set(rule) }, { Text(stringResource(name)) })
    }
}

@Composable fun ruleText(rule: String, day: LocalDate?) = repeatText(ruleOf(rule), day ?: LocalDate.now())

/** Tags are written, or taken from those the other tasks have. */
@OptIn(ExperimentalLayoutApi::class)
@Composable private fun Tags(form: TaskForm, tasks: List<Task>) {
    val d = form.draft
    var text by remember { mutableStateOf(d.tags.joinToString(", ")) }
    val known = remember(tasks) { tasks.flatMap { it.categories }.groupingBy { it }.eachCount().entries.sortedByDescending { it.value }.map { it.key }.take(12) }
    fun set(new: String) { text = new; form.draft = form.draft.copy(tags = TaskDraft.tags(new)) }
    OutlinedTextField(text, ::set, Modifier.fillMaxWidth().padding(horizontal = 22.dp).padding(top = 16.dp), label = { Text(stringResource(R.string.tags)) }, supportingText = { Text(stringResource(R.string.tags_text)) }, singleLine = true)
    if (known.isNotEmpty()) FlowRow(Modifier.padding(horizontal = 22.dp), Arrangement.spacedBy(8.dp)) {
        for (t in known) FilterChip(t in d.tags, { set((if (t in d.tags) d.tags - t else d.tags + t).joinToString(", ")) }, { Text(t) })
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun Parent(form: TaskForm, offered: List<Task>) {
    val now = form.draft.parent
    if (offered.isEmpty() && now == null) return
    var open by remember { mutableStateOf(false) }
    Group(stringResource(R.string.part_of)) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterChip(now == null, { form.draft = form.draft.copy(parent = null) }, { Text(stringResource(R.string.no_parent)) })
            FilterChip(now != null, { open = true }, { Text(if (now == null) stringResource(R.string.pick_task) else offered.firstOrNull { it.uid == now }?.summary ?: stringResource(R.string.another_task), Modifier.widthIn(max = 260.dp), maxLines = 1, overflow = TextOverflow.Ellipsis) })
        }
    }
    if (open) Sheet(stringResource(R.string.part_of), close = { open = false }) {
        var q by remember { mutableStateOf("") }
        if (offered.size > 8) OutlinedTextField(q, { q = it }, Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp), label = { Text(stringResource(R.string.find_task)) }, singleLine = true)
        for (t in offered.filter { it.summary.contains(q.trim(), true) }.take(30)) SheetOption(Icons.Tasks, t.summary, taskLine(t, named = false), on = t.uid == now) { form.draft = form.draft.copy(parent = t.uid); open = false }
    }
}

/** Back from a form that was changed. */
@Composable fun LeaveForm(text: String, ready: Boolean, stay: () -> Unit, discard: () -> Unit, save: () -> Unit) = AlertDialog(
    stay, title = { Text(stringResource(R.string.leave_title)) }, text = { Text(text) },
    confirmButton = { TextButton(save, enabled = ready) { Text(stringResource(R.string.save)) } },
    dismissButton = { TextButton(discard) { Text(stringResource(R.string.discard), color = MaterialTheme.colorScheme.error) } },
)
