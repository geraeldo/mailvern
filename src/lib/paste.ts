/**
 * Returns true for plain-text paste shortcuts:
 * - macOS: ⌘⇧V (common editor/browser shortcut) and ⌥⇧⌘V (macOS Paste and Match Style)
 * - Non-macOS: Ctrl+Shift+V
 */
export function isPlainTextPasteShortcut(
  e: Pick<KeyboardEvent, "metaKey" | "ctrlKey" | "shiftKey" | "altKey" | "key" | "code">,
): boolean {
  if (!e.shiftKey) return false;
  // Option+Shift+V produces "◊" on US macOS layouts, so also check the physical key code.
  const isV = e.key.toLowerCase() === "v" || e.code === "KeyV";
  if (!isV) return false;
  if (e.metaKey && !e.ctrlKey) return true;
  if (e.ctrlKey && !e.metaKey && !e.altKey) return true;
  return false;
}

function isEditableTextControl(el: Element | null): el is HTMLInputElement | HTMLTextAreaElement {
  if (!el) return false;
  if (el.tagName === "TEXTAREA") {
    const ta = el as HTMLTextAreaElement;
    return !ta.disabled && !ta.readOnly;
  }
  if (el.tagName === "INPUT") {
    const inp = el as HTMLInputElement;
    if (inp.disabled || inp.readOnly) return false;
    const type = (inp.type || "text").toLowerCase();
    return ["text", "search", "email", "url", "tel", "password", "number"].includes(type);
  }
  return false;
}

function isEditableHtml(el: Element | null): el is HTMLElement {
  return !!el && (el as HTMLElement).isContentEditable === true;
}

/**
 * Inserts plain text at the current caret/selection of the focused editable element
 * (contenteditable, input, or textarea), matching surrounding formatting and preserving undo.
 */
export function insertPlainText(text: string, target: Element | null = document.activeElement): boolean {
  if (!text) return false;
  const el = target ?? document.activeElement;
  const isControl = isEditableTextControl(el);
  const isHtml = !isControl && isEditableHtml(el);
  if (!isControl && !isHtml) return false;

  const normalized = text.replace(/\r\n?/g, "\n");

  // Prefer execCommand("insertText") so WebKit preserves native Undo/Redo and fires `input`.
  if (typeof document.execCommand === "function" && document.execCommand("insertText", false, normalized)) {
    return true;
  }

  if (isControl) {
    const start = el.selectionStart ?? el.value.length;
    const end = el.selectionEnd ?? el.value.length;
    if (typeof el.setRangeText === "function") {
      el.setRangeText(normalized, start, end, "end");
    } else {
      el.value = el.value.slice(0, start) + normalized + el.value.slice(end);
      const caret = start + normalized.length;
      el.selectionStart = caret;
      el.selectionEnd = caret;
    }
    el.dispatchEvent(new Event("input", { bubbles: true }));
    return true;
  }

  // Fallback for contenteditable when execCommand is unavailable (e.g. happy-dom tests).
  const sel = window.getSelection();
  if (!sel || !sel.rangeCount) return false;
  const range = sel.getRangeAt(0);
  if (!el.contains(range.commonAncestorContainer)) return false;
  range.deleteContents();
  const frag = document.createDocumentFragment();
  const lines = normalized.split("\n");
  let lastNode: Node | null = null;
  lines.forEach((line, i) => {
    if (i > 0) {
      const br = document.createElement("br");
      frag.appendChild(br);
      lastNode = br;
    }
    if (line.length > 0 || lines.length === 1) {
      const node = document.createTextNode(line);
      frag.appendChild(node);
      lastNode = node;
    }
  });
  range.insertNode(frag);
  if (lastNode) {
    const after = document.createRange();
    after.setStartAfter(lastNode);
    after.collapse(true);
    sel.removeAllRanges();
    sel.addRange(after);
  }
  el.dispatchEvent(new Event("input", { bubbles: true }));
  return true;
}
