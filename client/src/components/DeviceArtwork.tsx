// Braun / Apple 工业几何风格硬件插画组件（支持 Ceramic Daylight 浅色与 Carbon Dark 深色自适应）
import type { CSSProperties } from "react";

export type DeviceHardwareKind = "workstation" | "laptop" | "tablet" | "phone" | "pi" | "tv";

export function inferDeviceKind(os?: string | null, name?: string | null): DeviceHardwareKind {
  const n = (name ?? "").toLowerCase();
  const s = (os ?? "").toLowerCase();
  const k = s.includes("win")
    ? "win"
    : s.includes("mac") || s.includes("darwin") || s.includes("osx")
      ? "mac"
      : s.includes("linux") || s.includes("ubuntu") || s.includes("debian") || s.includes("arch")
        ? "linux"
        : s.includes("android")
          ? "android"
          : s.includes("ios") || s.includes("iphone") || s.includes("ipad")
            ? "ios"
            : "other";
  if (n.includes("tv") || n.includes("电视") || n.includes("box") || n.includes("盒子")) return "tv";
  if (n.includes("pad") || n.includes("tab") || n.includes("平板")) return "tablet";
  if (k === "android" || k === "ios") {
    return n.includes("pad") || n.includes("tab") ? "tablet" : "phone";
  }
  if (k === "mac") {
    if (n.includes("mini") || n.includes("studio") || n.includes("imac") || n.includes("pro desktop")) {
      return "workstation";
    }
    return "laptop";
  }
  if (k === "linux") {
    if (n.includes("book") || n.includes("thinkpad") || n.includes("laptop")) return "laptop";
    return "pi";
  }
  if (n.includes("book") || n.includes("laptop") || n.includes("xps") || n.includes("thinkpad") || n.includes("笔记本")) {
    return "laptop";
  }
  return "workstation";
}

