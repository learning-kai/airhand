import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useT } from "../lib/i18n";

export interface PaletteCommand {
  id: string;
  group: string;
  label: string;
  hint?: string;
  keywords?: string;
  icon?: ReactNode;
  disabled?: boolean;
  run: () => void;
}

export function SessionCommandPalette({
  open,
  commands,
  onClose,
}: {
  open: boolean;
  commands: PaletteCommand[];
  onClose: () => void;
}) {
  const t = useT();
  const [query, setQuery] = useState("");
  const [activeIdx, setActiveIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (open) {
      setQuery("");
      setActiveIdx(0);
      window.setTimeout(() => inputRef.current?.focus(), 0);
    }
  }, [open]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    const usable = commands.filter((c) => !c.disabled);
    if (!q) return usable;
    return usable.filter((c) => {
      const hay = `${c.group} ${c.label} ${c.hint ?? ""} ${c.keywords ?? ""}`.toLowerCase();
      return hay.includes(q);
    });
  }, [commands, query]);

  useEffect(() => {
    setActiveIdx(0);
  }, [query]);

  if (!open) return null;

  const exec = (cmd: PaletteCommand | undefined) => {
    if (!cmd) return;
    onClose();
    cmd.run();
  };

  return (
    <div
      className="cmd-palette-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label={t("cmd.open")}
      onClick={onClose}
    >
      <div
        className="cmd-palette"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            onClose();
          } else if (e.key === "ArrowDown") {
            e.preventDefault();
            setActiveIdx((i) => (filtered.length > 0 ? (i + 1) % filtered.length : 0));
          } else if (e.key === "ArrowUp") {
            e.preventDefault();
            setActiveIdx((i) => (filtered.length > 0 ? (i - 1 + filtered.length) % filtered.length : 0));
          } else if (e.key === "Enter") {
            e.preventDefault();
            exec(filtered[activeIdx]);
          }
        }}
      >
        <input
          ref={inputRef}
          type="text"
          className="cmd-palette-input"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={t("cmd.placeholder")}
        />
        <div className="cmd-palette-list">
          {filtered.length === 0 ? (
            <div className="cmd-palette-empty">{t("cmd.empty")}</div>
          ) : (
            filtered.map((cmd, idx) => (
              <button
                key={cmd.id}
                type="button"
                className={`cmd-palette-item ${idx === activeIdx ? "active" : ""}`}
                onMouseEnter={() => setActiveIdx(idx)}
                onClick={() => exec(cmd)}
              >
                <span className="cmd-palette-left">
                  {cmd.icon}
                  <span className="cmd-palette-group">{cmd.group}</span>
                  <span className="cmd-palette-label">{cmd.label}</span>
                </span>
                {cmd.hint && <span className="cmd-palette-hint">{cmd.hint}</span>}
              </button>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
