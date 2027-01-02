package app.caley.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import app.caley.Caley
import app.caley.R
import app.caley.Topic
import app.caley.Writing
import app.caley.core.Account
import app.caley.core.Contact
import app.caley.core.FolderKind
import app.caley.core.Mail
import app.caley.core.MailAddress
import app.caley.core.MailLine
import app.caley.core.MailRef
import app.caley.core.MailView
import app.caley.core.OutgoingMail
import app.caley.core.Repository
import app.caley.core.UnreadCounts
import app.caley.core.archiveFor
import app.caley.core.asLines
import app.caley.core.mailboxTitle
import app.caley.core.byAddress
import app.caley.core.folderKind
import app.caley.core.inOrder
import app.caley.core.isDraft
import app.caley.core.isSent
import app.caley.core.toRead
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch

/** What one does with mails, from the list, the open mail and a selection alike. */
class MailActions(private val caley: Caley) {
    private val repo = caley.repo

    fun archive(refs: List<MailRef>) {
        val list = refs.filter { folderKind(it.mailbox) != FolderKind.ARCHIVE }
        if (list.isEmpty()) return caley.say(R.string.is_archived)
        caley.undoable(R.string.archived) { repo.archive(list) { caley.offline.kept(repo.mailboxes(it.account))?.mailboxes?.archiveFor(it) } }
    }

    fun delete(refs: List<MailRef>) { if (refs.isNotEmpty()) caley.undoable(R.string.deleted) { repo.delete(refs) } }
    fun move(refs: List<MailRef>, to: String) { caley.undoable(R.string.moved_to, boxName(to)) { repo.move(refs, to) } }
    fun spam(refs: List<MailRef>, spam: Boolean) { caley.undoable(if (spam) R.string.spam_done else R.string.no_spam_done) { repo.spam(refs, spam) } }
    fun read(mails: List<Mail>, on: Boolean) = caley.scope.launch { mails.filter { it.isRead != on }.forEach { repo.setFlag(it, MailView(it.account, it.mailbox), Repository.SEEN, on) } }
    /** A conversation: the star off all its mails that have one, else onto the newest. */
    fun star(mails: List<Mail>) { mails.filter { it.isFlagged }.ifEmpty { mails.take(1) }.forEach(::star) }
    fun star(mail: Mail) = caley.scope.launch { repo.setFlag(mail, MailView(mail.account, mail.mailbox), Repository.FLAGGED, !mail.isFlagged) }
}

fun boxName(name: String) = mailboxTitle(name.split('/').last())

@Composable fun folderLabel(name: String) = when (folderKind(name)) {
    FolderKind.INBOX -> stringResource(R.string.inbox)
    FolderKind.DRAFTS -> stringResource(R.string.drafts)
    FolderKind.SENT -> stringResource(R.string.sent)
    FolderKind.JUNK -> stringResource(R.string.junk)
    FolderKind.ARCHIVE -> if ('/' in name) boxName(name) else stringResource(R.string.archive_folder)
    FolderKind.TRASH -> stringResource(R.string.trash)
    FolderKind.FOLDER -> mailboxTitle(name).replace("/", " / ")
}

fun folderIcon(name: String) = when (folderKind(name)) {
    FolderKind.INBOX -> Icons.Inbox
    FolderKind.DRAFTS -> Icons.Compose
    FolderKind.SENT -> Icons.Send
    FolderKind.JUNK -> Icons.Spam
    FolderKind.ARCHIVE -> Icons.Archive
    FolderKind.TRASH -> Icons.Trash
    FolderKind.FOLDER -> Icons.Folder
}

private val keysSaver = listSaver<Set<String>, String>({ it.toList() }, { it.toSet() })

// null: every inbox
private val viewSaver = listSaver<MailView?, String>({ v -> if (v == null) emptyList() else listOf(v.account.orEmpty(), v.mailbox.orEmpty(), v.folder.orEmpty()) }, { l ->
    if (l.isEmpty()) null else MailView(l[0].ifEmpty { null }, l[1].ifEmpty { null }, l[2].ifEmpty { null })
})

