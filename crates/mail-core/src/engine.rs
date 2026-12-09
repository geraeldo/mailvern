use crate::db::{Db, DueSnooze, OutboxRow, PendingOpPayload};
use crate::model::*;
use crate::netwatch::{self, NetworkSignal};
use crate::worker::{idle_loop, Cmd, Worker};
use crate::icons::{self, Icon, Outcome};
use crate::{imap, parse, secrets, smtp};
use anyhow::{anyhow, Result};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, Notify};
use tokio::task::JoinHandle;

/// Setting keys for the Dock badge.
const BADGE_MODE: &str = "badge_mode";
const BADGE_SEEN: &str = "badge_seen_id";
/// Seconds a sent message waits in the outbox so it can be undone ("0" sends at once).
const UNDO_SEND: &str = "undo_send";
const UNDO_SEND_DEFAULT: i64 = 10;
/// "off" stops Mailvern from looking up sender pictures.
const SENDER_ICONS: &str = "sender_icons";

type Workers = Arc<Mutex<HashMap<i64, Handle>>>;
type GroupedIds = HashMap<(i64, i64), Vec<(i64, u32)>>;
pub type SeedFolder<'a> = (&'a str, Option<&'a str>, Vec<&'a [u8]>);
pub type CancelledSend = (Outgoing, Vec<(String, Vec<u8>)>);

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn worker_tx(workers: &Workers, account_id: i64) -> Option<mpsc::UnboundedSender<Cmd>> {
    workers.lock().unwrap_or_else(|e| e.into_inner()).get(&account_id).map(|h| h.tx.clone())
}

struct Handle {
    tx: mpsc::UnboundedSender<Cmd>,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

#[path = "rule_runner.rs"]
mod rule_runner;

#[path = "agent_actions.rs"]
mod agent_actions;

pub use agent_actions::{AGENT_MODE_KEY, AGENT_SETTINGS_MODE_KEY};

/// Bounded byte-capped LRU cache for inline `cid:` image parts served over `mailvern-cid://`.
const CID_CACHE_MAX_BYTES: usize = 16 * 1024 * 1024;
const CID_CACHE_MAX_ENTRIES: usize = 256;

#[derive(Default)]
struct CidCache {
    map: HashMap<(i64, usize), (String, Vec<u8>, u64)>,
    bytes: usize,
    tick: u64,
}

impl CidCache {
    fn get(&mut self, msg_id: i64, part_idx: usize) -> Option<(String, Vec<u8>)> {
        let entry = self.map.get_mut(&(msg_id, part_idx))?;
        self.tick += 1;
        entry.2 = self.tick;
        Some((entry.0.clone(), entry.1.clone()))
    }

    fn insert(&mut self, msg_id: i64, part_idx: usize, mime: String, data: Vec<u8>) {
        if data.len() > CID_CACHE_MAX_BYTES {
            return;
        }
        if let Some(prev) = self.map.remove(&(msg_id, part_idx)) {
            self.bytes = self.bytes.saturating_sub(prev.1.len());
        }
        self.tick += 1;
        let len = data.len();
        self.map.insert((msg_id, part_idx), (mime, data, self.tick));
        self.bytes += len;
        while self.bytes > CID_CACHE_MAX_BYTES || self.map.len() > CID_CACHE_MAX_ENTRIES {
            let Some(oldest) = self.map.iter().min_by_key(|(_, v)| v.2).map(|(k, _)| *k) else {
                break;
            };
            if let Some(removed) = self.map.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(removed.1.len());
            }
        }
    }

    fn clear(&mut self) {
        self.map.clear();
        self.bytes = 0;
    }
}

/// The public API the UI talks to. Every read is served from the local database.
/// Cloning is cheap: clones share everything.
#[derive(Clone)]
pub struct Engine {
    db: Arc<Db>,
    events: broadcast::Sender<Event>,
    workers: Workers,
    /// Wakes the scheduler when the outbox or snoozes change.
    wake: Arc<Notify>,
    /// Fetches sender pictures; made on first use (None if the system DNS setup can't be read).
    /// Shared by clones, so there is one fetcher.
    icons: Arc<std::sync::OnceLock<Option<Arc<icons::Fetcher>>>>,
    /// Wakes the rule runner when new Inbox mail is queued for it.
    rules_wake: Arc<Notify>,
    /// Short-lived RAM cache of inline `cid:` raster images for instant `mailvern-cid://` loads.
    cid_cache: Arc<Mutex<CidCache>>,
    /// Broadcasts OS network interface changes so dead IMAP sockets abort immediately.
    network: NetworkSignal,
}

impl Engine {
    pub fn open(db_path: &Path) -> Result<Self> {
        let (events, _) = broadcast::channel(256);
        Ok(Engine {
            db: Arc::new(Db::open(db_path)?),
            events,
            workers: Arc::new(Mutex::new(HashMap::new())),
            wake: Arc::new(Notify::new()),
            icons: Arc::new(std::sync::OnceLock::new()),
            rules_wake: Arc::new(Notify::new()),
            cid_cache: Arc::new(Mutex::new(CidCache::default())),
            network: NetworkSignal::new(),
        })
    }

