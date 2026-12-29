package app.caley.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.caley.Caley
import app.caley.R
import app.caley.SealedImage
import app.caley.SignedIn
import app.caley.Topic
import app.caley.core.Fetched
import app.caley.core.HttpError
import app.caley.core.Markdown
import app.caley.core.Page
import app.caley.core.SignedOut
import app.caley.core.Target
import app.caley.core.Tree
import app.caley.core.above
import app.caley.core.below
import app.caley.core.isSealed
import app.caley.core.isSealedFile
import app.caley.core.json
import app.caley.core.rows
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import java.io.IOException
import java.time.LocalDate
import java.time.OffsetDateTime
import java.time.ZoneId

@OptIn(ExperimentalMaterial3Api::class)
@Composable fun WikiScreen() {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    var space by rememberSaveable { mutableStateOf(caley.settings.space) }
    var open by rememberSaveable { mutableStateOf(emptyList<String>()) }
    var choosing by remember { mutableStateOf(false) }
    val spacesLoad = load(caley.repo.spaces)
    val sealedLoad = load(caley.repo.sealedSpaces)
    val spaces = spacesLoad.value?.items.orEmpty() + sealedLoad.value.orEmpty().map { it.asSpace() }
    // a wiki the user is no longer in
    LaunchedEffect(spaces) { if ((if (isSealed(space)) sealedLoad else spacesLoad).value != null && spaces.none { it.param == space }) space = "" }
    val sealed = isSealed(space)
    val ready = isOpen(space)
    val tree = load(if (ready) caley.repo.tree(space) else null)
    val attempt = rememberAttempt()
    val here = spaces.firstOrNull { it.param == space }
    val name = if (space.isEmpty()) stringResource(R.string.my_wiki) else here?.name.orEmpty()
    Box(Modifier.fillMaxSize()) {
        Column {
            TopBar(name, titleTap = if (spaces.size > 1) ({ choosing = true }) else null) {
                if (sealed && ready) Act(Icons.Unlock, stringResource(R.string.vault_lock)) { caley.scope.launch { caley.encryption.lock() } }
                Act(Icons.Search, stringResource(R.string.search)) { nav.controller.navigate(if (sealed) SealedSearchRoute(space) else SearchRoute) }
            }
            if (!ready) { Closed(space); return@Column }
            if (sealed) Unseen()
            var pulled by remember { mutableStateOf(false) }
            PullToRefreshBox(pulled, { scope.launch { pulled = true; spacesLoad.refresh(); sealedLoad.refresh(); if (sealed) attempt { caley.sealed.look(space) }; tree.refresh(); pulled = false } }, Modifier.weight(1f)) {
                LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(top = 4.dp, bottom = 96.dp)) {
                    val t = tree.value
                    if (sealed && here?.role == "owner" && sealedLoad.value.orEmpty().any { it.asSpace().param == space && it.renew }) item {
                        Note(Icons.Shield, stringResource(R.string.sealed_renew), action = stringResource(R.string.open_in_browser) to { nav.browse(caley.client.url("/wiki/", "space" to space).toString()) })
                    }
                    items(t?.rows(open.toSet()).orEmpty(), { it.node.id }) { r ->
                        val count = t!!.below(r.node.id).size
                        Row(Modifier.animateItem().fillMaxWidth().heightIn(min = 56.dp), verticalAlignment = Alignment.CenterVertically) {
                            Row(
                                Modifier.weight(1f).clickable { nav.page(space, r.node.id, r.node.title) }.heightIn(min = 56.dp).padding(start = 18.dp + 26.dp * r.depth.coerceAtMost(7), end = 8.dp, top = 6.dp, bottom = 6.dp),
                                Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
                            ) {
                                if (r.depth == 0) IconTile(Icons.Wiki)
                                Text(r.node.title.ifBlank { stringResource(R.string.untitled) }, style = MaterialTheme.typography.bodyLarge, fontWeight = if (r.depth == 0) FontWeight.SemiBold else FontWeight.Normal, maxLines = 2, overflow = TextOverflow.Ellipsis)
                            }
                            if (r.hasBelow) {
                                val label = stringResource(if (r.open) R.string.fold else R.string.unfold, r.node.title)
                                Row(
                                    Modifier.clickable(onClickLabel = label) { open = if (r.open) open - r.node.id else open + r.node.id }.heightIn(min = 56.dp).widthIn(min = 72.dp).padding(start = 8.dp, end = 18.dp).semantics { contentDescription = label },
                                    Arrangement.spacedBy(6.dp, Alignment.End), Alignment.CenterVertically,
                                ) {
                                    Text("$count", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    Icon(Icons.Down, null, Modifier.size(20.dp).rotate(if (r.open) 180f else 0f), MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                            }
                        }
                    }
                    if (t?.items.isNullOrEmpty() && tree.looked) item { Empty(stringResource(if (t == null && sealed) (if (tree.problem == Fetched.Offline) R.string.needs_connection else R.string.sealed_failed) else if (t == null) R.string.nothing_kept else R.string.no_pages)) }
                }
            }
        }
        if (ready && (space.isEmpty() || here?.writable == true)) Fab(Icons.Plus, stringResource(R.string.page), stringResource(R.string.new_page), Modifier.align(Alignment.BottomEnd)) { nav.over = Over.NewPage(space = space) }
    }
    if (choosing) Sheet(stringResource(R.string.wikis), close = { choosing = false }) {
        for (s in spaces) {
            val shut = isSealed(s.param)
            SheetOption(if (shut) Icons.Lock else Icons.Wiki, if (s.personal) stringResource(R.string.my_wiki) else s.name, stringResource(if (shut) R.string.sealed else if (s.personal) R.string.only_you else R.string.shared), on = s.param == space) {
                space = s.param; caley.settings.space = s.param; choosing = false
                // chosen to be read: it asks for the finger by itself, this once
                if (shut) nav.scope.launch { attempt { caley.encryption.open() } }
            }
        }
    }
}

@Composable fun PageScreen(space: String, id: String) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    if (!isOpen(space)) return Column(Modifier.fillMaxSize()) { TopBar(stringResource(R.string.wiki_page), back = nav::back); Closed(space) }
    val sealed = isSealed(space)
    if (sealed) Unseen()
    val tree = load(caley.repo.tree(space)).value
    // the pages beside it; swiping goes through them
    val beside = remember(tree == null) { tree?.let { t -> t.below(t.items.firstOrNull { it.id == id }?.parent).map { it.id } }?.takeIf { id in it } ?: listOf(id) }
    val pager = rememberPagerState(beside.indexOf(id)) { beside.size }
    // (the tree came after the page)
    LaunchedEffect(beside) { val at = beside.indexOf(id); if (pager.currentPage != at) pager.scrollToPage(at) }
    val now = beside.getOrElse(pager.settledPage) { id }
    val page = load(caley.repo.page(space, now)).value
    val spaces = load(caley.repo.spaces).value?.items.orEmpty() + load(if (sealed) caley.repo.sealedSpaces else null).value.orEmpty().map { it.asSpace() }
    val writable = space.isEmpty() || spaces.firstOrNull { it.param == space }?.writable == true
    val mine = stringResource(R.string.my_wiki)
    val wiki = if (space.isEmpty()) mine else spaces.firstOrNull { it.param == space }?.name.orEmpty()
    val server = caley.client.server
    Column(Modifier.fillMaxSize()) {
        TopBar((listOf(wiki) + tree?.above(now).orEmpty().map { it.title }).joinToString(" / "), back = nav::back, titleTap = { nav.over = Over.Place(space, now) })
        Box(Modifier.weight(1f)) {
            HorizontalPager(pager, Modifier.fillMaxSize(), key = { beside[it] }, verticalAlignment = Alignment.Top) { OnePage(space, beside[it], tree, writable) }
            if (page != null) ActionBar(Modifier.align(Alignment.BottomCenter)) {
                if (writable) BarButton(Icons.Compose, stringResource(R.string.edit), main = true, text = true) { nav.controller.navigate(EditRoute(space, now)) }
                BarButton(Icons.Clock, stringResource(R.string.remind_me), text = true) {
                    val url = caley.client.url("/wiki/", "space" to space.ifEmpty { null }, "id" to now).toString()
                    nav.over = Over.NewTask(page.data.title, LocalDate.now().plusDays(1), url, from = page.data.title, secret = sealed)
                }
            }
        }
    }
}

@Composable private fun OnePage(space: String, id: String, tree: Tree?, writable: Boolean) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val context = LocalContext.current
    val sealed = isSealed(space)
    val q = caley.repo.page(space, id)
    val loaded = load(q)
    val page = loaded.value
    val density = LocalDensity.current
    val wide = with(density) { LocalWindowInfo.current.containerSize.width }
    val tasks = load(caley.repo.tasks(), Topic.TASKS).value.orEmpty().filter { t -> t.url?.let { Target.of(it, caley.client.server) as? Target.WikiPage }?.let { it.id == id } == true }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        if (page == null) { if (loaded.looked) Empty(stringResource(when (val p = loaded.problem) {
            Fetched.Offline -> R.string.needs_connection
            is Fetched.Failed -> if (sealed && p.error.status != 404) R.string.sealed_failed else R.string.not_here
            else -> R.string.not_here
        })) else Busy(); return@Column }
        Text(page.data.title, Modifier.padding(horizontal = 20.dp).padding(top = 4.dp).semantics { heading() }, style = MaterialTheme.typography.headlineSmall)
        page.updatedAt?.let { runCatching { OffsetDateTime.parse(it).atZoneSameInstant(ZoneId.systemDefault()).toLocalDate() }.getOrNull() }
            ?.let { Text(stringResource(R.string.changed, dayName(it)), Modifier.padding(horizontal = 20.dp, vertical = 4.dp), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        SelectionContainer {
            MarkdownView(
                page.data.body, Modifier.padding(horizontal = 20.dp, vertical = 10.dp), { if (sealed && isSealedFile(it)) ask(caley, caley.scope) { Files.open(context, caley, space, it) } else nav.link(it, space) },
                tick = if (!writable) null else { index, done -> ask(caley, caley.scope) { tick(caley, space, id, index, done) } },
                // (the server makes them smaller; images of other addresses are not asked for)
                image = { src -> if (sealed) SealedImage(space, src).takeIf { isSealedFile(src) } else if (src.startsWith("/wiki-api/media/")) caley.repo.wikiImageUrl(src, if (wide <= 960) 960 else if (wide <= 1440) 1440 else 1920).toString() else null },
                secret = sealed, formulas = true,
            )
        }
        val below = tree?.below(id).orEmpty()
        if (below.isNotEmpty()) Head(stringResource(R.string.pages_below), "${below.size}")
        for (n in below) { val more = tree!!.below(n.id).size; LinkRow(Icons.Wiki, n.title, if (more > 0) pluralStringResource(R.plurals.pages_below, more, more) else "") { nav.page(space, n.id, n.title) } }
        if (writable) LinkRow(Icons.Plus, stringResource(R.string.new_page_below)) { nav.over = Over.NewPage(space = space, parent = id) }
        if (tasks.isNotEmpty()) { Head(stringResource(R.string.connected)); for (t in tasks) LinkRow(Icons.Tasks, t.summary, taskLine(t)) { nav.over = Over.OneTask(t) } }
        Spacer(Modifier.height(120.dp))
    }
}

/** A checkbox of the page as it is now: ticked at once, saved as a version like any other. */
private suspend fun tick(caley: Caley, space: String, id: String, index: Int, done: Boolean) {
    val q = caley.repo.page(space, id)
    val shown = caley.offline.kept(q) ?: return
    val body = Markdown.tick(shown.data.body, index, done) ?: return
    caley.offline.edit(q) { it.copy(data = it.data.copy(body = body)) }
    try {
        caley.repo.savePage(space, shown, shown.data.title, body)
        caley.offline.refresh(q)
    } catch (e: Exception) {
        // somebody changed the page meanwhile, or there is no connection: it shows as it is
        caley.offline.edit(q) { shown }
        caley.offline.refresh(q)
        throw e
    }
}

/** An edit under way, kept on the phone. */
@Serializable private data class Edit(val title: String, val body: String, val page: Page)

@Composable fun EditScreen(space: String, id: String) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    // (a text under way is kept, and comes back once the wiki is open again)
    if (!isOpen(space)) return Column(Modifier.fillMaxSize()) { TopBar(stringResource(R.string.edit), back = nav::back, closes = true); Closed(space) }
    if (isSealed(space)) Unseen()
    val key = "edit:$space:$id"
    val q = caley.repo.page(space, id)
    val start by produceState<Edit?>(null) {
        value = caley.offline.note(key)?.let { if (isSealed(space)) caley.keys.open(it) else it }?.let { runCatching { json.decodeFromString<Edit>(it) }.getOrNull() } ?: run {
            // what is edited is the page as it is now, when it can be read
            caley.note(caley.offline.refresh(q))
            caley.offline.kept(q)?.let { Edit(it.data.title, it.data.body, it) }
        }
        if (value == null) { caley.say(R.string.needs_connection); nav.back() }
    }
    start?.let { PageEditor(space, id, key, it) } ?: Column { TopBar("", back = nav::back); Busy() }
}

