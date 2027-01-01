package app.caley.core

enum class FolderKind { INBOX, DRAFTS, SENT, JUNK, ARCHIVE, TRASH, FOLDER }

/** Reads a folder's kind from its name, as the server (`email_db::mailbox_kind`) and the web (`folderKind`) do. */
fun folderKind(name: String): FolderKind {
    val leaf = mailboxTitle(name.split('/', '.').last().ifEmpty { name }).lowercase().trim()
    if (leaf == "inbox") return FolderKind.INBOX
    val words = leaf.split(Regex("[^\\p{L}\\p{N}]+")).filter { it.isNotEmpty() }
    for ((kind, core, extra) in KINDS) if (words.any { it in core } && words.all { it in core || it in extra }) return kind
    return if (words.any { it == "archive" || it == "archives" || it == "archiv" }) FolderKind.ARCHIVE else FolderKind.FOLDER
}

private val coded = Regex("&([A-Za-z0-9+,]*)-")

/** A folder's name as a person reads it: IMAP writes letters beyond ASCII in its own way (`B&APw-ro` is "Büro"; the web's mailboxTitle). */
fun mailboxTitle(name: String) = coded.replace(name) { m ->
    val code = m.groupValues[1]
    if (code.isEmpty()) return@replace "&"
    val bytes = runCatching { java.util.Base64.getDecoder().decode(code.replace(',', '/')) }.getOrNull()
    if (bytes == null || bytes.size < 2 || bytes.size % 2 != 0) m.value else bytes.toString(Charsets.UTF_16BE)
}

private val KINDS = listOf(
    Triple(FolderKind.SENT, setOf("sent", "gesendet", "gesendete"), setOf("items", "mail", "messages", "elemente", "objekte", "nachrichten")),
    Triple(FolderKind.DRAFTS, setOf("draft", "drafts", "entwürfe", "entwurf"), emptySet()),
    Triple(FolderKind.TRASH, setOf("trash", "deleted", "bin", "papierkorb", "gelöscht", "gelöschte"), setOf("items", "messages", "recycle", "elemente", "objekte", "nachrichten")),
    Triple(FolderKind.JUNK, setOf("junk", "spam", "bulk"), setOf("e", "mail", "email")),
)

/** An account's folders as the drawer lists them. */
fun List<Mailbox>.inOrder() = filter { it.subscribed }.sortedWith(compareBy({ folderKind(it.name) }, { it.name.lowercase() }))

/** Where archiving moves an account's mail: its one archive folder; null when it has none, or several: then the server knows. */
fun List<Mailbox>.archiveFor(ref: MailRef) =
    filter { it.account == ref.account && it.subscribed && it.name != ref.mailbox && folderKind(it.name) == FolderKind.ARCHIVE }.singleOrNull()?.name

fun Mail.isDraft() = folderKind(mailbox) == FolderKind.DRAFTS || "\\Draft" in flags
fun Mail.isSent() = folderKind(mailbox) == FolderKind.SENT
