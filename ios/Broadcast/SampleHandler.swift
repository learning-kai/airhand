import AirhandCore
import ReplayKit

/// 屏幕广播扩展的入口：系统交来的画面、声音交给 HostRunner（Shared/HostRunner.swift），它做被控端的所有事
final class SampleHandler: RPBroadcastSampleHandler {
    private let runner = HostRunner()
    private var authorizationTimer: DispatchSourceTimer?

    private func finish(_ message: String) {
        authorizationTimer?.cancel()
        authorizationTimer = nil
        finishBroadcastWithError(NSError(domain: "app.airhand", code: 1, userInfo: [NSLocalizedDescriptionKey: message]))
    }

    override func broadcastStarted(withSetupInfo setupInfo: [String: NSObject]?) {
        runner.onFail = { [weak self] message in self?.finish(message) }
        #if YUNSHU_BROADCAST
        guard SharedStore.hasGroup, let permit = BroadcastAuthorization.consume() else {
            finish(L.zh ? "请在 AirHand 中重新发起屏幕共享。" : "Start screen sharing from AirHand.")
            return
        }
        // Never share the account's access token with the extension.
        var lastLease = permit.pairingLease
        if let lease = lastLease {
            lease.withCString { ah_broadcast_account($0) }
        } else {
            ah_broadcast_account(nil)
        }
        let id = permit.id
        let expires = permit.expires
        let timer = DispatchSource.makeTimerSource(queue: .main)
        timer.schedule(deadline: .now() + 1, repeating: 1)
        timer.setEventHandler { [weak self] in
            guard let self else { return }
            if BroadcastAuthorization.currentID() != id || Date().timeIntervalSince1970 >= expires {
                self.runner.stop()
                self.finish(L.t("share_stopped_by_user"))
                return
            }
            let latestLease = BroadcastAuthorization.currentLease()
            if latestLease != lastLease {
                lastLease = latestLease
                if let lease = latestLease {
                    lease.withCString { ah_broadcast_account($0) }
                } else {
                    ah_broadcast_account(nil)
                }
            }
        }
        authorizationTimer = timer
        timer.resume()
        runner.start(server: permit.server, fingerprint: permit.fingerprint, broadcastID: id)
        #else
        runner.start()
        #endif
    }

    override func broadcastPaused() { runner.paused = true }
    override func broadcastResumed() { runner.paused = false }
    override func broadcastFinished() {
        authorizationTimer?.cancel()
        authorizationTimer = nil
        runner.stop()
    }

    override func processSampleBuffer(_ sampleBuffer: CMSampleBuffer, with sampleBufferType: RPSampleBufferType) {
        switch sampleBufferType {
        case .video: runner.pushVideo(sampleBuffer)
        case .audioApp: runner.pushAudio(sampleBuffer)
        default: break
        }
    }
}
