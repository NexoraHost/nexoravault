package com.nexorahost.nexoravault

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
import android.util.TypedValue
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import androidx.activity.ComponentActivity
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageCapture
import androidx.camera.core.ImageCaptureException
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.resolutionselector.AspectRatioStrategy
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.core.content.ContextCompat
import java.io.File
import java.util.concurrent.Executors

/**
 * Eigener Dokumenten-Scanner: Livebild mit erkanntem Blatt, löst von selbst aus, sobald das
 * Blatt ruhig im Bild liegt, beliebig viele Seiten hintereinander. Ergebnis: Fotos + Ecken,
 * gerade gezogen und gefiltert wird danach in der Scan-Seite (gleiche Filter wie bisher).
 */
class ScanActivity : ComponentActivity() {
    private lateinit var preview: PreviewView
    private lateinit var overlay: Overlay
    private lateinit var hint: TextView
    private lateinit var counter: TextView
    private lateinit var autoBtn: TextView
    private lateinit var torchBtn: TextView
    private var capture: ImageCapture? = null
    private var camera: androidx.camera.core.Camera? = null
    private val analysis = Executors.newSingleThreadExecutor()

    private val pages = mutableListOf<Pair<File, String>>() // Foto + Ecken („x1,y1,…“ oder leer)
    private var auto = true
    private var torch = false
    private var busy = false

    // Stabilität für das automatische Auslösen
    private var last: PaperDetector.Quad? = null
    private var stableSince = 0L
    private var lastShot: PaperDetector.Quad? = null
    private var missingFrames = 0
    @Volatile private var current: PaperDetector.Quad? = null