@OptIn(ExperimentalMaterial3Api::class)
@Composable fun MailScreen() {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val repo = caley.repo
    val scope = rememberCoroutineScope()
    val actions = remember { MailActions(caley) }
    var view by rememberSaveable(stateSaver = viewSaver) { mutableStateOf<MailView?>(null) }
    var limit by rememberSaveable(view) { mutableIntStateOf(Repository.PAGE) }
    var folders by remember { mutableStateOf(false) }
    var held by remember { mutableStateOf<MailLine?>(null) }
    var moving by remember { mutableStateOf<List<MailRef>>(emptyList()) }
    var chosen by remember(view) { mutableStateOf(emptySet<MailRef>()) }
    // (the mails of the conversations that show theirs)
    var unfolded by rememberSaveable(view, stateSaver = keysSaver) { mutableStateOf(emptySet()) }

    val accountsLoad = load(repo.accounts, Topic.MAIL)
    val accounts = accountsLoad.value?.accounts.orEmpty()
    // (the swipe asks these for the archive)
    load(accounts.map { repo.mailboxes(it.id) }, Topic.MAIL)
    val views = view?.let { listOf(it) } ?: accounts.map { MailView(it.id, "INBOX") }
    val lists = load(views.map { repo.mails(it, limit) }, Topic.MAIL)
    val contacts = load(repo.contacts, Topic.CONTACTS).value?.contacts.orEmpty()
    val linked = load(repo.tasks(), Topic.TASKS).value.orEmpty().mapNotNullTo(HashSet()) { it.mailId }
    val gone = hidden()
    val unfinished by caley.writings.list.collectAsState()
    val offline by caley.isOffline.collectAsState()
    val mails = remember(lists.all, gone) { lists.all.flatMap { it.messages }.filter { it.ref.key !in gone } }
    val lines = remember(mails, unfolded) { mails.asLines(unfolded) }
    val more = lists.all.any { it.shown < it.total }
    val state = rememberLazyListState()
    val atEnd by remember { derivedStateOf { (state.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0) >= state.layoutInfo.totalItemsCount - 8 } }
    LaunchedEffect(atEnd, lines.size) { if (atEnd && lists.looked && lists.problem == null && lists.all.any { it.shown == limit && it.total > limit }) limit += Repository.PAGE }
    LaunchedEffect(view) { state.scrollToItem(0) }
    // the mails in sight are loaded before one is tapped
    LaunchedEffect(lines) {
        val refs = lines.associate { it.key to it.mail.ref }
        snapshotFlow { state.layoutInfo.visibleItemsInfo.mapNotNull { refs[it.key] } }.distinctUntilChanged()
            .collectLatest { seen -> delay(250); seen.chunked(3).forEach { some -> coroutineScope { some.forEach { launch { caley.ready(it) } } } } }
    }

    BackHandler(chosen.isNotEmpty()) { chosen = emptySet() }
    BackHandler(chosen.isEmpty() && view != null) { view = null }

    Box(Modifier.fillMaxSize()) {
        Column {
            if (chosen.isNotEmpty()) {
                val some = mails.filter { it.ref in chosen }
                TopBar(pluralStringResource(R.plurals.chosen, chosen.size, chosen.size), back = { chosen = emptySet() }, closes = true) {
                    Act(Icons.Archive, stringResource(R.string.archive)) { actions.archive(chosen.toList()); chosen = emptySet() }
                    Act(Icons.Trash, stringResource(R.string.delete)) { actions.delete(chosen.toList()); chosen = emptySet() }
                    val anyNew = some.any { !it.isRead }
                    Act(if (anyNew) Icons.MailOpen else Icons.Mail, stringResource(if (anyNew) R.string.mark_read else R.string.mark_unread)) { actions.read(some, anyNew); chosen = emptySet() }
                    if (some.map { it.account }.distinct().size == 1) Act(Icons.Folder, stringResource(R.string.move)) { moving = chosen.toList(); chosen = emptySet() }
                }
            } else TopBar(title(view, accounts), titleTap = { folders = true }) {
                Act(Icons.Search, stringResource(R.string.search)) { nav.controller.navigate(MailSearchRoute(account = view?.account, mailbox = view?.mailbox, folder = view?.folder)) }
            }
            if (offline) Note(Icons.Offline, stringResource(R.string.offline))
            var pulled by remember { mutableStateOf(false) }
            PullToRefreshBox(pulled, { scope.launch { pulled = true; accountsLoad.refresh(); lists.refresh(); pulled = false } }, Modifier.weight(1f)) {
                LazyColumn(Modifier.fillMaxSize(), state, contentPadding = PaddingValues(bottom = 96.dp)) {
                    if (view == null) items(unfinished.orEmpty().filter { !it.held }, { "writing " + it.id }) { w ->
                        SwipeRow(null, SwipeAction(Icons.Trash, stringResource(R.string.discard), Swipe.delete) { caley.scope.launch { caley.writings.remove(w.id) } }, Modifier.animateItem()) {
                            LinkRow(Icons.Compose, w.mail.subject.ifBlank { stringResource(R.string.no_subject) }, stringResource(R.string.not_sent_yet)) { nav.controller.navigate(WriteRoute(w.id)) }
                        }
                    }
                    items(lines, { it.key }) { line ->
                        val m = line.mail
                        // (what came from another folder is shown, and opened, but no part of what is done to this one's mails)
                        val here = line.kind != MailLine.Kind.PART || !m.elsewhere
                        val refs = line.mails.map { it.ref }
                        val isChosen = chosen.containsAll(refs)
                        val choose = { if (here) chosen = if (isChosen) chosen - refs.toSet() else chosen + refs }
                        MailRow(
                            line, contacts, line.all.any { it.messageId?.trim('<', '>') in linked }, isChosen, Modifier.animateItem().onTouch { caley.contentRead(m.ref)?.let { caley.mailPages.expect(caley, m.ref, it) } },
                            swipe = if (chosen.isNotEmpty() || !here) null else actions, person = { nav.person(line.face.fromAddress ?: line.face.from?.let { MailAddress.bare(it) }, line.face.from?.let { MailAddress.name(it) }.orEmpty()) },
                            hold = { if (chosen.isEmpty()) held = line else choose() },
                            open = {
                                if (chosen.isNotEmpty()) choose()
                                else if (line.open) unfolded = line.folding(unfolded)
                                else {
                                    if (line.kind == MailLine.Kind.TALK) unfolded = line.unfolding(unfolded)
                                    nav.mail(m, mails.asLines(unfolded).toRead())
                                }
                            },
                        )
                    }
                    if (lines.isEmpty() && unfinished.isNullOrEmpty()) item {
                        if (accountsLoad.looked && accountsLoad.value != null && accounts.isEmpty()) Empty(stringResource(R.string.no_accounts))
                        else if (lists.looked && views.isNotEmpty()) Empty(stringResource(if (lists.problem == null) R.string.no_mail else R.string.nothing_kept))
                    }
                    else if (mails.isNotEmpty() && lists.looked && more && lists.problem != null) item { Empty(stringResource(R.string.more_online)) }
                }
            }
        }
        if (chosen.isEmpty()) Fab(Icons.Compose, stringResource(R.string.write), stringResource(R.string.new_message), Modifier.align(Alignment.BottomEnd), expanded = !state.canScrollBackward || !state.lastScrolledForward) { nav.write(Writing(OutgoingMail(identity = defaultIdentity(caley, view?.account)))) }
    }

    if (folders) FoldersSheet(accounts, view, { folders = false }) { view = it; folders = false }
    held?.let { l -> MailSheet(l.mail, actions, { held = null }, select = if (l.mails.all { !it.elsewhere }) ({ chosen = l.mails.mapTo(HashSet()) { it.ref } }) else null, all = l.mails) { moving = l.mails.map { it.ref } } }
    if (moving.isNotEmpty()) MoveSheet(moving, actions) { moving = emptyList() }
}

