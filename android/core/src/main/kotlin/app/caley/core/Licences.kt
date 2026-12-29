package app.caley.core

import kotlinx.serialization.Serializable

/** A library in the app, or the maker of several, with its licence and the licence's text. */
@Serializable data class Licence(val name: String, val licence: String = "", val text: String = "")

/**
 * The app's lists of libraries (JSON: `./gradlew :app:licences`, one beside each built web page, and one by hand) as one,
 * each library once. One that brings no text has it from another list, or `apache` when it is under that licence.
 */
fun licences(lists: List<String>, apache: String): List<Licence> = lists.flatMap { json.decodeFromString<List<Licence>>(it) }
    .groupBy { it.name }.map { (name, all) ->
        val named = all.firstNotNullOfOrNull { l -> l.licence.ifBlank { null } }.orEmpty()
        val under = when {
            "apache" in named.lowercase() -> "Apache 2.0"
            named.lowercase() in setOf("mit license", "the mit license") -> "MIT"
            else -> named
        }
        Licence(name, under, all.firstOrNull { it.text.isNotBlank() }?.text ?: if (under == "Apache 2.0") apache else "")
    }.sortedBy { it.name.trimStart('@').lowercase() }
