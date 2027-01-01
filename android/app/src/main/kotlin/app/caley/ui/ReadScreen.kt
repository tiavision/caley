package app.caley.ui

import android.annotation.SuppressLint
import android.graphics.Color as AndroidColor
import android.view.ContextThemeWrapper
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import app.caley.Caley
import app.caley.Encryption
import app.caley.OpenedMail
import app.caley.R
import app.caley.Topic
import app.caley.Writings
import app.caley.core.ComposeMode
import app.caley.core.ContactDraft
import app.caley.core.FileKind
import app.caley.core.FolderKind
import app.caley.core.Html
import app.caley.core.HttpError
import app.caley.core.Mail
import app.caley.core.MailAddress
import app.caley.core.MailContent
import app.caley.core.MailRef
import app.caley.core.MailView
import app.caley.core.Repository
import app.caley.core.SignedOut
import app.caley.core.Target
import app.caley.core.byAddress
import app.caley.core.folderKind
import app.caley.core.isDraft
import app.caley.core.isSent
import app.caley.imageType
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import java.io.ByteArrayInputStream
import java.io.IOException

@Composable fun ReadScreen(ref: MailRef) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val actions = remember { MailActions(caley) }
    val among = remember { if (ref in caley.reading) caley.reading else listOf(ref) }
    val pager = rememberPagerState(among.indexOf(ref)) { among.size }
    val now = among[pager.settledPage]
    val mail = mailOf(now, load(caley.repo.mail(now), Topic.MAIL))
    val content = remember { androidx.compose.runtime.mutableStateMapOf<MailRef, MailContent>() }
    val opened = remember { androidx.compose.runtime.mutableStateMapOf<MailRef, OpenedMail>() }
    var moving by remember { mutableStateOf(false) }
    var sources by remember { mutableStateOf<Set<String>?>(null) }
    val answer = rememberAnswer()
    // read once it is looked at, not while swiping past
    LaunchedEffect(now, mail != null) { if (mail != null && !mail.isRead) { delay(600); caley.scope.launch { caley.repo.setFlag(mail, MailView(mail.account, mail.mailbox), Repository.SEEN, true) } } }

    // the ones a swipe away stand there when it comes
    var beside by remember { mutableStateOf(false) }
    LaunchedEffect(now) {
        delay(600)
        for (i in listOf(pager.settledPage + 1, pager.settledPage - 1)) among.getOrNull(i)?.let { caley.ready(it) }
        beside = true
    }

    Column(Modifier.fillMaxSize()) {
        TopBar(if (among.size > 1) stringResource(R.string.n_of_m, pager.settledPage + 1, among.size) else "", back = nav::back) {
            if (mail != null) {
                Act(Icons.Mail, stringResource(R.string.mark_unread)) { actions.read(listOf(mail.copy(isRead = true)), false); nav.back() }
                var more by remember { mutableStateOf(false) }
                Box {
                    Act(Icons.More, stringResource(R.string.more)) { more = true }
                    DropdownMenu(more, { more = false }) {
                        @Composable fun item(icon: androidx.compose.ui.graphics.vector.ImageVector, label: Int, act: () -> Unit) = DropdownMenuItem({ Text(stringResource(label)) }, { more = false; act() }, leadingIcon = { Icon(icon, null, Modifier.size(20.dp)) })
                        val c = content[now] ?: caley.contentRead(now)
                        if (c != null && (!c.closed || opened[now] != null)) {
                            item(Icons.ReplyAll, R.string.reply_all) { answer(ComposeMode.REPLY_ALL, mail, c, opened[now]) }
                            item(Icons.Forward, R.string.forward) { answer(ComposeMode.FORWARD, mail, c, opened[now]) }
                        }
                        item(Icons.Star, if (mail.isFlagged) R.string.unstar else R.string.star) { actions.star(mail) }
                        item(Icons.Folder, R.string.move) { moving = true }
                        (opened[now]?.content ?: c)?.imageOrigins?.ifEmpty { null }?.let { from -> item(Icons.Image, R.string.image_sources) { sources = from } }
                        val junk = folderKind(mail.mailbox) == FolderKind.JUNK
                        item(Icons.Spam, if (junk) R.string.no_spam else R.string.spam) { nav.back(); actions.spam(listOf(now), !junk) }
                        item(Icons.Open, R.string.open_in_browser) { nav.browse(webUrl(caley, now)) }
                    }
                }
            }
        }
        Box(Modifier.weight(1f)) {
            HorizontalPager(pager, Modifier.fillMaxSize(), beyondViewportPageCount = if (beside) 1 else 0, key = { among[it].key }, verticalAlignment = Alignment.Top) { i ->
                MailPage(among[i], near = kotlin.math.abs(i - pager.settledPage) <= (if (beside) 1 else 0), current = i == pager.settledPage, { sources = it }, opened = { if (it == null) opened.remove(among[i]) else opened[among[i]] = it }) { content[among[i]] = it }
            }
            if (mail != null) ActionBar(Modifier.align(Alignment.BottomCenter)) {
                val c = content[now] ?: caley.contentRead(now)
                if (mail.isDraft()) BarButton(Icons.Compose, stringResource(R.string.edit_draft), main = true, text = true, enabled = c != null && !c.closed) { c?.let { answer(null, mail, it, null) } }
                else BarButton(Icons.Reply, stringResource(R.string.reply), main = true, text = true, enabled = c != null && (!c.closed || opened[now] != null)) { c?.let { answer(ComposeMode.REPLY, mail, it, opened[now]) } }
                if (!mail.isDraft()) BarButton(Icons.Turn, stringResource(R.string.turn_into), text = true) { nav.over = Over.TurnInto(mail, c?.takeIf { !it.closed }) }
                if (!mail.isDraft()) BarButton(Icons.Archive, stringResource(R.string.archive)) { nav.back(); actions.archive(listOf(now)) }
                BarButton(Icons.Trash, stringResource(R.string.delete)) { nav.back(); actions.delete(listOf(now)) }
            }
        }
    }
    sources?.let { ImageSources(it) { sources = null } }
    if (moving) MoveSheet(listOf(now), actions, nav::back) { moving = false }
}

