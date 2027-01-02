package app.caley.core

import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.add
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import okhttp3.FormBody
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.MultipartBody
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import java.time.LocalDate
import java.time.ZoneId

/** What a list of mail shows: a mailbox, or a virtual folder. */
data class MailView(val account: String? = null, val mailbox: String? = null, val folder: String? = null) {
    val key get() = folder?.let { "folder:$it" } ?: "$account|$mailbox"
}

/** What mails are searched for; [place]: null everywhere, [addresses]: from or to one of them. */
data class MailQuery(val words: String = "", val place: MailView? = null, val addresses: List<String> = emptyList(), val from: LocalDate? = null, val until: LocalDate? = null, val unread: Boolean = false) {
    /** nothing is found then: it would be every mail there is */
    val isEmpty get() = words.isBlank() && addresses.isEmpty() && from == null && until == null && !unread
}

/** Caley as the app uses it: the server's answers as queries, what the user does as changes. */
class Repository(val client: Client, val offline: Offline, private val zone: () -> ZoneId = ZoneId::systemDefault, private val now: () -> Long = System::currentTimeMillis) {
    private val tz get() = zone().id

    // ── Mail ─────────────────────────────────────────────────────────────────

    val user = Query("user", User.serializer(), "/api/user")
    val accounts = Query("accounts", Accounts.serializer(), "/api/email/accounts")
    val folders = Query("folders", Folders.serializer(), "/api/email/folders")
    val identities = Query("identities", Identities.serializer(), "/api/email/identities")
    val unread = Query("unread", UnreadCounts.serializer(), "/api/email/unread-counts")
    val origins = Query("origins", ImageOrigins.serializer(), "/api/email/image-origins")
    /** the origins whose images are left out without a word */
    val ignoredOrigins = Query("ignoredOrigins", ImageOrigins.serializer(), "/api/email/image-blacklist")
    fun mailboxes(account: String) = Query("mailboxes:$account", Mailboxes.serializer(), "/api/email/mailboxes", listOf("account_id" to account))

    /** A folder's mails, in conversations unless the user has that off ([asLines]; [limit] counts those then). */
    fun mails(view: MailView, limit: Int = PAGE) = Query(
        "mails:${view.key}", MailList.serializer(), "/api/email/messages",
        (view.folder?.let { listOf("folder_id" to it) } ?: listOf("account_id" to view.account!!, "mailbox" to view.mailbox!!)) + ("limit" to "$limit") + ("conversations" to "true"),
    )

    fun mail(ref: MailRef) = Query("mail:${ref.key}", Mail.serializer(), "/api/email/message", refParams(ref))
    fun thread(ref: MailRef) = Query("thread:${ref.key}", Thread.serializer(), "/api/email/thread", refParams(ref))
    private fun refParams(ref: MailRef) = listOf("account_id" to ref.account, "mailbox" to ref.mailbox, "uid" to "${ref.uid}")

    /** A mail as it reads: from its source, which the phone keeps. The bodies of large attachments are left out of it. */
    suspend fun content(ref: MailRef): MailContent = MailContent.read(
        offline.bytes("raw:${ref.key}", client.url("/api/email/message/raw", *refParams(ref).toTypedArray(), "omit" to 65536)),
    )

    // ── What the server could not do ─────────────────────────────────────────

    val problems = Query("problems", ListSerializer(Problem.serializer()), "/api/notices")
    private fun of(p: Problem) = arrayOf("kind" to p.kind, "subject" to p.subject)
    /** Tries it again in the background; what comes of it is said by the event stream. */
    suspend fun retry(p: Problem) { client.send("POST", client.url("/api/notice/retry", *of(p)), null as JsonElement?) }
    /** Closed on all devices until the reason changes or it fails anew. */
    suspend fun dismiss(p: Problem) {
        offline.edit(problems) { all -> all.filter { it.key != p.key } }
        try { client.send("DELETE", client.url("/api/notice", *of(p)), null as JsonElement?) } catch (e: HttpError) { if (e.status != 404) throw e } finally { offline.refresh(problems) }
    }

    // ── File storages, files sent as links ───────────────────────────────────

    val storages = Query("storages", ListSerializer(Storage.serializer()), "/api/storages")
    val links = Query("links", ListSerializer(SharedFile.serializer()), "/api/storage/links")
    suspend fun storageFiles(storage: String, path: String): List<StorageEntry> = client.read(client.url("/api/storage/files", "storage_id" to storage, "path" to path))
    suspend fun storageFile(storage: String, path: String): ByteArray = client.get(client.url("/api/storage/file", "storage_id" to storage, "path" to path))!!.first
    /** Puts a file on the storage that takes them and makes its link; one broken off leaves nothing there. */
    suspend fun share(name: String, body: RequestBody): SharedFile = json.decodeFromString(client.upload(client.url("/api/storage/link", "name" to name), body))
    /** `days` from now, null as it is; an empty password is none. */
    suspend fun setLink(id: String, days: Int?, password: String): SharedFile = json.decodeFromString(client.send("PATCH", client.url("/api/storage/link"), buildJsonObject { put("id", id); put("days", days); put("password", password) }))
    /** The link ends at once, and the file is deleted from the storage. */
    /** The user's account at the server, with everything in it, deleted for good. */
    suspend fun deleteAccount() { client.send("DELETE", client.url("/api/account"), null as JsonElement?) }

