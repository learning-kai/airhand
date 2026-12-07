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
  }, [target, initialCwd, shellPref, restartTick]);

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

  const spans = useMemo(() => vtRef.current.renderSpans(), [vtRev]);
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

  return (
    <div
      className="modal-backdrop"
      data-tauri-drag-region="false"
      onPointerDown={(e) => e.target === e.currentTarget && onClose()}
      style={{ zIndex: 1210 }}
    >
      <div
        className="modal"
        role="dialog"
        aria-modal="true"
        style={{
          width: "min(980px, 94vw)",
          height: "min(680px, 88vh)",
          maxWidth: "none",
          padding: 0,
          display: "flex",
          flexDirection: "column",
          overflow: "hidden",
          background: "#0d1117",
          color: "#e6edf3",
          border: "1px solid #30363d",
          borderRadius: 12,
        }}
      >
        {/* 顶部工具条 */}
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            padding: "10px 14px",
            borderBottom: "1px solid #30363d",
            background: "#161b22",
            gap: 8,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 8, minWidth: 0 }}>
            <span
              style={{
                width: 8,
                height: 8,
                borderRadius: "50%",
                background: statusColor,
                flexShrink: 0,
              }}
            />
            <IconTerminal size={17} />
            <strong className="ellipsis" style={{ fontSize: 13.5 }}>
              {t("terminal.title")} · {target.name}
            </strong>
            {shellLabel && (
              <span
                className="mono"
                style={{
                  fontSize: 11,
                  padding: "2px 7px",
                  borderRadius: 999,
                  background: "rgba(59,130,246,0.18)",
                  color: "#93c5fd",
                }}
              >
                {shellLabel}
              </span>
            )}
            {cwdLabel && (
              <span className="mono ellipsis" style={{ fontSize: 11.5, color: "#8b949e", maxWidth: 280 }}>
                {cwdLabel}
              </span>
            )}
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
            {isWin && (
              <select
                value={shellPref}
                onChange={(e) => {
                  termIdRef.current += 1;
                  setShellPref(e.target.value);
                }}
                style={{
                  height: 28,
                  borderRadius: 6,
                  background: "#21262d",
                  color: "#e6edf3",
                  border: "1px solid #30363d",
                  fontSize: 12,
                  padding: "0 8px",
                }}
              >
                <option value="powershell">PowerShell</option>
                <option value="cmd">CMD</option>
              </select>
            )}
            <button
              type="button"
              className="btn btn-sm"
              style={{ background: "#21262d", color: "#e6edf3", borderColor: "#30363d", fontSize: 11.5 }}
              onClick={() => setFontSize((s) => (s >= 16 ? 11 : s + 1))}
            >
              {fontSize}px
            </button>
            <button
              type="button"
              className="btn btn-sm"
              style={{ background: "#21262d", color: "#e6edf3", borderColor: "#30363d" }}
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
              className="btn btn-sm"
              style={{ background: "#3f1d24", color: "#fca5a5", borderColor: "rgba(239,68,68,0.4)" }}
              onClick={() => sendRaw("\x03")}
              disabled={status !== "open"}
            >
              Ctrl+C
            </button>
            <button
              type="button"
              className="btn btn-sm"
              style={{ background: "#21262d", color: "#e6edf3", borderColor: "#30363d" }}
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
              className="icon-btn"
              style={{ color: "#e6edf3" }}
              title={t("session.reconnect")}
              onClick={() => {
                termIdRef.current += 1;
                setRestartTick((v) => v + 1);
              }}
            >
              <IconRefresh size={14} />
            </button>
            <button type="button" className="icon-btn" style={{ color: "#e6edf3" }} onClick={onClose}>
              <IconClose size={16} />
            </button>
          </div>
        </div>

        {/* 终端输出屏（点击聚焦可直接键盘交互） */}
        <div
          ref={screenRef}
          tabIndex={0}
          onKeyDown={handleScreenKeyDown}
          style={{
            flex: 1,
            minHeight: 0,
            overflowY: "auto",
            overflowX: inAltScreen ? "auto" : "hidden",
            padding: "12px 14px",
            fontFamily: "ui-monospace, SFMono-Regular, Consolas, 'Cascadia Mono', monospace",
            fontSize,
            lineHeight: 1.55,
            whiteSpace: inAltScreen ? "pre" : "pre-wrap",
            wordBreak: inAltScreen ? "normal" : "break-word",
            outline: "none",
            userSelect: "text",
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
                fontWeight: sp.bold ? 600 : undefined,
                opacity: sp.dim ? 0.65 : undefined,
              }}
            >
              {sp.text}
            </span>
          ))}
        </div>

        {/* 智能命令 / 代码 / 远端文件自动补全栏（Tab 一键补全，点击直接填入） */}
        {suggestions.length > 0 && (
          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: 6,
              padding: "6px 12px",
              overflowX: "auto",
              borderTop: "1px solid #30363d",
              background: "#11161d",
            }}
          >
            {suggestions.map((s, idx) => {
              const badge =
                s.kind === "dir"
                  ? { label: "DIR", bg: "#1e3a5f", fg: "#93c5fd" }
                  : s.kind === "file"
                    ? { label: "FILE", bg: "#164e63", fg: "#67e8f9" }
                    : s.kind === "history"
                      ? { label: "HIST", bg: "#451a03", fg: "#fcd34d" }
                      : s.kind === "subcmd"
                        ? { label: "SUB", bg: "#3b0764", fg: "#d8b4fe" }
                        : { label: "CMD", bg: "#1f2937", fg: "#9ca3af" };
              const active = idx === activeSuggestIdx && cmdInput.trim().length > 0;
              return (
                <button
                  key={`${s.kind}-${s.insertText}`}
                  type="button"
                  onMouseDown={(e) => {
                    e.preventDefault();
                    applySuggestion(s);
                  }}
                  style={{
                    display: "inline-flex",
                    alignItems: "center",
                    gap: 6,
                    padding: "4px 8px",
                    borderRadius: 8,
                    background: active ? "#1e3a5f" : "#21262d",
                    border: `1px solid ${active ? "#3b82f6" : "#30363d"}`,
                    color: "#e6edf3",
                    cursor: "pointer",
                    whiteSpace: "nowrap",
                    fontSize: 12,
                  }}
                >
                  <span
                    style={{
                      fontSize: 10,
                      fontWeight: 600,
                      padding: "1px 4px",
                      borderRadius: 4,
                      background: badge.bg,
                      color: badge.fg,
                    }}
                  >
                    {badge.label}
                  </span>
                  <span className="mono">{s.label}</span>
                  {s.hint && s.kind !== "history" && (
                    <span style={{ color: "#8b949e", fontSize: 11 }}>{s.hint}</span>
                  )}
                </button>
              );
            })}
          </div>
        )}

        {/* 底部命令行输入框（始终可聚焦，支持 Tab 补全、↑/↓ 历史回溯、中文输入法） */}
        <form
          style={{
            display: "flex",
            alignItems: "center",
            gap: 8,
            padding: "9px 12px",
            borderTop: "1px solid #30363d",
            background: "#161b22",
          }}
          onSubmit={(e) => {
            e.preventDefault();
            submitLine();
          }}
        >
          <span className="mono" style={{ color: "#60a5fa", fontWeight: 700, fontSize: 12.5 }}>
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
            className="mono"
            style={{
              flex: 1,
              height: 36,
              background: "#0d1117",
              color: "#f9fafb",
              border: "1px solid #30363d",
              borderRadius: 8,
              padding: "0 11px",
              fontSize: 13,
              outline: "none",
            }}
          />
          <button
            type="button"
            className="btn btn-sm"
            style={{ background: "#1e3a5f", color: "#93c5fd", borderColor: "rgba(59,130,246,0.5)", height: 36 }}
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
            className="btn btn-sm btn-primary"
            style={{ height: 36, padding: "0 14px" }}
            disabled={status !== "open"}
          >
            {t("sd.send")}
          </button>
        </form>
      </div>
    </div>
  );
}
