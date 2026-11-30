import { getVersion } from "@tauri-apps/api/app";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";

export type UpdateStatus =
  | "idle"
  | "checking"
  | "available"
  | "downloading"
  | "installing"
  | "upToDate"
  | "error";

export const updater = $state({
  currentVersion: "",
  status: "idle" as UpdateStatus,
  version: null as string | null,
  notes: null as string | null,
  downloaded: 0,
  total: null as number | null,
  error: null as string | null,
});

let pendingUpdate: Update | null = null;
let versionPromise: Promise<string> | null = null;

export function loadAppVersion(): Promise<string> {
  if (updater.currentVersion) return Promise.resolve(updater.currentVersion);
  return (versionPromise ??= getVersion()
    .then((v) => {
      updater.currentVersion = v;
      return v;
    })
    .catch(() => ""));
}

function formatError(err: unknown): string {
  const msg = err instanceof Error ? err.message : String(err);
  if (/pubkey|public key/i.test(msg)) {
    return "Updates aren't configured in this build yet.";
  }
  if (/valid release JSON/i.test(msg)) {
    return "Update info isn't available yet. Try again in a minute.";
  }
  return msg.replace(/^Error:\s*/i, "");
}

export async function checkForUpdates(opts?: { silent?: boolean }): Promise<{ available: boolean; version?: string }> {
  if (updater.status === "checking" || updater.status === "downloading" || updater.status === "installing") {
    return { available: updater.status !== "checking" && !!updater.version, version: updater.version ?? undefined };
  }
  updater.status = "checking";
  updater.error = null;
  try {
    const update = await check();
    if (update) {
      pendingUpdate?.close().catch(() => {});
      pendingUpdate = update;
      updater.version = update.version;
      updater.notes = update.body ?? null;
      updater.status = "available";
      return { available: true, version: update.version };
    }
    updater.version = null;
    updater.notes = null;
    updater.status = opts?.silent ? "idle" : "upToDate";
    return { available: false };
  } catch (e) {
    if (opts?.silent) {
      updater.status = "idle";
      return { available: false };
    }
    updater.status = "error";
    updater.error = formatError(e);
    return { available: false };
  }
}

export async function installUpdate(beforeRestart?: () => void): Promise<void> {
  if (!pendingUpdate) return;
  if (updater.status === "downloading" || updater.status === "installing") return;
  updater.status = "downloading";
  updater.downloaded = 0;
  updater.total = null;
  updater.error = null;
  try {
    await pendingUpdate.downloadAndInstall((event) => {
      if (event.event === "Started") {
        updater.total = event.data.contentLength ?? null;
      } else if (event.event === "Progress") {
        updater.downloaded += event.data.chunkLength;
      } else if (event.event === "Finished") {
        updater.status = "installing";
      }
    });
    updater.status = "installing";
    beforeRestart?.();
    await relaunch();
  } catch (e) {
    updater.status = "error";
    updater.error = formatError(e);
  }
}
