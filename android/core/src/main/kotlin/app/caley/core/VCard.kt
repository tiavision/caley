package app.caley.core

import java.nio.ByteBuffer
import java.nio.charset.Charset

/** What a file from another app holds that Caley takes in: events or people. */
enum class FileKind {
    EVENTS, PEOPLE;

    companion object {
        /** By its type, else its name, else how it begins; null for any other file. */
        fun of(type: String?, name: String, start: String = ""): FileKind? = byType(type) ?: when (name.trim().substringAfterLast('.', "").lowercase()) {
            "ics", "ical", "ifb", "icalendar", "vcs" -> EVENTS
            "vcf", "vcard" -> PEOPLE
            else -> start.trimStart('\uFEFF', ' ', '\t', '\r', '\n').let { if (it.startsWith("BEGIN:VCALENDAR", true)) EVENTS else if (it.startsWith("BEGIN:VCARD", true)) PEOPLE else null }
        }

        private fun byType(type: String?) = when (type?.substringBefore(';')?.trim()?.lowercase()) {
            "text/calendar", "text/x-vcalendar", "application/ics" -> EVENTS
            "text/vcard", "text/x-vcard", "text/directory" -> PEOPLE
            else -> null
        }
    }
}

/** A file's text: UTF-8, or from a program older than that. */
fun readText(bytes: ByteArray): String = runCatching { Charsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes)).toString() }.getOrElse { bytes.toString(Charsets.ISO_8859_1) }.removePrefix("\uFEFF")

/**
 * The people of a vCard file, as the web's contact form takes them (its src/lib/launch.ts had the same rules): names,
 * addresses, numbers, no photos. Reads 2.1 too, which phones still write: bare types (`TEL;CELL:`) and quoted-printable.
 */
object VCard {
    const val MOST = 500

    fun read(bytes: ByteArray): List<Contact> {
        val text = readText(bytes)
        val out = mutableListOf<Contact>()
        var card: MutableList<Line>? = null
        for (line in lines(text)) when {
            line.name == "BEGIN" && line.value.trim().equals("VCARD", true) -> card = mutableListOf()
            line.name == "END" && line.value.trim().equals("VCARD", true) -> { card?.let(::contact)?.let { out += it }; card = null; if (out.size == MOST) return out }
            else -> card?.add(line)
        }
        return out
    }

    private class Line(val group: String, val name: String, val params: List<String>, val value: String) {
        val types = params.flatMap { p -> if ('=' !in p) listOf(p) else if (p.startsWith("TYPE=", true)) p.substring(5).trim('"').split(',') else emptyList() }.map { it.trim(' ', '"').lowercase() }
    }

    private fun lines(text: String): List<Line> {
        val rows = text.replace("\r\n", "\n").replace('\r', '\n').replace(Regex("\n[ \t]"), "").split('\n')
        val out = mutableListOf<Line>()
        var i = 0
        while (i < rows.size) {
            var row = rows[i++]
            var quoted = false
            val colon = row.indices.firstOrNull { if (row[it] == '"') quoted = !quoted; row[it] == ':' && !quoted } ?: continue
            val head = row.substring(0, colon).split(';')
            val params = head.drop(1)
            val printable = params.any { it.equals("QUOTED-PRINTABLE", true) || it.equals("ENCODING=QUOTED-PRINTABLE", true) }
            // (its lines go on after a `=` at their end)
            if (printable) { val whole = StringBuilder(row); while (whole.endsWith("=") && i < rows.size) { whole.setLength(whole.length - 1); whole.append(rows[i++]) }; row = whole.toString() }
            val value = row.substring(colon + 1)
            val charset = params.firstOrNull { it.startsWith("CHARSET=", true) }?.let { runCatching { Charset.forName(it.substring(8).trim('"')) }.getOrNull() } ?: Charsets.UTF_8
            out += Line(head[0].substringBeforeLast('.', "").uppercase(), head[0].substringAfterLast('.').trim().uppercase(), params, if (printable) unquote(value, charset) else value)
        }
        return out
    }

    private fun unquote(value: String, charset: Charset): String {
        val out = java.io.ByteArrayOutputStream()
        var i = 0
        while (i < value.length) {
            val code = if (value[i] == '=' && i + 2 < value.length) value.substring(i + 1, i + 3).toIntOrNull(16) else null
            if (code != null) { out.write(code); i += 3 } else { out.write(value.substring(i, i + 1).toByteArray(charset)); i++ }
        }
        return out.toByteArray().toString(charset)
    }

    private fun plain(v: String) = v.replace(Regex("\\\\([nN,;:\\\\])")) { if (it.groupValues[1].equals("n", true)) "\n" else it.groupValues[1] }.trim()
    private fun parts(v: String) = v.split(Regex("(?<!\\\\);")).map(::plain)

    private fun contact(lines: List<Line>): Contact? {
        val names = lines.filter { it.name == "X-ABLABEL" && it.group.isNotEmpty() && !it.value.startsWith("_$!<") }.associate { it.group to plain(it.value) }
        fun all(name: String) = lines.filter { it.name == name && it.value.isNotBlank() }
        fun type(l: Line, vararg known: String) = known.firstOrNull { it in l.types } ?: "other"
        val emails = all("EMAIL").map { Typed(plain(it.value).replace(Regex("^mailto:", RegexOption.IGNORE_CASE), ""), type(it, "home", "work"), names[it.group].orEmpty()) }
        val phones = all("TEL").map { Typed(plain(it.value).replace(Regex("^tel:", RegexOption.IGNORE_CASE), ""), type(it, "cell", "home", "work", "fax", "pager").let { t -> if (t == "cell") "mobile" else t }, names[it.group].orEmpty()) }
        val addresses = all("ADR").map { l -> parts(l.value).let { p -> val at = { i: Int -> p.getOrElse(i) { "" } }; PostalAddress(at(2), at(3), at(4), at(5), at(6), if ("work" in l.types) "work" else "home") } }.filter { it.oneLine.isNotBlank() }
        val org = all("ORG").firstOrNull()?.let { l -> parts(l.value).filter { it.isNotEmpty() }.joinToString(", ") }.orEmpty()
        val name = all("FN").firstOrNull()?.let { plain(it.value) }?.ifEmpty { null }
            ?: all("N").firstOrNull()?.let { parts(it.value).take(2).reversed().filter { p -> p.isNotEmpty() }.joinToString(" ") }?.ifEmpty { null }
            ?: org.ifEmpty { emails.firstOrNull()?.value ?: phones.firstOrNull()?.value ?: return null }
        val company = lines.any { (it.name == "X-ABSHOWAS" && it.value.trim().equals("company", true)) || (it.name == "KIND" && it.value.trim().equals("org", true)) }
        return Contact(account = "", uid = "", name = name, emails = emails, phones = phones, addresses = addresses, org = org, company = company)
    }
}
