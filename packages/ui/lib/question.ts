import { findMentions, mentionRanges, QuestionData, type Bot, type Message, type Question } from "@tjommie/protocol";

// An agent's question with answers to tap, or null for any other message.
export function questionOf(message: Message): Question | null {
  if (message.kind !== "text" || message.author === "you") return null;
  return QuestionData.safeParse(message.data).data?.question ?? null;
}

// Your answer to a question, read from the messages alone: your first message after it. In a room (bots: every bot, as
// mentions are read against all their names) it must also mention the asking agent. chosen is the option it matches, or
// null for your own words. null: still open.
export function answerTo(asked: Message, messages: Message[], bots: Bot[] | null): { chosen: string | null } | null {
  const at = messages.findIndex((message) => message.id === asked.id);
  const asker = bots?.filter((bot) => bot.id === asked.author);
  const answer =
    at === -1
      ? undefined
      : messages.slice(at + 1).find((message) => message.author === "you" && (!bots || !asker || findMentions(message.body, bots, asker).length > 0));
  if (!answer) return null;
  const lead = bots ? mentionRanges(answer.body, bots.map((bot) => bot.name))[0] : undefined;
  const text = (lead?.start === 0 ? answer.body.slice(lead.end) : answer.body).trim();
  return { chosen: questionOf(asked)?.options.find((option) => option.trim() === text) ?? null };
}

// Whether a direct chat's newest question still waits for you.
export function lastQuestionOpen(messages: Message[]): boolean {
  const asked = messages.findLast((message) => questionOf(message) !== null);
  return asked !== undefined && answerTo(asked, messages, null) === null;
}
