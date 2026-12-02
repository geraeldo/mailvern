//! Validation, Keychain naming, and HTML sanitization for Mailvern settings, shortcuts,
//! trusted senders, account metadata, and AI provider configuration.
//!
//! Shared by both Tauri IPC commands and the MCP server so every mutation enforces the
//! exact same invariants regardless of caller.

use crate::icons::is_shared_email_domain;
use crate::text::escape_html;
use anyhow::{anyhow, bail, Result};
use std::sync::OnceLock;

/// Legacy OpenRouter Keychain entry name (kept for backwards compatibility).
pub const OPENROUTER_KEYCHAIN_NAME: &str = "openrouter-api-key";
/// Non-secret flag in SQLite settings so startup avoids a Keychain IPC lookup.
pub const AI_CONFIGURED_KEY: &str = "ai_configured";

/// All supported AI provider IDs (mirrors `PROVIDERS` in `src/lib/ai/providers.ts`).
pub const AI_PROVIDER_IDS: &[&str] = &[
    "openrouter",
    "anthropic",
    "openai",
    "google",
    "xai",
    "mistral",
    "deepseek",
    "groq",
    "ant-ling",
    "baseten",
    "cerebras",
    "fireworks",
    "huggingface",
    "kimi-coding",
    "meta",
    "minimax",
    "minimax-cn",
    "moonshotai",
    "moonshotai-cn",
    "nvidia",
    "opencode",
    "opencode-go",
    "qwen-token-plan",
    "qwen-token-plan-cn",
    "qwen-token-plan-individual",
    "qwen-token-plan-individual-cn",
    "together",
    "vercel-ai-gateway",
    "xiaomi",
    "xiaomi-token-plan-ams",
    "xiaomi-token-plan-cn",
    "xiaomi-token-plan-sgp",
    "zai",
    "zai-coding-cn",
];

/// All valid keyboard shortcut action IDs (mirrors `ACTIONS` in `src/lib/shortcuts.svelte.ts`).
pub const SHORTCUT_ACTIONS: &[&str] = &[
    "next",
    "prev",
    "reply",
    "replyAll",
    "forward",
    "compose",
    "archive",
    "delete",
    "junk",
    "toggleUnread",
    "toggleFlag",
    "search",
    "sync",
    "settings",
    "send",
    "move",
    "snooze",
    "selectAll",
    "extendDown",
    "extendUp",
    "copyThread",
];

/// Default keyboard shortcut bindings (mirrors `DEFAULTS` in `src/lib/shortcuts.svelte.ts`).
pub fn default_shortcuts() -> std::collections::BTreeMap<String, Vec<String>> {
    let entries: &[(&str, &[&str])] = &[
        ("next", &["j", "arrowdown"]),
        ("prev", &["k", "arrowup"]),
        ("search", &["/", "mod+f"]),
        ("compose", &["c", "mod+n"]),
        ("reply", &["r"]),
        ("replyAll", &["a"]),
        ("forward", &["f"]),
        ("send", &["mod+enter"]),
        ("copyThread", &["mod+shift+c"]),
        ("archive", &["e"]),
        ("delete", &["#", "backspace", "delete", "mod+backspace"]),
        ("junk", &["mod+shift+j"]),
        ("move", &["v"]),
        ("snooze", &["b"]),
        ("selectAll", &["mod+a"]),
        ("extendDown", &["shift+j", "shift+arrowdown"]),
        ("extendUp", &["shift+k", "shift+arrowup"]),
        ("toggleUnread", &["u"]),
        ("toggleFlag", &["s"]),
        ("sync", &["mod+r"]),
        ("settings", &["mod+,"]),
    ];
    entries
        .iter()
        .map(|(k, vs)| ((*k).to_string(), vs.iter().map(|v| (*v).to_string()).collect()))
        .collect()
}

/// Loads keyboard shortcuts by merging saved overrides from SQLite onto `default_shortcuts()`.
pub fn load_shortcuts(raw: Option<&str>) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut merged = default_shortcuts();
    let Some(json) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return merged;
    };
    let Ok(saved) = serde_json::from_str::<std::collections::HashMap<String, Vec<String>>>(json) else {
        return merged;
    };
    for (k, v) in saved {
        if merged.contains_key(&k) {
            merged.insert(k, v);
        }
    }
    merged
}

