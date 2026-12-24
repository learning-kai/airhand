package app.airhand.android.data

import app.airhand.android.BuildConfig
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.charset.StandardCharsets

class ShareConfigTest {
    @Test
    fun legacyVirtualMousePreferenceFallsBackToAutomaticGestures() {
        assertEquals(TouchMode.AUTO, Settings.parse(JSONObject().put("touchMode", "virtual_mouse")).touchMode)
    }

    @Test
    fun keyboardPreferenceSurvivesDisablingAndOlderConfigurations() {
        for (enabled in listOf(true, false)) {
            val legacy = Settings.parse(JSONObject().put("autoShowKeyboard", enabled))
            assertEquals(enabled, legacy.autoShowKeyboard)
            assertFalse(legacy.autoUseVirtualKeyboard)
            val saved = Settings.parse(legacy.copy(autoUseVirtualKeyboard = true).toJson())
            assertEquals(enabled, saved.autoShowKeyboard)
            assertTrue(saved.autoUseVirtualKeyboard)
            val oldPrefs = ShareConfig.SharedPrefs(autoShowKeyboard = !enabled)
            val restored = ShareConfig.applyTo(saved, ShareConfig.Payload(emptyList(), null, oldPrefs))
            assertEquals(!enabled, restored.autoShowKeyboard)
            assertTrue(restored.autoUseVirtualKeyboard)
        }
    }

    @Test
    fun exportNeverLeaksSecretsAndRoundTripsCleanly() {
        val fp = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        val sensitive = Settings(
            server = "Relay.Example.com:4433",
            fingerprint = fp,
            trustedServer = "old.example.com:4433",
            trustedFp = fp,
            deviceName = "MySecretPhone",
            identity = "deadbeef".repeat(8),
            webdavUrl = "https://dav.private.internal/sync",
            webdavUser = "admin_secret",
            webdavPassword = "super_secret_password_123",
            preset = "hd",
            audio = false,
            autoUseVirtualKeyboard = true,
            floatingHandleAutoHide = true,
            tabletAutoPip = true,
            trackpadSensitivity = 135,
        )
        val token = ShareConfig.exportFrom(sensitive)
        assertTrue(token.startsWith(ShareConfig.PREFIX))
        val rawJson = String(
            requireNotNull(ShareConfig.decodeBase64Url(token.removePrefix(ShareConfig.PREFIX))),
            StandardCharsets.UTF_8,
        )
        assertFalse(rawJson.contains("deadbeef"))
        assertFalse(rawJson.contains("super_secret_password_123"))
        assertFalse(rawJson.contains("admin_secret"))
        assertFalse(rawJson.contains("dav.private.internal"))
        assertFalse(rawJson.contains("MySecretPhone"))
        if (BuildConfig.LOCK_SERVERS) {
            assertFalse(rawJson.contains("relay.example.com:4433"))
        }

        // Import onto a friend's device preserves friend's own identity & WebDAV
        val friend = Settings(
            identity = "11223344".repeat(8),
            webdavPassword = "friend_password",
            deviceName = "FriendTablet",
        )
        val decoded = ShareConfig.decode("  ${token.take(24)}\n${token.drop(24)}  ")
        assertTrue(decoded is ShareConfig.Result.Ok)
        val merged = ShareConfig.applyTo(friend, (decoded as ShareConfig.Result.Ok).payload)
        if (BuildConfig.LOCK_SERVERS) {
            assertEquals(friend.server, merged.server)
            assertEquals(friend.fingerprint, merged.fingerprint)
        } else {
            assertEquals("relay.example.com:4433", merged.server)
            assertEquals(fp, merged.fingerprint)
        }
        assertEquals("hd", merged.preset)
        assertEquals(false, merged.audio)
        assertTrue(merged.autoUseVirtualKeyboard)
        assertEquals(135, merged.trackpadSensitivity)
        // Friend's private state untouched
        assertEquals("11223344".repeat(8), merged.identity)
        assertEquals("friend_password", merged.webdavPassword)
        assertEquals("FriendTablet", merged.deviceName)
    }

    @Test
    fun rejectsCorruptedAndUnsupportedPayloads() {
        assertTrue(ShareConfig.decode("") is ShareConfig.Result.Err)
        assertTrue(ShareConfig.decode("https://evil.com") is ShareConfig.Result.Err)
        assertTrue(ShareConfig.decode("${ShareConfig.PREFIX}!!!invalid!!!") is ShareConfig.Result.Err)
        val v99 = ShareConfig.PREFIX + ShareConfig.encodeBase64Url(
            """{"v":99}""".toByteArray(StandardCharsets.UTF_8),
        )
        assertTrue(ShareConfig.decode(v99) is ShareConfig.Result.Err)
    }
}
