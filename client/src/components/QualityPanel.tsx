import { useEffect, useId, useRef, useState } from "react";
import type { Codec, QualitySettings } from "../lib/api";
import { useT } from "../lib/i18n";
import { IOS } from "../lib/ios";
import { CODEC_PRIORITY, codecUsable } from "../lib/codec";
import { ENHANCE_LEVELS } from "../lib/enhance";
import { CODEC_LABEL, codecHint, presetSettings, REFRESH_RATES, withFrameRate } from "../lib/presets";
import type { RemoteSession } from "../lib/session";
import { store, useSession, useStore } from "../lib/store";
import { IconClose, IconInfo } from "./Icons";
import { Popover } from "./Popover";
import { QualityPicker } from "./QualityPicker";

const FPS = [15, 24, 30, ...REFRESH_RATES];
/** 没有 label 的是"原始分辨率"（文字随界面语言） */
const RES: { v: number; label?: string }[] = [
  { v: 720, label: "720p" },
  { v: 1080, label: "1080p" },
  { v: 1440, label: "1440p" },
  { v: 2160, label: "4K" },
  { v: 0 },
];

// 码率滑块使用对数刻度：0.5 ~ 200 Mbps（与协议里 QualitySettings 的上限 200_000 kbps 一致）
const MIN_KBPS = 500;
const MAX_KBPS = 200000;
const toSlider = (kbps: number) =>
  (Math.log(Math.max(MIN_KBPS, Math.min(MAX_KBPS, kbps)) / MIN_KBPS) / Math.log(MAX_KBPS / MIN_KBPS)) * 100;
function pointerPosition(event: React.PointerEvent<HTMLInputElement>): number {
  const rect = event.currentTarget.getBoundingClientRect();
  // 16px 滑钮的中心在两端各留 8px。
  return Math.max(0, Math.min(100, (event.clientX - rect.left - 8) * 100 / Math.max(1, rect.width - 16)));
}
const fromSlider = (v: number) => {
  const k = MIN_KBPS * Math.pow(MAX_KBPS / MIN_KBPS, v / 100);
  return k >= 10000 ? Math.round(k / 1000) * 1000 : Math.round(k / 100) * 100;
};
export const fmtKbps = (k: number) =>
  k >= 1000 ? `${(k / 1000).toFixed(k >= 10000 ? 0 : 1)} Mbps` : `${Math.round(k)} kbps`;

/**
 * 左边一列的名称。有说明的带一个 ⓘ，鼠标停在名称上显示说明：说明文字不再平铺在面板里，窗口矮时也放得下。
 * `htmlFor`：点名称就切换右边的开关
 */
function Label({ text, hint, htmlFor }: { text: string; hint?: string; htmlFor?: string }) {
  return (
    <label className="qp-label" title={hint} htmlFor={htmlFor}>
      {text}
      {hint && <IconInfo size={12} />}
    </label>
  );
}

/**
 * 画质面板：预设一行，下面是发给对方的各项设置（左名称 / 右控件，一项一行），最后是只影响本机显示的画面增强
 * （光标怎么显示在工具栏的鼠标菜单里，见 SessionView）。
 * 标题与底部的编码器信息固定，中间放不下时滚动（高度上限见 Popover 的 --pop-max-h）
 */
