import type { Bot, Message, Routine } from "@tjommie/protocol";
import { describe, expect, it } from "vitest";
import { matches, nextRoutineLine, overviewLede, overviewSummary, phoneFilters, roomLine, talkingWith, taskLine } from "./overview";

const now = new Date(2026, 8, 27, 14, 0);
const bot = (state: Bot["state"], extra: Partial<Bot> = {}) => ({ id: "b1", name: "Pnet apply", state, limitedUntil: null, setupReason: null, paused: state === "paused", ...extra });
const message = (id: string, kind: Message["kind"], extra: Partial<Message> = {}): Message => ({
  id,
  conversationId: "b1",
  author: "b1",
  kind,
  body: "",
  data: null,
  status: "done",
  createdAt: new Date(2026, 8, 27, 9, 0).toISOString(),
  ...extra,
});

describe("the Agents overview", () => {
  it("sums up the bots and filters them", () => {
    expect(overviewSummary([bot("working"), bot("working"), bot("waiting"), bot("idle"), bot("idle"), bot("paused")])).toBe("6 agents, 2 working, 1 waiting for you");
    expect(overviewSummary([bot("idle")])).toBe("1 agent");
    expect(matches({ name: "CV Writer", state: "paused" }, "paused", "")).toBe(true);
    expect(matches({ name: "CV Writer", state: "paused" }, "working", "")).toBe(false);
    expect(matches({ name: "CV Writer", state: "idle" }, "all", "writ")).toBe(true);
    expect(matches({ name: "CV Writer", state: "idle" }, "all", "pnet")).toBe(false);
  });

  it("says what each bot is doing", () => {
    const messages = [
      message("m1", "text", { body: "Morning briefing sent at 7:00 AM.\nDetails below." }),
      // Claude's description of a Write is just the file name.
      message("m2", "approval", { body: "hello.txt", data: { approvalId: "a1", tool: "Write", detail: "{}", status: "pending", rule: "Write" } }),
      message("m3", "activity", {
        body: "2 steps",
        data: {
          items: [
            { id: "s1", name: "Read", summary: "Read listing PN-48213", status: "done" },
            { id: "s2", name: "Fill", summary: "Filling the Apply form", status: "running" },
          ],
        },
      }),
    ];
    expect(taskLine(bot("idle"), messages)).toBe("Morning briefing sent at 7:00 AM.");
    expect(taskLine(bot("waiting"), messages)).toBe("Write: hello.txt");
    const sentence = message("m4", "approval", { body: "Run npm test", data: { approvalId: "a2", tool: "Shell", detail: "npm test", status: "pending", rule: null } });
    expect(taskLine(bot("waiting"), [sentence])).toBe("Run npm test");
    expect(taskLine(bot("working"), messages)).toBe("Filling the Apply form");
    expect(taskLine(bot("paused"), messages)).toBe("Paused by you");
    expect(taskLine(bot("needs_setup", { setupReason: "Sign in to Claude" }), messages)).toBe("Sign in to Claude");
    expect(taskLine(bot("idle"), [])).toBe("No messages yet");
  });

  it("shows the next routine run", () => {
    const routine = (name: string, nextRunAt: string | null, extra: Partial<Routine> = {}): Routine => ({
      id: name,
      botId: "b1",
      name,
      prompt: "Check",
      days: [1],
      times: ["08:48"],
      timeZone: "Africa/Johannesburg",
      timeLimitMinutes: null,
      enabled: true,
      nextRunAt,
      createdAt: now.toISOString(),
      ...extra,
    });
    const routines = [
      routine("Later", new Date(2026, 8, 28, 8, 48).toISOString()),
      routine("Soon", new Date(2026, 8, 27, 17, 0).toISOString()),
      routine("Off", new Date(2026, 8, 27, 15, 0).toISOString(), { enabled: false }),
    ];
    expect(nextRoutineLine({ id: "b1", paused: false }, routines, now)).toBe("Next: Soon, 5:00 PM");
    expect(nextRoutineLine({ id: "b1", paused: false }, [routines[0]], now)).toBe("Next: Later, Tomorrow 8:48 AM");
    expect(nextRoutineLine({ id: "b1", paused: true }, routines, now)).toBe("Paused");
    expect(nextRoutineLine({ id: "b2", paused: false }, routines, now)).toBe("No routine");
  });

  it("finds today's partners and the room's last exchange", () => {
    const handoff = (id: string, from: string, to: string, at: Date) =>
      message(id, "handoff", { createdAt: at.toISOString(), data: { exchangeId: `x-${id}`, fromBotId: from, toBotId: to, messages: 2, status: "replied" } });
    const today = new Date(2026, 8, 27, 9, 31);
    expect(talkingWith("b1", [handoff("h1", "b1", "b2", today), handoff("h2", "b3", "b1", today), handoff("h3", "b1", "b4", new Date(2026, 8, 26, 9, 0))], now)).toEqual(["b2", "b3"]);
    const bots = [
      { id: "b1", name: "Pnet apply" },
      { id: "b2", name: "CV Writer" },
    ];
    const post = message("p1", "text", { conversationId: "team", author: "b2", body: "Done.", createdAt: new Date(2026, 8, 27, 13, 56).toISOString(), data: { exchangeId: "x1", toBotId: "b1" } });
    expect(roomLine([post], bots, now)).toBe("CV Writer and Pnet apply talked 4 minutes ago");
    expect(roomLine([], bots, now)).toBe("No posts yet");
  });

  it("gives each room the line from its own posts", () => {
    const bots = [
      { id: "b1", name: "Sales" },
      { id: "b2", name: "Marketing" },
      { id: "b3", name: "Chief" },
    ];
    const post = (id: string, roomId: string, from: string, to: string, at: Date) =>
      message(id, "text", { conversationId: roomId, author: from, body: "Done.", createdAt: at.toISOString(), data: { exchangeId: `x-${id}`, toBotId: to } });
    // Sales and Marketing are both in Growth, so their exchange is mirrored there; Chief's isn't.
    const everyone = [post("p1", "team", "b1", "b2", new Date(2026, 8, 27, 13, 0)), post("p2", "team", "b3", "b1", new Date(2026, 8, 27, 13, 50))];
    const growth = [post("p3", "r1", "b1", "b2", new Date(2026, 8, 27, 13, 0))];
    expect(roomLine(everyone, bots, now)).toBe("Chief and Sales talked 10 minutes ago");
    expect(roomLine(growth, bots, now)).toBe("Sales and Marketing talked 1 hour ago");
  });

  it("gives a room the line from its newest post of any kind, and says so when it has none", () => {
    const bots = [{ id: "b1", name: "Sales" }];
    const at = (minute: number) => new Date(2026, 8, 27, 13, minute).toISOString();
    const yours = message("p1", "text", { conversationId: "r1", author: "you", body: "@Sales hi", createdAt: at(50) });
    const answer = message("p2", "text", { conversationId: "r1", author: "b1", body: "Hi.", createdAt: at(56) });
    const exchange = message("p3", "text", { conversationId: "r1", author: "b1", body: "Done.", createdAt: at(30), data: { exchangeId: "x1", toBotId: "b2" } });
    expect(roomLine([exchange, yours], bots, now)).toBe("You posted 10 minutes ago");
    expect(roomLine([exchange, yours, answer], bots, now)).toBe("Sales answered 4 minutes ago");
    expect(roomLine([exchange], bots, now)).toBe("Sales and A deleted agent talked 30 minutes ago");
    // Notices, activity and a reply still on its way aren't posts.
    const notice = message("p4", "notice", { conversationId: "r1", author: "system", body: "Sales couldn't answer." });
    const streaming = message("p5", "text", { conversationId: "r1", author: "b1", body: "", status: "streaming" });
    expect(roomLine([notice, streaming], bots, now)).toBe("No posts yet");
    expect(roomLine([yours, notice, streaming], bots, now)).toBe("You posted 10 minutes ago");
  });

  it("says an agent asked a question when that is the room's newest post", () => {
    const bots = [{ id: "b1", name: "CV Writer" }];
    const asked = message("p1", "text", { conversationId: "r1", body: "Which length?", createdAt: new Date(2026, 8, 27, 13, 56).toISOString(), data: { question: { text: "Which length?", options: ["A week", "A month"] } } });
    expect(roomLine([asked], bots, now)).toBe("CV Writer asked a question 4 minutes ago");
  });

  it("leaves a room's line blank while its posts are being read, rather than saying it has none", () => {
    expect(roomLine(undefined, [], now)).toBe("\xa0"); // a blank that keeps the line's height
  });
});

