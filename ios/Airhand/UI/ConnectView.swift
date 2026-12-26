import SwiftUI
import UIKit

/// 首页（远程）：输入 6 位控制码，或者从“我的设备”里点一下就连
struct ConnectView: View {
    @Bindable var app: AppModel
    @State private var digits = ""
    @FocusState private var focused: Bool
    @State private var renaming: SavedDevice?
    @State private var newName = ""
    @State private var deleting: SavedDevice?

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    header
                    if app.settings.server.trimmingCharacters(in: .whitespaces).isEmpty {
                        setupCard
                    }
                    if let s = app.session, s.phase == .live, !app.showingSession {
                        liveCard(s)
                    }
                    codeCard
                    devices
                }
                .padding(.horizontal, 20)
                .padding(.bottom, 32)
                .frame(maxWidth: 640)
                .frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)
            .background(background)
            .toolbar(.hidden, for: .navigationBar)
        }
        .alert(L.t("rename"), isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } })) {
            TextField(L.t("device_name_placeholder"), text: $newName)
            Button(L.t("save")) {
                if let d = renaming { app.devices.rename(d.code, to: newName) }
                renaming = nil
            }
            Button(L.t("cancel"), role: .cancel) { renaming = nil }
        }
        .confirmationDialog(L.t("device_delete_title"), isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
                            titleVisibility: .visible, presenting: deleting) { d in
            Button(L.t("delete"), role: .destructive) { delete(d) }
        } message: { d in
            Text(L.t("device_delete_text", d.title))
        }
    }

    private var background: some View {
        Theme.bg.ignoresSafeArea()
    }

    private var header: some View {
        HStack(alignment: .center) {
            HStack(spacing: 10) {
                Image("Logo").resizable().frame(width: 30, height: 30).clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                Text("AirHand").font(.system(size: 22, weight: .bold)).tracking(-0.3).foregroundStyle(Theme.text)
            }
            Spacer()
            Button {
                if case .disconnected = app.controller.server {
                    app.tab = .settings
                }
            } label: {
                ServerPill(app: app)
            }
            .buttonStyle(.plain)
        }
        .padding(.top, 10)
    }

    private var setupCard: some View {
        Card {
            VStack(alignment: .leading, spacing: 10) {
                Label(L.t("setup_server_title"), systemImage: "server.rack").font(.headline).foregroundStyle(Theme.text)
                Text(L.t("setup_server_body")).font(.subheadline).foregroundStyle(Theme.sub)
                Button(L.t("go_settings")) { app.tab = .settings }.buttonStyle(SecondaryButtonStyle(tint: Theme.c3))
            }
        }
    }

    private func liveCard(_ s: RemoteSession) -> some View {
        Button { app.showingSession = true } label: {
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color.white.opacity(0.16))
                    Image(systemName: s.os.symbol).font(.system(size: 18, weight: .medium)).foregroundStyle(.white)
                }
                .frame(width: 40, height: 40)
                VStack(alignment: .leading, spacing: 2) {
                    Text(s.hostName).font(.headline).foregroundStyle(.white)
                    Text(L.t("session_live_card")).font(.caption).foregroundStyle(.white.opacity(0.85))
                }
                Spacer()
                Image(systemName: "arrow.up.left.and.arrow.down.right").font(.subheadline.weight(.semibold)).foregroundStyle(.white)
            }
            .padding(14)
            .background(Theme.cobalt, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
        .buttonStyle(.plain)
    }

    // ── 控制码 ──

    private var connecting: Bool { app.connectingCode != nil && app.connectingCode == Code.parse(digits) }

    private var codeCard: some View {
        Card(padding: 20) {
            VStack(alignment: .leading, spacing: 16) {
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(L.t("connect_title")).font(.headline.weight(.semibold)).foregroundStyle(Theme.text)
                        Text(Locale.preferredLanguages.first?.hasPrefix("zh") == true
                             ? "打开电脑上的 AirHand 即可看到 6 位控制码"
                             : "Open AirHand on your PC to see its 6-digit code")
                            .font(.caption)
                            .foregroundStyle(Theme.sub)
                    }
                    Spacer()
                    if !digits.isEmpty && !connecting {
                        Button {
                            digits = ""
                            app.connectError = nil
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .font(.body)
                                .foregroundStyle(Theme.faint)
                        }
                        .buttonStyle(.plain)
                    }
                }
                CodeBoxes(digits: digits, focused: focused, error: app.connectError != nil)
                    .contentShape(Rectangle())
                    .onTapGesture { focused = true }
                    .overlay {
                        TextField("", text: $digits)
                            .keyboardType(.numberPad)
                            .textContentType(.oneTimeCode)
                            .focused($focused)
                            .opacity(0.01)
                            .onChange(of: digits) { _, v in onDigits(v) }
                    }
                if let e = app.connectError {
                    Label(e, systemImage: "exclamationmark.circle.fill")
                        .font(.footnote).foregroundStyle(Theme.bad)
                        .fixedSize(horizontal: false, vertical: true)
                        .transition(.opacity)
                }
                HStack(spacing: 10) {
                    PasteButton(payloadType: String.self) { strings in
                        guard let code = strings.lazy.compactMap({ Code.find($0) }).first else {
                            DispatchQueue.main.async { app.show(L.t("connect_no_code_in_clipboard")) }
                            return
                        }
                        DispatchQueue.main.async { digits = code }
                    }
                    .labelStyle(.titleAndIcon)
                    .buttonBorderShape(.roundedRectangle(radius: 12))
                    .tint(Theme.cobalt)
                    Button {
                        if connecting { app.closeSession() } else { submit() }
                    } label: {
                        HStack(spacing: 8) {
                            if connecting { ProgressView().tint(Theme.studioAccentFg) }
                            Text(connecting ? L.t("connecting") : L.t("connect"))
                        }
                    }
                    .buttonStyle(PrimaryButtonStyle(enabled: Code.parse(digits) != nil))
                    .disabled(Code.parse(digits) == nil)
                }
                Text(Locale.preferredLanguages.first?.hasPrefix("zh") == true
                     ? "配对过的电脑在线即可一键直连，无需每次输入控制码"
                     : "Paired computers connect with one tap while online")
                    .font(.caption2)
                    .foregroundStyle(Theme.sub)
            }
        }
        .animation(.easeInOut(duration: 0.2), value: app.connectError)
    }

    private func onDigits(_ v: String) {
        let clean = String(v.filter { $0.isASCII && $0.isNumber }.prefix(6))
        if clean != v { digits = clean; return }
        if app.connectError != nil { app.connectError = nil }
        if clean.count == 6 { submit() }
    }

    private func submit() {
        guard let code = Code.parse(digits) else {
            if digits.count == 6 { app.connectError = L.t("problem_invalid_code") }
            return
        }
        focused = false
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        app.connect(code: code)
    }

    private var remoteDevices: [SavedDevice] {
        let currentCode = app.sharing ? app.hostLive?.code.map { String($0) } : nil
        let localCode = currentCode ?? SavedHostCode.load().map { String($0.code) }
        return DeviceStore.excludingLocal(app.devices.list, code: localCode, hostKey: IdentityStore.publicKey)
    }

    // ── 我的设备 ──

    @ViewBuilder
    private var devices: some View {
        let devices = remoteDevices
        VStack(alignment: .leading, spacing: 10) {
            SectionTitle(text: L.t("my_devices"))
            if devices.isEmpty {
                Card {
                    HStack(spacing: 12) {
                        Image(systemName: "sparkles.tv").font(.title2).foregroundStyle(Theme.faint)
                        Text(L.t("my_devices_empty")).font(.subheadline).foregroundStyle(Theme.sub)
                    }
                }
            } else {
                LazyVGrid(
                    columns: [GridItem(.adaptive(minimum: 158, maximum: 280), spacing: 12)],
                    spacing: 12
                ) {
                    ForEach(devices) { d in
                        DeviceRow(app: app, device: d)
                            .contextMenu {
                                Button { newName = d.title; renaming = d } label: { Label(L.t("rename"), systemImage: "pencil") }
                                Button {
                                    UIPasteboard.general.string = Code.format(d.code)
                                    app.show(L.t("copied"))
                                } label: { Label(L.t("copy_code"), systemImage: "doc.on.doc") }
                                Button(role: .destructive) { deleting = d } label: { Label(L.t("delete"), systemImage: "trash") }
                            }
                    }
                }
            }
        }
    }

    private func delete(_ d: SavedDevice) {
        if app.session?.code == d.code { app.closeSession() }
        Task { _ = await app.unlockVault.remove(code: d.code) }
        app.devices.remove(d.code)
        app.show(L.t("device_deleted", d.title), action: L.t("undo")) { app.devices.restore(d) }
    }
}

