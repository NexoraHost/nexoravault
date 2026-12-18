package com.nexorahost.nexoravault

import android.util.Base64
import android.webkit.JavascriptInterface

/**
 * `window.NexoraApp` in der Weboberfläche. Nur für die eigene Server-Adresse – fremde Seiten
 * öffnet die App im Browser, sie laufen nie in dieser WebView.
 */
class Bridge(private val app: MainActivity) {
    @JavascriptInterface
    fun version(): String = app.appVersion()

    @JavascriptInterface
    fun server(): String = app.server ?: ""

    /** Eigener Dokumenten-Scanner (Livebild, löst von selbst aus). Ergebnis kommt als Ereignis `nv-app-scan`. */
    @JavascriptInterface
    fun scanLive() = app.startScanner()

    /** Zurück zur Eingabe der Server-Adresse. */
    @JavascriptInterface
    fun changeServer() = app.resetServer()

    /** Im Browser erzeugte Datei (z. B. Kündigungsschreiben) speichern und öffnen. */
    @JavascriptInterface
    fun saveFile(name: String, type: String, base64: String) {
        val bytes = Base64.decode(base64, Base64.DEFAULT)
        Thread {
            try {
                app.save(name.ifBlank { "datei" }, type.ifBlank { "application/octet-stream" }, bytes.inputStream())
            } catch (_: Exception) {
                app.runOnUiThread { app.toast("Speichern fehlgeschlagen") }
            }
        }.start()
    }
}
