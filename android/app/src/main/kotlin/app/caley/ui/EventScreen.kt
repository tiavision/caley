package app.caley.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.InputChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringArrayResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.caley.Caley
import app.caley.R
import app.caley.SignedIn
import app.caley.Topic
import app.caley.core.Alarm
import app.caley.core.Attendee
import app.caley.core.Calendar
import app.caley.core.Event
import app.caley.core.EventDraft
import app.caley.core.Untold
import app.caley.core.Invitation
import app.caley.core.Identity
import app.caley.core.Guests
import app.caley.core.HttpError
import app.caley.core.MailAddress
import app.caley.core.Named
import app.caley.core.Repeat
import app.caley.core.Rule
import app.caley.core.SignedOut
import app.caley.core.Target
import app.caley.core.TitledDraft
import app.caley.core.alarmBefore
import app.caley.core.at
import app.caley.core.byAddress
import app.caley.core.code
import app.caley.core.end
import app.caley.core.kind
import app.caley.core.mayMail
import app.caley.core.minutesBefore
import app.caley.core.namedBy
import app.caley.core.nth
import app.caley.core.peopleIn
import app.caley.core.placesOf
import app.caley.core.plainInMarkdown
import app.caley.core.rule
import app.caley.core.start
import app.caley.core.strangersIn
import app.caley.core.weekdays
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import java.io.IOException
import java.time.DayOfWeek
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.format.TextStyle
import java.util.Locale

/** What the event form begins with and holds. */
class EventForm(start: EventDraft, /** who may be meant to come */ val people: List<Attendee> = emptyList()) {
    var titled by mutableStateOf(TitledDraft.of(start, LocalDate.now(), Locale.getDefault()))
        private set
    private val first = titled.draft
    /** as it is shown, the title as it is typed; [done] is what is saved */
    var draft: EventDraft
        get() = titled.draft
        set(d) { titled = titled.set(d) }
    val done get() = titled.done
    val edited get() = draft != first
    fun take(other: TitledDraft) { titled = other }
}

// ── Saving ───────────────────────────────────────────────────────────────────

/** Saves the form's event; asks first where the calendar's server may mail the guests. The form stays when it does not work. */
private class Saving(private val caley: Caley, private val scope: kotlinx.coroutines.CoroutineScope, private val saved: () -> Unit) {
    var busy by mutableStateOf(false)
        private set
    var asking by mutableStateOf<EventDraft?>(null)
    /** saved, but its guests got no mail: that is tried again, or left */
    var untold by mutableStateOf<Letter?>(null)
        private set

    class Letter(val uid: String, val to: Calendar, val from: Identity, val isNew: Boolean)

    var identities = emptyList<Identity>()

    fun save(d: EventDraft) { if (d.mayMail || Guests(d, identities).asks) asking = d else go(d, null) }

    /** Saves it, and with [tellAs] mails the guests. */
    fun go(d: EventDraft, tellAs: Identity?) {
        asking = null
        busy = true
        scope.launch {
            try {
                val uid = caley.repo.saveEvent(d)
                caley.topics.emit(Topic.EVENTS)
                if (tellAs != null) tell(Letter(uid, d.calendar!!, tellAs, d.event == null)) else {
                    caley.say(if (d.event == null) R.string.event_added else R.string.event_saved)
                    saved()
                }
            } catch (_: IOException) {
                caley.say(R.string.needs_connection)
            } catch (e: HttpError) {
                caley.say(when {
                    e.status == 403 -> R.string.event_read_only
                    e.status == 409 && "uid_exists" in e.detail -> R.string.event_exists
                    e.status == 409 || (e.status == 404 && d.event != null) -> R.string.event_changed
                    else -> R.string.server_trouble
                })
            } catch (_: SignedOut) {
                caley.signedIn.value = SignedIn.AGAIN
            }
            busy = false
        }
    }

    private suspend fun tell(letter: Letter) {
        val told = try {
            caley.repo.invite(letter.uid, letter.to, letter.from, Locale.getDefault().language)
        } catch (_: IOException) { null } catch (e: HttpError) {
            // (no other try would do better)
            when (Invitation.problem(e)) { "too_many_guests" -> R.string.guests_too_many; "server_tells" -> R.string.guests_server; else -> null }?.let { caley.say(it); saved(); return }
            null
        }
        if (told == null) { untold = letter; return }
        caley.topics.emit(Topic.EVENTS)
        caley.say(if (told > 0) R.string.event_sent else if (letter.isNew) R.string.event_added else R.string.event_saved)
        saved()
    }

    fun again(letter: Letter) {
        untold = null
        busy = true
        scope.launch { try { tell(letter) } catch (_: SignedOut) { caley.signedIn.value = SignedIn.AGAIN }; busy = false }
    }

