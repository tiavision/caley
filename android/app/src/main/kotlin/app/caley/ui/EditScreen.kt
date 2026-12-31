package app.caley.ui

import android.text.format.Formatter
import androidx.compose.runtime.mutableFloatStateOf
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.caley.EncryptionError
import app.caley.NotUnlocked
import app.caley.R
import app.caley.SignedIn
import app.caley.Together
import app.caley.Topic
import app.caley.WikiPick
import app.caley.core.HttpError
import app.caley.core.Page
import app.caley.core.SignedOut
import app.caley.core.WikiFile
import app.caley.core.WikiFiles
import app.caley.core.initials
import app.caley.core.isSealed
import app.caley.core.json
import app.caley.core.withBlock
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import java.io.IOException

/** An edit under way, kept on the phone; `shared`: what of it everyone who writes there has. */
@Serializable private data class Edit(val title: String, val body: String, val page: Page, val shared: Together.Text? = null)

/** Hears what others do in the wiki while one of its pages is shown ([Topic.WIKI]). */
@Composable internal fun FollowWiki(space: String) {
    val caley = LocalCaley.current
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(space) { owner.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) { caley.followWiki(space) } }
}

@Composable fun EditScreen(space: String, id: String) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    // (a text under way is kept, and comes back once the wiki is open again)
    if (!isOpen(space)) return Column(Modifier.fillMaxSize()) { TopBar(stringResource(R.string.edit), back = nav::back, closes = true); Closed(space) }
    if (isSealed(space)) Unseen()
    FollowWiki(space)
    val key = "edit:$space:$id"
    val q = caley.repo.page(space, id)
    val start by produceState<Pair<Edit, Boolean>?>(null) {
        value = caley.offline.note(key)?.let { if (isSealed(space)) caley.keys.open(it) else it }?.let { runCatching { json.decodeFromString<Edit>(it) }.getOrNull() }?.let { it to true } ?: run {
            // what is edited is the page as it is now, when it can be read
            caley.note(caley.offline.refresh(q))
            caley.offline.kept(q)?.let { Edit(it.data.title, it.data.body, it) to false }
        }
        if (value == null) { caley.say(R.string.needs_connection); nav.back() }
    }
    start?.let { PageEditor(space, id, key, it.first, it.second) } ?: Column { TopBar("", back = nav::back); Busy() }
}

