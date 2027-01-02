package app.caley.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.caley.R
import app.caley.Topic
import app.caley.core.Event
import app.caley.core.MailAddress
import app.caley.core.MailView
import app.caley.core.Task
import app.caley.core.byAddress
import app.caley.core.end
import app.caley.core.start
import kotlinx.coroutines.delay
import java.time.LocalDateTime
import java.time.temporal.ChronoUnit

/** The day at a glance: what is next with what belongs to it, what is due, who wrote. */
@Composable fun TodayScreen() {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val repo = caley.repo
    var now by remember { mutableStateOf(LocalDateTime.now()) }
    LaunchedEffect(Unit) { while (true) { delay(30_000); now = LocalDateTime.now() } }
    val today = now.toLocalDate()
    val gone = hidden()
    val days = load(repo.events(today, today.plusDays(1)), Topic.EVENTS).value.orEmpty()
    fun on(day: java.time.LocalDate) = days.firstOrNull { it.date == "$day" }?.events.orEmpty().filter { it.key !in gone }
    val left = on(today).filter { it.isAllDay || it.end > now }.sortedWith(compareBy({ !it.isAllDay }, { it.dtstart }))
    val next = left.firstOrNull { !it.isAllDay }
    val tasks = load(repo.tasks(), Topic.TASKS).value.orEmpty().filter { t -> t.key !in gone && t.status != "cancelled" && !t.isDone && t.day?.let { it <= "$today" } == true }.sortedBy { it.day }
    val accounts = load(repo.accounts).value?.accounts.orEmpty()
    val contacts = load(repo.contacts).value?.contacts.orEmpty()
    val mails = load(accounts.map { repo.mails(MailView(it.id, "INBOX")) }, Topic.MAIL).all.flatMap { it.messages }.filter { !it.isRead && !it.elsewhere && it.ref.key !in gone }.sortedByDescending { it.sentAt ?: 0 }
    Box(Modifier.fillMaxSize()) {
        Column {
            TopBar(formatDay(today, "EEEEdMMMM")) {
                Act(Icons.Search, stringResource(R.string.search)) { nav.controller.navigate(SearchRoute) }
                Act(Icons.Settings, stringResource(R.string.settings)) { nav.controller.navigate(SettingsRoute) }
            }
            Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 96.dp)) {
                if (next != null) Hero(next, now)
                val more = left.filter { it !== next }
                if (more.isNotEmpty()) { Head(stringResource(if (next == null) R.string.today else R.string.later_today)); for (e in more) EventRow(e, today) { nav.over = Over.OneEvent(e) } }
                if (left.isEmpty()) {
                    Empty(stringResource(R.string.day_done))
                    val tomorrow = on(today.plusDays(1)).sortedWith(compareBy({ !it.isAllDay }, { it.dtstart }))
                    if (tomorrow.isNotEmpty()) { Head(stringResource(R.string.tomorrow)); for (e in tomorrow) EventRow(e, today.plusDays(1)) { nav.over = Over.OneEvent(e) } }
                }
                if (tasks.isNotEmpty()) { Head(stringResource(R.string.to_do), "${tasks.size}"); for (t in tasks) TaskRow(t) }
                if (mails.isNotEmpty()) {
                    Head(stringResource(R.string.new_mail), "${mails.size}")
                    val actions = remember { MailActions(caley) }
                    for (m in mails.take(4)) androidx.compose.runtime.key(m.ref.key) {
                        MailRow(m, contacts, false, false, swipe = actions, person = { nav.person(m.fromAddress ?: m.from?.let { MailAddress.bare(it) }, m.from?.let { MailAddress.name(it) }.orEmpty()) }, hold = { nav.over = Over.TurnInto(m, null) }) { nav.mail(m, mails) }
                    }
                    if (mails.size > 4) LinkRow(Icons.Inbox, stringResource(R.string.all_new_mail)) { nav.tab(MailRoute) }
                }
            }
        }
        Fab(Icons.Plus, stringResource(R.string.new_any), stringResource(R.string.new_any), Modifier.align(Alignment.BottomEnd)) { nav.over = Over.NewAny }
    }
}

@Composable private fun Hero(e: Event, now: LocalDateTime) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val pages = load(caley.repo.linkedPages("event", e.uid)).value.orEmpty()
    val contacts = load(caley.repo.contacts).value?.contacts.orEmpty()
    val minutes = ChronoUnit.MINUTES.between(now, e.start) + 1
    val whenText = when {
        e.start <= now -> stringResource(R.string.now_until, clock(e.end.toLocalTime()))
        minutes <= 60 -> stringResource(R.string.in_minutes, minutes.toInt())
        else -> clock(e.start.toLocalTime()) + " – " + clock(e.end.toLocalTime())
    }
    Surface(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp), RoundedCornerShape(28.dp), MaterialTheme.colorScheme.primaryContainer, MaterialTheme.colorScheme.onPrimaryContainer) {
        Column(Modifier.padding(18.dp), Arrangement.spacedBy(14.dp)) {
            Column(Modifier.fillMaxWidth().clickable { nav.over = Over.OneEvent(e) }, Arrangement.spacedBy(3.dp)) {
                Text(whenText, style = MaterialTheme.typography.bodyMedium)
                Text(e.summary.ifBlank { stringResource(R.string.untitled) }, style = MaterialTheme.typography.headlineMedium)
                if (e.location.isNotBlank()) Text(e.location, style = MaterialTheme.typography.bodyMedium)
            }
            val people = e.attendees.filter { it.email.isNotBlank() }.take(3)
            if (pages.isNotEmpty() || people.isNotEmpty()) Surface(shape = RoundedCornerShape(18.dp), color = MaterialTheme.colorScheme.surfaceContainerLow, contentColor = MaterialTheme.colorScheme.onSurface) {
                Column {
                    for (p in pages.take(3)) Link(Icons.Wiki, p.title) { nav.page(p.space, p.id, p.title) }
                    for (a in people) { val name = contacts.byAddress(a.email)?.name ?: a.cn.ifBlank { a.email }; Link(Icons.Person, name) { nav.person(a.email, name) } }
                }
            }
        }
    }
}

@Composable private fun Link(icon: ImageVector, title: String, open: () -> Unit) = Row(Modifier.fillMaxWidth().clickable(onClick = open).heightIn(min = 48.dp).padding(horizontal = 14.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
    Icon(icon, null, Modifier.size(19.dp), MaterialTheme.colorScheme.primary)
    Text(title, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleSmall)
}
