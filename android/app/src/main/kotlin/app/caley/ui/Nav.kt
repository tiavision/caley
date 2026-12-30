package app.caley.ui

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.activity.ComponentActivity
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.lifecycle.withResumed
import androidx.navigation.NavDestination
import androidx.navigation.NavDestination.Companion.hasRoute
import androidx.navigation.NavHostController
import androidx.navigation.toRoute
import app.caley.Caley
import app.caley.Opening
import app.caley.R
import app.caley.Shortcut
import app.caley.Writing
import app.caley.core.Attachment
import app.caley.core.Attendee
import app.caley.core.Contact
import app.caley.core.ContactDraft
import app.caley.core.Event
import app.caley.core.FileKind
import app.caley.core.HttpError
import app.caley.core.Mail
import app.caley.core.MailContent
import app.caley.core.MailRef
import app.caley.core.SignedOut
import app.caley.core.Target
import app.caley.core.Task
import app.caley.core.VCard
import app.caley.core.byAddress
import app.caley.core.isSealed
import app.caley.core.json
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import java.io.IOException
import java.time.LocalDate
import java.time.LocalTime

@Serializable object TodayRoute
@Serializable object MailRoute
@Serializable object CalendarRoute
@Serializable object TasksRoute
@Serializable object WikiRoute
@Serializable data class ReadRoute(val account: String, val mailbox: String, val uid: Long)
@Serializable data class WriteRoute(val id: String)
@Serializable data class PageRoute(val space: String, val id: String)
@Serializable data class EditRoute(val space: String, val id: String)
/** a page's versions */
@Serializable data class HistoryRoute(val space: String, val id: String, val title: String = "")
/** a wiki's deleted pages */
@Serializable data class TrashRoute(val space: String)
/** the task form; what it begins with is [Nav.task] */
@Serializable object TaskRoute
/** the contact form; what it begins with is [Nav.contact] */
@Serializable object ContactRoute
/** the event form; what it begins with is [Nav.event] */
@Serializable object EventRoute
@Serializable object PeopleRoute
/** a contact by its key, or somebody who is not in the contacts by their address */
@Serializable data class PersonRoute(val key: String? = null, val address: String? = null, val name: String = "")
@Serializable object SearchRoute
/** mails alone, as many as there are; `account` and `mailbox`, or `folder`: only there */
@Serializable data class MailSearchRoute(val q: String = "", val account: String? = null, val mailbox: String? = null, val folder: String? = null, val address: String? = null)
/** the search of an encrypted wiki, which the server has no part in; `q` is what it begins with */
@Serializable data class SealedSearchRoute(val space: String, val q: String = "")
@Serializable object SettingsRoute
@Serializable object EncryptionRoute
@Serializable object LicencesRoute

/** What comes up over a screen. */
sealed interface Over {
    data object NewAny : Over
    data class NewTask(val title: String = "", val day: LocalDate? = LocalDate.now(), val url: String? = null, val notes: String = "", val from: String = "", /** what it is made from is encrypted */ val secret: Boolean = false, /** the task it is a part of */ val parent: Task? = null) : Over
    data class NewEvent(val title: String = "", val day: LocalDate = LocalDate.now(), val time: LocalTime? = null, val notes: String = "", val from: String = "", /** who may be meant to come */ val people: List<Attendee> = emptyList()) : Over
    /** `start` is what the page begins with, then a template or, without one, `own`, then `rest` and the `files` of a mail */
    data class NewPage(val title: String = "", val space: String? = null, val parent: String? = null, val start: String = "", val from: String = "", val own: String = "", val rest: String = "", val files: List<Attachment> = emptyList(), val mail: MailRef? = null) : Over
    data class TurnInto(val mail: Mail, val content: MailContent?) : Over
    data class ToWiki(val mail: Mail, val content: MailContent?) : Over
    data class AnotherDay(val task: Task) : Over
    data class OneTask(val task: Task) : Over
    data class OneEvent(val event: Event) : Over
    /** what a calendar file holds. `mail`: the one it came with; `secret`: that is encrypted; `shared`: the mail it may be meant for instead */
    data class AddEvents(val file: ByteArray, val mail: MailRef? = null, val secret: Boolean = false, val shared: Opening.Write? = null) : Over
    /** the people of a file of contacts */
    data class AddPeople(val people: List<Contact>, val secret: Boolean = false, val shared: Opening.Write? = null) : Over
    data class Place(val space: String, val id: String) : Over
}

/** Something opened lately, for the search screen before a word is typed; `at`: where a mail was then. */
@Serializable data class Opened(val kind: String, val title: String, val link: String, val at: MailRef? = null)

val LocalNav = staticCompositionLocalOf<Nav> { error("no Nav") }

/** Goes to things, whatever they are and wherever they are linked from. */
class Nav(val controller: NavHostController, private val caley: Caley, val scope: CoroutineScope, private val context: Context) {
    var over by mutableStateOf<Over?>(null)
    /** the day the calendar shows next */
    var day by mutableStateOf<LocalDate?>(null)

