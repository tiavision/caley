package app.caley.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.caley.R
import app.caley.Topic
import app.caley.core.HttpError
import app.caley.core.Problem

/** What the server could not do, in one line over the tabs; it goes by itself once it works again. The words are the web's (src/lib/notices.ts). */
@Composable fun Problems() {
    val caley = LocalCaley.current
    val all = load(caley.repo.problems, Topic.PROBLEMS).value.orEmpty()
    var open by remember { mutableStateOf(false) }
    if (all.isEmpty()) return
    Surface(Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite }, color = MaterialTheme.colorScheme.errorContainer, contentColor = MaterialTheme.colorScheme.onErrorContainer) {
        Row(Modifier.clickable(role = Role.Button) { open = true }.heightIn(min = 48.dp).padding(horizontal = 18.dp, vertical = 6.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Icon(Icons.Warn, null, Modifier.size(19.dp))
            Text(all.singleOrNull()?.let { what(it) } ?: stringResource(R.string.problems_n, "${all.size}"), Modifier.weight(1f), maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium)
        }
    }
    if (open) ProblemsSheet(all) { open = false }
}

@Composable private fun ProblemsSheet(all: List<Problem>, close: () -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    // `lastAt` when it was tried again: while it is still that, the attempt runs
    val tried = remember { mutableStateMapOf<String, Long>() }
    val said = remember { mutableStateMapOf<String, Boolean>() }
    Sheet(stringResource(R.string.problems), close = close) {
        for (p in all) Column(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 10.dp)) {
            Text(what(p), style = MaterialTheme.typography.titleMedium)
            why(p)?.let { Text(it, Modifier.padding(top = 2.dp)) }
            Text(stringResource(R.string.problem_tried, fullTime(p.lastAt / 1000)), Modifier.padding(top = 2.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            if (said[p.key] == true) Text(p.detail, Modifier.padding(top = 6.dp), style = MaterialTheme.typography.bodySmall)
            FlowRow {
                val runs = tried[p.key] == p.lastAt
                if (p.retries) TextButton({
                    tried[p.key] = p.lastAt
                    ask(caley, caley.scope) { try { caley.repo.retry(p) } catch (e: Exception) { tried.remove(p.key); if ((e as? HttpError)?.status == 404) caley.offline.refresh(caley.repo.problems) else throw e } }
                }, enabled = !runs) { Text(stringResource(if (runs) R.string.problem_trying else R.string.try_again)) }
                p.fix?.let { page -> TextButton({ nav.browse(caley.client.url(page, "edit" to p.subject).toString()) }) { Text(stringResource(if (p.kind == "shared_files") R.string.problem_storage else R.string.problem_account)) } }
                if (p.detail.isNotBlank()) TextButton({ said[p.key] = said[p.key] != true }) { Text(stringResource(R.string.details)) }
                TextButton({ if (all.size == 1) close(); ask(caley, caley.scope) { caley.repo.dismiss(p) } }) { Text(stringResource(if (p.holdsMail) R.string.problem_delete_mail else R.string.problem_close)) }
            }
        }
    }
}

@Composable private fun what(p: Problem): String {
    val name = p.name.ifBlank { stringResource(R.string.problem_unnamed) }
    val item = p.item
    return when (p.kind) {
        "calendars" -> if (item != null) stringResource(R.string.problem_calendar, item, name) else stringResource(R.string.problem_calendars, name)
        "contacts" -> if (item != null) stringResource(R.string.problem_addressbook, item, name) else stringResource(R.string.problem_contacts, name)
        "shared_files" -> stringResource(R.string.problem_file, item.orEmpty(), name)
        Problem.UNSENT -> stringResource(if (item != null) R.string.problem_unsent_draft else R.string.problem_unsent, p.name.ifBlank { stringResource(R.string.no_subject) })
        else -> if (item != null) stringResource(R.string.problem_folder, item, name) else stringResource(R.string.problem_mail, name)
    }
}

@Composable private fun why(p: Problem): String? = when (p.reason) {
    "sign_in" -> R.string.why_sign_in; "sign_in_expired" -> R.string.why_expired; "signed_out" -> R.string.why_signed_out
    "unreachable" -> R.string.why_unreachable; "not_allowed" -> R.string.why_not_allowed; else -> null
}?.let { stringResource(it) }
