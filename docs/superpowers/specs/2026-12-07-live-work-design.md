# Live work — design

Approved in chat on 2026-12-07 ("go", with the proposed picks). Swarm view and `@plan` mind maps are separate designs that
follow this one.

## Why

Many agents now work at once (the turn limit) across a project's several repositories. The person wants to see who works on
what, where, how far along, the tokens used and what is left, in one place.

## Goals

1. A **Live** item in the sidebar (icon `signal`) opens Live work: a header "Live work · N of L working · M waiting" (and
   "· across K repositories" when the working agents are in more than one), then a row per working agent, then a row per
   waiting agent ("Waiting · 2nd in line"), or "Nobody is working right now." A row opens the agent's chat.
2. A working row: avatar and name; what it works on (its chat, the room's name, the task's title, the routine's name, or
   "Its own follow-up" for a turn its CLI began); the repository (and project) when it is a task's; progress — "4 of 7 steps"
   with a meter and the step being done when the CLI keeps a to-do list, else "12 tool calls"; how long the turn has run;
   memory used of the window with a meter; tokens this turn (as the CLI reports them; Claude reports them when the turn
   ends); and its account with what's left ("Claude Kuumba · 8% of week used").
3. The daemon keeps this per running turn and sends `live.changed` whenever it changes, so the screen is live without
   polling; `live.list` answers it on connect.
4. To-do lists: Claude Code's TodoWrite, Codex's plan updates and ACP's `plan` session updates become one plan event.

## Non-goals

No new limit or control (Stop stays on the chat). No history of past turns. No swarm graph or mind map here.

## Constraints

Strict wire (new methods/event only); never `any`; CHANGELOG line per visible change; one suite at a time; don't install on
the person's Mac until asked.

## Approaches considered

- Daemon keeps a live snapshot per turn and pushes it (chosen): one source, no polling, works for a paired Mac.
- Desktop assembles it from bot.updated, messages and polling chat.context: duplicates logic, misses tool counts and plans.

## Left to the builder

Field names, how often the elapsed time redraws, layout details.