/// 6 个数字格子
struct CodeBoxes: View {
    let digits: String
    let focused: Bool
    let error: Bool

    var body: some View {
        HStack(spacing: 8) {
            ForEach(0..<6, id: \.self) { i in
                let ch = i < digits.count ? String(digits[digits.index(digits.startIndex, offsetBy: i)]) : ""
                let active = focused && i == min(digits.count, 5)
                ZStack {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(Theme.cardHi)
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .stroke(error ? Theme.bad : (active ? Theme.cobalt : Theme.stroke), lineWidth: active || error ? 1.5 : 1)
                    Text(ch).font(.system(size: 24, weight: .semibold, design: .monospaced)).monospacedDigit().foregroundStyle(Theme.text)
                    if active && ch.isEmpty {
                        RoundedRectangle(cornerRadius: 1).fill(Theme.cobalt).frame(width: 2, height: 22)
                            .modifier(Blink())
                    }
                }
                .frame(height: 54)
                if i == 2 { Spacer().frame(width: 6) }
            }
        }
    }
}

private struct Blink: ViewModifier {
    @State private var on = true
    func body(content: Content) -> some View {
        content.opacity(on ? 1 : 0).onAppear {
            withAnimation(.easeInOut(duration: 0.55).repeatForever()) { on = false }
        }
    }
}

