package app.caley.ui

import app.caley.core.WikiFiles
import app.caley.SealedWikis
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import app.caley.Caley
import app.caley.R
import app.caley.core.Attachment
import app.caley.core.MailRef
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.util.UUID
import java.io.IOException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

/** Attachments, opened in the phone's own apps. */
object Files {
    private val risky = setOf("apk", "apks", "xapk", "exe", "msi", "bat", "cmd", "com", "scr", "js", "jse", "vbs", "vbe", "wsf", "ps1", "jar", "sh", "lnk", "reg", "hta", "iso", "img", "html", "htm", "xhtml", "shtml", "svg", "mht", "docm", "xlsm", "pptm", "dotm", "xltm")

    /** a file that can run code, or opens as a web page */
    fun isRisky(name: String) = name.trimEnd('.', ' ').substringAfterLast('.', "").lowercase() in risky

    suspend fun open(context: Context, caley: Caley, ref: MailRef, a: Attachment) = open(context, caley, a.filename, a.contentType) { f ->
        caley.client.execute(okhttp3.Request.Builder().url(caley.repo.attachmentUrl(ref, a.filename)).build()).use { answer -> f.outputStream().use { answer.body.byteStream().copyTo(it) } }
    }

    /** the decrypted ones, which go when the vault is locked */
    private fun secret(context: Context) = File(context.cacheDir, "attachments/opened")
    fun forgetOpened(context: Context) { secret(context).deleteRecursively() }

    /** A file of an encrypted wiki. What opens it goes by the name, which whoever wrote the page chose: it is made to say what the file is. */
    suspend fun open(context: Context, caley: Caley, f: SealedWikis.File) = openSealed(context, caley, f.name, f.type) { it.writeBytes(f.bytes) }

    /** A large one, decrypted onto the phone's storage while it comes. */
    suspend fun open(context: Context, caley: Caley, f: SealedWikis.Large, moved: (Long) -> Unit) {
        val whole = withContext(Dispatchers.IO) { File(secret(context), "${UUID.randomUUID()}.part").apply { parentFile!!.mkdirs() } }
        try {
            caley.sealed.save(f, whole, moved)
            val type = withContext(Dispatchers.IO) { whole.inputStream().use { from -> val b = ByteArray(32); WikiFiles.typeOf(b.copyOf(maxOf(0, from.read(b)))) } }
            openSealed(context, caley, f.name, type ?: WikiFiles.OTHER) { if (!whole.renameTo(it)) throw IOException("gone") }
        } finally {
            whole.delete()
        }
    }

    private suspend fun openSealed(context: Context, caley: Caley, said: String, type: String, write: suspend (File) -> Unit) {
        val types = MimeTypeMap.getSingleton()
        val name = if (type == WikiFiles.OTHER || types.getMimeTypeFromExtension(said.substringAfterLast('.', "").lowercase()) == type) said else "$said.${types.getExtensionFromMimeType(type) ?: "bin"}"
        open(context, caley, name, type, secret = true, write)
    }

    /** A file of a wiki that is not encrypted, `name` as its address says. */
    suspend fun openWiki(context: Context, caley: Caley, url: String, name: String, moved: (done: Long, size: Long) -> Unit) = open(context, caley, name, WikiFiles.OTHER) { f ->
        caley.client.execute(okhttp3.Request.Builder().url(caley.client.url(url)).build()).use { answer ->
            val from = answer.body.byteStream(); val piece = ByteArray(256 * 1024); var done = 0L
            f.outputStream().use { while (true) { val n = from.read(piece); if (n < 0) break; currentCoroutineContext().ensureActive(); it.write(piece, 0, n); done += n; moved(done, answer.body.contentLength()) } }
        }
    }

    suspend fun open(context: Context, caley: Caley, filename: String, contentType: String, secret: Boolean = false, write: suspend (File) -> Unit) {
        val name = filename.replace(Regex("[/\\\\\\p{Cntrl}]"), "_").trimStart('.').takeLast(120).ifEmpty { "file" }
        val file = withContext(Dispatchers.IO) {
            val folder = File(context.cacheDir, "attachments")
            // the ones opened before are not needed any more
            folder.listFiles()?.filter { it.lastModified() < System.currentTimeMillis() - 24 * 3600_000 }?.forEach { it.deleteRecursively() }
            File(File(if (secret) secret(context) else folder, UUID.randomUUID().toString()).apply { mkdirs() }, name).also { write(it) }
        }
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", file)
        val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase()) ?: contentType.substringBefore(';').trim().ifEmpty { "application/octet-stream" }
        val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, type).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        try {
            context.startActivity(view)
        } catch (_: ActivityNotFoundException) {
            // nothing opens it: it can still be kept or sent on
            val send = Intent(Intent.ACTION_SEND).setType(type).putExtra(Intent.EXTRA_STREAM, uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            try { context.startActivity(Intent.createChooser(send, name)) } catch (_: ActivityNotFoundException) { caley.say(R.string.no_app) }
        }
    }
}
