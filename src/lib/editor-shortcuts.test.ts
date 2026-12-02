import { describe, expect, it, vi } from "vitest";
import {
  handleEditorBackspace,
  handleEditorEnter,
  handleEditorSpace,
  handleEditorTab,
  matchBlockShortcut,
  matchFormatShortcut,
  matchInlineShortcut,
  toggleBlockquote,
  toggleInlineCode,
  type EditorKeyInput,
} from "./editor-shortcuts";

function setCaret(node: Node, offset: number) {
  const r = document.createRange();
  r.setStart(node, offset);
  r.collapse(true);
  const sel = window.getSelection()!;
  sel.removeAllRanges();
  sel.addRange(r);
}

function key(overrides: Partial<EditorKeyInput> & { key: string }): EditorKeyInput {
  return {
    code: "",
    metaKey: false,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    ...overrides,
  };
}

function setRange(startNode: Node, startOffset: number, endNode: Node, endOffset: number) {
  const r = document.createRange();
  r.setStart(startNode, startOffset);
  r.setEnd(endNode, endOffset);
  const sel = window.getSelection()!;
  sel.removeAllRanges();
  sel.addRange(r);
}

describe("matchFormatShortcut", () => {
  it("matches inline formatting shortcuts (bold, italic, underline, strike, code, link, clear)", () => {
    expect(matchFormatShortcut(key({ key: "b", code: "KeyB", metaKey: true }))).toEqual({ kind: "exec", cmd: "bold" });
    expect(matchFormatShortcut(key({ key: "B", code: "KeyB", metaKey: true }))).toEqual({ kind: "exec", cmd: "bold" });
    expect(matchFormatShortcut(key({ key: "i", code: "KeyI", metaKey: true }))).toEqual({ kind: "exec", cmd: "italic" });
    expect(matchFormatShortcut(key({ key: "u", code: "KeyU", metaKey: true }))).toEqual({ kind: "exec", cmd: "underline" });
    expect(matchFormatShortcut(key({ key: "x", code: "KeyX", metaKey: true, shiftKey: true }))).toEqual({ kind: "exec", cmd: "strikeThrough" });
    expect(matchFormatShortcut(key({ key: "e", code: "KeyE", metaKey: true }))).toEqual({ kind: "inlineCode" });
    expect(matchFormatShortcut(key({ key: "k", code: "KeyK", metaKey: true }))).toEqual({ kind: "link" });
    expect(matchFormatShortcut(key({ key: "\\", code: "Backslash", metaKey: true }))).toEqual({ kind: "clearFormat" });
  });

  it("matches lists, blockquote, indent/outdent, alignment, and heading shortcuts", () => {
    expect(matchFormatShortcut(key({ key: "&", code: "Digit7", metaKey: true, shiftKey: true }))).toEqual({ kind: "exec", cmd: "insertOrderedList" });
    expect(matchFormatShortcut(key({ key: "*", code: "Digit8", metaKey: true, shiftKey: true }))).toEqual({ kind: "exec", cmd: "insertUnorderedList" });
    expect(matchFormatShortcut(key({ key: "(", code: "Digit9", metaKey: true, shiftKey: true }))).toEqual({ kind: "blockquote" });
    expect(matchFormatShortcut(key({ key: ">", code: "Period", metaKey: true, shiftKey: true }))).toEqual({ kind: "blockquote" });
    expect(matchFormatShortcut(key({ key: "]", code: "BracketRight", metaKey: true }))).toEqual({ kind: "exec", cmd: "indent", repeatable: true });
    expect(matchFormatShortcut(key({ key: "[", code: "BracketLeft", metaKey: true }))).toEqual({ kind: "exec", cmd: "outdent", repeatable: true });
    expect(matchFormatShortcut(key({ key: "L", code: "KeyL", metaKey: true, shiftKey: true }))).toEqual({ kind: "exec", cmd: "justifyLeft" });
    expect(matchFormatShortcut(key({ key: "E", code: "KeyE", metaKey: true, shiftKey: true }))).toEqual({ kind: "exec", cmd: "justifyCenter" });
    expect(matchFormatShortcut(key({ key: "R", code: "KeyR", metaKey: true, shiftKey: true }))).toEqual({ kind: "exec", cmd: "justifyRight" });
    // Option+Digit produces dead/special characters on macOS; verify matching via physical code.
    expect(matchFormatShortcut(key({ key: "º", code: "Digit0", metaKey: true, altKey: true }))).toEqual({ kind: "exec", cmd: "formatBlock", value: "div" });
    expect(matchFormatShortcut(key({ key: "¡", code: "Digit1", metaKey: true, altKey: true }))).toEqual({ kind: "exec", cmd: "formatBlock", value: "h2" });
    expect(matchFormatShortcut(key({ key: "™", code: "Digit2", metaKey: true, altKey: true }))).toEqual({ kind: "exec", cmd: "formatBlock", value: "h3" });
    expect(matchFormatShortcut(key({ key: "£", code: "Digit3", metaKey: true, altKey: true }))).toEqual({ kind: "exec", cmd: "formatBlock", value: "h3" });
  });

  it("ignores non-Cmd keys and macOS Ctrl bindings", () => {
    expect(matchFormatShortcut(key({ key: "b", code: "KeyB" }))).toBeNull();
    expect(matchFormatShortcut(key({ key: "b", code: "KeyB", ctrlKey: true }))).toBeNull();
    expect(matchFormatShortcut(key({ key: "b", code: "KeyB", metaKey: true, ctrlKey: true }))).toBeNull();
    expect(matchFormatShortcut(key({ key: "b", code: "KeyB", metaKey: true, shiftKey: true }))).toBeNull();
    expect(matchFormatShortcut(key({ key: "b", code: "KeyB", metaKey: true, altKey: true }))).toBeNull();
    expect(matchFormatShortcut(key({ key: "v", code: "KeyV", metaKey: true }))).toBeNull();
  });
});

