import UIKit

// Tauri supplies its TaoUIViewController on the main thread. Tao registers these
// two writable properties at runtime and notifies UIKit when they change.
@MainActor
@_cdecl("yunshu_ios_set_fullscreen")
public func yunshuIOSSetFullscreen(_ raw: UnsafeMutableRawPointer?, _ enabled: Int32) -> Int32 {
    guard let raw else { return 0 }
    let controller = Unmanaged<UIViewController>.fromOpaque(raw).takeUnretainedValue()
    let hidden = enabled != 0
    if controller.responds(to: NSSelectorFromString("setPrefersStatusBarHidden:")) {
        controller.setValue(hidden, forKey: "prefersStatusBarHidden")
    }
    if controller.responds(to: NSSelectorFromString("setPrefersHomeIndicatorAutoHidden:")) {
        controller.setValue(hidden, forKey: "prefersHomeIndicatorAutoHidden")
    }
    return controller.prefersStatusBarHidden == hidden && controller.prefersHomeIndicatorAutoHidden == hidden ? 1 : 0
}

@MainActor
@_cdecl("yunshu_ios_rotate_session")
public func yunshuIOSRotateSession(_ raw: UnsafeMutableRawPointer?) {
    guard let raw else { return }
    let controller = Unmanaged<UIViewController>.fromOpaque(raw).takeUnretainedValue()
    guard let scene = controller.viewIfLoaded?.window?.windowScene else { return }
    let target: UIInterfaceOrientationMask = scene.interfaceOrientation.isPortrait ? .landscape : .portrait
    scene.requestGeometryUpdate(.iOS(interfaceOrientations: target))
}

// Count live controller connections independently of the selected WebView tab.
// Only use the short background interval granted by iOS for an app switch.
@MainActor
private final class SessionLifetime: NSObject {
    static let shared = SessionLifetime()
    private var sessions = 0
    private var task: UIBackgroundTaskIdentifier = .invalid

    private override init() {
        super.init()
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(didEnterBackground(_:)), name: UIApplication.didEnterBackgroundNotification, object: nil)
        center.addObserver(self, selector: #selector(willEnterForeground(_:)), name: UIApplication.willEnterForegroundNotification, object: nil)
    }

    func update(_ change: Int) {
        sessions = max(0, sessions + change)
        if sessions == 0 { end() }
    }

    @objc private func didEnterBackground(_ notification: Notification) {
        guard sessions > 0, task == .invalid else { return }
        task = UIApplication.shared.beginBackgroundTask(withName: "Yunshu remote session") { [weak self] in
            self?.end()
        }
    }

    @objc private func willEnterForeground(_ notification: Notification) { end() }

    private func end() {
        guard task != .invalid else { return }
        let ending = task
        task = .invalid
        UIApplication.shared.endBackgroundTask(ending)
    }
}

@_cdecl("yunshu_ios_session_delta")
public func yunshuIOSSessionDelta(_ delta: Int32) {
    DispatchQueue.main.async { SessionLifetime.shared.update(Int(delta)) }
}
