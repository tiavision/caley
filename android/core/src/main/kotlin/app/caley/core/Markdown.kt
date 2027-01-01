package app.caley.core

import org.commonmark.Extension
import org.commonmark.ext.autolink.AutolinkExtension
import org.commonmark.ext.gfm.strikethrough.Strikethrough
import org.commonmark.ext.gfm.strikethrough.StrikethroughExtension
import org.commonmark.ext.gfm.tables.TableBlock
import org.commonmark.ext.gfm.tables.TableCell
import org.commonmark.ext.gfm.tables.TableRow
import org.commonmark.ext.gfm.tables.TablesExtension
import org.commonmark.ext.task.list.items.TaskListItemMarker
import org.commonmark.ext.task.list.items.TaskListItemsExtension
import org.commonmark.node.*
import org.commonmark.parser.Parser

/** Markdown as Caley writes it: wiki pages, notes, the text of mails. */
object Markdown {
    private val extensions: List<Extension> = listOf(TablesExtension.create(), StrikethroughExtension.create(), TaskListItemsExtension.create(), AutolinkExtension.create())
    private val parser = Parser.builder().extensions(extensions).build()

    fun parse(source: String): Node = parser.parse(source)

    fun children(n: Node): List<Node> = generateSequence(n.firstChild) { it.next }.toList()

    /** `code` between two dollar signs in a line ($`a^2`$, as on the web: wikiFormulas), without them. */
    class InlineFormula(val text: String) : CustomNode()

    /** A page's text, with the formulas in its lines as [InlineFormula]s. */
    fun parsePage(source: String): Node = parse(source).also(::markFormulas)

    private fun markFormulas(n: Node) {
        for (c in children(n)) {
            val before = c.previous as? Text
            val after = c.next as? Text
            if (c !is Code || before?.literal?.endsWith('$') != true || after?.literal?.startsWith('$') != true) { markFormulas(c); continue }
            c.insertBefore(InlineFormula(c.literal))
            c.unlink()
            for ((text, literal) in listOf(before to before.literal.dropLast(1), after to after.literal.drop(1))) if (literal.isEmpty()) text.unlink() else text.literal = literal
        }
    }

    fun isFormula(n: FencedCodeBlock) = language(n) == "math"
    fun language(n: FencedCodeBlock) = n.info.orEmpty().trim().substringBefore(' ').lowercase()

    /** The formulas of a page ([parsePage]), each once. */
    fun formulas(n: Node): List<FormulaText> = buildSet {
        fun walk(n: Node) {
            if (n is InlineFormula) add(FormulaText(n.text, false)) else if (n is FencedCodeBlock && isFormula(n)) add(FormulaText(n.literal.trimEnd('\n'), true))
            children(n).forEach(::walk)
        }
        walk(n)
    }.toList()

    private val SIZED = Regex("([\\s\\S]*)\\|([1-9]\\d{0,3})(?:x\\d{1,4})?")
    /** A picture's description and how wide it is shown, a number after it as Obsidian writes it (`![Beach|300](…)`); the web's `wikiImageSize`. */
    fun picture(alt: String): Pair<String, Int?> = SIZED.matchEntire(alt)?.let { it.groupValues[1] to it.groupValues[2].toInt() } ?: (alt to null)

    /** what a node says, without its formatting */
    fun plain(n: Node): String = when (n) {
        is Text -> n.literal
        is Code -> n.literal
        is InlineFormula -> n.text
        is SoftLineBreak -> " "
        is HardLineBreak -> "\n"
        is FencedCodeBlock -> n.literal
        is IndentedCodeBlock -> n.literal
        is HtmlInline -> n.literal
        is HtmlBlock -> n.literal
        else -> children(n).joinToString("") { plain(it) }
    }