    /// Adds an account with folders (path, role, raw messages) as a sync would have stored
    /// them, without a mail server. For tests and demos of code built on the engine.
    #[doc(hidden)]
    pub fn seed(&self, account: &Account, folders: &[SeedFolder<'_>]) -> Result<i64> {
        let id = self.db.save_account(account)?;
        for (path, role, messages) in folders {
            let folder_id = self.db.upsert_folder(id, path, path, *role)?;
            for (i, raw) in messages.iter().enumerate() {
                let uid = i as u32 + 1;
                let header = parse::parse_header(uid, raw, i % 2 == 0, false, raw.len() as u32, now() - 3600 * (messages.len() - i) as i64);
                self.db.insert_messages(id, folder_id, &[header])?;
                self.db.store_body(folder_id, uid, raw, &parse::body_info(raw))?;
            }
        }
        Ok(id)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Starts a worker for every account (staggered so multi-account launches don't storm
    /// Keychain, TLS, SQLite, and UI events simultaneously). Must be called inside a Tokio runtime.
    pub fn start(&self) -> Result<()> {
        for (i, acc) in self.db.accounts()?.into_iter().enumerate() {
            self.start_account_delayed(acc, Duration::from_millis(i as u64 * 150));
        }
        tokio::spawn(scheduler(self.db.clone(), self.events.clone(), self.workers.clone(), self.wake.clone()));
        tokio::spawn(self.clone().rule_runner());
        self.start_network_monitor();
        Ok(())
    }

    fn start_network_monitor(&self) {
        let rt = tokio::runtime::Handle::current();
        let network = self.network.clone();
        let events = self.events.clone();
        let workers = self.workers.clone();
        let wake = self.wake.clone();
        let online_seq = Arc::new(AtomicU64::new(0));
        netwatch::spawn_monitor(move |change| {
            if change.route_changed {
                network.bump();
            }
            if change.has_route {
                let seq = online_seq.fetch_add(1, Ordering::SeqCst) + 1;
                let online_seq = online_seq.clone();
                let network = network.clone();
                let events = events.clone();
                let workers = workers.clone();
                let wake = wake.clone();
                rt.spawn(async move {
                    // Debounce rapid IPv4/IPv6/DNS bursts during Wi-Fi association/DHCP.
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    if online_seq.load(Ordering::SeqCst) != seq {
                        return;
                    }
                    network.mark_online();
                    wake.notify_one();
                    let _ = events.send(Event::NetworkOnline);
                    for h in workers.lock().unwrap_or_else(|e| e.into_inner()).values() {
                        let _ = h.tx.send(Cmd::FlushOps);
                    }
                });
            }
        });
    }

    fn start_account(&self, acc: Account) {
        self.start_account_delayed(acc, Duration::ZERO);
    }

    fn start_account_delayed(&self, acc: Account, delay: Duration) {
        let acc_id = acc.id;
        let (tx, rx) = mpsc::unbounded_channel();
        let last_inbox_write_ms = Arc::new(AtomicI64::new(0));
        let worker = Worker::new(
            acc.clone(),
            self.db.clone(),
            self.events.clone(),
            self.rules_wake.clone(),
            last_inbox_write_ms.clone(),
            self.network.clone(),
            rx,
        );
        let mut tasks = vec![tokio::spawn(worker.run())];
        if delay.is_zero() {
            let _ = tx.send(Cmd::SyncAll { force: false });
            tasks.push(tokio::spawn(idle_loop(
                acc,
                self.db.clone(),
                last_inbox_write_ms,
                self.network.clone(),
                tx.clone(),
            )));
        } else {
            let tx_sync = tx.clone();
            tasks.push(tokio::spawn(async move {
                tokio::time::sleep(delay).await;
                let _ = tx_sync.send(Cmd::SyncAll { force: false });
            }));
            let db = self.db.clone();
            let network = self.network.clone();
            let tx_idle = tx.clone();
            let idle_delay = delay + Duration::from_millis(250);
            tasks.push(tokio::spawn(async move {
                tokio::time::sleep(idle_delay).await;
                idle_loop(acc, db, last_inbox_write_ms, network, tx_idle).await;
            }));
        }
        self.workers.lock().unwrap_or_else(|e| e.into_inner()).insert(acc_id, Handle { tx, tasks });
    }

    fn send_cmd(&self, account_id: i64, cmd: Cmd) -> Result<()> {
        let w = self.workers.lock().unwrap_or_else(|e| e.into_inner());
        let h = w.get(&account_id).ok_or_else(|| anyhow!("Account is not running"))?;
        h.tx.send(cmd).map_err(|_| anyhow!("Account worker stopped"))
    }

    pub fn sync_now(&self) {
        for h in self.workers.lock().unwrap_or_else(|e| e.into_inner()).values() {
            let _ = h.tx.send(Cmd::SyncAll { force: true });
        }
    }

    /// Checks every folder of one account.
    pub fn sync_account(&self, account_id: i64) -> Result<()> {
        self.send_cmd(account_id, Cmd::SyncAll { force: true })
    }

    /// Checks just the folders behind a view (one folder, or one role across accounts).
    pub fn sync_view(&self, view: &View) -> Result<()> {
        for (acc, folder_id) in self.view_folders(view)? {
            self.send_cmd(acc, Cmd::SyncFolder { folder_id, from_idle: false })?;
        }
        Ok(())
    }

    // ---------- accounts ----------

    pub fn accounts(&self) -> Result<Vec<Account>> {
        self.db.accounts()
    }

    pub async fn test_account(&self, acc: &Account, password: Option<String>) -> Result<()> {
        let pw = match password.filter(|p| !p.is_empty()) {
            Some(p) => p,
            None => secrets::get(&acc.email)?,
        };
        let mut s = imap::connect(&acc.imap_host, acc.imap_port, &acc.email, &pw).await?;
        let _ = s.logout().await;
        smtp::test(acc, &pw).await
    }

    /// Saves settings, stores a new password if given, and restarts that account's sync.
    pub async fn save_account(&self, acc: Account, password: Option<String>) -> Result<Account> {
        let mut password = password.filter(|p| !p.is_empty());
        let is_new = acc.id == 0;
        if is_new && password.is_none() {
            return Err(anyhow!("Password required"));
        }
        // Reject duplicate addresses before touching the Keychain so a failed
        // UNIQUE constraint can't overwrite another account's stored password.
        if self.db.accounts()?.iter().any(|a| a.id != acc.id && a.email.eq_ignore_ascii_case(&acc.email)) {
            return Err(anyhow!("An account for {} already exists", acc.email));
        }
        let old = if is_new { None } else { Some(self.db.account(acc.id)?) };
        let old_email = old.as_ref().map(|o| o.email.clone()).filter(|e| *e != acc.email);
        let connection_changed = match &old {
            None => true,
            Some(o) => {
                o.email != acc.email
                    || o.imap_host != acc.imap_host
                    || o.imap_port != acc.imap_port
                    || o.smtp_host != acc.smtp_host
                    || o.smtp_port != acc.smtp_port
            }
        };
        // The Keychain entry is keyed by email; carry it over when the address changes.
        if password.is_none() {
            if let Some(prev) = &old_email {
                password = Some(secrets::get(prev)?);
            }
        }
        if password.is_some() || connection_changed {
            self.test_account(&acc, password.clone()).await?;
        }
        if let Some(pw) = &password {
            secrets::set(&acc.email, pw)?;
        }
        let id = self.db.save_account(&acc)?;
        if let Some(prev) = old_email {
            secrets::delete(&prev);
        }
        let saved = self.db.account(id)?;
        if password.is_some() || connection_changed {
            self.workers.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            self.start_account(saved.clone());
        }
        let _ = self.events.send(Event::AccountsChanged);
        Ok(saved)
    }

    pub fn reorder_accounts(&self, ids: &[i64]) -> Result<()> {
        self.db.reorder_accounts(ids)?;
        let _ = self.events.send(Event::AccountsChanged);
        Ok(())
    }

    /// Updates an account's desktop notification toggle and Dock badge override immediately
    /// (without re-testing IMAP/SMTP credentials).
    pub fn set_account_alerts(&self, account_id: i64, notify: bool, badge_mode: &str) -> Result<()> {
        let mode = crate::settings::validate_account_badge_mode(badge_mode)?;
        self.db.set_account_alerts(account_id, notify, mode)?;
        let _ = self.events.send(Event::AccountsChanged);
        Ok(())
    }

    pub fn reorder_folders(&self, account_id: i64, ids: &[i64]) -> Result<()> {
        self.db.reorder_folders(account_id, ids)?;
        let _ = self.events.send(Event::Changed { account_id, folder_id: None });
        Ok(())
    }

    pub async fn create_folder(&self, account_id: i64, name: &str, parent_id: Option<i64>) -> Result<Folder> {
        let (tx, rx) = oneshot::channel();
        self.send_cmd(account_id, Cmd::CreateFolder { name: name.to_string(), parent_id, reply: tx })?;
        tokio::time::timeout(Duration::from_secs(30), rx)
            .await
            .map_err(|_| anyhow!("Timed out creating folder"))?
            .map_err(|_| anyhow!("Account worker stopped"))?
    }

    pub async fn rename_folder(&self, folder_id: i64, new_name: &str) -> Result<()> {
        let (account_id, _, role) = self.db.folder(folder_id)?;
        if role.is_some() {
            return Err(anyhow!("Standard folders can't be renamed"));
        }
        let (tx, rx) = oneshot::channel();
        self.send_cmd(account_id, Cmd::RenameFolder { folder_id, new_name: new_name.to_string(), reply: tx })?;
        tokio::time::timeout(Duration::from_secs(30), rx)
            .await
            .map_err(|_| anyhow!("Timed out renaming folder"))?
            .map_err(|_| anyhow!("Account worker stopped"))?
    }

    pub async fn delete_folder(&self, folder_id: i64) -> Result<()> {
        let (account_id, _, role) = self.db.folder(folder_id)?;
        if role.is_some() {
            return Err(anyhow!("Standard folders can't be deleted"));
        }
        let (tx, rx) = oneshot::channel();
        self.send_cmd(account_id, Cmd::DeleteFolder { folder_id, reply: tx })?;
        tokio::time::timeout(Duration::from_secs(30), rx)
            .await
            .map_err(|_| anyhow!("Timed out deleting folder"))?
            .map_err(|_| anyhow!("Account worker stopped"))?
    }

    /// Permanently empties Trash or Junk (a single folder, or unified Trash/Junk across accounts).
    pub fn empty_folder(&self, view: &View) -> Result<()> {
        let folders: Vec<(i64, i64)> = match view {
            View::Folder { folder_id } => {
                let (acc, _, role) = self.db.folder(*folder_id)?;
                if !matches!(role.as_deref(), Some("trash") | Some("junk")) {
                    return Err(anyhow!("Only Trash and Junk folders can be emptied"));
                }
                vec![(acc, *folder_id)]
            }
            View::Unified { role } if matches!(role.as_str(), "trash" | "junk") => self.view_folders(view)?,
            _ => return Err(anyhow!("Only Trash and Junk folders can be emptied")),
        };
        let t = now();
        for (acc, folder_id) in folders {
            self.db.clear_folder_messages(folder_id)?;
            self.db.enqueue_pending_op(acc, folder_id, &PendingOpPayload::EmptyFolder, &[], t)?;
            self.send_cmd(acc, Cmd::FlushOps)?;
            let _ = self.events.send(Event::Changed { account_id: acc, folder_id: Some(folder_id) });
        }
        Ok(())
    }

    /// Permanently deletes messages from the server without moving them to Trash.
    pub fn permanent_delete(&self, ids: &[i64]) -> Result<()> {
        let g = self.group_ids(ids)?;
        let mut deleted = Vec::new();
        let mut changed = Vec::new();
        let t = now();
        for ((acc, folder_id), msgs) in g {
            let uids: Vec<u32> = msgs.iter().map(|m| m.1).collect();
            self.db.enqueue_pending_op(acc, folder_id, &PendingOpPayload::Delete, &uids, t)?;
            self.send_cmd(acc, Cmd::FlushOps)?;
            deleted.extend(msgs.iter().map(|m| m.0));
            changed.push((acc, folder_id));
        }
        self.db.delete_messages(&deleted)?;
        for (account_id, folder_id) in changed {
            let _ = self.events.send(Event::Changed { account_id, folder_id: Some(folder_id) });
        }
        Ok(())
    }

    pub fn delete_account(&self, id: i64) -> Result<()> {
        let acc = self.db.account(id)?;
        self.workers.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        self.cid_cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.db.delete_account(id)?;
        secrets::delete(&acc.email);
        let _ = self.events.send(Event::AccountsChanged);
        Ok(())
    }

    // ---------- reading ----------

    pub fn folders(&self) -> Result<Vec<Folder>> {
        self.db.folders()
    }

    /// A page of a view. `threaded` gives one row per conversation.
    pub fn messages(&self, view: &View, query: Option<&str>, offset: i64, limit: i64, threaded: bool) -> Result<Vec<MessageSummary>> {
        match query {
            None if threaded => self.db.list_threads(view, offset, limit),
            _ => self.db.list(view, query, offset, limit),
        }
    }

    /// The whole conversation a message belongs to, oldest first.
    pub fn thread(&self, id: i64) -> Result<Vec<MessageSummary>> {
        self.db.thread(id)
    }

    /// Fetches older mail from the server for the folders behind a view.
    /// Returns how many messages arrived; 0 means the start of every folder was reached.
    pub async fn load_older(&self, view: &View) -> Result<usize> {
        let folders = self.view_folders(view)?;
        let waits = folders.into_iter().filter_map(|(account_id, folder_id)| {
            let (tx, rx) = oneshot::channel();
            self.send_cmd(account_id, Cmd::FetchOlder { folder_id, reply: tx }).ok()?;
            Some(async move {
                match tokio::time::timeout(Duration::from_secs(120), rx).await {
                    Ok(Ok(Ok(n))) => Ok(n),
                    Ok(Ok(Err(e))) => Err(e),
                    _ => Err(anyhow!("Timed out loading older mail")),
                }
            })
        });
        let results = futures::future::join_all(waits).await;
        let mut total = 0;
        let mut first_err = None;
        for r in results {
            match r {
                Ok(n) => total += n,
                Err(e) => first_err = first_err.or(Some(e)),
            }
        }
        match (total, first_err) {
            (0, Some(e)) => Err(e),
            _ => Ok(total),
        }
    }

    /// (account, folder) pairs behind a view.
    fn view_folders(&self, view: &View) -> Result<Vec<(i64, i64)>> {
        Ok(match view {
            View::Unified { role } => self
                .db
                .folders()?
                .into_iter()
                .filter(|f| f.role.as_deref() == Some(role.as_str()))
                .map(|f| (f.account_id, f.id))
                .collect(),
            View::Folder { folder_id } => vec![(self.db.folder(*folder_id)?.0, *folder_id)],
            View::Smart { account_id, .. } => self
                .db
                .folders()?
                .into_iter()
                .filter(|f| {
                    account_id.is_none_or(|a| f.account_id == a)
                        && f.role.as_deref() == Some("inbox")
                })
                .map(|f| (f.account_id, f.id))
                .collect(),
        })
    }

    pub fn smart_counts(&self) -> Result<SmartCounts> {
        self.db.smart_counts()
    }

    pub fn search(&self, query: &str, scope: &SearchScope) -> Result<Vec<MessageSummary>> {
        let parsed = crate::search::parse_search_query(query, scope);
        if parsed.has_operators || parsed.has_boolean {
            let Some(expr) = parsed.expr else {
                return Ok(vec![]);
            };
            return self.db.search_expr(&expr, scope, parsed.has_in_scope, 300);
        }
        self.db.search(query, scope, 300)
    }

    /// Auto-discovers IMAP/SMTP servers for an email address (domain HTTPS autoconfig, ISPDB, DNS MX/SRV).
    pub async fn discover_servers(&self, email: &str) -> Option<DiscoveredServers> {
        crate::autoconfig::discover(email).await
    }

    /// Saved searches with live local unread counts.
    pub fn saved_searches(&self) -> Result<Vec<SavedSearch>> {
        let mut items = self.db.saved_searches()?;
        for s in &mut items {
            let parsed = crate::search::parse_search_query(&s.query, &s.scope);
            s.unread = match parsed.expr {
                Some(expr) => self.db.count_search_expr_unread(&expr, &s.scope, parsed.has_in_scope).unwrap_or(0),
                None => 0,
            };
        }
        Ok(items)
    }

    pub fn save_saved_search(&self, id: i64, name: &str, query: &str, scope: &SearchScope) -> Result<SavedSearch> {
        let mut saved = self.db.save_saved_search(id, name, query, scope)?;
        let parsed = crate::search::parse_search_query(&saved.query, &saved.scope);
        saved.unread = match parsed.expr {
            Some(expr) => self.db.count_search_expr_unread(&expr, &saved.scope, parsed.has_in_scope).unwrap_or(0),
            None => 0,
        };
        let _ = self.events.send(Event::SavedSearchesChanged);
        Ok(saved)
    }

    pub fn delete_saved_search(&self, id: i64) -> Result<()> {
        self.db.delete_saved_search(id)?;
        let _ = self.events.send(Event::SavedSearchesChanged);
        Ok(())
    }

    pub fn reorder_saved_searches(&self, ids: &[i64]) -> Result<()> {
        self.db.reorder_saved_searches(ids)?;
        let _ = self.events.send(Event::SavedSearchesChanged);
        Ok(())
    }

    /// Asks the servers behind a scope, which also finds mail never downloaded and words in
    /// bodies not cached yet. Hits are stored locally; returns them newest first.
    pub async fn search_server(&self, query: &str, scope: &SearchScope) -> Result<Vec<MessageSummary>> {
        let parsed = crate::search::parse_search_query(query, scope);
        if parsed.has_operators || parsed.has_boolean {
            if !crate::search::has_criteria(&parsed.query) {
                return Ok(vec![]);
            }
            let mut q = parsed.query;
            q.limit = Some(300);
            let (res, server_err) = self.query_mail_server(&q).await?;
            if res.rows.is_empty() {
                if let Some(err) = server_err {
                    return Err(anyhow!(err));
                }
            }
            if parsed.has_boolean {
                if let Some(expr) = parsed.expr {
                    return self.db.search_expr(&expr, scope, parsed.has_in_scope, 300);
                }
            }
            return Ok(res.rows);
        }
        let terms = imap::search_terms(query);
        if terms.is_empty() {
            return Ok(vec![]);
        }
        let accounts: Vec<i64> = self.workers.lock().unwrap_or_else(|e| e.into_inner()).keys().copied().collect();
        // Each account with the folders to search there (None: wherever the mail could be).
        let targets: Vec<(i64, Option<Vec<i64>>)> = match scope {
            SearchScope::All => accounts.into_iter().map(|a| (a, None)).collect(),
            SearchScope::Account { account_id } => accounts.into_iter().filter(|a| a == account_id).map(|a| (a, None)).collect(),
            SearchScope::Unified { role } => self.role_targets(role)?,
            SearchScope::Folder { folder_id } => vec![(self.db.folder(*folder_id)?.0, Some(vec![*folder_id]))],
        };
        let ids = self.ask_servers(&imap::search_criteria(&terms), targets).await?;
        let mut rows = self.db.summaries(&ids)?;
        rows.sort_by(|a, b| b.date.cmp(&a.date).then(b.id.cmp(&a.id)));
        rows.dedup_by_key(|r| r.id);
        Ok(rows)
    }

    /// Each account with the folders of a standard role there.
    fn role_targets(&self, role: &str) -> Result<Vec<(i64, Option<Vec<i64>>)>> {
        let mut by_account: HashMap<i64, Vec<i64>> = HashMap::new();
        for f in self.db.folders()?.into_iter().filter(|f| f.role.as_deref() == Some(role)) {
            by_account.entry(f.account_id).or_default().push(f.id);
        }
        Ok(by_account.into_iter().map(|(a, f)| (a, Some(f))).collect())
    }

    /// Runs a SEARCH on each target account (in its folders, or wherever the mail could be).
    /// Hits not cached yet are stored. Fails only when every server failed.
    async fn ask_servers(&self, criteria: &str, targets: Vec<(i64, Option<Vec<i64>>)>) -> Result<Vec<i64>> {
        let waits = targets.into_iter().filter_map(|(acc, folders)| {
            let (tx, rx) = oneshot::channel();
            self.send_cmd(acc, Cmd::Search { criteria: criteria.to_string(), folders, reply: tx }).ok()?;
            Some(async move {
                match tokio::time::timeout(Duration::from_secs(60), rx).await {
                    Ok(Ok(r)) => r,
                    _ => Err(anyhow!("Timed out searching the server")),
                }
            })
        });
        let mut ids = Vec::new();
        let mut first_err = None;
        for r in futures::future::join_all(waits).await {
            match r {
                Ok(found) => ids.extend(found),
                Err(e) => first_err = first_err.or(Some(e)),
            }
        }
        if ids.is_empty() {
            if let Some(e) = first_err {
                return Err(e);
            }
        }
        Ok(ids)
    }

    /// Structured search over the local cache.
    pub fn query_mail(&self, q: &MailQuery) -> Result<MailQueryResult> {
        self.db.query_mail(q)
    }

    /// Structured search that first asks the mail servers, so mail never downloaded (and words in
    /// bodies not cached yet) is found too. Returns the local query including those hits, and
    /// the server error if every server failed (the local results are still returned).
    pub async fn query_mail_server(&self, q: &MailQuery) -> Result<(MailQueryResult, Option<String>)> {
        let mut q = q.clone();
        let mut server_error = None;
        if let Some(criteria) = imap::query_criteria(&q) {
            let accounts: Vec<i64> = self.workers.lock().unwrap_or_else(|e| e.into_inner()).keys().copied().collect();
            let targets: Vec<(i64, Option<Vec<i64>>)> = if let Some(allowed) = &q.allowed_folders {
                if allowed.is_empty() {
                    Vec::new()
                } else {
                    let allowed_set: std::collections::HashSet<i64> = allowed.iter().copied().collect();
                    let role_filter = q.role.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
                    let mut by_acc: HashMap<i64, Vec<i64>> = HashMap::new();
                    for f in self.db.folders()? {
                        if !allowed_set.contains(&f.id) {
                            continue;
                        }
                        if q.account_id.is_some_and(|a| a != f.account_id) {
                            continue;
                        }
                        if q.folder_id.is_some_and(|fid| fid != f.id) {
                            continue;
                        }
                        if let Some(ref r) = role_filter {
                            if f.role.as_deref() != Some(r.as_str()) {
                                continue;
                            }
                        }
                        by_acc.entry(f.account_id).or_default().push(f.id);
                    }
                    by_acc.into_iter().map(|(a, fs)| (a, Some(fs))).collect()
                }
            } else if let Some(folder_id) = q.folder_id {
                vec![(self.db.folder(folder_id)?.0, Some(vec![folder_id]))]
            } else if let Some(role) = q.role.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase) {
                self.role_targets(&role)?.into_iter().filter(|(a, _)| q.account_id.is_none_or(|x| x == *a)).collect()
            } else {
                accounts.into_iter().filter(|a| q.account_id.is_none_or(|x| x == *a)).map(|a| (a, None)).collect()
            };
            match self.ask_servers(&criteria, targets).await {
                Ok(ids) => q.server_hits = ids,
                Err(e) => server_error = Some(format!("{e:#}")),
            }
        }
        Ok((self.db.query_mail(&q)?, server_error))
    }

    /// Counts matching messages per sender, domain, month, year, folder or account.
    pub fn group_mail(&self, q: &MailQuery, by: &str) -> Result<(i64, Vec<MailGroup>)> {
        self.db.group_mail(q, by)
    }

    pub fn summaries(&self, ids: &[i64]) -> Result<Vec<MessageSummary>> {
        self.db.summaries(ids)
    }

    /// The text (or image) inside an attachment, for the AI tools.
    pub async fn attachment_content(&self, id: i64, index: usize, offset: usize, max_chars: usize) -> Result<AttachmentContent> {
        let raw = self.raw(id).await?;
        tokio::task::spawn_blocking(move || crate::extract::attachment_content(&raw, index, offset, max_chars))
            .await
            .map_err(|_| anyhow!("Reading the attachment failed"))?
    }

    /// The Dock badge number, per the global "badge_mode" default and each account's override:
    /// "new" (default) counts unread inbox mail that arrived since the app was last focused,
    /// so mail you mark unread to handle later doesn't badge; "all" counts all unread inbox
    /// mail; "off" shows nothing.
    pub fn badge_count(&self) -> Result<i64> {
        let default_mode = match self.db.setting(BADGE_MODE)?.as_deref() {
            Some("all") => "all",
            Some("off") => "off",
            _ => "new",
        };
        let accounts = self.db.accounts()?;
        if accounts.is_empty() {
            return Ok(0);
        }
        let mut seen_mark: Option<i64> = None;
        let mut total = 0i64;
        for acc in accounts {
            let mode = match acc.badge_mode.as_str() {
                "new" | "all" | "off" => acc.badge_mode.as_str(),
                _ => default_mode,
            };
            match mode {
                "off" => {}
                "all" => total += self.db.account_inbox_unread(acc.id)?,
                _ => {
                    let seen = match seen_mark {
                        Some(s) => s,
                        None => {
                            let max = self.db.max_message_id()?;
                            let saved = self.db.setting(BADGE_SEEN)?.and_then(|s| s.parse::<i64>().ok());
                            let s = match saved {
                                Some(v) if v <= max => v,
                                _ => {
                                    self.db.set_setting(BADGE_SEEN, &max.to_string())?;
                                    max
                                }
                            };
                            seen_mark = Some(s);
                            s
                        }
                    };
                    total += self.db.account_inbox_unread_after(acc.id, seen)?;
                }
            }
        }
        Ok(total)
    }

    /// Records that the user has looked at the app: everything stored so far stops being "new".
    pub fn mark_badge_seen(&self) -> Result<()> {
        let max = self.db.max_message_id()?;
        self.db.set_setting(BADGE_SEEN, &max.to_string())
    }

    async fn raw(&self, id: i64) -> Result<Vec<u8>> {
        if let Some(raw) = self.db.body(id)? {
            return Ok(raw);
        }
        let (account_id, folder_id, _, uid) = self.db.locate(id)?;
        let (tx, rx) = oneshot::channel();
        self.send_cmd(account_id, Cmd::FetchBody { folder_id, uid, replies: vec![tx] })?;
        tokio::time::timeout(Duration::from_secs(135), rx)
            .await
            .map_err(|_| anyhow!("Timed out loading message"))?
            .map_err(|_| anyhow!("Account worker stopped"))??;
        self.db.body(id)?.ok_or_else(|| anyhow!("Message unavailable"))
    }

    fn build_detail_from_parsed(&self, id: i64, mut p: parse::ParsedBody) -> Result<MessageDetail> {
        let (summary, to, cc, reply_to, message_id, references, in_reply_to, list_id) = self.db.summary(id)?;
        if let Some(inv) = p.calendar_invite.as_mut() {
            if let Ok(Some(saved)) = self.db.ics_rsvp(summary.account_id, &inv.uid) {
                inv.my_status = Some(saved);
            } else if let Ok(acc) = self.db.account(summary.account_id) {
                let mut mine = vec![acc.email.to_ascii_lowercase()];
                mine.extend(acc.aliases.iter().map(|a| a.email.to_ascii_lowercase()));
                if let Some(att) = inv.attendees.iter().find(|a| mine.iter().any(|m| m.eq_ignore_ascii_case(&a.email))) {
                    inv.my_status = Some(att.status.clone());
                }
            }
        }
        Ok(MessageDetail {
            summary,
            to,
            cc,
            bcc: p.bcc,
            reply_to,
            message_id,
            in_reply_to,
            references,
            html: p.html,
            text: p.text,
            attachments: p.attachments,
            list_id,
            warnings: p.warnings,
            calendar_invite: p.calendar_invite,
        })
    }

    fn cache_inline_parts(&self, msg_id: i64, parts: Vec<parse::InlineCidPart>) {
        if parts.is_empty() {
            return;
        }
        let mut cache = self.cid_cache.lock().unwrap_or_else(|e| e.into_inner());
        for (part_idx, mime, bytes) in parts {
            cache.insert(msg_id, part_idx, mime, bytes);
        }
    }

    fn build_detail(&self, id: i64, raw: &[u8]) -> Result<MessageDetail> {
        let (p, parts) = parse::display_for_message(id, raw);
        self.cache_inline_parts(id, parts);
        self.build_detail_from_parsed(id, p)
    }

    /// Returns `(mime, bytes)` for an inline raster image part served over `mailvern-cid://`.
    /// Hits the bounded RAM cache populated by `message()` / `cached_message()`, falling back to SQLite.
    pub fn cid_image(&self, message_id: i64, part_index: usize) -> Option<(String, Vec<u8>)> {
        if let Some(hit) = self.cid_cache.lock().unwrap_or_else(|e| e.into_inner()).get(message_id, part_index) {
            return Some(hit);
        }
        let raw = self.db.body(message_id).ok().flatten()?;
        let (mime, bytes) = parse::inline_cid_image(&raw, part_index)?;
        self.cid_cache.lock().unwrap_or_else(|e| e.into_inner()).insert(message_id, part_index, mime.clone(), bytes.clone());
        Some((mime, bytes))
    }

    /// Sends an iMIP RSVP reply (`ACCEPTED`, `TENTATIVE`, or `DECLINED`) to the organizer of a calendar invite.
    pub async fn rsvp_invite(&self, id: i64, status: &str) -> Result<String> {
        let norm = match status.trim().to_ascii_uppercase().as_str() {
            "ACCEPTED" | "ACCEPT" => "ACCEPTED",
            "TENTATIVE" | "MAYBE" => "TENTATIVE",
            "DECLINED" | "DECLINE" => "DECLINED",
            other => return Err(anyhow!("Invalid RSVP status: {other}")),
        };
        let raw = self.raw(id).await?;
        let invite = tokio::task::spawn_blocking(move || {
            let parsed_msg = mail_parser::MessageParser::default()
                .parse(&raw)
                .ok_or_else(|| anyhow!("Could not parse message"))?;
            crate::ics::parse_from_message(&parsed_msg).ok_or_else(|| anyhow!("No calendar invite in this message"))
        })
        .await
        .map_err(|_| anyhow!("Could not parse message"))??;
        let (summary, _, _, reply_to, orig_mid, orig_refs, _, _) = self.db.summary(id)?;
        let acc = self.db.account(summary.account_id)?;
        let target = invite
            .organizer
            .as_ref()
            .map(|o| o.email.clone())
            .or_else(|| reply_to.first().map(|r| r.email.clone()))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| summary.from_addr.clone());
        if target.trim().is_empty() {
            return Err(anyhow!("No organizer address to reply to"));
        }

        let verb = match norm {
            "ACCEPTED" => "Accepted",
            "TENTATIVE" => "Tentative",
            _ => "Declined",
        };
        let subject = format!("{verb}: {}", invite.summary);
        let responder = if acc.name.trim().is_empty() { acc.email.clone() } else { acc.name.clone() };
        let plain = format!("{responder} has responded {verb} to “{}”.", invite.summary);
        let ics_body = crate::ics::build_rsvp_ics(&invite, &acc.name, &acc.email, norm);
        let msg_id = smtp::new_message_id(&acc);
        let refs = match (orig_refs.as_deref(), orig_mid.as_deref()) {
            (Some(r), Some(m)) => Some(format!("{r} {m}")),
            (None, Some(m)) => Some(m.to_string()),
            (r, None) => r.map(str::to_string),
        };
        let built = smtp::build_rsvp(&acc, &target, &subject, &plain, &ics_body, &msg_id, orig_mid.as_deref(), refs.as_deref())?;
        let out_summary = Outgoing {
            account_id: acc.id,
            to: vec![target],
            subject,
            text: plain,
            in_reply_to: orig_mid,
            references: refs,
            message_id: Some(msg_id.clone()),
            ..Default::default()
        };
        self.db.add_outbox(
            acc.id,
            &msg_id,
            &serde_json::to_string(&out_summary)?,
            &built.raw,
            &serde_json::to_string(&built.envelope)?,
            now(),
        )?;
        self.db.set_ics_rsvp(acc.id, &invite.uid, norm, now())?;
        self.wake.notify_one();
        let _ = self.events.send(Event::Outbox);
        Ok(norm.to_string())
    }

    /// Extracts raw `.ics` bytes for opening in macOS Calendar.
    pub async fn raw_ics(&self, id: i64) -> Result<(String, Vec<u8>)> {
        let raw = self.raw(id).await?;
        tokio::task::spawn_blocking(move || {
            let m = mail_parser::MessageParser::default()
                .parse(&raw)
                .ok_or_else(|| anyhow!("Could not parse message"))?;
            let bytes = crate::ics::extract_raw_ics(&m).ok_or_else(|| anyhow!("No calendar invite in this message"))?;
            let name = crate::ics::parse_ics(&bytes)
                .map(|i| format!("{}.ics", i.summary.trim()))
                .filter(|s| s.len() > 4)
                .unwrap_or_else(|| format!("invite-{id}.ics"));
            Ok((name, bytes))
        })
        .await
        .map_err(|_| anyhow!("Could not parse calendar invite"))?
    }

    /// Returns a parsed message detail ONLY if its body is already downloaded locally.
    /// Never hits IMAP and never marks the message read — safe for background UI prewarming.
    pub fn cached_message(&self, id: i64) -> Result<Option<MessageDetail>> {
        let Some(raw) = self.db.body(id)? else {
            return Ok(None);
        };
        self.build_detail(id, &raw).map(Some)
    }

    pub async fn message(&self, id: i64) -> Result<MessageDetail> {
        let raw = self.raw(id).await?;
        let (parsed, parts) = tokio::task::spawn_blocking(move || parse::display_for_message(id, &raw))
            .await
            .map_err(|_| anyhow!("Parsing message failed"))?;
        self.cache_inline_parts(id, parts);
        self.build_detail_from_parsed(id, parsed)
    }

    /// Returns `(suggested_filename, raw_rfc822_bytes)` for exporting `.eml` or viewing original source.
    pub async fn raw_message(&self, id: i64) -> Result<(String, Vec<u8>)> {
        let raw = self.raw(id).await?;
        let subject = self.db.summary(id).map(|(s, ..)| s.subject).unwrap_or_default();
        let stem = subject.trim();
        let name = if stem.is_empty() { format!("message-{id}.eml") } else { format!("{stem}.eml") };
        Ok((name, raw))
    }

    pub async fn attachment(&self, id: i64, index: usize) -> Result<(String, Vec<u8>)> {
        let raw = self.raw(id).await?;
        tokio::task::spawn_blocking(move || parse::attachment(&raw, index))
            .await
            .map_err(|_| anyhow!("Extracting attachment failed"))?
            .ok_or_else(|| anyhow!("Attachment not found"))
    }

    pub async fn all_attachments(&self, id: i64) -> Result<Vec<(String, Vec<u8>)>> {
        let raw = self.raw(id).await?;
        tokio::task::spawn_blocking(move || parse::all_attachments(&raw))
            .await
            .map_err(|_| anyhow!("Extracting attachments failed"))
    }

    pub fn contacts(&self, q: &str) -> Result<Vec<Addr>> {
        self.db.contacts(q)
    }

    pub fn sent_recipients(&self) -> Result<Vec<String>> {
        self.db.sent_recipients()
    }

    // ---------- changes (local first, server in background) ----------

    fn group(&self, ids: &[i64]) -> Result<HashMap<(i64, i64), Vec<u32>>> {
        Ok(self.group_ids(ids)?.into_iter().map(|(k, v)| (k, v.into_iter().map(|(_, uid)| uid).collect())).collect())
    }

    /// Messages by (account, folder), as (id, uid), loaded in a single batched DB query.
    fn group_ids(&self, ids: &[i64]) -> Result<GroupedIds> {
        let mut g: HashMap<(i64, i64), Vec<(i64, u32)>> = HashMap::new();
        for (id, acc, folder, uid) in self.db.locate_many(ids)? {
            g.entry((acc, folder)).or_default().push((id, uid));
        }
        Ok(g)
    }

    pub fn set_seen(&self, ids: &[i64], seen: bool) -> Result<()> {
        let g = self.group(ids)?;
        self.db.set_seen(ids, seen)?;
        let t = now();
        let payload = PendingOpPayload::Store { flag: "\\Seen".into(), add: seen };
        for ((acc, folder_id), uids) in g {
            self.db.enqueue_pending_op(acc, folder_id, &payload, &uids, t)?;
            self.send_cmd(acc, Cmd::FlushOps)?;
            let _ = self.events.send(Event::Changed { account_id: acc, folder_id: Some(folder_id) });
        }
        Ok(())
    }

    /// Marks everything in the view's folders as read, including mail not cached locally.
    pub fn mark_read(&self, view: &View) -> Result<()> {
        if matches!(view, View::Smart { .. }) {
            let ids = self.db.smart_unread_ids(view)?;
            if !ids.is_empty() {
                self.set_seen(&ids, true)?;
            }
            return Ok(());
        }
        let t = now();
        for (acc, folder_id) in self.view_folders(view)? {
            self.db.mark_folder_read(folder_id)?;
            self.db.enqueue_pending_op(acc, folder_id, &PendingOpPayload::MarkAllRead, &[], t)?;
            self.send_cmd(acc, Cmd::FlushOps)?;
            let _ = self.events.send(Event::Changed { account_id: acc, folder_id: Some(folder_id) });
        }
        Ok(())
    }

    pub fn set_flagged(&self, ids: &[i64], flagged: bool) -> Result<()> {
        let g = self.group(ids)?;
        self.db.set_flagged(ids, flagged)?;
        let t = now();
        let payload = PendingOpPayload::Store { flag: "\\Flagged".into(), add: flagged };
        for ((acc, folder_id), uids) in g {
            self.db.enqueue_pending_op(acc, folder_id, &payload, &uids, t)?;
            self.send_cmd(acc, Cmd::FlushOps)?;
            let _ = self.events.send(Event::Changed { account_id: acc, folder_id: Some(folder_id) });
        }
        Ok(())
    }

    fn move_role(&self, ids: &[i64], role: &'static str) -> Result<()> {
        let g = self.group_ids(ids)?;
        let mut moved = Vec::new();
        let mut to_stash = Vec::new();
        let mut changed = Vec::new();
        let t = now();
        for ((acc, folder_id), msgs) in g {
            let (_, _, from_role) = self.db.folder(folder_id)?;
            let uids: Vec<u32> = msgs.iter().map(|m| m.1).collect();
            let msg_ids: Vec<i64> = msgs.iter().map(|m| m.0).collect();
            if from_role.as_deref() == Some(role) {
                if role == "trash" {
                    self.db.enqueue_pending_op(acc, folder_id, &PendingOpPayload::Delete, &uids, t)?;
                } else {
                    continue;
                }
            } else {
                to_stash.extend_from_slice(&msg_ids);
                self.db.enqueue_pending_op(
                    acc,
                    folder_id,
                    &PendingOpPayload::MoveRole { role: role.to_string() },
                    &uids,
                    t,
                )?;
            }
            self.send_cmd(acc, Cmd::FlushOps)?;
            moved.extend(msg_ids);
            changed.push((acc, folder_id));
        }
        self.db.stash_moved_bodies(&to_stash, t)?;
        self.db.delete_messages(&moved)?;
        for (account_id, folder_id) in changed {
            let _ = self.events.send(Event::Changed { account_id, folder_id: Some(folder_id) });
        }
        Ok(())
    }

    pub fn archive(&self, ids: &[i64]) -> Result<()> {
        self.move_role(ids, "archive")
    }

    pub fn trash(&self, ids: &[i64]) -> Result<()> {
        self.move_role(ids, "trash")
    }

    /// Returns `(account_id, folder_id, folder_role)` for a cached message id.
    pub fn message_folder_role(&self, id: i64) -> Result<(i64, i64, Option<String>)> {
        let (acc, folder_id, _, _) = self.db.locate(id)?;
        let (_, _, role) = self.db.folder(folder_id)?;
        Ok((acc, folder_id, role))
    }

    /// Moves messages to Trash, refusing any already in Trash so an agent can never
    /// permanently expunge mail. Returns how many messages were moved.
    pub fn move_to_trash_only(&self, ids: &[i64]) -> Result<usize> {
        let g = self.group_ids(ids)?;
        for (_, folder_id) in g.keys() {
            let (_, _, from_role) = self.db.folder(*folder_id)?;
            if from_role.as_deref() == Some("trash") {
                return Err(anyhow!(
                    "One or more messages are already in Trash. Agents can't permanently delete mail; empty Trash in Mailvern."
                ));
            }
        }
        let mut moved = Vec::new();
        let mut changed = Vec::new();
        let t = now();
        for ((acc, folder_id), msgs) in g {
            let uids: Vec<u32> = msgs.iter().map(|m| m.1).collect();
            self.db.enqueue_pending_op(
                acc,
                folder_id,
                &PendingOpPayload::MoveRole { role: "trash".into() },
                &uids,
                t,
            )?;
            self.send_cmd(acc, Cmd::FlushOps)?;
            moved.extend(msgs.iter().map(|m| m.0));
            changed.push((acc, folder_id));
        }
        self.db.stash_moved_bodies(&moved, t)?;
        self.db.delete_messages(&moved)?;
        for (account_id, folder_id) in changed {
            let _ = self.events.send(Event::Changed { account_id, folder_id: Some(folder_id) });
        }
        Ok(moved.len())
    }

    /// Moves to the Junk folder. On Gmail, iCloud, Fastmail and others this also trains their spam filter.
    pub fn junk(&self, ids: &[i64]) -> Result<()> {
        self.move_role(ids, "junk")
    }

    /// "Not Junk": moves messages back to the inbox.
    pub fn not_junk(&self, ids: &[i64]) -> Result<()> {
        self.move_role(ids, "inbox")
    }

    /// Moves messages to a folder of their own account.
    pub fn move_to(&self, ids: &[i64], folder_id: i64) -> Result<()> {
        let (target_acc, _, _) = self.db.folder(folder_id)?;
        let g = self.group_ids(ids)?;
        if g.keys().any(|(acc, _)| *acc != target_acc) {
            return Err(anyhow!("Messages can only be moved to a folder in their own account"));
        }
        let mut moved = Vec::new();
        let mut changed_folders = Vec::new();
        let t = now();
        for ((acc, from), msgs) in g {
            if from == folder_id {
                continue;
            }
            let uids: Vec<u32> = msgs.iter().map(|m| m.1).collect();
            self.db.enqueue_pending_op(
                acc,
                from,
                &PendingOpPayload::MoveFolder { to_folder_id: folder_id },
                &uids,
                t,
            )?;
            self.send_cmd(acc, Cmd::FlushOps)?;
            moved.extend(msgs.iter().map(|m| m.0));
            changed_folders.push(from);
        }
        self.db.stash_moved_bodies(&moved, t)?;
        self.db.delete_messages(&moved)?;
        for fid in changed_folders {
            let _ = self.events.send(Event::Changed { account_id: target_acc, folder_id: Some(fid) });
        }
        Ok(())
    }

    /// Takes messages out of their folder until `until`, then brings them back to the
    /// Inbox as unread. They wait in a "Snoozed" folder on the server, so other devices
    /// don't show them either.
    pub fn snooze(&self, ids: &[i64], until: i64) -> Result<()> {
        if until <= now() {
            return Err(anyhow!("Pick a time in the future"));
        }
        let g = self.group_ids(ids)?;
        let mut moved = Vec::new();
        let mut changed = Vec::new();
        let t = now();
        for ((acc, folder_id), msgs) in g {
            let (_, path, role) = self.db.folder(folder_id)?;
            let back_to = self.db.folder_by_role(acc, "inbox")?.map(|f| f.1).unwrap_or(path);
            for (id, _) in &msgs {
                let mid = self.db.message_id_of(*id)?.ok_or_else(|| anyhow!("This message can't be snoozed (it has no Message-ID)"))?;
                self.db.add_snooze(acc, &mid, &back_to, until)?;
            }
            if role.as_deref() != Some("snoozed") {
                let uids: Vec<u32> = msgs.iter().map(|m| m.1).collect();
                self.db.enqueue_pending_op(
                    acc,
                    folder_id,
                    &PendingOpPayload::MoveRole { role: "snoozed".into() },
                    &uids,
                    t,
                )?;
                self.send_cmd(acc, Cmd::FlushOps)?;
                moved.extend(msgs.iter().map(|m| m.0));
            }
            changed.push((acc, folder_id));
        }
        self.db.stash_moved_bodies(&moved, t)?;
        self.db.delete_messages(&moved)?;
        self.wake.notify_one();
        for (account_id, folder_id) in changed {
            let _ = self.events.send(Event::Changed { account_id, folder_id: Some(folder_id) });
        }
        Ok(())
    }

    /// Brings snoozed messages back now.
    pub fn unsnooze(&self, ids: &[i64]) -> Result<()> {
        let t = now();
        for id in ids {
            let (acc, ..) = self.db.locate(*id)?;
            let Some(mid) = self.db.message_id_of(*id)? else { continue };
            if !self.db.set_wake(acc, &mid, t)? {
                // Snoozed by another app: send it to the Inbox.
                let inbox = self.db.folder_by_role(acc, "inbox")?.map(|f| f.1).unwrap_or_else(|| "INBOX".into());
                self.db.add_snooze(acc, &mid, &inbox, t)?;
            }
        }
        self.wake.notify_one();
        Ok(())
    }

    // ---------- sending ----------

    /// Queues a message in the outbox: for `send_at`, or after the undo window.
    /// It is built now, so a bad address or missing file shows up in the composer.
    /// Returns the outbox id, for undo.
    pub fn send(&self, mut out: Outgoing, send_at: Option<i64>) -> Result<i64> {
        if out.to.is_empty() && out.cc.is_empty() && out.bcc.is_empty() {
            return Err(anyhow!("Add a recipient"));
        }
        let acc = self.db.account(out.account_id)?;
        let existing_mid = out.message_id.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let was_draft = existing_mid.is_some();
        let message_id = existing_mid.unwrap_or_else(|| smtp::new_message_id(&acc));
        out.message_id = Some(message_id.clone());
        let built = smtp::build_with_resolver(&acc, &out, &message_id, false, |mid, pidx| self.cid_image(mid, pidx))?;
        let at = match send_at {
            Some(t) => t,
            None => now() + self.undo_seconds(),
        };
        let id = self.db.add_outbox(
            acc.id,
            &message_id,
            &serde_json::to_string(&out)?,
            &built.raw,
            &serde_json::to_string(&built.envelope)?,
            at,
        )?;
        // It lives in the outbox now; a draft of it would be a second copy.
        if was_draft {
            let _ = self.delete_draft(acc.id, &message_id);
        }
        self.wake.notify_one();
        let _ = self.events.send(Event::Outbox);
        Ok(id)
    }

    fn undo_seconds(&self) -> i64 {
        self.db
            .setting(UNDO_SEND)
            .ok()
            .flatten()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(UNDO_SEND_DEFAULT)
            .clamp(0, 120)
    }

    /// Takes a message back out of the outbox (undo send, or editing a scheduled one).
    /// Returns it with its attachments, to reopen in the composer.
    pub fn cancel_send(&self, id: i64) -> Result<CancelledSend> {
        let row = self.db.take_outbox(id)?.ok_or_else(|| anyhow!("Too late, it's on its way"))?;
        let out: Outgoing = serde_json::from_str(&row.payload)?;
        let files = parse::all_attachments(&row.raw);
        let _ = self.events.send(Event::Outbox);
        Ok((out, files))
    }

    pub fn send_now(&self, id: i64) -> Result<()> {
        self.db.reschedule_outbox(id, now())?;
        self.wake.notify_one();
        Ok(())
    }

    pub fn outbox(&self) -> Result<Vec<OutboxItem>> {
        Ok(self
            .db
            .outbox()?
            .into_iter()
            .filter_map(|(id, account_id, payload, send_at, error)| {
                let message = serde_json::from_str(&payload).ok()?;
                Some(OutboxItem { id, account_id, message, send_at, error })
            })
            .collect())
    }

    /// Saves a draft to the account's Drafts folder, replacing its previous version.
    /// Returns the draft's Message-ID, to pass back on the next save.
    pub async fn save_draft(&self, mut out: Outgoing) -> Result<String> {
        let acc = self.db.account(out.account_id)?;
        let message_id = out
            .message_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| smtp::new_message_id(&acc));
        out.message_id = Some(message_id.clone());
        let built = smtp::build_with_resolver(&acc, &out, &message_id, true, |mid, pidx| self.cid_image(mid, pidx))?;
        let (tx, rx) = oneshot::channel();
        self.send_cmd(acc.id, Cmd::SaveDraft { message_id: message_id.clone(), raw: built.raw, reply: tx })?;
        tokio::time::timeout(Duration::from_secs(60), rx)
            .await
            .map_err(|_| anyhow!("Timed out saving the draft"))?
            .map_err(|_| anyhow!("Account worker stopped"))??;
        Ok(message_id)
    }