    var event: EventForm? = null
        private set

    var task: TaskForm? = null
        private set
    var contact: ContactForm? = null
        private set

    fun back() { controller.popBackStack() }

    fun tab(route: Any) = controller.navigate(route) {
        popUpTo(MailRoute) { saveState = true }
        launchSingleTop = true
        restoreState = true
    }

    /** The screen of a shortcut, wherever the app was left. */
    suspend fun go(to: Shortcut) {
        val route: Any = when (to) {
            Shortcut.CALENDAR -> CalendarRoute
            Shortcut.TASKS -> TasksRoute
            Shortcut.WIKI -> WikiRoute
            Shortcut.MAIL -> MailRoute
            Shortcut.TODAY -> TodayRoute
        }
        // (the app may just have started)
        val here = controller.currentBackStackEntryFlow.first().destination
        over = null
        // what is being written is left as Back leaves it: it is kept, or the screen asks, and then the user is there
        if (isForm(here)) {
            val activity = context as ComponentActivity
            activity.lifecycle.withResumed { activity.onBackPressedDispatcher.onBackPressed() }
            withTimeoutOrNull(500) { controller.currentBackStackEntryFlow.first { !isForm(it.destination) } } ?: return
        }
        // (from a tab, as a tap on another one: what was open over it is not to be there when it is come back to)
        while (controller.currentDestination?.let(::isTab) == false) if (!controller.popBackStack()) break
        if (controller.currentDestination?.hasRoute(route::class) != true) tab(route)
    }

    private fun isForm(d: NavDestination) = d.hasRoute<WriteRoute>() || d.hasRoute<EditRoute>() || d.hasRoute<EventRoute>() ||
        d.hasRoute<TaskRoute>() || d.hasRoute<ContactRoute>()

    fun mail(mail: Mail, among: List<Mail> = emptyList()) {
        caley.scope.launch { caley.ready(mail.ref) }
        caley.listed = (among + mail).associateBy { it.ref }
        mail(mail.ref, mail.subject.orEmpty(), among.map { it.ref }, mail.messageId)
    }
    fun mail(ref: MailRef, title: String = "", among: List<MailRef> = emptyList(), messageId: String? = null) {
        caley.reading = if (ref in among) among else listOf(ref)
        // (by its Message-ID, which finds it wherever it is moved to)
        opened("mail", title, messageId?.let(Target::mailLink) ?: "/mail/?account_id=${Uri.encode(ref.account)}&mailbox=${Uri.encode(ref.mailbox)}&uid=${ref.uid}", ref)
        controller.navigate(ReadRoute(ref.account, ref.mailbox, ref.uid))
    }

    fun page(space: String, id: String, title: String = "") {
        // (what was opened lately is kept as it reads)
        if (!isSealed(space)) opened("page", title, "/wiki/?space=${Uri.encode(space)}&id=${Uri.encode(id)}")
        // (not `launchSingleTop`, which puts a page below in the place of the one it was opened from: Back goes there)
        val here = controller.currentBackStackEntry?.takeIf { it.destination.hasRoute<PageRoute>() }?.toRoute<PageRoute>()
        if (here != PageRoute(space, id)) controller.navigate(PageRoute(space, id))
    }

    /** a page of a wiki was deleted: away from it, unless the user has left it already */
    fun gone(space: String) { if (controller.currentBackStackEntry?.takeIf { it.destination.hasRoute<PageRoute>() }?.toRoute<PageRoute>()?.space == space) back() }

    /** the whole form of an event, a new one or one to change */
    fun event(form: EventForm) {
        event = form
        controller.navigate(EventRoute)
    }

    fun task(form: TaskForm) {
        task = form
        controller.navigate(TaskRoute)
    }

    /** The contact form: of a contact, or for a new one, whose page then takes the form's place. */
    fun editContact(draft: ContactDraft, saved: (Contact) -> Unit = { back() }) {
        contact = ContactForm(draft, saved)
        controller.navigate(ContactRoute)
    }

    fun person(contact: Contact) {
        opened("person", contact.name, Target.personLink(contact.uid))
        controller.navigate(PersonRoute(key = contact.key))
    }

    /** the person of an address: their contact, or the address alone */
    fun person(address: String?, name: String) = scope.launch {
        val contact = caley.offline.kept(caley.repo.contacts)?.contacts?.byAddress(address)
        if (contact != null) person(contact) else controller.navigate(PersonRoute(address = address, name = name))
    }

    fun write(writing: Writing) = scope.launch {
        caley.writings.put(writing)
        controller.navigate(WriteRoute(writing.id))
    }

    /** a mail another app asked for, with the files it gave */
    fun write(o: Opening.Write) {
        val writing = Writing(o.mail)
        if (o.files.isNotEmpty()) caley.arriving[writing.id] = o.files
        write(writing)
    }

