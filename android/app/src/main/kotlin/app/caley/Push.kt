package app.caley

import android.app.AlarmManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.SystemClock
import android.text.format.DateFormat
import android.text.format.DateUtils
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.edit
import app.caley.core.Mail
import app.caley.core.MailAddress
import app.caley.core.MailRef
import app.caley.core.MailView
import app.caley.core.Repository
import app.caley.core.json
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.unifiedpush.android.connector.FailedReason
import org.unifiedpush.android.connector.PushService
import org.unifiedpush.android.connector.UnifiedPush
import org.unifiedpush.android.connector.data.PushEndpoint
import org.unifiedpush.android.connector.data.PushMessage
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.util.Date
import java.util.TimeZone

/** What the server pushes (backend/src/notifications.rs, `Payload`). */
@Serializable data class Pushed(
    val kind: String = "",
    @SerialName("account_id") val account: String = "",
    val mailbox: String = "",
    val uid: Long = 0,
    val from: String? = null,
    val subject: String? = null,
    val url: String = "",
    val summary: String = "",
    val location: String = "",
    val start: Long? = null,
    val end: Long? = null,
    @SerialName("all_day") val allDay: Boolean = false,
    val date: String = "",
    val tag: String = "",
    val task: Boolean = false,
) {
    val ref get() = MailRef(account, mailbox, uid)
    val name get() = if (kind == "new_email") ref.key else tag.ifEmpty { kind }
}

/**
 * Notifications of new mail and reminders, the app open or not: Web Push over UnifiedPush, through the distributor on the
 * phone (such as ntfy). The server encrypts them for this phone; the connector has the keys and decrypts.
 */
object Push {
    private const val TAG = "Caley"
    private const val INSTANCE = "caley"
    const val MAIL = "mail"
    const val REMINDERS = "reminders"

    fun channels(context: Context) = context.getSystemService(NotificationManager::class.java).createNotificationChannels(listOf(
        NotificationChannel(MAIL, context.getString(R.string.channel_mail), NotificationManager.IMPORTANCE_DEFAULT),
        NotificationChannel(REMINDERS, context.getString(R.string.channel_reminders), NotificationManager.IMPORTANCE_HIGH),
    ))

    private fun prefs(context: Context) = context.getSharedPreferences("push", Context.MODE_PRIVATE)

    fun hasDistributor(context: Context) = UnifiedPush.getDistributors(context).isNotEmpty()

    /** Registers this phone, or tells the server again (it may have lost it; the time zone may be another). */
    suspend fun follow(context: Context) {
        val caley = context.caley
        if (!caley.settings.notifications) return
        renew(context)
        val vapid = runCatching { json.parseToJsonElement(caley.client.send("GET", caley.client.url("/api/notifications/vapid"), null as JsonObject?)).jsonObject["public_key"]!!.jsonPrimitive.content }
            .onFailure { Log.w(TAG, "no push key", it) }.getOrNull() ?: return
        withContext(Dispatchers.Main) {
            UnifiedPush.tryUseCurrentOrDefaultDistributor(context) { ok ->
                if (ok) UnifiedPush.register(context, INSTANCE, context.getString(R.string.app_name), vapid) else Log.i(TAG, "no UnifiedPush distributor")
            }
        }
    }

    /** Tells the server again where this phone's notifications go: it forgets a phone it has not heard from for 30 days. */
    suspend fun renew(context: Context) {
        if (!context.caley.settings.notifications) return
        prefs(context).getString("subscription", null)?.let { s -> runCatching { put(context, s) }.onFailure { Log.w(TAG, "subscription not renewed", it) } }
    }

    suspend fun off(context: Context) {
        val endpoint = endpoint(context)
        UnifiedPush.unregister(context, INSTANCE)
        prefs(context).edit { clear() }
        NotificationManagerCompat.from(context).cancelAll()
        if (endpoint != null) runCatching { forget(context, endpoint) }
    }

