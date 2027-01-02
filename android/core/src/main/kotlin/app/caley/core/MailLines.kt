package app.caley.core

/**
 * A line of the mail list: a mail by itself, a conversation of several, or one of its mails below it while it is
 * unfolded. The web's rows (`src/lib/mail-rows.ts`); change both. The server groups the mails ([Mail.conversation]),
 * unless the user has that switched off.
 */
data class MailLine(
    val key: String,
    val kind: Kind,
    /** what a tap opens: the mail; of a conversation the first unread one, else the newest */
    val mail: Mail,
    /** what an action on the line is about: of a conversation its mails in the folder shown only */
    val mails: List<Mail>,
    /** all mails of a conversation, the oldest first */
    val all: List<Mail> = mails,
    /** a conversation that is unfolded */
    val open: Boolean = false,
    /** who wrote in a conversation, the latest first; null: the user */
    val who: List<String?> = emptyList(),
    /** whom a conversation's picture stands for */
    val face: Mail = mail,
    /** what a conversation is about; of a mail below it only what is another subject */
    val subject: String? = mail.subject,
    val sentAt: Long? = mail.sentAt,
) {
    enum class Kind { MAIL, TALK, PART }

    val isRead get() = mails.all { it.isRead }
    val isFlagged get() = mails.any { it.isFlagged }
    /** the mail whose marks (answered, passed on, encrypted) the line shows: of a conversation the newest here */
    val newest get() = mails.first()
    val hasAttachments get() = all.any { it.hasAttachments }

    /** The line once its conversation shows its mails, or no longer does: the keys to keep. */
    fun unfolding(unfolded: Set<String>) = unfolded + all.map { it.ref.key }
    fun folding(unfolded: Set<String>) = unfolded - all.mapTo(HashSet()) { it.ref.key }
}

private val answers = Regex("^(\\s*(re|aw|antw|sv|fwd?|wg)\\s*(\\[\\d+])?:\\s*)+", RegexOption.IGNORE_CASE)
private fun bare(subject: String?) = subject.orEmpty().replace(answers, "").trim()

/** The mails of one or several lists as lines, the newest first; [unfolded]: keys of mails whose conversations show their mails. */
fun List<Mail>.asLines(unfolded: Set<String> = emptySet()): List<MailLine> =
    groupBy { it.conversation?.let { id -> "talk $id" } ?: it.ref.key }.flatMap { (key, found) ->
        // (all moved away or deleted: the others alone are no line of this folder)
        val mails = found.filter { !it.elsewhere }.sortedByDescending { it.sentAt ?: 0 }
        if (mails.isEmpty()) return@flatMap emptyList()
        if (found.size == 1) return@flatMap listOf(mails.first().sentAt to listOf(MailLine(mails.first().ref.key, MailLine.Kind.MAIL, mails.first(), mails)))
        val all = found.sortedBy { it.sentAt ?: 0 }
        val subject = bare(all.first().subject).ifEmpty { all.first().subject.orEmpty() }
        val open = all.any { it.ref.key in unfolded }
        val talk = MailLine(
            key, MailLine.Kind.TALK, all.firstOrNull { !it.isRead && !it.elsewhere } ?: mails.first(), mails, all, open,
            who = all.asReversed().map { m -> if (m.isSent()) null else m.from?.let { MailAddress.name(it) }.orEmpty() }.distinct(),
            face = all.lastOrNull { !it.isSent() } ?: mails.first(), subject = subject, sentAt = mails.first().sentAt,
        )
        val parts = if (!open) emptyList() else all.map { MailLine("$key ${it.ref.key}", MailLine.Kind.PART, it, listOf(it), subject = if (bare(it.subject) == subject) "" else it.subject) }
        listOf(talk.sentAt to listOf(talk) + parts)
    }.sortedByDescending { it.first ?: 0 }.flatMap { it.second }

/** The mails one goes through from an open one: a folded conversation's is the one it opens. */
fun List<MailLine>.toRead() = filter { !it.open }.map { it.mail }
