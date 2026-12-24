// 跨端统一扫码 / 邀请链接分发器（与 Android MainActivity.applyAirhandInvite 100% 互通）：
// 支持：设备配对码 (airhand://device)、电脑端登录二维码 (airhand://auth)、文件快传房间链接 (https://.../?room=...#k=...)、
// 纯 6 位控制码，以及未锁定模式下的中转服务器 / WebDAV / ScanDrop 服务 / airhand-cfg 配置码。
import { invoke } from "@tauri-apps/api/core";
import { openSession } from "./actions";
import { api, toProblem } from "./api";
import { bestCodec } from "./codec";
import { t } from "./i18n";
import { IOS } from "./ios";
import { problemText } from "./messages";
import { presetSettings } from "./presets";
import { parseAnyInvite } from "./qrInvite";
import { store } from "./store";

export interface InviteDispatchResult {
  ok: boolean;
  text: string;
}

/** 在 iPhone / iPad 上调起原生相机 / 相册二维码扫描器，返回扫描文本或 null（取消） */
export async function scanIosQr(): Promise<string | null> {
  if (!IOS) return null;
  const result = await invoke<string | null>("ios_scan_qr");
  const trimmed = result?.trim() ?? "";
  return trimmed ? trimmed : null;
}

/** 解析并执行任意 AirHand 二维码 / 邀请链接（iOS 扫码与桌面粘贴共用） */
export async function applyInvitePayload(rawInput: string): Promise<InviteDispatchResult> {
  const trimmed = rawInput.trim();
  if (!trimmed) return { ok: false, text: t("qr.importInvalid") };

  const st = store.get();
  const app = st.app;
  const draft = st.draft;
  const preset = draft?.preset ?? "balanced";
  const viewOnly = draft?.viewOnly ?? false;
  const codec = bestCodec(st.decoders);
  const online = st.server.state === "connected";
  const privateLocked = !!(app?.addressesLocked || app?.authRequired);

  try {
    if (/^airhand-cfg:\/\//i.test(trimmed) && api.shareConfig) {
      if (privateLocked) return { ok: false, text: t("qr.importInvalid") };
      const res = await api.shareConfig.importText(trimmed);
      store.setApp(res.app);
      return {
        ok: true,
        text: t(res.scandropUpdated ? "shareCfg.importedDrop" : "qr.importShareCfgOk", {
          servers: res.serversImported,
        }),
      };
    }

    const parsed = parseAnyInvite(trimmed);
    if (!parsed) {
      // 兼容纯 6 位控制码（允许中间带空格/连字符）
      const digits = trimmed.replace(/[\s-]/g, "");
      if (/^[1-9]\d{5}$/.test(digits)) {
        store.setNavPage("remote");
        store.patchDraft({ mode: "relay", digits: digits.split(""), pairing: "", error: null });
        if (online) {
          void openSession(digits, presetSettings(preset, codec), { viewOnly });
        }
        return { ok: true, text: t("connect.go") };
      }
      return { ok: false, text: t("qr.importInvalid") };
    }

    if (parsed.kind === "authQr") {
      if (!api.account?.qrScan || !st.account?.loggedIn) {
        return { ok: false, text: t("auth.err.unauthorized") };
      }
      store.openAuthQr(parsed.qrId);
      return { ok: true, text: t("qr.authConfirmLoading") };
    }

    if (parsed.kind === "server") {
      if (!api.saveServers || !app || privateLocked) {
        return { ok: false, text: t("qr.importInvalid") };
      }
      const list = app.servers ?? (app.server ? [{ name: app.server, addr: app.server, fp: app.serverFp ?? "" }] : []);
      const entry = { name: parsed.name || parsed.addr, addr: parsed.addr, fp: parsed.fp ?? "" };
      const lower = entry.addr.toLowerCase();
      const next = [...list.filter((s) => s.addr.toLowerCase() !== lower), entry];
      const updated = await api.saveServers(next, entry.addr);
      store.setApp(updated);
      return { ok: true, text: t("qr.importServerOk") };
    }

    if (parsed.kind === "webdav") {
      if (!api.webdav || privateLocked) {
        return { ok: false, text: t("qr.importInvalid") };
      }
      const existing = await api.webdav.loadConfig();
      await api.webdav.saveConfig({
        ...existing,
        url: parsed.url,
        username: parsed.username ?? existing.username,
        password: parsed.password ?? existing.password,
        remoteFile: parsed.remoteFile ?? existing.remoteFile,
      });
      return { ok: true, text: t("qr.importWebDavOk") };
    }

    if (parsed.kind === "scandropServer") {
      if (!api.scandrop || privateLocked) {
        return { ok: false, text: t("qr.importInvalid") };
      }
      await api.scandrop.saveUrl(parsed.url);
      store.setNavPage("drop");
      return { ok: true, text: t("qr.importScanDropOk") };
    }

    if (parsed.kind === "scandropRoom") {
      if (!api.scandrop?.joinRoom) {
        return { ok: false, text: t("qr.importInvalid") };
      }
      const key = parsed.keyB64 ?? parsed.url.match(/#(?:.*&)?k=([A-Za-z0-9_-]+)/)?.[1];
      if (!key) {
        return { ok: false, text: t("qr.importInvalid") };
      }
      await api.scandrop.joinRoom(parsed.roomId, key, parsed.accountRoom);
      store.setNavPage("drop");
      return { ok: true, text: t("qr.importScanDropRoomOk", { room: parsed.roomId }) };
    }

    if (parsed.kind === "device") {
      let switchedServer = false;
      if (
        !privateLocked &&
        parsed.server &&
        api.saveServers &&
        app &&
        parsed.server.toLowerCase() !== (app.activeServer || app.server).toLowerCase()
      ) {
        const list = app.servers ?? (app.server ? [{ name: app.server, addr: app.server, fp: app.serverFp ?? "" }] : []);
        const entry = { name: parsed.server, addr: parsed.server, fp: parsed.fp ?? "" };
        const lower = entry.addr.toLowerCase();
        const next = [...list.filter((s) => s.addr.toLowerCase() !== lower), entry];
        const updated = await api.saveServers(next, entry.addr);
        store.setApp(updated);
        switchedServer = true;
      }
      let joinedDrop = false;
      if (parsed.sdRoom && parsed.sdKey && api.scandrop?.joinRoom) {
        joinedDrop = await api.scandrop
          .joinRoom(parsed.sdRoom, parsed.sdKey)
          .then(() => true)
          .catch(() => false);
      }
      store.setNavPage("remote");
      store.patchDraft({
        mode: "relay",
        digits: parsed.code.split(""),
        pairing: parsed.pairing ?? "",
        error: null,
      });
      if (switchedServer) {
        return { ok: true, text: t("qr.importDeviceSwitched") };
      }
      if (online) {
        void openSession(parsed.code, presetSettings(preset, codec), {
          pairing: parsed.pairing ?? null,
          viewOnly,
        });
      }
      return {
        ok: true,
        text: joinedDrop ? t("qr.importDeviceAndDropOk") : t("qr.importDeviceOk"),
      };
    }

    return { ok: false, text: t("qr.importInvalid") };
  } catch (ex) {
    return { ok: false, text: problemText(toProblem(ex)) };
  }
}

/** 一键调起 iOS 扫码并自动应用结果（带全局轻提示） */
export async function scanAndApplyIosQr(): Promise<InviteDispatchResult | null> {
  try {
    const raw = await scanIosQr();
    if (!raw) return null;
    const res = await applyInvitePayload(raw);
    store.showToast(res.text, res.ok);
    return res;
  } catch (ex) {
    const msg = problemText(toProblem(ex));
    store.showToast(msg, false);
    return { ok: false, text: msg };
  }
}
