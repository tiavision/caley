package app.caley.core

import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.jupiter.api.condition.EnabledIfEnvironmentVariable
import java.time.LocalDate
import java.time.LocalTime
import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

/** Against a real server in demo mode: `CALEY_TEST_URL=http://localhost:3000 ./gradlew :core:test --tests '*LiveTest'`. */
@EnabledIfEnvironmentVariable(named = "CALEY_TEST_URL", matches = ".+")
class LiveTest {
    private val signIn = SignIn()
    private val server = System.getenv("CALEY_TEST_URL")
    private val vault = MemoryVault(Tokens(server, demo = true))
    private val client = Client(vault)
    private val offline = Offline(client, MemoryStore())
    private val repo = Repository(client, offline)
    private val inbox = MailView("demo-work", "INBOX")

    private suspend fun <T> now(q: Query<T>): T { assertEquals(Fetched.Fresh, offline.refresh(q), q.key); return assertNotNull(offline.kept(q)) }

    @Test fun `syncs everything the app shows, and it is there offline`() = runBlocking {
        assertTrue(signIn.find(server).second.demo)
        assertEquals(Fetched.Fresh, repo.sync())
        assertEquals(2, offline.kept(repo.accounts)!!.accounts.size)
        val mails = offline.kept(repo.mails(inbox))!!.messages
        assertTrue(mails.size >= 10)
        for (m in mails) assertTrue(repo.hasContent(m.ref))
        assertContains(repo.content(mails.first { it.uid == 4L }.ref).text, "EUR 1,200.00")
        assertTrue(offline.kept(repo.tree(""))!!.rows(setOf()).isNotEmpty())
        assertTrue(offline.kept(repo.contacts)!!.contacts.size > 20)
        for (month in Months.around(LocalDate.now())) assertNotNull(offline.kept(repo.events(month.first, month.last)))
    }

    @Test fun `contacts are made, changed and deleted`() = runBlocking {
        val book = now(repo.contacts).addressbooks.first()
        val name = "Test ${System.nanoTime()}"
        val made = repo.saveContact(ContactDraft.of(name, "test@example.org").copy(phones = listOf(Entry("+49 30 1", "mobile"), Entry("+49 30 2", "work", "Front desk")), book = book))
        assertEquals(listOf("test@example.org"), made.emails.map { it.value })
        assertEquals("Front desk", made.phones[1].name)
        val draft = ContactDraft.of(made)
        val changed = repo.saveContact(draft.copy(org = "Acme Corp", phones = draft.phones.dropLast(1), addresses = listOf(PostalAddress("Weg 1", "Berlin", postal = "10115", type = "home"))))
        assertEquals(made.key, changed.key)
        assertEquals(listOf("+49 30 1"), changed.phones.map { it.value })
        assertEquals(changed, now(repo.contacts).contacts.single { it.key == made.key })
        assertEquals("Weg 1, 10115 Berlin", changed.addresses.single().oneLine)
        repo.deleteContact(changed); delay(Repository.UNDO_MS + 50)
        assertTrue(now(repo.contacts).contacts.none { it.key == made.key })
    }