/** @param again a text that was typed before */
@Composable private fun PageEditor(space: String, id: String, key: String, start: Edit, again: Boolean) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val q = caley.repo.page(space, id)
    val t = remember { Together(caley, space, start.page, start.title, start.body, start.shared, again) }
    var other by remember { mutableStateOf<Page?>(null) }
    var leaving by remember { mutableStateOf(false) }
    // what was typed here is taken back, and unsaved text typed elsewhere is left, with nobody there who writes it
    var rest by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    var focused by remember { mutableStateOf(false) }
    // the cursor stands where the user put it (else what is added goes to the end)
    var placed by remember { mutableStateOf(false) }
    var adding by rememberSaveable { mutableStateOf(false) }
    var linking by rememberSaveable { mutableStateOf(false) }
    var web by remember { mutableStateOf(false) }
    var uploading by remember { mutableIntStateOf(0) }
    /** how much of the file under way has gone */
    var share by remember { mutableFloatStateOf(0f) }
    LaunchedEffect(t) { owner.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) { t.share() } }
    LaunchedEffect(t) { caley.topics.collect { if (it == Topic.WIKI) t.look() } }
    LaunchedEffect(focused, t.body.selection) { t.point(focused) }
    val asks = t.edited && t.typed
    LaunchedEffect(t.title, t.body.text, t.shared, asks) {
        delay(500)
        caley.offline.note(key, if (asks) json.encodeToString(Edit(t.title, t.body.text, t.base, t.shared)).let { if (isSealed(space)) caley.keys.seal(it) else it } else null)
    }
    val done = { caley.scope.launch { caley.offline.note(key, null) }; nav.back() }
    /** Has the server do something with the text; whether it did. */
    val attempt: suspend (failed: Int, suspend () -> Unit) -> Boolean = { failed, act ->
        saving = true
        try { act(); true } catch (e: CancellationException) {
            throw e
        } catch (_: IOException) {
            // the text stays here, and on the phone
            caley.say(R.string.needs_connection); false
        } catch (e: HttpError) {
            if (e.status == 409 && !t.joined) { caley.offline.refresh(q); other = caley.offline.kept(q) } else caley.say(failed)
            false
        } catch (_: SignedOut) {
            caley.signedIn.value = SignedIn.AGAIN; false
        } catch (_: EncryptionError) {
            caley.say(failed); false
        } catch (_: NotUnlocked) {
            caley.say(failed); false
        } finally { saving = false }
    }
    val save = { over: Page ->
        scope.launch {
            if (attempt(R.string.server_trouble) { if (!t.save()) caley.repo.savePage(space, over, t.title.trim().ifEmpty { over.data.title }, t.body.text) }) {
                caley.offline.note(key, null)
                caley.offline.refresh(q)
                caley.offline.refresh(caley.repo.tree(space))
                nav.back()
            }
        }
        Unit
    }
    /** Uploads what was picked and puts it into the text, each in a paragraph of its own where the cursor is then. */
    val most = load(caley.repo.user).value?.wikiMost ?: WikiFiles.MOST
    val upload = { picked: List<Uri> ->
        scope.launch {
            uploading += picked.size
            var left = picked.size
            try {
                for (uri in picked) {
                    val file = try { WikiPick.read(context, uri, most) } catch (_: WikiPick.NotTaken) { null } catch (_: OutOfMemoryError) { null }
                    if (file == null) caley.say(R.string.file_not_taken, Formatter.formatShortFileSize(context, most))
                    else {
                        var stored: WikiFile? = null
                        if (attempt(R.string.file_not_added) { share = 0f; stored = caley.repo.upload(space, file) { share = it.toFloat() / file.size } }) {
                            val (text, at) = withBlock(t.body.text, if (placed) t.body.selection.max else t.body.text.length, WikiFiles.markdown(file.name, stored!!))
                            t.type(t.title, TextFieldValue(text, TextRange(at)))
                            placed = true
                        }
                    }
                    left--; uploading--
                }
            } catch (_: IOException) {
                caley.say(R.string.file_unreadable)
            } finally {
                uploading -= left
                if (uploading == 0) WikiPick.forget(context)
            }
        }
        Unit
    }
    val stops = asks || uploading > 0
    BackHandler(stops) { leaving = true }
    Column(Modifier.fillMaxSize().imePadding()) {
        TopBar(stringResource(R.string.edit), back = { if (stops) leaving = true else done() }, closes = true) {
            Others(t.people)
            TextButton({ save(t.base) }, enabled = t.edited && !saving && !t.shut && uploading == 0) { Text(stringResource(R.string.save)) }
        }
        if (t.shut) Note(Icons.Warn, stringResource(if (t.reason == "gone") R.string.live_gone else R.string.live_forbidden), warn = true)
        else if (t.isAway) Note(Icons.Warn, stringResource(R.string.live_away))
        else if (t.found && t.edited) Note(Icons.Clock, stringResource(R.string.live_found))
        val scroll = rememberScrollState()
        val still = remember { Still(scroll) }
        t.before = still::keep
        Column(Modifier.weight(1f).onPlaced { still.height = it.size.height }.verticalScroll(scroll).padding(horizontal = 20.dp)) {
            val titleHint = stringResource(R.string.title)
            BasicTextField(
                t.title, { t.type(it.replace('\n', ' '), t.body) }, Modifier.fillMaxWidth().padding(vertical = 6.dp).semantics { contentDescription = titleHint },
                textStyle = MaterialTheme.typography.headlineSmall.copy(color = MaterialTheme.colorScheme.onSurface), cursorBrush = SolidColor(MaterialTheme.colorScheme.primary), keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences),
            )
            val hint = stringResource(R.string.start_writing)
            var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
            BasicTextField(
                t.body, { t.type(t.title, continued(t.body, it)) },
                Modifier.fillMaxWidth().heightIn(min = 300.dp).padding(vertical = 8.dp).onPlaced { still.top = it.positionInParent().y }.onFocusChanged { focused = it.isFocused; if (it.isFocused) placed = true }.semantics { contentDescription = hint },
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = MaterialTheme.colorScheme.onSurface), cursorBrush = SolidColor(MaterialTheme.colorScheme.primary), keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences),
                onTextLayout = { layout = it; still.laid(it) },
                decorationBox = { inner ->
                    Box {
                        if (t.body.text.isEmpty()) Text(hint, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        inner()
                        layout?.let { Cursors(it, t.cursors, Modifier.matchParentSize()) }
                    }
                },
            )
        }
        if (uploading > 0) {
            if (share > 0f && share < 1f) LinearProgressIndicator({ share }, Modifier.fillMaxWidth())
            Text(stringResource(R.string.uploading), Modifier.padding(horizontal = 20.dp, vertical = 6.dp).semantics { liveRegion = LiveRegionMode.Polite }, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        FormatBar(t.body, { t.type(t.title, it) }, page = true, file = { if (!t.shut) adding = true }, link = { if (!t.shut) linking = true })
    }
    if (adding) AddFileSheet({ adding = false }, upload)
    if (linking) {
        val chosen = t.body.text.substring(t.body.selection.min, t.body.selection.max)
        LinkToSheet(space, chosen, { linking = false }, web = { linking = false; web = true }) { title, url ->
            linking = false
            // (others may have written meanwhile: the selection is where it is now)
            val now = t.body
            val at = if (placed) now.selection else TextRange(now.text.length)
            val label = now.text.substring(at.min, at.max).ifBlank { title }
            val new = (if (at.collapsed && at.min > 0 && !now.text[at.min - 1].isWhitespace() && now.text[at.min - 1] !in "([") " " else "") + linkText(label, url)
            t.type(t.title, TextFieldValue(now.text.replaceRange(at.min, at.max, new), TextRange(at.min + new.length)))
            placed = true
        }
    }
    if (web) WebLinkSheet(t.body, { web = false }) { web = false; t.type(t.title, it); placed = true }
    if (leaving) {
        // others go on with the text; and one that cannot be reached now has it, but for what waits here
        val stays = t.people.isNotEmpty() || t.isAway
        AlertDialog(
            { leaving = false }, title = { Text(stringResource(R.string.leave_title)) },
            text = { Text(stringResource(if (t.people.isNotEmpty()) R.string.live_leave_text else R.string.leave_text)) },
            confirmButton = { if (!t.shut && uploading == 0) TextButton({ leaving = false; save(t.base) }) { Text(stringResource(R.string.save)) } },
            dismissButton = {
                if (stays) TextButton({ leaving = false; if (t.isAway) nav.back() else done() }) { Text(stringResource(R.string.live_leave)) }
                TextButton({ leaving = false; scope.launch { var left = false; if (attempt(R.string.live_discard_failed) { left = t.discard(all = false) }) { if (left && t.people.isEmpty()) rest = true else done() } } }) {
                    Text(stringResource(if (t.people.isNotEmpty()) R.string.live_discard_mine else R.string.discard), color = MaterialTheme.colorScheme.error)
                }
            },
        )
    }
    if (rest) AlertDialog(
        { rest = false }, title = { Text(stringResource(R.string.live_rest_title)) }, text = { Text(stringResource(R.string.live_rest_text)) },
        confirmButton = { TextButton({ rest = false; done() }) { Text(stringResource(R.string.live_leave)) } },
        dismissButton = {
            TextButton({ rest = false; scope.launch { if (attempt(R.string.live_discard_failed) { t.discard(all = true) }) done() } }) {
                Text(stringResource(R.string.live_discard_all), color = MaterialTheme.colorScheme.error)
            }
        },
    )
    other?.let { theirs ->
        AlertDialog(
            { other = null }, title = { Text(stringResource(R.string.conflict_title)) }, text = { Text(stringResource(R.string.conflict_text)) },
            confirmButton = { TextButton({ other = null; t.base = theirs; save(theirs) }) { Text(stringResource(R.string.conflict_mine)) } },
            dismissButton = { TextButton({ other = null; done() }) { Text(stringResource(R.string.conflict_theirs)) } },
        )
    }
}