/// 与服务器的连接状态
struct ServerPill: View {
    let app: AppModel

    var body: some View {
        switch app.controller.server {
        case .connected: StatusPill(color: Theme.good, text: L.t("server_online"))
        case .connecting: StatusPill(color: Theme.warn, text: L.t("server_connecting"), spinning: true)
        case .disconnected: StatusPill(color: Theme.bad, text: L.t("server_offline"))
        }
    }
}

/// “我的设备”里的一行
struct DeviceRow: View {
    let app: AppModel
    let device: SavedDevice

    private var session: RemoteSession? { app.session?.code == device.code ? app.session : nil }

    private var waiting: Bool {
        if case .waitingHost = session?.phase { return true }
        return false
    }

    private var connecting: Bool { app.connectingCode == device.code }

    private var isLive: Bool {
        session?.phase == .live
    }

    var body: some View {
        Button {
            if waiting { return }
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            app.connect(code: device.code)
        } label: {
            VStack(alignment: .leading, spacing: 10) {
                ZStack(alignment: .topLeading) {
                    DeviceArtworkPlate(
                        os: device.hostOs,
                        name: device.title,
                        live: isLive || !waiting,
                        cornerRadius: 12,
                        contentPadding: 8
                    )
                    .aspectRatio(16 / 10, contentMode: .fit)

                    if isLive || waiting {
                        HStack(spacing: 5) {
                            Circle()
                                .fill(isLive ? Theme.good : Theme.warn)
                                .frame(width: 6, height: 6)
                            Text(isLive ? L.t("session_live_card") : L.t("device_waiting"))
                                .font(.system(size: 10, weight: .semibold))
                                .foregroundStyle(.white)
                                .lineLimit(1)
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background(Color(hex: 0x0F172A, alpha: 0.72), in: Capsule())
                        .padding(7)
                    }
                }

                HStack(alignment: .center, spacing: 6) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(device.title)
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(Theme.text)
                            .lineLimit(1)
                        Text([Code.format(device.code), device.hostOs.isEmpty ? relativeTime(device.lastConnected) : device.hostOs]
                            .filter { !$0.isEmpty }.joined(separator: " · "))
                            .font(.system(size: 11.5))
                            .monospacedDigit()
                            .foregroundStyle(Theme.sub)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 4)
                    if connecting {
                        ProgressView().controlSize(.small).tint(Theme.cobalt)
                    } else if waiting {
                        Button(L.t("cancel")) { app.closeSession() }
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(Theme.sub)
                    }
                }
                .padding(.horizontal, 3)
                .padding(.bottom, 2)
            }
            .padding(10)
            .background(Theme.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .stroke(
                        isLive ? Theme.good.opacity(0.48) : (waiting ? Theme.warn.opacity(0.5) : Theme.stroke),
                        lineWidth: 1
                    )
            )
            .shadow(color: .black.opacity(0.03), radius: 6, y: 2)
        }
        .buttonStyle(.plain)
    }
}

/// 输入配对码（对方要求配对、或者对方的身份变了）
struct PairingSheet: View {
    let app: AppModel
    let request: AppModel.PairingRequest
    @State private var code = ""
    @FocusState private var focused: Bool
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack {
                Text(L.t("pairing_title")).font(.title2.weight(.bold)).foregroundStyle(Theme.text)
                Spacer()
                Button { dismiss() } label: { Image(systemName: "xmark.circle.fill").font(.title2).foregroundStyle(Theme.faint) }
            }
            Label(Messages.problem(request.problem), systemImage: request.problem.kind == "hostKeyChanged" ? "exclamationmark.shield.fill" : "lock.shield.fill")
                .font(.subheadline)
                .foregroundStyle(request.problem.kind == "pairingRequired" ? Theme.sub : Theme.warn)
                .fixedSize(horizontal: false, vertical: true)
            CodeBoxes(digits: code, focused: focused, error: false)
                .contentShape(Rectangle())
                .onTapGesture { focused = true }
                .overlay {
                    TextField("", text: $code).keyboardType(.numberPad).textContentType(.oneTimeCode).focused($focused).opacity(0.01)
                        .onChange(of: code) { _, v in
                            let c = String(v.filter { $0.isASCII && $0.isNumber }.prefix(6))
                            if c != v { code = c } else if c.count == 6 { submit() }
                        }
                }
            Text(L.t("pairing_hint")).font(.footnote).foregroundStyle(Theme.sub)
            Button(L.t("connect")) { submit() }
                .buttonStyle(PrimaryButtonStyle(enabled: code.count == 6))
                .disabled(code.count != 6)
            Spacer()
        }
        .padding(24)
        .background(Theme.bg.ignoresSafeArea())
        .onAppear { focused = true }
    }

    private func submit() {
        guard code.count == 6 else { return }
        dismiss()
        app.connect(code: request.code, pairing: code)
    }
}
