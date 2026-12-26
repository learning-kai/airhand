package app.airhand.android.ui.session

import org.junit.Assert.assertEquals
import org.junit.Test

class ScreenMarginsTest {
    @Test fun cornersAndCameraRotateTogether() {
        val landscape = ScreenMargins.fit(2436, 1120, ScreenMargins(left = 110), 140, 0)
        assertEquals(ScreenMargins(110, 42, 42, 42), landscape)
        val portrait = ScreenMargins.fit(1120, 2436, ScreenMargins(top = 110), 140, 0)
        assertEquals(ScreenMargins(42, 110, 42, 42), portrait)
        assertEquals(ScreenMargins(), ScreenMargins.fit(2560, 1600, ScreenMargins(), 0, 0))
        assertEquals(ScreenMargins(44, 44, 44, 44), ScreenMargins.fit(2436, 1120, ScreenMargins(), 0, 4))
    }
}
