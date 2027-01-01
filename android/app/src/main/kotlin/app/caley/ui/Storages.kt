package app.caley.ui

import android.content.Context
import android.text.format.DateUtils
import android.text.format.Formatter
import android.webkit.MimeTypeMap
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Checkbox
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.caley.Attached
import app.caley.R
import app.caley.core.HttpError
import app.caley.core.Links
import app.caley.core.SharedFile
import app.caley.core.SignedOut
import app.caley.core.Storage
import app.caley.core.StorageEntry
import kotlinx.coroutines.launch
import java.io.IOException
import java.time.LocalDate

/** Why a storage did not do what was asked. */
fun storageError(e: Exception): Int = when {
    e is IOException || e is SignedOut -> R.string.needs_connection
    e !is HttpError -> R.string.storage_failed
    "storage_refused" in e.detail -> R.string.storage_refused
    "storage_full" in e.detail -> R.string.storage_full
    "storage_too_large" in e.detail -> R.string.storage_too_large
    "no_link_storage" in e.detail -> R.string.storage_no_links
    e.status == 404 -> R.string.storage_gone
    else -> R.string.storage_failed
}

/** What stands behind a file's link in a mail: the same words each time, for it is found by them again. */
fun linkNote(context: Context, f: SharedFile): String = context.getString(
    R.string.link_note, Formatter.formatShortFileSize(context, f.size), DateUtils.formatDateTime(context, f.expiresAt * 1000, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_YEAR),
)

/** Files of a storage, to attach them to the mail `id`. */
@Composable fun StorageSheet(storage: Storage, id: String, most: Long, close: () -> Unit, attach: (List<Attached>) -> Unit) {
    val caley = LocalCaley.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var path by rememberSaveable { mutableStateOf("") }
    var q by remember(path) { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    val ticked = remember { mutableStateListOf<StorageEntry>() }
    // (null while it is asked)
    val found by produceState<Result<List<StorageEntry>>?>(null, path) {
        value = null
        value = try { Result.success(caley.repo.storageFiles(storage.id, path)) } catch (e: IOException) { Result.failure(e) } catch (e: HttpError) { Result.failure(e) } catch (e: SignedOut) { Result.failure(e) }
    }
    Sheet(storage.name, path.split('/').filter { it.isNotEmpty() }.joinToString(" / "), close, stays = true, unsaved = ticked.isNotEmpty()) {
        if (path.isNotEmpty()) SheetOption(Icons.Back, stringResource(R.string.storage_folder_up)) { if (!busy) path = path.trimEnd('/').substringBeforeLast('/', "") }
        val all = found?.getOrNull()
        if (found == null) LinearProgressIndicator(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 20.dp))
        (found?.exceptionOrNull() as? Exception)?.let { Note(Icons.Warn, stringResource(storageError(it)), warn = true) }
        if (all != null && all.size > 12) OutlinedTextField(q, { q = it }, Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp), label = { Text(stringResource(R.string.storage_filter)) }, singleLine = true)
        val shown = all.orEmpty().filter { it.name.contains(q.trim(), ignoreCase = true) }
        if (all != null && shown.isEmpty()) Empty(stringResource(if (all.isEmpty()) R.string.storage_empty else R.string.storage_no_match))
        for (e in shown.take(500)) if (e.folder) SheetOption(Icons.Folder, e.name) { if (!busy) path = e.path } else {
            val on = ticked.any { it.path == e.path }
            Row(
                Modifier.fillMaxWidth().toggleable(on, enabled = !busy, role = Role.Checkbox) { if (it) ticked += e else ticked.removeAll { t -> t.path == e.path } }.heightIn(min = 52.dp).padding(horizontal = 22.dp),
                Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
            ) {
                Checkbox(on, null, enabled = !busy)
                Text(e.name, Modifier.weight(1f), maxLines = 2, overflow = TextOverflow.Ellipsis)
                e.size?.let { Text(Formatter.formatShortFileSize(context, it), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
            }
        }
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp))
        if (ticked.isNotEmpty()) SheetButton(stringResource(R.string.storage_attach, "${ticked.size}"), !busy) {
            busy = true
            scope.launch {
                val got = mutableListOf<Attached>()
                try {
                    for (e in ticked.toList()) {
                        if ((e.size ?: 0) > most) { caley.say(R.string.file_too_large, e.name); continue }
                        val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(e.name.substringAfterLast('.', "").lowercase()) ?: "application/octet-stream"
                        got += caley.writings.store(id, e.name, type, caley.repo.storageFile(storage.id, e.path))
                        ticked -= e
                    }
                    close()
                } catch (e: IOException) { caley.say(storageError(e)) } catch (e: HttpError) { caley.say(storageError(e)) } catch (e: SignedOut) { caley.say(storageError(e)) }
                if (got.isNotEmpty()) attach(got)
                busy = false
            }
        }
    }
}

/** How long a file's link works and what it asks for; or its end. */
@Composable fun LinkSheet(f: SharedFile, close: () -> Unit, changed: (SharedFile) -> Unit, withdrawn: () -> Unit) {
    val caley = LocalCaley.current
    val scope = rememberCoroutineScope()
    var days by remember { mutableStateOf<Int?>(null) }
    var password by remember { mutableStateOf(f.password.orEmpty()) }
    var busy by remember { mutableStateOf(false) }
    fun act(block: suspend () -> Unit) {
        busy = true
        scope.launch {
            try { block(); close() } catch (e: IOException) { caley.say(storageError(e)) } catch (e: HttpError) { caley.say(storageError(e)) } catch (e: SignedOut) { caley.say(storageError(e)) }
            busy = false
        }
    }
    Sheet(stringResource(R.string.link_settings_title), f.name, close, stays = true, unsaved = days != null || password != f.password.orEmpty()) {
        val until = stringResource(R.string.link_as_is, formatDay(java.time.Instant.ofEpochSecond(f.expiresAt).atZone(java.time.ZoneId.systemDefault()).toLocalDate(), "dMMMy"))
        val names = mapOf(null to until, 7 to stringResource(R.string.days_7), 30 to stringResource(R.string.days_30), 90 to stringResource(R.string.days_90), 365 to stringResource(R.string.days_365))
        Group(stringResource(R.string.link_from_now)) { Choices(names.keys.toList(), days, { names[it]!! }) { days = it } }
        OutlinedTextField(password, { password = it }, Modifier.fillMaxWidth().padding(horizontal = 22.dp).padding(top = 12.dp), label = { Text(stringResource(R.string.link_password)) }, supportingText = { Text(stringResource(R.string.link_password_hint)) }, singleLine = true)
        SheetButton(stringResource(R.string.save), !busy) { act { changed(caley.repo.setLink(f.id, days, password.trim())) } }
        SheetOption(Icons.Trash, stringResource(R.string.link_remove)) { if (!busy) act { try { caley.repo.withdraw(f.id) } catch (e: HttpError) { if (e.status != 404) throw e }; withdrawn() } }
    }
}
