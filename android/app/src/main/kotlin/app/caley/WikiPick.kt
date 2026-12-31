package app.caley

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import androidx.core.content.FileProvider
import app.caley.core.WikiFiles
import app.caley.core.WikiUpload
import app.caley.core.isSealed
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.util.UUID

/** What is picked on the phone, as the wiki takes it. */
object WikiPick {
    /** a file the wiki does not take: too large */
    class NotTaken : Exception()

    /** a picture larger than this is not read into memory at all */
    private const val PICTURE_MOST = 100L * 1024 * 1024
    private const val SIDE = 4096

    /** the largest file a wiki takes */
    fun most(space: String) = if (isSealed(space)) WikiFiles.SEALED_MOST else WikiFiles.MOST

    /** Looks at what was picked. A picture of another kind (a phone's HEIC) or a too large one becomes a JPEG; a file of any other kind stays as it is, and is only read while it is uploaded. */
    suspend fun read(context: Context, uri: Uri, space: String): WikiUpload = withContext(Dispatchers.IO) {
        // another app names the file and may point at this app's own storage; only the camera's picture is there
        val photo = uri.authority == authority(context) && uri.pathSegments.firstOrNull() == PHOTOS
        if (uri.scheme != "content" || !photo && uri.authority?.startsWith(context.packageName) == true) throw IOException("not a shared file")
        fun open() = try { context.contentResolver.openInputStream(uri) } catch (e: SecurityException) { throw IOException(e) } ?: throw IOException("no content")
        try {
            var name = "file"
            var size = -1L
            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use {
                if (it.moveToFirst()) { it.getString(0)?.ifBlank { null }?.let { n -> name = n }; if (!it.isNull(1)) size = it.getLong(1) }
            }
            // (some apps do not say it, or guess)
            if (size <= 0) size = open().use { from -> val piece = ByteArray(64 * 1024); var all = 0L; while (all <= most(space)) { val n = from.read(piece); if (n < 0) break; all += n }; all }
            val head = open().use { from -> val b = ByteArray(32); var n = 0; while (n < b.size) { val got = from.read(b, n, b.size - n); if (got < 0) break; n += got }; b.copyOf(n) }
            val type = WikiFiles.typeOf(head)
            val picture = type?.startsWith("image/") ?: (context.contentResolver.getType(uri)?.startsWith("image/") == true)
            if (type != null && size <= WikiFiles.MAX) return@withContext WikiUpload(name, type, size, ::open)
            if (picture) jpeg(size, ::open)?.let { return@withContext WikiUpload(name.substringBeforeLast('.') + ".jpg", it) }
            // (stored as it comes a photo would keep where it was taken)
            if (size > most(space) || picture && type != null) throw NotTaken()
            WikiUpload(name, type ?: WikiFiles.OTHER, size, ::open)
        } catch (e: SecurityException) {
            throw IOException(e)
        }
    }

    /** The picture as a JPEG of a size to show; null for one the phone cannot read. */
    private fun jpeg(size: Long, open: () -> InputStream): ByteArray? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P || size > PICTURE_MOST) return null
        val bytes = open().use { it.readBytes() }
        val picture = try {
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(java.nio.ByteBuffer.wrap(bytes))) { decoder, info, _ ->
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                val long = maxOf(info.size.width, info.size.height)
                if (long > SIDE) decoder.setTargetSize(maxOf(1, info.size.width * SIDE / long), maxOf(1, info.size.height * SIDE / long))
            }
        } catch (_: IOException) {
            return null
        }
        val out = ByteArrayOutputStream()
        picture.compress(Bitmap.CompressFormat.JPEG, 90, out)
        picture.recycle()
        return out.toByteArray()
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
