"use client";

import { useRef, useState } from "react";
import { Check } from "lucide-react";
import type { Bot, Message, Question } from "@tjommie/protocol";
import { daemon, request } from "@/lib/connection";
import { errorText } from "@/lib/labels";
import { answerTo } from "@/lib/question";
import { useSendGuard } from "@/lib/use-draft";
import { cn } from "@/lib/utils";

const OPTION = "press flex min-h-12 w-full items-center gap-3 rounded-[12px] bg-pill px-3.5 py-2 text-left text-[14px] leading-[21px] text-text disabled:opacity-50";

// An agent's question. A tap sends the option as your own message, and the card folds once that message is in the list
// (the buttons stay off until then). The fold is a transition, so a card answered before it was drawn starts folded
// without motion, and Reduce Motion (globals.css) shows the end at once. roomBots is every bot, given in a room.
export function QuestionCard({ message, question, messages, asker, roomBots = null }: {
  message: Message;
  question: Question;
  messages: Message[];
  asker: Bot;
  roomBots?: Bot[] | null;
}) {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const guard = useSendGuard();
  const card = useRef<HTMLDivElement>(null);
  const answer = answerTo(message, messages, roomBots);

  // The same calls the message boxes make, so being offline does the same here.
  async function choose(option: string): Promise<void> {
    if (!guard.begin()) return;
    // The tapped button is turned off and then folds away, so focus moves to the card first and isn't lost.
    card.current?.focus({ preventScroll: true });
    setBusy(true);
    setProblem(null);
    try {
      // The comma ends the name: "@Bot 2 days" would mention an agent called "Bot 2".
      if (roomBots) await request("room.post", { roomId: message.conversationId, text: `@${asker.name}, ${option}` });
      else await daemon().call("chat.send", { botId: asker.id, text: option, files: [] });
    } catch (error) {
      setProblem(errorText(error));
      setBusy(false);
      guard.end();
    }
  }

  return (
    <div
      ref={card}
      tabIndex={-1}
      role="group"
      aria-label={`Question from ${asker.name}`}
      className={cn("w-full max-w-[600px] rounded-[14px] border p-4", answer ? "border-divider bg-canvas" : "border-waiting-stroke bg-waiting-fill")}
    >
      <p className={cn("text-[14px] leading-[21px] text-text [overflow-wrap:anywhere]", answer ? "truncate" : "whitespace-pre-wrap")}>{question.text}</p>
      {answer && (
        <p className="mt-1 flex items-center gap-2 text-[13px] leading-[18px] text-secondary">
          {answer.chosen !== null && <Check className="size-3.5 shrink-0 text-working" aria-hidden />}
          <span className="min-w-0 truncate">
            {answer.chosen !== null && <span className="sr-only">You chose </span>}
            <span data-slot="question-answer">{answer.chosen ?? "You answered in your own words"}</span>
          </span>
        </p>
      )}
      <div
        data-slot="question-options"
        inert={answer !== null}
        className={cn("grid transition-[grid-template-rows,opacity] duration-200 ease-out", answer ? "grid-rows-[0fr] opacity-0" : "grid-rows-[1fr]")}
      >
        <div className="min-h-0 overflow-hidden">
          <div className="flex flex-col gap-2 pt-3">
            {question.options.map((option, index) => {
              const letter = "ABCDEF"[index];
              return (
                <button key={index} type="button" aria-label={`${letter}: ${option}`} disabled={busy} onClick={() => void choose(option)} className={OPTION}>
                  <span className="shrink-0 text-[12px] font-semibold text-accent">{letter}</span>
                  <span className="min-w-0 [overflow-wrap:anywhere]">{option}</span>
                </button>
              );
            })}
            {/* Focus must move within the tap itself, or a phone doesn't open its keyboard. */}
            <button type="button" onClick={(event) => event.currentTarget.closest("section")?.querySelector<HTMLTextAreaElement>('[data-slot="composer"] textarea')?.focus()} className={cn(OPTION, "text-secondary")}>
              Something else
            </button>
          </div>
        </div>
      </div>
      {problem && !answer && (
        <p role="alert" className="mt-2 text-[12px] leading-[18px] text-danger">
          {problem}
        </p>
      )}
    </div>
  );
}
