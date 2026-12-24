import { useEffect, useRef, useState } from "react";
import type { QualitySettings } from "../lib/api";
import { triggerIosHaptic } from "../lib/download";
import { getLang, useT } from "../lib/i18n";
import { CODEC_LABEL, PRESETS, clarityAnchor, matchPreset, presetDesc, presetName, type PresetId } from "../lib/presets";

const PRESET_SHORT_ZH: Record<PresetId, string> = {
  saver: "省流",
  balanced: "均衡",
  smooth: "流畅",
  hd: "2K",
  native: "原画",
  ultra: "90Hz",
  extreme: "120Hz",
};

const PRESET_SHORT_EN: Record<PresetId, string> = {
  saver: "Save",
  balanced: "Bal",
  smooth: "60p",
  hd: "2K",
  native: "Raw",
  ultra: "90Hz",
  extreme: "120Hz",
};

const PRESET_ACCENT: Record<PresetId, string> = {
  saver: "#10b981",
  balanced: "#3b82f6",
  smooth: "#4f7cff",
  hd: "#6366f1",
  native: "#8b5cf6",
  ultra: "#c026d3",
  extreme: "#f43f5e",
};

/** 从连续弹簧进度 pos ∈ [0, PRESETS.length - 1] 同步插值出规格读数，保证轨道、滑钮、数值由同一弹簧驱动 */
function formatInterpolatedSpec(pos: number, codecLabel: string): string {
  const maxIdx = PRESETS.length - 1;
  const clamped = Math.min(maxIdx, Math.max(0, pos));
  const lo = Math.floor(clamped);
  const hi = Math.min(maxIdx, lo + 1);
  const frac = clamped - lo;
  const a = PRESETS[lo].settings;
  const b = PRESETS[hi].settings;
  const nearest = PRESETS[Math.round(clamped)].settings;
  const res = nearest.maxShort > 0 ? `${nearest.maxShort}p` : "1:1";
  const fps = Math.round(a.fps + (b.fps - a.fps) * frac);
  const kbps = a.bitrateKbps + (b.bitrateKbps - a.bitrateKbps) * frac;
  const mbpsVal = kbps / 1000;
  const mbps = mbpsVal >= 10 ? `${Math.round(mbpsVal)}` : mbpsVal % 1 === 0 ? `${mbpsVal.toFixed(0)}` : mbpsVal.toFixed(1);
  return `${res} · ${fps}fps · ${mbps} Mbps · ${codecLabel}`;
}

