package app.caley.core

import org.apache.james.mime4j.dom.Body
import org.apache.james.mime4j.dom.Entity
import org.apache.james.mime4j.dom.Message
import org.apache.james.mime4j.dom.Multipart
import org.apache.james.mime4j.dom.TextBody
import org.apache.james.mime4j.message.DefaultMessageBuilder
import org.apache.james.mime4j.stream.MimeConfig
import org.jsoup.Jsoup
import org.jsoup.nodes.Document
import org.jsoup.nodes.Element
import java.io.ByteArrayInputStream
import java.nio.charset.Charset

/** A mail as it reads: its parts in reading order, each as HTML or as text. */
data class MailContent(val parts: List<Part>, val pgp: Pgp = Pgp.NONE) {
    /**
     * What of OpenPGP is in it, and so for the web's code to read (app/…/Encryption.kt): a signature beside the text, text
     * inside a signature (which needs no key of one's own), something encrypted. FOREIGN: encrypted, but not so.
     */
    enum class Pgp { NONE, FOREIGN, SIGNED, INLINE, ENCRYPTED }

    val encrypted get() = pgp == Pgp.ENCRYPTED

    /** its text is known only once it has been opened */
    val closed get() = pgp == Pgp.ENCRYPTED || pgp == Pgp.INLINE || pgp == Pgp.FOREIGN

    /** `cids`: its inline images as `data:` URLs, of a decrypted part; `label`: a line above it; `step`: a part to open first */
    data class Part(val html: String? = null, val text: String? = null, val cids: Map<String, String> = emptyMap(), val label: String? = null, val step: String? = null)

    val html get() = parts.singleOrNull()?.html

    /** the whole mail as text: for a quote, a preview, a task's notes */
    val text: String by lazy { parts.joinToString("\n\n") { it.text ?: Html.toText(it.html.orEmpty()) }.trim() }

    /** where its remote images are, and which of its own its text shows */
    private val images by lazy { parts.mapNotNull { p -> p.html?.let { Html.images(it) } } }
    val imageOrigins: Set<String> by lazy { images.flatMapTo(HashSet()) { it.origins } }
    val contentIds: Set<String> by lazy { images.flatMapTo(HashSet()) { it.contentIds } }

    companion object {
        fun read(source: ByteArray): MailContent {
            val builder = DefaultMessageBuilder().apply { setMimeEntityConfig(MimeConfig.copy(MimeConfig.PERMISSIVE).setMaxHeaderLen(-1).setMaxLineLen(-1).setMaxHeaderCount(-1).build()) }
            val parts = mutableListOf<Part>()
            return MailContent(parts, walk(builder.parseMessage(ByteArrayInputStream(source)), parts, 0))
        }

        /** Collects what is shown; the most that anything in it needs. */
        private fun walk(entity: Entity, out: MutableList<Part>, depth: Int): Pgp {
            if (depth > 30) return Pgp.NONE
            val type = entity.mimeType.orEmpty().lowercase()
            val body: Body = entity.body ?: return Pgp.NONE
            if (type == "multipart/encrypted") return Pgp.ENCRYPTED
            if (type == "application/pkcs7-mime") return Pgp.FOREIGN
            if (body is Multipart) {
                val parts = body.bodyParts
                if (type != "multipart/alternative") {
                    // (of a multipart/related only the root is shown; its images are loaded by their content ids)
                    val shown = if (type == "multipart/related") parts.take(1) else parts
                    val own = if (type == "multipart/signed" && parts.any { it.mimeType.equals("application/pgp-signature", ignoreCase = true) }) Pgp.SIGNED else Pgp.NONE
                    return shown.fold(own) { most, p -> maxOf(most, walk(p, out, depth + 1)) }
                }
                // the richest version the app shows, which is the last one
                var most = Pgp.NONE
                for (p in parts.reversed()) {
                    val found = mutableListOf<Part>()
                    most = maxOf(most, walk(p, found, depth + 1))
                    if (found.isNotEmpty()) {
                        // the plain version beside the HTML is what a quote uses
                        out += found
                        break
                    }
                }
                return most
            }
            if (body is Message) return walk(body, out, depth + 1)
            if (body !is TextBody || entity.dispositionType.equals("attachment", ignoreCase = true)) return Pgp.NONE
            if (type != "text/html" && type != "text/plain") return Pgp.NONE
            val text = decode(body).replace("\r\n", "\n")
            if (text.isBlank()) return Pgp.NONE
            out += if (type == "text/html") Part(html = text) else Part(text = text.trimEnd())
            return when {
                type != "text/plain" -> Pgp.NONE
                text.trimStart().startsWith("-----BEGIN PGP MESSAGE-----") -> Pgp.ENCRYPTED
                "-----BEGIN PGP SIGNED MESSAGE-----" in text -> Pgp.INLINE
                else -> Pgp.NONE
            }
        }

        private fun decode(body: TextBody): String {
            val bytes = body.inputStream.use { it.readBytes() }
            val named = runCatching { Charset.forName(body.mimeCharset) }.getOrNull()
            // a mail that names no charset, or us-ascii, is UTF-8 when it reads as that
            if (named == null || named == Charsets.US_ASCII || named == Charsets.UTF_8) {
                val utf8 = bytes.decodeToString()
                return if ('\uFFFD' in utf8) String(bytes, Charset.forName("windows-1252")) else utf8
            }
            return String(bytes, named)
        }
    }
}