    suspend fun withdraw(id: String) { client.send("DELETE", client.url("/api/storage/link", "id" to id), null as JsonElement?) }

    suspend fun hasContent(ref: MailRef) = offline.has("raw:${ref.key}")

    /** An inline image of a mail by its content id, or a remote one through the server (only from the origins allowed). */
    suspend fun mailImage(ref: MailRef, cid: String): ByteArray =
        offline.bytes("cid:${ref.key}:$cid", client.url("/api/email/proxy-image", *refParams(ref).toTypedArray(), "cid" to cid))
    suspend fun remoteImage(url: String): ByteArray = client.get(client.url("/api/email/proxy-image", "url" to url))!!.first
    fun attachmentUrl(ref: MailRef, filename: String) = client.url("/api/email/attachment", *refParams(ref).toTypedArray(), "filename" to filename)

    /** (Allowing one takes it off the ignored ones, on the server.) */
    suspend fun allowImages(origins: Collection<String>) = images { for (o in origins) client.send("POST", client.url("/api/email/image-origins"), buildJsonObject { put("origin", o) }) }
    suspend fun ignoreImages(origin: String) = images { client.send("POST", client.url("/api/email/image-blacklist"), buildJsonObject { put("origin", origin) }) }
    /** An origin off both lists: its images are asked about again. */
    suspend fun forgetImages(origin: String) = images {
        for (q in listOf(this.origins, ignoredOrigins)) if (origin in offline.kept(q)?.origins.orEmpty()) client.send("DELETE", client.url(q.path, "origin" to origin), null as kotlinx.serialization.json.JsonElement?)
    }
    /** Whether mails are shown as conversations, on the web too. */
    suspend fun groupMails(on: Boolean) {
        client.send("PUT", client.url("/api/email/conversations"), buildJsonObject { put("on", on) })
        offline.edit(user) { it.copy(groupMails = on) }
    }

    private suspend fun images(change: suspend () -> Unit) {
        try { change() } finally { offline.refresh(origins); offline.refresh(ignoredOrigins) }
    }

    suspend fun setFlag(mail: Mail, view: MailView?, flag: String, on: Boolean) {
        fun flagged(m: Mail) = if (m.ref != mail.ref) m else m.copy(
            isRead = if (flag == SEEN) on else m.isRead,
            isFlagged = if (flag == FLAGGED) on else m.isFlagged,
            flags = if (on) (m.flags + flag).distinct() else m.flags - flag,
        )
        view?.let { v -> offline.edit(mails(v)) { l -> l.copy(messages = l.messages.map(::flagged)) } }
        offline.edit(mail(mail.ref), ::flagged)
        if (flag == SEEN && on != mail.isRead) offline.edit(unread) { it.plus(mail.account, mail.mailbox, if (on) -1 else 1) }
        offline.change(Change(
            method = "PATCH", path = "/api/email/message/flags",
            body = buildJsonObject { ref(mail.ref); putJsonArray("flags") { add(flag) }; put("set", on) },
            touches = MAIL_LISTS,
        ))
    }

    /** Moves mails; they leave the list at once and the server hears of it when it can no longer be undone. */
    suspend fun move(refs: List<MailRef>, to: String): Long = offline.change(Change(
        method = "POST", path = "/api/email/messages/move",
        body = buildJsonObject { putJsonArray("messages") { refs.forEach { r -> addJsonObject { ref(r); put("dest_mailbox", to) } } } },
        hides = refs.mapTo(HashSet()) { it.key }, touches = MAIL_LISTS, after = now() + UNDO_MS,
    ))

    /** Moves mails to their accounts' archives; `known`: the archive's name where the phone knows it. An account without one gets it from the server. */
    suspend fun archive(refs: List<MailRef>, known: (MailRef) -> String?): Long = offline.change(Change(
        method = "POST", path = "/api/email/messages/move",
        body = buildJsonObject { putJsonArray("messages") { refs.forEach { r -> addJsonObject { ref(r); put("dest_mailbox", known(r)) } } } },
        hides = refs.mapTo(HashSet()) { it.key }, touches = MAIL_LISTS, after = now() + UNDO_MS,
    ))

    suspend fun delete(refs: List<MailRef>): Long = offline.change(Change(
        method = "POST", path = "/api/email/messages/delete", body = refsBody(refs),
        hides = refs.mapTo(HashSet()) { it.key }, touches = MAIL_LISTS, after = now() + UNDO_MS,
    ))

