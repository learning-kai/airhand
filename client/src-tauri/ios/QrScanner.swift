@preconcurrency import AVFoundation
import CoreImage
import Foundation
@preconcurrency import PhotosUI
import UIKit
import Vision

public typealias YunshuQrCallback = @convention(c) (UnsafeMutableRawPointer?, Int32, UnsafePointer<UInt8>?, Int) -> Void
public typealias YunshuClipboardCallback = @convention(c) (UnsafeMutableRawPointer?, Int64, UnsafePointer<UInt8>?, Int) -> Void

@MainActor
private var yunshuLastWriteChangeCount: Int64 = -1

@MainActor
private func yunshuTopViewController(from preferred: UIViewController? = nil) -> UIViewController? {
    var top = preferred
    if top == nil {
        top = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .first { $0.activationState == .foregroundActive }?
            .windows.first(where: { $0.isKeyWindow })?.rootViewController
            ?? UIApplication.shared.connectedScenes
                .compactMap { $0 as? UIWindowScene }
                .first?.windows.first?.rootViewController
    }
    while let presented = top?.presentedViewController {
        top = presented
    }
    return top
}

private final class QrReticleMaskView: UIView {
    var boxRect: CGRect = .zero { didSet { setNeedsDisplay() } }

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear
        isUserInteractionEnabled = false
    }

    required init?(coder: NSCoder) { nil }

    override func draw(_ rect: CGRect) {
        guard let ctx = UIGraphicsGetCurrentContext() else { return }
        ctx.setFillColor(UIColor.black.withAlphaComponent(0.56).cgColor)
        ctx.fill(rect)

        let cutout = UIBezierPath(roundedRect: boxRect, cornerRadius: 20)
        ctx.saveGState()
        ctx.setBlendMode(.clear)
        cutout.fill()
        ctx.restoreGState()

        // Subtle border + crisp corner accents
        let border = UIBezierPath(roundedRect: boxRect, cornerRadius: 20)
        UIColor.white.withAlphaComponent(0.28).setStroke()
        border.lineWidth = 1.2
        border.stroke()

        let cornerLen: CGFloat = 26
        let r: CGFloat = 20
        let accent = UIColor(red: 0.36, green: 0.56, blue: 1.0, alpha: 1.0)
        accent.setStroke()
        let path = UIBezierPath()
        path.lineWidth = 4
        path.lineCapStyle = .round

        let minX = boxRect.minX, maxX = boxRect.maxX
        let minY = boxRect.minY, maxY = boxRect.maxY
        // Top-left
        path.move(to: CGPoint(x: minX, y: minY + cornerLen))
        path.addLine(to: CGPoint(x: minX, y: minY + r))
        path.addArc(withCenter: CGPoint(x: minX + r, y: minY + r), radius: r, startAngle: .pi, endAngle: .pi * 1.5, clockwise: true)
        path.addLine(to: CGPoint(x: minX + cornerLen, y: minY))
        // Top-right
        path.move(to: CGPoint(x: maxX - cornerLen, y: minY))
        path.addLine(to: CGPoint(x: maxX - r, y: minY))
        path.addArc(withCenter: CGPoint(x: maxX - r, y: minY + r), radius: r, startAngle: .pi * 1.5, endAngle: 0, clockwise: true)
        path.addLine(to: CGPoint(x: maxX, y: minY + cornerLen))
        // Bottom-right
        path.move(to: CGPoint(x: maxX, y: maxY - cornerLen))
        path.addLine(to: CGPoint(x: maxX, y: maxY - r))
        path.addArc(withCenter: CGPoint(x: maxX - r, y: maxY - r), radius: r, startAngle: 0, endAngle: .pi * 0.5, clockwise: true)
        path.addLine(to: CGPoint(x: maxX - cornerLen, y: maxY))
        // Bottom-left
        path.move(to: CGPoint(x: minX + cornerLen, y: maxY))
        path.addLine(to: CGPoint(x: minX + r, y: maxY))
        path.addArc(withCenter: CGPoint(x: minX + r, y: maxY - r), radius: r, startAngle: .pi * 0.5, endAngle: .pi, clockwise: true)
        path.addLine(to: CGPoint(x: minX, y: maxY - cornerLen))
        path.stroke()
    }
}

