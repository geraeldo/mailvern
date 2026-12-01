import { describe, expect, it, vi } from "vitest";
import { insertPlainText, isPlainTextPasteShortcut } from "./paste";

describe("isPlainTextPasteShortcut", () => {
  const base = { metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, key: "v", code: "KeyV" };

  it("matches Cmd+Shift+V and Cmd+Option+Shift+V on macOS", () => {
    expect(isPlainTextPasteShortcut({ ...base, metaKey: true, shiftKey: true, key: "V" })).toBe(true);
    // Option+Shift+V produces "◊" on US macOS layouts.
    expect(isPlainTextPasteShortcut({ ...base, metaKey: true, altKey: true, shiftKey: true, key: "◊", code: "KeyV" })).toBe(true);
  });

  it("matches Ctrl+Shift+V on non-macOS", () => {
    expect(isPlainTextPasteShortcut({ ...base, ctrlKey: true, shiftKey: true, key: "V" })).toBe(true);
  });

  it("ignores regular paste and unrelated combos", () => {
    expect(isPlainTextPasteShortcut({ ...base, metaKey: true })).toBe(false);
    expect(isPlainTextPasteShortcut({ ...base, metaKey: true, shiftKey: true, key: "C", code: "KeyC" })).toBe(false);
    expect(isPlainTextPasteShortcut({ ...base, metaKey: true, ctrlKey: true, shiftKey: true })).toBe(false);
    expect(isPlainTextPasteShortcut({ ...base, shiftKey: true })).toBe(false);
  });
});

describe("insertPlainText", () => {
  it("normalizes CRLF and uses execCommand insertText when available", () => {
    const input = document.createElement("input");
    document.body.appendChild(input);
    input.focus();
    const exec = vi.fn().mockReturnValue(true);
    const prev = document.execCommand;
    document.execCommand = exec;
    try {
      expect(insertPlainText("line 1\r\nline 2\rline 3", input)).toBe(true);
      expect(exec).toHaveBeenCalledWith("insertText", false, "line 1\nline 2\nline 3");
    } finally {
      document.execCommand = prev;
      input.remove();
    }
  });

  it("falls back to setRangeText on input/textarea and fires input event", () => {
    const ta = document.createElement("textarea");
    ta.value = "hello world";
    document.body.appendChild(ta);
    ta.focus();
    ta.setSelectionRange(6, 11);
    const onInput = vi.fn();
    ta.addEventListener("input", onInput);
    const prev = document.execCommand;
    document.execCommand = vi.fn().mockReturnValue(false);
    try {
      expect(insertPlainText("<b>mailvern</b>", ta)).toBe(true);
      expect(ta.value).toBe("hello <b>mailvern</b>");
      expect(onInput).toHaveBeenCalledTimes(1);
    } finally {
      document.execCommand = prev;
      ta.remove();
    }
  });

  it("inserts literal text and line breaks into contenteditable without parsing HTML", () => {
    const div = document.createElement("div");
    div.contentEditable = "true";
    Object.defineProperty(div, "isContentEditable", { value: true });
    div.textContent = "ab";
    document.body.appendChild(div);
    const range = document.createRange();
    range.setStart(div.firstChild!, 1);
    range.setEnd(div.firstChild!, 1);
    const sel = window.getSelection()!;
    sel.removeAllRanges();
    sel.addRange(range);
    const onInput = vi.fn();
    div.addEventListener("input", onInput);
    const prev = document.execCommand;
    document.execCommand = vi.fn().mockReturnValue(false);
    try {
      expect(insertPlainText("<b>x</b>\ny", div)).toBe(true);
      expect(div.querySelector("b")).toBeNull();
      expect(div.querySelectorAll("br").length).toBe(1);
      expect(div.textContent).toBe("a<b>x</b>yb");
      expect(onInput).toHaveBeenCalledTimes(1);
    } finally {
      document.execCommand = prev;
      div.remove();
    }
  });

  it("ignores non-editable, readonly, disabled, or empty text", () => {
    const div = document.createElement("div");
    const ro = document.createElement("input");
    ro.readOnly = true;
    const dis = document.createElement("input");
    dis.disabled = true;
    const editable = document.createElement("input");
    expect(insertPlainText("hi", div)).toBe(false);
    expect(insertPlainText("hi", ro)).toBe(false);
    expect(insertPlainText("hi", dis)).toBe(false);
    expect(insertPlainText("", editable)).toBe(false);
  });
});
