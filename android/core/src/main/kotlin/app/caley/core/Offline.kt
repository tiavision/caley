package app.caley.core

import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onStart
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.KSerializer
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import okhttp3.HttpUrl
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap

/** An answer kept on the phone. */
class Kept(val body: ByteArray, val etag: String?, val at: Long)

/** A change made on the phone that the server does not have yet. */
@Serializable data class Change(
    val id: Long = 0,
    val method: String,
    val path: String,
    val params: List<Pair<String, String>> = emptyList(),
    val body: JsonElement? = null,
    val headers: Map<String, String> = emptyMap(),
    /** keys of items the lists leave out from now on, before the server has it (a mail deleted) */
    val hides: Set<String> = emptySet(),
    /** the answers (by the beginning of their keys) read again once it is done */
    val touches: List<String> = emptyList(),
    /** not sent before this (epoch milliseconds): until then it can be undone */
    val after: Long = 0,
    val tries: Int = 0,
)

/** The phone's database: SQLite in the app (app/…/Database.kt), a map in tests. Its functions block. */
interface Store {
    fun read(key: String): Kept?
    fun write(key: String, kept: Kept)
    fun keys(prefix: String): List<String>
    fun delete(key: String)
    /** keeps the `newest` answers of a prefix, by when they were read */
    fun trim(prefix: String, newest: Int)
    fun changes(): List<Change>
    fun add(change: Change): Long
    fun replace(change: Change)
    fun remove(id: Long)
    fun clear()
}

class MemoryStore : Store {
    private val kept = ConcurrentHashMap<String, Kept>()
    private val waiting = java.util.TreeMap<Long, Change>()
    private var last = 0L
    override fun read(key: String) = kept[key]
    override fun write(key: String, kept: Kept) { this.kept[key] = kept }
    override fun keys(prefix: String) = kept.keys.filter { it.startsWith(prefix) }.sorted()
    override fun delete(key: String) { kept.remove(key) }
    override fun trim(prefix: String, newest: Int) = keys(prefix).sortedByDescending { kept[it]?.at }.drop(newest).forEach { kept.remove(it) }
    @Synchronized override fun changes() = waiting.values.toList()
    @Synchronized override fun add(change: Change): Long { last++; waiting[last] = change.copy(id = last); return last }
    @Synchronized override fun replace(change: Change) { if (change.id in waiting) waiting[change.id] = change }
    @Synchronized override fun remove(id: Long) { waiting.remove(id) }
    @Synchronized override fun clear() { kept.clear(); waiting.clear() }
}

/** One of the server's answers: its key on the phone, where it comes from, what it is. With `secret` it is something decrypted, which that reads: kept in memory only, until [Offline.forgetSecrets]. */
class Query<T>(val key: String, val type: KSerializer<T>, val path: String, val params: List<Pair<String, String>> = emptyList(), val secret: (suspend () -> T)? = null)

/** How reading an answer again went. */
sealed interface Fetched {
    data object Fresh : Fetched
    data object Offline : Fetched
    data object SignedOut : Fetched
    data class Failed(val error: HttpError) : Fetched
}

/** What became of a change the server did not take. */
data class Refused(val change: Change, val error: HttpError)

/**
 * The offline copy: every screen shows what the phone has at once and reads it again from the server beside that. The
 * server's answers are kept as they are, by request; nothing is merged on the phone. A change is shown at once, waits in
 * the database until the server has it, and is sent before anything is read again, so an older answer never undoes it.
 */
class Offline(private val client: Client, private val store: Store, private val now: () -> Long = System::currentTimeMillis) {
    private val changed = MutableSharedFlow<String>(extraBufferCapacity = 256)
    private val sending = Mutex()

    // what was decrypted; one that is read while they are forgotten is not kept
    private val secrets = MemoryStore()
    private var forgotten = 0
    private fun at(q: Query<*>): Store = if (q.secret == null) store else secrets

    private val _waiting = MutableStateFlow(store.changes())
    /** the changes the server does not have yet, oldest first */
    val waiting: StateFlow<List<Change>> = _waiting

    /** changes the server refused for good */
    val refused = MutableSharedFlow<Refused>(extraBufferCapacity = 16)

    // what a sent change removed: the lists on the phone still name it until they are read again
    private val gone = MutableStateFlow(emptySet<String>())

    /** the items the lists leave out */
    val hidden: Flow<Set<String>> = combine(_waiting, gone) { list, gone -> list.flatMapTo(HashSet(gone)) { it.hides } }

    /** the beginnings of the keys a change the server took has made old */
    val sent = MutableSharedFlow<List<String>>(extraBufferCapacity = 16)

    /** what the phone has, now and after each change; null while it has nothing */
    fun <T> watch(q: Query<T>): Flow<T?> = changed.filter { it == q.key || it.isEmpty() }.onStart { emit(q.key) }.conflate().map { io { kept(q) } }

    fun <T> kept(q: Query<T>): T? = at(q).read(q.key)?.let { runCatching { json.decodeFromString(q.type, it.body.decodeToString()) }.getOrNull() }

    /** when the phone read it last (epoch milliseconds) */
    fun readAt(q: Query<*>): Long? = at(q).read(q.key)?.at

