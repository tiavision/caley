package app.caley

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import android.util.Base64
import app.caley.core.ComposeMode
import app.caley.core.Drafts
import app.caley.core.Html
import app.caley.core.Identity
import app.caley.core.Mail
import app.caley.core.MailContent
import app.caley.core.OutgoingFile
import app.caley.core.OutgoingMail
import app.caley.core.Repository
import app.caley.core.SharedFile
import app.caley.core.json
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody
import okio.BufferedSink
import okio.source
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.security.SecureRandom
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.CipherOutputStream
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/** A file of a mail being written, copied into the app's storage: what it was picked from may be gone when it is sent. */
@Serializable data class Attached(val name: String, val type: String, val size: Long, val path: String, val contentId: String? = null, /** opens it: what is written is unreadable on the phone until it is sent */ val key: String? = null) {
    fun outgoing() = OutgoingFile(name, type, size, contentId) { File(path).readBytes().let { b -> key?.let { cipher(Cipher.DECRYPT_MODE, it).doFinal(b) } ?: b } }

    companion object {
        /** (each file has a key of its own, used once) */
        fun newKey(): String = Base64.encodeToString(ByteArray(32).also { SecureRandom().nextBytes(it) }, Base64.NO_WRAP)
        fun cipher(mode: Int, key: String): Cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(mode, SecretKeySpec(Base64.decode(key, Base64.NO_WRAP), "AES"), GCMParameterSpec(128, ByteArray(12))) }
    }
}

/** A mail being written, kept on the phone from the first letter until it is sent or a draft on the server. */
@Serializable data class Writing(val mail: OutgoingMail, val files: List<Attached> = emptyList(), val id: String = UUID.randomUUID().toString(),
    /** `decrypted`: it holds what was decrypted; `sign`: null as the vault allows, else as chosen */
    val encrypt: Boolean = false, val decrypted: Boolean = false, val sign: Boolean? = null,
    /** the files sent as links from it: withdrawn when it is discarded */
    val links: List<SharedFile> = emptyList(),
    /** sent, and kept only as long as it can be taken back */
    val held: Boolean = false,
) {
    /** not for the server's drafts, where it would be kept as it reads */
    val secret get() = encrypt || decrypted
    val isEmpty get() = mail.isEmpty && files.none { it.contentId == null }
    fun outgoing() = mail.copy(files = files.filter { it.contentId == null }.map { it.outgoing() }, inline = files.filter { it.contentId != null }.map { it.outgoing() })
}

class Writings(private val context: Context, private val caley: Caley) {
    private val folder get() = File(context.filesDir, "writing")
    private val lock = Mutex()

    /** null until read */
    val list = MutableStateFlow<List<Writing>?>(null)

    // (one still held when the app ended: the server has it, and says so when it could not send it)
    init { caley.scope.launch { all().filter { it.held }.forEach { over(it.id) } } }

    private suspend fun read() = list.value ?: (caley.offline.note(KEY)?.let { kept -> (if (kept.startsWith("[")) kept else caley.keys.open(kept))?.let { runCatching { json.decodeFromString<List<Writing>>(it) }.getOrNull() } }.orEmpty()).also { list.value = it }
    suspend fun all() = lock.withLock { read() }
    suspend fun get(id: String) = all().firstOrNull { it.id == id }

    suspend fun put(w: Writing) = lock.withLock { save(read().let { old -> if (old.any { it.id == w.id }) old.map { if (it.id == w.id) w else it } else old + w }) }

    suspend fun remove(id: String) = lock.withLock {
        save(read().filter { it.id != id })
        withContext(Dispatchers.IO) { File(folder, id).deleteRecursively() }
    }

    /** Forgets a mail that was sent once it cannot be taken back any more. */
    suspend fun over(id: String) {
        delay(Repository.HOLD_S * 1000L + 5000)
        if (get(id)?.held == true) remove(id)
    }

    fun forget() { list.value = emptyList(); folder.deleteRecursively() }

    private suspend fun save(new: List<Writing>) {
        list.value = new
        caley.offline.note(KEY, caley.keys.seal(json.encodeToString(new)))
    }

    // another app names the file and may point at this app's own storage
    private fun check(uri: Uri) { if (uri.scheme != "content" || uri.authority?.startsWith(context.packageName) == true) throw IOException("not a shared file") }
    private fun open(uri: Uri) = try { context.contentResolver.openInputStream(uri) } catch (e: SecurityException) { throw IOException(e) } ?: throw IOException("no content")

