import { useEffect, useId, useRef, useState } from "react";
import type { Codec, QualitySettings } from "../lib/api";
import { useT } from "../lib/i18n";
import { CODEC_PRIORITY, codecUsable } from "../lib/codec";
import { ENHANCE_LEVELS } from "../lib/enhance";
import { CODEC_LABEL, PRESETS, codecHint, matchPreset, presetDesc, presetName, presetSettings } from "../lib/presets";
import type { RemoteSession } from "../lib/session";
import { store, useSession, useStore } from "../lib/store";
import { IconInfo } from "./Icons";
import { Popover } from "./Popover";

const FPS = [15, 24, 30, 60, 90, 120];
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
const toSlider = (kbps: number) => (Math.log(kbps / MIN_KBPS) / Math.log(MAX_KBPS / MIN_KBPS)) * 100;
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
 * 右侧控制抽屉内的核心画质区：预设分段条 + 对数码率滑块
 */
export function QualityDrawerPrimary({ s }: { s: RemoteSession }) {
  const t = useT();
  useSession(s);
  const [draftKbps, setDraftKbps] = useState(s.settings.bitrateKbps);
  const timer = useRef<number | undefined>(undefined);
  const cur = s.settings;
  const preset = matchPreset(cur);

  useEffect(() => setDraftKbps(cur.bitrateKbps), [cur.bitrateKbps]);
  useEffect(() => () => clearTimeout(timer.current), []);

  const apply = (patch: Partial<QualitySettings>) => s.updateSettings({ ...s.settings, ...patch });
  const pct = Math.max(0, Math.min(100, toSlider(draftKbps)));

  return (
    <div className="hud-section">
      <div className="hud-section-head">
        <span>{t("quality.preset")}</span>
        {preset === null && <span className="hud-custom-badge">{t("quality.custom")}</span>}
      </div>
      <div className="hud-seg" role="group" aria-label={t("quality.preset")}>
        {PRESETS.map((p) => (
          <button
            key={p.id}
            className={preset === p.id ? "active" : ""}
            title={presetDesc(p.id)}
            onClick={() => {
              s.updateSettings(presetSettings(p.id, cur.codec));
              s.focus();
            }}
          >
            {presetName(p.id)}
          </button>
        ))}
      </div>

      <div className="hud-slider-row">
        <div className="hud-slider-meta">
          <span title={`0.5 ~ 200 Mbps · ${t("quality.idleHint")}`}>{t("quality.bitrate")}</span>
          <span className="hud-slider-val">{fmtKbps(draftKbps)}</span>
        </div>
        <input
          type="range"
          className="hud-range"
          min={0}
          max={100}
          step={0.5}
          value={pct}
          style={{ ["--pct" as string]: `${pct}%` }}
          aria-label={t("quality.bitrate")}
          onChange={(e) => {
            const k = fromSlider(Number(e.target.value));
            setDraftKbps(k);
            clearTimeout(timer.current);
            timer.current = window.setTimeout(() => apply({ bitrateKbps: k }), 250);
          }}
        />
      </div>
    </div>
  );
}

/**
 * 右侧控制抽屉「专业设置」折叠区内的编码与画质细项
 */
