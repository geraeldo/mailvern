#!/usr/bin/env node
// Exports the `@earendil-works/pi-ai` chat model catalog for all providers configured in
// `src/lib/ai/providers.ts` into `crates/mail-core/src/ai_catalog.json.gz` so the Rust
// MCP server can browse and validate the exact same model catalog offline.
import { writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const outPath = resolve(root, "crates/mail-core/src/ai_catalog.json.gz");

const SUPPORTED_APIS = new Set([
  "openai-completions",
  "openai-responses",
  "anthropic-messages",
  "google-generative-ai",
  "mistral-conversations",
]);

/** Mirrors `PROVIDERS` in `src/lib/ai/providers.ts`. */
const PROVIDERS = [
  {
    id: "openrouter",
    name: "OpenRouter",
    popular: true,
    mod: "openrouter.models",
    exportName: "OPENROUTER_MODELS",
    defaults: {
      search: ["anthropic/claude-haiku-5.5", "google/gemini-3.8-flash", "openai/gpt-5.6-luna"],
      write: ["anthropic/claude-sonnet-5.5", "anthropic/claude-opus-5.5", "google/gemini-4-carbon"],
    },
  },
  {
    id: "anthropic",
    name: "Anthropic",
    popular: true,
    mod: "anthropic.models",
    exportName: "ANTHROPIC_MODELS",
    defaults: {
      search: ["claude-haiku-5-5", "claude-haiku-4-5", "claude-sonnet-5-5"],
      write: ["claude-sonnet-5-5", "claude-opus-5-5", "claude-sonnet-4-6"],
    },
  },
  {
    id: "openai",
    name: "OpenAI",
    popular: true,
    mod: "openai.models",
    exportName: "OPENAI_MODELS",
    defaults: {
      search: ["gpt-5.4-mini", "gpt-5-mini", "gpt-4.1-mini"],
      write: ["gpt-5.4", "gpt-5", "gpt-4.1"],
    },
  },
  {
    id: "google",
    name: "Google Gemini",
    popular: true,
    mod: "google.models",
    exportName: "GOOGLE_MODELS",
    defaults: {
      search: ["gemini-3.8-flash", "gemini-2.5-flash", "gemini-flash-latest"],
      write: ["gemini-4-carbon", "gemini-2.5-pro", "gemini-pro-latest"],
    },
  },
  { id: "xai", name: "xAI", popular: true, mod: "xai.models", exportName: "XAI_MODELS" },
  { id: "mistral", name: "Mistral", popular: true, mod: "mistral.models", exportName: "MISTRAL_MODELS" },
  { id: "deepseek", name: "DeepSeek", popular: true, mod: "deepseek.models", exportName: "DEEPSEEK_MODELS" },
  { id: "groq", name: "Groq", popular: true, mod: "groq.models", exportName: "GROQ_MODELS" },
  { id: "ant-ling", name: "Ant Ling", mod: "ant-ling.models", exportName: "ANT_LING_MODELS" },
  { id: "baseten", name: "Baseten", mod: "baseten.models", exportName: "BASETEN_MODELS" },
  { id: "cerebras", name: "Cerebras", mod: "cerebras.models", exportName: "CEREBRAS_MODELS" },
  { id: "fireworks", name: "Fireworks", mod: "fireworks.models", exportName: "FIREWORKS_MODELS" },
  { id: "huggingface", name: "Hugging Face", mod: "huggingface.models", exportName: "HUGGINGFACE_MODELS" },
  { id: "kimi-coding", name: "Kimi For Coding", mod: "kimi-coding.models", exportName: "KIMI_CODING_MODELS" },
  { id: "meta", name: "Meta", mod: "meta.models", exportName: "META_MODELS" },
  { id: "minimax", name: "MiniMax", mod: "minimax.models", exportName: "MINIMAX_MODELS" },
  { id: "minimax-cn", name: "MiniMax CN", mod: "minimax-cn.models", exportName: "MINIMAX_CN_MODELS" },
  { id: "moonshotai", name: "Moonshot AI", mod: "moonshotai.models", exportName: "MOONSHOTAI_MODELS" },
  { id: "moonshotai-cn", name: "Moonshot AI CN", mod: "moonshotai-cn.models", exportName: "MOONSHOTAI_CN_MODELS" },
  { id: "nvidia", name: "NVIDIA", mod: "nvidia.models", exportName: "NVIDIA_MODELS" },
  { id: "opencode", name: "OpenCode Zen", mod: "opencode.models", exportName: "OPENCODE_MODELS" },
  { id: "opencode-go", name: "OpenCode Go", mod: "opencode-go.models", exportName: "OPENCODE_GO_MODELS" },
  { id: "qwen-token-plan", name: "Qwen Token Plan", mod: "qwen-token-plan.models", exportName: "QWEN_TOKEN_PLAN_MODELS" },
  { id: "qwen-token-plan-cn", name: "Qwen Token Plan CN", mod: "qwen-token-plan-cn.models", exportName: "QWEN_TOKEN_PLAN_CN_MODELS" },
  { id: "qwen-token-plan-individual", name: "Qwen Token Plan Individual", mod: "qwen-token-plan-individual.models", exportName: "QWEN_TOKEN_PLAN_INDIVIDUAL_MODELS" },
  { id: "qwen-token-plan-individual-cn", name: "Qwen Token Plan Individual CN", mod: "qwen-token-plan-individual-cn.models", exportName: "QWEN_TOKEN_PLAN_INDIVIDUAL_CN_MODELS" },
  { id: "together", name: "Together", mod: "together.models", exportName: "TOGETHER_MODELS" },
  { id: "vercel-ai-gateway", name: "Vercel AI Gateway", mod: "vercel-ai-gateway.models", exportName: "VERCEL_AI_GATEWAY_MODELS" },
  { id: "xiaomi", name: "Xiaomi", mod: "xiaomi.models", exportName: "XIAOMI_MODELS" },
  { id: "xiaomi-token-plan-ams", name: "Xiaomi Token Plan AMS", mod: "xiaomi-token-plan-ams.models", exportName: "XIAOMI_TOKEN_PLAN_AMS_MODELS" },
  { id: "xiaomi-token-plan-cn", name: "Xiaomi Token Plan CN", mod: "xiaomi-token-plan-cn.models", exportName: "XIAOMI_TOKEN_PLAN_CN_MODELS" },
  { id: "xiaomi-token-plan-sgp", name: "Xiaomi Token Plan SGP", mod: "xiaomi-token-plan-sgp.models", exportName: "XIAOMI_TOKEN_PLAN_SGP_MODELS" },
  { id: "zai", name: "Z.AI", mod: "zai.models", exportName: "ZAI_MODELS" },
  { id: "zai-coding-cn", name: "Z.AI Coding CN", mod: "zai-coding-cn.models", exportName: "ZAI_CODING_CN_MODELS" },
];

function fromPiModel(m, providerId) {
  const out = {
    id: m.id,
    name: m.name || m.id,
    provider: providerId,
    api: m.api,
    baseUrl: m.baseUrl,
    contextLength: m.contextWindow ?? 128000,
    maxOutput: m.maxTokens ?? null,
    vision: Array.isArray(m.input) && m.input.includes("image"),
    reasoning: !!m.reasoning,
    tools: true,
    input: m.cost?.input ?? 0,
    output: m.cost?.output ?? 0,
  };
  if (m.cost?.cacheRead !== undefined) out.cacheRead = m.cost.cacheRead;
  if (m.cost?.cacheWrite !== undefined) out.cacheWrite = m.cost.cacheWrite;
  if (m.headers && Object.keys(m.headers).length > 0) out.headers = m.headers;
  if (m.compat && Object.keys(m.compat).length > 0) out.compat = m.compat;
  if (m.thinkingLevelMap && Object.keys(m.thinkingLevelMap).length > 0) out.thinkingLevelMap = m.thinkingLevelMap;
  return out;
}

const catalog = [];
let totalModels = 0;

for (const p of PROVIDERS) {
  const imported = await import(`@earendil-works/pi-ai/providers/${p.mod}`);
  const raw = imported[p.exportName];
  if (!raw || typeof raw !== "object") {
    throw new Error(`Missing export ${p.exportName} in @earendil-works/pi-ai/providers/${p.mod}`);
  }
  const models = Object.values(raw)
    .filter((m) => m && m.type === "chat" && SUPPORTED_APIS.has(m.api))
    .map((m) => fromPiModel(m, p.id))
    .sort((a, b) => a.name.localeCompare(b.name));
  totalModels += models.length;
  const entry = {
    id: p.id,
    name: p.name,
    popular: !!p.popular,
    models,
  };
  if (p.defaults) entry.defaults = p.defaults;
  catalog.push(entry);
}

const json = JSON.stringify(catalog);
const gz = gzipSync(Buffer.from(json, "utf8"), { level: 9 });
writeFileSync(outPath, gz);
console.log(`Wrote ${catalog.length} providers (${totalModels} models): ${json.length} bytes JSON -> ${gz.length} bytes gzipped at ${outPath}`);
