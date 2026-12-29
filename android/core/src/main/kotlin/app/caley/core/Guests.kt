package app.caley.core

import kotlinx.serialization.Serializable

// Whom the user's own events are mailed to. Saving an event tells nobody: the user is asked. The rules are the web's
// (`src/lib/guests.ts`); change both.

/** Why Caley cannot mail an event's guests. */
enum class Untold { SERVER, NOT_YOURS, NO_IDENTITY }

/** An event's guests, beside the addresses the user writes from. */
class Guests(private val organizer: String, private val serverTells: Boolean, private val addresses: List<String>, private val identities: List<Identity>) {
    constructor(d: EventDraft, identities: List<Identity>) : this(d.event?.organizer.orEmpty(), d.event?.serverTells == true, d.guests.map { it.email }, identities)
    constructor(e: Event, identities: List<Identity>) : this(e.organizer.orEmpty(), e.serverTells, e.attendees.map { it.email }, identities)

    /** the identity the event was sent out as */
    private val sentAs = if (organizer.isBlank()) null else identities.firstOrNull { it.email.equals(organizer, true) }
    private val any = addresses.any { it.isNotBlank() && !it.equals(sentAs?.email, true) }

    /** Whether saving asks about them: there are some, or there were (they may be told that they no longer are). */
    val asks get() = !serverTells && identities.isNotEmpty() && if (organizer.isBlank()) any else sentAs != null

    val untold get() = when {
        !any -> null
        serverTells -> Untold.SERVER
        organizer.isNotBlank() && sentAs == null -> Untold.NOT_YOURS
        identities.isEmpty() -> Untold.NO_IDENTITY
        else -> null
    }

    /** Whether they know of the event, sent out by Caley: deleting it asks if they are to be told. */
    val know get() = !serverTells && sentAs != null && any

    /** The identities to choose from; none once they were invited as one. */
    val choices get() = if (organizer.isBlank() && identities.size > 1) identities else emptyList()

    /** Whom they are written to as: the event's own, else the one chosen, else the default one. */
    fun writeAs(chosen: String?) = sentAs ?: identities.firstOrNull { it.id == chosen } ?: identities.firstOrNull { it.isDefault } ?: identities.firstOrNull()
}

/** What a mail's calendar file is: an invitation, or a guest's answer to the user's own event. */
@Serializable data class MailedInvitation(val invitation: Invitation? = null, val reply: GuestReply? = null)

/** A guest's answer; the server notes it in the event by itself when the mail is surely the guest's own. */
@Serializable data class GuestReply(
    val guest: Invitation.Person,
    /** `ACCEPTED`, `TENTATIVE` or `DECLINED` */
    val answer: String,
    /** `noted`, `open` (the user notes it), `outdated`, `stranger`, `one_date` or `server` */
    val standing: String,
    /** null when it is not there (any more) */
    val event: Event? = null,
) {
    val who get() = guest.name.ifBlank { guest.email }
}
