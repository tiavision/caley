package app.caley.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** What the server's API answers (frontend/openapi.json, frontend/wiki-openapi.json), as far as the app reads it. */
val json = Json {
    ignoreUnknownKeys = true
    coerceInputValues = true
    explicitNulls = false
    encodeDefaults = true
}

@Serializable data class User(
    /** whose sign-in it is; empty from a server that does not say */
    val id: String = "",
    @SerialName("display_name") val displayName: String = "",
    @SerialName("map_url") val mapUrl: String = "",
    @SerialName("wiki_max_file_mb") private val wikiMaxFileMb: Long = 1024,
    /** whether mails are shown as conversations, here and on the web; null from a server that cannot */
    @SerialName("group_mails") val groupMails: Boolean? = null,
) {
    /** the largest file a wiki takes */
    val wikiMost get() = wikiMaxFileMb * 1024 * 1024

    /** Whether both are one person of one server. Two people may have one name, so it counts only where no server ever said an ID; in doubt they are two. */
    fun isSame(other: User) = if (id.isEmpty() && other.id.isEmpty()) displayName.isNotBlank() && displayName == other.displayName else id == other.id
}

// ── Mail ─────────────────────────────────────────────────────────────────────

@Serializable data class Accounts(val accounts: List<Account> = emptyList())
@Serializable data class Account(
    @SerialName("account_id") val id: String,
    @SerialName("display_name") val name: String = "",
    val username: String = "",
)

@Serializable data class Mailboxes(val mailboxes: List<Mailbox> = emptyList())
@Serializable data class Mailbox(
    @SerialName("account_id") val account: String,
    val name: String,
    val subscribed: Boolean = true,
)

@Serializable data class Folders(val folders: List<Folder> = emptyList())
@Serializable data class Folder(@SerialName("folder_id") val id: String, @SerialName("display_name") val name: String = "")

@Serializable data class UnreadCounts(
    val mailboxes: Map<String, Map<String, Int>> = emptyMap(),
    val folders: Map<String, Int> = emptyMap(),
)

@Serializable data class Identities(val identities: List<Identity> = emptyList())
@Serializable data class Identity(
    @SerialName("identity_id") val id: String,
    @SerialName("account_id") val account: String,
    val name: String = "",
    val email: String,
    @SerialName("is_default") val isDefault: Boolean = false,
    /** goes below what is written as it: Markdown as the app writes it, a line's end being one */
    val signature: String = "",
)

/** What names a mail: every request about one takes these three. */
@Serializable data class MailRef(
    @SerialName("account_id") val account: String,
    val mailbox: String,
    val uid: Long,
) {
    /** also the tag its notification has on the server */
    val key get() = "$account|$mailbox|$uid"
}

@Serializable data class MailList(val messages: List<Mail> = emptyList(), val total: Int = 0) {
    /** how many of the [total] are here: a conversation counts once, whatever mails of other folders came along */
    val shown get() = messages.filter { !it.elsewhere }.distinctBy { it.conversation ?: it.ref }.size
}
@Serializable data class MailFound(val messages: List<Mail> = emptyList(), @SerialName("has_more") val hasMore: Boolean = false)
@Serializable data class Mail(
    val uid: Long,
    @SerialName("account_id") val account: String,
    val mailbox: String,
    @SerialName("message_id") val messageId: String? = null,
    val from: String? = null,
    @SerialName("from_address") val fromAddress: String? = null,
    val sender: Sender? = null,
    val to: List<String> = emptyList(),
    val cc: List<String> = emptyList(),
    @SerialName("reply_to") val replyTo: List<String> = emptyList(),
    /** of a mail the user sent, its own copy's; only of a mail read by itself, as [references] */
    val bcc: List<String> = emptyList(),
    val references: String? = null,
    val subject: String? = null,
    @SerialName("sent_at") val sentAt: Long? = null,
    val flags: List<String> = emptyList(),
    @SerialName("has_attachments") val hasAttachments: Boolean = false,
    @SerialName("is_read") val isRead: Boolean = false,
    @SerialName("is_flagged") val isFlagged: Boolean = false,
    @SerialName("is_encrypted") val isEncrypted: Boolean = false,
    val attachments: List<Attachment> = emptyList(),
    val draft: DraftFields? = null,
    /** its place among the found */
    val rowid: Long? = null,
    /** in a folder's list: which mails are one conversation ([asLines]); null for a mail by itself */
    val conversation: Long? = null,
    /** in a folder's list: a conversation's mail from another folder, such as one's own answer */
    val elsewhere: Boolean = false,
) {
    val ref get() = MailRef(account, mailbox, uid)
    /** how it was answered: by a reply, passed on, or both (flags this and other programs set; the web's answeredAs) */
    val isAnswered get() = flags.any { it.equals("\\Answered", true) }
    val isForwarded get() = flags.any { it.equals("\$Forwarded", true) }
}

