import Foundation
import ReplayKit
import UIKit

/// ReplayKit owns the system confirmation and the recording indicator.
private final class BroadcastPickerController: UIViewController {
    var cancel: (() -> Void)?

    func configure(extensionID: String, chinese: Bool) {
        isModalInPresentation = true
        view.backgroundColor = .systemBackground
        let label = UILabel()
        label.text = chinese ? "轻点下方录制按钮，在系统弹窗中选择「开始直播」。切换应用后，对方也可以看到屏幕。" :
            "Tap the record button and choose Start Broadcast. Viewers can see your screen across apps."
        label.font = .preferredFont(forTextStyle: .body)
        label.numberOfLines = 0
        label.textAlignment = .center
        let picker = RPSystemBroadcastPickerView(frame: CGRect(x: 0, y: 0, width: 56, height: 56))
        picker.preferredExtension = extensionID
        picker.showsMicrophoneButton = false
        let close = UIButton(type: .system)
        close.setTitle(chinese ? "取消" : "Cancel", for: .normal)
        close.addAction(UIAction { [weak self] _ in self?.cancel?() }, for: .touchUpInside)
        let stack = UIStackView(arrangedSubviews: [label, picker, close])
        stack.axis = .vertical
        stack.spacing = 12
        stack.alignment = .center
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 24),
            stack.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -24),
            stack.centerYAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerYAnchor),
            picker.widthAnchor.constraint(equalToConstant: 56), picker.heightAnchor.constraint(equalToConstant: 56),
            close.heightAnchor.constraint(greaterThanOrEqualToConstant: 44),
        ])
        sheetPresentationController?.detents = [.medium(), .large()]
    }
}

/// Prefer the system broadcast extension when both targets can access the same App Group.
/// App-only signatures use ReplayKit's foreground-only recorder.
final class YunshuForegroundShare {
    static let shared = YunshuForegroundShare()
    private let recorder = RPScreenRecorder.shared()
    private let mediaQueue = DispatchQueue(label: "yunshu.foreground.media")
    private var runner: HostRunner?
    private var mediaAttempt: Int?
    private var observer: NSObjectProtocol?
    private var generation = 0
    private var pending = false
    private var stopping = false
    private var captureError: String?

    private var picker: BroadcastPickerController?
    private var invitationTimeout: DispatchWorkItem?
    private lazy var broadcastExtension: String? = {
        guard SharedStore.hasGroup, let plugins = Bundle.main.builtInPlugInsURL,
              let files = try? FileManager.default.contentsOfDirectory(at: plugins, includingPropertiesForKeys: nil) else { return nil }
        for file in files where file.pathExtension == "appex" {
            guard let bundle = Bundle(url: file),
                  let info = bundle.object(forInfoDictionaryKey: "NSExtension") as? [String: Any],
                  info["NSExtensionPointIdentifier"] as? String == "com.apple.broadcast-services-upload",
                  bundle.object(forInfoDictionaryKey: "AirhandAppGroup") as? String == SharedStore.group else { continue }
            return bundle.bundleIdentifier
        }
        return nil
    }()

    @MainActor private func closePicker() {
        invitationTimeout?.cancel()
        invitationTimeout = nil
        picker?.dismiss(animated: true)
        picker = nil
    }

