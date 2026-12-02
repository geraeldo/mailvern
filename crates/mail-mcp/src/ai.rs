//! AI provider, model catalog browsing, model selection, and API key tools.
//!
//! Gated by `AgentSettingsMode` (Mailvern › Settings › Agent access › App & settings):
//! - `Off`: hidden from `tools/list` and refused if called directly.
//! - `Approval`: read tools run immediately (API keys never exposed); mutations queue for approval
//!   with any new API key staged in macOS Keychain rather than SQLite.
//! - `Auto`: mutations (including setting/clearing API keys) apply immediately.

use crate::tools::{parse, text, Out};
use crate::Ctx;
use anyhow::{anyhow, bail, Result};
use mail_core::ai_catalog::{self, AiModelInfo};
use mail_core::model::{AgentActionPreview, AgentActionSpec, AgentSettingsMode};
use mail_core::settings::{validate_ai_provider, AI_CONFIGURED_KEY, AI_PROVIDER_IDS};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub fn list() -> Vec<Value> {
    let read_only = json!({ "readOnlyHint": true });
    let write_ann = json!({ "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false });

    vec![
        json!({
            "name": "get_ai_settings",
            "title": "Read AI provider & model settings",
            "description": "Read Mailvern's current AI configuration: active provider, whether an API key is configured (the key itself is never returned), chosen Search & Rules model, chosen Writing model, and OpenRouter privacy setting.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": read_only,
        }),
        json!({
            "name": "list_ai_providers",
            "title": "List supported AI providers",
            "description": "List all AI providers supported by Mailvern (from the pi-ai catalog) with their provider id, display name, and number of chat models.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": read_only,
        }),
        json!({
            "name": "list_ai_models",
            "title": "Browse available AI models",
            "description": "Browse or search the full pi-ai model catalog for a provider (defaults to the active AI provider, or pass provider: 'all' to search across every provider). Supports filtering by query, tools, vision, reasoning, and pagination. For OpenRouter, set live: true to query OpenRouter's live models endpoint.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "provider": { "type": "string", "description": "Provider id from list_ai_providers, or 'all' to search across all providers. Defaults to the active provider." },
                    "query": { "type": "string", "description": "Case-insensitive filter matching model id or display name (e.g. 'claude', 'gemini', 'gpt-5', 'flash')." },
                    "tools": { "type": "boolean", "description": "Filter by tool-calling support (required for the Search & Rules model)." },
                    "vision": { "type": "boolean", "description": "Filter by image/vision input support." },
                    "reasoning": { "type": "boolean", "description": "Filter by reasoning support." },
                    "live": { "type": "boolean", "description": "OpenRouter only: fetch live models from openrouter.ai instead of the bundled pi-ai catalog." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Max models per page (default 30)." },
                    "offset": { "type": "integer", "minimum": 0, "description": "Pagination offset (default 0)." },
                },
                "additionalProperties": false,
            },
            "annotations": read_only,
        }),
        json!({
            "name": "update_ai_settings",
            "title": "Change AI provider, models, or privacy",
            "description": "Switch the active AI provider, select the Search & Rules model (must support tools) and/or Writing model by model id (from list_ai_models), or toggle OpenRouter's privateOnly routing. Switching providers automatically picks default models for the new provider unless you specify searchModel/writeModel. Runs right away when App & settings is automatic, or queues for approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "provider": { "type": "string", "enum": AI_PROVIDER_IDS, "description": "Active AI provider id." },
                    "searchModel": { "type": "string", "description": "Model id for Search & Rules (must support tools). Pass '' to clear." },
                    "writeModel": { "type": "string", "description": "Model id for Writing/Rephrasing. Pass '' to clear." },
                    "privateOnly": { "type": "boolean", "description": "OpenRouter only: skip providers that store or train on requests." },
                },
                "additionalProperties": false,
            },
            "annotations": write_ann,
        }),
        json!({
            "name": "set_ai_api_key",
            "title": "Set or clear an AI provider API key",
            "description": "Save an API key in macOS Keychain for an AI provider (defaults to the active provider), or pass an empty string '' to remove it. Runs right away when App & settings is automatic, or queues for approval (staging the key in Keychain rather than SQLite). Keys are write-only and never returned.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "key": { "type": "string", "description": "API key to store in macOS Keychain, or '' to remove the key." },
                    "provider": { "type": "string", "enum": AI_PROVIDER_IDS, "description": "Target provider id. Defaults to the active AI provider." },
                },
                "required": ["key"],
                "additionalProperties": false,
            },
            "annotations": write_ann,
        }),
    ]
}

