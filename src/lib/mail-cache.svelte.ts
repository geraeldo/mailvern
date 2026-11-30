import { SvelteMap, SvelteSet } from "svelte/reactivity";
import type { Detail, SecurityWarning, Summary } from "./api";
import { analyzeEmailHtml, frameDoc, wrapFrameDoc, type AnalyzedEmailHtml } from "./html";

/** Max parsed message bodies kept in memory. */
const MAX_DETAILS = 40;
/** Soft byte budget for cached HTML/text bodies (20 MB). */
const MAX_DETAIL_BYTES = 20 * 1024 * 1024;
/** Max conversation thread lists kept in memory. */
const MAX_THREADS = 80;
/** Max rendered reader panes kept mounted (hidden) so switching back is instant. */
const MAX_PANES = 4;
/** Max prepared iframe srcdoc strings cached. */
const MAX_DOCS = 30;
/** Soft byte budget for cached prepared srcdoc strings (16 MB). */
const MAX_DOC_BYTES = 16 * 1024 * 1024;
/** Max single-pass DOMParser analysis results kept in memory. */
const MAX_ANALYZED = 40;
/** Max remembered iframe heights. */
const MAX_HEIGHTS = 120;
/** Max remote image URLs tracked as preloaded (trusted senders only). */
const MAX_PRELOADED_URLS = 400;
/** Rolling buffer of preloaded Image elements to keep decoded bitmaps warm in WebKit MemoryCache. */
const MAX_WARM_IMAGES = 20;

export type ReaderPane = {
  id: number;
  detail: Detail;
  thread: Summary[];
  expandIds: number[];
  scrollTop: number;
  lastUsed: number;
};

let paneTick = 0;

/** Reactive message body cache, keyed by message id. */
const details = new SvelteMap<number, Detail>();
const detailSizes = new Map<number, number>();
let detailBytes = 0;

/** Thread summaries cache, keyed by anchor message id. */
const threads = new Map<number, Summary[]>();

/** Messages where the user clicked "Show once" for remote images. */
const shownImages = new SvelteSet<number>();

/** Prepared srcdoc strings, keyed by `${id}:${allowRemote ? 1 : 0}:${plain ? 1 : 0}:${stripTrackers ? 1 : 0}`. */
const docs = new Map<string, string>();
const docSizes = new Map<string, number>();
let docBytes = 0;

/** Single-pass DOMParser analysis cache, keyed by `${id}:${stripTrackers ? 1 : 0}:${plain ? 1 : 0}`. */
const analyzed = new Map<string, AnalyzedEmailHtml>();

/** Last measured iframe height per message id. */
const heights = new Map<number, number>();

/** Remote image URLs already preloaded into WebKit cache (trusted senders only). */
const preloadedUrls = new Set<string>();
const warmImages: HTMLImageElement[] = [];

/** Keep-alive pool of recently opened reader panes (oldest first, most recent last). */
export const readerPool = $state<{ panes: ReaderPane[] }>({ panes: [] });

function byteSize(d: Detail): number {
  return (d.html?.length ?? 0) + (d.text?.length ?? 0);
}

function touchMap<K, V>(map: Map<K, V>, key: K, value: V) {
  map.delete(key);
  map.set(key, value);
}

function pinnedMessageIds(): Set<number> {
  const pinned = new Set<number>();
  for (const p of readerPool.panes) {
    pinned.add(p.id);
    for (const m of p.thread) pinned.add(m.id);
  }
  return pinned;
}

function evictDetails() {
  if (details.size <= MAX_DETAILS && detailBytes <= MAX_DETAIL_BYTES) return;
  const pinned = pinnedMessageIds();
  for (const id of details.keys()) {
    if (details.size <= MAX_DETAILS && detailBytes <= MAX_DETAIL_BYTES) break;
    if (pinned.has(id)) continue;
    details.delete(id);
    detailBytes -= detailSizes.get(id) ?? 0;
    detailSizes.delete(id);
    evictDocsFor(id);
  }
}

