package app.caley.core

/** Large attachments as links, by the web's rules (frontend/src/lib/storage.ts): what a mail holds, and the links in its text. */
object Links {
    private const val MB = 1024L * 1024

    /** how much a mail's attachments may have in all: they are sent as base64, in an encrypted mail twice */
    fun most(encrypt: Boolean) = (if (encrypt) 18 else 25) * MB
    /** from how much on links are offered: many mail servers take less than Caley sends */
    const val OFFER = 5 * MB

    /** The files to send as links so that what is left is no longer large: the largest first. */
    fun <T> toLink(files: List<T>, size: (T) -> Long): List<T> {
        var left = files.sumOf(size)
        return files.sortedByDescending(size).takeWhile { f -> (left > OFFER).also { left -= size(f) } }
    }

    /** A file's link in a mail's text; `note` its size and until when it is there. */
    fun markdown(f: SharedFile, note: String) = "[${plainInMarkdown(f.name)}](${f.url}) ($note)"

    fun isIn(text: String, f: SharedFile) = f.url in text

    /** The text without a file's link and the note behind it. */
    fun without(text: String, f: SharedFile, note: String): String {
        val url = Regex.escape(f.url)
        return text.replace(Regex("(\\[(?:\\\\.|[^\\]\\\\])*\\]\\(<?$url>?\\)|<?$url>?)(${Regex.escape(" ($note)")})?"), "").replace(Regex("\n{3,}"), "\n\n").trimStart('\n')
    }

    /** The text once a link lasts longer or shorter. */
    fun changed(text: String, f: SharedFile, before: String, now: String) = text.replace("(${f.url}) ($before)", "(${f.url}) ($now)")
}
