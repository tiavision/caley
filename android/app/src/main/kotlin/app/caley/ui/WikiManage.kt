package app.caley.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import app.caley.R
import app.caley.SignedIn
import app.caley.core.HttpError
import app.caley.core.SignedOut
import app.caley.core.Trashed
import app.caley.core.Tree
import app.caley.core.TreeNode
import app.caley.core.Version
import app.caley.core.above
import app.caley.core.below
import app.caley.core.isSealed
import app.caley.core.within
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.IOException
import java.time.OffsetDateTime

/** What the server says when it is asked, kept nowhere: a page's versions, the trash. */
private class Asked<T>(val value: T? = null, val offline: Boolean = false, val failed: Boolean = false)

@Composable private fun <T> asked(vararg keys: Any?, read: suspend () -> T): Asked<T>? {
    val caley = LocalCaley.current
    var got by remember(*keys) { mutableStateOf<Asked<T>?>(null) }
    LaunchedEffect(*keys) {
        got = try { Asked(read()) } catch (_: IOException) { Asked(offline = true) } catch (_: HttpError) { Asked(failed = true) } catch (_: SignedOut) { caley.signedIn.value = SignedIn.AGAIN; Asked(failed = true) }
    }
    return got
}

@Composable private fun Missing(a: Asked<*>?) = when {
    a == null -> Busy()
    a.offline -> Empty(stringResource(R.string.needs_connection))
    else -> Empty(stringResource(R.string.server_trouble))
}

/** In a title's place when it has none. */
@Composable private fun titled(title: String) = title.ifBlank { stringResource(R.string.untitled) }

@Composable private fun moment(at: String) = fullTime(runCatching { OffsetDateTime.parse(at).toEpochSecond() }.getOrNull())

/** Where a page goes: first the page it is to be below, then its place there. The pages below it go along. */
@Composable fun MoveSheet(space: String, node: TreeNode, tree: Tree, close: () -> Unit) {
    val caley = LocalCaley.current
    val scope = rememberCoroutineScope()
    val wiki = stringResource(R.string.wiki_top)
    var q by remember { mutableStateOf("") }
    // (null: not chosen yet; a pair, since the wiki's top is a page's `null`)
    var into by remember { mutableStateOf<Pair<String?, String>?>(null) }
    var busy by remember { mutableStateOf(false) }
    var taken by remember { mutableStateOf(false) }
    val own = remember(tree) { tree.within(node.id).toSet() }
    fun move(parent: String?, name: String, after: String?) {
        if (busy) return
        busy = true
        ask(caley, scope, { busy = false }) {
            try { caley.repo.movePage(space, node.id, parent, after) } catch (e: HttpError) {
                // (pages beside each other have addresses of their own, made from their titles)
                if (e.status != 422 || "taken" !in e.detail) throw e
                taken = true
                return@ask
            }
            caley.offline.refresh(caley.repo.tree(space))
            caley.offline.refresh(caley.repo.page(space, node.id))
            close()
            caley.say(R.string.moved_to, name)
        }
    }
    val chosen = into
    Sheet(stringResource(R.string.move_page, titled(node.title)), stringResource(if (chosen == null) R.string.move_page_text else R.string.move_place), close, stays = true) {
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth().padding(horizontal = 22.dp))
        if (taken) Note(Icons.Warn, stringResource(R.string.title_taken), warn = true)
        if (chosen == null) {
            if (tree.items.size > 12) OutlinedTextField(q, { q = it }, Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp), label = { Text(stringResource(R.string.find_page)) }, singleLine = true)
            // one with other pages below it asks for the place among them
            fun choose(id: String?, title: String) { taken = false; if (tree.below(id).any { it.id != node.id }) into = id to title else move(id, title, null) }
            val now = stringResource(R.string.is_here)
            if (q.isBlank()) SheetOption(Icons.Wiki, wiki, if (node.parent == null) now else "", on = node.parent == null) { choose(null, wiki) }
            val rows = remember(tree) { val out = mutableListOf<Pair<TreeNode, Int>>(); fun walk(p: String?, depth: Int) { if (depth <= 50) for (n in tree.below(p)) if (n.id !in own) { out += n to depth; walk(n.id, depth + 1) } }; walk(null, 0); out }
            for ((n, depth) in rows) if (q.isBlank() || n.title.contains(q.trim(), true)) {
                val title = titled(n.title)
                PageOption(title, if (n.id == node.parent) now else if (q.isBlank()) "" else tree.above(n.id).joinToString(" / ") { it.title }, indent = if (q.isBlank()) depth + 1 else 0, on = n.id == node.parent) { choose(n.id, title) }
            }
        } else {
            val (parent, name) = chosen
            val beside = tree.below(parent)
            val before = if (node.parent == parent) beside.getOrNull(beside.indexOfFirst { it.id == node.id } - 1)?.id else ""
            Head(name)
            SheetOption(Icons.Plus, stringResource(R.string.place_first), on = before == null) { move(parent, name, null) }
            for (n in beside) if (n.id != node.id) SheetOption(Icons.Down, stringResource(R.string.place_after, titled(n.title)), on = before == n.id) { move(parent, name, n.id) }
            SheetOption(Icons.Back, stringResource(R.string.another_page)) { into = null; taken = false }
        }
    }
}

