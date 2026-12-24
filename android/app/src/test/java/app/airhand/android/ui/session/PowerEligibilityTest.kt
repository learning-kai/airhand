package app.airhand.android.ui.session

import app.airhand.android.core.OsKind
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PowerEligibilityTest {
    private fun eligible(os: OsKind, paired: Boolean = true, live: Boolean = true,
                         monitor: Boolean = false, viewOnly: Boolean = false,
                         supportsPower: Boolean = true) =
        PowerEligibility.canSend(os, paired, live, monitor, viewOnly, supportsPower)

    @Test fun allowsOrdinaryPairedWindowsAndMacSessions() {
        listOf(OsKind.WINDOWS, OsKind.MAC).forEach { assertTrue(eligible(it)) }
    }

    @Test fun excludesUnpairedUnknownAndMobileHosts() {
        assertFalse(eligible(OsKind.WINDOWS, paired = false))
        listOf(OsKind.UNKNOWN, OsKind.ANDROID, OsKind.IOS, OsKind.LINUX).forEach { assertFalse(eligible(it)) }
        assertFalse(eligible(OsKind.MAC, supportsPower = false))
    }

    @Test fun excludesNonLiveMonitorAndViewOnlySessions() {
        assertFalse(eligible(OsKind.MAC, live = false))
        assertFalse(eligible(OsKind.LINUX))
        assertFalse(eligible(OsKind.WINDOWS, viewOnly = true))
    }
}
