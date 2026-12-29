package app.caley.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import app.caley.R
import app.caley.Topic
import app.caley.Writing
import app.caley.core.Attendee
import app.caley.core.Contact
import app.caley.core.Event
import app.caley.core.OutgoingMail
import app.caley.core.Target
import app.caley.core.peopleOf
import app.caley.core.plainInMarkdown
import java.time.LocalDate

@Composable fun PeopleScreen() {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    var q by rememberSaveable { mutableStateOf("") }
    val loaded = load(caley.repo.contacts, Topic.CONTACTS)
    val shown = remember(loaded.value, q) { loaded.value?.contacts.orEmpty().filter { it.matches(q) }.sortedBy { it.name.lowercase() } }
    Column(Modifier.fillMaxSize()) {
        TopBar(stringResource(R.string.people), back = nav::back, big = true)
        OutlinedTextField(q, { q = it }, Modifier.fillMaxWidth().padding(horizontal = 18.dp).padding(bottom = 8.dp), placeholder = { Text(stringResource(R.string.find_person)) }, leadingIcon = { Icon(Icons.Search, null) }, singleLine = true, shape = RoundedCornerShape(28.dp))
        LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 32.dp)) {
            items(shown, { it.key }) { c -> PersonRow(c.name, c.org.takeIf { it != c.name }.orEmpty().ifBlank { c.emails.firstOrNull()?.value.orEmpty() }, c) { nav.person(c) } }
            if (shown.isEmpty() && loaded.looked) item { Empty(stringResource(if (loaded.value == null) R.string.nothing_kept else R.string.nothing_found)) }
        }
    }
}

fun Contact.matches(q: String): Boolean {
    val words = q.trim().lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
    val text = (listOf(name, org) + emails.map { it.value } + phones.map { it.value }).joinToString(" ").lowercase()
    return words.all { it in text }
}