/// Returns the macOS Keychain entry name for an AI provider's API key.
pub fn ai_keychain_name(provider: Option<&str>) -> Result<String> {
    let p = provider.unwrap_or("openrouter").trim();
    if p.is_empty() || p == "openrouter" {
        return Ok(OPENROUTER_KEYCHAIN_NAME.to_string());
    }
    if p.len() > 64 || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        bail!("Invalid AI provider id");
    }
    Ok(format!("ai-api-key-{p}"))
}

pub fn validate_ai_provider(provider: &str) -> Result<&'static str> {
    let trimmed = provider.trim();
    AI_PROVIDER_IDS
        .iter()
        .copied()
        .find(|&id| id == trimmed)
        .ok_or_else(|| anyhow!("Unknown AI provider {trimmed:?}"))
}

pub fn validate_theme(value: &str) -> Result<&'static str> {
    match value.trim() {
        "system" => Ok("system"),
        "light" => Ok("light"),
        "dark" => Ok("dark"),
        other => bail!("Theme must be 'system', 'light', or 'dark' (got {other:?})"),
    }
}

pub fn validate_badge_mode(value: &str) -> Result<&'static str> {
    match value.trim() {
        "new" => Ok("new"),
        "all" => Ok("all"),
        "off" => Ok("off"),
        other => bail!("Badge mode must be 'new', 'all', or 'off' (got {other:?})"),
    }
}

pub fn validate_account_badge_mode(value: &str) -> Result<&'static str> {
    match value.trim() {
        "" => Ok(""),
        "new" => Ok("new"),
        "all" => Ok("all"),
        "off" => Ok("off"),
        other => bail!("Account badge mode must be '', 'new', 'all', or 'off' (got {other:?})"),
    }
}

pub fn validate_remote_images(value: &str) -> Result<&'static str> {
    match value.trim() {
        "ask" => Ok("ask"),
        "strip_trackers" => Ok("strip_trackers"),
        "always" => Ok("always"),
        other => bail!("Remote images mode must be 'ask', 'strip_trackers', or 'always' (got {other:?})"),
    }
}

pub fn validate_undo_send(seconds: i64) -> Result<i64> {
    if !(0..=120).contains(&seconds) {
        bail!("Undo send window must be between 0 and 120 seconds (got {seconds})");
    }
    Ok(seconds)
}

pub fn validate_account_color(color: &str) -> Result<String> {
    let c = color.trim();
    if c.is_empty() {
        return Ok(String::new());
    }
    let hex = c.strip_prefix('#').ok_or_else(|| anyhow!("Account color must be a hex color like #2F6BFF or empty"))?;
    if !matches!(hex.len(), 3 | 6) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("Account color must be a 3- or 6-digit hex color like #2F6BFF (got {c:?})");
    }
    Ok(c.to_string())
}

fn domain_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)+$").unwrap()
    })
}

/// Normalizes and validates a trusted sender or domain entry (mirrors `src/lib/trust.ts`).
/// Rejects domain-level entries for shared public email providers like `@gmail.com`.
pub fn validate_trust_entry(raw: &str) -> Result<String> {
    let mut s = raw.trim().to_ascii_lowercase();
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        bail!("Enter a valid email address or domain (e.g. alice@example.com or @github.com)");
    }
    if let Some(rest) = s.strip_prefix("*@") {
        s = format!("@{rest}");
    }
    let entry = if let Some(domain) = s.strip_prefix('@') {
        if !domain_re().is_match(domain) {
            bail!("Invalid domain {raw:?}");
        }
        format!("@{domain}")
    } else if let Some(at) = s.find('@') {
        if s[at + 1..].contains('@') {
            bail!("Invalid email address {raw:?}");
        }
        let local = &s[..at];
        let domain = &s[at + 1..];
        if local.is_empty() || !domain_re().is_match(domain) {
            bail!("Invalid email address {raw:?}");
        }
        format!("{local}@{domain}")
    } else {
        if !domain_re().is_match(&s) {
            bail!("Invalid email address or domain {raw:?}");
        }
        format!("@{s}")
    };

    if let Some(domain) = entry.strip_prefix('@') {
        if is_shared_email_domain(domain) {
            bail!("{domain} is a shared email provider — trust a specific email address instead");
        }
    }
    Ok(entry)
}

