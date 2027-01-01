package app.caley

import android.app.Activity
import android.content.Context
import android.os.Build
import android.os.SystemClock
import android.util.Base64
import android.util.LruCache
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import androidx.core.content.edit
import app.caley.core.ComposeMode
import app.caley.core.Held
import app.caley.core.HttpError
import app.caley.core.Identity
import app.caley.core.MailAddress
import app.caley.core.MailContent
import app.caley.core.MailRef
import app.caley.core.OutgoingMail
import app.caley.core.Passkey
import app.caley.core.PasskeyError
import app.caley.core.PasskeyRequest
import app.caley.core.SignedOut
import app.caley.core.json
import app.caley.ui.Files
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.add
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.decodeBase64
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/** The user's vault of private keys, as this phone stands to it. */
@Serializable data class VaultState(
    val exists: Boolean = false, val unlocked: Boolean = false,
    /** this phone can open it */
    val member: Boolean = false,
    /** the emojis to compare, while this phone waits to be let in */
    val waiting: String = "",
    val keys: List<String> = emptyList(),
)

/** A mail as the web's code reads it. */
@Serializable data class OpenedMail(
    val parts: List<Part> = emptyList(), val encrypted: Boolean = false, val decrypted: Boolean = false, val signed: Boolean = false, val locked: Boolean = false,
    val badges: List<Badge> = emptyList(),
    /** signed with a key only the server calls the user's own: "unlock" the vault to know, or "add" the phone to it first */
    val ownKey: String = "",
    val sender: String = "", val subject: String = "", val error: String = "",
    /** its signature covers an attachment that has not been loaded, of a mail this large */
    val pending: Boolean = false, val wholeSize: Long? = null,
    val files: List<File> = emptyList(), val attachments: List<String> = emptyList(),
) {
    @Serializable data class Part(val id: String, val kind: String, val html: String = "", val text: String = "", val mark: String = "", val reason: String = "", val step: String = "", val cids: Map<String, String> = emptyMap())
    @Serializable data class Badge(val id: String, val text: String) { val good get() = id in setOf("encrypted", "signed", "verified", "signed_part") }
    @Serializable data class File(val name: String, val type: String, val size: Long, val risky: Boolean = false)

    val content by lazy {
        MailContent(parts.mapNotNull { p ->
            when (p.kind) {
                "html" -> MailContent.Part(html = p.html, cids = p.cids, label = p.mark.ifEmpty { null })
                "text" -> MailContent.Part(text = p.text, label = p.mark.ifEmpty { null })
                "forwarded" -> MailContent.Part(label = p.text)
                else -> if (p.reason == "not-root" || p.reason == "incomplete") MailContent.Part(step = "${p.step}\n${p.id}") else null
            }
        })
    }
}

/** What can be done with a mail being written. */
@Serializable data class Sealing(
    val encrypt: Boolean = false, val sign: Boolean = false, val signs: Boolean = false,
    /** no key for these, a key not accepted yet for those */
    val missing: List<String> = emptyList(), val waiting: List<String> = emptyList(), val note: String = "",
)

/** The user did not let the phone's keys be used. */
class NotUnlocked : Exception("not unlocked")

/** What the web's code says went wrong, in the app's language. */
class EncryptionError(message: String) : Exception(message)

/**
 * Encrypted and signed mail (and, through [SealedWikis], encrypted wikis), by the web's own code (frontend/app-vault, in a page that is not shown), with the web's vault:
 * this phone is one more device of it, let in by a browser that has it open, with a passkey of its own ([PasskeyStore]).
 * Private keys and what they opened are in that page and here in memory only, until [lock]: [MINUTES] after the app was
 * left. The page has no network: its requests are answered with the app's own sign-in, to the app's server alone.
 */
class Encryption(private val context: Context, private val caley: Caley) {
    /** null until asked for: the page is made only for those who need it */
    val state = MutableStateFlow<VaultState?>(null)

    /** the screen shown, to ask for the finger on */
    @Volatile var activity: Activity? = null

