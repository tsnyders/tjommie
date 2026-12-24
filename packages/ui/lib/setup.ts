import type { KnownProvider, ProviderSetup, Provider } from "@tjommie/protocol";

export const PROVIDER_NAME: Record<KnownProvider, string> = { claude: "Claude Code", codex: "Codex", opencode: "OpenCode", antigravity: "Antigravity", openrouter: "OpenRouter" };

// The short name, where a sentence names the account rather than the program.
// These sign in (or take a key) outside Tjommie: it never starts a sign-in for them, and they report no limit windows.
export const checkOnly = (provider: Provider): boolean => provider === "opencode" || provider === "antigravity" || provider === "openrouter";

export const SHORT_NAME: Record<KnownProvider, string> = { ...PROVIDER_NAME, claude: "Claude" };

export type SandboxView = "ready" | "needed" | "preparing" | "unavailable";
export type CardView =
  | { kind: "checking" }
  | { kind: "not_installed" }
  | { kind: "signing_in" }
  | { kind: "signed_in"; account: string | null; plan: string | null; sandbox: SandboxView | null }
  | { kind: "problem"; reason: string }
  | { kind: "signed_out" };

// What a provider's setup card shows (WF9). `signingIn` and `preparing` belong to this window: the person clicked
// Sign in or Set up, and the daemon hasn't reported the outcome yet.
export function cardView(setup: ProviderSetup | undefined, local: { signingIn: boolean; preparing: boolean }): CardView {
  if (!setup || setup.provider === "unknown") return { kind: "checking" };
  if (!setup.installed) return { kind: "not_installed" };
  if (local.signingIn) return { kind: "signing_in" };
  if (setup.signedIn) {
    let sandbox: SandboxView | null = null;
    if (setup.provider === "codex") {
      if (setup.sandbox === "ready") sandbox = "ready";
      else if (local.preparing) sandbox = "preparing";
      else sandbox = setup.sandbox === "unavailable" ? "unavailable" : "needed";
    }
    return { kind: "signed_in", account: setup.account, plan: setup.plan, sandbox };
  }
  if (setup.error) return { kind: "problem", reason: setup.error };
  return { kind: "signed_out" };
}

const reportOf = (setup: ProviderSetup | undefined) => (setup && setup.provider !== "unknown" ? setup : undefined);

// Whether two reports of a provider say the same about its sign-in. A card that's signing in stays so until the
// report changes: setup.changed also arrives for other reasons (Check again, the other provider, the sandbox).
export const sameSignIn = (a: ProviderSetup | undefined, b: ProviderSetup | undefined): boolean => {
  const first = reportOf(a);
  const second = reportOf(b);
  return first?.signedIn === second?.signedIn && first?.account === second?.account;
};

// Each provider's sign-in in progress: the report when Sign in was clicked, and the daemon's id for that attempt.
export type SignIns = Partial<Record<KnownProvider, { since: ProviderSetup | undefined; attempt: string }>>;

// Drops the sign-ins that are over: their attempt ended, or the provider's report changed. Returns the same
// object when none is, so it can be compared by identity during render.
export function liveSignIns(signIns: SignIns, ended: string[], setup: ProviderSetup[] | null): SignIns {
  const live = Object.entries(signIns).filter(
    ([provider, entry]) => !ended.includes(entry.attempt) && sameSignIn(setup?.find((item) => item.provider === provider), entry.since),
  );
  return live.length === Object.keys(signIns).length ? signIns : Object.fromEntries(live);
}

// Both providers' entries when the setup check itself fails, so each card shows the reason and Check again
// instead of "Checking" forever.
export function failedSetup(reason: string): ProviderSetup[] {
  const failed = { installed: true, version: null, signedIn: false, account: null, plan: null, error: reason };
  return [
    { provider: "claude", ...failed },
    { provider: "codex", ...failed, sandbox: "unavailable" },
  ];
}

// "Max plan", from the CLI's plan name.
export const planLabel = (plan: string | null): string | null => (plan ? `${plan.slice(0, 1).toUpperCase()}${plan.slice(1)} plan` : null);