pub fn validate_shortcut_action(action: &str) -> Result<&'static str> {
    let trimmed = action.trim();
    SHORTCUT_ACTIONS
        .iter()
        .copied()
        .find(|&id| id == trimmed)
        .ok_or_else(|| anyhow!("Unknown shortcut action {trimmed:?}"))
}

/// Validates and normalizes a shortcut combo (e.g. `"mod+shift+k"`, `"j"`, `"arrowdown"`, `"#"`).
pub fn validate_shortcut_combo(combo: &str) -> Result<String> {
    let raw = combo.trim().to_ascii_lowercase();
    if raw.is_empty() || raw.len() > 40 || raw.chars().any(char::is_whitespace) {
        bail!("Invalid shortcut combo {combo:?}");
    }
    const NAMED_KEYS: &[&str] = &[
        "arrowdown", "arrowup", "arrowleft", "arrowright", "enter", "backspace", "delete",
        "escape", "tab", "space", "pageup", "pagedown", "home", "end",
        "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12",
    ];
    let mut has_mod = false;
    let mut has_ctrl = false;
    let mut has_alt = false;
    let mut has_shift = false;
    let mut key: Option<&str> = None;

    // Handle literal "+" key (either "+" or "mod++").
    let parts: Vec<&str> = if raw == "+" {
        vec!["+"]
    } else if let Some(prefix) = raw.strip_suffix("++") {
        let mut p: Vec<&str> = prefix.split('+').collect();
        p.push("+");
        p
    } else {
        raw.split('+').collect()
    };

    for (i, &part) in parts.iter().enumerate() {
        let is_last = i + 1 == parts.len();
        if !is_last {
            match part {
                "mod" | "cmd" | "meta" => has_mod = true,
                "ctrl" | "control" => has_ctrl = true,
                "alt" | "option" => has_alt = true,
                "shift" => has_shift = true,
                _ => bail!("Unknown modifier {part:?} in shortcut {combo:?}"),
            }
        } else {
            let valid_key = (part.chars().count() == 1 && part.bytes().all(|b| b.is_ascii_graphic()))
                || NAMED_KEYS.contains(&part);
            if !valid_key {
                bail!("Invalid key {part:?} in shortcut {combo:?}");
            }
            key = Some(part);
        }
    }

    let key = key.ok_or_else(|| anyhow!("Shortcut {combo:?} is missing a key"))?;
    let mut normalized = Vec::new();
    if has_mod {
        normalized.push("mod");
    }
    if has_ctrl {
        normalized.push("ctrl");
    }
    if has_alt {
        normalized.push("alt");
    }
    if has_shift {
        normalized.push("shift");
    }
    normalized.push(key);
    Ok(normalized.join("+"))
}

// ---------- signature HTML sanitizer ----------

const DROP_SUBTREE_TAGS: &[&str] = &[
    "script", "style", "iframe", "object", "embed", "applet", "svg", "math",
    "noscript", "template", "head", "title", "form", "input", "textarea",
    "select", "button", "meta", "link", "base",
];

const SAFE_SIGNATURE_TAGS: &[&str] = &[
    "b", "strong", "i", "em", "u", "s", "strike", "sub", "sup", "small", "code",
    "br", "hr", "p", "div", "span", "a", "ul", "ol", "li", "blockquote",
    "h1", "h2", "h3", "h4", "h5", "h6", "table", "thead", "tbody", "tfoot",
    "tr", "td", "th", "img", "font",
];

const VOID_TAGS: &[&str] = &["br", "hr", "img"];

const SAFE_CSS_PROPS: &[&str] = &[
    "color", "background-color", "font-family", "font-size", "font-weight",
    "font-style", "text-decoration", "text-align", "line-height",
    "margin", "margin-top", "margin-bottom", "margin-left", "margin-right",
    "padding", "padding-top", "padding-bottom", "padding-left", "padding-right",
    "border", "border-top", "border-bottom", "border-left", "border-right",
    "border-color", "border-radius", "border-collapse",
    "width", "max-width", "height", "vertical-align", "white-space",
    "letter-spacing", "opacity",
];

fn is_safe_href(raw: &str) -> bool {
    let cleaned: String = raw.chars().filter(|c| !c.is_control() && !c.is_whitespace()).collect();
    let low = cleaned.to_ascii_lowercase();
    low.starts_with("https://") || low.starts_with("http://") || low.starts_with("mailto:") || low.starts_with("tel:")
}

