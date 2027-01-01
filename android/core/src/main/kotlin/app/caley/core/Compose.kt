package app.caley.core

import kotlinx.serialization.Serializable
import kotlinx.serialization.Transient
import java.io.ByteArrayOutputStream
import java.net.IDN
import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.util.Base64
import java.util.UUID

/** A file that goes with a mail; its bytes are read when it is sent. */
class OutgoingFile(val name: String, val type: String, val size: Long, val contentId: String? = null, val bytes: () -> ByteArray)

@Serializable enum class ComposeMode { NEW, REPLY, REPLY_ALL, FORWARD }

/**
 * A mail being written: what the web's compose holds (`ComposeDraft`), so a draft begun on one goes on on the other.
 * `body` is Markdown; `original*` is the mail below it that is answered or passed on.
 */
@Serializable data class OutgoingMail(
    val mode: ComposeMode = ComposeMode.NEW,
    val identity: String = "",
    val to: List<String> = emptyList(),
    val cc: List<String> = emptyList(),
    val bcc: List<String> = emptyList(),
    val subject: String = "",
    val body: String = "",
    /** below the text, above the original: null the identity's, whichever that is; empty: none */
    val signature: String? = null,
    val inReplyTo: String? = null,
    val references: String? = null,
    /** the Message-ID of the mail passed on, which the server marks as forwarded once this is sent */
    val forwards: String? = null,
    val originalHtml: String? = null,
    val originalText: String? = null,
    /** the mail the original's inline images are read from */
    val originalRef: MailRef? = null,
    @Transient val inline: List<OutgoingFile> = emptyList(),
    @Transient val files: List<OutgoingFile> = emptyList(),
    /** the Message-ID (bare) of the draft this is kept as */
    val draftId: String? = null,
) {
    /** What another app says besides a link: whom to write to, and a subject and a text where there are none yet. */
    fun with(to: List<String>, cc: List<String>, bcc: List<String>, subject: String, text: String): OutgoingMail {
        fun more(now: List<String>, new: List<String>) = (now + new.flatMap { MailAddress.split(it) }).distinct()
        return copy(
            to = more(this.to, to), cc = more(this.cc, cc), bcc = more(this.bcc, bcc),
            subject = this.subject.ifBlank { subject.replace(Regex("\\s+"), " ").trim() }, body = body.ifBlank { Markdown.bareLines(Markdown.ofText(text)) },
        )
    }

    val isEmpty get() = to.isEmpty() && cc.isEmpty() && bcc.isEmpty() && subject.isBlank() && body.isBlank() && files.isEmpty()

    /** What kept drafts are named by: the same one each time, so a newer copy replaces the older. */
    fun named(from: Identity? = null) = if (draftId != null) this else copy(draftId = Mime.newId(from?.email.orEmpty()))

    fun mime(from: Identity, draft: Boolean, at: Instant = Instant.now()): ByteArray {
        val signature = signature ?: from.signature
        val own = signed(body, signature)
        val text = own.text + originalText.orEmpty()
        val html = when {
            draft -> Drafts.html(copy(signature = signature), own.html)
            own.plain && originalHtml == null -> null
            else -> "<div>${own.html}</div>${originalHtml ?: originalText?.let { Markdown.textAsHtml(it) }.orEmpty()}"
        }
        return Mime.write(this, from, text, html, draft, at)
    }

    companion object {
        /** the text with the signature below it, each read by itself: nothing left open in the text reaches the signature */
        internal fun signed(body: String, signature: String): Markdown.MailBody {
            val parts = listOf(Markdown.mail(body), Markdown.mail(signature)).filter { it.html.isNotEmpty() }
            return Markdown.MailBody(parts.joinToString("\n\n") { it.text }, parts.joinToString("\n") { it.html }, parts.all { it.plain })
        }

        /** `lines` says who wrote the original and when, in the phone's language and time. */
        fun answer(mode: ComposeMode, mail: Mail, content: MailContent, identities: List<Identity>, date: String): OutgoingMail {
            val own = identities.filter { it.account == mail.account }
            val mine = identities.map { it.email.trim().lowercase() }.toSet()
            fun bare(value: String) = MailAddress.bare(value)?.lowercase()
            val to = mail.replyTo.ifEmpty { listOfNotNull(mail.from) }
            // one's own mail to somebody is answered to them, as it was sent (the web's isOwnMail)
            val isOwn = mode != ComposeMode.FORWARD && to.isNotEmpty() && to.all { bare(it) in mine } && mail.to.any { bare(it) !in mine }
            val addressed = (listOfNotNull(mail.from.takeIf { isOwn }) + mail.to + mail.cc).mapNotNull { bare(it) }
            val identity = addressed.firstNotNullOfOrNull { a -> own.firstOrNull { it.email.trim().lowercase() == a } } ?: own.firstOrNull { it.isDefault } ?: own.firstOrNull() ?: identities.firstOrNull()
            val head = listOfNotNull(
                "Date: $date", mail.from?.let { "From: $it" },
                mail.to.takeIf { it.isNotEmpty() }?.let { "To: ${it.joinToString(", ")}" }, mail.cc.takeIf { it.isNotEmpty() }?.let { "Cc: ${it.joinToString(", ")}" },
            )
            val html = content.html?.let { Html.quotable(it) }
            val base = OutgoingMail(mode = mode, identity = identity?.id.orEmpty(), originalRef = mail.ref)
            if (mode == ComposeMode.FORWARD) {
                val lines = head + "Subject: ${mail.subject.orEmpty()}"
                return base.copy(
                    forwards = mail.messageId,
                    subject = mail.subject.orEmpty().let { if (forwarded.containsMatchIn(it)) it else "Fwd: $it" },
                    originalText = "\n\n--- Forwarded message ---\n${lines.joinToString("\n")}\n\n${content.text}".trimEnd(),
                    originalHtml = html?.let { h -> "<br><div style=\"border-left:2px solid #ccc;padding-left:8px;margin:8px 0\"><div>---------- Forwarded message ---------</div>${lines.joinToString("") { "<div>${Html.escape(it)}</div>" }}<br>$h</div>" },
                )
            }
            val recipients = if (isOwn) mail.to else to
            val taken = recipients.mapNotNullTo(HashSet()) { bare(it) } + mine + listOfNotNull(mail.fromAddress?.lowercase())
            return base.copy(
                to = recipients,
                cc = if (mode != ComposeMode.REPLY_ALL) emptyList() else (mail.to + mail.cc).filter { MailAddress.bare(it)?.lowercase() !in taken }.distinctBy { MailAddress.bare(it)?.lowercase() },
                subject = mail.subject.orEmpty().let { if (answered.containsMatchIn(it)) it else "Re: $it" },
                inReplyTo = mail.messageId,
                references = references(mail),
                originalText = "\n\n" + (head + "" + content.text).joinToString("\n").lines().joinToString("\n") { if (it.isEmpty()) ">" else "> $it" },
                originalHtml = html?.let { h -> "<blockquote type=\"cite\" style=\"margin:0;padding:0 0 0 0.8em;border-left:2px solid #999\">${head.joinToString("") { "<div>${Html.escape(it)}</div>" }}<br>$h</blockquote>" },
            )
        }

        // (also as other programs write them: no "Re: AW: Re: …"; the web's ANSWERED and FORWARDED)
        private val answered = Regex("^\\s*(re|aw|antw|sv)\\s*(\\[\\d+]|\\(\\d+\\))?\\s*:", RegexOption.IGNORE_CASE)
        private val forwarded = Regex("^\\s*(fwd?|wg)\\s*:", RegexOption.IGNORE_CASE)

        /** The mails the conversation had so far, as far as this one names them, and this one; of a very long one the first and the last (the web's referencesOf). */
        private fun references(mail: Mail): String? {
            val id = mail.messageId ?: return null
            val before = mail.references.orEmpty().split(Regex("\\s+")).filter { it.isNotEmpty() && it.trim('<', '>') != id.trim('<', '>') }
            return ((if (before.size > 20) before.take(1) + before.takeLast(19) else before) + id).joinToString(" ")
        }

        /** A `mailto:` link as a mail. */
        fun mailto(link: String): OutgoingMail? {
            if (!link.startsWith("mailto:", ignoreCase = true)) return null
            val decode = { s: String -> runCatching { java.net.URLDecoder.decode(s.replace("+", "%2B"), "UTF-8") }.getOrDefault(s) }
            val rest = link.substring(7)
            val fields = rest.substringAfter('?', "").split('&').filter { '=' in it }.groupBy({ it.substringBefore('=').lowercase() }, { decode(it.substringAfter('=')) })
            fun list(name: String) = fields[name].orEmpty().flatMap { MailAddress.split(it) }
            return OutgoingMail(
                to = MailAddress.split(decode(rest.substringBefore('?'))) + list("to"), cc = list("cc"), bcc = list("bcc"),
                subject = fields["subject"]?.first()?.replace(Regex("\\s+"), " ").orEmpty(), body = Markdown.bareLines(Markdown.ofText(fields["body"]?.first().orEmpty())),
            )
        }
    }
}

