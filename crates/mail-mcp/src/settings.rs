//! App preferences, notification/badge settings, keyboard shortcuts, account management,
//! custom folder CRUD, and saved search tools.
//!
//! Exposed only when the user enables **App & settings** in Mailvern › Settings › Agent access:
//! - `Off`: tools are hidden from `tools/list` and refused if called directly.
//! - `Approval` ("Ask before changing"): read tools run immediately (secrets redacted);
//!   all mutations validate up front and queue in `agent_actions`.
//! - `Auto` ("Run automatically"): non-destructive mutations apply right away; deleting
//!   accounts or folders ALWAYS queues for manual approval.

use crate::fmt::Names;
use crate::tools::{parse, text, Out};
use crate::Ctx;
use anyhow::{anyhow, bail, Result};
use mail_core::model::{
    Account, AgentActionPreview, AgentActionSpec, AgentSettingsMode, Alias, SavedSearch, SearchScope, UNIFIED_ROLES,
};
use mail_core::settings::{
    default_shortcuts, load_shortcuts, sanitize_signature_html, validate_account_badge_mode, validate_account_color,
    validate_badge_mode, validate_remote_images, validate_shortcut_action, validate_shortcut_combo, validate_theme,
    validate_trust_entry, validate_undo_send, SHORTCUT_ACTIONS,
};
use mail_core::text::{escape_html, html_to_text};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

