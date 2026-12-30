import { findMentions, mentionRanges, QuestionData, type Bot, type Message, type Question } from "@tjommie/protocol";

// An agent's question with answers to tap, or null for any other message.
export function questionOf(message: Message): Question | null {
  if (message.kind !== "text" || message.author === "you") return null;
  return QuestionData.safeParse(message.data).data?.question ?? null;
}

// Your answer to a question, read from the messages alone: your first message after it. In a room (bots: every bot, as
// mentions are read against all their names) it must also mention the asking agent. chosen is the option it matches, or
// null for your own words. null: still open.
// The daemon refuses a second question while one is open, so a later one from the same agent also closes this one: in a
// room, a renamed agent's old answers no longer mention it.
export function answerTo(asked: Message, messages: Message[], bots: Bot[] | null): { chosen: string | null } | null {
  const at = messages.findIndex((message) => message.id === asked.id);
  const asker = bots?.filter((bot) => bot.id === asked.author);
  if (at === -1) return null;
  const after = messages.slice(at + 1);
  const next = after.findIndex((message) => message.author === asked.author && questionOf(message) !== null);
  const answer = (next === -1 ? after : after.slice(0, next)).find(
    (message) => message.author === "you" && (!bots || !asker || findMentions(message.body, bots, asker).length > 0),
  );
  if (!answer) return bots && next !== -1 ? { chosen: null } : null;
  const lead = bots ? mentionRanges(answer.body, bots.map((bot) => bot.name))[0] : undefined;
  // A tapped option has a comma after the name; one typed by hand may not.
  const text = (lead?.start === 0 ? answer.body.slice(lead.end).replace(/^\s*,/, "") : answer.body).trim();
  return { chosen: questionOf(asked)?.options.find((option) => option.trim() === text) ?? null };
}

// Whether a direct chat's newest question still waits for you.
export function lastQuestionOpen(messages: Message[]): boolean {
  const asked = messages.findLast((message) => questionOf(message) !== null);
  return asked !== undefined && answerTo(asked, messages, null) === null;
}
