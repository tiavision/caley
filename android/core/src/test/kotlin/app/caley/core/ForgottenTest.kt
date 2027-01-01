package app.caley.core

import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals

class ForgottenTest {
    /** (the cases the web's rule is tested with: frontend/src/lib/mail-forgotten.cases.json) */
    @Test fun `a text speaks of an attachment where the web says so`() {
        val cases = json.decodeFromString<JsonArray>(javaClass.getResource("/mail-forgotten.cases.json")!!.readText())
        for (c in cases.map { it.jsonArray }) assertEquals(c[1].jsonPrimitive.boolean, speaksOfAttachment(c[0].jsonPrimitive.content), c[0].jsonPrimitive.content)
    }

    @Test fun `a mail without a subject or the attachment it speaks of is asked about`() {
        val mail = OutgoingMail(subject = "The plan", body = "It is attached.")
        assertEquals(listOf(Forgotten.ATTACHMENT), mail.forgotten(files = false))
        assertEquals(emptyList(), mail.forgotten(files = true))
        assertEquals(listOf(Forgotten.SUBJECT, Forgotten.ATTACHMENT), mail.copy(subject = " ").forgotten(files = false))
        // the subject of a new mail counts, an answer's is the other mail's
        val about = mail.copy(subject = "Attachments for Monday", body = "Hi")
        assertEquals(listOf(Forgotten.ATTACHMENT), about.forgotten(files = false))
        assertEquals(emptyList(), about.copy(mode = ComposeMode.REPLY).forgotten(files = false))
        assertEquals(emptyList(), about.copy(inReplyTo = "a@x").forgotten(files = false))
    }

    @Test fun `folders are known by German names too`() {
        val kinds = mapOf("Gesendete Objekte" to FolderKind.SENT, "Entw&APw-rfe" to FolderKind.DRAFTS, "INBOX.Papierkorb" to FolderKind.TRASH, "Gel&APY-schte Elemente" to FolderKind.TRASH, "Archiv" to FolderKind.ARCHIVE, "Cabinet" to FolderKind.FOLDER)
        for ((name, kind) in kinds) assertEquals(kind, folderKind(name), name)
        assertEquals(listOf("Büro", "Tom & Jerry", "R&D", "Q&A-Notes", "台北"), listOf("B&APw-ro", "Tom &- Jerry", "R&D", "Q&A-Notes", "&U,BTFw-").map(::mailboxTitle))
    }

    @Test fun `a draft says which mail it passes on, the mail sent does not`() {
        val me = Identity("i", "a", "Me", "me@x.example")
        val mail = OutgoingMail(mode = ComposeMode.FORWARD, to = listOf("a@b.example"), body = "Hi", forwards = "q1@acme.example")
        assertEquals(true, "X-Forwarded-Message-Id: <q1@acme.example>" in mail.mime(me, draft = true).decodeToString())
        assertEquals(false, "X-Forwarded" in mail.mime(me, draft = false).decodeToString())
    }
}
