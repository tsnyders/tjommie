"use client";

import { useEffect, useState } from "react";
import { useRouter } from "next/navigation";
import type { Bot } from "@tjommie/protocol";
import { BotAvatar } from "@/components/bot-avatar";
import { BotFormFields } from "@/components/bot-form/bot-form";
import { defaultOf, type ModelChoice } from "@/components/bot-form/model-row";
import { RoutinesRow } from "@/components/bot-form/rows";
import { BackLink } from "@/components/back-link";
import { BAR_PILL, Pill } from "@/components/pill";
import { RoutineEditor } from "@/components/routines/routine-editor";
import { RoutineRows } from "@/components/routines/routine-rows";
import { startAccount } from "@/lib/accounts";
import { autonomyProblem, createInput, nameProblem, NEW_BOT, routinesSummary, type BotForm, type RoutineDraft } from "@/lib/bot-form";
import { request } from "@/lib/connection";
import { phoneCaptionClear } from "@/lib/native-capability";
import { cn } from "@/lib/utils";
import { errorText } from "@/lib/labels";
import { EMPTY_ROUTINE, localZone } from "@/lib/routine-form";
import { useApp } from "@/lib/store";
import { SUGGESTIONS, type Suggestion } from "@/lib/suggestions";

const chatOf = (bot: Bot): string => `/chat/?bot=${encodeURIComponent(bot.id)}`;

