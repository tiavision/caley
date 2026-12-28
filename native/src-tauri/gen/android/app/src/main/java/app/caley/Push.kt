package app.caley

import android.app.Activity
import android.app.AlarmManager
import android.content.BroadcastReceiver
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.SystemClock
import android.widget.Toast
import android.util.Log
import android.webkit.CookieManager
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import org.json.JSONObject
import org.unifiedpush.android.connector.FailedReason
import org.unifiedpush.android.connector.PushService
import org.unifiedpush.android.connector.UnifiedPush
import org.unifiedpush.android.connector.data.PushEndpoint
import org.unifiedpush.android.connector.data.PushMessage
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.Executors

/**
 * Notifications while no page of the server's is open: UnifiedPush, through the distributor installed on the
 * phone (e.g. ntfy). One registration per server, its origin the connector's instance, while the server's
 * pages have mail notifications on (Caley's switch in the rail: `mail-notifications-enabled`, which
 * res/raw/shell_bridge.js reports) and Android allows notifications. The endpoint and the device's Web Push
 * keys (the connector makes them and decrypts what arrives) go to the server's
 * `/api/notifications/subscription` with the page's session cookie, with the phone's timezone; the server sends
 * new mail (backend/src/notifications.rs) and calendar and task reminders (backend/src/reminders.rs) there. No distributor on the phone: nothing changes, the pages notify while open.
 */
object Push {
  private const val TAG = "CaleyPush"
  private const val CHANNEL = "caley"
  const val EXTRA_OPEN = "app.caley.open"
  internal val io = Executors.newSingleThreadExecutor()
  // the servers registered (or unregistered) in this run of the app, so each page does not ask again
  private val settled = mutableMapOf<String, Boolean>()

