package app.caley.core

/** The name and the address in `"Alice Brennan" <alice@acme.example>`. */
object MailAddress {
    fun bare(value: String): String? {
        val text = value.trim()
        val address = (Regex("<([^<>]+)>\\s*$").find(text)?.groupValues?.get(1) ?: text).trim()
        val at = address.lastIndexOf('@')
        return if (at <= 0 || at == address.length - 1 || address.any { it.isWhitespace() }) null else address
    }

    fun name(value: String): String {
        val name = value.substringBefore('<').trim().removeSurrounding("\"").replace("\\\"", "\"").trim()
        return name.ifEmpty { bare(value) ?: value.trim() }
    }

    /** Splits what a field holds, commas in quoted names aside. */
    fun split(field: String): List<String> {
        val out = mutableListOf<String>()
        val part = StringBuilder()
        var quoted = false
        for (c in field) {
            if (c == '"') quoted = !quoted
            if ((c == ',' || c == ';' || c == '\n') && !quoted) { out += part.toString(); part.clear() } else part.append(c)
        }
        out += part.toString()
        return out.map { it.trim() }.filter { it.isNotEmpty() }
    }
}

/** The one or two letters in a person's circle. */
fun initials(name: String): String {
    val words = name.split(Regex("[\\s@._-]+")).filter { it.firstOrNull()?.isLetterOrDigit() == true }
    return (listOfNotNull(words.firstOrNull(), words.drop(1).lastOrNull()).joinToString("") { it.take(1) }).uppercase().ifEmpty { "?" }
}

/** Which of twelve colours a name has: the one the web gives it (`nameSeed`). */
fun hue(name: String): Int = (name.codePoints().toArray().fold(0) { h, c -> h * 31 + c }.toUInt() % 12u).toInt()

/** The contact an address belongs to. */
fun List<Contact>.byAddress(address: String?) = address?.let { a -> firstOrNull { c -> c.emails.any { it.value.equals(a, ignoreCase = true) } } }

/** The people of a company: those whose organization is its name. */
fun List<Contact>.peopleOf(company: Contact) = if (!company.company) emptyList() else filter { !it.company && it.org.trim().equals(company.name.trim(), ignoreCase = true) && it.org.isNotBlank() }