    /// Finds a draft in any account's Drafts folder by its Message-ID ("<…>"; the brackets
    /// may be left out): (message id, account id).
    pub fn find_draft(&self, message_id: &str) -> Result<Option<(i64, i64)>> {
        let id = message_id.trim();
        if id.is_empty() {
            return Ok(None);
        }
        let id = if id.starts_with('<') { id.to_string() } else { format!("<{id}>") };
        self.db.find_draft(&id)
    }

    pub fn delete_draft(&self, account_id: i64, message_id: &str) -> Result<()> {
        let message_id = message_id.trim();
        if message_id.is_empty() {
            return Ok(());
        }
        if let Some((folder_id, _)) = self.db.folder_by_role(account_id, "drafts")? {
            if self.db.delete_by_message_id(folder_id, message_id)? > 0 {
                let _ = self.events.send(Event::Changed { account_id, folder_id: Some(folder_id) });
            }
        }
        self.send_cmd(account_id, Cmd::DeleteDraft { message_id: message_id.to_string() })
    }

    // ---------- settings & AI keys ----------

    fn should_broadcast_setting(key: &str) -> bool {
        !matches!(key, BADGE_SEEN | "mcp_enabled" | "mcp_token")
            && key != AGENT_MODE_KEY
            && key != AGENT_SETTINGS_MODE_KEY
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        self.db.setting(key)
    }

