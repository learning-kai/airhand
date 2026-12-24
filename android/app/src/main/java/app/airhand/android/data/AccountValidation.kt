package app.airhand.android.data

import org.json.JSONObject

internal object AccountValidation {
    private const val OFFLINE_GRACE_MS = 7L * 24 * 60 * 60 * 1000
    private val repoTag = Regex("\"(?:missing|[a-f0-9]{64})\"")

    fun repoRevision(value: String?): String? = value?.takeIf { repoTag.matches(it) }

    fun token(value: Any?): String? = (value as? String)?.takeIf { s ->
        s.length in 1..8192 && s.all { it.code in 33..126 }
    }

    fun identity(user: JSONObject, previous: String = ""): String? {
        if (user.has("disabled") && user.opt("disabled") != false) return null
        if (user.has("ok") && user.opt("ok") != true) return null
        val id = user.opt("id") as? String ?: return null
        if (id.isBlank() || id.trim() != id || id.toByteArray().size > 256 || id.any { it.isISOControl() }) return null
        if (previous.isNotEmpty() && previous != id) return null
        return id
    }

    fun expiresAt(value: Any?, now: Long): Long? {
        val seconds = when (value) {
            is Int -> value.toLong()
            is Long -> value
            else -> return null
        }
        if (seconds <= 0 || seconds > (Long.MAX_VALUE - now) / 1000) return null
        return now + seconds * 1000
    }

    fun recent(verified: Long, expires: Long, now: Long) =
        verified > 0 && verified <= now && now < expires && now - verified <= OFFLINE_GRACE_MS
}
