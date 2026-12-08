// How the pages reach the app. In the desktop window that's Tauri's bridge. Opened in a browser (the web interface,
// see src-tauri/src/web.rs), the same calls go over HTTP to the app on this computer, and only the ones for reading
// and doing coursework are allowed there.

import { invoke as tauriInvoke, convertFileSrc } from "@tauri-apps/api/core";
import { listen as tauriListen } from "@tauri-apps/api/event";

/** True when the pages are open in a browser rather than the desktop app. */
export const inBrowser = typeof window !== "undefined" && !("__TAURI_INTERNALS__" in window);

/** Header every web call carries; the server refuses calls without it (so other sites can't make them). */
const CALL_HEADERS = { "X-SelfSemester": "1" };

async function failure(r: Response): Promise<never> {
  const body = await r.json().catch(() => null);
  throw body?.error ?? `The app answered ${r.status}.`;
}

export async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  if (!inBrowser) return tauriInvoke<T>(cmd, args);
  let r: Response;
  try {
    r = await fetch(`/api/${cmd}`, {
      method: "POST",
      headers: { "Content-Type": "application/json", ...CALL_HEADERS },
      body: JSON.stringify(args),
    });
  } catch {
    throw "Can't reach SelfSemester. Is the desktop app running on the computer that serves this page?";
  }
  if (!r.ok) return failure(r);
  if ((r.headers.get("Content-Type") ?? "").startsWith("application/octet-stream")) return (await r.arrayBuffer()) as T;
  return (await r.json()) as T;
}

// In a browser, "data-changed" comes from polling a counter the app bumps whenever something changes.
const handlers = new Set<() => void>();
let polling: ReturnType<typeof setInterval> | null = null;
let seen: number | null = null;

async function poll() {
  if (document.hidden) return;
  try {
    const r = await fetch("/api/_changes", { cache: "no-store" });
    const { n } = (await r.json()) as { n: number };
    if (seen !== null && n !== seen) for (const h of handlers) h();
    seen = n;
  } catch {
    /* the app is closed or unreachable; try again next time */
  }
}

export function listen(event: string, handler: () => void): Promise<() => void> {
  if (!inBrowser) return tauriListen(event, handler);
  handlers.add(handler);
  if (!polling) {
    poll();
    polling = setInterval(poll, 3000);
  }
  return Promise.resolve(() => {
    handlers.delete(handler);
    if (!handlers.size && polling) {
      clearInterval(polling);
      polling = null;
      seen = null;
    }
  });
}

/** Where an interactive figure's sandboxed frame is loaded from. */
export function widgetBase(): string {
  return inBrowser ? "/widget/" : convertFileSrc("", "widget");
}

/** Send a file chosen in the browser to the app; returns the path to submit it by. */
export async function upload(file: File): Promise<string> {
  const r = await fetch(`/api/_upload?name=${encodeURIComponent(file.name)}`, { method: "POST", headers: CALL_HEADERS, body: file });
  if (!r.ok) return failure(r);
  return (await r.json()) as string;
}

/** Open a file the web interface serves (a lesson's document, a course material) in a new tab. */
export function openServed(path: string) {
  window.open(path, "_blank", "noopener");
}
