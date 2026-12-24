import SwiftUI
import UIKit

/// AirHand Client Studio · iOS 设计令牌
/// 1:1 对齐桌面端 Ceramic Daylight White（浅色默认）与 Carbon Dark（深色模式）1px Swiss Grid 工业极简视觉。
enum Theme {
    private static func dynamic(light: UInt32, dark: UInt32, lightAlpha: CGFloat = 1, darkAlpha: CGFloat = 1) -> Color {
        Color(UIColor { traits in
            let hex = traits.userInterfaceStyle == .dark ? dark : light
            let alpha = traits.userInterfaceStyle == .dark ? darkAlpha : lightAlpha
            return UIColor(
                red: CGFloat((hex >> 16) & 0xff) / 255,
                green: CGFloat((hex >> 8) & 0xff) / 255,
                blue: CGFloat(hex & 0xff) / 255,
                alpha: alpha
            )
        })
    }

    // ── Studio 核心语义色板 ──
    static let bg = dynamic(light: 0xF5F6F8, dark: 0x0B0C0E)
    static let card = dynamic(light: 0xFFFFFF, dark: 0x141518)
    static let cardHi = dynamic(light: 0xF2F4F7, dark: 0x1C1E22)
    static let stroke = dynamic(light: 0xE4E7EC, dark: 0x27292E)
    static let borderHover = dynamic(light: 0xD0D5DD, dark: 0x363942)
    static let text = dynamic(light: 0x101828, dark: 0xF3F4F6)
    static let sub = dynamic(light: 0x475467, dark: 0xA1A7B3)
    static let faint = dynamic(light: 0x667085, dark: 0x6B7280)

    // ── Studio 主按钮 & 强调色（陶瓷黑 / 碳白高对比 + Studio Cobalt） ──
    static let studioAccent = dynamic(light: 0x111827, dark: 0xF3F4F6)
    static let studioAccentFg = dynamic(light: 0xFFFFFF, dark: 0x0B0C0E)
    static let cobalt = dynamic(light: 0x2563EB, dark: 0x3B82F6)
    static let cobaltSoft = dynamic(light: 0xEFF6FF, dark: 0x3B82F6, lightAlpha: 1.0, darkAlpha: 0.16)

    // ── 兼容既有子视图引用（统一收拢至 Studio Cobalt 色系，去除橙黄渐变） ──
    static let c1 = cobalt
    static let c2 = dynamic(light: 0x1D4ED8, dark: 0x60A5FA)
    static let c3 = cobalt
    static let accent = cobalt

    // ── 链路与告警语义色 ──
    static let good = dynamic(light: 0x059669, dark: 0x10B981)
    static let goodBg = dynamic(light: 0xECFDF5, dark: 0x10B981, lightAlpha: 1.0, darkAlpha: 0.14)
    static let warn = dynamic(light: 0xD97706, dark: 0xF59E0B)
    static let warnBg = dynamic(light: 0xFFFBEB, dark: 0xF59E0B, lightAlpha: 1.0, darkAlpha: 0.14)
    static let bad = dynamic(light: 0xDC2626, dark: 0xEF4444)
    static let badBg = dynamic(light: 0xFEF2F2, dark: 0xEF4444, lightAlpha: 1.0, darkAlpha: 0.14)

    static let gradient = LinearGradient(colors: [cobalt, dynamic(light: 0x1D4ED8, dark: 0x2563EB)], startPoint: .topLeading, endPoint: .bottomTrailing)
    static let softGradient = LinearGradient(colors: [cobaltSoft, cobaltSoft], startPoint: .topLeading, endPoint: .bottomTrailing)
}

extension Color {
    init(hex: UInt32, alpha: Double = 1) {
        self.init(.sRGB, red: Double((hex >> 16) & 0xff) / 255, green: Double((hex >> 8) & 0xff) / 255,
                  blue: Double(hex & 0xff) / 255, opacity: alpha)
    }
}

/// AirHand Studio 1px 精密卡片
struct Card<Content: View>: View {
    var padding: CGFloat = 16
    @ViewBuilder var content: Content

    var body: some View {
        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Theme.card, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Theme.stroke, lineWidth: 1))
            .shadow(color: .black.opacity(0.03), radius: 6, y: 2)
    }
}

