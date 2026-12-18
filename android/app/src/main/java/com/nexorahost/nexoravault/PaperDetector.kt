package com.nexorahost.nexoravault

import kotlin.math.abs
import kotlin.math.hypot

/**
 * Findet ein Blatt Papier in einem Graustufenbild (Helligkeit 0–255, Zeile für Zeile).
 * Gleiches Verfahren wie im Browser-Scanner: Papier ist heller als der Untergrund →
 * Otsu-Schwelle, größte zusammenhängende helle Fläche, ihre vier äußersten Punkte.
 * Ergebnis: Ecken in Bildkoordinaten (oben links, oben rechts, unten rechts, unten links), 0..1.
 */
object PaperDetector {
    class Quad(val pts: FloatArray) {
        /** Größte Verschiebung einer Ecke gegenüber `o` (Anteil der Bildgröße). */
        fun distance(o: Quad): Float {
            var m = 0f
            for (i in 0 until 4) m = maxOf(m, hypot(pts[i * 2] - o.pts[i * 2], pts[i * 2 + 1] - o.pts[i * 2 + 1]))
            return m
        }

        /** Fläche als Anteil des Bildes. */
        fun area(): Float {
            var a = 0f
            for (i in 0 until 4) {
                val j = (i + 1) % 4
                a += pts[i * 2] * pts[j * 2 + 1] - pts[j * 2] * pts[i * 2 + 1]
            }
            return abs(a) / 2
        }

        override fun toString() = pts.joinToString(",") { "%.4f".format(java.util.Locale.ROOT, it) }
    }

    fun detect(lum: ByteArray, w: Int, h: Int): Quad? {
        val n = w * h
        if (n < 64) return null
        val hist = IntArray(256)
        for (i in 0 until n) hist[lum[i].toInt() and 0xff]++
        // Otsu-Schwelle
        var sum = 0.0
        for (t in 0 until 256) sum += t.toDouble() * hist[t]
        var sumB = 0.0
        var wB = 0
        var best = 0.0
        var thr = 128
        for (t in 0 until 256) {
            wB += hist[t]
            if (wB == 0) continue
            val wF = n - wB
            if (wF == 0) break
            sumB += t.toDouble() * hist[t]
            val mB = sumB / wB
            val mF = (sum - sumB) / wF
            val between = wB.toDouble() * wF * (mB - mF) * (mB - mF)
            if (between > best) {
                best = between
                thr = t
            }
        }
        // Zu wenig Kontrast: kein Blatt erkennbar (z. B. weißes Blatt auf weißem Tisch)
        val mean = sum / n
        if (best / n / n < 120.0 || mean < 15) return null

        // Größte zusammenhängende helle Fläche (4er-Nachbarschaft)
        val label = IntArray(n)
        val stack = IntArray(n)
        var next = 0
        var bestLabel = 0
        var bestSize = 0
        for (i in 0 until n) {
            if ((lum[i].toInt() and 0xff) <= thr || label[i] != 0) continue
            next++
            var sp = 0
            var size = 0
            stack[sp++] = i
            label[i] = next
            while (sp > 0) {
                val p = stack[--sp]
                size++
                val x = p % w
                val y = p / w
                if (x > 0) sp = push(lum, label, stack, sp, p - 1, thr, next)
                if (x < w - 1) sp = push(lum, label, stack, sp, p + 1, thr, next)
                if (y > 0) sp = push(lum, label, stack, sp, p - w, thr, next)
                if (y < h - 1) sp = push(lum, label, stack, sp, p + w, thr, next)
            }
            if (size > bestSize) {
                bestSize = size
                bestLabel = next
            }
        }
        if (bestSize < n * 0.12 || bestSize > n * 0.97) return null
        var tl = 0; var tr = 0; var br = 0; var bl = 0
        var vTl = Int.MAX_VALUE; var vBr = Int.MIN_VALUE; var vTr = Int.MIN_VALUE; var vBl = Int.MAX_VALUE
        for (i in 0 until n) {
            if (label[i] != bestLabel) continue
            val x = i % w
            val y = i / w
            if (x + y < vTl) { vTl = x + y; tl = i }
            if (x + y > vBr) { vBr = x + y; br = i }
            if (x - y > vTr) { vTr = x - y; tr = i }
            if (x - y < vBl) { vBl = x - y; bl = i }
        }
        val pts = FloatArray(8)
        listOf(tl, tr, br, bl).forEachIndexed { k, i ->
            pts[k * 2] = ((i % w) + 0.5f) / w
            pts[k * 2 + 1] = ((i / w) + 0.5f) / h
        }
        val q = Quad(pts)
        // Ein echtes Blatt ist ein Viereck mit ordentlicher Fläche
        return if (q.area() < 0.1f) null else q
    }

    private fun push(lum: ByteArray, label: IntArray, stack: IntArray, sp: Int, q: Int, thr: Int, id: Int): Int {
        if ((lum[q].toInt() and 0xff) > thr && label[q] == 0) {
            label[q] = id
            stack[sp] = q
            return sp + 1
        }
        return sp
    }
}
