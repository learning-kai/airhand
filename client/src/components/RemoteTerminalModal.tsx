// 远端交互式终端弹窗：支持从设备列表直接经轻连接访问远端设备命令行（Windows PowerShell/CMD 或 Unix Shell），
// 提供 ANSI 彩色渲染、字号缩放、历史命令回溯，以及基于历史/常用命令/子命令/远端真实文件目录的智能代码补全。
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useT } from "../lib/i18n";
import { errorText } from "../lib/messages";
import { b64ToBytes, bytesToB64, RemoteToolLink, type RemoteTarget } from "../lib/remoteTools";
import {
  computeTerminalSuggestions,
  extractRemotePathQuery,
  predictCwdAfterCommand,
  type RemoteDirEntry,
  type TermSuggestion,
} from "../lib/terminalCompletion";
import { VtScreen } from "../lib/vtScreen";
import { IconClose, IconRefresh, IconTerminal } from "./Icons";

export function RemoteTerminalModal({
  target,
  initialCwd,
  onClose,
}: {
  target: RemoteTarget;
  initialCwd?: string;
  onClose: () => void;
}) {
  const t = useT();
  const isWin = /win/i.test(target.os || "");
  const [shellPref, setShellPref] = useState<string>(isWin ? "powershell" : "");
  const [elevated, setElevated] = useState(false);
  const [minimized, setMinimized] = useState(false);
  const [hasUnread, setHasUnread] = useState(false);
  const [screenFocused, setScreenFocused] = useState(false);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [shellLabel, setShellLabel] = useState("");
  const [cwdLabel, setCwdLabel] = useState(initialCwd ?? "");
  const [status, setStatus] = useState<"connecting" | "open" | "exited" | "error">("connecting");
  const [errMsg, setErrMsg] = useState<string | null>(null);
  const vtRef = useRef<VtScreen>(new VtScreen(110, 32));
  const [vtRev, setVtRev] = useState(0);
  const [cmdInput, setCmdInput] = useState("");
  const [fontSize, setFontSize] = useState(13);
  const [history, setHistory] = useState<string[]>([]);
  const [historyIdx, setHistoryIdx] = useState(-1);
  const [activeSuggestIdx, setActiveSuggestIdx] = useState(0);
  const [remoteEntries, setRemoteEntries] = useState<RemoteDirEntry[]>([]);
  const [copiedFlash, setCopiedFlash] = useState(false);
  const [restartTick, setRestartTick] = useState(0);

  const linkRef = useRef<RemoteToolLink | null>(null);
  const termIdRef = useRef(1);
  const minimizedRef = useRef(false);
  minimizedRef.current = minimized;
  const screenRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const dirCacheRef = useRef<Map<string, RemoteDirEntry[]>>(new Map());
  const decoderRef = useRef(new TextDecoder("utf-8", { fatal: false }));

  const sendRaw = useCallback((text: string) => {
    const link = linkRef.current;
    if (!link || !text) return;
    const bytes = new TextEncoder().encode(text);
    void link.termSend({ op: "input", termId: termIdRef.current, data: bytesToB64(bytes) });
  }, []);

  useEffect(() => {
    let alive = true;
    const link = new RemoteToolLink();
    linkRef.current = link;
    const tid = termIdRef.current;
    decoderRef.current = new TextDecoder("utf-8", { fatal: false });
    dirCacheRef.current.clear();
    vtRef.current = new VtScreen(110, 32);
    setVtRev((v) => v + 1);
    setStatus("connecting");
    setErrMsg(null);

    const unsubTerm = link.onTerm((ev) => {
      if (!alive || ev.termId !== tid) return;
      if (ev.kind === "opened") {
        setShellLabel(ev.shell);
        if (ev.cwd) setCwdLabel(ev.cwd);
        setStatus("open");
      } else if (ev.kind === "output") {
        setStatus((prev) => (prev === "connecting" ? "open" : prev));
        const raw = decoderRef.current.decode(b64ToBytes(ev.data), { stream: true });
        vtRef.current.feed(raw);
        setVtRev((v) => v + 1);
        if (minimizedRef.current) setHasUnread(true);
      } else if (ev.kind === "exited") {
        setStatus("exited");
        vtRef.current.feed(`\r\n\x1b[90m[process exited${ev.code != null ? ` (code ${ev.code})` : ""}]\x1b[0m\r\n`);
        setVtRev((v) => v + 1);
      } else if (ev.kind === "error") {
        setStatus("error");
        setErrMsg(ev.message);
      }
    });

    const unsubClose = link.onClose((reason) => {
      if (!alive) return;
      setStatus("error");
      setErrMsg(reason);
    });

    (async () => {
      try {
        await link.connect(target);
        if (!alive) return;
        let targetCwd = initialCwd || null;
        if (!targetCwd && isWin) {
          try {
            const roots = await link.fsCall({ op: "roots" }, 2_500);
            if (roots.kind === "roots") {
              const home = roots.home || "";
              const low = home.toLowerCase();
              const isSys =
                !home ||
                low.includes("\\systemprofile") ||
                low.includes("\\localservice") ||
                low.includes("\\networkservice");
              if (!isSys) {
                targetCwd = home;
              } else {
                const listing = await link.fsCall({ op: "list", path: "C:\\Users" }, 2_500);
                if (listing.kind === "listing") {
                  const skip = new Set(["public", "default", "default user", "all users", "defaultapppool"]);
                  const candidates = listing.entries
                    .filter((e) => e.isDir && !skip.has(e.name.toLowerCase()))
                    .sort((a, b) => (b.mtime ?? 0) - (a.mtime ?? 0));
                  if (candidates[0]?.path) targetCwd = candidates[0].path;
                }
              }
            }
          } catch {
            // 忽略目录探测失败，交给远端默认目录
          }
        }
        if (!alive) return;
        await link.termSend({
          op: "open",
          termId: tid,
          cols: 110,
          rows: 32,
          cwd: targetCwd,
          shell: shellPref || null,
          elevated: elevated || undefined,
        });
      } catch (e) {
        if (!alive) return;
        setStatus("error");
        setErrMsg(errorText(e));
      }
    })();

    return () => {
      alive = false;
      unsubTerm();
      unsubClose();
      void link.termSend({ op: "close", termId: tid }).catch(() => {});
      link.dispose();
      linkRef.current = null;
    };
  }, [target, initialCwd, shellPref, elevated, restartTick]);

  useEffect(() => {
    const el = screenRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [vtRev]);

  const pathQuery = useMemo(
    () => extractRemotePathQuery(cmdInput, cwdLabel, isWin),
    [cmdInput, cwdLabel, isWin],
  );

  // 输入目录/文件参数时，通过同会话 fs.list 实时查询远端真实文件与文件夹
  useEffect(() => {
    if (!pathQuery || status !== "open" || !linkRef.current) {
      setRemoteEntries([]);
      return;
    }
    const cacheKey = pathQuery.dirPath.toLowerCase();
    const cached = dirCacheRef.current.get(cacheKey);
    if (cached) {
      setRemoteEntries(cached);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      const link = linkRef.current;
      if (!link || cancelled) return;
      try {
        const resp = await link.fsCall({ op: "list", path: pathQuery.dirPath }, 4_000);
        if (cancelled) return;
        if (resp.kind === "listing") {
          const entries = resp.entries.map((e) => ({ name: e.name, isDir: e.isDir }));
          dirCacheRef.current.set(cacheKey, entries);
          setRemoteEntries(entries);
        } else {
          setRemoteEntries([]);
        }
      } catch {
        if (!cancelled) setRemoteEntries([]);
      }
    }, 150);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [pathQuery, status]);

  const suggestions = useMemo(
    () => computeTerminalSuggestions(cmdInput, isWin, history, pathQuery, remoteEntries, 10),
    [cmdInput, isWin, history, pathQuery, remoteEntries],
  );

  useEffect(() => {
    setActiveSuggestIdx(0);
  }, [cmdInput, suggestions.length]);

  const applySuggestion = useCallback((s: TermSuggestion) => {
    setCmdInput(s.insertText);
    setHistoryIdx(-1);
    requestAnimationFrame(() => {
      const el = inputRef.current;
      if (!el) return;
      el.focus();
      const pos = s.cursorPos ?? s.insertText.length;
      el.setSelectionRange(pos, pos);
    });
  }, []);

  const spans = useMemo(() => vtRef.current.renderSpans(screenFocused || vtRef.current.inAltScreen), [vtRev, screenFocused]);
  const inAltScreen = vtRef.current.inAltScreen;

  const handleScreenKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (status !== "open") return;
    if (e.ctrlKey && !e.altKey && !e.metaKey) {
      const k = e.key.toLowerCase();
      if (k === "c") {
        const sel = window.getSelection()?.toString();
        if (sel) return; // 有选中文本时允许复制
        e.preventDefault();
        sendRaw("\x03");
        return;
      }
      if (k === "d") {
        e.preventDefault();
        sendRaw("\x04");
        return;
      }
      if (k === "l") {
        e.preventDefault();
        vtRef.current.clear();
        setVtRev((v) => v + 1);
        sendRaw("\x0c");
        return;
      }
      if (k === "v") {
        e.preventDefault();
        void navigator.clipboard?.readText().then((txt) => txt && sendRaw(txt));
        return;
      }
    }
    if (e.key === "Enter") {
      e.preventDefault();
      sendRaw("\r");
    } else if (e.key === "Backspace") {
      e.preventDefault();
      sendRaw("\x7f");
    } else if (e.key === "Tab") {
      e.preventDefault();
      sendRaw("\t");
    } else if (e.key === "Escape") {
      e.preventDefault();
      sendRaw("\x1b");
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      sendRaw("\x1b[A");
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      sendRaw("\x1b[B");
    } else if (e.key === "ArrowRight") {
      e.preventDefault();
      sendRaw("\x1b[C");
    } else if (e.key === "ArrowLeft") {
      e.preventDefault();
      sendRaw("\x1b[D");
    } else if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      sendRaw(e.key);
    }
  };

  const submitLine = () => {
    if (status !== "open") return;
    sendRaw(`${cmdInput}\r`);
    const trimmed = cmdInput.trim();
    if (trimmed) {
      setHistory((prev) => [trimmed, ...prev.filter((x) => x !== trimmed)].slice(0, 100));
      const nextCwd = predictCwdAfterCommand(cwdLabel, trimmed, isWin);
      if (nextCwd !== cwdLabel) {
        setCwdLabel(nextCwd);
        dirCacheRef.current.clear();
      }
    }
    setHistoryIdx(-1);
    setCmdInput("");
  };

  const handleInputKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Tab") {
      e.preventDefault();
      if (cmdInput.trim() && suggestions.length > 0) {
        applySuggestion(suggestions[Math.min(activeSuggestIdx, suggestions.length - 1)]);
      } else if (status === "open") {
        sendRaw("\t");
      }
      return;
    }
    if (e.key === "ArrowUp") {
      if (history.length > 0) {
        e.preventDefault();
        const nextIdx = Math.min(historyIdx + 1, history.length - 1);
        setHistoryIdx(nextIdx);
        setCmdInput(history[nextIdx]);
      }
      return;
    }
    if (e.key === "ArrowDown") {
      if (historyIdx >= 0) {
        e.preventDefault();
        const nextIdx = historyIdx - 1;
        setHistoryIdx(nextIdx);
        setCmdInput(nextIdx >= 0 ? history[nextIdx] : "");
      }
      return;
    }
    if (e.ctrlKey && e.key.toLowerCase() === "c" && !window.getSelection()?.toString()) {
      e.preventDefault();
      sendRaw("\x03");
    }
  };

  const statusColor = status === "open" ? "#22c55e" : status === "connecting" ? "#f59e0b" : "#ef4444";

  if (minimized) {
    return (
      <div
        data-tauri-drag-region="false"
        className="studio-term-pill"
        style={{
          borderColor: hasUnread ? "var(--studio-p2p)" : undefined,
        }}
        onClick={() => {
          setMinimized(false);
          setHasUnread(false);
        }}
      >
        <span className="studio-led" style={{ background: statusColor }} />
        <IconTerminal size={14} />
        <span className="studio-sm fw-600">
          {t("terminal.title")} · {target.name}
        </span>
        {elevated && <span className="studio-pill pill-relay">管理</span>}
        {hasUnread && <span className="studio-led" style={{ background: "var(--studio-cobalt)" }} />}
        <button
          type="button"
          className="studio-btn studio-btn-xs studio-btn-ghost"
          style={{ width: 22, padding: 0 }}
          title={t("window.close")}
          onClick={(e) => {
            e.stopPropagation();
            onClose();
          }}
        >
          <IconClose size={13} />
        </button>
      </div>
    );
  }

  return (
    <div
      className="modal-backdrop"
      data-tauri-drag-region="false"
      onPointerDown={(e) => e.target === e.currentTarget && setMinimized(true)}
      style={{ zIndex: 1210 }}
    >
      <div
        className="modal studio-term-modal"
        role="dialog"
        aria-modal="true"
      >
        {/* 顶部工具条 */}
        <div className="studio-term-head">
          <div className="studio-row" style={{ gap: 7, minWidth: 0 }}>
            <span className="studio-led" style={{ background: statusColor }} />
            <IconTerminal size={15} />
            <strong className="ellipsis" style={{ fontSize: 13 }}>
              {t("terminal.title")} · {target.name}
            </strong>
            {shellLabel && <span className="studio-pill pill-lan mono">{shellLabel}</span>}
            {cwdLabel && (
              <span className="mono ellipsis studio-xs studio-t3" style={{ maxWidth: 260 }}>
                {cwdLabel}
              </span>
            )}
          </div>
          <div className="studio-row" style={{ gap: 5, flexShrink: 0 }}>
            {isWin && (
              <>
                <select
                  value={shellPref}
                  className="studio-input"
                  style={{ width: "auto", height: 26, fontSize: 11.5, padding: "0 8px" }}
                  onChange={(e) => {
                    termIdRef.current += 1;
                    setShellPref(e.target.value);
                  }}
                >
                  <option value="powershell">PowerShell</option>
                  <option value="cmd">CMD</option>
                </select>
                <button
                  type="button"
                  className={`studio-btn studio-btn-sm ${elevated ? "studio-btn-primary" : ""}`}
                  onClick={() => {
                    termIdRef.current += 1;
                    setElevated((v) => !v);
                  }}
                >
                  {elevated ? "管理员 ✓" : "管理员"}
                </button>
              </>
            )}
            <button
              type="button"
              className={`studio-btn studio-btn-sm ${historyOpen ? "studio-btn-primary" : ""}`}
              onClick={() => setHistoryOpen((v) => !v)}
            >
              历史{history.length > 0 ? `(${history.length})` : ""}
            </button>
            <button
              type="button"
              className="studio-btn studio-btn-sm"
              onClick={() => setMinimized(true)}
            >
              挂起
            </button>
            <button
              type="button"
              className="studio-btn studio-btn-sm mono"
              onClick={() => setFontSize((s) => (s >= 16 ? 11 : s + 1))}
            >
              {fontSize}px
            </button>
            <button
              type="button"
              className="studio-btn studio-btn-sm"
              onClick={() => {
                const plain = spans.map((sp) => sp.text).join("");
                if (plain) {
                  void navigator.clipboard?.writeText(plain);
                  setCopiedFlash(true);
                  window.setTimeout(() => setCopiedFlash(false), 1200);
                }
              }}
            >
              {copiedFlash ? t("menu.copied") : t("menu.copy")}
            </button>
            <button
              type="button"
              className="studio-btn studio-btn-sm studio-btn-danger"
              onClick={() => sendRaw("\x03")}
              disabled={status !== "open"}
            >
              Ctrl+C
            </button>
            <button
              type="button"
              className="studio-btn studio-btn-sm"
              onClick={() => {
                vtRef.current.clear();
                setVtRev((v) => v + 1);
                if (status === "open") sendRaw("\x0c");
              }}
            >
              {t("terminal.clear")}
            </button>
            <button
              type="button"
              className="studio-btn studio-btn-sm studio-btn-ghost"
              style={{ width: 26, padding: 0 }}
              title={t("session.reconnect")}
              onClick={() => {
                termIdRef.current += 1;
                setRestartTick((v) => v + 1);
              }}
            >
              <IconRefresh size={13} />
            </button>
            <button
              type="button"
              className="studio-btn studio-btn-sm studio-btn-ghost"
              style={{ width: 26, padding: 0 }}
              onClick={onClose}
            >
              <IconClose size={14} />
            </button>
          </div>
        </div>

        {/* 历史命令快捷面板 */}
        {historyOpen && (
          <div className="studio-term-history">
            {history.length === 0 ? (
              <span className="studio-sm studio-t3">暂无命令历史</span>
            ) : (
              history.map((cmd) => (
                <div key={cmd} className="studio-term-history-row">
                  <span
                    className="mono ellipsis"
                    style={{ fontSize: 12, flex: 1, cursor: "pointer" }}
                    onClick={() => {
                      setCmdInput(cmd);
                      setHistoryOpen(false);
                      inputRef.current?.focus();
                    }}
                  >
                    {cmd}
                  </span>
                  <button
                    type="button"
                    className="studio-btn studio-btn-xs studio-btn-primary"
                    onClick={() => {
                      setHistoryOpen(false);
                      if (status === "open") sendRaw(`${cmd}\r`);
                    }}
                  >
                    运行
                  </button>
                </div>
              ))
            )}
          </div>
        )}

        {/* 终端输出屏（保持深色终端画布确保 ANSI/TUI 真彩清晰可读） */}
        <div
          ref={screenRef}
          tabIndex={0}
          onFocus={() => setScreenFocused(true)}
          onBlur={() => setScreenFocused(false)}
          onKeyDown={handleScreenKeyDown}
          className="studio-term-screen"
          style={{
            overflowX: inAltScreen ? "auto" : "hidden",
            fontSize,
            whiteSpace: inAltScreen ? "pre" : "pre-wrap",
            wordBreak: inAltScreen ? "normal" : "break-word",
          }}
        >
          {status === "connecting" && spans.length === 0 && (
            <span style={{ color: "#8b949e" }}>{t("terminal.connecting")}</span>
          )}
          {status === "error" && errMsg && <span style={{ color: "#f87171" }}>{errMsg}</span>}
          {spans.map((sp, i) => (
            <span
              key={i}
              style={{
                color: sp.color,
                backgroundColor: sp.bg,
                fontWeight: sp.bold ? 600 : undefined,
                opacity: sp.dim ? 0.65 : undefined,
              }}
            >
              {sp.text}
            </span>
          ))}
        </div>

        {/* 智能命令 / 代码 / 远端文件自动补全栏 */}
        {suggestions.length > 0 && (
          <div className="studio-term-suggest">
            {suggestions.map((s, idx) => {
              const badgeCls =
                s.kind === "dir"
                  ? "pill-lan"
                  : s.kind === "file"
                    ? "pill-p2p"
                    : s.kind === "history"
                      ? "pill-relay"
                      : "";
              const badgeLabel =
                s.kind === "dir"
                  ? "DIR"
                  : s.kind === "file"
                    ? "FILE"
                    : s.kind === "history"
                      ? "HIST"
                      : s.kind === "subcmd"
                        ? "SUB"
                        : "CMD";
              const active = idx === activeSuggestIdx && cmdInput.trim().length > 0;
              return (
                <button
                  key={`${s.kind}-${s.insertText}`}
                  type="button"
                  className={`studio-btn studio-btn-sm ${active ? "studio-btn-primary" : ""}`}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    applySuggestion(s);
                  }}
                >
                  <span className={`studio-pill ${badgeCls}`} style={{ height: 16, padding: "0 4px", fontSize: 9.5 }}>
                    {badgeLabel}
                  </span>
                  <span className="mono">{s.label}</span>
                  {s.hint && s.kind !== "history" && (
                    <span className="studio-xs" style={{ opacity: 0.72 }}>{s.hint}</span>
                  )}
                </button>
              );
            })}
          </div>
        )}

        {/* 底部命令行输入框 */}
        <form
          className="studio-term-foot"
          onSubmit={(e) => {
            e.preventDefault();
            submitLine();
          }}
        >
          <span className="mono studio-sm fw-600" style={{ color: "var(--studio-cobalt)" }}>
            {isWin && shellPref === "powershell" ? "PS>" : "$"}
          </span>
          <input
            ref={inputRef}
            value={cmdInput}
            onChange={(e) => {
              setCmdInput(e.target.value);
              setHistoryIdx(-1);
            }}
            onKeyDown={handleInputKeyDown}
            placeholder={t("terminal.inputPlaceholder")}
            className="studio-input mono"
            style={{ flex: 1, height: 32, fontSize: 12.5 }}
          />
          <button
            type="button"
            className="studio-btn"
            style={{ height: 32 }}
            onClick={() => {
              if (cmdInput.trim() && suggestions.length > 0) {
                applySuggestion(suggestions[Math.min(activeSuggestIdx, suggestions.length - 1)]);
              } else if (status === "open") {
                sendRaw("\t");
              }
            }}
          >
            Tab
          </button>
          <button
            type="submit"
            className="studio-btn studio-btn-primary"
            style={{ height: 32, padding: "0 14px" }}
            disabled={status !== "open"}
          >
            {t("sd.send")}
          </button>
        </form>
      </div>
    </div>
  );
}
