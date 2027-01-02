package app.caley.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.caley.Caley
import app.caley.R
import app.caley.Topic
import app.caley.core.Event
import app.caley.core.HttpError
import app.caley.core.Mail
import app.caley.core.MailAddress
import app.caley.core.SignedOut
import app.caley.core.WikiHit
import app.caley.core.byAddress
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import java.io.IOException

/** What the server found, each kind for itself: one that fails leaves the others. */
private class Found(val q: String, val pages: List<Pair<String, WikiHit>>, val mails: List<Mail>, val events: List<Event>, val whole: Boolean)

private suspend fun search(caley: Caley, q: String): Found = coroutineScope {
    var whole = true
    suspend fun <T> some(block: suspend () -> List<T>): List<T> = try { block() } catch (_: IOException) { whole = false; emptyList() } catch (_: HttpError) { whole = false; emptyList() } catch (_: SignedOut) { whole = false; emptyList() }
    val spaces = caley.offline.kept(caley.repo.spaces)?.items.orEmpty().map { it.param }.ifEmpty { listOf("") }
    val pages = spaces.map { s -> async { some { caley.repo.searchWiki(s, q) }.map { s to it } } }
    val mails = async { some { caley.repo.searchMail(q) } }
    val events = async { some { caley.repo.searchEvents(q) } }
    Found(q, pages.flatMap { it.await() }, mails.await(), events.await().take(20), whole)
}

/** One search over everything; before a word is typed, the people and what was opened last. */
@Composable fun SearchScreen() {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    var q by rememberSaveable { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { if (q.isEmpty()) runCatching { focus.requestFocus() } }
    val words = q.trim()
    val found by produceState<Found?>(null, words) {
        if (words.length < 2) { value = null; return@produceState }
        delay(250)
        value = search(caley, words)
    }
    val contacts = load(caley.repo.contacts, Topic.CONTACTS).value?.contacts.orEmpty()
    val tasks = load(caley.repo.tasks(), Topic.TASKS).value.orEmpty()
    // (the server cannot search these: each is searched by itself, on the phone)
    val sealed = load(caley.repo.sealedSpaces).value.orEmpty().map { it.asSpace() }
    val gone = hidden()
    Column(Modifier.fillMaxSize().imePadding()) {
        Surface(Modifier.statusBarsPadding().padding(horizontal = 12.dp, vertical = 8.dp), CircleShape, MaterialTheme.colorScheme.surfaceVariant) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Act(Icons.Back, stringResource(R.string.back)) { nav.back() }
                Field(q, { q = it }, stringResource(R.string.search_all), Modifier.weight(1f).focusRequester(focus), KeyboardOptions(imeAction = ImeAction.Search))
                if (q.isNotEmpty()) Act(Icons.Close, stringResource(R.string.clear)) { q = "" }
            }
        }
        Box(Modifier.fillMaxWidth()) { if (words.length >= 2 && found?.q != words) LinearProgressIndicator(Modifier.fillMaxWidth()) }
        if (words.length < 2) Before(contacts) else LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 48.dp)) {
            val people = contacts.filter { it.matches(words) }.take(6)
            val due = tasks.filter { it.key !in gone && (it.summary.contains(words, true) || it.description.contains(words, true)) }.take(10)
            if (people.isNotEmpty()) { item { Head(stringResource(R.string.people)) }; items(people, { it.key }) { PersonRow(it.name, it.org, it) { nav.person(it) } } }
            val f = found
            if (f != null && f.pages.isNotEmpty()) {
                item { Head(stringResource(R.string.wiki)) }
                items(f.pages) { (space, p) -> PageHit(p) { nav.page(space, p.id, p.title) } }
            }
            if (due.isNotEmpty()) { item { Head(stringResource(R.string.tasks)) }; items(due, { it.key }) { LinkRow(Icons.Tasks, it.summary, taskLine(it)) { nav.over = Over.OneTask(it) } } }
            if (f != null && f.events.isNotEmpty()) { item { Head(stringResource(R.string.calendar)) }; items(f.events) { LinkRow(Icons.Calendar, it.summary, eventTime(it)) { nav.over = Over.OneEvent(it) } } }
            val mails = f?.mails.orEmpty().filter { it.ref.key !in gone }
            if (mails.isNotEmpty()) { item { Head(stringResource(R.string.mail)) }; items(mails, { it.ref.key }) { m -> LinkRow(Icons.Mail, m.subject?.ifBlank { null } ?: stringResource(R.string.no_subject), mailName(m) + ", " + mailTime(m.sentAt)) { nav.mail(m, mails) } }; item { LinkRow(Icons.Search, stringResource(R.string.search_mail_for, words), stringResource(R.string.search_mail_text)) { nav.controller.navigate(MailSearchRoute(words)) } } }
            if (f != null && f.q == words) {
                if (!f.whole) item { Note(Icons.Offline, stringResource(R.string.search_offline)) }
                else if (people.isEmpty() && due.isEmpty() && f.pages.isEmpty() && f.events.isEmpty() && mails.isEmpty()) item { Empty(stringResource(R.string.nothing_found)) }
                if (sealed.isNotEmpty()) item { Head(stringResource(R.string.sealed_wikis)) }
                items(sealed, { it.id }) { s -> LinkRow(Icons.Lock, stringResource(R.string.search_in, s.name)) { nav.controller.navigate(SealedSearchRoute(s.param, words)) } }
            }
        }
    }
}

