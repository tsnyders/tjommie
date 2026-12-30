import type { ReactNode } from "react";
import { ChevronRight } from "lucide-react";
import { ExchangePostData, mentionRanges, type Bot, type Message } from "@tjommie/protocol";
import { clock } from "@/lib/format";
import { DELETED_BOT } from "@/lib/labels";
import { questionOf } from "@/lib/question";
import { BotAvatar, MissingAvatar } from "../bot-avatar";
import { BotBubble } from "../chat/bubbles";
import { FileCard } from "../chat/file-card";
import { QuestionCard } from "../chat/question-card";

// A text post in a room (WF5). Bots' posts have the avatar, a header line (name, "to <bot>" for bot-to-bot
// posts, time), the bubble, their files and "Open exchange". Your posts are right-aligned, with the mentions of the room's bots (members) in blue.
export function RoomPost({ message, messages = [], bots, members, onOpenExchange }: { message: Message; messages?: Message[]; bots: Bot[]; members: Bot[]; onOpenExchange: (exchangeId: string) => void }) {
  if (message.author === "you") return <YourPost text={message.body} bots={bots} members={members} />;
  const parsed = ExchangePostData.safeParse(message.data);
  const post = parsed.success ? parsed.data : null;
  const author = bots.find((bot) => bot.id === message.author);
  const to = post ? bots.find((bot) => bot.id === post.toBotId) : undefined;
  const question = questionOf(message);
  return (
    <article className="flex w-full gap-2.5">
      {author ? <BotAvatar color={author.color} shape={author.shape} size={28} className="mt-0.5 shrink-0" /> : <MissingAvatar size={28} />}
      <div className="flex min-w-0 flex-1 flex-col items-start gap-1.5">
        <p className="flex items-baseline gap-1.5 text-[13px] leading-[18px]">
          <span className="font-semibold text-title">{author?.name ?? DELETED_BOT}</span>
          {post && <span className="text-secondary">to {to?.name ?? DELETED_BOT}</span>}
          <span className="text-[12px] text-caption">{clock(message.createdAt)}</span>
        </p>
        {question && author && members.some((bot) => bot.id === author.id) ? (
          <QuestionCard message={message} question={question} messages={messages} asker={author} roomBots={bots} />
        ) : (
          <div className="min-w-0 max-w-[560px]">
            <BotBubble message={message} />
          </div>
        )}
        {post?.files?.map((file, index) => <FileCard key={`${message.id}-${index}`} file={file} messageId={message.id} attachmentIndex={index} />)}
        {post && (
          <button type="button" onClick={() => onOpenExchange(post.exchangeId)} className="flex items-center gap-1 text-[12px] leading-[18px] text-accent hover:underline">
            Open exchange
            <ChevronRight className="size-3.5" aria-hidden />
          </button>
        )}
      </div>
    </article>
  );
}

// Mentions are read against every bot's name, as the daemon reads them, and only the room's bots, who answer, are marked.
function YourPost({ text, bots, members }: { text: string; bots: Bot[]; members: Bot[] }) {
  const parts: ReactNode[] = [];
  let at = 0;
  const answering = mentionRanges(text, bots.map((bot) => bot.name)).filter((range) => range.name === null || members.some((bot) => bot.name === range.name));
  for (const range of answering) {
    if (range.start > at) parts.push(text.slice(at, range.start));
    parts.push(
      <span key={range.start} className="font-semibold text-mention">
        {text.slice(range.start, range.end)}
      </span>,
    );
    at = range.end;
  }
  parts.push(text.slice(at));
  return (
    <div data-author="you" className="max-w-[560px] self-end whitespace-pre-wrap rounded-[18px] bg-user-bubble px-4 py-3 text-[14px] leading-[21px] text-user-text [overflow-wrap:anywhere]">
      {parts}
    </div>
  );
}
