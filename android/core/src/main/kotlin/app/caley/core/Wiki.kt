package app.caley.core

import java.io.InputStream
import java.net.URLDecoder
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import java.time.Instant
import java.time.OffsetDateTime

/** A page in the list of pages: how deep it is, whether pages are below it, whether they show. */
data class Row(val node: TreeNode, val depth: Int, val hasBelow: Boolean, val open: Boolean)

/** Whether a wiki (as requests name it, [Space.param]) is an encrypted one: `e.` and the server's id, as the web's addresses have it. */
fun isSealed(space: String) = space.startsWith("e.")

private val SEALED_FILE = Regex("/wiki-api/media/[0-9A-Z]{26}/[0-9a-f]{32}\\.sealed")

/** Whether an address in a page is a file of an encrypted wiki, which is opened with its key. */
fun isSealedFile(url: String) = SEALED_FILE.containsMatchIn(url)

/** The address of a file of a wiki that is not encrypted: its name. */
fun wikiFileName(url: String): String? = Regex("/wiki-api/media/[0-9A-Za-z]{26}/([^/?#\\\\]+)").matchEntire(url)?.let { runCatching { URLDecoder.decode(it.groupValues[1].replace("+", "%2B"), "UTF-8") }.getOrNull() }

/** The encrypted wikis as something with the open vault reads and writes them (app/…/SealedWikis.kt). It throws as [Client] does. */
interface Sealed {
    suspend fun tree(space: String): Tree
    suspend fun page(space: String, id: String): Page
    suspend fun search(space: String, q: String): List<WikiHit>
    suspend fun add(space: String, parent: String?, title: String, body: String): Page
    /** null: as it was */
    suspend fun save(space: String, id: String, rev: Long, title: String?, body: String?): Page
    /** null: none */
    suspend fun setStage(space: String, id: String, rev: Long, stage: Stage?): Page
    suspend fun upload(space: String, file: WikiUpload, sent: (Long) -> Unit = {}): WikiFile
    suspend fun links(space: String, id: String): Linking
    /** [after]: the page it comes after, null: first */
    suspend fun move(space: String, id: String, parent: String?, after: String?)
    /** the pages above before those below */
    suspend fun delete(space: String, ids: List<String>)
    suspend fun versions(space: String, id: String): Versions
    suspend fun version(space: String, id: String, rev: Long): Version
    suspend fun restore(space: String, id: String, old: Long, rev: Long): Page
    suspend fun trash(space: String): Trash
    suspend fun untrash(space: String, item: String): Page
    suspend fun erase(space: String, item: String)
}

/** The pages directly below `id` (null: the wiki's top), in the wiki's order. */
fun Tree.below(id: String?) = items.filter { it.parent == id }

/** The tree as rows, the pages below another only where that one is unfolded. */
fun Tree.rows(open: Set<String>): List<Row> {
    val below = items.groupBy { it.parent }
    val out = mutableListOf<Row>()
    fun walk(parent: String?, depth: Int) {
        // (a tree is never this deep; a loop in the answer must not hang the screen)
        if (depth > 50) return
        for (n in below[parent].orEmpty()) {
            val has = n.id in below
            out += Row(n, depth, has, has && n.id in open)
            if (has && n.id in open) walk(n.id, depth + 1)
        }
    }
    walk(null, 0)
    return out
}

/** A page and all below it, those above before those below. */
fun Tree.within(id: String): List<String> {
    val below = items.groupBy({ it.parent }, { it.id })
    val out = linkedSetOf(id)
    var layer = listOf(id)
    while (layer.isNotEmpty()) layer = layer.flatMap { below[it].orEmpty() }.filter(out::add)
    return out.toList()
}

/** How far apart the pages of one deletion may be: each is a request of its own. */
private const val ONE_DELETION_S = 60L

/** The trash, last deleted first, a page and those that were deleted with it as one (the web's `wikiTrashed`). A page is
 *  deleted after those below it, so it comes before them here. */
fun trashed(items: List<Trashed>): List<Trashed> {
    class Together(val of: Trashed, var last: Instant) { val ids = mutableListOf(of.id) }
    val groups = mutableListOf<Together>()
    for (t in items) {
        val at = OffsetDateTime.parse(t.at).toInstant()
        val with = groups.firstOrNull { it.of.path.isNotEmpty() && t.path.startsWith(it.of.path + "/") && it.of.by == t.by && it.last.epochSecond - at.epochSecond <= ONE_DELETION_S }
        if (with == null) groups += Together(t, at) else { with.ids += t.id; with.last = at }
    }
    return groups.map { it.of.copy(ids = it.ids) }
}

