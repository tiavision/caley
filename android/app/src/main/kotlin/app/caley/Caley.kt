package app.caley

import android.app.Application
import android.content.Context
import android.os.Build
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import androidx.annotation.StringRes
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import app.caley.core.HttpError
import app.caley.core.Client
import app.caley.core.Fetched
import app.caley.core.FileKind
import app.caley.core.Held
import app.caley.core.MailRef
import app.caley.core.MemoryVault
import app.caley.core.Offline
import app.caley.core.OutgoingMail
import app.caley.core.readText
import app.caley.core.Repository
import app.caley.core.SignIn
import app.caley.core.SignInError
import app.caley.core.SignedOut
import app.caley.core.Target
import app.caley.core.Tokens
import app.caley.core.User
import app.caley.core.Vault
import coil3.ImageLoader
import coil3.PlatformContext
import coil3.SingletonImageLoader
import coil3.network.okhttp.OkHttpNetworkFetcherFactory
import coil3.request.crossfade
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.IOException

open class CaleyApp : Application(), SingletonImageLoader.Factory {
    lateinit var caley: Caley
        private set

    // photos and the wiki's images come from the server, with the sign-in; nothing else is asked for
    override fun newImageLoader(context: PlatformContext) = ImageLoader.Builder(context).components { add(SealedImage.Opener(caley)); add(OkHttpNetworkFetcherFactory(callFactory = { caley.client.http })) }.crossfade(true).build()

    /** (tests have no Keystore) */
    protected open fun vault(): Vault = Keys(this)

    override fun onCreate() {
        super.onCreate()
        caley = Caley(this, vault())
        Push.channels(this)
    }
}

val Context.caley get() = (applicationContext as CaleyApp).caley

/** What the server's event stream says has changed. */
enum class Topic { MAIL, EVENTS, TASKS, CONTACTS, /** the wiki on the screen ([Caley.followWiki]) */ WIKI, /** what the server could not do ([app.caley.core.Problem]) */ PROBLEMS }

/** A line at the bottom of the screen; with `undo`, a change that can be taken back (`long`: for as long as a mail is held). */
class Notice(@param:StringRes val text: Int, val args: List<Any> = emptyList(), val long: Boolean = false, val undo: (suspend () -> Unit)? = null)

enum class SignedIn { NO, YES, /** the offline copy is there, the sign-in ran out */ AGAIN }

/** The sign-in screen's state. */
sealed interface Entering {
    data object Idle : Entering
    data object Busy : Entering
    data class Failed(val why: SignInError.Why) : Entering
}

/** Something to open: a tapped notification, a shared text, a link, a shortcut of the launcher. */
sealed interface Opening {
    data class To(val target: Target) : Opening
    /** `files`: what another app shared, attached once the mail is open */
    data class Write(val mail: OutgoingMail, val files: List<Uri> = emptyList()) : Opening
    /** a calendar file or contacts; `mail`: what it was shared as, when it may be meant for a mail instead */
    data class File(val kind: FileKind, val name: String, val bytes: ByteArray, val mail: Write? = null) : Opening
    data class Go(val to: Shortcut) : Opening
    /** a mail that was taken back */
    data class Again(val writing: Writing) : Opening
}

/** The app's one of everything. */
class Caley(private val context: Context, val keys: Vault) {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    val signIn = SignIn(device = Build.MODEL)
    val client = Client(keys, OkHttpClient(), signIn)
    val offline = Offline(client, Database(context))
    val repo = Repository(client, offline)
    val settings = Settings(context)
    val home = HomeNetwork(context)
    val writings = Writings(context, this)
    val mermaid = Mermaid(context)
    val formulas = Formulas(context)
    val encryption = Encryption(context, this)
    val sealed = SealedWikis(this).also { repo.sealed = it }
    val mailPages = app.caley.ui.MailPages(context)

    val signedIn = MutableStateFlow(if (keys.tokens == null) SignedIn.NO else SignedIn.YES)
    val isOffline = MutableStateFlow(false)
    val notices = Channel<Notice>(Channel.BUFFERED)
    val topics = MutableSharedFlow<Topic>(extraBufferCapacity = 64)
    val openings = Channel<Opening>(Channel.BUFFERED)

    /** what is to be attached to a new mail, by its id, until its screen takes it */
    val arriving = java.util.concurrent.ConcurrentHashMap<String, List<Uri>>()