/** Who else writes here, in the colours of their cursors. */
@Composable private fun Others(people: List<Together.Person>) {
    val somebody = stringResource(R.string.live_somebody)
    val names = people.map { it.name.ifBlank { somebody } }
    val said = when (names.size) { 0 -> ""; 1 -> stringResource(R.string.live_one, names[0]); else -> stringResource(R.string.live_many, names.joinToString(", ")) }
    val caley = LocalCaley.current
    Row(
        Modifier.semantics { liveRegion = LiveRegionMode.Polite; if (said.isNotEmpty()) contentDescription = said }
            .then(if (names.isEmpty()) Modifier else Modifier.clip(CircleShape).clickable { caley.say(if (names.size == 1) R.string.live_one else R.string.live_many, names.joinToString(", ")) }.padding(8.dp)),
        Arrangement.spacedBy((-6).dp), Alignment.CenterVertically,
    ) {
        for ((i, p) in people.take(3).withIndex()) Circle(if (i == 2 && people.size > 3) "+${people.size - 2}" else initials(names[i]), colorOf(p.color))
    }
}

@Composable private fun Circle(text: String, color: Color) = Box(Modifier.size(30.dp).clip(CircleShape).background(color), Alignment.Center) {
    Text(text, Modifier.clearAndSetSemantics {}, Color.White, style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Clip)
}