/** A draft as it is kept in the drafts folder, for the web and the app alike (the web's src/lib/mail-html.ts). */
object Drafts {
    fun html(mail: OutgoingMail, own: String): String {
        val original = mail.originalText?.let {
            "<div data-caley-original=\"${Html.escape(it)}\"${if (mail.originalHtml == null) " data-caley-plain=\"\"" else ""}>${mail.originalHtml ?: Markdown.textAsHtml(it)}</div>"
        }
        val signature = mail.signature?.ifEmpty { null }?.let { " data-caley-signature=\"${Html.escape(it)}\"" }.orEmpty()
        return "<div data-caley-text=\"${Html.escape(Markdown.hardLines(mail.body))}\"$signature>$own</div>${original.orEmpty()}"
    }

    /** A message of the drafts folder to go on with; `files` its attachments. */
    fun read(mail: Mail, content: MailContent, identities: List<Identity>, files: List<OutgoingFile>): OutgoingMail {
        val own = identities.filter { it.account == mail.account }
        val from = own.firstOrNull { it.email.equals(mail.fromAddress, ignoreCase = true) } ?: own.firstOrNull { it.isDefault } ?: own.firstOrNull()
        val base = OutgoingMail(
            identity = from?.id.orEmpty(), to = mail.to, cc = mail.cc, bcc = mail.draft?.bcc.orEmpty(), subject = mail.subject.orEmpty(),
            body = Markdown.bareLines(Markdown.ofText(content.text)), signature = "", inReplyTo = mail.draft?.inReplyTo, references = mail.draft?.references, forwards = mail.draft?.forwards, files = files,
            draftId = mail.messageId?.trim('<', '>', ' ')?.takeIf { '@' in it && it.length <= 250 && it.all { c -> c in '!'..'~' && c !in "\"\\<>" } },
        )
        // (the identity's own again, so that it goes with the sender chosen)
        return content.html?.let { kept(it, base) }?.let { it.copy(originalRef = mail.ref, signature = it.signature.takeIf { s -> s != from?.signature }) } ?: base
    }

    /** null for a draft that is not from Caley, or that another program changed: what it shows is not what it says it holds */
    private fun kept(html: String, base: OutgoingMail): OutgoingMail? {
        val blocks = org.jsoup.Jsoup.parse(html).apply { outputSettings().prettyPrint(false) }.body().children()
        val own = blocks.getOrNull(0) ?: return null
        val original = blocks.getOrNull(1)
        if (!own.hasAttr("data-caley-text") || blocks.size > 2 || (original != null && !original.hasAttr("data-caley-original"))) return null
        val body = own.attr("data-caley-text")
        val signature = own.attr("data-caley-signature")
        val text = original?.attr("data-caley-original")
        val plain = original?.hasAttr("data-caley-plain") == true
        fun same(e: org.jsoup.nodes.Element, now: String) = Html.says(e.outerHtml()) == Html.says(now)
        if (!same(own, OutgoingMail.signed(body, signature).html) || (plain && !same(original, Markdown.textAsHtml(text!!)))) return null
        return base.copy(body = Markdown.bareLines(body), signature = signature, originalText = text, originalHtml = if (original != null && !plain) original.html() else null)
    }
}