export function DeviceArtwork({
  kind,
  live = false,
  className,
  style,
}: {
  kind: DeviceHardwareKind;
  live?: boolean;
  className?: string;
  style?: CSSProperties;
}) {
  const led = live ? "var(--studio-p2p)" : "var(--ink-3, var(--text-3))";
  const ledFill = live ? "var(--studio-p2p)" : "transparent";

  switch (kind) {
    case "workstation":
      return (
        <svg viewBox="0 0 180 110" fill="none" className={className} style={style} aria-hidden="true">
          {/* 支架底座 */}
          <path d="M74 92 H106 M90 80 V92" stroke="var(--ink-3, var(--text-3))" strokeWidth="2.5" strokeLinecap="round" />
          {/* 机身背板 */}
          <rect
            x="28"
            y="14"
            width="124"
            height="68"
            rx="6"
            fill="var(--bg-surface, var(--surface-card))"
            stroke="var(--ink, var(--text))"
            strokeWidth="1.6"
          />
          {/* 内屏微光 */}
          <rect
            x="34"
            y="20"
            width="112"
            height="54"
            rx="3"
            fill="var(--bg-subtle, var(--well))"
            stroke="var(--border, var(--line-2))"
            strokeWidth="1"
          />
          {/* 极简桌面窗口示意 */}
          <rect
            x="40"
            y="26"
            width="62"
            height="36"
            rx="2"
            fill="var(--bg-surface, var(--surface-card))"
            stroke="var(--border, var(--line-2))"
            strokeWidth="1"
          />
          <rect x="44" y="30" width="22" height="3" rx="1.5" fill="var(--ink-3, var(--text-3))" opacity="0.5" />
          <rect x="44" y="36" width="48" height="2" rx="1" fill="var(--border, var(--line-2))" />
          <rect x="44" y="41" width="38" height="2" rx="1" fill="var(--border, var(--line-2))" />
          <rect
            x="107"
            y="26"
            width="33"
            height="42"
            rx="2"
            fill="var(--bg-surface, var(--surface-card))"
            stroke="var(--border, var(--line-2))"
            strokeWidth="1"
          />
          <circle cx="123" cy="40" r="6" stroke="var(--ink-3, var(--text-3))" strokeWidth="1" opacity="0.55" />
          {/* 硬件状态 LED */}
          <circle cx="90" cy="78" r="1.8" fill={ledFill} stroke={led} strokeWidth="1" />
        </svg>
      );

    case "laptop":
      return (
        <svg viewBox="0 0 180 110" fill="none" className={className} style={style} aria-hidden="true">
          <rect
            x="38"
            y="18"
            width="104"
            height="64"
            rx="6"
            fill="var(--bg-surface, var(--surface-card))"
            stroke="var(--ink, var(--text))"
            strokeWidth="1.6"
          />
          <rect
            x="44"
            y="24"
            width="92"
            height="52"
            rx="2.5"
            fill="var(--bg-subtle, var(--well))"
            stroke="var(--border, var(--line-2))"
            strokeWidth="1"
          />
          <rect x="50" y="30" width="28" height="40" rx="2" fill="var(--bg-surface, var(--surface-card))" stroke="var(--border, var(--line-2))" />
          <rect x="82" y="30" width="48" height="18" rx="2" fill="var(--bg-surface, var(--surface-card))" stroke="var(--border, var(--line-2))" />
          <rect x="82" y="52" width="48" height="18" rx="2" fill="var(--bg-surface, var(--surface-card))" stroke="var(--border, var(--line-2))" />
          {/* 铝合金底座 */}
          <path
            d="M22 82 H158 L153 89 C152 90.5 150 91 148 91 H32 C30 91 28 90.5 27 89 Z"
            fill="var(--bg-surface, var(--surface-card))"
            stroke="var(--ink, var(--text))"
            strokeWidth="1.5"
          />
          <rect x="78" y="84" width="24" height="2" rx="1" fill="var(--ink-3, var(--text-3))" opacity="0.5" />
          <circle cx="144" cy="86.5" r="1.5" fill={ledFill} stroke={led} strokeWidth="0.9" />
        </svg>
      );

    case "tablet":
      return (
        <svg viewBox="0 0 180 110" fill="none" className={className} style={style} aria-hidden="true">
          <rect
            x="36"
            y="18"
            width="108"
            height="74"
            rx="9"
            fill="var(--bg-surface, var(--surface-card))"
            stroke="var(--ink, var(--text))"
            strokeWidth="1.6"
          />
          <rect
            x="43"
            y="25"
            width="94"
            height="60"
            rx="4"
            fill="var(--bg-subtle, var(--well))"
            stroke="var(--border, var(--line-2))"
            strokeWidth="1"
          />
          {/* 左窄栏 + 右画布 */}
          <rect x="47" y="29" width="14" height="52" rx="2" fill="var(--bg-surface, var(--surface-card))" stroke="var(--border, var(--line-2))" />
          <rect x="65" y="29" width="68" height="52" rx="2" fill="var(--bg-surface, var(--surface-card))" stroke="var(--border, var(--line-2))" />
          <circle cx="90" cy="21.5" r="1.3" fill={led} />
        </svg>
      );

    case "phone":
      return (
        <svg viewBox="0 0 180 110" fill="none" className={className} style={style} aria-hidden="true">
          <rect
            x="66"
            y="12"
            width="48"
            height="86"
            rx="9"
            fill="var(--bg-surface, var(--surface-card))"
            stroke="var(--ink, var(--text))"
            strokeWidth="1.6"
          />
          <rect
            x="71"
            y="18"
            width="38"
            height="74"
            rx="5"
            fill="var(--bg-subtle, var(--well))"
            stroke="var(--border, var(--line-2))"
            strokeWidth="1"
          />
          <rect x="83" y="21" width="14" height="2.4" rx="1.2" fill="var(--ink-3, var(--text-3))" opacity="0.5" />
          <rect x="75" y="28" width="30" height="16" rx="2.5" fill="var(--bg-surface, var(--surface-card))" stroke="var(--border, var(--line-2))" />
          <rect x="75" y="48" width="30" height="22" rx="2.5" fill="var(--bg-surface, var(--surface-card))" stroke="var(--border, var(--line-2))" />
          <circle cx="90" cy="87" r="1.5" fill={ledFill} stroke={led} strokeWidth="0.9" />
        </svg>
      );

    case "tv":
      return (
        <svg viewBox="0 0 180 110" fill="none" className={className} style={style} aria-hidden="true">
          <rect
            x="22"
            y="16"
            width="136"
            height="70"
            rx="5"
            fill="var(--bg-surface, var(--surface-card))"
            stroke="var(--ink, var(--text))"
            strokeWidth="1.6"
          />
          <rect
            x="27"
            y="21"
            width="126"
            height="60"
            rx="2.5"
            fill="var(--bg-subtle, var(--well))"
            stroke="var(--border, var(--line-2))"
            strokeWidth="1"
          />
          <path d="M54 86 L46 95 M126 86 L134 95" stroke="var(--ink-3, var(--text-3))" strokeWidth="2.4" strokeLinecap="round" />
          <circle cx="90" cy="83.5" r="1.5" fill={ledFill} stroke={led} strokeWidth="0.9" />
        </svg>
      );

    case "pi":
    default:
      return (
        <svg viewBox="0 0 180 110" fill="none" className={className} style={style} aria-hidden="true">
          <rect
            x="40"
            y="28"
            width="100"
            height="54"
            rx="7"
            fill="var(--bg-surface, var(--surface-card))"
            stroke="var(--ink, var(--text))"
            strokeWidth="1.6"
          />
          {/* 散热格栅 */}
          <path
            d="M52 44 H96 M52 51 H96 M52 58 H96 M52 65 H96"
            stroke="var(--border, var(--line-2))"
            strokeWidth="2"
            strokeLinecap="round"
          />
          {/* 端口与指示灯 */}
          <rect x="110" y="42" width="18" height="12" rx="2" fill="var(--bg-subtle, var(--well))" stroke="var(--ink-3, var(--text-3))" strokeWidth="1.1" />
          <circle cx="114" cy="65" r="2.5" fill={ledFill} stroke={led} strokeWidth="1" />
          <circle cx="124" cy="65" r="2.5" stroke="var(--ink-3, var(--text-3))" strokeWidth="1" opacity="0.55" />
        </svg>
      );
  }
}