    pub fn settings_many(&self, keys: &[&str]) -> Result<HashMap<String, String>> {
        self.db.settings_many(keys)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.db.set_setting(key, value)?;
        if Self::should_broadcast_setting(key) {
            let _ = self.events.send(Event::SettingsChanged { keys: vec![key.to_string()] });
        }
        Ok(())
    }

    /// Saves multiple non-restricted settings at once and emits a single `SettingsChanged` event.
    pub fn set_settings_batch(&self, changes: &std::collections::BTreeMap<String, String>) -> Result<()> {
        let mut broadcast = Vec::new();
        for (k, v) in changes {
            if !Self::should_broadcast_setting(k) {
                return Err(anyhow!("Setting {k:?} cannot be modified in a settings batch"));
            }
            self.db.set_setting(k, v)?;
            broadcast.push(k.clone());
        }
        if !broadcast.is_empty() {
            let _ = self.events.send(Event::SettingsChanged { keys: broadcast });
        }
        Ok(())
    }

    /// Saves a batch of AI settings (`ai_provider`, `ai_search_model`, `ai_write_model`, `ai_private`),
    /// syncing `ai_configured` when the active provider changes and broadcasting one `SettingsChanged`.
    pub fn apply_ai_settings_batch(&self, changes: &std::collections::BTreeMap<String, String>) -> Result<()> {
        const ALLOWED: &[&str] = &["ai_provider", "ai_search_model", "ai_write_model", "ai_private"];
        let mut broadcast = Vec::new();
        for (k, v) in changes {
            if !ALLOWED.contains(&k.as_str()) {
                return Err(anyhow!("Setting {k:?} is not an AI setting"));
            }
            self.db.set_setting(k, v)?;
            broadcast.push(k.clone());
        }
        if let Some(next_provider) = changes.get("ai_provider") {
            let has_key = self.has_ai_key(Some(next_provider)).unwrap_or(false);
            self.db.set_setting(crate::settings::AI_CONFIGURED_KEY, if has_key { "1" } else { "0" })?;
            broadcast.push(crate::settings::AI_CONFIGURED_KEY.into());
        }
        if !broadcast.is_empty() {
            let _ = self.events.send(Event::SettingsChanged { keys: broadcast });
        }
        Ok(())
    }

