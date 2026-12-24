package app.airhand.android.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class WebDavSyncTest {
    @Test
    fun partialRestoreKeepsPendingFieldsAbsentFromTheBackup() {
        val before = Settings(themeMode = ThemeMode.LIGHT, enableClipboardSync = false)
        val changed = WebDavSync.trackSettingsEdits(before, before.copy(themeMode = ThemeMode.DARK, enableClipboardSync = true))
        val devices = JSONObject("""{"profiles":{"phone":{"devices":[]}}}""")
        val restored = WebDavSync.applySettingsFromDoc(changed, devices, WebDavSync.Selection(), restore = true)
        assertEquals(changed.pendingSettings, restored.pendingSettings)
        devices.put("preferences", JSONObject("""{"shared":{"themeMode":"light"}}"""))
        val partial = WebDavSync.applySettingsFromDoc(changed, devices, WebDavSync.Selection(), restore = true)
        assertEquals(ThemeMode.LIGHT, partial.themeMode)
        assertTrue(partial.enableClipboardSync)
        assertEquals(setOf("shared.autoClipboardSync", "android.enableClipboardSync"), partial.pendingSettings)
        assertEquals(changed, WebDavSync.acknowledgeSettings(changed, changed.copy(webdavSyncSettings = false), true))
    }

    @Test
    fun pendingEditsSurviveRestartAndAnOlderAcknowledgement() {
        val before = Settings(themeMode = ThemeMode.LIGHT, enableClipboardSync = true)
        val edited = WebDavSync.trackSettingsEdits(before, before.copy(enableClipboardSync = false))
        val restarted = Settings.parse(JSONObject(edited.toJson().toString()))
        assertEquals(setOf("shared.autoClipboardSync", "android.enableClipboardSync"), restarted.pendingSettings)
        assertEquals(edited.settingsRevision, restarted.settingsRevision)
        val remote = JSONObject("""{
            "profiles": {"phone":{"updatedAt":999999999,"android":{"themeMode":"light"}}},
            "preferences": {"shared":{"themeMode":"dark","autoClipboardSync":true,"autoKeyboard":"virtual"},
                "android":{"themeMode":"light","enableClipboardSync":true,"autoShowKeyboard":false}}
        }""")
        val merged = WebDavSync.applySettingsFromDoc(restarted, remote, WebDavSync.Selection(), restarted.pendingSettings)
        assertFalse(merged.enableClipboardSync)
        assertEquals(ThemeMode.DARK, merged.themeMode)
        assertTrue(merged.autoShowKeyboard)
        assertTrue(merged.autoUseVirtualKeyboard)
        val newer = WebDavSync.trackSettingsEdits(merged, merged.copy(enableClipboardSync = true))
        assertEquals(newer, WebDavSync.acknowledgeSettings(newer, edited, true))
        assertEquals(merged, WebDavSync.acknowledgeSettings(merged, edited, false))
        assertTrue(WebDavSync.acknowledgeSettings(merged, edited, true).pendingSettings.isEmpty())
    }

    @Test
    fun disabledScopesPreserveOldDataAndExcludeNewAddresses() {
        val disabled = Settings(webdavSyncDevices = false, webdavSyncSettings = false)
        val previous = JSONObject("""{"hostCode":"123456","shared":{"themeMode":"dark"},"directAddrs":["192.0.2.1"]}""")
        val local = JSONObject("""{"hostCode":"999999","devices":[{}],"shared":{"themeMode":"light"},
            "sshHosts":[{}],"directAddrs":["192.0.2.2"],"android":{},"tailscalePeers":[{}],"server":{}}""")
        WebDavSync.prepareAccountUpload(local, previous, disabled, backup = true)
        assertEquals("123456", local.getString("hostCode"))
        assertEquals("192.0.2.1", local.getJSONArray("directAddrs").getString(0))
        assertEquals("dark", local.getJSONObject("shared").getString("themeMode"))
        assertEquals(0, local.getJSONArray("changedSettings").length())
        for (key in listOf("devices", "sshHosts", "server", "tailscalePeers", "android")) assertFalse(local.has(key))
        WebDavSync.prepareAccountUpload(local, null, disabled, backup = false)
        assertFalse(local.has("directAddrs"))
        assertFalse(local.has("hostCode"))
        assertFalse(local.has("shared"))
    }

    @Test
    fun legacyDesktopPreferencesOverrideAnOlderAndroidAlias() {
        val doc = JSONObject("""{
            "latestProfileId":"pc",
            "profiles": {
                "phone":{"android":{"themeMode":"light","enableClipboardSync":true}},
                "pc":{"desktop":{"themeMode":"dark","autoKeyboard":"system"},"shared":{"autoClipboardSync":false}}
            }
        }""")
        val result = WebDavSync.applySettingsFromDoc(Settings(), doc, WebDavSync.Selection())
        assertEquals(ThemeMode.DARK, result.themeMode)
        assertFalse(result.enableClipboardSync)
        assertTrue(result.autoShowKeyboard)
        assertFalse(result.autoUseVirtualKeyboard)
    }

    @Test
    fun remoteFileUrlJoinsBaseAndFilename() {
        assertEquals(
            "https://dav.example.com/dav/Airhand/airhand-sync.json",
            WebDavSync.remoteFileUrl("https://dav.example.com/dav/Airhand", "airhand-sync.json"),
        )
        assertEquals(
            "https://dav.example.com/dav/custom.json",
            WebDavSync.remoteFileUrl("https://dav.example.com/dav/custom.json", "airhand-sync.json"),
        )
    }

    @Test
    fun selectiveProfileReuseExcludesSelfAndIncludesPeerHost() {
        // A(Windows, 111111) 有 [B=222222, C=333333]；B(Android, 222222) 有 [A=111111, C=333333]。
        // C(Android, 333333) 选择仅同步 B 的连接列表时：自动排除自己 333333，并获得 A(111111) 和 B(222222)。
        val doc = JSONObject().put(
            "profiles",
            JSONObject()
                .put(
                    "android-b",
                    WebDavSync.buildLocalProfile(
                        profileId = "android-b",
                        deviceName = "Tab-B",
                        hostCode = "222222",
                        s = Settings(audio = false, muteHostAudio = true, autoShowKeyboard = false, autoUseVirtualKeyboard = true),
                        localDevices = listOf(
                            SavedDevice(code = "111111", hostName = "PC-A", lastUsed = 2000L),
                            SavedDevice(code = "333333", hostName = "Phone-C", lastUsed = 1900L),
                        ),
                        deletedDevices = emptyMap(),
                        nowMs = 3000L,
                    ),
                ),
        )

        val picked = WebDavSync.selectDevices(
            doc = doc,
            sourceProfile = "android-b",
            selfProfileId = "android-c",
            selfHostCode = "333333",
            localDevices = emptyList(),
            localDeleted = emptyMap(),
            mergeWithLocal = false,
            nowMs = 4000L,
        )
        val codes = picked.map { it.code }.toSet()
        assertEquals(setOf("111111", "222222"), codes)
        assertFalse("333333" in codes)

        // 仅同步设置、不改服务器时，服务器保持不变，设置从 B 复用
        val cur = Settings(server = "local.example.com:4433", audio = true, muteHostAudio = false, autoShowKeyboard = true)
        val updated = WebDavSync.applySettingsFromDoc(
            cur,
            doc,
            WebDavSync.Selection(sourceProfile = "android-b", syncDevices = false, syncServer = false, syncSettings = true),
        )
        assertEquals("local.example.com:4433", updated.server)
        assertFalse(updated.audio)
        assertTrue(updated.muteHostAudio)
        assertFalse(updated.autoShowKeyboard)
        assertTrue(updated.autoUseVirtualKeyboard)
    }

    @Test
    fun backupSnapshotNamingAndListingSortNewestFirst() {
        assertEquals("19700101-000000-000", WebDavSync.formatUtcCompact(0L))
        assertEquals("20241205-143435-123", WebDavSync.formatUtcCompact(1_733_409_275_123L))
        assertEquals(
            "airhand-sync.bak-19700101-000000-000.json",
            WebDavSync.backupSnapshotFilename("https://dav.example.com/dav/airhand-sync.json", 0L),
        )
        assertEquals(
            "https://dav.example.com/dav/airhand-sync.bak-19700101-000000-000.json",
            WebDavSync.siblingFileUrl(
                "https://dav.example.com/dav/airhand-sync.json",
                "airhand-sync.bak-19700101-000000-000.json",
            ),
        )
        val doc = JSONObject().put(
            "backups",
            org.json.JSONArray()
                .put(WebDavSync.BackupEntry("old.json", 1000L, "PC-A", "windows", 2).toJson())
                .put(WebDavSync.BackupEntry("new.json", 2000L, "Tab-B", "android", 2).toJson())
                .put(WebDavSync.BackupEntry("new.json", 2000L, "Tab-B", "android", 2).toJson()),
        )
        val list = WebDavSync.listBackups(doc)
        assertEquals(2, list.size)
        assertEquals("new.json", list[0].fileName)
        assertEquals("old.json", list[1].fileName)
    }

    @Test
    fun mergeSyncDoesNotRevertLocalSettingsFromStaleSelfProfile() {
        val doc = JSONObject()
            .put("latestProfileId", "android-self")
            .put(
                "profiles",
                JSONObject()
                    .put(
                        "android-self",
                        WebDavSync.buildLocalProfile(
                            profileId = "android-self",
                            deviceName = "MyPhone",
                            hostCode = "333333",
                            s = Settings(autoRotate = true),
                            localDevices = emptyList(),
                            deletedDevices = emptyMap(),
                            nowMs = 5000L,
                        ),
                    ),
            )
        // 云端最新档案仍是本机自己的旧快照时，合并同步不能把本机刚关闭的 autoRotate 覆盖回 true
        assertFalse(
            WebDavSync.shouldPullRemoteSettingsOnMerge(
                doc = doc,
                selection = WebDavSync.Selection(sourceProfile = WebDavSync.SOURCE_ALL),
                selfProfileId = "android-self",
                localLastSyncAt = 5000L,
            ),
        )
        // 若另一台设备在本地上次同步之后推送了更新的档案，才允许拉取覆盖
        doc.getJSONObject("profiles").put(
            "android-peer",
            WebDavSync.buildLocalProfile(
                profileId = "android-peer",
                deviceName = "OtherTab",
                hostCode = "222222",
                s = Settings(autoRotate = false),
                localDevices = emptyList(),
                deletedDevices = emptyMap(),
                nowMs = 6000L,
            ),
        )
        doc.put("latestProfileId", "android-peer")
        assertTrue(
            WebDavSync.shouldPullRemoteSettingsOnMerge(
                doc = doc,
                selection = WebDavSync.Selection(sourceProfile = WebDavSync.SOURCE_ALL),
                selfProfileId = "android-self",
                localLastSyncAt = 5000L,
            ),
        )
        assertFalse(
            WebDavSync.shouldPullRemoteSettingsOnMerge(
                doc = doc,
                selection = WebDavSync.Selection(sourceProfile = WebDavSync.SOURCE_ALL),
                selfProfileId = "android-self",
                localLastSyncAt = 7000L,
            ),
        )
    }

    @Test
    fun syncExcludesSelfUsingCloudSelfProfileHostCodeEvenWhenLiveCodeIsNull() {
        val doc = JSONObject().put(
            "profiles",
            JSONObject()
                .put(
                    "android-self",
                    WebDavSync.buildLocalProfile(
                        profileId = "android-self",
                        deviceName = "MyPhone",
                        hostCode = "333333",
                        s = Settings(),
                        localDevices = listOf(
                            SavedDevice(code = "333333", hostName = "MyPhone", lastUsed = 4000L),
                            SavedDevice(code = "111111", hostName = "WinPC", lastUsed = 3000L),
                        ),
                        deletedDevices = emptyMap(),
                        nowMs = 5000L,
                    ),
                )
                .put(
                    "win-pc",
                    WebDavSync.buildLocalProfile(
                        profileId = "win-pc",
                        deviceName = "WinPC",
                        hostCode = "111111",
                        s = Settings(),
                        localDevices = listOf(
                            SavedDevice(code = "333333", hostName = "MyPhone", lastUsed = 4500L),
                        ),
                        deletedDevices = emptyMap(),
                        nowMs = 5500L,
                    ),
                ),
        )
        // buildLocalProfile must strip self host code from its own uploaded device list
        val selfArr = doc.getJSONObject("profiles").getJSONObject("android-self").getJSONArray("devices")
        assertEquals(1, selfArr.length())
        assertEquals("111111", selfArr.getJSONObject(0).getString("code"))

        // Even when live selfHostCode is null (host not running), selectDevices excludes 333333 via selfProfileId's hostCode
        val picked = WebDavSync.selectDevices(
            doc = doc,
            sourceProfile = WebDavSync.SOURCE_ALL,
            selfProfileId = "android-self",
            selfHostCode = null,
            localDevices = listOf(SavedDevice(code = "333333", hostName = "StaleSelf", lastUsed = 4000L)),
            localDeleted = emptyMap(),
            mergeWithLocal = true,
            nowMs = 6000L,
        )
        assertEquals(setOf("111111"), picked.map { it.code }.toSet())
    }
}
