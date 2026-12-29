package app.caley.ui

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import app.caley.Caley
import app.caley.R
import app.caley.SignedIn
import app.caley.Topic
import app.caley.core.HttpError
import app.caley.core.Mail
import app.caley.core.MailAddress
import app.caley.core.MailQuery
import app.caley.core.MailRef
import app.caley.core.MailView
import app.caley.core.Repository
import app.caley.core.SignedOut
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.merge
import java.io.IOException
import java.time.LocalDate

/** What was found of one search so far. */
private class Hits(val of: MailQuery, val mails: List<Mail>, val more: Boolean, val whole: Boolean = true)

private suspend fun find(caley: Caley, q: MailQuery, after: Mail? = null, limit: Int = Repository.PAGE): Hits {
    return try {
        caley.repo.searchMail(q, after, limit).let { Hits(q, it.messages, it.hasMore) }
    } catch (_: IOException) { Hits(q, emptyList(), false, false) } catch (_: HttpError) { Hits(q, emptyList(), false, false) } catch (_: SignedOut) { caley.signedIn.value = SignedIn.AGAIN; Hits(q, emptyList(), false, false) }
}

private val querySaver = listSaver<MailQuery, String>(
    { q -> listOf(q.words, q.place?.account.orEmpty(), q.place?.mailbox.orEmpty(), q.place?.folder.orEmpty(), q.addresses.joinToString(","), q.from?.toString().orEmpty(), q.until?.toString().orEmpty(), if (q.unread) "1" else "") },
    { l ->
        val (account, mailbox, folder) = l.subList(1, 4).map { it.ifEmpty { null } }
        MailQuery(l[0], if (account == null && folder == null) null else MailView(account, mailbox, folder), l[4].split(',').filter { it.isNotEmpty() }, l[5].ifEmpty { null }?.let(LocalDate::parse), l[6].ifEmpty { null }?.let(LocalDate::parse), l[7].isNotEmpty())
    },
)

