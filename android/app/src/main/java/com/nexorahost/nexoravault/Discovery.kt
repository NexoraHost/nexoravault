package com.nexorahost.nexoravault

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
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

    /** Kurze Antwort holen (ohne Cookies, ohne Weiterleitung, höchstens 64 KB) – die Gegenstelle ist noch unbekannt. */
    fun get(url: String, timeout: Int): String? = try {
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.connectTimeout = timeout
        conn.readTimeout = timeout
        conn.instanceFollowRedirects = false
        val body = if (conn.responseCode == 200) conn.inputStream.use { input ->
            val out = java.io.ByteArrayOutputStream()
            val buf = ByteArray(4096)
            while (true) {
                val n = input.read(buf)
                if (n < 0) break
                out.write(buf, 0, n)
                if (out.size() > 65_536) throw java.io.IOException("Antwort zu groß")
            }
            out.toByteArray().decodeToString()
        } else null
        conn.disconnect()
        body
    } catch (_: Exception) {
        null
    }

    /** Antwortet unter `base` ein NexoraVault? */
    fun hello(base: String, timeout: Int = 4000): Found? = try {
        get("$base/api/app/hello", timeout)?.let { JSONObject(it) }?.takeIf { it.optString("service") == "nexoravault" }?.let {
            Found(base, it.optString("id"), it.optString("public_url").takeIf { u -> u.startsWith("https://") })
        }
    } catch (_: Exception) {
        null
    }

    /**
     * Woran die App ein Netz wiedererkennt (WLAN-Namen gibt es nur mit Standort-Erlaubnis): Netzbereich,
     * Router und Namensraum. Nicht fälschungssicher, trennt aber „zu Hause“ von „irgendwo anders“.
     */
    fun networkKey(ctx: Context): String {
        val cm = ctx.getSystemService(ConnectivityManager::class.java) ?: return "ohne"
        val net = cm.activeNetwork ?: return "ohne"
        val caps = cm.getNetworkCapabilities(net)
        val lp = cm.getLinkProperties(net) ?: return "ohne"
        if (caps?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true) return "vpn|${lp.domains.orEmpty()}"
        if (caps?.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) == true) return "mobil"
        val nets = lp.linkAddresses.filter { it.address is Inet4Address }.map { networkOf(it.address.address, it.prefixLength) }.sorted()
        val routers = lp.routes.filter { it.isDefaultRoute }.mapNotNull { (it.gateway as? Inet4Address)?.hostAddress }.distinct().sorted()
        return "$nets|$routers|${lp.domains.orEmpty()}"
    }

    /** 192.168.1.23/24 → 192.168.1.0/24 */
    fun networkOf(addr: ByteArray, prefix: Int): String = addr.mapIndexed { i, b ->
        val bits = (prefix - i * 8).coerceIn(0, 8)
        b.toInt() and (0xff shl (8 - bits)) and 0xff
    }.joinToString(".") + "/$prefix"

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
                    // Gleicher Server auf mehreren Ports: nur einmal melden. Gleiche Kennung auf einem anderen
                    // Gerät aber schon – sonst könnte ein fremdes Gerät den echten Server verdrängen.
                    if (seen.add("$host ${f.id.ifEmpty { base }}")) {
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

    /** `proven`: Internet-Adresse, per HTTPS geprüft. `claims`: Geräte im WLAN, die dieselbe Kennung nennen – das kann jeder, also nachfragen. */
    class Relocation(val proven: Found?, val claims: List<Found>)

    /** Server mit dieser Kennung wiederfinden (neue IP im Heimnetz oder unterwegs über HTTPS). */
    fun relocate(ctx: Context, id: String, publicUrl: String?): Relocation {
        publicUrl?.takeIf { it.startsWith("https://") }?.let { hello(it, 5000) }?.takeIf { it.id == id }?.let { return Relocation(it, emptyList()) }
        return Relocation(null, scan(ctx) {}.filter { it.id == id })
    }
}
