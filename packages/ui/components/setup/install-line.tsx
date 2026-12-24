import type { KnownProvider } from "@tjommie/protocol";

// What to install when a provider's program isn't on this computer. OpenRouter runs through OpenCode.
export function InstallLine({ provider }: { provider: KnownProvider }) {
  if (provider === "codex")
    return (
      <>
        Install Codex with <code className="rounded-[6px] bg-code px-1 py-0.5 text-[12px]">npm install -g @openai/codex</code>, then check again.
      </>
    );
  const [name, address] =
    provider === "claude" ? ["Claude Code", "claude.com/claude-code"] : provider === "antigravity" ? ["Antigravity", "antigravity.google/docs/cli/install"] : ["OpenCode", "opencode.ai/docs"];
  return (
    <>
      Install {name} from{" "}
      <a href={`https://${address}`} target="_blank" rel="noreferrer" className="text-accent hover:underline">
        {address}
      </a>
      , then check again.
    </>
  );
}
