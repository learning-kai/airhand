package app.airhand.android.data

import android.content.Context
import android.content.SharedPreferences
import app.airhand.android.BuildConfig
import org.json.JSONArray
import org.json.JSONObject

/**
 * Persisted multi-endpoint failover state for AirHand active-active servers.
 * - Remembers the last healthy auth URL index on disk so cold starts hit the healthy server immediately.
 * - Dynamically overwrites local auth_urls / coordinators from `/v1/me` so retired servers drop out cleanly without reinstalling.
 */
object EndpointFailover {
    private const val PREFS_NAME = "airhand_endpoints_failover"
    private const val KEY_AUTH_URLS = "auth_urls_json"
    private const val KEY_ACTIVE_AUTH_IDX = "active_auth_idx"
    private const val KEY_COORDINATORS = "coordinators_json"

    private val lock = Any()
    @Volatile private var prefs: SharedPreferences? = null

    fun init(context: Context) {
        if (prefs == null) {
            synchronized(lock) {
                if (prefs == null) {
                    prefs = context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                }
            }
        }
    }

    private fun normalizeUrl(raw: String): String {
        val trimmed = raw.trim().trimEnd('/')
        if (trimmed.isEmpty()) return ""
        return if (trimmed.contains("://")) trimmed else "https://$trimmed"
    }

    private fun defaultAuthUrls(): List<String> =
        BuildConfig.AUTH_URL
            .split(',')
            .map { normalizeUrl(it) }
            .filter { it.isNotEmpty() }
            .distinct()

    private fun readStoredAuthUrls(): List<String> {
        val raw = prefs?.getString(KEY_AUTH_URLS, null).orEmpty()
        if (raw.isBlank()) return emptyList()
        return runCatching {
            val arr = JSONArray(raw)
            buildList {
                for (i in 0 until arr.length()) {
                    val u = normalizeUrl(arr.optString(i, ""))
                    if (u.isNotEmpty() && u !in this) add(u)
                }
            }
        }.getOrDefault(emptyList())
    }

    fun authUrls(): List<String> = synchronized(lock) {
        val base = readStoredAuthUrls().ifEmpty { defaultAuthUrls() }
        if (base.size <= 1) return@synchronized base
        val idx = (prefs?.getInt(KEY_ACTIVE_AUTH_IDX, 0) ?: 0).coerceAtLeast(0) % base.size
        List(base.size) { i -> base[(idx + i) % base.size] }
    }

    fun activeAuthUrl(): String = authUrls().firstOrNull().orEmpty()

    fun recordHealthyAuthUrl(url: String) {
        val norm = normalizeUrl(url)
        if (norm.isEmpty()) return
        synchronized(lock) {
            val base = readStoredAuthUrls().ifEmpty { defaultAuthUrls() }
            val pos = base.indexOf(norm)
            if (pos >= 0) {
                val p = prefs ?: return
                if (p.getInt(KEY_ACTIVE_AUTH_IDX, 0) != pos) {
                    p.edit().putInt(KEY_ACTIVE_AUTH_IDX, pos).apply()
                }
            }
        }
    }

    fun updateFromMeResponse(me: JSONObject) {
        synchronized(lock) {
            val p = prefs ?: return
            val editor = p.edit()
            var changed = false

            val sc = me.optJSONObject("server_config")
            val authArr = sc?.optJSONArray("auth_urls")
            if (authArr != null && authArr.length() > 0) {
                val urls = buildList {
                    for (i in 0 until authArr.length()) {
                        val u = normalizeUrl(authArr.optString(i, ""))
                        if (u.isNotEmpty() && u !in this) add(u)
                    }
                }
                if (urls.isNotEmpty()) {
                    val oldList = readStoredAuthUrls()
                    if (oldList != urls) {
                        val curIdx = p.getInt(KEY_ACTIVE_AUTH_IDX, 0)
                        val curUrl = oldList.getOrNull(curIdx)
                        val nextIdx = if (curUrl != null) urls.indexOf(curUrl).coerceAtLeast(0) else 0
                        editor.putString(KEY_AUTH_URLS, JSONArray(urls).toString())
                        editor.putInt(KEY_ACTIVE_AUTH_IDX, nextIdx)
                        changed = true
                    }
                }
            }

            val coordsArr = me.optJSONArray("coordinators")
            if (coordsArr != null && coordsArr.length() > 0) {
                val out = JSONArray()
                for (i in 0 until coordsArr.length()) {
                    val c = coordsArr.optJSONObject(i) ?: continue
                    val addrs = c.optJSONArray("addrs")
                    val addr = addrs?.optString(0, "")?.trim().orEmpty()
                    if (addr.isEmpty()) continue
                    val fp = c.optString("cert_fp", "").trim()
                    out.put(JSONObject().put("server", addr).put("fingerprint", fp))
                }
                if (out.length() > 0) {
                    val nextStr = out.toString()
                    if (p.getString(KEY_COORDINATORS, null) != nextStr) {
                        editor.putString(KEY_COORDINATORS, nextStr)
                        changed = true
                    }
                }
            }

            if (changed) editor.apply()
        }
    }

    fun fallbackServersJson(primaryServer: String): JSONArray = synchronized(lock) {
        val out = JSONArray()
        val seen = HashSet<String>()
        val primary = primaryServer.trim()
        if (primary.isNotEmpty()) seen.add(primary)

        val stored = prefs?.getString(KEY_COORDINATORS, null).orEmpty()
        if (stored.isNotBlank()) {
            runCatching {
                val arr = JSONArray(stored)
                for (i in 0 until arr.length()) {
                    val o = arr.optJSONObject(i) ?: continue
                    val s = o.optString("server", "").trim()
                    if (s.isEmpty() || !seen.add(s)) continue
                    out.put(JSONObject().put("server", s).put("fingerprint", o.optString("fingerprint", "").trim()))
                }
            }
            if (out.length() > 0) return@synchronized out
        }

        val raw = BuildConfig.DEFAULT_SERVERS.trim()
        if (raw.isNotEmpty()) {
            for (entry in raw.split(',')) {
                val part = entry.trim()
                if (part.isEmpty()) continue
                val hash = part.indexOf('#')
                val addr = (if (hash >= 0) part.substring(0, hash) else part).trim()
                val fp = (if (hash >= 0) part.substring(hash + 1) else "").trim()
                if (addr.isEmpty() || !seen.add(addr)) continue
                out.put(JSONObject().put("server", addr).put("fingerprint", fp))
            }
        }
        out
    }
}
