package com.nexorahost.nexoravault

import android.annotation.SuppressLint
import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.ContentValues
import android.content.Intent
import android.graphics.Color
import android.net.ConnectivityManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.text.InputType
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.inputmethod.EditorInfo
import android.webkit.CookieManager
import android.webkit.MimeTypeMap
import android.webkit.ServiceWorkerClient
import android.webkit.ServiceWorkerController
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebStorage
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import android.widget.Toast
import androidx.core.content.FileProvider
import java.io.File
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLDecoder
import java.util.concurrent.Executors

/**
 * NexoraVault für Android: zeigt die Weboberfläche des eigenen Servers und ergänzt, was der
 * Browser nicht kann – Kamera für „Scannen“, „Teilen → NexoraVault“ aus anderen Apps und
 * Downloads in den Download-Ordner.
 */
class MainActivity : androidx.activity.ComponentActivity() {
    private lateinit var root: FrameLayout
    private var web: WebView? = null
    private var fileCallback: ValueCallback<Array<Uri>>? = null
    private var cameraUri: Uri? = null
    private val io = Executors.newSingleThreadExecutor()
    private val main = Handler(Looper.getMainLooper())

    /** Wartende Datei. Abholen darf sie nur der Server, für den sie gedacht war – und nur einmal. */
    private class Pending(val name: String, val type: String, val quad: String, val file: File, val server: String?)

    /** Über „Teilen“ empfangene Dateien, bis die Weboberfläche sie abholt. */
    private val shared = mutableListOf<Pending?>()

    /** Seiten aus dem eigenen Scanner (Foto + erkannte Ecken), bis die Scan-Seite sie abholt. */
    private val scans = mutableListOf<Pending?>()

    private val prefs by lazy { getSharedPreferences("nexoravault", MODE_PRIVATE) }
    val calendar by lazy { CalendarSync(this) }

    private val calendarPermission = registerForActivityResult(androidx.activity.result.contract.ActivityResultContracts.RequestMultiplePermissions()) { granted ->
        if (granted.values.all { it }) {
            calendarEvent(JSONObjectOf("asked" to true))
        } else {
            calendar.enabled = false
            calendarEvent(JSONObjectOf("denied" to true))
        }
    }

    private fun JSONObjectOf(vararg p: Pair<String, Any>) = org.json.JSONObject().apply { p.forEach { put(it.first, it.second) } }

    /** Stand an die Weboberfläche melden (Ereignis `nv-app-calendar`, detail = Status + extra). */
    private fun calendarEvent(extra: org.json.JSONObject = org.json.JSONObject()) {
        main.post {
            val st = org.json.JSONObject(calendar.status())
            extra.keys().forEach { st.put(it, extra.get(it)) }
            web?.evaluateJavascript("window.dispatchEvent(new CustomEvent('nv-app-calendar',{detail:$st}))", null)
        }
    }

    fun calendarSetup(settings: String) {
        runCatching { calendar.settings = org.json.JSONObject(settings) }
        calendar.enabled = true
        main.post {
            if (calendar.hasPermission()) calendarEvent() else calendarPermission.launch(CalendarSync.PERMISSIONS)
        }
    }

    fun calendarSync(deadlines: String) {
        io.execute {
            val n = runCatching { calendar.sync(deadlines, server ?: "") }.getOrElse { -2 }
            calendarEvent(JSONObjectOf("count" to n))
        }
    }

