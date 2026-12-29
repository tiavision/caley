package app.caley.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/**
 * An invitation in a mail, or the end of one, beside the user's calendar (`POST /api/invitation`). The rules of what is
 * offered and said are the web's (`src/lib/invitations.ts`); change both.
 */
@Serializable data class Invitation(
    /** `request` (also a changed one) or `cancel` */
    val kind: String,
    val event: Event,
    /** it is about one occurrence of a series only */
    @SerialName("one_occurrence") val oneOccurrence: Boolean = false,
    /** whom the answer goes to: not always the mail's sender */
    val organizer: Person,
    /** the user's address that was invited; null when none was */
    val invited: Person? = null,
    /** `ACCEPTED`, `TENTATIVE` or `DECLINED`; null for nothing yet */
    val answer: String? = null,
    /** beside the calendar: `new`, `newer`, `same`, `older`, or `foreign` for somebody else's event of the same id */
    val standing: String = "new",
    val clashes: List<Event> = emptyList(),
) {
    @Serializable data class Person(val name: String = "", val email: String = "")

    val who get() = organizer.name.ifBlank { organizer.email }
    val isCancelled get() = kind == "cancel"
    val canAnswer get() = !isCancelled && invited != null && standing != "older" && standing != "foreign"
    val canRemove get() = isCancelled && (standing == "newer" || standing == "same")
    /** no calendar has the event yet: accepting asks for one */
    val asksCalendar get() = canAnswer && standing == "new"

    /** the event the user accepted has been taken out of the calendar since: it can be put there again */
    val wasRemoved get() = standing == "new" && (answer == "ACCEPTED" || answer == "TENTATIVE")

    /** The other guests by name. */
    val guests get() = event.attendees.filter { a -> !a.email.equals(organizer.email, true) && !a.email.equals(invited?.email, true) }.map { it.cn.ifBlank { it.email } }

    /** Whether the user made it themselves, by the addresses they write from. */
    fun isOwn(addresses: List<String>) = addresses.any { it.equals(organizer.email, true) }

    companion object {
        val ANSWERS = listOf("ACCEPTED", "TENTATIVE", "DECLINED")

        /** The server's code for what went wrong (`not_told`: the calendar is right, but the organizer got no mail). */
        fun problem(e: HttpError): String = runCatching { json.parseToJsonElement(e.detail).jsonObject["error"]!!.jsonPrimitive.content }.getOrDefault("")
    }
}
