import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Detail, MailView, Summary } from "./api";
import { clearMailCache } from "./mail-cache.svelte";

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
    smartCounts: vi.fn(async () => ({
      flagged: store.messages.filter((m) => m.flagged).length,
      unread: store.messages.filter((m) => !m.seen).length,
    })),
    savedSearches: vi.fn(async () => []),
    messages: vi.fn(async (view: MailView) => {
      let rows = store.messages;
      if (view.kind === "smart" && view.name === "unread") {
        rows = rows.filter((m) => !m.seen);
      }
      return rows.map(toSummary).sort((a, b) => b.date - a.date || b.id - a.id);
    }),
    search: vi.fn(async (q: string) => {
      let rows = store.messages;
      if (/\bis:unread\b/i.test(q)) rows = rows.filter((m) => !m.seen);
      return rows.map(toSummary).sort((a, b) => b.date - a.date || b.id - a.id);
    }),
    searchServer: vi.fn(async () => []),
    message: vi.fn(async (id: number) => {
      const hit = store.messages.find((m) => m.id === id);
      if (!hit) throw new Error(`missing ${id}`);
      return { ...hit, ids: [...hit.ids] };
    }),
    cachedMessage: vi.fn(async () => null),
    thread: vi.fn(async (id: number) => {
      const hit = store.messages.find((m) => m.id === id);
      return hit ? [toSummary(hit)] : [];
    }),
    setSeen: vi.fn(async (ids: number[], seen: boolean) => {
      for (const m of store.messages) if (ids.includes(m.id)) m.seen = seen;
    }),
    setFlagged: vi.fn(async (ids: number[], flagged: boolean) => {
      for (const m of store.messages) if (ids.includes(m.id)) m.flagged = flagged;
    }),
    markRead: vi.fn(async () => {
      for (const m of store.messages) m.seen = true;
    }),
    archive: vi.fn(async (ids: number[]) => {
      store.messages = store.messages.filter((m) => !ids.includes(m.id));
    }),
  };
  return { mockStore: store, mockApi: api };
});

vi.mock("./api", () => ({ api: mockApi }));

import {
  archiveSelected,
  commitPending,
  loadList,
  markAllRead,
  openMessage,
  setQuery,
  setView,
  toggleFlag,
  toggleSeen,
  ui,
  undoToast,
} from "./state.svelte";

function makeMsg(id: number, overrides: Partial<Detail> = {}): Detail {
  return {
    id,
    accountId: 1,
    folderId: 10,
    fromName: `Sender ${id}`,
    fromAddr: `s${id}@example.com`,
    subject: `Subject ${id}`,
    snippet: `Snippet ${id}`,
    date: 1700000000 + id * 10,
    seen: false,
    flagged: false,
    hasAttachments: false,
    threadId: `t-${id}`,
    count: 1,
    ids: [id],
    snoozedUntil: null,
    to: [{ name: "Me", email: "me@example.com" }],
    cc: [],
    bcc: [],
    replyTo: [],
    messageId: `<m-${id}@example.com>`,
    inReplyTo: null,
    references: null,
    html: `<p>Body ${id}</p>`,
    text: `Body ${id}`,
    attachments: [],
    listId: null,
    ...overrides,
  };
}

describe("Unread view retention", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    clearMailCache();
    mockStore.messages = [makeMsg(1), makeMsg(2), makeMsg(3)];
    ui.accounts = [];
    ui.folders = [];
    ui.threaded = true;
    ui.query = "";
    ui.ai = null;
  });

  it("keeps clicked emails visible (unbolded) in Unread until navigating away", async () => {
    setView({ kind: "smart", name: "unread" });
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([3, 2, 1]);

    // Click message 2: marks it seen in backend, stays in list as seen (not bold) even after refresh.
    await openMessage(2);
    expect(mockApi.setSeen).toHaveBeenCalledWith([2], true);
    expect(ui.list.find((m) => m.id === 2)?.seen).toBe(true);

    // Simulate backend Event::Changed triggering loadList(true).
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([3, 2, 1]);
    expect(ui.list.find((m) => m.id === 2)?.seen).toBe(true);
    expect(ui.list.find((m) => m.id === 3)?.seen).toBe(false);
    expect(ui.selectedId).toBe(2);

    // Click message 3 as well: both 2 and 3 remain in the Unread list, unbolded.
    await openMessage(3);
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([3, 2, 1]);
    expect(ui.list.find((m) => m.id === 3)?.seen).toBe(true);
    expect(ui.list.find((m) => m.id === 2)?.seen).toBe(true);
    expect(ui.list.find((m) => m.id === 1)?.seen).toBe(false);

    // Navigating away and returning clears the kept rows.
    setView({ kind: "unified", role: "inbox" });
    await loadList(true);
    setView({ kind: "smart", name: "unread" });
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([1]);
  });

  it("preserves flag toggles and supports marking back as unread on kept rows", async () => {
    setView({ kind: "smart", name: "unread" });
    await loadList(true);

    await openMessage(2);
    toggleFlag();
    await loadList(true);
    expect(ui.list.find((m) => m.id === 2)?.flagged).toBe(true);
    expect(ui.list.find((m) => m.id === 2)?.seen).toBe(true);

    // Mark back as unread.
    toggleSeen();
    await loadList(true);
    expect(ui.list.find((m) => m.id === 2)?.seen).toBe(false);
  });

  it("handles archive + undo and commit for kept rows", async () => {
    setView({ kind: "smart", name: "unread" });
    await loadList(true);

    await openMessage(2);
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([3, 2, 1]);

    // Archive 2: hidden during undo window, even across refreshes.
    archiveSelected();
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([3, 1]);

    // Undo restores 2 and keeps it across refreshes.
    undoToast();
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([3, 2, 1]);

    // Archive again and commit: permanently gone.
    await openMessage(2);
    archiveSelected();
    commitPending();
    await vi.waitFor(() => expect(mockApi.archive).toHaveBeenCalled());
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([3, 1]);
  });

  it("clears kept rows on Mark All as Read", async () => {
    setView({ kind: "smart", name: "unread" });
    await loadList(true);

    await openMessage(2);
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([3, 2, 1]);

    await markAllRead({ kind: "smart", name: "unread" });
    expect(ui.list).toEqual([]);
  });

  it("replaces a kept thread row when a new unread reply arrives in the same thread", async () => {
    setView({ kind: "smart", name: "unread" });
    await loadList(true);

    await openMessage(2);
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([3, 2, 1]);

    // A new unread reply arrives in thread t-2.
    mockStore.messages.push(makeMsg(4, { threadId: "t-2", date: 1700000100 }));
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([4, 3, 1]);
    expect(ui.list.find((m) => m.id === 4)?.seen).toBe(false);
    expect(ui.selectedId).toBe(4);
  });

  it("keeps clicked emails visible in is:unread search until query changes", async () => {
    setView({ kind: "unified", role: "inbox" });
    setQuery("is:unread");
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([3, 2, 1]);

    await openMessage(2);
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([3, 2, 1]);
    expect(ui.list.find((m) => m.id === 2)?.seen).toBe(true);

    setQuery("");
    await loadList(true);
    expect(ui.list.map((m) => m.id)).toEqual([3, 2, 1]);
  });
});