pub fn list() -> Vec<Value> {
    let read_only = json!({ "readOnlyHint": true });
    let write_ann = json!({ "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false });
    let dest_ann = json!({ "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": false });

    let alias_schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string", "description": "Display name for this alias." },
            "email": { "type": "string", "description": "Send-as email address." },
        },
        "required": ["email"],
        "additionalProperties": false,
    });

    let scope_schema = json!({
        "type": "object",
        "description": "Where the saved search looks. Defaults to { kind: 'all' }.",
        "properties": {
            "kind": { "type": "string", "enum": ["all", "account", "unified", "folder"] },
            "accountId": { "type": "integer", "description": "Required when kind is 'account'." },
            "role": { "type": "string", "enum": UNIFIED_ROLES, "description": "Required when kind is 'unified'." },
            "folderId": { "type": "integer", "description": "Required when kind is 'folder'." },
        },
        "required": ["kind"],
        "additionalProperties": false,
    });

    vec![
        json!({
            "name": "get_settings",
            "title": "Read app & notification settings",
            "description": "Read Mailvern's current preferences: theme, conversation threading, sender logos, undo-send delay, remote images policy, trusted senders/domains, default Dock badge mode, and sidebar state.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": read_only,
        }),
        json!({
            "name": "update_settings",
            "title": "Change app & notification settings",
            "description": "Change one or more Mailvern preferences (theme, threading, sender logos, undo send, remote images, trusted senders, default Dock badge mode, sidebar state). Fields omitted stay unchanged. Runs right away when App & settings is automatic, or queues for approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "theme": { "type": "string", "enum": ["system", "light", "dark"] },
                    "threaded": { "type": "boolean", "description": "Group messages into conversations." },
                    "senderIcons": { "type": "boolean", "description": "Show sender logos/website icons." },
                    "undoSend": { "type": "integer", "minimum": 0, "maximum": 120, "description": "Undo send window in seconds (0 turns it off)." },
                    "remoteImages": { "type": "string", "enum": ["ask", "strip_trackers", "always"] },
                    "autoTrustSent": { "type": "boolean", "description": "Auto-trust remote images from addresses the user has emailed." },
                    "addTrustedSenders": { "type": "array", "items": { "type": "string" }, "description": "Email addresses or domains (e.g. 'alice@example.com', '@github.com') to add to trusted senders." },
                    "removeTrustedSenders": { "type": "array", "items": { "type": "string" }, "description": "Trusted senders or domains to remove." },
                    "badgeMode": { "type": "string", "enum": ["new", "all", "off"], "description": "Default Dock badge mode." },
                    "sidebarCollapsed": { "type": "boolean" },
                },
                "additionalProperties": false,
            },
            "annotations": write_ann,
        }),
        json!({
            "name": "get_shortcuts",
            "title": "Read keyboard shortcuts",
            "description": "List all Mailvern keyboard shortcut actions and their current key combinations.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": read_only,
        }),
        json!({
            "name": "update_shortcuts",
            "title": "Change keyboard shortcuts",
            "description": "Modify Mailvern keyboard shortcuts: bind or unbind individual combos, replace bindings for specific actions, or reset all shortcuts to defaults. Use combo syntax like 'j', 'mod+k', 'mod+shift+c', 'arrowdown'. Runs right away when App & settings is automatic, or queues for approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "reset": { "type": "boolean", "description": "Reset all shortcuts to Mailvern defaults before applying any bind/unbind/set changes." },
                    "bind": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "action": { "type": "string", "enum": SHORTCUT_ACTIONS },
                                "combo": { "type": "string" },
                            },
                            "required": ["action", "combo"],
                            "additionalProperties": false,
                        },
                        "description": "Add a key combo to an action (moving it from any conflicting action).",
                    },
                    "unbind": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "action": { "type": "string", "enum": SHORTCUT_ACTIONS },
                                "combo": { "type": "string" },
                            },
                            "required": ["action", "combo"],
                            "additionalProperties": false,
                        },
                        "description": "Remove a key combo from an action.",
                    },
                    "set": {
                        "type": "object",
                        "additionalProperties": { "type": "array", "items": { "type": "string" } },
                        "description": "Replace all combos for one or more action IDs (e.g. { \"archive\": [\"e\", \"mod+e\"] }).",
                    },
                },
                "additionalProperties": false,
            },
            "annotations": write_ann,
        }),
        json!({
            "name": "list_accounts",
            "title": "List accounts and their settings",
            "description": "List shared mail accounts with their display name, sidebar label, email, color, IMAP/SMTP hosts, signature, send-as aliases, default Reply-To, notification banner toggle, Dock badge override, and MCP mode. Passwords are never returned.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": read_only,
        }),
        json!({
            "name": "add_account",
            "title": "Add a mail account",
            "description": "Add a new IMAP/SMTP mail account to Mailvern. IMAP/SMTP hosts and ports are auto-discovered from the email domain when omitted. Runs right away when App & settings is automatic (verifying the IMAP/SMTP login), or queues for approval with the password staged in macOS Keychain.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "email": { "type": "string" },
                    "password": { "type": "string", "description": "Account or app-specific password (stored in macOS Keychain, never returned)." },
                    "name": { "type": "string", "description": "Sender display name." },
                    "label": { "type": "string", "description": "Short sidebar label." },
                    "color": { "type": "string", "description": "Hex color like '#2F6BFF', or empty." },
                    "imapHost": { "type": "string" },
                    "imapPort": { "type": "integer", "minimum": 1, "maximum": 65535 },
                    "smtpHost": { "type": "string" },
                    "smtpPort": { "type": "integer", "minimum": 1, "maximum": 65535 },
                    "signature": { "type": "string", "description": "Rich HTML signature (sanitized to safe formatting tags)." },
                    "signatureText": { "type": "string", "description": "Plain-text signature (converted to safe HTML). Ignored if signature is also given." },
                    "aliases": { "type": "array", "items": alias_schema },
                    "replyTo": { "type": "string", "description": "Default Reply-To address, or empty for none." },
                    "notify": { "type": "boolean", "description": "Show macOS notification banners for new mail (default true)." },
                    "badgeMode": { "type": "string", "enum": ["", "new", "all", "off"], "description": "Per-account Dock badge override ('' follows default)." },
                },
                "required": ["email", "password"],
                "additionalProperties": false,
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true },
        }),
        json!({
            "name": "update_account",
            "title": "Update an account's settings or signature",
            "description": "Change an existing account's profile, signature, sidebar label, color, send-as aliases, Reply-To, notification banner toggle, Dock badge override, or IMAP/SMTP settings. Fields left out stay unchanged. Runs right away when App & settings is automatic, or queues for approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountId": { "type": "integer", "description": "Account id from list_accounts or list_folders." },
                    "name": { "type": "string" },
                    "label": { "type": "string" },
                    "color": { "type": "string", "description": "Hex color like '#2F6BFF', or '' to clear." },
                    "signature": { "type": "string", "description": "Rich HTML signature (sanitized). Pass '' to clear." },
                    "signatureText": { "type": "string", "description": "Plain-text signature (converted to safe HTML). Pass '' to clear." },
                    "aliases": { "type": "array", "items": alias_schema },
                    "replyTo": { "type": "string" },
                    "notify": { "type": "boolean", "description": "Show macOS notification banners for new mail." },
                    "badgeMode": { "type": "string", "enum": ["", "new", "all", "off"], "description": "Per-account Dock badge override ('' follows default)." },
                    "email": { "type": "string" },
                    "imapHost": { "type": "string" },
                    "imapPort": { "type": "integer", "minimum": 1, "maximum": 65535 },
                    "smtpHost": { "type": "string" },
                    "smtpPort": { "type": "integer", "minimum": 1, "maximum": 65535 },
                    "password": { "type": "string", "description": "New password to update in macOS Keychain." },
                },
                "required": ["accountId"],
                "additionalProperties": false,
            },
            "annotations": write_ann,
        }),
        json!({
            "name": "delete_account",
            "title": "Remove a mail account",
            "description": "Queue removal of a mail account from Mailvern (local cache, rules scoped to it, and its Keychain password). ALWAYS requires manual approval in Mailvern › Settings › Agent access, even when automatic mode is on.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountId": { "type": "integer" },
                    "reason": { "type": "string", "description": "Optional brief explanation shown to the user." },
                },
                "required": ["accountId"],
                "additionalProperties": false,
            },
            "annotations": dest_ann,
        }),
        json!({
            "name": "reorder_accounts",
            "title": "Reorder accounts in sidebar",
            "description": "Set the display order of shared accounts in the sidebar. Pass every shared account id in the desired order.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ids": { "type": "array", "items": { "type": "integer" }, "minItems": 1 },
                },
                "required": ["ids"],
                "additionalProperties": false,
            },
            "annotations": write_ann,
        }),
        json!({
            "name": "create_folder",
            "title": "Create a custom folder",
            "description": "Create a new custom IMAP folder in an account (optionally nested under parentId). Runs right away when App & settings is automatic, or queues for approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountId": { "type": "integer" },
                    "name": { "type": "string" },
                    "parentId": { "type": ["integer", "null"], "description": "Optional parent folder id in the same account." },
                },
                "required": ["accountId", "name"],
                "additionalProperties": false,
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true },
        }),
        json!({
            "name": "rename_folder",
            "title": "Rename a custom folder",
            "description": "Rename a custom IMAP folder (standard folders like Inbox/Sent/Trash cannot be renamed). Runs right away when App & settings is automatic, or queues for approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "folderId": { "type": "integer" },
                    "newName": { "type": "string" },
                },
                "required": ["folderId", "newName"],
                "additionalProperties": false,
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": true },
        }),
        json!({
            "name": "delete_folder",
            "title": "Delete a custom folder",
            "description": "Queue deletion of a custom IMAP folder (standard folders cannot be deleted). ALWAYS requires manual approval in Mailvern › Settings › Agent access, even when automatic mode is on.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "folderId": { "type": "integer" },
                    "reason": { "type": "string", "description": "Optional brief explanation shown to the user." },
                },
                "required": ["folderId"],
                "additionalProperties": false,
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": true },
        }),
        json!({
            "name": "reorder_folders",
            "title": "Reorder folders in an account",
            "description": "Set the sidebar order of folders within an account. Pass folder ids belonging to that account in the desired order.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountId": { "type": "integer" },
                    "ids": { "type": "array", "items": { "type": "integer" }, "minItems": 1 },
                },
                "required": ["accountId", "ids"],
                "additionalProperties": false,
            },
            "annotations": write_ann,
        }),
        json!({
            "name": "list_saved_searches",
            "title": "List saved searches",
            "description": "List saved searches pinned in Mailvern's sidebar with their id, name, query, scope, and local unread count.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": read_only,
        }),
        json!({
            "name": "save_saved_search",
            "title": "Create or update a saved search",
            "description": "Create a new saved search (omit id or pass 0) or update an existing one (pass id from list_saved_searches). Runs right away when App & settings is automatic, or queues for approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "integer", "minimum": 0, "description": "0 or omit to create; existing id to update." },
                    "name": { "type": "string" },
                    "query": { "type": "string", "description": "Mailvern search query (supports operators like from:, has:attachment, is:unread, OR, etc.)." },
                    "scope": scope_schema,
                },
                "required": ["name", "query"],
                "additionalProperties": false,
            },
            "annotations": write_ann,
        }),
        json!({
            "name": "delete_saved_search",
            "title": "Delete a saved search",
            "description": "Remove a saved search by id (from list_saved_searches). Runs right away when App & settings is automatic, or queues for approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "integer" },
                },
                "required": ["id"],
                "additionalProperties": false,
            },
            "annotations": dest_ann,
        }),
    ]
}

pub async fn call(ctx: &Ctx, name: &str, args: Value) -> Option<Result<Out>> {
    Some(match name {
        "get_settings" => get_settings(ctx),
        "update_settings" => update_settings(ctx, args),
        "get_shortcuts" => get_shortcuts(ctx),
        "update_shortcuts" => update_shortcuts(ctx, args),
        "list_accounts" => list_accounts(ctx),
        "add_account" => add_account(ctx, args).await,
        "update_account" => update_account(ctx, args).await,
        "delete_account" => delete_account(ctx, args),
        "reorder_accounts" => reorder_accounts(ctx, args),
        "create_folder" => create_folder(ctx, args).await,
        "rename_folder" => rename_folder(ctx, args).await,
        "delete_folder" => delete_folder(ctx, args),
        "reorder_folders" => reorder_folders(ctx, args),
        "list_saved_searches" => list_saved_searches(ctx),
        "save_saved_search" => save_saved_search(ctx, args),
        "delete_saved_search" => delete_saved_search(ctx, args),
        _ => return None,
    })
}

