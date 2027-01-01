package app.caley.ui

import app.caley.core.WikiFiles
import android.content.ActivityNotFoundException
import android.net.Uri
import android.text.format.Formatter
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import app.caley.R
import app.caley.Topic
import app.caley.WikiPick
import app.caley.core.Event
import app.caley.core.HttpError
import app.caley.core.LinkText
import app.caley.core.Mail
import app.caley.core.SignedOut
import app.caley.core.Space
import app.caley.core.Stage
import app.caley.core.Target
import app.caley.core.WikiHit
import app.caley.core.above
import app.caley.core.isSealed
import app.caley.core.plainInMarkdown
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import java.io.IOException
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter

/** Asks for a picture from the camera or the phone, or any file; `picked` gets what was chosen. */
@Composable fun AddFileSheet(close: () -> Unit, picked: (List<Uri>) -> Unit): Unit {
    val caley = LocalCaley.current
    val context = LocalContext.current
    // (Android may end the app while the camera is open)
    var photo by rememberSaveable { mutableStateOf<Uri?>(null) }
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { taken -> val at = photo; close(); if (taken && at != null) picked(listOf(at)) else WikiPick.forget(context) }
    val pictures = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(20)) { close(); if (it.isNotEmpty()) picked(it) }
    val files = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { close(); if (it.isNotEmpty()) picked(it) }
    val name = stringResource(R.string.photo) + " " + DateTimeFormatter.ofPattern("yyyy-MM-dd HH.mm").format(LocalDateTime.now())
    fun start(act: () -> Unit) = try { act() } catch (_: ActivityNotFoundException) { caley.say(R.string.no_app) }
    Sheet(stringResource(R.string.add_file), stringResource(R.string.add_file_text, Formatter.formatShortFileSize(context, load(caley.repo.user).value?.wikiMost ?: WikiFiles.MOST)), close) {
        SheetOption(Icons.Camera, stringResource(R.string.take_photo)) { start { val at = WikiPick.photo(context, name); photo = at; camera.launch(at) } }
        SheetOption(Icons.Image, stringResource(R.string.pictures)) { start { pictures.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) } }
        SheetOption(Icons.File, stringResource(R.string.files), stringResource(R.string.files_text)) { start { files.launch(arrayOf("*/*")) } }
    }
}

/** What the server finds for a link; a part that fails leaves the other. */
private class Elsewhere(val q: String, val mails: List<Mail>, val events: List<Event>, val pages: List<Pair<Space, WikiHit>>, val whole: Boolean)
private class FoundPage(val space: Space, val id: String, val title: String, val above: String)

/**
 * Finds what a link in a page can go to: pages, and mails, events, people and tasks by their own ids, as the web's "Link to…".
 * `picked` gets the link's text and address. `web`: an ordinary link instead. `space` null: for a note, which is in no wiki, so
 * the pages of all of them are found, but those of encrypted wikis, since a note is stored unencrypted; `guests` are sent it.
 */
