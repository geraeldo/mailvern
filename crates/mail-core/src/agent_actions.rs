//! Agent permission resolution and pending/recent agent actions queue on `Engine`.

use super::{now, Engine};
use crate::model::*;
use anyhow::{anyhow, Result};

/// Settings key for the global default MCP permission mode ("approval" | "auto").
pub const AGENT_MODE_KEY: &str = "mcp_mode";
/// Settings key for MCP access to app, account, shortcut, folder, and AI settings ("off" | "approval" | "auto").
pub const AGENT_SETTINGS_MODE_KEY: &str = "mcp_settings_mode";
/// Maximum resolved (non-pending) agent action rows retained for the activity log.
const MAX_RESOLVED_HISTORY: usize = 200;

impl Engine {
    /// Current global default + per-account MCP permission overrides, settings mode, and account/folder allowlists.
    pub fn agent_permissions(&self) -> Result<AgentPermissions> {
        let default_mode = self
            .db
            .setting(AGENT_MODE_KEY)?
            .as_deref()
            .map(AgentMode::parse)
            .unwrap_or_default();
        let settings_mode = self
            .db
            .setting(AGENT_SETTINGS_MODE_KEY)?
            .as_deref()
            .map(AgentSettingsMode::parse)
            .unwrap_or_default();
        let account_modes = self.db.agent_account_modes()?;
        let disabled_accounts = self.db.agent_disabled_accounts()?;
        let folder_overrides = self.db.agent_folder_overrides()?;
        Ok(AgentPermissions {
            default_mode,
            settings_mode,
            account_modes,
            disabled_accounts,
            folder_overrides,
        })
    }

    /// Sets the global default MCP permission mode.
    pub fn set_agent_default_mode(&self, mode: AgentMode) -> Result<()> {
        self.db.set_setting(AGENT_MODE_KEY, mode.as_str())
    }

    /// Sets MCP access level for app, account, shortcut, folder, and AI settings.
    pub fn set_agent_settings_mode(&self, mode: AgentSettingsMode) -> Result<()> {
        self.db.set_setting(AGENT_SETTINGS_MODE_KEY, mode.as_str())
    }

    /// Sets or clears (`None` = follow default) a per-account MCP permission override.
    pub fn set_agent_account_mode(&self, account_id: i64, mode: Option<AgentMode>) -> Result<()> {
        // Ensure the account exists before inserting a foreign-key row.
        self.db.account(account_id)?;
        self.db.set_agent_account_mode(account_id, mode)
    }

    /// Enables or hides an entire account from MCP agents.
    pub fn set_agent_account_allowed(&self, account_id: i64, allowed: bool) -> Result<()> {
        self.db.account(account_id)?;
        self.db.set_agent_account_allowed(account_id, allowed)
    }

    /// Overrides whether MCP agents can read a folder (`None` restores the default:
    /// Spam/Trash hidden, all other folders readable).
    pub fn set_agent_folder_allowed(&self, folder_id: i64, allowed: Option<bool>) -> Result<()> {
        self.db.folder(folder_id)?;
        self.db.set_agent_folder_allowed(folder_id, allowed)
    }

    /// Checks whether an MCP agent may read `message_id`.
    /// Checks every folder copy of the same `(account_id, message_id)` so Gmail's All Mail
    /// never exposes a message that also sits in Spam, Trash, or another hidden folder.
    pub fn is_message_agent_readable(&self, message_id: i64) -> Result<MessageReadability> {
        let copies = self.db.message_folder_copies(message_id)?;
        if copies.is_empty() {
            return Ok(MessageReadability::Denied);
        }
        let perms = self.agent_permissions()?;
        let mut spam_trash_block: Option<(i64, i64, String)> = None;
        for (account_id, folder_id, role) in copies {
            if !perms.is_account_allowed(account_id) {
                return Ok(MessageReadability::Denied);
            }
            let allowed = perms
                .folder_overrides
                .get(&folder_id)
                .copied()
                .unwrap_or(!AgentPermissions::is_spam_or_trash_role(role.as_deref()));
            if !allowed {
                if let Some(r) = role.filter(|r| r == "junk" || r == "trash") {
                    spam_trash_block = Some((account_id, folder_id, r));
                } else {
                    return Ok(MessageReadability::Denied);
                }
            }
        }
        match spam_trash_block {
            Some((account_id, folder_id, role)) => Ok(MessageReadability::HiddenSpamTrash { account_id, folder_id, role }),
            None => Ok(MessageReadability::Allowed),
        }
    }