    pub fn delete_setting(&self, key: &str) -> Result<()> {
        self.db.delete_setting(key)?;
        if Self::should_broadcast_setting(key) {
            let _ = self.events.send(Event::SettingsChanged { keys: vec![key.to_string()] });
        }
        Ok(())
    }

    /// Reads an AI provider's API key from Keychain (used by the desktop app; never exposed to MCP).
    pub fn ai_key(&self, provider: Option<&str>) -> Result<Option<String>> {
        let name = crate::settings::ai_keychain_name(provider)?;
        let key = secrets::get(&name).ok().filter(|k| !k.is_empty());
        let active = self.db.setting("ai_provider")?.unwrap_or_else(|| "openrouter".into());
        let target = provider.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("openrouter");
        if target == active {
            let _ = self.db.set_setting(crate::settings::AI_CONFIGURED_KEY, if key.is_some() { "1" } else { "0" });
        }
        Ok(key)
    }

    /// Returns whether an AI provider has a non-empty API key stored in Keychain (safe for MCP).
    pub fn has_ai_key(&self, provider: Option<&str>) -> Result<bool> {
        let name = crate::settings::ai_keychain_name(provider)?;
        Ok(secrets::get(&name).ok().is_some_and(|k| !k.is_empty()))
    }

    /// Stores or clears (`key` empty) an AI provider's API key in Keychain and notifies the UI.
    pub fn set_ai_key(&self, key: &str, provider: Option<&str>) -> Result<()> {
        let name = crate::settings::ai_keychain_name(provider)?;
        let key = key.trim();
        let active = self.db.setting("ai_provider")?.unwrap_or_else(|| "openrouter".into());
        let target = provider.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("openrouter");
        if key.is_empty() {
            secrets::delete(&name);
            if target == active {
                let _ = self.db.set_setting(crate::settings::AI_CONFIGURED_KEY, "0");
            }
        } else {
            secrets::set(&name, key)?;
            if target == active {
                let _ = self.db.set_setting(crate::settings::AI_CONFIGURED_KEY, "1");
            }
        }
        let _ = self.events.send(Event::SettingsChanged {
            keys: vec!["ai_key".into(), crate::settings::AI_CONFIGURED_KEY.into()],
        });
        Ok(())
    }

