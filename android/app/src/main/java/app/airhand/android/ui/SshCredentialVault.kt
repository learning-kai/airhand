package app.airhand.android.ui

import android.content.SharedPreferences
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import org.json.JSONObject
import java.security.KeyStore
import java.security.MessageDigest
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

internal object SshCredentialVault {
    private const val KEY_ALIAS = "airhand.ssh.credentials.v1"
    private const val STORE_PREFIX = "ssh_credential_"
    private const val ANDROID_KEYSTORE = "AndroidKeyStore"
    private const val CIPHER = "AES/GCM/NoPadding"
    private const val GCM_TAG_BITS = 128

    fun hydrate(preferences: SharedPreferences, profile: SshHostProfile): SshHostProfile {
        val stored = preferences.getString(storageKey(profile), null) ?: return profile
        val parts = stored.split(':', limit = 2)
        if (parts.size != 2) return profile

        return runCatching {
            val iv = Base64.decode(parts[0], Base64.NO_WRAP)
            val encrypted = Base64.decode(parts[1], Base64.NO_WRAP)
            val cipher = Cipher.getInstance(CIPHER)
            cipher.init(Cipher.DECRYPT_MODE, secretKey(), GCMParameterSpec(GCM_TAG_BITS, iv))
            cipher.updateAAD(profile.endpointKey().toByteArray(Charsets.UTF_8))
            val credentials = JSONObject(String(cipher.doFinal(encrypted), Charsets.UTF_8))
            val jumpCredentials = credentials.optJSONObject("jump")
            profile.copy(
                password = credentials.optString("password", ""),
                privateKey = credentials.optString("privateKey", ""),
                passphrase = credentials.optString("passphrase", ""),
                jump = profile.jump?.copy(
                    password = jumpCredentials?.optString("password", "") ?: "",
                    privateKey = jumpCredentials?.optString("privateKey", "") ?: "",
                    passphrase = jumpCredentials?.optString("passphrase", "") ?: "",
                ),
            )
        }.getOrDefault(profile)
    }

    fun store(preferences: SharedPreferences, profile: SshHostProfile): Boolean = runCatching {
        val key = storageKey(profile)
        if (!hasCredentials(profile)) {
            preferences.edit().remove(key).commit()
        } else {
            val jump = profile.jump?.let {
                JSONObject()
                    .put("password", it.password)
                    .put("privateKey", it.privateKey)
                    .put("passphrase", it.passphrase)
            }
            val credentials = JSONObject()
                .put("password", profile.password)
                .put("privateKey", profile.privateKey)
                .put("passphrase", profile.passphrase)
                .apply { if (jump != null) put("jump", jump) }
            val cipher = Cipher.getInstance(CIPHER)
            cipher.init(Cipher.ENCRYPT_MODE, secretKey())
            cipher.updateAAD(profile.endpointKey().toByteArray(Charsets.UTF_8))
            val encrypted = cipher.doFinal(credentials.toString().toByteArray(Charsets.UTF_8))
            val encoded = Base64.encodeToString(cipher.iv, Base64.NO_WRAP) + ":" +
                Base64.encodeToString(encrypted, Base64.NO_WRAP)
            preferences.edit().putString(key, encoded).commit()
        }
    }.getOrDefault(false)

    fun delete(preferences: SharedPreferences, profile: SshHostProfile) {
        preferences.edit().remove(storageKey(profile)).apply()
    }

    fun withoutCredentials(profile: SshHostProfile): SshHostProfile = profile.copy(
        password = "",
        privateKey = "",
        passphrase = "",
        jump = profile.jump?.copy(password = "", privateKey = "", passphrase = ""),
    )

    fun hasCredentials(profile: SshHostProfile): Boolean =
        profile.password.isNotEmpty() || profile.privateKey.isNotEmpty() || profile.passphrase.isNotEmpty() ||
            profile.jump?.let {
                it.password.isNotEmpty() || it.privateKey.isNotEmpty() || it.passphrase.isNotEmpty()
            } == true

    fun requiresCredentials(profile: SshHostProfile): Boolean =
        (profile.authType == "password" && profile.password.isBlank()) ||
            (profile.authType == "key" && profile.privateKey.isBlank()) ||
            (profile.jump != null && profile.jump.password.isBlank() && profile.jump.privateKey.isBlank())

    fun copyCredentials(source: SshHostProfile, target: SshHostProfile): SshHostProfile {
        val jump = when {
            target.jump == null -> null
            source.jump == null -> target.jump.copy(password = "", privateKey = "", passphrase = "")
            else -> target.jump.copy(
                password = source.jump.password,
                privateKey = source.jump.privateKey,
                passphrase = source.jump.passphrase,
            )
        }
        return target.copy(
            password = source.password,
            privateKey = source.privateKey,
            passphrase = source.passphrase,
            jump = jump,
        )
    }

    private fun storageKey(profile: SshHostProfile): String {
        val digest = MessageDigest.getInstance("SHA-256")
            .digest((profile.id + "\u0000" + profile.endpointKey()).toByteArray(Charsets.UTF_8))
        val hash = digest.joinToString("") { byte -> "%02x".format(byte) }
        return STORE_PREFIX + hash
    }

    private fun secretKey(): SecretKey {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        (keyStore.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }

        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        generator.init(
            KeyGenParameterSpec.Builder(
                KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setRandomizedEncryptionRequired(true)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }
}
