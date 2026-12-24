package app.airhand.android.controller

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RelayTokenPolicyTest {
    private val defaultServer = "relay.example:4433"
    private val fingerprint = "ab".repeat(32)

    @Test
    fun pinnedBuildRelayUsesCurrentAccountTokenAndClearsAfterLogout() {
        var token: String? = "access-token"
        assertEquals(
            "access-token",
            firstPartyRelayToken(
                server = defaultServer,
                fingerprint = fingerprint.chunked(2).joinToString(":"),
                defaultServer = defaultServer,
                defaultFingerprint = fingerprint.uppercase(),
                authenticationEnabled = true,
                currentAccountToken = { token },
            ),
        )

        token = null
        assertNull(
            firstPartyRelayToken(
                server = defaultServer,
                fingerprint = fingerprint,
                defaultServer = defaultServer,
                defaultFingerprint = fingerprint,
                authenticationEnabled = true,
                currentAccountToken = { token },
            ),
        )
    }

    @Test
    fun customRelaysUnpinnedRelaysAndPublicBuildNeverReadTheToken() {
        var reads = 0
        val token = { reads++; "access-token" }
        val results = listOf(
            firstPartyRelayToken("custom.example:4433", fingerprint, defaultServer, fingerprint, true, token),
            firstPartyRelayToken(defaultServer, "", defaultServer, fingerprint, true, token),
            firstPartyRelayToken(defaultServer, fingerprint, defaultServer, "", true, token),
            firstPartyRelayToken(defaultServer, fingerprint, defaultServer, fingerprint, false, token),
        )
        assertEquals(listOf(null, null, null, null), results)
        assertEquals(0, reads)
    }
}
