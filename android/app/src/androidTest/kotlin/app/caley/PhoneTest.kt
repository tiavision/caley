package app.caley

import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.Rect
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.util.Log
import android.view.accessibility.AccessibilityNodeInfo
import androidx.test.ext.junit.rules.ActivityScenarioRule
import androidx.test.platform.app.InstrumentationRegistry
import app.caley.core.HttpError
import app.caley.core.MailRef
import app.caley.core.MailView
import app.caley.core.Stage
import app.caley.core.Target
import app.caley.core.WikiFiles
import app.caley.core.WikiUpload
import app.caley.core.isSealedFile
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.AssumptionViolatedException
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import java.io.File
import java.net.HttpURLConnection
import java.net.URL

/**
 * The whole app on a phone against a demo server at its port 3000 (`adb reverse tcp:3000 tcp:3000`): what only a real web
 * view, a real system bar and a real clock show: the app is used from outside, since Compose's test rule holds its clock. Left out without a server; the App workflow has one. The times are in the
 * log (`adb logcat -s CaleyTest`), the pictures and films in the test's additional output.
 */
class PhoneTest {
    @get:Rule val rule = ActivityScenarioRule(MainActivity::class.java)
    private val instrument = InstrumentationRegistry.getInstrumentation()
    // asked for after the sign-in, over what the pictures are to show
    init { instrument.uiAutomation.grantRuntimePermission(instrument.targetContext.packageName, android.Manifest.permission.POST_NOTIFICATIONS) }
    private val app get() = (instrument.targetContext.applicationContext as CaleyApp).caley
    private val out by lazy { (InstrumentationRegistry.getArguments().getString("additionalTestOutputDir")?.let(::File) ?: instrument.targetContext.getExternalFilesDir(null)!!).apply { mkdirs() } }

    @Before fun signIn() {
        try { signInOnce() } catch (e: AssumptionViolatedException) { throw e } catch (e: Throwable) { picture("signin-failed"); throw e }
    }

