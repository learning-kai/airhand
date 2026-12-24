package app.airhand.android.data

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Log
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONObject
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * 纯 JVM 可测的 AES-256-GCM 凭据加解密器。
 *
 * 每条密文都把 `code` 与对端端到端公钥 `hostKey` 写入 GCM AAD：
 * 一旦对端重装或被冒充导致 `hostKey` 变更，GCM 认证标签校验会自动失败，绝不向未知主机发送凭据。
 */
internal object UnlockVaultCrypto {
    private const val TRANSFORMATION = "AES/GCM/NoPadding"
    private const val IV_BYTES = 12
    private const val TAG_BITS = 128

    fun aad(code: String, hostKey: String): ByteArray =
        "airhand-unlock-v1:$code:${hostKey.lowercase()}".toByteArray(Charsets.UTF_8)

    fun encrypt(
        key: SecretKey,
        code: String,
        hostKey: String,
        secret: String,
        ivOverride: ByteArray? = null,
    ): ByteArray {
        require(code.isNotBlank() && hostKey.isNotBlank() && secret.isNotEmpty())
        val cipher = Cipher.getInstance(TRANSFORMATION)
        if (ivOverride != null) {
            require(ivOverride.size == IV_BYTES)
            cipher.init(Cipher.ENCRYPT_MODE, key, GCMParameterSpec(TAG_BITS, ivOverride))
        } else {
            // AndroidKeyStore 默认强制由 Keystore 自行生成随机 IV（传自定义 IV 会抛 InvalidAlgorithmParameterException）
            cipher.init(Cipher.ENCRYPT_MODE, key)
        }
        cipher.updateAAD(aad(code, hostKey))
        val iv = cipher.iv
        require(iv != null && iv.size == IV_BYTES) { "unexpected GCM IV length" }
        val ct = cipher.doFinal(secret.toByteArray(Charsets.UTF_8))
        return iv + ct
    }

    fun decrypt(key: SecretKey, code: String, hostKey: String, blob: ByteArray): String? {
        if (code.isBlank() || hostKey.isBlank() || blob.size <= IV_BYTES + TAG_BITS / 8) return null
        return runCatching {
            val iv = blob.copyOfRange(0, IV_BYTES)
            val ct = blob.copyOfRange(IV_BYTES, blob.size)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, iv))
            cipher.updateAAD(aad(code, hostKey))
            String(cipher.doFinal(ct), Charsets.UTF_8)
        }.getOrNull()
    }

    fun toHex(bytes: ByteArray): String = buildString(bytes.size * 2) {
        for (b in bytes) {
            val v = b.toInt() and 0xff
            append(HEX[v ushr 4])
            append(HEX[v and 0x0f])
        }
    }

    fun fromHex(hex: String): ByteArray? {
        if (hex.isEmpty() || hex.length % 2 != 0) return null
        val out = ByteArray(hex.length / 2)
        for (i in out.indices) {
            val hi = Character.digit(hex[i * 2], 16)
            val lo = Character.digit(hex[i * 2 + 1], 16)
            if (hi < 0 || lo < 0) return null
            out[i] = ((hi shl 4) or lo).toByte()
        }
        return out
    }

    private val HEX = "0123456789abcdef".toCharArray()
}

/**
 * Windows 锁屏 PIN / 登录密码的本地加密保险箱。
 *
 * - 密钥托管在硬件级 `AndroidKeyStore`（AES-256-GCM），应用自身也拿不到原始密钥材料；
 * - 密文存放在 `filesDir/unlock_vault.json`（清单已关闭备份与设备迁移），不写入 `devices.json`；
 * - 每条密文用 GCM AAD 绑定设备控制码与 `hostKey`；对端公钥变化时自动失效。
 */