    /** the list the mail being read was opened from, to swipe through */
    var reading: List<MailRef> = emptyList()

    /** what that list says of them, to show until the mail itself is here */
    var listed: Map<MailRef, app.caley.core.Mail> = emptyMap()

    /** what screens showed lately, by its key: one that is gone back to is as it was at once, not after a look into the database */
    val lately = android.util.LruCache<String, Any>(150)

    private val contents = java.util.concurrent.ConcurrentHashMap<MailRef, kotlinx.coroutines.Deferred<app.caley.core.MailContent>>()

    fun contentRead(ref: MailRef) = lately.get("content:${ref.key}") as? app.caley.core.MailContent

    /** A mail's text, read once however many ask, and ready to be shown: its HTML has been looked through. */
    suspend fun content(ref: MailRef): app.caley.core.MailContent = contentRead(ref) ?: contents.computeIfAbsent(ref) {
        scope.async(Dispatchers.Default + kotlinx.coroutines.SupervisorJob()) {
            try { repo.content(ref).also { it.imageOrigins; it.contentIds; lately.put("content:${ref.key}", it) } } finally { contents.remove(ref) }
        }
    }.await()

    /** Has a mail on the phone and in mind before it is opened, so that it is there at once when it is. */
    suspend fun ready(ref: MailRef) {
        val query = repo.mail(ref)
        if (contentRead(ref) != null && lately.get(query.key) != null) return
        try {
            coroutineScope {
                launch { if (offline.kept(query) == null) offline.refresh(query); offline.kept(query)?.let { if (lately.get(query.key) == null) lately.put(query.key, it) } }
                launch {
                    val c = content(ref)
                    // (opened too, while the vault is)
                    if (c.encrypted && encryption.state.value?.unlocked == true) encryption.read(ref)
                }
            }
        } catch (_: java.io.IOException) {
        } catch (_: app.caley.core.HttpError) {
        } catch (_: app.caley.core.SignedOut) {
        } catch (_: EncryptionError) {
        } catch (_: NotUnlocked) {
        }
    }

    private var live: Job? = null