private func decodeQrFromImage(_ image: UIImage) -> String? {
    if let cgImage = image.cgImage {
        let request = VNDetectBarcodesRequest()
        request.symbologies = [.qr]
        let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
        try? handler.perform([request])
        if let hit = request.results?.compactMap({ $0.payloadStringValue }).first(where: { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) {
            return hit
        }
    }
    let ciImage: CIImage? = image.ciImage ?? image.cgImage.map { CIImage(cgImage: $0) }
    guard let ci = ciImage,
          let detector = CIDetector(ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh]) else {
        return nil
    }
    for feature in detector.features(in: ci) {
        if let qr = feature as? CIQRCodeFeature,
           let msg = qr.messageString?.trimmingCharacters(in: .whitespacesAndNewlines),
           !msg.isEmpty {
            return msg
        }
    }
    return nil
}

@MainActor
private final class YunshuQrScannerController: UIViewController, AVCaptureMetadataOutputObjectsDelegate, PHPickerViewControllerDelegate, UIAdaptivePresentationControllerDelegate {
    private let chinese: Bool
    private let onComplete: (Int32, String?) -> Void
    private var finished = false

    private let sessionQueue = DispatchQueue(label: "yunshu.qr.camera")
    private let captureSession = AVCaptureSession()
    private var previewLayer: AVCaptureVideoPreviewLayer?
    private var sessionConfigured = false
    private var torchOn = false

    private let maskView = QrReticleMaskView()
    private let statusLabel = UILabel()
    private let fallbackLabel = UILabel()
    private let torchButton = UIButton(type: .system)
    private let albumButton = UIButton(type: .system)

    init(chinese: Bool, onComplete: @escaping (Int32, String?) -> Void) {
        self.chinese = chinese
        self.onComplete = onComplete
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .fullScreen
    }

    required init?(coder: NSCoder) { nil }

    override var preferredStatusBarStyle: UIStatusBarStyle { .lightContent }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        presentationController?.delegate = self

        let preview = AVCaptureVideoPreviewLayer(session: captureSession)
        preview.videoGravity = .resizeAspectFill
        preview.frame = view.bounds
        view.layer.addSublayer(preview)
        previewLayer = preview

        maskView.frame = view.bounds
        maskView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(maskView)

