package app.caley.core

/**
 * The links in a text that is written as Markdown (`[words](address)`), shown while writing as their words alone. What an
 * edit does to a link's hidden signs is what it would do to a link without them: no half of one is ever left in the text.
 */
object LinkText {
    /** A link of the text: `[` at `start`, its words up to `wordsEnd`, `end` behind its `)`. */
    data class Link(val start: Int, val wordsEnd: Int, val end: Int, val source: String, val url: String) {
        val wordsStart get() = start + 1
        val words get() = source.replace(ESCAPED, "$1")
    }
    data class Edit(val text: String, val cursor: Int)

    private const val SIGNS = """!-/:-@\[-`{-~"""
    private val ESCAPED = Regex("""\\([$SIGNS])""")
    private const val TARGET = """[^\s()<>]*(?:\([^\s()<>]*\)[^\s()<>]*)*"""
    private val LINK = Regex("""(?<![\\!])\[((?:\\[$SIGNS]|\\(?![$SIGNS\n])|[^\[\]\\\n])++)]\(<?((?:https?://|mailto:|tel:)$TARGET)>?\)""", RegexOption.IGNORE_CASE)
    private val BARE = Regex("""https?://[^\s<>\[\]]+""", RegexOption.IGNORE_CASE)
    private val ADDRESS = Regex("""^(?:https?://[^\s/?#]\S*|mailto:\S+|tel:\S+)$""", RegexOption.IGNORE_CASE)

    fun find(text: String): List<Link> = if ("](" !in text) emptyList() else LINK.findAll(text).map { m ->
        Link(m.range.first, m.groups[1]!!.range.last + 1, m.range.last + 1, m.groupValues[1], m.groupValues[2])
    }.toList()

    /** the link the cursor is in or at, or that the selection lies in */
    fun at(text: String, from: Int, to: Int) = find(text).let { all -> all.firstOrNull { from > it.start && to < it.end } ?: all.firstOrNull { from >= it.start && to <= it.end } }

    fun isAddress(s: String) = ADDRESS.matches(s)

    /** What was typed as a link's address, whole: `example.com` and `a@b.example` get what is missing. null: none. */
    fun address(typed: String): String? {
        val s = typed.trim().removeSurrounding("<", ">")
        return when {
            isAddress(s) -> s
            s.isEmpty() || s.any { it.isWhitespace() } || Regex("^[a-z][a-z0-9+.-]*:(?!\\d)", RegexOption.IGNORE_CASE).containsMatchIn(s) -> null
            '@' in s && '/' !in s -> MailAddress.bare(s)?.let { "mailto:$it" }
            Regex("""^[^\s/?#.@:]+(?:\.[^\s/?#.@:]+)+(?::\d+)?(?:[/?#]\S*)?$""").matches(s) || s.startsWith("localhost") -> "https://$s"
            else -> null
        }
    }

    /** A link as it stands in the text; without words it says its address. `source`: words that are Markdown already. */
    fun markdown(words: String, url: String, source: String? = null): String {
        var to = url.replace("\\", "%5C").replace("<", "%3C").replace(">", "%3E").replace(" ", "%20")
        if (!Regex(TARGET).matches(to)) to = to.replace("(", "%28").replace(")", "%29")
        val says = words.replace(Regex("\\s+"), " ").trim().ifEmpty { url.replace(Regex("^(mailto|tel):", RegexOption.IGNORE_CASE), "") }
        return "[${source?.takeIf { s -> s.none { it in "[]\n\\" } } ?: plainInMarkdown(says)}]($to)"
    }

    /** the words' characters as they stand in the text, an escaped one with its `\` */
    private fun units(l: Link): List<IntRange> = buildList {
        var i = 0
        while (i < l.source.length) {
            val n = if (ESCAPED.matchesAt(l.source, i)) 2 else 1
            add(l.wordsStart + i until l.wordsStart + i + n)
            i += n
        }
    }

    /** The text as it is shown, and where each place of the one is in the other. */
    class Shown(val text: String, val links: List<IntRange>, private val shown: IntArray, private val source: IntArray) {
        fun toShown(at: Int) = shown[at.coerceIn(0, shown.size - 1)]
        /** (at a link's edge: outside of it, so that what is written there is no part of it) */
        fun toSource(at: Int) = source[at.coerceIn(0, source.size - 1)]
    }

