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
import app.caley.R
import app.caley.Topic
import app.caley.core.ComposeMode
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
    val mail = load(caley.repo.mail(now), Topic.MAIL).value
    val content = remember { androidx.compose.runtime.mutableStateMapOf<MailRef, MailContent>() }
    var moving by remember { mutableStateOf(false) }
    val answer = rememberAnswer()
    // read once it is looked at, not while swiping past
    LaunchedEffect(now, mail != null) { if (mail != null && !mail.isRead) { delay(600); caley.scope.launch { caley.repo.setFlag(mail, MailView(mail.account, mail.mailbox), Repository.SEEN, true) } } }

    Column(Modifier.fillMaxSize()) {
        TopBar(if (among.size > 1) stringResource(R.string.n_of_m, pager.settledPage + 1, among.size) else "", back = nav::back) {
            if (mail != null) {
                Act(Icons.Mail, stringResource(R.string.mark_unread)) { actions.read(listOf(mail.copy(isRead = true)), false); nav.back() }
                var more by remember { mutableStateOf(false) }
                Box {
                    Act(Icons.More, stringResource(R.string.more)) { more = true }
                    DropdownMenu(more, { more = false }) {
                        @Composable fun item(icon: androidx.compose.ui.graphics.vector.ImageVector, label: Int, act: () -> Unit) = DropdownMenuItem({ Text(stringResource(label)) }, { more = false; act() }, leadingIcon = { Icon(icon, null, Modifier.size(20.dp)) })
                        val c = content[now]
                        if (c != null && !c.encrypted) {
                            item(Icons.ReplyAll, R.string.reply_all) { answer(ComposeMode.REPLY_ALL, mail, c) }
                            item(Icons.Forward, R.string.forward) { answer(ComposeMode.FORWARD, mail, c) }
                        }
                        item(Icons.Star, if (mail.isFlagged) R.string.unstar else R.string.star) { actions.star(mail) }
                        item(Icons.Folder, R.string.move) { moving = true }
                        val junk = folderKind(mail.mailbox) == FolderKind.JUNK
                        item(Icons.Spam, if (junk) R.string.no_spam else R.string.spam) { nav.back(); actions.spam(listOf(now), !junk) }
                        item(Icons.Open, R.string.open_in_browser) { nav.browse(webUrl(caley, now)) }
                    }
                }
            }
        }
        Box(Modifier.weight(1f)) {
            HorizontalPager(pager, Modifier.fillMaxSize(), key = { among[it].key }, verticalAlignment = Alignment.Top) { i -> MailPage(among[i], near = i == pager.settledPage) { content[among[i]] = it } }
            if (mail != null) ActionBar(Modifier.align(Alignment.BottomCenter)) {
                val c = content[now]
                if (mail.isDraft()) BarButton(Icons.Compose, stringResource(R.string.edit_draft), main = true, text = true, enabled = c != null) { c?.let { answer(null, mail, it) } }
                else if (c?.encrypted == true) BarButton(Icons.Open, stringResource(R.string.open_in_browser), main = true, text = true) { nav.browse(webUrl(caley, now)) }
                else BarButton(Icons.Reply, stringResource(R.string.reply), main = true, text = true, enabled = c != null) { c?.let { answer(ComposeMode.REPLY, mail, it) } }
                if (!mail.isDraft()) BarButton(Icons.Turn, stringResource(R.string.turn_into), text = c?.encrypted != true) { nav.over = Over.TurnInto(mail, c?.takeIf { !it.encrypted }) }
                if (!mail.isDraft()) BarButton(Icons.Archive, stringResource(R.string.archive)) { nav.back(); actions.archive(listOf(now)) }
                BarButton(Icons.Trash, stringResource(R.string.delete)) { nav.back(); actions.delete(listOf(now)) }
            }
        }
    }
    if (moving) MoveSheet(listOf(now), actions, nav::back) { moving = false }
}

private fun webUrl(caley: Caley, ref: MailRef) = caley.client.url("/mail/", "account_id" to ref.account, "mailbox" to ref.mailbox, "uid" to ref.uid).toString()