    /// Runs lightweight SQLite space reclamation, planner optimization, WAL checkpoint,
    /// and clears the transient inline CID image RAM cache.
    pub fn maintenance(&self) {
        self.cid_cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.db.maintenance();
    }

    /// Returns all startup state in one call so the UI boots without an IPC waterfall.
    pub fn bootstrap(&self, view: &View, limit: i64, setting_keys: &[&str]) -> Result<BootstrapData> {
        let settings = self.db.settings_many(setting_keys)?;
        let threaded = settings.get("threads").map(String::as_str) != Some("off");
        let accounts = self.db.accounts()?;
        let folders = self.db.folders()?;
        let smart_counts = self.db.smart_counts().unwrap_or_default();
        let saved_searches = self.saved_searches().unwrap_or_default();
        let messages = self.messages(view, None, 0, limit, threaded)?;
        let outbox = self.outbox().unwrap_or_default();
        let pending_agent_actions = self.db.pending_agent_actions_count().unwrap_or(0);
        Ok(BootstrapData {
            accounts,
            folders,
            smart_counts,
            saved_searches,
            messages,
            outbox,
            pending_agent_actions,
            settings,
        })
    }

    // ---------- sender pictures ----------

    /// Reads an already-cached sender icon for `domain` directly from SQLite (for `mailvern-icon://`).
    pub fn cached_sender_icon(&self, domain: &str) -> Result<Option<Icon>> {
        let Some(clean) = icons::icon_domain(&format!("a@{domain}")) else {
            return Ok(None);
        };
        if self.db.setting(SENDER_ICONS)?.as_deref() == Some("off") {
            return Ok(None);
        }
        Ok(self.db.sender_icon(&clean)?.and_then(|(icon, _)| icon))
    }

