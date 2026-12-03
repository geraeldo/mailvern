use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Alias {
    #[serde(default)]
    pub name: String,
    pub email: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub email: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub signature: String,
    #[serde(default)]
    pub position: i64,
    /// Short name for the sidebar. Falls back to `name`, then `email`.
    #[serde(default)]
    pub label: String,
    /// Additional "Send as" addresses for this account.
    #[serde(default)]
    pub aliases: Vec<Alias>,
    /// Default custom Reply-To address for outgoing mail (empty = none).
    #[serde(default)]
    pub reply_to: String,
    /// Whether new mail in this account triggers desktop notifications.
    #[serde(default = "yes")]
    pub notify: bool,
    /// Dock badge override for this account: "" (follow default), "new", "all", or "off".
    #[serde(default)]
    pub badge_mode: String,
}

impl Default for Account {
    fn default() -> Self {
        Account {
            id: 0,
            name: String::new(),
            email: String::new(),
            imap_host: String::new(),
            imap_port: 0,
            smtp_host: String::new(),
            smtp_port: 0,
            color: String::new(),
            signature: String::new(),
            position: 0,
            label: String::new(),
            aliases: Vec::new(),
            reply_to: String::new(),
            notify: true,
            badge_mode: String::new(),
        }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: i64,
    pub account_id: i64,
    pub path: String,
    pub name: String,
    pub role: Option<String>,
    pub unread: i64,
    pub position: Option<i64>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MessageSummary {
    pub id: i64,
    pub account_id: i64,
    pub folder_id: i64,
    pub from_name: String,
    pub from_addr: String,
    pub subject: String,
    pub snippet: String,
    pub date: i64,
    pub seen: bool,
    pub flagged: bool,
    pub has_attachments: bool,
    pub thread_id: Option<String>,
    /// Messages in the conversation (1 when not grouped).
    pub count: i64,
    /// Every message this row stands for in the current view: one, or a conversation's.
    pub ids: Vec<i64>,
    /// When a snoozed message comes back (unix seconds).
    pub snoozed_until: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Addr {
    pub name: Option<String>,
    pub email: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentInfo {
    pub index: usize,
    pub filename: String,
    pub mime: String,
    pub size: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SecurityWarning {
    pub kind: String,
    /// "warn" | "danger"
    pub severity: String,
    pub title: String,
    pub detail: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CalendarAttendee {
    pub name: Option<String>,
    pub email: String,
    /// ACCEPTED | DECLINED | TENTATIVE | NEEDS-ACTION
    pub status: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CalendarInvite {
    pub uid: String,
    /// REQUEST | CANCEL | REPLY | PUBLISH
    pub method: String,
    pub summary: String,
    pub location: Option<String>,
    pub description: Option<String>,
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub all_day: bool,
    pub tzid: Option<String>,
    pub dtstart_raw: String,
    pub dtend_raw: Option<String>,
    pub organizer: Option<Addr>,
    pub attendees: Vec<CalendarAttendee>,
    pub sequence: i64,
    /// Current user's RSVP status ("ACCEPTED" | "TENTATIVE" | "DECLINED" | "NEEDS-ACTION").
    pub my_status: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MessageDetail {
    #[serde(flatten)]
    pub summary: MessageSummary,
    pub to: Vec<Addr>,
    pub cc: Vec<Addr>,
    pub bcc: Vec<Addr>,
    pub reply_to: Vec<Addr>,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub html: Option<String>,
    pub text: Option<String>,
    pub attachments: Vec<AttachmentInfo>,
    /// The List-Id header, for "Create rule from this list".
    pub list_id: Option<String>,
    /// Phishing / spoofing warnings detected on headers.
    #[serde(default)]
    pub warnings: Vec<SecurityWarning>,
    /// Inline calendar invitation (.ics), if the message contains one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar_invite: Option<CalendarInvite>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Outgoing {
    pub account_id: i64,
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    #[serde(default)]
    pub bcc: Vec<String>,
    pub subject: String,
    pub html: String,
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    /// Message-ID to use. A draft keeps one id across saves so each save replaces the last,
    /// and sending it removes the draft.
    #[serde(default)]
    pub message_id: Option<String>,
    /// An `Auto-Submitted` header (RFC 3834) for mail a rule sends: "auto-replied" or "auto-generated".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_submitted: Option<String>,
    /// Optional send-as alias email; None uses the account's primary address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_email: Option<String>,
    /// Optional sender display name override for `from_email`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_name: Option<String>,
    /// Optional custom Reply-To address (None = use account default; Some("") = none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
}

// ---------- rules ----------

/// What part of a message a rule condition looks at.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RuleField {
    /// The sender's name or address.
    From,
    /// The part of the sender's address after "@".
    FromDomain,
    To,
    Cc,
    ToOrCc,
    /// Sent to one of my addresses and nobody else. Ignores `op` and `value`.
    OnlyToMe,
    /// One of my addresses is in Cc. Ignores `op` and `value`.
    CcMe,
    Subject,
    /// The plain text of the body (quoted replies left out).
    Body,
    /// The List-Id header of mailing lists and notifications.
    ListId,
    /// Ignores `op` and `value`.
    HasAttachment,
}

impl RuleField {
    /// Fields that are true or false on their own, without a value to compare.
    pub fn is_flag(self) -> bool {
        matches!(self, RuleField::OnlyToMe | RuleField::CcMe | RuleField::HasAttachment)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum RuleOp {
    #[default]
    Contains,
    Is,
    StartsWith,
    EndsWith,
    /// A regular expression, case-insensitive.
    Regex,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuleCondition {
    pub field: RuleField,
    #[serde(default)]
    pub op: RuleOp,
    #[serde(default)]
    pub value: String,
}

/// When a snoozed message comes back, relative to when the rule runs.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SnoozeUntil {
    /// In three hours.
    LaterToday,
    /// 8:00 tomorrow.
    Tomorrow,
    /// 8:00 next Monday.
    NextWeek,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RuleAction {
    #[serde(rename_all = "camelCase")]
    Move { folder_id: i64 },
    Archive,
    Trash,
    Junk,
    MarkRead,
    Flag,
    Snooze { until: SnoozeUntil },
    /// No notification or badge for this message.
    SkipNotification,
    Forward { to: Vec<String> },
    Reply {
        #[serde(default)]
        subject: Option<String>,
        text: String,
    },
}

impl RuleAction {
    /// Actions that send mail on the user's behalf.
    pub fn sends(&self) -> bool {
        matches!(self, RuleAction::Forward { .. } | RuleAction::Reply { .. })
    }

    /// Actions that take the message out of the Inbox. A message can only go to one place.
    pub fn relocates(&self) -> bool {
        matches!(
            self,
            RuleAction::Move { .. } | RuleAction::Archive | RuleAction::Trash | RuleAction::Junk | RuleAction::Snooze { .. }
        )
    }

    /// Actions that require explicit user approval when an agent creates or modifies a rule.
    pub fn requires_approval(&self) -> bool {
        self.sends() || self.relocates()
    }
}

/// Which folders a rule applies to.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RuleFolderScope {
    /// Inbox and all custom (non-system) folders.
    #[default]
    InboxAndCustom,
    /// Inbox only.
    Inbox,
    /// One specific folder (must belong to `rule.account_id`).
    #[serde(rename_all = "camelCase")]
    Folder { folder_id: i64 },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Only mail arriving in this account. None: every account.
    #[serde(default)]
    pub account_id: Option<i64>,
    /// Which folders this rule applies to. Default: Inbox and all custom folders.
    #[serde(default)]
    pub folder_scope: RuleFolderScope,
    /// All conditions must hold (true) or any one of them (false).
    #[serde(default = "yes")]
    pub match_all: bool,
    /// No conditions: every new message.
    #[serde(default)]
    pub conditions: Vec<RuleCondition>,
    /// The rule doesn't apply when any of these holds.
    #[serde(default)]
    pub exceptions: Vec<RuleCondition>,
    pub actions: Vec<RuleAction>,
    /// Don't look at later rules once this one matches.
    #[serde(default)]
    pub stop: bool,
    /// Who saved it last: "user" or "agent". Set by the engine.
    #[serde(default = "user_origin")]
    pub origin: String,
    /// An agent added or changed mail-sending actions; the user has to turn it on.
    #[serde(default)]
    pub needs_approval: bool,
    /// Why the engine switched it off (e.g. it sent too much mail).
    #[serde(default)]
    pub paused_reason: Option<String>,
}

fn yes() -> bool {
    true
}

fn user_origin() -> String {
    "user".into()
}

/// How a rule would do on mail already here.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RuleTest {
    /// Messages that match.
    pub count: usize,
    /// Messages looked at.
    pub scanned: usize,
    /// Messages that couldn't be checked because their body isn't downloaded.
    pub without_body: usize,
    /// The newest matches.
    pub sample: Vec<MessageSummary>,
}

/// What running a rule on existing mail did.
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuleRun {
    pub matched: usize,
    /// Forwards and replies sent.
    pub sent: usize,
    /// Forwards and replies left out: automatic mail, lists, limits, or not asked for.
    pub not_sent: usize,
}

/// One thing a rule did, for the activity log.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RuleActivity {
    pub id: i64,
    pub rule_id: Option<i64>,
    pub rule_name: String,
    pub account_id: i64,
    pub subject: String,
    pub from_addr: String,
    pub action: RuleAction,
    pub at: i64,
    pub undone: bool,
    pub can_undo: bool,
}

/// A message waiting to be sent (undo window or scheduled), or one that failed.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct OutboxItem {
    pub id: i64,
    pub account_id: i64,
    pub message: Outgoing,
    pub send_at: i64,
    pub error: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum View {
    /// One standard folder (inbox, sent, drafts…) across every account.
    Unified {
        #[serde(default = "inbox_role")]
        role: String,
    },
    Folder {
        #[serde(rename = "folderId")]
        folder_id: i64,
    },
    /// Smart view across non-trash/junk folders ("flagged" or "unread"), optionally scoped to an account.
    Smart {
        name: String,
        #[serde(rename = "accountId", default)]
        account_id: Option<i64>,
    },
}

/// Live counts for sidebar smart views.
#[derive(Serialize, Clone, Copy, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct SmartCounts {
    pub flagged: i64,
    pub unread: i64,
}

/// Auto-discovered IMAP/SMTP settings for an email address.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredServers {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<String>,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    /// "autoconfig_https" | "ispdb" | "mx_provider" | "mx_ispdb" | "dns_srv"
    pub source: String,
    /// Short explanation of where the settings came from.
    pub source_label: String,
    /// True for HTTPS domain autoconfig or Mozilla ISPDB; false when inferred from DNS MX/SRV.
    pub verified: bool,
}

/// Where a search looks.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SearchScope {
    /// Every folder of every account.
    #[default]
    All,
    /// Every folder of one account.
    Account {
        #[serde(rename = "accountId")]
        account_id: i64,
    },
    /// One standard folder across every account.
    Unified { role: String },
    Folder {
        #[serde(rename = "folderId")]
        folder_id: i64,
    },
}

/// A user-saved search pinned in the sidebar.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavedSearch {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub query: String,
    #[serde(default)]
    pub scope: SearchScope,
    #[serde(default)]
    pub position: i64,
    /// Unread messages matching this search locally.
    #[serde(default)]
    pub unread: i64,
}

/// A structured mail search: every field that is set must match. Used by the AI tools.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct MailQuery {
    /// Words anywhere in the subject, sender or body (prefix match; all must appear).
    pub text: Option<String>,
    /// Words in the subject only.
    pub subject: Option<String>,
    /// Part of the sender's name or address.
    pub from: Option<String>,
    /// Part of a recipient's name or address (To or Cc).
    pub to: Option<String>,
    /// Part of an attachment filename (e.g. "pdf", "invoice").
    pub filename: Option<String>,
    /// Minimum message size in bytes (inclusive).
    pub larger: Option<i64>,
    /// Maximum message size in bytes (exclusive).
    pub smaller: Option<i64>,
    /// Unix seconds, inclusive.
    pub after: Option<i64>,
    /// Unix seconds, exclusive.
    pub before: Option<i64>,
    pub unread: Option<bool>,
    pub flagged: Option<bool>,
    pub has_attachments: Option<bool>,
    pub account_id: Option<i64>,
    pub folder_id: Option<i64>,
    /// A standard folder: inbox, sent, drafts, archive, junk, trash, snoozed, all.
    pub role: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    /// Oldest first instead of newest first.
    pub oldest_first: bool,
    /// Messages the mail server matched; they count as matching `text`, `subject`, `from` and `to`.
    #[serde(skip)]
    pub server_hits: Vec<i64>,
    /// When set (by MCP), restricts matches strictly to these folder ids and excludes messages
    /// whose Message-ID also exists in any folder outside this allowlist (e.g. Spam/Trash vs All Mail).
    #[serde(skip)]
    pub allowed_folders: Option<Vec<i64>>,
}

/// One page of matches and how many there are in all.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MailQueryResult {
    pub total: i64,
    pub rows: Vec<MessageSummary>,
}

/// How many messages match, per group.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MailGroup {
    pub key: String,
    /// A readable name for the key, when it has one (a sender's name, a folder's account).
    pub label: Option<String>,
    pub count: i64,
    pub unread: i64,
    /// Newest message in the group (unix seconds).
    pub latest: i64,
}

