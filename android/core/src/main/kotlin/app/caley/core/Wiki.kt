package app.caley.core

import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

/** A page in the list of pages: how deep it is, whether pages are below it, whether they show. */
data class Row(val node: TreeNode, val depth: Int, val hasBelow: Boolean, val open: Boolean)

/** Whether a wiki (as requests name it, [Space.param]) is an encrypted one: `e.` and the server's id, as the web's addresses have it. */
fun isSealed(space: String) = space.startsWith("e.")

private val SEALED_FILE = Regex("/wiki-api/media/[0-9A-Z]{26}/[0-9a-f]{32}\\.sealed")

/** Whether an address in a page is a file of an encrypted wiki, which is opened with its key. */
fun isSealedFile(url: String) = SEALED_FILE.containsMatchIn(url)

/** The encrypted wikis as something with the open vault reads and writes them (app/…/SealedWikis.kt). It throws as [Client] does. */
interface Sealed {
    suspend fun tree(space: String): Tree
    suspend fun page(space: String, id: String): Page
    suspend fun search(space: String, q: String): List<WikiHit>
    suspend fun add(space: String, parent: String?, title: String, body: String): Page
    /** null: as it was */
    suspend fun save(space: String, id: String, rev: Long, title: String?, body: String?): Page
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

/** The pages above one, the topmost first. */
fun Tree.above(id: String): List<TreeNode> {
    val byId = items.associateBy { it.id }
    return generateSequence(byId[id]?.parent) { byId[it]?.parent }.take(50).mapNotNull { byId[it] }.toList().reversed()
}

private val TEMPLATES = setOf("mail-templates", "email-templates", "e-mail-vorlagen", "mail-vorlagen")

/** The texts for mails: the pages below a top-level page of one of these addresses (the web's `wikiMailTemplates`). */
fun Tree.mailTemplates(): List<TreeNode> {
    val above = items.filter { it.parent == null && it.slug in TEMPLATES }.mapTo(HashSet()) { it.id }
    return items.filter { it.parent in above }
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
        fun eventLink(e: Event) = "/calendar/?uid=" + encode(e.uid) + (if (e.isRecurring) "&on=" + e.startDate else "")
        private fun encode(s: String) = java.net.URLEncoder.encode(s, "UTF-8").replace("+", "%20").replace("*", "%2A").replace("_", "%5F")
    }
}

/** Text as Markdown that reads as exactly that text (a title in a link). */
fun plainInMarkdown(text: String) = text.replace(Regex("""([\\`*_\[\]<>#~|])"""), """\\$1""").replace('\n', ' ')