    private val dir by lazy { File(cacheDir, "scan").apply { mkdirs() } }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        dir.listFiles()?.forEach { it.delete() }
        buildUi()
        // Zurück: bereits aufgenommene Seiten nicht verlieren
        onBackPressedDispatcher.addCallback(this, object : androidx.activity.OnBackPressedCallback(true) {
            override fun handleOnBackPressed() = finishWith(pages.isNotEmpty())
        })
        if (ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) startCamera()
        else requestPermissions(arrayOf(Manifest.permission.CAMERA), 1)
    }

    @Deprecated("Activity-API")
    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<String>, grantResults: IntArray) {
        @Suppress("DEPRECATION")
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) startCamera()
        else {
            hint.text = "Ohne Kamera-Freigabe kann nicht gescannt werden.\nFreigeben unter Einstellungen → Apps → NexoraVault → Berechtigungen."
        }
    }

    override fun onDestroy() {
        super.onDestroy()
        analysis.shutdown()
    }

    private fun dp(v: Int) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v.toFloat(), resources.displayMetrics).toInt()

    private fun pill(text: String, onClick: () -> Unit) = TextView(this).apply {
        this.text = text
        textSize = 14f
        setTextColor(Color.WHITE)
        setPadding(dp(14), dp(8), dp(14), dp(8))
        background = GradientDrawable().apply { cornerRadius = dp(20).toFloat(); setColor(0x66000000) }
        setOnClickListener { onClick() }
    }

    private fun buildUi() {
        val root = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }
        preview = PreviewView(this).apply { scaleType = PreviewView.ScaleType.FIT_CENTER }
        overlay = Overlay(this)
        root.addView(preview, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        root.addView(overlay, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))

        val top = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(12), dp(12), dp(12), dp(12))
        }
        top.addView(pill("✕  Abbrechen") { finishWith(false) })
        top.addView(View(this), LinearLayout.LayoutParams(0, 1, 1f))
        torchBtn = pill("Licht aus") { toggleTorch() }
        top.addView(torchBtn)
        top.addView(View(this), LinearLayout.LayoutParams(dp(8), 1))
        autoBtn = pill("Auto an") { toggleAuto() }
        top.addView(autoBtn)
        root.addView(top, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP))

        val bottom = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            setPadding(dp(16), dp(8), dp(16), dp(20))
        }
        hint = TextView(this).apply {
            text = "Blatt suchen …"
            textSize = 15f
            setTextColor(Color.WHITE)
            gravity = Gravity.CENTER
            setPadding(dp(14), dp(8), dp(14), dp(8))
            background = GradientDrawable().apply { cornerRadius = dp(18).toFloat(); setColor(0x88000000.toInt()) }
        }
        bottom.addView(hint)
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, dp(14), 0, 0)
        }
        counter = TextView(this).apply {
            text = ""
            textSize = 14f
            setTextColor(Color.WHITE)
            gravity = Gravity.CENTER
        }
        row.addView(counter, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        val shutter = View(this).apply {
            background = GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setColor(Color.WHITE)
                setStroke(dp(5), 0xFF8B5CF6.toInt())
            }
            contentDescription = "Aufnehmen"
            setOnClickListener { shoot(manual = true) }
        }
        row.addView(shutter, LinearLayout.LayoutParams(dp(76), dp(76)))
        val done = pill("Fertig") { finishWith(true) }.apply { gravity = Gravity.CENTER }
        val doneBox = FrameLayout(this).apply { addView(done, FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER)) }
        row.addView(doneBox, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        bottom.addView(row, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        root.addView(bottom, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM))

        setContentView(root)
        window.statusBarColor = Color.BLACK
        window.navigationBarColor = Color.BLACK
        root.setOnApplyWindowInsetsListener { v, insets ->
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val b = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
                v.setPadding(b.left, b.top, b.right, b.bottom)
            } else {
                @Suppress("DEPRECATION")
                v.setPadding(insets.systemWindowInsetLeft, insets.systemWindowInsetTop, insets.systemWindowInsetRight, insets.systemWindowInsetBottom)
            }
            insets
        }
        updateCounter()
    }

    private fun startCamera() {
        val future = ProcessCameraProvider.getInstance(this)
        future.addListener({
            val provider = future.get()
            val ratio = ResolutionSelector.Builder().setAspectRatioStrategy(AspectRatioStrategy.RATIO_4_3_FALLBACK_AUTO_STRATEGY).build()
            val prev = Preview.Builder().setResolutionSelector(ratio).build().also { it.surfaceProvider = preview.surfaceProvider }
            val cap = ImageCapture.Builder()
                .setResolutionSelector(ratio)
                .setCaptureMode(ImageCapture.CAPTURE_MODE_MINIMIZE_LATENCY)
                .build()
            val ana = ImageAnalysis.Builder()
                .setResolutionSelector(ratio)
                .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                .build()
            ana.setAnalyzer(analysis) { img -> analyze(img) }
            try {
                provider.unbindAll()
                camera = provider.bindToLifecycle(this, CameraSelector.DEFAULT_BACK_CAMERA, prev, cap, ana)
                capture = cap
            } catch (e: Exception) {
                hint.text = "Kamera ließ sich nicht starten."
            }
        }, ContextCompat.getMainExecutor(this))
    }

    /** Helligkeit (Y-Ebene) verkleinert und aufrecht gedreht → Blatt suchen. */
    private fun analyze(img: ImageProxy) {
        try {
            val plane = img.planes[0]
            val buf = plane.buffer
            val rs = plane.rowStride
            val ps = plane.pixelStride
            val rot = img.imageInfo.rotationDegrees
            val step = maxOf(1, maxOf(img.width, img.height) / 200)
            val sw = img.width / step
            val sh = img.height / step
            val upright = rot == 90 || rot == 270
            val w = if (upright) sh else sw
            val h = if (upright) sw else sh
            val out = ByteArray(w * h)
            for (y in 0 until sh) {
                for (x in 0 until sw) {
                    val v = buf.get(y * step * rs + x * step * ps)
                    val (ux, uy) = when (rot) {
                        90 -> Pair(sh - 1 - y, x)
                        180 -> Pair(sw - 1 - x, sh - 1 - y)
                        270 -> Pair(y, sw - 1 - x)
                        else -> Pair(x, y)
                    }
                    out[uy * w + ux] = v
                }
            }
            val q = PaperDetector.detect(out, w, h)
            current = q
            runOnUiThread { onQuad(q, w.toFloat() / h) }
        } catch (_: Exception) {
        } finally {
            img.close()
        }
    }

    private fun onQuad(q: PaperDetector.Quad?, aspect: Float) {
        overlay.update(q, aspect)
        if (busy) return
        val now = System.currentTimeMillis()
        if (q == null) {
            missingFrames++
            if (missingFrames > 6) lastShot = null // Blatt weggenommen → nächstes darf ausgelöst werden
            last = null
            hint.text = if (pages.isEmpty()) "Blatt suchen … (dunkler Untergrund hilft)" else "Nächstes Blatt auflegen"
            return
        }
        missingFrames = 0
        val prev = last
        last = q
        if (prev == null || q.distance(prev) > 0.025f) stableSince = now
        val shot = lastShot
        if (shot != null && q.distance(shot) < 0.12f) {
            hint.text = "Aufgenommen ✓ – nächstes Blatt auflegen"
            return
        }
        lastShot = null
        if (!auto) {
            hint.text = "Blatt erkannt – zum Aufnehmen tippen"
            return
        }
        val held = now - stableSince
        if (held > 900) shoot(manual = false) else hint.text = "Ruhig halten …"
    }

    private fun shoot(manual: Boolean) {
        val cap = capture ?: return
        if (busy) return
        busy = true
        val quad = current
        overlay.performHapticFeedback(if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) HapticFeedbackConstants.CONFIRM else HapticFeedbackConstants.VIRTUAL_KEY)
        overlay.flash()
        hint.text = "Aufnehmen …"
        cap.takePicture(analysis, object : ImageCapture.OnImageCapturedCallback() {
            override fun onCaptureSuccess(image: ImageProxy) {
                val file = File(dir, "seite-${pages.size + 1}-${System.currentTimeMillis()}.jpg")
                try {
                    saveJpeg(image, file)
                    runOnUiThread {
                        pages.add(file to (quad?.toString() ?: ""))
                        lastShot = quad ?: lastShot
                        if (manual && quad == null) lastShot = null
                        updateCounter()
                        hint.text = "Seite ${pages.size} aufgenommen ✓"
                    }
                } catch (_: Exception) {
                    runOnUiThread { hint.text = "Aufnahme fehlgeschlagen – bitte noch einmal" }
                } finally {
                    image.close()
                    runOnUiThread { busy = false; stableSince = System.currentTimeMillis() }
                }
            }

            override fun onError(exception: ImageCaptureException) {
                runOnUiThread {
                    busy = false
                    hint.text = "Aufnahme fehlgeschlagen – bitte noch einmal"
                }
            }
        })
    }

    /** JPEG aufrecht drehen und auf höchstens 2400 px verkleinern. */
    private fun saveJpeg(image: ImageProxy, file: File) {
        val buf = image.planes[0].buffer
        val bytes = ByteArray(buf.remaining()).also { buf.get(it) }
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= 2400) sample *= 2
        val raw = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample }) ?: throw IllegalStateException("Foto unlesbar")
        val scale = minOf(1f, 2400f / maxOf(raw.width, raw.height))
        val m = Matrix().apply {
            postScale(scale, scale)
            postRotate(image.imageInfo.rotationDegrees.toFloat())
        }
        val bmp = Bitmap.createBitmap(raw, 0, 0, raw.width, raw.height, m, true)
        file.outputStream().use { bmp.compress(Bitmap.CompressFormat.JPEG, 90, it) }
        if (bmp !== raw) raw.recycle()
        bmp.recycle()
    }

    private fun updateCounter() {
        counter.text = when (pages.size) {
            0 -> ""
            1 -> "1 Seite"
            else -> "${pages.size} Seiten"
        }
    }

    private fun toggleAuto() {
        auto = !auto
        autoBtn.text = if (auto) "Auto an" else "Auto aus"
        stableSince = System.currentTimeMillis()
    }

    private fun toggleTorch() {
        val c = camera ?: return
        if (!c.cameraInfo.hasFlashUnit()) return
        torch = !torch
        c.cameraControl.enableTorch(torch)
        torchBtn.text = if (torch) "Licht an" else "Licht aus"
    }

    private fun finishWith(ok: Boolean) {
        if (ok && pages.isNotEmpty()) {
            setResult(RESULT_OK, Intent()
                .putExtra("files", pages.map { it.first.absolutePath }.toTypedArray())
                .putExtra("quads", pages.map { it.second }.toTypedArray()))
        } else {
            setResult(RESULT_CANCELED)
        }
        finish()
    }


    /** Zeichnet das erkannte Blatt über das Kamerabild. */
    private class Overlay(ctx: Context) : View(ctx) {
        private var quad: PaperDetector.Quad? = null
        private var aspect = 3f / 4f
        private var flashUntil = 0L
        private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = 4f * ctx.resources.displayMetrics.density
            color = 0xFF8B5CF6.toInt()
            strokeJoin = Paint.Join.ROUND
        }
        private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = 0x338B5CF6 }
        private val white = Paint().apply { color = Color.WHITE }

        fun update(q: PaperDetector.Quad?, a: Float) {
            quad = q
            aspect = a
            invalidate()
        }

        fun flash() {
            flashUntil = System.currentTimeMillis() + 120
            invalidate()
            postDelayed({ invalidate() }, 130)
        }

        override fun onDraw(canvas: Canvas) {
            val q = quad
            if (q != null) {
                // Gleiche Einpassung wie die Vorschau (FIT_CENTER)
                val vw = width.toFloat()
                val vh = height.toFloat()
                val dw: Float
                val dh: Float
                if (vw / vh > aspect) { dh = vh; dw = vh * aspect } else { dw = vw; dh = vw / aspect }
                val ox = (vw - dw) / 2
                val oy = (vh - dh) / 2
                val path = Path()
                for (i in 0 until 4) {
                    val x = ox + q.pts[i * 2] * dw
                    val y = oy + q.pts[i * 2 + 1] * dh
                    if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
                }
                path.close()
                canvas.drawPath(path, fill)
                canvas.drawPath(path, stroke)
            }
            if (System.currentTimeMillis() < flashUntil) {
                white.alpha = 160
                canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), white)
            }
        }
    }
}
