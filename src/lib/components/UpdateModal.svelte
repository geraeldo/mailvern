<script lang="ts">
  import { onMount } from "svelte";
  import Modal from "./Modal.svelte";
  import Icon from "./Icon.svelte";
  import { commitPending } from "../state.svelte";
  import { updater, loadAppVersion, checkForUpdates, installUpdate } from "../updater.svelte";

  let { onclose }: { onclose: () => void } = $props();

  const busy = $derived(updater.status === "downloading" || updater.status === "installing");
  const downloadPct = $derived(
    updater.total && updater.total > 0 ? Math.min(100, Math.round((updater.downloaded / updater.total) * 100)) : null,
  );

  onMount(() => {
    loadAppVersion();
  });

  function formatBytes(bytes: number): string {
    if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }

  function safeClose() {
    if (!busy) onclose();
  }
</script>

<Modal label="Software update" onclose={safeClose} small>
  <div class="body">
    <div
      class="badge"
      class:accent={updater.status === "checking" || updater.status === "available" || updater.status === "downloading" || updater.status === "installing"}
      class:success={updater.status === "upToDate" || updater.status === "idle"}
      class:danger={updater.status === "error"}>
      {#if updater.status === "checking" || updater.status === "installing"}
        <span class="spin"><Icon name="refresh" size={18} /></span>
      {:else if updater.status === "available" || updater.status === "downloading"}
        <Icon name="download" size={18} />
      {:else if updater.status === "error"}
        <Icon name="alert" size={18} />
      {:else}
        <Icon name="check" size={18} />
      {/if}
    </div>

    <div class="copy">
      <h3>
        {#if updater.status === "checking"}
          Checking for updates…
        {:else if updater.status === "available" && updater.version}
          Mailvern {updater.version} is available
        {:else if updater.status === "downloading"}
          Downloading Mailvern {updater.version ?? ""}…
        {:else if updater.status === "installing"}
          Installing update…
        {:else if updater.status === "error"}
          {updater.version ? "Couldn't install update" : "Couldn't check for updates"}
        {:else}
          You're up to date
        {/if}
      </h3>

      <p class="sub">
        {#if updater.status === "checking"}
          {updater.currentVersion ? `Current version: ${updater.currentVersion}` : "Checking GitHub Releases…"}
        {:else if updater.status === "available"}
          {updater.currentVersion
            ? `Version ${updater.currentVersion} → ${updater.version}`
            : "Ready to download and install."}
        {:else if updater.status === "downloading"}
          {#if downloadPct != null && updater.total}
            {downloadPct}% · {formatBytes(updater.downloaded)} of {formatBytes(updater.total)}
          {:else}
            Downloading update…
          {/if}
        {:else if updater.status === "installing"}
          Mailvern will restart automatically.
        {:else if updater.status === "error"}
          {updater.error ?? "Please try again later."}
        {:else}
          {updater.currentVersion
            ? `Mailvern ${updater.currentVersion} is currently the newest version available.`
            : "Mailvern is currently the newest version available."}
        {/if}
      </p>
    </div>

    {#if updater.status === "available" && updater.notes?.trim()}
      <div class="notes scroll">{updater.notes.trim()}</div>
    {/if}

    {#if updater.status === "downloading"}
      <div class="progress" role="progressbar" aria-valuenow={downloadPct ?? undefined} aria-valuemin={0} aria-valuemax={100}>
        {#if downloadPct != null}
          <div class="bar" style:width="{downloadPct}%"></div>
        {:else}
          <div class="bar indeterminate"></div>
        {/if}
      </div>
    {/if}

    <div class="foot">
      {#if updater.status === "available"}
        <button type="button" class="btn sm" onclick={safeClose}>Later</button>
        <button type="button" class="btn primary sm" onclick={() => installUpdate(commitPending)}>Update & restart</button>
      {:else if updater.status === "error"}
        <button type="button" class="btn sm" onclick={safeClose}>Close</button>
        <button type="button" class="btn primary sm" onclick={() => checkForUpdates({ silent: false })}>Try again</button>
      {:else if updater.status === "checking"}
        <button type="button" class="btn sm" onclick={safeClose}>Close</button>
      {:else if !busy}
        <button type="button" class="btn primary sm" onclick={safeClose}>OK</button>
      {/if}
    </div>
  </div>
</Modal>

<style>
  .body {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    gap: 12px;
    padding: 22px 22px 18px;
  }
  .badge {
    width: 40px;
    height: 40px;
    border-radius: 11px;
    display: grid;
    place-items: center;
    background: var(--hover);
    color: var(--text-2);
  }
  .badge.accent {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .badge.success {
    background: rgba(47, 143, 78, 0.12);
    color: var(--success);
  }
  .badge.danger {
    background: var(--danger-soft);
    color: var(--danger);
  }
  .spin {
    display: inline-grid;
    place-items: center;
    animation: spin 0.9s linear infinite;
  }
  .copy {
    display: flex;
    flex-direction: column;
    gap: 4px;
    max-width: 100%;
  }
  h3 {
    margin: 0;
    font-size: 15px;
    font-weight: 650;
    color: var(--text);
  }
  .sub {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.45;
    color: var(--muted);
    overflow-wrap: anywhere;
  }
  .notes {
    width: 100%;
    max-height: 180px;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--side);
    color: var(--text-2);
    font-size: 12.5px;
    line-height: 1.5;
    text-align: left;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    -webkit-user-select: text;
    user-select: text;
  }
  .progress {
    width: 100%;
    height: 6px;
    border-radius: 99px;
    background: var(--line);
    overflow: hidden;
  }
  .bar {
    height: 100%;
    border-radius: 99px;
    background: var(--accent);
    transition: width 0.15s ease-out;
  }
  .bar.indeterminate {
    width: 40%;
    animation: slide 1.1s ease-in-out infinite;
  }
  .foot {
    width: 100%;
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 4px;
  }
  .foot:empty { display: none; }
  @keyframes slide {
    0% { transform: translateX(-100%); }
    100% { transform: translateX(300%); }
  }
</style>