/** Every mail that holds some words, narrowed by where it is, who wrote or got it, when, and whether it was read. */
@OptIn(FlowPreview::class)
@Composable fun MailSearchScreen(route: MailSearchRoute) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val repo = caley.repo
    val actions = remember { MailActions(caley) }
    var q by rememberSaveable(stateSaver = querySaver) { mutableStateOf(MailQuery(route.q, if (route.account == null && route.folder == null) null else MailView(route.account, route.mailbox, route.folder), route.address?.split(',').orEmpty())) }
    // how many were shown, for coming back from one of them
    var shown by rememberSaveable { mutableIntStateOf(Repository.PAGE) }
    var hits by remember { mutableStateOf<Hits?>(null) }
    var again by remember { mutableIntStateOf(0) }
    var choosing by remember { mutableStateOf<Narrow?>(null) }
    var held by remember { mutableStateOf<Mail?>(null) }
    var moving by remember { mutableStateOf<List<MailRef>>(emptyList()) }
    val accounts = load(repo.accounts, Topic.MAIL).value?.accounts.orEmpty()
    // (the swipe asks these for the archive)
    load(accounts.map { repo.mailboxes(it.id) }, Topic.MAIL)
    val folders = load(repo.folders).value?.folders.orEmpty()
    val contacts = load(repo.contacts, Topic.CONTACTS).value?.contacts.orEmpty()
    val linked = load(repo.tasks(), Topic.TASKS).value.orEmpty().mapNotNullTo(HashSet()) { it.mailId }
    val gone = hidden()
    val state = rememberLazyListState()
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { if (q.words.isEmpty() && q.addresses.isEmpty()) runCatching { focus.requestFocus() } }

    fun change(to: MailQuery) { if (to != q) { q = to; shown = Repository.PAGE } }
    LaunchedEffect(q, again) {
        if (q.isEmpty) { hits = null; return@LaunchedEffect }
        val new = hits?.of != q
        if (new && hits != null) delay(250)
        val found = find(caley, q, limit = shown.coerceAtMost(200))
        // (what is shown stays when it cannot be read again)
        if (new || found.whole) hits = found
        if (new && state.firstVisibleItemIndex > 0 && shown == Repository.PAGE) state.scrollToItem(0)
    }
    LaunchedEffect(Unit) { merge(caley.topics.filter { it == Topic.MAIL }.map {}, caley.offline.sent.filter { made -> made.any { it in Repository.MAIL_LISTS } }.map {}).debounce(500).collect { again++ } }
    val atEnd by remember { derivedStateOf { (state.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0) >= state.layoutInfo.totalItemsCount - 8 } }
    val now = hits?.takeIf { it.of == q }
    LaunchedEffect(atEnd, now) {
        val h = now ?: return@LaunchedEffect
        if (!atEnd || !h.more) return@LaunchedEffect
        val next = find(caley, h.of, h.mails.lastOrNull())
        val all = (h.mails + next.mails).distinctBy { it.ref.key }
        hits = Hits(h.of, all, next.more, next.whole)
        shown = all.size
    }

    Column(Modifier.fillMaxSize().imePadding()) {
        Surface(Modifier.statusBarsPadding().padding(horizontal = 12.dp, vertical = 8.dp), CircleShape, MaterialTheme.colorScheme.surfaceVariant) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Act(Icons.Back, stringResource(R.string.back)) { nav.back() }
                Field(q.words, { change(q.copy(words = it)) }, stringResource(R.string.search_mail), Modifier.weight(1f).focusRequester(focus), KeyboardOptions(imeAction = ImeAction.Search))
                if (q.words.isNotEmpty()) Act(Icons.Close, stringResource(R.string.clear)) { change(q.copy(words = "")) }
            }
        }
        Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 14.dp), Arrangement.spacedBy(8.dp)) {
            @Composable fun chip(icon: ImageVector, on: Boolean, label: String, menu: Boolean = true, act: () -> Unit) =
                FilterChip(on, act, { Text(label, maxLines = 1) }, leadingIcon = { Icon(icon, null, Modifier.size(18.dp)) }, trailingIcon = if (menu) ({ Icon(Icons.Down, null, Modifier.size(16.dp)) }) else null)
            val place = q.place
            chip(Icons.Folder, place != null, if (place == null) stringResource(R.string.all_mail) else if (place.folder != null) folders.firstOrNull { it.id == place.folder }?.name.orEmpty() else folderLabel(place.mailbox.orEmpty())) { choosing = Narrow.PLACE }
            chip(Icons.Person, q.addresses.isNotEmpty(), q.addresses.firstOrNull()?.let { a -> contacts.firstOrNull { c -> c.emails.any { it.value.equals(a, true) } }?.name ?: a } ?: stringResource(R.string.from_or_to)) { choosing = Narrow.PERSON }
            chip(Icons.Calendar, q.from != null || q.until != null, whenLabel(q.from, q.until)) { choosing = Narrow.TIME }
            chip(Icons.Mail, q.unread, stringResource(R.string.unread), menu = false) { change(q.copy(unread = !q.unread)) }
        }
        Box(Modifier.fillMaxWidth().padding(top = 4.dp)) { if (!q.isEmpty && (now == null || now.more && atEnd)) LinearProgressIndicator(Modifier.fillMaxWidth()) }
        val mails = now?.mails.orEmpty().filter { it.ref.key !in gone }
        LazyColumn(Modifier.weight(1f), state, contentPadding = PaddingValues(bottom = 48.dp)) {
            items(mails, { it.ref.key }) { m ->
                MailRow(
                    m, contacts, m.messageId?.trim('<', '>') in linked, false, Modifier.animateItem(), swipe = actions,
                    person = { nav.person(m.fromAddress ?: m.from?.let { MailAddress.bare(it) }, m.from?.let { MailAddress.name(it) }.orEmpty()) }, hold = { held = m }, open = { nav.mail(m, mails) },
                )
            }
            if (now != null && !now.whole) item { Note(Icons.Offline, stringResource(R.string.search_offline), action = stringResource(R.string.try_again) to { hits = null; again++ }) }
            else if (now != null && mails.isEmpty() && !now.more) item { Empty(stringResource(R.string.nothing_found)) }
            if (q.isEmpty) item { LinkRow(Icons.Search, stringResource(R.string.search_all), stringResource(R.string.search_all_text)) { nav.controller.navigate(SearchRoute) } }
        }
    }

    when (choosing) {
        Narrow.PLACE -> FoldersSheet(accounts, q.place, { choosing = null }, everything = stringResource(R.string.all_mail)) { choosing = null; change(q.copy(place = it)) }
        Narrow.PERSON -> PersonSheet(contacts, q.addresses.isNotEmpty(), { choosing = null }) { choosing = null; change(q.copy(addresses = it)) }
        Narrow.TIME -> TimeSheet(q.from, q.until, { choosing = null }) { from, until -> choosing = null; change(q.copy(from = from, until = until)) }
        null -> {}
    }
    held?.let { m -> MailSheet(m, actions, { held = null }, select = null) { moving = listOf(m.ref) } }
    if (moving.isNotEmpty()) MoveSheet(moving, actions) { moving = emptyList() }
}

