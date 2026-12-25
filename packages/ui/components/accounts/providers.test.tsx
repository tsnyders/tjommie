import type { AccountInfo, Bot, KnownProvider } from "@tjommie/protocol";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { bannerFor, focusReady, statusLine } from "@/lib/accounts";
import { AccountCard } from "./account-card";
import { KeyBody, SubscriptionBody } from "./account-dialogs";
import { addChoices, addSubscription } from "./accounts-section";

const requested = vi.hoisted(() => vi.fn());
vi.mock("@/lib/connection", () => ({ request: requested, daemon: () => ({ subscribe: () => () => {} }) }));

const NOW = new Date("2026-10-22T10:00:00.000Z");
const UNCHECKED = "Sign-in not checked. If you are already signed in, choose Check again.";
const own = (provider: "opencode" | "antigravity", signedIn = true, error: string | null = null): AccountInfo => ({
  id: "a1",
  provider,
  label: "Mine",
  kind: "subscription",
  isDefault: true,
  isFallback: false,
  spendingCapUsd: null,
  createdAt: "2026-10-01T00:00:00.000Z",
  hasCredential: false,
  setup: { provider, installed: true, version: "1.0.0", signedIn, account: null, plan: null, error },
  limits: [],
  signIn: null,
  spending: { knownUsd: 0, unknownRows: 0, capUsd: null, blocked: false },
});
const card = (account: AccountInfo) => renderToStaticMarkup(<AccountCard account={account} siblings={[account]} bots={[]} now={NOW} reopenUrl={null} focus={null} onDialog={() => {}} onSignedIn={() => {}} />);

beforeEach(() => requested.mockReset().mockResolvedValue({ id: "a1", url: null }));

describe("new providers in Accounts", () => {
  it("offers each provider its own ways to add an account", () => {
    const labels = (provider: KnownProvider, accounts: AccountInfo[] = []) => addChoices(provider, accounts).map((each) => each.label);
    expect(labels("claude")).toEqual(["Subscription", "API key"]);
    expect(labels("codex")).toEqual(["Subscription", "API key"]);
    expect(labels("opencode")).toEqual(["Use OpenCode's own sign-in", "API key"]);
    expect(labels("antigravity")).toEqual(["Use Antigravity's own sign-in", "API key"]);
    expect(labels("openrouter")).toEqual(["API key"]);
    expect(labels("opencode", [own("opencode")])).toEqual(["API key"]);
  });

  it("creates an own sign-in account and checks it, with no sign-in step", async () => {
    await addSubscription("opencode", "Mine", () => {}, () => {});
    expect(requested.mock.calls).toEqual([
      ["accounts.create", { provider: "opencode", label: "Mine", kind: "subscription" }],
      ["accounts.check", { id: "a1" }],
    ]);
  });

  it("still signs a Claude subscription in", async () => {
    await addSubscription("claude", "Mine", () => {}, () => {});
    expect(requested.mock.calls.map((call) => call[0])).toEqual(["accounts.create", "accounts.signIn"]);
  });

  it("treats an unchecked sign-in as a note, and offers Check again only", () => {
    expect(statusLine(own("opencode", true, UNCHECKED), NOW)).toEqual({ tone: "muted", text: UNCHECKED, actions: ["check"] });
    expect(statusLine(own("antigravity"), NOW)).toEqual({ tone: "ok", text: "Signed in", actions: ["check"] });
    const signedOut = "Not signed in. Open a terminal, run `agy login`, then choose Check again.";
    expect(statusLine(own("antigravity", false, signedOut), NOW)).toEqual({ tone: "problem", text: signedOut, actions: ["check"] });
    expect(statusLine(own("antigravity", false), NOW).actions).toEqual(["check"]);
    expect(focusReady("signin", own("antigravity"), ["check"])).toBe(true);
  });

  it("shows no limits text and no way to sign in on their cards", () => {
    const out = card(own("opencode"));
    expect(out).not.toContain("Limits show");
    expect(out).not.toContain(">Sign in<");
    expect(out).toContain("Check again");
  });

  it("sends a banner to the card, not to a sign-in", () => {
    const signedOut = "Not signed in. Open a terminal, run `agy login`, then choose Check again.";
    const account = own("antigravity", false, signedOut);
    const bot = { id: "b1", provider: "antigravity", state: "needs_setup", setupReason: "Check or sign in to this account in Accounts.", accountId: "a1", effectiveAccountId: null } as Bot;
    expect(bannerFor(bot, [account], NOW)).toEqual({ kind: "accountCheck", account, text: "Mine isn't signed in." });
    const broken = own("antigravity", false, "The check timed out.");
    expect(bannerFor(bot, [broken], NOW)).toEqual({ kind: "accountCheck", account: broken, text: "Mine could not be checked." });
    expect(card(account)).toMatch(/<code[^>]*>agy login<\/code>/);
  });

  it("words the own sign-in and key dialogs for the provider", () => {
    const signIn = renderToStaticMarkup(<SubscriptionBody provider="opencode" onClose={() => {}} onSubmit={async () => {}} />);
    expect(signIn).not.toContain("Add and sign in");
    expect(signIn).not.toContain("browser");
    const key = (provider: KnownProvider) => renderToStaticMarkup(<KeyBody provider={provider} onClose={() => {}} onSubmit={async () => {}} />);
    expect(key("opencode")).toContain("An Anthropic key (sk-ant-…) or an OpenCode key.");
    expect(key("antigravity")).toContain("A Gemini API key.");
    expect(key("openrouter")).toContain("An OpenRouter key (sk-or-…), from openrouter.ai/keys.");
    expect(key("openrouter")).not.toContain("Fallback for");
    expect(key("opencode")).not.toContain("Fallback for");
    expect(key("antigravity")).not.toContain("Fallback for");
    expect(card({ ...own("opencode"), kind: "api_key", hasCredential: true })).not.toContain("Fallback for");
    expect(key("openrouter")).toContain("given only to OpenCode, which runs OpenRouter.");
    expect(key("claude")).toContain("Fallback for Claude");
  });
});