@Composable fun LinkToSheet(space: String?, start: String, close: () -> Unit, web: () -> Unit, guests: Boolean = false, picked: (String, String) -> Unit) {
    val caley = LocalCaley.current
    val repo = caley.repo
    val note = space == null
    val sealed = space != null && isSealed(space)
    // (the server searches mails and events: from an encrypted wiki it is told the words only when asked to)
    var elsewhere by remember { mutableStateOf(!sealed) }
    var q by remember { mutableStateOf(start.trim().take(80)) }
    val words = q.trim().lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
    fun holds(vararg texts: String) = texts.joinToString(" ").lowercase().let { t -> words.all { it in t } }
    val spaces = load(repo.spaces).value?.items.orEmpty()
    val among = if (space == null) spaces else listOf(spaces.firstOrNull { it.param == space } ?: Space(space))
    val trees = load(among.map { repo.tree(space ?: it.param) })
    val contacts = load(repo.contacts, Topic.CONTACTS).value?.contacts.orEmpty()
    val tasks = load(repo.tasks(), Topic.TASKS).value.orEmpty()
    val shared = spaces.any { it.param == space && !it.personal }
    val more = q.trim().length > 1
    val found by produceState<Elsewhere?>(null, q.trim(), elsewhere) {
        if (!more || !elsewhere) { value = null; return@produceState }
        delay(250)
        var whole = true
        suspend fun <T> some(block: suspend () -> List<T>): List<T> = try { block() } catch (_: IOException) { whole = false; emptyList() } catch (_: HttpError) { whole = false; emptyList() } catch (_: SignedOut) { whole = false; emptyList() }
        val mails = some { repo.searchMail(q.trim(), limit = 12) }
        val events = some { repo.searchEvents(q.trim()) }
        // (what stands in a page's text; the titles are on the phone)
        val pages = if (note) coroutineScope { spaces.map { s -> async { some { repo.searchWiki(s.param, q.trim()) }.map { s to it } } }.flatMap { it.await() } } else emptyList()
        value = Elsewhere(q.trim(), mails, events, pages, whole)
    }
    val none = stringResource(R.string.no_subject)
    val untitled = stringResource(R.string.untitled)
    Sheet(stringResource(R.string.link_to), stringResource(R.string.link_find), close) {
        val focus = remember { FocusRequester() }
        LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
        OutlinedTextField(
            q, { q = it }, Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp).focusRequester(focus), label = { Text(stringResource(R.string.search)) }, singleLine = true,
            leadingIcon = { Icon(Icons.Search, null) }, keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        )
        if (more && elsewhere && found?.q != q.trim()) LinearProgressIndicator(Modifier.fillMaxWidth().padding(horizontal = 22.dp))
        val mine = stringResource(R.string.my_wiki)
        val pages = if (note && !more) emptyList() else among.flatMap { s ->
            val tree = trees[repo.tree(space ?: s.param)]
            tree?.items.orEmpty().filter { n -> holds(n.title) || !sealed && holds(n.title, n.path) }.map { n ->
                FoundPage(s, n.id, n.title, (listOfNotNull((if (s.personal) mine else s.name).takeIf { note }) + tree!!.above(n.id).map { it.title }).joinToString(" / "))
            }
        }.plus(found?.pages.orEmpty().map { (s, p) -> FoundPage(s, p.id, p.title, if (s.personal) mine else s.name) }).distinctBy { it.id }.take(if (more) 8 else 5)
        val people = if (more) contacts.filter { it.matches(q) }.take(5) else emptyList()
        val due = if (more) tasks.filter { holds(it.summary, it.listName) }.distinctBy { it.uid }.take(5) else emptyList()
        val mails = found?.mails.orEmpty().filter { !it.messageId.isNullOrBlank() }.distinctBy { it.messageId }.take(5)
        val events = found?.events.orEmpty().distinctBy { it.uid }.take(5)
        if (note && q.isBlank()) Lately(spaces, picked)
        if (pages.isNotEmpty()) Head(stringResource(R.string.wiki))
        for (n in pages) PageOption(n.title.ifBlank { untitled }, n.above) { picked(n.title.ifBlank { untitled }, if (note) Target.pageLink(n.space.param, n.id) else "entry:${n.id}") }
        if (mails.isNotEmpty()) Head(stringResource(R.string.mail))
        for (m in mails) { val title = m.subject?.trim()?.ifEmpty { null } ?: none; SheetOption(Icons.Mail, title, mailName(m) + ", " + mailTime(m.sentAt)) { picked(title, Target.mailLink(m.messageId!!)) } }
        if (events.isNotEmpty()) Head(stringResource(R.string.calendar))
        for (e in events) { val title = e.summary.trim().ifEmpty { untitled }; SheetOption(Icons.Calendar, title, if (e.isRecurring) stringResource(R.string.repeats) else eventTime(e)) { picked(title, Target.eventLink(e, on = false)) } }
        if (people.isNotEmpty()) Head(stringResource(R.string.people))
        for (c in people) SheetOption(Icons.Person, c.name, c.emails.firstOrNull()?.value ?: c.org) { picked(c.name, Target.personLink(c.uid)) }
        if (due.isNotEmpty()) Head(stringResource(R.string.tasks))
        for (t in due) SheetOption(Icons.Tasks, t.summary.ifBlank { untitled }, taskLine(t)) { picked(t.summary.ifBlank { untitled }, Target.taskLink(t.uid)) }
        if (found?.whole == false) Note(Icons.Offline, stringResource(R.string.search_offline))
        else if (more && (!elsewhere || found?.q == q.trim()) && pages.isEmpty() && mails.isEmpty() && events.isEmpty() && people.isEmpty() && due.isEmpty()) Empty(stringResource(R.string.nothing_found))
        if (!elsewhere && more) SheetOption(Icons.Search, stringResource(R.string.link_elsewhere), stringResource(R.string.link_elsewhere_text)) { elsewhere = true }
        SheetOption(Icons.Link, stringResource(R.string.link_web), stringResource(R.string.link_web_text)) { web() }
        if (shared || sealed) Note(Icons.People, stringResource(R.string.link_shared))
        if (guests) Note(Icons.People, stringResource(R.string.link_guests))
    }
}