fn require_settings_mode(ctx: &Ctx) -> Result<AgentSettingsMode> {
    let mode = ctx.engine.agent_permissions()?.settings_mode;
    if !mode.is_enabled() {
        bail!("App & settings access is off. Ask the user to enable it in Mailvern › Settings › Agent access.");
    }
    Ok(mode)
}

fn queue_response(queued_id: i64, summary: &str, detail: Option<&str>) -> Out {
    let mut msg = format!("Queued for approval (#{queued_id}): {summary}.");
    if let Some(d) = detail.filter(|s| !s.is_empty()) {
        msg.push_str(&format!("\n  {d}"));
    }
    msg.push_str("\nTell the user to review and approve it in Mailvern › Settings › Agent access.");
    text(msg)
}

fn plain_text_signature_html(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed
        .lines()
        .map(|l| escape_html(l.trim_end()))
        .collect::<Vec<_>>()
        .join("<br>")
}

fn load_trusted_senders(ctx: &Ctx) -> Vec<String> {
    ctx.engine
        .setting("trusted_senders")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default()
}

// ---------- app & notification settings ----------

const APP_SETTING_KEYS: &[&str] = &[
    "theme",
    "threads",
    "sender_icons",
    "undo_send",
    "remote_images",
    "auto_trust_sent",
    "trusted_senders",
    "badge_mode",
    "sidebar_collapsed",
];

fn get_settings(ctx: &Ctx) -> Result<Out> {
    let _ = require_settings_mode(ctx)?;
    let map = ctx.engine.settings_many(APP_SETTING_KEYS)?;
    let theme = map.get("theme").map(String::as_str).unwrap_or("system");
    let threaded = map.get("threads").map(String::as_str) != Some("off");
    let sender_icons = map.get("sender_icons").map(String::as_str) != Some("off");
    let undo_send: i64 = map
        .get("undo_send")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(10)
        .clamp(0, 120);
    let remote_images = map.get("remote_images").map(String::as_str).unwrap_or("ask");
    let auto_trust_sent = map.get("auto_trust_sent").map(String::as_str) != Some("off");
    let badge_mode = map.get("badge_mode").map(String::as_str).unwrap_or("new");
    let sidebar_collapsed = map.get("sidebar_collapsed").map(String::as_str) == Some("on");
    let trusted: Vec<String> = map
        .get("trusted_senders")
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();

    let trusted_str = if trusted.is_empty() { "none".to_string() } else { trusted.join(", ") };
    let out = [
        format!("Theme: {theme}"),
        format!("Group into conversations (threaded): {}", if threaded { "on" } else { "off" }),
        format!("Show sender logos (senderIcons): {}", if sender_icons { "on" } else { "off" }),
        format!("Undo send window: {} seconds", undo_send),
        format!("Remote images: {remote_images}"),
        format!("Auto-trust sent recipients: {}", if auto_trust_sent { "on" } else { "off" }),
        format!("Trusted senders & domains: {trusted_str}"),
        format!("Default Dock badge (badgeMode): {badge_mode}"),
        format!("Sidebar collapsed: {}", if sidebar_collapsed { "yes" } else { "no" }),
    ]
    .join("\n");
    Ok(text(out))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
struct UpdateSettingsArgs {
    theme: Option<String>,
    threaded: Option<bool>,
    sender_icons: Option<bool>,
    undo_send: Option<i64>,
    remote_images: Option<String>,
    auto_trust_sent: Option<bool>,
    add_trusted_senders: Vec<String>,
    remove_trusted_senders: Vec<String>,
    badge_mode: Option<String>,
    sidebar_collapsed: Option<bool>,
}

fn update_settings(ctx: &Ctx, args: Value) -> Result<Out> {
    let mode = require_settings_mode(ctx)?;
    let a: UpdateSettingsArgs = parse(args)?;
    let mut changes: BTreeMap<String, String> = BTreeMap::new();
    let mut notes: Vec<String> = Vec::new();

    if let Some(t) = &a.theme {
        let v = validate_theme(t)?;
        changes.insert("theme".into(), v.into());
        notes.push(format!("theme → {v}"));
    }
    if let Some(on) = a.threaded {
        changes.insert("threads".into(), if on { "on" } else { "off" }.into());
        notes.push(format!("conversations → {}", if on { "on" } else { "off" }));
    }
    if let Some(on) = a.sender_icons {
        changes.insert("sender_icons".into(), if on { "on" } else { "off" }.into());
        notes.push(format!("sender logos → {}", if on { "on" } else { "off" }));
    }
    if let Some(sec) = a.undo_send {
        let v = validate_undo_send(sec)?;
        changes.insert("undo_send".into(), v.to_string());
        notes.push(if v == 0 { "undo send → off".into() } else { format!("undo send → {v}s") });
    }
    if let Some(rm) = &a.remote_images {
        let v = validate_remote_images(rm)?;
        changes.insert("remote_images".into(), v.into());
        notes.push(format!("remote images → {v}"));
    }
    if let Some(on) = a.auto_trust_sent {
        changes.insert("auto_trust_sent".into(), if on { "on" } else { "off" }.into());
        notes.push(format!("auto-trust sent → {}", if on { "on" } else { "off" }));
    }
    if !a.add_trusted_senders.is_empty() || !a.remove_trusted_senders.is_empty() {
        let mut list = load_trusted_senders(ctx);
        let mut added = Vec::new();
        for raw in &a.add_trusted_senders {
            let entry = validate_trust_entry(raw)?;
            if !list.iter().any(|x| x.eq_ignore_ascii_case(&entry)) {
                list.push(entry.clone());
                added.push(entry);
            }
        }
        let mut removed = Vec::new();
        for raw in &a.remove_trusted_senders {
            let needle = raw.trim().to_ascii_lowercase();
            let before = list.len();
            list.retain(|x| !x.eq_ignore_ascii_case(&needle) && !x.eq_ignore_ascii_case(&format!("@{needle}")));
            if list.len() < before {
                removed.push(raw.trim().to_string());
            }
        }
        changes.insert("trusted_senders".into(), serde_json::to_string(&list)?);
        if !added.is_empty() {
            notes.push(format!("trust {}", added.join(", ")));
        }
        if !removed.is_empty() {
            notes.push(format!("untrust {}", removed.join(", ")));
        }
        if added.is_empty() && removed.is_empty() {
            notes.push("trusted senders unchanged".into());
        }
    }
    if let Some(bm) = &a.badge_mode {
        let v = validate_badge_mode(bm)?;
        changes.insert("badge_mode".into(), v.into());
        notes.push(format!("Dock badge → {v}"));
    }
    if let Some(c) = a.sidebar_collapsed {
        changes.insert("sidebar_collapsed".into(), if c { "on" } else { "off" }.into());
        notes.push(format!("sidebar → {}", if c { "collapsed" } else { "expanded" }));
    }

    if changes.is_empty() {
        bail!("Specify at least one setting to change.");
    }

    let detail = notes.join("; ");
    let summary = if notes.len() == 1 {
        format!("Change setting: {}", notes[0])
    } else {
        format!("Change {} settings", notes.len())
    };
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: None,
        until: None,
        detail: Some(detail.clone()),
    };
    let spec = AgentActionSpec::UpdateSettings { changes: changes.clone() };

    if mode.is_auto() {
        ctx.engine.set_settings_batch(&changes)?;
        let _ = ctx.engine.record_auto_agent_action(None, spec, summary, preview);
        Ok(text(format!("Updated settings: {detail}.")))
    } else {
        let queued = ctx.engine.queue_agent_action(None, spec, summary.clone(), preview)?;
        Ok(queue_response(queued.id, &summary, Some(&detail)))
    }
}

