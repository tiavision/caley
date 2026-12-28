package app.caley.core

enum class FolderKind { INBOX, DRAFTS, SENT, JUNK, ARCHIVE, TRASH, FOLDER }

/** Reads a folder's kind from its name, as the server (`email_db::mailbox_kind`) and the web (`folderKind`) do. */
fun folderKind(name: String): FolderKind {
    val leaf = name.split('/', '.').last().ifEmpty { name }.lowercase().trim()
    if (leaf == "inbox") return FolderKind.INBOX
    val words = leaf.split(Regex("[^\\p{L}\\p{N}]+")).filter { it.isNotEmpty() }
    for ((kind, core, extra) in KINDS) if (words.any { it in core } && words.all { it in core || it in extra }) return kind
    return if (words.any { it == "archive" || it == "archives" }) FolderKind.ARCHIVE else FolderKind.FOLDER
}

private val KINDS = listOf(
    Triple(FolderKind.SENT, setOf("sent"), setOf("items", "mail", "messages")),
    Triple(FolderKind.DRAFTS, setOf("draft", "drafts"), emptySet()),
    Triple(FolderKind.TRASH, setOf("trash", "deleted", "bin"), setOf("items", "messages", "recycle")),
    Triple(FolderKind.JUNK, setOf("junk", "spam", "bulk"), setOf("e", "mail", "email")),
)

/** An account's folders as the drawer lists them. */
fun List<Mailbox>.inOrder() = filter { it.subscribed }.sortedWith(compareBy({ folderKind(it.name) }, { it.name.lowercase() }))

/** Where archiving moves an account's mail: its one archive folder; null when it has none, or several. */
fun List<Mailbox>.archiveFor(ref: MailRef) =
    filter { it.account == ref.account && it.subscribed && it.name != ref.mailbox && folderKind(it.name) == FolderKind.ARCHIVE }.singleOrNull()?.name

fun Mail.isDraft() = folderKind(mailbox) == FolderKind.DRAFTS || "\\Draft" in flags
fun Mail.isSent() = folderKind(mailbox) == FolderKind.SENT
