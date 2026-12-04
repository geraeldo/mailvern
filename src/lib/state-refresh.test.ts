import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Detail, MailView, Summary } from "./api";
import { clearMailCache, readerPool } from "./mail-cache.svelte";

const { mockStore, mockApi } = vi.hoisted(() => {
  const store = {
    messages: [] as Detail[],
  };
  const toSummary = (d: Detail): Summary => ({
    id: d.id,
    accountId: d.accountId,
    folderId: d.folderId,
    fromName: d.fromName,
    fromAddr: d.fromAddr,
    subject: d.subject,
    snippet: d.snippet,
    date: d.date,
    seen: d.seen,
    flagged: d.flagged,
    hasAttachments: d.hasAttachments,
    threadId: d.threadId,
    count: d.count,
    ids: [...d.ids],
    snoozedUntil: d.snoozedUntil,
  });
  const api = {
    folders: vi.fn(async () => []),
    smartCounts: vi.fn(async () => ({ flagged: 0, unread: 0 })),
    savedSearches: vi.fn(async () => []),
    messages: vi.fn(async (view: MailView) => {
      let rows = store.messages;
      if (view.kind === "folder") rows = rows.filter((m) => m.folderId === view.folderId);
      return rows.map(toSummary).sort((a, b) => b.date - a.date || b.id - a.id);
    }),
    search: vi.fn(async () => []),
    searchServer: vi.fn(async () => []),
    message: vi.fn(async (id: number) => {
      const hit = store.messages.find((m) => m.id === id);
      if (!hit) throw new Error(`missing ${id}`);
      return { ...hit, ids: [...hit.ids] };
    }),
    cachedMessage: vi.fn(async () => null),
    thread: vi.fn(async (id: number) => {
      const hit = store.messages.find((m) => m.id === id);
      if (!hit) throw new Error("Query returned no rows");
      if (!hit.threadId) return [toSummary(hit)];
      return store.messages
        .filter((m) => m.accountId === hit.accountId && m.threadId === hit.threadId)
        .sort((a, b) => a.date - b.date || a.id - b.id)
        .map(toSummary);
    }),
    setSeen: vi.fn(async () => {}),
    setFlagged: vi.fn(async () => {}),
    markRead: vi.fn(async () => {}),
    archive: vi.fn(async () => {}),
  };
  return { mockStore: store, mockApi: api };
});

vi.mock("./api", () => ({ api: mockApi }));

import { loadList, openMessage, refreshThread, setView, ui } from "./state.svelte";

function makeMsg(id: number, overrides: Partial<Detail> = {}): Detail {
  return {
    id,
    accountId: 1,
    folderId: 2,
    fromName: "Skuling Dev Team",
    fromAddr: "dev@skuling.id",
    subject: `Message ${id}`,
    snippet: `Snippet ${id}`,
    date: 1_700_000_000 + id,
    seen: true,
    flagged: false,
    hasAttachments: false,
    threadId: "t1",
    count: 1,
    ids: [id],
    snoozedUntil: null,
    to: [{ name: "Support", email: "help@xendit.co" }],
    cc: [],
    bcc: [],
    replyTo: [],
    messageId: `<m${id}@example.com>`,
    inReplyTo: null,
    references: null,
    html: `<p>Body ${id}</p>`,
    text: `Body ${id}`,
    attachments: [],
    listId: null,
    ...overrides,
  };
}

beforeEach(async () => {
  clearMailCache();
  mockStore.messages = [];
  ui.accounts = [];
  ui.folders = [
    { id: 1, accountId: 1, name: "Inbox", path: "INBOX", role: "inbox", unread: 0, position: 0 },
    { id: 2, accountId: 1, name: "Drafts", path: "Drafts", role: "drafts", unread: 0, position: 1 },
  ];
  ui.threaded = true;
  await setView({ kind: "folder", folderId: 2 });
  vi.clearAllMocks();
});

describe("refreshThread after draft send or update", () => {
  it("clears the reader pane when the open draft is sent and deleted", async () => {
    mockStore.messages = [
      makeMsg(10, { folderId: 1, threadId: "t1" }),
      makeMsg(11, { folderId: 2, threadId: "t1" }),
    ];
    await loadList(true);
    await openMessage(11);
    expect(ui.selectedId).toBe(11);
    expect(ui.detail?.id).toBe(11);
    expect(ui.thread.map((m) => m.id)).toEqual([10, 11]);
    expect(readerPool.panes.some((p) => p.id === 11)).toBe(true);

    // Sending the draft deletes row 11 from SQLite and refreshes Drafts.
    mockStore.messages = [makeMsg(10, { folderId: 1, threadId: "t1" })];
    await loadList(true);
    await refreshThread();

    expect(ui.list).toEqual([]);
    expect(ui.selectedId).toBeNull();
    expect(ui.detail).toBeNull();
    expect(ui.thread).toEqual([]);
    expect(readerPool.panes.some((p) => p.id === 11)).toBe(false);
  });

  it("opens the replacement row when a draft is re-saved with a new id", async () => {
    mockStore.messages = [makeMsg(20, { folderId: 2, threadId: "t2", text: "v1", html: "<p>v1</p>" })];
    await loadList(true);
    await openMessage(20);
    expect(ui.detail?.id).toBe(20);

    // Draft re-saved on IMAP gets a new SQLite row id in the same thread.
    mockStore.messages = [makeMsg(21, { folderId: 2, threadId: "t2", text: "v2", html: "<p>v2</p>" })];
    await loadList(true);
    expect(ui.selectedId).toBe(21);
    await refreshThread();

    expect(ui.selectedId).toBe(21);
    expect(ui.detail?.id).toBe(21);
    expect(ui.detail?.text).toBe("v2");
    expect(readerPool.panes.some((p) => p.id === 20)).toBe(false);
  });

  it("removes a sent draft from an open Inbox thread without closing the thread", async () => {
    await setView({ kind: "folder", folderId: 1 });
    mockStore.messages = [
      makeMsg(30, { folderId: 1, threadId: "t3" }),
      makeMsg(31, { folderId: 2, threadId: "t3" }),
    ];
    await loadList(true);
    await openMessage(30);
    expect(ui.thread.map((m) => m.id)).toEqual([30, 31]);

    // Draft 31 is sent and deleted while Inbox message 30 remains open.
    mockStore.messages = [makeMsg(30, { folderId: 1, threadId: "t3" })];
    await refreshThread();

    expect(ui.selectedId).toBe(30);
    expect(ui.detail?.id).toBe(30);
    expect(ui.thread.map((m) => m.id)).toEqual([30]);
    expect(readerPool.panes.find((p) => p.id === 30)?.thread.map((m) => m.id)).toEqual([30]);
  });
});
