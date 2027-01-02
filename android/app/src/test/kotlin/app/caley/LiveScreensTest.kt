package app.caley

import android.content.Intent
import android.graphics.Bitmap
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.click
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeLeft
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.unit.dp
import app.caley.core.Linking
import app.caley.core.Trash
import app.caley.core.Version
import app.caley.core.Versions
import app.caley.core.MailAddress
import app.caley.core.MailLine
import app.caley.core.MailView
import app.caley.core.asLines
import app.caley.core.EventDraft
import app.caley.core.OutgoingMail
import app.caley.core.Page
import app.caley.core.PageData
import app.caley.core.Problem
import app.caley.core.Sealed
import app.caley.core.SealedSpace
import app.caley.core.Snippet
import app.caley.core.SnippetPart
import app.caley.core.Stage
import app.caley.core.Target
import app.caley.core.start
import app.caley.core.Tree
import app.caley.core.TreeNode
import app.caley.core.WikiFile
import app.caley.core.WikiHit
import app.caley.core.templates
import app.caley.ui.Nav
import app.caley.ui.formatDay
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeNotNull
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.Shadows.shadowOf
import org.robolectric.shadows.ShadowDialog
import java.io.File

/**
 * Every screen against a running demo server (`DEMO_MODE=true`, `CALEY_TEST_URL=http://localhost:3000`), with a picture
 * of each in build/screens. Left out without a server.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w390dp-h844dp-xhdpi")
@OptIn(ExperimentalTestApi::class)
class LiveScreensTest {
    @get:Rule val rule = createAndroidComposeRule<MainActivity>()
    private val server = System.getenv("CALEY_TEST_URL")?.ifEmpty { null }
    private var prefix = ""

    @Before fun signIn() {
        assumeNotNull(server)
        rule.onNode(hasSetTextAction()).performTextInput(server!!)
        shot("signin")
        tap(rule.activity.getString(R.string.signin_go))
        // (a low screen shows fewer mails)
        if (rule.activity.resources.configuration.screenHeightDp > 700) await("Bob Chen") else await(rule.activity.getString(R.string.calendar))
    }

    private fun shot(name: String) {
        Thread.sleep(700)
        rule.waitForIdle()
        // the whole window, sheets and dialogs over it included
        val views = android.view.inspector.WindowInspector.getGlobalWindowViews()
        rule.runOnUiThread {
            val base = views.first()
            val picture = Bitmap.createBitmap(base.width, base.height, Bitmap.Config.ARGB_8888)
            val canvas = android.graphics.Canvas(picture)
            for (v in views) { val at = IntArray(2); v.getLocationOnScreen(at); canvas.save(); canvas.translate(at[0].toFloat(), at[1].toFloat()); v.draw(canvas); canvas.restore() }
            File("build/screens").mkdirs()
            File("build/screens/$prefix$name.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
    }

    private fun tap(text: String, substring: Boolean = false) = rule.onAllNodesWithText(text, substring).onFirst().performClick()
    private fun tapLabel(label: String) = rule.onNodeWithContentDescription(label).performClick()
    private fun await(text: String) = try { rule.waitUntilAtLeastOneExists(hasText(text, substring = true), 15_000) } catch (e: Throwable) { shot("failed"); throw e }
    private fun back() {
        // a sheet is a window of its own
        val sheet = ShadowDialog.getLatestDialog()?.takeIf { it.isShowing }
        rule.runOnUiThread { @Suppress("DEPRECATION") if (sheet != null) sheet.onBackPressed() else rule.activity.onBackPressedDispatcher.onBackPressed() }
        rule.waitForIdle()
    }

    private fun tour() {
        shot("mail")
        tap("Bob Chen", true); await("Reply"); shot("read")
        tap("Turn into"); await("Task"); shot("turn"); back()
        tap("Reply"); await("Your message"); shot("reply"); back(); back()
        tap("Calendar"); await("Day"); shot("day")
        tap("Month"); shot("month")
        tap("Tasks"); await("To"); shot("tasks")
        tap("Wiki"); await("Work notes"); shot("wiki")
        tap("Home"); await("Pages below"); shot("page"); tap("Edit"); await("Save"); shot("edit"); back()
        back(); tap("Today"); shot("today")
        tapLabel("Settings"); await("Appearance"); shot("settings"); back()
        tapLabel("Search"); await("All people"); shot("search"); rule.onNode(hasSetTextAction()).performTextInput("board"); await("Mail"); shot("found")
        back(); tapLabel("Search"); await("All people"); tap("All people"); await("Alice Brennan"); shot("people")
        tap("Alice Brennan"); await("New note"); shot("person")
    }

    private fun sheets() {
        rule.onAllNodesWithText("Bob Chen", substring = true).onFirst().performTouchInput { longClick() }; await("Select"); shot("held"); tap("Select several"); await("2 selected"); shot("chosen"); back()
        tap("All inboxes"); await("Archive"); shot("folders"); back()
        tap("Urgent", true); await("Reply"); shot("warned")
        tap("Turn into"); tap("Task"); await("Add task"); shot("turn-task"); back()
        tap("Turn into"); tap("Event"); await("Add event"); shot("turn-event"); back()
        tap("Turn into"); tap("Wiki page"); shot("turn-page"); tap("New", true); await("Add page"); shot("turn-page2"); back(); back()
        tap("Tasks"); await("Overdue"); tapLabel("New task"); await("Add task"); shot("new-task"); back()
        tap("Renew the conference badge"); shot("task"); back()
        tap("Calendar"); tapLabel("New event"); await("Add event"); shot("new-event"); back()
        // (what there is depends on the weekday)
        val today = java.time.LocalDate.now()
        val caley = (rule.activity.application as CaleyApp).caley
        runBlocking { caley.repo.events(today, today.plusDays(1)).let { caley.offline.refresh(it); caley.offline.kept(it) } }?.firstOrNull { it.date == "$today" }?.events?.firstOrNull()?.let { tap(it.summary); shot("event"); back() }
        tap("Wiki"); await("Travel"); rule.onAllNodesWithContentDescription("Show the pages below", substring = true).onFirst().performClick(); shot("unfolded")
    }

    @Test fun `links in a mail are shown as links`() {
        val res = rule.activity.resources
        fun text() = rule.onNodeWithContentDescription(res.getString(R.string.your_message))
        fun shown() = text().fetchSemanticsNode().config[androidx.compose.ui.semantics.SemanticsProperties.EditableText].text
        tapLabel(res.getString(R.string.new_message)); await(res.getString(R.string.your_message))
        text().performTextInput("Hi Bob,\nsee ")
        rule.onNodeWithContentDescription(res.getString(R.string.link)).performClick(); await("Address")
        shot("link-new")
        rule.onNode(hasText("Address") and hasSetTextAction()).performTextInput("no address")
        tap("Save"); await(res.getString(R.string.link_no_address))
        rule.onNode(hasText("Address") and hasSetTextAction()).performTextReplacement("caley.example/plan_a")
        rule.onNode(hasText("Text") and hasSetTextAction()).performTextInput("the plan")
        shot("link-filled")
        tap("Save"); rule.waitForIdle(); assertEquals("Hi Bob,\nsee the plan", shown())
        await("https://caley.example/plan_a")
        shot("link-in-mail")
        // the key deletes a character of its words, not a sign of the Markdown
        text().performKeyInput { pressKey(androidx.compose.ui.input.key.Key.Backspace) }
        assertEquals("Hi Bob,\nsee the pla", shown())
        tap("https://caley.example/plan_a"); await("Remove link"); shot("link-edit")
        tap("Remove link"); rule.waitForIdle(); assertEquals("Hi Bob,\nsee the pla", shown())
        rule.onAllNodesWithText("https://caley.example/plan_a").assertCountEquals(0)
    }

    /** Signing in once more: as oneself everything stays, as somebody of the same name nothing of the one before does. */
    @Test fun another_person_of_the_same_name() {
        val caley = rule.activity.caley
        val opened = File(rule.activity.cacheDir, "attachments/bill.pdf")
        fun signIn() { caley.enterAt(server!!) { true }; rule.waitUntil(15_000) { shadowOf(android.os.Looper.getMainLooper()).idle(); caley.entering.value == Entering.Idle } }
        // (one that waits for its time, as an undo has it)
        runBlocking { caley.offline.change(app.caley.core.Change(method = "PATCH", path = "/api/nothing", after = Long.MAX_VALUE)) }
        opened.apply { parentFile!!.mkdirs() }.writeText("x")
        signIn()
        assertEquals(1, caley.offline.waiting.value.size)
        assertTrue(opened.exists())
        // what the phone has is of another (said until the sign-in's own reading of everything is over)
        runBlocking {
            do { caley.offline.edit(caley.repo.user) { it.copy(id = "another") }; Thread.sleep(1500) } while (caley.offline.kept(caley.repo.user)?.id != "another")
        }
        signIn()
        assertEquals(0, caley.offline.waiting.value.size)
        assertFalse(opened.exists())
        assertEquals(SignedIn.YES, caley.signedIn.value)
        await("Bob Chen")
    }

    /** Half way back: the page before is there already, whole, and covered by the one that goes. */
    @Test @Config(qualifiers = "+night") fun going_back() {
        prefix = "back-"
        tap("Wiki"); await("Work notes"); tap("Home"); await("Pages below"); tap("Recipes"); await("Sourdough"); shot("0")
        rule.mainClock.autoAdvance = false
        for (to in listOf("Pages below", "Work notes")) {
            rule.runOnUiThread { rule.activity.onBackPressedDispatcher.onBackPressed() }
            rule.mainClock.advanceTimeByFrame(); rule.mainClock.advanceTimeBy(96)
            rule.onAllNodesWithText(to).onFirst().assertExists()
            shot("$to-half"); rule.mainClock.advanceTimeBy(1000); shot("$to-there")
        }
    }

    /** A narrow phone, long words, large type: every action of an open mail is there whole, and deleting it takes it out of the list. */
    @Test @Config(qualifiers = "+de-w360dp-h780dp", fontScale = 1.3f) fun deleting_what_is_open() {
        prefix = "narrow-"
        tap("Bob Chen", true); await("Antworten"); shot("read")
        val screen = rule.onAllNodes(isRoot()).onFirst().getUnclippedBoundsInRoot()
        for (label in listOf("Archivieren", "Löschen")) {
            val at = rule.onNodeWithContentDescription(label).getUnclippedBoundsInRoot()
            assertTrue("$label: $at", at.right - at.left >= 48.dp && at.right <= screen.right && at.left >= screen.left)
        }
        tapLabel("Löschen"); await("Rückgängig"); shot("deleted")
        rule.onAllNodesWithText("Bob Chen", substring = true).assertCountEquals(0)
        tap("Rückgängig"); await("Bob Chen")
    }

    @Test @Config(qualifiers = "+night") fun image_sources() {
        prefix = "images-"
        val app = (rule.activity.application as CaleyApp).caley
        runBlocking { for (o in Newsletter.sources) app.repo.forgetImages(o) }
        val mail = runBlocking { Newsletter.put(app.client) }
        app.openings.trySend(Opening.To(Target.of("/mail/?account_id=${mail.account}&mailbox=${mail.mailbox}&uid=${mail.uid}", server!!)!!))
        await("Images from 3 other sites"); shot("read")
        tap("Choose"); await("Not loaded"); shot("sources")
        tapLabel("Ignore img0.shop.example"); await("Ignored")
        rule.onAllNodesWithText("Load").onFirst().performClick(); await("Loaded"); shot("chosen")
        assertEquals(listOf(Newsletter.sources[1]), runBlocking { app.offline.kept(app.repo.origins) }!!.origins)
        assertEquals(listOf(Newsletter.sources[0]), runBlocking { app.offline.kept(app.repo.ignoredOrigins) }!!.origins)
        // one is left to ask about
        back(); await("Images from img2.shop.example"); shot("left")
        back(); tap("Today"); tapLabel("Settings"); await("Image sources"); shot("settings"); tap("Image sources"); await("img1.shop.example"); shot("all")
        tapLabel("Remove img0.shop.example"); tapLabel("Remove img1.shop.example")
        rule.waitUntil(15_000) { app.offline.kept(app.repo.origins)!!.origins.isEmpty() && app.offline.kept(app.repo.ignoredOrigins)!!.origins.isEmpty() }
    }

    /** Encrypted wikis as they look closed and open; what opens them (a web view, a passkey) is played here, the real way is PhoneTest's. */
    @Test @Config(qualifiers = "+de-night") fun encrypted_wikis() {
        prefix = "sealed-"
        val app = (rule.activity.application as CaleyApp).caley
        val space = runBlocking {
            if (app.client.read<List<SealedSpace>>(app.client.url("/api/wiki/encrypted")).isEmpty()) app.client.send("POST", app.client.url("/api/wiki/encrypted"), buildJsonObject { put("name", "Tagebuch") })
            app.offline.refresh(app.repo.sealedSpaces)
            app.offline.kept(app.repo.sealedSpaces)!!.first().asSpace()
        }
        val body = "Der Schlüssel liegt unter dem dritten Topf.\n\n- [ ] Rosen gießen\n- [x] Mohn säen\n\n```d2\na -> b\n```\n"
        app.repo.sealed = object : Sealed {
            override suspend fun tree(space: String) = Tree(listOf(TreeNode("g", title = "Garten"), TreeNode("s", "g", "Samen"), TreeNode("r", title = "Reisen")))
            override suspend fun page(space: String, id: String) = Page(id, 1, data = PageData(if (id == "g") "Garten" else "Samen", body))
            override suspend fun search(space: String, q: String) = listOf(WikiHit("s", "Samen", snippet = Snippet(listOf(SnippetPart("Mohn, in der blauen Dose.")))))
            override suspend fun add(space: String, parent: String?, title: String, body: String) = Page("n")
            override suspend fun save(space: String, id: String, rev: Long, title: String?, body: String?) = Page(id, rev + 1)
            override suspend fun setStage(space: String, id: String, rev: Long, stage: Stage?) = Page(id, rev + 1)
            override suspend fun upload(space: String, file: app.caley.core.WikiUpload, sent: (Long) -> Unit) = WikiFile("/wiki-api/media/1/x.sealed", file.type)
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
        tap("Wiki"); await("Work notes"); tap("Mein Wiki"); await(space.name); shot("wikis"); tap(space.name)
        await("Tresor"); shot("closed")
        app.encryption.state.value = VaultState(exists = true, member = true); await("Entsperre es"); shot("locked")
        val asked = WikiLock.Asked("Alice Brennan", "alice@acme.example", "8f3a1c5b9d7e2f4a6b8c0d1e3f5a7b9c1d3e5f70", listOf("Alice <alice@acme.example>"), "", "Vergleiche den Fingerabdruck mit der Person.", "Diesem Schlüssel vertrauen und öffnen")
        app.sealed.locks.value = mapOf(space.param to WikiLock("offer", "Jemand hat dir den Schlüssel zu diesem Wiki gegeben.", asked))
        app.encryption.state.value = VaultState(exists = true, member = true, unlocked = true)
        await("Alice Brennan"); shot("offer")
        app.sealed.locks.value = mapOf(space.param to WikiLock("open"))
        await("Garten"); shot("open")
        tap("Garten"); await("dritten Topf"); shot("page")
        tap("Erinnere mich"); await("unverschlüsselt"); shot("remind"); back(); back()
        tapLabel("Suchen"); rule.onNode(hasSetTextAction()).performTextInput("mohn"); await("blauen Dose"); shot("found")
        // locked: nothing of it stays on the screen
        app.encryption.state.value = VaultState(exists = true, member = true)
        await("Entsperre es"); rule.onAllNodesWithText("Samen").assertCountEquals(0); shot("locked-again")
        back(); app.settings.space = ""
        // the words of a search for everything are not taken into them by themselves
        tap("Heute"); tapLabel("Suchen"); rule.onNode(hasSetTextAction()).performTextInput("board"); await("In ${space.name} suchen"); shot("everything")
    }

    private fun wikiTools() {
        fun s(id: Int) = rule.activity.getString(id)
        val app = (rule.activity.application as CaleyApp).caley
        val name = "Plan ${System.nanoTime()}"
        val page = runBlocking {
            val tree = app.repo.tree("")
            app.offline.refresh(tree)
            if (app.offline.kept(tree)!!.templates().isEmpty()) app.repo.addPage("", app.repo.addPage("", null, "Templates", "").id, "Meeting", "## Who\n\n## What\n")
            app.repo.addPage("", null, name, "First line")
        }
        tap(s(R.string.wiki)); await(name); tap(name); await("First line")
        tapLabel(s(R.string.status)); await(s(R.string.stage_waiting)); shot("status"); tap(s(R.string.stage_waiting))
        rule.waitUntil(15_000) { runBlocking { app.client.read<Page>(app.client.url("/wiki-api/admin/api/collections/pages/entries/${page.id}")).data.stage == "waiting" } }
        await(s(R.string.stage_waiting)); shot("with-status")
        tap(s(R.string.edit)); await(s(R.string.save)); shot("edit")
        tapLabel(s(R.string.link_to)); await(s(R.string.link_find)); shot("link")
        rule.onAllNodes(hasSetTextAction()).onLast().performTextInput("board"); await("Prepare the board slides"); shot("linked"); tap("Prepare the board slides")
        await("](/tasks/?uid=")
        tapLabel(s(R.string.add_file)); await(s(R.string.take_photo)); shot("file"); tap(s(R.string.files))
        val shadow = shadowOf(rule.activity)
        val uri = android.net.Uri.parse("content://files.example/1")
        shadowOf(rule.activity.contentResolver).registerInputStreamSupplier(uri) { java.util.Base64.getDecoder().decode("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7").inputStream() }
        rule.runOnUiThread { shadow.receiveResult(shadow.nextStartedActivityForResult.intent, android.app.Activity.RESULT_OK, android.content.Intent().setData(uri)) }
        await("![file](/wiki-api/media/"); shot("added")
        tap(s(R.string.save)); await(s(R.string.changed).substringBefore(" %")); shot("saved"); back()
        // an attachment and a mail's text go into a page that is made from a template
        tap(s(R.string.mail)); await("Bob Chen")
        val mail = runBlocking {
            val view = app.repo.mails(MailView(account = "demo-work", mailbox = "INBOX"), 50)
            app.offline.refresh(view); app.offline.kept(view)!!.messages.first { it.hasAttachments && it.uid !in setOf(15L, 16L) }
        }
        rule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(mail.subject!!, substring = true)); tap(mail.subject!!, true)
        await(s(R.string.reply)); tap(s(R.string.turn_into)); tap(s(R.string.wiki_page)); await(s(R.string.attachments)); shot("mail")
        tap(s(R.string.new_page)); await(s(R.string.template)); shot("new"); tap("Meeting")
        // the title of a page that is there already is refused, another one taken
        rule.onAllNodes(hasSetTextAction()).onLast().performTextReplacement(name); tap(s(R.string.add_page)); await(s(R.string.title_taken)); shot("taken")
        rule.onAllNodes(hasSetTextAction()).onLast().performTextReplacement("$name mail"); tap(s(R.string.add_page)); await("## Who")
        rule.onAllNodesWithText(mail.attachmentName(app), substring = true).onFirst().assertExists(); shot("made")
    }
    private fun app.caley.core.Mail.attachmentName(caley: Caley) = runBlocking { val q = caley.repo.mail(ref); caley.offline.refresh(q); caley.offline.kept(q)!!.attachments.first().filename }

    @Test fun wiki_tools() { prefix = "tools-"; wikiTools() }
    @Test @Config(qualifiers = "+de-w360dp-h780dp-night", fontScale = 1.3f) fun wiki_tools_on_a_small_phone() { prefix = "tools-de-"; wikiTools() }

    /** A page with one below it and one that links to it: moved, its history, deleted, brought back, deleted for good. */
    private fun wikiPages() {
        fun s(id: Int, vararg args: Any) = rule.activity.getString(id, *args)
        val app = (rule.activity.application as CaleyApp).caley
        val name = "Attic ${System.nanoTime()}"
        fun tree() = runBlocking { app.offline.refresh(app.repo.tree("")); app.offline.kept(app.repo.tree(""))!!.items }
        val page = runBlocking {
            val first = app.repo.addPage("", null, name, "Boxes by the window")
            app.repo.addPage("", first.id, "$name shelf", "Lamps")
            app.repo.addPage("", null, "$name plan", "See [it](entry:${first.id})")
            app.repo.savePage("", first, name, "Boxes by the door")
        }
        val home = tree().first { it.title == "Travel" }
        fun row(text: String) { rule.onAllNodes(hasScrollToNodeAction()).onFirst().performScrollToNode(hasText(text)); tap(text) }
        fun menu(item: Int) { tapLabel(s(R.string.more)); await(s(item)); shot("menu"); tap(s(item)) }
        tap(s(R.string.wiki)); await("Travel"); rule.waitUntil(15_000) { rule.onAllNodes(hasScrollToNodeAction()).fetchSemanticsNodes().isNotEmpty() }
        row(name); await("Boxes by the door"); await(s(R.string.linked_from)); await("$name plan"); shot("page")

        menu(R.string.move); await(s(R.string.wiki_top)); shot("move")
        rule.onAllNodesWithText("Travel").onLast().performScrollTo().performClick()
        // (with pages below it already it asks for the place)
        if (tree().any { it.parent == home.id }) { await(s(R.string.place_first)); shot("place"); tap(s(R.string.place_first)) }
        rule.waitUntil(15_000) { tree().first { it.id == page.id }.parent == home.id }
        await("Travel"); shot("moved")

        menu(R.string.history); await(s(R.string.version_now)); shot("history")
        val versions = runBlocking { app.repo.versions("", page.id) }
        assertTrue(versions.size >= 2)
        rule.onAllNodes(hasClickAction()).onLast().performClick(); await("Boxes by the window"); shot("version"); tap(s(R.string.restore))
        await(s(R.string.version_restored)); await("Boxes by the window"); shot("restored")

        menu(R.string.delete); await(s(R.string.delete_page_text)); shot("delete"); rule.onAllNodesWithText(s(R.string.delete)).onLast().performClick()
        await(s(R.string.page_deleted)); assertTrue(tree().none { it.id == page.id || it.title == "$name shelf" })
        rule.waitUntil(15_000) { rule.onAllNodes(hasScrollToNodeAction()).fetchSemanticsNodes().isNotEmpty() }
        row(s(R.string.trash)); await(name); shot("trash"); tap(name); await(s(R.string.restore)); shot("trashed"); tap(s(R.string.restore))
        await("Boxes by the window"); assertEquals(home.id, tree().first { it.id == page.id }.parent); assertEquals(page.id, tree().first { it.title == "$name shelf" }.parent)

        runBlocking { app.repo.deletePages("", listOf(page.id, tree().first { it.title == "$name shelf" }.id)) }
        back(); await(s(R.string.wiki)); row(s(R.string.trash)); await(name); tap(name); await(s(R.string.erase)); tap(s(R.string.erase)); await(s(R.string.erase_text)); shot("erase"); tap(s(R.string.erase))
        rule.waitUntil(15_000) { runBlocking { app.repo.trash("") }.none { it.title == name } }
    }
    @Test fun wiki_pages() { prefix = "pages-"; wikiPages() }
    @Test @Config(qualifiers = "+de-w360dp-h780dp-night", fontScale = 1.3f) fun wiki_pages_on_a_small_phone() { prefix = "pages-de-"; wikiPages() }

    private fun mailSearch() {
        fun s(id: Int, vararg args: Any) = rule.activity.getString(id, *args)
        fun none(text: String) = rule.waitUntil(15_000) { rule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isEmpty() }
        val word = rule.onNode(hasSetTextAction())
        tapLabel(s(R.string.search)); await(s(R.string.search_all_text)); shot("empty")
        word.performTextInput("invoice"); await("2405"); shot("found")
        // from a mail back to the same results
        tap("2405", true); await(s(R.string.reply)); back(); await("2405")
        tap(s(R.string.all_mail)); await(s(R.string.mailboxes)); shot("places"); rule.onAllNodesWithText(s(R.string.sent)).onFirst().performScrollTo().performClick()
        none("2405"); shot("sent")
        tap(s(R.string.sent)); await(s(R.string.mailboxes)); tap(s(R.string.all_mail)); await("2405")
        word.performTextReplacement("")
        tap(s(R.string.from_or_to)); await(s(R.string.name_or_address)); rule.onAllNodes(hasSetTextAction()).onLast().performTextInput("bob"); shot("who"); tap("Bob Chen")
        await("Bob Chen"); shot("person")
        rule.onNodeWithText(s(R.string.any_time)).performScrollTo().performClick(); await(s(R.string.when_sent)); shot("when"); tap(s(R.string.touch_month)); await(s(R.string.since, "").trim()); shot("since")
        rule.onNodeWithText(s(R.string.unread)).performScrollTo().performClick(); shot("unread")
        back(); await(s(R.string.all_inboxes))
    }
    /** A conversation: one line, which a tap unfolds and opens; folded again; one line per mail with the setting off. */
    private fun conversations() {
        val app = (rule.activity.application as CaleyApp).caley
        fun s(id: Int, vararg args: Any) = rule.activity.getString(id, *args)
        fun none(text: String) = rule.waitUntil(15_000) { rule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isEmpty() }
        val list = app.repo.mails(MailView("demo-work", "INBOX"))
        val talk = runBlocking { app.offline.refresh(list); app.offline.kept(list)!!.messages }.asLines().first { it.kind == MailLine.Kind.TALK && null in it.who }
        val who = talk.who.joinToString { it ?: s(R.string.me) }
        tap(s(R.string.mail)); await("Alice Brennan")
        val rows = { rule.onNode(hasScrollToNodeAction()) }
        rows().performScrollToNode(hasText(who, substring = true)); shot("folded")
        tap(who, true); await(s(R.string.reply)); back(); await(who); rows().performScrollToNode(hasText(s(R.string.to, "").trim(), substring = true)); shot("unfolded")
        rows().performScrollToNode(hasText(who, substring = true)); tap(who, true); none(s(R.string.to, "James"))
        rule.onNodeWithText(who, substring = true).performTouchInput { longClick() }; await(s(R.string.select_several)); shot("sheet"); tap(s(R.string.select_several))
        await(rule.activity.resources.getQuantityString(R.plurals.chosen, talk.mails.size, talk.mails.size)); shot("chosen"); back()
        fun set(on: Boolean) = runBlocking { app.repo.groupMails(on); app.topics.emit(Topic.MAIL) }
        try { set(false); none(who); shot("off") } finally { set(true) }
        await(who)
    }
    @Test fun mail_conversations() { prefix = "talks-"; conversations() }
    @Test @Config(qualifiers = "+de-w360dp-h780dp-night", fontScale = 1.3f) fun mail_conversations_on_a_small_phone() { prefix = "talks-de-"; conversations() }

    @Test fun mail_search() { prefix = "search-"; mailSearch() }
    @Test @Config(qualifiers = "+de-w360dp-h780dp-night", fontScale = 1.3f) fun mail_search_on_a_small_phone() { prefix = "search-de-"; mailSearch() }

    private fun problemsAndLinks() {
        fun s(id: Int, vararg args: Any) = rule.activity.getString(id, *args)
        val app = (rule.activity.application as CaleyApp).caley
        rule.waitUntil(15_000) { runBlocking { app.offline.kept(app.repo.problems) != null && app.offline.kept(app.repo.storages) != null } }
        val one = Problem("mail", "demo-work", "demo@work.example", "sign_in", null, "LOGIN failed: [AUTHENTICATIONFAILED] Invalid credentials", System.currentTimeMillis())
        runBlocking { app.offline.edit(app.repo.problems) { listOf(one) } }
        await(s(R.string.problem_mail, "demo@work.example")); shot("problem")
        runBlocking { app.offline.edit(app.repo.problems) { listOf(one, one.copy(kind = "calendars", subject = "1", name = "Nextcloud", reason = "unreachable", item = "Family")) } }
        await(s(R.string.problems_n, "2")); tap(s(R.string.problems_n, "2")); await(s(R.string.why_unreachable)); tap(s(R.string.details)); shot("problems")
        // (the server knows of none: what it says replaces them)
        tap(s(R.string.try_again)); rule.waitUntil(15_000) { runBlocking { app.offline.kept(app.repo.problems)!!.isEmpty() } }
        rule.waitUntil(15_000) { rule.onAllNodesWithText(s(R.string.problems_n, "2")).fetchSemanticsNodes().isEmpty() }

        tapLabel(s(R.string.new_message)); await(s(R.string.your_message))
        tapLabel(s(R.string.attach)); await(s(R.string.attach_phone)); shot("attach"); tap(s(R.string.attach_from, "Cloud"))
        await("Documents"); shot("storage"); tap("Documents"); await("Offer Acme Corp.txt"); tap("Offer Acme Corp.txt"); shot("ticked"); tap(s(R.string.storage_attach, "1"))
        rule.waitUntil(15_000) { rule.onAllNodesWithText(s(R.string.storage_attach, "1")).fetchSemanticsNodes().isEmpty() }; await("Offer Acme Corp.txt")
        fun pick(uri: String, bytes: Int) {
            tapLabel(s(R.string.attach)); await(s(R.string.attach_phone)); tap(s(R.string.attach_phone))
            val shadow = shadowOf(rule.activity)
            shadowOf(rule.activity.contentResolver).registerInputStreamSupplier(android.net.Uri.parse(uri)) { ByteArray(bytes).inputStream() }
            rule.runOnUiThread { shadow.receiveResult(shadow.nextStartedActivityForResult.intent, android.app.Activity.RESULT_OK, android.content.Intent().setData(android.net.Uri.parse(uri))) }
        }
        // one that a mail holds, though not everywhere; its place takes a link
        pick("content://files.example/6", 6 * 1024 * 1024); await(s(R.string.link_instead)); shot("large"); tap(s(R.string.link_instead)); await("/f/"); shot("linked")
        rule.onAllNodesWithText(s(R.string.link_instead)).assertCountEquals(0)
        // one that no mail holds is not copied at all
        pick("content://files.example/30", 30 * 1024 * 1024); await(s(R.string.link_as)); shot("ask"); tap(s(R.string.link_as))
        rule.waitUntil(30_000) { runBlocking { app.offline.refresh(app.repo.links); app.offline.kept(app.repo.links)!!.any { it.size == 30L * 1024 * 1024 } } }
        val link = runBlocking { app.offline.kept(app.repo.links)!!.first { it.size == 30L * 1024 * 1024 } }
        await(link.url); shot("links")
        rule.onAllNodes(hasText("${link.name}, ${android.text.format.Formatter.formatShortFileSize(rule.activity, link.size)}")).onFirst().performClick()
        await(s(R.string.link_password)); shot("link"); tap(s(R.string.link_remove))
        rule.waitUntil(15_000) { rule.onAllNodesWithText(link.url, substring = true).fetchSemanticsNodes().isEmpty() }
        // discarded, the other link ends too, once that cannot be undone any more
        tapLabel(s(R.string.discard)); rule.waitUntil(30_000) { runBlocking { app.offline.refresh(app.repo.links); app.offline.kept(app.repo.links)!!.isEmpty() } }
    }

    /** The demo's address has a signature: below the text, left out or put into it. */
    @Test fun signatures() {
        prefix = "signature-"
        fun s(id: Int) = rule.activity.getString(id)
        fun gone() = rule.waitUntil(15_000) { rule.onAllNodesWithText(s(R.string.signature_change)).fetchSemanticsNodes().isEmpty() }
        tap(s(R.string.mail)); await("GitHub")
        tapLabel(s(R.string.new_message)); await(s(R.string.signature_change)); await("Work Example Ltd."); shot("new")
        tap(s(R.string.signature_change)); gone(); await("**Demo User**"); shot("in-text")
        tapLabel(s(R.string.discard)); tapLabel(s(R.string.new_message)); await(s(R.string.signature_change))
        tap(s(R.string.signature_leave_out)); gone()
        rule.onAllNodesWithText("Work Example Ltd.", substring = true).assertCountEquals(0)
        tapLabel(s(R.string.discard))
    }

    @Test fun problems_and_links() { prefix = "links-"; problemsAndLinks() }
    @Test @Config(qualifiers = "+de-w360dp-h780dp-night", fontScale = 1.3f) fun problems_and_links_on_a_small_phone() { prefix = "links-de-"; problemsAndLinks() }

    /** The demo's invitation: accepted, changed to a no, and so no longer in the calendar. */
    private fun answering() {
        fun s(id: Int, vararg args: Any) = rule.activity.getString(id, *args)
        val alice = "Alice Brennan"
        val app = rule.activity.caley
        app.openings.trySend(Opening.To(Target.MailMessage("invite-release-planning@acme.example"))); await(s(R.string.invite_invites, alice)); await(s(R.string.invite_accept)); shot("asked")
        rule.onNodeWithText(s(R.string.invite_accept)).performScrollTo().performClick(); await(s(R.string.invite_accepted, alice)); shot("accepted")
        assertEquals("Release planning", runBlocking { app.repo.findEvent("release-planning@acme.example", null) }.summary)
        rule.onNodeWithText(s(R.string.invite_decline)).performScrollTo().performClick(); await(s(R.string.invite_declined, alice)); shot("declined")
        assertTrue(runBlocking { runCatching { app.repo.findEvent("release-planning@acme.example", null) } }.isFailure)
    }
    @Test fun answering_an_invitation() { prefix = "answer-"; answering() }
    @Test @Config(qualifiers = "+de-w360dp-h780dp-night", fontScale = 1.3f) fun answering_an_invitation_on_a_small_phone() { prefix = "answer-de-"; answering() }

    /** An event that repeats and has invited guests, from a file, as others send them; on the page as a link would open it. */
    private fun invited(uid: String): app.caley.core.Event {
        val app = rule.activity.caley
        val day = java.time.LocalDate.now().plusDays(2).toString().replace("-", "")
        val ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//test//EN\r\nBEGIN:VEVENT\r\nUID:$uid\r\nDTSTAMP:20260101T000000Z\r\nDTSTART;TZID=America/New_York:${day}T090000\r\nDTEND;TZID=America/New_York:${day}T100000\r\nRRULE:FREQ=MONTHLY;BYDAY=-1FR;COUNT=9\r\n" +
            "SUMMARY:Project review with a rather long name\r\nLOCATION:Room 4\r\nORGANIZER;CN=Alice Brennan:mailto:alice@acme.example\r\nATTENDEE;CN=Alice Brennan;PARTSTAT=ACCEPTED:mailto:alice@acme.example\r\nATTENDEE;PARTSTAT=TENTATIVE:mailto:somebody.with.a.long.address@acme.example\r\n" +
            "BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT25M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        return runBlocking {
            app.offline.refresh(app.repo.calendars)
            val c = app.offline.kept(app.repo.calendars)!!.first { it.hasEvents && !it.readOnly && !it.shared && it.isActive }
            val form = okhttp3.MultipartBody.Builder().setType(okhttp3.MultipartBody.FORM).addFormDataPart("account_id", c.account).addFormDataPart("calendar_href", c.href)
                .addFormDataPart("file", "e.ics", ics.toByteArray().toRequestBody("text/calendar".toMediaType())).build()
            app.client.send("POST", app.client.url("/api/import"), form)
            app.repo.findEvent(uid, null)
        }
    }

    @Test @Config(qualifiers = "w390dp-h1400dp-xhdpi") fun events() {
        prefix = "event-"
        val name = "Lunch with Alice ${System.currentTimeMillis() % 100000}x"
        tap("Calendar"); tapLabel("New event"); await("Add event")
        rule.onAllNodes(hasSetTextAction()).onFirst().performTextInput("$name tomorrow 12:30-14:00")
        // the time is taken over at once; touched, its words are words again and the time is the one before
        val before = java.time.LocalTime.of(12, 30).format(java.time.format.DateTimeFormatter.ofPattern(android.text.format.DateFormat.getBestDateTimePattern(java.util.Locale.getDefault(), if (android.text.format.DateFormat.is24HourFormat(rule.activity)) "Hmm" else "hmma"), java.util.Locale.getDefault()))
        rule.waitUntilAtLeastOneExists(hasText(before), 15_000); await("Alice Brennan"); shot("title")
        val title = rule.onNode(hasText("$name tomorrow 12:30-14:00") and hasSetTextAction())
        fun touch(words: String) = title.performTouchInput {
            val lines = mutableListOf<androidx.compose.ui.text.TextLayoutResult>()
            title.fetchSemanticsNode().config[androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult].action!!(lines)
            val box = lines.first().run { getBoundingBox(layoutInput.text.text.indexOf(words) + 2) }
            // (the text stands in the middle of the field, 16 dp from its edge)
            click(androidx.compose.ui.geometry.Offset(box.center.x + 16.dp.toPx(), height - 16.dp.toPx() - lines.first().size.height + box.center.y))
        }
        touch("12:30"); rule.waitForIdle(); rule.onAllNodesWithText(before).assertCountEquals(0); shot("words")
        title.performTextReplacement(name); rule.onAllNodes(hasSetTextAction()).onFirst().performTextInput(" tomorrow 12:30-14:00"); rule.waitUntilAtLeastOneExists(hasText(before), 15_000)
        tap("Alice Brennan", true); shot("taken")
        tap("More options"); await("Reminders"); shot("form")
        tap("Every 2 weeks"); tap("1 hour before"); rule.onNode(hasText("Add a guest") and hasSetTextAction()).performTextInput("ben@demo.example "); await("ben@demo.example"); shot("filled")
        // whether the guests hear of it is asked
        tap("Save"); await("Mail the guests about it?"); shot("ask"); tap("Save and send"); await("Event saved, guests told")
        val app = rule.activity.caley
        val made = runBlocking { app.repo.searchEvents(name).minBy { it.dtstart } }
        assertEquals(listOf("alice@acme.example", "ben@demo.example"), made.attendees.map { it.email })
        assertEquals("WEEKLY 2", made.recurrence!!.run { "$freq $interval" })
        assertEquals("12:30", made.start.toLocalTime().toString())
        assertEquals(name, made.summary)
        assertTrue(!made.organizer.isNullOrEmpty())
        // one of them, at another place
        val second = runBlocking { app.repo.findEvent(made.uid, made.start.toLocalDate().plusDays(14).toString()) }
        app.openings.trySend(Opening.To(Target.CalendarEvent(made.uid, second.startDate))); await("Edit"); shot("sheet")
        tap("Edit"); await("Only this one"); shot("which"); tap("Only this one"); await("Changes apply to this one only"); shot("one")
        rule.onNode(hasText("Place") and hasSetTextAction()).performTextInput("Harbour"); rule.waitForIdle(); back(); await("Save your changes?"); shot("leave")
        rule.onAllNodesWithText("Save").apply { get(fetchSemanticsNodes().size - 1).performClick() }; await("Save only"); tap("Save only"); await("Event saved")
        // (the line that says so may still be the one from before)
        rule.waitUntil(15_000) { runBlocking { app.repo.findEvent(second.uid, second.startDate) }.location == "Harbour" }
        assertEquals(listOf("", "Harbour"), listOf(made, second).map { e -> runBlocking { app.repo.findEvent(e.uid, e.startDate) }.location })
        // where the ones of that name were is offered for the next
        runBlocking { app.repo.saveEvent(EventDraft.of(made, false, app.offline.kept(app.repo.calendars)!!.first { it.href == made.calendar && it.account == made.account }, java.time.ZoneId.systemDefault()).copy(place = "Harbour")) }
        tapLabel("New event"); await("Add event"); rule.onAllNodes(hasSetTextAction()).onFirst().performTextInput(name); await("Harbour"); shot("place"); back()
        app.openings.trySend(Opening.To(Target.CalendarEvent(made.uid, made.startDate))); await("Delete"); tap("Delete"); await("The whole series"); tap("The whole series"); await("Tell the guests?"); shot("off"); tap("Delete and tell them"); await("Event deleted")
    }

    @Test @Config(qualifiers = "+de-w360dp-h2400dp-night", fontScale = 1.3f) fun an_invitation() {
        prefix = "invited-"
        val app = rule.activity.caley
        val e = invited("invited-${System.currentTimeMillis()}@test")
        app.openings.trySend(Opening.To(Target.CalendarEvent(e.uid, e.startDate))); await("Bearbeiten"); shot("sheet")
        tap("Bearbeiten"); await("Die ganze Serie"); tap("Die ganze Serie"); await("ganze Serie"); shot("form")
        rule.onNode(hasText("Ort") and hasSetTextAction()).performTextInput("Neu "); tap("Speichern"); await("Termin gespeichert")
        val now = runBlocking { app.repo.findEvent(e.uid, e.startDate) }
        assertTrue(now.location.contains("Neu"))
        assertEquals(e.copy(location = now.location), now)
        app.openings.trySend(Opening.To(Target.CalendarEvent(e.uid, e.startDate))); await("Löschen"); tap("Löschen"); await("Die ganze Serie"); shot("deletes"); tap("Die ganze Serie"); await("Termin gelöscht")
    }

    @Test fun more() { prefix = "more-"; sheets() }
    private fun contacts() {
        fun s(id: Int, vararg args: Any) = rule.activity.getString(id, *args)
        val app = rule.activity.caley
        val stamp = "${System.currentTimeMillis()}"
        val name = "Nora $stamp"
        fun field(id: Int) = rule.onAllNodes(hasText(s(id)) and hasSetTextAction()).onFirst()
        // (a notice lies over what is below it for a while)
        fun page() = rule.waitUntil(20_000) { rule.onAllNodesWithContentDescription(s(R.string.delete)).fetchSemanticsNodes().isNotEmpty() && rule.onAllNodesWithText(s(R.string.contact_added)).fetchSemanticsNodes().isEmpty() }
        fun now() = runBlocking { app.offline.refresh(app.repo.contacts); app.offline.kept(app.repo.contacts)!!.contacts }
        app.openings.trySend(Opening.To(Target.Person(now().first { it.name == "Alice Brennan" }.uid))); await(s(R.string.contact_details)); shot("person"); back()
        tapLabel(s(R.string.search)); tap(s(R.string.search_all)); await(s(R.string.all_people)); tap(s(R.string.all_people)); await("Alice Brennan"); shot("people")
        tap(s(R.string.sort_recent)); await(s(R.string.touch_week)); shot("recent"); tap(s(R.string.sort_quiet)); shot("quiet"); tap(s(R.string.sort_name))
        // a new one leads to their page
        tapLabel(s(R.string.new_contact)); await(s(R.string.is_company))
        field(R.string.name).performTextInput(name); field(R.string.organization).performTextInput("Acm"); await("Acme Corp"); tap("Acme Corp")
        field(R.string.email).performTextInput("nora$stamp@example.org"); field(R.string.phone).performTextInput("+49 30 1")
        shot("form"); tap(s(R.string.save)); await(s(R.string.contact_added)); shot("added"); page()
        val made = now().single { it.name == name }
        assertEquals("Acme Corp" to listOf("nora$stamp@example.org"), made.org to made.emails.map { it.value })
        // changed, with a name of its own for the number, and an address
        tapLabel(s(R.string.edit)); await(s(R.string.edit_contact))
        rule.onAllNodesWithText(s(R.string.type_mobile)).onFirst().performScrollTo().performClick(); await(s(R.string.type_own)); shot("types"); tap(s(R.string.type_own)); rule.onAllNodes(hasText(s(R.string.own_name)) and hasSetTextAction()).onLast().performTextInput("Desk")
        rule.onNodeWithText(s(R.string.add_address)).performScrollTo().performClick(); field(R.string.city).performScrollTo().performTextInput("Berlin"); shot("edited")
        back(); await(s(R.string.leave_title)); shot("leaving"); tap(s(R.string.discard)); page()
        assertEquals(made, now().single { it.key == made.key })
        tapLabel(s(R.string.edit)); await(s(R.string.edit_contact))
        rule.onNodeWithText(s(R.string.add_address)).performScrollTo().performClick(); field(R.string.city).performScrollTo().performTextInput("Berlin")
        tap(s(R.string.save)); page()
        assertEquals("Berlin", now().single { it.key == made.key }.addresses.single().city)
        tapLabel(s(R.string.delete)); await(s(R.string.contact_deleted)); rule.waitUntil(20_000) { now().none { it.key == made.key } }
        // somebody who wrote and is no contact (not the one the app warns about, who is not offered)
        val known = now()
        val mail = runBlocking { val q = app.repo.mails(MailView("demo-work", "INBOX")); app.offline.refresh(q); app.offline.kept(q)!!.messages }.first { m -> "acrne" !in m.from!! && known.none { c -> c.emails.any { it.value.equals(MailAddress.bare(m.from!!), true) } } }
        app.openings.trySend(Opening.To(Target.OpenMail(mail.ref))); await(s(R.string.reply)); rule.waitUntil(15_000) { rule.onAllNodesWithText(s(R.string.add_contact)).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText(s(R.string.add_contact)).performScrollTo(); rule.onAllNodes(isRoot()).onFirst().performTouchInput { swipeUp(durationMillis = 400) } // out from under the buttons
        rule.waitForIdle(); shot("sender"); tap(s(R.string.add_contact)); await(s(R.string.is_company)); await(MailAddress.bare(mail.from!!)!!); shot("sender-form")
    }

    @Test fun contacts_are_kept() { prefix = "contacts-"; contacts() }
    @Test @Config(qualifiers = "+de-w360dp-h780dp-night", fontScale = 1.3f) fun contacts_on_a_small_phone() { prefix = "contacts-de-"; contacts() }

    private fun wholeTasks() {
        fun s(id: Int, vararg args: Any) = rule.activity.getString(id, *args)
        val app = rule.activity.caley
        fun now() = runBlocking { app.offline.refresh(app.repo.tasks()); app.offline.kept(app.repo.tasks())!! }
        val title = "Paint ${System.currentTimeMillis()}"
        fun field(id: Int) = rule.onAllNodes(hasText(s(id)) and hasSetTextAction()).onFirst()
        tap(s(R.string.tasks)); await(s(R.string.overdue)); tapLabel(s(R.string.new_task)); await(s(R.string.add_task))
        field(R.string.task).performTextInput(title); tap(s(R.string.pick_time)); shot("time"); tap(s(R.string.choose)); shot("sheet")
        tap(s(R.string.more_options)); await(s(R.string.priority)); shot("form")
        tap(s(R.string.repeat_weekly)); rule.onAllNodesWithText(s(R.string.priority_high)).onLast().performScrollTo().performClick()
        field(R.string.tags).performScrollTo().performTextInput("house, paint"); shot("form2")
        rule.onNodeWithText(s(R.string.pick_task)).performScrollTo().performClick(); shot("parents"); back()
        rule.onNodeWithText(s(R.string.progress, 0)).performScrollTo(); shot("form3")
        tap(s(R.string.save)); await(s(R.string.task_added)); rule.waitUntil(15_000) { now().any { it.summary == title } }
        val made = now().single { it.summary == title }
        assertEquals(listOf("FREQ=WEEKLY", 1, listOf("house", "paint")), listOf(made.rrule, made.priority, made.categories))
        assertTrue(made.due!!.time != null)
        app.openings.trySend(Opening.To(Target.OneTask(made.uid))); await(s(R.string.add_subtask)); shot("task")
        tap(s(R.string.add_subtask)); await(s(R.string.new_subtask)); field(R.string.task).performTextInput("Buy brushes"); shot("subtask"); tap(s(R.string.add_task))
        rule.waitUntil(15_000) { now().any { it.parent == made.uid } }
        app.openings.trySend(Opening.To(Target.OneTask(made.uid))); await("Buy brushes"); shot("task2")
        tap(s(R.string.edit)); await(s(R.string.edit_task)); tap(s(R.string.no_time)); tap(s(R.string.save)); rule.waitUntil(15_000) { now().single { it.key == made.key }.due?.time == null }
        assertEquals(made.copy(due = null, dtstart = null), now().single { it.key == made.key }.copy(due = null, dtstart = null))
    }

    /** A task's notes link to the mail opened last and to a page that is searched for; the link leads back to the mail. */
    private fun noteLinks() {
        fun s(id: Int, vararg args: Any) = rule.activity.getString(id, *args)
        val app = rule.activity.caley
        val title = "Linked ${System.currentTimeMillis()}"
        fun field(id: Int) = rule.onAllNodes(hasText(s(id)) and hasSetTextAction()).onFirst()
        tap("Bob Chen", true); await(s(R.string.reply)); back()
        val mail = runBlocking { Nav.openedLately(app).first { it.kind == "mail" } }
        tap(s(R.string.tasks)); await(s(R.string.overdue)); tapLabel(s(R.string.new_task)); await(s(R.string.add_task))
        field(R.string.task).performTextInput(title); tap(s(R.string.more_options)); await(s(R.string.priority))
        field(R.string.notes).performTextInput("See"); shot("form")
        tap(s(R.string.link_to)); await(s(R.string.link_mails_last)); await(s(R.string.link_pages_last)); shot("last"); tap(mail.title)
        val first = "See [${mail.title}]($server${mail.link})"
        rule.waitUntil(5000) { rule.onAllNodesWithText(s(R.string.link_find)).fetchSemanticsNodes().isEmpty() }
        shot("put")
        tap(s(R.string.link_to)); await(s(R.string.link_find))
        rule.onAllNodes(hasSetTextAction()).onLast().performTextInput("sourdough"); await("Sourdough bread"); shot("found"); tap("Sourdough bread")
        rule.waitUntil(5000) { rule.onAllNodesWithText(s(R.string.link_find)).fetchSemanticsNodes().isEmpty() }
        tap(s(R.string.save)); await(s(R.string.task_added))
        fun made() = runBlocking { app.offline.refresh(app.repo.tasks()); app.offline.kept(app.repo.tasks())!! }.firstOrNull { it.summary == title }
        rule.waitUntil(15_000) { made() != null }
        val task = made()!!
        assertTrue(task.description, task.description.startsWith("$first [Sourdough bread]($server/wiki/?id="))
        app.openings.trySend(Opening.To(Target.OneTask(task.uid))); await(s(R.string.add_subtask)); shot("task"); back()
        // an event with guests says what they get of it
        tap(s(R.string.calendar)); tapLabel(s(R.string.new_event)); await(s(R.string.more_options)); tap(s(R.string.more_options)); await(s(R.string.reminders))
        field(R.string.add_guest).performScrollTo().performTextInput("ben@demo.example,")
        rule.onAllNodesWithText(s(R.string.link_to)).onFirst().performScrollTo().performClick(); await(s(R.string.link_guests))
        rule.onNodeWithText(s(R.string.link_guests)).performScrollTo(); shot("guests")
    }

    @Test fun note_links() { prefix = "notes-"; noteLinks() }
    @Test @Config(qualifiers = "+de-w360dp-h780dp-night", fontScale = 1.3f) fun note_links_on_a_small_phone() { prefix = "notes-de-"; noteLinks() }

    @Test fun whole_tasks() { prefix = "tasks-"; wholeTasks() }
    @Test @Config(qualifiers = "+de-w360dp-h780dp-night", fontScale = 1.3f) fun whole_tasks_on_a_small_phone() { prefix = "tasks-de-"; wholeTasks() }

    /** A full month: titles over several lines, days over several columns, what has no room counted. */
    private fun month(name: String) { prefix = "$name-"; tap(rule.activity.getString(R.string.calendar)); tap(rule.activity.getString(R.string.month)); shot("month") }
    /** From a day tapped in the month Back leads to the month, which is what the calendar opens with from then on. */
    @Test fun files_and_sharing() { prefix = "files-"; filesAndSharing() }
    @Test @Config(qualifiers = "+de-w360dp-h780dp-night", fontScale = 1.3f) fun files_and_sharing_on_a_small_phone() { prefix = "files-de-"; filesAndSharing() }

    /** What other apps open Caley with: a calendar file, contacts, a mail link, files to send. */
    private fun filesAndSharing() {
        fun text(id: Int, vararg a: Any) = rule.activity.getString(id, *a)
        fun plural(id: Int, n: Int) = rule.activity.resources.getQuantityString(id, n, n)
        val id = System.nanoTime()
        val day = java.time.LocalDate.now().plusDays(3)
        fun days(n: Long) = "${day.plusDays(n)}".replace("-", "")
        fun event(n: Int, title: String, times: String) = "BEGIN:VEVENT\nUID:$id-$n\n$times\nSUMMARY:$title\nEND:VEVENT\n"
        val calendar = "BEGIN:VCALENDAR\nVERSION:2.0\n" + event(1, "Concert at the harbour", "DTSTART;TZID=Europe/Berlin:${days(0)}T190000\nDTEND;TZID=Europe/Berlin:${days(0)}T213000\nLOCATION:Pier 9") + event(2, "Trip to Hamburg", "DTSTART;VALUE=DATE:${days(1)}\nDTEND;VALUE=DATE:${days(4)}") + "END:VCALENDAR"
        fun card(name: String, more: String) = "BEGIN:VCARD\nVERSION:3.0\nFN:$name\n$more\nEND:VCARD\n"
        val nora = "Nora $id"
        SharedFiles.all = mapOf(
            "party.ics" to calendar, "none.ics" to "nothing", "nora.vcf" to card(nora, "ORG:Harbour GmbH\nEMAIL;TYPE=WORK:nora$id@x.example\nTEL;TYPE=CELL:+49 151 1234567\nADR;TYPE=WORK:;;Pier 9;Kiel;;24103;Germany"),
            "all.vcf" to card("Alice Brennan", "EMAIL:alice@acme.example") + card("Otto $id", "TEL:0431 1") + card("Paula $id", "TEL:0431 2"), "photo.jpg" to "not one", "notes.txt" to "Hello",
        )
        org.robolectric.Robolectric.buildContentProvider(SharedFiles::class.java).create("other.app")
        fun uri(name: String) = android.net.Uri.parse("content://other.app/$name")
        fun arrive(i: Intent) { rule.runOnUiThread { androidx.test.platform.app.InstrumentationRegistry.getInstrumentation().callActivityOnNewIntent(rule.activity, i) }; rule.waitForIdle() }
        fun view(name: String, type: String) = arrive(Intent(Intent.ACTION_VIEW).setDataAndType(uri(name), type))

        view("party.ics", "text/calendar"); await("Concert at the harbour"); await(plural(R.plurals.add_events, 2)); shot("events")
        tap(plural(R.plurals.add_events, 2)); await(text(R.string.month)); await("Concert at the harbour"); shot("events-added")
        // (again: it is there already; a type that says nothing, a name that does)
        view("party.ics", "application/octet-stream"); await(text(R.string.file_replaces)); shot("events-again"); back()
        view("none.ics", "text/calendar"); await(text(R.string.file_no_events)); shot("events-none"); back()

        view("nora.vcf", "text/x-vcard"); await(nora); await(plural(R.plurals.add_people, 1)); shot("person")
        tap(plural(R.plurals.add_people, 1)); await(text(R.string.notes)); shot("person-added"); back()
        // several, shared: who is known is not chosen
        arrive(Intent(Intent.ACTION_SEND).setType("text/x-vcard").putExtra(Intent.EXTRA_STREAM, uri("all.vcf")))
        await(text(R.string.file_person_known)); await(plural(R.plurals.add_people, 2)); shot("people")
        tap(text(R.string.file_attach)); await("all.vcf"); shot("people-attached"); tapLabel(text(R.string.discard))

        // a mail link with its text beside it, as many apps send it, and files
        arrive(Intent(Intent.ACTION_SENDTO, android.net.Uri.parse("mailto:")).putExtra(Intent.EXTRA_EMAIL, arrayOf("bob@acme.example")).putExtra(Intent.EXTRA_SUBJECT, "Minutes").putExtra(Intent.EXTRA_TEXT, "Hello Bob"))
        await("Minutes"); await("bob@acme.example"); await("Hello Bob"); tapLabel(text(R.string.discard))
        arrive(Intent(Intent.ACTION_SEND_MULTIPLE).setType("*/*").putExtra(Intent.EXTRA_SUBJECT, "Two files").putParcelableArrayListExtra(Intent.EXTRA_STREAM, arrayListOf(uri("photo.jpg"), uri("notes.txt"))))
        await("Two files"); await("photo.jpg"); await("notes.txt"); shot("shared"); tapLabel(text(R.string.discard))
        // the same files on a mail: they open here, not in another app
        val caley = (rule.activity.application as CaleyApp).caley
        val ref = runBlocking {
            suspend fun identities() = caley.repo.identities.let { caley.offline.refresh(it); caley.offline.kept(it)!!.identities }
            if (identities().isEmpty()) caley.client.send("POST", caley.client.url("/api/email/identity"), buildJsonObject { put("account_id", "demo-work"); put("name", "Demo"); put("email", "demo@work.example"); put("is_default", true) })
            val files = listOf("invite.ics" to "text/calendar", "party.vcf" to "text/vcard").map { (name, type) -> val b = SharedFiles.all.getValue(if (type == "text/calendar") "party.ics" else "nora.vcf").toByteArray(); app.caley.core.OutgoingFile(name, type, b.size.toLong()) { b } }
            val draft = app.caley.core.OutgoingMail(to = listOf("a@b.example"), subject = "With files $id", body = "Hello", files = files).named(null)
            caley.repo.saveDraft(draft, identities().first())
            caley.repo.locate(draft.draftId!!)
        }
        arrive(Intent(Intent.ACTION_VIEW).putExtra(MainActivity.LINK, "/mail/?account_id=${ref.account}&mailbox=${ref.mailbox}&uid=${ref.uid}"))
        await("invite.ics"); tap("invite.ics"); await(text(R.string.file_replaces)); shot("attached-events"); tap(plural(R.plurals.add_events, 2))
        rule.waitUntilDoesNotExist(hasText(text(R.string.file_events)), 15_000)
        tap("party.vcf"); await(text(R.string.file_person_known)); shot("attached-person"); back(); back()
        // not the app's own storage, whoever says so
        arrive(Intent(Intent.ACTION_SEND).setType("image/jpeg").putExtra(Intent.EXTRA_SUBJECT, "Own file").putExtra(Intent.EXTRA_STREAM, android.net.Uri.parse("content://${rule.activity.packageName}.files/attachments/x")))
        await(text(R.string.file_unreadable)); shot("refused")
    }

    @Test fun the_month_and_back() {
        val settings = rule.activity.caley.settings
        val aDay = { rule.onAllNodesWithContentDescription("New event").fetchSemanticsNodes().isNotEmpty() }
        val today = java.time.LocalDate.now()
        tap("Calendar"); rule.waitUntil(15_000) { aDay() }
        tap("Month"); rule.waitUntil(15_000) { !aDay() }
        rule.onAllNodesWithContentDescription(formatDay(today, "EEEEdMMMM"), substring = true).onFirst().performClick()
        rule.waitUntil(15_000) { aDay() }
        assertTrue(settings.month)
        back(); rule.waitUntil(15_000) { !aDay() }
        // chosen by its button, a day is a day: Back leaves the calendar
        tap("Day"); rule.waitUntil(15_000) { aDay() }
        assertFalse(settings.month)
        back(); rule.waitUntil(15_000) { !aDay() }
        rule.onAllNodesWithText("Month").assertCountEquals(0)
    }
    /** The launcher's shortcuts lead to their screens from anywhere, and nothing being written is lost on the way. */
    @Test fun shortcuts() {
        prefix = "shortcut-"
        fun s(id: Int) = rule.activity.getString(id)
        val offered = {
            rule.activity.getSystemService(android.content.pm.ShortcutManager::class.java).dynamicShortcuts.sortedBy { it.rank }
        }
        rule.waitUntil(5000) { offered().isNotEmpty() }
        assertEquals(listOf("Calendar", "Tasks", "Wiki", "Mail", "Today"), offered().map { it.shortLabel })
        fun go(to: Shortcut) {
            val intent = offered().single { it.id == to.id }.intent!!
            assertEquals(to, Shortcut.of(intent))
            rule.runOnUiThread { androidx.test.platform.app.InstrumentationRegistry.getInstrumentation().callActivityOnNewIntent(rule.activity, intent) }
            rule.waitForIdle()
        }
        val newEvent = { rule.onAllNodesWithContentDescription(s(R.string.new_event)).fetchSemanticsNodes().isNotEmpty() || rule.onAllNodesWithText(s(R.string.month)).fetchSemanticsNodes().isNotEmpty() }
        // from two pages deep; the wiki is itself again, not the page that was open in it
        tap("Wiki"); await("Work notes"); tap("Home"); await("Pages below"); tap("Recipes"); await("Sourdough")
        go(Shortcut.CALENDAR); rule.waitUntil(5000) { newEvent() }; shot("calendar")
        go(Shortcut.WIKI); await("Work notes"); shot("wiki")
        go(Shortcut.TASKS); await("Send the quarterly report"); shot("tasks")
        go(Shortcut.TODAY); shot("today")
        go(Shortcut.MAIL); await("Bob Chen")
        // a mail being written goes to the drafts
        val app = rule.activity.caley
        val subject = "Half written ${System.currentTimeMillis()}"
        app.openings.trySend(Opening.Write(OutgoingMail(to = listOf("ben@demo.example"), subject = subject, body = "Not done")))
        await(subject)
        go(Shortcut.TASKS); await("Send the quarterly report")
        // (what puts it away may need this very thread to go on)
        rule.waitUntil(15_000) { runBlocking { kotlinx.coroutines.withTimeoutOrNull(1000) { app.writings.all().any { it.mail.subject == subject } || app.repo.searchMail(subject).isNotEmpty() } == true } }
        // an event with something typed asks first, and stays when nobody answers
        go(Shortcut.CALENDAR); rule.waitUntil(5000) { newEvent() }
        tapLabel(s(R.string.new_event)); await(s(R.string.more_options)); tap(s(R.string.more_options))
        rule.onAllNodes(hasSetTextAction()).onFirst().performTextInput("Half an event")
        go(Shortcut.WIKI); await(s(R.string.leave_title)); shot("asks")
        // (a quick answer goes on to where the shortcut leads, a late one back to where the form was opened)
        fun discard() { tap(s(R.string.discard)); rule.waitUntil(5000) { rule.onAllNodesWithText(s(R.string.save)).fetchSemanticsNodes().isEmpty() }; go(Shortcut.WIKI); await("Work notes") }
        discard()
        // so do a contact and a task
        go(Shortcut.MAIL); await("Bob Chen"); tapLabel(s(R.string.search)); tap(s(R.string.search_all)); await(s(R.string.all_people)); tap(s(R.string.all_people)); await("Alice Brennan")
        // (the notice about the draft lies over the button for a while)
        rule.waitUntil(20_000) { rule.onAllNodesWithText(s(R.string.draft_kept)).fetchSemanticsNodes().isEmpty() }; tapLabel(s(R.string.new_contact)); await(s(R.string.is_company))
        rule.waitForIdle(); rule.onAllNodes(hasText(s(R.string.name)) and hasSetTextAction()).onFirst().performTextInput("Half a contact"); shot("contact")
        go(Shortcut.WIKI); await(s(R.string.leave_title)); discard()
        go(Shortcut.TASKS); await("Send the quarterly report"); tapLabel(s(R.string.new_task)); await(s(R.string.more_options)); tap(s(R.string.more_options)); await(s(R.string.priority))
        rule.onAllNodes(hasText(s(R.string.task)) and hasSetTextAction()).onFirst().performTextInput("Half a task"); shot("task")
        go(Shortcut.WIKI); await(s(R.string.leave_title)); discard()
    }

    /** A mail opened lately opens again once it is archived, wherever that has put it. */
    @Test fun an_archived_mail_opened_again() {
        prefix = "archived-"
        val app = rule.activity.caley
        fun s(id: Int) = rule.activity.getString(id)
        val subject = "Contract renewal"
        fun mail() = runBlocking { app.repo.searchMail(subject) }.first { it.subject!!.startsWith(subject) }
        val before = mail()
        tapLabel(s(R.string.search)); tap(s(R.string.search_all)); await(s(R.string.all_people))
        rule.onNode(hasSetTextAction()).performTextInput(subject); await("action required")
        tap("action required", true); await(s(R.string.reply)); tapLabel(s(R.string.archive))
        try {
            // (sent when it can no longer be undone)
            rule.waitUntil(20_000) { mail().mailbox == "Archive" }
            rule.onNode(hasSetTextAction()).performTextReplacement(""); await(s(R.string.opened_last)); shot("list")
            tap("action required", true); await(s(R.string.reply)); shot("mail")
        } finally {
            runBlocking { app.repo.move(listOf(mail().ref), before.mailbox); kotlinx.coroutines.delay(5_100); app.offline.send() }
        }
    }

    /** A mail that may lack something is asked about, one thrown away can be had back, and the list marks a mail passed on. */
    @Test fun a_mail_that_lacks_something() {
        prefix = "lacks-"
        val app = rule.activity.caley
        fun s(id: Int) = rule.activity.getString(id)
        fun writings() = runBlocking { kotlinx.coroutines.withTimeoutOrNull(1000) { app.writings.all() } }.orEmpty()
        await("Bob Chen")
        app.openings.trySend(Opening.Write(OutgoingMail(to = listOf("ben@demo.example"), body = "The plan is attached.")))
        await("The plan is attached."); tapLabel(s(R.string.send)); await(s(R.string.lacks_subject)); await(s(R.string.lacks_attachment)); shot("asked")
        tap(s(R.string.keep_writing)); await("The plan is attached.")
        tapLabel(s(R.string.discard)); await(s(R.string.discarded)); shot("discarded"); tap(s(R.string.undo)); await("The plan is attached.")
        tapLabel(s(R.string.send)); tap(s(R.string.send_anyway)); await("Bob Chen")
        rule.waitUntil(40_000) { writings().isEmpty() }
        val mail = runBlocking { app.repo.searchMail("Add dark mode") }.first { it.mailbox == "INBOX" }
        runBlocking { app.repo.setFlag(mail, MailView(mail.account, mail.mailbox), "\$Forwarded", true); app.offline.send() }
        rule.waitUntil(20_000) { rule.onAllNodesWithContentDescription(s(R.string.passed_on)).fetchSemanticsNodes().isNotEmpty() }; shot("marked")
    }

    /** A mail just sent is taken back and written on, as it was; one left alone goes out and is forgotten here. */
    @Test fun a_sent_mail_taken_back() {
        prefix = "unsend-"
        val app = rule.activity.caley
        fun s(id: Int) = rule.activity.getString(id)
        fun writings() = runBlocking { kotlinx.coroutines.withTimeoutOrNull(1000) { app.writings.all() } }.orEmpty()
        val subject = "Sent too soon ${System.currentTimeMillis()}"
        await("Bob Chen")
        app.openings.trySend(Opening.Write(OutgoingMail(to = listOf("ben@demo.example"), subject = subject, body = "Not done")))
        await(subject); tapLabel(s(R.string.send)); await(s(R.string.being_sent)); shot("sent")
        assertTrue(writings().single { it.mail.subject == subject }.held)
        tap(s(R.string.undo)); await(subject); await("Not done"); shot("back")
        rule.waitUntil(5000) { writings().any { it.mail.subject == subject && !it.held } }
        assertTrue(runBlocking { app.repo.searchMail(subject) }.isEmpty())
        tapLabel(s(R.string.send)); await(s(R.string.being_sent))
        // (a demo server keeps no copy of what it sends)
        rule.waitUntil(30_000) { writings().none { it.mail.subject == subject } }
    }

    @Test fun a_month() = month("full")
    @Test @Config(qualifiers = "w360dp-h640dp-xhdpi", fontScale = 1.3f) fun a_month_on_a_small_phone_with_large_type() = month("small")
    @Test @Config(qualifiers = "w800dp-h360dp-land-xhdpi") fun a_month_held_sideways() = month("wide")

    /** What the settings end with. In a demo of one's own (`DEMO_PUBLIC`) the account is really deleted. */
    @Test fun about_and_the_end_of_an_account() {
        prefix = "about-"
        fun s(id: Int) = rule.activity.getString(id)
        fun row(id: Int) { rule.onNodeWithText(s(id)).performScrollTo(); rule.waitForIdle() }
        tap(s(R.string.today)); tapLabel(s(R.string.settings)); await(s(R.string.appearance))
        row(R.string.licences); row(R.string.delete_account); shot("settings")
        row(R.string.licences); tap(s(R.string.licences)); await("Apache"); shot("licences")
        rule.onAllNodes(hasScrollToNodeAction()).onFirst().performScrollToNode(hasText("lucide", substring = true)); tap("lucide", true); shot("licence"); back()
        row(R.string.delete_account); tap(s(R.string.delete_account)); await(s(R.string.delete_account_ask)); shot("delete")
        val ownCopy = java.net.URL("$server/api/auth/config").readText().contains(Regex("\"demo_hours\":\\d"))
        if (!ownCopy) return
        rule.onAllNodesWithText(s(R.string.delete_account)).onLast().performClick()
        await(s(R.string.signin_go)); shot("gone")
    }

    /** The pictures of the app's page in Google Play, 1080 by 1920. */
    private fun store(language: String) {
        prefix = "store-$language-"
        fun s(id: Int) = rule.activity.getString(id)
        shot("1-mail")
        tap(s(R.string.calendar)); tap(s(R.string.month))
        // (the demo's events begin today: the next month is full)
        rule.onRoot().performTouchInput { swipeLeft() }; Thread.sleep(1500); shot("2-calendar")
        tap(s(R.string.tasks)); await("Send the quarterly report"); shot("3-tasks")
        tap(s(R.string.wiki)); await("Work notes"); tap("Home"); await(s(R.string.pages_below)); tap("Recipes"); await("Sourdough"); tap("Sourdough", true); Thread.sleep(1500); shot("4-wiki")
        repeat(3) { back() }; tap(s(R.string.today)); await("Send the quarterly report"); shot("5-today")
        tapLabel(s(R.string.search)); await(s(R.string.all_people)); tap(s(R.string.all_people)); await("Alice Brennan"); tap("Alice Brennan"); await(s(R.string.note_about).substringBefore(" %")); shot("6-person")
    }
    @Test @Config(qualifiers = "w432dp-h768dp-400dpi") fun store_pictures() = store("en")
    @Test @Config(qualifiers = "+de-w432dp-h768dp-400dpi") fun store_pictures_in_german() = store("de")

    @Test @Config(qualifiers = "+de-night") fun german() { prefix = "de-"; shot("mail"); tap("Kalender"); tap("Monat"); shot("month"); tap("Heute"); shot("today") }
    @Test fun light() { prefix = "light-"; tour() }
    @Test @Config(qualifiers = "+night") fun dark() { prefix = "dark-"; tour() }
}