/** Writes a mail's source: ASCII only, as the server asks. */
object Mime {
    fun write(mail: OutgoingMail, from: Identity, text: String, html: String?, draft: Boolean, at: Instant): ByteArray {
        val id = mail.draftId ?: newId(from.email)
        val out = Out()
        out.line("Date: " + DateTimeFormatter.RFC_1123_DATE_TIME.format(at.atOffset(ZoneOffset.UTC)).replace("GMT", "+0000"))
        out.line("Message-ID: <$id>")
        out.line("From: " + word(from.name).let { if (it.isEmpty()) ascii(from.email) else "$it <${address(from.email) ?: ascii(from.email)}>" })
        out.line("To: ${addresses(mail.to)}")
        if (mail.cc.isNotEmpty()) out.line("Cc: ${addresses(mail.cc)}")
        if (draft && mail.bcc.isNotEmpty()) out.line("Bcc: ${addresses(mail.bcc)}")
        out.line("Subject: ${text(mail.subject)}")
        out.line("MIME-Version: 1.0")
        mail.inReplyTo?.let { out.line("In-Reply-To: ${ids(it)}") }
        mail.references?.let { out.line("References: ${ids(it)}") }
        if (draft) mail.forwards?.let { out.line("X-Forwarded-Message-Id: ${ids(it)}") }
        if (mail.files.isEmpty()) body(out, mail, text, html) else multi(out, "mixed") { next ->
            next(); body(out, mail, text, html)
            for (f in mail.files) { next(); file(out, f, "attachment") }
        }
        return out.bytes()
    }

