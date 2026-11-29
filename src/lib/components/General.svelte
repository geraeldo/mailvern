<script lang="ts">
  import { onMount } from "svelte";
  import { ui, commitPending, setUndoSend, setThreaded, setSenderIcons, setRemoteImages, setAutoTrustSent, trustSender, untrustSender, type RemoteImagesMode } from "../state.svelte";
  import { THEME_MODES, theme, setThemeMode } from "../theme.svelte";
  import { updater, loadAppVersion, checkForUpdates, installUpdate } from "../updater.svelte";
  import Select from "./Select.svelte";
  import Switch from "./Switch.svelte";
  import Icon from "./Icon.svelte";

  onMount(() => {
    loadAppVersion();
  });

  const downloadPct = $derived(
    updater.total && updater.total > 0 ? Math.min(100, Math.round((updater.downloaded / updater.total) * 100)) : null,
  );

  const UNDO = [0, 5, 10, 20, 30];
  const REMOTE_MODES: { value: RemoteImagesMode; label: string }[] = [
    { value: "ask", label: "Ask before loading" },
    { value: "strip_trackers", label: "Block trackers only" },
    { value: "always", label: "Always load" },
  ];

  let newTrust = $state("");
  let trustError = $state("");

  async function addTrusted(e: SubmitEvent) {
    e.preventDefault();
    const raw = newTrust.trim();
    if (!raw) return;
    const res = await trustSender(raw);
    if (res.ok) {
      newTrust = "";
      trustError = "";
    } else if (res.reason === "shared_provider") {
      trustError = `${res.domain} is a shared email provider — trust a specific email address instead.`;
    } else {
      trustError = "Enter a valid email address or domain (e.g. alice@example.com or @github.com).";
    }
  }
</script>

<div class="group">
  <div class="gname">Appearance</div>
  <div class="card">
    <div class="row">
      <span class="text">
        <span class="label">Theme</span>
        <span class="detail">System follows your Mac's light or dark setting</span>
      </span>
      <Select label="Theme" value={theme.mode} options={THEME_MODES} onchange={setThemeMode} />
    </div>
  </div>
</div>

<div class="group">
  <div class="gname">Messages</div>
  <div class="card">
    <label class="row interactive">
      <span class="text">
        <span class="label">Group into conversations</span>
        <span class="detail">Show replies together in one row</span>
      </span>
      <Switch checked={ui.threaded} label="Group into conversations" onchange={(v) => setThreaded(v)} />
    </label>
    <label class="row interactive">
      <span class="text">
        <span class="label">Show sender logos</span>
        <span class="detail">Fetched from the sender's website</span>
      </span>
      <Switch checked={ui.senderIcons} label="Show sender logos" onchange={(v) => setSenderIcons(v)} />
    </label>
    <div class="row">
      <span class="text">
        <span class="label">Undo send</span>
        <span class="detail">Time to take back a sent message</span>
      </span>
      <Select
        label="Undo send"
        value={ui.undoSend}
        options={UNDO.map((s) => ({ value: s, label: s === 0 ? "Off" : `${s} seconds` }))}
        onchange={setUndoSend} />
    </div>
  </div>
</div>

<div class="group">
  <div class="gname">Remote images</div>
  <div class="card">
    <div class="row">
      <span class="text">
        <span class="label">Load remote images</span>
        <span class="detail">External images can notify senders when you open a message</span>
      </span>
      <Select label="Load remote images" value={ui.remoteImages} options={REMOTE_MODES} onchange={setRemoteImages} />
    </div>
    <label class="row interactive" class:disabled={ui.remoteImages === "always"}>
      <span class="text">
        <span class="label">Auto-trust people you've emailed</span>
        <span class="detail">Load images automatically from Sent recipients and your own accounts</span>
      </span>
      <Switch
        checked={ui.autoTrustSent}
        disabled={ui.remoteImages === "always"}
        label="Auto-trust people you've emailed"
        onchange={(v) => setAutoTrustSent(v)} />
    </label>
  </div>
</div>

