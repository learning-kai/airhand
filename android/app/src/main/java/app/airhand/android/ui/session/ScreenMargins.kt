package app.airhand.android.ui.session

import kotlin.math.ceil

/** Insets in RemoteView pixels. The remote pointer and SurfaceView share these bounds. */
internal data class ScreenMargins(val left: Int = 0, val top: Int = 0, val right: Int = 0, val bottom: Int = 0) {
    companion object {
        fun fit(width: Int, height: Int, cutout: ScreenMargins, radius: Int, extraPercent: Int): ScreenMargins {
            val short = minOf(width, height).coerceAtLeast(0)
            // A square inset of r * (1 - 1/sqrt(2)) clears a quarter circle.
            val corner = ceil(radius * 0.293).toInt()
            val extra = short * extraPercent / 100
            fun edge(obstruction: Int) = (maxOf(corner, obstruction) + extra).coerceIn(0, short / 4)
            return ScreenMargins(edge(cutout.left), edge(cutout.top), edge(cutout.right), edge(cutout.bottom))
        }
    }
}
