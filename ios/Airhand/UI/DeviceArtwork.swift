import SwiftUI

enum DeviceHardwareKind {
    case workstation
    case laptop
    case tablet
    case phone
    case pi
    case tv
}

func inferDeviceHardwareKind(os: String?, name: String? = nil) -> DeviceHardwareKind {
    let n = (name ?? "").lowercased()
    let o = (os ?? "").lowercased()
    if n.contains("tv") || n.contains("电视") || n.contains("box") || n.contains("盒子") {
        return .tv
    }
    if n.contains("pad") || n.contains("tab") || n.contains("平板") {
        return .tablet
    }
    if o.contains("android") || o.contains("ios") || o.contains("iphone") {
        return .phone
    }
    if o.contains("mac") || o.contains("darwin") {
        return (n.contains("mini") || n.contains("studio") || n.contains("imac")) ? .workstation : .laptop
    }
    if o.contains("linux") {
        return (n.contains("book") || n.contains("thinkpad") || n.contains("laptop")) ? .laptop : .pi
    }
    if n.contains("book") || n.contains("laptop") || n.contains("xps") || n.contains("thinkpad") || n.contains("笔记本") {
        return .laptop
    }
    return .workstation
}

/// Apple / Braun 工业级硬件插画底板（1:1 对齐桌面端与 Android 220x120 比例，纯 SwiftUI Canvas 绘制）
struct DeviceArtworkPlate: View {
    let os: String?
    var name: String? = nil
    var live: Bool = true
    var cornerRadius: CGFloat = 10
    var contentPadding: CGFloat = 6

    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let dark = colorScheme == .dark
        let kind = inferDeviceHardwareKind(os: os, name: name)
        let plateBg = dark ? Color(hex: 0x0F1115) : Color(hex: 0xF8F9FB)
        let borderCol = dark ? Color(hex: 0x27292E) : Color(hex: 0xE4E7EC)
        let alum = dark ? Color(hex: 0x252830) : Color(hex: 0xF3F4F6)
        let alum2 = dark ? Color(hex: 0x1B1D24) : Color(hex: 0xE5E7EB)
        let strokeCol = dark ? Color(hex: 0x3A3E4A) : Color(hex: 0xD0D5DD)
        let shadowCol = dark ? Color.black.opacity(0.45) : Color(hex: 0x101828, alpha: 0.08)
        let bezel = Color(hex: 0x111827)
        let scr = live ? Color(hex: 0x1E293B) : Color(hex: 0x18181B)
        let panelDark = Color(hex: 0x0F172A)
        let led = live ? (dark ? Color(hex: 0x10B981) : Color(hex: 0x059669)) : Color(hex: 0x98A2B3)

