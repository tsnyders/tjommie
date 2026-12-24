// @vitest-environment happy-dom
import type { AccountInfo, KnownProvider } from "@tjommie/protocol";
import { act, type ComponentProps } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, vi } from "vitest";
import NewBotPage from "@/app/bots/new/page";
import { startProvider } from "@/lib/accounts";
import { update } from "@/lib/store";

vi.mock("next/navigation", () => ({ useRouter: () => ({ back: () => {}, push: () => {} }) }));
vi.mock("next/link", () => ({ default: ({ children, ...props }: ComponentProps<"a">) => <a {...props}>{children}</a> }));
vi.mock("@/lib/connection", () => ({ request: vi.fn(async () => [{ id: "gemini", label: "Gemini", isDefault: true }]), daemon: () => ({ subscribe: () => () => {} }) }));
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
    expect(startProvider([])).toBe("claude");
    expect(startProvider([keyed("openrouter"), keyed("claude")])).toBe("claude");
    expect(startProvider([keyed("claude", false), keyed("openrouter"), keyed("codex")])).toBe("codex");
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
});
