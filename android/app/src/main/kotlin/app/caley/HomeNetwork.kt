package app.caley

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import app.caley.core.Linked
import app.caley.core.isLocal
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runInterruptible
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import java.net.InetAddress
import java.net.UnknownHostException

/**
 * A server in the network the phone is in, at home: since Android 17 an app reaches it only once the user has allowed it,
 * and without that every request just runs into its time limit. Asked for only where the server is there, also when its name
 * leads elsewhere on the road.
 */
class HomeNetwork(private val context: Context) {
    /** the server signed in at is here, and Android keeps the app from it */
    val blocked = MutableStateFlow(false)

    val allowed get() = Build.VERSION.SDK_INT < 37 || context.checkSelfPermission(PERMISSION) == PackageManager.PERMISSION_GRANTED

    suspend fun blocks(url: String): Boolean {
        if (allowed) return false
        val host = url.toHttpUrlOrNull()?.host ?: return false
        val phone = context.getSystemService(ConnectivityManager::class.java)
        val network = phone.activeNetwork ?: return false
        val kind = phone.getNetworkCapabilities(network) ?: return false
        // (through a VPN or the mobile network nothing counts as local)
        if (kind.hasTransport(NetworkCapabilities.TRANSPORT_VPN) || kind.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) return false
        // (a name of the local network alone is not even looked up without the permission)
        if (host.endsWith(".local")) return true
        val links = phone.getLinkProperties(network)?.linkAddresses.orEmpty().map { Linked(it.address, it.prefixLength) }
        return try {
            runInterruptible(Dispatchers.IO) { InetAddress.getAllByName(host.removeSurrounding("[", "]")) }.any { isLocal(it, links) }
        } catch (_: UnknownHostException) {
            false
        }
    }

    suspend fun look(url: String) { blocked.value = blocks(url) }

    companion object {
        const val PERMISSION = Manifest.permission.ACCESS_LOCAL_NETWORK
    }
}
