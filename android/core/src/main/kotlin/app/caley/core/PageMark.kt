package app.caley.core

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import java.text.Normalizer

/**
 * What stands beside a wiki page: the emoji its title begins with, else an icon for what the title is about, else the
 * title's first letter. [title] is the title without that emoji. Worked out here, so nothing of an encrypted wiki leaves
 * the phone for it.
 */
data class PageMark(val emoji: String?, val icon: Icon?, val letter: String?, val title: String) {
    /** lucide's name of an icon, and its drawing (24 by 24, strokes) */
    data class Icon(val name: String, val path: String)

    companion object {
        /** The web's rule (`pageMark`, frontend/src/lib/page-icons.ts, where the words are explained): change both. */
        fun of(text: String): PageMark {
            val title = text.trim()
            val emoji = EMOJI.find(title)?.value
            if (emoji != null) return PageMark(emoji, null, null, title.drop(emoji.length).trim().ifEmpty { title })
            val plain = Normalizer.normalize(title, Normalizer.Form.NFC)
            var best = Subjects.icons.size
            for (word in plain.lowercase().split(NO_LETTERS)) {
                if (word.isEmpty()) continue
                best = minOf(best, Subjects.exact[word] ?: best)
                for ((w, i) in Subjects.starts) if (i < best && word.startsWith(w)) best = i
                for ((w, i) in Subjects.ends) if (i < best && word.endsWith(w)) best = i
            }
            val icon = Subjects.icons.getOrNull(best)
            val letter = if (icon == null) LETTER.find(plain)?.value?.uppercase() else null
            return PageMark(null, icon, letter, title)
        }

        private val NO_LETTERS = Regex("""[^\p{L}]+""")
        private val LETTER = Regex("""[\p{L}\p{N}]""")
        private const val PICTURE = """(?:[\x{1F000}-\x{1F1E5}\x{1F200}-\x{1FAFF}\u231A\u231B\u23E9-\u23EC\u23F0\u23F3\u25FD\u25FE\u2614\u2615\u2648-\u2653\u267F\u2693\u26A1\u26AA\u26AB\u26BD\u26BE\u26C4\u26C5\u26CE\u26D4\u26EA\u26F2\u26F3\u26F5\u26FA\u26FD\u2705\u270A\u270B\u2728\u274C\u274E\u2753-\u2755\u2757\u2795-\u2797\u27B0\u27BF\u2B1B\u2B1C\u2B50\u2B55]|[\u2190-\u2BFF\u203C\u2049\u2122\u2139\u3030\u303D\u3297\u3299\u00A9\u00AE]\uFE0F)\uFE0F?[\x{1F3FB}-\x{1F3FF}]?[\x{E0020}-\x{E007F}]*"""
        private val EMOJI = Regex("""^(?:[\x{1F1E6}-\x{1F1FF}]{2}|[0-9#*]\uFE0F?\u20E3|$PICTURE(?:\u200D(?:$PICTURE|[\u2190-\u2BFF]))*)""")
    }

    /** page-icons.json: made by `npm run build:app-icons` in frontend/ from the web's own. */
    private object Subjects {
        @Serializable private data class Subject(val icon: String, val words: String, val path: String)

        val icons: List<Icon>
        val exact = HashMap<String, Int>()
        val starts = mutableListOf<Pair<String, Int>>()
        val ends = mutableListOf<Pair<String, Int>>()

        init {
            val all = Json.decodeFromString<List<Subject>>(PageMark::class.java.getResource("/page-icons.json")!!.readText())
            icons = all.map { Icon(it.icon, it.path) }
            all.forEachIndexed { i, s ->
                for (w in s.words.split(' ')) if (w.startsWith('*')) ends += w.drop(1) to i else if (w.endsWith('*')) starts += w.dropLast(1) to i else exact[w] = i
            }
        }
    }
}