@Composable private fun PageEditor(space: String, id: String, key: String, start: Edit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    val q = caley.repo.page(space, id)
    var base by remember { mutableStateOf(start.page) }
    var title by remember { mutableStateOf(start.title) }
    var body by remember { mutableStateOf(TextFieldValue(start.body)) }
    var other by remember { mutableStateOf<Page?>(null) }
    var leaving by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    val edited = title != base.data.title || body.text != base.data.body
    LaunchedEffect(title, body.text) { delay(500); caley.offline.note(key, if (edited) json.encodeToString(Edit(title, body.text, base)).let { if (isSealed(space)) caley.keys.seal(it) else it } else null) }
    val done = { caley.scope.launch { caley.offline.note(key, null) }; nav.back() }
    val save = { over: Page ->
        saving = true
        scope.launch {
            try {
                caley.repo.savePage(space, over, title.trim().ifEmpty { over.data.title }, body.text)
                caley.offline.note(key, null)
                caley.offline.refresh(q)
                caley.offline.refresh(caley.repo.tree(space))
                nav.back()
            } catch (_: IOException) {
                // the text stays here, and on the phone
                caley.say(R.string.needs_connection)
            } catch (e: HttpError) {
                if (e.status == 409) { caley.offline.refresh(q); other = caley.offline.kept(q) } else caley.say(R.string.server_trouble)
            } catch (_: SignedOut) {
                caley.signedIn.value = SignedIn.AGAIN
            }
            saving = false
        }
        Unit
    }
    BackHandler(edited) { leaving = true }
    Column(Modifier.fillMaxSize().imePadding()) {
        TopBar(stringResource(R.string.edit), back = { if (edited) leaving = true else done() }, closes = true) { TextButton({ save(base) }, enabled = edited && !saving) { Text(stringResource(R.string.save)) } }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp)) {
            val titleHint = stringResource(R.string.title)
            BasicTextField(
                title, { title = it.replace('\n', ' ') }, Modifier.fillMaxWidth().padding(vertical = 6.dp).semantics { contentDescription = titleHint },
                textStyle = MaterialTheme.typography.headlineSmall.copy(color = MaterialTheme.colorScheme.onSurface), cursorBrush = SolidColor(MaterialTheme.colorScheme.primary), keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences),
            )
            val hint = stringResource(R.string.start_writing)
            BasicTextField(
                body, { body = continued(body, it) }, Modifier.fillMaxWidth().heightIn(min = 300.dp).padding(vertical = 8.dp).semantics { contentDescription = hint },
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = MaterialTheme.colorScheme.onSurface), cursorBrush = SolidColor(MaterialTheme.colorScheme.primary), keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences),
                decorationBox = { inner -> Box { if (body.text.isEmpty()) Text(hint, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant); inner() } },
            )
        }
        FormatBar(body, { body = it }, page = true)
    }
    if (leaving) AlertDialog(
        { leaving = false }, title = { Text(stringResource(R.string.leave_title)) }, text = { Text(stringResource(R.string.leave_text)) },
        confirmButton = { TextButton({ leaving = false; save(base) }) { Text(stringResource(R.string.save)) } },
        dismissButton = { TextButton({ leaving = false; done() }) { Text(stringResource(R.string.discard), color = MaterialTheme.colorScheme.error) } },
    )
    other?.let { theirs ->
        AlertDialog(
            { other = null }, title = { Text(stringResource(R.string.conflict_title)) }, text = { Text(stringResource(R.string.conflict_text)) },
            confirmButton = { TextButton({ other = null; base = theirs; save(theirs) }) { Text(stringResource(R.string.conflict_mine)) } },
            dismissButton = { TextButton({ other = null; done() }) { Text(stringResource(R.string.conflict_theirs)) } },
        )
    }
}

/** Return in a list begins the next item; on an empty one it ends the list. */
fun continued(old: TextFieldValue, new: TextFieldValue): TextFieldValue {
    val at = new.selection.start
    if (!new.selection.collapsed || new.text.length != old.text.length + 1 || at == 0 || new.text[at - 1] != '\n' || !old.selection.collapsed || old.selection.start != at - 1) return new
    val from = new.text.lastIndexOf('\n', at - 2) + 1
    val line = new.text.substring(from, at - 1)
    val m = Regex("^(\\s*)([-*+] \\[[ xX]] |[-*+] |(\\d{1,9})([.)]) |> )").find(line) ?: return new
    if (m.value.length == line.length) return TextFieldValue(new.text.removeRange(from, at), androidx.compose.ui.text.TextRange(from))
    val mark = m.groupValues[3].toLongOrNull()?.let { "${m.groupValues[1]}${it + 1}${m.groupValues[4]} " } ?: m.value.replace(Regex("\\[[xX]]"), "[ ]")
    return TextFieldValue(new.text.substring(0, at) + mark + new.text.substring(at), androidx.compose.ui.text.TextRange(at + mark.length))
}
