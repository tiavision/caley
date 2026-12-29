package app.caley.core

import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertIs
import kotlin.test.assertNull
import kotlin.test.assertTrue

class OfflineTest {
    private val web = MockWebServer()
    private var clock = 1_000_000L
    private val seen = CopyOnWriteArrayList<String>()
    /** what the server answers to a write */
    private var write = 200
    private var answer = ""
    private var read = false
    private val store = MemoryStore()
    private val view = MailView("a", "INBOX")

    init {
        web.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                seen += "${request.method} ${request.url.encodedPath}"
                if (request.method != "GET") {
                    if (write == 200) read = true
                    return MockResponse.Builder().code(write).body(answer).build()
                }
                if (request.headers["If-None-Match"] == "\"$read\"") return MockResponse(code = 304)
                return MockResponse.Builder().addHeader("ETag", "\"$read\"")
                    .body("""{"messages":[{"uid":1,"account_id":"a","mailbox":"INBOX","is_read":$read,"flags":[]}],"total":1}""").build()
            }
        }
        web.start()
    }

    private val client = Client(MemoryVault(Tokens(web.url("/").toString().trimEnd('/'), demo = true), "id=x"))
    private val offline = Offline(client, store) { clock }
    private val repo = Repository(client, offline, now = { clock })
    private val mail = Mail(1, "a", "INBOX")

    @AfterTest fun stop() = web.close()

    @Test fun `what somebody else left waiting is not sent once the phone forgot them`() = runBlocking {
        val soon = clock + 1
        repeat(2) { offline.change(Change(method = "PATCH", path = "/api/email/message/flags", after = soon)) }
        clock = soon
        // while the first is on its way another person signs in
        web.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse { seen += request.method; store.clear(); return MockResponse(code = 200, body = "{}") }
        }
        offline.send()
        assertEquals(listOf("PATCH"), seen.toList())
    }

    @Test fun `two people are told apart by their ID, not by their name`() {
        assertTrue(User("a", "Ann").isSame(User("a", "Ann B.")))
        assertFalse(User("a", "Ann").isSame(User("b", "Ann")))
        // an answer from before the server said IDs
        assertFalse(User("", "Ann").isSame(User("b", "Ann")))
        assertTrue(User("", "Ann").isSame(User("", "Ann")))
        assertFalse(User("", "").isSame(User("", "")))
    }

    @Test fun `a change shows at once and survives being offline`() = runBlocking {
        assertEquals(Fetched.Fresh, offline.refresh(repo.mails(view)))
        val address = web.url("/")
        web.close()
        assertEquals(Fetched.Offline, offline.refresh(repo.mails(view)))
        repo.setFlag(mail, view, Repository.SEEN, true)
        assertTrue(offline.watch(repo.mails(view)).first()!!.messages.single().isRead)
        assertEquals(1, offline.waiting.value.size)
        // another run of the app, with a connection again
        val back = MockWebServer().apply { dispatcher = web.dispatcher; start(address.port) }
        val later = Offline(client, store) { clock }
        assertEquals(1, later.waiting.value.size)
        seen.clear()
        later.refresh(repo.mails(view))
        // the change goes first, so what is read has it
        assertEquals(listOf("PATCH /api/email/message/flags", "GET /api/email/messages"), seen.toList())
        assertTrue(later.kept(repo.mails(view))!!.messages.single().isRead)
        assertEquals(emptyList(), later.waiting.value)
        back.close()
    }

    @Test fun `a mail the server could not delete is shown again, and said so`() = runBlocking {
        answer = """{"failed":[{"account_id":"a","mailbox":"INBOX","uid":2}]}"""
        repo.delete(listOf(mail.ref, MailRef("a", "INBOX", 2)))
        val said = launch(start = kotlinx.coroutines.CoroutineStart.UNDISPATCHED) { offline.refused.first() }
        clock += 10_000
        offline.send()
        assertEquals(setOf("a|INBOX|1"), offline.hidden.first())
        said.join()
    }

    @Test fun `a deletion waits until it can no longer be undone`() = runBlocking {
        val id = repo.delete(listOf(mail.ref))
        assertEquals(setOf("a|INBOX|1"), offline.hidden.first())
        offline.refresh(repo.mails(view))
        assertFalse("POST /api/email/messages/delete" in seen)
        assertTrue(offline.undo(id))
        assertEquals(emptySet(), offline.hidden.first())
        repo.delete(listOf(mail.ref))
        clock += Repository.UNDO_MS + 1
        offline.refresh(repo.mails(view))
        assertTrue("POST /api/email/messages/delete" in seen)
        // sent, and still left out: the list on the phone may name it until it is read again
        assertEquals(setOf("a|INBOX|1"), offline.hidden.first())
    }

    @Test fun `a refused change is dropped, said, and what the server has comes back`() = runBlocking {
        offline.refresh(repo.mails(view))
        write = 403
        var said: Refused? = null
        val listening = launch(kotlinx.coroutines.Dispatchers.Unconfined) { said = offline.refused.first() }
        repo.setFlag(mail, view, Repository.SEEN, true)
        listening.join()
        assertEquals(403, said!!.error.status)
        assertEquals(emptyList(), offline.waiting.value)
        assertTrue(offline.kept(repo.mails(view))!!.messages.single().isRead)
        offline.refresh(repo.mails(view))
        assertFalse(offline.kept(repo.mails(view))!!.messages.single().isRead)
    }

    @Test fun `the server's trouble keeps a change, up to a limit`() = runBlocking {
        write = 503
        repo.setFlag(mail, null, Repository.SEEN, true)
        assertEquals(1, offline.waiting.value.size)
        assertIs<Fetched.Failed>(offline.refresh(repo.mails(view)))
        repeat(Offline.MAX_TRIES) { offline.refresh(repo.mails(view)) }
        assertEquals(emptyList(), offline.waiting.value)
    }

    @Test fun `signing out leaves nothing`() = runBlocking {
        offline.refresh(repo.mails(view))
        offline.clear()
        assertNull(offline.watch(repo.mails(view)).first())
    }

    /** What an encrypted wiki says is read by [Sealed], asked of no server under another name, and never in the database. */
    @Test fun decrypted_pages_stay_in_memory() = runBlocking<Unit> {
        var reading: suspend () -> Unit = {}
        repo.sealed = object : Sealed {
            override suspend fun tree(space: String) = Tree(listOf(TreeNode("p", title = "Diary")))
            override suspend fun page(space: String, id: String): Page { reading(); return Page(id, 1, data = PageData("Diary", "secret words")) }
            override suspend fun search(space: String, q: String) = listOf(WikiHit("p", "Diary"))
            override suspend fun add(space: String, parent: String?, title: String, body: String) = Page("n")
            override suspend fun save(space: String, id: String, rev: Long, title: String?, body: String?) = Page(id, rev + 1, data = PageData("title $title", "body $body"))
            override suspend fun setStage(space: String, id: String, rev: Long, stage: Stage?): Page = error("")
            override suspend fun upload(space: String, name: String, type: String, bytes: ByteArray): WikiFile = error("")
            override suspend fun links(space: String, id: String) = Linking()
            override suspend fun move(space: String, id: String, parent: String?, after: String?) = Unit
            override suspend fun delete(space: String, ids: List<String>) = Unit
            override suspend fun versions(space: String, id: String) = Versions()
            override suspend fun version(space: String, id: String, rev: Long) = Version(rev)
            override suspend fun restore(space: String, id: String, old: Long, rev: Long) = Page(id, rev + 1)
            override suspend fun trash(space: String) = Trash()
            override suspend fun untrash(space: String, item: String) = Page(item)
            override suspend fun erase(space: String, item: String) = Unit
        }
        val page = repo.page("e.1", "p")
        assertEquals(Fetched.Fresh, offline.refresh(page))
        assertEquals(Fetched.Fresh, offline.refresh(repo.tree("e.1")))
        offline.edit(page) { it.copy(data = it.data.copy(body = "secret words, ticked")) }
        val shown = offline.kept(page)!!
        assertEquals("secret words, ticked", shown.data.body)
        assertEquals(listOf("p"), repo.searchWiki("e.1", "words").map { it.id })
        // only what changed is handed on
        assertEquals(PageData("title null", "body new"), repo.savePage("e.1", shown, "Diary", "new").data)
        assertEquals(emptyList(), store.keys(""))
        assertEquals(emptyList(), seen.toList())

        offline.forgetSecrets()
        assertNull(offline.kept(page))
        assertNull(offline.watch(page).first())
        // locked while a page was on its way
        reading = { offline.forgetSecrets() }
        offline.refresh(page)
        assertNull(offline.kept(page))
    }

    @Test fun addresses_of_encrypted_wikis() {
        assertTrue(isSealed("e.01MB00MAMK2ES49FGA6G9DZ6F8")); assertFalse(isSealed("")); assertFalse(isSealed("01MB00MAMK2ES49FGA6G9DZ6F8"))
        assertTrue(isSealedFile("/wiki-api/media/01MB00MB92WTK8GJSGTH8MPMAH/8297c0f676e49d8ae57da3a2fb9cdda0.sealed"))
        assertFalse(isSealedFile("/wiki-api/media/01MB00MB92WTK8GJSGTH8MPMAH/garden.png"))
        assertEquals(Target.WikiPage("e.1", "abc", null), Target.of("entry:abc", "https://caley.example", "e.1"))
    }
}
