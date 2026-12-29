package app.caley.core

import kotlin.test.Test
import kotlin.test.assertEquals

class TitlePeopleTest {
    private fun contact(name: String, vararg mail: String, company: Boolean = false) = Contact("a", name, name = name, emails = mail.map { Typed(it) }, company = company)
    private val all = listOf(
        contact("Joe Adams", "joe@old.example"), contact("Joe Miller", "joe@home.example", "miller@work.example"), contact("Zoë Lang", "zoe@x.org"), contact("Will Stone", "will@x.org"),
        contact("Mama", "mama@x.org"), contact("Joe Nomail"), contact("Joe Corp", "info@joe.example", company = true), contact("Jo Li", "jo@x.org"),
    )
    private val touched = mapOf("miller@work.example" to "2027-03-01", "joe@old.example" to "2026-01-01")
    private fun named(title: String) = peopleIn(title, all, touched).map { it.person.email }

    @Test fun `people are found by the names people use`() {
        // who the user was in touch with last is first, at the address they used
        assertEquals(listOf("miller@work.example", "joe@old.example"), named("Lunch with Joe"))
        assertEquals(listOf("joe@old.example"), named("lunch with joe adams"))
        assertEquals(listOf("zoe@x.org"), named("Essen mit Zoe"))
        assertEquals(listOf("mama@x.org"), named("Anruf Mama"))
        assertEquals(listOf("jo@x.org", "zoe@x.org"), named("Tea with Jo and Zoë").sorted())
        assertEquals(listOf("will@x.org"), named("Will: contract"))
        // while the name is typed
        assertEquals(listOf("zoe@x.org"), named("Lunch with zo"))
    }

    @Test fun `other words are none`() {
        for (t in listOf("", "Lunch", "will it rain", "Lunch with", "Zo", "Jo", "Joey", "Meeting with Bob")) assertEquals(emptyList(), named(t), t)
    }

    @Test fun `who is no contact is looked for in the mail`() {
        assertEquals(listOf("Bob"), strangersIn("Lunch with Bob and Joe", peopleIn("Lunch with Bob and Joe", all)))
        assertEquals("bob@y.org", namedBy("Bob", "Bob Chen <bob@y.org>")?.person?.email)
        assertEquals(null, namedBy("Bob", "bobby@y.org"))
    }

    @Test fun `an event is where it was before`() {
        fun event(title: String, place: String, day: String) = Event("a", title + day, title, location = place, dtstart = day)
        val events = listOf(event("Dentist", "Main St 1", "2026-01-01"), event("Dentist Dr. Low", "Main St 1", "2025-01-01"), event("Dentist", "Elm St 2", "2027-01-01"), event("Dinner", "Bar", "2027-01-01"), event("Dentist", "", "2027-02-01"))
        assertEquals(listOf("Main St 1", "Elm St 2"), placesOf("Dentist", events))
        assertEquals(emptyList(), placesOf("", events))
    }
}
