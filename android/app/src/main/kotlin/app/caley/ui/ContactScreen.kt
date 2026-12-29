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
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AssistChip
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.caley.R
import app.caley.Topic
import app.caley.core.Contact
import app.caley.core.ContactDraft
import app.caley.core.Entry
import app.caley.core.HttpError
import app.caley.core.PostalAddress
import app.caley.core.organizations
import app.caley.core.peopleOf

/** What the contact form begins with and holds; `saved` is where it leads. */
class ContactForm(private val first: ContactDraft, val saved: (Contact) -> Unit) {
    var draft by mutableStateOf(first)
    val edited get() = draft != first
}

/** the types a vCard has, and what they are called */
private val TYPES = listOf("home" to R.string.type_home, "work" to R.string.type_work, "mobile" to R.string.type_mobile, "fax" to R.string.type_fax, "pager" to R.string.type_pager, "other" to R.string.type_other)
private val PLACES = TYPES.filter { it.first in setOf("home", "work", "other") }
@Composable fun typeName(type: String) = TYPES.firstOrNull { it.first == type }?.let { stringResource(it.second) } ?: type

@Composable fun ContactScreen() {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    val form = remember { nav.contact }
    // (the app was gone in the meantime)
    if (form == null) { LaunchedEffect(Unit) { nav.back() }; return }
    val loaded = load(caley.repo.contacts, Topic.CONTACTS)
    val contacts = loaded.value?.contacts.orEmpty()
    val books = loaded.value?.addressbooks.orEmpty()
    val book = form.draft.book ?: books.firstOrNull()
    val d = form.draft
    val ready = d.copy(book = book).ready
    var busy by remember { mutableStateOf(false) }
    var leaving by remember { mutableStateOf(false) }
    fun set(new: ContactDraft) { form.draft = new }
    fun save() {
        busy = true
        ask(caley, scope, { busy = false }) {
            val made = try { caley.repo.saveContact(d.copy(book = book)) } catch (e: HttpError) {
                if (e.status != 404 && e.status != 409) throw e
                caley.say(R.string.contact_changed)
                return@ask
            }
            caley.offline.refresh(caley.repo.contacts)
            caley.say(if (d.contact == null) R.string.contact_added else R.string.contact_saved)
            form.saved(made)
        }
    }
    BackHandler(form.edited) { if (!busy) leaving = true }
    Column(Modifier.fillMaxSize().imePadding()) {
        TopBar(stringResource(if (d.contact == null) R.string.new_contact else R.string.edit_contact), back = { if (form.edited) { if (!busy) leaving = true } else nav.back() }, closes = true) {
            if (busy) CircularProgressIndicator(Modifier.padding(end = 18.dp).size(22.dp), strokeWidth = 2.dp)
            else TextButton(::save, enabled = ready && (form.edited || d.contact == null)) { Text(stringResource(R.string.save)) }
        }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).navigationBarsPadding().padding(bottom = 24.dp)) {
            if (loaded.looked && loaded.value != null && book == null) Note(Icons.Warn, stringResource(R.string.no_address_book))
            Field(d.name, stringResource(if (d.company) R.string.company_name else R.string.name), KeyboardCapitalization.Words) { set(d.copy(name = it)) }
            // its people do not follow a company that is renamed
            val left = d.contact?.takeIf { it.company && d.company && !it.name.trim().equals(d.name.trim(), true) }?.let { contacts.peopleOf(it).size } ?: 0
            if (left > 0) Hint(pluralStringResource(R.plurals.company_renamed, left, left, d.contact!!.name))
            Row(Modifier.fillMaxWidth().clickable { set(d.copy(company = !d.company)) }.padding(horizontal = 22.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                Text(stringResource(R.string.is_company), Modifier.weight(1f)); Switch(d.company, { set(d.copy(company = it)) })
            }
            if (!d.company) {
                Field(d.org, stringResource(R.string.organization), KeyboardCapitalization.Words) { set(d.copy(org = it)) }
                val offered = remember(contacts) { contacts.organizations() }.filter { d.org.isNotBlank() && it.startsWith(d.org.trim(), true) && !it.equals(d.org.trim(), true) }.take(3)
                if (offered.isNotEmpty()) Chips { for (o in offered) FilterChip(false, { set(d.copy(org = o)) }, { Text(o) }) }
            }

            Head(stringResource(R.string.emails))
            Entries(d.emails, R.string.email, R.string.add_email, PLACES, KeyboardType.Email) { set(d.copy(emails = it)) }
            Head(stringResource(R.string.phones))
            Entries(d.phones, R.string.phone, R.string.add_phone, TYPES, KeyboardType.Phone) { set(d.copy(phones = it)) }
            Head(stringResource(R.string.addresses))
            d.addresses.forEachIndexed { i, a -> Address(a, { new -> set(d.copy(addresses = d.addresses.with(i, new))) }) { set(d.copy(addresses = d.addresses.without(i))) } }
            More(R.string.add_address) { set(d.copy(addresses = d.addresses + PostalAddress(type = "home"))) }

            if (d.contact == null && books.size > 1) Group(stringResource(R.string.address_book)) { Choices(books, book, { it.name }) { set(d.copy(book = it)) } }
        }
    }
    if (leaving) LeaveForm(stringResource(R.string.contact_leave), ready, { leaving = false }, { leaving = false; nav.back() }) { leaving = false; save() }
}

