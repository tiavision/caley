package app.caley.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import app.caley.R
import app.caley.SignedIn
import app.caley.Topic
import app.caley.core.EventDraft
import app.caley.core.GuestReply
import app.caley.core.HttpError
import app.caley.core.Invitation
import app.caley.core.Mail
import app.caley.core.SignedOut
import app.caley.core.end
import app.caley.core.start
import kotlinx.coroutines.launch
import java.io.IOException
import java.time.ZoneId
import java.util.Locale

/** An invitation as it was read from a mail, with the file that goes along with the answer; `secret`: from an encrypted mail. */
class ReadInvitation(val invitation: Invitation, val file: ByteArray, val secret: Boolean)

/**
 * An invitation in the open mail: what, when, where, what else is on then, and the answer. Nothing is sent or changed
 * before a button is tapped. [change] takes how it stands after that.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable fun InvitationCard(mail: Mail, read: ReadInvitation, change: (ReadInvitation) -> Unit) {
    val caley = LocalCaley.current
    val i = read.invitation
    val e = i.event
    val calendars = load(caley.repo.calendars, Topic.EVENTS).value.orEmpty().filter { it.takesEvents() }
    var chosen by rememberSaveable { mutableStateOf(caley.settings.calendar) }
    val calendar = calendars.firstOrNull { it.key == chosen } ?: calendars.firstOrNull { !it.shared } ?: calendars.firstOrNull()
    var busy by remember { mutableStateOf(false) }
    var trouble by remember { mutableStateOf<Int?>(null) }
    // (goes on when the mail is left)
    fun act(step: suspend () -> Invitation?) {
        if (busy) return
        busy = true
        trouble = null
        caley.scope.launch {
            try {
                step()?.let { change(ReadInvitation(it, read.file, read.secret)) }
                caley.topics.emit(Topic.EVENTS)
            } catch (_: IOException) { trouble = R.string.needs_connection } catch (_: SignedOut) { caley.signedIn.value = SignedIn.AGAIN } catch (x: HttpError) {
                val code = Invitation.problem(x)
                trouble = when (code) {
                    "not_told" -> R.string.invite_not_told
                    "no_calendar" -> R.string.file_no_calendar
                    "read_only" -> R.string.invite_read_only
                    "outdated" -> R.string.invite_older
                    "foreign" -> R.string.invite_foreign
                    "not_invited" -> R.string.invite_not_invited
                    else -> R.string.server_trouble
                }
                if (code == "not_told") caley.topics.emit(Topic.EVENTS)
            }
            busy = false
        }
    }
    Surface(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), shape = RoundedCornerShape(22.dp),
        color = MaterialTheme.colorScheme.surface, border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
    ) {
        Column(Modifier.padding(16.dp), Arrangement.spacedBy(6.dp)) {
            Text(
                stringResource(if (i.isCancelled) { if (i.oneOccurrence) R.string.invite_cancelled_one else R.string.invite_cancelled } else if (i.standing == "newer") R.string.invite_changed else R.string.invite_invites, i.who),
                style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Text(e.summary.ifBlank { stringResource(R.string.untitled) }, Modifier.semantics { heading() }, style = MaterialTheme.typography.titleLarge, textDecoration = if (i.isCancelled) TextDecoration.LineThrough else null)
            Fact(Icons.Clock, eventTime(e))
            if (i.oneOccurrence) Fact(Icons.Repeat, stringResource(R.string.invite_one))
            else if (e.isRecurring) remember(e) { EventDraft.of(e, false, null, ZoneId.systemDefault()).rule }?.let { Fact(Icons.Repeat, repeatText(it, e.start.toLocalDate())) }
            if (e.location.isNotBlank()) Fact(Icons.Pin, e.location)
            i.guests.let { g -> if (g.isNotEmpty()) Fact(Icons.People, stringResource(R.string.invite_with, g.take(4).joinToString(", ") + if (g.size > 4) " +${g.size - 4}" else "")) }
            if (!i.isCancelled && i.clashes.isNotEmpty()) {
                val untitled = stringResource(R.string.untitled)
                Fact(Icons.Calendar, stringResource(R.string.invite_clashes, i.clashes.map { "${it.summary.ifBlank { untitled }} (${clock(it.start.toLocalTime())} – ${clock(it.end.toLocalTime())})" }.joinToString(", ")))
            }
            if (i.canAnswer) {
                if (!i.organizer.email.equals(mail.fromAddress, true)) Fact(Icons.Warn, stringResource(R.string.invite_other, i.organizer.email), warn = true)
                if (read.secret) Fact(Icons.Unlock, stringResource(R.string.invite_secret), warn = true)
            }
            val state = when {
                i.standing == "foreign" -> R.string.invite_foreign
                i.standing == "older" -> R.string.invite_older
                i.isCancelled -> if (i.standing == "new") R.string.invite_not_there else null
                i.invited == null -> R.string.invite_not_invited
                i.wasRemoved -> R.string.invite_gone
                i.answer == "ACCEPTED" -> R.string.invite_accepted
                i.answer == "TENTATIVE" -> R.string.invite_tentative
                i.answer == "DECLINED" -> R.string.invite_declined
                else -> null
            }
            if (state != null) Text(stringResource(state, i.who), Modifier.padding(top = 4.dp).semantics { liveRegion = LiveRegionMode.Polite }, style = MaterialTheme.typography.bodyMedium)
            trouble?.let { Text(stringResource(it, i.who), Modifier.padding(top = 4.dp).semantics { liveRegion = LiveRegionMode.Assertive }, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error) }
            if (i.asksCalendar && calendars.size > 1) Column(Modifier.padding(top = 4.dp)) {
                Text(stringResource(R.string.calendar), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Choices(calendars, calendar, { it.name }) { if (!busy) { chosen = it.key; caley.settings.calendar = it.key } }
            }
            if (i.canAnswer) FlowRow(Modifier.padding(top = 4.dp), Arrangement.spacedBy(8.dp)) {
                for (a in Invitation.ANSWERS) {
                    val given = i.answer == a && !i.wasRemoved
                    val label = @Composable { Text(stringResource(when (a) { "ACCEPTED" -> R.string.invite_accept; "TENTATIVE" -> R.string.invite_maybe; else -> R.string.invite_decline })) }
                    val send = { act { caley.repo.answerInvitation(read.file, mail.ref, a, calendar, Locale.getDefault().language) } }
                    val modifier = Modifier.semantics { selected = given }
                    if (given || (i.answer == null && a == "ACCEPTED")) Button(send, modifier, enabled = !busy && !given) { label() } else OutlinedButton(send, modifier, enabled = !busy) { label() }
                }
            }
            if (i.canRemove) OutlinedButton({ act { caley.repo.removeCancelled(read.file, mail.ref) } }, Modifier.padding(top = 4.dp), enabled = !busy) { Text(stringResource(R.string.invite_remove), color = MaterialTheme.colorScheme.error) }
            if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        }
    }
}

/** A guest's answer as it was read from a mail. */
class ReadReply(val reply: GuestReply, val file: ByteArray, val secret: Boolean)