describe("matchBlockShortcut", () => {
  it("recognizes list, quote, and heading prefixes", () => {
    expect(matchBlockShortcut("-")).toEqual({ kind: "ul" });
    expect(matchBlockShortcut("*")).toEqual({ kind: "ul" });
    expect(matchBlockShortcut("1.")).toEqual({ kind: "ol" });
    expect(matchBlockShortcut("1)")).toEqual({ kind: "ol" });
    expect(matchBlockShortcut(">")).toEqual({ kind: "blockquote" });
    expect(matchBlockShortcut("#")).toEqual({ kind: "h2" });
    expect(matchBlockShortcut("##")).toEqual({ kind: "h2" });
    expect(matchBlockShortcut("###")).toEqual({ kind: "h3" });
  });

  it("ignores non-matching prefixes", () => {
    expect(matchBlockShortcut("--")).toBeNull();
    expect(matchBlockShortcut("2.")).toBeNull();
    expect(matchBlockShortcut("####")).toBeNull();
    expect(matchBlockShortcut("hello")).toBeNull();
  });
});

describe("matchInlineShortcut", () => {
  it("matches bold, italic, strike, and inline code", () => {
    expect(matchInlineShortcut("say **hello**")).toEqual({
      start: 4,
      end: 13,
      html: "<strong>hello</strong>",
    });
    expect(matchInlineShortcut("say *hi*")).toEqual({
      start: 4,
      end: 8,
      html: "<em>hi</em>",
    });
    expect(matchInlineShortcut("~~nope~~")).toEqual({
      start: 0,
      end: 8,
      html: "<s>nope</s>",
    });
    expect(matchInlineShortcut("run `npm test`")).toEqual({
      start: 4,
      end: 14,
      html: "<code>npm test</code>",
    });
  });

  it("escapes HTML inside inline markdown and avoids false positives", () => {
    expect(matchInlineShortcut("`<script>`")?.html).toBe("<code>&lt;script&gt;</code>");
    expect(matchInlineShortcut("2 * 3 *")).toBeNull();
    expect(matchInlineShortcut("foo*bar*")).toBeNull();
  });

  it("auto-links URLs while preserving trailing punctuation and balanced parens", () => {
    expect(matchInlineShortcut("see https://example.com/a.")).toEqual({
      start: 4,
      end: 26,
      html: `<a href="https://example.com/a">https://example.com/a</a>`,
      trailing: ".",
    });
    expect(matchInlineShortcut("(https://en.wikipedia.org/wiki/Rust_(lang))")).toEqual({
      start: 1,
      end: 43,
      html: `<a href="https://en.wikipedia.org/wiki/Rust_(lang)">https://en.wikipedia.org/wiki/Rust_(lang)</a>`,
      trailing: ")",
    });
    expect(matchInlineShortcut("https://example.com", { allowLink: false })).toBeNull();
  });
});

