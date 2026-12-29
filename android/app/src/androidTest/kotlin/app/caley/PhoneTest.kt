package app.caley

import android.graphics.Bitmap
import android.graphics.Color
import android.os.SystemClock
import android.util.Log
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import app.caley.core.MailRef
import app.caley.core.Target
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
 * view, a real system bar and a real clock show. Left out without a server; the App workflow has one. The times are in the
 * log (`adb logcat -s CaleyTest`), the pictures and films in the test's additional output.
 */
@OptIn(ExperimentalTestApi::class)
class PhoneTest {
    // asked for after the sign-in, over what the pictures are to show
    @get:Rule(order = 0) val allowed: GrantPermissionRule = GrantPermissionRule.grant(android.Manifest.permission.POST_NOTIFICATIONS)
    @get:Rule(order = 1) val rule = createAndroidComposeRule<MainActivity>()
    private val instrument = InstrumentationRegistry.getInstrumentation()
    private val app get() = (instrument.targetContext.applicationContext as CaleyApp).caley
    private val out by lazy { (InstrumentationRegistry.getArguments().getString("additionalTestOutputDir")?.let(::File) ?: instrument.targetContext.getExternalFilesDir(null)!!).apply { mkdirs() } }

    @Before fun signIn() {
        try { signInOnce() } catch (e: AssumptionViolatedException) { throw e } catch (e: Throwable) { picture("signin-failed"); throw e }
    }

    private fun signInOnce() {
        assumeTrue(runCatching { (URL("$SERVER/api/auth/config").openConnection() as HttpURLConnection).responseCode == 200 }.getOrDefault(false))
        if (app.keys.tokens != null) return
        rule.onNode(hasSetTextAction()).performTextInput(SERVER)
        tap(text(R.string.signin_go))
        await("Bob Chen")
    }

    private fun text(id: Int) = rule.activity.getString(id)
    private fun tap(text: String) = rule.onAllNodesWithText(text).onFirst().performClick()
    private fun await(text: String) = try { rule.waitUntilAtLeastOneExists(hasText(text, substring = true), 30_000) } catch (e: Throwable) { picture("failed"); throw e }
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
    private fun back() { rule.runOnUiThread { rule.activity.onBackPressedDispatcher.onBackPressed() }; Thread.sleep(1500) }

    @Test fun mails_open_quickly() {
        val statement = runBlocking { app.repo.searchMail("statement") }.first { "statement" in it.subject.orEmpty() }
        // (the first pass is the app just started)
        Thread.sleep(8000)
        repeat(3) { i ->
            openMail(statement.ref)
            time("mail-$i") { Color.blue(it) in 110..145 && Color.red(it) < 20 && Color.green(it) in 35..60 }
            if (i == 0) { Thread.sleep(1000); picture("mail") }
            back()
        }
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

    /** The way back by the system's gesture and by its button, filmed: no assertion sees what looks wrong. */
    @Test fun the_way_back() {
        tap(text(R.string.wiki)); await("Work notes")
        tap("Home"); await("Pages below"); Thread.sleep(1000)
        val (w, h) = rule.activity.resources.displayMetrics.let { it.widthPixels to it.heightPixels }
        val film = "/data/local/tmp/back.mp4"
        val filming = Thread { shell("screenrecord --time-limit 7 --size 360x800 $film") }.apply { start() }
        Thread.sleep(1500)
        shell("input swipe 2 ${h / 2} ${w * 2 / 3} ${h / 2} 700")
        Thread.sleep(1500)
        assertTrue(rule.onAllNodesWithText("Work notes").fetchSemanticsNodes().isNotEmpty())
        tap("Home"); Thread.sleep(1500)
        shell("input keyevent 4")
        filming.join()
    }

    private companion object { const val SERVER = "http://localhost:3000" }
}
