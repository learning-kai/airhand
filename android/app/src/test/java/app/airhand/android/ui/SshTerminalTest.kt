package app.airhand.android.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SshTerminalTest {
    @Test
    fun classifiesTailscaleLanAndPublicHosts() {
        assertEquals("tailscale", classifySshNetwork("100.64.1.2"))
        assertEquals("tailscale", classifySshNetwork("100.120.55.9"))
        assertEquals("tailscale", classifySshNetwork("linux-box.tail9999.ts.net"))
        assertEquals("tailscale", classifySshNetwork("fd7a:115c:a1e0::1"))

        assertEquals("lan", classifySshNetwork("192.168.1.50"))
        assertEquals("lan", classifySshNetwork("10.0.0.12"))
        assertEquals("lan", classifySshNetwork("172.16.8.1"))
        assertEquals("lan", classifySshNetwork("dev.local"))

        assertEquals("public", classifySshNetwork("8.8.8.8"))
        assertEquals("public", classifySshNetwork("ssh.example.com"))
        assertEquals("public", classifySshNetwork("100.128.0.1"))
    }

    @Test
    fun parsesQuickSshTargetsWithOptionalUserAndPort() {
        assertEquals(Triple("root", "100.88.1.2", 22), parseQuickSshTarget("root@100.88.1.2"))
        assertEquals(Triple("ubuntu", "box.ts.net", 2222), parseQuickSshTarget("ssh ubuntu@box.ts.net:2222"))
        assertEquals(Triple("root", "192.168.1.10", 22), parseQuickSshTarget("192.168.1.10"))
        assertEquals(Triple("ops", "fd7a:115c:a1e0::1", 2200), parseQuickSshTarget("ops@[fd7a:115c:a1e0::1]:2200"))
        assertNull(parseQuickSshTarget("   "))
    }

    @Test
    fun webdavHostMetadataDoesNotContainSshCredentials() {
        val profile = SshHostProfile(
            name = "Production",
            host = "server.example",
            authType = "key",
            password = "primary-password-marker",
            privateKey = "primary-private-key-marker",
            passphrase = "primary-passphrase-marker",
            jump = SshJumpHost(
                host = "jump.example",
                username = "jump-user",
                password = "jump-password-marker",
                privateKey = "jump-private-key-marker",
                passphrase = "jump-passphrase-marker",
            ),
        )

        val metadata = SshCredentialVault.withoutCredentials(profile)
            .toJson(includeCredentials = false)
            .toString()

        assertTrue(metadata.contains("server.example"))
        assertTrue(metadata.contains("jump.example"))
        assertTrue(!metadata.contains("primary-password-marker"))
        assertTrue(!metadata.contains("primary-private-key-marker"))
        assertTrue(!metadata.contains("primary-passphrase-marker"))
        assertTrue(!metadata.contains("jump-password-marker"))
        assertTrue(!metadata.contains("jump-private-key-marker"))
        assertTrue(!metadata.contains("jump-passphrase-marker"))
    }

    @Test
    fun supportsFigFlagsFuzzySubsequencePipeChainAndFishGhost() {
        val flags = computeTerminalSuggestions("journalctl --", isWindows = false, history = emptyList(), pathQuery = null, remoteEntries = emptyList())
        assertTrue(flags.any { it.kind == TermSuggestKind.FLAG && it.label.contains("--no-pager") })

        val fuzzy = computeTerminalSuggestions("dk ps", isWindows = false, history = emptyList(), pathQuery = null, remoteEntries = emptyList())
        assertTrue(fuzzy.any { it.insertText == "docker ps -a" })

        val pipe = computeTerminalSuggestions("ps aux | gr", isWindows = false, history = emptyList(), pathQuery = null, remoteEntries = emptyList())
        assertTrue(pipe.any { it.insertText.startsWith("ps aux | grep") })

        val ts = computeTerminalSuggestions("tailscale st", isWindows = false, history = emptyList(), pathQuery = null, remoteEntries = emptyList())
        assertEquals("atus", computeInlineGhost("tailscale st", ts))
        assertNotNull(ts.firstOrNull())
    }
}