    init {
        scope.launch {
            offline.refused.collect { say(R.string.change_refused) }
        }
        scope.launch(Dispatchers.Main) {
            ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
                override fun onStart(owner: LifecycleOwner) { encryption.back(); start() }
                override fun onStop(owner: LifecycleOwner) { encryption.left(); live?.cancel(); SyncWorker.soon(context) }
            })
        }
        // what waits goes out as soon as there is a connection
        context.getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) { if (live?.isActive == true) start() }
        })
    }

    /** Opens a file another app gave: a calendar file or contacts. Another one goes into the mail it was shared for. */
    fun openFile(uri: Uri, type: String?, mail: Opening.Write? = null) = scope.launch {
        try {
            val (name, size) = writings.look(uri)
            // (`text/plain`, `*/*`: the sender did not look, the name says more)
            val kind = FileKind.of(type ?: runCatching { context.contentResolver.getType(uri) }.getOrNull(), name) ?: if (mail == null && size <= Writings.MOST_READ) FileKind.of(null, "", readText(writings.read(uri)).take(100)) else null
            if (kind != null && (mail == null || size <= Writings.MOST_READ)) openings.send(Opening.File(kind, name, writings.read(uri), mail))
            else if (mail != null) openings.send(mail)
            else say(R.string.no_events_or_people)
        } catch (_: java.io.IOException) {
            say(R.string.file_unreadable)
        }
    }

    fun say(@StringRes text: Int, vararg args: Any, long: Boolean = false, undo: (suspend () -> Unit)? = null) { notices.trySend(Notice(text, args.toList(), long, undo)) }

    /** a change that can be undone for a moment: said, and sent when the moment is over */
    fun undoable(@StringRes text: Int, vararg args: Any, change: suspend () -> Long) = scope.launch {
        val id = change()
        say(text, *args, undo = { if (!offline.undo(id)) say(R.string.too_late) })
        delay(Repository.UNDO_MS + 50)
        sendWaiting()
    }

    /** A mail was sent: while the server holds it, it can be taken back and written on. */
    suspend fun sent(writing: Writing, held: Held?) {
        topics.emit(Topic.MAIL)
        if (held == null) { writings.remove(writing.id); return say(R.string.sent_done) }
        writings.put(writing.copy(held = true))
        say(R.string.being_sent, long = true) {
            try {
                if (repo.takeBack(held)) openings.send(Opening.Again(writing)) else say(R.string.too_late)
            } catch (_: java.io.IOException) { say(R.string.not_taken_back) } catch (_: HttpError) { say(R.string.not_taken_back) } catch (_: SignedOut) { signedIn.value = SignedIn.AGAIN }
        }
        scope.launch { writings.over(writing.id) }
    }

    /** A mail was thrown away: for a moment it can be had back; then its links and its copy in the drafts folder go too. */
    suspend fun discarded(writing: Writing) {
        if (writing.isEmpty && writing.links.isEmpty() && writing.mail.draftId == null) { writings.remove(writing.id); return }
        writings.put(writing.copy(held = true))
        say(R.string.discarded, long = true) { openings.send(Opening.Again(writing)) }
        scope.launch {
            if (!writings.over(writing.id)) return@launch
            for (f in writing.links) runCatching { repo.withdraw(f.id) }
            writing.mail.draftId?.let { id -> if (runCatching { repo.dropDraft(writing.mail.identity, id) }.isSuccess) topics.emit(Topic.MAIL) }
        }
    }

    suspend fun sendWaiting() {
        try {
            offline.send()
        } catch (e: CancellationException) {
            throw e
        } catch (_: SignedOut) {
            signedIn.value = SignedIn.AGAIN
        } catch (_: Exception) {
            SyncWorker.soon(context)
        }
    }

    /** What reading something again came to, for the whole app: the line that says it is offline, the sign-in. */
    fun note(f: Fetched) {
        when (f) {
            Fetched.Fresh -> isOffline.value = false
            Fetched.Offline -> isOffline.value = true
            Fetched.SignedOut -> if (signedIn.value == SignedIn.YES) signedIn.value = SignedIn.AGAIN
            is Fetched.Failed -> {}
        }
    }

    val entering = MutableStateFlow<Entering>(Entering.Idle)

    /** Starts signing in at a server; `browse` opens the provider's page in the phone's browser. */
    fun enterAt(address: String, browse: (String) -> Boolean) = entering {
        if (home.blocks(SignIn.origin(address).orEmpty())) throw SignInError(SignInError.Why.HOME)
        val (server, config) = signIn.find(address)
        // (the provider may be at home where Caley is not)
        if (home.blocks(config.issuer.orEmpty())) throw SignInError(SignInError.Why.HOME)
        settings.server = server
        if (config.demo) enter(Tokens(server, demo = true)) else {
            val pending = signIn.start(server, config)
            keys.pending = pending
            if (!withContext(Dispatchers.Main) { browse(pending.url) }) throw SignInError(SignInError.Why.PROVIDER)
        }
    }

    /** The browser came back from the provider. */
    fun cameBack(redirect: String) {
        val pending = keys.pending ?: return
        entering {
            val tokens = signIn.finish(pending, redirect)
            keys.pending = null
            enter(tokens)
        }
    }

    private fun entering(block: suspend () -> Unit) {
        if (entering.value == Entering.Busy) return
        entering.value = Entering.Busy
        scope.launch {
            entering.value = try {
                block()
                Entering.Idle
            } catch (e: SignInError) {
                Entering.Failed(e.why)
            }
        }
    }

    private suspend fun enter(tokens: Tokens) {
        // Caley itself must take the token, not only the provider give it. Asked apart from the app's own requests: until it
        // is known whose sign-in this is, nothing that waits on the phone may go out with it
        val new = MemoryVault(tokens)
        val user = try {
            Client(new, OkHttpClient(), signIn).let { it.read<User>(it.url(repo.user.path)) }
        } catch (e: Exception) {
            throw if (e is IOException) SignInError(SignInError.Why.UNREACHABLE, cause = e) else if (e is CancellationException) e else SignInError(SignInError.Why.REFUSED, e.message, e)
        }
        // another server, or another person: nothing of the one before stays, and nothing of theirs is sent
        val old = keys.tokens
        if (old == null) forget()
        else if (old.server != tokens.server || old.demo != tokens.demo || offline.kept(repo.user)?.isSame(user) != true) leave()?.let { scope.launch { signIn.end(it) } }
        encryption.belongTo("${tokens.server} ${user.id.ifEmpty { user.displayName }}", "${tokens.server} ${user.displayName}")
        keys.session = new.session
        keys.tokens = new.tokens
        offline.refresh(repo.user)
        signedIn.value = SignedIn.YES
        SyncWorker.every(context)
        start()
    }

    /** Drops everything there is of whoever was signed in, pictures and opened files included. */
    private suspend fun forget() {
        offline.clear()
        lately.evictAll()
        writings.forget()
        SingletonImageLoader.get(context).memoryCache?.clear()
        context.cacheDir.listFiles()?.forEach { it.deleteRecursively() }
    }

    /** Ends what runs for whoever is signed in, and forgets them; the sign-in, to be ended at the server too. */
    private suspend fun leave(): Tokens? {
        live?.cancel()
        Push.off(context)
        encryption.signedOut()
        val tokens = keys.tokens
        keys.session = null
        keys.tokens = null
        forget()
        return tokens
    }

    suspend fun signOut() {
        SyncWorker.stop(context)
        val tokens = leave()
        signedIn.value = SignedIn.NO
        tokens?.let { signIn.end(it) }
    }

    /** Deletes the account with everything the server keeps for it, and signs out here; what to say when it did not work. */
    suspend fun deleteAccount(): Int? {
        try {
            repo.deleteAccount()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            // (409: others are in a wiki that only this user owns)
            return if ((e as? HttpError)?.status == 409) R.string.delete_account_wikis else R.string.delete_account_failed
        }
        SyncWorker.stop(context)
        leave()
        signedIn.value = SignedIn.NO
        return null
    }

    /** The user has allowed the way to a server at home. */
    fun homeAllowed() { home.blocked.value = false; start() }

    /** While the app is open: everything read once, then the server's event stream. */
    private fun start() {
        live?.cancel()
        if (signedIn.value != SignedIn.YES) return
        live = scope.launch {
            launch { home.look(client.server) }
            launch { note(repo.sync()); Push.follow(context) }
            var wait = 1000L
            while (isActive) {
                try {
                    listen(client.url("/api/events/stream"), { wait = 1000 }) { e ->
                        topicOf(e)?.let { topics.emit(it) }
                        // (let in by a browser, a key added)
                        if (e == "vault_changed" && encryption.state.value != null) scope.launch { encryption.look() }
                    }
                } catch (e: CancellationException) {
                    throw e
                } catch (_: SignedOut) {
                    signedIn.value = SignedIn.AGAIN
                    return@launch
                } catch (_: Exception) {
                }
                delay(wait)
                wait = minOf(wait * 2, 60_000)
                // what happened between two streams was not said
                Topic.entries.forEach { topics.emit(it) }
            }
        }
    }

    /** While a wiki's page is on the screen: what others do in that wiki, for as long as it is asked for. */
    suspend fun followWiki(space: String) {
        while (true) {
            try {
                listen(client.url("/wiki-api/admin/api/events", "space" to space.removePrefix("e.").ifEmpty { null }), {}) { if (it == "content") topics.emit(Topic.WIKI) }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
            }
            delay(5000)
            topics.emit(Topic.WIKI)
        }
    }

    private suspend fun listen(url: okhttp3.HttpUrl, connected: () -> Unit, heard: suspend (String) -> Unit) = coroutineScope {
        val call = client.http.newCall(Request.Builder().url(url).header("Accept", "text/event-stream").build())
        // a blocking read ends only when its call does
        val end = launch { try { awaitCancellation() } finally { call.cancel() } }
        try {
            runInterruptible(Dispatchers.IO) { call.execute() }.use { answer ->
                if (!answer.isSuccessful) return@use
                connected()
                val source = answer.body.source()
                while (true) {
                    val line = runInterruptible(Dispatchers.IO) { source.readUtf8Line() } ?: break
                    if (line.startsWith("event:")) line.removePrefix("event:").trim().let { heard(it) }
                }
            }
        } finally {
            end.cancel()
        }
    }

    private fun topicOf(event: String): Topic? = when {
        event.startsWith("event_") || event == "events_refetch" || event == "calendars_changed" -> Topic.EVENTS
        event.startsWith("task") -> Topic.TASKS
        event.startsWith("contact") -> Topic.CONTACTS
        event.startsWith("email") || event == "new_email" || event == "mailboxes_changed" || event == "accounts_changed" || event == "folders_changed" -> Topic.MAIL
        event == "notices_changed" -> Topic.PROBLEMS
        else -> null
    }
}