    fun leave() { untold = null; saved() }
}

@Composable private fun rememberSaving(saved: () -> Unit): Saving {
    val caley = LocalCaley.current
    val scope = rememberCoroutineScope()
    val saving = remember { Saving(caley, scope, saved) }
    val identities = load(caley.repo.identities).value?.identities.orEmpty()
    saving.identities = identities
    saving.untold?.let { letter ->
        AlertDialog(
            { saving.leave() }, title = { Text(stringResource(R.string.guests_not_told)) }, text = { Text(stringResource(R.string.guests_not_told_text)) },
            confirmButton = { TextButton({ saving.again(letter) }) { Text(stringResource(R.string.try_again)) } },
            dismissButton = { TextButton({ saving.leave() }) { Text(stringResource(R.string.close)) } },
        )
    }
    saving.asking?.let { d ->
        val guests = Guests(d, identities)
        var chosen by remember { mutableStateOf<String?>(null) }
        if (guests.asks) AlertDialog(
            { saving.asking = null }, title = { Text(stringResource(R.string.guests_ask)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(12.dp)) {
                    val names = d.guests.map { it.cn.ifBlank { it.email } }
                    if (names.isNotEmpty()) Text(names.take(6).joinToString(", ") + if (names.size > 6) " +${names.size - 6}" else "")
                    if (guests.choices.isNotEmpty()) Column {
                        Text(stringResource(R.string.from), style = MaterialTheme.typography.labelMedium)
                        Choices(guests.choices, guests.writeAs(chosen), { it.email }) { chosen = it.id }
                    }
                }
            },
            confirmButton = { TextButton({ saving.go(d, guests.writeAs(chosen)) }) { Text(stringResource(R.string.save_and_send)) } },
            dismissButton = { TextButton({ saving.go(d, null) }) { Text(stringResource(R.string.save_only)) } },
        )
        else AlertDialog(
            { saving.asking = null }, title = { Text(stringResource(R.string.mail_title)) }, text = { Text(stringResource(R.string.mail_save_text)) },
            confirmButton = { TextButton({ saving.go(d, null) }) { Text(stringResource(R.string.save)) } },
            dismissButton = { TextButton({ saving.asking = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    return saving
}

/** The calendar a new event goes to when none is chosen: the one used last. */
@Composable private fun calendars(form: EventForm): List<Calendar> {
    val caley = LocalCaley.current
    val own = form.draft.event
    val all = load(caley.repo.calendars, Topic.EVENTS).value.orEmpty().filter { it.takesEvents() || (own != null && it.account == own.account && it.href == own.calendar) }
    LaunchedEffect(all) {
        if (form.draft.calendar == null && own == null) (all.firstOrNull { it.key == caley.settings.calendar } ?: all.firstOrNull { !it.shared } ?: all.firstOrNull())?.let { form.draft = form.draft.copy(calendar = it) }
    }
    return all
}

@Composable private fun CalendarChoice(form: EventForm, all: List<Calendar>) {
    val caley = LocalCaley.current
    val now = form.draft.calendar
    if (all.size > 1 && !form.draft.onlyThis) Group(stringResource(R.string.calendar)) {
        Choices(all, all.firstOrNull { it.key == now?.key }, { it.name }) { form.draft = form.draft.copy(calendar = it); if (form.draft.event == null) caley.settings.calendar = it.key }
    }
}

// ── What the title says ──────────────────────────────────────────────────────

/** The title as it is typed. The words that say when it is are marked: they go with saving, or are ordinary words again once touched. */
@Composable private fun EventTitle(form: EventForm) {
    val marks = form.titled.marks
    val title = form.draft.title
    val back = stringResource(R.string.only_words)
    MarkedField(title, R.string.event, marks, { form.take(form.titled.plain(it)) }, { back.format(title.substring(it)) }) { form.draft = form.draft.copy(title = it) }
}

/**
 * What the title says besides what it is: who comes, and where it was the last times. Nobody is a guest until tapped. The
 * time it says is the event's already (TitledDraft); here is what else it can mean (at 8: in the evening).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable private fun Suggestions(form: EventForm) {
    val caley = LocalCaley.current
    val d = form.draft
    val times = form.titled.others
    // (the name alone, without its time)
    val name = form.done.title

    val contacts = load(caley.repo.contacts).value?.contacts.orEmpty()
    val touched = load(caley.repo.lastTouch).value.orEmpty()
    val mine = load(caley.repo.identities).value?.identities.orEmpty().map { it.email.lowercase() }
    val known = remember(name, contacts, touched) { peopleIn(name, contacts, touched.associate { it.email.lowercase() to it.day }) }
    val strangers = remember(name, known) { strangersIn(name, known) }
    val mailed by produceState(emptyList<Named>(), strangers) {
        value = emptyList()
        if (strangers.isEmpty()) return@produceState
        delay(400)
        value = strangers.flatMap { word -> quietly { caley.repo.knownAddresses(word) }.orEmpty().mapNotNull { namedBy(word, it) }.take(3) }
    }
    val people = (form.people.map { Named(it, "", contacts.byAddress(it.email)) } + known + mailed).distinctBy { it.person.email.lowercase() }
        .filter { n -> n.person.email.lowercase() !in mine && d.guests.none { it.email.equals(n.person.email, true) } }.take(4)

    val places by produceState(emptyList<String>(), name, d.place.isBlank()) {
        value = emptyList()
        if (d.place.isNotBlank() || name.trim().length < 3) return@produceState
        delay(400)
        value = placesOf(name, quietly { caley.repo.searchEvents(name.trim()) }.orEmpty().filter { it.uid != d.event?.uid }).take(2)
    }

    if (times.isEmpty() && people.isEmpty() && places.isEmpty()) return
    FlowRow(Modifier.padding(horizontal = 22.dp).padding(top = 6.dp), Arrangement.spacedBy(8.dp)) {
        for (t in times) Suggestion(draftTime(t.draft), { Icon(Icons.Clock, null, Modifier.size(18.dp)) }) { form.take(t) }
        for (n in people) {
            // (two of one name are told apart by their address)
            val same = people.count { it.person.cn == n.person.cn } > 1
            Suggestion(n.person.cn.ifBlank { n.person.email } + if (same) " · ${n.person.email}" else n.contact?.org?.takeIf { it.isNotBlank() }?.let { " · $it" }.orEmpty(), { Avatar(n.person.cn.ifBlank { n.person.email }, n.contact, 22.dp) }) { form.draft = form.draft.copy(guests = form.draft.guests + n.person) }
        }
        for (p in places) Suggestion(p, { Icon(Icons.Pin, null, Modifier.size(18.dp)) }) { form.draft = form.draft.copy(place = p) }
    }
}

@Composable private fun Suggestion(text: String, icon: @Composable () -> Unit, take: () -> Unit) =
    AssistChip(take, { Text(text, Modifier.widthIn(max = 260.dp), maxLines = 1, overflow = TextOverflow.Ellipsis) }, leadingIcon = icon, trailingIcon = { Icon(Icons.Plus, null, Modifier.size(16.dp)) })

/** What only helps: without an answer there is none. */
private suspend fun <T> quietly(block: suspend () -> T): T? = try { block() } catch (_: IOException) { null } catch (_: HttpError) { null } catch (_: SignedOut) { null }

@Composable private fun draftTime(d: EventDraft): String {
    val time = when {
        d.allDay && d.lastDay > d.firstDay -> "${dayName(d.firstDay)} – ${dayName(d.lastDay)}"
        d.allDay -> "${dayName(d.firstDay)}, ${stringResource(R.string.all_day)}"
        d.lastDay > d.firstDay -> "${dayName(d.firstDay)}, ${clock(d.start.toLocalTime())} – ${dayName(d.lastDay)}, ${clock(d.end.toLocalTime())}"
        else -> "${dayName(d.firstDay)}, ${clock(d.start.toLocalTime())} – ${clock(d.end.toLocalTime())}"
    }
    return if (d.rule == null) time else "$time, ${repeatText(d.rule!!, d.firstDay)}"
}

// ── A new one, quickly ───────────────────────────────────────────────────────

private fun nextHour() = LocalTime.now().plusHours(1).withMinute(0).withSecond(0).withNano(0)

@Composable fun NewEventSheet(o: Over.NewEvent, close: () -> Unit) {
    val nav = LocalNav.current
    val form = remember { EventForm(EventDraft(o.title, o.day.atTime(o.time ?: nextHour()), notes = o.notes), o.people) }
    val d = form.draft
    val all = calendars(form)
    val saving = rememberSaving(close)
    Sheet(stringResource(R.string.new_event), if (o.from.isEmpty()) "" else stringResource(R.string.from_thing, o.from), close, stays = true, unsaved = form.edited) {
        EventTitle(form)
        Suggestions(form)
        Group(stringResource(R.string.day_label)) { Days(d.firstDay, false) { day -> day?.let { form.draft = form.draft.begin(it.atTime(form.draft.start.toLocalTime())) } } }
        AllDay(form)
        Row(Modifier.padding(horizontal = 22.dp), Arrangement.spacedBy(8.dp)) {
            if (d.allDay) DayChip(d.lastDay, stringResource(R.string.until, dayName(d.lastDay))) { form.draft = form.draft.lastDay(it) }
            else {
                TimeChip(d.start.toLocalTime()) { form.draft = form.draft.begin(form.draft.firstDay.atTime(it)) }
                TimeChip(d.end.toLocalTime(), stringResource(R.string.until, clock(d.end.toLocalTime()) + if (d.lastDay != d.firstDay) ", " + dayName(d.lastDay) else "")) { form.draft = form.draft.copy(end = form.draft.firstDay.atTime(form.draft.start.toLocalTime())).endAt(it) }
            }
        }
        Title(d.place, R.string.place) { form.draft = form.draft.copy(place = it) }
        if (d.guests.isNotEmpty()) Group(stringResource(R.string.guests)) { GuestChips(form) }
        // (what the title set besides)
        d.rule?.let { Line(Icons.Repeat, repeatText(it, d.firstDay)) }
        CalendarChoice(form, all)
        SheetButton(stringResource(R.string.add_event), d.ready && !saving.busy) { saving.save(form.done) }
        TextButton({ close(); nav.event(form) }, Modifier.fillMaxWidth().padding(horizontal = 22.dp).padding(top = 4.dp).heightIn(min = 48.dp), enabled = !saving.busy) { Text(stringResource(R.string.more_options)) }
    }
}

private fun EventDraft.lastDay(day: LocalDate) = copy(end = maxOf(day, firstDay).atTime(end.toLocalTime()))

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun GuestChips(form: EventForm) = FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
    for (g in form.draft.guests) {
        val name = g.cn.ifBlank { g.email }
        val drop = stringResource(R.string.remove, name)
        InputChip(false, { form.draft = form.draft.copy(guests = form.draft.guests - g) }, { Text(name, Modifier.widthIn(max = 220.dp), maxLines = 1, overflow = TextOverflow.Ellipsis) }, trailingIcon = { Icon(Icons.Close, drop, Modifier.size(16.dp)) })
    }
}

@Composable private fun AllDay(form: EventForm) = Row(
    Modifier.fillMaxWidth().clickable { form.draft = form.draft.allDay(!form.draft.allDay) }.padding(horizontal = 22.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
) { Text(stringResource(R.string.all_day), Modifier.weight(1f)); Switch(form.draft.allDay, { form.draft = form.draft.allDay(it) }) }

@Composable private fun DayChip(day: LocalDate, text: String = dayName(day), pick: (LocalDate) -> Unit) {
    var open by remember { mutableStateOf(false) }
    FilterChip(false, { open = true }, { Text(text) })
    if (open) PickDay(day, { open = false }) { open = false; pick(it) }
}

@Composable private fun TimeChip(time: LocalTime, text: String = clock(time), pick: (LocalTime) -> Unit) {
    var open by remember { mutableStateOf(false) }
    FilterChip(false, { open = true }, { Text(text) })
    if (open) PickTime(time, { open = false }) { open = false; pick(it) }
}

@Composable private fun Line(icon: androidx.compose.ui.graphics.vector.ImageVector, text: String) = Row(Modifier.padding(horizontal = 22.dp, vertical = 8.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
    Icon(icon, null, Modifier.size(18.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
    Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

// ── The whole form ───────────────────────────────────────────────────────────

@Composable fun EventScreen() {
    val nav = LocalNav.current
    val form = remember { nav.event }
    // (the app was gone in the meantime)
    if (form == null) { LaunchedEffect(Unit) { nav.back() }; return }
    val d = form.draft
    val all = calendars(form)
    val saving = rememberSaving { nav.back() }
    var leaving by remember { mutableStateOf(false) }
    // a name or an address still being typed counts too
    var typed by remember { mutableStateOf("") }
    fun save() {
        MailAddress.bare(typed)?.let { a -> form.draft = form.draft.with(Attendee(MailAddress.name(typed).takeIf { it != a }.orEmpty(), a)); typed = "" }
        saving.save(form.done)
    }
    BackHandler(form.edited || typed.isNotBlank()) { leaving = true }
    Column(Modifier.fillMaxSize().imePadding()) {
        TopBar(stringResource(if (d.event == null) R.string.new_event else R.string.edit_event), back = { if (form.edited || typed.isNotBlank()) leaving = true else nav.back() }, closes = true) {
            if (saving.busy) CircularProgressIndicator(Modifier.padding(end = 18.dp).size(22.dp), strokeWidth = 2.dp)
            else TextButton(::save, enabled = d.ready && (form.edited || typed.isNotBlank())) { Text(stringResource(R.string.save)) }
        }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).navigationBarsPadding().padding(bottom = 24.dp)) {
            if (d.event?.isRecurring == true) Line(Icons.Repeat, stringResource(if (d.onlyThis) R.string.edits_one else R.string.edits_series))
            EventTitle(form)
            Suggestions(form)
            AllDay(form)
            When(R.string.begins, d.start, d.allDay) { form.draft = form.draft.begin(it) }
            When(R.string.ends, d.end, d.allDay) { form.draft = form.draft.copy(end = it) }
            if (d.endsBeforeStart) Text(stringResource(R.string.ends_before), Modifier.padding(horizontal = 22.dp), color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
            if (!d.onlyThis) Repeats(form)
            Title(d.place, R.string.place) { form.draft = form.draft.copy(place = it) }
            Guests(form, typed) { typed = it }
            Reminders(form)
            CalendarChoice(form, all)
            NotesField(d.notes, 4, guests = d.guests.isNotEmpty()) { form.draft = form.draft.copy(notes = it) }
        }
    }
    if (leaving) AlertDialog(
        { leaving = false }, title = { Text(stringResource(R.string.leave_title)) }, text = { Text(stringResource(R.string.event_leave)) },
        confirmButton = { TextButton({ leaving = false; save() }, enabled = d.ready) { Text(stringResource(R.string.save)) } },
        dismissButton = { TextButton({ leaving = false; nav.back() }) { Text(stringResource(R.string.discard), color = MaterialTheme.colorScheme.error) } },
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun When(label: Int, at: LocalDateTime, allDay: Boolean, set: (LocalDateTime) -> Unit) = Row(Modifier.padding(horizontal = 22.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
    Text(stringResource(label), Modifier.widthIn(min = 64.dp))
    FlowRow(Modifier.weight(1f), Arrangement.spacedBy(8.dp, Alignment.End)) {
        DayChip(at.toLocalDate()) { set(it.atTime(at.toLocalTime())) }
        if (!allDay) TimeChip(at.toLocalTime()) { set(at.toLocalDate().atTime(it)) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun Repeats(form: EventForm) = Group(stringResource(R.string.repeats)) {
    val d = form.draft
    val kind = d.rule.kind(d.firstDay)
    val own = remember { d.rule.takeIf { kind == Repeat.OWN } }
    val names = mapOf(Repeat.NONE to R.string.repeat_none, Repeat.DAILY to R.string.repeat_daily, Repeat.WEEKLY to R.string.repeat_weekly, Repeat.TWO_WEEKS to R.string.repeat_two_weeks, Repeat.MONTHLY to R.string.repeat_monthly, Repeat.YEARLY to R.string.repeat_yearly)
    fun set(rule: Rule?) { form.draft = form.draft.copy(rule = rule) }
    Column {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            // one the form does not offer is there as long as the form is
            val shown = if (kind == Repeat.OWN) d.rule else own
            if (shown != null) FilterChip(kind == Repeat.OWN, { set(shown) }, { Text(repeatText(shown.copy(until = null, count = null), d.firstDay)) })
            for ((k, name) in names) FilterChip(kind == k, { set(k.rule(d.firstDay, d.rule)) }, { Text(stringResource(name)) })
        }
        val rule = d.rule ?: return@Column
        if (kind == Repeat.WEEKLY || kind == Repeat.TWO_WEEKS) FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            val on = rule.weekdays.ifEmpty { listOf(d.firstDay.dayOfWeek) }
            // (the day it begins on is one of them)
            for (day in DayOfWeek.entries) FilterChip(day in on, { if (day != d.firstDay.dayOfWeek) set(rule.copy(byDay = (if (day in on) on - day else on + day).sorted().map { it.code })) }, { Text(day.getDisplayName(TextStyle.SHORT_STANDALONE, Locale.getDefault())) })
        }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            val until = d.repeatsUntil(ZoneId.systemDefault())
            FilterChip(until == null && rule.count == null, { set(rule.copy(until = null, count = null)) }, { Text(stringResource(R.string.repeat_forever)) })
            rule.count?.let { n -> FilterChip(true, {}, { Text(pluralStringResource(R.plurals.repeat_times, n, n)) }) }
            var picking by remember { mutableStateOf(false) }
            FilterChip(until != null, { picking = true }, { Text(until?.let { stringResource(R.string.until, dayName(it)) } ?: stringResource(R.string.repeat_last)) })
            if (picking) PickDay(until ?: d.firstDay.plusMonths(3), { picking = false }) { picking = false; set(rule.copy(until = "${maxOf(it, d.firstDay)}", count = null)) }
        }
    }
}

/** "Every 2 weeks, Mon, Wed, until 3 May" */
@Composable fun repeatText(rule: Rule, day: LocalDate): String {
    val n = rule.interval.coerceAtLeast(1)
    val every = when (rule.freq.uppercase()) { "DAILY" -> R.plurals.repeat_days; "WEEKLY" -> R.plurals.repeat_weeks; "MONTHLY" -> R.plurals.repeat_months; "YEARLY" -> R.plurals.repeat_years; else -> return stringResource(R.string.repeats) }
    val locale = Locale.getDefault()
    val nth = rule.nth
    val nths = stringArrayResource(R.array.nth)
    val parts = mutableListOf(pluralStringResource(every, n, n))
    val days = rule.weekdays
    when {
        nth != null && days.isNotEmpty() && (nth in 1..5 || nth == -1) -> parts += stringResource(R.string.on_nth, nths[if (nth < 0) 5 else nth - 1], days.first().getDisplayName(TextStyle.FULL, locale))
        days.isNotEmpty() && days != listOf(day.dayOfWeek) -> parts += days.joinToString(", ") { it.getDisplayName(TextStyle.SHORT_STANDALONE, locale) }
    }
    if (rule.byMonthDay.isNotEmpty() && rule.byMonthDay != listOf(day.dayOfMonth) && rule.byMonthDay.all { it > 0 }) parts += stringResource(R.string.on_monthday, rule.byMonthDay.joinToString(", "))
    if (rule.byMonth.isNotEmpty() && rule.byMonth != listOf(day.monthValue)) parts += rule.byMonth.filter { it in 1..12 }.joinToString(", ") { java.time.Month.of(it).getDisplayName(TextStyle.SHORT_STANDALONE, locale) }
    rule.count?.let { parts += pluralStringResource(R.plurals.repeat_times, it, it) }
    EventDraft(start = day.atStartOfDay(), rule = rule).repeatsUntil(ZoneId.systemDefault())?.let { parts += stringResource(R.string.until, dayName(it)).replaceFirstChar { c -> c.lowercase(locale) } }
    return parts.joinToString(", ")
}

// ── Guests ───────────────────────────────────────────────────────────────────

private fun EventDraft.with(guest: Attendee) = if (guests.any { it.email.equals(guest.email, true) }) this else copy(guests = guests + guest)

private val answers = listOf("ACCEPTED" to R.string.accepted, "TENTATIVE" to R.string.tentative, "DECLINED" to R.string.declined, "NEEDS-ACTION" to R.string.no_answer)
private fun answer(a: Attendee) = answers.firstOrNull { it.first == a.partstat.uppercase() }?.second ?: R.string.no_answer

@Composable private fun Guests(form: EventForm, typed: String, type: (String) -> Unit) {
    val caley = LocalCaley.current
    val d = form.draft
    val contacts = load(caley.repo.contacts).value?.contacts.orEmpty()
    val found = addressesFor(typed, contacts, d.guests.map { it.email })
    fun add(value: String) { MailAddress.bare(value)?.let { a -> form.draft = form.draft.with(Attendee(MailAddress.name(value).takeIf { it != a } ?: contacts.byAddress(a)?.name.orEmpty(), a)); type("") } }
    Column {
        Group(stringResource(R.string.guests)) {}
        for (g in d.guests) Guest(g, contacts.byAddress(g.email), { new -> form.draft = form.draft.copy(guests = form.draft.guests.map { if (it === g) new else it }) }) { form.draft = form.draft.copy(guests = form.draft.guests - g) }
        OutlinedTextField(
            typed, { if (it.endsWith(",") || it.endsWith(";") || (it.endsWith(" ") && MailAddress.bare(it) != null)) add(it.trimEnd(',', ';', ' ')) else type(it) }, Modifier.fillMaxWidth().padding(horizontal = 22.dp),
            label = { Text(stringResource(R.string.add_guest)) }, singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email, imeAction = ImeAction.Done, autoCorrectEnabled = false), keyboardActions = KeyboardActions(onDone = { if (MailAddress.bare(typed) != null) add(typed) else defaultKeyboardAction(ImeAction.Done) }),
        )
        for (f in found) PersonRow(MailAddress.name(f), MailAddress.bare(f).orEmpty(), contacts.byAddress(MailAddress.bare(f))) { add(f) }
        // (whom a server mails, saving asks about)
        val identities = load(caley.repo.identities).value?.identities
        if (d.guests.isNotEmpty() && identities != null) Text(
            when (Guests(d, identities).untold) {
                Untold.SERVER -> stringResource(R.string.guests_server)
                Untold.NOT_YOURS -> stringResource(R.string.guests_not_yours, d.event?.organizer.orEmpty())
                Untold.NO_IDENTITY -> stringResource(R.string.guests_no_identity)
                null -> stringResource(R.string.guests_text)
            }, Modifier.padding(horizontal = 22.dp, vertical = 6.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable private fun Guest(g: Attendee, contact: app.caley.core.Contact?, change: (Attendee) -> Unit, remove: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    val name = g.cn.ifBlank { contact?.name?.ifBlank { null } ?: g.email }
    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(start = 22.dp, end = 10.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Avatar(name, contact, 36.dp)
        Box(Modifier.weight(1f)) {
            Column(Modifier.fillMaxWidth().clickable { open = true }.padding(vertical = 6.dp)) {
                Text(name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(stringResource(answer(g)), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Icon(Icons.Down, null, Modifier.padding(start = 2.dp).size(14.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            DropdownMenu(open, { open = false }) { for ((value, label) in answers) DropdownMenuItem({ Text(stringResource(label)) }, { open = false; change(g.copy(partstat = value)) }) }
        }
        Act(Icons.Close, stringResource(R.string.remove, name), onClick = remove)
    }
}

// ── Reminders ────────────────────────────────────────────────────────────────

private val TIMED = listOf(0, 10, 30, 60, 1440).map(::alarmBefore)
/** of whole days, which begin at midnight: the evening before, or the morning */
private val WHOLE = listOf(Alarm("after-start", "9", "60"), Alarm("before-start", "6", "60"))

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun Reminders(form: EventForm) = Group(stringResource(R.string.reminders)) {
    val d = form.draft
    // (one that is switched off stays to be switched on again)
    val had = remember { d.alarms }
    val offered = if (d.allDay) WHOLE else TIMED
    fun same(a: Alarm, b: Alarm) = a == b || (a.minutesBefore != null && a.minutesBefore == b.minutesBefore)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        for (a in offered + (had + d.alarms).distinct().filter { x -> offered.none { same(it, x) } }) {
            val on = d.alarms.any { same(it, a) }
            FilterChip(on, { form.draft = form.draft.copy(alarms = if (on) form.draft.alarms.filterNot { same(it, a) } else form.draft.alarms + a) }, { Text(alarmText(a, d.allDay)) })
        }
    }
}

@Composable private fun alarmText(a: Alarm, allDay: Boolean): String {
    val before = a.minutesBefore ?: if (a.direction == "after-start") a.value.toIntOrNull()?.let { -it * (a.unit.toIntOrNull() ?: 1) } else null
    a.at?.let { val t = it.atZone(ZoneOffset.UTC).withZoneSameInstant(ZoneId.systemDefault()); return "${dayName(t.toLocalDate())}, ${clock(t.toLocalTime())}" }
    if (before == null) return stringResource(R.string.remind_own)
    if (allDay) {
        val days = Math.floorDiv(-before, 1440)
        val time = clock(LocalTime.MIDNIGHT.plusMinutes(-before.toLong()))
        return when (days) { 0 -> stringResource(R.string.remind_on_day, time); -1 -> stringResource(R.string.remind_day_before, time); else -> if (days < 0) "${pluralStringResource(R.plurals.days_before, -days, -days)}, $time" else stringResource(R.string.remind_own) }
    }
    return when {
        before == 0 -> stringResource(R.string.remind_start)
        before < 0 -> stringResource(R.string.remind_own)
        before % 1440 == 0 -> (before / 1440).let { pluralStringResource(R.plurals.days_before, it, it) }
        before % 60 == 0 -> (before / 60).let { pluralStringResource(R.plurals.hours_before, it, it) }
        else -> pluralStringResource(R.plurals.minutes_before, before, before)
    }
}

// ── One that exists ──────────────────────────────────────────────────────────

@Composable fun eventTime(e: Event): String {
    val from = e.start.toLocalDate()
    // (an all-day event's last day, which the server names itself)
    val to = runCatching { LocalDate.parse(e.endDate) }.getOrDefault(from)
    return when {
        e.isAllDay -> if (to > from) "${dayName(from)} – ${dayName(to)}" else "${dayName(from)}, ${stringResource(R.string.all_day)}"
        e.end.toLocalDate() > from -> "${dayName(from)}, ${clock(e.start.toLocalTime())} – ${dayName(e.end.toLocalDate())}, ${clock(e.end.toLocalTime())}"
        else -> "${dayName(from)}, ${clock(e.start.toLocalTime())} – ${clock(e.end.toLocalTime())}"
    }
}

@Composable fun EventSheet(e: Event, close: () -> Unit) {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    val pages = load(caley.repo.linkedPages("event", e.uid)).value.orEmpty()
    val calendar = load(caley.repo.calendars).value?.firstOrNull { it.account == e.account && it.href == e.calendar }
    val mapUrl = load(caley.repo.user).value?.mapUrl.orEmpty()
    var deleting by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf(false) }
    var opening by remember { mutableStateOf(false) }
    val title = e.summary.ifBlank { stringResource(R.string.untitled) }
    val notesTitle = stringResource(R.string.notes_on, title)
    val zone = ZoneId.systemDefault()
    fun edit(onlyThis: Boolean) {
        editing = false
        if (opening) return
        opening = true
        scope.launch {
            // as the server has it now; without an answer as the phone has it, and saving says what is wrong
            val now = withTimeoutOrNull(4000) { quietly { caley.repo.eventNow(e) } } ?: e
            close()
            nav.event(EventForm(EventDraft.of(now, onlyThis, calendar, zone)))
        }
    }
    val known = Guests(e, load(caley.repo.identities).value?.identities.orEmpty()).know
    // (whether the guests are told is asked last: of the whole series, or of this one)
    var telling by remember { mutableStateOf<Boolean?>(null) }
    fun delete(series: Boolean, tell: Boolean) { close(); caley.undoable(R.string.event_deleted) { caley.repo.deleteEvent(e, series, if (tell) Locale.getDefault().language else null) } }
    fun delete(series: Boolean) { if (known) { deleting = false; telling = series } else delete(series, false) }
    val rule = remember(e) { if (e.isRecurring) EventDraft.of(e, false, null, zone).rule else null }
    val repeats = rule?.let { repeatText(it, e.start.toLocalDate()) }.orEmpty()
    Sheet(title, listOf(eventTime(e), repeats, calendar?.name.orEmpty()).filter { it.isNotBlank() }.joinToString("\n"), close) {
        if (e.location.isNotBlank()) SheetOption(Icons.Pin, e.location, stringResource(R.string.show_on_map)) {
            if (e.location.startsWith("http")) nav.browse(e.location) else Maps.show(nav, caley, e.location, mapUrl)
        }
        for (a in e.attendees) SheetOption(Icons.Person, a.cn.ifBlank { a.email }, stringResource(answer(a))) { close(); nav.person(a.email, a.cn.ifBlank { a.email }) }
        if (e.description.isNotBlank()) MarkdownView(e.description, Modifier.padding(horizontal = 22.dp, vertical = 10.dp), { close(); nav.link(it) })
        for (p in pages) PageOption(p.title, p.wiki) { close(); nav.page(p.space, p.id, p.title) }
        SheetOption(Icons.Plus, stringResource(R.string.take_notes), stringResource(R.string.take_notes_text)) {
            nav.over = Over.NewPage(notesTitle, start = "[${plainInMarkdown(title)}](${Target.eventLink(e)})", from = title, own = "- ")
        }
        if (!e.readOnly) {
            SheetOption(Icons.Compose, stringResource(R.string.edit)) { if (e.isRecurring) editing = true else edit(false) }
            SheetOption(Icons.Trash, stringResource(R.string.delete)) { if (e.isRecurring || e.mayMail) deleting = true else delete(false) }
        }
    }
    if (editing) AlertDialog(
        { editing = false }, title = { Text(stringResource(R.string.edit_event)) }, text = { Text(stringResource(R.string.edit_series_text)) },
        confirmButton = { TextButton({ edit(true) }) { Text(stringResource(R.string.only_this)) } },
        dismissButton = { TextButton({ edit(false) }) { Text(stringResource(R.string.whole_series)) } },
    )
    val mail = stringResource(R.string.mail_delete_text)
    telling?.let { series ->
        AlertDialog(
            { telling = null }, title = { Text(stringResource(R.string.guests_tell_off)) }, text = { Text(stringResource(R.string.guests_tell_off_text)) },
            confirmButton = { TextButton({ delete(series, true) }) { Text(stringResource(R.string.delete_and_tell), color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton({ delete(series, false) }) { Text(stringResource(R.string.delete_quietly), color = MaterialTheme.colorScheme.error) } },
        )
    }
    if (deleting && !e.isRecurring) AlertDialog(
        { deleting = false }, title = { Text(stringResource(R.string.mail_title)) }, text = { Text(mail) },
        confirmButton = { TextButton({ delete(false) }) { Text(stringResource(R.string.delete), color = MaterialTheme.colorScheme.error) } },
        dismissButton = { TextButton({ deleting = false }) { Text(stringResource(R.string.cancel)) } },
    )
    else if (deleting) AlertDialog(
        { deleting = false }, title = { Text(stringResource(R.string.delete_series_title)) }, text = { Text(stringResource(R.string.delete_series_text) + if (e.mayMail) "\n\n${stringResource(R.string.mail_note)}" else "") },
        confirmButton = { TextButton({ delete(false) }) { Text(stringResource(R.string.only_this)) } },
        dismissButton = { TextButton({ delete(true) }) { Text(stringResource(R.string.whole_series), color = MaterialTheme.colorScheme.error) } },
    )
}