    fun shown(text: String): Shown {
        val out = StringBuilder()
        val shown = IntArray(text.length + 1)
        val source = ArrayList<Int>(text.length + 1)
        val ranges = mutableListOf<IntRange>()
        var i = 0
        fun plain(until: Int) {
            val from = i
            while (i < until) { shown[i] = out.length; source += i; out.append(text[i]); i++ }
            for (m in BARE.findAll(text.substring(from, until))) m.value.trimEnd('.', ',', ';', ':', '!', '?', ')', '\'', '"', '*', '_').length.let { n -> val at = shown[from + m.range.first]; ranges += at until at + n }
        }
        for (l in find(text)) {
            plain(l.start)
            val first = out.length
            shown[i++] = first
            for (u in units(l)) {
                source += if (out.length == first) l.start else u.first
                for (k in u) shown[k] = out.length
                out.append(text[u.last])
            }
            for (k in l.wordsEnd until l.end) shown[k] = out.length
            i = l.end
            ranges += first until out.length
        }
        plain(text.length)
        shown[text.length] = out.length
        source += text.length
        return Shown(out.toString(), ranges, shown, source.toIntArray())
    }

    /** A place for the cursor that is not among a link's hidden signs, on its way there from `before`. */
    fun place(text: String, at: Int, before: Int): Int {
        val l = find(text).firstOrNull { at > it.wordsEnd && at < it.end } ?: return at
        return if (before >= l.end) units(l).last().first else l.end
    }

    /**
     * What an edit comes to: from `old`, `from`–`to` of it selected, to `new` with the cursor at `cursor`. null: as it is.
     * An address pasted over words makes them a link.
     */
    fun edited(old: String, from: Int, to: Int, new: String, cursor: Int): Edit? {
        if (old == new) return null
        val most = minOf(old.length, new.length)
        var tail = 0
        while (tail < minOf(most, new.length - cursor) && old[old.length - 1 - tail] == new[new.length - 1 - tail]) tail++
        var a = 0
        while (a < most - tail && old[a] == new[a]) a++
        val b = old.length - tail
        val put = new.substring(a, new.length - tail)
        val links = find(old)
        pasted(old, from, to, put, a, b, links)?.let { return it }

        val cut = links.filter { it.start < b && it.end > a && !(a <= it.start && b >= it.end) }
        if (b == a || cut.isEmpty()) return null
        val out = StringBuilder(old.substring(0, minOf(a, cut.first().start)))
        var at = -1
        fun put() { out.append(put); at = out.length }
        fun link(words: String, l: Link) { if (words.isNotEmpty()) out.append('[').append(words).append(old, l.wordsEnd, l.end) }
        if (cut.first().start >= a) put()
        for (l in cut) {
            val all = units(l)
            val left = all.filter { it.last < a || it.first >= b }.let { u ->
                // (only its signs were met: a character is deleted all the same, as the user sees it)
                if (u.size < all.size) u else if (a >= l.wordsEnd) u.dropLast(1) else if (b <= l.wordsStart) u.drop(1) else u
            }
            fun words(part: List<IntRange>) = part.joinToString("") { old.substring(it.first, it.last + 1) }
            val (before, after) = left.partition { it.last < a }
            if (l.start >= a) { link(words(after), l); continue }
            if (left.isEmpty()) { put(); continue }
            val start = out.length
            link(words(before) + put + words(after), l)
            at = if (after.isEmpty() && put.isEmpty()) out.length else start + 1 + words(before).length + put.length
        }
        out.append(old, maxOf(b, cut.last().end), old.length)
        return Edit(out.toString(), at)
    }

    private fun pasted(old: String, from: Int, to: Int, put: String, a: Int, b: Int, links: List<Link>): Edit? {
        // (the start or end of what was selected may be the same as the address's)
        val url = if (from < to && a >= from && b <= to) old.substring(from, a) + put + old.substring(b, to) else put
        if (!isAddress(url.trim()) || links.any { it.start < maxOf(b, to) && it.end > minOf(a, from) }) return null
        val said = old.substring(from, to)
        val link = when {
            from < to && a >= from && b <= to && said.isNotBlank() && said.none { it in "[]\n" } && !isAddress(said.trim()) -> markdown(said, url.trim(), said)
            // an address with signs that Markdown would read
            put.length > 8 && put.any { it in "*_~`\\" } && old.getOrNull(a - 1).let { it == null || it.isWhitespace() } -> return Edit(old.substring(0, a) + markdown("", put.trim()) + old.substring(b), a + markdown("", put.trim()).length)
            else -> return null
        }
        return Edit(old.substring(0, from) + link + old.substring(to), from + link.length)
    }
}