/** A finger that stays where it came down for a moment, as one that taps does and one that scrolls does not. */
@Composable private fun Modifier.onTouch(act: () -> Unit): Modifier {
    val now by rememberUpdatedState(act)
    return pointerInput(Unit) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            // (true: lifted, null: still there)
            val still = withTimeoutOrNull(30) {
                while (true) {
                    val at = awaitPointerEvent(PointerEventPass.Initial).changes.firstOrNull { it.id == down.id } ?: return@withTimeoutOrNull false
                    if ((at.position - down.position).getDistance() > viewConfiguration.touchSlop / 2) return@withTimeoutOrNull false
                    if (!at.pressed) return@withTimeoutOrNull true
                }
                @Suppress("UNREACHABLE_CODE") false
            }
            if (still != false) now()
        }
    }
}

private fun <T> toggle(set: Set<T>, item: T) = if (item in set) set - item else set + item

fun defaultIdentity(caley: Caley, account: String?): String {
    val all = caley.offline.kept(caley.repo.identities)?.identities.orEmpty()
    val own = all.filter { it.account == account }.ifEmpty { all }
    return (own.firstOrNull { it.isDefault } ?: own.firstOrNull())?.id.orEmpty()
}

@Composable private fun title(view: MailView?, accounts: List<Account>): String {
    val caley = LocalCaley.current
    val folders = load(caley.repo.folders).value?.folders.orEmpty()
    return when {
        view == null -> stringResource(if (accounts.size > 1) R.string.all_inboxes else R.string.inbox)
        view.folder != null -> folders.firstOrNull { it.id == view.folder }?.name.orEmpty()
        else -> folderLabel(view.mailbox!!)
    }
}

