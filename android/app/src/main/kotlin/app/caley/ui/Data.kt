package app.caley.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import app.caley.Caley
import app.caley.Topic
import app.caley.core.Fetched
import app.caley.core.Query
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.launch

val LocalCaley = staticCompositionLocalOf<Caley> { error("no Caley") }

/** Some of the server's answers on the screen: what the phone has at once, then what the server says. */
class Loaded<T : Any>(private val caley: Caley) {
    private val values = mutableStateMapOf<String, T>()
    internal var queries by mutableStateOf<List<Query<T>>>(emptyList())

    /** the server has answered, or cannot be reached: what is not here now is not there */
    var looked by mutableStateOf(false)
        internal set
    var problem by mutableStateOf<Fetched?>(null)
        internal set

    val value: T? get() = queries.firstOrNull()?.let { values[it.key] }
    val all: List<T> get() = queries.mapNotNull { values[it.key] }
    operator fun get(q: Query<T>): T? = values[q.key]

    internal fun put(q: Query<T>, value: T?) {
        if (value == null) { values.remove(q.key); caley.lately.remove(q.key) } else { values[q.key] = value; caley.lately.put(q.key, value) }
    }

    /** What a screen showed of them lately. */
    @Suppress("UNCHECKED_CAST")
    internal fun recall() { for (q in queries) if (q.key !in values) caley.lately.get(q.key)?.let { values[q.key] = it as T } }

    suspend fun refresh() {
        val list = queries
        val results = coroutineScope { list.map { async { caley.offline.refresh(it) } }.awaitAll() }
        results.forEach(caley::note)
        problem = results.firstOrNull { it != Fetched.Fresh }
        looked = true
    }
}

@OptIn(FlowPreview::class)
@Composable fun <T : Any> load(queries: List<Query<T>>, vararg topics: Topic): Loaded<T> {
    val caley = LocalCaley.current
    val loaded = remember { Loaded<T>(caley) }
    // (queries are made anew at each composition: writing equal ones would compose again without end)
    if (loaded.queries.map { it.key to it.params } != queries.map { it.key to it.params }) { loaded.queries = queries; loaded.recall() }
    LaunchedEffect(queries.map { it.key to it.params }) {
        loaded.looked = false
        for (q in queries) launch { caley.offline.watch(q).collect { loaded.put(q, it) } }
        launch {
            merge(
                caley.topics.filter { it in topics }.map {},
                caley.offline.sent.filter { made -> queries.any { q -> made.any { q.key.startsWith(it) } } }.map {},
            ).debounce(250).collect { loaded.refresh() }
        }
        loaded.refresh()
    }
    return loaded
}

@Composable fun <T : Any> load(query: Query<T>?, vararg topics: Topic): Loaded<T> = load(listOfNotNull(query), *topics)

/** The keys of the items that are deleted or moved away, before the server's lists say so. */
@Composable fun hidden(): Set<String> {
    val caley = LocalCaley.current
    val hidden by produceState(emptySet<String>()) { caley.offline.hidden.collect { value = it } }
    return hidden
}