    /** A Message-ID (bare) for a mail from this address, in its domain: one that does not exist looks like spam to some servers. */
    fun newId(from: String) = "${UUID.randomUUID()}@${address(from)?.substringAfterLast('@')?.takeIf { Regex("[\\w.-]+").matches(it) } ?: "caley.local"}"

    /** Message-IDs (the server gives them bare), one a line, each in its `<>`: without those no mail program finds the mail answered. */
    private fun ids(s: String) = ascii(s).split(Regex("\\s+")).map { it.filterNot { c -> c in "<>" } }.filter { it.isNotEmpty() }.joinToString("\r\n ") { "<$it>" }

    private fun body(out: Out, mail: OutgoingMail, text: String, html: String?) {
        if (html == null) return part(out, "text/plain", text)
        val used = Html.images(html).contentIds
        val images = mail.inline.filter { it.contentId in used }
        multi(out, "alternative") { next ->
            next(); part(out, "text/plain", text)
            next()
            if (images.isEmpty()) part(out, "text/html", html) else multi(out, "related") { inner ->
                inner(); part(out, "text/html", html)
                for (f in images) { inner(); file(out, f, "inline") }
            }
        }
    }

    private fun part(out: Out, type: String, text: String) {
        out.line("Content-Type: $type; charset=utf-8")
        out.line("Content-Transfer-Encoding: quoted-printable")
        out.line("")
        out.line(quotedPrintable(text))
    }

    private fun file(out: Out, f: OutgoingFile, disposition: String) {
        val type = f.type.takeIf { Regex("^[\\w.+-]+/[\\w.+-]+$").matches(it) && !Regex("^(message|multipart)/", RegexOption.IGNORE_CASE).containsMatchIn(it) } ?: "application/octet-stream" // (a message may not be base64 in a mail)
        out.line("Content-Type: $type${if (f.contentId == null) "; ${parameter("name", f.name)}" else ""}")
        out.line("Content-Transfer-Encoding: base64")
        if (f.contentId != null) out.line("Content-ID: <${ascii(f.contentId).filterNot { it in "<> " }}>")
        out.line("Content-Disposition: $disposition${if (f.contentId == null) "; ${parameter("filename", f.name)}" else ""}")
        out.line("")
        out.raw(Base64.getMimeEncoder(76, "\r\n".toByteArray()).encode(f.bytes()))
        out.line("")
    }

