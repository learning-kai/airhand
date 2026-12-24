import type { Codec, QualitySettings } from "./api";
import { t } from "./i18n";

export type PresetId = "saver" | "balanced" | "smooth" | "hd" | "native" | "ultra" | "extreme";

export interface Preset {
  id: PresetId;
  settings: Omit<QualitySettings, "codec">;
}

/** 各档以自适应码率上限起步，可在会话里单独选择固定码率。 */
export const PRESETS: Preset[] = [
  { id: "saver", settings: { fps: 24, bitrateKbps: 1200, maxShort: 720, adaptive: true } },
  { id: "balanced", settings: { fps: 30, bitrateKbps: 4000, maxShort: 1080, adaptive: true } },
  { id: "smooth", settings: { fps: 60, bitrateKbps: 8000, maxShort: 1080, adaptive: true } },
  { id: "hd", settings: { fps: 60, bitrateKbps: 16000, maxShort: 1440, adaptive: true } },
  { id: "native", settings: { fps: 60, bitrateKbps: 30000, maxShort: 0, adaptive: true } },
  { id: "ultra", settings: { fps: 90, bitrateKbps: 60000, maxShort: 0, adaptive: true } },
  { id: "extreme", settings: { fps: 120, bitrateKbps: 150000, maxShort: 0, adaptive: true } },
];

export const DEFAULT_PRESET: PresetId = "balanced";

export const presetName = (id: PresetId) => t(`preset.${id}`);
export const presetDesc = (id: PresetId) => t(`preset.${id}.desc`);
export const codecHint = (c: Codec) => t(`codec.hint.${c}`);

export function presetSettings(id: PresetId, codec: Codec): QualitySettings {
  const p = PRESETS.find((p) => p.id === id) ?? PRESETS[1];
  return { ...p.settings, codec };
}

/** 判断当前设置是否与某个预设一致 */
export function matchPreset(s: QualitySettings): PresetId | null {
  const p = PRESETS.find(
    (p) =>
      p.settings.fps === s.fps &&
      p.settings.bitrateKbps === s.bitrateKbps &&
      p.settings.maxShort === s.maxShort &&
      p.settings.adaptive === s.adaptive,
  );
  return p?.id ?? null;
}

/** 自定义时只用于定位滑钮，保留用户实际选择的帧率和码率。 */
export function clarityAnchor(s: QualitySettings): PresetId {
  if (s.maxShort === 0 || s.maxShort > 1440) {
    if (s.bitrateKbps >= 100000 && (s.fps >= 120 || !s.adaptive)) return "extreme";
    return s.fps >= 90 && s.bitrateKbps >= 50000 ? "ultra" : "native";
  }
  if (s.maxShort > 1080) return "hd";
  if (s.maxShort <= 720) return "saver";
  return s.fps >= 45 || s.bitrateKbps >= 6000 ? "smooth" : "balanced";
}

export const CODEC_LABEL: Record<Codec, string> = {
  h264: "H.264",
  h265: "H.265 / HEVC",
  av1: "AV1",
};