function evictDocsFor(id: number) {
  const prefix = `${id}:`;
  for (const k of docs.keys()) {
    if (k.startsWith(prefix)) {
      docs.delete(k);
      docBytes = Math.max(0, docBytes - (docSizes.get(k) ?? 0));
      docSizes.delete(k);
    }
  }
  for (const k of analyzed.keys()) {
    if (k.startsWith(prefix)) analyzed.delete(k);
  }
}

/** Reactive read of a cached message detail. */
export function getCachedDetail(id: number): Detail | undefined {
  return details.get(id);
}

/** Non-reactive check + LRU touch for opening a message. */
export function peekCachedDetail(id: number): Detail | undefined {
  const d = details.get(id);
  if (d) {
    details.delete(id);
    details.set(id, d);
  }
  return d;
}

/** Stores a message detail in the bounded LRU cache. */
export function putDetail(d: Detail) {
  const prevSize = detailSizes.get(d.id) ?? 0;
  const nextSize = byteSize(d);
  detailBytes = Math.max(0, detailBytes - prevSize) + nextSize;
  detailSizes.set(d.id, nextSize);
  details.delete(d.id);
  details.set(d.id, d);
  // Invalidate prepared docs if this message was re-fetched (e.g. edited draft).
  evictDocsFor(d.id);
  evictDetails();
}

export function getCachedThread(id: number): Summary[] | undefined {
  const t = threads.get(id);
  if (t) touchMap(threads, id, t);
  return t;
}

export function putThread(id: number, thread: Summary[]) {
  touchMap(threads, id, thread);
  while (threads.size > MAX_THREADS) {
    const oldest = threads.keys().next().value;
    if (oldest === undefined) break;
    threads.delete(oldest);
  }
}

/** Returns a map of cached details for the given message ids (used by copyThread). */
export function cachedDetailsFor(ids: number[]): Record<number, Detail> {
  const out: Record<number, Detail> = {};
  for (const id of ids) {
    const d = details.get(id);
    if (d) out[id] = d;
  }
  return out;
}

/**
 * Adds or updates a conversation pane in the keep-alive DOM pool.
 * Existing panes keep their array slot so Svelte never moves their DOM nodes
 * (moving an <iframe> in WebKit destroys and reloads its browsing context).
 */
export function upsertReaderPane(id: number, detail: Detail, thread: Summary[], expandIds: number[]): ReaderPane {
  const existing = readerPool.panes.find((p) => p.id === id);
  if (existing) {
    existing.detail = detail;
    existing.thread = thread;
    existing.lastUsed = ++paneTick;
    // Preserve any newly-added expandIds without collapsing what the user opened.
    if (expandIds.length) {
      const merged = new Set([...existing.expandIds, ...expandIds]);
      existing.expandIds = [...merged];
    }
    return existing;
  }
  while (readerPool.panes.length >= MAX_PANES) {
    let oldestIdx = 0;
    for (let i = 1; i < readerPool.panes.length; i++) {
      if (readerPool.panes[i].lastUsed < readerPool.panes[oldestIdx].lastUsed) oldestIdx = i;
    }
    readerPool.panes.splice(oldestIdx, 1);
  }
  const pane: ReaderPane = { id, detail, thread, expandIds, scrollTop: 0, lastUsed: ++paneTick };
  readerPool.panes.push(pane);
  evictDetails();
  return pane;
}

/** Updates a pane's thread list in-place if it is currently in the keep-alive pool. */
export function updatePaneThread(id: number, thread: Summary[]) {
  const pane = readerPool.panes.find((p) => p.id === id);
  if (pane) pane.thread = thread;
}

/** Whether the user clicked "Show once" for this message's remote images. */
export function hasShownImages(id: number): boolean {
  return shownImages.has(id);
}

export function markShownImages(id: number) {
  shownImages.add(id);
}

function getAnalyzed(cacheKey: number, html: string, stripTrackers: boolean, plain: boolean): AnalyzedEmailHtml {
  const key = `${cacheKey}:${stripTrackers ? 1 : 0}:${plain ? 1 : 0}`;
  const hit = analyzed.get(key);
  if (hit !== undefined) {
    touchMap(analyzed, key, hit);
    return hit;
  }
  const res = analyzeEmailHtml(html, stripTrackers, !plain);
  touchMap(analyzed, key, res);
  while (analyzed.size > MAX_ANALYZED) {
    const oldest = analyzed.keys().next().value;
    if (oldest === undefined) break;
    analyzed.delete(oldest);
  }
  return res;
}