  /** The channel the app's notifications are on (the pages' and the pushed ones). */
  fun channel(context: Context): String {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      context.getSystemService(NotificationManager::class.java).createNotificationChannel(
        NotificationChannel(CHANNEL, context.getString(R.string.shell_channel), NotificationManager.IMPORTANCE_DEFAULT)
      )
    }
    return CHANNEL
  }

  /** A server's page says whether its mail notifications are on: register with the distributor, or not. */
  fun follow(activity: Activity, origin: String, on: Boolean) {
    val wanted = on && NotificationManagerCompat.from(activity).areNotificationsEnabled()
    if (settled[origin] == wanted) return
    settled[origin] = wanted
    if (!wanted) {
      // the connector calls onUnregistered only when the distributor unregisters, not for this
      if (endpoint(activity, origin) != null) {
        UnifiedPush.unregister(activity, origin)
        unsubscribe(activity, origin)
      }
      return
    }
    io.execute {
      // the server's VAPID key; none (an older server, or signed out): no notifications from it
      val vapid = runCatching { JSONObject(request(origin, "GET", "/api/notifications/vapid")).getString("public_key") }
        .onFailure { Log.i(TAG, "$origin: no notifications ($it)") }.getOrNull() ?: return@execute
      // the subscription the server has, again: the phone's timezone may have changed, or the server may have
      // lost it (the connector reports an endpoint only when it changes)
      stored(activity, origin)?.let { runCatching { put(activity, origin, it) } }
      activity.runOnUiThread {
        // a registration whose subscription the app cannot read (kept by an earlier version): afresh, so the
        // connector reports the endpoint and its keys again
        if (prefs(activity).contains(origin) && stored(activity, origin) == null) {
          UnifiedPush.unregister(activity, origin)
          prefs(activity).edit().remove(origin).apply()
        }
        UnifiedPush.tryUseCurrentOrDefaultDistributor(activity) { ok ->
          if (ok) UnifiedPush.register(activity, origin, activity.getString(R.string.push_registration, hostOf(origin)), vapid)
          else Log.i(TAG, "no UnifiedPush distributor")
        }
      }
    }
  }

  internal fun subscribe(context: Context, origin: String, endpoint: PushEndpoint) {
    val keys = endpoint.pubKeySet ?: run {
      Log.w(TAG, "$origin: endpoint without keys, not used")
      return
    }
    val previous = endpoint(context, origin)
    val subscription = JSONObject().put("endpoint", endpoint.url).put("p256dh", keys.pubKey).put("auth", keys.auth)
    io.execute {
      runCatching {
        if (previous != null && previous != endpoint.url) unsubscribeAt(origin, previous)
        put(context, origin, subscription)
      }.onFailure { Log.w(TAG, "$origin: subscription not stored ($it)") }
    }
  }

  // the subscription to the server, with the timezone reminders of all-day and floating events are timed in
  // (backend/src/reminders.rs); kept (the endpoint and the device's public keys) to send again
  private fun put(context: Context, origin: String, subscription: JSONObject) {
    request(origin, "PUT", "/api/notifications/subscription",
      JSONObject(subscription.toString()).put("timezone", java.util.TimeZone.getDefault().id))
    prefs(context).edit().putString(origin, subscription.toString()).apply()
  }

  internal fun unsubscribe(context: Context, origin: String) {
    val endpoint = endpoint(context, origin) ?: return
    prefs(context).edit().remove(origin).apply()
    io.execute { runCatching { unsubscribeAt(origin, endpoint) } }
  }

  /**
   * What the server sent (decrypted): a notification, a tap on which opens its page; or `dismiss`, one taken back
   * (the mail was read, moved or deleted, from any client). New mail has "Mark read" and "Delete", a reminder
   * "Snooze" (shown again after `SNOOZE_MS`) and goes once its event has ended (NotificationActions).
   */
  internal fun show(context: Context, origin: String, content: ByteArray) {
    val notifications = NotificationManagerCompat.from(context)
    if (!notifications.areNotificationsEnabled()) return
    val message = runCatching { JSONObject(String(content)) }.getOrNull() ?: return
    val kind = message.optString("kind")
    if (kind == "dismiss") {
      message.optString("tag").ifEmpty { null }?.let { notifications.cancel(it, 0) }
      return
    }
    val (tag, title, body, path) = when (kind) {
      "new_email" -> listOf(
        // the tag the page's own notification of this message has (src/lib/mail-notifications.ts), so the
        // two replace each other
        "${message.optString("account_id")}|${message.optString("mailbox")}|${message.optInt("uid")}",
        context.getString(R.string.push_new_mail),
        "${message.optString("from").ifEmpty { context.getString(R.string.push_unknown_sender) }}\n" +
          message.optString("subject").ifEmpty { context.getString(R.string.push_no_subject) },
        message.optString("url"),
      )
      "reminder" -> listOf(
        // the tag the calendar page gives its own reminder (event-reminders.ts)
        message.optString("tag"),
        message.optString("summary").ifEmpty {
          context.getString(if (message.optBoolean("task")) R.string.push_no_task_title else R.string.push_no_title)
        },
        listOf(if (message.optBoolean("task")) taskDue(context, message) else eventTime(context, message), message.optString("location")).filter { it.isNotEmpty() }.joinToString("\n"),
        message.optString("url"),
      )
      "test" -> listOf("test", "Caley", context.getString(R.string.push_test), "/")
      else -> return
    }
    // a reminder whose event is over (a delivery or a snooze late) is not shown, and goes when it ends
    val endsIn = if (kind == "reminder" && !message.isNull("end")) message.getLong("end") * 1000 - System.currentTimeMillis() else null
    if (endsIn != null && endsIn <= 0) return
    val open = PendingIntent.getActivity(
      context, tag.hashCode(),
      Intent(context, MainActivity::class.java).putExtra(EXTRA_OPEN, origin + path)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP),
      PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )
    val builder = NotificationCompat.Builder(context, channel(context))
      .setSmallIcon(R.drawable.ic_stat_caley)
      .setColor(context.getColor(R.color.caley_accent))
      .setContentTitle(title)
      .setContentText(body)
      .setSubText(hostOf(origin))
      .setStyle(NotificationCompat.BigTextStyle().bigText(body))
      .setContentIntent(open)
      .setAutoCancel(true)
    val action = { name: String, label: Int ->
      val intent = Intent(context, NotificationActions::class.java).setAction(name)
        .putExtra(NotificationActions.ORIGIN, origin).putExtra(NotificationActions.TAG, tag)
        .putExtra(NotificationActions.CONTENT, String(content))
      val pending = PendingIntent.getBroadcast(
        context, "$name|$tag".hashCode(), intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
      )
      builder.addAction(NotificationCompat.Action.Builder(0, context.getString(label), pending).build())
    }
    when (kind) {
      "new_email" -> {
        action(NotificationActions.MARK_READ, R.string.push_mark_read)
        action(NotificationActions.DELETE, R.string.push_delete)
      }
      "reminder" -> {
        action(NotificationActions.SNOOZE, R.string.push_snooze)
        endsIn?.let { builder.setTimeoutAfter(it) }
      }
    }
    try {
      notifications.notify(tag, 0, builder.build())
    } catch (_: SecurityException) {
      // the permission was taken back meanwhile
    }
  }

  /** A mail's flags or its deletion on the server (NotificationActions), with the pages' session cookie. */
  internal fun mailAction(origin: String, message: JSONObject, delete: Boolean) {
    val account = message.getString("account_id")
    val mailbox = message.getString("mailbox")
    val uid = message.getInt("uid")
    if (delete) {
      val query = android.net.Uri.Builder().appendQueryParameter("account_id", account)
        .appendQueryParameter("mailbox", mailbox).appendQueryParameter("uid", uid.toString()).build().encodedQuery
      request(origin, "DELETE", "/api/email/message?$query")
    } else {
      request(origin, "PATCH", "/api/email/message/flags", JSONObject().put("account_id", account)
        .put("mailbox", mailbox).put("uid", uid).put("flags", org.json.JSONArray().put("\\Seen")).put("set", true))
    }
  }

  // a reminder's time as the phone writes it: "All day", or its start and end
  private fun eventTime(context: Context, message: JSONObject): String {
    if (message.optBoolean("all_day")) return context.getString(R.string.push_all_day)
    val format = android.text.format.DateFormat.getTimeFormat(context)
    val time = { key: String -> if (message.isNull(key)) null else format.format(java.util.Date(message.getLong(key) * 1000)) }
    return listOfNotNull(time("start"), time("end")).joinToString(" – ")
  }

  // when a task is due: "Due today", "Due 17:00", or with its day when that is another one
  private fun taskDue(context: Context, message: JSONObject): String {
    val timed = !message.isNull("start")
    val at = if (timed) message.getLong("start") * 1000 else runCatching {
      java.text.SimpleDateFormat("yyyy-MM-dd", java.util.Locale.US).parse(message.getString("date"))!!.time
    }.getOrNull() ?: return ""
    val today = android.text.format.DateUtils.isToday(at)
    if (today && !timed) return context.getString(R.string.push_due_today)
    val day = if (today) null else android.text.format.DateUtils.formatDateTime(
      context, at, android.text.format.DateUtils.FORMAT_SHOW_DATE or android.text.format.DateUtils.FORMAT_SHOW_WEEKDAY or
        android.text.format.DateUtils.FORMAT_ABBREV_ALL,
    )
    val time = if (timed) android.text.format.DateFormat.getTimeFormat(context).format(java.util.Date(at)) else null
    return context.getString(R.string.push_due, listOfNotNull(day, time).joinToString(" "))
  }

  private fun unsubscribeAt(origin: String, endpoint: String) =
    request(origin, "DELETE", "/api/notifications/subscription", JSONObject().put("endpoint", endpoint))

  // a request to the server with the cookies the pages have (the session)
  internal fun request(origin: String, method: String, path: String, body: JSONObject? = null): String {
    val connection = URL(origin + path).openConnection() as HttpURLConnection
    try {
      connection.requestMethod = method
      connection.connectTimeout = 15000
      connection.readTimeout = 15000
      CookieManager.getInstance().getCookie(origin)?.let { connection.setRequestProperty("Cookie", it) }
      if (body != null) {
        connection.doOutput = true
        connection.setRequestProperty("Content-Type", "application/json")
        connection.outputStream.use { it.write(body.toString().toByteArray()) }
      }
      val status = connection.responseCode
      if (status !in 200..299) error("$method $path: HTTP $status")
      return connection.inputStream.use { it.readBytes().toString(Charsets.UTF_8) }
    } finally {
      connection.disconnect()
    }
  }

  private fun prefs(context: Context) = context.getSharedPreferences("push", Context.MODE_PRIVATE)

  /** Whether the server at `origin` has this device's subscription (its notifications' taps open its pages). */
  fun registered(context: Context, origin: String) = prefs(context).contains(origin)

  private fun stored(context: Context, origin: String): JSONObject? =
    prefs(context).getString(origin, null)?.let { runCatching { JSONObject(it) }.getOrNull() }

  private fun endpoint(context: Context, origin: String) = stored(context, origin)?.optString("endpoint")

  private fun hostOf(origin: String) = origin.substringAfter("://")
}