/** Everything Caley has of one person: gathered each time, as on the web. */
@Composable fun PersonScreen(route: PersonRoute) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val repo = caley.repo
    val contactsLoad = load(repo.contacts, Topic.CONTACTS)
    val contacts = contactsLoad.value?.contacts.orEmpty()
    val c = contacts.firstOrNull { it.key == route.key }
    val people = c?.let { contacts.peopleOf(it) }.orEmpty()
    val name = c?.name ?: route.name.ifBlank { route.address.orEmpty() }
    // a company's page is about its people too
    val everybody = listOfNotNull(c) + people
    val addresses = (everybody.flatMap { p -> p.emails.map { it.value } } + listOfNotNull(route.address)).distinctBy { it.lowercase() }.take(200)
    val events = load(addresses.takeIf { it.isNotEmpty() }?.let { repo.contactEvents(it) }, Topic.EVENTS)
    val mail = load(addresses.takeIf { it.isNotEmpty() }?.let { repo.contactMail(it) }, Topic.MAIL)
    val pages = load(everybody.map { repo.linkedPages("contact", it.uid) }).all.flatten().distinctBy { it.id }
    val uids = everybody.mapTo(HashSet()) { it.uid }
    val tasks = load(repo.tasks(), Topic.TASKS).value.orEmpty().filter { t -> (t.url?.let { Target.of(it, caley.client.server) } as? Target.Person)?.uid in uids }
    val gone = hidden()
    val first = name.substringBefore(' ')
    Column(Modifier.fillMaxSize()) {
        TopBar("", back = nav::back)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).navigationBarsPadding()) {
            if (c == null && route.address == null) { if (contactsLoad.looked) Empty(stringResource(R.string.not_here)); return@Column }
            Row(Modifier.padding(horizontal = 20.dp).padding(bottom = 12.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
                Avatar(name, c, 64.dp)
                Column {
                    Text(name, Modifier.semantics { heading() }, style = MaterialTheme.typography.headlineSmall)
                    val company = contacts.firstOrNull { it.company && c?.company == false && it.name.trim().equals(c.org.trim(), true) }
                    if (!c?.org.isNullOrBlank() && c.org != c.name) Text(c.org, if (company != null) Modifier.clickable { nav.person(company) } else Modifier, style = MaterialTheme.typography.bodyMedium, color = if (company != null) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            val to = c?.emails?.firstOrNull()?.value ?: route.address
            val phone = c?.phones?.firstOrNull()?.value
            val meeting = stringResource(R.string.meeting_with, first)
            val getBack = stringResource(R.string.get_back_to, name)
            Row(Modifier.padding(horizontal = 18.dp), Arrangement.spacedBy(8.dp)) {
                Big(Icons.Mail, R.string.mail, to != null) { nav.write(Writing(OutgoingMail(identity = defaultIdentity(caley, null), to = listOf("${name.replace(Regex("[,;<>\"]"), " ")} <$to>")))) }
                Big(Icons.Phone, R.string.call, phone != null) { nav.call(phone!!) }
                Big(Icons.Calendar, R.string.meet, true) { nav.over = Over.NewEvent(meeting, LocalDate.now().plusDays(1), people = listOfNotNull(to?.let { Attendee(name, it) })) }
                Big(Icons.Clock, R.string.remind, true) { nav.over = Over.NewTask(getBack, LocalDate.now().plusDays(1), c?.let { caley.client.url("/contacts/", "uid" to it.uid).toString() }, from = if (c != null) name else "") }
            }
            if (people.isNotEmpty()) { Head(stringResource(R.string.people), "${people.size}"); for (p in people) PersonRow(p.name, p.emails.firstOrNull()?.value.orEmpty(), p) { nav.person(p) } }

            val next = events.value?.upcoming.orEmpty().filter { it.key !in gone }
            val past = events.value?.past.orEmpty().filter { it.key !in gone }
            var all by rememberSaveable { mutableStateOf(false) }
            if (next.isNotEmpty() || past.isNotEmpty()) {
                Head(stringResource(R.string.appointments))
                @Composable fun row(e: Event) = LinkRow(Icons.Calendar, e.summary.ifBlank { stringResource(R.string.untitled) }, eventTime(e)) { nav.over = Over.OneEvent(e) }
                next.forEach { row(it) }
                (if (all) past else past.take(if (next.isEmpty()) 3 else 0)).forEach { row(it) }
                if (!all && past.size > (if (next.isEmpty()) 3 else 0)) TextButton({ all = true }, Modifier.padding(horizontal = 8.dp)) { Text(stringResource(R.string.show_past)) }
            }
            if (c != null) {
                Head(stringResource(R.string.notes))
                LinkedPages(pages)
                val title = stringResource(R.string.notes_on, name)
                LinkRow(Icons.Plus, stringResource(R.string.note_about, first)) { nav.over = Over.NewPage(title, start = "[${plainInMarkdown(name)}](${Target.personLink(c.uid)})\n\n", from = name) }
            }
            if (tasks.isNotEmpty()) { Head(stringResource(R.string.to_do)); tasks.filter { it.key !in gone }.forEach { TaskRow(it) } }
            val mails = mail.value?.messages.orEmpty().filter { it.ref.key !in gone }
            if (mails.isNotEmpty()) {
                Head(stringResource(R.string.mail))
                for (m in mails) LinkRow(Icons.Mail, m.subject?.ifBlank { null } ?: stringResource(R.string.no_subject), mailName(m) + ", " + mailTime(m.sentAt)) { nav.mail(m, mails) }
            }
            if (c != null) {
                Head(stringResource(R.string.contact_details))
                for (e in c.emails) LinkRow(Icons.Mail, e.value, e.name.ifBlank { e.type }) { nav.write(Writing(OutgoingMail(identity = defaultIdentity(caley, null), to = listOf(e.value)))) }
                for (p in c.phones) LinkRow(Icons.Phone, p.value, p.name.ifBlank { p.type }) { nav.call(p.value) }
                val mapUrl = load(repo.user).value?.mapUrl.orEmpty()
                for (a in c.addresses) if (a.oneLine.isNotBlank()) LinkRow(Icons.Pin, a.oneLine) { Maps.show(nav, caley, a.oneLine, mapUrl) }
            } else Note(Icons.Person, stringResource(R.string.not_a_contact))
            Spacer(Modifier.height(48.dp))
        }
    }
}

@Composable private fun androidx.compose.foundation.layout.RowScope.Big(icon: ImageVector, label: Int, enabled: Boolean, act: () -> Unit) = Surface(
    act, Modifier.weight(1f), enabled, RoundedCornerShape(20.dp), color = MaterialTheme.colorScheme.primaryContainer.copy(alpha = if (enabled) 1f else .45f), contentColor = MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = if (enabled) 1f else .5f),
) {
    Column(Modifier.padding(vertical = 12.dp), Arrangement.spacedBy(6.dp), Alignment.CenterHorizontally) { Icon(icon, null, Modifier.size(22.dp)); Text(stringResource(label), style = MaterialTheme.typography.labelMedium, maxLines = 1) }
}