/// What an attachment holds, made readable for a language model.
#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AttachmentContent {
    #[serde(rename_all = "camelCase")]
    Text {
        filename: String,
        mime: String,
        /// How the text was obtained, e.g. "pdf", "docx", "spreadsheet".
        format: String,
        text: String,
        /// Characters in the whole text; `text` is the part from `offset`.
        total_chars: usize,
        offset: usize,
        /// Pages, sheets or slides, where the format has them.
        parts: Option<usize>,
    },
    #[serde(rename_all = "camelCase")]
    Image { filename: String, mime: String, data: String, size: usize },
    #[serde(rename_all = "camelCase")]
    Unsupported { filename: String, mime: String, size: usize, reason: String },
}

fn inbox_role() -> String {
    "inbox".into()
}

/// Folder roles a unified view may cover.
pub const UNIFIED_ROLES: &[&str] = &["inbox", "snoozed", "drafts", "sent", "archive", "junk", "trash"];

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Event {
    #[serde(rename_all = "camelCase")]
    Changed {
        account_id: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        folder_id: Option<i64>,
    },
    #[serde(rename_all = "camelCase")]
    Status {
        account_id: i64,
        state: String,
        message: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    NewMail {
        account_id: i64,
        from: String,
        subject: String,
        count: usize,
    },
    /// The outbox changed: something was queued, sent, cancelled or failed.
    Outbox,
    #[serde(rename_all = "camelCase")]
    SendFailed { subject: String, message: String },
    /// Rules were added, changed or removed.
    #[serde(rename_all = "camelCase")]
    RulesChanged { pending_approval: usize },
    /// The engine switched a rule off.
    #[serde(rename_all = "camelCase")]
    RulePaused { rule_id: i64, name: String, reason: String },
    /// Pending agent actions were queued, approved, or rejected.
    #[serde(rename_all = "camelCase")]
    AgentActionsChanged { pending: usize },
    /// An agent queued an outgoing message in automatic mode.
    #[serde(rename_all = "camelCase")]
    AgentSent { outbox_id: i64, account_id: i64, subject: String, to: Vec<String> },
    /// One or more app or AI settings changed (e.g. via MCP or an approved agent action).
    #[serde(rename_all = "camelCase")]
    SettingsChanged { keys: Vec<String> },
    /// Accounts were added, updated, deleted, reordered, or had alert settings changed.
    AccountsChanged,
    /// Saved searches were added, updated, deleted, or reordered.
    SavedSearchesChanged,
    /// The OS reported a network route came back online or finished switching interfaces.
    NetworkOnline,
}

// ---------- agent permissions & approval queue ----------

/// How Mailvern handles mutating MCP actions for an account (or by default).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum AgentMode {
    /// Reads and drafts run freely; mail/rule changes wait for approval; sending is off.
    #[default]
    Approval,
    /// Agents can organize and send mail and manage rules without asking.
    Auto,
}