/** What a note most likely links to, before a word is typed: the mails opened last on this phone, the pages changed last. */
@Composable private fun Lately(spaces: List<Space>, picked: (String, String) -> Unit) {
    val caley = LocalCaley.current
    val untitled = stringResource(R.string.untitled)
    val mine = stringResource(R.string.my_wiki)
    val opened by produceState(emptyList<Opened>()) { value = Nav.openedLately(caley) }
    // (a mail without a Message-ID has no address of its own)
    val mails = opened.filter { it.kind == "mail" && Target.of(it.link, caley.client.server) is Target.MailMessage }.take(5)
    val changed = load(spaces.map { caley.repo.changedLast(it.param) })
    val pages = spaces.flatMap { s -> changed[caley.repo.changedLast(s.param)]?.items.orEmpty().map { s to it } }.sortedByDescending { it.second.updatedAt.orEmpty() }.take(5)
    if (mails.isNotEmpty()) Head(stringResource(R.string.link_mails_last))
    for (m in mails) SheetOption(Icons.Mail, m.title) { picked(m.title, m.link) }
    if (pages.isNotEmpty()) Head(stringResource(R.string.link_pages_last))
    for ((s, p) in pages) { val title = p.data.title.ifBlank { untitled }; PageOption(title, if (s.personal) mine else s.name) { picked(title, Target.pageLink(s.param, p.id)) } }
}

/**
 * The notes of a task or an event. They are Markdown in a field other calendar apps show too, so a link in them has the
 * server's address before it; it is shown as its words, and where it leads below while the cursor is at it.
 */
@Composable fun NotesField(value: String, lines: Int, guests: Boolean = false, change: (String) -> Unit) {
    val server = LocalCaley.current.client.server
    var field by remember { mutableStateOf(TextFieldValue(value, TextRange(value.length))) }
    var linking by remember { mutableStateOf(false) }
    var web by remember { mutableStateOf(false) }
    fun set(new: TextFieldValue) { val old = field.text; field = new; if (new.text != old) change(new.text) }
    val wide = Modifier.fillMaxWidth().padding(horizontal = 22.dp)
    OutlinedTextField(
        field, { set(withLinks(field, it)) }, wide.padding(top = 8.dp), label = { Text(stringResource(R.string.notes)) }, minLines = lines, maxLines = 8,
        keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences), visualTransformation = linksShown(),
    )
    LinkText.at(field.text, field.selection.min, field.selection.max)?.let { LinkLine(it) { web = true } }
    TextButton({ linking = true }, Modifier.padding(horizontal = 14.dp)) {
        Icon(Icons.Link, null, Modifier.size(18.dp)); Text(stringResource(R.string.link_to), Modifier.padding(start = 8.dp))
    }
    if (linking) LinkToSheet(null, field.text.substring(field.selection.min, field.selection.max), { linking = false }, web = { linking = false; web = true }, guests = guests) { title, path ->
        linking = false
        set(linked(field, title, server + path))
    }
    if (web) WebLinkSheet(field, { web = false }) { web = false; set(it) }
}

/** `now` with a link where the cursor is, or around what is selected. */
fun linked(now: TextFieldValue, title: String, url: String): TextFieldValue {
    val at = now.selection
    val label = now.text.substring(at.min, at.max).ifBlank { title }
    val new = (if (at.collapsed && at.min > 0 && !now.text[at.min - 1].isWhitespace() && now.text[at.min - 1] !in "([") " " else "") + linkText(label, url)
    return TextFieldValue(now.text.replaceRange(at.min, at.max, new), TextRange(at.min + new.length))
}

/** A link in a page's text, `label` as its words. */
fun linkText(label: String, url: String) = "[${plainInMarkdown(label.replace(Regex("\\s+"), " ").trim())}]($url)"

@Composable fun stageName(stage: Stage) = stringResource(when (stage) {
    Stage.OPEN -> R.string.stage_open; Stage.TALKING -> R.string.stage_talking; Stage.WAITING -> R.string.stage_waiting; Stage.DONE -> R.string.stage_done; Stage.REJECTED -> R.string.stage_rejected
})

/** Gives a page one of the statuses, or none. */
@Composable fun StageSheet(space: String, id: String, now: Stage?, title: String, close: () -> Unit) {
    val caley = LocalCaley.current
    fun set(to: Stage?) {
        close()
        if (to == now) return
        ask(caley, caley.scope) {
            // (shown at once)
            val q = caley.repo.page(space, id)
            fun show(stage: Stage?): suspend () -> Unit = { caley.offline.edit(q) { it.copy(data = it.data.copy(stage = stage?.id)) } }
            show(to)()
            try { caley.repo.setStage(space, id, to) } catch (e: Exception) { show(now)(); throw e } finally { caley.offline.refresh(q) }
        }
    }
    Sheet(stringResource(R.string.status), title, close) {
        for (s in Stage.entries) SheetOption(if (s == now) Icons.Check else Icons.Tag, stageName(s), on = s == now) { set(s) }
        if (now != null) SheetOption(Icons.Close, stringResource(R.string.status_none)) { set(null) }
    }
}