pub async fn call(ctx: &Ctx, name: &str, args: Value) -> Option<Result<Out>> {
    Some(match name {
        "get_ai_settings" => get_ai_settings(ctx),
        "list_ai_providers" => list_ai_providers(ctx),
        "list_ai_models" => list_ai_models(ctx, args).await,
        "update_ai_settings" => update_ai_settings(ctx, args).await,
        "set_ai_api_key" => set_ai_api_key(ctx, args),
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

fn active_provider(ctx: &Ctx) -> Result<String> {
    let raw = ctx.engine.setting("ai_provider")?;
    Ok(raw
        .as_deref()
        .and_then(|p| validate_ai_provider(p).ok())
        .unwrap_or("openrouter")
        .to_string())
}

fn fmt_price(m: &AiModelInfo) -> String {
    let f = |n: f64| {
        if n >= 10.0 {
            format!("{n:.0}")
        } else if n >= 0.01 {
            format!("{n:.2}")
        } else {
            format!("{n:.3}")
        }
    };
    if m.input == 0.0 && m.output == 0.0 {
        "Free".into()
    } else {
        format!("${} in / ${} out per 1M", f(m.input), f(m.output))
    }
}

fn fmt_ctx(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M ctx", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1000 {
        format!("{}k ctx", tokens / 1000)
    } else {
        format!("{tokens} ctx")
    }
}

fn fmt_model_row(m: &AiModelInfo, show_provider: bool) -> String {
    let mut caps = Vec::new();
    if m.tools {
        caps.push("tools");
    }
    if m.vision {
        caps.push("vision");
    }
    if m.reasoning {
        caps.push("reasoning");
    }
    let caps_str = if caps.is_empty() { String::new() } else { format!(" · {}", caps.join(", ")) };
    let prov = if show_provider { format!(" [{}]", m.provider) } else { String::new() };
    format!("- {}{prov} — {} · {} · {}{caps_str}", m.id, m.name, fmt_ctx(m.context_length), fmt_price(m))
}

fn describe_saved_model(raw: Option<&String>) -> String {
    let Some(s) = raw.map(String::as_str).filter(|s| !s.trim().is_empty()) else {
        return "not set".into();
    };
    match serde_json::from_str::<AiModelInfo>(s) {
        Ok(m) => format!("{} ({}, {}, {})", m.id, m.name, m.provider, fmt_price(&m)),
        Err(_) => "invalid/unreadable".into(),
    }
}

fn get_ai_settings(ctx: &Ctx) -> Result<Out> {
    let _ = require_settings_mode(ctx)?;
    let map = ctx.engine.settings_many(&["ai_provider", "ai_search_model", "ai_write_model", "ai_private", AI_CONFIGURED_KEY])?;
    let provider_id = map
        .get("ai_provider")
        .and_then(|p| validate_ai_provider(p).ok())
        .unwrap_or("openrouter");
    let provider_name = ai_catalog::provider(provider_id).map(|p| p.name.as_str()).unwrap_or(provider_id);
    let has_key = match map.get(AI_CONFIGURED_KEY).map(String::as_str) {
        Some("1") => true,
        Some("0") => false,
        _ => ctx.engine.has_ai_key(Some(provider_id)).unwrap_or(false),
    };
    let private_only = map.get("ai_private").map(String::as_str) != Some("0");

    let out = [
        format!("Active provider: {provider_id} ({provider_name})"),
        format!("API key: {}", if has_key { "configured (stored in Keychain)" } else { "not set" }),
        format!("Search & Rules model: {}", describe_saved_model(map.get("ai_search_model"))),
        format!("Writing model: {}", describe_saved_model(map.get("ai_write_model"))),
        format!("OpenRouter privateOnly (no storage/training): {}", if private_only { "on" } else { "off" }),
    ]
    .join("\n");
    Ok(text(out))
}

fn list_ai_providers(ctx: &Ctx) -> Result<Out> {
    let _ = require_settings_mode(ctx)?;
    let active = active_provider(ctx)?;
    let all = ai_catalog::providers();
    let lines: Vec<String> = all
        .iter()
        .map(|p| {
            let mut tags = Vec::new();
            if p.id == active {
                tags.push("active");
            }
            if p.popular {
                tags.push("popular");
            }
            let tag_str = if tags.is_empty() { String::new() } else { format!(" [{}]", tags.join(", ")) };
            format!("- {} — {} ({} models){tag_str}", p.id, p.name, p.models.len())
        })
        .collect();
    Ok(text(format!("{} supported AI providers:\n{}", all.len(), lines.join("\n"))))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
struct ListModelsArgs {
    provider: Option<String>,
    query: Option<String>,
    tools: Option<bool>,
    vision: Option<bool>,
    reasoning: Option<bool>,
    live: bool,
    limit: Option<usize>,
    offset: Option<usize>,
}

async fn list_ai_models(ctx: &Ctx, args: Value) -> Result<Out> {
    let _ = require_settings_mode(ctx)?;
    let a: ListModelsArgs = parse(args)?;
    let target = match a.provider.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) if p.eq_ignore_ascii_case("all") => None,
        Some(p) => Some(validate_ai_provider(p)?.to_string()),
        None => Some(active_provider(ctx)?),
    };

    let mut live_note = String::new();
    let pool: Vec<AiModelInfo> = match target.as_deref() {
        Some("openrouter") if a.live => match ai_catalog::fetch_live_openrouter_models().await {
            Ok(models) => {
                live_note = " (live OpenRouter catalog)".into();
                models
            }
            Err(e) => {
                live_note = format!(" (live fetch failed: {e}; using bundled pi-ai catalog)");
                ai_catalog::provider("openrouter").map(|p| p.models.clone()).unwrap_or_default()
            }
        },
        Some(pid) => ai_catalog::provider(pid)
            .ok_or_else(|| anyhow!("Unknown provider {pid:?}"))?
            .models
            .clone(),
        None => ai_catalog::providers().iter().flat_map(|p| p.models.iter().cloned()).collect(),
    };

    let needle = a.query.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_ascii_lowercase);
    let filtered: Vec<&AiModelInfo> = pool
        .iter()
        .filter(|m| {
            if let Some(q) = &needle {
                let hay_id = m.id.to_ascii_lowercase();
                let hay_name = m.name.to_ascii_lowercase();
                if !q.split_whitespace().all(|w| hay_id.contains(w) || hay_name.contains(w)) {
                    return false;
                }
            }
            if let Some(t) = a.tools {
                if m.tools != t {
                    return false;
                }
            }
            if let Some(v) = a.vision {
                if m.vision != v {
                    return false;
                }
            }
            if let Some(r) = a.reasoning {
                if m.reasoning != r {
                    return false;
                }
            }
            true
        })
        .collect();

    let total = filtered.len();
    let limit = a.limit.unwrap_or(30).clamp(1, 100);
    let offset = a.offset.unwrap_or(0);
    let scope_label = match target.as_deref() {
        Some(pid) => ai_catalog::provider(pid)
            .map(|p| format!("{} ({})", p.name, p.id))
            .unwrap_or_else(|| pid.to_string()),
        None => "all providers".into(),
    };

    if total == 0 {
        return Ok(text(format!("0 models match in {scope_label}{live_note}. Try a broader query or another provider.")));
    }

    let show_provider = target.is_none();
    let page: Vec<String> = filtered
        .iter()
        .skip(offset)
        .take(limit)
        .map(|m| fmt_model_row(m, show_provider))
        .collect();
    let shown_end = (offset + page.len()).min(total);
    let mut out = format!(
        "{total} model{} match in {scope_label}{live_note} (showing {}–{}):\n\n{}",
        if total == 1 { "" } else { "s" },
        if page.is_empty() { 0 } else { offset + 1 },
        shown_end,
        page.join("\n")
    );
    if shown_end < total {
        out.push_str(&format!("\n\nMore: use offset {shown_end}."));
    }
    Ok(text(out))
}