/** The HTML of mails: made safe to show, taken apart for quotes. */
object Html {
    private const val NOT_SHOWN = "script,noscript,iframe,frame,frameset,object,embed,applet,form,input,button,select,textarea,base,link,meta,title,audio,video,svg,math,template,portal"

    private fun cleaned(html: String): Document {
        val doc = Jsoup.parse(html)
        doc.outputSettings().prettyPrint(false)
        // what a form holds is still text
        doc.select("form").forEach { it.unwrap() }
        doc.select(NOT_SHOWN).remove()
        for (e in doc.allElements) {
            for (a in e.attributes().asList()) {
                val name = a.key.lowercase()
                val value = a.value.filter { it > ' ' }.lowercase()
                val address = name in setOf("href", "src", "background", "action", "poster", "xlink:href", "srcset", "ping")
                val gone = name.startsWith("on") || name in setOf("srcset", "ping", "action", "formaction", "contenteditable", "autofocus") ||
                    (address && !(value.startsWith("http:") || value.startsWith("https:") || (name == "href" && Regex("^(mailto|tel):").containsMatchIn(value)) ||
                        (name != "href" && (value.startsWith("cid:") || value.startsWith("data:image/")))))
                if (gone) e.removeAttr(a.key)
            }
        }
        return doc
    }

    /** The images of a mail: where its remote ones are, and which of those it carries itself its text shows, by content id. */
    class Images(val origins: Set<String>, val contentIds: Set<String>)

    // (a stylesheet's fonts and imports are not loaded, so not asked about)
    private val NO_IMAGE = Regex("""@font-face\s*\{[^}]*\}|@import[^;]*;""", RegexOption.IGNORE_CASE)
    private val CSS_IMAGE = Regex("""url\(\s*['"]?(https?:[^'")\s]+)""", RegexOption.IGNORE_CASE)

    /** (Looked through once and as little as it takes: it stands between opening a long mail and seeing it.) */
    fun images(html: String): Images {
        val doc = Jsoup.parse(html)
        val shown = doc.select("img[src]").filterNot { it.isPixel() }.map { it.attr("src").trim() }
        val css = doc.select("[style*=url]").map { it.attr("style") } + doc.select("style").map { it.data().replace(NO_IMAGE, "") }
        val urls = shown + doc.select("[background]").map { it.attr("background") } + css.flatMap { c -> CSS_IMAGE.findAll(c).map { it.groupValues[1] } }
        return Images(urls.mapNotNullTo(HashSet()) { origin(it) }, shown.filter { it.startsWith("cid:", ignoreCase = true) }.mapTo(HashSet()) { it.drop(4) })
    }

    /** Counts who opens the mail and shows nothing: the reader leaves it out. */
    private fun Element.isPixel() = listOf("width", "height").all { it -> attr(it).trim().removeSuffix("px").toIntOrNull()?.let { n -> n <= 1 } == true }

    /** as the server keeps them: scheme, host, and the port unless it is the scheme's own */
    fun origin(url: String): String? {
        val u = with(okhttp3.HttpUrl.Companion) { url.trim().toHttpUrlOrNull() } ?: return null
        return "${u.scheme}://${u.host}" + if (u.port == okhttp3.HttpUrl.defaultPort(u.scheme)) "" else ":${u.port}"
    }

    /** A mail's HTML to go below an answer: without its stylesheet, which would reach what is written above it. */
    fun quotable(html: String): String = cleaned(html).apply { select("style").remove() }.body().let { body ->
        val style = body.attr("style").ifEmpty { null }
        if (style == null) body.html() else Element("div").attr("style", style).html(body.html()).outerHtml()
    }

    fun toText(html: String): String {
        val doc = Jsoup.parse(html)
        doc.select("script,style,title,noscript").remove()
        val out = StringBuilder()
        fun newline() { if (out.isNotEmpty() && !out.endsWith("\n")) out.append('\n') }
        doc.body().traverse(object : org.jsoup.select.NodeVisitor {
            override fun head(node: org.jsoup.nodes.Node, depth: Int) {
                when (node) {
                    is org.jsoup.nodes.TextNode -> {
                        val text = node.text().let { if (out.isEmpty() || out.endsWith("\n") || out.endsWith(" ")) it.trimStart() else it }
                        out.append(text.replace('\u00a0', ' '))
                    }
                    is Element -> when {
                        node.normalName() == "br" -> out.append('\n')
                        node.normalName() == "li" -> { newline(); out.append("- ") }
                        node.isBlock -> newline()
                        node.normalName() == "td" && !out.endsWith("\n") && out.isNotEmpty() -> out.append(' ')
                    }
                }
            }
            override fun tail(node: org.jsoup.nodes.Node, depth: Int) {
                if (node is Element && node.isBlock) { newline(); if (node.normalName() in setOf("p", "h1", "h2", "h3", "h4", "table", "ul", "ol", "blockquote")) out.append('\n') }
            }
        })
        return out.lines().joinToString("\n") { it.trimEnd() }.replace(Regex("\n{3,}"), "\n\n").trim()
    }

    internal fun says(html: String) = Jsoup.parse(html).body().wholeText().filterNot { it.isWhitespace() }

    fun escape(s: String) = s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace("\"", "&quot;")
}