@Serializable data class DraftFields(
    val bcc: List<String> = emptyList(),
    @SerialName("in_reply_to") val inReplyTo: String? = null,
    val references: String? = null,
    val forwards: String? = null,
)

/** What the user's own data says of a mail's sender (backend email/sender.rs). */
@Serializable data class Sender(
    val known: String = "",
    val impersonates: Impersonation? = null,
    val resembles: String? = null,
    val auth: SenderAuth? = null,
)
@Serializable data class Impersonation(val name: String = "", val own: Boolean = false, val addresses: List<String> = emptyList())
@Serializable data class SenderAuth(val result: String = "", val domain: String? = null)

@Serializable data class Attachment(
    val filename: String,
    @SerialName("content_type") val contentType: String = "application/octet-stream",
    val size: Long = 0,
    @SerialName("content_id") val contentId: String? = null,
) {
    /** An OpenPGP signature beside a mail's text: checked and said over the mail, no file to open (the web's isPgpSignatureAttachment, src/lib/mailUtils.ts; change both). */
    val isSignature get() = contentType.substringBefore(';').trim().equals("application/pgp-signature", ignoreCase = true) || SIGNATURE.matches(filename)
}
private val SIGNATURE = Regex("""signature\.(asc|sig|pgp|gpg)""", RegexOption.IGNORE_CASE)

@Serializable data class Thread(val messages: List<ThreadNode> = emptyList())
@Serializable data class ThreadNode(
    val uid: Long,
    @SerialName("account_id") val account: String,
    val mailbox: String,
    @SerialName("message_id") val messageId: String? = null,
    val from: String? = null,
    val subject: String? = null,
    @SerialName("sent_at") val sentAt: Long? = null,
    @SerialName("is_read") val isRead: Boolean = true,
) {
    val ref get() = MailRef(account, mailbox, uid)
}

@Serializable data class BulkResult(val failed: List<MailRef> = emptyList())
/** A mail the server sends in a moment; until then it can be taken back ([Repository.takeBack]). */
@Serializable data class Held(val id: String)
@Serializable data class DraftSaved(val mailbox: String, @SerialName("message_id") val messageId: String)
@Serializable data class ImageOrigins(val origins: List<String> = emptyList())
@Serializable data class Addresses(val addrs: List<String> = emptyList())

// ── Calendar ─────────────────────────────────────────────────────────────────

@Serializable data class Calendar(
    @SerialName("account_id") val account: String,
    val href: String,
    val name: String = "",
    val color: String? = null,
    @SerialName("is_active") val isActive: Boolean = true,
    @SerialName("has_events") val hasEvents: Boolean = true,
    @SerialName("has_tasks") val hasTasks: Boolean = false,
    @SerialName("read_only") val readOnly: Boolean = false,
    val shared: Boolean = false,
) {
    val key get() = "$account|$href"
}