/** Asks before a page goes, and says how many go with it. */
@Composable fun DeletePage(space: String, id: String, title: String, tree: Tree?, close: () -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val ids = tree?.within(id) ?: return
    AlertDialog(
        close, title = { Text(stringResource(R.string.delete_page, titled(title))) },
        text = { Text(stringResource(R.string.delete_page_text) + if (ids.size > 1) "\n\n" + pluralStringResource(R.plurals.delete_below, ids.size - 1, ids.size - 1) else "") },
        confirmButton = {
            TextButton({
                close()
                ask(caley, caley.scope) {
                    try { caley.repo.deletePages(space, ids) } finally { caley.offline.refresh(caley.repo.tree(space)) }
                    withContext(Dispatchers.Main) { nav.gone(space) }
                    caley.say(R.string.page_deleted)
                }
            }) { Text(stringResource(R.string.delete), color = MaterialTheme.colorScheme.error) }
        },
        dismissButton = { TextButton(close) { Text(stringResource(R.string.cancel)) } },
    )
}

/** Every save of a page, the newest first; one of them as it was, and back to it. */
@Composable fun HistoryScreen(space: String, id: String, title: String) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    var shown by rememberSaveable { mutableStateOf<Long?>(null) }
    if (!isOpen(space)) return Column(Modifier.fillMaxSize()) { TopBar(stringResource(R.string.history), back = nav::back); Closed(space) }
    if (isSealed(space)) Unseen()
    var again by remember { mutableIntStateOf(0) }
    var busy by remember { mutableStateOf(false) }
    val versions = asked(space, id, again) { caley.repo.versions(space, id) }
    val rev = shown
    val shared = space.isNotEmpty()
    val writable = mayWrite(space)
    BackHandler(rev != null) { shown = null }
    Column(Modifier.fillMaxSize()) {
        if (rev == null) {
            TopBar(stringResource(R.string.history), back = nav::back)
            LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 32.dp)) {
                item { Text(titled(title), Modifier.padding(horizontal = 18.dp).padding(bottom = 8.dp), style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                val list = versions?.value
                if (list == null) item { Missing(versions) }
                items(list.orEmpty(), { it.rev }) { v ->
                    LinkRow(if (v.current) Icons.Check else Icons.Clock, moment(v.at), listOfNotNull(stringResource(R.string.version_now).takeIf { v.current }, v.by.takeIf { shared && it.isNotBlank() }).joinToString(" · ")) { shown = v.rev }
                }
            }
        } else {
            val old = asked(space, id, rev) { caley.repo.version(space, id, rev) }
            val v: Version? = old?.value
            TopBar(v?.let { moment(it.at) }.orEmpty(), back = { shown = null })
            Box(Modifier.weight(1f)) {
                Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 120.dp)) {
                    if (v == null) { Missing(old); return@Column }
                    Text(v.data.title, Modifier.padding(horizontal = 20.dp).padding(top = 4.dp).semantics { heading() }, style = MaterialTheme.typography.headlineSmall)
                    if (v.data.body.isBlank()) Empty(stringResource(R.string.page_empty)) else SelectionContainer { PageText(space, v.data.body) }
                }
                val now = versions?.value?.firstOrNull { it.current }?.rev
                if (v != null && writable && now != null && now != rev) ActionBar(Modifier.align(Alignment.BottomCenter)) {
                    BarButton(Icons.Undo, stringResource(R.string.restore), main = true, text = true, enabled = !busy) {
                        busy = true
                        ask(caley, scope, { busy = false }) {
                            try { caley.repo.restoreVersion(space, id, rev, now) } catch (e: HttpError) {
                                if (e.status != 409) throw e
                                caley.say(R.string.version_conflict); shown = null; again++
                                return@ask
                            }
                            caley.offline.refresh(caley.repo.page(space, id))
                            caley.offline.refresh(caley.repo.tree(space))
                            nav.back()
                            caley.say(R.string.version_restored)
                        }
                    }
                }
            }
        }
    }
}

