<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
  import Sidebar from "./lib/components/Sidebar.svelte";
  import MessageList from "./lib/components/MessageList.svelte";
  import Reader from "./lib/components/Reader.svelte";
  import { api, type MailEvent } from "./lib/api";
  import { allowNativeMenu } from "./lib/menus";
  import { closeTopModal } from "./lib/modal-stack";
  import { insertPlainText } from "./lib/paste";
  import { refreshBadge } from "./lib/badge.svelte";
  import { pruneBackgroundCaches } from "./lib/mail-cache.svelte";
  import {
    ui, bootstrapApp, loadAccounts, loadFolders, loadList, loadSavedSearches, loadSentRecipients, loadOutbox, syncSettings, refreshThread, move, compose,
    archiveSelected, trashSelected, toggleJunk, toggleSeen, toggleFlag, accountById, openSettings, openAccountSettings,
    moveSelected, snoozeSelected, unsnoozeSelected, selectAll, extendSelection, clearSelection, snoozeRows, moveRows,
    selectedRows, roleOf, toast, undoToast, runToastAction, copyThread, openMessage, commitPending, setPaneWidths, toggleSidebar, submitFolderPrompt,
    openMailto, printOpenThread, submitSavedSearch, deleteSavedSearch, handleNetworkRecovered,
  } from "./lib/state.svelte";
  import { snoozePresets } from "./lib/when";
  import { loadRules, rulesUi } from "./lib/rules.svelte";
  import { keymap, comboOf, match, canFireWhileTyping, usesModifier, type Action, type KeyInput } from "./lib/shortcuts.svelte";
  import { checkForUpdates } from "./lib/updater.svelte";

  // Lazy-loaded overlays and composer: kept out of the initial boot bundle until opened.
  function lazyComponent<T>(load: () => Promise<{ default: T }>): () => Promise<T> {
    let cached: Promise<T> | null = null;
    return () => (cached ??= load().then((m) => m.default));
  }
  const loadComposer = lazyComponent(() => import("./lib/components/Composer.svelte"));
  const loadSettings = lazyComponent(() => import("./lib/components/Settings.svelte"));
  const loadShortcutHelp = lazyComponent(() => import("./lib/components/ShortcutHelp.svelte"));
  const loadWhenPicker = lazyComponent(() => import("./lib/components/WhenPicker.svelte"));
  const loadMovePicker = lazyComponent(() => import("./lib/components/MovePicker.svelte"));
  const loadPromptModal = lazyComponent(() => import("./lib/components/PromptModal.svelte"));
  const loadSavedSearchModal = lazyComponent(() => import("./lib/components/SavedSearchModal.svelte"));
  const loadSourceModal = lazyComponent(() => import("./lib/components/SourceModal.svelte"));
  const loadUpdateModal = lazyComponent(() => import("./lib/components/UpdateModal.svelte"));

  let list: MessageList;
  let notify = false;
  let windowFocused = true;
  /** Rules waiting for approval, to say so when an agent adds one. */
  let pendingRules = 0;
  let resizing = $state<"side" | "list" | null>(null);

  let pending: ReturnType<typeof setTimeout> | undefined;
  let pendingRefreshAll = false;
  const pendingFolders = new Set<number>();
  const pendingAccounts = new Set<number>();

  function viewAffected(): boolean {
    if (pendingRefreshAll || ui.query.trim() || ui.ai) return true;
    const v = ui.view;
    if (v.kind === "outbox") return false;
    if (v.kind === "folder") {
      if (pendingFolders.has(v.folderId)) return true;
      const f = ui.folders.find((x) => x.id === v.folderId);
      return !!f && pendingAccounts.has(f.accountId);
    }
    if (v.kind === "smart") {
      return v.accountId == null || pendingAccounts.has(v.accountId) || pendingFolders.size > 0;
    }
    if (v.kind === "unified") {
      for (const f of ui.folders) {
        if (f.role === v.role && (pendingFolders.has(f.id) || pendingAccounts.has(f.accountId))) return true;
      }
      // If folders haven't loaded yet, refresh to be safe.
      return ui.folders.length === 0;
    }
    return true;
  }

  function threadAffected(): boolean {
    if (pendingRefreshAll || ui.selectedId == null) return ui.selectedId != null;
    const accounts = new Set(ui.thread.map((m) => m.accountId));
    if (ui.detail) accounts.add(ui.detail.accountId);
    for (const fid of pendingFolders) {
      const f = ui.folders.find((x) => x.id === fid);
      if (f && accounts.has(f.accountId) && (f.role === "drafts" || f.role === "sent")) return true;
    }
    for (const m of ui.thread) {
      if (pendingFolders.has(m.folderId) || pendingAccounts.has(m.accountId)) return true;
    }
    return false;
  }

  function scheduleRefresh(accountId?: number, folderId?: number) {
    if (!accountId) {
      pendingRefreshAll = true;
    } else if (folderId != null) {
      pendingFolders.add(folderId);
    } else {
      pendingAccounts.add(accountId);
    }
    clearTimeout(pending);
    pending = setTimeout(async () => {
      const reloadList = viewAffected();
      const reloadThread = reloadList || threadAffected();
      const sentAffected = pendingRefreshAll || pendingAccounts.size > 0
        || [...pendingFolders].some((fid) => ui.folders.find((f) => f.id === fid)?.role === "sent");
      pendingRefreshAll = false;
      pendingFolders.clear();
      pendingAccounts.clear();
      if (reloadList) {
        await Promise.all([loadFolders(), loadList(true)]);
      } else {
        await loadFolders();
      }
      if (reloadThread) refreshThread();
      if (sentAffected && ui.autoTrustSent) loadSentRecipients();
      refreshBadge();
    }, 150);
  }

  onMount(() => {
    let postBootTimer: ReturnType<typeof setTimeout> | undefined;
    let updateCheckTimer: ReturnType<typeof setTimeout> | undefined;
    (async () => {
      try {
        await bootstrapApp();
      } catch (e) {
        toast(String(e));
      }
      if (!ui.accounts.length) openAccountSettings("new");
      // Defer non-visual OS IPCs (Dock badge + notification permission) past first interactive frame.
      postBootTimer = setTimeout(async () => {
        refreshBadge();
        notify = (await isPermissionGranted()) || (await requestPermission()) === "granted";
      }, 300);
      if (!import.meta.env.DEV) {
        updateCheckTimer = setTimeout(async () => {
          const res = await checkForUpdates({ silent: true });
          if (res.available && res.version) {
            toast(`Mailvern ${res.version} is available`, {
              ms: 10000,
              action: { label: "Update", fn: () => { ui.updateModal = true; } },
            });
          }
        }, 5000);
      }
    })();

    const un = listen<MailEvent>("mail-event", ({ payload: e }) => {
      if (e.kind === "changed") scheduleRefresh(e.accountId, e.folderId);
      else if (e.kind === "status") {
        const prev = ui.status[e.accountId]?.state;
        ui.status[e.accountId] = { state: e.state, message: e.message };
        if (prev === "error" && e.state === "idle") handleNetworkRecovered(e.accountId);
      } else if (e.kind === "networkOnline") {
        handleNetworkRecovered();
      } else if (e.kind === "newMail" && notify) {
        const acc = accountById(e.accountId);
        if (acc && acc.notify === false) return;
        sendNotification({
          title: e.count > 1 ? `${e.count} new messages` : e.from,
          body: e.count > 1 ? `${e.from} · ${e.subject}` : e.subject || "(no subject)",
          ...(acc && ui.accounts.length > 1 ? { subtitle: acc.email } : {}),
        } as any);
      } else if (e.kind === "outbox") {
        loadOutbox();
      } else if (e.kind === "rulePaused") {
        toast(`Paused the rule “${e.name}”: ${e.reason}. Turn it on again in Settings › Rules.`, { ms: 8000 });
        loadRules();
      } else if (e.kind === "rulesChanged") {
        if (rulesUi.loaded) loadRules();
        if (e.pendingApproval > pendingRules) toast("An agent added or changed a rule. Review it in Settings › Rules.", { ms: 8000 });
        pendingRules = e.pendingApproval;
      } else if (e.kind === "agentActionsChanged") {
        const prev = ui.pendingAgentActions;
        ui.pendingAgentActions = e.pending;
        if (e.pending > prev) {
          const msg = e.pending === 1 ? "An agent action is waiting for your approval." : `${e.pending} agent actions are waiting for your approval.`;
          toast(msg, { ms: 8000, action: { label: "Review", fn: () => openSettings("agents") } });
          if (notify && !windowFocused) sendNotification({ title: "Agent waiting for approval", body: msg });
        }
      } else if (e.kind === "agentSent") {
        loadOutbox();
        const who = e.to[0] ? ` to ${e.to[0].replace(/\s*<.*>$/, "")}` : "";
        const subj = e.subject || "(no subject)";
        const undoMs = Math.max(4000, (ui.undoSend || 5) * 1000);
        toast(`Agent sending “${subj}”${who}`, {
          ms: undoMs,
          undo: ui.undoSend > 0
            ? async () => {
                try {
                  await api.cancelSend(e.outboxId);
                  loadOutbox();
                  toast("Send cancelled");
                } catch (err) {
                  toast(String(err));
                }
              }
            : undefined,
        });
      } else if (e.kind === "sendFailed") {
        toast(`Couldn't send “${e.subject || "(no subject)"}”. It will retry from Scheduled.`, { ms: 6000 });
        if (notify) sendNotification({ title: "Message not sent", body: `${e.subject || "(no subject)"}: ${e.message}` });
      } else if (e.kind === "settingsChanged") {
        syncSettings(e.keys);
      } else if (e.kind === "accountsChanged") {
        loadAccounts().then(() => {
          loadFolders();
          refreshBadge();
        });
      } else if (e.kind === "savedSearchesChanged") {
        loadSavedSearches();
      }
    });
    // Bringing the window forward counts as looking at your mail: clear "new" from the badge.
    const unMailto = listen<string>("open-mailto", ({ payload }) => openMailto(payload));
    const unHidden = listen("window-hidden", () => pruneBackgroundCaches(ui.selectedId));
    const unClose = listen("close-requested", () => {
      if (!closeTopModal()) api.hideWindow();
    });
    const unPastePlain = listen<string>("paste-plain", ({ payload }) => {
      insertPlainText(payload);
    });
    const unCheckUpdates = listen("check-for-updates", () => {
      ui.updateModal = true;
      checkForUpdates({ silent: false });
    });
    const unNativeKey = listen<KeyInput>("native-keydown", ({ payload }) => {
      if (document.activeElement?.tagName === "IFRAME") dispatchKey(payload, false);
    });
    const unFocus = getCurrentWindow().onFocusChanged(({ payload: focused }) => {
      windowFocused = focused;
      if (focused) refreshBadge();
    });
    const onUnload = () => commitPending();
    const onOnline = () => handleNetworkRecovered();
    window.addEventListener("beforeunload", onUnload);
    window.addEventListener("online", onOnline);
    return () => {
      clearTimeout(postBootTimer);
      clearTimeout(updateCheckTimer);
      commitPending();
      window.removeEventListener("beforeunload", onUnload);
      window.removeEventListener("online", onOnline);
      un.then((f) => f());
      unMailto.then((f) => f());
      unHidden.then((f) => f());
      unClose.then((f) => f());
      unPastePlain.then((f) => f());
      unCheckUpdates.then((f) => f());
      unNativeKey.then((f) => f());
      unFocus.then((f) => f());
    };
  });

  function startResize(which: "side" | "list", e: PointerEvent) {
    e.preventDefault();
    resizing = which;
    const startX = e.clientX;
    const startSide = ui.sideWidth;
    const startList = ui.listWidth;
    document.body.style.cursor = "col-resize";

    const onMove = (ev: PointerEvent) => {
      const dx = ev.clientX - startX;
      if (which === "side") {
        ui.sideWidth = Math.round(Math.max(170, Math.min(320, startSide + dx)));
      } else {
        const maxList = Math.min(480, Math.max(260, window.innerWidth - (ui.sidebarCollapsed ? 0 : ui.sideWidth) - 360));
        ui.listWidth = Math.round(Math.max(260, Math.min(maxList, startList + dx)));
      }
    };
    const onUp = () => {
      resizing = null;
      document.body.style.cursor = "";
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      setPaneWidths(ui.sideWidth, ui.listWidth);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  }

  function resetPane(which: "side" | "list") {
    if (which === "side") setPaneWidths(214, ui.listWidth);
    else setPaneWidths(ui.sideWidth, 336);
  }

  function typing(e: KeyboardEvent) {
    const t = e.target as HTMLElement;
    return t.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(t.tagName);
  }

  const run: Record<Action, () => void> = {
    next: () => move(1),
    prev: () => move(-1),
    reply: () => compose("reply"),
    replyAll: () => compose("replyAll"),
    forward: () => compose("forward"),
    compose: () => compose(),
    archive: archiveSelected,
    delete: trashSelected,
    junk: toggleJunk,
    toggleUnread: toggleSeen,
    toggleFlag: toggleFlag,
    move: moveSelected,
    snooze: () => (selectedRows().every((r) => roleOf(r) === "snoozed") && selectedRows().length ? unsnoozeSelected() : snoozeSelected()),
    selectAll,
    extendDown: () => extendSelection(1),
    extendUp: () => extendSelection(-1),
    search: () => list?.focusSearch(),
    sync: () => api.syncNow(),
    settings: () => openSettings(),
    send: () => {},
    copyThread,
  };

  function dispatchKey(e: KeyInput, isTyping: boolean, preventDefault?: () => void) {
    if (keymap.recording) return;
    const combo = comboOf(e);
    if (!combo) return;
    // Settings, pickers, shortcut guide, expanded composer and modals handle their own keys.
    if (ui.settings || ui.picker || ui.shortcutHelp || ui.folderPrompt || ui.sourceView || ui.updateModal || ui.composers.some((c) => c.expanded)) return;
    if (combo === "mod+p" && ui.detail && ui.selectedIds.length <= 1) {
      preventDefault?.();
      printOpenThread();
      return;
    }
    if (combo === "mod+alt+s") {
      preventDefault?.();
      toggleSidebar();
      return;
    }
    if (combo === "mod+z" && !isTyping && ui.toast?.undo) {
      preventDefault?.();
      undoToast();
      return;
    }
    if (e.key === "?" && !e.metaKey && !e.ctrlKey && !e.altKey && !isTyping) {
      preventDefault?.();
      ui.shortcutHelp = true;
      return;
    }
    if (combo === "escape" && !isTyping && clearSelection()) {
      preventDefault?.();
      return;
    }
    // AI answer: Escape goes back from a source to the answer, then out of the answer.
    if (combo === "escape" && !isTyping && ui.ai) {
      preventDefault?.();
      if (ui.selectedId != null) openMessage(null);
      else import("./lib/ai/search.svelte").then((m) => m.exitAi());
      return;
    }
    const action = match(combo);
    if (!action || action === "send") return;
    if (isTyping && !(canFireWhileTyping(action) && usesModifier(combo))) return;
    preventDefault?.();
    run[action]();
  }

  function onKey(e: KeyboardEvent) {
    dispatchKey(e, typing(e), () => e.preventDefault());
  }

  const gridCols = $derived(
    ui.sidebarCollapsed
      ? `minmax(260px, ${ui.listWidth}px) minmax(0, 1fr)`
      : `minmax(170px, ${ui.sideWidth}px) minmax(260px, ${ui.listWidth}px) minmax(0, 1fr)`,
  );
</script>

<svelte:window onkeydown={onKey} oncontextmenu={(e) => { if (!allowNativeMenu(e)) e.preventDefault(); }} />

<div class="app" class:resizing={!!resizing} style:grid-template-columns={gridCols}>
  {#if !ui.sidebarCollapsed}
    <div class="pane">
      <Sidebar />
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class="splitter"
        class:active={resizing === "side"}
        title="Drag to resize sidebar (double-click to reset)"
        onpointerdown={(e) => startResize("side", e)}
        ondblclick={() => resetPane("side")}></div>
    </div>
  {/if}
  <div class="pane">
    <MessageList bind:this={list} />
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="splitter"
      class:active={resizing === "list"}
      title="Drag to resize list (double-click to reset)"
      onpointerdown={(e) => startResize("list", e)}
      ondblclick={() => resetPane("list")}></div>
  </div>
  <Reader />
</div>

{#if ui.composers.length}
  {#await loadComposer() then ComposerComp}
    <div class="compose-dock">
      {#each ui.composers as session (session.key)}
        <ComposerComp {session} />
      {/each}
    </div>
  {/await}
{/if}

{#if ui.settings}
  {#await loadSettings() then SettingsComp}
    <SettingsComp />
  {/await}
{/if}

{#if ui.shortcutHelp}
  {#await loadShortcutHelp() then ShortcutHelpComp}
    <ShortcutHelpComp onclose={() => (ui.shortcutHelp = false)} />
  {/await}
{/if}

{#if ui.picker?.kind === "snooze"}
  {#await loadWhenPicker() then WhenPickerComp}
    <WhenPickerComp
      title="Snooze until"
      action="Snooze"
      presets={snoozePresets()}
      onpick={(at) => ui.picker?.kind === "snooze" && snoozeRows(ui.picker.rows, at)}
      onclose={() => (ui.picker = null)} />
  {/await}
{:else if ui.picker?.kind === "move"}
  {#await loadMovePicker() then MovePickerComp}
    <MovePickerComp
      accountId={ui.picker.accountId}
      exclude={[...new Set(ui.picker.rows.map((r) => r.folderId))]}
      onpick={(f) => ui.picker?.kind === "move" && moveRows(ui.picker.rows, f)}
      onclose={() => (ui.picker = null)} />
  {/await}
{/if}

{#if ui.folderPrompt}
  {@const fp = ui.folderPrompt}
  {#await loadPromptModal() then PromptModalComp}
    <PromptModalComp
      title={fp.kind === "create" ? (fp.parentName ? `New subfolder in ${fp.parentName}` : "New folder") : `Rename “${fp.folder.name}”`}
      placeholder="Folder name"
      initial={fp.kind === "rename" ? fp.folder.name : ""}
      action={fp.kind === "create" ? "Create" : "Rename"}
      onsubmit={submitFolderPrompt}
      onclose={() => (ui.folderPrompt = null)} />
  {/await}
{/if}

{#if ui.savedSearchModal}
  {@const sm = ui.savedSearchModal}
  {#await loadSavedSearchModal() then SavedSearchModalComp}
    <SavedSearchModalComp
      id={sm.id}
      initialName={sm.name}
      initialQuery={sm.query}
      initialScope={sm.scope}
      onsubmit={submitSavedSearch}
      ondelete={sm.id > 0
        ? () => {
            const target = ui.savedSearches.find((x) => x.id === sm.id);
            ui.savedSearchModal = null;
            if (target) deleteSavedSearch(target);
          }
        : undefined}
      onclose={() => (ui.savedSearchModal = null)} />
  {/await}
{/if}

{#if ui.sourceView}
  {#await loadSourceModal() then SourceModalComp}
    <SourceModalComp
      messageId={ui.sourceView.id}
      subject={ui.sourceView.subject}
      source={ui.sourceView.raw}
      onclose={() => (ui.sourceView = null)} />
  {/await}
{/if}

{#if ui.updateModal}
  {#await loadUpdateModal() then UpdateModalComp}
    <UpdateModalComp onclose={() => (ui.updateModal = false)} />
  {/await}
{/if}

{#if ui.toast}
  <div class="toast" role="status">
    <span>{ui.toast.text}</span>
    {#if ui.toast.undo}
      <button type="button" class="undo" onclick={undoToast}>Undo</button>
    {:else if ui.toast.action}
      <button type="button" class="undo" onclick={runToastAction}>{ui.toast.action.label}</button>
    {/if}
  </div>
{/if}

<style>
  .app {
    display: grid;
    /* One row exactly the window's height, so each column scrolls on its own. */
    grid-template-rows: minmax(0, 100%);
    height: 100%;
  }
  .app > :global(*) { min-height: 0; }
  .app.resizing :global(iframe) { pointer-events: none; }
  .pane { position: relative; min-width: 0; min-height: 0; height: 100%; }
  .splitter {
    position: absolute;
    top: 0;
    right: -3px;
    bottom: 0;
    width: 6px;
    z-index: 15;
    cursor: col-resize;
  }
  .splitter::after {
    content: "";
    position: absolute;
    top: 0;
    bottom: 0;
    left: 2px;
    width: 2px;
    background: transparent;
    transition: background 0.12s;
  }
  .splitter:hover::after, .splitter.active::after { background: var(--accent); opacity: 0.55; }
  .compose-dock {
    position: fixed;
    right: 18px;
    bottom: 0;
    z-index: 45;
    display: flex;
    align-items: flex-end;
    gap: 12px;
    max-width: calc(100vw - 36px);
    pointer-events: none;
  }
  .toast {
    position: fixed;
    left: 50%;
    bottom: 22px;
    transform: translateX(-50%);
    z-index: 100;
    max-width: min(560px, calc(100vw - 48px));
    padding: 9px 16px;
    border-radius: 10px;
    background: #1d1c1a;
    color: #fff;
    font-size: 13px;
    font-weight: 500;
    box-shadow: var(--shadow);
    animation: rise 0.16s ease-out;
    -webkit-user-select: text;
    user-select: text;
    display: flex;
    align-items: center;
    gap: 14px;
  }
  .undo {
    border: 0;
    padding: 2px 6px;
    margin: -2px -4px -2px 0;
    border-radius: 5px;
    background: none;
    color: #8fb4ff;
    font: inherit;
    font-weight: 600;
  }
  .undo:hover { background: rgba(143, 180, 255, 0.14); }
  @media (prefers-color-scheme: dark) {
    .toast { background: #2c2b29; border: 1px solid var(--line-strong); }
  }
</style>
