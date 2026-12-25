import type { ProviderSetup } from "@tjommie/protocol";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { cardView } from "@/lib/setup";
import { diagnosticReport } from "../settings/diagnostics";
import { cardContent, cardProviders } from "./provider-cards";

vi.mock("@/lib/connection", () => ({ request: vi.fn(), daemon: vi.fn() }));

const base = { installed: true, version: "1.0.0", signedIn: true, account: null, plan: null, error: null };
const on = { onSignIn: () => {}, onCancel: () => {}, onPrepare: () => {}, onCheck: () => {} };
const shown = (entry: Extract<ProviderSetup, { provider: "opencode" | "antigravity" | "openrouter" }>) => {
  const { body, actions } = cardContent(cardView(entry, { signingIn: false, preparing: false }), entry.provider, false, false, on, entry.error);
  return renderToStaticMarkup(
    <>
      {body}
      {actions}
    </>,
  );
};

describe("first-run cards for the new providers", () => {
  it("adds a card only when the daemon sends a setup entry", () => {
    expect(cardProviders(null)).toEqual(["claude", "codex"]);
    expect(cardProviders([{ provider: "openrouter", ...base }])).toEqual(["claude", "codex", "openrouter"]);
  });

  it("shows the daemon's note on a signed-in card, with Check again and no sign-in", () => {
    const out = shown({ provider: "opencode", ...base, error: "Sign-in not checked. If you are already signed in, choose Check again." });
    expect(out).toContain("Sign-in not checked.");
    expect(out).toContain("Check again");
    expect(out).not.toContain("Sign in to");
    expect(out).not.toContain("different account");
  });

  it("says what to install, and what is wrong when signed out", () => {
    expect(shown({ provider: "openrouter", ...base, installed: false, signedIn: false })).toContain("Install OpenCode from");
    expect(shown({ provider: "antigravity", ...base, signedIn: false, error: "Not signed in. Open a terminal, run `agy login`, then choose Check again." })).toContain("agy login");
    expect(shown({ provider: "antigravity", ...base, signedIn: false })).toContain("Not signed in.");
  });

  it("puts a new provider the computer has into a diagnostic report", () => {
    const report = JSON.parse(diagnosticReport({ device: {}, host: { providers: [{ provider: "opencode", version: "1.2.3" }] }, speech: {}, connection: {}, paired: false, platform: "windows", attachments: true }));
    expect(report.host.providers).toEqual([
      { provider: "claude", version: null },
      { provider: "codex", version: null },
      { provider: "opencode", version: "1.2.3" },
    ]);
  });
});