        setupChrome()
        checkCameraAndStart()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        previewLayer?.frame = view.bounds
        let side = min(view.bounds.width, view.bounds.height) * 0.68
        let clamped = min(max(side, 220), 300)
        let box = CGRect(
            x: (view.bounds.width - clamped) * 0.5,
            y: (view.bounds.height - clamped) * 0.44,
            width: clamped,
            height: clamped
        )
        maskView.boxRect = box
        updateVideoOrientation()
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        stopCapture()
    }

    private func setupChrome() {
        let closeBtn = UIButton(type: .system)
        closeBtn.setImage(UIImage(systemName: "xmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 16, weight: .semibold)), for: .normal)
        closeBtn.tintColor = .white
        closeBtn.backgroundColor = UIColor.white.withAlphaComponent(0.16)
        closeBtn.layer.cornerRadius = 20
        closeBtn.translatesAutoresizingMaskIntoConstraints = false
        closeBtn.addAction(UIAction { [weak self] _ in self?.finish(status: 0, payload: nil) }, for: .touchUpInside)

        let titleLabel = UILabel()
        titleLabel.text = chinese ? "扫一扫" : "Scan QR Code"
        titleLabel.textColor = .white
        titleLabel.font = .systemFont(ofSize: 18, weight: .semibold)
        titleLabel.translatesAutoresizingMaskIntoConstraints = false

        statusLabel.text = chinese ? "将设备配对码、快传房间码或登录二维码放入框内" : "Align a device, ScanDrop, or login QR code in the frame"
        statusLabel.textColor = UIColor.white.withAlphaComponent(0.88)
        statusLabel.font = .systemFont(ofSize: 13.5, weight: .medium)
        statusLabel.textAlignment = .center
        statusLabel.numberOfLines = 2
        statusLabel.translatesAutoresizingMaskIntoConstraints = false

        fallbackLabel.textColor = UIColor.white.withAlphaComponent(0.82)
        fallbackLabel.font = .systemFont(ofSize: 14, weight: .medium)
        fallbackLabel.textAlignment = .center
        fallbackLabel.numberOfLines = 3
        fallbackLabel.isHidden = true
        fallbackLabel.translatesAutoresizingMaskIntoConstraints = false

        configurePillButton(torchButton, symbol: "flashlight.off.fill", title: chinese ? "手电筒" : "Torch")
        torchButton.addAction(UIAction { [weak self] _ in self?.toggleTorch() }, for: .touchUpInside)
        torchButton.isHidden = true

        configurePillButton(albumButton, symbol: "photo.on.rectangle", title: chinese ? "相册识别" : "Photos")
        albumButton.addAction(UIAction { [weak self] _ in self?.openPhotoPicker() }, for: .touchUpInside)

        let actionStack = UIStackView(arrangedSubviews: [torchButton, albumButton])
        actionStack.axis = .horizontal
        actionStack.spacing = 16
        actionStack.alignment = .center
        actionStack.translatesAutoresizingMaskIntoConstraints = false

        view.addSubview(closeBtn)
        view.addSubview(titleLabel)
        view.addSubview(fallbackLabel)
        view.addSubview(statusLabel)
        view.addSubview(actionStack)

        NSLayoutConstraint.activate([
            closeBtn.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 12),
            closeBtn.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 16),
            closeBtn.widthAnchor.constraint(equalToConstant: 40),
            closeBtn.heightAnchor.constraint(equalToConstant: 40),

            titleLabel.centerYAnchor.constraint(equalTo: closeBtn.centerYAnchor),
            titleLabel.centerXAnchor.constraint(equalTo: view.centerXAnchor),

            fallbackLabel.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            fallbackLabel.centerYAnchor.constraint(equalTo: view.centerYAnchor, constant: -24),
            fallbackLabel.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 32),
            fallbackLabel.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -32),

            actionStack.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            actionStack.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor, constant: -28),

            statusLabel.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 24),
            statusLabel.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -24),
            statusLabel.bottomAnchor.constraint(equalTo: actionStack.topAnchor, constant: -20),
        ])
    }

    private func configurePillButton(_ btn: UIButton, symbol: String, title: String) {
        var config = UIButton.Configuration.filled()
        config.baseBackgroundColor = UIColor.white.withAlphaComponent(0.18)
        config.baseForegroundColor = .white
        config.cornerStyle = .capsule
        config.image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .semibold))
        config.imagePadding = 8
        config.contentInsets = NSDirectionalEdgeInsets(top: 11, leading: 18, bottom: 11, trailing: 18)
        config.title = title
        btn.configuration = config
    }

    private func checkCameraAndStart() {
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized:
            startCapture()
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .video) { [weak self] granted in
                DispatchQueue.main.async {
                    guard let self else { return }
                    if granted {
                        self.startCapture()
                    } else {
                        self.showCameraFallback(self.chinese ? "未授予相机权限，可在系统设置中开启，或直接点下方「相册识别」导入二维码图片。" : "Camera access denied. Enable it in Settings or pick a QR photo below.")
                    }
                }
            }
        default:
            showCameraFallback(chinese ? "未授予相机权限，可在系统设置中开启，或直接点下方「相册识别」导入二维码图片。" : "Camera access denied. Enable it in Settings or pick a QR photo below.")
        }
    }

    private func showCameraFallback(_ text: String) {
        fallbackLabel.text = text
        fallbackLabel.isHidden = false
        torchButton.isHidden = true
    }

    private func startCapture() {
        let shouldConfigure = !sessionConfigured
        if shouldConfigure {
            sessionConfigured = true
        }
        let queue = sessionQueue
        let session = captureSession
        queue.async { [weak self] in
            guard let self else { return }
            if shouldConfigure {
                guard let device = AVCaptureDevice.default(for: .video),
                      let input = try? AVCaptureDeviceInput(device: device),
                      session.canAddInput(input) else {
                    DispatchQueue.main.async {
                        self.sessionConfigured = false
                        self.showCameraFallback(self.chinese ? "当前设备无可用相机，请点下方「相册识别」导入二维码图片。" : "Camera is unavailable on this device. Choose a QR photo below.")
                    }
                    return
                }
                session.beginConfiguration()
                session.addInput(input)
                let output = AVCaptureMetadataOutput()
                if session.canAddOutput(output) {
                    session.addOutput(output)
                    output.setMetadataObjectsDelegate(self, queue: DispatchQueue.main)
                    if output.availableMetadataObjectTypes.contains(.qr) {
                        output.metadataObjectTypes = [.qr]
                    }
                }
                session.commitConfiguration()
                let hasTorch = device.hasTorch
                DispatchQueue.main.async {
                    self.torchButton.isHidden = !hasTorch
                    self.updateVideoOrientation()
                }
            }
            if !session.isRunning {
                session.startRunning()
            }
        }
    }

    private func stopCapture() {
        setTorch(false)
        let session = captureSession
        sessionQueue.async {
            if session.isRunning {
                session.stopRunning()
            }
        }
    }

    private func updateVideoOrientation() {
        guard let conn = previewLayer?.connection else { return }
        if #available(iOS 17.0, *) {
            let angle: CGFloat
            switch view.window?.windowScene?.interfaceOrientation {
            case .landscapeLeft: angle = 180
            case .landscapeRight: angle = 0
            case .portraitUpsideDown: angle = 270
            default: angle = 90
            }
            if conn.isVideoRotationAngleSupported(angle) {
                conn.videoRotationAngle = angle
            }
        }
    }

    private func toggleTorch() {
        setTorch(!torchOn)
    }

    private func setTorch(_ on: Bool) {
        guard let device = AVCaptureDevice.default(for: .video), device.hasTorch else { return }
        do {
            try device.lockForConfiguration()
            device.torchMode = on ? .on : .off
            device.unlockForConfiguration()
            torchOn = on
            var cfg = torchButton.configuration
            cfg?.image = UIImage(systemName: on ? "flashlight.on.fill" : "flashlight.off.fill",
                                 withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .semibold))
            cfg?.baseBackgroundColor = on ? UIColor.systemBlue.withAlphaComponent(0.75) : UIColor.white.withAlphaComponent(0.18)
            torchButton.configuration = cfg
        } catch {
            // ignore torch hardware failure
        }
    }

    private func openPhotoPicker() {
        var config = PHPickerConfiguration()
        config.filter = .images
        config.selectionLimit = 1
        let picker = PHPickerViewController(configuration: config)
        picker.delegate = self
        present(picker, animated: true)
    }

    nonisolated func metadataOutput(_ output: AVCaptureMetadataOutput,
                                    didOutput metadataObjects: [AVMetadataObject],
                                    from connection: AVCaptureConnection) {
        guard let obj = metadataObjects.first as? AVMetadataMachineReadableCodeObject,
              obj.type == .qr,
              let value = obj.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
              !value.isEmpty else { return }
        DispatchQueue.main.async { [weak self] in
            guard let self, !self.finished else { return }
            let gen = UINotificationFeedbackGenerator()
            gen.notificationOccurred(.success)
            self.finish(status: 1, payload: value)
        }
    }

    nonisolated func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        DispatchQueue.main.async {
            picker.dismiss(animated: true)
            guard let provider = results.first?.itemProvider else { return }
            let handleImage: (UIImage?) -> Void = { [weak self] image in
                DispatchQueue.global(qos: .userInitiated).async {
                    let decoded = image.flatMap { decodeQrFromImage($0) }
                    DispatchQueue.main.async {
                        guard let self, !self.finished else { return }
                        if let decoded, !decoded.isEmpty {
                            let gen = UINotificationFeedbackGenerator()
                            gen.notificationOccurred(.success)
                            self.finish(status: 1, payload: decoded)
                        } else {
                            self.statusLabel.text = self.chinese ? "未在图片中识别到二维码，请换一张更清晰的图片" : "No QR code found in the selected photo"
                        }
                    }
                }
            }
            if provider.canLoadObject(ofClass: UIImage.self) {
                provider.loadObject(ofClass: UIImage.self) { obj, _ in
                    handleImage(obj as? UIImage)
                }
            } else {
                provider.loadDataRepresentation(forTypeIdentifier: "public.image") { data, _ in
                    handleImage(data.flatMap { UIImage(data: $0) })
                }
            }
        }
    }

    func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
        completeOnce(status: 0, payload: nil)
    }

    private func finish(status: Int32, payload: String?) {
        guard !finished else { return }
        stopCapture()
        dismiss(animated: true) { [weak self] in
            self?.completeOnce(status: status, payload: payload)
        }
    }

    private func completeOnce(status: Int32, payload: String?) {
        guard !finished else { return }
        finished = true
        onComplete(status, payload)
    }
}