    @Test fun `tasks, events and pages are written and read back`() = runBlocking {
        val list = now(repo.calendars).first { it.hasTasks && !it.readOnly }
        val title = "App test ${System.nanoTime()}"
        repo.saveTask(TaskDraft(title, due = LocalDate.now(), list = list, url = "$server/mail/?mid=x%40y"))
        val task = now(repo.tasks()).single { it.summary == title }
        assertEquals("x@y", task.mailId)
        repo.setDay(task, LocalDate.now().plusDays(3))
        assertEquals(LocalDate.now().plusDays(3).toString(), now(repo.tasks()).single { it.key == task.key }.day)

        // everything the form has, changed one after the other: what is not touched stays
        val part = "Part of $title"
        repo.saveTask(TaskDraft(part, list = list, parent = task.uid, tags = listOf("a", "b, c")))
        val dated = TaskDraft.of(now(repo.tasks()).single { it.key == task.key })
        val full = dated.copy(dueTime = LocalTime.of(17, 5), start = LocalDate.now(), priority = Priority.HIGH, percent = 40, rule = "FREQ=WEEKLY", tags = listOf("one"), notes = "More")
        repo.saveTask(full)
        val written = now(repo.tasks()).single { it.key == task.key }
        assertEquals(full.copy(task = null), TaskDraft.of(written).copy(task = null))
        assertEquals("x@y", written.mailId)
        assertEquals(task.uid, now(repo.tasks()).single { it.summary == part }.parent)
        repo.saveTask(TaskDraft.of(written).copy(priority = Priority.NONE, percent = 0, rule = null, start = null, dueTime = null, tags = emptyList()))
        assertEquals(dated.copy(notes = "More", task = null), TaskDraft.of(now(repo.tasks()).single { it.key == task.key }).copy(task = null))
        // into another list of the account
        val other = now(repo.calendars).first { it.hasTasks && !it.readOnly && it.account == list.account && it.key != list.key }
        val child = now(repo.tasks()).single { it.summary == part }
        repo.saveTask(TaskDraft.of(child).into(other))
        val there = now(repo.tasks()).single { it.summary == part }
        assertEquals(other.href, there.list)
        assertNull(there.parent)
        repo.deleteTask(there)

        repo.tick(task, true)
        assertTrue(now(repo.tasks()).none { it.key == task.key })
        assertTrue(now(repo.tasks(done = true)).single { it.key == task.key }.isDone)
        repo.deleteTask(task); delay(Repository.UNDO_MS + 50); offline.send()
        assertTrue(now(repo.tasks(done = true)).none { it.key == task.key })

        val calendar = offline.kept(repo.calendars)!!.first { it.hasEvents && !it.readOnly }
        val at = LocalDate.now().atTime(13, 5)
        repo.saveEvent(EventDraft(title, at, at.plusMinutes(45), place = "Here", calendar = calendar))
        val q = repo.events(LocalDate.now(), LocalDate.now())
        val event = now(q).single().events.single { it.summary == title }
        assertEquals(at to at.plusMinutes(45), event.start to event.end)
        assertEquals(event.uid, repo.findEvent(event.uid, event.startDate).uid)
        repo.deleteEvent(event, series = true); delay(Repository.UNDO_MS + 50)
        assertTrue(now(q).single().events.none { it.summary == title })

        val page = repo.addPage("", null, title, "Hello [mail](${Target.mailLink("<invoice-may@work.example>")})")
        val saved = repo.savePage("", page, title, "Changed")
        assertEquals("Changed", now(repo.page("", page.id)).data.body)
        assertEquals(409, runCatching { repo.savePage("", page, title, "Lost") }.exceptionOrNull().let { (it as HttpError).status })
        assertTrue(repo.searchWiki("", "Changed").any { it.id == saved.id })

        // a status is set over the page as it is, not as it was seen, and changes nothing else
        repo.setStage("", page.id, Stage.WAITING)
        assertEquals("waiting" to "Changed", now(repo.page("", page.id)).data.let { it.stage to it.body })
        repo.setStage("", page.id, null)
        assertNull(now(repo.page("", page.id)).data.stage)

        val gif = java.util.Base64.getDecoder().decode("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7")
        val file = repo.upload("", WikiUpload("dot.gif", gif))
        assertEquals("image/gif", file.type)
        assertTrue(gif.contentEquals(client.get(client.url(file.url))!!.first))
        // a large one, which goes in parts
        val film = ByteArray(WikiFiles.MAX.toInt() + 1) { (it * 31 shr 7).toByte() }
        val large = repo.upload("", WikiUpload("film.bin", film))
        assertEquals(WikiFiles.OTHER, large.type)
        assertTrue(film.contentEquals(client.get(client.url(large.url))!!.first))
    }