    suspend fun spam(refs: List<MailRef>, spam: Boolean): Long = offline.change(Change(
        method = "POST", path = "/api/email/messages/spam", body = JsonObject(refsBody(refs) + ("spam" to JsonPrimitive(spam))),
        hides = refs.mapTo(HashSet()) { it.key }, touches = MAIL_LISTS, after = now() + UNDO_MS,
    ))

    private fun refsBody(refs: List<MailRef>) = buildJsonObject { putJsonArray("messages") { refs.forEach { r -> addJsonObject { ref(r) } } } }
    private fun kotlinx.serialization.json.JsonObjectBuilder.ref(r: MailRef) {
        put("account_id", r.account); put("mailbox", r.mailbox); put("uid", r.uid)
    }

    suspend fun searchMail(q: String = "", addresses: List<String> = emptyList(), limit: Int = 30): List<Mail> =
        client.read<MailFound>(client.url("/api/email/search", "q" to q.ifBlank { null }, "addrs" to addresses.joinToString(",").ifEmpty { null }, "limit" to limit)).messages

    /** The newest of what is found, or those that come [after] one of them. */
    suspend fun searchMail(q: MailQuery, after: Mail? = null, limit: Int = PAGE): MailFound = client.read(client.url(
        "/api/email/search", "q" to q.words.trim().ifEmpty { null }, "addrs" to q.addresses.joinToString(",").ifEmpty { null },
        "account_id" to q.place?.account, "mailbox" to q.place?.mailbox, "folder_id" to q.place?.folder, "date_from" to q.from, "date_to" to q.until, "unread_only" to (if (q.unread) true else null),
        "cursor_sent_at" to after?.sentAt, "cursor_rowid" to after?.rowid, "limit" to limit,
    ))

    suspend fun locate(messageId: String): MailRef = client.read(client.url("/api/email/locate", "mid" to messageId))
    suspend fun knownAddresses(q: String): List<String> = client.read<Addresses>(client.url("/api/email/suggest-addrs", "q" to q)).addrs

    /**
     * Sends a mail. It is not put in line: the user is told when it did not go. The server holds it for [HOLD_S], in which
     * [takeBack] stops it; null when it is sent already (a server from before that).
     */
    suspend fun send(mail: OutgoingMail, identity: Identity): Held? {
        val form = MultipartBody.Builder().setType(MultipartBody.FORM)
            .addFormDataPart("identity_id", identity.id)
            .addFormDataPart("envelope_to", addressArray(mail.to))
            .addFormDataPart("envelope_cc", addressArray(mail.cc))
            .addFormDataPart("envelope_bcc", addressArray(mail.bcc))
            .addFormDataPart("raw_mime", "message.eml", mail.mime(identity, draft = false).toRequestBody(RFC822))
        mail.draftId?.let { form.addFormDataPart("draft_message_id", it) }
        mail.forwards?.let { form.addFormDataPart("forwards", it) }
        form.addFormDataPart("hold", "$HOLD_S")
        return client.send("POST", client.url("/api/email/send-raw"), form.build()).ifBlank { null }?.let { json.decodeFromString<Held>(it) }
    }

    /** Stops a mail the server holds; false when it is too late. */
    suspend fun takeBack(mail: Held): Boolean = try {
        client.send("DELETE", client.url("/api/email/outgoing", "id" to mail.id), null as JsonElement?)
        true
    } catch (e: HttpError) {
        if (e.status != 404) throw e
        false
    }

    /** Keeps a mail in the account's drafts folder, in place of the copy kept before. */
    suspend fun saveDraft(mail: OutgoingMail, identity: Identity): DraftSaved {
        val form = MultipartBody.Builder().setType(MultipartBody.FORM)
            .addFormDataPart("identity_id", identity.id)
            .addFormDataPart("raw_mime", "draft.eml", mail.mime(identity, draft = true).toRequestBody(RFC822))
        return json.decodeFromString(client.send("POST", client.url("/api/email/draft"), form.build()))
    }

    /** Deletes a draft's copies in the drafts folder; none is no error. */
    suspend fun dropDraft(identity: String, messageId: String) {
        client.send("DELETE", client.url("/api/email/draft", "identity_id" to identity, "message_id" to messageId), null as JsonElement?)
    }

    private fun addressArray(list: List<String>) = buildJsonArray { list.forEach { a -> MailAddress.bare(a)?.let { add(it) } } }.toString()

    // ── Diagrams ─────────────────────────────────────────────────────────────

    /** A D2 diagram drawn by the server (its diagrams.rs), or what is wrong with it; kept on the phone. */
    suspend fun diagram(text: String, dark: Boolean): Drawing {
        val key = Drawing.key(text, dark)
        offline.note(key)?.let { return json.decodeFromString(it) }
        val answer = client.send("POST", client.url("/api/diagram"), buildJsonObject { put("text", text); put("dark", dark) })
        val drawing = json.decodeFromString<Drawing>(answer)
        offline.note(key, answer)
        offline.trim("note:d2:", 100)
        return drawing
    }

