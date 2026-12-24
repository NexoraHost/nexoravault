package com.nexorahost.nexoravault

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NetPolicyTest {
    @Test
    fun privateHostsAllowHttp() {
        for (u in listOf("http://192.168.1.10:8080", "http://10.0.0.5", "http://172.20.1.1", "http://nas", "http://nas.local:8080",
            "http://fritz.box.lan", "http://localhost:8090", "http://100.101.102.103", "http://[fd00::1]:8080", "http://nas.fritz.box")) {
            assertFalse(u, NetPolicy.blocked(u))
        }
    }

    @Test
    fun publicHttpBlocked() {
        for (u in listOf("http://vault.example.com", "http://94.103.172.121", "http://172.32.0.1", "http://8.8.8.8:80", "http://[2001:db8::1]")) {
            assertTrue(u, NetPolicy.blocked(u))
        }
    }

    @Test
    fun httpsAlwaysAllowed() {
        assertFalse(NetPolicy.blocked("https://vault.example.com"))
        assertFalse(NetPolicy.blocked(null))
    }

    @Test
    fun connectLinkAddress() {
        assertEquals("https://vault.example.de", NetPolicy.cleanAddress(" https://Vault.Example.de/ "))
        assertEquals("http://192.168.1.10:8090", NetPolicy.cleanAddress("http://192.168.1.10:8090"))
        assertEquals("http://my_nas:8090/vault", NetPolicy.cleanAddress("http://my_nas:8090/vault/"))
        assertEquals("http://[fd00::1]:8080", NetPolicy.cleanAddress("http://[fd00::1]:8080"))
        for (u in listOf(null, "", "vault.example.de", "javascript:alert(1)", "file:///data", "https://vault.example.de@evil.example",
            "https://evil.example\\@vault.example.de", "https://evil.example#vault.example.de", "https://evil.example?x=1", "https://a b.de", "https://evil.example/\nBisher")) {
            assertNull(u, NetPolicy.cleanAddress(u))
        }
        assertEquals("vault.example.de", NetPolicy.hostPart("https://vault.example.de:8443/x"))
        assertEquals("[fd00::1]", NetPolicy.hostPart("http://[fd00::1]:8080"))
    }

    @Test
    fun onlyKnownHttpsAddressWithoutAsking() {
        val public = "https://vault.example.de"
        assertTrue(NetPolicy.mayMoveSilently(public, public))
        assertFalse(NetPolicy.mayMoveSilently("https://evil.example", public))
        assertFalse(NetPolicy.mayMoveSilently("http://192.168.1.5:8090", public))
        assertFalse(NetPolicy.mayMoveSilently("http://192.168.1.5:8090", "http://192.168.1.5:8090"))
        assertFalse(NetPolicy.mayMoveSilently(public, null))
    }

    @Test
    fun networkRange() {
        val a = byteArrayOf(192.toByte(), 168.toByte(), 178.toByte(), 23)
        assertEquals("192.168.178.0/24", Discovery.networkOf(a, 24))
        assertEquals("192.168.176.0/22", Discovery.networkOf(a, 22))
        assertEquals("192.168.178.23/32", Discovery.networkOf(a, 32))
        assertEquals("0.0.0.0/0", Discovery.networkOf(a, 0))
    }
}
