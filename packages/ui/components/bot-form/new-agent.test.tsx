// @vitest-environment happy-dom
import type { AccountInfo, KnownProvider } from "@tjommie/protocol";
import { act, type ComponentProps } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, vi } from "vitest";
import NewBotPage from "@/app/bots/new/page";
import { ModelRow } from "./model-row";
import { startAccount } from "@/lib/accounts";
import { update } from "@/lib/store";

vi.mock("next/navigation", () => ({ useRouter: () => ({ back: () => {}, push: () => {} }) }));
vi.mock("next/link", () => ({ default: ({ children, ...props }: ComponentProps<"a">) => <a {...props}>{children}</a> }));
vi.mock("@/lib/connection", () => ({ request: vi.fn(async (_: string, { accountId }: { accountId?: string }) => (accountId === "go" ? [{ id: "kimi", label: "Kimi", isDefault: false }] : [{ id: "gemini", label: "Gemini", isDefault: true }])), daemon: () => ({ subscribe: () => () => {} }) }));
Reflect.set(globalThis, "IS_REACT_ACT_ENVIRONMENT", true);

const keyed = (provider: KnownProvider, hasCredential = true): AccountInfo => ({
  id: provider,
  provider,
  label: provider,
  kind: "api_key",
  isDefault: true,
  isFallback: false,
  spendingCapUsd: 5,
  createdAt: "2026-10-01T00:00:00.000Z",
  hasCredential,
  setup: null,
  limits: [],
  signIn: null,
  spending: { knownUsd: 0, unknownRows: 0, capUsd: 5, blocked: false },
});

const button = (text: string): HTMLElement => {
  const found = [...document.querySelectorAll<HTMLElement>("button, [role=radio]")].find((each) => each.textContent === text);
  if (!found) throw new Error(`No button ${text}`);
  return found;
};

describe("a new agent", () => {
  it("starts on Claude unless only another provider is ready", () => {
    const claude = { provider: "claude", accountId: null };
    expect(startAccount([])).toEqual(claude);
    expect(startAccount([keyed("openrouter"), keyed("claude")])).toEqual(claude);
    expect(startAccount([keyed("claude", false), { ...keyed("claude"), isDefault: false }, keyed("codex")])).toEqual(claude);
    expect(startAccount([keyed("claude", false), keyed("openrouter"), keyed("codex")])).toEqual({ provider: "codex", accountId: null });
    const second = { ...keyed("opencode"), id: "second", isDefault: false };
    expect(startAccount([keyed("opencode", false), second])).toEqual({ provider: "opencode", accountId: "second" });
  });

  it("can't be created on Antigravity until Full auto", async () => {
    update((state) => ({ ...state, accounts: [keyed("antigravity")] }));
    const root = createRoot(document.body.appendChild(document.createElement("div")));
    await act(async () => root.render(<NewBotPage />));
    expect(button("Create agent").hasAttribute("disabled")).toBe(true);
    expect(document.querySelector("footer")?.textContent).toContain("Antigravity can only run on Full auto");
    await act(async () => button("Full auto").click());
    await act(async () => button("Use Full auto").click());
    expect(button("Create agent").hasAttribute("disabled")).toBe(false);
    expect(document.querySelector("footer")?.textContent).not.toContain("Antigravity can only");
    await act(async () => root.unmount());
  });

  it("takes a model the chosen account has", async () => {
    update((state) => ({ ...state, accounts: [keyed("opencode"), { ...keyed("opencode"), id: "go", label: "Go", isDefault: false }] }));
    const chosen = vi.fn();
    const root = createRoot(document.body.appendChild(document.createElement("div")));
    await act(async () => root.render(<ModelRow provider="opencode" model="gemini" accountId={null} onChange={chosen} />));
    await act(async () => document.querySelector<HTMLElement>("button")?.click());
    const go = [...document.querySelectorAll<HTMLElement>("button")].find((each) => each.textContent?.startsWith("Go"));
    await act(async () => go?.click());
    expect(chosen).toHaveBeenCalledWith({ provider: "opencode", model: "kimi", accountId: "go" });
    await act(async () => root.unmount());
  });
});