/** Opens the reply screen for a mail; with no mode, a draft to go on with. */
@Composable private fun rememberAnswer(): (ComposeMode?, Mail, MailContent) -> Unit {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var busy by remember { mutableStateOf(false) }
    return { mode, mail, content ->
        if (!busy) scope.launch {
            busy = true
            try {
                val identities = caley.offline.kept(caley.repo.identities)?.identities.orEmpty()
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

private sealed interface Reading {
    data object Busy : Reading
    data class Here(val content: MailContent) : Reading
    data class Failed(val offline: Boolean) : Reading
}

@Composable private fun MailPage(ref: MailRef, near: Boolean, read: (MailContent) -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val repo = caley.repo
    val loaded = load(repo.mail(ref), Topic.MAIL)
    val mail = loaded.value
    var again by remember { mutableIntStateOf(0) }
    val content by produceState<Reading>((caley.lately.get("content:${ref.key}") as? MailContent)?.let { Reading.Here(it) } ?: Reading.Busy, ref, again) {
        (value as? Reading.Here)?.let { read(it.content); return@produceState }
        value = try {
            Reading.Here(repo.content(ref).also { caley.lately.put("content:${ref.key}", it) }.also(read))
        } catch (e: HttpError) {
            Reading.Failed(false)
        } catch (_: IOException) {
            Reading.Failed(true)
        } catch (_: SignedOut) {
            Reading.Failed(true)
        }
    }
    val contacts = load(repo.contacts, Topic.CONTACTS).value?.contacts.orEmpty()
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        if (mail == null) {
            if (loaded.looked) Empty(stringResource(if (loaded.problem == app.caley.core.Fetched.Offline) R.string.needs_connection else R.string.not_here)) else Busy()
            return@Column
        }
        Text(mail.subject?.ifBlank { null } ?: stringResource(R.string.no_subject), Modifier.padding(horizontal = 20.dp).padding(top = 4.dp).semantics { heading() }, style = MaterialTheme.typography.headlineSmall)
        Header(mail, contacts.byAddress(mail.fromAddress))
        SenderNotes(mail)
        when (val c = content) {
            Reading.Busy -> Busy()
            is Reading.Failed -> Note(Icons.Offline, stringResource(if (c.offline) R.string.needs_connection else R.string.server_trouble), action = stringResource(R.string.try_again) to { again++ })
            is Reading.Here -> if (c.content.encrypted) Note(Icons.Lock, stringResource(R.string.encrypted_text)) else Body(ref, c.content, near)
        }
        if (mail.attachments.isNotEmpty()) Attachments(mail, (content as? Reading.Here)?.content)
        ConnectedToMail(mail)
        Spacer(Modifier.height(120.dp))
    }
}

@Composable fun Busy() = Box(Modifier.fillMaxWidth().padding(48.dp), Alignment.Center) { CircularProgressIndicator() }

@Composable private fun Header(mail: Mail, contact: app.caley.core.Contact?) {
    val nav = LocalNav.current
    var all by remember { mutableStateOf(false) }
    val from = mail.from?.let { MailAddress.name(it) } ?: stringResource(R.string.unknown_sender)
    Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 20.dp, top = 6.dp, bottom = 6.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
        Box(Modifier.clip(CircleShape).clickable(role = Role.Button, onClickLabel = stringResource(R.string.open_person, from)) { nav.person(mail.fromAddress, from) }.padding(8.dp)) { Avatar(from, contact) }
        Column(Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).clickable(onClickLabel = stringResource(R.string.details)) { all = !all }.padding(vertical = 4.dp)) {
            Text(from, style = MaterialTheme.typography.titleMedium)
            Text(fullTime(mail.sentAt), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            if (!all) Text(stringResource(R.string.to, mail.to.joinToString(", ") { MailAddress.name(it) }), maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
    if (all) SelectionContainer(Modifier.padding(horizontal = 20.dp).padding(bottom = 8.dp)) {
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            @Composable fun line(label: Int, value: List<String>) { if (value.isNotEmpty()) Text(stringResource(label) + ": " + value.joinToString(", "), style = MaterialTheme.typography.bodyMedium) }
            line(R.string.from, listOfNotNull(mail.from))
            line(R.string.to_label, mail.to)
            line(R.string.cc, mail.cc)
            line(R.string.reply_to, mail.replyTo)
        }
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
    else if (s?.known == "new") Text(stringResource(R.string.first_message, address), Modifier.padding(horizontal = 20.dp, vertical = 4.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable private fun Body(ref: MailRef, content: MailContent, near: Boolean) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    val allowed = load(caley.repo.origins).value?.origins.orEmpty().toSet()
    val wanted = remember(content) { content.parts.flatMapTo(HashSet()) { p -> p.html?.let { Html.imageOrigins(it) }.orEmpty() } }
    val misleading = remember(content) { content.parts.fold(emptyMap<String, String>()) { all, p -> all + p.html?.let { Html.misleading(it) }.orEmpty() } }
    var asked by remember { mutableStateOf<Pair<String, String>?>(null) }
    val open = { url: String ->
        val bare = url.toHttpUrlOrNull()?.toString() ?: url
        val says = misleading[bare]
        if (says != null) asked = bare to says else nav.link(bare)
    }
    val blocked = wanted - allowed
    if (blocked.isNotEmpty()) Note(Icons.Image, stringResource(R.string.images_blocked, blocked.size), action = stringResource(R.string.load_images) to fun() {
        scope.launch { try { caley.repo.allowImages(blocked) } catch (_: IOException) { caley.say(R.string.needs_connection) } catch (_: HttpError) { caley.say(R.string.server_trouble) } }
    })
    content.parts.forEachIndexed { i, part ->
        if (i > 0) HorizontalDivider(Modifier.padding(20.dp))
        val html = part.html
        // (the page's process ended, by a fault in it or for want of memory: the mail's text then)
        var gone by remember(html) { mutableStateOf(false) }
        if (html == null || gone) SelectionContainer(Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) { LinkedText(part.text ?: Html.toText(html.orEmpty()), open) }
        else if (near) HtmlView(ref, html, allowed, open) { gone = true }
        else Spacer(Modifier.height(400.dp))
    }
    if (content.parts.isEmpty()) Empty(stringResource(R.string.empty_mail))
    asked?.let { (url, says) ->
        AlertDialog(
            { asked = null }, title = { Text(stringResource(R.string.link_title)) }, icon = { Icon(Icons.Warn, null) },
            text = { Text(stringResource(R.string.link_text, says, url.toHttpUrlOrNull()?.host ?: url, url)) },
            confirmButton = { TextButton({ asked = null }) { Text(stringResource(R.string.cancel)) } },
            dismissButton = { TextButton({ asked = null; nav.link(url) }) { Text(stringResource(R.string.link_open)) } },
        )
    }
}

/**
 * A mail's own HTML. No script, no storage, no network: every image is asked for here and
 * answered with what the server or the phone has (the mail's own ones, remote ones from the origins allowed).
 */
@SuppressLint("SetJavaScriptEnabled")
@Composable internal fun HtmlView(ref: MailRef, html: String, allowed: Set<String>, open: (String) -> Unit, lost: () -> Unit) {
    val caley = LocalCaley.current
    val dark = LocalDark.current && remember(html) { !Html.wantsLight(html) }
    val page = remember(html, dark) { Html.page(html, dark) }
    val go by rememberUpdatedState(open)
    val end by rememberUpdatedState(lost)
    val origins by rememberUpdatedState(allowed)
    val onLight = LocalDark.current && !dark
    // as high as it was until it is drawn again: gone back to, the screen is where it was scrolled to
    var height by rememberSaveable(ref.key) { mutableIntStateOf(0) }
    var drawn by remember { mutableStateOf(false) }
    val room = if (drawn) 40.dp else with(LocalDensity.current) { height.toDp() }.coerceAtLeast(40.dp)
    key(page, allowed) {
        AndroidView(
            { context ->
                // the theme of its context is what the web view tells a mail's `prefers-color-scheme` rules
                WebView(ContextThemeWrapper(context, if (dark) android.R.style.Theme_Material_NoActionBar else android.R.style.Theme_Material_Light_NoActionBar)).apply {
                    settings.apply {
                        javaScriptEnabled = false
                        domStorageEnabled = false
                        allowFileAccess = false
                        allowContentAccess = false
                        setGeolocationEnabled(false)
                        cacheMode = android.webkit.WebSettings.LOAD_NO_CACHE
                        // a mail wider than the phone is shown smaller until it fits, and can be zoomed
                        useWideViewPort = true
                        loadWithOverviewMode = true
                        builtInZoomControls = true
                        displayZoomControls = false
                        textZoom = (resources.configuration.fontScale * 100).toInt()
                    }
                    isVerticalScrollBarEnabled = false
                    setBackgroundColor(if (onLight) AndroidColor.WHITE else AndroidColor.TRANSPARENT)
                    webViewClient = object : WebViewClient() {
                        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean { if (request.hasGesture()) go(request.url.toString()); return true }
                        override fun onPageFinished(view: WebView, url: String?) { view.postDelayed({ drawn = true }, 400) }
                        // unanswered, it would take the app with it
                        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean { end(); return true }
                        override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
                            if (request.isForMainFrame) return null
                            return image(caley, ref, request.url.toString(), origins)
                        }
                    }
                    loadDataWithBaseURL(null, page, "text/html", "utf-8", null)
                }
            },
            Modifier.fillMaxWidth().heightIn(min = room).onSizeChanged { if (drawn) height = it.height }.padding(horizontal = if (onLight) 10.dp else 0.dp)
                .then(if (onLight) Modifier.clip(RoundedCornerShape(14.dp)).background(Color.White) else Modifier).padding(horizontal = if (onLight) 10.dp else 20.dp, vertical = 8.dp),
            onRelease = { it.destroy() },
        )
    }
}

private fun image(caley: Caley, ref: MailRef, url: String, allowed: Set<String>): WebResourceResponse {
    val none = { WebResourceResponse("text/plain", null, 404, "Not loaded", emptyMap(), ByteArrayInputStream(ByteArray(0))) }
    val bytes = runCatching {
        runBlocking {
            when {
                url.startsWith("cid:", ignoreCase = true) -> caley.repo.mailImage(ref, android.net.Uri.decode(url.drop(4)))
                Html.origin(url) in allowed -> caley.repo.remoteImage(url)
                else -> null
            }
        }
    }.getOrNull() ?: return none()
    return WebResourceResponse(imageType(bytes) ?: return none(), null, ByteArrayInputStream(bytes))
}

@Composable private fun Attachments(mail: Mail, content: MailContent?) {
    val caley = LocalCaley.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    // what the mail's text shows itself is not listed again
    val shown = remember(content) { content?.parts.orEmpty().flatMapTo(HashSet()) { p -> p.html?.let { Html.contentIds(it) }.orEmpty() } }
    val files = mail.attachments.filter { it.contentId?.trim('<', '>') !in shown }
    var busy by remember { mutableStateOf<String?>(null) }
    var risky by remember { mutableStateOf<app.caley.core.Attachment?>(null) }
    val open = { a: app.caley.core.Attachment ->
        if (busy == null) scope.launch {
            busy = a.filename
            try { Files.open(context, caley, mail.ref, a) } catch (_: IOException) { caley.say(R.string.needs_connection) } catch (_: HttpError) { caley.say(R.string.server_trouble) } catch (_: SignedOut) { caley.say(R.string.needs_connection) }
            busy = null
        }
        Unit
    }
    if (files.isEmpty()) return
    Head(stringResource(R.string.attachments), "${files.size}")
    for (a in files) LinkRow(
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
    val tasks = load(id?.let { repo.mailTasks(it) }, Topic.TASKS).value.orEmpty()
    val pages = load(id?.let { repo.linkedPages("mail", it) }).value.orEmpty()
    val thread = load(repo.thread(mail.ref), Topic.MAIL).value?.messages.orEmpty().filter { it.ref != mail.ref }
    val gone = hidden()
    val from = mail.from?.let { MailAddress.name(it) }
    if (thread.isNotEmpty()) {
        Head(stringResource(R.string.conversation), pluralStringResource(R.plurals.more_mails, thread.size, thread.size))
        for (t in thread.filter { it.ref.key !in gone }) PersonRow(t.from?.let { MailAddress.name(it) } ?: stringResource(R.string.unknown_sender), mailTime(t.sentAt), null) { nav.mail(t.ref, t.subject.orEmpty()) }
    }
    if (from == null && tasks.isEmpty() && pages.isEmpty()) return
    Head(stringResource(R.string.connected))
    if (from != null && !mail.isSent()) LinkRow(Icons.Person, from, stringResource(R.string.person_text)) { nav.person(mail.fromAddress, from) }
    for (t in tasks) LinkRow(Icons.Tasks, t.summary, taskLine(t)) { nav.over = Over.OneTask(t) }
    LinkedPages(pages)
}

@Composable fun LinkedPages(pages: List<app.caley.core.LinkedPage>) {
    val nav = LocalNav.current
    for (p in pages) LinkRow(Icons.Wiki, p.title, p.wiki.ifBlank { stringResource(R.string.wiki_page) }) { nav.page(p.space, p.id, p.title) }
}
