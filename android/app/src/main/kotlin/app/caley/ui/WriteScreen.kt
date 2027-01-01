package app.caley.ui

import android.net.Uri
import android.text.format.Formatter
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.InputChip
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.caley.Attached
import app.caley.EncryptionError
import app.caley.NotUnlocked
import app.caley.R
import app.caley.Sealing
import app.caley.Writing
import app.caley.core.SizedBody
import app.caley.core.ComposeMode
import app.caley.core.Contact
import app.caley.core.Forgotten
import app.caley.core.forgotten
import app.caley.core.Held
import app.caley.core.HttpError
import app.caley.core.Identity
import app.caley.core.LinkText
import app.caley.core.Links
import app.caley.core.MailAddress
import app.caley.core.Markdown
import app.caley.core.SharedFile
import app.caley.core.SignedOut
import app.caley.core.Storage
import app.caley.core.forMail
import app.caley.core.mailTemplates
import app.caley.core.withBlock
import okhttp3.RequestBody
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.io.IOException

@Composable fun WriteScreen(id: String) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    // read once: from here on the screen's state is the mail
    val start by produceState<Writing?>(null) { value = caley.writings.get(id); if (value == null) nav.back() }
    start?.let { Editor(it) }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun Editor(start: Writing) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val identities = load(caley.repo.identities).value?.identities.orEmpty()
    var w by remember { mutableStateOf(start) }
    val mail = w.mail
    fun set(change: app.caley.core.OutgoingMail.() -> app.caley.core.OutgoingMail) { w = w.copy(mail = w.mail.change()) }
    var body by remember { mutableStateOf(TextFieldValue(start.mail.body, TextRange(if (start.mail.mode == ComposeMode.NEW) start.mail.body.length else 0))) }
    var copies by remember { mutableStateOf(start.mail.cc.isNotEmpty() || start.mail.bcc.isNotEmpty()) }
    var sending by remember { mutableStateOf(false) }
    var templates by remember { mutableStateOf(false) }
    val typed = remember { mutableStateOf(emptyMap<String, String>()) }
    val identity = identities.firstOrNull { it.id == mail.identity } ?: identities.firstOrNull { it.isDefault } ?: identities.firstOrNull()

    // what the vault can do for it: only where this phone is a device of one
    val vault by caley.encryption.state.collectAsState()
    var can by remember { mutableStateOf<Sealing?>(null) }
    LaunchedEffect(Unit) { if (vault == null) caley.encryption.look() }
    LaunchedEffect(mail.to, mail.cc, mail.bcc, identity, w.encrypt, w.sign, vault) {
        if (vault?.member != true || identity == null) { can = null; return@LaunchedEffect }
        delay(300)
        try { can = caley.encryption.check(w, identity, identities) } catch (_: IOException) { } catch (_: HttpError) { } catch (_: SignedOut) { } catch (_: EncryptionError) { } catch (_: NotUnlocked) { }
    }
    val attempt = rememberAttempt()
    if (w.secret) Unseen()

    // large files: sent as links, where a storage takes them
    val storages = load(caley.repo.storages).value.orEmpty()
    val canLink = storages.any { it.linkFolder != null }
    val uploads = remember { mutableStateListOf<Upload>() }
    val turn = remember { Mutex() }
    var asked by remember { mutableStateOf(emptyList<Upload>()) }
    var attaching by remember { mutableStateOf(false) }
    var storage by remember { mutableStateOf<Storage?>(null) }
    var linked by remember { mutableStateOf<SharedFile?>(null) }
    var linking by remember { mutableStateOf(false) }
    var staying by remember { mutableStateOf(false) }
    val files = w.files.filter { it.contentId == null }
    val most = Links.most(w.encrypt)
    fun size(n: Long) = Formatter.formatShortFileSize(context, n)
    fun write(text: String, at: Int) { body = TextFieldValue(text, TextRange(at.coerceIn(0, text.length))); w = w.copy(mail = w.mail.copy(body = text)) }
    fun upload(all: List<Upload>) {
        asked = emptyList()
        for (u in all) {
            uploads += u
            u.job = scope.launch {
                try {
                    val f = turn.withLock { caley.repo.share(u.name, u.body()) }
                    val (text, at) = withBlock(body.text, body.selection.max, Links.markdown(f, linkNote(context, f)))
                    w = w.copy(links = w.links + f, files = w.files.filter { it != u.file })
                    write(text, at)
                } catch (e: IOException) { caley.say(R.string.link_failed, u.name, context.getString(storageError(e))) } catch (e: HttpError) { caley.say(R.string.link_failed, u.name, context.getString(storageError(e))) } catch (e: SignedOut) { caley.say(R.string.link_failed, u.name, context.getString(storageError(e))) } finally {
                    uploads -= u
                }
            }
        }
    }
    // what is attached, on its way to being a link
    fun link(all: List<Attached>) { val new = all.filter { f -> uploads.none { it.file == f } }.map { f -> Upload(f.name, f.size, f) { sent -> SizedBody(f.size, sent) { f.outgoing().bytes().inputStream() } } }; if (w.secret) asked = new else upload(new) }

    LaunchedEffect(w) { delay(500); if (!sending) caley.writings.put(w) }

    // an address still being typed counts too
    fun complete(): Writing {
        fun more(field: String) = MailAddress.split(typed.value[field].orEmpty())
        return w.copy(mail = w.mail.copy(to = w.mail.to + more("to"), cc = w.mail.cc + more("cc"), bcc = w.mail.bcc + more("bcc")))
    }

    var lacks by remember { mutableStateOf(emptyList<Forgotten>()) }
    fun send(anyway: Boolean) {
        if (uploads.isNotEmpty()) return caley.say(R.string.link_waits)
        if (files.sumOf { it.size } > most) return caley.say(R.string.files_too_large, size(files.sumOf { it.size }), size(most))
        val out = complete()
        val all = out.mail.to + out.mail.cc + out.mail.bcc
        when {
            all.isEmpty() -> return caley.say(R.string.no_recipient)
            all.any { MailAddress.bare(it) == null } -> return caley.say(R.string.bad_address, all.first { MailAddress.bare(it) == null })
            identity == null -> return caley.say(R.string.no_identity)
        }
        if (!anyway) { lacks = out.mail.forgotten(files.isNotEmpty() || "](cid:" in out.mail.body || out.links.any { Links.isIn(out.mail.body, it) }); if (lacks.isNotEmpty()) return }
        w = out
        typed.value = emptyMap()
        sending = true
        // (goes on if the screen is left)
        caley.scope.launch {
            caley.writings.put(out)
            try {
                // (asked for this mail as it goes out: what was last heard may be from before its last recipient)
                val sign = if (vault?.member != true) false else try { caley.encryption.check(out, identity, identities).signs } catch (_: EncryptionError) { can?.signs == true }
                var held: Held? = null
                if (out.encrypt || sign) attempt { held = caley.encryption.send(out, identity, identities, sign) }?.let { caley.say(R.string.not_sent_because, it); sending = false; return@launch }
                else held = caley.repo.send(out.outgoing(), identity)
                caley.sent(out, held)
                scope.launch { nav.back() }
                // (`sending` stays: nothing here keeps the mail again)
                return@launch
            } catch (_: IOException) {
                caley.say(R.string.not_sent_offline)
            } catch (_: HttpError) {
                caley.say(R.string.not_sent)
            } catch (_: SignedOut) {
                caley.signedIn.value = app.caley.SignedIn.AGAIN
            }
            sending = false
        }
    }

    // leaving keeps it: in the drafts folder when the server can be reached, else on the phone, first in the mail list
    val leave = {
        val out = complete()
        nav.back()
        if (!sending) caley.scope.launch {
            if (out.isEmpty || (out.mail == start.mail && out.files == start.files && start.mail.mode != ComposeMode.NEW)) { caley.writings.remove(out.id); return@launch }
            val named = out.copy(mail = out.mail.named(identity))
            caley.writings.put(named)
            // (the server would keep it as it reads)
            if (named.secret) { caley.say(R.string.draft_secret); return@launch }
            if (identity == null) return@launch
            try {
                caley.repo.saveDraft(named.outgoing(), identity)
                caley.writings.remove(named.id)
                caley.say(R.string.draft_kept)
                caley.topics.emit(app.caley.Topic.MAIL)
            } catch (_: Exception) {
                caley.say(R.string.draft_on_phone)
            }
        }
        Unit
    }
    val go = { if (uploads.isNotEmpty()) staying = true else leave() }
    BackHandler(onBack = go)

    fun attach(uris: List<Uri>) {
        scope.launch {
            for (uri in uris) try {
                val (name, size) = caley.writings.look(uri)
                if (size > most) asked += Upload(name, size) { sent -> caley.writings.body(uri, size, sent) }
                else { val file = caley.writings.attach(w.id, uri); w = w.copy(files = w.files + file) }
            } catch (_: IOException) {
                caley.say(R.string.file_unreadable)
            }
        }
    }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { attach(it) }
    // what another app shared
    LaunchedEffect(Unit) { caley.arriving.remove(w.id)?.let { attach(it) } }

    Column(Modifier.fillMaxSize().imePadding()) {
        val title = when (mail.mode) { ComposeMode.NEW -> R.string.new_message; ComposeMode.FORWARD -> R.string.forward; else -> R.string.reply }
        TopBar(stringResource(title), back = go) {
            Act(Icons.Clip, stringResource(R.string.attach)) { if (storages.isEmpty()) pick.launch(arrayOf("*/*")) else attaching = true }
            Act(Icons.Trash, stringResource(R.string.discard)) {
                // (nothing here keeps the mail again)
                sending = true
                for (u in uploads.toList()) u.job?.cancel()
                // (an identity the mail does not name is the one shown)
                val out = complete().let { c -> c.copy(mail = c.mail.copy(identity = identity?.id ?: c.mail.identity)) }
                nav.back()
                caley.scope.launch { caley.discarded(out) }
            }
            IconButton({ send(false) }, enabled = !sending) {
                if (sending) CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp) else Icon(Icons.Send, stringResource(R.string.send), tint = MaterialTheme.colorScheme.primary)
            }
        }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
            if (identities.size > 1) From(identities, identity) { set { copy(identity = it.id) } }
            Recipients(stringResource(R.string.to_label), mail.to, typed.value["to"].orEmpty(), { typed.value += "to" to it }, focus = mail.mode == ComposeMode.NEW && mail.to.isEmpty() || mail.mode == ComposeMode.FORWARD, more = if (copies) null else ({ copies = true })) { set { copy(to = it) } }
            if (copies) {
                Recipients(stringResource(R.string.cc), mail.cc, typed.value["cc"].orEmpty(), { typed.value += "cc" to it }) { set { copy(cc = it) } }
                Recipients(stringResource(R.string.bcc), mail.bcc, typed.value["bcc"].orEmpty(), { typed.value += "bcc" to it }) { set { copy(bcc = it) } }
            }
            Line(stringResource(R.string.subject)) {
                Field(mail.subject, { set { copy(subject = it.replace('\n', ' ')) } }, stringResource(R.string.subject), Modifier.weight(1f), KeyboardOptions(KeyboardCapitalization.Sentences, imeAction = ImeAction.Next))
            }
            if (vault?.member == true || w.encrypt) Protection(w, can, { w = w.copy(encrypt = it) }, { w = w.copy(sign = it) }) { scope.launch { attempt { caley.encryption.unlock() }?.let { caley.say(R.string.said, it) } } }
            // (the links are those that stand in the text, also those of a draft written elsewhere)
            val links = (w.links + load(if (mail.body.contains("/f/")) caley.repo.links else null).value.orEmpty()).distinctBy { it.id }.filter { Links.isIn(mail.body, it) }
            if (files.isNotEmpty() || links.isNotEmpty()) FlowRow(Modifier.padding(horizontal = 18.dp), Arrangement.spacedBy(8.dp)) {
                for (f in files) FileChip(f) { uploads.firstOrNull { it.file == f }?.job?.cancel(); w = w.copy(files = w.files - f) }
                for (f in links) AssistChip({ linked = f }, { Text("${f.name}, ${size(f.size)}", Modifier.widthIn(max = 220.dp), maxLines = 1, overflow = TextOverflow.Ellipsis) }, leadingIcon = { Icon(Icons.Link, null, Modifier.size(16.dp)) })
            }
            for (u in uploads) Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.link_uploading, u.name), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall)
                    LinearProgressIndicator({ if (u.size == 0L) 0f else u.sent.toFloat() / u.size }, Modifier.fillMaxWidth().padding(top = 4.dp))
                }
                Act(Icons.Close, stringResource(R.string.cancel)) { u.job?.cancel() }
            }
            val here = files.filter { f -> uploads.none { it.file == f } }
            val sum = here.sumOf { it.size }
            if (sum > Links.OFFER) {
                val says = if (sum > most) stringResource(R.string.files_too_large, size(sum), size(most)) else stringResource(R.string.files_large, size(sum))
                if (canLink) Note(Icons.Clip, says, warn = sum > most, action = stringResource(R.string.link_instead) to { link(Links.toLink(here) { it.size }) })
                else if (sum > most) Note(Icons.Clip, says + " " + stringResource(R.string.link_connect), warn = true, action = stringResource(R.string.settings) to { nav.browse(caley.settings.server + "/settings/") })
            }
            val focus = remember { FocusRequester() }
            LaunchedEffect(Unit) { if (start.mail.mode == ComposeMode.REPLY || start.mail.mode == ComposeMode.REPLY_ALL) runCatching { focus.requestFocus() } }
            val hint = stringResource(R.string.your_message)
            BasicTextField(
                body, { new -> withLinks(body, new).let { body = it; if (it.text != mail.body) set { copy(body = it.text) } } },
                Modifier.fillMaxWidth().heightIn(min = 180.dp).padding(horizontal = 20.dp, vertical = 14.dp).focusRequester(focus).semantics { contentDescription = hint },
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = MaterialTheme.colorScheme.onSurface), cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences), visualTransformation = linksShown(),
                decorationBox = { inner -> Box { if (body.text.isEmpty()) Text(hint, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant); inner() } },
            )
            (mail.signature ?: identity?.signature)?.ifEmpty { null }?.let { signature ->
                Signature(signature, remove = { set { copy(signature = "") } }) {
                    val text = body.text.trimEnd() + "\n\n" + signature // (with nothing written yet, room for it)
                    body = TextFieldValue(text, TextRange(body.selection.min.coerceAtMost(text.length)))
                    set { copy(body = text, signature = "") }
                }
            }
            mail.originalText?.let { original ->
                Original(
                    original, remove = { w = w.copy(mail = w.mail.copy(originalText = null, originalHtml = null), files = w.files.filter { it.contentId == null }) },
                    intoText = {
                        val text = body.text.trimEnd() + (if (body.text.isBlank()) "" else "\n\n") + Markdown.bareLines(Markdown.ofText(original.trim()))
                        body = TextFieldValue(text, TextRange(0))
                        w = w.copy(mail = w.mail.copy(body = text, originalText = null, originalHtml = null), files = w.files.filter { it.contentId == null })
                    }.takeIf { mail.mode != ComposeMode.FORWARD },
                )
            }
        }
        LinkText.at(body.text, body.selection.min, body.selection.max)?.let { LinkLine(it) { linking = true } }
        FormatBar(body, { body = it; set { copy(body = it.text) } }, link = { linking = true }, linkLabel = R.string.link) { Act(Icons.Text, stringResource(R.string.templates)) { templates = true } }
    }
    if (attaching) Sheet(stringResource(R.string.attach), if (canLink) stringResource(R.string.storages_text, size(most)) else "", { attaching = false }) {
        SheetOption(Icons.File, stringResource(R.string.attach_phone)) { attaching = false; pick.launch(arrayOf("*/*")) }
        for (s in storages) SheetOption(Icons.Folder, stringResource(R.string.attach_from, s.name)) { attaching = false; storage = s }
    }
    storage?.let { s -> StorageSheet(s, w.id, most, { storage = null }) { got -> w = w.copy(files = w.files + got) } }
    linked?.let { f ->
        LinkSheet(f, { linked = null }, { new ->
            w = w.copy(links = w.links.map { if (it.id == new.id) new else it })
            write(Links.changed(body.text, f, linkNote(context, f), linkNote(context, new)), body.selection.max)
            caley.scope.launch { caley.offline.refresh(caley.repo.links) }
        }) { w = w.copy(links = w.links.filter { it.id != f.id }); write(Links.without(body.text, f, linkNote(context, f)), body.selection.max) }
    }
    if (asked.isNotEmpty()) {
        val name = asked.joinToString { it.name }
        val large = asked.filter { it.file == null }
        AlertDialog(
            { asked = emptyList() }, title = { Text(stringResource(if (canLink) R.string.link_ask else R.string.file_too_large, name)) },
            text = { Text(listOfNotNull(
                if (!canLink) stringResource(R.string.link_connect) else if (large.isNotEmpty()) stringResource(R.string.link_ask_text, size(most), size(large.sumOf { it.size })) else null,
                if (canLink && w.secret) stringResource(R.string.link_secret) else null,
            ).joinToString("\n\n")) },
            confirmButton = { if (canLink) TextButton({ upload(asked) }) { Text(stringResource(if (w.secret) R.string.link_anyway else R.string.link_as)) } else TextButton({ asked = emptyList(); nav.browse(caley.settings.server + "/settings/") }) { Text(stringResource(R.string.settings)) } },
            dismissButton = { TextButton({ asked = emptyList() }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    if (lacks.isNotEmpty()) AlertDialog(
        { lacks = emptyList() }, title = { Text(stringResource(R.string.send_anyway_ask)) },
        text = { Text(lacks.map { stringResource(if (it == Forgotten.SUBJECT) R.string.lacks_subject else R.string.lacks_attachment) }.joinToString("\n\n")) },
        confirmButton = { TextButton({ lacks = emptyList(); send(true) }) { Text(stringResource(R.string.send_anyway)) } },
        dismissButton = { TextButton({ lacks = emptyList() }) { Text(stringResource(R.string.keep_writing)) } },
    )
    if (staying) AlertDialog(
        { staying = false }, title = { Text(stringResource(R.string.uploads_leave)) }, text = { Text(stringResource(R.string.uploads_leave_text)) },
        confirmButton = { TextButton({ staying = false }) { Text(stringResource(R.string.cancel)) } },
        dismissButton = { TextButton({ staying = false; for (u in uploads.toList()) u.job?.cancel(); leave() }) { Text(stringResource(R.string.uploads_stop), color = MaterialTheme.colorScheme.error) } },
    )
    if (linking) WebLinkSheet(body, { linking = false }) { linking = false; write(it.text, it.selection.max) }
    if (templates) TemplatesSheet({ templates = false }) { page ->
        templates = false
        val text = Markdown.bareLines(page)
        val at = body.selection.min
        val new = body.text.substring(0, at) + text + body.text.substring(body.selection.max)
        body = TextFieldValue(new, TextRange(at + text.length))
        set { copy(body = new) }
    }
}

/** A file on its way to being a link; `file`: the attachment it was. */
private class Upload(val name: String, val size: Long, val file: Attached? = null, private val make: ((Long) -> Unit) -> RequestBody) {
    var sent by mutableLongStateOf(0L)
    var job: Job? = null
    fun body() = make { sent = it }
}

/** Encrypted, signed: what is on, and why it cannot be. */
@Composable private fun Protection(w: Writing, can: Sealing?, encrypt: (Boolean) -> Unit, sign: (Boolean) -> Unit, unlock: () -> Unit) = Column {
    val signs = w.sign ?: (can?.signs == true)
    Row(Modifier.padding(horizontal = 18.dp, vertical = 4.dp), Arrangement.spacedBy(8.dp)) {
        FilterChip(w.encrypt, { encrypt(!w.encrypt) }, { Text(stringResource(R.string.encrypt)) }, enabled = w.encrypt || can?.encrypt == true, leadingIcon = { Icon(if (w.encrypt) Icons.Lock else Icons.Unlock, null, Modifier.size(16.dp)) })
        FilterChip(signs && can?.sign == true, { sign(!signs) }, { Text(stringResource(R.string.sign)) }, enabled = can?.sign == true, leadingIcon = { Icon(Icons.Sign, null, Modifier.size(16.dp)) })
    }
    if (w.encrypt && w.mail.bcc.isNotEmpty()) Note(Icons.Warn, stringResource(R.string.bcc_seen), warn = true)
    if (w.decrypted && !w.encrypt) Note(Icons.Warn, stringResource(R.string.not_encrypted_warning), warn = true)
    if (w.encrypt && can != null && can.missing.isNotEmpty()) Note(Icons.Warn, stringResource(R.string.no_key_for, can.missing.joinToString(", ")), warn = true)
    if (can != null && can.waiting.isNotEmpty()) Note(Icons.Shield, stringResource(R.string.key_waits, can.waiting.joinToString(", ")))
    if (can != null && can.note.isNotEmpty()) Note(Icons.Lock, can.note, action = stringResource(R.string.vault_unlock_button) to unlock)
}

@Composable private fun Line(label: String, content: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(start = 20.dp, end = 8.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically, content)
    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
}

@Composable fun Field(value: String, change: (String) -> Unit, hint: String, modifier: Modifier = Modifier, options: KeyboardOptions = KeyboardOptions.Default, actions: KeyboardActions = KeyboardActions.Default, single: Boolean = true) = BasicTextField(
    value, change, modifier.padding(vertical = 14.dp).semantics { contentDescription = hint }, textStyle = LocalTextStyle.current.merge(MaterialTheme.typography.bodyLarge).copy(color = MaterialTheme.colorScheme.onSurface),
    cursorBrush = SolidColor(MaterialTheme.colorScheme.primary), keyboardOptions = options, keyboardActions = actions, singleLine = single,
    decorationBox = { inner -> Box { if (value.isEmpty()) Text(hint, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant); inner() } },
)

@Composable private fun From(all: List<Identity>, now: Identity?, pick: (Identity) -> Unit) = Line("") {
    var open by remember { mutableStateOf(false) }
    Text(stringResource(R.string.from), color = MaterialTheme.colorScheme.onSurfaceVariant)
    Box(Modifier.weight(1f)) {
        TextButton({ open = true }) { Text(now?.email.orEmpty(), Modifier.weight(1f, false), maxLines = 1, overflow = TextOverflow.Ellipsis); Icon(Icons.Down, null, Modifier.padding(start = 4.dp).size(18.dp)) }
        DropdownMenu(open, { open = false }) { for (i in all) DropdownMenuItem({ Text(listOf(i.name, i.email).filter { it.isNotBlank() }.joinToString("\n")) }, { open = false; pick(i) }) }
    }
}

/** Whom what is typed may mean: the contacts at once, then the addresses the server knows from mail; not who is in `list`. */
@Composable fun addressesFor(typed: String, contacts: List<Contact>, list: List<String>): List<String> {
    val caley = LocalCaley.current
    val known by produceState(emptyList<String>(), typed) {
        value = emptyList()
        if (typed.trim().length < 2) return@produceState
        delay(200)
        value = try { caley.repo.knownAddresses(typed.trim()) } catch (_: IOException) { emptyList() } catch (_: HttpError) { emptyList() } catch (_: SignedOut) { emptyList() }
    }
    return remember(typed, contacts, known, list) {
        val q = typed.trim()
        if (q.isEmpty()) emptyList() else (contacts.flatMap { c -> c.emails.map { if (c.name.isBlank()) it.value else "${c.name} <${it.value}>" } }.filter { it.contains(q, ignoreCase = true) } + known)
            .distinctBy { MailAddress.bare(it)?.lowercase() }.filter { s -> list.none { MailAddress.bare(it).equals(MailAddress.bare(s), ignoreCase = true) } }.take(5)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun Recipients(label: String, list: List<String>, typed: String, type: (String) -> Unit, focus: Boolean = false, more: (() -> Unit)? = null, change: (List<String>) -> Unit) {
    val caley = LocalCaley.current
    val contacts = load(caley.repo.contacts).value?.contacts.orEmpty()
    val requester = remember { FocusRequester() }
    LaunchedEffect(Unit) { if (focus) runCatching { requester.requestFocus() } }
    fun add(value: String) { change((list + MailAddress.split(value)).distinctBy { MailAddress.bare(it)?.lowercase() ?: it }); type("") }
    val found = addressesFor(typed, contacts, list)
    Column {
        Line(label) {
            Text(label, color = MaterialTheme.colorScheme.onSurfaceVariant)
            FlowRow(Modifier.weight(1f), Arrangement.spacedBy(6.dp), itemVerticalAlignment = Alignment.CenterVertically) {
                for (r in list) InputChip(
                    false, { change(list - r); type(MailAddress.bare(r) ?: r) }, { Text(MailAddress.name(r), Modifier.widthIn(max = 200.dp), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    trailingIcon = { IconButton({ change(list - r) }, Modifier.size(20.dp)) { Icon(Icons.Close, stringResource(R.string.remove, MailAddress.name(r)), Modifier.size(16.dp)) } },
                )
                Field(
                    typed, { if (it.endsWith(",") || it.endsWith(";") || (it.endsWith(" ") && MailAddress.bare(it) != null)) add(it) else type(it) }, "",
                    // beside the last recipient until something is typed
                    Modifier.width(if (typed.isEmpty() && list.isNotEmpty()) 48.dp else 200.dp).focusRequester(requester).onFocusChanged { if (!it.isFocused && MailAddress.bare(typed) != null) add(typed) }.semantics { contentDescription = label },
                    KeyboardOptions(keyboardType = KeyboardType.Email, imeAction = ImeAction.Next, autoCorrectEnabled = false), KeyboardActions(onNext = { if (typed.isNotBlank()) add(typed) else defaultKeyboardAction(ImeAction.Next) }),
                )
            }
            if (more != null) TextButton(more) { Text(stringResource(R.string.copies)) }
        }
        for (f in found) PersonRow(MailAddress.name(f), MailAddress.bare(f).orEmpty(), contacts.firstOrNull { c -> c.emails.any { it.value.equals(MailAddress.bare(f), true) } }) { add(f.replace(',', ' ')) }
    }
}

@Composable private fun FileChip(f: Attached, remove: () -> Unit) = InputChip(
    false, {}, { Text("${f.name}, ${android.text.format.Formatter.formatShortFileSize(LocalContext.current, f.size)}", Modifier.widthIn(max = 220.dp), maxLines = 1, overflow = TextOverflow.Ellipsis) },
    leadingIcon = { Icon(Icons.Clip, null, Modifier.size(16.dp)) },
    trailingIcon = { IconButton(remove, Modifier.size(20.dp)) { Icon(Icons.Close, stringResource(R.string.remove, f.name), Modifier.size(16.dp)) } },
)

/** What goes below the text; it is made on the web, where the addresses to write from are. */
@Composable private fun Signature(text: String, remove: () -> Unit, intoText: () -> Unit) = Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp)) {
    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
    MarkdownView(Markdown.hardLines(text), Modifier.padding(top = 12.dp), open = {})
    Row(Modifier.horizontalScroll(rememberScrollState())) {
        TextButton(intoText) { Text(stringResource(R.string.signature_change)) }
        TextButton(remove) { Text(stringResource(R.string.signature_leave_out)) }
    }
}

@Composable private fun Original(text: String, remove: () -> Unit, intoText: (() -> Unit)?) = Surface(
    Modifier.fillMaxWidth().padding(14.dp), shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surfaceVariant,
) {
    var all by remember { mutableStateOf(false) }
    Column(Modifier.padding(14.dp)) {
        Text(stringResource(R.string.original_below), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(text.trim().lines().joinToString("\n") { it.removePrefix(">").removePrefix(" ") }.take(20_000), Modifier.padding(top = 6.dp), maxLines = if (all) Int.MAX_VALUE else 4, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium)
        Row(Modifier.horizontalScroll(rememberScrollState())) {
            TextButton({ all = !all }) { Text(stringResource(if (all) R.string.show_less else R.string.show_all)) }
            if (intoText != null) TextButton(intoText) { Text(stringResource(R.string.answer_in_text)) }
            TextButton(remove) { Text(stringResource(R.string.leave_out)) }
        }
    }
}

/** What Markdown can do, above the keyboard: for mails and wiki pages alike. `file`, `link`: what a page has besides, and the link button with its name. */
@Composable fun FormatBar(value: TextFieldValue, change: (TextFieldValue) -> Unit, page: Boolean = false, file: (() -> Unit)? = null, link: () -> Unit, linkLabel: Int = R.string.link_to, extra: @Composable () -> Unit = {}) = Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 6.dp)) {
        @Composable fun act(icon: ImageVector, label: Int, edit: (TextFieldValue) -> TextFieldValue) = Act(icon, stringResource(label)) { change(edit(value)) }
        file?.let { Act(Icons.Image, stringResource(R.string.add_file), onClick = it) }
        if (page) Act(Icons.Link, stringResource(linkLabel), onClick = link)
        act(Icons.Bold, R.string.bold) { Format.around(it, "**") }
        act(Icons.Italic, R.string.italic) { Format.around(it, "*") }
        if (page) act(Icons.Heading, R.string.heading) { Format.lines(it, "## ") }
        act(Icons.List, R.string.list) { Format.lines(it, "- ") }
        if (page) act(Icons.Checklist, R.string.checklist) { Format.lines(it, "- [ ] ") }
        act(Icons.Quote, R.string.quote) { Format.lines(it, "> ") }
        if (!page) Act(Icons.Link, stringResource(linkLabel), onClick = link)
        extra()
    }
}

object Format {
    /** `mark` around what is selected, or taken away when it is there */
    fun around(v: TextFieldValue, mark: String): TextFieldValue {
        val a = v.selection.min; val b = v.selection.max; val t = v.text
        val n = mark.length
        if (a >= n && t.startsWith(mark, b) && t.substring(a - n, a) == mark) return TextFieldValue(t.removeRange(b, b + n).removeRange(a - n, a), TextRange(a - n, b - n))
        return TextFieldValue(t.substring(0, a) + mark + t.substring(a, b) + mark + t.substring(b), TextRange(a + n, b + n))
    }

    /** `mark` before each selected line, or taken away when all have it */
    fun lines(v: TextFieldValue, mark: String): TextFieldValue {
        val t = v.text
        val from = t.lastIndexOf('\n', v.selection.min - 1) + 1
        val to = t.indexOf('\n', v.selection.max).let { if (it < 0) t.length else it }
        val old = t.substring(from, to).split('\n')
        val new = if (old.all { it.startsWith(mark) }) old.joinToString("\n") { it.removePrefix(mark) } else old.joinToString("\n") { mark + it }
        return TextFieldValue(t.substring(0, from) + new + t.substring(to), TextRange((v.selection.max + new.length - (to - from)).coerceIn(from, from + new.length)))
    }
}

/** The texts for mails: pages of the wikis (`mail-templates`), as on the web. */
@Composable private fun TemplatesSheet(close: () -> Unit, pick: (String) -> Unit) {
    val caley = LocalCaley.current
    val scope = rememberCoroutineScope()
    val spaces = load(caley.repo.spaces).value?.items.orEmpty()
    val trees = load(spaces.map { caley.repo.tree(it.param) })
    val found = spaces.flatMap { s -> trees[caley.repo.tree(s.param)]?.mailTemplates().orEmpty().map { s to it } }
    Sheet(stringResource(R.string.templates), close = close) {
        for ((space, node) in found) SheetOption(Icons.Text, node.title, if (space.personal) "" else space.name) {
            scope.launch {
                val q = caley.repo.page(space.param, node.id)
                val page = caley.offline.kept(q) ?: run { caley.note(caley.offline.refresh(q)); caley.offline.kept(q) }
                if (page != null) pick(forMail(page.data.body)) else caley.say(R.string.needs_connection)
            }
        }
        if (found.isEmpty() && trees.looked) Empty(stringResource(R.string.no_templates))
    }
}