        Canvas { ctx, size in
            let w = size.width
            let h = size.height
            let sc = min(w / 220, h / 120)
            let ox = (w - 220 * sc) / 2
            let oy = (h - 120 * sc) / 2
            func x(_ v: CGFloat) -> CGFloat { ox + v * sc }
            func y(_ v: CGFloat) -> CGFloat { oy + v * sc }
            func s(_ v: CGFloat) -> CGFloat { v * sc }
            func rr(_ rx: CGFloat, _ ry: CGFloat, _ rw: CGFloat, _ rh: CGFloat, _ rad: CGFloat) -> Path {
                Path(roundedRect: CGRect(x: x(rx), y: y(ry), width: s(rw), height: s(rh)), cornerRadius: s(rad))
            }
            func rect(_ rx: CGFloat, _ ry: CGFloat, _ rw: CGFloat, _ rh: CGFloat) -> Path {
                Path(CGRect(x: x(rx), y: y(ry), width: s(rw), height: s(rh)))
            }
            func oval(_ rx: CGFloat, _ ry: CGFloat, _ rw: CGFloat, _ rh: CGFloat) -> Path {
                Path(ellipseIn: CGRect(x: x(rx), y: y(ry), width: s(rw), height: s(rh)))
            }
            func circle(_ cx: CGFloat, _ cy: CGFloat, _ rad: CGFloat) -> Path {
                let r = max(rad * sc, 1.0)
                return Path(ellipseIn: CGRect(x: x(cx) - r, y: y(cy) - r, width: r * 2, height: r * 2))
            }
            func line(_ x1: CGFloat, _ y1: CGFloat, _ x2: CGFloat, _ y2: CGFloat) -> Path {
                var p = Path()
                p.move(to: CGPoint(x: x(x1), y: y(y1)))
                p.addLine(to: CGPoint(x: x(x2), y: y(y2)))
                return p
            }

            let st12 = StrokeStyle(lineWidth: max(0.9, s(1.2)), lineCap: .round, lineJoin: .round)
            let st10 = StrokeStyle(lineWidth: max(0.8, s(1.0)), lineCap: .round, lineJoin: .round)
            let stWave = StrokeStyle(lineWidth: max(1.1, s(1.5)), lineCap: .round, lineJoin: .round)

            switch kind {
            case .workstation:
                ctx.fill(oval(24, 104, 168, 10), with: .color(shadowCol))
                ctx.fill(rr(14, 14, 134, 72, 4), with: .color(alum))
                ctx.stroke(rr(14, 14, 134, 72, 4), with: .color(strokeCol), style: st12)
                ctx.fill(rr(18, 18, 126, 64, 2), with: .color(bezel))
                ctx.fill(rr(21, 21, 120, 58, 1.5), with: .color(scr))
                if live {
                    ctx.fill(rr(25, 25, 32, 50, 1.5), with: .color(panelDark))
                    ctx.stroke(line(29, 31, 50, 31), with: .color(Color(hex: 0x64748B)), lineWidth: max(1, s(1.5)))
                    ctx.stroke(line(29, 37, 46, 37), with: .color(Color(hex: 0x475569)), lineWidth: max(1, s(1.5)))
                    ctx.fill(rr(61, 25, 76, 30, 1.5), with: .color(panelDark))
                    var wave = Path()
                    wave.move(to: CGPoint(x: x(65), y: y(48)))
                    wave.addLine(to: CGPoint(x: x(78), y: y(40)))
                    wave.addLine(to: CGPoint(x: x(90), y: y(44)))
                    wave.addLine(to: CGPoint(x: x(104), y: y(32)))
                    wave.addLine(to: CGPoint(x: x(118), y: y(38)))
                    wave.addLine(to: CGPoint(x: x(132), y: y(30)))
                    ctx.stroke(wave, with: .color(led), style: stWave)
                    ctx.fill(rr(61, 59, 76, 16, 1.5), with: .color(panelDark))
                    ctx.stroke(line(65, 67, 110, 67), with: .color(Color(hex: 0x94A3B8)), lineWidth: max(0.9, s(1.3)))
                }
                ctx.fill(rect(74, 86, 14, 14), with: .color(alum2))
                ctx.fill(rect(60, 100, 42, 4), with: .color(alum2))
                ctx.stroke(rect(60, 100, 42, 4), with: .color(strokeCol), style: st10)
                ctx.fill(rr(160, 28, 44, 76, 4), with: .color(alum))
                ctx.stroke(rr(160, 28, 44, 76, 4), with: .color(strokeCol), style: st12)
                ctx.fill(rr(166, 34, 32, 44, 2), with: .color(alum2))
                for ry in [41, 47, 53, 59, 65, 71] as [CGFloat] {
                    ctx.stroke(line(171, ry, 193, ry), with: .color(strokeCol), lineWidth: max(0.9, s(1.2)))
                }
                ctx.fill(rr(167, 86, 9, 3, 1), with: .color(strokeCol))
                ctx.fill(circle(193, 87.5, 2.6), with: .color(led))

            case .laptop:
                ctx.fill(oval(32, 104.5, 156, 9), with: .color(shadowCol))
                ctx.fill(rr(38, 16, 144, 82, 6), with: .color(alum))
                ctx.stroke(rr(38, 16, 144, 82, 6), with: .color(strokeCol), style: st12)
                ctx.fill(rr(42, 20, 136, 74, 3), with: .color(bezel))
                ctx.fill(rr(45, 23, 130, 68, 1.5), with: .color(scr))
                ctx.fill(circle(110, 21.5, 1.2), with: .color(Color(hex: 0x64748B)))
                if live {
                    ctx.fill(rr(52, 30, 116, 54, 2), with: .color(panelDark))
                    ctx.stroke(line(59, 39, 112, 39), with: .color(Color(hex: 0xCBD5E1)), lineWidth: max(1, s(1.5)))
                    ctx.stroke(line(59, 47, 148, 47), with: .color(Color(hex: 0x475569)), lineWidth: max(0.9, s(1.3)))
                    ctx.stroke(line(59, 54, 134, 54), with: .color(Color(hex: 0x475569)), lineWidth: max(0.9, s(1.3)))
                    ctx.stroke(line(59, 65, 108, 65), with: .color(led), lineWidth: max(1.1, s(1.6)))
                }
                var deck = Path()
                deck.move(to: CGPoint(x: x(22), y: y(98)))
                deck.addLine(to: CGPoint(x: x(198), y: y(98)))
                deck.addLine(to: CGPoint(x: x(191), y: y(107)))
                deck.addLine(to: CGPoint(x: x(29), y: y(107)))
                deck.closeSubpath()
                ctx.fill(deck, with: .color(alum2))
                ctx.stroke(deck, with: .color(strokeCol), style: st12)
                ctx.fill(rect(97, 98, 26, 3), with: .color(strokeCol))
                ctx.fill(circle(186, 102, 2.0), with: .color(led))

            case .tablet:
                ctx.fill(oval(38, 106, 144, 8), with: .color(shadowCol))
                ctx.fill(rr(64, 9, 92, 5.5, 2.75), with: .color(alum))
                ctx.stroke(rr(64, 9, 92, 5.5, 2.75), with: .color(strokeCol), style: st10)
                ctx.fill(rr(34, 18, 152, 88, 9), with: .color(alum))
                ctx.stroke(rr(34, 18, 152, 88, 9), with: .color(strokeCol), style: st12)
                ctx.fill(rr(39, 23, 142, 78, 5), with: .color(bezel))
                ctx.fill(rr(42, 26, 136, 72, 3), with: .color(scr))
                if live {
                    ctx.fill(rr(46, 30, 80, 64, 2), with: .color(Color(hex: 0xF8FAFC)))
                    ctx.stroke(line(52, 39, 96, 39), with: .color(Color(hex: 0x334155)), lineWidth: max(1, s(1.6)))
                    ctx.stroke(line(52, 47, 116, 47), with: .color(Color(hex: 0x94A3B8)), lineWidth: max(0.9, s(1.3)))
                    ctx.stroke(line(52, 54, 108, 54), with: .color(Color(hex: 0x94A3B8)), lineWidth: max(0.9, s(1.3)))
                    ctx.fill(rr(120, 58, 54, 32, 2.5), with: .color(panelDark))
                    ctx.stroke(rr(120, 58, 54, 32, 2.5), with: .color(led), style: st10)
                }
                ctx.fill(circle(171, 31, 2.2), with: .color(led))

            case .phone:
                ctx.fill(oval(78, 108.5, 64, 7), with: .color(shadowCol))
                ctx.fill(rr(82, 10, 56, 98, 11), with: .color(alum))
                ctx.stroke(rr(82, 10, 56, 98, 11), with: .color(strokeCol), style: st12)
                ctx.fill(rr(86, 14, 48, 90, 7.5), with: .color(bezel))
                ctx.fill(rr(88, 16, 44, 86, 6), with: .color(scr))
                ctx.fill(circle(110, 20, 1.5), with: .color(Color(hex: 0x475569)))
                if live {
                    ctx.fill(rr(92, 27, 36, 22, 2.5), with: .color(panelDark))
                    let dash = StrokeStyle(lineWidth: max(0.8, s(1.0)), dash: [max(1.5, s(3)), max(1.5, s(3))])
                    ctx.stroke(rr(92, 54, 36, 42, 2.5), with: .color(Color.white.opacity(0.15)), style: dash)
                    ctx.fill(circle(110, 75, 2.6), with: .color(led))
                }

            case .pi:
                ctx.fill(oval(42, 101, 136, 8), with: .color(shadowCol))
                ctx.fill(rr(54, 18, 84, 8, 1.5), with: .color(Color(hex: 0x1E293B)))
                for i in 0..<12 {
                    ctx.fill(circle(59 + CGFloat(i) * 6.7, 22, 1.4), with: .color(Color(hex: 0xF59E0B)))
                }
                ctx.fill(rr(44, 26, 132, 72, 5), with: .color(alum))
                ctx.stroke(rr(44, 26, 132, 72, 5), with: .color(strokeCol), style: st12)
                for ry in [36, 44, 52, 60, 68, 76, 84] as [CGFloat] {
                    ctx.stroke(line(52, ry, 144, ry), with: .color(strokeCol), lineWidth: max(1, s(1.6)))
                }
                ctx.fill(rr(150, 34, 20, 24, 2), with: .color(alum2))
                ctx.fill(rr(154, 40, 12, 12, 1), with: .color(bezel))
                ctx.fill(circle(156, 86, 2.6), with: .color(led))
                ctx.fill(circle(165, 86, 2.6), with: .color(Color(hex: 0xF59E0B, alpha: live ? 0.9 : 0.25)))

            case .tv:
                ctx.fill(oval(34, 107, 152, 8), with: .color(shadowCol))
                ctx.fill(rr(20, 16, 180, 80, 4), with: .color(bezel))
                ctx.stroke(rr(20, 16, 180, 80, 4), with: .color(strokeCol), style: st12)
                ctx.fill(rr(24, 20, 172, 72, 2), with: .color(scr))
                if live {
                    var wave = Path()
                    wave.move(to: CGPoint(x: x(38), y: y(68)))
                    wave.addLine(to: CGPoint(x: x(62), y: y(56)))
                    wave.addLine(to: CGPoint(x: x(84), y: y(62)))
                    wave.addLine(to: CGPoint(x: x(110), y: y(44)))
                    wave.addLine(to: CGPoint(x: x(136), y: y(54)))
                    wave.addLine(to: CGPoint(x: x(162), y: y(40)))
                    wave.addLine(to: CGPoint(x: x(184), y: y(48)))
                    ctx.stroke(wave, with: .color(led), style: stWave)
                }
                ctx.stroke(line(58, 96, 48, 108), with: .color(strokeCol), style: StrokeStyle(lineWidth: max(1.6, s(2.4)), lineCap: .round))
                ctx.stroke(line(162, 96, 172, 108), with: .color(strokeCol), style: StrokeStyle(lineWidth: max(1.6, s(2.4)), lineCap: .round))
                ctx.fill(circle(110, 94, 2.0), with: .color(led))
            }
        }
        .padding(contentPadding)
        .background(plateBg, in: RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous).stroke(borderCol, lineWidth: 1))
        .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
    }
}