/** The pages deleted in the last 30 days, to bring back or to delete for good. */
@Composable fun TrashScreen(space: String) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    if (!isOpen(space)) return Column(Modifier.fillMaxSize()) { TopBar(stringResource(R.string.trash), back = nav::back); Closed(space) }
    if (isSealed(space)) Unseen()
    var again by remember { mutableIntStateOf(0) }
    var open by remember { mutableStateOf<Trashed?>(null) }
    var sure by remember { mutableStateOf<Trashed?>(null) }
    var busy by remember { mutableStateOf(false) }
    val trash = asked(space, again) { caley.repo.trash(space) }
    Column(Modifier.fillMaxSize()) {
        TopBar(stringResource(R.string.trash), back = nav::back)
        LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 32.dp)) {
            item { Text(stringResource(R.string.trash_text), Modifier.padding(horizontal = 18.dp).padding(bottom = 8.dp), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant) }
            if (busy) item { LinearProgressIndicator(Modifier.fillMaxWidth().padding(horizontal = 18.dp)) }
            val list = trash?.value
            if (list == null) item { Missing(trash) }
            else if (list.isEmpty()) item { Empty(stringResource(R.string.trash_empty)) }
            items(list.orEmpty(), { it.id }) { t -> PageRow(titled(t.title), deletedLine(t, space.isNotEmpty())) { if (!busy) open = t } }
        }
    }
    fun act(block: suspend () -> Unit) { busy = true; ask(caley, scope, { busy = false; again++ }) { try { block() } finally { caley.offline.refresh(caley.repo.tree(space)) } } }
    open?.let { t ->
        val below = t.ids.size - 1
        val notes = listOfNotNull(
            deletedLine(t, space.isNotEmpty()),
            if (below > 0) pluralStringResource(R.plurals.with_below, below, below) else null,
            t.until.takeIf { it.isNotEmpty() }?.let { u -> runCatching { OffsetDateTime.parse(u).toLocalDate() }.getOrNull()?.let { stringResource(R.string.trash_until, dayName(it)) } },
            if (t.parentMissing) stringResource(R.string.trash_to_top) else null,
        )
        Sheet(titled(t.title), notes.joinToString("\n"), { open = null }) {
            SheetOption(Icons.Undo, stringResource(R.string.restore)) {
                open = null
                act { val page = caley.repo.untrash(space, t); nav.back(); nav.page(space, page.id, page.data.title) }
            }
            SheetOption(Icons.Trash, stringResource(R.string.erase)) { open = null; sure = t }
        }
    }
    sure?.let { t ->
        AlertDialog(
            { sure = null }, title = { Text(stringResource(R.string.erase_title, titled(t.title))) }, text = { Text(stringResource(R.string.erase_text)) },
            confirmButton = { TextButton({ sure = null; act { caley.repo.erase(space, t) } }) { Text(stringResource(R.string.erase), color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton({ sure = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

@Composable private fun deletedLine(t: Trashed, shared: Boolean) =
    if (shared && t.byName.isNotBlank()) stringResource(R.string.deleted_by, moment(t.at), t.byName) else stringResource(R.string.deleted_at, moment(t.at))