    @MainActor private func presentBroadcast(_ id: String, server: String, fingerprint: String, expires: Double,
                                  pairingLease: String?, chinese: Bool) -> Int32 {
        guard let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene })
                .first(where: { $0.activationState == .foregroundActive }),
              let root = scene.keyWindow?.rootViewController, root.presentedViewController == nil else { return 0 }
        guard let permit = try? BroadcastAuthorization.issue(server: server, fingerprint: fingerprint,
                                                             expires: expires, pairingLease: pairingLease) else { return 0 }
        let dialog = BroadcastPickerController()
        dialog.configure(extensionID: id, chinese: chinese)
        dialog.cancel = { [weak self] in self?.stop() }
        picker = dialog
        let requestID = permit.id
        IPC.observe(IPC.hostLive) { [weak self, weak dialog] in
            guard let self, let dialog, self.picker === dialog, HostLive.load()?.broadcastID == requestID else { return }
            self.closePicker()
        }
        let timeout = DispatchWorkItem { [weak self] in
            guard let self, self.picker === dialog else { return }
            if HostLive.load()?.broadcastID == requestID { self.closePicker() } else { self.stop() }
        }
        invitationTimeout = timeout
        DispatchQueue.main.asyncAfter(deadline: .now() + BroadcastAuthorization.lifetime, execute: timeout)
        root.present(dialog, animated: true)
        return 1
    }

    @MainActor func start(server: String, fingerprint: String, expires: Double, pairingLease: String?, chinese: Bool) -> Int32 {
        guard Thread.isMainThread, picker == nil, !pending, !stopping, mediaQueue.sync(execute: { self.runner == nil }),
              !server.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return 0 }
        captureError = nil
        if let id = broadcastExtension {
            guard HostLive.load()?.isLive != true else { return 0 }
            return presentBroadcast(id, server: server, fingerprint: fingerprint, expires: expires,
                                    pairingLease: pairingLease, chinese: chinese)
        }
        guard recorder.isAvailable else {
            captureError = "Screen capture is unavailable. Check the relay settings and try again."
            return 0
        }
        generation += 1
        let attempt = generation
        pending = true
        observer = NotificationCenter.default.addObserver(
            forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.stop() }
        }
        recorder.startCapture { [weak self] sample, type, error in
            guard let self else { return }
            if error != nil {
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.generation == attempt else { return }
                    self.captureError = "Screen recording ended."
                    self.stop()
                }
                return
            }
            self.mediaQueue.sync {
                guard self.mediaAttempt == attempt, let host = self.runner else { return }
                switch type {
                case .video: host.pushVideo(sample)
                case .audioApp: host.pushAudio(sample)
                default: break
                }
            }
        } completionHandler: { [weak self] error in
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.pending = false
                guard self.generation == attempt else {
                    self.finishRecording()
                    return
                }
                guard error == nil, UIApplication.shared.applicationState == .active else {
                    self.captureError = "Screen recording was declined or interrupted."
                    self.stop()
                    return
                }
                // Starting the host after consent keeps its code and services private until then.
                let host = HostRunner()
                host.onFail = { [weak self] _ in
                    DispatchQueue.main.async { [weak self] in
                        guard let self, self.generation == attempt else { return }
                        self.captureError = "Screen sharing stopped because the host could not continue."
                        self.stop()
                    }
                }
                host.start(server: server, fingerprint: fingerprint)
                self.mediaQueue.sync { self.runner = host; self.mediaAttempt = attempt }
            }
        }
        return 1
    }

    @MainActor func stop() {
        guard Thread.isMainThread else { return }
        if SharedStore.hasGroup {
            BroadcastAuthorization.revoke()
            HostCommand.send("stop")
        }
        closePicker()
        generation += 1
        if let observer { NotificationCenter.default.removeObserver(observer) }
        observer = nil
        mediaQueue.sync {
            self.mediaAttempt = nil
            self.runner?.stop()
            self.runner = nil
        }
        // A pending consent result still owns ReplayKit until its callback completes.
        if !pending { finishRecording() }
    }

    @MainActor private func finishRecording() {
        guard !stopping else { return }
        guard recorder.isRecording else { return }
        stopping = true
        recorder.stopCapture { [weak self] _ in
            DispatchQueue.main.async { self?.stopping = false }
        }
    }

    @MainActor func sendCommand(_ op: String) -> Int32 {
        guard Thread.isMainThread else { return 0 }
        let active = (mediaQueue.sync { self.runner != nil } && recorder.isRecording)
            || (HostLive.load()?.isLive == true)
        let decision = op.split(separator: ":", maxSplits: 1).map(String.init)
        if decision.count == 2 && ["approvePairing", "rejectPairing"].contains(decision[0]) {
            guard active, UInt64(decision[1]) != nil else { return 0 }
            HostCommand.send(decision[0], approvalID: decision[1])
            return 1
        }
        switch op {
        case "kickAll", "newPairingCode":
            guard active else { return 0 }
            HostCommand.send(op)
            return 1
        case "newCode":
            if active {
                HostCommand.send("newCode")
            } else {
                SavedHostCode.clear()
            }
            return 1
        case "forgetPaired":
            if active {
                HostCommand.send("forgetPaired")
            } else {
                PairingFile.forgetPaired()
            }
            return 1
        default:
            return 0
        }
    }

    @MainActor func copyState(into buffer: UnsafeMutablePointer<UInt8>?, capacity: Int) -> Int32 {
        let foreground = mediaQueue.sync { self.runner != nil } && recorder.isRecording
        let status = HostLive.load() ?? HostLive()
        let broadcast = status.isLive && status.broadcastID != nil && status.broadcastID == BroadcastAuthorization.currentID()
        if broadcast && picker != nil { closePicker() }
        let active = foreground || broadcast
        let live = active ? status : HostLive()
        let viewersPayload: [[String: Any]] = active ? live.viewers.map { v in
            [
                "id": v.id,
                "name": v.name,
                "ip": v.ip,
                "safety": v.safety,
            ]
        } : []
        let payload: [String: Any] = [
            "localCode": SavedHostCode.load().map { String(format: "%06d", $0.code) } as Any? ?? NSNull(),
            "localHostKey": IdentityStore.publicKey as Any? ?? NSNull(),
            "broadcastAvailable": broadcastExtension != nil,
            "awaitingBroadcast": picker != nil && !broadcast,
            "running": active && live.running,
            "capturing": active || pending || stopping,
            "server": live.server,
            "serverProblem": live.serverProblem as Any? ?? NSNull(),
            "code": active ? (live.code.map { String(format: "%06d", $0) } as Any? ?? NSNull()) : NSNull(),
            "pairingCode": active ? (live.pairingCode as Any? ?? NSNull()) : NSNull(),
            "pairingLocked": live.pairingLocked,
            "pairedCount": active ? live.pairedCount : PairingFile.pairedCount,
            "viewerCount": live.viewers.count,
            "viewers": viewersPayload,
            "pendingApprovals": (live.pendingApprovals ?? []).map { ["id": $0.id, "name": $0.name] },
            "error": captureError as Any? ?? NSNull()
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let buffer, capacity >= data.count else { return -1 }
        data.copyBytes(to: buffer, count: data.count)
        return Int32(data.count)
    }
}

