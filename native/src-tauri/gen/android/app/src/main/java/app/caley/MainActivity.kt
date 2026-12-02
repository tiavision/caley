package app.caley

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Base64
import android.view.View
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import org.json.JSONArray
import org.json.JSONObject

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    // started by a pushed notification's tap, a shortcut, a mail link or a file: its page, once a server page has
    // loaded (pageOpened)
    toOpen(intent)?.let {
      pendingOpen = it.url
      pendingLaunch = it.files
    }
  }

  private var webView: WebView? = null
  private var pendingOpen: String? = null
  // the file the app was opened with, for the page pendingOpen opens (or opened): given at its hello
  private var pendingLaunch: JSONArray? = null

  /** A page to open, and the files to give it (`launchQueue`, ShellBridge.launch). */
  private class Target(val url: String, val files: JSONArray? = null)

  // What an intent asks for, on a server the app knows: any app may start this activity with any extras, so a
  // pushed notification's page only on a known server (ShellBridge.serverUrl), and the rest on the server the
  // picker opened last: a shortcut's page (res/xml/shortcuts.xml), a `mailto:` link as the mail page's compose
  // (`?compose=`), an .ics to import on the calendar page, a .vcf as a new contact (ACTION_VIEW, or shared to the
  // app: ACTION_SEND). No server yet: nothing, the picker shows.
  private fun toOpen(intent: Intent): Target? {
    intent.getStringExtra(Push.EXTRA_OPEN)?.let { url -> return ShellBridge.serverUrl(this, url)?.let { Target(it) } }
    val server = ShellBridge.boundServer(this) ?: return null
    intent.getStringExtra(EXTRA_PAGE)?.let { page -> return if (page in PAGES) Target(server + page) else null }
    val data = intent.data
    if ((intent.action == Intent.ACTION_VIEW || intent.action == Intent.ACTION_SENDTO) && data?.scheme.equals("mailto", ignoreCase = true)) {
      return Target("$server/mail/?compose=${Uri.encode(data.toString())}")
    }
    val file = when (intent.action) {
      Intent.ACTION_VIEW -> data
      Intent.ACTION_SEND -> stream(intent)
      else -> null
    }
    if (file == null || file.scheme != "content") return null
    val name = displayName(file) ?: "file"
    val type = (intent.type ?: contentResolver.getType(file) ?: "").lowercase()
    val page = when {
      "calendar" in type || name.lowercase().endsWith(".ics") -> "/calendar/"
      "vcard" in type || "directory" in type || name.lowercase().endsWith(".vcf") -> "/contacts/"
      else -> return null
    }
    val bytes = runCatching {
      contentResolver.openInputStream(file)?.use { input ->
        val buffer = ByteArray(MAX_FILE + 1)
        var read = 0
        while (read < buffer.size) {
          val n = input.read(buffer, read, buffer.size - read)
          if (n < 0) break
          read += n
        }
        buffer.copyOf(read)
      }
    }.getOrNull()
    if (bytes == null || bytes.size > MAX_FILE) return Target(server + page)
    val launched = JSONObject().put("name", name).put("type", type).put("data", Base64.encodeToString(bytes, Base64.NO_WRAP))
    return Target(server + page, JSONArray().put(launched))
  }

  @Suppress("DEPRECATION")
  private fun stream(intent: Intent): Uri? = intent.getParcelableExtra(Intent.EXTRA_STREAM) as? Uri

  /**
   * The page an intent asked for, if it is on `origin`, which the picker is about to open (ShellBridge.picked): the
   * picker opens it instead of the server's first page, so a cold start loads one page, not two.
   */
  fun takeOpen(origin: String): String? {
    val url = pendingOpen ?: return null
    if (ShellBridge.originOf(Uri.parse(url)) != origin) return null
    pendingOpen = null
    return url
  }

  private fun displayName(uri: Uri): String? = runCatching {
    contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
      if (cursor.moveToFirst()) cursor.getString(0) else null
    }
  }.getOrNull()

  // a server's page, the bridge bound to that server first (it may be another one of the servers registered)
  private fun open(webView: WebView, url: String) {
    bridge?.bind(ShellBridge.originOf(Uri.parse(url)))
    webView.loadUrl(url)
  }

  /**
   * A server's page loaded (the bridge's hello): the page an intent asked for, if one waits; once that page is in,
   * the files the app was opened with.
   */
  fun pageOpened() {
    val url = pendingOpen
    if (url != null) {
      pendingOpen = null
      webView?.let { open(it, url) }
      return
    }
    pendingLaunch?.let { files ->
      pendingLaunch = null
      bridge?.launch(files)
    }
  }

  // Android draws apps edge to edge (enforced for targetSdk 35+), but Caley's pages do not keep clear of
  // the status bar, the navigation bar or the keyboard: the webview's container is padded by them instead,
  // its background (colors.xml, Caley's page background in light and dark) showing behind the bars.
  override fun onWebViewCreate(webView: WebView) {
    this.webView = webView
    val container = findViewById<View>(android.R.id.content)
    container.setBackgroundColor(getColor(R.color.caley_background))
    ViewCompat.setOnApplyWindowInsetsListener(container) { view, insets ->
      val bars = insets.getInsets(
        WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime()
      )
      view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
      WindowInsetsCompat.CONSUMED
    }
    ViewCompat.requestApplyInsets(container)

    bridge = ShellBridge(this, webView).also { it.install() }

    backCallback = object : OnBackPressedCallback(true) {
      override fun handleOnBackPressed() = back(webView)
    }
  }

  private var backCallback: OnBackPressedCallback? = null
  private var bridge: ShellBridge? = null

  override fun onResume() {
    super.onResume()
    bridge?.resumed()
  }

  // a notification tapped while the app runs (singleTask: this activity gets the intent)
  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    bridge?.opened(intent)
    // a pushed notification's tap, a shortcut, a mail link or a file: its page now (its files at its hello), or once
    // the webview (made after the activity, when Android recreated it) has a server page
    toOpen(intent)?.let { target ->
      pendingLaunch = target.files
      val view = webView
      if (view != null && view.url?.startsWith(PICKER) == false) open(view, target.url) else pendingOpen = target.url
    }
  }

  // Tauri's app plugin adds its own Back handler (only back in the webview, or leave) once the app is set up,
  // which is after onWebViewCreate; the last one added is asked first. So this one is added again whenever the
  // webview's history changes (every page), which keeps it first.
  override fun onWebViewHistoryChanged(webView: WebView) {
    backCallback?.let {
      it.remove()
      onBackPressedDispatcher.addCallback(this, it)
    }
  }

  // Back: from the picker out of the app; on a server's pages back in the webview while it can, then to the
  // picker (`?pick`: to choose, not to open the server used last, ui/picker.js). The webview's history cannot
  // be relied on to hold the picker: the picker opens the last server while it loads, without a tap, and
  // Chromium makes such a navigation replace the picker's entry. Leaving moves the app to the background, as
  // Back on an app's first screen does since Android 12 (not through Tauri's handler, which would go back
  // to the server behind the picker).
  private fun back(webView: WebView) {
    when {
      // the picker, even with the server's pages behind it in the history
      webView.url?.startsWith(PICKER) != false -> moveTaskToBack(true)
      webView.canGoBack() -> webView.goBack()
      else -> webView.loadUrl("$PICKER?pick")
    }
  }

  companion object {
    // where Tauri serves the app's own pages on Android (`useHttpsScheme` off, the default)
    private const val PICKER = "http://tauri.localhost/"
    // a shortcut's page (res/xml/shortcuts.xml), on the server the picker opened last
    private const val EXTRA_PAGE = "app.caley.page"
    private val PAGES = setOf("/mail/", "/calendar/", "/tasks/")
    // the most an opened file may be (it goes to the page in base64)
    private const val MAX_FILE = 5 * 1024 * 1024
  }
}
