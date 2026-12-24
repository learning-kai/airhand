// 服务端校验的滑块拼图人机验证弹窗（用于发送验证码、短信登录/注册、密码登录、重置密码）
import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { api, type CaptchaChallenge } from "../lib/api";
import { useT } from "../lib/i18n";
import { IconCheck, IconClose, IconRefresh, IconShield, IconWarn } from "./Icons";

export function CaptchaModal({
  purpose,
  onVerified,
  onClose,
}: {
  purpose: string;
  onVerified: (captchaToken: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const [challenge, setChallenge] = useState<CaptchaChallenge | null>(null);
  const [status, setStatus] = useState<"loading" | "ready" | "verifying" | "passed" | "failed" | "error">("loading");
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [offsetX, setOffsetX] = useState(0);
  const [dragging, setDragging] = useState(false);

  const trackRef = useRef<HTMLDivElement | null>(null);
  const thumbRef = useRef<HTMLDivElement | null>(null);
  const challengeRef = useRef<CaptchaChallenge | null>(null);
  const statusRef = useRef(status);
  statusRef.current = status;
  const onVerifiedRef = useRef(onVerified);
  onVerifiedRef.current = onVerified;
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const tRef = useRef(t);
  tRef.current = t;

  const dragStartRef = useRef<{
    kind: "pointer" | "mouse" | "touch";
    id: number;
    startClientX: number;
    startClientY: number;
    startDxPx: number;
    t0: number;
    maxTrack: number;
    maxLogical: number;
    trail: [number, number, number][];
    lastLogical: number;
  } | null>(null);
  const detachWindowDragRef = useRef<(() => void) | null>(null);
  const aliveRef = useRef(true);

  const stopWindowDragListeners = useCallback(() => {
    detachWindowDragRef.current?.();
    detachWindowDragRef.current = null;
  }, []);

  const loadChallenge = useCallback(async () => {
    const authApi = api.account;
    if (!authApi) return;
    stopWindowDragListeners();
    setStatus("loading");
    setStatusMsg(null);
    setOffsetX(0);
    setDragging(false);
    dragStartRef.current = null;
    try {
      const ch = await authApi.captchaChallenge(purpose);
      if (!aliveRef.current) return;
      challengeRef.current = ch;
      setChallenge(ch);
      setStatus("ready");
    } catch {
      if (!aliveRef.current) return;
      challengeRef.current = null;
      setChallenge(null);
      setStatus("error");
      setStatusMsg(tRef.current("auth.captcha.loadFail"));
    }
  }, [purpose, stopWindowDragListeners]);

  // 仅在弹窗挂载或 purpose 改变时拉取题目，避免父组件重渲染（如扫码倒计时）打断拖动或重置题目
  useEffect(() => {
    aliveRef.current = true;
    void loadChallenge();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && statusRef.current !== "verifying" && statusRef.current !== "passed") {
        onCloseRef.current();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      aliveRef.current = false;
      stopWindowDragListeners();
      window.removeEventListener("keydown", onKey);
    };
  }, [loadChallenge, stopWindowDragListeners]);

  const maxLogical = challenge ? Math.max(1, challenge.width - challenge.pieceSize) : 248;

  const updateDragPosition = useCallback((clientX: number, clientY: number) => {
    const st = dragStartRef.current;
    if (!st) return;
    const dxPx = Math.max(0, Math.min(st.maxTrack, st.startDxPx + (clientX - st.startClientX)));
    const dyPx = Math.round(clientY - st.startClientY);
    const logicalX = Math.round((dxPx / st.maxTrack) * st.maxLogical);
    const dt = Math.max(0, Math.round(performance.now() - st.t0));
    setOffsetX(logicalX);
    st.lastLogical = logicalX;
    if (st.trail.length < 400) {
      const prev = st.trail[st.trail.length - 1];
      if (!prev || prev[0] !== logicalX || dt - prev[2] >= 12) {
        st.trail.push([logicalX, dyPx, dt]);
      }
    }
  }, []);

  const finishDrag = useCallback(async () => {
    stopWindowDragListeners();
    const st = dragStartRef.current;
    dragStartRef.current = null;
    const curChallenge = challengeRef.current;
    if (!st || !curChallenge || !api.account) {
      setDragging(false);
      return;
    }
    setDragging(false);
    const durationMs = Math.max(1, Math.round(performance.now() - st.t0));
    const finalX = st.lastLogical;
    if (finalX < 25) {
      setOffsetX(0);
      return;
    }
    if (st.trail.length < 4) {
      st.trail.push([Math.round(finalX * 0.35), 0, Math.round(durationMs * 0.35)]);
      st.trail.push([Math.round(finalX * 0.7), 1, Math.round(durationMs * 0.7)]);
    }
    st.trail.push([finalX, 0, durationMs]);
    setStatus("verifying");
    try {
      const res = await api.account.captchaVerify(curChallenge.challengeId, finalX, durationMs, st.trail);
      if (!aliveRef.current) return;
      if (res.ok && res.captchaToken) {
        setStatus("passed");
        setStatusMsg(tRef.current("auth.captcha.passed"));
        window.setTimeout(() => {
          if (aliveRef.current) onVerifiedRef.current(res.captchaToken);
        }, 280);
      } else {
        throw new Error("captcha_failed");
      }
    } catch {
      if (!aliveRef.current) return;
      setStatus("failed");
      setStatusMsg(tRef.current("auth.captcha.mismatch"));
      window.setTimeout(() => {
        if (aliveRef.current) void loadChallenge();
      }, 650);
    }
  }, [loadChallenge, stopWindowDragListeners]);

  const cancelDrag = useCallback(() => {
    stopWindowDragListeners();
    dragStartRef.current = null;
    setDragging(false);
    setOffsetX(0);
  }, [stopWindowDragListeners]);

  const beginDrag = useCallback(
    (
      kind: "pointer" | "mouse" | "touch",
      id: number,
      clientX: number,
      clientY: number,
      captureEl?: HTMLElement | null,
    ) => {
      if (statusRef.current !== "ready" || !challengeRef.current) return;
      if (dragStartRef.current) return;
      const track = trackRef.current;
      if (!track) return;
      stopWindowDragListeners();

      const trackRect = track.getBoundingClientRect();
      const thumbWidth = thumbRef.current?.offsetWidth || 46;
      const maxTrack = Math.max(1, trackRect.width - thumbWidth);
      const curChallenge = challengeRef.current;
      const curMaxLogical = Math.max(1, curChallenge.width - curChallenge.pieceSize);

      // 若用户直接按在滑块上，从 0 开始随手指增量拖动；若按在轨道右侧位置，平滑以当前落点起算
      const relX = clientX - trackRect.left;
      const startDxPx = relX > thumbWidth + 10 ? Math.max(0, Math.min(maxTrack, relX - thumbWidth / 2)) : 0;
      const initialLogical = Math.round((startDxPx / maxTrack) * curMaxLogical);

      if (kind === "pointer" && captureEl) {
        try {
          captureEl.setPointerCapture(id);
        } catch {
          // 某些 WebView / 输入设备不支持 pointer capture，依赖下方全局事件兜底
        }
      }

      setDragging(true);
      setStatusMsg(null);
      setOffsetX(initialLogical);
      dragStartRef.current = {
        kind,
        id,
        startClientX: clientX,
        startClientY: clientY,
        startDxPx,
        t0: performance.now(),
        maxTrack,
        maxLogical: curMaxLogical,
        trail: initialLogical > 0 ? [[0, 0, 0], [initialLogical, 0, 16]] : [[0, 0, 0]],
        lastLogical: initialLogical,
      };

      const onPointerMove = (ev: PointerEvent) => {
        const st = dragStartRef.current;
        if (!st || st.kind !== "pointer" || st.id !== ev.pointerId) return;
        ev.preventDefault();
        updateDragPosition(ev.clientX, ev.clientY);
      };
      const onPointerUp = (ev: PointerEvent) => {
        const st = dragStartRef.current;
        if (!st || st.kind !== "pointer" || st.id !== ev.pointerId) return;
        void finishDrag();
      };
      const onPointerCancel = (ev: PointerEvent) => {
        const st = dragStartRef.current;
        if (!st || st.kind !== "pointer" || st.id !== ev.pointerId) return;
        cancelDrag();
      };
      const onMouseMove = (ev: MouseEvent) => {
        const st = dragStartRef.current;
        if (!st) return;
        if (st.kind === "pointer" || st.kind === "mouse") {
          ev.preventDefault();
          updateDragPosition(ev.clientX, ev.clientY);
        }
      };
      const onMouseUp = () => {
        const st = dragStartRef.current;
        if (!st) return;
        if (st.kind === "pointer" || st.kind === "mouse") {
          void finishDrag();
        }
      };
      const onTouchMove = (ev: TouchEvent) => {
        const st = dragStartRef.current;
        if (!st || st.kind !== "touch") return;
        const touch = Array.from(ev.touches).find((tt) => tt.identifier === st.id) ?? ev.touches[0];
        if (!touch) return;
        ev.preventDefault();
        updateDragPosition(touch.clientX, touch.clientY);
      };
      const onTouchEnd = () => {
        const st = dragStartRef.current;
        if (!st || st.kind !== "touch") return;
        void finishDrag();
      };
      const onBlur = () => {
        if (dragStartRef.current) void finishDrag();
      };

      window.addEventListener("pointermove", onPointerMove, { passive: false });
      window.addEventListener("pointerup", onPointerUp);
      window.addEventListener("pointercancel", onPointerCancel);
      window.addEventListener("mousemove", onMouseMove, { passive: false });
      window.addEventListener("mouseup", onMouseUp);
      window.addEventListener("touchmove", onTouchMove, { passive: false });
      window.addEventListener("touchend", onTouchEnd);
      window.addEventListener("touchcancel", onTouchEnd);
      window.addEventListener("blur", onBlur);

      detachWindowDragRef.current = () => {
        window.removeEventListener("pointermove", onPointerMove);
        window.removeEventListener("pointerup", onPointerUp);
        window.removeEventListener("pointercancel", onPointerCancel);
        window.removeEventListener("mousemove", onMouseMove);
        window.removeEventListener("mouseup", onMouseUp);
        window.removeEventListener("touchmove", onTouchMove);
        window.removeEventListener("touchend", onTouchEnd);
        window.removeEventListener("touchcancel", onTouchEnd);
        window.removeEventListener("blur", onBlur);
      };
    },
    [cancelDrag, finishDrag, stopWindowDragListeners, updateDragPosition],
  );

  const onTrackPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    e.stopPropagation();
    if (e.pointerType === "mouse" && e.button !== 0) return;
    e.preventDefault();
    beginDrag("pointer", e.pointerId, e.clientX, e.clientY, trackRef.current);
  };

  const onTrackMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    e.stopPropagation();
    if (e.button !== 0) return;
    // 若 PointerEvent 未触发（极少数嵌入式 WebView），回退到 MouseEvent 接管拖动
    if (!dragStartRef.current) {
      e.preventDefault();
      beginDrag("mouse", -1, e.clientX, e.clientY);
    }
  };

  const onTrackTouchStart = (e: React.TouchEvent<HTMLDivElement>) => {
    e.stopPropagation();
    if (!dragStartRef.current && e.touches.length > 0) {
      const touch = e.touches[0];
      beginDrag("touch", touch.identifier, touch.clientX, touch.clientY);
    }
  };

  const pct = Math.max(0, Math.min(1, offsetX / maxLogical));

  const modalNode = (
    <div
      className="modal-backdrop captcha-backdrop"
      data-tauri-drag-region="false"
      onMouseDown={(e) => {
        e.stopPropagation();
        if (e.target === e.currentTarget && status !== "verifying" && status !== "passed") {
          onCloseRef.current();
        }
      }}
      onPointerDown={(e) => {
        e.stopPropagation();
      }}
    >
      <div
        className={`modal captcha-modal ${status === "failed" ? "shake" : ""}`}
        data-tauri-drag-region="false"
        role="dialog"
        aria-modal="true"
        onMouseDown={(e) => e.stopPropagation()}
        onPointerDown={(e) => e.stopPropagation()}
      >
        <div className="captcha-head">
          <div className="captcha-title">
            <IconShield size={16} />
            <span>{t("auth.captcha.title")}</span>
          </div>
          <div className="captcha-head-actions">
            <button
              type="button"
              className="icon-btn"
              title={t("auth.captcha.refresh")}
              disabled={status === "loading" || status === "verifying" || status === "passed"}
              onClick={() => void loadChallenge()}
            >
              <IconRefresh size={15} />
            </button>
            <button
              type="button"
              className="icon-btn"
              title={t("confirm.cancel")}
              disabled={status === "verifying" || status === "passed"}
              onClick={() => onCloseRef.current()}
            >
              <IconClose size={15} />
            </button>
          </div>
        </div>

        <div className="captcha-stage">
          {challenge ? (
            <div
              className="captcha-canvas"
              style={{ aspectRatio: `${challenge.width} / ${challenge.height}` }}
            >
              <img className="captcha-bg" src={challenge.bgPng} alt="" draggable={false} />
              <img
                className="captcha-piece"
                src={challenge.piecePng}
                alt=""
                draggable={false}
                style={{
                  width: `${(challenge.pieceSize / challenge.width) * 100}%`,
                  height: `${(challenge.pieceSize / challenge.height) * 100}%`,
                  top: `${(challenge.y / challenge.height) * 100}%`,
                  left: `${(offsetX / challenge.width) * 100}%`,
                }}
              />
              {status === "verifying" && (
                <div className="captcha-overlay">
                  <span className="spinner" />
                </div>
              )}
              {status === "passed" && (
                <div className="captcha-overlay ok">
                  <IconCheck size={24} />
                  <span>{t("auth.captcha.passed")}</span>
                </div>
              )}
            </div>
          ) : (
            <div className="captcha-canvas captcha-loading">
              {status === "error" ? (
                <>
                  <IconWarn size={20} />
                  <span>{statusMsg || t("auth.captcha.loadFail")}</span>
                  <button type="button" className="btn btn-sm btn-primary" onClick={() => void loadChallenge()}>
                    {t("auth.captcha.refresh")}
                  </button>
                </>
              ) : (
                <>
                  <span className="spinner" />
                  <span className="muted small">{t("auth.captcha.loading")}</span>
                </>
              )}
            </div>
          )}
        </div>

        <div
          ref={trackRef}
          className={`captcha-track ${dragging ? "dragging" : ""} ${status === "passed" ? "ok" : status === "failed" ? "err" : ""}`}
          data-tauri-drag-region="false"
          onPointerDown={onTrackPointerDown}
          onMouseDown={onTrackMouseDown}
          onTouchStart={onTrackTouchStart}
        >
          <div className="captcha-fill" style={{ width: `calc(${pct * 100}% + ${23 * (1 - pct)}px)` }} />
          <div className="captcha-track-label">
            {status === "passed"
              ? t("auth.captcha.passed")
              : status === "failed"
                ? t("auth.captcha.mismatch")
                : status === "verifying"
                  ? t("auth.captcha.verifying")
                  : t("auth.captcha.hint")}
          </div>
          <div
            ref={thumbRef}
            role="slider"
            tabIndex={status === "ready" ? 0 : -1}
            aria-label={t("auth.captcha.hint")}
            aria-valuemin={0}
            aria-valuemax={maxLogical}
            aria-valuenow={offsetX}
            aria-disabled={status !== "ready"}
            className={`captcha-thumb ${status !== "ready" ? "disabled" : ""}`}
            data-tauri-drag-region="false"
            draggable={false}
            style={{ left: `calc(${pct} * (100% - 46px))` }}
          >
            {status === "passed" ? <IconCheck size={17} /> : <span className="captcha-arrow">→</span>}
          </div>
        </div>
      </div>
    </div>
  );

  return typeof document !== "undefined" ? createPortal(modalNode, document.body) : modalNode;
}