impl AgentMode {
    pub fn as_str(self) -> &'static str {
        match self {
            AgentMode::Approval => "approval",
            AgentMode::Auto => "auto",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "auto" => AgentMode::Auto,
            _ => AgentMode::Approval,
        }
    }
}

/// How Mailvern handles MCP access to app, account, shortcut, folder, and AI settings.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum AgentSettingsMode {
    /// Agents cannot read or modify app, account, shortcut, or AI settings.
    #[default]
    Off,
    /// Agents can read settings (secrets redacted) and queue changes for approval.
    Approval,
    /// Agents can change settings, accounts, and AI config right away (deleting accounts/folders still requires approval).
    Auto,
}

impl AgentSettingsMode {
    pub fn as_str(self) -> &'static str {
        match self {
            AgentSettingsMode::Off => "off",
            AgentSettingsMode::Approval => "approval",
            AgentSettingsMode::Auto => "auto",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "approval" => AgentSettingsMode::Approval,
            "auto" => AgentSettingsMode::Auto,
            _ => AgentSettingsMode::Off,
        }
    }

    pub fn is_enabled(self) -> bool {
        !matches!(self, AgentSettingsMode::Off)
    }

    pub fn is_auto(self) -> bool {
        matches!(self, AgentSettingsMode::Auto)
    }
}