    private fun multi(out: Out, kind: String, parts: (() -> Unit) -> Unit) {
        val boundary = "----caley-$kind-${UUID.randomUUID().toString().replace("-", "")}"
        out.line("Content-Type: multipart/$kind; boundary=\"$boundary\"")
        out.line("")
        parts { out.line("--$boundary") }
        out.line("--$boundary--")
    }

    private class Out {
        private val to = ByteArrayOutputStream()
        fun line(s: String) { to.write(s.toByteArray(Charsets.US_ASCII)); to.write(13); to.write(10) }
        fun raw(b: ByteArray) = to.write(b)
        fun bytes(): ByteArray = to.toByteArray()
    }

    private fun oneLine(s: String) = s.replace(Regex("[\\r\\n]+"), " ").filterNot { it < ' ' || it == '\u007f' }.trim()
    private fun ascii(s: String) = oneLine(s).filter { it in ' '..'~' }

    /** a subject, or a name that needs no quotes: as encoded words when it is not ASCII */
    internal fun text(s: String): String {
        val line = oneLine(s)
        if (line.all { it in ' '..'~' } && !line.contains("=?") && line.length <= 900) return line
        // at most 75 characters a word, never through the middle of a character
        val words = mutableListOf<String>()
        val part = StringBuilder()
        for (c in line.codePoints().toArray()) {
            val next = String(Character.toChars(c))
            if ((part.toString() + next).toByteArray().size > 42) { words += part.toString(); part.clear() }
            part.append(next)
        }
        words += part.toString()
        return words.joinToString("\r\n ") { "=?UTF-8?B?${Base64.getEncoder().encodeToString(it.toByteArray())}?=" }
    }

    /** a person's name before an address */
    private fun word(s: String): String {
        val line = oneLine(s)
        return if (line.all { it in ' '..'~' } && line.any { it in "()<>[]:;@\\,.\"" }) "\"${line.replace("\\", "\\\\").replace("\"", "\\\"")}\"" else text(line)
    }

    /** null for one that cannot be written: a name before the @ outside ASCII, no domain */
    internal fun address(value: String): String? {
        val bare = MailAddress.bare(oneLine(value)) ?: return null
        val local = bare.substringBeforeLast('@')
        val domain = runCatching { IDN.toASCII(bare.substringAfterLast('@')) }.getOrNull()
        return if (domain.isNullOrEmpty() || local.any { it !in '!'..'~' }) null else "$local@$domain"
    }

    private fun addresses(list: List<String>) = list.mapNotNull { entry -> address(entry)?.let { a -> named(entry)?.let { "$it <$a>" } ?: a } }.joinToString(",\r\n ").ifEmpty { "undisclosed-recipients:;" }

    /** the name an entry gives before its address */
    private fun named(entry: String) = entry.takeIf { MailAddress.bare(it) != it.trim() }?.let { MailAddress.name(it) }?.takeIf { it != MailAddress.bare(entry) }?.let { word(it) }?.ifEmpty { null }

    private fun parameter(name: String, value: String): String {
        val safe = oneLine(value)
        return if (safe.all { it in ' '..'~' }) "$name=\"${safe.replace("\\", "\\\\").replace("\"", "\\\"")}\""
        else "$name*=UTF-8''" + safe.toByteArray().joinToString("") { b -> val c = b.toInt().toChar(); if (b > 0 && (c.isLetterOrDigit() || c in "-._~")) "$c" else "%%%02X".format(b) }
    }

    internal fun quotedPrintable(text: String): String {
        val out = StringBuilder()
        for ((i, line) in text.replace("\r\n", "\n").split('\n').withIndex()) {
            if (i > 0) out.append("\r\n")
            var width = 0
            val bytes = line.toByteArray()
            for ((j, b) in bytes.withIndex()) {
                val c = b.toInt() and 0xff
                val chunk = if (c in 33..126 && c != 61 || (c == 32 || c == 9) && j < bytes.size - 1) "${c.toChar()}" else "=%02X".format(c)
                if (width + chunk.length > 75) { out.append("=\r\n"); width = 0 }
                out.append(chunk)
                width += chunk.length
            }
        }
        return out.toString()
    }
}