export function QualityPicker({
  preset: selection,
  codec,
  label,
  disabled,
  onChange,
}: {
  preset: PresetId | QualitySettings;
  codec: keyof typeof CODEC_LABEL;
  label?: string;
  disabled: boolean;
  onChange: (id: PresetId) => void;
}) {
  const t = useT();
  const matched = typeof selection === "string" ? selection : matchPreset(selection);
  const custom = typeof selection !== "string" && !matched ? selection : undefined;
  const preset = typeof selection === "string" ? selection : matched ?? clarityAnchor(selection);
  const title = label ?? t("connect.quality");
  const rootRef = useRef<HTMLDivElement>(null);
  const barRef = useRef<HTMLDivElement>(null);
  const specRef = useRef<HTMLSpanElement>(null);

  const count = PRESETS.length;
  const maxIdx = count - 1;
  const activeIdx = Math.max(0, PRESETS.findIndex((p) => p.id === preset));
  const [dragging, setDragging] = useState(false);
  const [visualIdx, setVisualIdx] = useState(activeIdx);

  // 轨道、滑钮和规格读数共用同一个动画进度。
  const physRef = useRef({
    pos: activeIdx,
    vel: 0,
    target: activeIdx,
    press: 0,
    targetPress: 0,
    stretch: 0,
    tilt: 0,
    dragging: false,
    pointerId: null as number | null,
    downClientX: 0,
    lastX: 0,
    lastTime: 0,
    raf: 0,
    lastFrame: 0,
  });
  const codecLabel = CODEC_LABEL[codec];
  const codecLabelRef = useRef(codecLabel);
  codecLabelRef.current = codecLabel;

  const paint = () => {
    const ph = physRef.current;
    const root = rootRef.current;
    const idx = Math.min(maxIdx, Math.max(0, Math.round(ph.pos)));
    const pId = PRESETS[idx].id;
    const accent = PRESET_ACCENT[pId];
    if (root) {
      root.style.setProperty("--liq-pos", Math.min(maxIdx, Math.max(0, ph.pos)).toFixed(4));
      root.style.setProperty("--liq-press", ph.press.toFixed(4));
      root.style.setProperty("--liq-stretch", Math.abs(ph.stretch).toFixed(4));
      root.style.setProperty("--liq-tilt", ph.tilt.toFixed(4));
      root.style.setProperty("--q-accent", accent);
    }
    if (specRef.current) {
      specRef.current.textContent = formatInterpolatedSpec(ph.pos, codecLabelRef.current);
    }
    setVisualIdx((prev) => (prev === idx ? prev : idx));
  };

  const stopRaf = () => {
    const ph = physRef.current;
    if (ph.raf) {
      cancelAnimationFrame(ph.raf);
      ph.raf = 0;
    }
  };

  const ensureSpring = () => {
    const ph = physRef.current;
    if (ph.raf) return;
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      if (!ph.dragging) ph.pos = ph.target;
      ph.vel = ph.press = ph.stretch = ph.tilt = 0;
      paint();
      return;
    }
    ph.lastFrame = performance.now();
    const step = (now: number) => {
      const dt = Math.min(0.032, Math.max(0.001, (now - ph.lastFrame) / 1000));
      ph.lastFrame = now;

      if (!ph.dragging) {
        // 统一阻尼弹簧：轨道、滑钮与数值同相回弹至目标档位
        const stiffness = 360;
        const damping = 25;
        const accel = (ph.target - ph.pos) * stiffness - ph.vel * damping;
        ph.vel += accel * dt;
        ph.pos += ph.vel * dt;
        ph.pos = Math.min(maxIdx + 0.14, Math.max(-0.14, ph.pos));
        // 速度耦合液态拉伸形变
        const targetStretch = Math.max(-0.16, Math.min(0.16, ph.vel * 0.016));
        ph.stretch += (targetStretch - ph.stretch) * Math.min(1, dt * 18);
        ph.tilt += (targetStretch * 1.4 - ph.tilt) * Math.min(1, dt * 16);
      } else {
        // 拖动静止瞬间平滑回正拉伸
        ph.stretch *= Math.pow(0.001, dt);
        ph.tilt *= Math.pow(0.001, dt);
      }

      // 按压膨起系数平滑过渡
      ph.press += (ph.targetPress - ph.press) * Math.min(1, dt * 22);
      paint();

      const settled =
        !ph.dragging &&
        Math.abs(ph.target - ph.pos) < 0.0008 &&
        Math.abs(ph.vel) < 0.002 &&
        Math.abs(ph.stretch) < 0.001 &&
        Math.abs(ph.targetPress - ph.press) < 0.002;

      if (settled) {
        ph.pos = ph.target;
        ph.vel = 0;
        ph.stretch = 0;
        ph.tilt = 0;
        ph.press = ph.targetPress;
        paint();
        ph.raf = 0;
      } else {
        ph.raf = requestAnimationFrame(step);
      }
    };
    ph.raf = requestAnimationFrame(step);
  };

  // 会话更新或控件禁用时放弃未完成的拖动，防止旧手势覆盖最新参数。
  useEffect(() => {
    const ph = physRef.current;
    if (ph.pointerId !== null) {
      const pointer = ph.pointerId;
      ph.pointerId = null;
      ph.dragging = false;
      ph.targetPress = 0;
      ph.vel = 0;
      if (barRef.current?.hasPointerCapture(pointer)) barRef.current.releasePointerCapture(pointer);
      setDragging(false);
    }
    ph.target = activeIdx;
    if (Math.abs(ph.pos - activeIdx) < 0.0008 && !ph.press) {
      ph.pos = activeIdx;
      paint();
    } else {
      ensureSpring();
    }
  }, [selection, disabled, activeIdx, codec]);

  // 编解码器文字变化时同步刷新读数
  useEffect(() => {
    paint();
  }, [codecLabel]);

  useEffect(() => () => stopRaf(), []);

  const rawPosFromClientX = (clientX: number) => {
    const el = barRef.current;
    if (!el) return activeIdx;
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0) return activeIdx;
    const innerWidth = Math.max(1, rect.width - 6);
    const slotW = innerWidth / count;
    const startX = rect.left + 3 + slotW / 2;
    const span = Math.max(1, innerWidth - slotW);
    return Math.min(maxIdx, Math.max(0, ((clientX - startX) / span) * maxIdx));
  };

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (disabled || e.button !== 0 || physRef.current.pointerId !== null) return;
    e.preventDefault();
    e.currentTarget.focus({ preventScroll: true });
    e.currentTarget.setPointerCapture(e.pointerId);
    const ph = physRef.current;
    const nextPos = rawPosFromClientX(e.clientX);
    const snapped = Math.min(maxIdx, Math.max(0, Math.round(nextPos)));
    const nearThumb = Math.abs(nextPos - ph.pos) < 0.68;
    ph.pointerId = e.pointerId;
    ph.downClientX = e.clientX;
    ph.targetPress = 1;
    ph.target = snapped;
    ph.lastX = nextPos;
    ph.lastTime = performance.now();
    if (nearThumb) {
      // 按在滑钮附近：立刻进入零延迟跟手模式
      ph.dragging = true;
      ph.pos = nextPos;
      ph.vel = 0;
    } else {
      // 点击时先吸附，继续拖动超过 3px 后跟随指针。
      ph.dragging = false;
    }
    setDragging(true);
    paint();
    ensureSpring();
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const ph = physRef.current;
    if (ph.pointerId !== e.pointerId || disabled) return;
    if (!ph.dragging) {
      if (Math.abs(e.clientX - ph.downClientX) < 3) return;
      ph.dragging = true;
      ph.lastX = rawPosFromClientX(e.clientX);
      ph.lastTime = performance.now();
    }
    const now = performance.now();
    const nextPos = rawPosFromClientX(e.clientX);
    const dt = Math.max(0.004, (now - ph.lastTime) / 1000);
    const instVel = (nextPos - ph.lastX) / dt;
    ph.lastX = nextPos;
    ph.lastTime = now;
    ph.pos = nextPos; // 零延迟跟手
    ph.vel = Math.max(-22, Math.min(22, instVel));
    const targetStretch = Math.max(-0.18, Math.min(0.18, ph.vel * 0.015));
    ph.stretch = ph.stretch * 0.45 + targetStretch * 0.55;
    ph.tilt = ph.tilt * 0.45 + targetStretch * 1.4 * 0.55;
    const snapped = Math.min(maxIdx, Math.max(0, Math.round(nextPos)));
    if (snapped !== ph.target) triggerIosHaptic("select");
    ph.target = snapped;
    paint();
  };

  const handlePointerEnd = (e: React.PointerEvent<HTMLDivElement>) => {
    const ph = physRef.current;
    if (ph.pointerId !== e.pointerId) return;
    ph.pointerId = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    const cancelled = e.type !== "pointerup" || disabled;
    const wasDragging = ph.dragging;
    ph.dragging = false;
    ph.targetPress = 0;
    const snapped = cancelled ? activeIdx : Math.round(rawPosFromClientX(e.clientX));
    ph.target = snapped;
    if (cancelled) {
      ph.vel = 0;
    } else if (wasDragging) {
      ph.vel = Math.max(-10, Math.min(10, ph.vel * 0.35));
    }
    setDragging(false);
    ensureSpring();
    const nextId = PRESETS[snapped]?.id;
    if (!cancelled && nextId && (custom || nextId !== preset)) {
      triggerIosHaptic("light");
      onChange(nextId);
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (disabled || physRef.current.pointerId !== null) return;
    let next = activeIdx;
    if (e.key === "ArrowLeft" || e.key === "ArrowDown") next = Math.max(0, activeIdx - 1);
    else if (e.key === "ArrowRight" || e.key === "ArrowUp") next = Math.min(maxIdx, activeIdx + 1);
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = maxIdx;
    else if (custom && (e.key === "Enter" || e.key === " ")) next = activeIdx;
    else return;
    e.preventDefault();
    const nextId = PRESETS[next]?.id;
    if (nextId && (custom || nextId !== preset)) onChange(nextId);
  };

  const displayPreset = PRESETS[visualIdx]?.id ?? preset;
  const accent = PRESET_ACCENT[displayPreset];
  const shortMap = getLang() === "zh" ? PRESET_SHORT_ZH : PRESET_SHORT_EN;
  const customSpec = custom
    ? `${custom.maxShort ? custom.maxShort + "p" : "1:1"} · ${custom.fps}fps · ${custom.bitrateKbps / 1000} Mbps · ${codecLabel}`
    : null;
  const showCustom = customSpec !== null && !dragging;

  return (
    <div
      className={`nt-field uu-liq-root ${dragging ? "dragging" : ""} ${disabled ? "disabled" : ""}`}
      ref={rootRef}
      style={
        {
          "--liq-pos": String(physRef.current.pos),
          "--liq-press": "0",
          "--liq-stretch": "0",
          "--liq-tilt": "0",
          "--q-accent": accent,
        } as React.CSSProperties
      }
    >
      <div className="nt-label">
        <span className="uu-qslider-title">
          <span>{title}</span>
          <span className="uu-qslider-tier-badge">{showCustom ? t("quality.custom") : presetName(displayPreset)}</span>
        </span>
        <span className="uu-quality-spec-pill uu-liq-spec-pill" ref={showCustom ? null : specRef}>
          {showCustom ? customSpec : formatInterpolatedSpec(activeIdx, codecLabel)}
        </span>
      </div>

      <div
        ref={barRef}
        className="uu-liq-bar"
        role="slider"
        tabIndex={disabled ? -1 : 0}
        aria-label={title}
        aria-valuemin={0}
        aria-valuemax={maxIdx}
        aria-valuenow={activeIdx}
        aria-valuetext={customSpec ? `${t("quality.custom")} · ${customSpec}` : `${presetName(preset)} (${presetDesc(preset)})`}
        aria-disabled={disabled}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerEnd}
        onPointerCancel={handlePointerEnd}
        onLostPointerCapture={handlePointerEnd}
        onKeyDown={handleKeyDown}
      >
        <div className="uu-liq-fill" aria-hidden="true" />

        {/* 液态玻璃水滴底座（居中在当前槽位，按压膨起 + 拖动速度拉伸） */}
        <div className="uu-liq-droplet" aria-hidden="true" />

        {/* 单行 7 档刻度标签 */}
        <div className="uu-liq-labels">
          {PRESETS.map((p, idx) => (
            <span
              key={p.id}
              className={`uu-liq-label ${idx === visualIdx ? "active" : ""}`}
              title={presetDesc(p.id)}
            >
              {shortMap[p.id]}
            </span>
          ))}
        </div>

        {/* 液态玻璃前表面折射高光环（叠加于标签之上，保证文字清晰同时呈现通透玻璃反射） */}
        <div className="uu-liq-lens-rim" aria-hidden="true" />
      </div>
    </div>
  );
}