/** whom a mail's row names: the sender, in one's own mail whom it went to */
@Composable fun mailName(m: Mail): String = if (m.isSent() || m.isDraft()) stringResource(R.string.to, m.to.joinToString(", ") { MailAddress.name(it) }.ifEmpty { "…" })
else m.from?.let { MailAddress.name(it) } ?: stringResource(R.string.unknown_sender)

/** A mail by itself ([MailRow] of a line for a list with conversations). */
@Composable fun MailRow(
    m: Mail, contacts: List<Contact>, linked: Boolean, chosen: Boolean, modifier: Modifier = Modifier, swipe: MailActions?, person: () -> Unit, hold: () -> Unit, open: () -> Unit,
) = MailRow(MailLine(m.ref.key, MailLine.Kind.MAIL, m, listOf(m)), contacts, linked, chosen, modifier, swipe, person, hold, open)

@Composable fun MailRow(
    line: MailLine, contacts: List<Contact>, linked: Boolean, chosen: Boolean, modifier: Modifier = Modifier, swipe: MailActions?, person: () -> Unit, hold: () -> Unit, open: () -> Unit,
) {
    val m = line.newest
    val talk = line.kind == MailLine.Kind.TALK
    val part = line.kind == MailLine.Kind.PART
    val face = line.face
    val isRead = line.isRead
    val me = stringResource(R.string.me)
    val unknown = stringResource(R.string.unknown_sender)
    val name = if (talk) line.who.joinToString(", ") { it?.ifEmpty { unknown } ?: me } else mailName(m)
    val who = mailName(face)
    val unfolds = stringResource(if (line.open) R.string.unfolded else R.string.folded)
    val row = @Composable {
        Row(
            Modifier.background(if (chosen) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.background)
                .tapOrHold(stringResource(R.string.more), hold, open).semantics { selected = chosen; if (talk) stateDescription = unfolds }.heightIn(min = if (part) 60.dp else 72.dp).padding(start = if (part) 22.dp else 0.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.clickable(role = Role.Button, onClickLabel = stringResource(R.string.open_person, who)) { if (chosen) open() else person() }.padding(horizontal = 14.dp, vertical = 12.dp)) {
                if (chosen) Box(Modifier.size(if (part) 36.dp else 48.dp).background(MaterialTheme.colorScheme.primary, CircleShape), Alignment.Center) { Icon(Icons.Check, null, tint = MaterialTheme.colorScheme.onPrimary) }
                else Avatar(MailAddress.name(if (face.isSent()) face.to.firstOrNull() ?: who else face.from ?: who), contacts.byAddress(face.fromAddress ?: face.from?.let { MailAddress.bare(it) }), if (part) 36.dp else 48.dp)
            }
            Column(Modifier.weight(1f).padding(end = 18.dp, top = 10.dp, bottom = 10.dp), Arrangement.spacedBy(1.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(name, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge, fontWeight = if (isRead) FontWeight.Normal else FontWeight.Bold)
                    if (talk) Count(line)
                    Text(
                        mailTime(line.sentAt), style = MaterialTheme.typography.bodySmall, fontWeight = if (isRead) FontWeight.Normal else FontWeight.SemiBold,
                        color = if (isRead) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.primary,
                    )
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    val unread = stringResource(R.string.unread)
                    Text(
                        if (part && line.subject == "") folderLabel(m.mailbox) else line.subject?.ifBlank { null } ?: stringResource(R.string.no_subject), Modifier.weight(1f).semantics { if (!isRead) contentDescription = "$unread: ${line.subject.orEmpty()}" },
                        maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium, fontWeight = if (isRead) FontWeight.Normal else FontWeight.SemiBold,
                        color = if (isRead) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                    )
                    val tint = MaterialTheme.colorScheme.onSurfaceVariant
                    if (m.isAnswered) Icon(Icons.Reply, stringResource(R.string.answered), Modifier.size(15.dp), tint)
                    if (m.isForwarded) Icon(Icons.Forward, stringResource(R.string.passed_on), Modifier.size(15.dp), tint)
                    if (m.isEncrypted) Icon(Icons.Lock, stringResource(R.string.encrypted), Modifier.size(15.dp), tint)
                    if (line.hasAttachments) Icon(Icons.Clip, stringResource(R.string.has_attachments), Modifier.size(15.dp), tint)
                    if (linked) Icon(Icons.Link, stringResource(R.string.has_task), Modifier.size(15.dp), MaterialTheme.colorScheme.primary)
                    if (line.isFlagged) Icon(Icons.Star, stringResource(R.string.starred), Modifier.size(15.dp), MaterialTheme.colorScheme.primary)
                }
            }
        }
    }
    if (swipe == null) Box(modifier) { row() } else SwipeRow(
        SwipeAction(Icons.Archive, stringResource(R.string.archive), Swipe.done) { swipe.archive(line.mails.map { it.ref }) },
        SwipeAction(Icons.Trash, stringResource(R.string.delete), Swipe.delete) { swipe.delete(line.mails.map { it.ref }) }, modifier, row,
    )
}