    fn emit_agent_actions_changed(&self) {
        let pending = self.db.pending_agent_actions_count().unwrap_or(0);
        let _ = self.events.send(Event::AgentActionsChanged { pending });
    }

    /// Emits an event so the UI can show an Undo toast when an agent sends mail in Auto mode.
    pub fn notify_agent_sent(&self, outbox_id: i64, account_id: i64, subject: String, to: Vec<String>) {
        let _ = self.events.send(Event::AgentSent { outbox_id, account_id, subject, to });
    }

    /// Adds a validated agent action to the pending approval queue and notifies the UI.
    pub fn queue_agent_action(
        &self,
        account_id: Option<i64>,
        spec: AgentActionSpec,
        summary: String,
        preview: AgentActionPreview,
    ) -> Result<AgentAction> {
        let payload = serde_json::to_string(&spec)?;
        let preview_json = serde_json::to_string(&preview)?;
        let id = self.db.insert_agent_action(
            account_id,
            spec.kind(),
            &summary,
            &payload,
            &preview_json,
            "pending",
            now(),
            None,
        )?;
        self.emit_agent_actions_changed();
        self.db.agent_action(id)?.ok_or_else(|| anyhow!("Failed to load queued agent action"))
    }

    /// Logs an action that ran immediately in Auto mode for the Recent activity list.
    pub fn record_auto_agent_action(
        &self,
        account_id: Option<i64>,
        spec: AgentActionSpec,
        summary: String,
        preview: AgentActionPreview,
    ) -> Result<()> {
        let payload = serde_json::to_string(&spec)?;
        let preview_json = serde_json::to_string(&preview)?;
        let t = now();
        self.db.insert_agent_action(
            account_id,
            spec.kind(),
            &summary,
            &payload,
            &preview_json,
            "auto",
            t,
            Some(t),
        )?;
        let _ = self.db.prune_resolved_agent_actions(MAX_RESOLVED_HISTORY);
        self.emit_agent_actions_changed();
        Ok(())
    }

    /// Pending actions (oldest first) followed by up to `recent_limit` resolved/auto actions.
    pub fn agent_actions(&self, recent_limit: usize) -> Result<Vec<AgentAction>> {
        self.db.agent_actions(recent_limit)
    }

    pub fn pending_agent_actions_count(&self) -> Result<usize> {
        self.db.pending_agent_actions_count()
    }

    /// Approves and executes a pending agent action.
    pub async fn approve_agent_action(&self, id: i64) -> Result<AgentAction> {
        let action = self.db.agent_action(id)?.ok_or_else(|| anyhow!("No pending action {id}"))?;
        if action.status != "pending" {
            return Err(anyhow!("Action {id} has already been {}", action.status));
        }
        let outcome = self.execute_agent_action(&action.spec).await;
        let t = now();
        match outcome {
            Ok(()) => {
                self.db.resolve_agent_action(id, "approved", None, t)?;
                let _ = self.db.prune_resolved_agent_actions(MAX_RESOLVED_HISTORY);
                self.emit_agent_actions_changed();
                Ok(self.db.agent_action(id)?.unwrap_or(AgentAction {
                    status: "approved".into(),
                    error: None,
                    resolved_at: Some(t),
                    ..action
                }))
            }
            Err(e) => {
                let msg = format!("{e:#}");
                let _ = self.db.resolve_agent_action(id, "failed", Some(&msg), t);
                let _ = self.db.prune_resolved_agent_actions(MAX_RESOLVED_HISTORY);
                self.emit_agent_actions_changed();
                Err(e)
            }
        }
    }

