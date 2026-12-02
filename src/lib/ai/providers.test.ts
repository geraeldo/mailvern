import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { gunzipSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import { PROVIDERS, SUPPORTED_APIS, getProvider } from "./providers";

describe("AI providers", () => {
  it("resolves known providers and falls back to openrouter", () => {
    expect(getProvider("anthropic").id).toBe("anthropic");
    expect(getProvider("google").id).toBe("google");
    expect(getProvider("openai").id).toBe("openai");
    expect(getProvider("unknown-provider").id).toBe("openrouter");
    expect(getProvider(null).id).toBe("openrouter");
  });

  it("loads chat models with supported APIs for every registered provider", async () => {
    expect(PROVIDERS.length).toBe(34);
    for (const p of PROVIDERS) {
      const models = await p.loadCatalog();
      expect(models.length, `${p.id} should have chat models`).toBeGreaterThan(0);
      for (const m of models) {
        expect(SUPPORTED_APIS.has(m.api), `${p.id}/${m.id} has unsupported api ${m.api}`).toBe(true);
        expect(m.baseUrl.startsWith("https://"), `${p.id}/${m.id} should use https`).toBe(true);
      }
    }
  });

  it("keeps embedded Rust pi-ai catalog in sync with PROVIDERS", () => {
    const gz = readFileSync(resolve(process.cwd(), "crates/mail-core/src/ai_catalog.json.gz"));
    const catalog = JSON.parse(gunzipSync(gz).toString("utf8")) as { id: string; models: { id: string }[] }[];
    expect(catalog.map((p) => p.id)).toEqual(PROVIDERS.map((p) => p.id));
    for (const p of catalog) {
      expect(p.models.length, `${p.id} in embedded catalog should have models`).toBeGreaterThan(0);
    }
  });
});
