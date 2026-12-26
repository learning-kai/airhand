import UIKit

// Tauri supplies its TaoUIViewController on the main thread. Tao registers these
// two writable properties at runtime and notifies UIKit when they change.
@MainActor
@_cdecl("yunshu_ios_set_fullscreen")
public func yunshuIOSSetFullscreen(
    _ raw: UnsafeMutableRawPointer?, _ rawWebView: UnsafeMutableRawPointer?, _ enabled: Int32
) -> Int32 {
    guard let raw, let rawWebView else { return 0 }
    let controller = Unmanaged<UIViewController>.fromOpaque(raw).takeUnretainedValue()
    let webView = Unmanaged<UIView>.fromOpaque(rawWebView).takeUnretainedValue()
    let hidden = enabled != 0
    // CSS applies safe-area insets to controls and fit mode. The web view itself
    // needs the full parent bounds, including after a change of orientation.
    if hidden, let parent = webView.superview, !parent.bounds.isEmpty {
        webView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        webView.frame = parent.bounds
    }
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
public typealias YunshuSessionPause = @convention(c) (Int32) -> Void

@MainActor
private final class SessionLifetime: NSObject {
    static let shared = SessionLifetime()
    private var sessions = 0
    private var task: UIBackgroundTaskIdentifier = .invalid
    private var onPause: YunshuSessionPause?

    private override init() {
        super.init()
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(pauseSession(_:)), name: UIApplication.willResignActiveNotification, object: nil)
        center.addObserver(self, selector: #selector(resumeSession(_:)), name: UIApplication.willEnterForegroundNotification, object: nil)
        center.addObserver(self, selector: #selector(resumeSession(_:)), name: UIApplication.didBecomeActiveNotification, object: nil)
    }

    func update(_ change: Int, onPause: @escaping YunshuSessionPause) {
        self.onPause = onPause
        sessions = max(0, sessions + change)
        if sessions == 0 {
            resumeSession()
        } else if UIApplication.shared.applicationState != .active {
            pauseSession()
        }
    }

    @objc private func pauseSession(_ notification: Notification? = nil) {
        guard sessions > 0, task == .invalid else { return }
        onPause?(1)
        task = UIApplication.shared.beginBackgroundTask(withName: "Yunshu remote session") { [weak self] in
            self?.resumeSession()
        }
    }

    @objc private func resumeSession(_ notification: Notification? = nil) {
        onPause?(0)
        guard task != .invalid else { return }
        let ending = task
        task = .invalid
        UIApplication.shared.endBackgroundTask(ending)
    }
}

@_cdecl("yunshu_ios_session_delta")
public func yunshuIOSSessionDelta(_ delta: Int32, _ onPause: @escaping YunshuSessionPause) {
    DispatchQueue.main.async { SessionLifetime.shared.update(Int(delta), onPause: onPause) }
}