/** Single-pass cached phishing warnings (reuses the same DOMParser pass as `cachedFrameDoc`). */
export function cachedPhishingWarnings(
  cacheKey: number | undefined,
  html: string | null | undefined,
  stripTrackers = false,
): SecurityWarning[] {
  if (!html) return [];
  if (cacheKey == null) return analyzeEmailHtml(html, stripTrackers, true).warnings;
  return getAnalyzed(cacheKey, html, stripTrackers, false).warnings;
}

/** Single-pass cached remote image URLs (reuses the same DOMParser pass as `cachedFrameDoc`). */
export function cachedRemoteImageUrls(
  cacheKey: number | undefined,
  html: string | null | undefined,
  stripTrackers = false,
): string[] {
  if (!html) return [];
  if (cacheKey == null) return analyzeEmailHtml(html, stripTrackers, false).remoteImageUrls;
  return getAnalyzed(cacheKey, html, stripTrackers, false).remoteImageUrls;
}

/** Cached `frameDoc` builder to avoid repeated DOMParser passes on the same message. */
export function cachedFrameDoc(
  cacheKey: number | undefined,
  html: string,
  allowRemote: boolean,
  plain: boolean,
  stripTrackers = false,
): string {
  if (cacheKey == null) return frameDoc(html, allowRemote, plain, stripTrackers);
  const key = `${cacheKey}:${allowRemote ? 1 : 0}:${plain ? 1 : 0}:${stripTrackers ? 1 : 0}`;
  const hit = docs.get(key);
  if (hit !== undefined) {
    touchMap(docs, key, hit);
    return hit;
  }
  const { preparedBody } = getAnalyzed(cacheKey, html, stripTrackers, plain);
  const built = wrapFrameDoc(preparedBody, allowRemote, plain);
  const prevSize = docSizes.get(key) ?? 0;
  docBytes = Math.max(0, docBytes - prevSize) + built.length;
  docSizes.set(key, built.length);
  touchMap(docs, key, built);
  while (docs.size > MAX_DOCS || (docBytes > MAX_DOC_BYTES && docs.size > 1)) {
    const oldest = docs.keys().next().value;
    if (oldest === undefined) break;
    docs.delete(oldest);
    docBytes = Math.max(0, docBytes - (docSizes.get(oldest) ?? 0));
    docSizes.delete(oldest);
  }
  return built;
}

export function getCachedFrameHeight(cacheKey: number | undefined): number | undefined {
  if (cacheKey == null) return undefined;
  return heights.get(cacheKey);
}

export function setCachedFrameHeight(cacheKey: number | undefined, px: number) {
  if (cacheKey == null || px <= 0) return;
  touchMap(heights, cacheKey, px);
  while (heights.size > MAX_HEIGHTS) {
    const oldest = heights.keys().next().value;
    if (oldest === undefined) break;
    heights.delete(oldest);
  }
}

/**
 * Preloads remote image URLs into the webview's HTTP/memory cache.
 * Caller MUST ensure the sender is explicitly trusted (never call for untrusted senders).
 */
export function preloadRemoteImages(urls: string[]) {
  if (typeof Image === "undefined" || !urls.length) return;
  for (const url of urls) {
    if (preloadedUrls.has(url)) continue;
    preloadedUrls.add(url);
    while (preloadedUrls.size > MAX_PRELOADED_URLS) {
      const oldest = preloadedUrls.values().next().value;
      if (oldest === undefined) break;
      preloadedUrls.delete(oldest);
    }
    const img = new Image();
    img.referrerPolicy = "no-referrer";
    img.decoding = "async";
    img.onerror = () => {
      preloadedUrls.delete(url);
    };
    img.src = url;
    warmImages.push(img);
    while (warmImages.length > MAX_WARM_IMAGES) warmImages.shift();
  }
}

// ---------- cache coherence ----------

