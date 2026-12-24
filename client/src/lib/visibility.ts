/** Windows 主窗口先隐藏创建。等 WebView2 真正画出内容再通知托盘，不等设备列表和服务器。 */
export async function reportFirstPaint(win: {
  isVisible(): Promise<boolean>;
  emit(event: string): Promise<void>;
}) {
  if (await win.isVisible()) return;
  if (globalThis.PerformanceObserver?.supportedEntryTypes?.includes("paint")) {
    await new Promise<void>((resolve) => {
      const observer = new PerformanceObserver((list) => {
        if (!list.getEntriesByName("first-contentful-paint").length) return;
        observer.disconnect();
        resolve();
      });
      // 查窗口状态期间可能已经绘制。
      observer.observe({ type: "paint", buffered: true });
    });
  }
  await win.emit("console-painted");
}
