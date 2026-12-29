package app.caley.core

import java.net.Inet4Address
import java.net.InetAddress

/** An address of the phone in the network it is in, with the length of that network's prefix. */
class Linked(val address: InetAddress, val prefix: Int)

/**
 * Whether Android 17 counts an address as one of the local network, which an app reaches only with the user's permission
 * (https://developer.android.com/privacy-and-security/local-network-definition): private and shared IPv4 addresses, and
 * the IPv6 addresses of the network the phone is in (`links`), which are public ones in many homes.
 */
fun isLocal(address: InetAddress, links: List<Linked> = emptyList()): Boolean {
    val b = address.address
    if (address.isLoopbackAddress) return false
    if (address is Inet4Address) return address.isSiteLocalAddress || address.isLinkLocalAddress || (b[0].toInt() and 0xff) == 100 && (b[1].toInt() and 0xc0) == 64
    // (fc00::/7: a home's own addresses, also those of another of its networks)
    return address.isLinkLocalAddress || (b[0].toInt() and 0xfe) == 0xfc || links.any { it.prefix > 0 && it.address.address.let { a -> a.size == b.size && same(a, b, it.prefix) } }
}

private fun same(a: ByteArray, b: ByteArray, bits: Int) = (0 until minOf(bits, a.size * 8)).all { (a[it / 8].toInt() xor b[it / 8].toInt()) and (0x80 shr it % 8) == 0 }