    /** A Mermaid diagram, which [draw] draws on the phone; kept there as D2's are. */
    suspend fun diagram(text: String, dark: Boolean, width: Int, draw: suspend () -> Drawing): Drawing {
        val key = Drawing.key(text, dark, "mermaid-$width")
        offline.note(key)?.let { return json.decodeFromString(it) }
        val drawing = draw()
        offline.note(key, json.encodeToString(Drawing.serializer(), drawing))
        offline.trim("note:mermaid-", 100)
        return drawing
    }

    /** A page's formulas, which [layOut] lays out on the phone; kept there, but for those of an encrypted wiki (`secret`). */
    suspend fun formulas(texts: List<FormulaText>, secret: Boolean, layOut: suspend (List<FormulaText>) -> List<Formula>): List<Formula> {
        if (secret) return layOut(texts)
        val key = formulasKey(texts)
        offline.note(key)?.let { return json.decodeFromString(it) }
        val formulas = layOut(texts)
        // (one that failed is tried again)
        if (formulas.none { it == Formula() }) { offline.note(key, json.encodeToString(ListSerializer(Formula.serializer()), formulas)); offline.trim("note:formulas", 100) }
        return formulas
    }

    // ── Calendar ─────────────────────────────────────────────────────────────

    val calendars = Query("calendars", ListSerializer(Calendar.serializer()), "/api/calendars")
    fun events(start: LocalDate, end: LocalDate) = Query(
        "events:$start:$end", ListSerializer(DayEvents.serializer()), "/api/events",
        listOf("start" to "$start", "end" to "$end", "tz" to tz),
    )

    suspend fun findEvent(uid: String, on: String?): Event = client.read(client.url("/api/event/locate", "uid" to uid, "on" to on, "tz" to tz))
    suspend fun searchEvents(q: String): List<Event> = client.read(client.url("/api/search", "q" to q))

    /** Saves an event, a new one too. It is not put in line: the user is told when it did not work, and has what they wrote. */
    suspend fun saveEvent(e: EventDraft): String {
        val form = FormBody.Builder().apply { for ((name, value) in e.fields(zone())) add(name, value) }.build()
        return json.decodeFromString<Saved>(client.send("POST", client.url("/api/event"), form)).uid
    }
    @Serializable private data class Saved(val uid: String = "")

    /** Mails the guests of a saved event of the user's: an invitation, what changed, or that they are no longer asked. Returns how many. */
    suspend fun invite(uid: String, into: Calendar, identity: Identity, lang: String): Int = json.decodeFromString<Told>(client.send("POST", client.url("/api/event/invite"), buildJsonObject {
        put("account_id", into.account); put("calendar_href", into.href); put("uid", uid); put("identity_id", identity.id); put("tz", tz); put("lang", lang)
    })).run { invited.size + removed.size }
    @Serializable private data class Told(val invited: List<String> = emptyList(), val removed: List<String> = emptyList())

    /** The events of a calendar file, and which of them the calendar has already; a 400 when there are none, or too many. */
    suspend fun fileEvents(file: ByteArray, into: Calendar): List<FileEvent> = json.decodeFromString(client.send("POST", client.url("/api/import/preview"), calendarFile(file, into).build()))

    /** Puts a calendar file's events into a calendar; `mail` is the one it came with, which then shows them. Nobody is invited or answered by it. */
    suspend fun addEvents(file: ByteArray, into: Calendar, mail: MailRef? = null): Imported {
        val form = calendarFile(file, into)
        if (mail != null) form.addFormDataPart("email_account_id", mail.account).addFormDataPart("email_mailbox", mail.mailbox).addFormDataPart("email_uid", "${mail.uid}")
        return json.decodeFromString(client.upload(client.url("/api/import"), form.build()))
    }

    private fun calendarFile(file: ByteArray, into: Calendar) = MultipartBody.Builder().setType(MultipartBody.FORM)
        .addFormDataPart("account_id", into.account).addFormDataPart("calendar_href", into.href)
        .addFormDataPart("file", "events.ics", readText(file).toRequestBody("text/calendar; charset=utf-8".toMediaType()))

    /** What a mail's calendar file invites to, or which guest answers with it; neither for any other. It is asked for each time: the answer depends on the calendar. */
    suspend fun invitation(file: ByteArray, mail: MailRef): MailedInvitation = invitation("/api/invitation", file, mail) { }

    /** Notes a guest's answer in the event. */
    suspend fun noteReply(file: ByteArray, mail: MailRef): GuestReply? = invitation("/api/invitation/reply", file, mail) { }

    /** Answers it: the organizer gets a mail, and the event goes to `into` unless a calendar has it; one declined is kept in none. */
    suspend fun answerInvitation(file: ByteArray, mail: MailRef, answer: String, into: Calendar?, lang: String): Invitation? = invitation("/api/invitation/answer", file, mail) {
        put("answer", answer); put("lang", lang)
        if (into != null) { put("account_id", into.account); put("calendar_href", into.href) }
    }

    /** Takes a cancelled event out of the calendar. */
    suspend fun removeCancelled(file: ByteArray, mail: MailRef): Invitation? = invitation("/api/invitation/remove", file, mail) { }