/** The pages above one, the topmost first. */
fun Tree.above(id: String): List<TreeNode> {
    val byId = items.associateBy { it.id }
    return generateSequence(byId[id]?.parent) { byId[it]?.parent }.take(50).mapNotNull { byId[it] }.toList().reversed()
}

private val MAIL_TEMPLATES = setOf("mail-templates", "email-templates", "e-mail-vorlagen", "mail-vorlagen")

/** The texts for mails: the pages below a top-level page of one of these addresses (the web's `wikiMailTemplates`). */
fun Tree.mailTemplates(): List<TreeNode> {
    val above = items.filter { it.parent == null && it.slug in MAIL_TEMPLATES }.mapTo(HashSet()) { it.id }
    return items.filter { it.parent in above }
}

private val TEMPLATES = setOf("templates", "vorlagen")

/** What a new page can begin with: the pages directly below a top-level page of one of these addresses (the web's `wikiTemplates`). */
fun Tree.templates(): List<TreeNode> {
    val above = items.filter { it.parent == null && it.slug in TEMPLATES }.mapTo(HashSet()) { it.id }
    return items.filter { it.parent in above }
}

/** Whether a page is a template, holds them or is below one, those for mails included: nothing is added to these. */
fun Tree.isTemplate(id: String) = (above(id) + items.filter { it.id == id }).firstOrNull()?.slug.let { it in TEMPLATES || it in MAIL_TEMPLATES }

/** A page's status, in the board's order (the web's `wikiStages`; backend/src/wiki/pages.yaml). */
enum class Stage(val id: String) {
    OPEN("open"), TALKING("talking"), WAITING("waiting"), DONE("done"), REJECTED("rejected");
    companion object { fun of(id: String?) = entries.firstOrNull { it.id == id } }
}

/** A file for a wiki: `size` bytes of a stream that can be opened again. `type`: [WikiFiles.typeOf], or [WikiFiles.OTHER]. */
class WikiUpload(val name: String, val type: String, val size: Long, val open: () -> InputStream) {
    constructor(name: String, bytes: ByteArray) : this(name, WikiFiles.typeOf(bytes) ?: WikiFiles.OTHER, bytes.size.toLong(), { bytes.inputStream() })
}

/** What the wiki takes: pictures it shows and PDFs, whose type it reads from their bytes, and files of any other kind, as the web's `wiki-files.ts`. */
object WikiFiles {
    private val LINKED = Regex("(?<!!)\\[[^\\]\\n]*]\\((/wiki-api/media/[^\\s)]+)")

    /** The addresses of the files that a page's text links to (not its pictures). */
    fun links(body: String): Set<String> = LINKED.findAll(body).mapTo(LinkedHashSet()) { it.groupValues[1] }

    /** the largest picture, and the largest PDF the server looks into */
    const val MAX = 20L * 1024 * 1024
    /** the largest of any other kind, unless the server says otherwise ([User.wikiMost]) */
    const val MOST = 1024L * 1024 * 1024
    const val OTHER = "application/octet-stream"
    private val images = setOf("image/png", "image/jpeg", "image/gif", "image/webp", "image/avif")
    private val names = Regex("\\.(png|jpe?g|gif|webp|avif)$", RegexOption.IGNORE_CASE)

    fun takes(name: String, type: String, size: Long, most: Long = MOST) = size <= if (type.substringBefore(';').trim().lowercase() in images || names.containsMatchIn(name)) minOf(MAX, most) else most

    /** Whether the server looks into it; what it does not is a download. */
    fun isShown(type: String, size: Long) = type != OTHER && size <= MAX

    /** What a file is by its bytes, or null when it is only a download. The first 32 bytes are enough. */
    fun typeOf(b: ByteArray): String? {
        fun at(i: Int, s: String) = b.size >= i + s.length && s.indices.all { b[i + it] == s[it].code.toByte() }
        return when {
            b.size > 3 && b[0] == 0x89.toByte() && at(1, "PNG") -> "image/png"
            b.size > 2 && b[0] == 0xFF.toByte() && b[1] == 0xD8.toByte() && b[2] == 0xFF.toByte() -> "image/jpeg"
            at(0, "GIF87a") || at(0, "GIF89a") -> "image/gif"
            at(0, "RIFF") && at(8, "WEBP") -> "image/webp"
            at(4, "ftypavif") || at(4, "ftypavis") -> "image/avif"
            at(0, "%PDF-") -> "application/pdf"
            else -> null
        }
    }

