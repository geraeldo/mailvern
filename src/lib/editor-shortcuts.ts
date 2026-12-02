import { escapeHtml } from "./html";

export type EditorKeyInput = Pick<KeyboardEvent, "key" | "code" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey">;

export type EditorFormatAction =
  | { kind: "exec"; cmd: string; value?: string; repeatable?: boolean }
  | { kind: "link" }
  | { kind: "inlineCode" }
  | { kind: "blockquote" }
  | { kind: "clearFormat" };

/**
 * Matches rich-text formatting keyboard shortcuts in the composer (macOS ⌘-based).
 * Intentionally requires `metaKey && !ctrlKey` so macOS Emacs/text navigation bindings
 * (`Ctrl+B`, `Ctrl+E`, `Ctrl+K`, etc.) continue to work natively.
 */
export function matchFormatShortcut(e: EditorKeyInput): EditorFormatAction | null {
  if (!e.metaKey || e.ctrlKey) return null;
  const key = e.key.toLowerCase();
  const code = e.code;

  // ⌥⌘0..3 — Text styles (Option mutates `e.key` on macOS, so also match physical `code`).
  if (e.altKey && !e.shiftKey) {
    if (code === "Digit0" || key === "0") return { kind: "exec", cmd: "formatBlock", value: "div" };
    if (code === "Digit1" || key === "1") return { kind: "exec", cmd: "formatBlock", value: "h2" };
    if (code === "Digit2" || code === "Digit3" || key === "2" || key === "3") {
      return { kind: "exec", cmd: "formatBlock", value: "h3" };
    }
    return null;
  }

  if (e.altKey) return null;

  // ⌘⇧... — Strikethrough, lists, blockquote, alignment.
  if (e.shiftKey) {
    if (key === "x" || code === "KeyX") return { kind: "exec", cmd: "strikeThrough" };
    if (key === "7" || key === "&" || code === "Digit7") return { kind: "exec", cmd: "insertOrderedList" };
    if (key === "8" || key === "*" || code === "Digit8") return { kind: "exec", cmd: "insertUnorderedList" };
    if (key === "9" || key === "(" || code === "Digit9" || key === "." || key === ">" || code === "Period") {
      return { kind: "blockquote" };
    }
    if (key === "l" || code === "KeyL") return { kind: "exec", cmd: "justifyLeft" };
    if (key === "e" || code === "KeyE") return { kind: "exec", cmd: "justifyCenter" };
    if (key === "r" || code === "KeyR") return { kind: "exec", cmd: "justifyRight" };
    return null;
  }

  // ⌘... — Inline styles, links, indent/outdent, clear formatting.
  if (key === "b" || code === "KeyB") return { kind: "exec", cmd: "bold" };
  if (key === "i" || code === "KeyI") return { kind: "exec", cmd: "italic" };
  if (key === "u" || code === "KeyU") return { kind: "exec", cmd: "underline" };
  if (key === "k" || code === "KeyK") return { kind: "link" };
  if (key === "e" || code === "KeyE") return { kind: "inlineCode" };
  if (key === "\\" || code === "Backslash") return { kind: "clearFormat" };
  if (key === "]" || code === "BracketRight") return { kind: "exec", cmd: "indent", repeatable: true };
  if (key === "[" || code === "BracketLeft") return { kind: "exec", cmd: "outdent", repeatable: true };

  return null;
}

export type BlockShortcut =
  | { kind: "ul" }
  | { kind: "ol" }
  | { kind: "blockquote" }
  | { kind: "h2" }
  | { kind: "h3" };

export type InlineMatch = {
  /** Index in the text node where the matched markdown/URL begins. */
  start: number;
  /** Index in the text node where the matched markdown/URL ends (exclusive). */
  end: number;
  /** HTML to insert in place of `[start, end)`. */
  html: string;
  /** Trailing text to preserve after the formatted element (e.g. punctuation after a URL). */
  trailing?: string;
};

const BLOCK_TAGS = new Set(["DIV", "P", "LI", "BLOCKQUOTE", "H1", "H2", "H3", "H4", "H5", "H6", "PRE"]);