/// Global default plus per-account MCP permission overrides and account/folder allowlists.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentPermissions {
    pub default_mode: AgentMode,
    /// Access level for app, account, shortcut, folder, and AI settings.
    #[serde(default)]
    pub settings_mode: AgentSettingsMode,
    pub account_modes: std::collections::HashMap<i64, AgentMode>,
    /// Account ids explicitly hidden from MCP agents.
    #[serde(default)]
    pub disabled_accounts: Vec<i64>,
    /// Per-folder read visibility overrides (`true` = allowed, `false` = hidden).
    /// When absent, Spam (`junk`) and Trash (`trash`) default to hidden; all other folders default to allowed.
    #[serde(default)]
    pub folder_overrides: std::collections::HashMap<i64, bool>,
}

/// Whether an MCP agent may read a specific message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageReadability {
    Allowed,
    /// Hidden because the message (or another copy of it) is in a Spam/Trash folder of an enabled account.
    HiddenSpamTrash { account_id: i64, folder_id: i64, role: String },
    /// Hidden because its account is disabled or a non-Spam/Trash folder was explicitly excluded by the user.
    Denied,
}

impl AgentPermissions {
    pub fn for_account(&self, account_id: i64) -> AgentMode {
        self.account_modes.get(&account_id).copied().unwrap_or(self.default_mode)
    }