<div class="group">
  <div class="gname">Trusted senders & domains</div>
  <div class="card">
    <form class="row add-trusted" onsubmit={addTrusted}>
      <input
        type="text"
        class="trust-input"
        placeholder="Email or domain (e.g. @github.com)"
        aria-label="Add trusted email or domain"
        bind:value={newTrust}
        oninput={() => { trustError = ""; }} />
      <button type="submit" class="btn-add" disabled={!newTrust.trim()}>Add</button>
    </form>
    {#each ui.trustedSenders as entry (entry)}
      <div class="row trusted">
        <span class="label addr">{entry}</span>
        <button type="button" class="icon-btn sm" title={`Stop always loading images from ${entry}`} aria-label={`Remove ${entry}`} onclick={() => untrustSender(entry)}>
          <Icon name="x" size={14} />
        </button>
      </div>
    {/each}
  </div>
  {#if trustError}
    <p class="hint err">{trustError}</p>
  {:else}
    <p class="hint">Images from these senders and domains (including subdomains) load automatically without asking.</p>
  {/if}
</div>

<div class="group">
  <div class="gname">Updates</div>
  <div class="card">
    <div class="row">
      <span class="text">
        <span class="label">
          {#if updater.status === "available" && updater.version}
            Mailvern {updater.version} is available
          {:else if updater.status === "downloading"}
            Downloading Mailvern {updater.version ?? ""}…
          {:else if updater.status === "installing"}
            Installing update…
          {:else}
            Mailvern {updater.currentVersion || ""}
          {/if}
        </span>
        <span class="detail">
          {#if updater.status === "checking"}
            Checking GitHub Releases for updates…
          {:else if updater.status === "available"}
            Ready to download and install
          {:else if updater.status === "downloading"}
            {downloadPct != null ? `${downloadPct}% downloaded` : "Downloading update…"}
          {:else if updater.status === "installing"}
            Restarting Mailvern…
          {:else if updater.status === "upToDate"}
            You're up to date
          {:else if updater.status === "error"}
            {updater.error ?? "Couldn't check for updates"}
          {:else}
            Updates are downloaded from GitHub Releases
          {/if}
        </span>
      </span>
      {#if updater.status === "available"}
        <button type="button" class="btn-primary" onclick={() => installUpdate(commitPending)}>
          Update & restart
        </button>
      {:else}
        <button
          type="button"
          class="btn-add"
          disabled={updater.status === "checking" || updater.status === "downloading" || updater.status === "installing"}
          onclick={() => checkForUpdates({ silent: false })}>
          {updater.status === "checking" ? "Checking…" : "Check for updates"}
        </button>
      {/if}
    </div>
  </div>
</div>

<style>
  .gname { font-size: 12px; font-weight: 600; color: var(--muted); margin-bottom: 8px; }
  .group + .group { margin-top: 24px; }
  .card {
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--panel);
    overflow: hidden;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 11px 14px;
    cursor: default;
  }
  .row + .row { border-top: 1px solid var(--line); }
  .row.interactive:hover { background: var(--hover); }
  .row.disabled { opacity: 0.55; }
  .row.disabled:hover { background: transparent; }
  .row.trusted { padding: 7px 8px 7px 14px; }
  .row.add-trusted { padding: 8px 8px 8px 14px; gap: 8px; }
  .trust-input {
    flex: 1;
    min-width: 0;
    border: 0;
    background: transparent;
    color: var(--text);
    font-size: 13.5px;
    outline: none;
  }
  .trust-input::placeholder { color: var(--muted); }
  .btn-add {
    flex: none;
    height: 28px;
    padding: 0 12px;
    border: 1px solid var(--line-strong);
    border-radius: 6px;
    background: var(--bg);
    color: var(--text);
    font-size: 12.5px;
    font-weight: 500;
  }
  .btn-add:hover:not(:disabled) { background: var(--hover); }
  .btn-add:disabled { opacity: 0.45; }
  .btn-primary {
    flex: none;
    height: 28px;
    padding: 0 12px;
    border: 0;
    border-radius: 6px;
    background: var(--accent);
    color: #fff;
    font-size: 12.5px;
    font-weight: 500;
  }
  .btn-primary:hover { filter: brightness(1.06); }
  .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .label { font-size: 13.5px; color: var(--text); }
  .addr { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .detail { font-size: 12.5px; color: var(--muted); }
  .hint { margin: 8px 0 0; font-size: 12px; color: var(--muted); }
  .hint.err { color: var(--danger); }
  .icon-btn.sm { width: 26px; height: 26px; flex: none; }
</style>
