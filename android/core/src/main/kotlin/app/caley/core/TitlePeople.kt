package app.caley.core

import java.text.Normalizer
import java.util.Locale

/** Somebody a title seems to name: how the form offers them as a guest, and the word that names them. */
data class Named(val person: Attendee, val word: String, val contact: Contact? = null)

/**
 * The people of the contacts a title names ("Lunch with Joe", "Anruf Ann Miller"): by their whole name anywhere, by the
 * first or the last one where it is written as a name or comes after "with". While that word is being typed its
 * beginning is enough. Several of one name are all there, first who the user was in touch with last (`touched`: address
 * to day). Only who has an address, since a guest is one.
 */
fun peopleIn(title: String, contacts: List<Contact>, touched: Map<String, String> = emptyMap()): List<Named> {
    val words = wordsOf(title)
    if (words.isEmpty() || words.size > 40) return emptyList()
    val led = led(words)
    val found = contacts.asSequence().filter { !it.company && it.emails.any { e -> '@' in e.value } }.mapNotNull { c ->
        val names = wordsOf(c.name).map { it.plain }
        if (names.isEmpty()) return@mapNotNull null
        val whole = if (names.size > 1) words.windowed(names.size).firstOrNull { w -> w.map { it.plain } == names } else null
        val (word, rank) = when {
            whole != null -> whole.last() to 0
            else -> words.mapIndexedNotNull { i, w ->
                val asName = i in led || w.text.first().isUpperCase()
                val at = listOf(names.first(), names.last()).indexOf(w.plain)
                when {
                    // (short ones are words more often than names)
                    at >= 0 && asName && (w.plain.length > 2 || i in led) -> w to 1 + at + (if (i in led) 0 else 2)
                    i in led && i == words.lastIndex && title.endsWith(w.text) && w.plain.length > 1 && (names.first().startsWith(w.plain) || names.last().startsWith(w.plain)) -> w to 5
                    else -> null
                }
            }.minByOrNull { it.second } ?: return@mapNotNull null
        }
        val address = c.emails.map { it.value }.filter { '@' in it }.let { all -> all.maxByOrNull { touched[it.lowercase()].orEmpty() } ?: all.first() }
        Triple(Named(Attendee(c.name, address), word.text, c), rank, c.emails.maxOf { touched[it.value.lowercase()].orEmpty() })
    }.toList()
    // where the whole name stands, others of the same first name are not meant
    val sure = found.filter { it.second == 0 }.flatMap { wordsOf(it.first.person.cn).map { w -> w.plain } }.toSet()
    return found.filter { (n, rank) -> rank == 0 || wordsOf(n.word).none { it.plain in sure } }
        .sortedWith(compareBy<Triple<Named, Int, String>> { it.second }.thenByDescending { it.third }.thenBy { it.first.person.cn }).map { it.first }.distinctBy { it.person.email.lowercase() }
}

/** The names after "with" that no contact has: the addresses of the user's mail may know them. */
fun strangersIn(title: String, found: List<Named>): List<String> {
    val words = wordsOf(title)
    return led(words).map { words[it].text }.filter { w -> w.length > 2 && w.first().isUpperCase() && found.none { it.word == w || wordsOf(it.person.cn).any { n -> n.plain == plain(w) } } }.take(3)
}

/** An address from mail (`Joe Miller <joe@…>`) that a word of a title names. */
fun namedBy(word: String, address: String): Named? {
    val name = MailAddress.name(address); val bare = MailAddress.bare(address) ?: return null
    return if ('@' !in name && wordsOf(name).any { it.plain == plain(word) }) Named(Attendee(name, bare), word) else null
}

/** Where earlier events of this title were, the most often first; `title` is one without its time. */
fun placesOf(title: String, events: List<Event>): List<String> {
    val words = wordsOf(title).map { it.plain }.filter { it.length > 2 }
    if (words.isEmpty()) return emptyList()
    return events.filter { e -> e.location.isNotBlank() && !e.location.startsWith("http") && wordsOf(e.summary).map { it.plain }.let { it.containsAll(words) || (it.isNotEmpty() && words.containsAll(it)) } }
        .groupBy { it.location.trim() }.entries.sortedWith(compareByDescending<Map.Entry<String, List<Event>>> { it.value.size }.thenByDescending { e -> e.value.maxOf { it.dtstart } }).map { it.key }.take(3)
}

private class Word(val text: String, val plain: String)
private val WORD = Regex("[\\p{L}\\p{M}][\\p{L}\\p{M}\\p{N}]*(?:-[\\p{L}\\p{M}]+)*")
private val MARKS = Regex("\\p{M}+")
private fun plain(text: String) = MARKS.replace(Normalizer.normalize(text, Normalizer.Form.NFD), "").lowercase(Locale.ROOT)
private fun wordsOf(text: String) = WORD.findAll(text.replace(Regex("['’]s\\b"), "")).map { Word(it.value, plain(it.value)) }.toList()

private val WITH = setOf("with", "mit", "w")
private val MORE = setOf("and", "und", "plus")

/** the words after "with", and after an "and" that follows them: up to two of a name each */
private fun led(words: List<Word>): Set<Int> = buildSet {
    var n = 0
    words.forEachIndexed { i, w ->
        when {
            w.plain in WITH -> n = 2
            w.plain in MORE && i - 1 in this -> n = 2
            n > 0 -> { add(i); n-- }
        }
    }
}