    /// The picture for a sender: their domain's BIMI logo or website icon. None for
    /// personal mail providers, domains without one, and when the setting is off.
    ///
    /// Served from the database; a domain is looked up on first sight and again once its
    /// entry is due. A known picture comes back at once and is refreshed in the background.
    pub async fn sender_icon(&self, addr: &str) -> Result<Option<Icon>> {
        let Some(domain) = icons::icon_domain(addr) else { return Ok(None) };
        if self.db.setting(SENDER_ICONS)?.as_deref() == Some("off") {
            return Ok(None);
        }
        let cached = self.db.sender_icon(&domain)?;
        if let Some((icon, retry_at)) = &cached {
            if *retry_at > now() {
                return Ok(icon.clone());
            }
        }
        let Some(fetcher) = self.icons.get_or_init(|| icons::Fetcher::new().ok().map(Arc::new)).clone() else {
            return Ok(cached.and_then(|c| c.0));
        };
        let old = cached.and_then(|c| c.0);
        // Hold back a second lookup of the same domain while this one runs.
        self.db.set_sender_icon(&domain, old.as_ref(), now() + 60)?;
        let db = self.db.clone();
        let lookup = {
            let old = old.clone();
            async move {
                let (icon, wait) = match fetcher.fetch(&domain).await {
                    Outcome::Found(icon) => (Some(icon), 30 * 86_400),
                    Outcome::Missing => (None, 14 * 86_400),
                    Outcome::Failed => (old, 6 * 3_600),
                };
                let _ = db.set_sender_icon(&domain, icon.as_ref(), now() + wait);
                icon
            }
        };
        if old.is_some() {
            tokio::spawn(lookup);
            Ok(old)
        } else {
            Ok(lookup.await)
        }
    }
}