    /** Ticks or unticks the `index`th checkbox of a page, and changes nothing else. */
    fun tick(source: String, index: Int, done: Boolean): String? {
        // (found by the line the parser says the item is on, so a `[ ]` in a code block does not count)
        val withLines = Parser.builder().extensions(extensions).includeSourceSpans(org.commonmark.parser.IncludeSourceSpans.BLOCKS).build().parse(source)
        val items = mutableListOf<Int>()
        fun walk(n: Node) {
            if (n is TaskListItemMarker) (n.parent as? ListItem)?.sourceSpans?.firstOrNull()?.let { items += it.lineIndex }
            children(n).forEach(::walk)
        }
        walk(withLines)
        val line = items.getOrNull(index) ?: return null
        // each line with its own ending kept
        val lines = Regex("[^\n]*\n|[^\n]+$").findAll(source).map { it.value }.toMutableList()
        val at = Regex("""^((?:\s|>)*(?:[-*+]|\d{1,9}[.)])\s+)\[[ xX]]""")
        val old = lines.getOrNull(line) ?: return null
        if (!at.containsMatchIn(old)) return null
        lines[line] = at.replace(old) { "${it.groupValues[1]}[${if (done) "x" else " "}]" }
        return lines.joinToString("")
    }

    // ── What a mail is sent as (the web's src/lib/mail-format.ts) ────────────

    data class MailBody(val text: String, val html: String, /** nothing in it needs the HTML */ val plain: Boolean)

    fun mail(source: String): MailBody {
        val doc = parse(source)
        return MailBody(textBlocks(children(doc)), htmlBlocks(children(doc)), isPlain(doc))
    }

    /** a picture that is a part of the mail, by its content id: put in on the web (src/lib/mail-pictures.ts), kept here in a draft */
    private fun isPart(n: Image) = n.destination.startsWith("cid:")

    private fun target(url: String) = url.takeIf { LinkText.isAddress(it) }
    private fun bare(n: Link): Boolean {
        val to = target(n.destination) ?: return true
        val says = plain(n)
        return says == to || "mailto:$says" == to || "tel:$says" == to || to.replace(Regex("^https?://"), "").trimEnd('/') == says
    }

    /** a link that every mail program makes of the bare text: `example.com` alone is a link only in some */
    private fun says(n: Link) = target(n.destination).let { it == null || plain(n) == it || "mailto:${plain(n)}" == it }

    private fun isPlain(n: Node): Boolean = when (n) {
        is Document, is Paragraph, is BlockQuote -> children(n).all { isPlain(it) }
        is Text, is SoftLineBreak, is HardLineBreak -> true
        is Link -> says(n)
        else -> false
    }

    private fun textInline(n: Node): String = when (n) {
        is Link -> children(n).joinToString("") { textInline(it) }.let { if (it.isBlank()) target(n.destination).orEmpty() else if (bare(n)) it else "$it (${target(n.destination)!!.replace(Regex("^(mailto|tel):"), "")})" }
        is Image -> if (isPart(n)) "[${picture(plain(n)).first.ifBlank { "Picture" }}]" else plain(n)
        is SoftLineBreak -> "\n"
        is TaskListItemMarker -> ""
        else -> if (n.firstChild != null) children(n).joinToString("") { textInline(it) } else plain(n)
    }

    private fun marker(item: Node): TaskListItemMarker? = item.firstChild as? TaskListItemMarker ?: item.firstChild?.firstChild as? TaskListItemMarker

    private fun textBlock(n: Node): String = when (n) {
        is ListBlock -> children(n).mapIndexed { i, item ->
            val task = marker(item)
            val mark = when {
                n is OrderedList -> "${(n.markerStartNumber ?: 1) + i}. "
                task != null -> if (task.isChecked) "[x] " else "[ ] "
                else -> "- "
            }
            mark + textBlocks(children(item).filter { it !is TaskListItemMarker }, "\n").replace(Regex("\n(?=[^\n])"), "\n" + " ".repeat(mark.length))
        }.joinToString("\n")
        is BlockQuote -> textBlocks(children(n)).lines().joinToString("\n") { if (it.isEmpty()) ">" else "> $it" }
        is TableBlock -> children(n).flatMap { children(it) }.joinToString("\n") { row -> children(row).joinToString(" | ") { textInline(it).replace('\n', ' ') } }
        is ThematicBreak -> "---"
        is FencedCodeBlock -> n.literal.trimEnd('\n')
        is IndentedCodeBlock -> n.literal.trimEnd('\n')
        else -> textInline(n)
    }

