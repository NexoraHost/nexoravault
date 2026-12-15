package com.nexorahost.nexoravault

import android.annotation.SuppressLint
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ContentValues
import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.Handler
import android.os.Looper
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
class MainActivity : Activity() {
    private lateinit var root: FrameLayout
    private var web: WebView? = null
    private var fileCallback: ValueCallback<Array<Uri>>? = null
    private var cameraUri: Uri? = null
    private val io = Executors.newSingleThreadExecutor()
    private val main = Handler(Looper.getMainLooper())

    /** Über „Teilen“ empfangene Dateien, bis die Weboberfläche sie abholt (Name, Typ, Datei). */
    private val shared = mutableListOf<Triple<String, String, File>>()

    private val prefs by lazy { getSharedPreferences("nexoravault", MODE_PRIVATE) }
    val server: String? get() = prefs.getString("server", null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        root = FrameLayout(this).apply { setBackgroundColor(BG) }
        setContentView(root)
        // Android 15 zeichnet bis unter Status- und Navigationsleiste: Inhalt freihalten.
        root.setOnApplyWindowInsetsListener { v, insets ->
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.ime() or WindowInsets.Type.displayCutout())
                v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            } else {
                @Suppress("DEPRECATION")
                v.setPadding(insets.systemWindowInsetLeft, insets.systemWindowInsetTop, insets.systemWindowInsetRight, insets.systemWindowInsetBottom)
            }
            insets
        }
        if (server == null) showSetup(null) else openServer(savedInstanceState)
        handleShare(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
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

    @Deprecated("Activity-API")
    override fun onBackPressed() {
        val w = web
        if (w != null && w.parent != null && w.canGoBack()) w.goBack() else @Suppress("DEPRECATION") super.onBackPressed()
    }

    // ---------------- Server-Adresse ----------------

    fun showSetup(error: String?) {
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
        box.addView(text("Adresse deines NexoraVault-Servers – so wie du sie im Browser eingibst.", 15f, MUTED))
        val input = EditText(this).apply {
            hint = "z. B. https://vault.example.de oder 192.168.1.10:8090"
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
        val busy = ProgressBar(this).apply { visibility = View.GONE }
        val go = Button(this).apply { this.text = "Verbinden" }
        box.addView(go)
        box.addView(busy)
        box.addView(text("Im Heimnetz klappt die Verbindung nur im selben WLAN oder über VPN.", 13f, MUTED).apply { setPadding(0, dp(20), 0, 0) })

        val connect = {
            val raw = input.text.toString().trim().trimEnd('/')
            if (raw.isEmpty()) {
                status.setTextColor(0xFFF87171.toInt())
                status.text = "Bitte gib die Adresse ein."
            } else {
                go.isEnabled = false
                busy.visibility = View.VISIBLE
                status.setTextColor(MUTED)
                status.text = "Verbinde …"
                io.execute {
                    val found = findServer(raw)
                    main.post {
                        go.isEnabled = true
                        busy.visibility = View.GONE
                        if (found == null) {
                            status.setTextColor(0xFFF87171.toInt())
                            status.text = "Unter dieser Adresse antwortet kein NexoraVault. Stimmt die Adresse, und ist das Handy im selben Netz (oder im VPN)?"
                        } else {
                            prefs.edit().putString("server", found).apply()
                            openServer(null)
                        }
                    }
                }
            }
        }
        go.setOnClickListener { connect() }
        input.setOnEditorActionListener { _, _, _ -> connect(); true }
        root.addView(box, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
    }

    /** Ohne „http(s)://“ erst HTTPS, dann HTTP probieren. Erkennt den Server an /healthz. */
    private fun findServer(raw: String): String? {
        val candidates = if (raw.startsWith("http://") || raw.startsWith("https://")) listOf(raw) else listOf("https://$raw", "http://$raw")
        for (c in candidates) {
            try {
                val conn = URL("$c/healthz").openConnection() as HttpURLConnection
                conn.connectTimeout = 6000
                conn.readTimeout = 6000
                val ok = conn.responseCode == 200 && conn.inputStream.use { it.readBytes().decodeToString().trim() } == "ok"
                conn.disconnect()
                if (ok) return c
            } catch (_: Exception) {
            }
        }
        return null
    }

    // ---------------- Weboberfläche ----------------

    @SuppressLint("SetJavaScriptEnabled")
    private fun openServer(state: Bundle?) {
        val base = server ?: return showSetup(null)
        root.removeAllViews()
        val w = web ?: WebView(this).also { web = it; setupWebView(it) }
        root.addView(w, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        if (state == null || w.restoreState(state) == null) w.loadUrl(base)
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

            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest) = sharedResponse(request)

            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (request.isForMainFrame) showOffline(error.description?.toString())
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

    private fun showOffline(detail: String?) {
        val w = web ?: return
        root.removeView(w)
        root.removeAllViews()
        val dp = { v: Int -> TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v.toFloat(), resources.displayMetrics).toInt() }
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(28), dp(28), dp(28), dp(28))
            gravity = Gravity.CENTER_VERTICAL
        }
        box.addView(TextView(this).apply { text = "Server nicht erreichbar"; textSize = 22f; setTextColor(Color.WHITE); setPadding(0, 0, 0, dp(10)) })
        box.addView(TextView(this).apply {
            text = "${server}\n\nBist du im selben Netz wie der Server (oder im VPN)? Läuft der Server?" + (detail?.let { "\n\nTechnisch: $it" } ?: "")
            textSize = 15f
            setTextColor(MUTED)
            setPadding(0, 0, 0, dp(20))
        })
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
        val cb = fileCallback ?: return
        fileCallback = null
        val result: Array<Uri>? = when {
            resultCode != RESULT_OK -> null
            requestCode == REQ_CAMERA -> cameraUri?.let { arrayOf(it) }
            else -> data?.clipData?.let { c -> Array(c.itemCount) { c.getItemAt(it).uri } } ?: data?.data?.let { arrayOf(it) }
        }
        cb.onReceiveValue(result)
    }

    // ---------------- Teilen → NexoraVault ----------------

    private fun handleShare(intent: Intent?) {
        if (intent == null || (intent.action != Intent.ACTION_SEND && intent.action != Intent.ACTION_SEND_MULTIPLE)) return
        @Suppress("DEPRECATION")
        val uris: List<Uri> = if (intent.action == Intent.ACTION_SEND) {
            listOfNotNull(intent.getParcelableExtra(Intent.EXTRA_STREAM) as? Uri)
        } else {
            intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty()
        }
        intent.action = null
        if (uris.isEmpty()) return toast("Nur Dateien lassen sich in NexoraVault ablegen")
        if (server == null) return toast("Bitte zuerst die Server-Adresse eintragen und danach noch einmal teilen")
        io.execute {
            val dir = File(cacheDir, "shared").apply { mkdirs() }
            dir.listFiles()?.forEach { it.delete() }
            val files = uris.mapIndexedNotNull { i, uri ->
                try {
                    val name = displayName(uri) ?: "geteilt-${i + 1}"
                    val type = contentResolver.getType(uri) ?: "application/octet-stream"
                    val f = File(dir, "$i")
                    contentResolver.openInputStream(uri)?.use { input -> f.outputStream().use { input.copyTo(it) } } ?: return@mapIndexedNotNull null
                    Triple(name, type, f)
                } catch (_: Exception) {
                    null
                }
            }
            main.post {
                synchronized(shared) {
                    shared.clear()
                    shared.addAll(files)
                }
                if (files.isEmpty()) return@post toast("Die Datei ließ sich nicht lesen")
                if (web == null || web?.parent == null) openServer(null)
                web?.loadUrl("${server}/documents?shared=${files.size}")
            }
        }
    }

    private fun displayName(uri: Uri): String? =
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getString(0) else null
        } ?: uri.lastPathSegment

    /** Die Weboberfläche holt geteilte Dateien unter /__app_shared/<n> ab – kommt nie beim Server an. */
    private fun sharedResponse(request: WebResourceRequest): WebResourceResponse? {
        val url = request.url
        val path = url.path ?: return null
        if (!path.startsWith("/__app_shared/") || !isOwn(url)) return null
        val i = path.removePrefix("/__app_shared/").toIntOrNull() ?: return null
        val item = synchronized(shared) { shared.getOrNull(i) } ?: return WebResourceResponse("text/plain", "utf-8", 404, "Not Found", emptyMap(), "".byteInputStream())
        val headers = mapOf("x-name" to Uri.encode(item.first), "cache-control" to "no-store")
        return WebResourceResponse(item.second, null, 200, "OK", headers, item.third.inputStream())
    }

    // ---------------- Downloads ----------------

    private fun download(url: String, ua: String, name: String, mime: String?) {
        toast("Lade „$name“ herunter …")
        io.execute {
            try {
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
            CookieManager.getInstance().removeAllCookies(null)
            web?.clearHistory()
            web?.loadUrl("about:blank")
            showSetup(null)
        }
    }

    companion object {
        private const val REQ_CAMERA = 1
        private const val REQ_FILES = 2
        private val BG = 0xFF0C0D10.toInt()
        private val MUTED = 0xFF9CA3AF.toInt()
    }
}
