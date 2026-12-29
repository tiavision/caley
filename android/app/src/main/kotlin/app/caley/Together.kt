package app.caley

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import android.os.SystemClock
import app.caley.core.Page
import app.caley.core.SharedText
import app.caley.core.TextChange
import app.caley.core.json
import app.caley.core.move
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject
import java.util.concurrent.atomic.AtomicInteger

/**
 * A wiki page as it is written in the app's editor, together with everyone else who writes it there or in a browser. The
 * web's own code (frontend/app-vault/src/live.ts, in [Encryption]'s page) has the shared text and the connection; here is
 * the text on the screen. Without a connection it is an ordinary text that the app saves by itself. On the main thread.
 *
 * @param base the page the text is an edit of
 * @param shared what of a text that was typed before everyone has
 */
class Together(private val caley: Caley, private val space: String, base: Page, title: String, body: String, shared: Text?, again: Boolean) {
    @Serializable data class Text(val title: String, val body: String)
    @Serializable data class Person(val name: String = "", val color: String = "")
    @Serializable data class Cursor(val id: String, val name: String = "", val color: String = "", val from: Int, val to: Int)

    @Serializable private sealed interface Event
    @Serializable @SerialName("page") private data class Stored(val page: Page) : Event
    @Serializable @SerialName("kept") private data class Kept(val title: String, val body: String) : Event
    @Serializable @SerialName("change") private data class Change(val n: Int, val no: Int, val from: Text, val title: String, val changes: List<TextChange>) : Event
    @Serializable @SerialName("state") private data class State(val status: String, val reason: String = "", val no: Int = 0, val people: List<Person> = emptyList(), val cursors: List<Cursor> = emptyList()) : Event
    @Serializable private data class Discarded(val again: Boolean = false, val left: Boolean = false)
    @Serializable private data class Saved(val again: Boolean = false, val alone: Boolean = false)

    var title by mutableStateOf(title); private set
    var body by mutableStateOf(TextFieldValue(body)); private set

    /** the page as last saved, as far as the text has it */
    var base by mutableStateOf(base)
    var shared by mutableStateOf(shared ?: Text(base.data.title, base.data.body)); private set
    var people by mutableStateOf(emptyList<Person>()); private set
    var cursors by mutableStateOf(emptyList<Cursor>()); private set
    var reason by mutableStateOf(""); private set
    private var status by mutableStateOf("connecting")

    /** something was typed on this phone: leaving asks what becomes of it */
    var typed by mutableStateOf(again); private set
    /** what was typed before and never saved came with the shared text */
    var found by mutableStateOf(false); private set

    val edited get() = title != base.data.title || body.text != base.data.body
    /** there is a shared text, also while the connection is lost */
    var joined by mutableStateOf(false); private set
    val isAway get() = status == "away"
    /** the page is gone, or no longer the user's to write */
    val shut get() = status == "ended" && (reason == "gone" || reason == "forbidden")

    /** asked before the text changes by others, with where the cursor is and where a place goes */
    var before: (Int, (Int) -> Int) -> Unit = { _, _ -> }

    private val text = SharedText(title, body)
    private var name = ""
    private var newest: Page? = null
    private var typedAt = 0L
    private var focused = false
    private var sending: Job? = null
    private var ending: Job? = null

    /** Writes with the others for as long as it runs; what is typed last still goes out after that. */
    suspend fun share() {
        ending?.cancelAndJoin()
        while (true) {
            val events = open()
            try {
                while (!shut) { val e = events.receive(); if (e == Encryption.LOST) break; take(e, waits = true); if (reason == "unavailable") break }
                if (shut) kotlinx.coroutines.awaitCancellation()
            } catch (e: kotlinx.coroutines.CancellationException) {
                end(events)
                throw e
            }
            // the page it runs in has ended, or there was no connection to begin with: again, from what everyone has
            caley.encryption.unfollow(name)
            val wait = if (reason == "unavailable") 15_000L else 1000L
            still()
            delay(wait)
        }
    }

    private fun open(): Channel<String> {
        name = "t${count.incrementAndGet()}"
        text.again()
        still()
        return caley.encryption.follow(name).also {
            tell("wikiLiveOpen") {
                put("live", name); put("space", space); put("page", base.id); put("title", title); put("body", body.text)
                putJsonObject("base") { put("title", shared.title); put("body", shared.body) }
            }
        }
    }

    private fun still() { status = "connecting"; reason = ""; joined = false; people = emptyList(); cursors = emptyList() }