    /** Reads it again from the server. */
    suspend fun refresh(q: Query<*>): Fetched = if (q.secret != null) attempt { reveal(q) } else attempt {
        send()
        val url = url(q.path, q.params)
        val before = store.read(q.key)
        val answer = client.get(url, before?.etag)
        if (answer == null) store.write(q.key, Kept(before!!.body, before.etag, now()))
        else {
            // an answer the app cannot read is a failure, not an empty screen
            try { json.decodeFromString(q.type, answer.first.decodeToString()) } catch (e: IllegalArgumentException) { throw HttpError(502, e.message ?: "") }
            store.write(q.key, Kept(answer.first, answer.second, now()))
            changed.emit(q.key)
        }
    }

    private suspend fun <T> reveal(q: Query<T>) {
        val before = synchronized(secrets) { forgotten }
        val value = json.encodeToString(q.type, q.secret!!()).encodeToByteArray()
        synchronized(secrets) { if (before == forgotten) secrets.write(q.key, Kept(value, null, now())) }
        changed.emit(q.key)
    }

    /** Nothing decrypted stays, and the screens hear of it. */
    suspend fun forgetSecrets() {
        synchronized(secrets) { forgotten++; secrets.clear() }
        changed.emit("")
    }

    /** Changes what the phone shows of it, until the server's next answer. */
    suspend fun <T : Any> edit(q: Query<T>, change: (T) -> T) = io {
        val store = at(q)
        val before = store.read(q.key) ?: return@io
        val value = runCatching { json.decodeFromString(q.type, before.body.decodeToString()) }.getOrNull() ?: return@io
        // (without its ETag: the server's unchanged answer must replace this one if the change is refused)
        store.write(q.key, Kept(json.encodeToString(q.type, change(value)).encodeToByteArray(), null, before.at))
        changed.emit(q.key)
    }

    /** Puts a change in line and, unless it can still be undone, sends it. Its ID is for [undo]. */
    suspend fun change(change: Change): Long {
        val id = io { store.add(change) }
        list()
        if (change.after <= now()) attempt { send() }
        return id
    }

    /** Takes a change back; false when it is on its way or done. */
    suspend fun undo(id: Long): Boolean = sending.withLock {
        val there = io { store.changes().any { it.id == id }.also { store.remove(id) } }
        list()
        there
    }

    /** Sends what waits. Throws when the server cannot be reached; what it refuses is dropped and reported. */
    suspend fun send(): Unit = sending.withLock {
        for (c in io { store.changes() }) {
            if (c.after > now()) continue
            // (cleared meanwhile, for somebody else who signed in: not to be sent in their name)
            if (io { store.changes().none { it.id == c.id } }) continue
            try {
                val answer = client.send(c.method, url(c.path, c.params), c.body, c.headers)
                // (of several mails the server says which it could not move or delete: they are shown again)
                val failed = if (c.hides.isEmpty()) emptyList() else runCatching { json.decodeFromString<BulkResult>(answer).failed }.getOrDefault(emptyList())
                gone.value += c.hides - failed.mapTo(HashSet()) { it.key }
                if (failed.isNotEmpty()) refused.emit(Refused(c, HttpError(502, "failed")))
            } catch (e: HttpError) {
                if (e.passing && c.tries < MAX_TRIES) {
                    io { store.replace(c.copy(tries = c.tries + 1)) }
                    throw e
                }
                // gone already is what a deletion wanted
                if (!(c.method == "DELETE" && e.status == 404)) refused.emit(Refused(c, e))
            }
            io { store.remove(c.id) }
            list()
            c.touches.forEach { stale(it) }
            sent.emit(c.touches)
        }
    }

    /** when the next change that can still be undone is due (epoch milliseconds) */
    fun nextDue(): Long? = _waiting.value.minOfOrNull { it.after }

    /** The answers whose keys begin so are read in full again the next time. */
    private suspend fun stale(prefix: String) = io {
        for (key in store.keys(prefix)) store.read(key)?.let { store.write(key, Kept(it.body, null, it.at)) }
    }

    private suspend fun list() { _waiting.value = io { store.changes() } }

    private suspend fun attempt(block: suspend () -> Unit): Fetched = try {
        io { block() }
        Fetched.Fresh
    } catch (_: SignedOut) {
        Fetched.SignedOut
    } catch (e: HttpError) {
        Fetched.Failed(e)
    } catch (_: IOException) {
        Fetched.Offline
    }

    private fun url(path: String, params: List<Pair<String, String>>): HttpUrl = client.url(path, *params.toTypedArray())

    // ── Bytes: mail sources, images ──────────────────────────────────────────

    /** Something that never changes under its key (a mail's source): from the phone, else from the server, and kept. */
    suspend fun bytes(key: String, url: HttpUrl): ByteArray = io {
        store.read(key)?.body ?: client.get(url)!!.first.also { store.write(key, Kept(it, null, now())) }
    }

    suspend fun has(key: String) = io { store.read(key) != null }

    /** What the app notes for itself (the mail being written, what was opened last); null forgets it. */
    suspend fun note(key: String, text: String?) = io { if (text == null) store.delete("note:$key") else store.write("note:$key", Kept(text.encodeToByteArray(), null, now())) }
    suspend fun note(key: String): String? = io { store.read("note:$key")?.body?.decodeToString() }

    /** Forgets all but the newest of what a prefix keeps. */
    suspend fun trim(prefix: String, newest: Int) = io { store.trim(prefix, newest) }

    /** Everything on the phone goes (signing out). */
    suspend fun clear() {
        io { store.clear() }
        forgetSecrets()
        gone.value = emptySet()
        list()
        changed.emit("")
    }

    companion object {
        /** a change the server fails on this often is given up, and said so */
        const val MAX_TRIES = 8
    }
}