// Device lists need the persistent public code even when capture is stopped.
@_cdecl("yunshu_ios_host_code")
public func yunshuIOSHostCode() -> Int32 {
    guard let code = SavedHostCode.load()?.code, (100000...999999).contains(code) else { return 0 }
    return Int32(code)
}

@MainActor
@_cdecl("yunshu_ios_foreground_share_start")
public func yunshuIOSForegroundShareStart(_ server: UnsafePointer<CChar>?, _ fingerprint: UnsafePointer<CChar>?,
                                           _ expires: Double, _ lease: UnsafePointer<CChar>?, _ chinese: Int32) -> Int32 {
    guard let server else { return 0 }
    return YunshuForegroundShare.shared.start(server: String(cString: server), fingerprint: fingerprint.map { String(cString: $0) } ?? "",
                                              expires: expires, pairingLease: lease.map { String(cString: $0) }, chinese: chinese != 0)
}

@MainActor
@_cdecl("yunshu_ios_foreground_share_stop")
public func yunshuIOSForegroundShareStop() { YunshuForegroundShare.shared.stop() }

@_cdecl("yunshu_ios_update_broadcast_lease")
public func yunshuIOSUpdateBroadcastLease(_ lease: UnsafePointer<CChar>?) {
    BroadcastAuthorization.updateLease(lease.map { String(cString: $0) })
}

@MainActor
@_cdecl("yunshu_ios_foreground_share_state")
public func yunshuIOSForegroundShareState(_ buffer: UnsafeMutablePointer<UInt8>?, _ capacity: Int) -> Int32 {
    return YunshuForegroundShare.shared.copyState(into: buffer, capacity: capacity)
}

@MainActor
@_cdecl("yunshu_ios_foreground_share_command")
public func yunshuIOSForegroundShareCommand(_ op: UnsafePointer<CChar>?) -> Int32 {
    guard let op else { return 0 }
    return YunshuForegroundShare.shared.sendCommand(String(cString: op))
}
