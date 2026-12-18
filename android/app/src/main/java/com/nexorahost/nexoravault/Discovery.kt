package com.nexorahost.nexoravault

import android.content.Context
import android.net.ConnectivityManager
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.Inet4Address
import java.net.InetSocketAddress
import java.net.Socket
import java.net.URL
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Findet NexoraVault-Server im eigenen Netz: alle Adressen des WLANs (/24) auf den üblichen
 * Ports abklopfen und per `/api/app/hello` prüfen. Funktioniert auch mit Docker (Port-Weiterleitung),
 * anders als Multicast-Ansagen.
 */
object Discovery {
    data class Found(val url: String, val id: String, val publicUrl: String?)

    private val PORTS = listOf(8090, 80, 8080, 8000, 443)

    /** Antwortet unter `base` ein NexoraVault? */
    fun hello(base: String, timeout: Int = 4000): Found? = try {
        val conn = URL("$base/api/app/hello").openConnection() as HttpURLConnection
        conn.connectTimeout = timeout
        conn.readTimeout = timeout
        conn.instanceFollowRedirects = false
        val body = if (conn.responseCode == 200) conn.inputStream.use { it.readBytes().decodeToString() } else null
        conn.disconnect()
        body?.let { JSONObject(it) }?.takeIf { it.optString("service") == "nexoravault" }?.let {
            Found(base, it.optString("id"), it.optString("public_url").takeIf { u -> u.startsWith("https://") })
        }
    } catch (_: Exception) {
        null
    }

    /** IPv4-Adresse des Handys im aktuellen Netz (WLAN/Ethernet), z. B. 192.168.1.23. */
    fun ownAddress(ctx: Context): Inet4Address? {
        val cm = ctx.getSystemService(ConnectivityManager::class.java) ?: return null
        val lp = cm.getLinkProperties(cm.activeNetwork) ?: return null
        return lp.linkAddresses.map { it.address }.filterIsInstance<Inet4Address>().firstOrNull { !it.isLoopbackAddress && it.isSiteLocalAddress }
    }

    /**
     * Ganzes /24-Netz durchsuchen. `onFound` kommt für jeden Treffer sofort (aus einem Hintergrund-Thread).
     * Dauert meist 2–6 Sekunden.
     */
    fun scan(ctx: Context, onFound: (Found) -> Unit): List<Found> {
        val own = ownAddress(ctx) ?: return emptyList()
        val b = own.address
        val prefix = "${b[0].toInt() and 0xff}.${b[1].toInt() and 0xff}.${b[2].toInt() and 0xff}."
        val pool = Executors.newFixedThreadPool(64)
        val found = ConcurrentLinkedQueue<Found>()
        val seen = java.util.Collections.synchronizedSet(mutableSetOf<String>())
        for (port in PORTS) {
            for (i in 1..254) {
                pool.execute {
                    val host = prefix + i
                    try {
                        Socket().use { it.connect(InetSocketAddress(host, port), 350) }
                    } catch (_: Exception) {
                        return@execute
                    }
                    val scheme = if (port == 443) "https" else "http"
                    val base = when (port) {
                        80 -> "http://$host"
                        443 -> "https://$host"
                        else -> "$scheme://$host:$port"
                    }
                    val f = hello(base, 2500) ?: return@execute
                    // Gleicher Server auf mehreren Ports: nur einmal melden
                    if (seen.add(f.id.ifEmpty { base })) {
                        found.add(f)
                        onFound(f)
                    }
                }
            }
        }
        pool.shutdown()
        pool.awaitTermination(25, TimeUnit.SECONDS)
        pool.shutdownNow()
        return found.toList()
    }

    /** Server mit dieser Kennung wiederfinden (neue IP im Heimnetz oder unterwegs über HTTPS). */
    fun relocate(ctx: Context, id: String, publicUrl: String?): Found? {
        publicUrl?.let { hello(it, 5000) }?.takeIf { it.id == id }?.let { return it }
        var hit: Found? = null
        scan(ctx) { if (it.id == id && hit == null) hit = it }
        return hit
    }
}