    private fun end(events: Channel<String>) {
        val name = name
        ending = caley.scope.launch(Dispatchers.Main) {
            try {
                if (joined) withTimeoutOrNull(2500) {
                    hand()
                    while (shared != Text(title, body.text)) { val e = events.receive(); if (e == Encryption.LOST) break; take(e, waits = false) }
                }
            } finally {
                caley.encryption.unfollow(name)
                caley.encryption.tell("wikiLiveClose", buildJsonObject { put("live", name) })
            }
        }
    }

    private fun tell(what: String, args: JsonObjectBuilder.() -> Unit) = caley.encryption.tell(what, buildJsonObject(args))

    private suspend fun take(event: String, waits: Boolean) {
        when (val e = json.decodeFromString<Event>(event)) {
            is Stored -> { newest = e.page; rebase() }
            is Kept -> shared = Text(e.title, e.body)
            is State -> {
                val first = !joined && e.status == "live"
                status = e.status; reason = e.reason; people = e.people
                // (of a text from before what was typed since: there will be others)
                if (e.no == text.no && !text.waits) cursors = e.cursors
                if (e.status == "live") joined = true else if (e.status == "ended") joined = false
                if (first) { rebase(); found = people.isEmpty() && edited }
            }
            is Change -> {
                // a keyboard loses the word it is at when the text changes under it: that waits for a pause, a short one
                if (waits) { val since = SystemClock.uptimeMillis(); while (body.composition != null && SystemClock.uptimeMillis().let { it - typedAt < 400 && it - since < 1500 }) delay(40) }
                val here = text.take(e.n, e.no, e.from.title to e.from.body, e.title, e.changes)
                title = text.title
                if (here.isNotEmpty()) {
                    val at = body.selection
                    before(at.end, here::move)
                    body = TextFieldValue(text.body, TextRange(here.move(at.start), here.move(at.end)))
                    cursors = cursors.map { it.copy(from = here.move(it.from), to = here.move(it.to)) }
                }
                if (text.waits) hand()
            }
        }
    }

    /** With a shared text, what others saved is in it. */
    private fun rebase() { newest?.takeIf { joined && it.rev > base.rev }?.let { base = it; found = false } }

    fun type(title: String, body: TextFieldValue) {
        val change = text.type(title, body.text)
        if (change != null || title != this.title) { typedAt = SystemClock.uptimeMillis(); typed = true }
        this.title = title
        this.body = body
        if (change != null) { val all = listOf(change); cursors = cursors.map { it.copy(from = all.move(it.from), to = all.move(it.to)) } }
        // (a word swiped in is one edit)
        if (text.waits && sending?.isActive != true) sending = caley.scope.launch(Dispatchers.Main) { delay(40); hand() }
    }

    private fun JsonObjectBuilder.edit() {
        put("no", text.hand()); put("seen", text.seen); put("title", title); put("body", body.text)
        at()
    }

    private fun JsonObjectBuilder.at() { if (focused) putJsonObject("at") { put("from", body.selection.start); put("to", body.selection.end) } else put("at", JsonNull) }

    private fun hand() { if (text.waits) tell("wikiLiveEdit") { edit() } }

    /** Where the user writes now; an edit under way says so itself. */
    fun point(focused: Boolean) {
        this.focused = focused
        if (!text.waits) tell("wikiLivePoint") { put("no", text.no); put("seen", text.seen); at() }
    }

    /** Somebody may have saved the page. */
    fun look() { if (joined) caley.encryption.tell("wikiLivePage", JsonObject(emptyMap())) }

    /** Makes what everyone typed a version; false without a shared text: the app is to save by itself. */
    suspend fun save(): Boolean {
        for (i in 1..100) {
            if (!joined) return false
            val said = json.decodeFromString<Saved>(caley.sealed.ask("wikiLiveSave", space) { edit() }.first)
            if (said.alone) return false
            if (!said.again) return true
            // what others typed just now comes into the text first
            delay(50)
        }
        throw java.io.IOException("others do not stop typing")
    }

    /** Takes back what was typed on this phone since the last version, or [all] that anybody typed; whether unsaved text of others is left. */
    suspend fun discard(all: Boolean): Boolean {
        for (i in 1..100) {
            if (!joined) return false
            val said = json.decodeFromString<Discarded>(caley.sealed.ask("wikiLiveDiscard", space) { edit(); put("all", all) }.first)
            if (!said.again) { typed = false; return said.left }
            delay(50)
        }
        throw java.io.IOException("others do not stop typing")
    }

    private companion object { val count = AtomicInteger() }
}
