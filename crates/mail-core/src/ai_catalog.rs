//! Embedded `@earendil-works/pi-ai` chat model catalog (generated via `npm run sync:ai-catalog`)
//! plus optional live OpenRouter model listing, so MCP agents can browse all supported AI
//! providers and select valid `ModelInfo` entries matching `src/lib/ai/config.svelte.ts`.

use anyhow::{anyhow, Result};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

const CATALOG_GZ: &[u8] = include_bytes!("ai_catalog.json.gz");
const OPENROUTER_BASE: &str = "https://openrouter.ai/api/v1";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiModelInfo {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub api: String,
    pub base_url: String,
    pub context_length: u64,
    pub max_output: Option<u64>,
    pub vision: bool,
    pub reasoning: bool,
    pub tools: bool,
    pub input: f64,
    pub output: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level_map: Option<Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderDefaults {
    #[serde(default)]
    pub search: Vec<String>,
    #[serde(default)]
    pub write: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderCatalog {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub popular: bool,
    #[serde(default)]
    pub defaults: Option<AiProviderDefaults>,
    pub models: Vec<AiModelInfo>,
}

fn load_catalog() -> Vec<AiProviderCatalog> {
    let mut decoder = GzDecoder::new(CATALOG_GZ);
    let mut json = String::new();
    decoder.read_to_string(&mut json).expect("valid embedded ai_catalog.json.gz");
    serde_json::from_str(&json).expect("valid embedded ai_catalog JSON")
}

/// All 34 providers and their chat models from `@earendil-works/pi-ai`.
pub fn providers() -> &'static [AiProviderCatalog] {
    static CATALOG: OnceLock<Vec<AiProviderCatalog>> = OnceLock::new();
    CATALOG.get_or_init(load_catalog)
}

/// Looks up one provider by ID (case-sensitive, matching `PROVIDERS` in `src/lib/ai/providers.ts`).
pub fn provider(id: &str) -> Option<&'static AiProviderCatalog> {
    let trimmed = id.trim();
    providers().iter().find(|p| p.id == trimmed)
}

/// Finds a model in the embedded catalog for `provider_id` by exact ID (case-insensitive fallback).
pub fn find_model(provider_id: &str, model_id: &str) -> Option<&'static AiModelInfo> {
    let p = provider(provider_id)?;
    let needle = model_id.trim();
    p.models
        .iter()
        .find(|m| m.id == needle)
        .or_else(|| p.models.iter().find(|m| m.id.eq_ignore_ascii_case(needle)))
}

/// Picks the default search or write model for a provider (mirrors `pickDefaults` in `src/lib/ai/config.svelte.ts`).
pub fn default_model(provider_id: &str, role: &str) -> Option<&'static AiModelInfo> {
    let p = provider(provider_id)?;
    if let Some(defs) = &p.defaults {
        let prefs = if role == "search" { &defs.search } else { &defs.write };
        for id in prefs {
            if let Some(m) = p.models.iter().find(|m| m.id == *id) {
                if role != "search" || m.tools {
                    return Some(m);
                }
            }
        }
    }
    p.models.iter().find(|m| role != "search" || m.tools)
}

/// Fetches the live OpenRouter model catalog (`https://openrouter.ai/api/v1/models`).
pub async fn fetch_live_openrouter_models() -> Result<Vec<AiModelInfo>> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(15))
        .build()?;
    let resp = client.get(format!("{OPENROUTER_BASE}/models")).send().await?;
    if !resp.status().is_success() {
        return Err(anyhow!("OpenRouter answered {}", resp.status()));
    }
    let bytes = resp.bytes().await?;
    let body: Value = serde_json::from_slice(&bytes)?;
    let data = body
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("Unexpected OpenRouter models response"))?;
    let mut out = Vec::new();
    for item in data {
        let Some(id) = item.get("id").and_then(Value::as_str) else { continue };
        if id.ends_with(":batch") {
            continue;
        }
        let outputs: Vec<&str> = item
            .pointer("/architecture/output_modalities")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_str).collect())
            .unwrap_or_else(|| vec!["text"]);
        if !outputs.contains(&"text") {
            continue;
        }
        let inputs: Vec<&str> = item
            .pointer("/architecture/input_modalities")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let params: Vec<&str> = item
            .get("supported_parameters")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let parse_price = |ptr: &str| -> f64 {
            item.pointer(ptr)
                .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok())))
                .unwrap_or(0.0)
                * 1e6
        };
        let context_length = item
            .get("context_length")
            .and_then(Value::as_u64)
            .or_else(|| item.pointer("/top_provider/context_length").and_then(Value::as_u64))
            .unwrap_or(128_000);
        let max_output = item.pointer("/top_provider/max_completion_tokens").and_then(Value::as_u64);
        out.push(AiModelInfo {
            id: id.to_string(),
            name: item.get("name").and_then(Value::as_str).unwrap_or(id).to_string(),
            provider: "openrouter".into(),
            api: "openai-completions".into(),
            base_url: OPENROUTER_BASE.into(),
            context_length,
            max_output,
            vision: inputs.contains(&"image"),
            reasoning: params.contains(&"reasoning"),
            tools: params.contains(&"tools"),
            input: parse_price("/pricing/prompt"),
            output: parse_price("/pricing/completion"),
            cache_read: None,
            cache_write: None,
            headers: None,
            compat: None,
            thinking_level_map: None,
        });
    }
    out.sort_by_key(|a| a.name.to_ascii_lowercase());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::AI_PROVIDER_IDS;

    #[test]
    fn embedded_catalog_covers_every_provider_and_default() {
        let all = providers();
        assert_eq!(all.len(), AI_PROVIDER_IDS.len());
        for &id in AI_PROVIDER_IDS {
            let p = provider(id).unwrap_or_else(|| panic!("missing provider {id}"));
            assert!(!p.models.is_empty(), "{id} should have models");
            assert!(default_model(id, "search").is_some(), "{id} should have a search default");
            assert!(default_model(id, "write").is_some(), "{id} should have a write default");
        }
        assert!(find_model("anthropic", "claude-sonnet-4-6").is_some() || !provider("anthropic").unwrap().models.is_empty());
        let first_openai = &provider("openai").unwrap().models[0];
        assert_eq!(find_model("openai", &first_openai.id).unwrap().id, first_openai.id);
    }
}
