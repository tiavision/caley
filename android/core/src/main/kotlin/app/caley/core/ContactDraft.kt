package app.caley.core

import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import java.time.LocalDate
import java.time.temporal.ChronoUnit

/** An email address or a phone number in the form. `named`: it goes by a name of the user's own, in place of its type. */
data class Entry(val value: String = "", val type: String = "other", val name: String = "", val named: Boolean = name.isNotEmpty()) {
    fun typed() = Typed(value.trim(), type, if (named) name.trim() else "")
}

/**
 * A contact as the form has it, a new one or one that exists; [body] is what the server is sent. What the form was opened
 * with goes along, so that the server changes only what the user did (the web's `draftBody`, src/lib/contacts.ts).
 */
data class ContactDraft(
    val name: String = "",
    val emails: List<Entry> = listOf(Entry()),
    val phones: List<Entry> = listOf(Entry(type = "mobile")),
    val addresses: List<PostalAddress> = emptyList(),
    val org: String = "",
    val company: Boolean = false,
    /** where a new one goes; one that exists stays where it is */
    val book: AddressBook? = null,
    val contact: Contact? = null,
) {
    val ready get() = name.isNotBlank() && (contact != null || book != null)

    fun body(): JsonObject = buildJsonObject {
        put("account_id", contact?.account ?: book!!.account)
        put("addressbook_href", contact?.book ?: book!!.href)
        // a company's organization is its name (a card of another app's where they differ keeps its own)
        val renamed = company && (contact?.company != true || name != contact.name || org.isBlank())
        values(name.trim(), typed(emails), typed(phones), addresses.filter { it.oneLine.isNotBlank() }, (if (renamed) name else org).trim(), company)
        if (contact != null) {
            put("uid", contact.uid)
            putJsonObject("base") { contact.run { values(name, emails, phones, addresses, org, company) } }
        }
    }

    private fun typed(list: List<Entry>) = list.filter { it.value.isNotBlank() }.map { it.typed() }

    private fun JsonObjectBuilder.values(name: String, emails: List<Typed>, phones: List<Typed>, addresses: List<PostalAddress>, org: String, company: Boolean) {
        put("fn_name", name); put("org", org); put("company", company)
        for ((key, list) in listOf("emails" to emails, "phones" to phones)) putJsonArray(key) {
            for (e in list) addJsonObject { put("value", e.value); put("type_label", e.type); if (e.name.isNotEmpty()) put("name", e.name) }
        }
        putJsonArray("addresses") {
            for (a in addresses) addJsonObject { put("street", a.street); put("city", a.city); put("region", a.region); put("postal", a.postal); put("country", a.country); put("type_label", a.type) }
        }
    }

    companion object {
        fun of(c: Contact): ContactDraft {
            fun entries(list: List<Typed>, none: Entry) = list.map { Entry(it.value, it.type, it.name) }.ifEmpty { listOf(none) }
            return ContactDraft(c.name, entries(c.emails, Entry()), entries(c.phones, Entry(type = "mobile")), c.addresses, c.org, c.company, contact = c)
        }

        /** Somebody who is no contact yet, such as a mail's sender. */
        fun of(name: String, address: String) = ContactDraft(name.takeUnless { '@' in it }.orEmpty().trim(), listOf(Entry(address)))
    }
}

/** The names an organization goes by here: the companies first, then what the others have, each once. */
fun List<Contact>.organizations(): List<String> =
    sortedByDescending { it.company }.map { (if (it.company) it.name else it.org).trim() }.filter { it.isNotEmpty() }.distinctBy { it.lowercase() }

// ── Last in touch ────────────────────────────────────────────────────────────

/** How long ago the last mail or event with somebody was. */
enum class Touched(val days: Long) { WEEK(7), MONTH(30), QUARTER(91), YEAR(365), OLDER(Long.MAX_VALUE), NEVER(Long.MAX_VALUE) }

/** The last day in touch by [Contact.key]: the latest of a contact's addresses, for a company also of its people. */
fun List<Contact>.touchDays(touches: List<LastTouch>): Map<String, String> {
    val byAddress = touches.associate { it.email.lowercase() to it.day }
    val own = associate { c -> c.key to c.emails.mapNotNull { byAddress[it.value.trim().lowercase()] }.maxOrNull() }
    val byOrg = filter { !it.company && it.org.isNotBlank() }.groupBy { it.org.trim().lowercase() }.mapValues { (_, people) -> people.mapNotNull { own[it.key] }.maxOrNull() }
    return buildMap { for (c in this@touchDays) listOfNotNull(own[c.key], if (c.company) byOrg[c.name.trim().lowercase()] else null).maxOrNull()?.let { put(c.key, it) } }
}

/** By when the user was last in touch, the latest first or the longest ago (`quiet`); those without any always last. */
fun List<Contact>.byTouch(days: Map<String, String>, quiet: Boolean, today: LocalDate): Map<Touched, List<Contact>> {
    val latest = compareBy<Contact> { days[it.key].orEmpty() }.let { if (quiet) it else it.reversed() }.thenBy { it.name.lowercase() }
    val (known, never) = partition { it.key in days }
    val groups = known.sortedWith(latest).groupByTo(LinkedHashMap()) { c ->
        val ago = runCatching { ChronoUnit.DAYS.between(LocalDate.parse(days[c.key]), today) }.getOrDefault(Long.MAX_VALUE)
        Touched.entries.first { ago <= it.days }
    }
    if (never.isNotEmpty()) groups[Touched.NEVER] = never.sortedBy { it.name.lowercase() }.toMutableList()
    return groups
}
