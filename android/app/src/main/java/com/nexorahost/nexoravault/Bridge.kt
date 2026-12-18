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

    /** Handy-Kalender: Stand als JSON ({enabled, permission, settings, last}). */
    @JavascriptInterface
    fun calendarStatus(): String = app.calendar.status()

    /** Einschalten bzw. Filter speichern; fragt bei Bedarf nach der Kalender-Berechtigung. Antwort: Ereignis `nv-app-calendar`. */
    @JavascriptInterface
    fun calendarSetup(settings: String) = app.calendarSetup(settings)

    /** Fristen (JSON aus /api/deadlines) in den Kalender übernehmen. Antwort: Ereignis `nv-app-calendar` mit `count`. */
    @JavascriptInterface
    fun calendarSync(deadlines: String) = app.calendarSync(deadlines)

    /** Ausschalten: Kalender „NexoraVault“ samt Terminen vom Handy entfernen. */
    @JavascriptInterface
    fun calendarDisable() = app.calendarDisable()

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
