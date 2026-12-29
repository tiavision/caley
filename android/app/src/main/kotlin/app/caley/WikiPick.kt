package app.caley

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import androidx.core.content.FileProvider
import app.caley.core.WikiFiles
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.util.UUID

/** A picture or a PDF picked on the phone, as the wiki takes it. */
class WikiPick(val name: String, val type: String, val bytes: ByteArray) {
    /** a file the wiki does not take */
    class NotTaken : Exception()

    companion object {
        /** more than this is not read into memory at all */
        private const val MOST = 100 * 1024 * 1024
        private const val SIDE = 4096

        /** Reads what was picked. A picture of another kind (a phone's HEIC) or a too large one becomes a JPEG. */
        suspend fun read(context: Context, uri: Uri): WikiPick = withContext(Dispatchers.IO) {
            // another app names the file and may point at this app's own storage; only the camera's picture is there
            val photo = uri.authority == authority(context) && uri.pathSegments.firstOrNull() == PHOTOS
            if (uri.scheme != "content" || !photo && uri.authority?.startsWith(context.packageName) == true) throw IOException("not a shared file")
            try {
                val name = context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }?.ifBlank { null } ?: "file"
                val bytes = context.contentResolver.openInputStream(uri)?.use { from ->
                    val out = ByteArrayOutputStream()
                    val piece = ByteArray(64 * 1024)
                    while (true) { val n = from.read(piece); if (n < 0) break; out.write(piece, 0, n); if (out.size() > MOST) throw NotTaken() }
                    out.toByteArray()
                } ?: throw IOException("no content")
                val type = WikiFiles.typeOf(bytes)
                if (type != null && bytes.size <= WikiFiles.MAX) return@withContext WikiPick(name, type, bytes)
                if (type == "application/pdf" || Build.VERSION.SDK_INT < Build.VERSION_CODES.P) throw NotTaken()
                val picture = try {
                    ImageDecoder.decodeBitmap(ImageDecoder.createSource(java.nio.ByteBuffer.wrap(bytes))) { decoder, info, _ ->
                        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                        val long = maxOf(info.size.width, info.size.height)
                        if (long > SIDE) decoder.setTargetSize(maxOf(1, info.size.width * SIDE / long), maxOf(1, info.size.height * SIDE / long))
                    }
                } catch (_: IOException) {
                    throw NotTaken()
                }
                val out = ByteArrayOutputStream()
                picture.compress(Bitmap.CompressFormat.JPEG, 90, out)
                picture.recycle()
                WikiPick(name.substringBeforeLast('.') + ".jpg", "image/jpeg", out.toByteArray())
            } catch (e: SecurityException) {
                throw IOException(e)
            }
        }

        private const val PHOTOS = "photos"
        private fun authority(context: Context) = "${context.packageName}.files"
        private fun folder(context: Context) = File(context.cacheDir, PHOTOS)

        /** Where the camera puts the next picture; [forget] once it is read. */
        fun photo(context: Context, name: String): Uri =
            FileProvider.getUriForFile(context, authority(context), File(File(folder(context), UUID.randomUUID().toString()).apply { mkdirs() }, "$name.jpg"))

        /** Deletes the camera's pictures: they are in the wiki, or were not wanted. */
        fun forget(context: Context) { folder(context).deleteRecursively() }
    }
}
