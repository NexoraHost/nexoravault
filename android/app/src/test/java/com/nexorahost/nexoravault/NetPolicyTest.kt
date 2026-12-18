package com.nexorahost.nexoravault

import org.junit.Assert.assertFalse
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
}