fn is_safe_data_image(raw: &str) -> bool {
    let trimmed = raw.trim();
    let low = trimmed.to_ascii_lowercase();
    let prefix = ["data:image/png;base64,", "data:image/jpeg;base64,", "data:image/jpg;base64,", "data:image/gif;base64,", "data:image/webp;base64,"]
        .iter()
        .find(|p| low.starts_with(**p));
    let Some(p) = prefix else { return false };
    let body = &trimmed[p.len()..];
    !body.is_empty() && body.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'\r' | b'\n' | b' '))
}

fn strip_css_comments(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn sanitize_css_style(raw: &str) -> Option<String> {
    let cleaned = strip_css_comments(raw);
    let mut kept = Vec::new();
    for part in cleaned.split(';') {
        let Some((prop, val)) = part.split_once(':') else { continue };
        let prop = prop.trim().to_ascii_lowercase();
        let val = val.trim();
        if !SAFE_CSS_PROPS.contains(&prop.as_str()) || val.is_empty() {
            continue;
        }
        let low_val = val.to_ascii_lowercase();
        if val.contains(['\\', '{', '}', '<', '>'])
            || low_val.contains("url(")
            || low_val.contains("expression(")
            || low_val.contains("@import")
            || low_val.contains("javascript:")
            || low_val.contains("behavior:")
        {
            continue;
        }
        kept.push(format!("{prop}:{val}"));
    }
    (!kept.is_empty()).then(|| kept.join(";"))
}

fn parse_attrs(raw: &str) -> Vec<(String, String)> {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut out = Vec::new();
    while i < len {
        while i < len && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= len {
            break;
        }
        let name_start = i;
        while i < len && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'=' | b'/' | b'>') {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = raw[name_start..i].to_ascii_lowercase();
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if i < len && bytes[i] == b'=' {
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < len && matches!(bytes[i], b'"' | b'\'') {
                let quote = bytes[i];
                i += 1;
                let vstart = i;
                while i < len && bytes[i] != quote {
                    i += 1;
                }
                let v = raw[vstart..i].to_string();
                if i < len {
                    i += 1;
                }
                v
            } else {
                let vstart = i;
                while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                raw[vstart..i].to_string()
            }
        } else {
            String::new()
        };
        out.push((name, val));
    }
    out
}

fn is_safe_font_color(val: &str) -> bool {
    let v = val.trim();
    if let Some(hex) = v.strip_prefix('#') {
        return (3..=8).contains(&hex.len()) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    if (3..=20).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_alphabetic()) {
        return true;
    }
    if let Some(inner) = v.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let nums: Vec<&str> = inner.split(',').map(str::trim).collect();
        return nums.len() == 3 && nums.iter().all(|n| !n.is_empty() && n.len() <= 3 && n.bytes().all(|b| b.is_ascii_digit()));
    }
    false
}