@Composable private fun Before(contacts: List<app.caley.core.Contact>) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val accounts = load(caley.repo.accounts).value?.accounts.orEmpty()
    // those who wrote last, from the inboxes the phone has
    val inboxes = load(accounts.map { caley.repo.mails(app.caley.core.MailView(it.id, "INBOX")) }).all
    val last = remember(inboxes, contacts) {
        val wrote = inboxes.flatMap { it.messages }.filter { !it.elsewhere }.sortedByDescending { it.sentAt ?: 0 }.mapNotNull { m -> contacts.byAddress(m.fromAddress ?: m.from?.let { MailAddress.bare(it) }) }
        (wrote + contacts.filter { !it.company }.sortedBy { it.name.lowercase() }).distinctBy { it.key }.take(12)
    }
    val opened by produceState(emptyList<Opened>()) { value = Nav.openedLately(caley) }
    LazyColumn(contentPadding = PaddingValues(bottom = 48.dp)) {
        item {
            Row(Modifier.fillMaxWidth().padding(start = 18.dp, end = 8.dp), Arrangement.SpaceBetween, Alignment.CenterVertically) {
                Text(stringResource(R.string.people), Modifier.semantics { heading() }, style = MaterialTheme.typography.titleSmall)
                TextButton({ nav.controller.navigate(PeopleRoute) }) { Text(stringResource(R.string.all_people)) }
            }
            LazyRow(contentPadding = PaddingValues(horizontal = 12.dp)) {
                items(last, { it.key }) { c ->
                    Column(Modifier.width(76.dp).clickable { nav.person(c) }.padding(vertical = 6.dp), Arrangement.spacedBy(6.dp), Alignment.CenterHorizontally) {
                        Avatar(c.name, c, 52.dp)
                        Text(if (c.company) c.name else c.name.substringBefore(' '), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
        }
        if (opened.isNotEmpty()) item { Head(stringResource(R.string.opened_last)) }
        items(opened, { it.link }) { o ->
            when (o.kind) {
                "mail" -> LinkRow(Icons.Mail, o.title, stringResource(R.string.mail)) { nav.again(o) }
                "person" -> LinkRow(Icons.Person, o.title, stringResource(R.string.person)) { nav.link(o.link) }
                else -> PageRow(o.title, stringResource(R.string.wiki_page)) { nav.link(o.link) }
            }
        }
    }
}
