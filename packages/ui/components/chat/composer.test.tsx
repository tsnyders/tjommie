import type { Bot, Message } from "@tjommie/protocol";
import { describe, expect, it } from "vitest";
import { canStop } from "./composer";
import { Composer } from "./composer";
import { renderToStaticMarkup } from "react-dom/server";

const card = (id: string, data: Record<string, unknown>): Message => ({
  id,
  conversationId: "b1",
  author: "b1",
  kind: "approval",
  body: "Write hello.txt",
  data: { approvalId: `a-${id}`, tool: "Write", detail: "hello.txt", ...data },
  status: "done",
  createdAt: "2026-09-27T07:14:00.000Z",
});
const tool = card("m1", { status: "pending", rule: null });
const routine = card("m2", { status: "pending", kind: "routine" });
const answered = card("m3", { status: "allowed", rule: null });
const bot = (state: Bot["state"]): Pick<Bot, "state"> => ({ state });

describe("canStop", () => {
  it("offers a separate local dictation control without making it Send", () => {
    const html = renderToStaticMarkup(<Composer bot={{ id: "synthetic", name: "Synthetic", state: "idle" } as Bot} messages={[]} />);
    expect(html).toContain('aria-label="Start dictation"');
    expect(html).toContain('type="button"');
    expect(html).toContain('aria-label="Send"');
    expect(html).toContain('aria-label="Message actions"');
    expect(html).toContain('aria-label="Dictation settings"');
    expect(html).not.toContain('role="status"');
  });
  it("offers Stop while the bot works, or waits on a tool card that holds its turn", () => {
    expect(canStop(bot("working"), [])).toBe(true);
    expect(canStop(bot("waiting"), [answered, tool])).toBe(true);
    expect(canStop(bot("waiting"), [{ ...tool, data: { ...tool.data, kind: "tool" } }])).toBe(true);
  });

  it("offers no Stop for a bot that only waits on a routine it proposed, or that isn't running", () => {
    expect(canStop(bot("waiting"), [routine, answered])).toBe(false);
    expect(canStop(bot("waiting"), [])).toBe(false);
    expect(canStop(bot("idle"), [tool])).toBe(false);
    expect(canStop(bot("paused"), [tool])).toBe(false);
  });

  it("shows an update message instead of a message box for an unknown provider agent", () => {
    const html = renderToStaticMarkup(
      <Composer bot={{ id: "future", name: "FutureBot", provider: "unknown", state: "needs_setup" } as Bot} messages={[]} />,
    );
    expect(html).toContain("Update Tjommie to manage this agent");
    expect(html).not.toContain("<textarea");
    expect(html).not.toContain('aria-label="Send"');
    expect(html).not.toContain('aria-label="Stop"');
  });
});