@Serializable data class DayEvents(@SerialName("date_iso") val date: String, val events: List<Event> = emptyList())
@Serializable data class Event(
    @SerialName("account_id") val account: String,
    val uid: String,
    val summary: String = "",
    val color: String = "",
    /** date and time in the event's own zone, with its offset (without one: the same clock everywhere); a date alone for an all-day event. [start] and [end] are the phone's time. */
    val dtstart: String = "",
    val dtend: String = "",
    @SerialName("start_date") val startDate: String = "",
    @SerialName("end_date") val endDate: String = "",
    @SerialName("is_all_day") val isAllDay: Boolean = false,
    /** the zone it is kept in; empty for none */
    val tz: String = "",
    val location: String = "",
    val description: String = "",
    @SerialName("is_recurring") val isRecurring: Boolean = false,
    val recurrence: Rule? = null,
    /** the start of the series' first one */
    @SerialName("master_dtstart") val seriesStart: String = "",
    @SerialName("calendar_href") val calendar: String = "",
    /** when this one of a series was to be, wherever it has been moved, and the series' zone */
    @SerialName("recurrence_id") val recurrenceId: String = "",
    @SerialName("recurrence_tz") val seriesTz: String = "",
    val attendees: List<Attendee> = emptyList(),
    /** who invited the guests; empty for nobody, null from a server that does not say */
    val organizer: String? = null,
    /** the calendar's server mails the guests of this event by itself; Caley then does not */
    @SerialName("server_tells") val serverTells: Boolean = false,
    val alarms: List<Alarm> = emptyList(),
    @SerialName("read_only") val readOnly: Boolean = false,
) {
    val key get() = "$account|$calendar|$uid|$recurrenceId"
}
/** An event of a calendar file before it is added; [event] shows it. */
@Serializable data class FileEvent(
    val uid: String = "", val summary: String = "", val dtstart: String = "", val dtend: String = "", @SerialName("is_all_day") val isAllDay: Boolean = false, val location: String = "",
    /** the calendar has it already: it takes that one's place */
    val replaces: Boolean = false,
) {
    // (an all-day event's end is the day after its last)
    val event get() = Event(
        account = "", uid = uid, summary = summary, dtstart = dtstart, dtend = dtend.ifEmpty { dtstart }, isAllDay = isAllDay, location = location,
        endDate = if (isAllDay) runCatching { "${java.time.LocalDate.parse(dtend).minusDays(1)}" }.getOrDefault(dtstart) else "",
    )
}
@Serializable data class Imported(val imported: Int = 0, val errors: Int = 0)
/** The day of the last mail or event with an address of the contacts. */
@Serializable data class LastTouch(val email: String, val day: String)
/** How an event repeats, as far as the server reads it: an RRULE's parts. */
@Serializable data class Rule(
    val freq: String = "",
    val interval: Int = 1,
    /** the last day, `YYYY-MM-DD`, or the last moment in UTC, `YYYY-MM-DD HH:MM:SS` */
    val until: String? = null,
    val count: Int? = null,
    @SerialName("by_day") val byDay: List<String> = emptyList(),
    @SerialName("by_month_day") val byMonthDay: List<Int> = emptyList(),
    @SerialName("by_month") val byMonth: List<Int> = emptyList(),
    @SerialName("by_set_pos") val bySetPos: List<Int> = emptyList(),
)
@Serializable data class Attendee(val cn: String = "", val email: String = "", val partstat: String = "NEEDS-ACTION")
@Serializable data class Alarm(val direction: String = "", val value: String = "", val unit: String = "", val datetime: String = "")
@Serializable data class ContactEvents(val upcoming: List<Event> = emptyList(), val past: List<Event> = emptyList())

// ── Tasks ────────────────────────────────────────────────────────────────────

@Serializable data class TaskTime(val date: String, val time: String? = null, val tz: String? = null)
@Serializable data class Task(
    val key: String,
    val uid: String,
    @SerialName("account_id") val account: String,
    @SerialName("calendar_href") val list: String,
    val href: String,
    val summary: String = "",
    val description: String = "",
    val status: String = "needs-action",
    val priority: Int = 0,
    val percent: Int = 0,
    val due: TaskTime? = null,
    val dtstart: TaskTime? = null,
    @SerialName("parent_uid") val parent: String? = null,
    @SerialName("sort_order") val sortOrder: Long? = null,
    val rrule: String? = null,
    val repeats: String? = null,
    val categories: List<String> = emptyList(),
    /** another app set when it reminds */
    @SerialName("has_alarm") val hasAlarm: Boolean = false,
    val color: String = "",
    @SerialName("list_name") val listName: String = "",
    @SerialName("read_only") val readOnly: Boolean = false,
    @SerialName("days_late") val daysLate: Int = 0,
    val url: String? = null,
    @SerialName("mail_mid") val mailId: String? = null,
) {
    val isDone get() = status == "completed"
    /** the day it counts for: when it is due, else when it starts */
    val day get() = (due ?: dtstart)?.date
}

// ── People ───────────────────────────────────────────────────────────────────

