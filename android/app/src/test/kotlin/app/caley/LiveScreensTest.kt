package app.caley

import android.graphics.Bitmap
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.unit.dp
import app.caley.core.Target
import app.caley.ui.formatDay
import kotlinx.coroutines.runBlocking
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
        tap("Bob Chen"); await("Reply"); shot("read")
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
        rule.onAllNodesWithText("Bob Chen").onFirst().performTouchInput { longClick() }; await("Select"); shot("held"); tap("Select several"); await("1 selected"); shot("chosen"); back()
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
        tap("Bob Chen"); await("Antworten"); shot("read")
        val screen = rule.onAllNodes(isRoot()).onFirst().getUnclippedBoundsInRoot()
        for (label in listOf("Archivieren", "Löschen")) {
            val at = rule.onNodeWithContentDescription(label).getUnclippedBoundsInRoot()
            assertTrue("$label: $at", at.right - at.left >= 48.dp && at.right <= screen.right && at.left >= screen.left)
        }
        tapLabel("Löschen"); await("Rückgängig"); shot("deleted")
        rule.onAllNodesWithText("Bob Chen").assertCountEquals(0)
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

    @Test fun more() { prefix = "more-"; sheets() }
    /** A full month: titles over several lines, days over several columns, what has no room counted. */
    private fun month(name: String) { prefix = "$name-"; tap(rule.activity.getString(R.string.calendar)); tap(rule.activity.getString(R.string.month)); shot("month") }
    /** From a day tapped in the month Back leads to the month, which is what the calendar opens with from then on. */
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
    @Test fun a_month() = month("full")
    @Test @Config(qualifiers = "w360dp-h640dp-xhdpi", fontScale = 1.3f) fun a_month_on_a_small_phone_with_large_type() = month("small")
    @Test @Config(qualifiers = "w800dp-h360dp-land-xhdpi") fun a_month_held_sideways() = month("wide")

    @Test @Config(qualifiers = "+de-night") fun german() { prefix = "de-"; shot("mail"); tap("Kalender"); tap("Monat"); shot("month"); tap("Heute"); shot("today") }
    @Test fun light() { prefix = "light-"; tour() }
    @Test @Config(qualifiers = "+night") fun dark() { prefix = "dark-"; tour() }
}
