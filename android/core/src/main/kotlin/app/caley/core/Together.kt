package app.caley.core

import kotlinx.serialization.Serializable

/** A change of a text: `insert` in place of what is between `from` and `to` (places in the text before it). */
@Serializable data class TextChange(val from: Int, val to: Int, val insert: String) {
    val by get() = insert.length - (to - from)
}

/** The one change that makes `b` of `a`, or null when they are the same. */
fun changed(a: String, b: String): TextChange? {
    if (a == b) return null
    var head = a.commonPrefixWith(b).length
    val most = minOf(a.length, b.length) - head
    var foot = 0
    while (foot < most && a[a.length - 1 - foot] == b[b.length - 1 - foot]) foot++
    // (no letter of two halves is cut)
    if (head > 0 && a[head - 1].isHighSurrogate()) head--
    if (foot > 0 && a[a.length - foot].isLowSurrogate()) foot--
    return TextChange(head, a.length - foot, b.substring(head, b.length - foot))
}

/** The text after these changes, which are in order and do not overlap. */
fun String.with(changes: List<TextChange>): String {
    if (changes.isEmpty()) return this
    val out = StringBuilder(length + changes.sumOf { it.insert.length })
    var at = 0
    for (c in changes) { out.append(this, at, c.from).append(c.insert); at = c.to }
    return out.append(this, at, length).toString()
}

/**
 * The others' changes of a text as changes of what it became by `mine`: nothing either wrote is lost, what both took away
 * is taken away once, and what both put at the same place stands there one after the other, theirs first.
 */
fun List<TextChange>.over(mine: TextChange): List<TextChange> = flatMap { c ->
    val end = mine.from + mine.insert.length
    when {
        c.to < mine.from || c.to == mine.from && (c.from < c.to || c.from == mine.from) -> listOf(c)
        c.from >= mine.to -> listOf(TextChange(c.from + mine.by, c.to + mine.by, c.insert))
        else -> {
            val after = maxOf(c.to, mine.to) + mine.by
            if (c.from < mine.from) listOfNotNull(TextChange(c.from, mine.from, c.insert), TextChange(end, after, "").takeIf { after > end })
            else listOfNotNull(TextChange(end, after, c.insert).takeIf { after > end || c.insert.isNotEmpty() })
        }
    }
}

/** Where the place `at` is after these changes: before what was put in there. */
fun List<TextChange>.move(at: Int): Int {
    var by = 0
    for (c in this) {
        if (c.from >= at) break
        if (c.to > at) return c.from + by + c.insert.length
        by += c.by
    }
    return at + by
}

/**
 * The app's side of a text that others write in too. The other side (frontend/app-vault/src/live.ts) has the shared text;
 * both change at any time. A change of the others has a number, and an edit made here names the last one it stands on: one
 * from before a change is let go there, since this side puts the change into its text and sends that.
 */
class SharedText(title: String, body: String) {
    var title = title; private set
    var body = body; private set

    /** the last edit handed over, and the last change of the others that is in the text */
    var no = 0; private set
    var seen = 0; private set

    /** what was typed here, each with the number of the edit it first went out with */
    private var mine = emptyList<Pair<Int, TextChange>>()

    /** Whether there is something to hand over. */
    var waits = false; private set

    /** Typed here: how the text changed, if it did. */
    fun type(title: String, body: String): TextChange? {
        val change = changed(this.body, body)
        if (change == null && title == this.title) return null
        if (change != null) mine += no + 1 to change
        this.title = title
        this.body = body
        waits = true
        return change
    }

    /** The text goes out as it is: the number it goes with. */
    fun hand(): Int { if (waits) { no++; waits = false }; return no }

    /**
     * What others did: change `n` of the text `from`, which had this side's edits up to `no`. Gives back what of it is done to the text here.
     */
    fun take(n: Int, no: Int, from: Pair<String, String>, title: String, changes: List<TextChange>): List<TextChange> {
        val typed = mine.filter { it.first > no }.map { it.second }.takeIf { it.fold(from.second) { t, c -> t.with(listOf(c)) } == body } ?: listOfNotNull(changed(from.second, body))
        val here = typed.fold(changes) { all, c -> all.over(c) }
        val shared = from.second.with(changes)
        body = body.with(here)
        if (this.title == from.first) this.title = title
        seen = n
        mine = emptyList()
        waits = body != shared || this.title != title
        changed(shared, body)?.let { mine = listOf(this.no + 1 to it) }
        return here
    }

    /** Another connection, which counts anew. */
    fun again() { no = 0; seen = 0; mine = emptyList(); waits = false }
}