async fn resolve_model(provider_id: &str, model_id: &str) -> Result<AiModelInfo> {
    if let Some(m) = ai_catalog::find_model(provider_id, model_id) {
        return Ok(m.clone());
    }
    if provider_id == "openrouter" {
        if let Ok(live) = ai_catalog::fetch_live_openrouter_models().await {
            let needle = model_id.trim();
            if let Some(m) = live
                .into_iter()
                .find(|m| m.id == needle || m.id.eq_ignore_ascii_case(needle))
            {
                return Ok(m);
            }
        }
    }
    bail!("Unknown model {model_id:?} for provider {provider_id:?}. Use list_ai_models to find valid model ids.");
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
struct UpdateAiSettingsArgs {
    provider: Option<String>,
    search_model: Option<String>,
    write_model: Option<String>,
    private_only: Option<bool>,
}

async fn update_ai_settings(ctx: &Ctx, args: Value) -> Result<Out> {
    let mode = require_settings_mode(ctx)?;
    let a: UpdateAiSettingsArgs = parse(args)?;
    let current_provider = active_provider(ctx)?;
    let target_provider = match &a.provider {
        Some(p) => validate_ai_provider(p)?.to_string(),
        None => current_provider.clone(),
    };
    let provider_changed = target_provider != current_provider;

    let mut changes: BTreeMap<String, String> = BTreeMap::new();
    let mut notes: Vec<String> = Vec::new();

    if a.provider.is_some() {
        changes.insert("ai_provider".into(), target_provider.clone());
        let pname = ai_catalog::provider(&target_provider).map(|p| p.name.as_str()).unwrap_or(&target_provider);
        notes.push(format!("provider → {pname} ({target_provider})"));
    }

    if let Some(sm) = &a.search_model {
        let trimmed = sm.trim();
        if trimmed.is_empty() {
            changes.insert("ai_search_model".into(), String::new());
            notes.push("clear search model".into());
        } else {
            let model = resolve_model(&target_provider, trimmed).await?;
            if !model.tools {
                bail!("Model {} doesn't support tool calling and cannot be used as the Search & Rules model.", model.id);
            }
            changes.insert("ai_search_model".into(), serde_json::to_string(&model)?);
            notes.push(format!("search model → {}", model.id));
        }
    } else if provider_changed {
        if let Some(def) = ai_catalog::default_model(&target_provider, "search") {
            changes.insert("ai_search_model".into(), serde_json::to_string(def)?);
            notes.push(format!("search model → {} (default)", def.id));
        } else {
            changes.insert("ai_search_model".into(), String::new());
        }
    }

    if let Some(wm) = &a.write_model {
        let trimmed = wm.trim();
        if trimmed.is_empty() {
            changes.insert("ai_write_model".into(), String::new());
            notes.push("clear writing model".into());
        } else {
            let model = resolve_model(&target_provider, trimmed).await?;
            changes.insert("ai_write_model".into(), serde_json::to_string(&model)?);
            notes.push(format!("writing model → {}", model.id));
        }
    } else if provider_changed {
        if let Some(def) = ai_catalog::default_model(&target_provider, "write") {
            changes.insert("ai_write_model".into(), serde_json::to_string(def)?);
            notes.push(format!("writing model → {} (default)", def.id));
        } else {
            changes.insert("ai_write_model".into(), String::new());
        }
    }

    if let Some(po) = a.private_only {
        changes.insert("ai_private".into(), if po { "1" } else { "0" }.into());
        notes.push(format!("OpenRouter privateOnly → {}", if po { "on" } else { "off" }));
    }

    if changes.is_empty() {
        bail!("Specify at least one of provider, searchModel, writeModel, or privateOnly.");
    }

    let detail = notes.join("; ");
    let summary = if notes.len() == 1 {
        format!("Update AI setting: {}", notes[0])
    } else {
        "Update AI settings".into()
    };
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: None,
        until: None,
        detail: Some(detail.clone()),
    };
    let spec = AgentActionSpec::UpdateAiSettings { changes: changes.clone() };

    if mode.is_auto() {
        ctx.engine.apply_ai_settings_batch(&changes)?;
        let _ = ctx.engine.record_auto_agent_action(None, spec, summary, preview);
        Ok(text(format!("Updated AI settings: {detail}.")))
    } else {
        let queued = ctx.engine.queue_agent_action(None, spec, summary.clone(), preview)?;
        Ok(text(format!(
            "Queued for approval (#{}): {summary}.\n  {detail}\nTell the user to review and approve it in Mailvern › Settings › Agent access.",
            queued.id
        )))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SetAiKeyArgs {
    key: String,
    #[serde(default)]
    provider: Option<String>,
}

fn set_ai_api_key(ctx: &Ctx, args: Value) -> Result<Out> {
    let mode = require_settings_mode(ctx)?;
    let a: SetAiKeyArgs = parse(args)?;
    let provider_id = match a.provider.as_deref() {
        Some(p) => validate_ai_provider(p)?.to_string(),
        None => active_provider(ctx)?,
    };
    let provider_name = ai_catalog::provider(&provider_id).map(|p| p.name.as_str()).unwrap_or(&provider_id);
    let trimmed = a.key.trim();
    let clear = trimmed.is_empty();

    let summary = if clear {
        format!("Remove {provider_name} API key")
    } else {
        format!("Set {provider_name} API key")
    };
    let detail = if clear {
        format!("Clears stored Keychain key for {provider_id}")
    } else {
        format!("Key {} for {provider_id} (stored in macOS Keychain)", mail_core::secrets::mask_secret(trimmed))
    };
    let preview = AgentActionPreview {
        messages: vec![],
        target_folder: None,
        until: None,
        detail: Some(detail.clone()),
    };

    if mode.is_auto() {
        ctx.engine.set_ai_key(trimmed, Some(&provider_id))?;
        let _ = ctx.engine.record_auto_agent_action(
            None,
            AgentActionSpec::SetAiKey { provider: provider_id.clone(), clear, key_token: None },
            summary,
            preview,
        );
        if clear {
            Ok(text(format!("Removed {provider_name} ({provider_id}) API key from Keychain.")))
        } else {
            Ok(text(format!("Saved {provider_name} ({provider_id}) API key in Keychain.")))
        }
    } else {
        let key_token = if clear {
            None
        } else {
            Some(mail_core::secrets::stage_pending_secret(trimmed)?)
        };
        let queued = ctx.engine.queue_agent_action(
            None,
            AgentActionSpec::SetAiKey { provider: provider_id, clear, key_token },
            summary.clone(),
            preview,
        )?;
        Ok(text(format!(
            "Queued for approval (#{}): {summary}.\n  {detail}\nTell the user to review and approve it in Mailvern › Settings › Agent access.",
            queued.id
        )))
    }
}