/** Matches a block-level markdown prefix typed at the start of a line before pressing Space. */
export function matchBlockShortcut(prefix: string): BlockShortcut | null {
  switch (prefix) {
    case "-":
    case "*":
      return { kind: "ul" };
    case "1.":
    case "1)":
      return { kind: "ol" };
    case ">":
      return { kind: "blockquote" };
    case "#":
    case "##":
      return { kind: "h2" };
    case "###":
      return { kind: "h3" };
    default:
      return null;
  }
}

/** Strips trailing sentence punctuation from a URL while preserving balanced parentheses. */
function trimUrlPunctuation(raw: string): { url: string; trailing: string } {
  let url = raw;
  let trailing = "";
  while (url.length > 0) {
    const ch = url[url.length - 1];
    if (/[.,;:!?]/.test(ch)) {
      trailing = ch + trailing;
      url = url.slice(0, -1);
    } else if (ch === ")") {
      const opens = (url.match(/\(/g) ?? []).length;
      const closes = (url.match(/\)/g) ?? []).length;
      if (closes > opens) {
        trailing = ch + trailing;
        url = url.slice(0, -1);
      } else {
        break;
      }
    } else {
      break;
    }
  }
  return { url, trailing };
}

/**
 * Matches an inline markdown token (`**bold**`, `*italic*`, `~~strike~~`, `` `code` ``)
 * or bare `http(s)://` URL right before the caret.
 */