    private class Asked(val done: CompletableDeferred<String> = CompletableDeferred(), val bytes: ByteArrayOutputStream = ByteArrayOutputStream())
    private val asked = ConcurrentHashMap<String, Asked>()
    private val pieces = ConcurrentHashMap<String, ByteArrayOutputStream>()
    private val files = ConcurrentHashMap<String, () -> InputStream>()
    private val count = AtomicInteger()
    private val opened = LruCache<String, OpenedMail>(40)
    private val unlocking = Mutex()

    val supported = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R
    private val store by lazy { if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) PasskeyStore(context) else null }

    // what the web keeps in the browser: which device this is, the vault as it was last seen
    private val prefs = context.getSharedPreferences("vault", Context.MODE_PRIVATE)
    private var kept: Map<String, String> = prefs.getString("kept", null)?.let { caley.keys.open(it) }?.let { runCatching { json.decodeFromString<Map<String, String>>(it) }.getOrNull() }.orEmpty()
        set(value) { field = value; prefs.edit(commit = true) { if (value.isEmpty()) remove("kept") else putString("kept", caley.keys.seal(json.encodeToString(value))) } }

    /** this phone has been made a device of a vault, whether let in or not yet */
    val joined get() = kept.isNotEmpty()

    // what goes to the page in order, however many send: a page written together, and its connection
    private val outbox = Channel<Pair<String?, String>>(Channel.UNLIMITED)
    private val sockets = ConcurrentHashMap<String, WebSocket>()
    private val lives = ConcurrentHashMap<String, Channel<String>>()

    init {
        caley.scope.launch {
            for ((socket, script) in outbox) {
                // (a page that has ended is not made anew for what was meant for it)
                if (socket != null && !sockets.containsKey(socket)) continue
                try { page.run(script) } catch (_: IOException) { lives.values.forEach { it.trySend(LOST) } }
            }
        }
    }

    private val page: HiddenPage = HiddenPage(context, "vault", Bridge(), { "?lang=${if (Locale.getDefault().language == "de") "de" else "en"}" }, ::serve) {
        asked.values.forEach { it.done.completeExceptionally(IOException("the page ended")) }
        asked.clear(); pieces.clear(); opened.evictAll()
        sockets.values.forEach(WebSocket::cancel); sockets.clear()
        lives.values.forEach { it.trySend(LOST) }
        state.value = state.value?.copy(unlocked = false)
    }

    private inner class Bridge {
        @JavascriptInterface fun ready() = page.ready()
        @JavascriptInterface fun stored(): String = json.encodeToString(kept)
        @JavascriptInterface fun store(key: String, value: String?) { synchronized(this) { kept = if (value == null) kept - key else kept + (key to value) } }
        @JavascriptInterface fun chunk(id: String, base64: String) {
            val bytes = Base64.decode(base64, Base64.DEFAULT)
            (asked[id]?.bytes ?: pieces.getOrPut(id) { ByteArrayOutputStream() }).write(bytes)
        }
        @JavascriptInterface fun request(id: String, method: String, path: String, headers: String) {
            val body = pieces.remove(id)?.toByteArray() ?: ByteArray(0)
            caley.scope.launch(Dispatchers.IO) {
                answer(id, try {
                    if (!ours(path)) throw IOException(path)
                    val given = json.decodeFromString<Map<String, String>>(headers)
                    val request = Request.Builder().url(caley.client.server + path).method(method, body.toRequestBody(given["content-type"]?.toMediaTypeOrNull()))
                    for (name in SENT) given[name]?.let { request.header(name, it) }
                    caley.client.http.newCall(request.build()).execute().use { a -> buildJsonObject { put("status", a.code); put("body", a.body.string()) } }
                } catch (_: SignedOut) {
                    buildJsonObject { put("status", 401) }
                } catch (_: IOException) {
                    buildJsonObject { put("status", 0) }
                } catch (e: HttpError) {
                    buildJsonObject { put("status", e.status) }
                })
            }
        }
        @JavascriptInterface fun passkey(id: String, kind: String, options: String) {
            caley.scope.launch(Dispatchers.Main) {
                val said = try {
                    ceremony(kind, json.decodeFromString(options))
                } catch (e: PasskeyError) {
                    buildJsonObject { put("error", e.message); put("name", e.name) }
                } catch (e: Exception) {
                    // (a key the phone has lost, or that was not unlocked in time)
                    buildJsonObject { put("error", e.message.orEmpty()); put("name", "NotAllowedError") }
                }
                answer(id, said)
            }
        }
        @JavascriptInterface fun done(id: String, error: String?, result: String) {
            val a = asked.remove(id) ?: return
            when (error) {
                null -> a.done.complete(result)
                "refused" -> a.done.completeExceptionally(NotUnlocked())
                "offline" -> a.done.completeExceptionally(IOException("offline"))
                "signed_out" -> a.done.completeExceptionally(SignedOut())
                else -> a.done.completeExceptionally(EncryptionError(error))
            }
        }
        @JavascriptInterface fun socket(id: String, path: String) {
            fun heard(what: String, data: String, last: Boolean = false) = synchronized(sockets) {
                // (its last word is for the page there is, not for a new one)
                if (sockets.containsKey(id)) outbox.trySend((if (last) null else id) to "window.heard?.('$id', '$what', $data)")
                if (last) sockets.remove(id)
            }
            val request = try {
                if (!ours(path)) throw SignedOut()
                // (the server takes WebSockets only from its own pages, or who says it is one)
                Request.Builder().url(caley.client.server + path).header("Origin", caley.client.server).build()
            } catch (_: SignedOut) {
                outbox.trySend(null to "window.heard('$id', 'close', 1006)")
                return
            }
            val listener = object : WebSocketListener() {
                override fun onOpen(webSocket: WebSocket, response: Response) = heard("open", "''")
                override fun onMessage(webSocket: WebSocket, text: String) = heard("text", JSONObject.quote(text))
                override fun onMessage(webSocket: WebSocket, bytes: ByteString) = heard("bytes", "'${bytes.base64()}'")
                override fun onClosing(webSocket: WebSocket, code: Int, reason: String) { webSocket.close(1000, null); heard("close", "$code", last = true) }
                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) = heard("close", "1006", last = true)
            }
            synchronized(sockets) { sockets[id] = live.newWebSocket(request, listener) }
        }
        @JavascriptInterface fun send(id: String, text: String?, base64: String?) {
            val socket = sockets[id] ?: return
            if (text != null) socket.send(text) else base64?.decodeBase64()?.let(socket::send)
        }
        @JavascriptInterface fun close(id: String) { sockets[id]?.close(1000, null) }
        @JavascriptInterface fun live(id: String, event: String) { lives[id]?.trySend(event) }
    }

    // (a connection that has gone away silently is found out)
    private val live by lazy { caley.client.http.newBuilder().pingInterval(20, TimeUnit.SECONDS).build() }

    /** Has the page do something it does not answer, after what it was told before. */
    internal fun tell(name: String, args: JsonElement) { outbox.trySend(null to "run('', '$name', ${JSONObject.quote(args.toString())})") }

    /** What happens to the page written together that goes by this name (live.ts); [LOST] when nothing more will. */
    internal fun follow(live: String): Channel<String> = Channel<String>(Channel.UNLIMITED).also { lives[live] = it }
    internal fun unfollow(live: String) { lives.remove(live) }

    private suspend fun answer(id: String, what: JsonObject) = try { page.run("answer(${JSONObject.quote(id)}, $what)") } catch (_: IOException) { }

    private suspend fun ceremony(kind: String, r: PasskeyRequest): JsonObject {
        val store = store
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R || store == null) throw PasskeyError("NotSupportedError", context.getString(R.string.vault_old_phone))
        if (!PasskeyStore.locks(context)) throw PasskeyError("NotSupportedError", context.getString(R.string.vault_no_lock))
        val passkey = Passkey(store, caley.client.server)
        val id = passkey.check(kind, r)
        store.confirm(activity ?: throw PasskeyError("NotAllowedError", "not on the screen"))
        return withContext(Dispatchers.Default) {
            if (kind == "create") json.decodeFromString<JsonObject>(passkey.create(r)).also { store.setUser(json.decodeFromJsonElement(it["id"]!!), r.userId) }
            else json.decodeFromString(passkey.get(r, id?.let(store::user)))
        }
    }

    /** The page's own requests: reading from the server, and the files of the mail being sent. */
    private fun serve(request: WebResourceRequest): WebResourceResponse? {
        val path = request.url.encodedPath.orEmpty()
        if (path.startsWith("/file/")) return files[path.removePrefix("/file/")]?.let { answer("application/octet-stream", it(), "default-src 'none'") } ?: nothing()
        if (!ours(path)) return null
        fun failed(status: Int, vararg headers: Pair<String, String>) = WebResourceResponse("text/plain", null, status, "Failed", mapOf(*headers), ByteArrayInputStream(ByteArray(0)))
        return try {
            val ask = Request.Builder().url(caley.client.server + path + request.url.encodedQuery?.let { "?$it" }.orEmpty())
            for ((name, value) in request.requestHeaders) if (value.isNotEmpty()) when (name.lowercase()) { "x-range" -> ask.header("Range", value); "x-if-range" -> ask.header("If-Range", value) }
            val a = caley.client.http.newCall(ask.build()).execute()
            if (a.isRedirect) { a.close(); return failed(401) }
            val type = a.header("Content-Type").orEmpty()
            val headers = a.headers.names().filter { it.lowercase() !in setOf("set-cookie", "content-security-policy", "content-length", "content-encoding", "transfer-encoding") }.associateWith { a.header(it).orEmpty() }
            WebResourceResponse(type.substringBefore(';').trim().ifEmpty { "application/octet-stream" }, null, a.code, a.message.ifBlank { "Answer" }, headers, a.body.byteStream())
        } catch (_: SignedOut) {
            failed(401)
        } catch (e: HttpError) {
            failed(e.status)
        } catch (_: IOException) {
            failed(503, "X-Offline" to "1")
        }
    }

    /** what the page may ask the server for */
    private fun ours(path: String) = path.startsWith("/api/") || path.startsWith("/wiki-api/")

    /** Has the page do something: what it answers, and the bytes it gave with that. */
    internal suspend fun ask(name: String, args: JsonElement): Pair<String, ByteArray> {
        val id = "a${count.incrementAndGet()}"
        val a = Asked()
        asked[id] = a
        try {
            page.run("run(${JSONObject.quote(id)}, '$name', ${JSONObject.quote(args.toString())})")
            return a.done.await() to a.bytes.toByteArray()
        } finally {
            asked.remove(id)
        }
    }

    // ── The vault ────────────────────────────────────────────────────────────

    /** How this phone stands to the vault, as the server says now. */
    suspend fun refresh() {
        // most have no vault, and their app needs no page to say so
        val exists = joined || caley.client.get(caley.client.url("/api/pgp/vault"))!!.first.isNotEmpty()
        if (joined) step("status") else state.value = VaultState(exists = exists)
    }

    /** as [refresh], where nothing is lost when it fails */
    suspend fun look() { try { refresh() } catch (_: IOException) { } catch (_: HttpError) { } catch (_: SignedOut) { } catch (_: EncryptionError) { } }

    private suspend fun step(name: String, args: JsonObject = JsonObject(emptyMap())) { state.value = json.decodeFromString(ask(name, args).first) }

    /** Makes this phone's passkey and asks to be let into the vault: a browser that has it open does it. */
    suspend fun join() = step("join", buildJsonObject { put("name", "${Build.MANUFACTURER.replaceFirstChar { it.uppercase() }} ${Build.MODEL}") })

    /** Asks for the finger, once however many wait for it; [NotUnlocked] when it is not given. */
    suspend fun unlock() = unlocking.withLock { if (state.value?.unlocked != true) step("unlock") }

    /** as [unlock], where it is not known yet how this phone stands to the vault */
    suspend fun open() { if (state.value == null) refresh(); if (state.value?.member == true) unlock() }

    suspend fun lock() {
        opened.evictAll()
        withContext(Dispatchers.IO) { Files.forgetOpened(context) }
        if (state.value?.unlocked != true) return
        state.value = state.value?.copy(unlocked = false)
        try { ask("lock", JsonNull) } catch (_: Exception) { withContext(Dispatchers.Main) { page.drop() } }
    }

    private var leftAt = 0L
    private var locking: Job? = null

    fun left() {
        leftAt = SystemClock.elapsedRealtime()
        locking?.cancel()
        locking = caley.scope.launch { delay(MINUTES * 60_000L); lock() }
    }

    fun back() {
        locking?.cancel()
        // (Android stops the clocks of an app that is not shown)
        if (leftAt > 0 && SystemClock.elapsedRealtime() - leftAt > MINUTES * 60_000L) caley.scope.launch { lock() }
        leftAt = 0
        // (a browser may have let it in meanwhile, which an app that is not shown is not told)
        if (state.value?.member == false) caley.scope.launch { look() }
    }

    /** Asks, while this phone waits to be let in, whether it was: the server says so too, but that can be missed. */
    suspend fun await() { while (state.value?.waiting?.isNotEmpty() == true) { delay(4000); look() } }

    /** Whose vault it is: the passkeys stay when one signs out and in again, not for another person. `named`: how the owner was written before the server said an ID. */
    fun belongTo(owner: String, named: String) {
        val last = prefs.getString("owner", null)
        if (last == owner) return
        if (joined && last != named) { kept = emptyMap(); store?.clear() }
        prefs.edit(commit = true) { putString("owner", owner) }
    }

    suspend fun signedOut() { lock(); state.value = null; withContext(Dispatchers.Main) { page.drop() } }

    // ── Mail ─────────────────────────────────────────────────────────────────

    /** @param whole its signature checked over large attachments; @param open parts in it to open ([MailContent.Part.step]) */
    data class Asking(val whole: Boolean = false, val open: Set<String> = emptySet())

    private fun JsonObjectBuilder.ref(ref: MailRef) { put("account_id", ref.account); put("mailbox", ref.mailbox); put("uid", ref.uid) }
    private fun said(ref: MailRef, asking: Asking) = buildJsonObject {
        ref(ref)
        put("whole", asking.whole)
        putJsonArray("open") { for (o in asking.open) addJsonObject { put("step", o.substringBefore('\n')); put("id", o.substringAfter('\n')) } }
    }

    private fun key(ref: MailRef, asking: Asking) = "${ref.key} $asking ${state.value?.unlocked == true}"
    fun known(ref: MailRef, asking: Asking = Asking()): OpenedMail? = opened.get(key(ref, asking))

    suspend fun read(ref: MailRef, asking: Asking = Asking()): OpenedMail = known(ref, asking) ?: run {
        val key = key(ref, asking)
        withContext(Dispatchers.Default) { json.decodeFromString<OpenedMail>(ask("read", said(ref, asking)).first).also { it.content.imageOrigins } }.also {
            // the page has locked by itself (the vault's key was changed elsewhere)
            if (it.locked && state.value?.unlocked == true) look()
            // (one that failed or stayed closed is read again the next time)
            else if (key == key(ref, asking) && it.error.isEmpty() && !it.locked && it.ownKey.isEmpty()) opened.put(key, it)
        }
    }

    /** A decrypted attachment. */
    suspend fun file(ref: MailRef, name: String): ByteArray = ask("file", buildJsonObject { put("ref", said(ref, Asking())); put("name", name) }).second

    @Serializable private data class Answer(
        @SerialName("identity_id") val identity: String = "", val to: String = "", val cc: String = "", val subject: String = "",
        @SerialName("in_reply_to") val inReplyTo: String? = null, val references: String? = null, val forwards: String? = null,
        val originalHtml: String? = null, val originalText: String? = null, val encrypt: Boolean = false, val decrypted: Boolean = false, val files: List<String> = emptyList(),
    )

    /** An answer to an opened mail, by the web's rules for what it may quote and whom it goes to. */
    suspend fun answer(mode: ComposeMode, ref: MailRef, identities: List<Identity>): Writing {
        val a = json.decodeFromString<Answer>(ask("answer", buildJsonObject {
            put("ref", said(ref, Asking())); put("mode", mode(mode)); put("identities", identities(identities))
        }).first)
        val writing = Writing(
            OutgoingMail(mode, a.identity, MailAddress.split(a.to), MailAddress.split(a.cc), emptyList(), a.subject, inReplyTo = a.inReplyTo, references = a.references, forwards = a.forwards, originalHtml = a.originalHtml, originalText = a.originalText, originalRef = ref),
            encrypt = a.encrypt, decrypted = a.decrypted,
        )
        return writing.copy(files = a.files.map { caley.writings.store(writing.id, it, "application/octet-stream", file(ref, it)) })
    }

    private fun mode(m: ComposeMode) = when (m) { ComposeMode.NEW -> "new"; ComposeMode.REPLY -> "reply"; ComposeMode.REPLY_ALL -> "replyAll"; ComposeMode.FORWARD -> "forward" }
    private fun identities(all: List<Identity>) = json.encodeToJsonElement(all)

    private fun draft(w: Writing, identity: Identity, sign: Boolean) = buildJsonObject {
        val m = w.mail
        fun list(l: List<String>) = l.filter { MailAddress.bare(it) != null }.joinToString(", ")
        put("mode", mode(m.mode)); put("identity_id", identity.id)
        put("to", list(m.to)); put("cc", list(m.cc)); put("bcc", list(m.bcc))
        put("subject", m.subject); put("body", app.caley.core.Markdown.hardLines(m.body)); put("signature", m.signature)
        put("in_reply_to", m.inReplyTo); put("references", m.references); put("forwards", m.forwards)
        put("originalHtml", m.originalHtml); put("originalText", m.originalText)
        m.originalRef?.let { r -> putJsonObject("originalRef") { ref(r) } }
        put("encrypt", w.encrypt); put("decrypted", w.decrypted)
        put("sign", sign); put("signOptOut", w.sign == false)
        put("message_id", m.draftId)
    }

    suspend fun check(w: Writing, identity: Identity, all: List<Identity>): Sealing =
        json.decodeFromString(ask("check", buildJsonObject { put("draft", draft(w, identity, w.sign == true)); put("identities", identities(all)) }).first)

    /** Encrypts and signs a mail, and sends it, as [app.caley.core.Repository.send] does. */
    suspend fun send(w: Writing, identity: Identity, all: List<Identity>, sign: Boolean): Held? {
        // (the original's images the page reads itself; the pictures in the text go along)
        val going = w.files.filter { f -> f.contentId.let { it == null || "](cid:$it" in w.mail.body } }.map { f -> "${count.incrementAndGet()}" to f }
        for ((n, f) in going) files[n] = { f.outgoing().bytes().inputStream() }
        try {
            return json.decodeFromString<Held?>(ask("send", buildJsonObject {
                put("draft", draft(w, identity, sign)); put("identities", identities(all))
                putJsonArray("files") { for ((n, f) in going) addJsonObject { put("name", f.name); put("type", f.type); put("url", "/file/$n"); f.contentId?.let { put("cid", it) } } }
            }).first)
        } finally {
            for ((n, _) in going) files.remove(n)
        }
    }

    /** Has the page read these bytes by the address `block` is given. */
    internal suspend fun <T> lending(open: () -> InputStream, block: suspend (String) -> T): T {
        val n = "${count.incrementAndGet()}"
        files[n] = open
        return try { block("/file/$n") } finally { files.remove(n) }
    }

    internal companion object { const val LOST = ""; private const val MINUTES = 5; /** the headers of the wiki's writes */ private val SENT = listOf("x-cms-request", "if-match", "x-wiki-key") }
}
