import type { Addr, Detail } from "./api";
import { escapeHtml, sanitize, textToHtml } from "./html";
import { formatAddr, longDate } from "./format";

export const PRINT_ROOT_ID = "mv-print-root";

/** Grace period after the macOS modal print sheet closes before removing the hidden print DOM. */
const DEFERRED_CLEANUP_MS = 1500;

let printSeq = 0;
let savedTitle: string | null = null;
let cancelPendingCleanup: (() => void) | null = null;

function fmtList(list: Addr[]): string {
  return list.map(formatAddr).join(", ");
}

/** Builds sanitized printable HTML for a message or conversation. */
export function buildPrintMarkup(subject: string, items: Detail[]): string {
  const blocks = items
    .map((m) => {
      const from = formatAddr({ name: m.fromName || null, email: m.fromAddr });
      const to = fmtList(m.to);
      const cc = fmtList(m.cc);
      const body = m.html ? sanitize(m.html) : textToHtml(m.text ?? "");
      return `<article class="mv-print-msg">
        <div class="mv-print-meta">
          <div><strong>From:</strong> ${escapeHtml(from)}</div>
          <div><strong>Date:</strong> ${escapeHtml(longDate(m.date))}</div>
          ${to ? `<div><strong>To:</strong> ${escapeHtml(to)}</div>` : ""}
          ${cc ? `<div><strong>Cc:</strong> ${escapeHtml(cc)}</div>` : ""}
        </div>
        <div class="mv-print-body">${body}</div>
      </article>`;
    })
    .join("");
  return `<h1 class="mv-print-subject">${escapeHtml(subject || "(no subject)")}</h1>${blocks}`;
}

function waitForImages(root: HTMLElement, timeoutMs = 1000): Promise<void> {
  const pending = Array.from(root.querySelectorAll("img")).filter((img) => !img.complete);
  if (!pending.length) return Promise.resolve();
  return new Promise((resolve) => {
    let remaining = pending.length;
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      resolve();
    };
    const onOne = () => {
      if (--remaining <= 0) finish();
    };
    const timer = window.setTimeout(finish, timeoutMs);
    for (const img of pending) {
      img.addEventListener("load", onOne, { once: true });
      img.addEventListener("error", onOne, { once: true });
    }
  });
}

function nextFrame(): Promise<void> {
  if (typeof requestAnimationFrame !== "function") return Promise.resolve();
  return new Promise((resolve) => requestAnimationFrame(() => resolve()));
}

/**
 * Opens the system print dialog for a single message or conversation.
 *
 * Mounts sanitized markup into `#mv-print-root` in the main document and calls `window.print()`,
 * rather than printing a hidden `<iframe>`: on macOS WKWebView, JS `window.print()` is only wired
 * up on the main frame (via Tauri's `plugin:webview|print`), whereas `iframe.contentWindow.print()`
 * is a silent no-op.
 */
export async function printMessages(subject: string, items: Detail[]): Promise<void> {
  if (!items.length) return;

  const seq = ++printSeq;
  cancelPendingCleanup?.();
  cancelPendingCleanup = null;

  if (savedTitle === null) savedTitle = document.title;
  document.title = subject || "(no subject)";

  document.getElementById(PRINT_ROOT_ID)?.remove();
  const root = document.createElement("div");
  root.id = PRINT_ROOT_ID;
  root.setAttribute("aria-hidden", "true");
  root.innerHTML = buildPrintMarkup(subject, items);
  document.body.appendChild(root);

  await waitForImages(root);
  await nextFrame();
  if (seq !== printSeq) return;

  let cleaned = false;
  let blurred = false;
  let deferredTimer: number | null = null;

  const detachListeners = () => {
    window.removeEventListener("afterprint", cleanupNow);
    window.removeEventListener("blur", onBlur);
    window.removeEventListener("focus", onFocusAfterBlur);
    window.removeEventListener("pointerdown", scheduleDeferredCleanup, true);
    window.removeEventListener("keydown", scheduleDeferredCleanup, true);
    if (deferredTimer !== null) {
      clearTimeout(deferredTimer);
      deferredTimer = null;
    }
  };

  const cleanupNow = () => {
    if (cleaned) return;
    cleaned = true;
    detachListeners();
    if (seq === printSeq) {
      cancelPendingCleanup = null;
      root.remove();
      if (savedTitle !== null) {
        document.title = savedTitle;
        savedTitle = null;
      }
    }
  };

  const scheduleDeferredCleanup = () => {
    if (cleaned || deferredTimer !== null) return;
    detachListeners();
    deferredTimer = window.setTimeout(cleanupNow, DEFERRED_CLEANUP_MS);
  };

  const onFocusAfterBlur = () => {
    if (blurred) scheduleDeferredCleanup();
  };

  const onBlur = () => {
    blurred = true;
    window.addEventListener("focus", onFocusAfterBlur, { once: true });
  };

  cancelPendingCleanup = () => {
    cleaned = true;
    detachListeners();
    root.remove();
  };

  window.addEventListener("afterprint", cleanupNow, { once: true });
  window.addEventListener("blur", onBlur, { once: true });

  try {
    // On macOS Tauri, `window.print()` returns a Promise from `plugin:webview|print`.
    // In browsers and other platforms it returns void.
    await Promise.resolve(window.print() as unknown);
  } catch (e) {
    cleanupNow();
    throw e;
  }

  if (cleaned || seq !== printSeq) return;

  // On macOS WKWebView, `NSPrintOperation` opens a modal sheet without firing `afterprint`.
  // Keep `#mv-print-root` (which is `display: none` on screen) mounted while the sheet is open
  // so changing orientation, paper size, or scale re-paginates the email rather than the app UI,
  // then tear it down once the sheet dismisses and focus/input returns to the window.
  if (!blurred && typeof document.hasFocus === "function" && !document.hasFocus()) {
    blurred = true;
    window.addEventListener("focus", onFocusAfterBlur, { once: true });
  }
  window.addEventListener("pointerdown", scheduleDeferredCleanup, { once: true, capture: true });
  window.addEventListener("keydown", scheduleDeferredCleanup, { once: true, capture: true });
}