export function matchInlineShortcut(textBeforeCaret: string, opts: { allowLink?: boolean } = {}): InlineMatch | null {
  const { allowLink = true } = opts;

  // Inline code: `code`
  const code = textBeforeCaret.match(/(^|[\s([{"'])(`([^`\s][^`]*?[^`\s]|[^`\s])`)$/);
  if (code) {
    const full = code[2];
    const inner = code[3];
    return {
      start: textBeforeCaret.length - full.length,
      end: textBeforeCaret.length,
      html: `<code>${escapeHtml(inner)}</code>`,
    };
  }

  // Bold: **text**
  const bold = textBeforeCaret.match(/(^|[\s([{"'])(\*\*([^\s*](?:[^*]*?[^\s*])?)\*\*)$/);
  if (bold) {
    const full = bold[2];
    const inner = bold[3];
    return {
      start: textBeforeCaret.length - full.length,
      end: textBeforeCaret.length,
      html: `<strong>${escapeHtml(inner)}</strong>`,
    };
  }

  // Strikethrough: ~~text~~
  const strike = textBeforeCaret.match(/(^|[\s([{"'])(~~([^\s~](?:[^~]*?[^\s~])?)~~)$/);
  if (strike) {
    const full = strike[2];
    const inner = strike[3];
    return {
      start: textBeforeCaret.length - full.length,
      end: textBeforeCaret.length,
      html: `<s>${escapeHtml(inner)}</s>`,
    };
  }

  // Italic: *text* (checked after **bold** so double asterisks don't partially match)
  const italic = textBeforeCaret.match(/(^|[\s([{"'])(\*([^\s*](?:[^*]*?[^\s*])?)\*)$/);
  if (italic) {
    const full = italic[2];
    const inner = italic[3];
    return {
      start: textBeforeCaret.length - full.length,
      end: textBeforeCaret.length,
      html: `<em>${escapeHtml(inner)}</em>`,
    };
  }

  // Auto-link bare http(s) URLs
  if (allowLink) {
    const urlMatch = textBeforeCaret.match(/(^|[\s([{"'])(https?:\/\/[^\s<>]+)$/);
    if (urlMatch) {
      const raw = urlMatch[2];
      const { url, trailing } = trimUrlPunctuation(raw);
      try {
        const parsed = new URL(url);
        if ((parsed.protocol === "http:" || parsed.protocol === "https:") && parsed.hostname) {
          const safe = escapeHtml(url);
          return {
            start: textBeforeCaret.length - raw.length,
            end: textBeforeCaret.length,
            html: `<a href="${safe}">${safe}</a>`,
            trailing,
          };
        }
      } catch {
        // Not a valid URL; leave as plain text.
      }
    }
  }

  return null;
}

function closestWithin(node: Node | null, root: HTMLElement, tags: Set<string>): HTMLElement | null {
  let cur: Node | null = node;
  while (cur && cur !== root) {
    if (cur.nodeType === Node.ELEMENT_NODE && tags.has((cur as HTMLElement).tagName)) {
      return cur as HTMLElement;
    }
    cur = cur.parentNode;
  }
  return null;
}

function currentBlock(node: Node, root: HTMLElement): HTMLElement {
  return closestWithin(node, root, BLOCK_TAGS) ?? root;
}

function textBeforeRangeIn(block: HTMLElement, range: Range): string {
  const pre = document.createRange();
  pre.selectNodeContents(block);
  pre.setEnd(range.startContainer, range.startOffset);
  return pre.toString();
}

function deleteRange(range: Range) {
  const sel = window.getSelection();
  if (sel) {
    sel.removeAllRanges();
    sel.addRange(range);
  }
  if (typeof document.execCommand === "function" && document.execCommand("delete")) return;
  range.deleteContents();
}

function collapseAfter(node: Node) {
  const sel = window.getSelection();
  if (!sel) return;
  const r = document.createRange();
  r.setStartAfter(node);
  r.collapse(true);
  sel.removeAllRanges();
  sel.addRange(r);
}

function collapseInsideStart(el: HTMLElement) {
  const sel = window.getSelection();
  if (!sel) return;
  const r = document.createRange();
  r.setStart(el, 0);
  r.collapse(true);
  sel.removeAllRanges();
  sel.addRange(r);
}

function replaceRangeWithInlineHtml(range: Range, html: string, trailing: string, suffix: string) {
  const sel = window.getSelection();
  if (!sel) return;
  range.deleteContents();
  const tpl = document.createElement("template");
  tpl.innerHTML = html;
  const inserted = tpl.content.firstChild;
  if (!inserted) return;
  range.insertNode(inserted);
  const after = document.createRange();
  after.setStartAfter(inserted);
  after.collapse(true);
  sel.removeAllRanges();
  sel.addRange(after);

  const tail = trailing + suffix;
  if (tail) {
    if (typeof document.execCommand === "function" && document.execCommand("insertText", false, tail)) {
      return;
    }
    const textNode = document.createTextNode(tail);
    after.insertNode(textNode);
    collapseAfter(textNode);
  }
}

/**
 * Handles Space-triggered markdown shortcuts (block prefixes, inline formatting, auto-links).
 * Returns true if the event was handled and the caller should call `preventDefault()`.
 */
export function handleEditorSpace(root: HTMLElement): boolean {
  const sel = window.getSelection();
  if (!sel || !sel.rangeCount || !sel.isCollapsed) return false;
  const range = sel.getRangeAt(0);
  if (!root.contains(range.startContainer)) return false;

  const block = currentBlock(range.startContainer, root);
  const forbiddenBlockParent = closestWithin(
    range.startContainer,
    root,
    new Set(["LI", "BLOCKQUOTE", "H1", "H2", "H3", "H4", "H5", "H6", "PRE", "CODE"]),
  );

  // 1. Block-level trigger at the start of a plain line: `- `, `* `, `1. `, `> `, `# `, `## `, `### `
  if (!forbiddenBlockParent) {
    const before = textBeforeRangeIn(block, range);
    const shortcut = matchBlockShortcut(before);
    if (shortcut) {
      const prefixRange = document.createRange();
      prefixRange.selectNodeContents(block);
      prefixRange.setEnd(range.startContainer, range.startOffset);
      deleteRange(prefixRange);
      if (shortcut.kind === "ul") document.execCommand?.("insertUnorderedList");
      else if (shortcut.kind === "ol") document.execCommand?.("insertOrderedList");
      else document.execCommand?.("formatBlock", false, shortcut.kind);
      return true;
    }
  }

  // 2. Inline formatting & auto-link at the end of a text node
  if (range.startContainer.nodeType === Node.TEXT_NODE) {
    if (closestWithin(range.startContainer, root, new Set(["CODE", "PRE"]))) return false;
    const inLink = !!closestWithin(range.startContainer, root, new Set(["A"]));
    const textNode = range.startContainer as Text;
    const before = (textNode.nodeValue ?? "").slice(0, range.startOffset);
    const hit = matchInlineShortcut(before, { allowLink: !inLink });
    if (hit) {
      const target = document.createRange();
      target.setStart(textNode, hit.start);
      target.setEnd(textNode, hit.end);
      replaceRangeWithInlineHtml(target, hit.html, hit.trailing ?? "", " ");
      return true;
    }
  }

  return false;
}

/**
 * Handles Enter-triggered composer ergonomics:
 * - `---` or `***` on a line → `<hr>` + new line
 * - Bare URL at the caret → auto-link before inserting the line break
 * - Empty line inside a `<blockquote>` → exit blockquote into a normal `<div>`
 */
export function handleEditorEnter(root: HTMLElement): boolean {
  const sel = window.getSelection();
  if (!sel || !sel.rangeCount || !sel.isCollapsed) return false;
  const range = sel.getRangeAt(0);
  if (!root.contains(range.startContainer)) return false;

  const block = currentBlock(range.startContainer, root);

  // 1. Horizontal rule: `---` or `***` alone on a line
  if (
    block !== root &&
    !closestWithin(range.startContainer, root, new Set(["LI", "PRE", "CODE"])) &&
    /^(?:---|\*\*\*)$/.test((block.textContent ?? "").trim())
  ) {
    const hr = document.createElement("hr");
    const next = document.createElement("div");
    next.appendChild(document.createElement("br"));
    block.replaceWith(hr, next);
    collapseInsideStart(next);
    return true;
  }

  // 2. Exit blockquote on Enter when the current line is empty
  const quote = closestWithin(range.startContainer, root, new Set(["BLOCKQUOTE"]));
  if (quote && !closestWithin(range.startContainer, root, new Set(["LI"]))) {
    const lineEl = block === quote ? quote : block;
    const isEmpty = (lineEl.textContent ?? "").replace(/\u200b/g, "").trim() === "" && !lineEl.querySelector("img");
    if (isEmpty) {
      const next = document.createElement("div");
      next.appendChild(document.createElement("br"));
      if (lineEl === quote) {
        quote.replaceWith(next);
      } else {
        lineEl.remove();
        quote.after(next);
        if ((quote.textContent ?? "").trim() === "" && !quote.querySelector("img")) quote.remove();
      }
      collapseInsideStart(next);
      return true;
    }
  }

  // 3. Auto-link a bare URL right before pressing Enter (don't swallow Enter; let default newline run)
  if (range.startContainer.nodeType === Node.TEXT_NODE && !closestWithin(range.startContainer, root, new Set(["A", "CODE", "PRE"]))) {
    const textNode = range.startContainer as Text;
    const before = (textNode.nodeValue ?? "").slice(0, range.startOffset);
    const hit = matchInlineShortcut(before, { allowLink: true });
    if (hit && hit.html.startsWith("<a ")) {
      const target = document.createRange();
      target.setStart(textNode, hit.start);
      target.setEnd(textNode, hit.end);
      replaceRangeWithInlineHtml(target, hit.html, hit.trailing ?? "", "");
      return false;
    }
  }

  return false;
}

/**
 * Handles Tab / Shift+Tab inside lists (`<ul>` / `<ol>`) to indent or outdent items.
 * Returns true if the caret is in a list item and the event was handled.
 */
export function handleEditorTab(root: HTMLElement, shiftKey: boolean): boolean {
  const sel = window.getSelection();
  if (!sel || !sel.rangeCount) return false;
  const range = sel.getRangeAt(0);
  if (!root.contains(range.startContainer)) return false;
  if (!closestWithin(range.startContainer, root, new Set(["LI"]))) return false;
  document.execCommand?.(shiftKey ? "outdent" : "indent");
  return true;
}

/**
 * Handles Backspace at the very start of a `<blockquote>`, `<h2>`, or `<h3>` to revert it to normal text.
 */
export function handleEditorBackspace(root: HTMLElement): boolean {
  const sel = window.getSelection();
  if (!sel || !sel.rangeCount || !sel.isCollapsed) return false;
  const range = sel.getRangeAt(0);
  if (!root.contains(range.startContainer)) return false;

  const target = closestWithin(range.startContainer, root, new Set(["BLOCKQUOTE", "H2", "H3"]));
  if (!target || closestWithin(range.startContainer, root, new Set(["LI"]))) return false;

  if (textBeforeRangeIn(target, range).length > 0) return false;

  if (typeof document.execCommand === "function" && document.execCommand("formatBlock", false, "div")) {
    return true;
  }
  const div = document.createElement("div");
  while (target.firstChild) div.appendChild(target.firstChild);
  if (!div.firstChild) div.appendChild(document.createElement("br"));
  target.replaceWith(div);
  collapseInsideStart(div);
  return true;
}

/**
 * Toggles inline `<code>` formatting on the current selection or caret inside `root`.
 * Returns true if the DOM was modified.
 */
export function toggleInlineCode(root: HTMLElement): boolean {
  const sel = window.getSelection();
  if (!sel || !sel.rangeCount) return false;
  const range = sel.getRangeAt(0);
  if (!root.contains(range.commonAncestorContainer)) return false;

  const codeEl =
    closestWithin(range.startContainer, root, new Set(["CODE"])) ??
    closestWithin(range.endContainer, root, new Set(["CODE"]));

  if (codeEl) {
    const wasCollapsed = range.collapsed;
    const caretOffset = wasCollapsed
      ? textBeforeRangeIn(codeEl, range).replace(/\u200b/g, "").length
      : 0;
    const clean = (codeEl.textContent ?? "").replace(/\u200b/g, "");
    const parent = codeEl.parentNode;
    if (!parent) return false;

    if (!clean) {
      const idx = Array.from(parent.childNodes).indexOf(codeEl);
      codeEl.remove();
      const r = document.createRange();
      r.setStart(parent, idx);
      r.collapse(true);
      sel.removeAllRanges();
      sel.addRange(r);
      return true;
    }

    const textNode = document.createTextNode(clean);
    codeEl.replaceWith(textNode);
    const r = document.createRange();
    if (wasCollapsed) {
      r.setStart(textNode, Math.min(caretOffset, clean.length));
      r.collapse(true);
    } else {
      r.selectNodeContents(textNode);
    }
    sel.removeAllRanges();
    sel.addRange(r);
    return true;
  }

  if (!range.collapsed) {
    const text = range.toString();
    if (!text) return false;
    const html = `<code>${escapeHtml(text)}</code>`;
    if (typeof document.execCommand === "function" && document.execCommand("insertHTML", false, html)) {
      return true;
    }
    range.deleteContents();
    const code = document.createElement("code");
    code.textContent = text;
    range.insertNode(code);
    const r = document.createRange();
    r.selectNodeContents(code);
    sel.removeAllRanges();
    sel.addRange(r);
    return true;
  }

  const code = document.createElement("code");
  const zws = document.createTextNode("\u200b");
  code.appendChild(zws);
  range.insertNode(code);
  const r = document.createRange();
  r.setStart(zws, 1);
  r.collapse(true);
  sel.removeAllRanges();
  sel.addRange(r);
  return true;
}

/**
 * Toggles `<blockquote>` on the current block: enters a blockquote if outside one,
 * or reverts back to normal `<div>` text if already inside one.
 */
export function toggleBlockquote(root: HTMLElement): boolean {
  const sel = window.getSelection();
  if (!sel || !sel.rangeCount) return false;
  const range = sel.getRangeAt(0);
  if (!root.contains(range.startContainer)) return false;

  const quote = closestWithin(range.startContainer, root, new Set(["BLOCKQUOTE"]));
  if (quote) {
    if (typeof document.execCommand === "function" && document.execCommand("formatBlock", false, "div")) {
      return true;
    }
    const div = document.createElement("div");
    while (quote.firstChild) div.appendChild(quote.firstChild);
    if (!div.firstChild) div.appendChild(document.createElement("br"));
    quote.replaceWith(div);
    collapseInsideStart(div);
    return true;
  }

  if (typeof document.execCommand === "function" && document.execCommand("formatBlock", false, "blockquote")) {
    return true;
  }
  const block = currentBlock(range.startContainer, root);
  if (block === root) return false;
  const bq = document.createElement("blockquote");
  while (block.firstChild) bq.appendChild(block.firstChild);
  block.replaceWith(bq);
  collapseInsideStart(bq);
  return true;
}
