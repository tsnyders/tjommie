"use client";

import { useEffect, useRef, useState } from "react";
import { Check, Sparkles } from "lucide-react";
import { Popover } from "@base-ui/react/popover";
import type { AccountInfo, KnownProvider, ModelInfo, Provider } from "@tjommie/protocol";
import { accountHelp, accountsOf, chosenAccount, pickerState } from "@/lib/accounts";
import { SHORT_NAME, checkOnly } from "@/lib/setup";
import { request } from "@/lib/connection";
import { errorText, modelLabel, UNKNOWN_PROVIDER_MESSAGE } from "@/lib/labels";
import { useApp } from "@/lib/store";
import { cn } from "@/lib/utils";
import { FIELD, Segmented } from "../controls";
import { ROW_BUTTON, RowHeader } from "./rows";

const PROVIDERS: KnownProvider[] = ["claude", "codex", "opencode", "antigravity", "openrouter"];
const LONG_LIST = 12; // more models than this get a filter box

// Claude and Codex always; a new provider once it has an account, or when the agent already runs on it.
export const providerChoices = (accounts: AccountInfo[], present: KnownProvider): { value: KnownProvider; label: string }[] =>
  PROVIDERS.filter((provider) => !checkOnly(provider) || provider === present || accounts.some((each) => each.provider === provider)).map((value) => ({ value, label: SHORT_NAME[value] }));

export function filterModels(models: ModelInfo[], query: string): ModelInfo[] {
  const wanted = query.trim().toLowerCase();
  return wanted ? models.filter((info) => `${info.label} ${info.id}`.toLowerCase().includes(wanted)) : models;
}

export const defaultOf = (models: ModelInfo[]): string | undefined => (models.find((info) => info.isDefault) ?? models[0])?.id;

// The models of the shown provider. The picker scrolls as one; a long list (OpenRouter has hundreds) also gets a filter.
export function ModelList({ tab, models, selected, onPick }: { tab: KnownProvider; models: ModelInfo[]; selected: string | null; onPick: (model: string) => void }) {
  const [query, setQuery] = useState("");
  const shown = filterModels(models, query);
  return (
    <>
      {models.length > LONG_LIST && (
        <div className="sticky -top-2 z-10 shrink-0 bg-popover py-2">
          <input aria-label="Filter models" placeholder="Filter models" value={query} onChange={(event) => setQuery(event.target.value)} autoComplete="off" spellCheck={false} className={`${FIELD} h-9`} />
        </div>
      )}
      {shown.length === 0 && models.length > 0 && <p className="px-3 py-2 text-[13px] leading-[18px] text-secondary">No model matches.</p>}
      {shown.map((info) => (
        <button
          key={info.id}
          type="button"
          aria-pressed={selected === info.id}
          onClick={() => onPick(info.id)}
          className={cn("flex min-h-9 shrink-0 items-center justify-between gap-2 rounded-[8px] px-3 text-left text-[14px] text-body hover:bg-highlight", selected === info.id && "bg-highlight text-text")}
        >
          <span className="min-w-0 break-words">{tab === "claude" ? info.label.replace(/^Claude /, "") : info.label}</span>
          {selected === info.id && <Check className="size-4 shrink-0" aria-hidden />}
        </button>
      ))}
    </>
  );
}

export type ModelChoice = { provider: KnownProvider; model: string; accountId: string | null };

// The Account and model row and its picker (WF11): the provider, that provider's accounts and models, and a caption. `saved` is what an
// existing bot has now, so the line under the row can say a switch starts a fresh session; a new bot has none.
export function ModelRow(props: { provider: Provider; model: string; accountId: string | null; saved?: { provider: Provider; accountId: string | null }; onChange: (value: ModelChoice) => void }) {
  if (props.provider === "unknown") {
    return (
      <div className={cn(ROW_BUTTON, "bg-card")}>
        <RowHeader icon={Sparkles} title="Account and model" value={<span className="truncate">{UNKNOWN_PROVIDER_MESSAGE}</span>} />
      </div>
    );
  }
  return <KnownModelRow {...props} provider={props.provider} />;
}