private enum class Narrow { PLACE, PERSON, TIME }

@Composable private fun whenLabel(from: LocalDate?, until: LocalDate?) = when {
    from != null && until != null -> dayName(from) + " – " + dayName(until)
    from != null -> stringResource(R.string.since, dayName(from))
    until != null -> stringResource(R.string.until, dayName(until))
    else -> stringResource(R.string.any_time)
}

/** Who wrote or got the mails: a contact, with all their addresses, or an address that is typed. */
@Composable private fun PersonSheet(contacts: List<app.caley.core.Contact>, on: Boolean, close: () -> Unit, pick: (List<String>) -> Unit) {
    var words by remember { mutableStateOf("") }
    Sheet(stringResource(R.string.from_or_to), close = close) {
        OutlinedTextField(words, { words = it }, Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp), label = { Text(stringResource(R.string.name_or_address)) }, singleLine = true)
        if (on) SheetOption(Icons.Close, stringResource(R.string.anybody)) { pick(emptyList()) }
        val typed = words.trim()
        // (the server takes a list with commas between)
        if ('@' in typed && typed.none { it == ',' || it.isWhitespace() }) SheetOption(Icons.Mail, typed) { pick(listOf(typed)) }
        for (c in contacts.filter { c -> c.emails.any { it.value.isNotBlank() } && (typed.isEmpty() || c.matches(typed)) }.sortedBy { it.name.lowercase() }.take(30)) PersonRow(c.name, c.emails.first().value, c) { pick(c.emails.map { it.value.trim() }.filter { it.isNotEmpty() && ',' !in it }) }
    }
}

@Composable private fun TimeSheet(from: LocalDate?, until: LocalDate?, close: () -> Unit, pick: (LocalDate?, LocalDate?) -> Unit) {
    val today = LocalDate.now()
    // (true: the first day, false: the last)
    var day by remember { mutableStateOf<Boolean?>(null) }
    Sheet(stringResource(R.string.when_sent), close = close) {
        SheetOption(Icons.Clock, stringResource(R.string.any_time), on = from == null && until == null) { pick(null, null) }
        for ((label, start) in listOf(R.string.touch_week to today.minusDays(7), R.string.touch_month to today.minusDays(30), R.string.touch_year to today.minusYears(1)))
            SheetOption(Icons.Calendar, stringResource(label), on = from == start && until == null) { pick(start, null) }
        SheetOption(Icons.Calendar, stringResource(R.string.first_day), from?.let { dayName(it) }.orEmpty()) { day = true }
        SheetOption(Icons.Calendar, stringResource(R.string.last_day), until?.let { dayName(it) }.orEmpty()) { day = false }
    }
    day?.let { first -> PickDay((if (first) from else until) ?: today, { day = null }) { d ->
        day = null
        // (a period that would end before it begins loses its other end)
        if (first) pick(d, until?.takeIf { it >= d }) else pick(from?.takeIf { it <= d }, d)
    } }
}