private func invokeQrCallback(_ cb: YunshuQrCallback?, _ ctx: UnsafeMutableRawPointer?, _ status: Int32, _ text: String?) {
    guard let cb else { return }
    if let text, let data = text.data(using: .utf8), !data.isEmpty {
        data.withUnsafeBytes { raw in
            cb(ctx, status, raw.bindMemory(to: UInt8.self).baseAddress, data.count)
        }
    } else {
        cb(ctx, status, nil, 0)
    }
}

@MainActor
@_cdecl("yunshu_ios_scan_qr")
public func yunshuIOSScanQR(_ rawController: UnsafeMutableRawPointer?, _ chinese: Int32,
                            _ ctx: UnsafeMutableRawPointer?, _ cb: YunshuQrCallback?) {
    let preferred = rawController.map { Unmanaged<UIViewController>.fromOpaque($0).takeUnretainedValue() }
    guard let presenter = yunshuTopViewController(from: preferred) else {
        invokeQrCallback(cb, ctx, -1, "Unable to present QR scanner")
        return
    }
    let scanner = YunshuQrScannerController(chinese: chinese != 0) { status, payload in
        invokeQrCallback(cb, ctx, status, payload)
    }
    presenter.present(scanner, animated: true)
}

@MainActor
@_cdecl("yunshu_ios_share_file")
public func yunshuIOSShareFile(_ rawController: UnsafeMutableRawPointer?, _ rawPath: UnsafePointer<CChar>?) -> Int32 {
    guard let rawPath else { return 0 }
    let path = String(cString: rawPath)
    guard FileManager.default.fileExists(atPath: path) else { return 0 }
    let preferred = rawController.map { Unmanaged<UIViewController>.fromOpaque($0).takeUnretainedValue() }
    guard let presenter = yunshuTopViewController(from: preferred) else { return 0 }
    let url = URL(fileURLWithPath: path)
    let sheet = UIActivityViewController(activityItems: [url], applicationActivities: nil)
    if let pop = sheet.popoverPresentationController {
        pop.sourceView = presenter.view
        pop.sourceRect = CGRect(x: presenter.view.bounds.midX, y: presenter.view.bounds.midY, width: 1, height: 1)
        pop.permittedArrowDirections = []
    }
    presenter.present(sheet, animated: true)
    return 1
}

