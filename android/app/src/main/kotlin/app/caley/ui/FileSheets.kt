package app.caley.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Checkbox
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import app.caley.Opening
import app.caley.R
import app.caley.SignedIn
import app.caley.Topic
import app.caley.core.Contact
import app.caley.core.FileEvent
import app.caley.core.HttpError
import app.caley.core.SignedOut
import app.caley.core.byAddress
import app.caley.core.start
import kotlinx.coroutines.launch
import java.io.IOException

private const val EVENTS_SHOWN = 6
private const val PEOPLE_SHOWN = 100

/** the way to the mail, for a file that was shared and not opened */
@Composable private fun Instead(shared: Opening.Write?, close: () -> Unit) {
    val nav = LocalNav.current
    if (shared != null) SheetOption(Icons.Mail, stringResource(R.string.file_attach)) { close(); nav.write(shared) }
}

/** The events of a calendar file, to be put into a calendar. */
@Composable fun AddEvents(o: Over.AddEvents, close: () -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    val loaded = load(caley.repo.calendars, Topic.EVENTS)
    val calendars = loaded.value.orEmpty().filter { it.takesEvents() }
    var chosen by rememberSaveable { mutableStateOf(caley.settings.calendar) }
    val calendar = calendars.firstOrNull { it.key == chosen } ?: calendars.firstOrNull { !it.shared } ?: calendars.firstOrNull()
    var events by remember { mutableStateOf<List<FileEvent>?>(null) }
    var trouble by remember { mutableStateOf<Int?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    var busy by remember { mutableStateOf(false) }
    // (which of them are there already depends on the calendar)
    var asked by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(calendar?.key, attempt) {
        if (calendar == null) return@LaunchedEffect
        trouble = null
        try {
            events = caley.repo.fileEvents(o.file, calendar)
            asked = calendar.key
        } catch (_: IOException) { trouble = R.string.needs_connection } catch (e: HttpError) {
            if (e.status == 400) events = emptyList() else trouble = R.string.server_trouble
        } catch (_: SignedOut) { caley.signedIn.value = SignedIn.AGAIN; close() }
    }
    val list = events
    Sheet(stringResource(R.string.file_events), "", close, stays = true) {
        val why = trouble
        when {
            calendar == null && loaded.value == null && !loaded.looked -> Waiting()
            calendar == null -> Note(Icons.Warn, stringResource(R.string.file_no_calendar))
            why != null -> Note(Icons.Offline, stringResource(why), action = stringResource(R.string.try_again) to { attempt++ })
            list == null -> Waiting()
            list.isEmpty() -> Note(Icons.Warn, stringResource(R.string.file_no_events))
            else -> {
                if (o.secret) Note(Icons.Warn, stringResource(R.string.file_secret))
                for (e in list.take(EVENTS_SHOWN)) Column(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp)) {
                    Text(e.summary.ifBlank { stringResource(R.string.untitled) }, style = MaterialTheme.typography.titleMedium)
                    Quiet(eventTime(e.event))
                    if (e.location.isNotBlank()) Quiet(e.location)
                    if (e.replaces && asked == calendar.key) Text(stringResource(R.string.file_replaces), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error)
                }
                if (list.size > EVENTS_SHOWN) Quiet(stringResource(R.string.file_and_more, list.size - EVENTS_SHOWN), Modifier.padding(horizontal = 22.dp))
                if (calendars.size > 1) Group(stringResource(R.string.calendar)) { Choices(calendars, calendar, { it.name }) { if (!busy) { chosen = it.key; caley.settings.calendar = it.key } } }
                if (busy) Waiting()
                SheetButton(pluralStringResource(R.plurals.add_events, list.size, list.size), !busy && asked == calendar.key) {
                    busy = true
                    // (goes on if the sheet is closed)
                    ask(caley, caley.scope, { busy = false }) {
                        val made = caley.repo.addEvents(o.file, calendar, o.mail)
                        caley.topics.emit(Topic.EVENTS)
                        if (made.errors > 0) caley.say(R.string.file_added_some, made.imported, made.errors) else caley.say(R.string.added_to, calendar.name)
                        // from a mail one goes on reading; a file opened from elsewhere leads to its day
                        scope.launch { close(); if (o.mail == null && !o.secret && made.imported > 0) { nav.day = list.minOf { it.event.start }.toLocalDate(); nav.tab(CalendarRoute) } }
                    }
                }
            }
        }
        if (!busy) Instead(o.shared, close)
    }
}