private fun webUrl(caley: Caley, ref: MailRef) = caley.client.url("/mail/", "account_id" to ref.account, "mailbox" to ref.mailbox, "uid" to ref.uid).toString()

/** Opens the reply screen for a mail; with no mode, a draft to go on with. */
@Composable private fun rememberAnswer(): (ComposeMode?, Mail, MailContent, OpenedMail?) -> Unit {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var busy by remember { mutableStateOf(false) }
    val attempt = rememberAttempt()
    return { mode, mail, content, opened ->
        if (!busy) scope.launch {
            busy = true
            val identities = caley.offline.kept(caley.repo.identities)?.identities.orEmpty()
            if (opened != null && mode != null) attempt { nav.write(caley.encryption.answer(mode, mail.ref, identities)) }?.let { caley.say(R.string.said, it) } else try {
                val date = mail.sentAt?.let { android.text.format.DateUtils.formatDateTime(context, it * 1000, android.text.format.DateUtils.FORMAT_SHOW_DATE or android.text.format.DateUtils.FORMAT_SHOW_YEAR or android.text.format.DateUtils.FORMAT_SHOW_TIME) }.orEmpty()
                nav.write(if (mode == null) caley.writings.draft(mail, content, identities) else caley.writings.answer(mode, mail, content, identities, date))
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // an attachment that goes along could not be loaded
                caley.say(R.string.needs_connection)
            }
            busy = false
        }
    }
}

/** The mail as the phone or the server has it; until then as the list said it is. */
@Composable private fun mailOf(ref: MailRef, loaded: Loaded<Mail>): Mail? = loaded.value ?: LocalCaley.current.listed[ref].takeIf { !loaded.looked || loaded.problem != null }

