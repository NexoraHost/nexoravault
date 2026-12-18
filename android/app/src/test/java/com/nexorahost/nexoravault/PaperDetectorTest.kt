package com.nexorahost.nexoravault

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class PaperDetectorTest {
    /** Dunkler Tisch mit hellem, leicht gedrehtem Blatt (Ecken bekannt). */
    private fun image(w: Int, h: Int, corners: FloatArray, paper: Int = 220, table: Int = 60): ByteArray {
        val out = ByteArray(w * h)
        fun inside(x: Float, y: Float): Boolean {
            var sign = 0
            for (i in 0 until 4) {
                val ax = corners[i * 2] * w; val ay = corners[i * 2 + 1] * h
                val bx = corners[(i + 1) % 4 * 2] * w; val by = corners[(i + 1) % 4 * 2 + 1] * h
                val c = (bx - ax) * (y - ay) - (by - ay) * (x - ax)
                val s = if (c > 0) 1 else -1
                if (sign == 0) sign = s else if (s != sign) return false
            }
            return true
        }
        for (y in 0 until h) for (x in 0 until w) out[y * w + x] = (if (inside(x + 0.5f, y + 0.5f)) paper else table + (x * 7 + y * 3) % 15).toByte()
        return out
    }

    @Test
    fun findsTiltedSheet() {
        val c = floatArrayOf(0.22f, 0.12f, 0.80f, 0.18f, 0.74f, 0.88f, 0.15f, 0.82f)
        val q = PaperDetector.detect(image(150, 200, c), 150, 200)
        assertNotNull(q)
        for (i in 0 until 8) assertEquals("Koordinate $i", c[i], q!!.pts[i], 0.02f)
    }

    @Test
    fun noSheetOnPlainTable() {
        assertNull(PaperDetector.detect(ByteArray(150 * 200) { 90 }, 150, 200))
    }

    @Test
    fun stability() {
        val c = floatArrayOf(0.2f, 0.1f, 0.8f, 0.1f, 0.8f, 0.9f, 0.2f, 0.9f)
        val a = PaperDetector.detect(image(150, 200, c), 150, 200)!!
        val b = PaperDetector.detect(image(150, 200, c.map { it + 0.005f }.toFloatArray()), 150, 200)!!
        assert(a.distance(b) < 0.025f)
        assert(a.area() in 0.4f..0.55f)
    }
}
