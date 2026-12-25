"use client";

import { useState } from "react";
import { Collapsible } from "@base-ui/react/collapsible";
import { Check, ChevronDown, ChevronUp, ListChecks, Loader, X } from "lucide-react";
import type { ActivityItem } from "@tjommie/protocol";
import { useApp } from "@/lib/store";
import { cn } from "@/lib/utils";

// "1 step", "4 steps", or "4 steps, 1 failed".
function count(items: ActivityItem[]): string {
  const failed = items.filter((item) => item.status === "failed").length;
  const steps = items.length === 1 ? "1 step" : `${items.length} steps`;
  return failed === 0 ? steps : `${steps}, ${failed} failed`;
}

// One line per turn of tool work: what the agent does now, or how many steps it took. It expands to one row per step.
// `live` is whether the message is still being written. The daemon ends every step with its message; should one still say
// it runs after that, it never finished, so it shows as failed. Away from the daemon nothing can end a running step, so it keeps its words
// but rests: it isn't known to run, nor to have failed.
export function ActivityRow({ items, live }: { items: ActivityItem[]; live: boolean }) {
  const [open, setOpen] = useState(false);
  const connected = useApp((state) => state.connection.status === "ready");
  const steps = live ? items : items.map((item) => (item.status === "running" ? { ...item, status: "failed" as const } : item));
  const running = steps.findLast((item) => item.status === "running");
  return (
    <Collapsible.Root
      open={open}
      onOpenChange={setOpen}
      className={cn(
        "w-full max-w-[600px] rounded-[12px] border transition-[border-color,padding] duration-200 ease-[cubic-bezier(0.23,1,0.32,1)]",
        open ? "border-card-stroke py-1" : "border-transparent",
      )}
    >
      <Collapsible.Trigger className="inline-flex h-8 max-w-full items-center gap-2 rounded-[10px] px-3 text-left text-[13px] text-secondary hover:text-body">
        <ListChecks className="size-3.5 shrink-0" aria-hidden />
        <span className={cn("min-w-0 truncate", running && connected && "sweep")}>{running ? running.summary : count(steps)}</span>
        {running && connected && <span className="sr-only">, Running</span>}
        {open ? <ChevronUp className="size-3.5 shrink-0" aria-hidden /> : <ChevronDown className="size-3.5 shrink-0" aria-hidden />}
      </Collapsible.Trigger>
      <Collapsible.Panel className="h-(--collapsible-panel-height) overflow-hidden transition-[height,opacity] duration-200 ease-[cubic-bezier(0.23,1,0.32,1)] data-[starting-style]:h-0 data-[starting-style]:opacity-0 data-[ending-style]:h-0 data-[ending-style]:opacity-0">
        <ul className="px-3 pb-2">
          {steps.map((item) => (
            <li key={item.id} className="flex items-center gap-2 py-1 text-[13px] text-body">
              {item.status === "done" ? (
                <Check className="size-3.5 shrink-0 text-working" aria-label="Done" />
              ) : item.status === "running" ? (
                <Loader className={cn("size-3.5 shrink-0 text-icon", connected && "animate-spin")} aria-label={connected ? "Running" : undefined} />
              ) : (
                <X className="size-3.5 shrink-0 text-secondary" aria-label="Failed" />
              )}
              <span className="min-w-0 truncate">{item.summary}</span>
            </li>
          ))}
        </ul>
      </Collapsible.Panel>
    </Collapsible.Root>
  );
}