    fun calendarDisable() {
        calendar.enabled = false
        io.execute {
            runCatching { calendar.removeAll() }
            calendarEvent(JSONObjectOf("removed" to true))
        }
    }
    val server: String? get() = prefs.getString("server", null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        root = FrameLayout(this).apply { setBackgroundColor(BG) }
        setContentView(root)
        // Zurück-Geste (auch die „vorausschauende“ ab Android 16)
        onBackPressedDispatcher.addCallback(this, object : androidx.activity.OnBackPressedCallback(true) {
            override fun handleOnBackPressed() = goBack()
        })
        // Android 15 zeichnet bis unter Status- und Navigationsleiste: Inhalt freihalten.
        root.setOnApplyWindowInsetsListener { v, insets ->
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.ime() or WindowInsets.Type.displayCutout())
                v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            } else {
                @Suppress("DEPRECATION")
                v.setPadding(insets.systemWindowInsetLeft, insets.systemWindowInsetTop, insets.systemWindowInsetRight, insets.systemWindowInsetBottom)
            }
            // Verbraucht: sonst meldet die WebView die Leisten zusätzlich als safe-area-inset
            // und die Weboberfläche hält den Platz unten/oben ein zweites Mal frei.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) WindowInsets.CONSUMED
            else @Suppress("DEPRECATION") insets.consumeSystemWindowInsets()
        }
        if (server == null) showSetup(null) else openServer(savedInstanceState)
        handleConnectLink(intent)
        handleShare(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleConnectLink(intent)
        handleShare(intent)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        web?.saveState(outState)
    }

    override fun onPause() {
        super.onPause()
        CookieManager.getInstance().flush()
    }

    /** Zurück: erst in der Weboberfläche zurück, dann App schließen. */
    private fun goBack() {
        val w = web
        if (w != null && w.parent != null && w.canGoBack()) w.goBack() else finish()
    }

    // ---------------- Server-Adresse ----------------

    /** Laufende Suche im WLAN – neue Suche bricht die alte ab. */
    @Volatile private var searchRun = 0

    fun showSetup(error: String?) {
        openRun++
        offlineHint = null
        web?.let { root.removeView(it) }
        root.removeAllViews()
        val dp = { v: Int -> TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v.toFloat(), resources.displayMetrics).toInt() }
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(28), dp(28), dp(28), dp(28))
            gravity = Gravity.CENTER_VERTICAL
        }
        fun text(s: String, size: Float, color: Int) = TextView(this).apply {
            this.text = s
            textSize = size
            setTextColor(color)
            setPadding(0, 0, 0, dp(10))
        }
        box.addView(text("NexoraVault", 28f, Color.WHITE))
        val searchState = text("Suche NexoraVault im WLAN …", 15f, MUTED)
        box.addView(searchState)
        val searchBusy = ProgressBar(this)
        box.addView(searchBusy)
        val list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        box.addView(list)

        box.addView(text("Oder Adresse eingeben – so wie im Browser:", 14f, MUTED).apply { setPadding(0, dp(24), 0, dp(4)) })
        val input = EditText(this).apply {
            hint = "z. B. 192.168.1.10:8090 oder https://vault.example.de"
            setText(server ?: "")
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            imeOptions = EditorInfo.IME_ACTION_GO
            setSingleLine()
            setTextColor(Color.WHITE)
            setHintTextColor(0xFF6B7280.toInt())
        }
        box.addView(input)
        val status = text(error ?: "", 14f, if (error != null) 0xFFF87171.toInt() else MUTED).apply { setPadding(0, dp(8), 0, dp(8)) }
        box.addView(status)
        val go = Button(this).apply { this.text = "Verbinden" }
        box.addView(go)
        box.addView(text("Tipp: Unter Einstellungen → Über & Update zeigt NexoraVault einen QR-Code – mit der Handy-Kamera scannen, dann verbindet sich die App von selbst.", 13f, MUTED).apply { setPadding(0, dp(20), 0, 0) })

        val connect = { raw: String ->
            if (raw.isEmpty()) {
                status.setTextColor(0xFFF87171.toInt())
                status.text = "Bitte gib die Adresse ein."
            } else {
                go.isEnabled = false
                status.setTextColor(MUTED)
                status.text = "Verbinde …"
                io.execute {
                    val found = findServer(raw)
                    main.post {
                        go.isEnabled = true
                        if (found == null) {
                            status.setTextColor(0xFFF87171.toInt())
                            status.text = if (NetPolicy.blocked(if (raw.contains("://")) raw else "http://$raw")) NetPolicy.BLOCKED + " (Mit https:// antwortet unter dieser Adresse kein NexoraVault.)"
                            else "Unter dieser Adresse antwortet kein NexoraVault. Stimmt die Adresse, und ist das Handy im selben Netz (oder im VPN)?"
                        } else {
                            switchServer(found)
                        }
                    }
                }
            }
        }
        go.setOnClickListener { connect(input.text.toString().trim().trimEnd('/')) }
        input.setOnEditorActionListener { _, _, _ -> connect(input.text.toString().trim().trimEnd('/')); true }
        val scroll = android.widget.ScrollView(this).apply { isFillViewport = true; addView(box) }
        root.addView(scroll, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))

        // Automatisch im WLAN suchen. Verbunden wird erst nach Antippen: Jedes Gerät im WLAN kann sich als Server ausgeben.
        val run = ++searchRun
        if (Discovery.ownAddress(this) == null) {
            searchBusy.visibility = View.GONE
            searchState.text = "Nicht im WLAN – bitte die Adresse eingeben."
            return
        }
        Thread {
            val all = Discovery.scan(this) { f ->
                main.post {
                    if (run != searchRun) return@post
                    list.addView(Button(this).apply {
                        text = f.url.removePrefix("http://").removePrefix("https://")
                        isAllCaps = false
                        setOnClickListener { switchServer(f) }
                    })
                }
            }
            main.post {
                if (run != searchRun) return@post
                searchBusy.visibility = View.GONE
                searchState.text = when {
                    all.isEmpty() -> "Im WLAN wurde kein NexoraVault gefunden. Läuft der Server, und ist das Handy im selben Netz?"
                    all.groupBy { it.id }.any { it.key.isNotEmpty() && it.value.size > 1 } ->
                        "Achtung: Mehrere Geräte melden sich als derselbe Server. Tippe nur auf eine Adresse, die du kennst – sicherer ist der QR-Code (siehe unten)."
                    else -> "Gefunden – antippen zum Verbinden. Tippe nur auf eine Adresse, die du kennst:"
                }
            }
        }.start()
    }

    /**
     * Mit einem vom Nutzer bestätigten Server verbinden. Ist es ein anderer als bisher, bleibt nichts
     * zurück: Anmeldung, Verlauf, gespeicherte Seitendaten sowie geteilte und gescannte Dateien.
     */
    private fun switchServer(f: Discovery.Found) {
        val same = f.url == server && f.id == prefs.getString("server_id", "")
        prefs.edit().putString("server", f.url).putString("server_id", f.id).putString("public_url", f.publicUrl)
            .putStringSet("networks", if (same) prefs.getStringSet("networks", null).orEmpty() else emptySet()).apply()
        if (f.url.startsWith("http://")) trustNetwork()
        searchRun++
        openRun++
        if (same) return openServer(null)
        forgetSession { openServer(null) }
    }

    /** Gleicher Server unter anderer Adresse. Die Anmeldung für die Internet-Adresse bleibt, sie geht an keinen anderen Host. */
    private fun moveServer(url: String) {
        val sameHost = NetPolicy.hostPart(url) == NetPolicy.hostPart(server ?: "")
        prefs.edit().putString("server", url).apply()
        openRun++
        if (sameHost) return forgetSession { openServer(null) } // Cookies gelten für alle Ports eines Hosts
        dropPending()
        closeWeb()
        openServer(null)
    }

    private fun forgetSession(then: () -> Unit) {
        dropPending()
        closeWeb()
        WebStorage.getInstance().deleteAllData()
        CookieManager.getInstance().removeAllCookies {
            CookieManager.getInstance().flush()
            if (!isDestroyed) then()
        }
    }

    /** Geteilte und gescannte Dateien verwerfen. */
    private fun dropPending() {
        synchronized(shared) { shared.clear() }
        synchronized(scans) { scans.clear() }
        for (d in listOf("shared", "scan", "camera")) File(cacheDir, d).listFiles()?.forEach { it.delete() }
    }

    /** WebView samt Verlauf schließen – die Seite des alten Servers läuft nicht weiter. */
    private fun closeWeb() {
        fileCallback?.onReceiveValue(null)
        fileCallback = null
        val w = web ?: return
        web = null
        root.removeView(w)
        w.stopLoading()
        w.destroy()
    }

    private var dialog: AlertDialog? = null
    private var dialogNo: (() -> Unit)? = null

    /** Offene Frage schließen – sie gilt als verneint. */
    private fun closeDialog() {
        dialog?.dismiss()
        dialog = null
        dialogNo.also { dialogNo = null }?.invoke()
    }

    private fun ask(title: String, text: String, yes: String, no: () -> Unit = {}, onYes: () -> Unit) {
        if (isFinishing || isDestroyed) return
        closeDialog()
        dialogNo = no
        dialog = AlertDialog.Builder(this).setTitle(title).setMessage(text)
            .setPositiveButton(yes) { _, _ -> dialogNo = null; onYes() }
            .setNegativeButton("Abbrechen") { _, _ -> closeDialog() }
            .setOnCancelListener { closeDialog() }
            .show()
    }

    private fun problem(text: String) {
        if (server == null) return showSetup(text)
        if (isFinishing || isDestroyed) return
        closeDialog()
        dialog = AlertDialog.Builder(this).setMessage(text).setPositiveButton("OK", null).show()
    }

    /** Ohne „http(s)://“ erst HTTPS, dann HTTP probieren. Erkennt den Server an /api/app/hello (ältere an /healthz). */
    private fun findServer(raw: String): Discovery.Found? {
        val candidates = if (raw.startsWith("http://") || raw.startsWith("https://")) listOf(raw) else listOf("https://$raw", "http://$raw")
        for (c in candidates) {
            if (NetPolicy.blocked(c)) continue
            Discovery.hello(c, 6000)?.let { return it }
            if (Discovery.get("$c/healthz", 6000)?.trim() == "ok") return Discovery.Found(c, "", null)
        }
        return null
    }

    /**
     * QR-Code aus den Einstellungen: nexoravault://connect?url=… Solche Links kann auch jede Webseite
     * enthalten – ohne ausdrückliche Bestätigung ändert sich nichts.
     */
    private fun handleConnectLink(intent: Intent?) {
        val data = intent?.data ?: return
        if (data.scheme != "nexoravault" || data.host != "connect") return
        val raw = data.getQueryParameter("url")
        intent.data = null
        val url = NetPolicy.cleanAddress(raw) ?: return toast("Der Link enthält keine gültige Server-Adresse")
        if (url == server) return openServer(null)
        if (NetPolicy.blocked(url)) return problem(NetPolicy.BLOCKED)
        val old = server
        val text = "Neuer Server:\n${NetPolicy.hostPart(url)}\n($url)\n\n" +
            (if (old != null) "Bisheriger Server:\n${NetPolicy.hostPart(old)}\n($old)\n\n" else "") +
            "Ein Link oder QR-Code möchte die App mit diesem Server verbinden. Bestätige nur, wenn du ihn kennst – dort gibst du gleich dein Passwort ein." +
            (if (url.startsWith("http://")) " Die Verbindung ist unverschlüsselt, also nur im eigenen Netz." else "") +
            (if (old != null) " Beim bisherigen Server wirst du abgemeldet." else "")
        ask("Mit diesem Server verbinden?", text, "Verbinden") {
            searchRun++
            toast("Verbinde mit $url …")
            io.execute {
                val found = findServer(url)
                main.post {
                    if (found == null) problem("$url antwortet nicht. Ist das Handy im selben Netz wie der Server (oder im VPN)?")
                    else switchServer(found)
                }
            }
        }
    }

    /** Server nicht erreichbar: andere IP im Heimnetz oder unterwegs die Internet-Adresse probieren. */
    private var relocating = false
    private fun relocate() {
        val id = prefs.getString("server_id", null)?.takeIf { it.isNotEmpty() } ?: run {
            offlineHint?.text = ""
            return
        }
        if (relocating) return
        relocating = true
        val old = server
        val public = prefs.getString("public_url", null)
        io.execute {
            val r = Discovery.relocate(this, id, public)
            main.post {
                relocating = false
                val hint = offlineHint ?: return@post // inzwischen woanders
                if (server != old) return@post relocate()
                val claims = r.claims.filter { it.url != old && !NetPolicy.blocked(it.url) }
                if (r.proven != null && r.proven.url != old && NetPolicy.mayMoveSilently(r.proven.url, public)) {
                    toast("Server gefunden: ${r.proven.url}")
                    moveServer(r.proven.url)
                } else if (claims.isEmpty()) {
                    hint.text = "Server nicht gefunden – weder im WLAN noch über das Internet."
                } else {
                    hint.text = if (claims.size == 1) "Im WLAN meldet sich dein Server unter einer anderen Adresse:"
                    else "Achtung: Im WLAN melden sich mehrere Geräte als dein Server. Wähle nur eine Adresse, die du kennst:"
                    offlineClaims?.removeAllViews()
                    for (f in claims) offlineClaims?.addView(Button(this).apply {
                        text = f.url
                        isAllCaps = false
                        setOnClickListener { askMove(f.url) }
                    })
                }
            }
        }
    }

    private fun askMove(url: String) {
        val old = server ?: return
        ask(
            "Neue Adresse übernehmen?",
            "Neu:\n$url\n\nBisher:\n$old\n\nIn einem fremden WLAN kann sich auch ein anderes Gerät als dein Server ausgeben. Übernimm die Adresse nur, wenn du zu Hause bzw. in deinem eigenen Netz bist." +
                if (old.startsWith("https://") && url.startsWith("http://")) "\n\nAchtung: Die neue Verbindung ist unverschlüsselt, die bisherige war verschlüsselt." else "",
            "Übernehmen",
        ) {
            trustNetwork()
            moveServer(url)
        }
    }

    // ---------------- http im Heimnetz ----------------

    private enum class Trust { OK, OFFLINE, OTHER_SERVER, NEW_NETWORK }

    private val trustLock = Any()
    /** Netz (und Adresse), für die der Server zuletzt geprüft wurde. */
    private var trusted: Pair<Any, String>? = null
    /** Letzte Ablehnung. Ohne [trustLock], denn der ist während der Prüfung belegt – der Haupt-Thread darf nie darauf warten. */
    @Volatile private var refused: Triple<Pair<Any, String>, Trust, Long>? = null
    /** Zählt neue Versuche: Das Ergebnis einer davor begonnenen Prüfung wird nicht mehr gemerkt. */
    @Volatile private var retries = 0

    /** Beim nächsten Mal neu prüfen (nur im Haupt-Thread aufrufen). */
    private fun recheck() {
        retries++
        refused = null
    }

    /**
     * Unverschlüsselter Server: bevor Anmeldung und Dokumente übertragen werden, ohne Cookies nachsehen,
     * ob dort noch derselbe Server antwortet und ob das Handy in einem bekannten Netz ist. In einem
     * fremden WLAN kann unter derselben IP jemand anderes sitzen. Nicht im Haupt-Thread aufrufen.
     */
    private fun checkServer(base: String): Trust {
        if (!base.startsWith("http://")) return Trust.OK
        val local = NetPolicy.hostPart(base) in listOf("localhost", "127.0.0.1", "[::1]")
        val net: Any = if (local) "lokal" else getSystemService(ConnectivityManager::class.java)?.activeNetwork ?: "ohne"
        val now = net to base
        synchronized(trustLock) {
            if (trusted == now) return Trust.OK
            refused?.let { if (it.first == now && SystemClock.elapsedRealtime() - it.third < 5000) return it.second }
            val attempt = retries
            val id = prefs.getString("server_id", null).orEmpty()
            val hello = Discovery.hello(base, 5000)
            val known = prefs.getStringSet("networks", null)
            val key = if (local) "lokal" else Discovery.networkKey(this)
            val result = when {
                id.isNotEmpty() && hello == null -> Trust.OFFLINE
                id.isNotEmpty() && hello?.id != id -> Trust.OTHER_SERVER
                known != null && !local && key !in known -> Trust.NEW_NETWORK
                else -> Trust.OK
            }
            if (result == Trust.OK) {
                // Ältere App-Version kannte noch keine Netze: das erste gilt als bekannt
                if (known == null) prefs.edit().putStringSet("networks", setOf(key)).apply()
                trusted = now
                refused = null
            } else if (attempt == retries) {
                refused = Triple(now, result, SystemClock.elapsedRealtime())
            }
            return result
        }
    }

    private fun trustNetwork() {
        prefs.edit().putStringSet("networks", prefs.getStringSet("networks", null).orEmpty() + Discovery.networkKey(this)).apply()
        recheck()
    }

    private fun askNetwork(base: String, then: () -> Unit) {
        val declined = { showOffline(null, "In diesem Netz nicht verbunden, weil die Verbindung unverschlüsselt wäre.") }
        if (dialog?.isShowing == true) return declined()
        ask(
            "Diesem Netz vertrauen?",
            "Dein Server $base ist nur unverschlüsselt erreichbar, und in diesem Netz hast du ihn mit der App noch nicht benutzt.\n\nVerbinde dich nur, wenn es dein eigenes Netz oder VPN ist. In einem fremden WLAN könnten andere dein Passwort und deine Dokumente mitlesen.",
            "Netz vertrauen",
            no = declined,
        ) {
            trustNetwork()
            then()
        }
    }

    /** Läuft vor jeder Anfrage der Weboberfläche: Nach einem Netzwechsel geht nichts ungeprüft unverschlüsselt raus. */
    private fun guardResponse(request: WebResourceRequest): WebResourceResponse? {
        val base = server ?: return null
        if (!base.startsWith("http://") || request.url.scheme != "http" || request.url.host?.lowercase() != Uri.parse(base).host?.lowercase()) return null
        val t = checkServer(base)
        if (t == Trust.OK) return null
        main.post {
            if (server != base || web?.parent == null) return@post
            if (t == Trust.NEW_NETWORK) {
                if (dialog?.isShowing != true) askNetwork(base) { if (request.isForMainFrame) openServer(null) }
            }
            else if (request.isForMainFrame) showOffline(null, if (t == Trust.OTHER_SERVER) OTHER_SERVER else null)
        }
        return WebResourceResponse("text/plain", "utf-8", 503, "Offline", mapOf("cache-control" to "no-store"), "".byteInputStream())
    }

    private var offlineHint: TextView? = null
    private var offlineClaims: LinearLayout? = null

    // ---------------- Weboberfläche ----------------

    /** Zählt mit, damit eine überholte Prüfung nichts mehr öffnet. */
    private var openRun = 0

    private fun openServer(state: Bundle?, path: String = "") {
        val base = server ?: return showSetup(null)
        if (NetPolicy.blocked(base)) return showSetup(NetPolicy.BLOCKED)
        searchRun++
        val run = ++openRun
        offlineHint = null
        if (!base.startsWith("http://")) return showServer(base + path, state)
        if (web?.parent == null) {
            root.removeAllViews()
            root.addView(ProgressBar(this), FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER))
        }
        recheck()
        Thread {
            val t = checkServer(base)
            main.post {
                if (run != openRun || isDestroyed) return@post
                when (t) {
                    Trust.OK -> showServer(base + path, state)
                    Trust.OFFLINE -> showOffline(null)
                    Trust.OTHER_SERVER -> showOffline(null, OTHER_SERVER)
                    Trust.NEW_NETWORK -> askNetwork(base) { openServer(state, path) }
                }
            }
        }.start()
    }

    private fun showServer(url: String, state: Bundle?) {
        root.removeAllViews()
        val w = web ?: WebView(this).also { web = it; setupWebView(it) }
        root.addView(w, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        if (state == null || w.restoreState(state) == null) w.loadUrl(url)
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun setupWebView(w: WebView) {
        w.setBackgroundColor(BG)
        w.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            mediaPlaybackRequiresUserGesture = true
            allowFileAccess = false
            allowContentAccess = false
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            userAgentString = "$userAgentString NexoraVaultApp/${appVersion()}"
        }
        CookieManager.getInstance().setAcceptCookie(true)
        w.addJavascriptInterface(Bridge(this), "NexoraApp")

        w.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                val url = request.url
                if (isOwn(url)) return false
                // Fremde Seiten, Mail- und Telefon-Links: in der passenden App öffnen
                openExternal(url)
                return true
            }

            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest) = sharedResponse(request) ?: guardResponse(request)

            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (request.isForMainFrame && view === web && view.parent != null) showOffline(error.description?.toString())
            }
        }
        // Mit aktivem Service Worker laufen Anfragen über ihn – auch dort die geteilten Dateien liefern.
        ServiceWorkerController.getInstance().setServiceWorkerClient(object : ServiceWorkerClient() {
            override fun shouldInterceptRequest(request: WebResourceRequest) = sharedResponse(request)
        })

        w.webChromeClient = object : WebChromeClient() {
            override fun onShowFileChooser(view: WebView, callback: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
                fileCallback?.onReceiveValue(null)
                fileCallback = callback
                return if (params.isCaptureEnabled && params.acceptTypes.any { it.startsWith("image") }) openCamera() else openPicker(params)
            }
        }

        w.setDownloadListener { url, ua, disposition, mime, _ ->
            val name = URLUtil.guessFileName(url, disposition, mime)
            download(url, ua, name, mime)
        }
    }

    fun isOwn(url: Uri): Boolean {
        if (NetPolicy.blocked(url.toString())) return false
        val base = Uri.parse(server ?: return false)
        return url.scheme == base.scheme && url.host == base.host && url.port == base.port
    }

    private fun openExternal(url: Uri) {
        try {
            startActivity(Intent(Intent.ACTION_VIEW, url))
        } catch (_: ActivityNotFoundException) {
            toast("Keine App zum Öffnen gefunden")
        }
    }

    private fun showOffline(detail: String?, reason: String? = null) {
        openRun++
        root.removeAllViews()
        val dp = { v: Int -> TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v.toFloat(), resources.displayMetrics).toInt() }
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(28), dp(28), dp(28), dp(28))
            gravity = Gravity.CENTER_VERTICAL
        }
        box.addView(TextView(this).apply { text = "Server nicht erreichbar"; textSize = 22f; setTextColor(Color.WHITE); setPadding(0, 0, 0, dp(10)) })
        box.addView(TextView(this).apply {
            text = "${server}\n\n" + (reason ?: "Bist du im selben Netz wie der Server (oder im VPN)? Läuft der Server?") + (detail?.let { "\n\nTechnisch: $it" } ?: "")
            textSize = 15f
            setTextColor(MUTED)
            setPadding(0, 0, 0, dp(20))
        })
        offlineHint = TextView(this).apply { text = "Suche den Server …"; textSize = 14f; setTextColor(MUTED); setPadding(0, 0, 0, dp(16)) }
        box.addView(offlineHint)
        offlineClaims = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(0, 0, 0, dp(16)) }
        box.addView(offlineClaims)
        relocate()
        box.addView(Button(this).apply { text = "Erneut versuchen"; setOnClickListener { openServer(null) } })
        box.addView(Button(this).apply { text = "Server-Adresse ändern"; setOnClickListener { showSetup(null) } })
        root.addView(box, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
    }

    // ---------------- Kamera und Dateiauswahl ----------------

    private fun openCamera(): Boolean {
        val dir = File(cacheDir, "camera").apply { mkdirs() }
        dir.listFiles()?.forEach { it.delete() }
        val file = File(dir, "scan-${System.currentTimeMillis()}.jpg")
        val uri = FileProvider.getUriForFile(this, "$packageName.files", file)
        cameraUri = uri
        val intent = Intent(MediaStore.ACTION_IMAGE_CAPTURE).putExtra(MediaStore.EXTRA_OUTPUT, uri).addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
        return try {
            @Suppress("DEPRECATION")
            startActivityForResult(intent, REQ_CAMERA)
            true
        } catch (_: ActivityNotFoundException) {
            toast("Keine Kamera-App gefunden")
            fileCallback?.onReceiveValue(null)
            fileCallback = null
            false
        }
    }

    private fun openPicker(params: WebChromeClient.FileChooserParams): Boolean {
        val intent = params.createIntent().apply {
            if (params.mode == WebChromeClient.FileChooserParams.MODE_OPEN_MULTIPLE) putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
            // Mehrere Typen (PDF, Bilder, Office …) erlauben statt nur dem ersten
            val types = params.acceptTypes.flatMap { it.split(",") }.map { it.trim() }.filter { it.isNotEmpty() }
                .map { if (it.startsWith(".")) MimeTypeMap.getSingleton().getMimeTypeFromExtension(it.drop(1)) ?: "*/*" else it }.distinct()
            if (types.size > 1) {
                type = "*/*"
                putExtra(Intent.EXTRA_MIME_TYPES, types.toTypedArray())
            }
        }
        return try {
            @Suppress("DEPRECATION")
            startActivityForResult(intent, REQ_FILES)
            true
        } catch (_: ActivityNotFoundException) {
            fileCallback?.onReceiveValue(null)
            fileCallback = null
            false
        }
    }

    @Deprecated("Activity-API")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        @Suppress("DEPRECATION")
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQ_SCAN) {
            val files = data?.getStringArrayExtra("files").orEmpty()
            val quads = data?.getStringArrayExtra("quads").orEmpty()
            synchronized(scans) {
                scans.clear()
                files.forEachIndexed { i, f -> scans.add(Pending("", "image/jpeg", quads.getOrNull(i) ?: "", File(f), server)) }
            }
            if (resultCode == RESULT_OK && files.isNotEmpty()) {
                web?.evaluateJavascript("window.dispatchEvent(new CustomEvent('nv-app-scan',{detail:${files.size}}))", null)
            }
            return
        }
        val cb = fileCallback ?: return
        fileCallback = null
        val picked: Array<Uri>? = when {
            resultCode != RESULT_OK -> null
            requestCode == REQ_CAMERA -> cameraUri?.let { arrayOf(it) }
            else -> data?.clipData?.let { c -> Array(c.itemCount) { c.getItemAt(it).uri } } ?: data?.data?.let { arrayOf(it) }
        }
        // Auch eine Datei-Auswahl-App darf uns keine eigenen Dateien unterschieben
        cb.onReceiveValue(if (requestCode == REQ_CAMERA) picked else picked?.filter { isForeignFile(it) }?.toTypedArray())
    }

    // ---------------- Teilen → NexoraVault ----------------

    private fun handleShare(intent: Intent?) {
        if (intent == null || (intent.action != Intent.ACTION_SEND && intent.action != Intent.ACTION_SEND_MULTIPLE)) return
        @Suppress("DEPRECATION")
        val sent: List<Uri> = if (intent.action == Intent.ACTION_SEND) {
            listOfNotNull(intent.getParcelableExtra(Intent.EXTRA_STREAM) as? Uri)
        } else {
            intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty()
        }
        val uris = sent.filter { isForeignFile(it) }
        intent.action = null
        if (uris.isEmpty()) return toast("Nur Dateien lassen sich in NexoraVault ablegen")
        val target = server ?: return toast("Bitte zuerst die Server-Adresse eintragen und danach noch einmal teilen")
        io.execute {
            val dir = File(cacheDir, "shared").apply { mkdirs() }
            dir.listFiles()?.forEach { it.delete() }
            val files = uris.mapIndexedNotNull { i, uri ->
                try {
                    val name = displayName(uri) ?: "geteilt-${i + 1}"
                    val type = contentResolver.getType(uri) ?: "application/octet-stream"
                    val f = File(dir, "$i")
                    contentResolver.openInputStream(uri)?.use { input -> f.outputStream().use { input.copyTo(it) } } ?: return@mapIndexedNotNull null
                    Pending(name, type, "", f, target)
                } catch (_: Exception) {
                    null
                }
            }
            main.post {
                if (server != target) { // inzwischen anderer Server
                    files.forEach { it.file.delete() }
                    return@post
                }
                synchronized(shared) {
                    shared.clear()
                    shared.addAll(files)
                }
                if (files.isEmpty()) return@post toast("Die Datei ließ sich nicht lesen")
                openServer(null, "/documents?shared=${files.size}")
            }
        }
    }

    /**
     * Datei einer anderen App? Gelesen wird mit den Rechten von NexoraVault – `file://` und die eigenen
     * Anbieter könnten auf unsere privaten Dateien zeigen (z. B. die Anmeldung).
     */
    private fun isForeignFile(uri: Uri): Boolean {
        if (uri.scheme != "content") return false
        val authority = uri.authority?.substringAfterLast('@') ?: return false // „0@…“ = Nutzerprofil
        if (authority.lowercase().startsWith(packageName)) return false
        return packageManager.resolveContentProvider(authority, 0)?.packageName != packageName
    }

    private fun displayName(uri: Uri): String? =
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getString(0) else null
        } ?: uri.lastPathSegment

    /** Eigenen Scanner öffnen (aus der Scan-Seite über `NexoraApp.scanLive()`). */
    fun startScanner() {
        main.post {
            @Suppress("DEPRECATION")
            startActivityForResult(Intent(this, ScanActivity::class.java), REQ_SCAN)
        }
    }

    /**
     * Die Weboberfläche holt geteilte Dateien unter /__app_shared/<n> ab – kommt nie beim Server an.
     * Nur als Daten (nie als Seite), nur einmal und nur für den Server, für den sie gedacht waren.
     */
    private fun sharedResponse(request: WebResourceRequest): WebResourceResponse? {
        val url = request.url
        val path = url.path ?: return null
        val scan = path.startsWith("/__app_scan/")
        if (!scan && !path.startsWith("/__app_shared/") || !isOwn(url)) return null
        val i = path.substringAfterLast('/').toIntOrNull() ?: -1
        val list = if (scan) scans else shared
        val item = if (request.isForMainFrame) null else synchronized(list) {
            list.getOrNull(i)?.takeIf { it.server == server }?.also { list[i] = null }
        }
        // Geöffnet bleibt die Datei lesbar, auch wenn sie schon gelöscht ist
        val data = item?.let { p -> runCatching { p.file.inputStream() }.getOrNull().also { p.file.delete() } }
            ?: return WebResourceResponse("text/plain", "utf-8", 404, "Not Found", emptyMap(), "".byteInputStream())
        val headers = mutableMapOf(
            "cache-control" to "no-store",
            "x-content-type-options" to "nosniff",
            "content-security-policy" to "sandbox; default-src 'none'",
            "content-disposition" to "attachment",
        )
        if (scan) headers["x-quad"] = item.quad
        else {
            headers["x-name"] = Uri.encode(item.name)
            if (item.type.matches(Regex("[\\w.+-]+/[\\w.+-]+"))) headers["x-type"] = item.type
        }
        return WebResourceResponse(if (scan) "image/jpeg" else "application/octet-stream", null, 200, "OK", headers, data)
    }

    // ---------------- Downloads ----------------

    private fun download(url: String, ua: String, name: String, mime: String?) {
        toast("Lade „$name“ herunter …")
        io.execute {
            try {
                if (isOwn(Uri.parse(url)) && checkServer(server ?: "") != Trust.OK) throw IllegalStateException("Server nicht geprüft")
                val conn = URL(url).openConnection() as HttpURLConnection
                CookieManager.getInstance().getCookie(url)?.let { conn.setRequestProperty("Cookie", it) }
                conn.setRequestProperty("User-Agent", ua)
                if (conn.responseCode != 200) throw IllegalStateException("HTTP ${conn.responseCode}")
                val realName = conn.getHeaderField("Content-Disposition")?.let { fileNameFrom(it) } ?: name
                val type = conn.contentType?.substringBefore(';') ?: mime ?: "application/octet-stream"
                conn.inputStream.use { save(realName, type, it) }
                conn.disconnect()
            } catch (e: Exception) {
                main.post { toast("Herunterladen fehlgeschlagen") }
            }
        }
    }

    private fun fileNameFrom(disposition: String): String? {
        Regex("filename\\*=UTF-8''([^;]+)", RegexOption.IGNORE_CASE).find(disposition)?.let { return URLDecoder.decode(it.groupValues[1], "UTF-8") }
        return Regex("filename=\"([^\"]+)\"").find(disposition)?.groupValues?.get(1)
    }

    /** Im Ordner „Download/NexoraVault“ speichern und gleich mit der passenden App öffnen. */
    fun save(name: String, type: String, data: InputStream) {
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, name)
            put(MediaStore.Downloads.MIME_TYPE, type)
            put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/NexoraVault")
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: throw IllegalStateException("kein Speicherplatz")
        contentResolver.openOutputStream(uri)?.use { data.copyTo(it) }
        contentResolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
        main.post {
            toast("Gespeichert unter Download/NexoraVault")
            try {
                startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri, type).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
            } catch (_: ActivityNotFoundException) {
            }
        }
    }

    fun toast(s: String) = Toast.makeText(this, s, Toast.LENGTH_LONG).show()

    fun appVersion(): String = packageManager.getPackageInfo(packageName, 0).versionName ?: "?"

    /** Server wechseln: Anmeldung beim alten Server wird gelöscht. */
    fun resetServer() {
        main.post {
            openRun++
            forgetSession { showSetup(null) }
        }
    }

    companion object {
        private const val REQ_CAMERA = 1
        private const val REQ_FILES = 2
        private const val REQ_SCAN = 3
        private const val OTHER_SERVER = "Unter dieser Adresse antwortet gerade nicht dein Server, sondern ein anderer. Bist du in einem fremden Netz? Wurde der Server neu aufgesetzt, verbinde dich über „Server-Adresse ändern“ neu."
        private val BG = 0xFF0C0D10.toInt()
        private val MUTED = 0xFF9CA3AF.toInt()
    }
}