/** How many mails a conversation has, and whether they are shown below it. */
@Composable private fun Count(line: MailLine) {
    val said = pluralStringResource(R.plurals.messages, line.all.size, line.all.size)
    Row(
        Modifier.background(MaterialTheme.colorScheme.surfaceContainerHighest, CircleShape).padding(start = 8.dp, end = 4.dp, top = 1.dp, bottom = 1.dp).clearAndSetSemantics { contentDescription = said },
        Arrangement.spacedBy(2.dp), Alignment.CenterVertically,
    ) {
        Text("${line.all.size}", style = MaterialTheme.typography.labelMedium)
        Icon(Icons.Down, null, Modifier.size(14.dp).rotate(if (line.open) 180f else 0f))
    }
}

private fun UnreadCounts?.of(v: MailView) = if (v.folder != null) this?.folders?.get(v.folder) ?: 0 else this?.mailboxes?.get(v.account)?.get(v.mailbox) ?: 0

/** [everything]: what stands in the place of the inboxes, and is `null` to `pick` as they are */
@Composable fun FoldersSheet(accounts: List<Account>, now: MailView?, close: () -> Unit, everything: String? = null, pick: (MailView?) -> Unit) {
    val repo = LocalCaley.current.repo
    val boxes = load(accounts.map { repo.mailboxes(it.id) }, Topic.MAIL)
    val unread = load(repo.unread, Topic.MAIL).value
    val virtual = load(repo.folders).value?.folders.orEmpty()
    fun count(n: Int) = if (n > 0) "$n" else ""
    Sheet(stringResource(R.string.mailboxes), close = close) {
        if (everything != null) SheetOption(Icons.Mail, everything, on = now == null) { pick(null) }
        else SheetOption(Icons.Inbox, stringResource(if (accounts.size > 1) R.string.all_inboxes else R.string.inbox), count(accounts.sumOf { unread.of(MailView(it.id, "INBOX")) }), on = now == null) { pick(null) }
        for (f in virtual) MailView(folder = f.id).let { v -> SheetOption(Icons.Folder, f.name, count(unread.of(v)), on = now == v) { pick(v) } }
        for (a in accounts) {
            Head(a.name.ifBlank { a.username })
            for (b in boxes[repo.mailboxes(a.id)]?.mailboxes.orEmpty().inOrder()) MailView(a.id, b.name).let { v ->
                SheetOption(folderIcon(b.name), folderLabel(b.name), count(unread.of(v)), on = now == v) { pick(v) }
            }
        }
    }
}