    private suspend inline fun <reified T> invitation(path: String, file: ByteArray, mail: MailRef, more: JsonObjectBuilder.() -> Unit): T = json.decodeFromString(client.send("POST", client.url(path), buildJsonObject {
        put("file", readText(file)); put("tz", tz); put("email_account_id", mail.account); put("email_mailbox", mail.mailbox); put("email_uid", mail.uid)
        more()
    }))

    /** An event as the server has it now, the same one of a series; null when it is not there (any more) as it was. */
    suspend fun eventNow(e: Event): Event? = findEvent(e.uid, e.startDate).takeIf { it.key == e.key }

    /** Deletes an event, of a series only this occurrence unless `series`; with `tell` (a language) its guests are mailed that it is off. */
    suspend fun deleteEvent(e: Event, series: Boolean, tell: String? = null): Long = offline.change(Change(
        method = "DELETE", path = "/api/event",
        params = listOfNotNull(
            "uid" to e.uid, "account_id" to e.account, "calendar_href" to e.calendar, "tz" to tz,
            if (e.isRecurring) "scope" to (if (series) "series" else "this_instance") else null,
            if (e.isRecurring && !series) "original_dtstart" to e.recurrenceId else null,
            if (tell != null) "tell" to "true" else null, if (tell != null) "lang" to tell else null,
        ),
        hides = setOf(e.key), touches = listOf("events:"), after = now() + UNDO_MS,
    ))

    // ── Tasks ────────────────────────────────────────────────────────────────

    /** Every open task, and with `done` the completed ones. */
    fun tasks(done: Boolean = false) = Query(
        if (done) "tasks:all" else "tasks:open", ListSerializer(Task.serializer()), "/api/tasks",
        listOf("tz" to tz) + if (done) listOf("completed" to "true") else emptyList(),
    )

    suspend fun tick(t: Task, done: Boolean) {
        val status = if (done) "completed" else "needs-action"
        editTasks { if (it.key == t.key) it.copy(status = status, percent = if (done) 100 else 0) else it }
        offline.change(Change(
            method = "PATCH", path = "/api/task/status", params = listOf("tz" to tz),
            body = buildJsonObject { put("account_id", t.account); put("href", t.href); put("status", status) }, touches = listOf("tasks:"),
        ))
    }

    /** Gives a task another day; its time, if it has one, stays. */
    suspend fun setDay(t: Task, day: LocalDate) {
        val due = t.due
        val time = if (due != null) due.copy(date = "$day") else TaskTime("$day")
        val late = maxOf(0, java.time.temporal.ChronoUnit.DAYS.between(day, LocalDate.now(zone())).toInt())
        editTasks { if (it.key == t.key) it.copy(due = time, daysLate = late) else it }
        offline.change(Change(
            method = "POST", path = "/api/task", params = listOf("tz" to tz),
            body = buildJsonObject { put("account_id", t.account); put("href", t.href); due(time) }, touches = listOf("tasks:"),
        ))
    }

    /** Saves a new task, or what was changed of one. */
    suspend fun saveTask(d: TaskDraft) {
        val body = d.body(zone()) ?: return
        if (d.task != null) d.applied(zone(), LocalDate.now(zone())).let { new -> editTasks { if (it.key == new.key) new else it } }
        offline.change(Change(method = "POST", path = "/api/task", params = listOf("tz" to tz), body = body, touches = listOf("tasks:")))
    }

    suspend fun deleteTask(t: Task): Long = offline.change(Change(
        method = "DELETE", path = "/api/task", params = listOf("account_id" to t.account, "href" to t.href),
        hides = setOf(t.key), touches = listOf("tasks:"), after = now() + UNDO_MS,
    ))

    private suspend fun editTasks(change: (Task) -> Task) {
        for (q in listOf(tasks(), tasks(done = true))) offline.edit(q) { it.map(change) }
    }

    private fun kotlinx.serialization.json.JsonObjectBuilder.due(t: TaskTime) = putJsonObject("due") {
        put("date", t.date)
        put("time", t.time?.let { JsonPrimitive(it) } ?: JsonNull)
        put("tz", t.tz?.let { JsonPrimitive(it) } ?: JsonNull)
    }

    // ── People ───────────────────────────────────────────────────────────────