    /** A file in a page's text: an image shown, any other as a link. */
    fun markdown(name: String, file: WikiFile) =
        if (file.type.startsWith("image/")) "![${plainInMarkdown(name.replace(Regex("\\.[^.]*$"), ""))}](${file.url})" else "[${plainInMarkdown(name)}](${file.url})"
}

/** `block` as a paragraph of its own after the line that `at` is in: the text, and the place after it. */
fun withBlock(text: String, at: Int, block: String): Pair<String, Int> {
    val end = text.indexOf('\n', at.coerceIn(0, text.length)).let { if (it < 0) text.length else it }
    val before = text.substring(0, end).trimEnd()
    val after = text.substring(end).trimStart('\n')
    val new = (if (before.isEmpty()) "" else "$before\n\n") + block + "\n\n"
    return new + after to new.length
}

/** Markdown as a mail takes it: without images, links into Caley as their text. */
fun forMail(source: String) = source.replace(Regex("""!\[[^\]\n]*]\([^)\n]*\)"""), "")
    .replace(Regex("""\[([^\]\n]*)]\((?:entry:|/)[^)\n]*\)"""), "$1").trim()

/** Something in Caley a link leads to. */
sealed interface Target {
    data class WikiPage(val space: String, val id: String?, val path: String?) : Target
    data class MailMessage(val messageId: String) : Target
    data class OpenMail(val ref: MailRef) : Target
    data class CalendarEvent(val uid: String, val on: String?) : Target
    data class OneTask(val uid: String) : Target
    data class Person(val uid: String) : Target
    /** a page of Caley the app has no screen for, or another site: for the browser */
    data class Web(val url: String) : Target

    companion object {
        /** Reads a link as Caley's pages write them (frontend/src/lib/wiki-links.ts); `space` is the wiki it stands in. */
        fun of(link: String, server: String, space: String = ""): Target? {
            if (link.startsWith("entry:")) return WikiPage(space, link.removePrefix("entry:").substringBefore('#'), null)
            val base = server.toHttpUrlOrNull() ?: return null
            val url = base.resolve(link)
            if (url == null) return if (Regex("^(mailto|tel|geo):", RegexOption.IGNORE_CASE).containsMatchIn(link)) Web(link) else null
            if (url.scheme != base.scheme || url.host != base.host || url.port != base.port) return Web(url.toString())
            val parts = url.pathSegments.filter { it.isNotEmpty() }.let { if (it.firstOrNull() in setOf("en", "de")) it.drop(1) else it }
            fun q(name: String) = url.queryParameter(name)?.ifEmpty { null }
            return when (parts.joinToString("/")) {
                "wiki" -> if (q("id") != null || q("path") != null) WikiPage(q("space").orEmpty(), q("id"), q("path")) else null
                "mail", "mail/view" -> {
                    val account = q("account_id"); val box = q("mailbox"); val uid = q("uid")?.toLongOrNull()
                    q("mid")?.let { MailMessage(it) } ?: if (account != null && box != null && uid != null) OpenMail(MailRef(account, box, uid)) else null
                }
                "calendar" -> q("uid")?.let { CalendarEvent(it, q("on")) }
                "tasks" -> q("uid")?.let { OneTask(it) }
                "contacts" -> q("uid")?.let { Person(it) }
                else -> null
            } ?: Web(url.toString())
        }

        fun mailUrl(server: String, messageId: String) = server.toHttpUrlOrNull()!!.newBuilder().addPathSegments("mail/").addQueryParameter("mid", messageId.trim('<', '>')).build().toString()
        /** as a wiki page stores it: without the server */
        fun mailLink(messageId: String) = "/mail/?mid=" + encode(messageId.trim('<', '>'))
        fun personLink(uid: String) = "/contacts/?uid=" + encode(uid)
        fun taskLink(uid: String) = "/tasks/?uid=" + encode(uid)
        /** `on`: to this occurrence of a series, else to its next */
        fun eventLink(e: Event, on: Boolean = true) = "/calendar/?uid=" + encode(e.uid) + (if (on && e.isRecurring) "&on=" + e.startDate else "")
        /** a page by its id, which moving it does not change; `space`: '' for the user's own wiki */
        fun pageLink(space: String, id: String) = "/wiki/?" + (if (space.isEmpty()) "" else "space=" + encode(space) + "&") + "id=" + encode(id)
        private fun encode(s: String) = java.net.URLEncoder.encode(s, "UTF-8").replace("+", "%20").replace("*", "%2A").replace("_", "%5F")
    }
}

/** Text as Markdown that reads as exactly that text (a title in a link). */
fun plainInMarkdown(text: String) = text.replace(Regex("""([\\`*_\[\]<>#~|])"""), """\\$1""").replace('\n', ' ')
