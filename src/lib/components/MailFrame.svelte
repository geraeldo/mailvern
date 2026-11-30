<script lang="ts">
  import { untrack } from "svelte";
  import { cachedFrameDoc, getCachedFrameHeight, setCachedFrameHeight } from "../mail-cache.svelte";

  let {
    html,
    allowRemote,
    plain = false,
    stripTrackers = false,
    cacheKey,
    active = true,
  }: { html: string; allowRemote: boolean; plain?: boolean; stripTrackers?: boolean; cacheKey?: number; active?: boolean } = $props();
  let frame: HTMLIFrameElement;
  let h = $state(untrack(() => getCachedFrameHeight(cacheKey) ?? 40));
  let ro: ResizeObserver | undefined;
  let watched: HTMLElement | null = null;

  const doc = $derived(cachedFrameDoc(cacheKey, html, allowRemote, plain, stripTrackers));

  // Starts sizing the frame to the current document's body once it has been parsed. Returns false
  // while the frame still shows the previous document (or the initial blank one).
  function track(): boolean {
    const d = frame?.contentDocument;
    const body = d && d.URL === "about:srcdoc" && d.readyState !== "loading" ? d.body : null;
    if (!body || body === watched) return false;
    watched = body;
    ro?.disconnect();
    // Measure the body, not the document: the document is at least as tall as the frame.
    // A body detached by the next document reads as 0 tall, so it no longer counts.
    ro = new ResizeObserver(() => {
      if (!body.isConnected || frame?.contentDocument !== d) return;
      const px = Math.max(body.getBoundingClientRect().height, body.scrollHeight);
      // A body being torn down or hidden via display:none reads as 0 tall; keep the old height until then.
      if (px > 0) {
        const next = Math.max(24, Math.ceil(px));
        h = next;
        setCachedFrameHeight(cacheKey, next);
      }
    });
    ro.observe(body);
    // No listeners go on `d`: WebKit runs none in a frame sandboxed without scripts. Links reach
    // the browser through the app's navigation hook, and the native menu is trimmed natively.
    return true;
  }

  // Each new document (on opening a message, or after allowing images) is measured as soon as it is
  // parsed, so it never sits cut off while images load. The load event can't be relied on: it waits
  // for every remote image, and one that stalls holds it forever. Skips polling while hidden in the
  // keep-alive pool and backs off exponentially (10 -> 20 -> 40 -> 80ms) to avoid busy timers.
  $effect(() => {
    void doc;
    if (!active) return;
    let timer = 0;
    let tries = 0;
    const tick = () => {
      if (!track() && ++tries < 80) {
        const delay = Math.min(80, 10 * (1 << Math.min(3, tries - 1)));
        timer = window.setTimeout(tick, delay);
      }
    };
    tick();
    return () => clearTimeout(timer);
  });

  $effect(() => () => ro?.disconnect());
</script>

<iframe
  bind:this={frame}
  title="Message"
  class:plain
  sandbox="allow-same-origin"
  srcdoc={doc}
  onload={track}
  style:height="{h}px"></iframe>

<style>
  iframe {
    display: block;
    width: 100%;
    border: 0;
    background: #fff;
  }
  iframe.plain {
    background: transparent;
  }
</style>
