import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Detail } from "./api";
import { buildPrintMarkup, PRINT_ROOT_ID, printMessages } from "./print";

function makeDetail(overrides: Partial<Detail> = {}): Detail {
  return {
    id: 1,
    accountId: 1,
    folderId: 1,
    fromName: "Alice",
    fromAddr: "alice@example.com",
    subject: "Quarterly Update",
    snippet: "Hello",
    date: 1_700_000_000,
    seen: true,
    flagged: false,
    hasAttachments: false,
    threadId: null,
    count: 1,
    ids: [1],
    snoozedUntil: null,
    to: [{ name: "Bob", email: "bob@example.com" }],
    cc: [],
    bcc: [],
    replyTo: [],
    messageId: null,
    inReplyTo: null,
    references: null,
    html: null,
    text: "Hello world",
    attachments: [],
    listId: null,
    warnings: [],
    calendarInvite: null,
    ...overrides,
  };
}

describe("buildPrintMarkup", () => {
  it("sanitizes HTML bodies and escapes headers", () => {
    const html = buildPrintMarkup(`Q4 <Report> & "Notes"`, [
      makeDetail({
        fromName: "Alice <CEO>",
        cc: [{ name: "Carol", email: "carol@example.com" }],
        html: `<p onclick="alert(1)">Hello</p><script>alert(2)</script><img src="https://evil.test/px.gif"><img src="mailvern-cid://localhost/1/0" alt="chart">`,
      }),
    ]);

    expect(html).toContain(`Q4 &lt;Report&gt; &amp; &quot;Notes&quot;`);
    expect(html).toContain(`&quot;Alice &lt;CEO&gt;&quot; &lt;alice@example.com&gt;`);
    expect(html).toContain("<strong>To:</strong>");
    expect(html).toContain("<strong>Cc:</strong>");
    expect(html).toContain("<p>Hello</p>");
    expect(html).toContain(`<img src="mailvern-cid://localhost/1/0" alt="chart">`);
    expect(html).not.toMatch(/<script|onclick|evil\.test/i);
  });

  it("falls back to escaped plain text and (no subject) when empty", () => {
    const html = buildPrintMarkup("", [makeDetail({ html: null, text: "Line 1\n<tag>" })]);
    expect(html).toContain("(no subject)");
    expect(html).toContain("Line 1\n&lt;tag&gt;");
  });
});

describe("printMessages", () => {
  const origPrint = window.print;
  const origRaf = globalThis.requestAnimationFrame;

  beforeEach(() => {
    document.title = "Mailvern";
    document.body.innerHTML = `<div id="app">App shell</div>`;
    globalThis.requestAnimationFrame = ((cb: FrameRequestCallback) => {
      cb(0);
      return 0;
    }) as typeof requestAnimationFrame;
  });

  afterEach(() => {
    vi.useRealTimers();
    window.print = origPrint;
    globalThis.requestAnimationFrame = origRaf;
    document.getElementById(PRINT_ROOT_ID)?.remove();
  });

  it("does nothing when items is empty", async () => {
    const printSpy = vi.fn();
    window.print = printSpy;

    await printMessages("Empty", []);

    expect(printSpy).not.toHaveBeenCalled();
    expect(document.getElementById(PRINT_ROOT_ID)).toBeNull();
    expect(document.title).toBe("Mailvern");
  });

  it("mounts #mv-print-root, sets title, invokes window.print, and cleans up on afterprint", async () => {
    let seenRootHtml = "";
    let seenTitle = "";
    window.print = vi.fn(() => {
      seenRootHtml = document.getElementById(PRINT_ROOT_ID)?.innerHTML ?? "";
      seenTitle = document.title;
      window.dispatchEvent(new Event("afterprint"));
    });

    await printMessages("Invoice #42", [makeDetail({ text: "Total: $10" })]);

    expect(window.print).toHaveBeenCalledTimes(1);
    expect(seenTitle).toBe("Invoice #42");
    expect(seenRootHtml).toContain("Invoice #42");
    expect(seenRootHtml).toContain("Total: $10");
    expect(document.getElementById(PRINT_ROOT_ID)).toBeNull();
    expect(document.title).toBe("Mailvern");
  });

  it("keeps #mv-print-root mounted during async macOS sheet and cleans up after focus returns", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    window.print = vi.fn(() => Promise.resolve()) as unknown as typeof window.print;

    await printMessages("Thread Title", [makeDetail()]);

    // Still mounted while the macOS sheet is open.
    expect(document.getElementById(PRINT_ROOT_ID)).not.toBeNull();
    expect(document.title).toBe("Thread Title");

    // Simulate modal sheet opening (blur) and closing (focus).
    window.dispatchEvent(new Event("blur"));
    window.dispatchEvent(new Event("focus"));

    // Grace period keeps DOM intact during spooling, then tears it down.
    vi.advanceTimersByTime(1400);
    expect(document.getElementById(PRINT_ROOT_ID)).not.toBeNull();
    vi.advanceTimersByTime(200);
    expect(document.getElementById(PRINT_ROOT_ID)).toBeNull();
    expect(document.title).toBe("Mailvern");
  });

  it("cleans up immediately and rethrows when window.print rejects", async () => {
    window.print = vi.fn(() => Promise.reject(new Error("permission denied"))) as unknown as typeof window.print;

    await expect(printMessages("Secret", [makeDetail()])).rejects.toThrow("permission denied");
    expect(document.getElementById(PRINT_ROOT_ID)).toBeNull();
    expect(document.title).toBe("Mailvern");
  });

  it("preserves original document.title across back-to-back print calls", async () => {
    window.print = vi.fn(() => Promise.resolve()) as unknown as typeof window.print;

    await printMessages("First", [makeDetail({ text: "One" })]);
    expect(document.title).toBe("First");

    window.print = vi.fn(() => {
      window.dispatchEvent(new Event("afterprint"));
    });
    await printMessages("Second", [makeDetail({ text: "Two" })]);

    expect(document.title).toBe("Mailvern");
    expect(document.getElementById(PRINT_ROOT_ID)).toBeNull();
  });
});