/// Sends outbox messages and wakes snoozes when they come due.
async fn scheduler(db: Arc<Db>, events: broadcast::Sender<Event>, workers: Workers, wake: Arc<Notify>) {
    let _ = db.reset_outbox_claims();
    loop {
        let t = now();
        match db.claim_due_outbox(t) {
            Ok(rows) => {
                for row in rows {
                    tokio::spawn(deliver(db.clone(), events.clone(), workers.clone(), row));
                }
            }
            Err(e) => eprintln!("outbox: {e:#}"),
        }
        if let Ok(due) = db.due_snoozes(t) {
            for s in due {
                // Hold it back while the move runs; if that fails it's retried then.
                if let Err(e) = db.set_wake(s.account_id, &s.message_id, t.saturating_add(120)) {
                    eprintln!("snooze: {e:#}");
                    continue;
                }
                tokio::spawn(wake_snooze(db.clone(), events.clone(), workers.clone(), s));
            }
        }
        let next_ms = db.next_due().ok().flatten().map(|n| n.saturating_mul(1000));
        match next_ms {
            // When nothing is scheduled, sleep indefinitely until `wake.notify_one()` (0 idle wakeups).
            None => wake.notified().await,
            Some(target_ms) => {
                let now_ms = chrono::Utc::now().timestamp_millis();
                // Keep a small floor so a past-due row that failed to claim can't spin the loop.
                let wait = target_ms.saturating_sub(now_ms).clamp(250, 3_600_000);
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(wait as u64)) => {}
                    _ = wake.notified() => {}
                }
            }
        }
    }
}

async fn deliver(db: Arc<Db>, events: broadcast::Sender<Event>, workers: Workers, row: OutboxRow) {
    let res = async {
        let acc = db.account(row.account_id)?;
        let pw = secrets::get(&acc.email)?;
        let envelope: smtp::SimpleEnvelope = serde_json::from_str(&row.envelope)?;
        let raw = smtp::redate(&row.raw, chrono::Local::now());
        smtp::send_raw(&acc, &pw, &envelope, &raw).await?;
        Ok::<_, anyhow::Error>(raw)
    }
    .await;
    match res {
        Ok(raw) => {
            let _ = db.delete_outbox(row.id);
            let _ = events.send(Event::Outbox);
            let message_id = row.message_id;
            // Stash the locally built sent message right away so any Sent / All Mail sync
            // (including one running during the 5s window before EnsureSent) hydrates it
            // locally with zero IMAP re-download.
            let db_stash = db.clone();
            let acc_id = row.account_id;
            let mid_stash = message_id.clone();
            let raw_stash = raw.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let info = parse::body_info(&raw_stash);
                let _ = db_stash.stash_raw_body(acc_id, &mid_stash, &raw_stash, &info, now());
            })
            .await;
            if let Some(tx) = worker_tx(&workers, row.account_id) {
                // Most servers file SMTP mail into Sent themselves. Give them a moment,
                // then append a copy only if it didn't show up.
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    let _ = tx.send(Cmd::EnsureSent { message_id, raw });
                });
            }
        }
        Err(e) => {
            let message = format!("{e:#}");
            let backoff = 60 * (1i64 << row.attempts.min(10));
            let _ = db.outbox_failed(row.id, &message, now().saturating_add(backoff));
            if row.attempts == 0 {
                let subject = serde_json::from_str::<Outgoing>(&row.payload).map(|o| o.subject).unwrap_or_default();
                let _ = events.send(Event::SendFailed { subject, message });
            }
            let _ = events.send(Event::Outbox);
        }
    }
}

async fn wake_snooze(db: Arc<Db>, events: broadcast::Sender<Event>, workers: Workers, s: DueSnooze) {
    let Some(tx) = worker_tx(&workers, s.account_id) else { return };
    let (rtx, rrx) = oneshot::channel();
    if tx.send(Cmd::Unsnooze { message_id: s.message_id.clone(), to_path: s.return_path.clone(), reply: rtx }).is_err() {
        return;
    }
    // Back in the Inbox as unread, it notifies like any new mail.
    if let Ok(Ok(Ok(_))) = tokio::time::timeout(Duration::from_secs(90), rrx).await {
        let _ = db.mark_woke(s.id, now());
        let _ = events.send(Event::Changed { account_id: s.account_id, folder_id: None });
    }
}