    /** Name and size of what was picked. Not every app says the size: then it is read once to its end. */
    suspend fun look(uri: Uri): Pair<String, Long> = withContext(Dispatchers.IO) {
        check(uri)
        var name: String? = null
        var size: Long? = null
        try {
            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) name = it.getString(0) }
            size = context.contentResolver.openAssetFileDescriptor(uri, "r")?.use { it.length }?.takeIf { it >= 0 }
        } catch (_: SecurityException) { } catch (_: IOException) { }
        (name?.ifBlank { null } ?: "file") to (size ?: open(uri).use { from ->
            val piece = ByteArray(64 * 1024)
            var n = 0L
            while (true) { ensureActive(); val read = from.read(piece); if (read < 0) break; n += read }
            n
        })
    }

    /** A small file another app opened with this one; an [IOException] when it cannot be read or is no small one. */
    suspend fun read(uri: Uri): ByteArray = withContext(Dispatchers.IO) {
        check(uri)
        open(uri).use { from ->
            val out = java.io.ByteArrayOutputStream()
            val piece = ByteArray(64 * 1024)
            while (true) { ensureActive(); val n = from.read(piece); if (n < 0) break; out.write(piece, 0, n); if (out.size() > MOST_READ) throw IOException("too large") }
            out.toByteArray()
        }
    }

    /** What was picked, sent on as it is read; nothing of it is kept on the phone. */
    fun body(uri: Uri, size: Long, sent: (Long) -> Unit): RequestBody { check(uri); return SizedBody(size, sent) { open(uri) } }

    /** Copies what was picked; an [IOException] when it cannot be read. */
    suspend fun attach(id: String, uri: Uri): Attached = withContext(Dispatchers.IO) {
        check(uri)
        val name = context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null } ?: "file"
        val file = new(id)
        val key = Attached.newKey()
        var size = 0L
        try {
            context.contentResolver.openInputStream(uri)?.use { from -> CipherOutputStream(file.outputStream(), Attached.cipher(Cipher.ENCRYPT_MODE, key)).use { to -> size = from.copyTo(to) } } ?: throw IOException("no content")
        } catch (e: SecurityException) {
            throw IOException(e)
        }
        Attached(name, context.contentResolver.getType(uri) ?: "application/octet-stream", size, file.path, key = key)
    }

    suspend fun store(id: String, name: String, type: String, bytes: ByteArray, contentId: String? = null): Attached = withContext(Dispatchers.IO) {
        val file = new(id)
        val key = Attached.newKey()
        file.writeBytes(Attached.cipher(Cipher.ENCRYPT_MODE, key).doFinal(bytes))
        Attached(name, type, bytes.size.toLong(), file.path, contentId, key)
    }

    private fun new(id: String) = File(File(folder, id).apply { mkdirs() }, UUID.randomUUID().toString())

    /** An answer to a mail, or a mail passed on with its attachments; throws when those cannot be loaded. */
    suspend fun answer(mode: ComposeMode, mail: Mail, content: MailContent, identities: List<Identity>, date: String): Writing {
        val out = OutgoingMail.answer(mode, mail, content, identities, date)
        val writing = Writing(out)
        return writing.copy(files = inline(writing.id, mail, out.originalHtml) + if (mode == ComposeMode.FORWARD) attachments(writing.id, mail) else emptyList())
    }

    /** A draft of the drafts folder, to go on with. */
    suspend fun draft(mail: Mail, content: MailContent, identities: List<Identity>): Writing {
        val writing = Writing(Drafts.read(mail, content, identities, emptyList()))
        return writing.copy(files = inline(writing.id, mail, writing.mail.originalHtml) + attachments(writing.id, mail))
    }

    private suspend fun attachments(id: String, mail: Mail) = mail.attachments.filter { it.contentId == null || !it.contentType.startsWith("image/") }.map {
        store(id, it.filename, it.contentType, caley.client.get(caley.repo.attachmentUrl(mail.ref, it.filename))!!.first)
    }

    private suspend fun inline(id: String, mail: Mail, html: String?) = html?.let { Html.images(it).contentIds }.orEmpty().mapNotNull { cid ->
        val bytes = runCatching { caley.repo.mailImage(mail.ref, cid) }.getOrNull() ?: return@mapNotNull null
        val type = imageType(bytes) ?: return@mapNotNull null
        store(id, cid, type, bytes, cid)
    }

    companion object {
        private const val KEY = "writings"
        /** of a calendar file, or one of contacts */
        const val MOST_READ = 5 * 1024 * 1024
    }
}

/** `size` bytes of a stream that can be opened again; `sent` hears how much has gone. */
class SizedBody(private val size: Long, private val sent: (Long) -> Unit = {}, private val open: () -> InputStream) : RequestBody() {
    override fun contentType() = "application/octet-stream".toMediaType()
    override fun contentLength() = size
    override fun writeTo(sink: BufferedSink) = open().source().use { from ->
        var n = 0L
        while (true) { val read = from.read(sink.buffer, 64L * 1024); if (read < 0) break; sink.emitCompleteSegments(); n += read; sent(n) }
        if (n != size) throw IOException("the file changed")
    }
}

/** What an image is by its first bytes; null when it is none the app shows. */
fun imageType(b: ByteArray): String? {
    fun at(i: Int, s: String) = b.size >= i + s.length && s.indices.all { b[i + it] == s[it].code.toByte() }
    return when {
        b.size > 3 && b[0] == 0x89.toByte() && at(1, "PNG") -> "image/png"
        b.size > 2 && b[0] == 0xFF.toByte() && b[1] == 0xD8.toByte() -> "image/jpeg"
        at(0, "GIF8") -> "image/gif"
        at(0, "RIFF") && at(8, "WEBP") -> "image/webp"
        at(4, "ftypavif") -> "image/avif"
        at(0, "<svg") || at(0, "<?xml") -> "image/svg+xml"
        else -> null
    }
}