export function QualityPanel({ s, onClose }: { s: RemoteSession; onClose: () => void }) {
  const t = useT();
  useSession(s);
  const decoders = useStore((st) => st.decoders);
  const enhance = useStore((st) => st.enhance);
  const adaptiveId = useId();
  const cur = s.settings;
  const [sliderPos, setSliderPos] = useState<number | null>(null);
  const drag = useRef<{ pointer: number; base: QualitySettings } | null>(null);
  const draftKbps = sliderPos === null ? cur.bitrateKbps : fromSlider(sliderPos);
  const position = sliderPos ?? toSlider(cur.bitrateKbps);
  const preview = draftKbps === cur.bitrateKbps ? cur : { ...cur, bitrateKbps: draftKbps };

  // 只在松手时请求切换码率，避免延时回调覆盖新档位。
  const resetSlider = () => {
    drag.current = null;
    setSliderPos(null);
  };
  useEffect(resetSlider, [s, s.sid, cur]);
  const apply = (patch: Partial<QualitySettings>) => {
    resetSlider();
    s.updateSettings({ ...s.settings, ...patch });
  };
  const setBitrate = (position: number) => {
    const bitrateKbps = fromSlider(position);
    if (bitrateKbps !== s.settings.bitrateKbps) apply({ bitrateKbps });
  };
  const codecOk = (c: Codec) => codecUsable(c, decoders, s.hostCodecs);
  // 高亮对方实际在用的格式（与工具栏一致）：请求的格式对方建不起来时会回退到 H.264
  const activeCodec = s.encoder?.codec ?? cur.codec;
  const encoderLine =
    s.encoder &&
    t("quality.encoder", {
      name: s.encoder.name,
      kind: s.encoder.hardware ? t("quality.hardware") : t("quality.software"),
      size: `${s.encoder.width}×${s.encoder.height}`,
    });

  const controls = (
    <>
      <div className="qp-body">
        <QualityPicker
          key={s.sid}
          label={t("quality.preset")}
          preset={preview}
          codec={cur.codec}
          disabled={false}
          onChange={(id) => apply(presetSettings(id, s.settings.codec))}
        />

        <div className="qp-grid">
          <Label text={t("quality.resolution")} />
          <div className="segmented">
            {RES.map((r) => (
              <button key={r.v} className={cur.maxShort === r.v ? "active" : ""} onClick={() => apply({ maxShort: r.v })}>
                {r.label ?? t("quality.native")}
              </button>
            ))}
          </div>

          <Label text={t("quality.fps")} />
          <div className="segmented qp-fps">
            {FPS.map((f) => (
              <button key={f} className={cur.fps === f ? "active" : ""} onClick={() => apply(withFrameRate(cur, f))}>
                {f}
              </button>
            ))}
          </div>

          <Label text={t("quality.bitrate")} hint={`0.5 ~ 200 Mbps · ${t("quality.idleHint")}`} />
          <div className="qp-bitrate">
            <input
              type="range"
              min={0}
              max={100}
              step={0.5}
              value={position}
              style={{ "--bitrate-pos": `${position}%` } as React.CSSProperties}
              aria-label={t("quality.bitrate")}
              aria-valuetext={fmtKbps(draftKbps)}
              onPointerDown={(e) => {
                if (e.button !== 0 || !e.isPrimary || drag.current) return;
                e.preventDefault();
                e.currentTarget.focus({ preventScroll: true });
                drag.current = { pointer: e.pointerId, base: cur };
                e.currentTarget.setPointerCapture(e.pointerId);
                setSliderPos(pointerPosition(e));
              }}
              onPointerMove={(e) => {
                if (drag.current?.pointer === e.pointerId) setSliderPos(pointerPosition(e));
              }}
              onPointerUp={(e) => {
                const pending = drag.current;
                if (pending?.pointer !== e.pointerId) return;
                resetSlider();
                if (s.settings === pending.base) setBitrate(pointerPosition(e));
              }}
              onPointerCancel={resetSlider}
              onLostPointerCapture={resetSlider}
              onChange={(e) => {
                if (drag.current) return;
                const next = Number(e.target.value);
                setSliderPos(next);
                setBitrate(next);
              }}
            />
            <span className="qp-value">{fmtKbps(draftKbps)}</span>
          </div>

          <Label text={t("quality.adaptive")} hint={t("quality.adaptiveHint")} htmlFor={adaptiveId} />
          <input
            id={adaptiveId}
            type="checkbox"
            className="switch"
            checked={cur.adaptive}
            onChange={(e) => apply({ adaptive: e.target.checked })}
          />

          <Label text={t("quality.codec")} />
          <div className="segmented">
            {CODEC_PRIORITY.map((c) => {
              const ok = codecOk(c);
              const why = !decoders.includes(c) ? t("quality.noDecoder") : t("quality.noEncoder");
              return (
                <button
                  key={c}
                  className={activeCodec === c ? "active" : ""}
                  disabled={!ok}
                  onClick={() => apply({ codec: c })}
                  title={ok ? codecHint(c) : why}
                >
                  {CODEC_LABEL[c]}
                </button>
              );
            })}
          </div>

          {/* 本机显示的偏好，不发给对方；所有连接通用（见 store.ts） */}
          <div className="qp-section">{t("quality.local")}</div>
          <Label text={t("quality.enhance")} hint={t("quality.enhance.hint")} />
          <div className="segmented">
            {ENHANCE_LEVELS.map((l) => (
              <button key={l} className={enhance === l ? "active" : ""} onClick={() => store.setEnhance(l)}>
                {t(`quality.enhance.${l}`)}
              </button>
            ))}
          </div>
        </div>
      </div>

      {encoderLine && (
        <div className="qp-foot" title={encoderLine}>
          {encoderLine}
        </div>
      )}
    </>
  );

  if (IOS) return <div className="quality-panel">{controls}</div>;
  return (
    <Popover className="quality-panel" onClose={onClose}>
      <div className="qp-head pop-title">
        {t("quality.title")}
        <button type="button" className="qp-close" onClick={onClose} aria-label={t("common.close")}>
          <IconClose size={16} />
        </button>
      </div>
      {controls}
    </Popover>
  );
}