private sealed interface Reading {
    data object Busy : Reading
    data class Here(val content: MailContent) : Reading
    data class Failed(val offline: Boolean) : Reading
}

@Composable private fun MailPage(ref: MailRef, near: Boolean, current: Boolean, sources: (Set<String>) -> Unit, opened: (OpenedMail?) -> Unit, read: (MailContent) -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val repo = caley.repo
    val loaded = load(repo.mail(ref), Topic.MAIL)
    val mail = mailOf(ref, loaded)
    var again by remember { mutableIntStateOf(0) }
    val content by produceState<Reading>(caley.contentRead(ref)?.let { Reading.Here(it) } ?: Reading.Busy, ref, again) {
        (value as? Reading.Here)?.let { read(it.content); return@produceState }
        value = try {
            Reading.Here(caley.content(ref).also(read))
        } catch (e: HttpError) {
            Reading.Failed(false)
        } catch (_: IOException) {
            Reading.Failed(true)
        } catch (_: SignedOut) {
            Reading.Failed(true)
        }
    }
    val contacts = load(repo.contacts, Topic.CONTACTS).value?.contacts.orEmpty()
    var stands by rememberSaveable { mutableStateOf(false) }
    var secret by remember { mutableStateOf<OpenedMail?>(null) }
    // an invitation stands over the text, which waits a moment for it
    var invited by remember { mutableStateOf<ReadInvitation?>(null) }
    var replied by remember { mutableStateOf<ReadReply?>(null) }
    var asked by remember { mutableStateOf(false) }
    val inside = secret?.files?.firstOrNull { FileKind.of(it.type, it.name) == FileKind.EVENTS && it.size <= Writings.MOST_READ }?.name
    val invitation = mail?.attachments?.firstOrNull { FileKind.of(it.contentType, it.filename) == FileKind.EVENTS && it.size <= Writings.MOST_READ }?.filename
    val inviting = invitation != null
    LaunchedEffect(invitation, inside, near) {
        // (gone with what was decrypted)
        if (inside == null && invited?.secret == true) invited = null
        if (inside == null && replied?.secret == true) replied = null
        if (near && (invitation ?: inside) != null) try {
            val file = if (inside != null) caley.encryption.file(ref, inside) else caley.client.get(repo.attachmentUrl(ref, invitation!!))!!.first
            // (one's own, in the sent mail or back from somebody, is not answered)
            val mine = caley.offline.kept(repo.identities)?.identities.orEmpty().map { it.email }
            val read = repo.invitation(file, ref)
            invited = read.invitation?.takeIf { !it.isOwn(mine) }?.let { ReadInvitation(it, file, inside != null) }
            replied = read.reply?.takeIf { it.event != null }?.let { ReadReply(it, file, inside != null) }
        } catch (_: IOException) { } catch (_: HttpError) { } catch (_: SignedOut) { } catch (_: app.caley.EncryptionError) { } catch (_: app.caley.NotUnlocked) { }  // (it is an attachment still)
        if (near) asked = true
    }
    LaunchedEffect(inviting) { delay(1500); asked = true }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        if (mail == null) {
            if (loaded.looked) Empty(stringResource(if (loaded.problem == app.caley.core.Fetched.Offline) R.string.needs_connection else R.string.not_here)) else Patience()
            return@Column
        }
        Text(secret?.subject?.ifBlank { null } ?: mail.subject?.ifBlank { null } ?: stringResource(R.string.no_subject), Modifier.padding(horizontal = 12.dp).padding(top = 4.dp).semantics { heading() }, style = MaterialTheme.typography.headlineSmall)
        Header(mail, contacts.byAddress(mail.fromAddress))
        SenderNotes(mail)
        invited?.let { i -> if (!i.secret || secret != null) InvitationCard(mail, i) { invited = it } }
        replied?.let { r -> if (!r.secret || secret != null) ReplyCard(mail, r) { replied = it } }
        when (val c = content) {
            Reading.Busy -> Patience()
            is Reading.Failed -> Note(Icons.Offline, stringResource(if (c.offline) R.string.needs_connection else R.string.server_trouble), action = stringResource(R.string.try_again) to { again++ })
            is Reading.Here -> {
                if (c.content.closed) Closed(ref, c.content, near, current, sources, { secret = it; opened(it) }) { stands = true }
                else if (inviting && !asked) Patience()
                else { if (c.content.pgp == MailContent.Pgp.SIGNED && near) Signed(ref); Body(ref, c.content, near, sources) { stands = true } }
            }
        }
        // what is below the text comes once that stands there, instead of being pushed down by it
        if (stands || content is Reading.Failed || (content as? Reading.Here)?.content?.closed == true) {
            val c = (content as? Reading.Here)?.content
            if (mail.attachments.isNotEmpty() || secret != null) Attachments(if (c?.closed != true) mail else mail.copy(attachments = mail.attachments.filter { a -> secret.let { if (it == null) !c.encrypted else a.filename in it.attachments } }), secret?.content ?: c, secret)
            ConnectedToMail(mail)
        }
        Spacer(Modifier.height(120.dp))
    }
}