/** The connector's service (AndroidManifest.xml): what the distributor delivers, per server (instance = origin). */
class CaleyPushService : PushService() {
  override fun onNewEndpoint(endpoint: PushEndpoint, instance: String) = Push.subscribe(this, instance, endpoint)

  override fun onMessage(message: PushMessage, instance: String) {
    if (message.decrypted) Push.show(this, instance, message.content)
  }

  override fun onRegistrationFailed(reason: FailedReason, instance: String) {
    Log.w("CaleyPush", "$instance: registration failed ($reason)")
  }

  override fun onUnregistered(instance: String) = Push.unsubscribe(this, instance)
}

/**
 * The buttons of the pushed notifications (Push.show): "Mark read" and "Delete" on new mail (the server's
 * `PATCH /api/email/message/flags`, `DELETE /api/email/message`, with the pages' session cookie), "Snooze" on a
 * reminder (the same notification again after `SNOOZE_MS`, an inexact alarm: Android may hold it back a little
 * while the phone sleeps). The extras are the ones Push.show put in; the receiver is not exported.
 */
class NotificationActions : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    val origin = intent.getStringExtra(ORIGIN) ?: return
    val tag = intent.getStringExtra(TAG) ?: return
    val content = intent.getStringExtra(CONTENT) ?: return
    val notifications = NotificationManagerCompat.from(context)
    when (intent.action) {
      SNOOZE -> {
        notifications.cancel(tag, 0)
        val again = PendingIntent.getBroadcast(
          context, "$AGAIN|$tag".hashCode(),
          Intent(context, NotificationActions::class.java).setAction(AGAIN)
            .putExtra(ORIGIN, origin).putExtra(TAG, tag).putExtra(CONTENT, content),
          PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        context.getSystemService(AlarmManager::class.java)
          .setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, SystemClock.elapsedRealtime() + SNOOZE_MS, again)
      }
      AGAIN -> Push.show(context, origin, content.toByteArray())
      MARK_READ, DELETE -> {
        val message = runCatching { JSONObject(content) }.getOrNull() ?: return
        val delete = intent.action == DELETE
        val pending = goAsync()
        Push.io.execute {
          val done = runCatching { Push.mailAction(origin, message, delete) }
            .onFailure { Log.w("CaleyPush", "$origin: ${intent.action} failed ($it)") }.isSuccess
          android.os.Handler(android.os.Looper.getMainLooper()).post {
            // done: gone (the server's dismiss would take it too); failed: it stays, and says so
            if (done) notifications.cancel(tag, 0)
            else Toast.makeText(context, R.string.push_action_failed, Toast.LENGTH_SHORT).show()
            pending.finish()
          }
        }
      }
    }
  }

  companion object {
    const val MARK_READ = "app.caley.MARK_READ"
    const val DELETE = "app.caley.DELETE"
    const val SNOOZE = "app.caley.SNOOZE"
    private const val AGAIN = "app.caley.SNOOZED"
    const val ORIGIN = "origin"
    const val TAG = "tag"
    const val CONTENT = "content"
    private const val SNOOZE_MS = 10 * 60 * 1000L
  }
}