    @Test fun `a calendar file and a contact are added`() = runBlocking {
        val calendar = now(repo.calendars).first { it.hasEvents && !it.readOnly }
        val day = java.time.LocalDate.now().plusDays(40)
        val uid = "file-${System.nanoTime()}"
        val stamp = "$day".replace("-", "")
        val file = listOf("BEGIN:VCALENDAR", "VERSION:2.0", "BEGIN:VEVENT", "UID:$uid", "DTSTART;VALUE=DATE:$stamp", "DTEND;VALUE=DATE:${"${day.plusDays(2)}".replace("-", "")}", "SUMMARY:Zoë's trip", "END:VEVENT", "END:VCALENDAR").joinToString("\r\n").toByteArray(Charsets.ISO_8859_1)
        val seen = repo.fileEvents(file, calendar).single()
        assertEquals(Triple("Zoë's trip", false, "${day.plusDays(1)}"), Triple(seen.summary, seen.replaces, seen.event.endDate))
        assertEquals(Imported(1, 0), repo.addEvents(file, calendar))
        assertTrue(repo.fileEvents(file, calendar).single().replaces)
        assertEquals(400, kotlin.runCatching { repo.fileEvents("no calendar".toByteArray(), calendar) }.exceptionOrNull().let { (it as HttpError).status })

        val book = now(repo.contacts).addressbooks.first()
        val card = VCard.read("BEGIN:VCARD\nVERSION:3.0\nFN:Nora $uid\nitem1.EMAIL:nora@x.example\nitem1.X-ABLabel:Boat\nTEL;TYPE=CELL:0151\nADR;TYPE=WORK:;;Pier 9;Kiel;;24103;\nEND:VCARD".toByteArray()).single()
        assertEquals(card.name, repo.addContact(card, book).name)
        val made = now(repo.contacts).contacts.first { it.name == card.name }
        assertEquals(listOf("nora@x.example" to "Boat"), made.emails.map { it.value to it.name })
        assertEquals("Pier 9, 24103 Kiel", made.addresses.single().oneLine)
    }

    @Test fun `guests are mailed when asked to, and their answers noted`() = runBlocking {
        val mail = now(repo.mails(inbox)).messages.first { it.subject == "Invitation: Release planning" }
        val into = now(repo.calendars).first { it.hasEvents && !it.readOnly && !it.shared }
        val me = now(repo.identities).identities.first()
        val at = LocalDate.now().plusDays(4).atTime(9, 0)
        val draft = EventDraft("Asked", at, at.plusHours(1), calendar = into, guests = listOf(Attendee("Ben", "ben@demo.example")))
        assertTrue(Guests(draft, listOf(me)).asks)
        val uid = repo.saveEvent(draft)
        assertEquals("", repo.findEvent(uid, null).organizer.orEmpty())
        assertEquals(1, repo.invite(uid, into, me, "en"))
        val sent = repo.findEvent(uid, null)
        assertTrue(Guests(sent, listOf(me)).know)
        val said = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:$uid\r\nDTSTAMP:20990101T000000Z\r\nSEQUENCE:9\r\nORGANIZER:mailto:${me.email}\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:ben@demo.example\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n".encodeToByteArray()
        // (the mail is Alice's, not Ben's: only the user can say that it is his answer)
        assertEquals("open", repo.invitation(said, mail.ref).reply!!.standing)
        assertEquals("noted", repo.noteReply(said, mail.ref)!!.standing)
        assertEquals("ACCEPTED", repo.findEvent(uid, null).attendees.single { it.email == "ben@demo.example" }.partstat)
        repo.deleteEvent(sent, series = true, tell = "en"); delay(Repository.UNDO_MS + 50); offline.send()
        assertEquals(404, runCatching { repo.findEvent(uid, null) }.exceptionOrNull().let { (it as HttpError).status })
    }

    @Test fun `an invitation is answered, and only by the one invited`() = runBlocking {
        val mail = now(repo.mails(inbox)).messages.first { it.subject == "Invitation: Release planning" }
        val file = client.get(repo.attachmentUrl(mail.ref, "invite.ics"))!!.first
        val i = assertNotNull(repo.invitation(file, mail.ref).invitation)
        assertEquals("Alice Brennan", i.who)
        assertEquals("demo@work.example", i.invited!!.email)
        assertEquals(listOf("Ben Carter"), i.guests)
        assertTrue(i.canAnswer && i.isOwn(listOf("Alice@acme.example")))
        val into = now(repo.calendars).first { it.name == "Work" }
        val said = assertNotNull(repo.answerInvitation(file, mail.ref, "TENTATIVE", into, "de"))
        assertEquals("TENTATIVE" to "same", said.answer to said.standing)
        assertEquals("Release planning", repo.findEvent("release-planning@acme.example", null).summary)
        // one that is cancelled is taken out
        val end = file.decodeToString().replace("METHOD:REQUEST", "METHOD:CANCEL").replace("SEQUENCE:0", "SEQUENCE:1").encodeToByteArray()
        assertTrue(repo.invitation(end, mail.ref).invitation!!.canRemove)
        assertEquals("new", repo.removeCancelled(end, mail.ref)!!.standing)
        assertEquals(MailedInvitation(), repo.invitation("BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n".encodeToByteArray(), mail.ref))
    }

