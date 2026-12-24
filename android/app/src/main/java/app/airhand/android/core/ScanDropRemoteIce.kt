package app.airhand.android.core

import org.json.JSONObject
import org.webrtc.IceCandidate

/** Holds remote candidates for one peer until WebRTC accepts its remote description. */
internal class ScanDropRemoteIce {
    private val pending = mutableListOf<IceCandidate>()
    private var ready = false

    fun receive(signal: JSONObject, add: (IceCandidate) -> Unit) {
        // Browsers signal the end of gathering with null or an empty candidate string.
        val json = signal.optJSONObject("candidate") ?: return
        val sdp = (json.opt("candidate") as? String)?.takeIf { it.isNotBlank() } ?: return
        val mid = (json.opt("sdpMid") as? String)?.takeIf { it.isNotBlank() }
        val candidate = IceCandidate(mid, json.optInt("sdpMLineIndex", 0), sdp)
        synchronized(pending) {
            if (!ready) {
                pending.add(candidate)
                return
            }
        }
        add(candidate)
    }

    fun descriptionReady(add: (IceCandidate) -> Unit) {
        val queued = synchronized(pending) {
            ready = true
            pending.toList().also { pending.clear() }
        }
        queued.forEach(add)
    }
}