    val contacts = Query("contacts", Contacts.serializer(), "/api/contacts")
    /** Saves a contact, a new one too, and answers it as it is now. It is not put in line: the user is told when it did not work. */
    suspend fun saveContact(d: ContactDraft): Contact = json.decodeFromString(client.send("POST", client.url("/api/contact"), d.body()))
    suspend fun deleteContact(c: Contact): Long = offline.change(Change(
        method = "DELETE", path = "/api/contact", body = buildJsonObject { put("account_id", c.account); put("uid", c.uid); put("addressbook_href", c.book) },
        hides = setOf(c.key), touches = listOf("contacts"), after = now() + UNDO_MS,
    ))
    /** Makes a contact of what a vCard says ([VCard]). */
    suspend fun addContact(c: Contact, book: AddressBook): Contact = json.decodeFromString(client.send("POST", client.url("/api/contact"), buildJsonObject {
        put("account_id", book.account); put("addressbook_href", book.href); put("fn_name", c.name); put("org", c.org); put("company", c.company)
        for ((name, list) in listOf("emails" to c.emails, "phones" to c.phones)) putJsonArray(name) { for (e in list) addJsonObject { put("value", e.value); put("type_label", e.type); if (e.name.isNotEmpty()) put("name", e.name) } }
        putJsonArray("addresses") { for (a in c.addresses) addJsonObject { put("street", a.street); put("city", a.city); put("region", a.region); put("postal", a.postal); put("country", a.country); put("type_label", a.type) } }
    }))
    val lastTouch get() = Query("lastTouch", ListSerializer(LastTouch.serializer()), "/api/contacts/last-touch", listOf("tz" to tz))
    fun contactEvents(c: List<String>) = Query("contactEvents:${c.sorted().joinToString(",")}", ContactEvents.serializer(), "/api/contact/events", c.map { "email" to it } + ("tz" to tz))
    fun contactMail(c: List<String>) = Query("contactMail:${c.sorted().joinToString(",")}", MailFound.serializer(), "/api/email/search", listOf("addrs" to c.joinToString(","), "limit" to "20"))
    fun photoUrl(c: Contact) = client.url("/api/contact/photo", "account_id" to c.account, "uid" to c.uid, "addressbook_href" to c.book, "v" to c.photoRev)

    // ── Connected ────────────────────────────────────────────────────────────

    /** The wiki pages that link to a mail (its Message-ID), an event, a task or a contact (its UID). */
    fun linkedPages(kind: String, id: String) = Query("linked:$kind:$id", ListSerializer(LinkedPage.serializer()), "/api/linked-pages", listOf("kind" to kind, "id" to id))
    fun mailTasks(messageId: String) = Query("mailTasks:$messageId", ListSerializer(Task.serializer()), "/api/tasks", listOf("mid" to messageId, "tz" to tz))

    // ── Wiki ─────────────────────────────────────────────────────────────────

    val spaces = Query("spaces", Spaces.serializer(), "$WIKI/spaces")
    val sealedSpaces = Query("sealedSpaces", ListSerializer(SealedSpace.serializer()), "/api/wiki/encrypted")
    /** who opens the encrypted ones */
    lateinit var sealed: Sealed
    private fun space(space: String) = if (space.isEmpty()) emptyList() else listOf("space" to space)
    fun tree(space: String) = if (isSealed(space)) Query("${SECRET}tree:$space", Tree.serializer(), "") { sealed.tree(space) } else Query("tree:$space", Tree.serializer(), "$WIKI/collections/pages/tree", space(space))
    /** a page as it is stored: its links to other pages by their ids */
    fun page(space: String, id: String) = if (isSealed(space)) Query("${SECRET}page:$space:$id", Page.serializer(), "") { sealed.page(space, id) } else Query("page:$space:$id", Page.serializer(), "$WIKI/collections/pages/entries/$id", space(space))

    /** the pages of a readable wiki changed last, by title only */
    fun changedLast(space: String) = Query("changedLast:$space", PagesFound.serializer(), "$WIKI/collections/pages/entries", listOf("sort" to "-updated_at", "limit" to "5", "fields" to "title") + space(space))

    suspend fun searchWiki(space: String, q: String): List<WikiHit> =
        if (isSealed(space)) sealed.search(space, q) else client.read<WikiFound>(client.url("$WIKI/search", *space(space).toTypedArray(), "q" to q, "limit" to 20)).items

    suspend fun addPage(space: String, parent: String?, title: String, body: String): Page = if (isSealed(space)) sealed.add(space, parent, title, body) else json.decodeFromString(client.send(
        "POST", client.url("$WIKI/collections/pages/entries", *space(space).toTypedArray()),
        buildJsonObject {
            put("parent_id", parent?.let { JsonPrimitive(it) } ?: JsonNull)
            putJsonObject("data") { put("title", title); put("body", body) }
        }, CMS,
    ))

    /** Saves a page over the version it was opened with; a [HttpError] 409 when somebody saved another meanwhile. */
    suspend fun savePage(space: String, page: Page, title: String, body: String): Page = if (isSealed(space)) sealed.save(space, page.id, page.rev, title.takeIf { it != page.data.title }, body.takeIf { it != page.data.body }) else json.decodeFromString(client.send(
        "PATCH", client.url("$WIKI/collections/pages/entries/${page.id}", *space(space).toTypedArray()),
        buildJsonObject {
            putJsonObject("data") {
                if (title != page.data.title) put("title", title)
                if (body != page.data.body) put("body", body)
            }
        }, CMS + ("If-Match" to "\"${page.rev}\""),
    ))