@Composable fun Busy() = Box(Modifier.fillMaxWidth().padding(48.dp), Alignment.Center) { CircularProgressIndicator() }

/** That something is on its way, once it takes long enough to be asked about. */
@Composable private fun Patience() {
    val late by produceState(false) { delay(400); value = true }
    if (late) Busy()
}

@Composable private fun Header(mail: Mail, contact: app.caley.core.Contact?) {
    val nav = LocalNav.current
    var all by remember { mutableStateOf(false) }
    val from = mail.from?.let { MailAddress.name(it) } ?: stringResource(R.string.unknown_sender)
    Row(Modifier.fillMaxWidth().padding(start = 4.dp, end = 12.dp, top = 6.dp, bottom = 6.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
        Box(Modifier.clip(CircleShape).clickable(role = Role.Button, onClickLabel = stringResource(R.string.open_person, from)) { nav.person(mail.fromAddress, from) }.padding(8.dp)) { Avatar(from, contact) }
        Column(Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).clickable(onClickLabel = stringResource(R.string.details)) { all = !all }.padding(vertical = 4.dp)) {
            Text(from, style = MaterialTheme.typography.titleMedium)
            Text(fullTime(mail.sentAt), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            if (!all) Text(stringResource(R.string.to, mail.to.joinToString(", ") { MailAddress.name(it) }), maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
    if (all) SelectionContainer(Modifier.padding(horizontal = 12.dp).padding(bottom = 8.dp)) {
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            @Composable fun line(label: Int, value: List<String>) { if (value.isNotEmpty()) Text(stringResource(label) + ": " + value.joinToString(", "), style = MaterialTheme.typography.bodyMedium) }
            line(R.string.from, listOfNotNull(mail.from))
            line(R.string.to_label, mail.to)
            line(R.string.cc, mail.cc)
            line(R.string.bcc, mail.bcc)
            line(R.string.reply_to, mail.replyTo)
        }
    }
}

/** What the web's code says of a mail's encryption and signature. */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable private fun Badges(mail: OpenedMail, whole: () -> Unit) {
    val e = LocalCaley.current.encryption
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    val attempt = rememberAttempt()
    var problem by remember { mutableStateOf<String?>(null) }
    if (mail.badges.isNotEmpty()) androidx.compose.foundation.layout.FlowRow(Modifier.padding(horizontal = 12.dp, vertical = 4.dp), Arrangement.spacedBy(14.dp)) {
        for (b in mail.badges) Row(horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
            val tint = if (b.good) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error
            Icon(if (b.id == "encrypted") Icons.Lock else if (b.good) Icons.Shield else Icons.Warn, null, Modifier.size(15.dp), tint)
            Text(b.text, style = MaterialTheme.typography.labelMedium, color = tint)
        }
    }
    if (mail.sender.isNotEmpty()) Note(Icons.Sign, stringResource(R.string.signed_by, mail.sender), warn = true)
    if (mail.ownKey == "unlock") Note(Icons.Sign, stringResource(R.string.own_key_unlock), action = stringResource(R.string.vault_unlock_button) to { scope.launch { problem = attempt { e.unlock() } }; Unit })
    else if (mail.ownKey.isNotEmpty()) Note(Icons.Sign, stringResource(R.string.own_key_add), action = stringResource(R.string.set_up) to nav::encryption)
    problem?.let { if (mail.ownKey.isNotEmpty()) Note(Icons.Warn, it, warn = true) }
    if (mail.pending) Note(Icons.Sign, stringResource(R.string.signature_pending, android.text.format.Formatter.formatShortFileSize(LocalContext.current, mail.wholeSize ?: 0)), action = stringResource(R.string.verify) to whole)
}

/** A signature beside a mail's text, which stands there already. */
@Composable private fun Signed(ref: MailRef) {
    val caley = LocalCaley.current
    var asking by remember { mutableStateOf(Encryption.Asking()) }
    val attempt = rememberAttempt()
    // (read again once the vault is open: it says which keys are the user's own)
    val vault by caley.encryption.state.collectAsState()
    val mail by produceState(caley.encryption.known(ref), asking, vault?.unlocked == true) { attempt { value = caley.encryption.read(ref, asking) } }
    mail?.let { Badges(it) { asking = Encryption.Asking(whole = true) } }
}

/** A mail whose text has to be opened: with the vault, or out of its signature. */
@Composable private fun Closed(ref: MailRef, content: MailContent, near: Boolean, current: Boolean, sources: (Set<String>) -> Unit, opened: (OpenedMail?) -> Unit, stands: () -> Unit) {
    val e = LocalCaley.current.encryption
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    if (content.pgp == MailContent.Pgp.FOREIGN) return Note(Icons.Lock, stringResource(R.string.encrypted_foreign))
    val vault by e.state.collectAsState()
    val inline = content.pgp == MailContent.Pgp.INLINE
    val ready = inline || vault?.unlocked == true
    val attempt = rememberAttempt()
    var asking by remember { mutableStateOf(Encryption.Asking()) }
    var problem by remember { mutableStateOf<String?>(null) }
    var again by remember { mutableIntStateOf(0) }
    val mail by produceState(if (ready) e.known(ref, asking) else null, ready, asking, again, near) {
        // (gone the moment the vault is locked; still there while a part of it is opened)
        if (!ready) value = null
        if (near) problem = attempt { if (ready) value = e.read(ref, asking) else if (e.state.value == null || again > 0) e.refresh() }
    }
    LaunchedEffect(mail) { opened(mail?.takeIf { !it.locked && it.content.parts.isNotEmpty() }) }
    val unlock = { scope.launch { problem = attempt { e.unlock() } }; Unit }
    // asked for once when it is opened, not again after it was refused
    var asked by rememberSaveable { mutableStateOf(false) }
    val locked = !ready && vault?.member == true
    LaunchedEffect(current, vault?.waiting?.isNotEmpty() == true) { if (current) e.await() }
    LaunchedEffect(locked, current) { if (locked && current && !asked) { asked = true; unlock() } }
    val m = mail
    if (m?.decrypted == true) Unseen()
    problem?.let { Note(Icons.Warn, it, warn = true, action = if (locked) null else stringResource(R.string.try_again) to { again++ }) }
    when {
        m != null -> {
            Badges(m) { asking = asking.copy(whole = true) }
            if (m.error.isNotEmpty()) Note(Icons.Warn, m.error, warn = true)
            if (m.content.parts.isNotEmpty() || m.error.isEmpty()) Body(ref, m.content, near, sources, secret = m.decrypted, openPart = { asking = asking.copy(open = asking.open + it) }, stands = stands)
        }
        ready || vault == null -> if (problem == null) Patience()
        !e.supported -> Ask(Icons.Lock, stringResource(R.string.vault_old_phone))
        locked -> Ask(Icons.Lock, stringResource(R.string.encrypted_locked), stringResource(R.string.vault_unlock_button), act = unlock)
        vault?.waiting?.isNotEmpty() == true -> Ask(Icons.Lock, stringResource(R.string.encrypted_waiting), stringResource(R.string.show), act = nav::encryption)
        else -> Ask(Icons.Lock, stringResource(R.string.encrypted_text), stringResource(R.string.set_up), act = nav::encryption)
    }
}

private fun domain(address: String?) = address?.substringAfterLast('@')?.lowercase()

/** What is odd about the sender, by what the server found (its email/sender.rs); nothing when nothing is. */
@Composable private fun SenderNotes(mail: Mail) {
    if (mail.isSent() || mail.isDraft()) return
    val s = mail.sender
    val address = mail.fromAddress.orEmpty()
    val warnings = buildList {
        if (s?.auth?.result == "fail") add(stringResource(R.string.warn_auth, domain(address).orEmpty()))
        s?.impersonates?.let { add(if (it.own) stringResource(R.string.warn_own_name, address) else stringResource(R.string.warn_name, it.name, it.addresses.joinToString(", "), address)) }
        s?.resembles?.let { add(stringResource(R.string.warn_resembles, domain(address).orEmpty(), it)) }
        val home = domain(address)
        val other = mail.replyTo.mapNotNull { MailAddress.bare(it) }.firstOrNull { r -> val d = domain(r)!!; home != null && d != home && !d.endsWith(".$home") && !home.endsWith(".$d") }
        if (other != null) add(stringResource(R.string.warn_reply_to, other))
    }
    if (warnings.isNotEmpty()) Note(Icons.Warn, warnings.joinToString("\n\n"), warn = true)
    else if (s?.known == "new") Text(stringResource(R.string.first_message, address), Modifier.padding(horizontal = 12.dp, vertical = 4.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable private fun Body(ref: MailRef, content: MailContent, near: Boolean, sources: (Set<String>) -> Unit, secret: Boolean = false, openPart: (String) -> Unit = {}, stands: () -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val origins = load(caley.repo.origins)
    val ignored = load(caley.repo.ignoredOrigins)
    val wanted = content.imageOrigins
    // (a moment: the mail would be drawn twice otherwise)
    if (wanted.isNotEmpty() && origins.value == null && !origins.looked) return Patience()
    // only those of this mail: another one allowed changes nothing here
    // (an image of a decrypted mail tells its sender that it was read: only when asked for, for this mail alone)
    var consent by rememberSaveable(ref.key) { mutableStateOf(!secret) }
    val known = origins.value?.origins.orEmpty().toSet()
    val allowed = if (consent) wanted intersect known else emptySet()
    var asked by remember { mutableStateOf<Pair<String, String>?>(null) }
    val open = { url: String, says: String? -> if (says != null) asked = url to says else nav.link(url) }
    // (none is offered before the ignored ones are known, which are left out without a word)
    val asking = if (ignored.value == null && !ignored.looked) emptySet() else wanted - ignored.value?.origins.orEmpty().toSet()
    val blocked = asking - known
    if (!consent && asking.any { it in known }) Note(Icons.Image, stringResource(R.string.images_secret), action = stringResource(R.string.load_images) to { consent = true })
    else if (blocked.size == 1) Note(Icons.Image, stringResource(R.string.images_blocked_one, originName(blocked.first())), action = stringResource(R.string.load_images) to { consent = true; caley.images { allowImages(blocked) } })
    else if (blocked.isNotEmpty()) Note(Icons.Image, stringResource(R.string.images_blocked, blocked.size), action = stringResource(R.string.choose) to { consent = true; sources(wanted) })
    content.parts.forEachIndexed { i, part ->
        if (i > 0) HorizontalDivider(Modifier.padding(horizontal = 12.dp, vertical = 20.dp))
        part.label?.let { Text(it, Modifier.padding(horizontal = 12.dp, vertical = 4.dp), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        part.step?.let { Note(Icons.Lock, stringResource(R.string.encrypted_part), action = stringResource(R.string.open_part) to { openPart(it) }) }
        if (part.html == null && part.text == null) { LaunchedEffect(Unit) { stands() }; return@forEachIndexed }
        val html = part.html
        // (the page's process ended, by a fault in it or for want of memory: the mail's text then)
        var gone by remember(html) { mutableStateOf(false) }
        if (html == null || gone) LaunchedEffect(Unit) { stands() }
        if (html == null || gone) SelectionContainer(Modifier.padding(horizontal = 12.dp, vertical = 8.dp)) { LinkedText(part.text ?: Html.toText(html.orEmpty())) { open(it, null) } }
        else if (near) HtmlView(ref, html, allowed, part.cids, open, stands) { gone = true }
        else Spacer(Modifier.height(400.dp))
    }
    if (content.parts.isEmpty()) { Empty(stringResource(R.string.empty_mail)); LaunchedEffect(Unit) { stands() } }
    asked?.let { (url, says) ->
        AlertDialog(
            { asked = null }, title = { Text(stringResource(R.string.link_title)) }, icon = { Icon(Icons.Warn, null) },
            text = { Text(stringResource(R.string.link_text, says, url.toHttpUrlOrNull()?.host ?: url, url)) },
            confirmButton = { TextButton({ asked = null }) { Text(stringResource(R.string.cancel)) } },
            dismissButton = { TextButton({ asked = null; nav.link(url) }) { Text(stringResource(R.string.link_open)) } },
        )
    }
}

@Composable private fun Attachments(mail: Mail, content: MailContent?, secret: OpenedMail?) {
    val nav = LocalNav.current
    val caley = LocalCaley.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    // what the mail's text shows itself is not listed again, nor is its signature
    val shown = remember(content) { content?.contentIds.orEmpty() }
    val files = mail.attachments.filter { !it.isSignature && it.contentId?.trim('<', '>') !in shown }
    var busy by remember { mutableStateOf<String?>(null) }
    var risky by remember { mutableStateOf<app.caley.core.Attachment?>(null) }
    // (the decrypted ones are named beside the server's: opened from where they are)
    val own = secret?.files.orEmpty().map { app.caley.core.Attachment(filename = it.name, contentType = it.type, size = it.size) }
    val attempt = rememberAttempt()
    val open = { a: app.caley.core.Attachment ->
        if (busy == null) scope.launch {
            busy = a.filename
            val kind = FileKind.of(a.contentType, a.filename).takeIf { a.size <= Writings.MOST_READ }
            // an invitation, a contact: for the app itself
            if (kind != null && own.any { it === a }) attempt { nav.file(kind, caley.encryption.file(mail.ref, a.filename), secret = true) }?.let { caley.say(R.string.said, it) }
            else if (kind != null) ask(caley, scope) { nav.file(kind, caley.client.get(caley.repo.attachmentUrl(mail.ref, a.filename))!!.first, mail.ref) }.join()
            else if (own.any { it === a }) attempt { Files.open(context, caley, a.filename, a.contentType, secret = true) { it.writeBytes(caley.encryption.file(mail.ref, a.filename)) } }?.let { caley.say(R.string.said, it) } else try { Files.open(context, caley, mail.ref, a) } catch (_: IOException) { caley.say(R.string.needs_connection) } catch (_: HttpError) { caley.say(R.string.server_trouble) } catch (_: SignedOut) { caley.say(R.string.needs_connection) }
            busy = null
        }
        Unit
    }
    if (files.isEmpty() && own.isEmpty()) return
    Head(stringResource(R.string.attachments), "${files.size + own.size}")
    for (a in files + own) LinkRow(
        if (a.contentType.startsWith("image/")) Icons.Image else Icons.File, a.filename, android.text.format.Formatter.formatShortFileSize(context, a.size),
        trailing = { if (busy == a.filename) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) },
    ) { if (Files.isRisky(a.filename)) risky = a else open(a) }
    risky?.let { a ->
        AlertDialog(
            { risky = null }, title = { Text(a.filename) }, icon = { Icon(Icons.Warn, null) }, text = { Text(stringResource(R.string.risky_file)) },
            confirmButton = { TextButton({ risky = null }) { Text(stringResource(R.string.cancel)) } }, dismissButton = { TextButton({ risky = null; open(a) }) { Text(stringResource(R.string.open_anyway)) } },
        )
    }
}

/** What in Caley belongs to this mail: the person, the tasks and pages made from it, the rest of the conversation. */
@Composable private fun ConnectedToMail(mail: Mail) {
    val nav = LocalNav.current
    val repo = LocalCaley.current.repo
    val id = mail.messageId?.trim('<', '>')
    val tasksLoad = load(id?.let { repo.mailTasks(it) }, Topic.TASKS)
    val pagesLoad = load(id?.let { repo.linkedPages("mail", it) })
    val threadLoad = load(repo.thread(mail.ref), Topic.MAIL)
    // all at once, so that none pushes another down
    if (listOf(tasksLoad, pagesLoad, threadLoad).any { it.value == null && !it.looked }) return
    val tasks = tasksLoad.value.orEmpty()
    val pages = pagesLoad.value.orEmpty()
    val thread = threadLoad.value?.messages.orEmpty().filter { it.ref != mail.ref }
    val gone = hidden()
    val from = mail.from?.let { MailAddress.name(it) }
    if (thread.isNotEmpty()) {
        Head(stringResource(R.string.conversation), pluralStringResource(R.plurals.more_mails, thread.size, thread.size))
        for (t in thread.filter { it.ref.key !in gone }) PersonRow(t.from?.let { MailAddress.name(it) } ?: stringResource(R.string.unknown_sender), mailTime(t.sentAt), null) { nav.mail(t.ref, t.subject.orEmpty(), messageId = t.messageId) }
    }
    if (from == null && tasks.isEmpty() && pages.isEmpty()) return
    Head(stringResource(R.string.connected))
    if (from != null && !mail.isSent()) LinkRow(Icons.Person, from, stringResource(R.string.person_text)) { nav.person(mail.fromAddress, from) }
    val address = mail.fromAddress
    val mine = load(repo.identities).value?.identities.orEmpty().any { it.email.equals(address, true) }
    val contacts = load(repo.contacts, Topic.CONTACTS).value?.contacts
    // not for a sender that is warned about above: as a contact there would be no warning about them any more
    val doubtful = mail.sender?.let { it.impersonates != null || it.resembles != null || it.auth?.result == "fail" } == true
    if (from != null && address != null && !mail.isSent() && !mine && !doubtful && contacts != null && contacts.byAddress(address) == null) LinkRow(Icons.Plus, stringResource(R.string.add_contact), address) { nav.editContact(ContactDraft.of(from, address)) }
    for (t in tasks) LinkRow(Icons.Tasks, t.summary, taskLine(t)) { nav.over = Over.OneTask(t) }
    LinkedPages(pages)
}

@Composable fun LinkedPages(pages: List<app.caley.core.LinkedPage>) {
    val nav = LocalNav.current
    for (p in pages) PageRow(p.title, p.wiki.ifBlank { stringResource(R.string.wiki_page) }) { nav.page(p.space, p.id, p.title) }
}