/** The people of a file, to be put into an address book. */
@Composable fun AddPeople(o: Over.AddPeople, close: () -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    val loaded = load(caley.repo.contacts, Topic.CONTACTS)
    val known = loaded.value?.contacts.orEmpty()
    val books = loaded.value?.addressbooks.orEmpty()
    var chosen by rememberSaveable { mutableStateOf<String?>(null) }
    val book = books.firstOrNull { it.key == chosen } ?: books.firstOrNull()
    var busy by remember { mutableStateOf(false) }
    val picked = remember { mutableStateMapOf<Int, Boolean>() }
    // (what was added before something went wrong)
    val done = remember { mutableStateMapOf<Int, Contact>() }
    fun isKnown(c: Contact) = c.emails.any { known.byAddress(it.value) != null }
    fun isPicked(i: Int) = i !in done && (picked[i] ?: (o.people.size == 1 || !isKnown(o.people[i])))
    Sheet(stringResource(R.string.file_people), "", close, stays = true) {
        when {
            o.people.isEmpty() -> Note(Icons.Warn, stringResource(R.string.file_no_people))
            book == null && !loaded.looked -> Waiting()
            book == null -> Note(Icons.Warn, stringResource(if (loaded.problem == null) R.string.no_address_book else R.string.needs_connection))
            else -> {
                if (o.secret) Note(Icons.Warn, stringResource(R.string.file_secret))
                o.people.take(PEOPLE_SHOWN).forEachIndexed { i, c -> Person(c, i in done || isKnown(c), if (o.people.size == 1) null else isPicked(i)) { if (!busy && i !in done) picked[i] = it } }
                if (o.people.size > PEOPLE_SHOWN) Quiet(stringResource(R.string.file_and_more, o.people.size - PEOPLE_SHOWN), Modifier.padding(horizontal = 22.dp))
                if (books.size > 1) Group(stringResource(R.string.address_book)) { Choices(books, book, { it.name }) { if (!busy) chosen = it.key } }
                if (busy) Waiting()
                val all = o.people.indices.filter(::isPicked)
                SheetButton(pluralStringResource(R.plurals.add_people, all.size, all.size), !busy && all.isNotEmpty()) {
                    busy = true
                    ask(caley, caley.scope, { busy = false }) {
                        var refused = 0
                        try {
                            for (i in all) try { done[i] = caley.repo.addContact(o.people[i], book) } catch (e: HttpError) { if (all.size == 1) throw e; refused++ }
                        } finally {
                            if (done.isNotEmpty()) caley.offline.refresh(caley.repo.contacts)
                        }
                        if (refused > 0) caley.say(R.string.file_added_some, all.size - refused, refused) else caley.say(R.string.added_to, book.name)
                        if (refused == 0) scope.launch { close(); if (o.people.size == 1) nav.person(done.values.first()) }
                    }
                }
            }
        }
        if (!busy) Instead(o.shared, close)
    }
}

@Composable private fun Person(c: Contact, known: Boolean, on: Boolean?, set: (Boolean) -> Unit) = Row(
    Modifier.fillMaxWidth().then(if (on == null) Modifier else Modifier.toggleable(on, role = Role.Checkbox, onValueChange = set)).heightIn(min = 60.dp).padding(horizontal = 22.dp, vertical = 8.dp),
    Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
) {
    if (on != null) Checkbox(on, null)
    Avatar(c.name, c, 44.dp)
    Column(Modifier.weight(1f)) {
        Text(c.name, style = MaterialTheme.typography.titleMedium)
        // one alone is shown whole
        val says = listOf(c.org.takeIf { it != c.name }.orEmpty()) + c.emails.map { it.value } + c.phones.map { it.value } + if (on == null) c.addresses.map { it.oneLine } else emptyList()
        says.filter { it.isNotBlank() }.let { if (on == null) it else it.take(2) }.forEach { Quiet(it) }
        if (known) Text(stringResource(R.string.file_person_known), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.primary)
    }
}

@Composable private fun Quiet(text: String, modifier: Modifier = Modifier) = Text(text, modifier, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
@Composable private fun Waiting() = LinearProgressIndicator(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 16.dp))