    /** Gives a page a status, or takes it away: a version like any other, of the page as it is now. */
    suspend fun setStage(space: String, id: String, stage: Stage?): Page {
        val q = page(space, id)
        var tries = 0
        while (true) {
            if (tries > 0 || offline.kept(q) == null) when (val got = offline.refresh(q)) { Fetched.Offline -> throw java.io.IOException("offline"); Fetched.SignedOut -> throw SignedOut(); is Fetched.Failed -> throw got.error; Fetched.Fresh -> {} }
            val rev = offline.kept(q)?.rev ?: throw HttpError(404, "gone")
            try {
                return if (isSealed(space)) sealed.setStage(space, id, rev, stage) else json.decodeFromString(client.send(
                    "PATCH", client.url("$WIKI/collections/pages/entries/$id", *space(space).toTypedArray()),
                    buildJsonObject { putJsonObject("data") { put("stage", stage?.let { JsonPrimitive(it.id) } ?: JsonNull) } }, CMS + ("If-Match" to "\"$rev\""),
                ))
            } catch (e: HttpError) {
                if (e.status != 409 || ++tries == 5) throw e
            }
        }
    }

    /** The pages that link to one. */
    fun links(space: String, id: String) = if (isSealed(space)) Query("${SECRET}links:$space:$id", Linking.serializer(), "") { sealed.links(space, id) } else Query("links:$space:$id", Linking.serializer(), "$WIKI/collections/pages/entries/$id/backlinks", space(space))

    private suspend fun wiki(method: String, path: String, space: String, body: JsonElement? = null, headers: Map<String, String> = CMS, vararg params: Pair<String, String>) =
        client.send(method, client.url("$WIKI/collections/pages/$path", *space(space).toTypedArray(), *params), body, headers)

    /** Moves a page, with those below it, to under [parent] (null: the wiki's top), there after [after] (null: first). */
    suspend fun movePage(space: String, id: String, parent: String?, after: String?) {
        if (isSealed(space)) sealed.move(space, id, parent, after)
        else wiki("POST", "entries/$id/move", space, buildJsonObject { put("parent_id", parent?.let { JsonPrimitive(it) } ?: JsonNull); put("after", after?.let { JsonPrimitive(it) } ?: JsonNull) })
    }

    /** Puts pages in the wiki's trash ([Tree.within]): the deepest go first, since one with pages below it is not deleted. */
    suspend fun deletePages(space: String, ids: List<String>) {
        if (isSealed(space)) sealed.delete(space, ids)
        else for (id in ids.reversed()) unlessGone { wiki("DELETE", "entries/$id", space, null, CMS, "force" to "true") }
    }

    /** Somebody else has done it meanwhile. */
    private suspend fun unlessGone(block: suspend () -> Unit) = try { block() } catch (e: HttpError) { if (e.status != 404) throw e else Unit }

    /** A page's last 100 versions, the newest first. */
    suspend fun versions(space: String, id: String): List<Version> =
        (if (isSealed(space)) sealed.versions(space, id) else client.read<Versions>(client.url("$WIKI/collections/pages/entries/$id/revisions", *space(space).toTypedArray(), "limit" to 100))).items
    suspend fun version(space: String, id: String, rev: Long): Version =
        if (isSealed(space)) sealed.version(space, id, rev) else client.read(client.url("$WIKI/collections/pages/entries/$id/revisions/$rev", *space(space).toTypedArray()))
    /** Makes a version the page again, as a new one over [rev]; a [HttpError] 409 when that is not the page's any more. */
    suspend fun restoreVersion(space: String, id: String, old: Long, rev: Long): Page =
        if (isSealed(space)) sealed.restore(space, id, old, rev) else json.decodeFromString(wiki("POST", "entries/$id/revisions/$old/restore", space, null, CMS + ("If-Match" to "\"$rev\"")))

    /** The pages deleted in the last 30 days. */
    suspend fun trash(space: String): List<Trashed> {
        if (isSealed(space)) return sealed.trash(space).items
        val all = mutableListOf<Trashed>()
        var before: String? = null
        do {
            val some = client.read<Trash>(client.url("$WIKI/collections/pages/trash", *space(space).toTypedArray(), "limit" to 100, "before" to before))
            all += some.items
            before = some.next
        } while (before != null)
        return trashed(all)
    }

    /** Brings a page back with those that were deleted with it: those above first, so that each finds its place. */
    suspend fun untrash(space: String, t: Trashed): Page {
        var first: Page? = null
        for (id in t.ids) try {
            val page: Page = if (isSealed(space)) sealed.untrash(space, id) else json.decodeFromString(wiki("POST", "trash/$id/restore", space))
            if (first == null) first = page
        } catch (e: HttpError) { if (first == null || e.status != 404) throw e }
        return first ?: throw HttpError(404, "gone")
    }

    /** Deletes them for good, those below first: what is left after a failure is still one deletion. */
    suspend fun erase(space: String, t: Trashed) {
        for (id in t.ids.reversed()) unlessGone { if (isSealed(space)) sealed.erase(space, id) else { wiki("DELETE", "trash/$id", space) } }
    }

