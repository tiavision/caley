package app.caley.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import app.caley.R
import app.caley.WikiLock
import app.caley.core.WikiHit
import app.caley.core.isSealed
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** Whether a wiki can be read now: an encrypted one only while the vault is open and its key is known. */
@Composable internal fun isOpen(space: String): Boolean {
    if (!isSealed(space)) return true
    val caley = LocalCaley.current
    val vault by caley.encryption.state.collectAsState()
    val locks by caley.sealed.locks.collectAsState()
    return vault?.unlocked == true && locks[space]?.open == true
}

/** In the place of an encrypted wiki that is not open: what it takes to read it. */
@Composable internal fun Closed(space: String) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val e = caley.encryption
    val scope = rememberCoroutineScope()
    val vault by e.state.collectAsState()
    val locks by caley.sealed.locks.collectAsState()
    val attempt = rememberAttempt()
    var problem by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var again by remember { mutableIntStateOf(0) }
    val v = vault
    LaunchedEffect(space, v == null, v?.unlocked, again) { problem = attempt { if (v?.unlocked == true) caley.sealed.look(space) else if (v == null || again > 0) e.refresh() } }
    LaunchedEffect(v?.waiting?.isNotEmpty() == true) { e.await() }
    val run = { step: suspend () -> Unit -> if (!busy) scope.launch { busy = true; problem = attempt(step); busy = false }; Unit }
    val lock = locks[space]
    Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(bottom = 32.dp)) {
        val locked = v?.member == true && !v.unlocked
        problem?.let { Note(Icons.Warn, it, warn = true, action = if (locked) null else stringResource(R.string.try_again) to { again++ }) }
        when {
            !e.supported -> Ask(Icons.Lock, stringResource(R.string.vault_old_phone), stringResource(R.string.open_in_browser)) { nav.browse(caley.client.url("/wiki/", "space" to space).toString()) }
            v == null -> if (problem == null) Busy()
            locked -> Ask(Icons.Lock, stringResource(R.string.sealed_locked), stringResource(R.string.vault_unlock_button), !busy) { run { e.unlock() } }
            v.waiting.isNotEmpty() -> Ask(Icons.Lock, stringResource(R.string.sealed_waiting), stringResource(R.string.show), act = nav::encryption)
            !v.unlocked -> Ask(Icons.Lock, stringResource(R.string.sealed_text), stringResource(R.string.set_up), act = nav::encryption)
            lock == null -> if (problem == null) Busy()
            lock.asked != null -> Offered(lock, lock.asked, busy) { run { caley.sealed.look(space, lock.asked.fingerprint) } }
            // (the vault is open: the wiki itself is gone)
            lock.lock == "locked" -> Empty(stringResource(R.string.not_here))
            !lock.open -> Ask(Icons.Lock, lock.text, stringResource(R.string.try_again), !busy) { run { caley.sealed.look(space) } }
        }
    }
}

/** An owner added the user: whose key says so is confirmed first, as on the web, and with the web's words. */
@Composable private fun Offered(lock: WikiLock, asked: WikiLock.Asked, busy: Boolean, accept: () -> Unit) {
    Ask(Icons.Shield, lock.text)
    if (asked.change.isNotEmpty()) Note(Icons.Warn, asked.change, warn = true)
    Column(Modifier.fillMaxWidth().padding(horizontal = 32.dp), Arrangement.spacedBy(10.dp)) {
        Text(if (asked.email.isEmpty() || asked.email == asked.name) asked.name else "${asked.name} (${asked.email})", style = MaterialTheme.typography.titleMedium)
        SelectionContainer { Text(asked.fingerprint.uppercase().chunked(4).joinToString(" "), style = MaterialTheme.typography.bodyLarge, fontFamily = FontFamily.Monospace) }
        for (u in asked.users) Text(u, style = MaterialTheme.typography.bodyMedium)
        Text(asked.compare, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    SheetButton(asked.accept, !busy, accept)
}

/** The search of one encrypted wiki, done on the phone: its words go nowhere. */
@Composable internal fun SealedSearchScreen(space: String, start: String) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val name = load(caley.repo.sealedSpaces).value.orEmpty().map { it.asSpace() }.firstOrNull { it.param == space }?.name.orEmpty()
    // (not saved with the screen: the system would keep it)
    var q by remember { mutableStateOf(start) }
    val open = isOpen(space)
    val words = q.trim()
    val attempt = rememberAttempt()
    var problem by remember { mutableStateOf<String?>(null) }
    val found by produceState<Pair<String, List<WikiHit>>?>(null, words, open) {
        if (!open || words.length < 2) { value = null; return@produceState }
        delay(250)
        problem = attempt { value = words to caley.repo.searchWiki(space, words) }
    }
    val focus = remember { FocusRequester() }
    LaunchedEffect(open) { if (open && q.isEmpty()) runCatching { focus.requestFocus() } }
    Column(Modifier.fillMaxSize().imePadding()) {
        Surface(Modifier.statusBarsPadding().padding(horizontal = 12.dp, vertical = 8.dp), CircleShape, MaterialTheme.colorScheme.surfaceVariant) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Act(Icons.Back, stringResource(R.string.back)) { nav.back() }
                Field(q, { q = it }, stringResource(R.string.search_in, name), Modifier.weight(1f).focusRequester(focus), KeyboardOptions(imeAction = ImeAction.Search))
                if (q.isNotEmpty()) Act(Icons.Close, stringResource(R.string.clear)) { q = "" }
            }
        }
        if (!open) { Closed(space); return@Column }
        Unseen()
        problem?.let { Note(Icons.Warn, it, warn = true) }
        Box(Modifier.fillMaxWidth()) { if (words.length >= 2 && found?.first != words && problem == null) LinearProgressIndicator(Modifier.fillMaxWidth()) }
        LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 48.dp)) {
            val f = found ?: return@LazyColumn
            items(f.second, { it.id }) { PageHit(it) { nav.page(space, it.id, it.title) } }
            if (f.first == words && f.second.isEmpty()) item { Empty(stringResource(R.string.nothing_found)) }
        }
    }
}

@Composable internal fun PageHit(p: WikiHit, open: () -> Unit) = LinkRow(Icons.Wiki, p.title, p.snippet?.parts.orEmpty().joinToString("") { it.text }.replace(Regex("\\s+"), " ").trim(), onClick = open)
