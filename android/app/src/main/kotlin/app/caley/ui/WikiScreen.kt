package app.caley.ui

import androidx.compose.runtime.mutableStateMapOf
import android.text.format.Formatter
import app.caley.core.WikiFiles
import kotlinx.coroutines.Job
import androidx.compose.material3.LinearProgressIndicator
import app.caley.core.wikiFileName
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
import androidx.compose.material3.AssistChip
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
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
import app.caley.core.PageMark
import app.caley.core.SignedOut
import app.caley.core.Stage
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
                                val mark = if (r.depth == 0) remember(r.node.title) { PageMark.of(r.node.title) } else null
                                if (mark != null) PageTile(mark)
                                Text((mark?.title ?: r.node.title).ifBlank { stringResource(R.string.untitled) }, style = MaterialTheme.typography.bodyLarge, fontWeight = if (r.depth == 0) FontWeight.SemiBold else FontWeight.Normal, maxLines = 2, overflow = TextOverflow.Ellipsis)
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
                    if (t != null && (space.isEmpty() || here?.writable == true)) item { LinkRow(Icons.Trash, stringResource(R.string.trash), stringResource(R.string.trash_days)) { nav.controller.navigate(TrashRoute(space)) } }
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
    FollowWiki(space)
    val tree = load(caley.repo.tree(space), Topic.WIKI).value
    // the pages beside it; swiping goes through them
    val beside = remember(tree == null) { tree?.let { t -> t.below(t.items.firstOrNull { it.id == id }?.parent).map { it.id } }?.takeIf { id in it } ?: listOf(id) }
    val pager = rememberPagerState(beside.indexOf(id)) { beside.size }
    // (the tree came after the page)
    LaunchedEffect(beside) { val at = beside.indexOf(id); if (pager.currentPage != at) pager.scrollToPage(at) }
    val now = beside.getOrElse(pager.settledPage) { id }
    val page = load(caley.repo.page(space, now), Topic.WIKI).value
    val spaces = load(caley.repo.spaces).value?.items.orEmpty() + load(if (sealed) caley.repo.sealedSpaces else null).value.orEmpty().map { it.asSpace() }
    val writable = space.isEmpty() || spaces.firstOrNull { it.param == space }?.writable == true
    val mine = stringResource(R.string.my_wiki)
    val wiki = if (space.isEmpty()) mine else spaces.firstOrNull { it.param == space }?.name.orEmpty()
    var staging by remember { mutableStateOf(false) }
    var moving by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf(false) }
    val node = tree?.items?.firstOrNull { it.id == now }
    if (moving && tree != null && node != null) MoveSheet(space, node, tree) { moving = false }
    if (deleting && page != null) DeletePage(space, now, page.data.title, tree) { deleting = false }
    if (staging && page != null) StageSheet(space, now, Stage.of(page.data.stage), page.data.title) { staging = false }
    Column(Modifier.fillMaxSize()) {
        TopBar((listOf(wiki) + tree?.above(now).orEmpty().map { it.title }).joinToString(" / "), back = nav::back, titleTap = { nav.over = Over.Place(space, now) }) {
            if (writable && page != null) Act(Icons.Tag, stringResource(R.string.status)) { staging = true }
            if (page != null) Box {
                var more by remember { mutableStateOf(false) }
                Act(Icons.More, stringResource(R.string.more)) { more = true }
                DropdownMenu(more, { more = false }) {
                    @Composable fun item(icon: ImageVector, label: Int, act: () -> Unit) = DropdownMenuItem({ Text(stringResource(label)) }, { more = false; act() }, leadingIcon = { Icon(icon, null, Modifier.size(20.dp)) })
                    if (writable && tree?.items.orEmpty().any { it.id == now }) item(Icons.Folder, R.string.move) { moving = true }
                    item(Icons.Clock, R.string.history) { nav.controller.navigate(HistoryRoute(space, now, if (sealed) "" else page.data.title)) }
                    if (writable && tree != null) item(Icons.Trash, R.string.delete) { deleting = true }
                }
            }
        }
        Box(Modifier.weight(1f)) {
            HorizontalPager(pager, Modifier.fillMaxSize(), key = { beside[it] }, verticalAlignment = Alignment.Top) { OnePage(space, beside[it], tree, writable) { staging = true } }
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

@Composable private fun OnePage(space: String, id: String, tree: Tree?, writable: Boolean, stage: () -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val sealed = isSealed(space)
    val q = caley.repo.page(space, id)
    val loaded = load(q, Topic.WIKI)
    val page = loaded.value
    val linking = load(caley.repo.links(space, id), Topic.WIKI).value?.items.orEmpty()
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
        Stage.of(page.data.stage)?.let { AssistChip(stage, { Text(stageName(it)) }, Modifier.padding(horizontal = 20.dp), enabled = writable, leadingIcon = { Icon(Icons.Tag, stringResource(R.string.status), Modifier.size(18.dp)) }) }
        SelectionContainer { PageText(space, page.data.body, if (!writable) null else { index, done -> ask(caley, caley.scope) { tick(caley, space, id, index, done) } }) }
        val below = tree?.below(id).orEmpty()
        if (below.isNotEmpty()) Head(stringResource(R.string.pages_below), "${below.size}")
        for (n in below) { val more = tree!!.below(n.id).size; PageRow(n.title, if (more > 0) pluralStringResource(R.plurals.pages_below, more, more) else "") { nav.page(space, n.id, n.title) } }
        if (writable) LinkRow(Icons.Plus, stringResource(R.string.new_page_below)) { nav.over = Over.NewPage(space = space, parent = id) }
        if (linking.isNotEmpty()) Head(stringResource(R.string.linked_from), "${linking.size}")
        for (n in linking) PageRow(n.title.ifBlank { stringResource(R.string.untitled) }, tree?.above(n.id).orEmpty().joinToString(" / ") { it.title }) { nav.page(space, n.id, n.title) }
        if (tasks.isNotEmpty()) { Head(stringResource(R.string.connected)); for (t in tasks) LinkRow(Icons.Tasks, t.summary, taskLine(t)) { nav.over = Over.OneTask(t) } }
        Spacer(Modifier.height(120.dp))
    }
}

private class Coming(val name: String, val share: Float)

/** The text of a page, or of an earlier version of it. */
@Composable internal fun PageText(space: String, body: String, tick: ((index: Int, done: Boolean) -> Unit)? = null) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val context = LocalContext.current
    val sealed = isSealed(space)
    val wide = LocalWindowInfo.current.containerSize.width
    var risky by remember { mutableStateOf<Pair<String, suspend () -> Unit>?>(null) }
    var job by remember { mutableStateOf<Job?>(null) }
    // a file on its way that is large enough to wait for
    var coming by remember { mutableStateOf<Coming?>(null) }
    fun moved(name: String, done: Long, size: Long) { if (size > WikiFiles.MAX / 4) coming = Coming(name, done.toFloat() / size) }
    fun fetch(act: suspend () -> Unit) { job = ask(caley, caley.scope, { coming = null }) { act() } }
    fun open(name: String, act: suspend () -> Unit) { if (Files.isRisky(name)) risky = name to act else fetch(act) }
    coming?.let { c ->
        AlertDialog(
            { }, title = { Text(c.name, maxLines = 2, overflow = TextOverflow.Ellipsis) }, text = { LinearProgressIndicator({ c.share }, Modifier.fillMaxWidth()) },
            confirmButton = { TextButton({ job?.cancel(); coming = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    risky?.let { (name, act) ->
        AlertDialog(
            { risky = null }, title = { Text(name) }, icon = { Icon(Icons.Warn, null) }, text = { Text(stringResource(R.string.risky_file)) },
            confirmButton = { TextButton({ risky = null }) { Text(stringResource(R.string.cancel)) } }, dismissButton = { TextButton({ risky = null; fetch(act) }) { Text(stringResource(R.string.open_anyway)) } },
        )
    }
    val sizes = remember { mutableStateMapOf<String, Long>() }
    LaunchedEffect(body) { for (url in WikiFiles.links(body)) if (url !in sizes) launch { caley.repo.fileSize(url)?.let { sizes[url] = it } } }
    MarkdownView(
        body, Modifier.padding(horizontal = 20.dp, vertical = 10.dp), { link ->
            val name = wikiFileName(link)
            if (sealed && isSealedFile(link)) ask(caley, caley.scope) {
                val large = caley.sealed.large(space, link)
                if (large != null) { open(large.name) { moved(large.name, 0, large.size); Files.open(context, caley, large) { moved(large.name, it, large.size) } }; return@ask }
                val f = try { caley.sealed.file(space, link) } catch (_: OutOfMemoryError) { caley.say(R.string.file_unreadable); return@ask }
                open(f.name) { Files.open(context, caley, f) }
            } else if (name != null) open(name) { Files.openWiki(context, caley, link, name) { done, size -> moved(name, done, size) } }
            else nav.link(link, space)
        },
        tick = tick,
        // (the server makes them smaller; images of other addresses are not asked for)
        image = { src -> if (sealed) SealedImage(space, src).takeIf { isSealedFile(src) } else if (src.startsWith("/wiki-api/media/")) caley.repo.wikiImageUrl(src, if (wide <= 960) 960 else if (wide <= 1440) 1440 else 1920).toString() else null },
        secret = sealed, formulas = true, size = { sizes[it]?.let { n -> Formatter.formatShortFileSize(context, n) } },
    )
}

/** Whether the user may change what is in a wiki. */
@Composable internal fun mayWrite(space: String): Boolean {
    val repo = LocalCaley.current.repo
    if (space.isEmpty()) return true
    val spaces = if (isSealed(space)) load(repo.sealedSpaces).value.orEmpty().map { it.asSpace() } else load(repo.spaces).value?.items.orEmpty()
    return spaces.firstOrNull { it.param == space }?.writable == true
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
