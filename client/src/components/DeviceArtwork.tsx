// Apple / Braun 工业级硬件 SVG 插画组件（1:1 复刻 Airhand Client Studio 原型）
// 支持 Ceramic Daylight White（浅色）与 Carbon Dark（深色）通过 CSS 变量即时响应。
import type { CSSProperties } from "react";

export type DeviceHardwareKind = "workstation" | "laptop" | "tablet" | "phone" | "pi" | "tv" | "server";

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
  live = true,
  ledColor,
  className,
  style,
}: {
  kind: DeviceHardwareKind;
  live?: boolean;
  ledColor?: string;
  className?: string;
  style?: CSSProperties;
}) {
  const alum = "var(--art-alum, #F3F4F6)";
  const alum2 = "var(--art-alum2, #E5E7EB)";
  const stroke = "var(--art-stroke, #D0D5DD)";
  const shadow = "var(--art-shadow, rgba(16,24,40,0.08))";
  const bezel = "#111827";
  const scr = live ? "#1E293B" : "#18181B";
  const led = !live ? "#98A2B3" : (ledColor ?? "var(--studio-p2p, #059669)");

  switch (kind) {
    case "workstation":
      return (
        <svg viewBox="0 0 220 120" fill="none" className={className} style={style} aria-hidden="true">
          <ellipse cx="108" cy="109" rx="84" ry="5" fill={shadow} />
          {/* 5K Pro Display */}
          <rect x="14" y="14" width="134" height="72" rx="4" fill={alum} stroke={stroke} strokeWidth="1.2" />
          <rect x="18" y="18" width="126" height="64" rx="2" fill={bezel} />
          <rect x="21" y="21" width="120" height="58" rx="1.5" fill={scr} />
          {live && (
            <>
              <rect x="25" y="25" width="32" height="50" rx="1.5" fill="#0F172A" />
              <line x1="29" y1="31" x2="50" y2="31" stroke="#64748B" strokeWidth="1.5" />
              <line x1="29" y1="37" x2="46" y2="37" stroke="#475569" strokeWidth="1.5" />
              <rect x="61" y="25" width="76" height="30" rx="1.5" fill="#0F172A" />
              <polyline points="65,48 78,40 90,44 104,32 118,38 132,30" fill="none" stroke={led} strokeWidth="1.5" />
              <rect x="61" y="59" width="76" height="16" rx="1.5" fill="#0F172A" />
              <line x1="65" y1="67" x2="110" y2="67" stroke="#94A3B8" strokeWidth="1.3" />
            </>
          )}
          {/* Precision Aluminum Stand */}
          <path d="M74 86 H88 V100 H60 V104 H102 V100 H88" fill={alum2} stroke={stroke} strokeWidth="1.1" />
          {/* Compact SFF Brushed Aluminum Tower */}
          <rect x="160" y="28" width="44" height="76" rx="4" fill={alum} stroke={stroke} strokeWidth="1.2" />
          <rect x="166" y="34" width="32" height="44" rx="2" fill={alum2} stroke={stroke} strokeWidth="0.9" />
          {[41, 47, 53, 59, 65, 71].map((y) => (
            <line key={y} x1="171" y1={y} x2="193" y2={y} stroke={stroke} strokeWidth="1.2" />
          ))}
          <rect x="167" y="86" width="9" height="3" rx="1" fill={stroke} />
          <circle cx="193" cy="87.5" r="2.6" fill={led} />
        </svg>
      );

    case "laptop":
      return (
        <svg viewBox="0 0 220 120" fill="none" className={className} style={style} aria-hidden="true">
          <ellipse cx="110" cy="109" rx="78" ry="4.5" fill={shadow} />
          <rect x="38" y="16" width="144" height="82" rx="6" fill={alum} stroke={stroke} strokeWidth="1.2" />
          <rect x="42" y="20" width="136" height="74" rx="3" fill={bezel} />
          <rect x="45" y="23" width="130" height="68" rx="1.5" fill={scr} />
          <circle cx="110" cy="21.5" r="1.2" fill="#64748B" />
          {live && (
            <>
              <rect x="52" y="30" width="116" height="54" rx="2" fill="#0F172A" />
              <line x1="59" y1="39" x2="112" y2="39" stroke="#CBD5E1" strokeWidth="1.5" />
              <line x1="59" y1="47" x2="148" y2="47" stroke="#475569" strokeWidth="1.3" />
              <line x1="59" y1="54" x2="134" y2="54" stroke="#475569" strokeWidth="1.3" />
              <line x1="59" y1="65" x2="108" y2="65" stroke={led} strokeWidth="1.6" />
            </>
          )}
          {/* Machined Deck & Thumb Notch */}
          <path
            d="M22 98 H198 L193 105 C192 106.5 190 107 188 107 H32 C30 107 28 106.5 27 105 L22 98 Z"
            fill={alum2}
            stroke={stroke}
            strokeWidth="1.2"
          />
          <path d="M96 98 H124 L122 101 H98 L96 98 Z" fill={stroke} />
          <circle cx="186" cy="102" r="2" fill={led} />
        </svg>
      );

    case "tablet":
      return (
        <svg viewBox="0 0 220 120" fill="none" className={className} style={style} aria-hidden="true">
          <ellipse cx="110" cy="110" rx="72" ry="4" fill={shadow} />
          {/* Magnetic Stylus Docked on Top Edge */}
          <rect x="64" y="9" width="92" height="5.5" rx="2.75" fill={alum} stroke={stroke} strokeWidth="1" />
          <path d="M156 9 L164 11.75 L156 14.5 Z" fill={stroke} />
          {/* 16:10 Aluminum Tablet */}
          <rect x="34" y="18" width="152" height="88" rx="9" fill={alum} stroke={stroke} strokeWidth="1.3" />
          <rect x="39" y="23" width="142" height="78" rx="5" fill={bezel} />
          <rect x="42" y="26" width="136" height="72" rx="3" fill={scr} />
          {live && (
            <>
              <rect x="46" y="30" width="80" height="64" rx="2" fill="#F8FAFC" />
              <line x1="52" y1="39" x2="96" y2="39" stroke="#334155" strokeWidth="1.6" />
              <line x1="52" y1="47" x2="116" y2="47" stroke="#94A3B8" strokeWidth="1.3" />
              <line x1="52" y1="54" x2="108" y2="54" stroke="#94A3B8" strokeWidth="1.3" />
              <rect x="120" y="58" width="54" height="32" rx="2.5" fill="#0F172A" stroke={led} strokeWidth="1.2" />
              <polyline points="125,80 137,72 148,76 162,66 170,70" fill="none" stroke={led} strokeWidth="1.3" />
            </>
          )}
          <circle cx="171" cy="31" r="2.2" fill={led} />
        </svg>
      );

    case "phone":
      return (
        <svg viewBox="0 0 220 120" fill="none" className={className} style={style} aria-hidden="true">
          <ellipse cx="110" cy="112" rx="32" ry="3.5" fill={shadow} />
          <rect x="82" y="10" width="56" height="98" rx="11" fill={alum} stroke={stroke} strokeWidth="1.4" />
          <line x1="139" y1="30" x2="139" y2="44" stroke={stroke} strokeWidth="2" />
          <line x1="139" y1="50" x2="139" y2="58" stroke={stroke} strokeWidth="2" />
          <rect x="86" y="14" width="48" height="90" rx="7.5" fill={bezel} />
          <rect x="88" y="16" width="44" height="86" rx="6" fill={scr} />
          <circle cx="110" cy="20" r="1.5" fill="#475569" />
          {live && (
            <>
              <rect x="92" y="27" width="36" height="22" rx="2.5" fill="#0F172A" />
              <polyline points="96,42 104,36 112,39 120,32 125,35" fill="none" stroke={led} strokeWidth="1.3" />
              <rect
                x="92"
                y="54"
                width="36"
                height="42"
                rx="2.5"
                fill="#1E293B"
                stroke="rgba(255,255,255,0.12)"
                strokeDasharray="2 2"
              />
              <circle cx="110" cy="75" r="2.6" fill={led} />
            </>
          )}
        </svg>
      );

    case "pi":
      return (
        <svg viewBox="0 0 220 120" fill="none" className={className} style={style} aria-hidden="true">
          <ellipse cx="110" cy="105" rx="68" ry="4" fill={shadow} />
          {/* Gold 40-Pin GPIO Strip */}
          <rect x="54" y="18" width="84" height="8" rx="1.5" fill="#1E293B" stroke={stroke} strokeWidth="1" />
          {Array.from({ length: 12 }, (_, i) => (
            <circle key={i} cx={59 + i * 6.7} cy={22} r="1.4" fill="#F59E0B" />
          ))}
          {/* Anodized Finned Heatsink Armor */}
          <rect x="44" y="26" width="132" height="72" rx="5" fill={alum} stroke={stroke} strokeWidth="1.3" />
          {[36, 44, 52, 60, 68, 76, 84].map((y) => (
            <line key={y} x1="52" y1={y} x2="144" y2={y} stroke={stroke} strokeWidth="1.6" />
          ))}
          <rect x="150" y="34" width="20" height="24" rx="2" fill={alum2} stroke={stroke} strokeWidth="1.1" />
          <rect x="154" y="40" width="12" height="12" rx="1" fill="#111827" />
          <rect x="150" y="65" width="14" height="8" rx="3" fill={alum2} stroke={stroke} strokeWidth="1.1" />
          <circle cx="156" cy="86" r="2.6" fill={led} />
          <circle cx="165" cy="86" r="2.6" fill="#F59E0B" opacity={live ? 0.9 : 0.2} />
        </svg>
      );

    case "server":
      return (
        <svg viewBox="0 0 220 120" fill="none" className={className} style={style} aria-hidden="true">
          <ellipse cx="110" cy="109" rx="82" ry="4.5" fill={shadow} />
          {/* 3U Brushed Aluminum Rackmount Chassis */}
          {[22, 49, 76].map((y, idx) => (
            <g key={y}>
              <rect x="26" y={y} width="168" height="22" rx="3" fill={idx === 1 ? alum2 : alum} stroke={stroke} strokeWidth="1.2" />
              <rect x="34" y={y + 6} width="54" height="10" rx="1.5" fill={bezel} />
              {[40, 48, 56, 64, 72, 80].map((x) => (
                <line key={x} x1={x} y1={y + 8} x2={x} y2={y + 14} stroke="#475569" strokeWidth="1.4" />
              ))}
              <rect x="96" y={y + 7} width="38" height="8" rx="1.5" fill={alum2} stroke={stroke} strokeWidth="0.9" />
              <rect x="142" y={y + 7} width="24" height="8" rx="1.5" fill={alum2} stroke={stroke} strokeWidth="0.9" />
              <circle cx="176" cy={y + 11} r="2.3" fill={idx === 0 ? led : live ? "#38BDF8" : "#94A3B8"} />
              <circle cx="185" cy={y + 11} r="2.3" fill={idx === 0 && live ? "#F59E0B" : stroke} />
            </g>
          ))}
        </svg>
      );

    case "tv":
    default:
      return (
        <svg viewBox="0 0 220 120" fill="none" className={className} style={style} aria-hidden="true">
          <ellipse cx="110" cy="111" rx="76" ry="4" fill={shadow} />
          <rect x="20" y="16" width="180" height="80" rx="4" fill={bezel} stroke={stroke} strokeWidth="1.2" />
          <rect x="24" y="20" width="172" height="72" rx="2" fill={scr} />
          {live && (
            <polyline points="38,68 62,56 84,62 110,44 136,54 162,40 184,48" fill="none" stroke={led} strokeWidth="1.8" />
          )}
          <line x1="58" y1="96" x2="48" y2="108" stroke={stroke} strokeWidth="2.4" strokeLinecap="round" />
          <line x1="162" y1="96" x2="172" y2="108" stroke={stroke} strokeWidth="2.4" strokeLinecap="round" />
          <circle cx="110" cy="94" r="2" fill={led} />
        </svg>
      );
  }
}