    /// Rejects a pending agent action without executing it (and discards any staged pending secret).
    pub fn reject_agent_action(&self, id: i64) -> Result<()> {
        let staged = self
            .db
            .agent_action(id)?
            .and_then(|a| a.spec.staged_secret_token().map(String::from));
        if !self.db.resolve_agent_action(id, "rejected", None, now())? {
            return Err(anyhow!("No pending action {id}"));
        }
        if let Some(token) = staged {
            crate::secrets::discard_pending_secret(&token);
        }
        let _ = self.db.prune_resolved_agent_actions(MAX_RESOLVED_HISTORY);
        self.emit_agent_actions_changed();
        Ok(())
    }

    /// Approves every pending agent action in FIFO order. One failure doesn't stop the rest.
    pub async fn approve_all_agent_actions(&self) -> Result<BatchOutcome> {
        let ids = self.db.pending_agent_action_ids()?;
        let mut out = BatchOutcome::default();
        for id in ids {
            match self.approve_agent_action(id).await {
                Ok(_) => out.succeeded += 1,
                Err(e) => {
                    out.failed += 1;
                    out.errors.push(format!("{e:#}"));
                }
            }
        }
        Ok(out)
    }

    /// Rejects every pending agent action. Returns how many were rejected.
    pub fn reject_all_agent_actions(&self) -> Result<usize> {
        let staged_tokens: Vec<String> = self
            .db
            .agent_actions(0)?
            .into_iter()
            .filter_map(|a| a.spec.staged_secret_token().map(String::from))
            .collect();
        let n = self.db.reject_all_pending_agent_actions(now())?;
        for token in staged_tokens {
            crate::secrets::discard_pending_secret(&token);
        }
        let _ = self.db.prune_resolved_agent_actions(MAX_RESOLVED_HISTORY);
        self.emit_agent_actions_changed();
        Ok(n)
    }

    fn live_ids(&self, ids: &[i64]) -> Vec<i64> {
        ids.iter().copied().filter(|id| self.db.locate(*id).is_ok()).collect()
    }

