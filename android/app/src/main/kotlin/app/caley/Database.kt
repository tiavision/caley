package app.caley

import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import app.caley.core.Change
import app.caley.core.Kept
import app.caley.core.Store
import app.caley.core.json
import kotlinx.serialization.encodeToString

/** The offline copy in SQLite, in the app's own storage (never in a backup: res/xml/backup.xml). */
class Database(context: Context) : SQLiteOpenHelper(context, "caley.db", null, 1), Store {
    override fun onConfigure(db: SQLiteDatabase) { db.enableWriteAheadLogging() }

    override fun onCreate(db: SQLiteDatabase) {
        db.execSQL("CREATE TABLE kept (key TEXT PRIMARY KEY, body BLOB NOT NULL, etag TEXT, at INTEGER NOT NULL) WITHOUT ROWID")
        db.execSQL("CREATE TABLE changes (id INTEGER PRIMARY KEY AUTOINCREMENT, change TEXT NOT NULL)")
    }

    override fun onUpgrade(db: SQLiteDatabase, from: Int, to: Int) = Unit

    override fun read(key: String): Kept? {
        val (size, etag, at) = readableDatabase.rawQuery("SELECT length(body), etag, at FROM kept WHERE key = ?", arrayOf(key)).use {
            if (!it.moveToFirst()) return null
            Triple(it.getInt(0), it.getString(1), it.getLong(2))
        }
        // a row larger than Android's cursor window (2 MB) cannot be read at once
        val body = ByteArray(size)
        var from = 0
        while (from < size) {
            val part = readableDatabase.rawQuery("SELECT substr(body, ?, ?) FROM kept WHERE key = ?", arrayOf("${from + 1}", "$PART", key)).use { if (it.moveToFirst()) it.getBlob(0) else null }
            // written anew between two parts
            if (part == null || part.isEmpty() || from + part.size > size) return null
            part.copyInto(body, from)
            from += part.size
        }
        return Kept(body, etag, at)
    }

    override fun write(key: String, kept: Kept) {
        writableDatabase.insertWithOnConflict("kept", null, ContentValues().apply {
            put("key", key); put("body", kept.body); put("etag", kept.etag); put("at", kept.at)
        }, SQLiteDatabase.CONFLICT_REPLACE)
    }

    override fun keys(prefix: String): List<String> =
        readableDatabase.rawQuery("SELECT key FROM kept WHERE key >= ? AND key < ? ORDER BY key", arrayOf(prefix, "$prefix\uFFFF")).use { c -> buildList { while (c.moveToNext()) add(c.getString(0)) } }

    override fun delete(key: String) { writableDatabase.delete("kept", "key = ?", arrayOf(key)) }

    override fun trim(prefix: String, newest: Int) = writableDatabase.execSQL(
        "DELETE FROM kept WHERE key IN (SELECT key FROM kept WHERE key >= ? AND key < ? ORDER BY at DESC LIMIT -1 OFFSET ?)", arrayOf<Any>(prefix, "$prefix\uFFFF", newest),
    )

    override fun changes(): List<Change> = readableDatabase.rawQuery("SELECT id, change FROM changes ORDER BY id", null).use { c ->
        buildList { while (c.moveToNext()) runCatching { json.decodeFromString<Change>(c.getString(1)) }.onSuccess { add(it.copy(id = c.getLong(0))) } }
    }

    override fun add(change: Change): Long = writableDatabase.insertOrThrow("changes", null, ContentValues().apply { put("change", json.encodeToString(change)) })
    override fun replace(change: Change) {
        writableDatabase.update("changes", ContentValues().apply { put("change", json.encodeToString(change)) }, "id = ?", arrayOf("${change.id}"))
    }
    override fun remove(id: Long) { writableDatabase.delete("changes", "id = ?", arrayOf("$id")) }
    override fun clear() { writableDatabase.delete("kept", null, null); writableDatabase.delete("changes", null, null) }

    private companion object { const val PART = 1024 * 1024 }
}