@MainActor
@_cdecl("yunshu_ios_open_url")
public func yunshuIOSOpenURL(_ rawUrl: UnsafePointer<CChar>?) -> Int32 {
    guard let rawUrl,
          let url = URL(string: String(cString: rawUrl)),
          let scheme = url.scheme?.lowercased(),
          scheme == "http" || scheme == "https" else { return 0 }
    UIApplication.shared.open(url, options: [:], completionHandler: nil)
    return 1
}

@MainActor
@_cdecl("yunshu_ios_set_theme")
public func yunshuIOSSetTheme(_ mode: Int32) {
    let style: UIUserInterfaceStyle
    switch mode {
    case 1: style = .light
    case 2: style = .dark
    default: style = .unspecified
    }
    for scene in UIApplication.shared.connectedScenes {
        guard let windowScene = scene as? UIWindowScene else { continue }
        for window in windowScene.windows {
            window.overrideUserInterfaceStyle = style
        }
    }
}

@MainActor
@_cdecl("yunshu_ios_haptic")
public func yunshuIOSHaptic(_ kind: Int32) {
    switch kind {
    case 1:
        let g = UIImpactFeedbackGenerator(style: .light)
        g.impactOccurred()
    case 2:
        let g = UIImpactFeedbackGenerator(style: .medium)
        g.impactOccurred()
    default:
        let g = UISelectionFeedbackGenerator()
        g.selectionChanged()
    }
}