@Serializable data class Contacts(val contacts: List<Contact> = emptyList(), val addressbooks: List<AddressBook> = emptyList())
@Serializable data class AddressBook(@SerialName("account_id") val account: String, val href: String, val name: String = "") { val key get() = "$account|$href" }
@Serializable data class Contact(
    @SerialName("account_id") val account: String,
    val uid: String,
    @SerialName("addressbook_href") val book: String = "",
    @SerialName("fn_name") val name: String = "",
    val emails: List<Typed> = emptyList(),
    val phones: List<Typed> = emptyList(),
    val addresses: List<PostalAddress> = emptyList(),
    val org: String = "",
    val company: Boolean = false,
    @SerialName("has_photo") val hasPhoto: Boolean = false,
    @SerialName("photo_rev") val photoRev: String? = null,
) {
    val key get() = "$account|$uid"
}
@Serializable data class Typed(val value: String, @SerialName("type_label") val type: String = "", val name: String = "")
@Serializable data class PostalAddress(
    val street: String = "", val city: String = "", val region: String = "", val postal: String = "", val country: String = "",
    @SerialName("type_label") val type: String = "",
) {
    val oneLine get() = listOf(street, "$postal $city".trim(), region, country).filter { it.isNotBlank() }.joinToString(", ")
}

// ── Wiki ─────────────────────────────────────────────────────────────────────

@Serializable data class Spaces(val items: List<Space> = emptyList())
@Serializable data class Space(val id: String, val name: String = "", val personal: Boolean = false, val role: String? = null) {
    /** what requests name it as: nothing for the user's own */
    val param get() = if (personal) "" else id
    val writable get() = role == "owner" || role == "editor"
}

/** An encrypted wiki the user is in: only its name is readable here. */
@Serializable data class SealedSpace(val space: String, val name: String = "", val role: String? = null, /** somebody left: an owner is to make a new key */ val renew: Boolean = false) {
    fun asSpace() = Space("e.$space", name, role = role)
}

@Serializable data class Tree(val items: List<TreeNode> = emptyList())
@Serializable data class TreeNode(
    val id: String,
    @SerialName("parent_id") val parent: String? = null,
    val title: String = "",
    val slug: String = "",
    val path: String = "",
)

@Serializable data class PageData(val title: String = "", val body: String = "", val stage: String? = null)
@Serializable data class Crumb(val id: String, val title: String = "", val path: String = "")
@Serializable data class Page(
    val id: String,
    val rev: Long = 0,
    @SerialName("parent_id") val parent: String? = null,
    val path: String = "",
    val data: PageData = PageData(),
    val breadcrumbs: List<Crumb> = emptyList(),
    @SerialName("updated_at") val updatedAt: String? = null,
)
@Serializable data class PagesFound(val items: List<Page> = emptyList())
/** An earlier state of a page, or the one it has now ([current]); its text only when it is asked for by itself. */
@Serializable data class Version(
    val rev: Long, @SerialName("created_at") val at: String = "", @SerialName("by_name") val by: String = "", val current: Boolean = false, val data: PageData = PageData(),
)
@Serializable data class Versions(val items: List<Version> = emptyList())
/** The pages that link to one. */
@Serializable data class Linking(val items: List<Crumb> = emptyList())
/** A deleted page. [ids]: what it and the pages that went with it are called in the trash, itself first, those above before those below. */
@Serializable data class Trashed(
    val id: String, val title: String = "", val path: String = "", @SerialName("parent_missing") val parentMissing: Boolean = false,
    @SerialName("deleted_by") val by: String = "", @SerialName("deleted_by_name") val byName: String = "", @SerialName("deleted_at") val at: String = "",
    @SerialName("purge_at") val until: String = "", val ids: List<String> = emptyList(),
)
@Serializable data class Trash(val items: List<Trashed> = emptyList(), val next: String? = null)
/** An uploaded file as the wiki has it. */
@Serializable data class WikiFile(val url: String, @SerialName("mime_type") val type: String = "")
@Serializable data class Pages(val items: List<Page> = emptyList())
@Serializable data class WikiFound(val items: List<WikiHit> = emptyList())
@Serializable data class WikiHit(val id: String, val title: String = "", val path: String = "", val snippet: Snippet? = null)
@Serializable data class Snippet(val parts: List<SnippetPart> = emptyList())
@Serializable data class SnippetPart(val text: String = "", val hit: Boolean = false)

/** A wiki page that links to a mail, an event, a task or a contact. */
@Serializable data class LinkedPage(
    val id: String, val space: String = "", val wiki: String = "", val title: String = "", val path: String = "",
)

/** A formula of a page, in Typst's notation; `block`: on a line of its own. */
@Serializable data class FormulaText(val text: String, val block: Boolean)