private fun <T> List<T>.with(at: Int, value: T) = mapIndexed { i, x -> if (i == at) value else x }
private fun <T> List<T>.without(at: Int) = filterIndexed { i, _ -> i != at }

@Composable private fun Hint(text: String) = Text(text, Modifier.padding(horizontal = 22.dp, vertical = 6.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun Chips(content: @Composable () -> Unit) = FlowRow(Modifier.padding(horizontal = 22.dp), Arrangement.spacedBy(8.dp)) { content() }

@Composable private fun Field(value: String, label: String, capitals: KeyboardCapitalization, modifier: Modifier = Modifier.fillMaxWidth().padding(horizontal = 22.dp).padding(top = 8.dp), change: (String) -> Unit) =
    OutlinedTextField(value, change, modifier, label = { Text(label) }, singleLine = true, keyboardOptions = KeyboardOptions(capitals))

@Composable private fun More(label: Int, act: () -> Unit) = TextButton(act, Modifier.padding(horizontal = 10.dp)) { Icon(Icons.Plus, null, Modifier.padding(end = 8.dp).size(18.dp)); Text(stringResource(label)) }

/** What something is, chosen from a menu. */
@Composable private fun TypeChoice(type: String, types: List<Pair<String, Int>>, ownName: Boolean, named: Boolean, pick: (String?) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        AssistChip({ open = true }, { Text(if (named) stringResource(R.string.type_own) else typeName(type)) }, trailingIcon = { Icon(Icons.Down, null, Modifier.size(16.dp)) })
        DropdownMenu(open, { open = false }) {
            for ((value, label) in types) DropdownMenuItem({ Text(stringResource(label)) }, { open = false; pick(value) })
            if (ownName) DropdownMenuItem({ Text(stringResource(R.string.type_own)) }, { open = false; pick(null) })
        }
    }
}

@Composable private fun Entries(all: List<Entry>, label: Int, more: Int, types: List<Pair<String, Int>>, keyboard: KeyboardType, set: (List<Entry>) -> Unit) = Column {
    all.forEachIndexed { i, e ->
        Row(Modifier.fillMaxWidth().padding(start = 22.dp, end = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(e.value, { set(all.with(i, e.copy(value = it))) }, Modifier.weight(1f), label = { Text(stringResource(label)) }, singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = keyboard, autoCorrectEnabled = false))
            Act(Icons.Close, stringResource(R.string.remove, e.value.ifBlank { stringResource(label) })) { set(all.without(i)) }
        }
        Row(Modifier.padding(horizontal = 22.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            TypeChoice(e.type, types, true, e.named) { set(all.with(i, if (it == null) e.copy(named = true) else e.copy(type = it, named = false))) }
            if (e.named) OutlinedTextField(e.name, { set(all.with(i, e.copy(name = it.take(100)))) }, Modifier.weight(1f), label = { Text(stringResource(R.string.own_name)) }, singleLine = true)
        }
    }
    More(more) { set(all + Entry(type = if (keyboard == KeyboardType.Phone) "mobile" else "other")) }
}

@Composable private fun Address(a: PostalAddress, set: (PostalAddress) -> Unit, remove: () -> Unit) = Column(Modifier.padding(bottom = 8.dp)) {
    Row(Modifier.fillMaxWidth().padding(start = 22.dp, end = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        Field(a.street, stringResource(R.string.street), KeyboardCapitalization.Words, Modifier.weight(1f)) { set(a.copy(street = it)) }
        Act(Icons.Close, stringResource(R.string.remove, a.oneLine.ifBlank { stringResource(R.string.address) }), onClick = remove)
    }
    Row(Modifier.fillMaxWidth().padding(horizontal = 22.dp), Arrangement.spacedBy(8.dp)) {
        Field(a.postal, stringResource(R.string.postal), KeyboardCapitalization.Characters, Modifier.weight(2f)) { set(a.copy(postal = it)) }
        Field(a.city, stringResource(R.string.city), KeyboardCapitalization.Words, Modifier.weight(3f)) { set(a.copy(city = it)) }
    }
    Row(Modifier.fillMaxWidth().padding(horizontal = 22.dp), Arrangement.spacedBy(8.dp)) {
        Field(a.region, stringResource(R.string.region), KeyboardCapitalization.Words, Modifier.weight(1f)) { set(a.copy(region = it)) }
        Field(a.country, stringResource(R.string.country), KeyboardCapitalization.Words, Modifier.weight(1f)) { set(a.copy(country = it)) }
    }
    Box(Modifier.padding(horizontal = 22.dp)) { TypeChoice(a.type.ifEmpty { "other" }, PLACES, ownName = false, named = false) { it?.let { t -> set(a.copy(type = t)) } } }
}
