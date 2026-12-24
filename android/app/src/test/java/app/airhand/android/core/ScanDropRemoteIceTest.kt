package app.airhand.android.core

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.webrtc.IceCandidate

class ScanDropRemoteIceTest {
    @Test
    fun endOfCandidatesNeverReachesNativeWebRtcBeforeOrAfterRemoteDescription() {
        val ice = ScanDropRemoteIce()
        val added = mutableListOf<IceCandidate>()
        val markers = listOf("null", "{}", """{"candidate":""}""", """{"candidate":null}""", "\"invalid\"")
        fun receiveMarkers() {
            for (marker in markers) {
                ice.receive(JSONObject("""{"type":"rtc-ice","candidate":$marker}"""), added::add)
            }
            ice.receive(JSONObject("""{"type":"rtc-ice"}"""), added::add)
        }
        fun receiveCandidate(value: String) {
            val candidate = JSONObject().put("sdpMid", "data").put("sdpMLineIndex", 1).put("candidate", value)
            ice.receive(JSONObject().put("type", "rtc-ice").put("candidate", candidate), added::add)
        }

        receiveMarkers()
        receiveCandidate("candidate:queued")
        receiveMarkers()
        assertTrue(added.isEmpty())
        ice.descriptionReady(added::add)
        receiveMarkers()
        receiveCandidate("candidate:immediate")
        ice.descriptionReady(added::add)

        assertEquals(listOf("candidate:queued", "candidate:immediate"), added.map { it.sdp })
        assertTrue(added.all { it.sdpMid == "data" && it.sdpMLineIndex == 1 })
    }
}
