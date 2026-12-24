import { useEffect, useLayoutEffect, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";

/** 弹出层底边离窗口底边至少留这么多 */
const BOTTOM_MARGIN = 12;

/**
 * 弹出层（工具栏菜单、画质面板、主菜单、设备行菜单）：点击外面或按 Esc 时关闭。
 *
 * 默认放在 `.menu-anchor` 里；当 `portal` 为 true 时挂载到 `document.body` 并基于锚点按钮的
 * `getBoundingClientRect()` 使用 `position: fixed` 自动定位（支持底部空间不足时自动向上翻转），
 * 彻底避免被 `.st-card` 的 `overflow: hidden` / `contain: layout` 裁切。
 */
export function Popover({
  className,
  onClose,
  portal = false,
  children,
}: {
  className: string;
  onClose: () => void;
  portal?: boolean;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const markerRef = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    const close = (e: PointerEvent) => {
      const target = e.target as Node;
      if (ref.current?.contains(target)) return;
      const anchor = portal ? markerRef.current?.parentElement : ref.current?.parentElement;
      if (anchor && anchor.contains(target)) return;
      onClose();
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    // 推迟到下一轮再开始监听：打开弹出层的那次点击不算"点击外面"
    const timer = window.setTimeout(() => window.addEventListener("pointerdown", close), 0);
    window.addEventListener("keydown", esc);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("pointerdown", close);
      window.removeEventListener("keydown", esc);
    };
  }, [onClose, portal]);

  useLayoutEffect(() => {
    const el = ref.current;
    const anchor = portal ? markerRef.current?.parentElement : el?.parentElement;
    if (!el || !anchor) return;
    const fit = () => {
      const rect = anchor.getBoundingClientRect();
      if (portal) {
        const popW = el.offsetWidth || 210;
        const popH = el.offsetHeight || 180;
        const spaceBelow = window.innerHeight - rect.bottom - BOTTOM_MARGIN;
        const spaceAbove = rect.top - BOTTOM_MARGIN;
        const openUp = spaceBelow < popH && spaceAbove > spaceBelow;
        const left = Math.max(8, Math.min(rect.right - popW, window.innerWidth - popW - 8));
        const top = openUp
          ? Math.max(8, rect.top - popH - 6)
          : Math.min(rect.bottom + 6, window.innerHeight - BOTTOM_MARGIN - 80);
        const maxH = openUp ? Math.max(140, rect.top - 14) : Math.max(140, window.innerHeight - top - BOTTOM_MARGIN);
        el.style.position = "fixed";
        el.style.top = `${top}px`;
        el.style.left = `${left}px`;
        el.style.right = "auto";
        el.style.zIndex = "1200";
        el.style.maxHeight = `${maxH}px`;
        el.style.overflowY = "auto";
        el.style.setProperty("--pop-max-h", `${maxH}px`);
      } else {
        const top = el.getBoundingClientRect().top;
        el.style.setProperty("--pop-max-h", `${Math.max(160, window.innerHeight - top - BOTTOM_MARGIN)}px`);
      }
    };
    fit();
    window.addEventListener("resize", fit);
    if (portal) window.addEventListener("scroll", fit, true);
    return () => {
      window.removeEventListener("resize", fit);
      if (portal) window.removeEventListener("scroll", fit, true);
    };
  }, [portal]);

  const node = (
    // 标签栏整个是窗口的拖动区域：弹出层里的空白处不能拖动窗口
    <div className={`popover ${className}`} ref={ref} data-tauri-drag-region="false">
      {children}
    </div>
  );

  if (portal && typeof document !== "undefined") {
    return (
      <>
        <span ref={markerRef} style={{ display: "none" }} />
        {createPortal(node, document.body)}
      </>
    );
  }
  return node;
}
