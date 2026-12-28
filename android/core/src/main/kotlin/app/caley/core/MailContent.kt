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
data class MailContent(val parts: List<Part>, val encrypted: Boolean = false) {
    data class Part(val html: String? = null, val text: String? = null)

    val html get() = parts.singleOrNull()?.html

    /** the whole mail as text: for a quote, a preview, a task's notes */
    val text: String by lazy { parts.joinToString("\n\n") { it.text ?: Html.toText(it.html!!) }.trim() }

    companion object {
        fun read(source: ByteArray): MailContent {
            val builder = DefaultMessageBuilder().apply { setMimeEntityConfig(MimeConfig.copy(MimeConfig.PERMISSIVE).setMaxHeaderLen(-1).setMaxLineLen(-1).setMaxHeaderCount(-1).build()) }
            val parts = mutableListOf<Part>()
            val encrypted = walk(builder.parseMessage(ByteArrayInputStream(source)), parts, 0)
            return MailContent(parts, encrypted)
        }

        /** Collects what is shown; whether anything is encrypted. */
        private fun walk(entity: Entity, out: MutableList<Part>, depth: Int): Boolean {
            if (depth > 30) return false
            val type = entity.mimeType.orEmpty().lowercase()
            val body: Body = entity.body ?: return false
            if (type == "multipart/encrypted" || type == "application/pkcs7-mime") return true
            if (body is Multipart) {
                val parts = body.bodyParts
                if (type != "multipart/alternative") {
                    // (of a multipart/related only the root is shown; its images are loaded by their content ids)
                    val shown = if (type == "multipart/related") parts.take(1) else parts
                    return shown.fold(false) { any, p -> walk(p, out, depth + 1) || any }
                }
                // the richest version the app shows, which is the last one
                var encrypted = false
                for (p in parts.reversed()) {
                    val found = mutableListOf<Part>()
                    encrypted = walk(p, found, depth + 1) || encrypted
                    if (found.isNotEmpty()) {
                        // the plain version beside the HTML is what a quote uses
                        out += found
                        break
                    }
                }
                return encrypted
            }
            if (body is Message) return walk(body, out, depth + 1)
            if (body !is TextBody || entity.dispositionType.equals("attachment", ignoreCase = true)) return false
            if (type != "text/html" && type != "text/plain") return false
            val text = decode(body).replace("\r\n", "\n")
            if (text.isBlank()) return false
            out += if (type == "text/html") Part(html = text) else Part(text = text.trimEnd())
            return type == "text/plain" && text.trimStart().startsWith("-----BEGIN PGP MESSAGE-----")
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

    /**
     * A page to show a mail's HTML in the app's web view. No script runs there (it is switched off, and the policy says
     * so again) and nothing is loaded but what the app hands over: images come as requests it answers itself.
     */
    fun page(html: String, dark: Boolean): String {
        val doc = cleaned(html)
        val style = doc.head().select("style").joinToString("\n") { it.outerHtml() }
        // the user's own text size; wide mails are fitted by the web view (loadWithOverviewMode)
        // (the ground's scheme and colours are said outright, on the root, so nothing hangs on what the phone is set to)
        val scheme = if (dark) "html{color-scheme:dark;color:#ebe9f5}a{color:#beb6ff}" else "html{color-scheme:light;color:#1d1b29}"
        val base = "$scheme body{margin:0;padding:0;font-family:sans-serif;font-size:16px;line-height:1.5;overflow-wrap:anywhere}" +
            "img{max-width:100%;height:auto}pre{white-space:pre-wrap}blockquote{margin:0 0 0 .2em;padding-left:.8em;border-left:2px solid #9997}"
        return "<!DOCTYPE html><html><head><meta charset=\"utf-8\">" +
            "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src http: https: data: cid:; style-src 'unsafe-inline'\">" +
            "<meta name=\"viewport\" content=\"width=device-width\"><style>$base</style>$style</head>${doc.body().outerHtml()}</html>"
    }

    /**
     * Whether a mail is shown on a light page also where the app is dark: it sets colours of its own and has no rules for
     * a dark page. That it only says it works on one (`color-scheme: light dark`) is not enough: its text may be black.
     */
    fun wantsLight(html: String): Boolean {
        val doc = Jsoup.parse(html)
        val styles = doc.select("style").joinToString("\n") { "@media ${it.attr("media")}{${it.data()}}" }
        if (Regex("prefers-color-scheme\\s*:\\s*dark", RegexOption.IGNORE_CASE).containsMatchIn(styles)) return false
        val colour = Regex("(?:^|[;{\\s])(?:color|background|background-color)\\s*:", RegexOption.IGNORE_CASE)
        return doc.select("[bgcolor],[background],font[color],body[text]").isNotEmpty() || colour.containsMatchIn(styles) || doc.select("[style]").any { colour.containsMatchIn(it.attr("style")) }
    }

    /** The origins of the remote images a mail wants to load. */
    fun imageOrigins(html: String): Set<String> {
        val doc = cleaned(html)
        val urls = doc.select("[src]").map { it.attr("src") } + doc.select("[background]").map { it.attr("background") } +
            Regex("""url\(\s*['"]?(https?:[^'")\s]+)""", RegexOption.IGNORE_CASE).findAll(doc.outerHtml()).map { it.groupValues[1].replace("&amp;", "&") }
        return urls.mapNotNull { origin(it) }.toSet()
    }

    /** as the server keeps them: scheme, host, and the port unless it is the scheme's own */
    fun origin(url: String): String? {
        val u = with(okhttp3.HttpUrl.Companion) { url.trim().toHttpUrlOrNull() } ?: return null
        return "${u.scheme}://${u.host}" + if (u.port == okhttp3.HttpUrl.defaultPort(u.scheme)) "" else ":${u.port}"
    }

    /**
     * Links that do not go where they seem to: by their address, what their text says instead (another site), or the
     * whole address when a name before an `@` hides the site. The reader asks before it opens one.
     */
    fun misleading(html: String): Map<String, String> = Jsoup.parse(html).select("a[href]").mapNotNull { a ->
        val href = a.attr("href").trim()
        val url = with(okhttp3.HttpUrl.Companion) { href.toHttpUrlOrNull() } ?: return@mapNotNull null
        if (url.username.isNotEmpty()) return@mapNotNull url.toString() to a.text().ifBlank { href }
        val text = a.text().trim()
        val said = Regex("^(?:https?://)?((?:[\\p{L}\\p{N}-]+\\.)+\\p{L}{2,})(?:[/:?#]\\S*)?$", RegexOption.IGNORE_CASE).find(text)?.groupValues?.get(1)?.lowercase() ?: return@mapNotNull null
        fun within(a: String, b: String) = a == b || a.endsWith(".$b")
        val site = url.host.removePrefix("www."); val claimed = said.removePrefix("www.")
        if (within(site, claimed) || within(claimed, site)) null else url.toString() to text
    }.toMap()

    /** The content ids of the images a mail carries itself. */
    fun contentIds(html: String): Set<String> =
        Jsoup.parse(html).select("img[src]").map { it.attr("src").trim() }.filter { it.startsWith("cid:", ignoreCase = true) }.map { it.drop(4) }.toSet()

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