/** A guest's answer to an event of the user's: what it says, and what became of it. */
@Composable fun ReplyCard(mail: Mail, read: ReadReply, change: (ReadReply) -> Unit) {
    val caley = LocalCaley.current
    val r = read.reply
    val e = r.event ?: return
    var busy by remember { mutableStateOf(false) }
    var trouble by remember { mutableStateOf<Int?>(null) }
    fun note() {
        busy = true
        trouble = null
        caley.scope.launch {
            try {
                caley.repo.noteReply(read.file, mail.ref)?.let { change(ReadReply(it, read.file, read.secret)) }
                caley.topics.emit(Topic.EVENTS)
            } catch (_: IOException) { trouble = R.string.needs_connection } catch (_: SignedOut) { caley.signedIn.value = SignedIn.AGAIN } catch (_: HttpError) { trouble = R.string.server_trouble }
            busy = false
        }
    }
    Surface(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), shape = RoundedCornerShape(22.dp),
        color = MaterialTheme.colorScheme.surface, border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
    ) {
        Column(Modifier.padding(16.dp), Arrangement.spacedBy(6.dp)) {
            Text(
                stringResource(when (r.answer) { "ACCEPTED" -> R.string.reply_accepts; "TENTATIVE" -> R.string.reply_maybe; else -> R.string.reply_declines }, r.who),
                style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Text(e.summary.ifBlank { stringResource(R.string.untitled) }, Modifier.semantics { heading() }, style = MaterialTheme.typography.titleLarge)
            Fact(Icons.Clock, eventTime(e))
            Text(
                when (r.standing) {
                    "noted" -> stringResource(R.string.reply_noted)
                    "open" -> stringResource(R.string.reply_open, r.guest.email)
                    "outdated" -> stringResource(R.string.reply_outdated)
                    "stranger" -> stringResource(R.string.reply_stranger, r.guest.email)
                    "one_date" -> stringResource(R.string.reply_one_date)
                    else -> stringResource(R.string.reply_server)
                },
                Modifier.padding(top = 4.dp).semantics { liveRegion = LiveRegionMode.Polite }, style = MaterialTheme.typography.bodyMedium,
            )
            trouble?.let { Text(stringResource(it), Modifier.semantics { liveRegion = LiveRegionMode.Assertive }, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error) }
            if (r.standing == "open") OutlinedButton(::note, Modifier.padding(top = 4.dp), enabled = !busy) { Text(stringResource(R.string.reply_note)) }
            if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        }
    }
}

@Composable private fun Fact(icon: ImageVector, text: String, warn: Boolean = false) = Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) {
    Icon(icon, null, Modifier.padding(top = 2.dp).size(17.dp), if (warn) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant)
    Text(text, style = MaterialTheme.typography.bodyMedium)
}
