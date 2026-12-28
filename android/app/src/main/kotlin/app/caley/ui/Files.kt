package app.caley.ui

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

/** Attachments, opened in the phone's own apps. */
object Files {
    private val risky = setOf("apk", "apks", "xapk", "exe", "msi", "bat", "cmd", "com", "scr", "js", "jse", "vbs", "vbe", "wsf", "ps1", "jar", "sh", "lnk", "reg", "hta", "iso", "img", "html", "htm", "xhtml", "shtml", "svg", "mht", "docm", "xlsm", "pptm", "dotm", "xltm")

    /** a file that can run code, or opens as a web page */
    fun isRisky(name: String) = name.trimEnd('.', ' ').substringAfterLast('.', "").lowercase() in risky

    suspend fun open(context: Context, caley: Caley, ref: MailRef, a: Attachment) {
        val name = a.filename.replace(Regex("[/\\\\\\p{Cntrl}]"), "_").trimStart('.').takeLast(120).ifEmpty { "file" }
        val file = withContext(Dispatchers.IO) {
            val folder = File(context.cacheDir, "attachments")
            // the ones opened before are not needed any more
            folder.listFiles()?.filter { it.lastModified() < System.currentTimeMillis() - 24 * 3600_000 }?.forEach { it.deleteRecursively() }
            File(File(folder, UUID.randomUUID().toString()).apply { mkdirs() }, name).also { f ->
                caley.client.execute(okhttp3.Request.Builder().url(caley.repo.attachmentUrl(ref, a.filename)).build()).use { answer -> f.outputStream().use { answer.body.byteStream().copyTo(it) } }
            }
        }
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", file)
        val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase()) ?: a.contentType.substringBefore(';').trim().ifEmpty { "application/octet-stream" }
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