// ---------- shortcuts ----------

fn get_shortcuts(ctx: &Ctx) -> Result<Out> {
    let _ = require_settings_mode(ctx)?;
    let raw = ctx.engine.setting("shortcuts")?;
    let bindings = load_shortcuts(raw.as_deref());
    let lines: Vec<String> = SHORTCUT_ACTIONS
        .iter()
        .map(|&a| {
            let combos = bindings.get(a).cloned().unwrap_or_default();
            let shown = if combos.is_empty() { "(unbound)".into() } else { combos.join(", ") };
            format!("{a}: {shown}")
        })
        .collect();
    Ok(text(format!("Keyboard shortcuts:\n{}", lines.join("\n"))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BindingArg {
    action: String,
    combo: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
struct UpdateShortcutsArgs {
    reset: bool,
    bind: Vec<BindingArg>,
    unbind: Vec<BindingArg>,
    set: BTreeMap<String, Vec<String>>,
}

fn update_shortcuts(ctx: &Ctx, args: Value) -> Result<Out> {
    let mode = require_settings_mode(ctx)?;
    let a: UpdateShortcutsArgs = parse(args)?;
    if !a.reset && a.bind.is_empty() && a.unbind.is_empty() && a.set.is_empty() {
        bail!("Provide reset, bind, unbind, or set.");
    }

    let mut bindings = if a.reset {
        default_shortcuts()
    } else {
        let raw = ctx.engine.setting("shortcuts")?;
        load_shortcuts(raw.as_deref())
    };

    let mut notes = Vec::new();
    if a.reset {
        notes.push("reset to defaults".to_string());
    }

    for (raw_action, raw_combos) in &a.set {
        let action = validate_shortcut_action(raw_action)?;
        let mut normalized = Vec::new();
        for c in raw_combos {
            let combo = validate_shortcut_combo(c)?;
            if !normalized.contains(&combo) {
                // Remove from any other action to avoid conflicts.
                for (other, list) in bindings.iter_mut() {
                    if other != action {
                        list.retain(|x| x != &combo);
                    }
                }
                normalized.push(combo);
            }
        }
        notes.push(format!("{action} = [{}]", normalized.join(", ")));
        bindings.insert(action.to_string(), normalized);
    }

    for b in &a.bind {
        let action = validate_shortcut_action(&b.action)?;
        let combo = validate_shortcut_combo(&b.combo)?;
        for (other, list) in bindings.iter_mut() {
            if other != action {
                list.retain(|x| x != &combo);
            }
        }
        let list = bindings.entry(action.to_string()).or_default();
        if !list.contains(&combo) {
            list.push(combo.clone());
        }
        notes.push(format!("bind {action} ← {combo}"));
    }

    for u in &a.unbind {
        let action = validate_shortcut_action(&u.action)?;
        let combo = validate_shortcut_combo(&u.combo)?;
        if let Some(list) = bindings.get_mut(action) {
            list.retain(|x| x != &combo);
        }
        notes.push(format!("unbind {action} ✕ {combo}"));
    }

    let bindings_json = serde_json::to_string(&bindings)?;
    let detail = notes.join("; ");
    let summary = if a.reset && a.bind.is_empty() && a.unbind.is_empty() && a.set.is_empty() {
        "Reset keyboard shortcuts to defaults".to_string()
    } else {
        "Update keyboard shortcuts".to_string()
    };
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: None,
        until: None,
        detail: Some(detail.clone()),
    };
    let spec = AgentActionSpec::UpdateShortcuts { bindings_json: bindings_json.clone() };

    if mode.is_auto() {
        ctx.engine.set_setting("shortcuts", &bindings_json)?;
        let _ = ctx.engine.record_auto_agent_action(None, spec, summary, preview);
        Ok(text(format!("Updated keyboard shortcuts: {detail}.")))
    } else {
        let queued = ctx.engine.queue_agent_action(None, spec, summary.clone(), preview)?;
        Ok(queue_response(queued.id, &summary, Some(&detail)))
    }
}

// ---------- accounts, signatures & per-account alerts ----------

fn list_accounts(ctx: &Ctx) -> Result<Out> {
    let _ = require_settings_mode(ctx)?;
    let names = Names::load(ctx)?;
    let allowed: Vec<&Account> = names
        .accounts
        .iter()
        .filter(|a| names.perms.is_account_allowed(a.id))
        .collect();
    if allowed.is_empty() {
        return Ok(text("No shared mail accounts found."));
    }
    let blocks: Vec<String> = allowed
        .into_iter()
        .map(|a| {
            let mode = match names.perms.for_account(a.id) {
                mail_core::model::AgentMode::Approval => "ask before acting",
                mail_core::model::AgentMode::Auto => "automatic",
            };
            let badge = if a.badge_mode.is_empty() { "default" } else { a.badge_mode.as_str() };
            let aliases = if a.aliases.is_empty() {
                "none".into()
            } else {
                a.aliases
                    .iter()
                    .map(|al| if al.name.is_empty() { al.email.clone() } else { format!("{} <{}>", al.name, al.email) })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let sig_plain = html_to_text(&a.signature);
            let sig_line = if a.signature.trim().is_empty() {
                "none".into()
            } else {
                format!("{} (HTML: {})", sig_plain.replace('\n', " / "), a.signature)
            };
            [
                format!("Account {} · <{}> · mail mode: {mode}", a.id, a.email),
                format!("  Name: {} · Label: {} · Color: {}", a.name, if a.label.is_empty() { "(none)" } else { &a.label }, if a.color.is_empty() { "(none)" } else { &a.color }),
                format!("  Servers: IMAP {}:{} · SMTP {}:{}", a.imap_host, a.imap_port, a.smtp_host, a.smtp_port),
                format!("  Notifications: banners {} · Dock badge: {badge}", if a.notify { "on" } else { "off" }),
                format!("  Reply-To: {} · Aliases: {aliases}", if a.reply_to.is_empty() { "(none)" } else { &a.reply_to }),
                format!("  Signature: {sig_line}"),
            ]
            .join("\n")
        })
        .collect();
    Ok(text(blocks.join("\n\n")))
}

fn validate_aliases(raw: &[Alias]) -> Result<Vec<Alias>> {
    let mut out = Vec::with_capacity(raw.len());
    for a in raw {
        let email = a.email.trim();
        if email.is_empty() || !email.contains('@') || email.chars().any(char::is_whitespace) {
            bail!("Invalid alias email {:?}", a.email);
        }
        out.push(Alias { name: a.name.trim().to_string(), email: email.to_string() });
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AddAccountArgs {
    email: String,
    password: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    imap_host: Option<String>,
    #[serde(default)]
    imap_port: Option<u16>,
    #[serde(default)]
    smtp_host: Option<String>,
    #[serde(default)]
    smtp_port: Option<u16>,
    #[serde(default)]
    signature: Option<String>,
    #[serde(default)]
    signature_text: Option<String>,
    #[serde(default)]
    aliases: Vec<Alias>,
    #[serde(default)]
    reply_to: Option<String>,
    #[serde(default)]
    notify: Option<bool>,
    #[serde(default)]
    badge_mode: Option<String>,
}

async fn add_account(ctx: &Ctx, args: Value) -> Result<Out> {
    let mode = require_settings_mode(ctx)?;
    let a: AddAccountArgs = parse(args)?;
    let email = a.email.trim().to_string();
    if email.is_empty() || !email.contains('@') || email.chars().any(char::is_whitespace) {
        bail!("Invalid email address {:?}", a.email);
    }
    let password = a.password;
    if password.is_empty() {
        bail!("Password is required to add an account.");
    }
    if ctx.engine.accounts()?.iter().any(|x| x.email.eq_ignore_ascii_case(&email)) {
        bail!("An account for {email} already exists.");
    }

    let (imap_host, imap_port, smtp_host, smtp_port) = match (a.imap_host, a.smtp_host) {
        (Some(ih), Some(sh)) if !ih.trim().is_empty() && !sh.trim().is_empty() => {
            (ih.trim().to_string(), a.imap_port.unwrap_or(993), sh.trim().to_string(), a.smtp_port.unwrap_or(465))
        }
        (ih, sh) => {
            let discovered = ctx.engine.discover_servers(&email).await;
            let final_ih = ih
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| discovered.as_ref().map(|d| d.imap_host.clone()))
                .ok_or_else(|| anyhow!("Couldn't auto-discover IMAP server for {email}; provide imapHost and smtpHost."))?;
            let final_sh = sh
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| discovered.as_ref().map(|d| d.smtp_host.clone()))
                .ok_or_else(|| anyhow!("Couldn't auto-discover SMTP server for {email}; provide imapHost and smtpHost."))?;
            let final_ip = a.imap_port.or_else(|| discovered.as_ref().map(|d| d.imap_port)).unwrap_or(993);
            let final_sp = a.smtp_port.or_else(|| discovered.as_ref().map(|d| d.smtp_port)).unwrap_or(465);
            (final_ih, final_ip, final_sh, final_sp)
        }
    };

    let color = match a.color.as_deref() {
        Some(c) => validate_account_color(c)?,
        None => String::new(),
    };
    let badge_mode = match a.badge_mode.as_deref() {
        Some(b) => validate_account_badge_mode(b)?.to_string(),
        None => String::new(),
    };
    let signature = match (&a.signature, &a.signature_text) {
        (Some(html), _) => sanitize_signature_html(html),
        (None, Some(txt)) => plain_text_signature_html(txt),
        (None, None) => String::new(),
    };
    let aliases = validate_aliases(&a.aliases)?;
    let reply_to = a.reply_to.unwrap_or_default().trim().to_string();
    if !reply_to.is_empty() && (!reply_to.contains('@') || reply_to.chars().any(char::is_whitespace)) {
        bail!("Invalid replyTo address {reply_to:?}");
    }

    let account = Account {
        id: 0,
        name: a.name.unwrap_or_default().trim().to_string(),
        email: email.clone(),
        imap_host: imap_host.clone(),
        imap_port,
        smtp_host: smtp_host.clone(),
        smtp_port,
        color,
        signature,
        position: 0,
        label: a.label.unwrap_or_default().trim().to_string(),
        aliases,
        reply_to,
        notify: a.notify.unwrap_or(true),
        badge_mode,
    };

    let summary = format!("Add account {email}");
    let detail = format!("IMAP {imap_host}:{imap_port} · SMTP {smtp_host}:{smtp_port}");
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: None,
        until: None,
        detail: Some(detail.clone()),
    };

    if mode.is_auto() {
        let saved = ctx.engine.save_account(account, Some(password)).await?;
        let _ = ctx.engine.record_auto_agent_action(
            Some(saved.id),
            AgentActionSpec::AddAccount { account: saved.clone(), password_token: None },
            summary,
            preview,
        );
        Ok(text(format!("Added account {} (<{}>). Sync started.", saved.id, saved.email)))
    } else {
        let token = mail_core::secrets::stage_pending_secret(&password)?;
        let queued = ctx.engine.queue_agent_action(
            None,
            AgentActionSpec::AddAccount { account, password_token: Some(token) },
            summary.clone(),
            preview,
        )?;
        Ok(queue_response(queued.id, &summary, Some(&detail)))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateAccountArgs {
    account_id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    signature: Option<String>,
    #[serde(default)]
    signature_text: Option<String>,
    #[serde(default)]
    aliases: Option<Vec<Alias>>,
    #[serde(default)]
    reply_to: Option<String>,
    #[serde(default)]
    notify: Option<bool>,
    #[serde(default)]
    badge_mode: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    imap_host: Option<String>,
    #[serde(default)]
    imap_port: Option<u16>,
    #[serde(default)]
    smtp_host: Option<String>,
    #[serde(default)]
    smtp_port: Option<u16>,
    #[serde(default)]
    password: Option<String>,
}

async fn update_account(ctx: &Ctx, args: Value) -> Result<Out> {
    let mode = require_settings_mode(ctx)?;
    let a: UpdateAccountArgs = parse(args)?;
    let names = Names::load(ctx)?;
    if !names.perms.is_account_allowed(a.account_id) {
        bail!("Account {} is not shared with agents.", a.account_id);
    }
    let existing = names
        .account(a.account_id)
        .ok_or_else(|| anyhow!("No account {}. Use list_accounts to see accounts.", a.account_id))?;
    let mut updated = existing.clone();
    let mut notes = Vec::new();

    if let Some(name) = a.name {
        updated.name = name.trim().to_string();
        notes.push(format!("name → {:?}", updated.name));
    }
    if let Some(label) = a.label {
        updated.label = label.trim().to_string();
        notes.push(format!("label → {:?}", updated.label));
    }
    if let Some(color) = a.color {
        updated.color = validate_account_color(&color)?;
        notes.push(format!("color → {}", if updated.color.is_empty() { "none" } else { &updated.color }));
    }
    if let Some(sig) = a.signature {
        updated.signature = sanitize_signature_html(&sig);
        notes.push(if updated.signature.is_empty() { "clear signature".into() } else { "update signature".into() });
    } else if let Some(sig_text) = a.signature_text {
        updated.signature = plain_text_signature_html(&sig_text);
        notes.push(if updated.signature.is_empty() { "clear signature".into() } else { "update signature".into() });
    }
    if let Some(aliases) = a.aliases {
        updated.aliases = validate_aliases(&aliases)?;
        notes.push(format!("{} alias{}", updated.aliases.len(), if updated.aliases.len() == 1 { "" } else { "es" }));
    }
    if let Some(rt) = a.reply_to {
        let trimmed = rt.trim().to_string();
        if !trimmed.is_empty() && (!trimmed.contains('@') || trimmed.chars().any(char::is_whitespace)) {
            bail!("Invalid replyTo address {trimmed:?}");
        }
        updated.reply_to = trimmed;
        notes.push(if updated.reply_to.is_empty() { "clear Reply-To".into() } else { format!("Reply-To → {}", updated.reply_to) });
    }
    if let Some(notify) = a.notify {
        updated.notify = notify;
        notes.push(format!("banners → {}", if notify { "on" } else { "off" }));
    }
    if let Some(bm) = a.badge_mode {
        updated.badge_mode = validate_account_badge_mode(&bm)?.to_string();
        notes.push(format!("Dock badge → {}", if updated.badge_mode.is_empty() { "default" } else { &updated.badge_mode }));
    }
    if let Some(email) = a.email {
        let e = email.trim().to_string();
        if e.is_empty() || !e.contains('@') || e.chars().any(char::is_whitespace) {
            bail!("Invalid email address {email:?}");
        }
        if names.accounts.iter().any(|x| x.id != updated.id && x.email.eq_ignore_ascii_case(&e)) {
            bail!("An account for {e} already exists.");
        }
        updated.email = e;
        notes.push(format!("email → {}", updated.email));
    }
    if let Some(ih) = a.imap_host {
        let h = ih.trim().to_string();
        if h.is_empty() {
            bail!("imapHost cannot be empty.");
        }
        updated.imap_host = h;
        notes.push(format!("IMAP host → {}", updated.imap_host));
    }
    if let Some(ip) = a.imap_port {
        if ip == 0 {
            bail!("Invalid imapPort 0.");
        }
        updated.imap_port = ip;
        notes.push(format!("IMAP port → {ip}"));
    }
    if let Some(sh) = a.smtp_host {
        let h = sh.trim().to_string();
        if h.is_empty() {
            bail!("smtpHost cannot be empty.");
        }
        updated.smtp_host = h;
        notes.push(format!("SMTP host → {}", updated.smtp_host));
    }
    if let Some(sp) = a.smtp_port {
        if sp == 0 {
            bail!("Invalid smtpPort 0.");
        }
        updated.smtp_port = sp;
        notes.push(format!("SMTP port → {sp}"));
    }
    let password = a.password.filter(|p| !p.is_empty());
    if password.is_some() {
        notes.push("update password".into());
    }

    if notes.is_empty() {
        bail!("Specify at least one account field to update.");
    }

    let detail = notes.join("; ");
    let summary = format!("Update account {}", existing.email);
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: None,
        until: None,
        detail: Some(detail.clone()),
    };

    if mode.is_auto() {
        let saved = ctx.engine.save_account(updated, password).await?;
        let _ = ctx.engine.record_auto_agent_action(
            Some(saved.id),
            AgentActionSpec::UpdateAccount { account: saved.clone(), password_token: None },
            summary,
            preview,
        );
        Ok(text(format!("Updated account {} (<{}>): {detail}.", saved.id, saved.email)))
    } else {
        let password_token = match password {
            Some(pw) => Some(mail_core::secrets::stage_pending_secret(&pw)?),
            None => None,
        };
        let queued = ctx.engine.queue_agent_action(
            Some(existing.id),
            AgentActionSpec::UpdateAccount { account: updated, password_token },
            summary.clone(),
            preview,
        )?;
        Ok(queue_response(queued.id, &summary, Some(&detail)))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DeleteAccountArgs {
    account_id: i64,
    #[serde(default)]
    reason: Option<String>,
}

fn delete_account(ctx: &Ctx, args: Value) -> Result<Out> {
    let _ = require_settings_mode(ctx)?;
    let a: DeleteAccountArgs = parse(args)?;
    let names = Names::load(ctx)?;
    if !names.perms.is_account_allowed(a.account_id) {
        bail!("Account {} is not shared with agents.", a.account_id);
    }
    let acc = names
        .account(a.account_id)
        .ok_or_else(|| anyhow!("No account {}. Use list_accounts to see accounts.", a.account_id))?;

    let summary = format!("Delete account {}", acc.email);
    let detail = a
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| "Removes local cache, account-scoped rules, and stored Keychain password.".into());
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: None,
        until: None,
        detail: Some(detail.clone()),
    };
    // Deleting an account ALWAYS requires manual user approval, even in Auto mode.
    // Pass `account_id: None` so deleting the account doesn't cascade-delete this audit row.
    let queued = ctx.engine.queue_agent_action(
        None,
        AgentActionSpec::DeleteAccount { id: acc.id },
        summary.clone(),
        preview,
    )?;
    Ok(queue_response(queued.id, &summary, Some(&detail)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReorderAccountsArgs {
    ids: Vec<i64>,
}

fn reorder_accounts(ctx: &Ctx, args: Value) -> Result<Out> {
    let mode = require_settings_mode(ctx)?;
    let a: ReorderAccountsArgs = parse(args)?;
    if a.ids.is_empty() {
        bail!("Provide the ordered list of account ids.");
    }
    let names = Names::load(ctx)?;
    let mut seen = HashSet::new();
    let mut given = Vec::new();
    for &id in &a.ids {
        if !seen.insert(id) {
            bail!("Duplicate account id {id}.");
        }
        if !names.perms.is_account_allowed(id) || names.account(id).is_none() {
            bail!("Account {id} does not exist or is not shared with agents.");
        }
        given.push(id);
    }
    let allowed_count = names.accounts.iter().filter(|x| names.perms.is_account_allowed(x.id)).count();
    if given.len() != allowed_count {
        bail!("Provide all {allowed_count} shared account ids in the desired order.");
    }
    // Preserve any hidden accounts in their existing slots.
    let mut iter = given.iter().copied();
    let full: Vec<i64> = names
        .accounts
        .iter()
        .map(|x| if names.perms.is_account_allowed(x.id) { iter.next().unwrap() } else { x.id })
        .collect();

    let order_label = given
        .iter()
        .filter_map(|&id| names.account(id).map(|x| x.email.as_str()))
        .collect::<Vec<_>>()
        .join(" → ");
    let summary = "Reorder accounts".to_string();
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: None,
        until: None,
        detail: Some(order_label.clone()),
    };
    let spec = AgentActionSpec::ReorderAccounts { ids: full.clone() };

    if mode.is_auto() {
        ctx.engine.reorder_accounts(&full)?;
        let _ = ctx.engine.record_auto_agent_action(None, spec, summary, preview);
        Ok(text(format!("Reordered accounts: {order_label}.")))
    } else {
        let queued = ctx.engine.queue_agent_action(None, spec, summary.clone(), preview)?;
        Ok(queue_response(queued.id, &summary, Some(&order_label)))
    }
}

// ---------- custom folders ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateFolderArgs {
    account_id: i64,
    name: String,
    #[serde(default)]
    parent_id: Option<i64>,
}

async fn create_folder(ctx: &Ctx, args: Value) -> Result<Out> {
    let mode = require_settings_mode(ctx)?;
    let a: CreateFolderArgs = parse(args)?;
    let name = a.name.trim().to_string();
    if name.is_empty() {
        bail!("Folder name cannot be empty.");
    }
    let names = Names::load(ctx)?;
    if !names.perms.is_account_allowed(a.account_id) {
        bail!("Account {} is not shared with agents.", a.account_id);
    }
    let acc = names
        .account(a.account_id)
        .ok_or_else(|| anyhow!("No account {}.", a.account_id))?;
    if let Some(pid) = a.parent_id {
        let parent = names
            .folders
            .iter()
            .find(|f| f.id == pid)
            .ok_or_else(|| anyhow!("No parent folder {pid}."))?;
        if parent.account_id != a.account_id {
            bail!("Parent folder {pid} belongs to a different account.");
        }
    }

    let summary = format!("Create folder “{name}”");
    let detail = match a.parent_id {
        Some(pid) => format!("In {} under {}", acc.email, names.folder(pid)),
        None => format!("In {}", acc.email),
    };
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: Some(name.clone()),
        until: None,
        detail: Some(detail.clone()),
    };
    let spec = AgentActionSpec::CreateFolder {
        account_id: a.account_id,
        name: name.clone(),
        parent_id: a.parent_id,
    };

    if mode.is_auto() {
        let folder = ctx.engine.create_folder(a.account_id, &name, a.parent_id).await?;
        let _ = ctx.engine.record_auto_agent_action(Some(a.account_id), spec, summary, preview);
        Ok(text(format!("Created folder {}: “{}” in {}.", folder.id, folder.name, acc.email)))
    } else {
        let queued = ctx.engine.queue_agent_action(Some(a.account_id), spec, summary.clone(), preview)?;
        Ok(queue_response(queued.id, &summary, Some(&detail)))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RenameFolderArgs {
    folder_id: i64,
    new_name: String,
}

async fn rename_folder(ctx: &Ctx, args: Value) -> Result<Out> {
    let mode = require_settings_mode(ctx)?;
    let a: RenameFolderArgs = parse(args)?;
    let new_name = a.new_name.trim().to_string();
    if new_name.is_empty() {
        bail!("newName cannot be empty.");
    }
    let names = Names::load(ctx)?;
    let folder = names
        .folders
        .iter()
        .find(|f| f.id == a.folder_id)
        .ok_or_else(|| anyhow!("No folder {}.", a.folder_id))?;
    if !names.perms.is_account_allowed(folder.account_id) || !names.perms.is_folder_allowed(folder) {
        bail!("Folder {} is not shared with agents.", a.folder_id);
    }
    if folder.role.is_some() {
        bail!("Standard folders ({}) cannot be renamed.", folder.name);
    }

    let summary = format!("Rename folder “{}” to “{new_name}”", folder.name);
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: Some(new_name.clone()),
        until: None,
        detail: Some(names.folder(folder.id)),
    };
    let spec = AgentActionSpec::RenameFolder {
        folder_id: a.folder_id,
        new_name: new_name.clone(),
    };

    if mode.is_auto() {
        ctx.engine.rename_folder(a.folder_id, &new_name).await?;
        let _ = ctx.engine.record_auto_agent_action(Some(folder.account_id), spec, summary, preview);
        Ok(text(format!("Renamed folder “{}” to “{new_name}”.", folder.name)))
    } else {
        let queued = ctx.engine.queue_agent_action(Some(folder.account_id), spec, summary.clone(), preview)?;
        Ok(queue_response(queued.id, &summary, None))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DeleteFolderArgs {
    folder_id: i64,
    #[serde(default)]
    reason: Option<String>,
}

fn delete_folder(ctx: &Ctx, args: Value) -> Result<Out> {
    let _ = require_settings_mode(ctx)?;
    let a: DeleteFolderArgs = parse(args)?;
    let names = Names::load(ctx)?;
    let folder = names
        .folders
        .iter()
        .find(|f| f.id == a.folder_id)
        .ok_or_else(|| anyhow!("No folder {}.", a.folder_id))?;
    if !names.perms.is_account_allowed(folder.account_id) || !names.perms.is_folder_allowed(folder) {
        bail!("Folder {} is not shared with agents.", a.folder_id);
    }
    if folder.role.is_some() {
        bail!("Standard folders ({}) cannot be deleted.", folder.name);
    }

    let summary = format!("Delete folder “{}”", folder.name);
    let detail = a
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| format!("Deletes custom folder {} on the mail server.", names.folder(folder.id)));
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: Some(folder.name.clone()),
        until: None,
        detail: Some(detail.clone()),
    };
    // Deleting a folder ALWAYS requires manual user approval, even in Auto mode.
    let queued = ctx.engine.queue_agent_action(
        Some(folder.account_id),
        AgentActionSpec::DeleteFolder { folder_id: a.folder_id },
        summary.clone(),
        preview,
    )?;
    Ok(queue_response(queued.id, &summary, Some(&detail)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReorderFoldersArgs {
    account_id: i64,
    ids: Vec<i64>,
}

fn reorder_folders(ctx: &Ctx, args: Value) -> Result<Out> {
    let mode = require_settings_mode(ctx)?;
    let a: ReorderFoldersArgs = parse(args)?;
    if a.ids.is_empty() {
        bail!("Provide folder ids to reorder.");
    }
    let names = Names::load(ctx)?;
    if !names.perms.is_account_allowed(a.account_id) {
        bail!("Account {} is not shared with agents.", a.account_id);
    }
    let mut seen = HashSet::new();
    for &fid in &a.ids {
        if !seen.insert(fid) {
            bail!("Duplicate folder id {fid}.");
        }
        let Some(f) = names.folders.iter().find(|x| x.id == fid && x.account_id == a.account_id) else {
            bail!("Folder {fid} does not belong to account {}.", a.account_id);
        };
        if !names.perms.is_folder_allowed(f) {
            bail!("Folder {fid} is not shared with agents.");
        }
    }
    // Keep any folders not mentioned in their relative order afterwards.
    let mut full = a.ids.clone();
    for f in names.folders.iter().filter(|x| x.account_id == a.account_id) {
        if !seen.contains(&f.id) {
            full.push(f.id);
        }
    }

    let acc_email = names.account(a.account_id).map(|x| x.email.as_str()).unwrap_or("account");
    let summary = format!("Reorder folders in {acc_email}");
    let order_label = a
        .ids
        .iter()
        .filter_map(|&fid| names.folders.iter().find(|x| x.id == fid).map(|x| x.name.as_str()))
        .collect::<Vec<_>>()
        .join(" → ");
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: None,
        until: None,
        detail: Some(order_label.clone()),
    };
    let spec = AgentActionSpec::ReorderFolders { account_id: a.account_id, ids: full.clone() };

    if mode.is_auto() {
        ctx.engine.reorder_folders(a.account_id, &full)?;
        let _ = ctx.engine.record_auto_agent_action(Some(a.account_id), spec, summary, preview);
        Ok(text(format!("Reordered folders in {acc_email}: {order_label}.")))
    } else {
        let queued = ctx.engine.queue_agent_action(Some(a.account_id), spec, summary.clone(), preview)?;
        Ok(queue_response(queued.id, &summary, Some(&order_label)))
    }
}

// ---------- saved searches ----------

fn describe_scope(scope: &SearchScope, names: &Names) -> String {
    match scope {
        SearchScope::All => "All mailboxes".into(),
        SearchScope::Account { account_id } => names
            .account(*account_id)
            .map(|a| format!("Account {}", a.email))
            .unwrap_or_else(|| format!("Account {account_id}")),
        SearchScope::Unified { role } => format!("All {role}"),
        SearchScope::Folder { folder_id } => names.folder(*folder_id),
    }
}

fn format_saved_search(s: &SavedSearch, names: &Names) -> String {
    let unread = if s.unread > 0 { format!(" · {} unread", s.unread) } else { String::new() };
    format!(
        "Saved search {} “{}” ({}{unread})\n  Query: {}",
        s.id,
        s.name,
        describe_scope(&s.scope, names),
        s.query
    )
}

fn list_saved_searches(ctx: &Ctx) -> Result<Out> {
    let _ = require_settings_mode(ctx)?;
    let items = ctx.engine.saved_searches()?;
    if items.is_empty() {
        return Ok(text("No saved searches yet."));
    }
    let names = Names::load(ctx)?;
    let lines: Vec<String> = items.iter().map(|s| format_saved_search(s, &names)).collect();
    Ok(text(format!("{} saved searches:\n\n{}", items.len(), lines.join("\n\n"))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScopeArg {
    kind: String,
    #[serde(default)]
    account_id: Option<i64>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    folder_id: Option<i64>,
}

impl ScopeArg {
    fn into_scope(self, names: &Names) -> Result<SearchScope> {
        match self.kind.as_str() {
            "all" => Ok(SearchScope::All),
            "account" => {
                let id = self.account_id.ok_or_else(|| anyhow!("scope.accountId is required when kind is 'account'"))?;
                if !names.perms.is_account_allowed(id) || names.account(id).is_none() {
                    bail!("Account {id} does not exist or is not shared with agents.");
                }
                Ok(SearchScope::Account { account_id: id })
            }
            "unified" => {
                let role = self
                    .role
                    .as_deref()
                    .map(str::trim)
                    .filter(|r| UNIFIED_ROLES.contains(r))
                    .ok_or_else(|| anyhow!("scope.role must be one of {}", UNIFIED_ROLES.join(", ")))?;
                Ok(SearchScope::Unified { role: role.to_string() })
            }
            "folder" => {
                let fid = self.folder_id.ok_or_else(|| anyhow!("scope.folderId is required when kind is 'folder'"))?;
                let folder = names
                    .folders
                    .iter()
                    .find(|f| f.id == fid)
                    .ok_or_else(|| anyhow!("No folder {fid}."))?;
                if !names.perms.is_folder_allowed(folder) {
                    bail!("Folder {fid} is not shared with agents.");
                }
                Ok(SearchScope::Folder { folder_id: fid })
            }
            other => bail!("Unknown scope.kind {other:?}"),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SaveSavedSearchArgs {
    #[serde(default)]
    id: i64,
    name: String,
    query: String,
    #[serde(default)]
    scope: Option<ScopeArg>,
}

fn save_saved_search(ctx: &Ctx, args: Value) -> Result<Out> {
    let mode = require_settings_mode(ctx)?;
    let a: SaveSavedSearchArgs = parse(args)?;
    let name = a.name.trim().to_string();
    let query = a.query.trim().to_string();
    if name.is_empty() {
        bail!("Give the saved search a name.");
    }
    if query.is_empty() {
        bail!("Enter a search query.");
    }
    if a.id > 0 && !ctx.engine.saved_searches()?.iter().any(|s| s.id == a.id) {
        bail!("No saved search {}. Use list_saved_searches to see saved searches.", a.id);
    }
    let names = Names::load(ctx)?;
    let scope = match a.scope {
        Some(s) => s.into_scope(&names)?,
        None => SearchScope::All,
    };

    let summary = if a.id > 0 {
        format!("Update saved search “{name}”")
    } else {
        format!("Save search “{name}”")
    };
    let detail = format!("{} · {}", describe_scope(&scope, &names), query);
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: None,
        until: None,
        detail: Some(detail.clone()),
    };
    let spec = AgentActionSpec::SaveSavedSearch {
        id: a.id,
        name: name.clone(),
        query: query.clone(),
        scope: scope.clone(),
    };

    if mode.is_auto() {
        let saved = ctx.engine.save_saved_search(a.id, &name, &query, &scope)?;
        let _ = ctx.engine.record_auto_agent_action(None, spec, summary, preview);
        Ok(text(format!("Saved.\n\n{}", format_saved_search(&saved, &names))))
    } else {
        let queued = ctx.engine.queue_agent_action(None, spec, summary.clone(), preview)?;
        Ok(queue_response(queued.id, &summary, Some(&detail)))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteSavedSearchArgs {
    id: i64,
}

fn delete_saved_search(ctx: &Ctx, args: Value) -> Result<Out> {
    let mode = require_settings_mode(ctx)?;
    let a: DeleteSavedSearchArgs = parse(args)?;
    let existing = ctx
        .engine
        .saved_searches()?
        .into_iter()
        .find(|s| s.id == a.id)
        .ok_or_else(|| anyhow!("No saved search {}.", a.id))?;

    let summary = format!("Delete saved search “{}”", existing.name);
    let detail = existing.query.clone();
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: None,
        until: None,
        detail: Some(detail.clone()),
    };
    let spec = AgentActionSpec::DeleteSavedSearch { id: a.id };

    if mode.is_auto() {
        ctx.engine.delete_saved_search(a.id)?;
        let _ = ctx.engine.record_auto_agent_action(None, spec, summary, preview);
        Ok(text(format!("Deleted saved search {} “{}”.", a.id, existing.name)))
    } else {
        let queued = ctx.engine.queue_agent_action(None, spec, summary.clone(), preview)?;
        Ok(queue_response(queued.id, &summary, Some(&detail)))
    }
}