    private fun signInOnce() {
        assumeTrue(runCatching { (URL("$SERVER/api/auth/config").openConnection() as HttpURLConnection).responseCode == 200 }.getOrDefault(false))
        if (app.keys.tokens != null) return
        val server = wait("the server's field") { node { it.isEditable } }
        server.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, SERVER) })
        Thread.sleep(1000)
        tap(text(R.string.signin_go))
        await("Bob Chen")
    }

    private fun text(id: Int) = instrument.targetContext.getString(id)
    private fun node(test: (AccessibilityNodeInfo) -> Boolean): AccessibilityNodeInfo? {
        // (what Android keeps of the screen can go on saying where something was while it slid in)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) instrument.uiAutomation.clearCache()
        fun find(n: AccessibilityNodeInfo?): AccessibilityNodeInfo? = n?.let { if (test(it)) it else (0 until it.childCount).firstNotNullOfOrNull { i -> find(it.getChild(i)) } }
        return find(instrument.uiAutomation.rootInActiveWindow)
    }
    private fun has(text: String) = node { text in it.text?.toString().orEmpty() } != null
    private fun <T : Any> wait(what: String, get: () -> T?): T {
        val end = SystemClock.uptimeMillis() + 30_000
        while (true) {
            get()?.let { return it }
            if (SystemClock.uptimeMillis() > end) {
                node { n -> (n.text ?: n.contentDescription)?.let { Log.i("CaleyTest", "instead of $what: $it") }; false }
                throw AssertionError("$what: not there")
            }
            Thread.sleep(100)
        }
    }
    private fun await(text: String) = try { wait(text) { true.takeIf { has(text) } } } catch (e: AssertionError) { picture("failed"); throw e }
    private fun tap(text: String) = tap(place(text) { it.text?.toString() == text })
    private fun tap(at: Rect) { shell("input tap ${at.centerX()} ${at.centerY()}") }
    /** Where it is once it stands still: a tap at where a sheet or a screen sliding in has it goes beside it. */
    private fun place(what: String, test: (AccessibilityNodeInfo) -> Boolean): Rect {
        var before: Rect? = null
        return wait(what) { val now = node(test)?.let { n -> Rect().also(n::getBoundsInScreen) }; now.takeIf { it == before }.also { before = now } }.also { Log.i("CaleyTest", "$what at $it") }
    }
    private fun shell(command: String) = instrument.uiAutomation.executeShellCommand(command).let { android.os.ParcelFileDescriptor.AutoCloseInputStream(it).use { s -> s.readBytes().decodeToString() } }

    private fun screen(): Bitmap = instrument.uiAutomation.takeScreenshot().copy(Bitmap.Config.ARGB_8888, false)
    private fun picture(name: String) = screen().also { s -> File(out, "$name.png").outputStream().use { s.compress(Bitmap.CompressFormat.PNG, 100, it) } }
    private fun Bitmap.has(test: (Int) -> Boolean): Boolean { var n = 0; for (y in 0 until height step 8) for (x in 0 until width step 8) if (test(getPixel(x, y))) n++; return n > 20 }

    /** the time until the screen shows `test`'s colour */
    private fun time(what: String, test: (Int) -> Boolean): Long {
        val start = SystemClock.uptimeMillis()
        while (true) {
            val s = screen()
            val took = SystemClock.uptimeMillis() - start
            if (s.has(test)) { Log.i("CaleyTest", "$what: $took ms"); return took }
            if (took > 30_000) { picture("$what-failed"); throw AssertionError("$what: not shown") }
        }
    }

    private fun openMail(ref: MailRef) = app.openings.trySend(Opening.To(Target.of("/mail/?account_id=${ref.account}&mailbox=${ref.mailbox}&uid=${ref.uid}", SERVER)!!))
    private fun back() { shell("input keyevent 4"); Thread.sleep(1500) }

    private val blue = { it: Int -> Color.blue(it) in 110..145 && Color.red(it) < 20 && Color.green(it) in 35..60 }

    @Test fun mails_open_quickly() {
        val statement = runBlocking { app.repo.searchMail("statement") }.first { "statement" in it.subject.orEmpty() }
        // (the first pass is the app just started)
        Thread.sleep(8000)
        repeat(3) { i ->
            openMail(statement.ref)
            time("mail-$i", blue)
            if (i == 0) { Thread.sleep(1000); picture("mail") }
            back()
        }
        // as from a notification: nothing of it is on the phone
        runBlocking { app.offline.trim("raw:", 0); app.offline.trim("mail:", 0) }
        app.lately.evictAll()
        openMail(statement.ref)
        time("mail-from-the-server", blue)
        back()
    }

    /** Its beginning stands there as fast as a short mail does, the rest follows. */
    @Test fun a_long_newsletter_opens_quickly() {
        val mail = runBlocking { Newsletter.put(app.client) }
        val magenta = { it: Int -> Color.red(it) > 230 && Color.green(it) < 40 && Color.blue(it) > 230 }
        Thread.sleep(3000)
        repeat(3) { i ->
            openMail(mail)
            time("newsletter-$i", magenta)
            if (i == 0) { Thread.sleep(3000); picture("newsletter") }
            back()
        }
    }

    @Test fun an_open_mail_can_be_deleted() {
        val mail = runBlocking { app.repo.searchMail("digest") }.first { it.mailbox == "INBOX" }
        openMail(mail.ref); await(mail.subject!!); Thread.sleep(1000)
        val bin = place("the delete button") { it.contentDescription?.toString() == text(R.string.delete) }
        assertTrue("$bin", bin.width() >= 48 * instrument.targetContext.resources.displayMetrics.density - 1 && bin.right <= screen().width)
        tap(bin)
        await(text(R.string.undo))
        wait("the mail to be gone from the server") { runBlocking { app.repo.searchMail("digest") }.none { it.ref == mail.ref }.takeIf { it } }
    }

    /** This phone let into the web's vault by the browser beside it (scripts/vault-browser), then an encrypted mail opened with the PIN. */
    @Test fun encrypted_mail_is_read_with_the_web_s_vault() {
        val mails = runBlocking { app.offline.refresh(app.repo.mails(MailView("demo-work", "Drafts"))); app.offline.kept(app.repo.mails(MailView("demo-work", "Drafts"))) }!!.messages
        val secret = mails.firstOrNull { it.isEncrypted }
        assumeTrue("no browser with a vault", secret != null)
        openMail(secret!!.ref)
        wait("how the phone stands to the vault") { (app.encryption.state.value != null).takeIf { it } }
        Thread.sleep(1000)
        if (has(text(R.string.set_up))) joinTheVault()
        // (opened: it asks for the PIN by itself)
        withPin("the mail's text") { !has(text(R.string.set_up)) && app.encryption.state.value?.unlocked == true }
        time("encrypted") { Color.red(it) > 230 && Color.green(it) < 40 && Color.blue(it) > 230 }
        Thread.sleep(500); picture("encrypted")
        runBlocking { app.encryption.lock() }
        Thread.sleep(1500); picture("encrypted-locked")
        assertTrue(!screen().has { Color.red(it) > 230 && Color.green(it) < 40 && Color.blue(it) > 230 })
    }

    private fun joinTheVault() {
        tap(text(R.string.set_up)); await(text(R.string.vault_join)); picture("vault-join")
        tap(text(R.string.vault_join))
        withPin("the emojis or the vault") { has("Approve this phone") || has(text(R.string.vault_locked).take(12)) || has(text(R.string.vault_open).take(12)) }
        picture("vault-waiting")
        withPin("the browser to let it in") { !has("Approve this phone") && (has(text(R.string.vault_unlock_button)) || has(text(R.string.vault_lock))) }
        picture("vault-in")
        back()
    }

    /** The wiki that browser made: opened with the PIN, read with its picture, changed, searched; nothing of it in the database, nothing on the screen once locked. */
    @Test fun an_encrypted_wiki_is_read_and_written() {
        val magenta = { it: Int -> Color.red(it) > 230 && Color.green(it) < 40 && Color.blue(it) > 230 }
        val wiki = runBlocking { app.offline.refresh(app.repo.sealedSpaces); app.offline.kept(app.repo.sealedSpaces) }!!.firstOrNull { it.name == "Diary" }
        assumeTrue("no browser with an encrypted wiki", wiki != null)
        tap(text(R.string.wiki)); await("Work notes")
        tap(text(R.string.my_wiki)); await("Diary"); Thread.sleep(1000); picture("wikis"); tap("Diary")
        withPin("how the wiki stands") { has(text(R.string.set_up)) || has("Garden") }
        if (has(text(R.string.set_up))) {
            picture("wiki-closed"); joinTheVault()
            wait("the wiki or its lock") { (has("Garden") || has(text(R.string.vault_unlock_button))).takeIf { it } }
            if (has(text(R.string.vault_unlock_button))) tap(text(R.string.vault_unlock_button))
            withPin("the wiki's pages") { has("Garden") }
        }
        Thread.sleep(500); picture("wiki-open")
        tap("Garden"); await("pot"); time("wiki-picture", magenta); Thread.sleep(500); picture("wiki-page")

        tap(text(R.string.edit)); val field = wait("the text") { node { it.isEditable && "pot" in it.text?.toString().orEmpty() } }
        val written = "Moved on the phone, under the fifth pot.\n\nWater a day:\n\n```math\n#box(fill: rgb(\"#00ff00\"), inset: 1em)[\$v_\"watering\"/2\$]\n```\n\n" + field.text
        field.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, written) })
        // (long enough for the text under way to be kept)
        Thread.sleep(1500); tap(text(R.string.save)); wait("the page again") { (has("fifth pot") && node { it.isEditable } == null).takeIf { it } }
        time("wiki-formula") { Color.red(it) < 40 && Color.green(it) > 230 && Color.blue(it) < 40 }
        Thread.sleep(500); picture("wiki-saved")
        val at = runBlocking { app.repo.sealedSpaces.let { app.offline.kept(it)!! }.first { it.name == "Diary" }.asSpace().param }
        val garden = runBlocking { app.sealed.tree(at) }.items.first { it.title == "Garden" }
        // a picture and a status go in by the page as well: the server gets the picture as something it cannot read
        val gif = android.util.Base64.decode("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7", 0)
        val file = runBlocking { app.repo.setStage(at, garden.id, Stage.WAITING); app.repo.upload(at, WikiUpload("dot.gif", "image/gif", gif.size.toLong()) { gif.inputStream() }) }
        assertTrue(file.url, isSealedFile(file.url) && file.type == "image/gif")
        assertTrue(!runBlocking { app.client.get(app.client.url(file.url))!!.first }.decodeToString().startsWith("GIF"))
        assertTrue(runBlocking { app.sealed.page(at, garden.id) }.data.stage == "waiting")
        // as a large one, which the app encrypts itself (smaller here: the server beside the test may be an older one): opened by the app, and by the web's code in the page
        val film = ByteArray(9 * 1024 * 1024) { (it * 31 shr 7).toByte() }
        runBlocking {
            var gone = 0L
            // (a server from before uploads in parts: it is main's, not this branch's)
            val stored = try { app.sealed.inPieces(at, WikiUpload("film.bin", WikiFiles.OTHER, film.size.toLong()) { film.inputStream() }) { gone = it } } catch (e: HttpError) { if (e.status !in 404..405) throw e; Log.w("PhoneTest", "no uploads in parts there"); return@runBlocking }
            check(gone == film.size.toLong()) { "sent $gone" }
            check(app.sealed.large(at, file.url) == null) { "a small one is no large one" }
            val large = app.sealed.large(at, stored.url)!!
            check(large.name == "film.bin" && large.size == film.size.toLong()) { "${large.name} ${large.size}" }
            val to = File(instrument.targetContext.cacheDir, "film.bin")
            try { app.sealed.save(large, to) {}; check(to.readBytes().contentEquals(film)) { "another file" } } finally { to.delete() }
            check(app.sealed.file(at, stored.url).bytes.contentEquals(film)) { "another file in the page" }
        }
        runBlocking {
            // moved, its versions, deleted and brought back, all with what the page's own code encrypts
            val shed = app.repo.addPage(at, null, "Shed", "Rake, see [the garden](entry:${garden.id})")
            val changed = app.repo.savePage(at, shed, "Shed", "Rake and spade")
            app.repo.movePage(at, shed.id, garden.id, null)
            check(app.sealed.tree(at).items.first { it.id == shed.id }.parent == garden.id) { "not moved" }
            val versions = app.repo.versions(at, shed.id)
            // (moving makes a version too)
            val current = versions.first { it.current }.rev
            check(current > changed.rev && versions.map { it.rev }.containsAll(listOf(shed.rev, changed.rev))) { "the versions: $versions" }
            check(app.repo.version(at, shed.id, shed.rev).data.body.startsWith("Rake, see")) { "not the version" }
            app.repo.restoreVersion(at, shed.id, shed.rev, current)
            check(app.sealed.links(at, garden.id).items.any { it.id == shed.id }) { "not linked" }
            app.repo.deletePages(at, listOf(shed.id))
            val gone = app.repo.trash(at).first { it.title == "Shed" }
            check(app.repo.untrash(at, gone).data.body.startsWith("Rake, see")) { "not brought back" }
            app.repo.deletePages(at, listOf(shed.id))
            app.repo.erase(at, app.repo.trash(at).first { it.title == "Shed" })
            check(app.repo.trash(at).none { it.title == "Shed" } && app.sealed.tree(at).items.none { it.title == "Shed" }) { "still there" }
        }
        await(text(R.string.stage_waiting)); picture("wiki-status")
        writeTogether("/en/wiki/?space=$at&path=${garden.path}", "wiki-together")
        back()
        tap(place("the search") { it.contentDescription?.toString() == text(R.string.search) })
        wait("its field") { node { it.isEditable } }.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, "blue tin") })
        await("Seeds"); picture("wiki-found")

        runBlocking { app.encryption.lock() }
        await(text(R.string.sealed_locked)); picture("wiki-locked")
        assertTrue(!has("Seeds"))
        for (f in instrument.targetContext.dataDir.walk().filter { it.isFile && it.length() < 50_000_000 }) {
            val bytes = String(f.readBytes(), Charsets.ISO_8859_1)
            for (word in listOf("fifth pot", "By the phone", "by the web", "third pot", "Poppies", "watering")) assertTrue("$f has “$word”", word !in bytes)
        }
    }

    /** With the browser beside it (scripts/vault-browser), which writes in the page at `address`, shown here, as soon as it is asked to. */
    private fun writeTogether(address: String, name: String) {
        runBlocking { app.repo.addPage("", null, "Write with me: $address", "") }
        tap(text(R.string.edit))
        // (Compose gives a field that holds a text no description)
        val field = { node { it.isEditable && "by the web" in it.text?.toString().orEmpty() } }
        wait("what the browser writes") { field()?.takeIf { it.text.endsWith("and by the web") } }
        picture("$name-theirs")
        assertTrue(node { it.contentDescription?.toString().orEmpty().endsWith("is writing here too") } != null)
        // (typed as a keyboard does, at the beginning, while the other's cursor is at the end)
        field()!!.performAction(AccessibilityNodeInfo.ACTION_FOCUS)
        field()!!.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, Bundle().apply { putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, 0); putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, 0) })
        shell("input text By%sthe%sphone.%s")
        wait("the browser to see it") { field()?.takeIf { it.text.endsWith("by the web, which saw it") && it.text.startsWith("By the phone. ") } }
        picture("$name-both")
        tap(text(R.string.save))
        wait("the page again") { (has("By the phone. ") && node { it.isEditable } == null).takeIf { it } }
        // (the keyboard goes with the editor; while it is there, Back is for it)
        Thread.sleep(1500); picture("$name-saved")
    }

    @Test fun a_page_is_written_together() {
        assumeTrue("no browser beside it", runBlocking { app.offline.refresh(app.repo.sealedSpaces); app.offline.kept(app.repo.sealedSpaces) }!!.any { it.name == "Diary" })
        val page = runBlocking { app.repo.addPage("", null, "Together", "## Plan\n\n- [ ] Tickets\n- [ ] A room with a view\n\nWritten by nobody") }
        app.openings.trySend(Opening.To(Target.WikiPage("", page.id, null)))
        await("Written by nobody")
        writeTogether("/en/wiki/?path=${page.path}", "together")
        val saved = runBlocking { app.offline.refresh(app.repo.page("", page.id)); app.offline.kept(app.repo.page("", page.id)) }!!.data.body
        assertTrue(saved, saved.startsWith("By the phone. ## Plan") && saved.endsWith("Written by nobody and by the web, which saw it"))
    }

    /** Waits for what the app shows (the prompt of the phone's lock has the same words), and gives the phone's PIN whenever its lock asks for it. */
    private fun withPin(what: String, there: () -> Boolean) = try {
        wait(what) {
            if (instrument.uiAutomation.rootInActiveWindow?.packageName == "com.android.systemui" && node { it.isEditable || it.isPassword } != null) { Log.i("CaleyTest", "PIN for $what"); shell("input text 1234"); shell("input keyevent 66"); Thread.sleep(2500) }
            true.takeIf { instrument.uiAutomation.rootInActiveWindow?.packageName == instrument.targetContext.packageName && there() }
        }
    } catch (e: AssertionError) {
        picture("failed-vault")
        node { n -> n.text?.let { Log.i("CaleyTest", "on the screen: $it") }; false }
        throw e
    }

    /** From the list, as a person does it, filmed: whether it comes in one piece. */
    @Test fun a_mail_comes_in_one_piece() {
        runBlocking { app.offline.trim("raw:", 0); app.offline.trim("mail:", 0) }
        app.lately.evictAll()
        // (the list has them loaded when it is come to, not when they are taken from under it)
        tap(text(R.string.today)); Thread.sleep(1500)
        tap(text(R.string.mail)); await("Urgent: new bank"); Thread.sleep(4000)
        filmed("mail") { tap("Urgent: new bank details for invoice #2405"); Thread.sleep(3000) }
    }

    private fun filmed(name: String, act: () -> Unit) {
        val filming = Thread { shell("screenrecord --time-limit 7 --size 360x800 /data/local/tmp/$name.mp4") }.apply { start() }
        Thread.sleep(1500)
        act()
        filming.join()
    }

    @Test fun diagrams_are_drawn() {
        val d2 = runBlocking { app.repo.addPage("", null, "D2 test", "Before it\n\n```d2\nPhone -> Server: asks {style.stroke: \"#ff00ff\"}\nServer.style.fill: \"#ff00ff\"\n```\n\nAfter it") }
        app.openings.trySend(Opening.To(Target.WikiPage("", d2.id, null)))
        await("After it")
        time("d2") { Color.red(it) > 230 && Color.green(it) < 40 && Color.blue(it) > 230 }
        Thread.sleep(500); picture("d2")
        val mermaid = runBlocking { app.repo.addPage("", null, "Mermaid test", "Before it\n\n```mermaid\nflowchart LR\n  A[Phone] -->|asks| B[Server]\n  style B fill:#ff00ff\n```\n\nAfter mermaid") }
        app.openings.trySend(Opening.To(Target.WikiPage("", mermaid.id, null)))
        await("After mermaid")
        time("mermaid") { Color.red(it) > 230 && Color.green(it) < 40 && Color.blue(it) > 230 }
        Thread.sleep(500); picture("mermaid")
    }

    /** Formulas as the phone's web view lays them out and the app draws them; the last one's text only a browser has letters for. */
    @Test fun formulas_are_drawn() {
        val page = runBlocking { app.repo.addPage("", null, "Formula test", "Before it: \$`integral_0^oo e^(-x^2) dif x = sqrt(pi)/2`$, in a line\n\n```math\n#box(fill: rgb(\"#ff00ff\"), inset: 1em)[\$sum_(i=1)^n i = (n(n+1))/2\$]\n```\n\n```math\n\"скорость\" = v/t\n```\n\nAfter formulas") }
        app.openings.trySend(Opening.To(Target.WikiPage("", page.id, null)))
        await("After formulas")
        time("formulas") { Color.red(it) > 230 && Color.green(it) < 40 && Color.blue(it) > 230 }
        Thread.sleep(500); picture("formulas")
    }

    /** The way back by the system's gesture and by its button, filmed: no assertion sees what looks wrong. */
    @Test fun the_way_back() {
        tap(text(R.string.wiki)); await("Work notes")
        tap("Home"); await("Pages below"); Thread.sleep(1000)
        val (w, h) = screen().let { it.width to it.height }
        filmed("back") {
            shell("input swipe 2 ${h / 2} ${w * 2 / 3} ${h / 2} 700")
            Thread.sleep(1500)
            assertTrue(has("Work notes"))
            tap("Home"); Thread.sleep(1500)
            shell("input keyevent 4")
        }
    }

    /** What the launcher starts when a shortcut is tapped, with the app left on a page. */
    @Test fun a_shortcut_leads_to_its_screen() {
        // (the test of the encrypted wiki leaves that one as the wiki shown last)
        app.settings.space = ""
        tap(text(R.string.wiki)); await("Work notes")
        tap("Home"); await("Pages below")
        shell("input keyevent 3"); Thread.sleep(1500)
        val context = instrument.targetContext
        val offered = context.getSystemService(android.content.pm.ShortcutManager::class.java).dynamicShortcuts
        assertTrue("$offered", offered.size == Shortcut.entries.size)
        // (as a tap in the launcher, which this test is not allowed to be)
        fun go(to: Shortcut) = shell("am start -a ${Shortcut.ACTION} --es app.caley.to ${to.id} -n ${context.packageName}/${MainActivity::class.java.name}")
        go(Shortcut.TASKS); await("Send the quarterly report"); picture("shortcut-tasks")
        go(Shortcut.WIKI); await("Work notes")
        assertTrue(!has("Pages below"))
    }

    private companion object { const val SERVER = "http://localhost:3000" }
}