    private fun endpoint(context: Context) = prefs(context).getString("subscription", null)?.let { runCatching { json.parseToJsonElement(it).jsonObject["endpoint"]!!.jsonPrimitive.content }.getOrNull() }

    internal suspend fun subscribe(context: Context, endpoint: PushEndpoint) {
        val keys = endpoint.pubKeySet ?: return
        val before = endpoint(context)
        val subscription = buildJsonObject { put("endpoint", endpoint.url); put("p256dh", keys.pubKey); put("auth", keys.auth) }.toString()
        prefs(context).edit { putString("subscription", subscription) }
        runCatching { put(context, subscription) }.onFailure { Log.w(TAG, "subscription not stored", it) }
        if (before != null && before != endpoint.url) runCatching { forget(context, before) }.onFailure { Log.w(TAG, "old subscription not deleted", it) }
    }

    private suspend fun put(context: Context, subscription: String) {
        val client = context.caley.client
        val body = json.parseToJsonElement(subscription).jsonObject
        client.send("PUT", client.url("/api/notifications/subscription"), JsonObject(body + ("timezone" to JsonPrimitive(TimeZone.getDefault().id))))
    }

    private suspend fun forget(context: Context, endpoint: String) {
        val client = context.caley.client
        client.send("DELETE", client.url("/api/notifications/subscription"), buildJsonObject { put("endpoint", endpoint) })
    }

