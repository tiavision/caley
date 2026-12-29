package app.caley.core

import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class DraftsTest {
    private val berlin = ZoneId.of("Europe/Berlin")
    private val home = Calendar(account = "a", href = "/home/", name = "Home")
    private val work = Calendar(account = "a", href = "/work/", name = "Work")
    private val task = Task("a|/home/1.ics", "1", "a", "/home/", "/home/1.ics", "Call Bob", "Notes", priority = 2, due = TaskTime("2026-03-02", "17:00", null), categories = listOf("phone"), rrule = "FREQ=WEEKLY;BYDAY=MO", repeats = "weekly")

    @Test fun `an untouched task sends nothing, a changed one only the change`() {
        val d = TaskDraft.of(task)
        assertNull(d.body(berlin))
        assertNull(d.copy(list = home, title = " Call Bob ").body(berlin))
        assertEquals("""{"summary":"Call Eve","account_id":"a","href":"/home/1.ics"}""", d.copy(title = "Call Eve").body(berlin).toString())
        // a time without a zone stays without; one that is new is the phone's
        assertEquals("""{"date":"2026-03-02","time":"18:30","tz":null}""", d.copy(dueTime = LocalTime.of(18, 30)).body(berlin)!!["due"].toString())
        assertEquals("""{"date":"2026-03-01","time":"08:00","tz":"Europe/Berlin"}""", d.copy(start = LocalDate.of(2026, 3, 1), startTime = LocalTime.of(8, 0)).body(berlin)!!["dtstart"].toString())
        val off = d.dueOn(null).copy(rule = null, priority = Priority.NONE, tags = emptyList()).body(berlin)!!
        assertEquals(setOf("due", "rrule", "priority", "categories", "account_id", "href"), off.keys)
        assertEquals(JsonNull, off["due"]); assertEquals(JsonNull, off["rrule"])
    }

    @Test fun `a new task sends what is filled in`() {
        val d = TaskDraft("Buy milk", list = home)
        assertEquals(setOf("calendar_href", "summary", "account_id"), d.body(berlin)!!.keys)
        assertFalse(d.copy(title = " ").ready); assertFalse(d.copy(list = null).ready)
        // what repeats has a day
        val today = LocalDate.of(2026, 3, 5)
        assertEquals(today, d.repeat("FREQ=DAILY", today).due)
        assertTrue(d.repeat("FREQ=DAILY", today).needsDay)
        assertEquals(listOf("a", "b"), TaskDraft.tags(" a, b,,a "))
    }

    @Test fun `it moves to another list without its parent, and is shown there at once`() {
        val d = TaskDraft.of(task.copy(parent = "9"))
        assertEquals("9", d.into(home).parent)
        val moved = d.into(work)
        assertNull(moved.parent)
        assertEquals("/work/", moved.body(berlin)!!["calendar_href"]!!.jsonPrimitive.content)
        val shown = moved.copy(priority = Priority.LOW, rule = "FREQ=DAILY").applied(berlin, LocalDate.of(2026, 3, 4))
        assertEquals(listOf<Any?>("Work", 9, "daily", 2), listOf(shown.listName, shown.priority, shown.repeats, shown.daysLate))
        // (one Caley writes otherwise stays as it is until it is changed)
        assertEquals(2, moved.applied(berlin, LocalDate.of(2026, 3, 4)).priority)
    }

    @Test fun `a task is no part of itself or its own parts`() {
        fun t(uid: String, parent: String? = null, list: String = "/home/", status: String = "needs-action") = Task("a|$uid", uid, "a", list, uid, parent = parent, status = status)
        val all = listOf(t("1"), t("2", "1"), t("3", "2"), t("4"), t("5", list = "/work/"), t("6", status = "completed"))
        assertEquals(listOf("4"), all.parentsFor(all[0], home).map { it.uid })
        assertEquals(listOf("1", "2", "3", "4"), all.parentsFor(null, home).map { it.uid })
    }

    @Test fun `an RRULE is read`() {
        assertEquals(Rule("WEEKLY", 2, "2026-05-03", null, listOf("MO", "WE")), ruleOf("FREQ=WEEKLY;INTERVAL=2;UNTIL=20260503T215959Z;BYDAY=MO,WE"))
        assertEquals(-1, ruleOf("RRULE:FREQ=MONTHLY;BYDAY=-1FR").nth)
    }

    private fun contact(name: String, vararg emails: String, org: String = "", company: Boolean = false) = Contact("a", name, "/book/", name, emails.map { Typed(it, "work") }, org = org, company = company)

    @Test fun `a contact goes with what it was`() {
        val c = contact("Bob", "bob@x.example", org = "Acme").copy(phones = listOf(Typed("1", "work", "Front desk")))
        val d = ContactDraft.of(c)
        val body = d.copy(emails = d.emails + Entry("new@x.example ", "home") + Entry()).body()
        assertEquals(listOf("bob@x.example", "new@x.example"), body["emails"]!!.jsonArray.map { it.jsonObject["value"]!!.jsonPrimitive.content })
        assertEquals("Front desk", body["phones"]!!.jsonArray.single().jsonObject["name"]!!.jsonPrimitive.content)
        assertEquals(1, body["base"]!!.jsonObject["emails"]!!.jsonArray.size)
        assertEquals("Bob", body["uid"]!!.jsonPrimitive.content)
        // back to a type
        assertFalse("name" in d.copy(phones = d.phones.map { it.copy(named = false) }).body()["phones"]!!.jsonArray.single().jsonObject)
        // a company is called what it is named
        val firm = ContactDraft("Neu GmbH", org = "Old", company = true, book = AddressBook("a", "/book/")).body()
        assertEquals("Neu GmbH", firm["org"]!!.jsonPrimitive.content)
        assertFalse("base" in firm || "uid" in firm)
        assertEquals("", ContactDraft.of("eve@x.example", "eve@x.example").name)
    }

    @Test fun `people by when one was last in touch`() {
        val today = LocalDate.of(2026, 6, 30)
        val all = listOf(contact("Acme", company = true), contact("Bob", "BOB@x.example", org = "acme"), contact("Eve", "eve@x.example", "e@y.example"), contact("Zoe"), contact("Amy"))
        val days = all.touchDays(listOf(LastTouch("bob@x.example", "2026-06-29"), LastTouch("eve@x.example", "2025-01-01"), LastTouch("e@y.example", "2026-05-01")))
        assertEquals("2026-06-29", days["a|Acme"])
        fun names(quiet: Boolean) = all.byTouch(days, quiet, today).map { (k, v) -> k to v.map { it.name } }
        assertEquals(listOf(Touched.WEEK to listOf("Acme", "Bob"), Touched.QUARTER to listOf("Eve"), Touched.NEVER to listOf("Amy", "Zoe")), names(false))
        assertEquals(listOf(Touched.QUARTER, Touched.WEEK, Touched.NEVER), names(true).map { it.first })
        assertEquals(listOf("Acme"), all.organizations())
    }
}