/** [all]: the mails of the conversation that [m] stands for. */
@Composable fun MailSheet(m: Mail, actions: MailActions, close: () -> Unit, select: (() -> Unit)?, all: List<Mail> = listOf(m), move: () -> Unit) {
    val nav = LocalNav.current
    val then = { act: () -> Unit -> { close(); act() } }
    val junk = folderKind(m.mailbox) == FolderKind.JUNK
    val read = all.all { it.isRead }
    Sheet(m.subject?.ifBlank { null } ?: stringResource(R.string.no_subject), if (all.size > 1) pluralStringResource(R.plurals.messages, all.size, all.size) else mailName(m), close) {
        SheetOption(Icons.Turn, stringResource(R.string.turn_into), stringResource(R.string.turn_into_text), onClick = then { nav.over = Over.TurnInto(m, null) })
        SheetOption(if (read) Icons.Mail else Icons.MailOpen, stringResource(if (read) R.string.mark_unread else R.string.mark_read), onClick = then { actions.read(all, !read) })
        SheetOption(Icons.Star, stringResource(if (all.any { it.isFlagged }) R.string.unstar else R.string.star), onClick = then { actions.star(all) })
        SheetOption(Icons.Folder, stringResource(R.string.move), onClick = then(move))
        SheetOption(Icons.Spam, stringResource(if (junk) R.string.no_spam else R.string.spam), onClick = then { actions.spam(all.map { it.ref }, !junk) })
        if (select != null) SheetOption(Icons.Select, stringResource(R.string.select_several), onClick = then(select))
    }
}

@Composable fun MoveSheet(refs: List<MailRef>, actions: MailActions, done: () -> Unit = {}, close: () -> Unit) {
    val repo = LocalCaley.current.repo
    val boxes = load(repo.mailboxes(refs.first().account)).value?.mailboxes.orEmpty().inOrder()
    Sheet(stringResource(R.string.move_to), close = close) {
        for (b in boxes) if (refs.any { it.mailbox != b.name }) SheetOption(folderIcon(b.name), folderLabel(b.name)) { close(); actions.move(refs.filter { it.mailbox != b.name }, b.name); done() }
    }
}
