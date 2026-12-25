import type { Bot, Message } from "@tjommie/protocol";
import { describe, expect, it } from "vitest";
import { answerTo, lastQuestionOpen, questionOf } from "./question";

const message = (id: string, author: string, body: string, data: Message["data"] = null): Message => ({
  id, conversationId: "c1", author, kind: "text", body, data, status: "done", createdAt: "2026-10-25T09:00:00.000Z",
});
const asked = message("q1", "b1", "Which day?\n1. Monday\n2. Friday", { question: { text: "Which day?", options: ["Monday", "Friday"] } });
const bots = [{ id: "b1", name: "Scout" }, { id: "b2", name: "Scout 2" }] as Bot[];
const you = (body: string, id = "m1"): Message => message(id, "you", body);

describe("questionOf", () => {
  it("reads an agent's question, and nothing from any other message", () => {
    expect(questionOf(asked)?.options).toEqual(["Monday", "Friday"]);
    expect(questionOf(you("Monday"))).toBeNull();
    expect(questionOf(message("m2", "b1", "Hello"))).toBeNull();
  });
});

describe("answerTo", () => {
  it("is open until you write something after it", () => {
    expect(answerTo(asked, [asked], null)).toBeNull();
    expect(answerTo(asked, [asked, message("m2", "b1", "Monday")], null)).toBeNull();
    expect(answerTo(asked, [you("Monday"), asked], null)).toBeNull(); // older than the question
  });

  it("names the option you chose, from your first later message", () => {
    expect(answerTo(asked, [asked, you("Friday"), you("Monday", "m2")], null)).toEqual({ chosen: "Friday" });
  });

  it("takes anything else as your own words, a leading digit too", () => {
    expect(answerTo(asked, [asked, you("2 days")], null)).toEqual({ chosen: null });
    expect(answerTo(asked, [asked, you("2")], null)).toEqual({ chosen: null });
  });

  it("in a room needs a mention of the asking agent, and reads the option after it", () => {
    expect(answerTo(asked, [asked, you("Monday")], bots)).toBeNull();
    expect(answerTo(asked, [asked, you("@Scout 2 Monday")], bots)).toBeNull(); // the other agent
    expect(answerTo(asked, [asked, you("@scout Monday")], bots)).toEqual({ chosen: "Monday" });
    expect(answerTo(asked, [asked, you("@everyone Friday")], bots)).toEqual({ chosen: "Friday" });
    expect(answerTo(asked, [asked, you("Ask me later, @Scout")], bots)).toEqual({ chosen: null });
  });

  it("in a room reads an option after a comma, so its first word is never part of the name", () => {
    const named = [{ id: "b1", name: "Bot" }, { id: "b2", name: "Bot 2" }] as Bot[];
    const first = message("q1", "b1", "How long?", { question: { text: "How long?", options: ["1 day", "2 days"] } });
    const second = { ...first, id: "q2", author: "b2" };
    const messages = [first, second, you("@Bot, 2 days")];
    expect(answerTo(first, messages, named)).toEqual({ chosen: "2 days" });
    expect(answerTo(second, messages, named)).toBeNull(); // Bot 2 isn't mentioned
    expect(answerTo(second, [...messages, you("@Bot 2 , 1 day", "m2")], named)).toEqual({ chosen: "1 day" });
  });
});

describe("answerTo after a rename", () => {
  it("in a room counts a question as answered once the same agent asked a later one", () => {
    const renamed = [{ id: "b1", name: "Ranger" }] as Bot[];
    const second = { ...asked, id: "q2" };
    const messages = [asked, you("@Scout Monday"), second];
    expect(answerTo(asked, messages, renamed)).toEqual({ chosen: null });
    expect(answerTo(second, messages, renamed)).toBeNull();
    // The answer to the later question is not the older one's.
    expect(answerTo(asked, [...messages, you("@Ranger Friday", "m2")], renamed)).toEqual({ chosen: null });
    expect(answerTo(asked, [asked, { ...second, author: "b2" }], renamed)).toBeNull();
  });
});

describe("lastQuestionOpen", () => {
  it("follows the newest question only", () => {
    const second = { ...asked, id: "q2" };
    expect(lastQuestionOpen([])).toBe(false);
    expect(lastQuestionOpen([asked])).toBe(true);
    expect(lastQuestionOpen([asked, you("Monday")])).toBe(false);
    expect(lastQuestionOpen([asked, you("Monday"), second])).toBe(true);
  });
});
