import type { ReactNode } from "react";
import type { KnownProvider } from "@tjommie/protocol";

const CODE = "rounded-[6px] bg-code px-1 py-0.5 text-[12px]";

// The daemon puts commands in backticks.
export const withCode = (text: string): ReactNode => text.split("`").map((part, index) => (index % 2 ? <code key={index} className={CODE}>{part}</code> : part));

// What to install when a provider's program isn't on this computer. OpenRouter runs through OpenCode.
export function InstallLine({ provider }: { provider: KnownProvider }) {
  if (provider === "codex")
    return (
      <>
        Install Codex with <code className={CODE}>npm install -g @openai/codex</code>, then check again.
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
