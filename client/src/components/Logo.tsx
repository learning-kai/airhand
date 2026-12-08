// 与全新应用图标一致的矢量 Logo（Obsidian + 熔岩金折纸飞翼与光环）
import { useId } from "react";

export function Logo({ size = 28 }: { size?: number }) {
  const uid = useId().replace(/:/g, "");
  const bg = `ah-bg-${uid}`;
  const rim = `ah-rim-${uid}`;
  const lo = `ah-lo-${uid}`;
  const li = `ah-li-${uid}`;
  const ro = `ah-ro-${uid}`;
  const ri = `ah-ri-${uid}`;
  const ring = `ah-ring-${uid}`;

  return (
    <svg width={size} height={size} viewBox="0 0 1024 1024" aria-hidden>
      <defs>
        <linearGradient id={bg} x1="0.12" y1="0.06" x2="0.88" y2="0.94">
          <stop offset="0%" stopColor="#1E2738" />
          <stop offset="48%" stopColor="#111724" />
          <stop offset="100%" stopColor="#090D16" />
        </linearGradient>
        <linearGradient id={rim} x1="0.15" y1="0" x2="0.85" y2="1">
          <stop offset="0%" stopColor="#5B6B86" stopOpacity="0.75" />
          <stop offset="50%" stopColor="#2A3549" stopOpacity="0.35" />
          <stop offset="100%" stopColor="#4A5872" stopOpacity="0.6" />
        </linearGradient>
        <linearGradient id={lo} x1="0.5" y1="0" x2="0.1" y2="1">
          <stop offset="0%" stopColor="#FFAE34" />
          <stop offset="55%" stopColor="#FF7832" />
          <stop offset="100%" stopColor="#F24B29" />
        </linearGradient>
        <linearGradient id={li} x1="0.8" y1="0.1" x2="0.1" y2="0.95">
          <stop offset="0%" stopColor="#D93D22" />
          <stop offset="100%" stopColor="#FF6B2B" />
        </linearGradient>
        <linearGradient id={ro} x1="0.2" y1="0" x2="0.9" y2="1">
          <stop offset="0%" stopColor="#FF6332" />
          <stop offset="55%" stopColor="#FF9C30" />
          <stop offset="100%" stopColor="#FFD040" />
        </linearGradient>
        <linearGradient id={ri} x1="0.1" y1="0.1" x2="0.9" y2="0.95">
          <stop offset="0%" stopColor="#C93B1F" />
          <stop offset="100%" stopColor="#FF8C2E" />
        </linearGradient>
        <linearGradient id={ring} x1="0" y1="0.5" x2="1" y2="0.5">
          <stop offset="0%" stopColor="#FF6D4A" />
          <stop offset="50%" stopColor="#FFA952" />
          <stop offset="100%" stopColor="#FFE074" />
        </linearGradient>
      </defs>
      <rect x="32" y="32" width="960" height="960" rx="224" fill={`url(#${bg})`} stroke={`url(#${rim})`} strokeWidth="12" />
      <path d="M 190 676 A 322 108 0 0 1 834 676" fill="none" stroke={`url(#${ring})`} strokeWidth="16" strokeOpacity="0.34" strokeLinecap="round" />
      <polygon points="512,188 214,796 512,392" fill={`url(#${lo})`} />
      <polygon points="512,392 214,796 492,624 434,584" fill={`url(#${li})`} />
      <polygon points="512,188 810,796 512,392" fill={`url(#${ro})`} />
      <polygon points="512,392 810,796 532,624 590,584" fill={`url(#${ri})`} />
      <line x1="512" y1="194" x2="512" y2="392" stroke="#FFE7A0" strokeWidth="6" strokeOpacity="0.7" strokeLinecap="round" />
      <path d="M 190 676 A 322 108 0 0 0 834 676" fill="none" stroke={`url(#${ring})`} strokeWidth="18" strokeLinecap="round" />
    </svg>
  );
}
