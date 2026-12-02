import { afterEach, describe, expect, it, vi } from "vitest";
import { api, type Detail } from "../api";
import { buildPrompt, clean, prepare } from "./rephrase";

describe("rephrase prepare & clean", () => {
  const png = "data:image/png;base64,iVBORw0KGgo=";

  it("extracts safe inline images and restores them in text nodes", () => {
    const prep = prepare(`<div>Hi <img src="${png}" alt="pic" width="200" onclick="alert(1)"><img src="https://tracker.test/p.gif"></div>`);
    expect(prep.images).toHaveLength(1);
    expect(prep.html).toContain("[[image 1]]");
    expect(prep.html).not.toContain("tracker.test");

    const cleaned = clean(`<div>Hello [[image 1]]!</div>`, prep.images);
    expect(cleaned).toContain(`<img src="${png}" width="200" style="max-width:100%;height:auto" alt="pic">`);
    expect(cleaned).not.toContain("onclick");
  });

  it("never interpolates image placeholders inside HTML attributes (blocks attribute breakout XSS)", () => {
    const prep = prepare(`<div><img src="${png}" alt="x"></div>`);
    const malicious = `<div><a href="https://example.com/[[image 1]]">click</a></div>`;
    const cleaned = clean(malicious, prep.images);
    expect(cleaned).toBe(`<div><a href="https://example.com/[[image 1]]">click</a></div>`);
    expect(cleaned).not.toContain("<img");
  });

  it("strips dangerous tags and javascript: links from model output", () => {
    const out = clean(`<script>alert(1)</script><a href="javascript:alert(2)">x</a><b>ok</b>`, []);
    expect(out).toBe("<a>x</a><b>ok</b>");
  });
});

describe("rephrase buildPrompt with thread & attachments", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  const makeDetail = (overrides: Partial<Detail> = {}): Detail => ({
    id: 10,
    accountId: 1,
    folderId: 1,
    threadId: "t1",
    subject: "Invoice Q4",
    fromName: "Alice",
    fromAddr: "alice@example.com",
    date: 1_700_000_000,
    seen: true,
    flagged: false,
    hasAttachments: true,
    count: 1,
    ids: [10],
    snoozedUntil: null,
    snippet: "Please see attached",
    to: [{ name: "Me", email: "me@example.com" }],
    cc: [],
    bcc: [],
    replyTo: [],
    messageId: "<m10@example.com>",
    inReplyTo: null,
    references: null,
    html: null,
    text: "Please check the attached invoice.",
    attachments: [
      { index: 0, filename: "invoice.pdf", mime: "application/pdf", size: 2048 },
      { index: 1, filename: "receipt.png", mime: "image/png", size: 4096 },
    ],
    listId: null,
    ...overrides,
  });

  it("includes draft attachments, thread messages, thread attachments, and vision images", async () => {
    const source = makeDetail();
    vi.spyOn(api, "thread").mockResolvedValue([source]);
    vi.spyOn(api, "fileContent").mockResolvedValue({
      kind: "text",
      filename: "notes.txt",
      mime: "application/octet-stream",
      format: "text",
      text: "Draft attachment notes",
      totalChars: 22,
      offset: 0,
      parts: null,
    });
    vi.spyOn(api, "attachmentContent").mockImplementation(async (_id, index) => {
      if (index === 0) {
        return {
          kind: "text",
          filename: "invoice.pdf",
          mime: "application/pdf",
          format: "pdf",
          text: "Total due: $500",
          totalChars: 15,
          offset: 0,
          parts: 1,
        };
      }
      return {
        kind: "image",
        filename: "receipt.png",
        mime: "image/png",
        data: "iVBORw0KGgo=",
        size: 4096,
      };
    });

    const out = await buildPrompt(
      "<div>Thanks, looks good!</div>",
      "Make formal",
      {
        subject: "Re: Invoice Q4",
        from: "Me <me@example.com>",
        to: ["Alice <alice@example.com>"],
        cc: [],
        source,
        attachments: [{ path: "/tmp/notes.txt", name: "notes.txt", size: 120 }],
      },
      { vision: true },
    );

    expect(out.text).toContain("<draft_attachments>");
    expect(out.text).toContain("Draft attachment notes");
    expect(out.text).toContain("<conversation");
    expect(out.text).toContain("Total due: $500");
    expect(out.text).toContain("receipt.png (image, 4 KB — attached as image #1)");
    expect(out.images).toEqual([{ type: "image", data: "iVBORw0KGgo=", mimeType: "image/png" }]);
  });

  it("deduplicates forwarded attachments and omits image payloads when vision is disabled", async () => {
    const source = makeDetail();
    vi.spyOn(api, "thread").mockResolvedValue([source]);
    vi.spyOn(api, "fileContent").mockResolvedValue({
      kind: "text",
      filename: "invoice.pdf",
      mime: "application/octet-stream",
      format: "pdf",
      text: "Total due: $500",
      totalChars: 15,
      offset: 0,
      parts: 1,
    });
    const attSpy = vi.spyOn(api, "attachmentContent").mockResolvedValue({
      kind: "image",
      filename: "receipt.png",
      mime: "image/png",
      data: "iVBORw0KGgo=",
      size: 4096,
    });

    const out = await buildPrompt(
      "<div>FYI</div>",
      "Improve",
      {
        subject: "Fwd: Invoice Q4",
        from: "Me <me@example.com>",
        to: ["Bob <bob@example.com>"],
        cc: [],
        source,
        attachments: [{ path: "/tmp/fwd/invoice.pdf", name: "invoice.pdf", size: 2048 }],
      },
      { vision: false },
    );

    expect(attSpy).toHaveBeenCalledTimes(1);
    expect(attSpy).toHaveBeenCalledWith(10, 1, 0, expect.any(Number));
    expect(out.text).toContain("invoice.pdf (2 KB — also attached to draft)");
    expect(out.text).toContain("receipt.png (image, 4 KB)");
    expect(out.images).toEqual([]);
  });
});