// New bot (WF3): the form, Suggestions at the right, and Create bot. Routines added here are created with the bot.
export default function NewBotPage() {
  const router = useRouter();
  const bots = useApp((state) => state.bots);
  const [fields, setFields] = useState<BotForm>(NEW_BOT);
  // Account and model as the person chose them. Until then they follow the accounts there are.
  const [choice, setChoice] = useState<ModelChoice | null>(null);
  const { provider, accountId } = startAccount(useApp((state) => state.accounts) ?? []);
  const [started, setStarted] = useState<ModelChoice | null>(null);
  useEffect(() => {
    if (provider === "claude") return;
    request("models.list", { provider, accountId: accountId ?? undefined }).then(
      (models) => {
        const model = defaultOf(models);
        if (model) setStarted({ provider, model, accountId });
      },
      () => {}, // the form stays on Claude, and the picker shows the reason
    );
  }, [provider, accountId]);
  const ready = started?.provider === provider && started.accountId === accountId ? started : null;
  const form: BotForm = { ...fields, ...(choice ?? ready ?? { provider: NEW_BOT.provider, model: NEW_BOT.model, accountId: null }) };
  function setForm(next: BotForm): void {
    setFields(next);
    if (next.provider !== form.provider || next.model !== form.model || next.accountId !== form.accountId) {
      setChoice({ provider: next.provider as ModelChoice["provider"], model: next.model, accountId: next.accountId });
    }
  }
  const [routines, setRoutines] = useState<RoutineDraft[]>([]);
  const [editing, setEditing] = useState<number | "new" | null>(null);
  const [touched, setTouched] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [created, setCreated] = useState<Bot | null>(null);
  // Not while the bot is being made, or once it exists: it joins the list, and its name mustn't clash with itself.
  const nameError = touched && !busy && !created ? nameProblem(form.name, bots, null) : null;

  function applySuggestion(suggestion: Suggestion): void {
    setFields({ ...NEW_BOT, ...suggestion.form });
    setChoice(null);
    setRoutines(suggestion.routines);
    setTouched(false);
    setProblem(null);
  }

  async function create(): Promise<void> {
    setTouched(true);
    if (busy || nameProblem(form.name, bots, null) || autonomyProblem(form.provider, form.autonomy)) return;
    setBusy(true);
    setProblem(null);
    let bot: Bot;
    try {
      bot = await request("bots.create", createInput(form));
    } catch (error) {
      setProblem(errorText(error));
      setBusy(false);
      return;
    }
    const failed: string[] = [];
    for (const routine of routines) {
      try {
        await request("routines.create", { botId: bot.id, ...routine, name: routine.name.trim(), prompt: routine.prompt.trim() });
      } catch (error) {
        failed.push(`${routine.name} (${errorText(error)})`);
      }
    }
    if (failed.length === 0) {
      router.push(chatOf(bot));
      return;
    }
    // The bot exists now, so this screen mustn't offer to create it again.
    setCreated(bot);
    setProblem(`${bot.name} was created, but not these routines: ${failed.join(", ")}.`);
    setBusy(false);
  }

  const draft = editing === "new" ? EMPTY_ROUTINE : editing === null ? null : routines[editing];
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {/* The chip is centered over the form column (WF3). */}
      <header className={cn("drag flex h-14 shrink-0 items-center pl-[120px] pr-6 max-xl:pl-10 max-sm:gap-1 max-sm:pl-1", phoneCaptionClear())}>
        <BackLink href="/agents/" label="Back" history />
        <div className="flex w-[640px] min-w-0 shrink justify-center max-sm:w-auto max-sm:flex-1 max-sm:justify-start">
          <div className="flex h-10 items-center gap-2 rounded-full bg-chip px-3.5">
            <BotAvatar color={form.color} shape={form.shape} size={24} />
            <h1 className="text-[15px] font-semibold text-title">New agent</h1>
          </div>
        </div>
      </header>
      <div data-testid="bot-form-scroll" className="min-h-0 flex-1 overflow-y-auto">
        {/* When the form and Suggestions don't fit side by side, Suggestions move under the form. 532 px holds the avatar tile and the color row. */}
        <div className="flex flex-wrap justify-between gap-10 pb-6 pl-[120px] pr-6 pt-2 max-xl:pl-10 max-sm:gap-6 max-sm:pl-4 max-sm:pr-4">
          <div className="w-[640px] min-w-[532px] shrink max-sm:w-full max-sm:min-w-0">
            <BotFormFields
              form={form}
              onChange={setForm}
              bots={bots}
              selfId={null}
              nameError={nameError}
              routinesRow={
                <RoutinesRow summary={routinesSummary(routines)}>
                  <RoutineRows routines={routines.map((routine, index) => ({ ...routine, key: String(index) }))} onOpen={(key) => setEditing(Number(key))} />
                  <button type="button" onClick={() => setEditing("new")} className="mt-2 text-[13px] text-accent hover:underline">
                    Add routine
                  </button>
                </RoutinesRow>
              }
            />
          </div>
          <aside className="w-[340px] shrink-0 max-sm:w-full">
            <h2 className="text-[13px] font-semibold leading-[18px] text-label">Suggestions</h2>
            <div className="mt-1.5 flex flex-col gap-3">
              {SUGGESTIONS.map((suggestion) => (
                <button
                  key={suggestion.title}
                  type="button"
                  onClick={() => applySuggestion(suggestion)}
                  className="press flex items-center gap-3 rounded-[14px] border border-card-stroke bg-card p-4 text-left hover:border-input-stroke"
                >
                  <BotAvatar color={suggestion.form.color} shape={suggestion.form.shape} size={40} className="shrink-0" />
                  <span>
                    <span className="block text-[15px] font-semibold leading-[20px] text-title">{suggestion.title}</span>
                    <span className="mt-0.5 block text-[13px] leading-[18px] text-secondary">{suggestion.description}</span>
                  </span>
                </button>
              ))}
            </div>
          </aside>
        </div>
      </div>
      <footer className="flex h-16 shrink-0 items-center justify-end gap-2 border-t border-card-stroke px-6 max-sm:h-auto max-sm:flex-wrap max-sm:px-4 max-sm:py-3">
        {problem && (
          <p role="alert" className="mr-auto min-w-0 text-[13px] leading-[18px] text-danger">
            {problem}
          </p>
        )}
        {!created && autonomyProblem(form.provider, form.autonomy) && <p className="mr-auto min-w-0 text-[13px] leading-[18px] text-secondary max-sm:w-full">{autonomyProblem(form.provider, form.autonomy)}</p>}
        {created ? (
          <Pill primary className={BAR_PILL} onClick={() => router.push(chatOf(created))}>
            Open {created.name}
          </Pill>
        ) : (
          <>
            <Pill className={BAR_PILL} onClick={() => router.back()}>
              Cancel
            </Pill>
            <Pill primary className={BAR_PILL} disabled={busy || autonomyProblem(form.provider, form.autonomy) !== null} onClick={() => void create()}>
              Create agent
            </Pill>
          </>
        )}
      </footer>
      {draft && (
        <RoutineEditor
          key={String(editing)}
          title={editing === "new" ? "New routine" : "Edit routine"}
          initial={draft}
          timeZone={localZone()}
          onClose={() => setEditing(null)}
          onSave={async (next) => {
            setRoutines(editing === "new" ? [...routines, next] : routines.map((routine, index) => (index === editing ? next : routine)));
          }}
          onDelete={
            editing === "new"
              ? undefined
              : async () => {
                  setRoutines(routines.filter((_, index) => index !== editing));
                }
          }
        />
      )}
    </div>
  );
}