describe("the phone's filter chips", () => {
  const of = (...states: Bot["state"][]): Pick<Bot, "state">[] => states.map((state) => ({ state }));
  const shown = (bots: Pick<Bot, "state">[], current: Parameters<typeof phoneFilters>[1] = "all"): string[] =>
    phoneFilters(bots, current).map((chip) => `${chip.label} ${chip.count}`);

  it("offers only the states some bot is in, with counts", () => {
    expect(shown(of("working", "waiting", "idle"))).toEqual(["All 3", "Working 1", "Waiting 1"]);
  });

  it("shows nothing when no chip would narrow the list", () => {
    expect(shown(of("working", "working"))).toEqual([]);
    expect(shown(of("idle"))).toEqual([]);
    expect(shown([])).toEqual([]);
  });

  it("keeps the picked chip, so a filter that now matches nobody can be left", () => {
    expect(shown(of("idle", "idle"), "paused")).toEqual(["All 2", "Paused 0"]);
  });
});

describe("Folio's lede", () => {
  it("names a lone bot and counts several", () => {
    expect(overviewLede([{ name: "Nova", state: "waiting" }, { name: "Ada", state: "working" }, { name: "Bo", state: "working" }])).toBe("2 agents are working; Nova is waiting for you.");
    expect(overviewLede([{ name: "Ada", state: "idle" }])).toBe("All quiet.");
    expect(overviewLede([])).toBe("No agents yet.");
  });
});
