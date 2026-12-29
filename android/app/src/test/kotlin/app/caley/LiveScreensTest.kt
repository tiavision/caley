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
        await("Bob Chen")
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
        tap("Morning Standup"); shot("event"); back()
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

    @Test fun more() { prefix = "more-"; sheets() }
    @Test @Config(qualifiers = "+de-night") fun german() { prefix = "de-"; shot("mail"); tap("Kalender"); tap("Monat"); shot("month"); tap("Heute"); shot("today") }
    @Test fun light() { prefix = "light-"; tour() }
    @Test @Config(qualifiers = "+night") fun dark() { prefix = "dark-"; tour() }
}
