package app.airhand.android.host

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TextInputFocusStateTest {
    @Test
    fun reportsOnlyFocusTransitionsAndCanReplayCurrentStateToANewListener() {
        val state = TextInputFocusState()

        assertEquals(false, state.update(false, force = true))
        assertNull(state.update(false))
        assertEquals(true, state.update(true))
        assertNull(state.update(true))
        assertEquals(false, state.update(false))
        assertEquals(false, state.update(false, force = true))
    }
}