function KnownModelRow({ provider, model, accountId, saved, onChange }: { provider: KnownProvider; model: string; accountId: string | null; saved?: { provider: Provider; accountId: string | null }; onChange: (value: ModelChoice) => void }) {
  const accounts = useApp((state) => state.accounts);
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<KnownProvider>(provider);
  // Kept per provider and account: a provider's accounts can have different models, and one list's failure doesn't cover another's.
  const pin = provider === tab ? accountId : null;
  const key = `${tab}:${pin ?? ""}`;
  const [lists, setLists] = useState<Partial<Record<string, ModelInfo[]>>>({});
  const [problems, setProblems] = useState<Partial<Record<string, string>>>({});
  const loading = useRef(new Set<string>());

  // Codex's list comes from its app-server, so each list is fetched once, when the picker first shows it.
  useEffect(() => {
    if (!open || lists[key] || problems[key] || loading.current.has(key)) return;
    loading.current.add(key);
    request("models.list", { provider: tab, accountId: pin ?? undefined })
      .then(
        (models) => setLists((current) => ({ ...current, [key]: models })),
        (error: unknown) => setProblems((current) => ({ ...current, [key]: errorText(error) })),
      )
      .finally(() => loading.current.delete(key));
  }, [open, tab, pin, key, lists, problems]);

  const now = new Date();
  const list = accounts ?? [];
  const current = chosenAccount(list, provider, accountId);
  const models = lists[key];
  const problem = problems[key];
  const choices = providerChoices(list, provider);
  const here = accountsOf(list, tab);
  const inTab = chosenAccount(list, tab, pin);
  const defaultModel = models && defaultOf(models);
  const was = saved ? chosenAccount(list, saved.provider, saved.accountId)?.id : undefined;
  const changed = saved !== undefined && current?.id !== was;
  const help = accounts ? accountHelp(current, now, changed) : null;

  async function pickAccount(id: string): Promise<void> {
    setOpen(false);
    let next = tab === provider ? model : (defaultModel ?? model);
    // Another account of a new provider may not have this model: then its own default is taken.
    if (checkOnly(tab) && id !== inTab?.id) {
      const its = await request("models.list", { provider: tab, accountId: id }).catch((): ModelInfo[] => []);
      if (!its.some((info) => info.id === next)) next = defaultOf(its) ?? next;
    }
    onChange({ provider: tab, model: next, accountId: id });
  }

  return (
    <>
      <Popover.Root
        open={open}
        onOpenChange={(next) => {
          setOpen(next);
          setProblems({});
          if (next) setTab(provider);
        }}
      >
        <Popover.Trigger className={cn(ROW_BUTTON, "bg-card")}>
          <RowHeader icon={Sparkles} title="Account and model" value={<span className="truncate">{[current?.label, modelLabel({ provider, model })].filter(Boolean).join(" · ")}</span>} chevron="right" />
        </Popover.Trigger>
        <Popover.Portal>
          <Popover.Positioner side="bottom" align="end" sideOffset={6}>
            <Popover.Popup
              // A long list keeps the popup at its full height, so it doesn't jump as the filter narrows the list.
              className={cn("mobile-motion-popup max-h-[min(var(--available-height,100dvh),calc(100dvh-32px))] w-[min(320px,calc(100vw-32px))] overflow-y-auto rounded-[16px] border border-divider bg-popover p-2", (models?.length ?? 0) > LONG_LIST && "h-[min(var(--available-height,100dvh),calc(100dvh-32px))]")}
            >
              <Segmented
                label="Provider"
                value={tab}
                options={choices}
                full
                // Darker than the popover it sits on (WF11). More than two names don't fit one line at 360 px, so they wrap.
                className={cn("bg-card", choices.length > 2 && "h-auto flex-wrap rounded-[16px]")}
                onChange={(next) => {
                  setTab(next);
                  setProblems({});
                }}
              />
              <h4 className="px-3 pb-1 pt-3 text-[12px] font-semibold leading-[18px] text-label">Account</h4>
              <div className="flex flex-col gap-1">
                {!accounts ? (
                  <p className="px-3 py-2 text-[13px] leading-[18px] text-secondary">Loading the accounts</p>
                ) : here.length === 0 ? (
                  <p className="px-3 py-2 text-[13px] leading-[18px] text-secondary">No {SHORT_NAME[tab]} accounts. Add one in Settings → Accounts.</p>
                ) : (
                  here.map((each) => {
                    const selected = inTab?.id === each.id;
                    const state = pickerState(each, now);
                    return (
                      <button
                        key={each.id}
                        type="button"
                        aria-pressed={selected}
                        // Another provider's account needs one of its models, so it waits for that list.
                        disabled={tab !== provider && defaultModel === undefined}
                        onClick={() => void pickAccount(each.id)}
                        className={cn("flex h-9 items-center justify-between gap-2 rounded-[8px] px-3 text-left text-[14px] text-body hover:bg-highlight disabled:opacity-50", selected && "bg-highlight text-text")}
                      >
                        <span className="min-w-0 truncate">{each.label}</span>
                        <span className="flex shrink-0 items-center gap-2 text-[12px] text-secondary">
                          {state}
                          {selected && <Check className="size-4 text-text" aria-hidden />}
                        </span>
                      </button>
                    );
                  })
                )}
              </div>
              <h4 className="px-3 pb-1 pt-3 text-[12px] font-semibold leading-[18px] text-label">Model</h4>
              <div className="flex flex-col gap-1">
                {problem ? (
                  <p role="alert" className="px-3 py-2 text-[13px] leading-[18px] text-danger">
                    {problem}
                  </p>
                ) : !models ? (
                  <p className="px-3 py-2 text-[13px] leading-[18px] text-secondary">Loading the models</p>
                ) : (
                  <ModelList
                    key={tab}
                    tab={tab}
                    models={models}
                    selected={provider === tab ? model : null}
                    onPick={(picked) => {
                      onChange({ provider: tab, model: picked, accountId: provider === tab ? accountId : (inTab?.id ?? null) });
                      setOpen(false);
                    }}
                  />
                )}
              </div>
              <p className="px-3 pb-1 pt-2 text-[11px] leading-[16px] text-caption">{tab === "claude" ? "Latest versions are picked automatically." : tab === "codex" ? "Models from Codex's own list." : "Models from the provider's own list."}</p>
            </Popover.Popup>
          </Popover.Positioner>
        </Popover.Portal>
      </Popover.Root>
      {help && <p className="-mt-1 px-1 text-[12px] leading-[18px] text-secondary">{help}</p>}
    </>
  );
}