struct SectionTitle: View {
    let text: String
    var body: some View {
        Text(text)
            .font(.caption.weight(.semibold))
            .foregroundStyle(Theme.faint)
            .tracking(0.4)
            .textCase(.uppercase)
            .padding(.horizontal, 4)
    }
}

/// Studio 高对比主按钮（日间深黑 / 夜间陶瓷白）
struct PrimaryButtonStyle: ButtonStyle {
    var enabled = true
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(Theme.studioAccentFg)
            .frame(maxWidth: .infinity, minHeight: 48)
            .background(Theme.studioAccent.opacity(enabled ? 1 : 0.35), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .scaleEffect(configuration.isPressed ? 0.985 : 1)
            .opacity(configuration.isPressed ? 0.92 : 1)
            .animation(.spring(duration: 0.18), value: configuration.isPressed)
    }
}

struct SecondaryButtonStyle: ButtonStyle {
    var tint: Color = Theme.text
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.subheadline.weight(.medium))
            .foregroundStyle(tint)
            .padding(.horizontal, 14)
            .frame(minHeight: 40)
            .background(Theme.card, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Theme.borderHover, lineWidth: 1))
            .scaleEffect(configuration.isPressed ? 0.98 : 1)
            .animation(.spring(duration: 0.18), value: configuration.isPressed)
    }
}

/// 状态小圆点 + 文字（1px Studio 胶囊）
struct StatusPill: View {
    let color: Color
    let text: String
    var spinning = false

    var body: some View {
        HStack(spacing: 6) {
            if spinning {
                ProgressView().controlSize(.mini).tint(color)
            } else {
                Circle().fill(color).frame(width: 7, height: 7)
            }
            Text(text).font(.caption.weight(.medium)).foregroundStyle(Theme.sub).lineLimit(1)
        }
        .padding(.horizontal, 10).padding(.vertical, 6)
        .background(Theme.card, in: Capsule())
        .overlay(Capsule().stroke(Theme.stroke, lineWidth: 1))
    }
}

/// 设备图标（工业灰底 + 1px 描边 + 清晰系统符号）
struct DeviceIcon: View {
    let os: OsKind
    var size: CGFloat = 42

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: size * 0.24, style: .continuous).fill(Theme.cardHi)
            RoundedRectangle(cornerRadius: size * 0.24, style: .continuous).stroke(Theme.stroke, lineWidth: 1)
            Image(systemName: os.symbol).font(.system(size: size * 0.42, weight: .medium)).foregroundStyle(Theme.text)
        }
        .frame(width: size, height: size)
    }
}

/// 底部弹出的提示条（自适应陶瓷白/碳黑高对比浮层）
struct ToastView: View {
    let toast: AppModel.Toast
    let action: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            Text(toast.text).font(.subheadline.weight(.medium)).foregroundStyle(Theme.text).lineLimit(3)
            if let a = toast.action {
                Spacer(minLength: 4)
                Button(a, action: action).font(.subheadline.weight(.semibold)).foregroundStyle(Theme.cobalt)
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 12)
        .background(Theme.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Theme.borderHover, lineWidth: 1))
        .shadow(color: .black.opacity(0.14), radius: 14, y: 6)
        .padding(.horizontal, 16)
    }
}

/// 在任意视图上叠一个提示条（AppModel.toast），几秒后自动消失
struct ToastHost: ViewModifier {
    @Bindable var app: AppModel

    func body(content: Content) -> some View {
        content.overlay(alignment: .bottom) {
            if let t = app.toast {
                ToastView(toast: t) {
                    app.toastAction?()
                    app.toast = nil
                }
                .padding(.bottom, 24)
                .transition(.move(edge: .bottom).combined(with: .opacity))
                .task(id: t.id) {
                    try? await Task.sleep(for: .seconds(t.action == nil ? 2.6 : 6))
                    if app.toast?.id == t.id { withAnimation { app.toast = nil } }
                }
            }
        }
        .animation(.spring(duration: 0.35), value: app.toast)
    }
}

extension View {
    func toasts(_ app: AppModel) -> some View { modifier(ToastHost(app: app)) }
}

/// 相对时间（“3 分钟前”）
func relativeTime(_ t: Double) -> String {
    guard t > 0 else { return "" }
    let f = RelativeDateTimeFormatter()
    f.unitsStyle = .short
    return f.localizedString(for: Date(timeIntervalSince1970: t), relativeTo: Date())
}
