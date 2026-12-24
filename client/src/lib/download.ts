import { IOS } from "./ios";

export async function saveDownload(blob: Blob, name: string, openShareSheet = false): Promise<string | void> {
  if (IOS) {
    const { invoke } = await import("@tauri-apps/api/core");
    const encoded = btoa(String.fromCharCode(...new TextEncoder().encode(name)));
    const savedPath = await invoke<string>("save_download", await blob.arrayBuffer(), {
      headers: { "x-filename": encoded },
    });
    if (openShareSheet && savedPath) {
      void invoke("ios_share_file", { path: savedPath }).catch(() => {});
    }
    return savedPath;
  }
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

export async function shareIosFile(path: string): Promise<void> {
  if (!IOS || !path) return;
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("ios_share_file", { path });
}

export async function openIosUrl(url: string): Promise<void> {
  if (!IOS || !url) return;
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("ios_open_url", { url });
}

export function triggerIosHaptic(kind: "select" | "light" | "medium" = "select"): void {
  if (!IOS) return;
  void import("@tauri-apps/api/core")
    .then(({ invoke }) => invoke("ios_haptic", { kind }))
    .catch(() => {});
}

export async function readIosClipboard(): Promise<string> {
  if (IOS) {
    try {
      const { invoke } = await import("@tauri-apps/api/core");
      return await invoke<string>("clipboard_text");
    } catch {
      // fallback to web clipboard API
    }
  }
  return (await navigator.clipboard?.readText()) ?? "";
}

export async function writeIosClipboard(text: string): Promise<void> {
  if (IOS) {
    try {
      const { invoke } = await import("@tauri-apps/api/core");
      await invoke("ios_clipboard_write", { text });
      return;
    } catch {
      // fallback to web clipboard API
    }
  }
  await navigator.clipboard?.writeText(text);
}