    async fn execute_agent_action(&self, spec: &AgentActionSpec) -> Result<()> {
        match spec {
            AgentActionSpec::MarkSeen { ids, seen } => {
                let live = self.live_ids(ids);
                if live.is_empty() {
                    return Err(anyhow!("Those messages are no longer available"));
                }
                self.set_seen(&live, *seen)
            }
            AgentActionSpec::SetFlagged { ids, flagged } => {
                let live = self.live_ids(ids);
                if live.is_empty() {
                    return Err(anyhow!("Those messages are no longer available"));
                }
                self.set_flagged(&live, *flagged)
            }
            AgentActionSpec::Archive { ids } => {
                let live = self.live_ids(ids);
                if live.is_empty() {
                    return Err(anyhow!("Those messages are no longer available"));
                }
                self.archive(&live)
            }
            AgentActionSpec::Trash { ids } => {
                let live: Vec<i64> = self
                    .live_ids(ids)
                    .into_iter()
                    .filter(|id| self.message_folder_role(*id).ok().and_then(|(_, _, r)| r).as_deref() != Some("trash"))
                    .collect();
                if live.is_empty() {
                    return Err(anyhow!("Those messages are already in Trash or no longer available"));
                }
                self.move_to_trash_only(&live)?;
                Ok(())
            }
            AgentActionSpec::Junk { ids, junk } => {
                let live = self.live_ids(ids);
                if live.is_empty() {
                    return Err(anyhow!("Those messages are no longer available"));
                }
                if *junk { self.junk(&live) } else { self.not_junk(&live) }
            }
            AgentActionSpec::MoveTo { ids, folder_id } => {
                let live = self.live_ids(ids);
                if live.is_empty() {
                    return Err(anyhow!("Those messages are no longer available"));
                }
                self.move_to(&live, *folder_id)
            }
            AgentActionSpec::Snooze { ids, until } => {
                if *until <= now() {
                    return Err(anyhow!("The snooze time has already passed"));
                }
                let live = self.live_ids(ids);
                if live.is_empty() {
                    return Err(anyhow!("Those messages are no longer available"));
                }
                self.snooze(&live, *until)
            }
            AgentActionSpec::Unsnooze { ids } => {
                let live = self.live_ids(ids);
                if live.is_empty() {
                    return Err(anyhow!("Those messages are no longer available"));
                }
                self.unsnooze(&live)
            }
            AgentActionSpec::DeleteDraft { account_id, message_id } => self.delete_draft(*account_id, message_id),
            AgentActionSpec::CreateRule { rule } => {
                let mut r = rule.clone();
                r.id = 0;
                self.save_rule_with_approval(r, true, true)?;
                Ok(())
            }
            AgentActionSpec::UpdateRule { rule } => {
                // Ensure the rule still exists before updating.
                self.rule(rule.id)?;
                self.save_rule_with_approval(rule.clone(), true, true)?;
                Ok(())
            }
            AgentActionSpec::DeleteRule { id } => self.delete_rule(*id),
            AgentActionSpec::AllowFolders { folder_ids } => {
                let perms = self.agent_permissions()?;
                let mut granted = 0usize;
                for &fid in folder_ids {
                    if let Ok((acc_id, _, _)) = self.db.folder(fid) {
                        if perms.is_account_allowed(acc_id) {
                            self.db.set_agent_folder_allowed(fid, Some(true))?;
                            granted += 1;
                        }
                    }
                }
                if granted == 0 {
                    return Err(anyhow!("Those folders are no longer available"));
                }
                Ok(())
            }
            AgentActionSpec::SendMail { .. } => Err(anyhow!("SendMail actions cannot be executed from the queue")),
            AgentActionSpec::UpdateSettings { changes } => self.set_settings_batch(changes),
            AgentActionSpec::UpdateShortcuts { bindings_json } => self.set_setting("shortcuts", bindings_json),
            AgentActionSpec::AddAccount { account, password_token } => {
                let Some(tok) = password_token.as_deref() else {
                    return Err(anyhow!("Missing staged password for new account"));
                };
                let pw = crate::secrets::take_pending_secret(tok)?;
                self.save_account(account.clone(), Some(pw)).await?;
                Ok(())
            }
            AgentActionSpec::UpdateAccount { account, password_token } => {
                let pw = match password_token.as_deref() {
                    Some(tok) => Some(crate::secrets::take_pending_secret(tok)?),
                    None => None,
                };
                self.save_account(account.clone(), pw).await?;
                Ok(())
            }
            AgentActionSpec::DeleteAccount { id } => self.delete_account(*id),
            AgentActionSpec::ReorderAccounts { ids } => self.reorder_accounts(ids),
            AgentActionSpec::CreateFolder { account_id, name, parent_id } => {
                self.create_folder(*account_id, name, *parent_id).await?;
                Ok(())
            }
            AgentActionSpec::RenameFolder { folder_id, new_name } => {
                self.rename_folder(*folder_id, new_name).await
            }
            AgentActionSpec::DeleteFolder { folder_id } => self.delete_folder(*folder_id).await,
            AgentActionSpec::ReorderFolders { account_id, ids } => self.reorder_folders(*account_id, ids),
            AgentActionSpec::SaveSavedSearch { id, name, query, scope } => {
                self.save_saved_search(*id, name, query, scope)?;
                Ok(())
            }
            AgentActionSpec::DeleteSavedSearch { id } => self.delete_saved_search(*id),
            AgentActionSpec::UpdateAiSettings { changes } => self.apply_ai_settings_batch(changes),
            AgentActionSpec::SetAiKey { provider, clear, key_token } => {
                if *clear {
                    self.set_ai_key("", Some(provider))
                } else {
                    let Some(tok) = key_token.as_deref() else {
                        return Err(anyhow!("Missing staged API key for {provider}"));
                    };
                    let key = crate::secrets::take_pending_secret(tok)?;
                    self.set_ai_key(&key, Some(provider))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_engine() -> (Engine, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("mailvern-agent-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let engine = Engine::open(&dir.join("mailvern.db")).unwrap();
        (engine, dir)
    }

    fn acc(email: &str) -> Account {
        Account {
            id: 0,
            name: "Alex".into(),
            email: email.into(),
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 465,
            color: String::new(),
            signature: String::new(),
            position: 0,
            label: String::new(),
            ..Default::default()
        }
    }

    #[test]
    fn permission_resolution_supports_default_and_per_account_overrides() {
        let (engine, dir) = temp_engine();
        let a1 = engine.seed(&acc("work@acme.co"), &[("INBOX", Some("inbox"), vec![])]).unwrap();
        let a2 = engine.seed(&acc("personal@me.co"), &[("INBOX", Some("inbox"), vec![])]).unwrap();

        // Default is Approval for all accounts.
        let p = engine.agent_permissions().unwrap();
        assert_eq!(p.default_mode, AgentMode::Approval);
        assert_eq!(p.for_account(a1), AgentMode::Approval);
        assert_eq!(p.for_account(a2), AgentMode::Approval);
        assert!(!p.any_auto(&[a1, a2]));
        assert!(!p.all_auto(&[a1, a2]));

        // Override only personal to Auto.
        engine.set_agent_account_mode(a2, Some(AgentMode::Auto)).unwrap();
        let p = engine.agent_permissions().unwrap();
        assert_eq!(p.for_account(a1), AgentMode::Approval);
        assert_eq!(p.for_account(a2), AgentMode::Auto);
        assert!(p.any_auto(&[a1, a2]));
        assert!(!p.all_auto(&[a1, a2]));

        // Flip default to Auto, keep work pinned to Approval.
        engine.set_agent_default_mode(AgentMode::Auto).unwrap();
        engine.set_agent_account_mode(a1, Some(AgentMode::Approval)).unwrap();
        engine.set_agent_account_mode(a2, None).unwrap();
        let p = engine.agent_permissions().unwrap();
        assert_eq!(p.for_account(a1), AgentMode::Approval);
        assert_eq!(p.for_account(a2), AgentMode::Auto);
        assert!(!p.all_auto(&[a1, a2]));

        // Clear work override: now every account is Auto.
        engine.set_agent_account_mode(a1, None).unwrap();
        let p = engine.agent_permissions().unwrap();
        assert!(p.all_auto(&[a1, a2]));
        assert_eq!(p.settings_mode, AgentSettingsMode::Off);
        assert!(!p.settings_mode.is_enabled());

        // Settings mode transitions persist and resolve independently of account modes.
        engine.set_agent_settings_mode(AgentSettingsMode::Approval).unwrap();
        let p = engine.agent_permissions().unwrap();
        assert_eq!(p.settings_mode, AgentSettingsMode::Approval);
        assert!(p.settings_mode.is_enabled() && !p.settings_mode.is_auto());

        engine.set_agent_settings_mode(AgentSettingsMode::Auto).unwrap();
        let p = engine.agent_permissions().unwrap();
        assert_eq!(p.settings_mode, AgentSettingsMode::Auto);
        assert!(p.settings_mode.is_enabled() && p.settings_mode.is_auto());

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn settings_accounts_and_saved_searches_emit_live_events() {
        let (engine, dir) = temp_engine();
        let mut rx = engine.subscribe();

        engine.set_setting("theme", "dark").unwrap();
        assert!(matches!(rx.try_recv(), Ok(Event::SettingsChanged { keys }) if keys == vec!["theme"]));

        // Internal/restricted MCP settings do not spam SettingsChanged events.
        engine.set_setting(AGENT_SETTINGS_MODE_KEY, "auto").unwrap();
        assert!(rx.try_recv().is_err());

        let a1 = engine.seed(&acc("work@acme.co"), &[("INBOX", Some("inbox"), vec![])]).unwrap();
        engine.set_account_alerts(a1, false, "off").unwrap();
        assert!(matches!(rx.try_recv(), Ok(Event::AccountsChanged)));

        engine.reorder_accounts(&[a1]).unwrap();
        assert!(matches!(rx.try_recv(), Ok(Event::AccountsChanged)));

        let saved = engine.save_saved_search(0, "Unread", "is:unread", &SearchScope::All).unwrap();
        assert!(matches!(rx.try_recv(), Ok(Event::SavedSearchesChanged)));

        engine.delete_saved_search(saved.id).unwrap();
        assert!(matches!(rx.try_recv(), Ok(Event::SavedSearchesChanged)));

        let fetched = engine.settings_many(&["theme", "missing_key"]).unwrap();
        assert_eq!(fetched.get("theme").map(String::as_str), Some("dark"));
        assert!(!fetched.contains_key("missing_key"));

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn move_to_trash_only_refuses_messages_already_in_trash() {
        let (engine, dir) = temp_engine();
        let raw = b"From: Maya <maya@x.io>\r\nSubject: Hi\r\nMessage-ID: <1@x.io>\r\n\r\nHello";
        let _a = engine
            .seed(&acc("work@acme.co"), &[("INBOX", Some("inbox"), vec![raw]), ("Trash", Some("trash"), vec![raw])])
            .unwrap();
        let trash_folder = engine.folders().unwrap().into_iter().find(|f| f.role.as_deref() == Some("trash")).unwrap();
        let msgs = engine.messages(&View::Folder { folder_id: trash_folder.id }, None, 0, 10, false).unwrap();
        assert_eq!(msgs.len(), 1);
        let err = engine.move_to_trash_only(&[msgs[0].id]).unwrap_err().to_string();
        assert!(err.contains("already in Trash"), "{err}");
        // Message is still untouched in Trash.
        assert_eq!(engine.messages(&View::Folder { folder_id: trash_folder.id }, None, 0, 10, false).unwrap().len(), 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn queue_approve_reject_and_expired_snooze_work() {
        let (engine, dir) = temp_engine();
        let a1 = engine.seed(&acc("work@acme.co"), &[("INBOX", Some("inbox"), vec![])]).unwrap();

        let rule = Rule {
            id: 0,
            name: "Forward receipts".into(),
            enabled: true,
            account_id: Some(a1),
            folder_scope: RuleFolderScope::default(),
            match_all: true,
            conditions: vec![RuleCondition { field: RuleField::Subject, op: RuleOp::Contains, value: "receipt".into() }],
            exceptions: vec![],
            actions: vec![RuleAction::Forward { to: vec!["acc@acme.co".into()] }],
            stop: false,
            origin: "agent".into(),
            needs_approval: false,
            paused_reason: None,
        };
        let queued = engine
            .queue_agent_action(Some(a1), AgentActionSpec::CreateRule { rule }, "Add rule “Forward receipts”".into(), AgentActionPreview::default())
            .unwrap();
        assert_eq!(engine.pending_agent_actions_count().unwrap(), 1);
        assert!(engine.rules().unwrap().is_empty());

        // Approving saves the rule live without waiting for a second approval.
        let done = engine.approve_agent_action(queued.id).await.unwrap();
        assert_eq!(done.status, "approved");
        assert_eq!(engine.pending_agent_actions_count().unwrap(), 0);
        let saved = engine.rules().unwrap();
        assert_eq!(saved.len(), 1);
        assert!(saved[0].enabled && !saved[0].needs_approval && saved[0].origin == "agent");

        // Rejecting leaves the rule intact.
        let del = engine
            .queue_agent_action(Some(a1), AgentActionSpec::DeleteRule { id: saved[0].id }, "Remove rule".into(), AgentActionPreview::default())
            .unwrap();
        engine.reject_agent_action(del.id).unwrap();
        assert_eq!(engine.rules().unwrap().len(), 1);

        // Expired snooze fails cleanly and marks the action failed.
        let snooze = engine
            .queue_agent_action(Some(a1), AgentActionSpec::Snooze { ids: vec![1], until: 100 }, "Snooze".into(), AgentActionPreview::default())
            .unwrap();
        let err = engine.approve_agent_action(snooze.id).await.unwrap_err().to_string();
        assert!(err.contains("already passed"), "{err}");
        let all = engine.agent_actions(10).unwrap();
        assert_eq!(all.iter().find(|x| x.id == snooze.id).unwrap().status, "failed");

        std::fs::remove_dir_all(dir).ok();
    }
}