/// Strict allowlist HTML sanitizer for account signatures stored via MCP (or Rust callers).
/// Strips scripts, event handlers, dangerous tags/attributes, remote images, and unsafe CSS,
/// while preserving standard rich signature markup (`<b>`, `<a>`, `<br>`, inline styles, etc.).
pub fn sanitize_signature_html(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let mut out = String::with_capacity(raw.len());
    let mut pos = 0;
    let mut open_stack: Vec<&'static str> = Vec::new();
    let mut skip_tag: Option<(&str, usize)> = None;

    while let Some(rel_lt) = raw[pos..].find('<') {
        let lt = pos + rel_lt;
        if skip_tag.is_none() {
            out.push_str(&raw[pos..lt]);
        }

        // Skip HTML comments completely.
        if lower[lt..].starts_with("<!--") {
            pos = lower[lt + 4..].find("-->").map_or(raw.len(), |i| lt + 4 + i + 3);
            continue;
        }

        // Find tag end, respecting quoted attribute strings so `>` inside quotes doesn't split the tag.
        let mut i = lt + 1;
        let bytes = raw.as_bytes();
        let mut quote: Option<u8> = None;
        let mut gt = None;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                quote = Some(b);
            } else if b == b'>' {
                gt = Some(i);
                break;
            }
            i += 1;
        }
        let Some(gt) = gt else {
            if skip_tag.is_none() {
                out.push_str(&escape_html(&raw[lt..]));
            }
            pos = raw.len();
            break;
        };

        let inner = raw[lt + 1..gt].trim();
        let inner_low = lower[lt + 1..gt].trim();
        pos = gt + 1;

        if inner.is_empty() || inner.starts_with('!') || inner.starts_with('?') {
            continue;
        }

        let closing = inner_low.starts_with('/');
        let after_slash = inner_low.trim_start_matches('/').trim_start();
        let name_len = after_slash
            .find(|c: char| c.is_whitespace() || c == '/')
            .unwrap_or(after_slash.len());
        let name = &after_slash[..name_len];

        if let Some((drop_name, depth)) = skip_tag {
            if name == drop_name {
                if closing {
                    if depth <= 1 {
                        skip_tag = None;
                    } else {
                        skip_tag = Some((drop_name, depth - 1));
                    }
                } else if !inner_low.ends_with('/') {
                    skip_tag = Some((drop_name, depth + 1));
                }
            }
            continue;
        }

        if let Some(&dropped) = DROP_SUBTREE_TAGS.iter().find(|&&t| t == name) {
            if !closing && !inner_low.ends_with('/') && !matches!(dropped, "input" | "meta" | "link" | "base" | "embed") {
                skip_tag = Some((dropped, 1));
            }
            continue;
        }

        let Some(&safe_tag) = SAFE_SIGNATURE_TAGS.iter().find(|&&t| t == name) else {
            // Unwrap unknown tags (drop the tag itself, keep inner text).
            continue;
        };

        if closing {
            if let Some(idx) = open_stack.iter().rposition(|&t| t == safe_tag) {
                while open_stack.len() > idx {
                    let t = open_stack.pop().unwrap();
                    out.push_str(&format!("</{t}>"));
                }
            }
            continue;
        }

        // Extract raw attribute slice preserving original casing for values.
        let raw_after_name = inner
            .trim_start_matches('/')
            .trim_start()
            .get(name_len..)
            .unwrap_or("");
        let attrs = parse_attrs(raw_after_name);
        let mut kept_attrs: Vec<(String, String)> = Vec::new();
        for (k, v) in attrs {
            match (safe_tag, k.as_str()) {
                (_, "style") => {
                    if let Some(s) = sanitize_css_style(&v) {
                        kept_attrs.push(("style".into(), s));
                    }
                }
                ("a", "href") if is_safe_href(&v) => {
                    kept_attrs.push(("href".into(), v.trim().to_string()));
                }
                ("img", "src") if is_safe_data_image(&v) => {
                    kept_attrs.push(("src".into(), v.trim().to_string()));
                }
                ("img", "alt") => {
                    kept_attrs.push(("alt".into(), v));
                }
                ("img", "width" | "height") if (1..=4).contains(&v.trim().len()) && v.trim().bytes().all(|b| b.is_ascii_digit()) => {
                    kept_attrs.push((k, v.trim().to_string()));
                }
                ("td" | "th", "colspan" | "rowspan") if (1..=3).contains(&v.trim().len()) && v.trim().bytes().all(|b| b.is_ascii_digit()) => {
                    kept_attrs.push((k, v.trim().to_string()));
                }
                ("table" | "tr" | "td" | "th" | "div" | "p", "align")
                    if matches!(v.trim().to_ascii_lowercase().as_str(), "left" | "center" | "right" | "justify") =>
                {
                    kept_attrs.push(("align".into(), v.trim().to_ascii_lowercase()));
                }
                ("tr" | "td" | "th", "valign")
                    if matches!(v.trim().to_ascii_lowercase().as_str(), "top" | "middle" | "bottom" | "baseline") =>
                {
                    kept_attrs.push(("valign".into(), v.trim().to_ascii_lowercase()));
                }
                ("font", "color") if is_safe_font_color(&v) => {
                    kept_attrs.push(("color".into(), v.trim().to_string()));
                }
                _ => {}
            }
        }

        if safe_tag == "img" && !kept_attrs.iter().any(|(k, _)| k == "src") {
            continue;
        }

        out.push('<');
        out.push_str(safe_tag);
        for (k, v) in kept_attrs {
            out.push(' ');
            out.push_str(&k);
            out.push_str("=\"");
            out.push_str(&escape_html(&v));
            out.push('"');
        }
        out.push('>');

        if !VOID_TAGS.contains(&safe_tag) && !inner_low.ends_with('/') {
            open_stack.push(safe_tag);
        }
    }

    if skip_tag.is_none() {
        out.push_str(&raw[pos..]);
    }
    while let Some(t) = open_stack.pop() {
        out.push_str(&format!("</{t}>"));
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_keychain_and_provider_validation() {
        assert_eq!(ai_keychain_name(None).unwrap(), "openrouter-api-key");
        assert_eq!(ai_keychain_name(Some("openrouter")).unwrap(), "openrouter-api-key");
        assert_eq!(ai_keychain_name(Some("anthropic")).unwrap(), "ai-api-key-anthropic");
        assert!(ai_keychain_name(Some("../evil")).is_err());

        assert_eq!(validate_ai_provider("openai").unwrap(), "openai");
        assert!(validate_ai_provider("not-a-provider").is_err());
    }

    #[test]
    fn enum_and_color_validators() {
        assert_eq!(validate_theme("dark").unwrap(), "dark");
        assert!(validate_theme("neon").is_err());
        assert_eq!(validate_badge_mode("new").unwrap(), "new");
        assert!(validate_badge_mode("").is_err());
        assert_eq!(validate_account_badge_mode("").unwrap(), "");
        assert_eq!(validate_remote_images("strip_trackers").unwrap(), "strip_trackers");
        assert!(validate_remote_images("none").is_err());
        assert_eq!(validate_undo_send(10).unwrap(), 10);
        assert!(validate_undo_send(-1).is_err());
        assert!(validate_undo_send(121).is_err());
        assert_eq!(validate_account_color("").unwrap(), "");
        assert_eq!(validate_account_color("#2F6BFF").unwrap(), "#2F6BFF");
        assert!(validate_account_color("red").is_err());
    }

    #[test]
    fn trust_entry_validation_blocks_shared_providers() {
        assert_eq!(validate_trust_entry("Alice@Example.COM").unwrap(), "alice@example.com");
        assert_eq!(validate_trust_entry("github.com").unwrap(), "@github.com");
        assert_eq!(validate_trust_entry("*@stripe.com").unwrap(), "@stripe.com");
        assert_eq!(validate_trust_entry("friend@gmail.com").unwrap(), "friend@gmail.com");
        assert!(validate_trust_entry("@gmail.com").is_err());
        assert!(validate_trust_entry("yahoo.co.id").is_err());
        assert!(validate_trust_entry("not a domain").is_err());
    }

    #[test]
    fn shortcut_action_and_combo_validation() {
        assert_eq!(validate_shortcut_action("archive").unwrap(), "archive");
        assert!(validate_shortcut_action("nuke").is_err());

        assert_eq!(validate_shortcut_combo("Cmd+Shift+K").unwrap(), "mod+shift+k");
        assert_eq!(validate_shortcut_combo("shift+mod+arrowDown").unwrap(), "mod+shift+arrowdown");
        assert_eq!(validate_shortcut_combo("#").unwrap(), "#");
        assert_eq!(validate_shortcut_combo("mod++").unwrap(), "mod++");
        assert!(validate_shortcut_combo("").is_err());
        assert!(validate_shortcut_combo("super+k").is_err());
    }

    #[test]
    fn signature_html_sanitizer_strips_xss_and_keeps_safe_markup() {
        let dirty = r#"<b>Alex Rivera</b><br><a href="https://acme.co" onclick="alert(1)" style="color:#2F6BFF;background:url(https://evil.co/x)">Acme</a><script>alert(1)</script><img src="https://evil.co/pixel.gif"><a href="javascript:alert(1)">bad</a>"#;
        let clean = sanitize_signature_html(dirty);
        assert_eq!(
            clean,
            r#"<b>Alex Rivera</b><br><a href="https://acme.co" style="color:#2F6BFF">Acme</a><a>bad</a>"#
        );

        let svg = r#"<p>Hi</p><svg onload="alert(1)"><script>x</script></svg><iframe src="https://evil.co">x</iframe>"#;
        assert_eq!(sanitize_signature_html(svg), "<p>Hi</p>");

        let data_img = r#"<img src="data:image/png;base64,iVBORw0KGgo=" alt="Logo" width="64">"#;
        assert_eq!(
            sanitize_signature_html(data_img),
            r#"<img src="data:image/png;base64,iVBORw0KGgo=" alt="Logo" width="64">"#
        );
        let svg_data = r#"<img src="data:image/svg+xml;base64,PHN2Zz4=">"#;
        assert_eq!(sanitize_signature_html(svg_data), "");
    }
}