    private fun textBlocks(list: List<Node>, between: String = "\n\n") = list.map { textBlock(it) }.filter { it.isNotBlank() }.joinToString(between)

    private const val QUOTE = "margin:0 0 1em;padding:0 0 0 0.8em;border-left:2px solid #999"
    private const val CELL = "border:1px solid #999;padding:4px 8px;vertical-align:top"
    private const val MONO = "font-family:ui-monospace,Menlo,Consolas,monospace"

    private fun inner(n: Node) = children(n).joinToString("") { htmlInline(it) }

    private fun htmlInline(n: Node): String = when (n) {
        is HardLineBreak -> "<br>\n"
        // (a line's end is one: the app's text field shows it so, and a mail without HTML keeps it)
        is SoftLineBreak -> "<br>\n"
        is StrongEmphasis -> "<strong>${inner(n)}</strong>"
        is Emphasis -> "<em>${inner(n)}</em>"
        is Strikethrough -> "<del>${inner(n)}</del>"
        is Code -> "<code style=\"$MONO\">${Html.escape(n.literal)}</code>"
        is Link -> target(n.destination)?.let { "<a href=\"${Html.escape(it)}\">${inner(n).ifBlank { Html.escape(it) }}</a>" } ?: inner(n)
        is Image -> if (!isPart(n)) Html.escape(plain(n)) else picture(plain(n)).let { (alt, width) ->
            "<img src=\"${Html.escape(n.destination)}\" alt=\"${Html.escape(alt)}\"${width?.let { " width=\"$it\"" }.orEmpty()} style=\"max-width:100%;height:auto\">"
        }
        is TaskListItemMarker -> ""
        else -> if (n.firstChild != null) inner(n) else Html.escape(plain(n))
    }

    private fun htmlBlock(n: Node, tight: Boolean = false): String = when (n) {
        is Heading -> "<h${n.level} style=\"margin:0 0 0.5em\">${inner(n)}</h${n.level}>"
        is ListBlock -> {
            val tag = if (n is OrderedList) "ol" else "ul"
            val start = (n as? OrderedList)?.markerStartNumber?.takeIf { it != 1 }?.let { " start=\"$it\"" }.orEmpty()
            val items = children(n).joinToString("") { item ->
                val task = marker(item)
                "<li${if (task != null) " style=\"list-style:none\"" else ""}>${task?.let { if (it.isChecked) "☑ " else "☐ " }.orEmpty()}" +
                    children(item).filter { it !is TaskListItemMarker }.joinToString("") { htmlBlock(it, n.isTight) } + "</li>"
            }
            "<$tag$start style=\"margin:0${if (tight) "" else " 0 1em"};padding-left:2em\">$items</$tag>"
        }
        is BlockQuote -> "<blockquote style=\"$QUOTE\">${htmlBlocks(children(n))}</blockquote>"
        is FencedCodeBlock -> "<pre style=\"margin:0 0 1em;white-space:pre-wrap;$MONO\">${Html.escape(n.literal.trimEnd('\n'))}</pre>"
        is IndentedCodeBlock -> "<pre style=\"margin:0 0 1em;white-space:pre-wrap;$MONO\">${Html.escape(n.literal.trimEnd('\n'))}</pre>"
        is ThematicBreak -> "<hr>"
        is TableBlock -> "<table style=\"border-collapse:collapse;margin:0 0 1em\">" + children(n).flatMap { children(it) }.filterIsInstance<TableRow>().joinToString("") { row ->
            "<tr>" + children(row).filterIsInstance<TableCell>().joinToString("") { c ->
                val tag = if (c.isHeader) "th" else "td"
                "<$tag style=\"$CELL;text-align:${c.alignment?.name?.lowercase() ?: "left"}\">${inner(c)}</$tag>"
            } + "</tr>"
        } + "</table>"
        is Paragraph -> if (tight) inner(n) else "<p style=\"margin:0 0 1em\">${inner(n)}</p>"
        else -> htmlInline(n)
    }

    private fun htmlBlocks(list: List<Node>) = list.joinToString("\n") { htmlBlock(it) }

    /** `source` with the lines of its paragraphs ending as `change` has them */
    private fun lineEnds(source: String, change: (String) -> String): String {
        val doc = Parser.builder().extensions(extensions).includeSourceSpans(org.commonmark.parser.IncludeSourceSpans.BLOCKS).build().parse(source)
        val ends = HashSet<Int>()
        fun walk(n: Node) { if (n is Paragraph) n.sourceSpans.dropLast(1).forEach { ends += it.lineIndex } else children(n).forEach(::walk) }
        walk(doc)
        return if (ends.isEmpty()) source else source.lines().mapIndexed { i, line -> if (i in ends) change(line) else line }.joinToString("\n")
    }

    private val HARD = Regex("""(?<!\\)(?:\\\\)*\\$""")

    /** Lines that end where they end, for the web, where a bare line end is a space. */
    fun hardLines(source: String) = lineEnds(source) { if (HARD.containsMatchIn(it) || it.endsWith("  ")) it else "$it\\" }

    /** The same for the app's text field, without the signs for it. */
    fun bareLines(source: String) = lineEnds(source) { if (HARD.containsMatchIn(it)) it.dropLast(1) else it }

    /** Plain text as the Markdown that reads as exactly that text. */
    fun ofText(text: String): String {
        val blocks = mutableListOf<String>()
        var run = mutableListOf<String>()
        var quoted = false
        fun end() {
            if (quoted) blocks += ofText(run.joinToString("\n") { it.replace(Regex("^> ?"), "") }).lines().joinToString("\n") { if (it.isEmpty()) ">" else "> $it" }
            else blocks += run.joinToString("\n").split(Regex("\n[ \t]*\n\\s*")).map { it.trim() }.filter { it.isNotEmpty() }
                .map { p -> p.lines().joinToString("\\\n") { line -> plainLine(line.trim()) } }
            run = mutableListOf()
        }
        for (line in text.replace("\r\n", "\n").replace('\r', '\n').trim().lines()) {
            if (line.startsWith(">") != quoted) { end(); quoted = !quoted }
            run += line
        }
        end()
        return blocks.filter { it.isNotEmpty() }.joinToString("\n\n")
    }

    private fun plainLine(line: String): String {
        val text = plainInMarkdown(line)
        // what would begin a list, a heading's underline or a rule at a line's start
        return text.replace(Regex("^([-+=])"), "\\\\$1").replace(Regex("^(\\d{1,9})([.)])(?=\\s|$)"), "$1\\\\$2")
    }

    fun textAsHtml(text: String): String {
        val out = StringBuilder()
        val lines = text.trimStart('\n').lines()
        var i = 0
        while (i < lines.size) {
            val quoted = lines[i].startsWith(">")
            var j = i
            while (j < lines.size && lines[j].startsWith(">") == quoted) j++
            val run = lines.subList(i, j)
            out.append(
                if (quoted) "<blockquote type=\"cite\" style=\"$QUOTE\">${textAsHtml(run.joinToString("\n") { it.replace(Regex("^> ?"), "") })}</blockquote>"
                else run.joinToString("<br>\n") { Html.escape(it) },
            )
            i = j
        }
        return out.toString()
    }
}
