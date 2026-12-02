<p align="center">
  <img src="src-tauri/icons/icon.png" width="128" height="128" alt="Mailvern icon">
</p>

<h1 align="center">Mailvern</h1>

<p align="center">
  Fast, local-first IMAP email client for macOS — zero telemetry, BYOK AI, and a full local MCP server.<br>
  <a href="https://github.com/geraeldo/mailvern/releases/latest"><b>Download for macOS</b></a>
</p>

- **Local first & lightweight.** Built with Rust and Tauri (not Electron). Your mail is cached locally in SQLite, so lists and search never wait on the network.
- **Zero telemetry.** No analytics, no crash reporting, no account, and no Mailvern servers. Mailvern connects directly to your mail servers and—only when you invoke AI—your chosen AI provider.
- **BYOK AI.** Ask questions about your mail with cited answers, rephrase drafts, and draft rules using your own API key from OpenRouter, Anthropic, OpenAI, Google Gemini, and more.
- **Full local MCP server.** Let coding agents like Claude Code, Codex, and OpenCode search and organize mail, read attachments, manage drafts and rules, send mail, and even configure Mailvern—gated by per-account approval controls.

## Features

- Unified inbox across accounts, with Unread, Flagged, and Saved Search views
- Push mail through IMAP IDLE
- Conversations grouped across folders
- Instant local search with operators (`from:`, `is:unread`, `has:attachment`, …), plus server results
- Undo Send, Send Later, drafts saved as you type, Markdown shortcuts, and plain-text paste
- Snooze
- Rules that file, flag, forward, and answer new mail (with AI rule drafting)
- Sandboxed email rendering, remote image and tracker blocking, and phishing warnings
- Calendar invites with RSVP
- Rephrase with AI in the composer
- Per-account notifications and Dock badge
- Light and dark themes, rebindable shortcuts, and built-in auto-updates

## MCP for AI agents

Enable **Settings › Agent access** to run Mailvern's local MCP server (`http://127.0.0.1:47823/mcp`, Streamable HTTP, bearer-token protected) while the app is open:

- **Read & search:** Local and server search, message counts/grouping, full threads, and attachment reading (PDF, Office documents, images, text).
- **Drafts, triage, rules & sending:** Create/edit drafts, archive/move/flag/snooze/trash messages, manage mail rules, and send mail (routed through Undo Send when enabled).
- **App & AI configuration (opt-in):** Optionally let agents inspect and update preferences, notifications, shortcuts, accounts, custom folders, saved searches, and AI providers/models/API keys.
- **Built-in guardrails:** Per-account **Ask before acting** vs. **Run automatically** modes, Spam and Trash hidden by default to defend against prompt injection (opt-in per request), and destructive actions (deleting accounts or folders) always queued for manual approval.

## Install

Download `Mailvern_<version>_universal.dmg` from [Releases](https://github.com/geraeldo/mailvern/releases), open it and drag Mailvern to Applications. It runs on Apple Silicon and Intel Macs with macOS 12 or later.

### "Mailvern can't be opened" (Open Anyway)

Mailvern isn't signed with an Apple Developer ID yet, so macOS blocks it the first time you open it:

1. Open Mailvern. When macOS says it can't verify the developer, click **Done** (not Move to Trash).
2. Open **System Settings › Privacy & Security** and scroll down to **Security**.
3. Next to "Mailvern was blocked to protect your Mac", click **Open Anyway**, then confirm with your password or Touch ID.

On macOS 14 and earlier you can instead right-click the app in Finder and choose **Open**. If macOS says Mailvern "is damaged and can't be opened", clear the download flag in Terminal:

```bash
xattr -dr com.apple.quarantine /Applications/Mailvern.app
```

### Accounts

Mailvern signs in to IMAP and SMTP with a password. It doesn't support OAuth ("Sign in with Google/Microsoft") yet, so:

- **Gmail** works with an [App Password](https://myaccount.google.com/apppasswords), which needs 2-Step Verification. Some Google Workspace admins turn these off.
- **Outlook, Hotmail and Microsoft 365** don't work. Microsoft no longer accepts passwords over IMAP.
- **iCloud, Yahoo, Fastmail, Zoho, Proton Bridge** and most other IMAP servers work, some with an app password.

## Build from source

You need Node.js and a Rust toolchain.

```bash
npm install
npm run tauri dev
```

`npm run dev` on its own serves the UI in a browser with sample data, for UI work. To build the app:

```bash
npm run tauri build
```

The app ends up in `target/release/bundle/macos/Mailvern.app`.

### Releasing

Bump the version in `src-tauri/tauri.conf.json`, `package.json` and `src-tauri/Cargo.toml`, commit and push to `main`, then:

```bash
npm run release
```

It builds a universal `.dmg` and, after you confirm, publishes it as GitHub Release `v<version>`. Add `-- --build-only` to only build it.

To try an MCP agent against a made-up mailbox instead of real mail (add `--auto` for automatic mode):

```bash
cargo run -p mail-mcp --example serve
```

## How it's built

- Rust core (`crates/mail-core`): IMAP sync, IDLE push, SQLite cache with full-text search, SMTP sending.
- Tauri 2 shell (`src-tauri`) with a Svelte UI (`src`).
- MCP server (`crates/mail-mcp`), served by the app at `http://127.0.0.1:47823/mcp` only while it's open and only to requests with its access token.

## Your data & privacy

- **Zero telemetry:** Mailvern collects no analytics, usage metrics, or crash reports, and has no backend servers.
- **Direct network traffic only:** Mail connects directly to your IMAP/SMTP servers. AI requests go straight to the provider you picked, only when you use AI. Sender logos/BIMI icons (optional) are fetched directly from the sender's own domain rather than a third-party icon proxy. Update checks query GitHub Releases.
- **Local storage & Keychain:** Accounts, signatures, and the mail cache live in `~/Library/Application Support/app.mailvern/mailvern.db`. Passwords and AI API keys are stored in the macOS Keychain (service "Mailvern"), never in the database. Replacing the app never touches either.
- The database is versioned with `PRAGMA user_version`. On launch, any pending upgrades run in order, each in its own transaction. Before upgrading, a backup is written next to the database as `mailvern.v<old>.bak`.
- A database from a newer Mailvern is refused, not modified.
- Never change the bundle identifier `app.mailvern`. It decides where the data lives.

### Changing the schema

Append a new entry to `MIGRATIONS` in `crates/mail-core/src/db/migrations.rs`, for example `ALTER TABLE ... ADD COLUMN ...`. Never edit or reorder an entry that has shipped. Run `cargo test -p mail-core`.

## License

[MIT](LICENSE)