    pub fn is_account_allowed(&self, account_id: i64) -> bool {
        !self.disabled_accounts.contains(&account_id)
    }

    pub fn is_spam_or_trash_role(role: Option<&str>) -> bool {
        matches!(role, Some("junk" | "trash"))
    }

    pub fn is_folder_allowed(&self, folder: &Folder) -> bool {
        if !self.is_account_allowed(folder.account_id) {
            return false;
        }
        self.folder_overrides
            .get(&folder.id)
            .copied()
            .unwrap_or(!Self::is_spam_or_trash_role(folder.role.as_deref()))
    }

    pub fn allowed_folder_ids(&self, folders: &[Folder]) -> Vec<i64> {
        folders.iter().filter(|f| self.is_folder_allowed(f)).map(|f| f.id).collect()
    }

    /// True if at least one enabled account resolves to Auto (or default is Auto when no accounts exist).
    pub fn any_auto(&self, account_ids: &[i64]) -> bool {
        if account_ids.is_empty() {
            self.default_mode == AgentMode::Auto
        } else {
            account_ids
                .iter()
                .filter(|&&id| self.is_account_allowed(id))
                .any(|&id| self.for_account(id) == AgentMode::Auto)
        }
    }

    /// True only if default is Auto and every enabled account resolves to Auto.
    pub fn all_auto(&self, account_ids: &[i64]) -> bool {
        self.default_mode == AgentMode::Auto
            && account_ids
                .iter()
                .filter(|&&id| self.is_account_allowed(id))
                .all(|&id| self.for_account(id) == AgentMode::Auto)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AgentActionSpec {
    #[serde(rename_all = "camelCase")]
    MarkSeen { ids: Vec<i64>, seen: bool },
    #[serde(rename_all = "camelCase")]
    SetFlagged { ids: Vec<i64>, flagged: bool },
    #[serde(rename_all = "camelCase")]
    Archive { ids: Vec<i64> },
    #[serde(rename_all = "camelCase")]
    Trash { ids: Vec<i64> },
    #[serde(rename_all = "camelCase")]
    Junk { ids: Vec<i64>, junk: bool },
    #[serde(rename_all = "camelCase")]
    MoveTo { ids: Vec<i64>, folder_id: i64 },
    #[serde(rename_all = "camelCase")]
    Snooze { ids: Vec<i64>, until: i64 },
    #[serde(rename_all = "camelCase")]
    Unsnooze { ids: Vec<i64> },
    #[serde(rename_all = "camelCase")]
    DeleteDraft { account_id: i64, message_id: String },
    #[serde(rename_all = "camelCase")]
    CreateRule { rule: Rule },
    #[serde(rename_all = "camelCase")]
    UpdateRule { rule: Rule },
    #[serde(rename_all = "camelCase")]
    DeleteRule { id: i64 },
    /// Agent requests read access to currently hidden Spam/Trash folders (always requires approval).
    #[serde(rename_all = "camelCase")]
    AllowFolders { folder_ids: Vec<i64> },
    /// Recorded in Auto mode for the activity log (never queued as pending).
    #[serde(rename_all = "camelCase")]
    SendMail { to: Vec<String>, subject: String, send_at: Option<i64> },
    /// Updates validated app/notification/privacy preferences in SQLite settings.
    #[serde(rename_all = "camelCase")]
    UpdateSettings { changes: std::collections::BTreeMap<String, String> },
    /// Replaces keyboard shortcut bindings JSON.
    #[serde(rename_all = "camelCase")]
    UpdateShortcuts { bindings_json: String },
    /// Adds a new mail account; its password is staged in Keychain under `password_token` when queued.
    #[serde(rename_all = "camelCase")]
    AddAccount {
        account: Account,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password_token: Option<String>,
    },
    /// Updates an existing account; any new password is staged in Keychain under `password_token`.
    #[serde(rename_all = "camelCase")]
    UpdateAccount {
        account: Account,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password_token: Option<String>,
    },
    /// Permanently removes an account from Mailvern (always requires manual approval).
    #[serde(rename_all = "camelCase")]
    DeleteAccount { id: i64 },
    /// Reorders accounts in the sidebar.
    #[serde(rename_all = "camelCase")]
    ReorderAccounts { ids: Vec<i64> },
    /// Creates a new custom IMAP folder.
    #[serde(rename_all = "camelCase")]
    CreateFolder { account_id: i64, name: String, parent_id: Option<i64> },
    /// Renames a custom IMAP folder.
    #[serde(rename_all = "camelCase")]
    RenameFolder { folder_id: i64, new_name: String },
    /// Deletes a custom IMAP folder (always requires manual approval).
    #[serde(rename_all = "camelCase")]
    DeleteFolder { folder_id: i64 },
    /// Reorders folders in an account's sidebar.
    #[serde(rename_all = "camelCase")]
    ReorderFolders { account_id: i64, ids: Vec<i64> },
    /// Creates (`id == 0`) or updates (`id > 0`) a saved search.
    #[serde(rename_all = "camelCase")]
    SaveSavedSearch { id: i64, name: String, query: String, scope: SearchScope },
    /// Deletes a saved search.
    #[serde(rename_all = "camelCase")]
    DeleteSavedSearch { id: i64 },
    /// Updates AI provider, search/write models, and/or OpenRouter privacy preference.
    #[serde(rename_all = "camelCase")]
    UpdateAiSettings { changes: std::collections::BTreeMap<String, String> },
    /// Stores or clears an AI provider's API key in macOS Keychain (`key_token` stages the secret when queued).
    #[serde(rename_all = "camelCase")]
    SetAiKey {
        provider: String,
        #[serde(default)]
        clear: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key_token: Option<String>,
    },
}

impl AgentActionSpec {
    pub fn kind(&self) -> &'static str {
        match self {
            AgentActionSpec::MarkSeen { seen: true, .. } => "markRead",
            AgentActionSpec::MarkSeen { seen: false, .. } => "markUnread",
            AgentActionSpec::SetFlagged { flagged: true, .. } => "flag",
            AgentActionSpec::SetFlagged { flagged: false, .. } => "unflag",
            AgentActionSpec::Archive { .. } => "archive",
            AgentActionSpec::Trash { .. } => "trash",
            AgentActionSpec::Junk { junk: true, .. } => "junk",
            AgentActionSpec::Junk { junk: false, .. } => "notJunk",
            AgentActionSpec::MoveTo { .. } => "move",
            AgentActionSpec::Snooze { .. } => "snooze",
            AgentActionSpec::Unsnooze { .. } => "unsnooze",
            AgentActionSpec::DeleteDraft { .. } => "deleteDraft",
            AgentActionSpec::CreateRule { .. } => "createRule",
            AgentActionSpec::UpdateRule { .. } => "updateRule",
            AgentActionSpec::DeleteRule { .. } => "deleteRule",
            AgentActionSpec::AllowFolders { .. } => "allowFolders",
            AgentActionSpec::SendMail { .. } => "sendMail",
            AgentActionSpec::UpdateSettings { .. } => "updateSettings",
            AgentActionSpec::UpdateShortcuts { .. } => "updateShortcuts",
            AgentActionSpec::AddAccount { .. } => "addAccount",
            AgentActionSpec::UpdateAccount { .. } => "updateAccount",
            AgentActionSpec::DeleteAccount { .. } => "deleteAccount",
            AgentActionSpec::ReorderAccounts { .. } => "reorderAccounts",
            AgentActionSpec::CreateFolder { .. } => "createFolder",
            AgentActionSpec::RenameFolder { .. } => "renameFolder",
            AgentActionSpec::DeleteFolder { .. } => "deleteFolder",
            AgentActionSpec::ReorderFolders { .. } => "reorderFolders",
            AgentActionSpec::SaveSavedSearch { .. } => "saveSavedSearch",
            AgentActionSpec::DeleteSavedSearch { .. } => "deleteSavedSearch",
            AgentActionSpec::UpdateAiSettings { .. } => "updateAiSettings",
            AgentActionSpec::SetAiKey { .. } => "setAiKey",
        }
    }

    /// Keychain staging token for any secret associated with a pending action (never stored in SQLite).
    pub fn staged_secret_token(&self) -> Option<&str> {
        match self {
            AgentActionSpec::AddAccount { password_token, .. }
            | AgentActionSpec::UpdateAccount { password_token, .. } => password_token.as_deref(),
            AgentActionSpec::SetAiKey { key_token, .. } => key_token.as_deref(),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentMessagePreview {
    pub id: i64,
    pub subject: String,
    pub from_name: String,
    pub from_addr: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentActionPreview {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<AgentMessagePreview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// A queued or recently executed MCP agent action.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AgentAction {
    pub id: i64,
    pub account_id: Option<i64>,
    pub kind: String,
    pub summary: String,
    pub spec: AgentActionSpec,
    pub preview: AgentActionPreview,
    /// "pending" | "approved" | "rejected" | "failed" | "auto"
    pub status: String,
    pub error: Option<String>,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct BatchOutcome {
    pub succeeded: usize,
    pub failed: usize,
    pub errors: Vec<String>,
}

/// Consolidated startup payload returned by `Engine::bootstrap` in a single IPC call.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapData {
    pub accounts: Vec<Account>,
    pub folders: Vec<Folder>,
    pub smart_counts: SmartCounts,
    pub saved_searches: Vec<SavedSearch>,
    pub messages: Vec<MessageSummary>,
    pub outbox: Vec<OutboxItem>,
    pub pending_agent_actions: usize,
    pub settings: std::collections::HashMap<String, String>,
}