private func copyUtf8(_ text: String, into buffer: UnsafeMutablePointer<UInt8>?, capacity: Int) -> Int32 {
    guard let buffer, capacity > 0, let data = text.data(using: .utf8) else { return -1 }
    let count = min(data.count, capacity)
    data.copyBytes(to: buffer, count: count)
    return Int32(count)
}

@_cdecl("yunshu_ios_device_name")
public func yunshuIOSDeviceName(_ buffer: UnsafeMutablePointer<UInt8>?, _ capacity: Int) -> Int32 {
    let name: String
    if Thread.isMainThread {
        name = MainActor.assumeIsolated { UIDevice.current.name }
    } else {
        name = DispatchQueue.main.sync { MainActor.assumeIsolated { UIDevice.current.name } }
    }
    return copyUtf8(name, into: buffer, capacity: capacity)
}

@_cdecl("yunshu_ios_os_name")
public func yunshuIOSOSName(_ buffer: UnsafeMutablePointer<UInt8>?, _ capacity: Int) -> Int32 {
    let os: String
    if Thread.isMainThread {
        os = MainActor.assumeIsolated { "\(UIDevice.current.systemName) \(UIDevice.current.systemVersion)" }
    } else {
        os = DispatchQueue.main.sync { MainActor.assumeIsolated { "\(UIDevice.current.systemName) \(UIDevice.current.systemVersion)" } }
    }
    return copyUtf8(os, into: buffer, capacity: capacity)
}

@MainActor
@_cdecl("yunshu_ios_clipboard_read")
public func yunshuIOSClipboardRead(_ buffer: UnsafeMutablePointer<UInt8>?, _ capacity: Int) -> Int32 {
    guard UIPasteboard.general.hasStrings,
          let text = UIPasteboard.general.string else { return -1 }
    return copyUtf8(text, into: buffer, capacity: capacity)
}

@_cdecl("yunshu_ios_clipboard_write")
public func yunshuIOSClipboardWrite(_ utf8: UnsafePointer<UInt8>?, _ len: Int) {
    let text: String
    if let utf8, len > 0 {
        let data = Data(bytes: utf8, count: len)
        text = String(data: data, encoding: .utf8) ?? ""
    } else {
        text = ""
    }
    DispatchQueue.main.async {
        MainActor.assumeIsolated {
            UIPasteboard.general.string = text
            yunshuLastWriteChangeCount = Int64(UIPasteboard.general.changeCount)
        }
    }
}

@_cdecl("yunshu_ios_clipboard_poll_async")
public func yunshuIOSClipboardPollAsync(_ lastKnownCount: Int64,
                                        _ ctx: UnsafeMutableRawPointer?,
                                        _ cb: YunshuClipboardCallback?) {
    guard let cb else { return }
    let ctxAddr = ctx.map { UInt(bitPattern: $0) } ?? 0
    DispatchQueue.main.async {
        MainActor.assumeIsolated {
            let ptr = ctxAddr == 0 ? nil : UnsafeMutableRawPointer(bitPattern: ctxAddr)
            let count = Int64(UIPasteboard.general.changeCount)
            if lastKnownCount < 0 || count == lastKnownCount || count == yunshuLastWriteChangeCount {
                cb(ptr, count, nil, 0)
                return
            }
            if UIPasteboard.general.hasStrings,
               let text = UIPasteboard.general.string,
               let data = text.data(using: .utf8),
               !data.isEmpty {
                data.withUnsafeBytes { raw in
                    cb(ptr, count, raw.bindMemory(to: UInt8.self).baseAddress, data.count)
                }
            } else {
                cb(ptr, count, nil, 0)
            }
        }
    }
}
