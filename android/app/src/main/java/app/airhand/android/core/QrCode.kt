package app.airhand.android.core

import android.graphics.Bitmap
import android.graphics.Color
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.WriterException
import com.google.zxing.qrcode.QRCodeWriter
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel

/** Use the same QR implementation as the in-app scanner. The bitmap adds the quiet zone. */
object QrCode {
    fun encodeMatrix(text: String): Array<BooleanArray> {
        if (text.isEmpty() || text.length > 2953 || text.toByteArray().size > 2953) return emptyArray()
        val hints = mutableMapOf<EncodeHintType, Any>(EncodeHintType.MARGIN to 0)
        if (text.any { it.code > 127 }) hints[EncodeHintType.CHARACTER_SET] = "UTF-8"
        for (level in listOf(ErrorCorrectionLevel.M, ErrorCorrectionLevel.L)) {
            hints[EncodeHintType.ERROR_CORRECTION] = level
            val matrix = try {
                QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, 0, 0, hints)
            } catch (_: WriterException) {
                continue
            }
            return Array(matrix.height) { y -> BooleanArray(matrix.width) { x -> matrix[x, y] } }
        }
        return emptyArray()
    }

    /** 渲染为清晰锐利（无锯齿模糊）的 ARGB_8888 位图。 */
    fun toBitmap(text: String, pixelSize: Int = 512, quietZone: Int = 4): Bitmap? {
        val mat = encodeMatrix(text)
        if (mat.isEmpty()) return null
        val n = mat.size
        val total = n + quietZone * 2
        val scale = maxOf(1, pixelSize / total)
        val dim = total * scale
        val pixels = IntArray(dim * dim) { Color.WHITE }
        val darkColor = Color.rgb(15, 23, 42)
        for (r in 0 until n) {
            for (c in 0 until n) {
                if (!mat[r][c]) continue
                val y0 = (r + quietZone) * scale
                val x0 = (c + quietZone) * scale
                for (dy in 0 until scale) {
                    val rowOff = (y0 + dy) * dim + x0
                    for (dx in 0 until scale) {
                        pixels[rowOff + dx] = darkColor
                    }
                }
            }
        }
        return Bitmap.createBitmap(pixels, dim, dim, Bitmap.Config.ARGB_8888)
    }
}