private fun colorOf(hex: String) = runCatching { Color(android.graphics.Color.parseColor(hex)) }.getOrDefault(Color.Gray)

/** The others' cursors and selections over the text, each with its name for a moment after it moved. */
@Composable private fun Cursors(layout: TextLayoutResult, cursors: List<Together.Cursor>, modifier: Modifier) {
    val somebody = stringResource(R.string.live_somebody)
    val measurer = rememberTextMeasurer()
    val style = MaterialTheme.typography.labelSmall.copy(color = Color.White, fontWeight = FontWeight.SemiBold)
    val dark = MaterialTheme.colorScheme.surface.luminance() < .5f
    val named = remember { mutableStateMapOf<String, Boolean>() }
    for (c in cursors) androidx.compose.runtime.key(c.id) { LaunchedEffect(c.from, c.to) { named[c.id] = true; delay(2500); named[c.id] = false } }
    Canvas(modifier) {
        val end = layout.layoutInput.text.length
        for (c in cursors) {
            val paper = colorOf(c.color)
            val color = if (dark) lerp(paper, Color.White, .35f) else paper
            val a = minOf(c.from, c.to).coerceIn(0, end)
            val b = maxOf(c.from, c.to).coerceIn(0, end)
            if (b > a) drawPath(layout.getPathForRange(a, b), color, alpha = .28f)
            val at = layout.getCursorRect(c.to.coerceIn(0, end))
            val wide = 2.dp.toPx()
            drawRect(color, Offset(at.left - wide / 2, at.top), Size(wide, at.height))
            if (named[c.id] != true) continue
            val label = measurer.measure(c.name.ifBlank { somebody }, style, TextOverflow.Ellipsis, maxLines = 1, constraints = androidx.compose.ui.unit.Constraints(maxWidth = (size.width / 2).toInt().coerceAtLeast(1)))
            val pad = 4.dp.toPx()
            val box = Size(label.size.width + 2 * pad, label.size.height + pad)
            // over the line; under it at the very top
            val corner = Offset((at.left - wide / 2).coerceAtMost(size.width - box.width).coerceAtLeast(0f), if (at.top >= box.height) at.top - box.height else at.bottom)
            drawRoundRect(paper, corner, box, CornerRadius(4.dp.toPx()))
            drawText(label, topLeft = corner + Offset(pad, pad / 2))
        }
    }
}

/** What is looked at stays where it is on the screen when others write above it: the line with the cursor, else the topmost. */
private class Still(private val scroll: ScrollState) {
    var height = 0
    var top = 0f
    private var layout: TextLayoutResult? = null
    private var held: Pair<Int, Float>? = null

    /** The text is about to change by others; `move` says where a place in it is then. */
    fun keep(cursor: Int, move: (Int) -> Int) {
        val l = layout ?: return
        val from = scroll.value - top
        val length = l.layoutInput.text.length
        fun line(at: Int) = l.getLineTop(l.getLineForOffset(at.coerceIn(0, length)))
        val at = cursor.takeIf { line(it) in from..from + height } ?: if (from <= 0) return else l.getOffsetForPosition(Offset(0f, from))
        held = move(at) to line(at)
    }

    fun laid(now: TextLayoutResult) {
        layout = now
        val (at, was) = held ?: return
        held = null
        val by = now.getLineTop(now.getLineForOffset(at.coerceIn(0, now.layoutInput.text.length))) - was
        if (by != 0f) scroll.dispatchRawDelta(by)
    }
}

/** Return in a list begins the next item; on an empty one it ends the list. */
fun continued(old: TextFieldValue, new: TextFieldValue): TextFieldValue {
    val at = new.selection.start
    if (!new.selection.collapsed || new.text.length != old.text.length + 1 || at == 0 || new.text[at - 1] != '\n' || !old.selection.collapsed || old.selection.start != at - 1) return new
    val from = new.text.lastIndexOf('\n', at - 2) + 1
    val line = new.text.substring(from, at - 1)
    val m = Regex("^(\\s*)([-*+] \\[[ xX]] |[-*+] |(\\d{1,9})([.)]) |> )").find(line) ?: return new
    if (m.value.length == line.length) return TextFieldValue(new.text.removeRange(from, at), TextRange(from))
    val mark = m.groupValues[3].toLongOrNull()?.let { "${m.groupValues[1]}${it + 1}${m.groupValues[4]} " } ?: m.value.replace(Regex("\\[[xX]]"), "[ ]")
    return TextFieldValue(new.text.substring(0, at) + mark + new.text.substring(at), TextRange(at + mark.length))
}