    @Test fun `files come from a storage and go there as links`() = runBlocking {
        val storage = now(repo.storages).first { it.linkFolder != null }
        val top = repo.storageFiles(storage.id, "")
        assertTrue(top.any { it.folder } && top.any { !it.folder })
        val file = repo.storageFiles(storage.id, top.first { it.folder }.path).first { !it.folder }
        assertEquals(file.size, repo.storageFile(storage.id, file.path).size.toLong())

        val shared = repo.share("Größe & Plan.pdf", ByteArray(6 * 1024 * 1024).toRequestBody())
        assertEquals("Größe & Plan.pdf" to 6L * 1024 * 1024, shared.name to shared.size)
        val longer = repo.setLink(shared.id, 90, "secret")
        assertTrue(longer.expiresAt > shared.expiresAt && longer.password == "secret")
        assertNull(repo.setLink(shared.id, null, "").password)
        assertTrue(now(repo.links).any { it.id == shared.id })
        repo.withdraw(shared.id)
        assertTrue(now(repo.links).none { it.id == shared.id })
        assertTrue(now(repo.problems).isEmpty())
    }

    @Test fun `mail is flagged, moved, kept as a draft and sent`() = runBlocking {
        val account = now(repo.accounts).accounts.first()
        if (now(repo.identities).identities.isEmpty()) client.send("POST", client.url("/api/email/identity"), buildJsonObject {
            put("account_id", account.id); put("name", "Demo User"); put("email", account.username); put("is_default", true)
        })
        val identity = now(repo.identities).identities.first()
        val mail = now(repo.mails(inbox)).messages.first { it.uid == 7L }
        repo.setFlag(mail, inbox, Repository.FLAGGED, !mail.isFlagged)
        assertEquals(!mail.isFlagged, now(repo.mails(inbox)).messages.first { it.uid == 7L }.isFlagged)
        repo.setFlag(mail, inbox, Repository.FLAGGED, mail.isFlagged)
        assertEquals(mail.uid, repo.locate(mail.messageId!!).uid)
        assertTrue(repo.searchMail("invoice").isNotEmpty())
        assertTrue(repo.searchMail(addresses = listOf("alice@acme.example")).isNotEmpty())
        // page by page it is the same as at once
        val all = repo.searchMail(MailQuery(from = LocalDate.of(2000, 1, 1)), limit = 200)
        val pages = mutableListOf<Mail>()
        do { val some = repo.searchMail(MailQuery(from = LocalDate.of(2000, 1, 1)), pages.lastOrNull(), 7); pages += some.messages } while (some.hasMore)
        assertTrue(all.messages.size > 7)
        assertEquals(all.messages.map { it.ref }, pages.map { it.ref })
        assertTrue(repo.searchMail(MailQuery(place = MailView("demo-work", "Sent"), from = LocalDate.of(2000, 1, 1))).messages.all { it.mailbox == "Sent" })
        assertTrue(repo.searchMail(MailQuery(unread = true)).messages.none { it.isRead })
        val full = now(repo.mail(mail.ref))
        val draft = OutgoingMail.answer(ComposeMode.REPLY, full, repo.content(mail.ref), listOf(identity), "today").copy(body = "Test **bold**").named()
        val kept = repo.saveDraft(draft, identity)
        val back = now(repo.mails(MailView(identity.account, kept.mailbox))).messages.first { it.messageId?.trim('<', '>') == draft.draftId }
        assertEquals(draft.body, Drafts.read(now(repo.mail(back.ref)), repo.content(back.ref), listOf(identity), emptyList()).body)
        // taken back while the server holds it: the kept draft is still there, and nothing was sent
        val held = repo.send(draft, identity)!!
        assertTrue(repo.takeBack(held))
        assertFalse(repo.takeBack(held))
        assertTrue(now(repo.mails(MailView(identity.account, kept.mailbox))).messages.any { it.messageId?.trim('<', '>') == draft.draftId })
        assertTrue(repo.searchMail(MailQuery(place = MailView(identity.account, "Sent"), from = LocalDate.of(2000, 1, 1))).messages.none { it.messageId?.trim('<', '>') == draft.draftId })
    }
}
