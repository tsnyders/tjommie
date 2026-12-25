import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { autonomyProblem } from "@/lib/bot-form";
import { AutonomyRow } from "./rows";

const SENTENCE = "Antigravity can only run on Full auto: it does not always ask before running commands.";

describe("Antigravity runs on Full auto only", () => {
  it("blocks saving until Full auto is chosen, and no other provider", () => {
    expect(autonomyProblem("antigravity", "folder")).toBe(SENTENCE);
    expect(autonomyProblem("antigravity", "ask")).toBe(SENTENCE);
    expect(autonomyProblem("antigravity", "full")).toBeNull();
    expect(autonomyProblem("claude", "ask")).toBeNull();
  });

  it("shows the other two choices disabled, with the sentence, and keeps the person's choice", () => {
    const html = renderToStaticMarkup(<AutonomyRow autonomy="folder" provider="antigravity" botName="Scout" onChange={() => {}} />);
    expect(html).toContain(SENTENCE.replace("'", "&#x27;"));
    expect(html.match(/<span[^>]*role="radio"[^>]*aria-disabled="true"/g)).toHaveLength(2);
    const other = renderToStaticMarkup(<AutonomyRow autonomy="folder" provider="claude" botName="Scout" onChange={() => {}} />);
    expect(other).not.toContain('aria-disabled="true"');
  });
});