describe("DOM editor shortcut handlers", () => {
  it("converts '- ' at start of line into an unordered list", () => {
    const root = document.createElement("div");
    root.innerHTML = "<div>-</div>";
    document.body.appendChild(root);
    const text = root.firstChild!.firstChild!;
    setCaret(text, 1);

    const exec = vi.fn().mockImplementation((cmd: string) => cmd !== "delete");
    const prev = document.execCommand;
    document.execCommand = exec;
    try {
      expect(handleEditorSpace(root)).toBe(true);
      expect(root.textContent).toBe("");
      expect(exec).toHaveBeenCalledWith("insertUnorderedList");
    } finally {
      document.execCommand = prev;
      root.remove();
    }
  });

  it("replaces inline **bold** on Space and inserts trailing space outside <strong>", () => {
    const root = document.createElement("div");
    root.innerHTML = "<div>hi **there**</div>";
    document.body.appendChild(root);
    const text = root.firstChild!.firstChild!;
    setCaret(text, 12);

    const prev = document.execCommand;
    document.execCommand = vi.fn().mockReturnValue(false);
    try {
      expect(handleEditorSpace(root)).toBe(true);
      expect(root.innerHTML).toBe("<div>hi <strong>there</strong> </div>");
    } finally {
      document.execCommand = prev;
      root.remove();
    }
  });

  it("converts --- + Enter into <hr> and a new line", () => {
    const root = document.createElement("div");
    root.innerHTML = "<div>---</div>";
    document.body.appendChild(root);
    setCaret(root.firstChild!.firstChild!, 3);
    try {
      expect(handleEditorEnter(root)).toBe(true);
      expect(root.querySelector("hr")).not.toBeNull();
      expect(root.children.length).toBe(2);
      expect(root.children[1].tagName).toBe("DIV");
    } finally {
      root.remove();
    }
  });

  it("exits blockquote on Enter when the line is empty", () => {
    const root = document.createElement("div");
    root.innerHTML = "<blockquote><div>quoted</div><div><br></div></blockquote>";
    document.body.appendChild(root);
    const emptyLine = root.querySelectorAll("div")[1];
    setCaret(emptyLine, 0);
    try {
      expect(handleEditorEnter(root)).toBe(true);
      expect(root.children.length).toBe(2);
      expect(root.children[0].tagName).toBe("BLOCKQUOTE");
      expect(root.children[1].tagName).toBe("DIV");
    } finally {
      root.remove();
    }
  });

  it("handles Tab / Shift+Tab only inside list items", () => {
    const root = document.createElement("div");
    root.innerHTML = "<ul><li>item</li></ul><div>plain</div>";
    document.body.appendChild(root);
    const exec = vi.fn().mockReturnValue(true);
    const prev = document.execCommand;
    document.execCommand = exec;
    try {
      setCaret(root.querySelector("li")!.firstChild!, 2);
      expect(handleEditorTab(root, false)).toBe(true);
      expect(exec).toHaveBeenCalledWith("indent");
      expect(handleEditorTab(root, true)).toBe(true);
      expect(exec).toHaveBeenCalledWith("outdent");

      setCaret(root.querySelector("div")!.firstChild!, 2);
      expect(handleEditorTab(root, false)).toBe(false);
    } finally {
      document.execCommand = prev;
      root.remove();
    }
  });

  it("reverts heading or blockquote to normal text on Backspace at offset 0", () => {
    const root = document.createElement("div");
    root.innerHTML = "<h2>Title</h2>";
    document.body.appendChild(root);
    const h2Text = root.querySelector("h2")!.firstChild!;
    const prev = document.execCommand;
    document.execCommand = vi.fn().mockReturnValue(false);
    try {
      setCaret(h2Text, 2);
      expect(handleEditorBackspace(root)).toBe(false);

      setCaret(h2Text, 0);
      expect(handleEditorBackspace(root)).toBe(true);
      expect(root.innerHTML).toBe("<div>Title</div>");
    } finally {
      document.execCommand = prev;
      root.remove();
    }
  });

  it("toggles inline <code> around a selection and unwraps when toggled again", () => {
    const root = document.createElement("div");
    root.innerHTML = "<div>run npm test now</div>";
    document.body.appendChild(root);
    const text = root.firstChild!.firstChild!;
    const prev = document.execCommand;
    document.execCommand = vi.fn().mockReturnValue(false);
    try {
      setRange(text, 4, text, 12);
      expect(toggleInlineCode(root)).toBe(true);
      expect(root.innerHTML).toBe("<div>run <code>npm test</code> now</div>");

      // Toggling again while inside <code> unwraps back to plain text.
      const codeText = root.querySelector("code")!.firstChild!;
      setCaret(codeText, 3);
      expect(toggleInlineCode(root)).toBe(true);
      expect(root.querySelector("code")).toBeNull();
      expect(root.textContent).toBe("run npm test now");
    } finally {
      document.execCommand = prev;
      root.remove();
    }
  });

  it("toggles blockquote on and off", () => {
    const root = document.createElement("div");
    root.innerHTML = "<div>quoted text</div>";
    document.body.appendChild(root);
    const prev = document.execCommand;
    document.execCommand = vi.fn().mockReturnValue(false);
    try {
      setCaret(root.firstChild!.firstChild!, 2);
      expect(toggleBlockquote(root)).toBe(true);
      expect(root.innerHTML).toBe("<blockquote>quoted text</blockquote>");

      setCaret(root.querySelector("blockquote")!.firstChild!, 2);
      expect(toggleBlockquote(root)).toBe(true);
      expect(root.innerHTML).toBe("<div>quoted text</div>");
    } finally {
      document.execCommand = prev;
      root.remove();
    }
  });
});
