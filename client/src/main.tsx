import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { ScanDropWindow } from "./components/ScanDropWindow";
import { store } from "./lib/store";
import { initThemeSync, loadThemeMode } from "./lib/theme";
import "./styles.css";
import "./yunshu-features.css";

const isScanDrop = new URLSearchParams(window.location.search).get("scandrop") === "1";

initThemeSync(
  () => (isScanDrop ? loadThemeMode() : store.get().themeMode),
  (next) => {
    if (!isScanDrop) store.setThemeMode(next, false);
  },
);

// 仅开发模式：方便用 DevTools / 自动化脚本查看会话状态（例如测量音画同步）
if (import.meta.env.DEV && !isScanDrop) Object.assign(window, { __airhand: { store } });

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {isScanDrop ? <ScanDropWindow /> : <App />}
  </StrictMode>,
);
