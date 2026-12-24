package com.nexorahost.nexoravault

import java.net.URI

/**
 * Unverschlüsseltes http nur im eigenen Netz. Über das Internet würden Passwort und Dokumente
 * sonst im Klartext übertragen – dort ist https Pflicht.
 */
object NetPolicy {
    const val BLOCKED = "Unverschlüsselte Verbindung über das Internet ist gesperrt: Passwort und Dokumente wären mitlesbar. " +
        "Nutze eine https://-Adresse (z. B. über einen Reverse-Proxy oder Cloudflare-Tunnel) oder verbinde dich im Heimnetz bzw. per VPN."

    /** Adresse im eigenen Netz: localhost, Namen ohne Punkt, *.local/.lan/.home.arpa/.internal, private IPv4/IPv6, Tailscale (100.64/10). */
    fun isPrivateHost(rawHost: String?): Boolean {
        val host = rawHost?.trim()?.trim('[', ']')?.lowercase()?.trimEnd('.') ?: return false
        if (host.isEmpty()) return false
        if (host == "localhost" || !host.contains('.') && !host.contains(':')) return true
        if (listOf(".local", ".lan", ".home.arpa", ".internal", ".localdomain", ".fritz.box").any { host.endsWith(it) }) return true
        val v4 = host.split('.').takeIf { it.size == 4 }?.map { it.toIntOrNull() ?: return false } ?: return isPrivateV6(host)
        if (v4.any { it !in 0..255 }) return false
        val (a, b) = v4
        return a == 10 || a == 127 || (a == 172 && b in 16..31) || (a == 192 && b == 168) || (a == 169 && b == 254) || (a == 100 && b in 64..127)
    }

    private fun isPrivateV6(h: String): Boolean {
        if (!h.contains(':')) return false
        return h == "::1" || h.startsWith("fc") || h.startsWith("fd") || h.startsWith("fe8") || h.startsWith("fe9") || h.startsWith("fea") || h.startsWith("feb")
    }

    fun hostOf(url: String): String? = runCatching { URI(url).host }.getOrNull()

    private val ADDRESS = Regex("(https?)://([a-z0-9._-]+|\\[[0-9a-f:.]+])(:\\d{1,5})?(/[a-z0-9._~/-]*)?", RegexOption.IGNORE_CASE)

    /**
     * Server-Adresse aus einem Link: nur Schema, Host, Port und Pfad. Alles, was im Dialog einen
     * anderen Host vortäuschen könnte (`https://bank.de@boese.example`, `\\`, `#` …), fällt durch.
     */
    fun cleanAddress(raw: String?): String? {
        val m = ADDRESS.matchEntire(raw?.trim() ?: return null) ?: return null
        val (scheme, host, port, path) = m.destructured
        return scheme.lowercase() + "://" + host.lowercase() + port + path.trimEnd('/')
    }

    /** Host einer (geprüften) Adresse, auch mit Unterstrich – den lehnt java.net.URI ab. */
    fun hostPart(url: String): String = url.substringAfter("://").substringBefore('/').let { if (it.startsWith("[")) it.substringBefore(']') + "]" else it.substringBefore(':') }.lowercase()

    /**
     * Darf die App ohne Rückfrage auf diese Adresse wechseln? Nur auf die gemerkte Internet-Adresse:
     * Dort beweist das HTTPS-Zertifikat, dass es wirklich dieser Host ist. Die Kennung allein ist kein
     * Beweis – der Server nennt sie jedem.
     */
    fun mayMoveSilently(to: String, publicUrl: String?): Boolean = publicUrl != null && to == publicUrl && to.startsWith("https://")

    /** http:// zu einer öffentlichen Adresse? */
    fun blocked(url: String?): Boolean {
        if (url == null || !url.startsWith("http://", ignoreCase = true)) return false
        return !isPrivateHost(hostOf(url))
    }
}