    /** Puts a file into a wiki: a picture its pages show, a PDF, or one of any other kind, stored as it is and only downloaded. `sent` hears how much has gone. */
    suspend fun upload(space: String, file: WikiUpload, sent: (Long) -> Unit = {}): WikiFile {
        if (isSealed(space)) return sealed.upload(space, file, sent)
        val shown = WikiFiles.isShown(file.type, file.size)
        // (the server stores what comes in parts without looking into it)
        if (!shown && file.size > WikiFiles.MAX) return parts.send(sent) { UploadParts.File(file.name, file.size, space.ifEmpty { "home" }, CMS, file.open) { SealedPieces.plain(it, file.size) } }
        return json.decodeFromString(client.upload(
            client.url("$WIKI/media", *space(space).toTypedArray(), "opaque" to if (shown) null else "true"),
            MultipartBody.Builder().setType(MultipartBody.FORM).addFormDataPart("file", file.name, SizedBody(file.size, sent, file.open)).build(), CMS,
        ))
    }
    private val parts = UploadParts(client)

    /** How large a wiki's file is; null when it is gone, or there is no connection. */
    suspend fun fileSize(url: String): Long? = try { client.size(client.url(url)) } catch (_: java.io.IOException) { null } catch (_: HttpError) { null } catch (_: SignedOut) { null }

    /** What is uploaded into an encrypted wiki in parts; `make` encrypts it, each time it is asked with a key of its own. */
    suspend fun uploadSealed(space: String, sent: (Long) -> Unit, make: suspend () -> SealedPieces.File): WikiFile = parts.send(sent) {
        val file = make()
        UploadParts.File(file.name, SealedPieces.size(file.before, file.size), space.removePrefix("e."), CMS + ("X-Wiki-Key" to "${file.generation}"), file.open) { SealedPieces.parts(it, file.before, file.key, file.size) }
    }

    fun wikiImageUrl(path: String, width: Int) = client.url("/wiki-api/img", "url" to path, "w" to width)

    // ── Keeping it all on the phone ──────────────────────────────────────────

    /** Reads again what the app opens with, and the newest mails' texts, so they are there without a connection. */
    suspend fun sync(): Fetched {
        val first = offline.refresh(accounts)
        if (first != Fetched.Fresh) return first
        coroutineScope {
            val today = LocalDate.now(zone())
            (listOf(user, unread, folders, identities, calendars, contacts, tasks(), spaces, sealedSpaces, origins, ignoredOrigins, problems, storages, events(today, today.plusDays(1))) +
                Months.around(today).map { events(it.first, it.last) })
                .map { async { offline.refresh(it) } }.awaitAll()
        }
        for (space in offline.kept(spaces)?.items.orEmpty()) offline.refresh(tree(space.param))
        for (account in offline.kept(accounts)?.accounts.orEmpty()) {
            offline.refresh(mailboxes(account.id))
            val inbox = mails(MailView(account.id, "INBOX"))
            offline.refresh(inbox)
            for (mail in offline.kept(inbox)?.messages.orEmpty().take(KEPT_MAILS)) hold(mail.ref)
        }
        offline.trim("raw:", 600)
        offline.trim("cid:", 300)
        for (prefix in listOf("mail:", "thread:", "events:", "page:", "contactEvents:", "contactMail:", "linked:", "mailTasks:")) offline.trim(prefix, 400)
        return Fetched.Fresh
    }

    /** Has a mail and its text on the phone. */
    suspend fun hold(ref: MailRef) {
        if (offline.kept(mail(ref)) == null) offline.refresh(mail(ref))
        if (!hasContent(ref)) runCatching { content(ref) }.onFailure { if (it is kotlinx.coroutines.CancellationException) throw it }
    }

    companion object {
        const val PAGE = 50
        const val KEPT_MAILS = 50
        const val UNDO_MS = 5000L
        /** how long the server is asked to hold a mail before it sends it, in seconds */
        const val HOLD_S = 10
        const val SEEN = "\\Seen"
        const val FLAGGED = "\\Flagged"
        /** how the keys of what is decrypted begin */
        const val SECRET = "secret:"

        /** (the number is that of how they are laid out: another one lays out anew what the phone has kept) */
        fun formulasKey(texts: List<FormulaText>) = Drawing.key(json.encodeToString(ListSerializer(FormulaText.serializer()), texts), false, "formulas1")
        const val WIKI = "/wiki-api/admin/api"
        val MAIL_LISTS = listOf("mails:", "unread", "mail:")
        private val CMS = mapOf("X-CMS-Request" to "1")
        private val RFC822 = "message/rfc822".toMediaType()
    }
}

private fun UnreadCounts.plus(account: String, mailbox: String, by: Int): UnreadCounts {
    val boxes = mailboxes[account] ?: return this
    val n = boxes[mailbox] ?: return this
    return copy(mailboxes = mailboxes + (account to boxes + (mailbox to maxOf(0, n + by))))
}