    /** a calendar file or contacts, from another app or a mail */
    fun file(kind: FileKind, bytes: ByteArray, mail: MailRef? = null, secret: Boolean = false, shared: Opening.Write? = null) = scope.launch {
        over = when (kind) {
            FileKind.EVENTS -> Over.AddEvents(bytes, mail, secret, shared)
            FileKind.PEOPLE -> Over.AddPeople(withContext(Dispatchers.Default) { VCard.read(bytes) }, secret, shared)
        }
    }

    private fun opened(kind: String, title: String, link: String, at: MailRef? = null) {
        if (title.isBlank()) return
        scope.launch {
            val list = openedLately(caley)
            caley.offline.note(OPENED, json.encodeToString((listOf(Opened(kind, title, link, at)) + list.filter { it.link != link }).take(12)))
        }
    }

    /** A mail opened lately, wherever it is by now; without a connection as the phone has it. */
    fun again(o: Opened) {
        val target = Target.of(o.link, caley.client.server)
        if (target !is Target.MailMessage || o.at == null) return link(o.link)
        scope.launch {
            try { mail(caley.repo.locate(target.messageId), o.title, messageId = target.messageId) } catch (_: IOException) { mail(o.at, o.title, messageId = target.messageId) }
            catch (e: HttpError) { caley.say(if (e.status == 404) R.string.not_here else R.string.server_trouble) } catch (_: SignedOut) { caley.signedIn.value = app.caley.SignedIn.AGAIN }
        }
    }

    fun link(link: String, space: String = "") { Target.of(link, caley.client.server, space)?.let(::open) }

    fun open(target: Target) {
        when (target) {
            is Target.OpenMail -> mail(target.ref)
            is Target.Web -> browse(target.url)
            else -> scope.launch {
                try {
                    find(target)
                } catch (e: HttpError) {
                    caley.say(if (e.status == 404) R.string.not_here else R.string.server_trouble)
                } catch (_: IOException) {
                    caley.say(R.string.needs_connection)
                } catch (_: SignedOut) {
                    caley.signedIn.value = app.caley.SignedIn.AGAIN
                }
            }
        }
    }

    private suspend fun find(target: Target) {
        when (target) {
            is Target.MailMessage -> mail(caley.repo.locate(target.messageId))
            is Target.CalendarEvent -> over = Over.OneEvent(caley.repo.findEvent(target.uid, target.on))
            is Target.OneTask -> {
                val task = listOf(caley.repo.tasks(), caley.repo.tasks(done = true)).firstNotNullOfOrNull { q ->
                    (caley.offline.kept(q) ?: run { caley.offline.refresh(q); caley.offline.kept(q) })?.firstOrNull { it.uid == target.uid }
                }
                if (task != null) over = Over.OneTask(task) else caley.say(R.string.not_here)
            }
            is Target.Person -> {
                val contact = caley.offline.kept(caley.repo.contacts)?.contacts?.firstOrNull { it.uid == target.uid }
                if (contact != null) person(contact) else caley.say(R.string.not_here)
            }
            // (its pages are listed once it is open: the page's screen says how it stands)
            is Target.WikiPage -> if (isSealed(target.space)) (target.id ?: target.path)?.let { page(target.space, it) } else {
                val space = if (target.space in ownSpaces()) "" else target.space
                val q = caley.repo.tree(space)
                fun node() = caley.offline.kept(q)?.items?.firstOrNull { it.id == target.id || (target.id == null && it.path == target.path) }
                val node = node() ?: run { caley.offline.refresh(q); node() }
                if (node != null) page(space, node.id, node.title) else caley.say(R.string.not_here)
            }
            else -> {}
        }
    }

    private fun ownSpaces() = caley.offline.kept(caley.repo.spaces)?.items.orEmpty().filter { it.personal }.map { it.id }

    fun browse(url: String) {
        val uri = Uri.parse(url)
        try {
            if (uri.scheme == "http" || uri.scheme == "https") CustomTabsIntent.Builder().setShowTitle(true).build().launchUrl(context, uri)
            else if (uri.scheme == "mailto") app.caley.core.OutgoingMail.mailto(url)?.let { write(Writing(it)) }
            else if (uri.scheme == "tel" || uri.scheme == "geo") context.startActivity(Intent(if (uri.scheme == "tel") Intent.ACTION_DIAL else Intent.ACTION_VIEW, uri))
        } catch (_: ActivityNotFoundException) {
            caley.say(R.string.no_app)
        }
    }

    /** the place in the phone's map app; false when there is none */
    fun map(place: String): Boolean = try {
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("geo:0,0?q=" + Uri.encode(place))))
        true
    } catch (_: ActivityNotFoundException) {
        false
    }

    fun encryption() = controller.navigate(EncryptionRoute)
    fun licences() = controller.navigate(LicencesRoute)

    fun call(number: String) = browse("tel:" + Uri.encode(number))

    companion object {
        const val OPENED = "opened"
        suspend fun openedLately(caley: Caley): List<Opened> = caley.offline.note(OPENED)?.let { runCatching { json.decodeFromString<List<Opened>>(it) }.getOrNull() }.orEmpty()
    }
}