class UnlockVault(
    private val context: Context,
    private val accountScoped: Boolean = false,
    initialUserId: String? = null,
) {
    private val legacyFile = File(context.filesDir, "unlock_vault.json")
    @Volatile private var accountId = initialUserId
    private var file = scopedAccountFile(context, "unlock_vault.json", accountScoped, accountId)

    @Synchronized
    fun switchAccount(userId: String?) {
        if (!accountScoped || userId == accountId) return
        val nextFile = scopedAccountFile(context, "unlock_vault.json", true, userId)
        if (userId != null) {
            migrateLegacyAccountFileOnce(context, legacyFile, nextFile, "unlock-vault-account-migration-v1")
        }
        accountId = userId
        file = nextFile
    }
    private val _revision = MutableStateFlow(0)
    val revision: StateFlow<Int> = _revision.asStateFlow()

    private fun readMap(): JSONObject =
        JsonFile.read(file)?.let { runCatching { JSONObject(it) }.getOrNull() } ?: JSONObject()

    private fun writeMap(map: JSONObject) {
        JsonFile.write(file, map.toString())
        _revision.value++
    }

    private fun getOrCreateKey(): SecretKey? = runCatching {
        val ks = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }
        (ks.getKey(KEY_ALIAS, null) as? SecretKey) ?: run {
            val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE_PROVIDER)
            val spec = KeyGenParameterSpec.Builder(
                KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
            gen.init(spec)
            gen.generateKey()
        }
    }.onFailure {
        Log.w(TAG, "AndroidKeyStore unavailable for unlock vault: ${it.javaClass.simpleName}")
    }.getOrNull()

    /** 加密并保存某台 Windows 设备的 PIN / 登录密码（绑定 `hostKey`）。 */
    @Synchronized
    fun save(code: String, hostKey: String, secret: String): Boolean {
        if (code.isBlank() || hostKey.isBlank() || secret.isEmpty() || secret.toByteArray(Charsets.UTF_8).size > MAX_SECRET_BYTES) {
            return false
        }
        val key = getOrCreateKey() ?: return false
        return runCatching {
            val blob = UnlockVaultCrypto.encrypt(key, code, hostKey, secret)
            val map = readMap()
            map.put(code, UnlockVaultCrypto.toHex(blob))
            writeMap(map)
            true
        }.onFailure {
            Log.w(TAG, "failed to encrypt unlock credential: ${it.javaClass.simpleName}")
        }.getOrDefault(false)
    }

    /** 读取并验证某台 Windows 设备的 PIN / 登录密码；`hostKey` 不匹配或损坏时返回 null。 */
    @Synchronized
    fun load(code: String, hostKey: String): String? {
        if (code.isBlank() || hostKey.isBlank()) return null
        val hex = readMap().optString(code, "")
        if (hex.isEmpty()) return null
        val blob = UnlockVaultCrypto.fromHex(hex) ?: return null
        val key = getOrCreateKey() ?: return null
        return UnlockVaultCrypto.decrypt(key, code, hostKey, blob)
    }

    /** 是否已为该设备保存且与当前 `hostKey` 匹配的凭据。 */
    @Synchronized
    fun hasCredential(code: String, hostKey: String?): Boolean {
        if (hostKey.isNullOrBlank()) return false
        return load(code, hostKey) != null
    }

    /** 仅检查是否存在条目（用于未连上时列表展示）。 */
    @Synchronized
    fun hasEntry(code: String): Boolean = readMap().optString(code, "").isNotEmpty()

    @Synchronized
    fun remove(code: String) {
        val map = readMap()
        if (map.has(code)) {
            map.remove(code)
            writeMap(map)
        }
    }

    @Synchronized
    fun clear() {
        if (file.exists()) {
            file.delete()
        }
        _revision.value++
    }

    companion object {
        private const val TAG = "airhand"
        private const val KEYSTORE_PROVIDER = "AndroidKeyStore"
        private const val KEY_ALIAS = "airhand_win_unlock_v1"
        const val MAX_SECRET_BYTES = 256
    }
}
