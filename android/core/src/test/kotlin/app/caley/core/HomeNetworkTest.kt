package app.caley.core

import java.net.InetAddress
import kotlin.test.Test
import kotlin.test.assertEquals

class HomeNetworkTest {
    private fun ip(text: String) = InetAddress.getByName(text)

    @Test fun ipv4() {
        for (a in listOf("192.168.1.10", "10.0.0.5", "172.16.0.1", "172.31.255.1", "169.254.3.4", "100.64.0.1", "100.127.9.9")) assertEquals(true, isLocal(ip(a)), a)
        for (a in listOf("93.184.216.34", "172.32.0.1", "100.63.0.1", "100.128.0.1", "127.0.0.1", "193.168.1.1")) assertEquals(false, isLocal(ip(a)), a)
    }

    @Test fun ipv6() {
        val links = listOf(Linked(ip("2001:db8:1:2::77"), 64), Linked(ip("fe80::1"), 64), Linked(ip("192.168.1.4"), 24))
        for (a in listOf("fe80::5", "fd12:3456::1", "2001:db8:1:2::10")) assertEquals(true, isLocal(ip(a), links), a)
        for (a in listOf("2001:db8:1:3::10", "2606:4700::1", "::1")) assertEquals(false, isLocal(ip(a), links), a)
        assertEquals(false, isLocal(ip("2001:db8:1:2::10")))
    }
}