/**
 * A formula laid out (frontend/app-formula: marks.ts, mathml.ts): the pieces it is drawn from, between which a line may
 * break, or a picture of it, or what is wrong with it; none of them: it could not be laid out. Lengths are in em, y counts
 * downwards from the baseline, no colour is that of the text around it.
 */
@Serializable data class Formula(val pieces: List<Piece>? = null, val picture: Picture? = null, val mistake: String? = null) {
    @Serializable data class Piece(val w: Float, val up: Float, val down: Float, val space: Float = 0f, val glyphs: List<Glyphs> = emptyList(), val lines: List<Line> = emptyList(), val boxes: List<Box> = emptyList())

    /** `font`: the file of the page's fonts that has them, null for the phone's own; without `x` they go on where the ones before ended */
    @Serializable data class Glyphs(val text: String, val x: Float? = null, val y: Float, val size: Float = 1f, val font: String? = null, val bold: Boolean = false, val color: String? = null)

    /** `angle`: turned by it about the middle of its left edge */
    @Serializable data class Line(val x: Float, val y: Float, val w: Float, val h: Float, val angle: Float = 0f, val dash: List<Float>? = null, val phase: Float = 0f, val color: String? = null)

    /** `radii`: from the top left round; `fill`: a colour, or "text" for the text's */
    @Serializable data class Box(val x: Float, val y: Float, val w: Float, val h: Float, val radii: List<Float>? = null, val stroke: Float = 0f, val dashed: Boolean = false, val color: String? = null, val fill: String? = null)

    /** `png`: base64, black on nothing, of which only the shape counts unless it is `colored` */
    @Serializable data class Picture(val w: Float, val up: Float, val down: Float, val png: String, val colored: Boolean = false)
}

/** A diagram as the server drew it, or what is wrong with its text (in D2's words) and in which line (0: in no one line). */
@Serializable data class Drawing(val svg: String? = null, val mistake: String? = null, val line: Int = 0) {
    /** width and height of the picture */
    val size: Pair<Float, Float>? by lazy {
        val root = svg?.substringBefore('>').orEmpty()
        fun of(name: String) = Regex("\\s$name=\"([\\d.]+)").find(root)?.groupValues?.get(1)?.toFloatOrNull()?.takeIf { it > 0 }
        of("width")?.let { w -> of("height")?.let { h -> w to h } }
    }

    /** what it says, for who cannot see it */
    val words: String by lazy { Regex("<(text|foreignObject)\\b[^>]*>(.*?)</\\1>", RegexOption.DOT_MATCHES_ALL).findAll(svg.orEmpty()).map { org.jsoup.Jsoup.parse(it.groupValues[2]).text() }.filter { it.isNotBlank() }.joinToString(", ") }

    companion object {
        fun key(text: String, dark: Boolean, kind: String = "d2") = "$kind:$dark:" + java.security.MessageDigest.getInstance("SHA-256").digest(text.encodeToByteArray()).joinToString("") { "%02x".format(it) }
    }
}

/** Background work of the server whose latest attempt failed (backend/src/notices.rs). */
@Serializable data class Problem(
    val kind: String, val subject: String, val name: String = "", val reason: String = "", val item: String? = null, val detail: String = "",
    @SerialName("last_at") val lastAt: Long = 0,
) {
    val key get() = "$kind|$subject"
    /** a mail that was not sent and is kept nowhere else: dismissing this deletes it */
    val holdsMail get() = kind == UNSENT && item == null
    /** (not a mail that is in the drafts folder now) */
    val retries get() = kind != UNSENT || item == null
    /** the page that opens the account's or the storage's dialog; null when changing it would not help */
    val fix: String? get() = if (kind == UNSENT || reason == "signed_out" || reason == "failed" && kind != "shared_files") null else if (kind == "mail") "/mail/" else "/settings/"

    companion object { const val UNSENT = "outgoing_mail" }
}

// ── File storages, and files sent as links ───────────────────────────────────

@Serializable data class Storage(@SerialName("storage_id") val id: String, @SerialName("display_name") val name: String = "", @SerialName("link_folder") val linkFolder: String? = null)
@Serializable data class StorageEntry(val name: String, val path: String, val folder: Boolean = false, val size: Long? = null, val modified: Long? = null)
@Serializable data class SharedFile(val id: String, val url: String, val name: String, val size: Long = 0, @SerialName("expires_at") val expiresAt: Long = 0, val password: String? = null)
