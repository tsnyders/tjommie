import type { AccountInfo, ModelInfo } from "@tjommie/protocol";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { ProviderUsage } from "../usage/provider-usage";
import { ModelList, filterModels, providerChoices } from "./model-row";

vi.mock("@/lib/connection", () => ({ request: vi.fn(), daemon: vi.fn() }));

const account = (provider: AccountInfo["provider"]) => ({ id: provider, provider, kind: "subscription" }) as AccountInfo;
const models = (count: number): ModelInfo[] => Array.from({ length: count }, (_, at) => ({ id: `vendor/model-${at}`, label: `Model ${at}`, isDefault: false }));

describe("the agent form's providers", () => {
  it("offers Claude and Codex always, and a new provider only with an account or when the agent already uses it", () => {
    const values = (accounts: AccountInfo[], present: "claude" | "antigravity") => providerChoices(accounts, present).map((each) => each.value);
    expect(values([], "claude")).toEqual(["claude", "codex"]);
    expect(values([account("openrouter")], "claude")).toEqual(["claude", "codex", "openrouter"]);
    expect(values([account("opencode")], "antigravity")).toEqual(["claude", "codex", "opencode", "antigravity"]);
  });

  it("gives a long model list one filter box, over name and id", () => {
    const list = (count: number) => renderToStaticMarkup(<ModelList tab="openrouter" models={models(count)} selected={null} onPick={() => {}} />);
    expect(list(12)).not.toContain('aria-label="Filter models"');
    expect(list(13)).toContain('aria-label="Filter models"');
    expect(filterModels(models(13), " MODEL 12 ").map((each) => each.id)).toEqual(["vendor/model-12"]);
    expect(filterModels(models(13), "vendor/model-3").map((each) => each.label)).toEqual(["Model 3"]);
    expect(filterModels(models(13), "")).toHaveLength(13);
  });

  it("shows no quota card for a provider without limit windows", () => {
    const out = renderToStaticMarkup(<ProviderUsage accounts={[account("opencode"), account("antigravity")]} now={new Date()} busy={null} problem={null} onRefresh={() => {}} />);
    expect(out).toBe("");
  });
});
