package app.caley.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.caley.Caley
import app.caley.R
import app.caley.core.HttpError
import app.caley.core.Repository
import app.caley.core.SignedOut
import kotlinx.coroutines.launch
import java.io.IOException

/** as people read an address: without the `https://` nearly all have */
fun originName(origin: String) = origin.removePrefix("https://")

/** Changes something the server keeps (image sources, a setting), and says when that did not reach it. */
fun Caley.change(change: suspend Repository.() -> Unit) {
    scope.launch {
        try { repo.change() } catch (_: IOException) { say(R.string.needs_connection) } catch (_: HttpError) { say(R.string.server_trouble) } catch (_: SignedOut) { say(R.string.needs_connection) }
    }
}

/**
 * Where images are loaded from: [inMail]'s sources, or with null everything allowed or ignored so far. The lists are the
 * web's (its email-origins.html), so what is allowed here is there too.
 */
@Composable fun ImageSources(inMail: Set<String>?, close: () -> Unit) {
    val caley = LocalCaley.current
    val allowed = load(caley.repo.origins).value?.origins.orEmpty()
    val ignored = load(caley.repo.ignoredOrigins).value?.origins.orEmpty()
    val of = { list: List<String> -> (if (inMail == null) list else list.filter { it in inMail }).sortedBy(::originName) }
    val blocked = inMail.orEmpty().filter { it !in allowed && it !in ignored }.sortedBy(::originName)
    Sheet(stringResource(R.string.image_sources), stringResource(R.string.image_sources_text), close) {
        if (blocked.isNotEmpty()) Head(stringResource(R.string.images_not_loaded), "${blocked.size}")
        for (o in blocked) Source(o, load = true) { Act(Icons.Ban, stringResource(R.string.ignore_source, originName(o))) { caley.change { ignoreImages(o) } } }
        for ((label, list) in listOf(R.string.images_loaded to of(allowed), R.string.images_ignored to of(ignored))) {
            if (list.isEmpty() && inMail != null) continue
            Head(stringResource(label), if (list.isEmpty()) "" else "${list.size}")
            if (list.isEmpty()) Text(stringResource(R.string.none_yet), Modifier.padding(horizontal = 18.dp, vertical = 6.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
            for (o in list) Source(o, load = label == R.string.images_ignored) { Act(Icons.Close, stringResource(R.string.remove_source, originName(o))) { caley.change { forgetImages(o) } } }
        }
        if (blocked.size > 1) SheetButton(stringResource(R.string.load_all)) { caley.change { allowImages(blocked) }; close() }
    }
}

@Composable private fun Source(origin: String, load: Boolean, more: @Composable () -> Unit) {
    val caley = LocalCaley.current
    Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(start = 18.dp, end = 8.dp), Arrangement.spacedBy(2.dp), Alignment.CenterVertically) {
        Text(originName(origin), Modifier.weight(1f), maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
        if (load) TextButton({ caley.change { allowImages(listOf(origin)) } }) { Text(stringResource(R.string.load_images)) }
        more()
    }
}
