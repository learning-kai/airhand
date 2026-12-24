package app.airhand.android.core

import android.content.Context
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject
import org.webrtc.DataChannel
import org.webrtc.IceCandidate
import org.webrtc.MediaStream
import org.webrtc.PeerConnection
import org.webrtc.PeerConnectionFactory
import org.webrtc.RtpReceiver
import org.webrtc.SdpObserver
import org.webrtc.SessionDescription
import java.nio.ByteBuffer

/** WebRTC ordered data channels for ScanDrop. ICE config intentionally contains STUN only. */
internal class ScanDropRtc(
    context: Context,
    private val scope: CoroutineScope,
    private val lock: Any,
    private val sendSignal: (JSONObject) -> Unit,
    private val onMessage: (peerId: String, binary: Boolean, bytes: ByteArray) -> Unit,
) {
    private class Peer(val offerer: Boolean) {
        var attempts = 0
        var retry: Job? = null
    }

    private class Link(
        val peerId: String,
        val sid: String,
        var pc: PeerConnection? = null,
        var dc: DataChannel? = null,
        var signalReady: Boolean = false,
        var timeout: Job? = null,
        val remoteIce: ScanDropRemoteIce = ScanDropRemoteIce(),
        val pendingLocalIce: MutableList<IceCandidate> = mutableListOf(),
    )

    // Client calls hold the room lock. Post native callbacks to the receive dispatcher
    // so disposal never waits for the WebRTC thread currently delivering an event.
    private val peers = mutableMapOf<String, Peer>()
    private val links = mutableMapOf<String, Link>()
    private val factory = factory(context.applicationContext)

    private fun dispatch(link: Link, action: () -> Unit) {
        scope.launch {
            synchronized(lock) {
                if (links[link.peerId] === link) action()
            }
        }
    }

    fun peerJoined(peerId: String, selfId: String) {
        if (peerId.isBlank() || selfId.isBlank() || peerId == selfId || peerId in peers) return
        val peer = Peer(selfId < peerId)
        peers[peerId] = peer
        if (peer.offerer) startOffer(peerId, silent = false) else scheduleRetry(peerId)
    }

    private fun scheduleRetry(peerId: String) {
        val peer = peers[peerId] ?: return
        if (peer.retry != null || peer.attempts >= RETRY_DELAYS.size) return
        val pause = RETRY_DELAYS[peer.attempts++]
        peer.retry = scope.launch {
            delay(pause)
            synchronized(lock) {
                if (peers[peerId] !== peer) return@launch
                peer.retry = null
                if (peerId in links) return@launch
                if (peer.offerer) {
                    startOffer(peerId, silent = true)
                } else {
                    sendSignal(JSONObject().put("type", "rtc-reprobe").put("to", peerId)
                        .put("sid", newSid()).put("silent", true))
                    scheduleRetry(peerId)
                }
            }
        }
    }

    fun ensureConnected(peerId: String) {
        val peer = peers[peerId] ?: return
        if (peerId in links || peer.retry != null) return
        if (peer.attempts == RETRY_DELAYS.size) peer.attempts = 0
        scheduleRetry(peerId)
    }

    fun handleSignal(msg: JSONObject, selfId: String) {
        val from = msg.optString("from")
        val sid = msg.optString("sid")
        val peer = peers[from] ?: return
        if (sid.isBlank() || from == selfId) return
        when (msg.optString("type")) {
            "rtc-offer" -> {
                val sdp = msg.optJSONObject("sdp")?.optString("sdp")?.takeIf { it.isNotBlank() } ?: return
                if (links[from]?.sid == sid || (peer.offerer && links[from] != null)) return
                closeLink(from, notify = false)
                val link = createLink(from, sid) ?: return
                link.signalReady = true
                link.pc?.setRemoteDescription(observer(link, onSet = {
                    link.remoteIce.descriptionReady { link.pc?.addIceCandidate(it) }
                    link.pc?.createAnswer(observer(link, onCreate = { answer ->
                        link.pc?.setLocalDescription(observer(link, onSet = {
                            sendSignal(JSONObject().put("type", "rtc-answer").put("to", from).put("sid", sid)
                                .put("sdp", JSONObject().put("type", "answer").put("sdp", answer.description)))
                        }), answer)
                    }), MediaConstraintsFactory.create())
                }), SessionDescription(SessionDescription.Type.OFFER, sdp))
            }
            "rtc-answer" -> {
                val link = links[from]?.takeIf { it.sid == sid } ?: return
                val sdp = msg.optJSONObject("sdp")?.optString("sdp")?.takeIf { it.isNotBlank() } ?: return
                link.pc?.setRemoteDescription(observer(link, onSet = {
                    link.remoteIce.descriptionReady { link.pc?.addIceCandidate(it) }
                }), SessionDescription(SessionDescription.Type.ANSWER, sdp))
            }
            "rtc-ice" -> {
                val link = links[from]?.takeIf { it.sid == sid } ?: return
                link.remoteIce.receive(msg) { link.pc?.addIceCandidate(it) }
            }
            "rtc-bye" -> if (links[from]?.sid == sid) closeLink(from, notify = false, retry = true)
            "rtc-reprobe" -> if (peer.offerer && from !in links && peer.retry == null) {
                startOffer(from, msg.optBoolean("silent", false))
            }
        }
    }

    fun isOpen(peerId: String): Boolean = links[peerId]?.dc?.state() == DataChannel.State.OPEN

    fun bufferedAmount(peerId: String): Long = links[peerId]?.dc?.bufferedAmount() ?: 0L

    fun closeAll() {
        peers.keys.toList().forEach(::closePeer)
    }

    fun closePeer(peerId: String) {
        peers.remove(peerId)?.retry?.cancel()
        closeLink(peerId, notify = false)
    }

    fun sendText(peerId: String, text: String): Boolean {
        val dc = links[peerId]?.dc?.takeIf { it.state() == DataChannel.State.OPEN } ?: return false
        val buffer = DataChannel.Buffer(ByteBuffer.wrap(text.toByteArray(Charsets.UTF_8)), false)
        return runCatching { dc.send(buffer) }.getOrDefault(false)
    }

    private fun newSid() = java.util.UUID.randomUUID().toString().replace("-", "").take(12)

    private fun startOffer(peerId: String, silent: Boolean) {
        val sid = newSid()
        val link = createLink(peerId, sid) ?: return
        val init = DataChannel.Init().apply { ordered = true }
        attachChannel(link, link.pc?.createDataChannel("scandrop", init) ?: return)
        link.pc?.createOffer(observer(link, onCreate = { offer ->
            link.pc?.setLocalDescription(observer(link, onSet = {
                sendSignal(JSONObject().put("type", "rtc-offer").put("to", peerId).put("sid", sid)
                    .put("silent", silent).put("sdp", JSONObject().put("type", "offer").put("sdp", offer.description)))
                link.signalReady = true
                link.pendingLocalIce.toList().forEach { sendCandidate(link, it) }
                link.pendingLocalIce.clear()
            }), offer)
        }), MediaConstraintsFactory.create())
    }

    private fun createLink(peerId: String, sid: String): Link? {
        val peer = peers[peerId] ?: return null
        peer.retry?.cancel()
        peer.retry = null
        val link = Link(peerId, sid)
        val ice = listOf(
            "stun:stun.hitv.com:3478", "stun:stun.miwifi.com:3478",
            "stun:stun.douyucdn.cn:18000", "stun:stun.cloudflare.com:3478",
        ).map { PeerConnection.IceServer.builder(it).createIceServer() }
        val config = PeerConnection.RTCConfiguration(ice).apply {
            sdpSemantics = PeerConnection.SdpSemantics.UNIFIED_PLAN
        }
        val observer = object : PeerConnection.Observer {
            override fun onSignalingChange(state: PeerConnection.SignalingState) = Unit
            override fun onIceConnectionChange(state: PeerConnection.IceConnectionState) {
                if (state == PeerConnection.IceConnectionState.FAILED || state == PeerConnection.IceConnectionState.CLOSED) {
                    dispatch(link) { closeLink(peerId, notify = true, retry = true) }
                }
            }
            override fun onStandardizedIceConnectionChange(state: PeerConnection.IceConnectionState) = Unit
            override fun onConnectionChange(state: PeerConnection.PeerConnectionState) {
                if (state == PeerConnection.PeerConnectionState.FAILED || state == PeerConnection.PeerConnectionState.CLOSED) {
                    dispatch(link) { closeLink(peerId, notify = true, retry = true) }
                }
            }
            override fun onIceConnectionReceivingChange(receiving: Boolean) = Unit
            override fun onIceGatheringChange(state: PeerConnection.IceGatheringState) = Unit
            override fun onIceCandidate(candidate: IceCandidate) {
                dispatch(link) {
                    if (!link.signalReady) link.pendingLocalIce += candidate else sendCandidate(link, candidate)
                }
            }
            override fun onIceCandidatesRemoved(candidates: Array<IceCandidate>) = Unit
            override fun onAddStream(stream: MediaStream) = Unit
            override fun onRemoveStream(stream: MediaStream) = Unit
            override fun onDataChannel(channel: DataChannel) {
                scope.launch { synchronized(lock) { attachChannel(link, channel) } }
            }
            override fun onRenegotiationNeeded() = Unit
            override fun onAddTrack(receiver: RtpReceiver, streams: Array<MediaStream>) = Unit
        }
        link.pc = factory.createPeerConnection(config, observer) ?: run {
            scheduleRetry(peerId)
            return null
        }
        links[peerId] = link
        link.timeout = scope.launch {
            delay(10_000L)
            synchronized(lock) {
                if (links[peerId] === link && !isOpen(peerId)) closeLink(peerId, notify = true, retry = true)
            }
        }
        return link
    }

    private fun attachChannel(link: Link, channel: DataChannel) {
        if (links[link.peerId] !== link || link.dc != null) {
            channel.close()
            channel.dispose()
            return
        }
        link.dc = channel
        fun checkState() {
            when (channel.state()) {
                DataChannel.State.OPEN -> {
                    link.timeout?.cancel()
                    peers[link.peerId]?.attempts = 0
                }
                DataChannel.State.CLOSED -> closeLink(link.peerId, notify = true, retry = true)
                else -> Unit
            }
        }
        channel.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) = Unit
            override fun onStateChange() = dispatch(link) { checkState() }
            override fun onMessage(buffer: DataChannel.Buffer) {
                val copy = ByteArray(buffer.data.remaining())
                buffer.data.get(copy)
                val binary = buffer.binary
                dispatch(link) { onMessage(link.peerId, binary, copy) }
            }
        })
        checkState()
    }

    private fun closeLink(peerId: String, notify: Boolean, retry: Boolean = false) {
        val link = links.remove(peerId) ?: return
        link.timeout?.cancel()
        link.dc?.unregisterObserver()
        link.dc?.close()
        link.dc?.dispose()
        link.pc?.close()
        link.pc?.dispose()
        if (notify) sendSignal(JSONObject().put("type", "rtc-bye").put("to", peerId).put("sid", link.sid))
        if (retry) scheduleRetry(peerId)
    }

    private fun sendCandidate(link: Link, candidate: IceCandidate) {
        sendSignal(JSONObject().put("type", "rtc-ice").put("to", link.peerId).put("sid", link.sid)
            .put("candidate", JSONObject().put("sdpMid", candidate.sdpMid).put("sdpMLineIndex", candidate.sdpMLineIndex).put("candidate", candidate.sdp)))
    }

    private fun observer(
        link: Link,
        onCreate: (SessionDescription) -> Unit = {},
        onSet: () -> Unit = {},
    ): SdpObserver = object : SdpObserver {
        override fun onCreateSuccess(description: SessionDescription) = dispatch(link) { onCreate(description) }
        override fun onSetSuccess() = dispatch(link) { onSet() }
        override fun onCreateFailure(error: String) = dispatch(link) { closeLink(link.peerId, notify = true, retry = true) }
        override fun onSetFailure(error: String) = dispatch(link) { closeLink(link.peerId, notify = true, retry = true) }
    }

    companion object {
        private val RETRY_DELAYS = longArrayOf(1_000L, 2_500L, 6_000L)
        @Volatile private var sharedFactory: PeerConnectionFactory? = null
        private fun factory(context: Context): PeerConnectionFactory = synchronized(this) {
            sharedFactory ?: run {
                PeerConnectionFactory.initialize(PeerConnectionFactory.InitializationOptions.builder(context).createInitializationOptions())
                PeerConnectionFactory.builder().createPeerConnectionFactory().also { sharedFactory = it }
            }
        }
    }
}

private object MediaConstraintsFactory {
    fun create() = org.webrtc.MediaConstraints()
}
