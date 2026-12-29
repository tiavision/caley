package app.caley

import android.content.Context
import android.content.Intent
import android.content.pm.ShortcutInfo
import android.content.pm.ShortcutManager
import android.graphics.drawable.Icon
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes

/**
 * What the launcher offers when the app's icon is held, and lets be put on the home screen as icons of their own; the first
 * ones are the most useful, since many launchers show four. Given to Android by the app, not in a file as the shell's: such
 * a file names the app's id, and Android starts what it lists with CLEAR_TASK, which would end the running activity.
 *
 * @param id on people's home screens, not to be changed
 */
enum class Shortcut(val id: String, @param:StringRes val label: Int, @param:DrawableRes val icon: Int) {
    CALENDAR("calendar", R.string.calendar, R.drawable.shortcut_calendar),
    TASKS("tasks", R.string.tasks, R.drawable.shortcut_tasks),
    WIKI("wiki", R.string.wiki, R.drawable.shortcut_wiki),
    MAIL("mail", R.string.mail, R.drawable.shortcut_mail),
    TODAY("today", R.string.today, R.drawable.shortcut_today);

    fun intent(context: Context): Intent = Intent(context, MainActivity::class.java).setAction(ACTION).putExtra(TO, id)

    companion object {
        /** kept on home screens as the ids are */
        const val ACTION = "app.caley.GO"
        private const val TO = "app.caley.to"

        fun of(intent: Intent) = intent.getStringExtra(TO).let { id -> entries.firstOrNull { it.id == id } }

        /** Those on the home screen already get the words and icons too. */
        fun offer(context: Context) {
            val manager = context.getSystemService(ShortcutManager::class.java) ?: return
            manager.dynamicShortcuts = entries.take(manager.maxShortcutCountPerActivity).mapIndexed { i, s ->
                ShortcutInfo.Builder(context, s.id).setShortLabel(context.getString(s.label)).setIcon(Icon.createWithResource(context, s.icon)).setIntent(s.intent(context)).setRank(i).build()
            }
        }
    }
}
