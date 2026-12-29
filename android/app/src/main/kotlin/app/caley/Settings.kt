package app.caley

import android.content.Context
import androidx.core.content.edit
import kotlinx.coroutines.flow.MutableStateFlow

enum class Look { PHONE, LIGHT, DARK }

/** What the app remembers of how it is used on this phone. */
class Settings(context: Context) {
    private val prefs = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    val look = MutableStateFlow(runCatching { Look.valueOf(prefs.getString("look", null)!!) }.getOrDefault(Look.PHONE))
    fun setLook(value: Look) { look.value = value; prefs.edit { putString("look", value.name) } }

    /** the server signed in at last, to sign in at again */
    var server: String
        get() = prefs.getString("server", null).orEmpty()
        set(value) = prefs.edit { putString("server", value) }

    var notifications: Boolean
        get() = prefs.getBoolean("notifications", false)
        set(value) = prefs.edit { putBoolean("notifications", value) }

    /** the list new tasks went to last, the calendar for events, the wiki shown */
    var taskList: String?
        get() = prefs.getString("task-list", null)
        set(value) = prefs.edit { putString("task-list", value) }
    var calendar: String?
        get() = prefs.getString("calendar", null)
        set(value) = prefs.edit { putString("calendar", value) }
    /** the calendar shows the month, not a day */
    var month: Boolean
        get() = prefs.getBoolean("month", false)
        set(value) = prefs.edit { putBoolean("month", value) }
    /** how the people are sorted: by name, "recent" or "quiet" */
    var people: String
        get() = prefs.getString("people", null).orEmpty()
        set(value) = prefs.edit { putString("people", value) }
    /** Android was asked for the way to a server at home; the user put it off */
    var askedHome: Boolean
        get() = prefs.getBoolean("asked-home", false)
        set(value) = prefs.edit { putBoolean("asked-home", value) }
    var homeLater: Boolean
        get() = prefs.getBoolean("home-later", false)
        set(value) = prefs.edit { putBoolean("home-later", value) }
    var space: String
        get() = prefs.getString("space", null).orEmpty()
        set(value) = prefs.edit { putString("space", value) }
}
