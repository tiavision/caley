package app.caley.core

/** What a mail about to be sent may lack, by the web's rule (frontend/src/lib/mail-forgotten.ts; change both). */
enum class Forgotten { SUBJECT, ATTACHMENT }

private val attachment = Regex(
    "(?<![\\p{L}\\p{N}])(attached|attaching|attachments?|enclosed|anbei|anhangs?|anhängen?|angeh[aä]ngte?[nrsm]?|angehangen|beigef[uü]gte?[nrsm]?|beiliegende?[nrsm]?|(?:als|der|siehe|in den) anlagen?)(?![\\p{L}\\p{N}])",
    RegexOption.IGNORE_CASE,
)
private val quoted = Regex("^\\s*>")

/** Whether what the user wrote says that a file comes with it: not in what they quote, nor in a link's address. */
internal fun speaksOfAttachment(text: String) = attachment.containsMatchIn(
    text.lines().filterNot { quoted.containsMatchIn(it) }.joinToString("\n").replace(Regex("\\]\\([^)\\s]*\\)"), "]").replace(Regex("https?://\\S+"), ""),
)

/** `files`: something goes along, as an attachment, in the text or as a link */
fun OutgoingMail.forgotten(files: Boolean): List<Forgotten> {
    // (an answer's subject is the other mail's)
    val own = if (mode == ComposeMode.NEW && inReplyTo == null && forwards == null) "$subject\n$body" else body
    return listOfNotNull(Forgotten.SUBJECT.takeIf { subject.isBlank() }, Forgotten.ATTACHMENT.takeIf { !files && speaksOfAttachment(own) })
}