    /** Shows what arrived, or takes back what was read elsewhere. */
    internal fun show(context: Context, content: String) {
        val p = runCatching { json.decodeFromString<Pushed>(content) }.getOrNull() ?: return
        val manager = NotificationManagerCompat.from(context)
        if (p.kind == "dismiss") return manager.cancel(p.tag, 0)
        val mail = p.kind == "new_email"
        val reminder = p.kind == "reminder"
        // a reminder that comes after its event is over helps nobody
        val left = p.end?.takeIf { reminder }?.let { it * 1000 - System.currentTimeMillis() }
        if (left != null && left <= 0) return
        val (title, text) = when {
            mail -> (p.from?.let { MailAddress.name(it) } ?: context.getString(R.string.unknown_sender)) to p.subject.orEmpty().ifEmpty { context.getString(R.string.no_subject) }
            reminder -> p.summary.ifEmpty { context.getString(R.string.untitled) } to listOf(time(context, p), p.location).filter { it.isNotEmpty() }.joinToString("\n")
            p.kind == "test" -> context.getString(R.string.app_name) to context.getString(R.string.push_works)
            else -> return
        }
        // an event's reminder names it in its tag (`reminder|<uid>|<time>`); its link is only the calendar's
        val uid = p.tag.removePrefix("reminder|").substringBeforeLast('|')
        val link = if (reminder && !p.task && uid.isNotEmpty()) "/calendar/?uid=${Uri.encode(uid)}" + (p.start?.let { "&on=" + Instant.ofEpochSecond(it).atZone(ZoneId.systemDefault()).toLocalDate() } ?: p.date.takeIf { it.isNotEmpty() }?.let { "&on=$it" }).orEmpty() else p.url
        val open = Intent(context, MainActivity::class.java).setAction(Intent.ACTION_VIEW).putExtra(MainActivity.LINK, link).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        val builder = NotificationCompat.Builder(context, if (mail) MAIL else REMINDERS)
            .setSmallIcon(R.drawable.ic_stat_caley).setColor(context.getColor(R.color.accent))
            .setContentTitle(title).setContentText(text).setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setCategory(if (mail) NotificationCompat.CATEGORY_EMAIL else NotificationCompat.CATEGORY_REMINDER)
            .setContentIntent(PendingIntent.getActivity(context, p.name.hashCode(), open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
            .setAutoCancel(true)
        fun action(name: String, label: Int) = builder.addAction(0, context.getString(label), NotificationActions.intent(context, name, p.name, content))
        if (mail) {
            action(NotificationActions.READ, R.string.mark_read)
            action(NotificationActions.DELETE, R.string.delete)
        }
        if (reminder) {
            action(NotificationActions.SNOOZE, R.string.snooze)
            left?.let { builder.setTimeoutAfter(it) }
        }
        try {
            manager.notify(p.name, 0, builder.build())
        } catch (_: SecurityException) {
            // notifications were switched off in the phone's settings
        }
    }

    private fun time(context: Context, p: Pushed): String {
        val format = DateFormat.getTimeFormat(context)
        val start = p.start?.let { format.format(Date(it * 1000)) }
        if (!p.task) return if (p.allDay) context.getString(R.string.all_day) else listOfNotNull(start, p.end?.let { format.format(Date(it * 1000)) }).joinToString(" – ")
        val at = p.start?.let { it * 1000 } ?: runCatching { LocalDate.parse(p.date).atStartOfDay(ZoneId.systemDefault()).toEpochSecond() * 1000 }.getOrNull() ?: return ""
        val day = if (DateUtils.isToday(at)) null else DateUtils.formatDateTime(context, at, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_WEEKDAY or DateUtils.FORMAT_ABBREV_ALL)
        return context.getString(R.string.due, listOfNotNull(day ?: if (start == null) context.getString(R.string.today) else null, start).joinToString(" "))
    }
}

/** What the distributor on the phone delivers. */
class CaleyPushService : PushService() {
    override fun onNewEndpoint(endpoint: PushEndpoint, instance: String) { caley.scope.launch { Push.subscribe(applicationContext, endpoint) } }
    override fun onMessage(message: PushMessage, instance: String) { if (message.decrypted) Push.show(this, message.content.decodeToString()) }
    override fun onRegistrationFailed(reason: FailedReason, instance: String) { Log.w("Caley", "push registration failed: $reason") }
    override fun onUnregistered(instance: String) { caley.scope.launch { Push.off(applicationContext) } }
}

/** The buttons on a notification. */
class NotificationActions : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val content = intent.getStringExtra(CONTENT) ?: return
        val name = intent.data?.schemeSpecificPart ?: return
        val pushed = runCatching { json.decodeFromString<Pushed>(content) }.getOrNull() ?: return
        val notifications = NotificationManagerCompat.from(context)
        when (intent.action) {
            AGAIN -> Push.show(context, content)
            SNOOZE -> {
                notifications.cancel(name, 0)
                context.getSystemService(AlarmManager::class.java).setAndAllowWhileIdle(
                    AlarmManager.ELAPSED_REALTIME_WAKEUP, SystemClock.elapsedRealtime() + 10 * 60_000, intent(context, AGAIN, name, content),
                )
            }
            READ, DELETE -> {
                notifications.cancel(name, 0)
                val done = goAsync()
                val caley = context.caley
                caley.scope.launch {
                    try {
                        val mail = Mail(pushed.uid, pushed.account, pushed.mailbox)
                        // (kept in line when there is no connection)
                        if (intent.action == READ) caley.repo.setFlag(mail, MailView(pushed.account, pushed.mailbox), Repository.SEEN, true)
                        else caley.repo.delete(listOf(pushed.ref))
                        SyncWorker.soon(context)
                    } finally {
                        done.finish()
                    }
                }
            }
        }
    }

    companion object {
        const val READ = "app.caley.READ"
        const val DELETE = "app.caley.DELETE"
        const val SNOOZE = "app.caley.SNOOZE"
        private const val AGAIN = "app.caley.AGAIN"
        private const val CONTENT = "content"

        fun intent(context: Context, action: String, name: String, content: String): PendingIntent = PendingIntent.getBroadcast(
            context, 0,
            // (the name as the intent's address: two notifications' buttons are two intents)
            Intent(context, NotificationActions::class.java).setAction(action).setData(Uri.fromParts("caley", name, null)).putExtra(CONTENT, content),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
    }
}
