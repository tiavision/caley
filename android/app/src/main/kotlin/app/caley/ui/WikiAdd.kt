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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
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
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import app.caley.R
import app.caley.Topic
import app.caley.WikiPick
import app.caley.core.Event
import app.caley.core.HttpError
import app.caley.core.Mail
import app.caley.core.SignedOut
import app.caley.core.Stage
import app.caley.core.Target
import app.caley.core.above
import app.caley.core.isSealed
import app.caley.core.plainInMarkdown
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
private class Elsewhere(val q: String, val mails: List<Mail>, val events: List<Event>, val whole: Boolean)

/**
 * Finds what a link in a page can go to: pages, and mails, events, people and tasks by their own ids, as the web's "Link to…".
 * `picked` gets the link's text and address. `web`: an ordinary link instead.
 */
@Composable fun LinkToSheet(space: String, start: String, close: () -> Unit, web: () -> Unit, picked: (String, String) -> Unit) {
    val caley = LocalCaley.current
    val repo = caley.repo
    val sealed = isSealed(space)
    // (the server searches mails and events: from an encrypted wiki it is told the words only when asked to)
    var elsewhere by remember { mutableStateOf(!sealed) }
    var q by remember { mutableStateOf(start.trim().take(80)) }
    val words = q.trim().lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
    fun holds(vararg texts: String) = texts.joinToString(" ").lowercase().let { t -> words.all { it in t } }
    val tree = load(repo.tree(space)).value
    val contacts = load(repo.contacts, Topic.CONTACTS).value?.contacts.orEmpty()
    val tasks = load(repo.tasks(), Topic.TASKS).value.orEmpty()
    val shared = load(repo.spaces).value?.items.orEmpty().any { it.param == space && !it.personal }
    val more = q.trim().length > 1
    val found by produceState<Elsewhere?>(null, q.trim(), elsewhere) {
        if (!more || !elsewhere) { value = null; return@produceState }
        delay(250)
        var whole = true
        suspend fun <T> some(block: suspend () -> List<T>): List<T> = try { block() } catch (_: IOException) { whole = false; emptyList() } catch (_: HttpError) { whole = false; emptyList() } catch (_: SignedOut) { whole = false; emptyList() }
        val mails = some { repo.searchMail(q.trim(), limit = 12) }
        val events = some { repo.searchEvents(q.trim()) }
        value = Elsewhere(q.trim(), mails, events, whole)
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
        val pages = tree?.items.orEmpty().filter { n -> holds(n.title) || !sealed && holds(n.title, n.path) }.take(if (more) 8 else 5)
        val people = if (more) contacts.filter { it.matches(q) }.take(5) else emptyList()
        val due = if (more) tasks.filter { holds(it.summary, it.listName) }.distinctBy { it.uid }.take(5) else emptyList()
        val mails = found?.mails.orEmpty().filter { !it.messageId.isNullOrBlank() }.distinctBy { it.messageId }.take(5)
        val events = found?.events.orEmpty().distinctBy { it.uid }.take(5)
        if (pages.isNotEmpty()) Head(stringResource(R.string.wiki))
        for (n in pages) PageOption(n.title.ifBlank { untitled }, tree!!.above(n.id).joinToString(" / ") { it.title }) { picked(n.title.ifBlank { untitled }, "entry:${n.id}") }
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
    }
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