export function QualityDrawerPro({ s }: { s: RemoteSession }) {
  const t = useT();
  useSession(s);
  const decoders = useStore((st) => st.decoders);
  const enhance = useStore((st) => st.enhance);
  const adaptiveId = useId();
  const cur = s.settings;

  const apply = (patch: Partial<QualitySettings>) => s.updateSettings({ ...s.settings, ...patch });
  const codecOk = (c: Codec) => codecUsable(c, decoders, s.hostCodecs);
  const activeCodec = s.encoder?.codec ?? cur.codec;
  const encoderLine =
    s.encoder &&
    t("quality.encoder", {
      name: s.encoder.name,
      kind: s.encoder.hardware ? t("quality.hardware") : t("quality.software"),
      size: `${s.encoder.width}×${s.encoder.height}`,
    });

  return (
    <div className="hud-pro-block">
      <div className="hud-pro-item">
        <div className="hud-pro-label">{t("quality.resolution")}</div>
        <div className="hud-seg compact">
          {RES.map((r) => (
            <button key={r.v} className={cur.maxShort === r.v ? "active" : ""} onClick={() => apply({ maxShort: r.v })}>
              {r.label ?? t("quality.native")}
            </button>
          ))}
        </div>
      </div>

      <div className="hud-pro-item">
        <div className="hud-pro-label">{t("quality.fps")}</div>
        <div className="hud-seg compact">
          {FPS.map((f) => (
            <button key={f} className={cur.fps === f ? "active" : ""} onClick={() => apply({ fps: f })}>
              {f}
            </button>
          ))}
        </div>
      </div>

      <div className="hud-pro-item">
        <div className="hud-pro-label">{t("quality.codec")}</div>
        <div className="hud-seg compact">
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
      </div>

      <label className="hud-toggle-row compact" htmlFor={adaptiveId} title={t("quality.adaptiveHint")}>
        <span className="hud-toggle-text">{t("quality.adaptive")}</span>
        <input
          id={adaptiveId}
          type="checkbox"
          className="switch"
          checked={cur.adaptive}
          onChange={(e) => apply({ adaptive: e.target.checked })}
        />
      </label>

      <div className="hud-pro-item">
        <div className="hud-pro-label" title={t("quality.enhance.hint")}>
          {t("quality.enhance")}
        </div>
        <div className="hud-seg compact">
          {ENHANCE_LEVELS.map((l) => (
            <button key={l} className={enhance === l ? "active" : ""} onClick={() => store.setEnhance(l)}>
              {t(`quality.enhance.${l}`)}
            </button>
          ))}
        </div>
      </div>

      {encoderLine && (
        <div className="hud-encoder-foot" title={encoderLine}>
          {encoderLine}
        </div>
      )}
    </div>
  );
}

/**
 * 画质面板：保留独立 Popover 版本以兼容外部调用
 */
export function QualityPanel({ s, onClose }: { s: RemoteSession; onClose: () => void }) {
  const t = useT();
  useSession(s);
  const decoders = useStore((st) => st.decoders);
  const enhance = useStore((st) => st.enhance);
  const [draftKbps, setDraftKbps] = useState(s.settings.bitrateKbps);
  const timer = useRef<number | undefined>(undefined);
  const adaptiveId = useId();
  const cur = s.settings;
  const preset = matchPreset(cur);

  useEffect(() => setDraftKbps(cur.bitrateKbps), [cur.bitrateKbps]);

  const apply = (patch: Partial<QualitySettings>) => s.updateSettings({ ...s.settings, ...patch });
  const codecOk = (c: Codec) => codecUsable(c, decoders, s.hostCodecs);
  const activeCodec = s.encoder?.codec ?? cur.codec;
  const encoderLine =
    s.encoder &&
    t("quality.encoder", {
      name: s.encoder.name,
      kind: s.encoder.hardware ? t("quality.hardware") : t("quality.software"),
      size: `${s.encoder.width}×${s.encoder.height}`,
    });

  return (
    <Popover className="quality-panel" onClose={onClose}>
      <div className="qp-head pop-title">{t("quality.title")}</div>

      <div className="qp-body">
        <div className="segmented wrap" role="group" aria-label={t("quality.preset")}>
          {PRESETS.map((p) => (
            <button
              key={p.id}
              className={preset === p.id ? "active" : ""}
              title={presetDesc(p.id)}
              onClick={() => s.updateSettings(presetSettings(p.id, cur.codec))}
            >
              {presetName(p.id)}
            </button>
          ))}
          <button className={preset === null ? "active" : ""} disabled>
            {t("quality.custom")}
          </button>
        </div>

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
          <div className="segmented">
            {FPS.map((f) => (
              <button key={f} className={cur.fps === f ? "active" : ""} onClick={() => apply({ fps: f })}>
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
              value={toSlider(draftKbps)}
              aria-label={t("quality.bitrate")}
              onChange={(e) => {
                const k = fromSlider(Number(e.target.value));
                setDraftKbps(k);
                clearTimeout(timer.current);
                timer.current = window.setTimeout(() => apply({ bitrateKbps: k }), 250);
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
    </Popover>
  );
}
