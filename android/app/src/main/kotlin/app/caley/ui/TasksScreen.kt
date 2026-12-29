package app.caley.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import app.caley.R
import app.caley.Topic
import app.caley.core.Task
import app.caley.core.TaskGroup
import app.caley.core.grouped
import kotlinx.coroutines.launch
import java.time.LocalDate
import java.time.LocalTime

@OptIn(ExperimentalMaterial3Api::class)
@Composable fun TasksScreen() {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    var list by rememberSaveable { mutableStateOf<String?>(null) }
    var done by rememberSaveable { mutableStateOf(false) }
    val tasks = load(caley.repo.tasks(done), Topic.TASKS)
    val lists = load(caley.repo.calendars, Topic.EVENTS).value.orEmpty().filter { it.hasTasks && it.isActive }
    val gone = hidden()
    val today = LocalDate.now()
    // a subtask is shown in its task, unless that one is not in the list
    val shown = tasks.value.orEmpty().filter { it.key !in gone && (list == null || "${it.account}|${it.list}" == list) }.let { all -> val ids = all.mapTo(HashSet()) { it.uid }; all.filter { it.parent == null || it.parent !in ids } }
    Box(Modifier.fillMaxSize()) {
        Column {
            TopBar(stringResource(R.string.tasks)) { Act(Icons.Search, stringResource(R.string.search)) { nav.controller.navigate(SearchRoute) } }
            if (lists.size > 1) Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 18.dp), Arrangement.spacedBy(8.dp)) {
                FilterChip(list == null, { list = null }, { Text(stringResource(R.string.all_lists)) })
                for (l in lists) FilterChip(list == l.key, { list = l.key; if (l.takesTasks()) caley.settings.taskList = l.key }, { Text(l.name) })
            }
            var pulled by remember { mutableStateOf(false) }
            PullToRefreshBox(pulled, { scope.launch { pulled = true; tasks.refresh(); pulled = false } }, Modifier.weight(1f)) {
                LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 96.dp)) {
                    val groups = grouped(shown, today)
                    for ((group, some) in groups) {
                        item(group) {
                            Head(stringResource(when (group) { TaskGroup.OVERDUE -> R.string.overdue; TaskGroup.TODAY -> R.string.today; TaskGroup.NEXT -> R.string.coming_up; TaskGroup.NO_DATE -> R.string.no_date; TaskGroup.DONE -> R.string.done_tasks }), "${some.size}")
                        }
                        items(some, { it.key }) { TaskRow(it, Modifier.animateItem(), named = list == null) }
                    }
                    if (groups.isEmpty() && tasks.looked) item { Empty(stringResource(if (tasks.value == null) R.string.nothing_kept else R.string.no_tasks)) }
                    if (tasks.value != null) item { TextButton({ done = !done }, Modifier.padding(horizontal = 8.dp, vertical = 8.dp)) { Text(stringResource(if (done) R.string.hide_done else R.string.show_done)) } }
                }
            }
        }
        Fab(Icons.Plus, stringResource(R.string.task), stringResource(R.string.new_task), Modifier.align(Alignment.BottomEnd)) { nav.over = Over.NewTask() }
    }
}

/** When a task is due, and its list, in one line. */
@Composable fun taskLine(t: Task, named: Boolean = true): String {
    val time = t.due ?: t.dtstart
    val day = time?.date?.let { runCatching { LocalDate.parse(it) }.getOrNull() }
    val at = time?.time?.let { runCatching { LocalTime.parse(it.take(5)) }.getOrNull() }
    return listOfNotNull(day?.let { dayName(it) }, at?.let { clock(it) }, t.listName.takeIf { named && it.isNotBlank() }).joinToString(", ")
}

/** A task: swiped right it is done, left it gets another day. */
@Composable fun TaskRow(t: Task, modifier: Modifier = Modifier, named: Boolean = true) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val tick = { caley.scope.launch { caley.repo.tick(t, !t.isDone) }; Unit }
    SwipeRow(
        if (t.readOnly) null else SwipeAction(Icons.Check, stringResource(if (t.isDone) R.string.open_again else R.string.done), Swipe.done, leaves = false, act = tick),
        if (t.readOnly || t.isDone) null else SwipeAction(Icons.Clock, stringResource(R.string.another_day), Swipe.other, leaves = false) { nav.over = Over.AnotherDay(t) }, modifier,
    ) {
        Row(Modifier.fillMaxWidth().clickable { nav.over = Over.OneTask(t) }.heightIn(min = 60.dp), verticalAlignment = Alignment.CenterVertically) {
            Ring(t.isDone, calendarColor(t.color), stringResource(if (t.isDone) R.string.open_again_task else R.string.done_task, t.summary), !t.readOnly, tick)
            Column(Modifier.weight(1f).padding(end = 18.dp, top = 10.dp, bottom = 10.dp)) {
                Text(
                    buildAnnotatedString { if (t.priority in 1..4) withStyle(SpanStyle(color = MaterialTheme.colorScheme.error)) { append("! ") }; append(t.summary.ifBlank { stringResource(R.string.untitled) }) },
                    style = MaterialTheme.typography.bodyLarge, maxLines = 2, overflow = TextOverflow.Ellipsis, textDecoration = if (t.isDone) TextDecoration.LineThrough else null,
                    color = if (t.isDone) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                )
                val line = taskLine(t, named)
                if (line.isNotEmpty()) Text(line, style = MaterialTheme.typography.bodySmall, color = if (!t.isDone && (t.day ?: "9") < "${LocalDate.now()}") MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (t.repeats != null) Icon(Icons.Repeat, stringResource(R.string.repeats), Modifier.padding(end = 18.dp).size(16.dp), MaterialTheme.colorScheme.onSurfaceVariant)
            else if (t.mailId != null) Icon(Icons.Mail, stringResource(R.string.from_mail), Modifier.padding(end = 18.dp).size(16.dp), MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}