export function updateCachedSeen(ids: number[], seen: boolean) {
  const set = new Set(ids);
  for (const id of set) {
    const d = details.get(id);
    if (d && d.seen !== seen) details.set(id, { ...d, seen });
  }
  for (const [k, list] of threads) {
    if (list.some((m) => set.has(m.id) && m.seen !== seen)) {
      threads.set(
        k,
        list.map((m) => (set.has(m.id) ? { ...m, seen } : m)),
      );
    }
  }
  for (const p of readerPool.panes) {
    if (set.has(p.detail.id) && p.detail.seen !== seen) p.detail = { ...p.detail, seen };
    if (p.thread.some((m) => set.has(m.id) && m.seen !== seen)) {
      p.thread = p.thread.map((m) => (set.has(m.id) ? { ...m, seen } : m));
    }
  }
}

export function updateCachedFlagged(ids: number[], flagged: boolean) {
  const set = new Set(ids);
  for (const id of set) {
    const d = details.get(id);
    if (d && d.flagged !== flagged) details.set(id, { ...d, flagged });
  }
  for (const [k, list] of threads) {
    if (list.some((m) => set.has(m.id) && m.flagged !== flagged)) {
      threads.set(
        k,
        list.map((m) => (set.has(m.id) ? { ...m, flagged } : m)),
      );
    }
  }
  for (const p of readerPool.panes) {
    if (set.has(p.detail.id) && p.detail.flagged !== flagged) p.detail = { ...p.detail, flagged };
    if (p.thread.some((m) => set.has(m.id) && m.flagged !== flagged)) {
      p.thread = p.thread.map((m) => (set.has(m.id) ? { ...m, flagged } : m));
    }
  }
}

export function markCachedFolderRead(inView: (folderId: number) => boolean) {
  for (const [id, d] of details) {
    if (inView(d.folderId) && !d.seen) details.set(id, { ...d, seen: true });
  }
  for (const [k, list] of threads) {
    if (list.some((m) => inView(m.folderId) && !m.seen)) {
      threads.set(
        k,
        list.map((m) => (inView(m.folderId) ? { ...m, seen: true } : m)),
      );
    }
  }
  for (const p of readerPool.panes) {
    if (inView(p.detail.folderId) && !p.detail.seen) p.detail = { ...p.detail, seen: true };
    if (p.thread.some((m) => inView(m.folderId) && !m.seen)) {
      p.thread = p.thread.map((m) => (inView(m.folderId) ? { ...m, seen: true } : m));
    }
  }
}

/** Removes deleted/moved messages from the caches and keep-alive pool. */
export function evictMessages(ids: number[]) {
  if (!ids.length) return;
  const set = new Set(ids);
  for (const id of set) {
    if (details.delete(id)) {
      detailBytes = Math.max(0, detailBytes - (detailSizes.get(id) ?? 0));
      detailSizes.delete(id);
    }
    threads.delete(id);
    shownImages.delete(id);
    heights.delete(id);
    evictDocsFor(id);
  }
  // Remove any thread cache entry referencing a removed message so it refreshes cleanly.
  for (const [k, list] of threads) {
    if (list.some((m) => set.has(m.id))) threads.delete(k);
  }
  readerPool.panes = readerPool.panes.filter((p) => !set.has(p.id) && !p.thread.some((m) => set.has(m.id)));
}

/** Drops hidden keep-alive reader panes and warm decoded images when the window is hidden. */
export function pruneBackgroundCaches(activeId: number | null) {
  readerPool.panes = activeId != null ? readerPool.panes.filter((p) => p.id === activeId) : [];
  warmImages.length = 0;
  preloadedUrls.clear();
  evictDetails();
}

/** Clears every cache (e.g. when an account is removed or in tests). */
export function clearMailCache() {
  details.clear();
  detailSizes.clear();
  detailBytes = 0;
  threads.clear();
  shownImages.clear();
  docs.clear();
  docSizes.clear();
  docBytes = 0;
  analyzed.clear();
  heights.clear();
  preloadedUrls.clear();
  warmImages.length = 0;
  readerPool.panes = [];
}

/** Test-only / diagnostic snapshot of cache sizes. */
export function cacheStats() {
  return {
    details: details.size,
    detailBytes,
    threads: threads.size,
    panes: readerPool.panes.length,
    docs: docs.size,
    docBytes,
    analyzed: analyzed.size,
    heights: heights.size,
  };
}
