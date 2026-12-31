package app.caley

import app.caley.core.HttpError
import app.caley.core.Linking
import app.caley.core.Page
import app.caley.core.Repository
import app.caley.core.Sealed
import app.caley.core.Stage
import app.caley.core.Trash
import app.caley.core.Tree
import app.caley.core.Version
import app.caley.core.Versions
import app.caley.core.WikiFile
import app.caley.core.WikiUpload
import app.caley.core.WikiFound
import app.caley.core.json
import coil3.ImageLoader
import coil3.decode.DataSource
import coil3.decode.ImageSource
import coil3.fetch.Fetcher
import coil3.fetch.SourceFetchResult
import coil3.request.Options
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.add
import kotlinx.serialization.json.putJsonArray
import okio.Buffer

/** Whether an encrypted wiki opens with the open vault, or why not (the web's `WikiLock`, and its words for it). */
@Serializable data class WikiLock(val lock: String, val text: String = "", val asked: Asked? = null) {
    val open get() = lock == "open"

    /** Whose key gave the user this wiki, to be confirmed before it counts. */
    @Serializable data class Asked(val name: String, val email: String = "", val fingerprint: String, val users: List<String> = emptyList(), /** another key was trusted for them so far */ val change: String = "", val compare: String = "", val accept: String = "")
}

/**
 * Encrypted wikis, opened and written by the web's own code in [Encryption]'s page, with the vault's keys. The server and
 * the phone's database get nothing readable: what is decrypted is a `secret` query, in memory until the vault locks.
 */
class SealedWikis(private val caley: Caley) : Sealed {
    /** what is known of each wiki since the vault was opened */
    val locks = MutableStateFlow<Map<String, WikiLock>>(emptyMap())

    init {
        // (however it came to be locked)
        caley.scope.launch {
            var open = false
            caley.encryption.state.map { it?.unlocked == true }.distinctUntilChanged().collect { if (open && !it) forget(); open = it }
        }
    }

    private suspend fun forget() {
        locks.value = emptyMap()
        caley.offline.forgetSecrets()
        caley.lately.snapshot().keys.filter { it.startsWith(Repository.SECRET) }.forEach(caley.lately::remove)
    }

    /** Looks whether the wiki opens; `confirmed`: the fingerprint of the key the user has just accepted. */
    suspend fun look(space: String, confirmed: String? = null) {
        val lock = json.decodeFromString<WikiLock>(caley.encryption.ask("wikiLock", args(space) { put("confirmed", confirmed) }).first)
        locks.update { it + (space to lock) }
        // (the page has locked by itself)
        if (lock.lock == "locked") caley.encryption.look()
    }

    private fun args(space: String, more: JsonObjectBuilder.() -> Unit = {}) = buildJsonObject { put("space", space); more() }

    /** Has the page do something in a wiki; what it is refused is thrown as [app.caley.core.Client] does. */
    internal suspend fun ask(name: String, space: String, more: JsonObjectBuilder.() -> Unit = {}): Pair<String, ByteArray> = try {
        caley.encryption.ask(name, args(space, more))
    } catch (e: EncryptionError) {
        throw HttpError(e.message.orEmpty().removePrefix("http ").toIntOrNull() ?: CLOSED, e.message.orEmpty())
    } catch (e: NotUnlocked) {
        throw HttpError(CLOSED, e.message.orEmpty())
    }
    private suspend inline fun <reified T> read(name: String, space: String, noinline more: JsonObjectBuilder.() -> Unit = {}): T = json.decodeFromString(ask(name, space, more).first)

    override suspend fun tree(space: String): Tree = read("wikiTree", space)
    override suspend fun page(space: String, id: String): Page = read("wikiPage", space) { put("id", id) }
    override suspend fun search(space: String, q: String) = read<WikiFound>("wikiSearch", space) { put("q", q) }.items
    override suspend fun add(space: String, parent: String?, title: String, body: String): Page =
        read("wikiAdd", space) { put("parent", parent.orEmpty()); put("title", title); put("body", body) }
    override suspend fun save(space: String, id: String, rev: Long, title: String?, body: String?): Page =
        read("wikiSave", space) { put("id", id); put("rev", rev); title?.let { put("title", it) }; body?.let { put("body", it) } }
    override suspend fun setStage(space: String, id: String, rev: Long, stage: Stage?): Page =
        read("wikiSave", space) { put("id", id); put("rev", rev); put("stage", stage?.id.orEmpty()) }
    override suspend fun upload(space: String, file: WikiUpload): WikiFile =
        caley.encryption.lending(file.open) { from -> read("wikiUpload", space) { put("name", file.name); put("type", file.type); put("from", from) } }

    override suspend fun links(space: String, id: String): Linking = read("wikiLinks", space) { put("id", id) }
    override suspend fun move(space: String, id: String, parent: String?, after: String?) { ask("wikiMove", space) { put("id", id); put("parent", parent.orEmpty()); put("after", after.orEmpty()) } }
    override suspend fun delete(space: String, ids: List<String>) { ask("wikiDelete", space) { putJsonArray("ids") { ids.forEach { add(it) } } } }
    override suspend fun versions(space: String, id: String): Versions = read("wikiVersions", space) { put("id", id) }
    override suspend fun version(space: String, id: String, rev: Long): Version = read("wikiVersion", space) { put("id", id); put("rev", rev) }
    override suspend fun restore(space: String, id: String, old: Long, rev: Long): Page = read("wikiRestore", space) { put("id", id); put("old", old); put("rev", rev) }
    override suspend fun trash(space: String): Trash = read("wikiTrash", space)
    override suspend fun untrash(space: String, item: String): Page = read("wikiUntrash", space) { put("item", item) }
    override suspend fun erase(space: String, item: String) { ask("wikiErase", space) { put("item", item) } }

    @Serializable private data class Named(val name: String, val type: String)
    class File(val name: String, val type: String, val bytes: ByteArray)

    /** A file of a page; its type is what its bytes are, [app.caley.core.WikiFiles.OTHER] for all but images and PDFs. */
    suspend fun file(space: String, url: String): File = ask("wikiFile", space) { put("url", url) }.let { (said, bytes) -> json.decodeFromString<Named>(said).let { File(it.name, it.type, bytes) } }

    companion object {
        /** the [HttpError] of what does not open, whatever the server said */
        const val CLOSED = 423
    }
}

/** An image of an encrypted wiki, for Coil: it has no key, so nothing of it is kept, in memory or on the disk. */
data class SealedImage(val space: String, val url: String) {
    class Opener(private val caley: Caley) : Fetcher.Factory<SealedImage> {
        override fun create(data: SealedImage, options: Options, imageLoader: ImageLoader) = Fetcher {
            val file = caley.sealed.file(data.space, data.url)
            SourceFetchResult(ImageSource(Buffer().write(file.bytes), options.fileSystem), file.type, DataSource.NETWORK)
        }
    }
}
