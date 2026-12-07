# Chat picker: provider, model, agent; hand-over and accounts — design

Date: 2026-12-07 · Builds on: project chat (`mac/project-chat`) · Status: draft for the owner's approval

## Intent

The owner tested the project chat and wants the chat bar to choose who answers, on what, as one flow:

- The model button becomes **steps**: a provider, then one of its models, then (in a project) the agent, with **Add more…**.
- Picking an agent gives it that provider and model **and** makes it the one you talk to (owner: "b and c").
- A new agent, or one that switched provider, **catches up** on the conversation and the project before it answers ("a tiny cooldown until the new agent has the context of the job").
- **Add more…** offers *Create agent* or *Describe it to AI*: the AI reads the project, takes the owner's rules, and writes the agent with rules of its own.
- An **account pill** beside the model shows the active account; clicking it lists the provider's accounts to switch to, and lets the owner add one.

## Goals

1. A stepped picker on the chat bar: Provider → Model → Agent (project agents only).
2. Choosing an agent applies the provider and model to it and opens its chat with a hand-over.
3. Catch-up: the first answer after a hand-over, or after a fresh session (provider or account changed), reads the recent conversation first, and the chat says "Catching up…" until it answers.
4. Add more…: Create agent (the existing New agent form) or Describe it to AI (sent to the lead, which drafts it; the existing draft card follows).
5. An account pill with an accounts dialog: switch the agent's account; add an account.

## Non-goals

- OpenCode as a working provider (it shows as "Coming soon"; its runtime is the next project).
- One shared project chat answered by several agents (approach B).
- Changing how rooms work.

## Anti-goals

- A switch that silently loses the conversation: the catch-up must carry it over.
- New fields on existing wire objects, new events or enum values (older apps reject them).
- The catch-up text in the session's instructions (it would restart the session every turn).

## Constraints from the code

- Each agent has one chat. Saved sessions are keyed by bot, provider and account (`runner.rs` `sessions` lookup): changing model within the same provider and account resumes the session and keeps its memory; changing provider or account starts a fresh one with none.
- The runner already puts a per-turn note before the turn text (`turn_note`; the project brief uses it) and knows when a session is fresh (`live.fresh`).
- A fresh session already gets a recap of its own chat: when `live.fresh` and there is no task, the runner puts `chat::build_recap` (the last 20 messages before this one) in front of the turn. So a provider or account change already carries the agent's own conversation over; what's missing is a hand-over from another agent's chat.
- `bots.update` with a new provider and no account pins that provider's default account (`account_pin`), ignoring the project's allowed accounts; the allowlist is only checked when the team is saved. `bots.update` refuses while the agent has task work (`bot_busy`).
- Project drafts exist: `draft_agent` (lead only), `projects.drafts`, the draft card, Review and save.
- The Settings Accounts section has Add subscription and Add API key dialogs (`account_dialogs.rs`, `open_add_subscription` / `open_add_key`).

## Approaches considered (owner picked A)

- **A. Hand-over.** Choosing another agent applies the choice to it and opens its chat; its first answer there reads the recent conversation and the brief. Fits one chat per agent.
- **B. One shared project chat** answered by whichever agent is picked. Group-chat feel, but built on rooms, where agents also message each other; far more work.
- **C. Change this chat's agent in place.** Misses "make it the one answering".

## Design

### 1. The stepped picker

Replaces the model menu (the chat bar's model pill and its menu); one popover that moves through steps with a Back arrow.

```
Step 1  Choose a provider     Step 2  Claude models        Step 3  Opus 5.5 for…
  Claude              ›         Sonnet (latest)              ● Lead dev   (this chat)
  Codex (GPT)         ›         Opus 5.5        ✓            ● Tester
  OpenCode   Coming soon        …                            + Add more…
                                More models ›  Other model…
```

- **Step 1:** Claude and Codex; OpenCode disabled with "Coming soon". The agent's current provider is ticked.
- **Step 2:** that provider's models (`models.list`, then More models from `models.more`, then Other model…), as today. A provider with no account says "Add an account for <provider> first" with an Add account button (opens §5's add flow).
- **Step 3 (agents in an active project only):** the project's members, this chat's agent first and marked "this chat", each with its role; then **Add more…**. An agent outside any project skips step 3: the choice applies to this agent.
- Choosing step 3's agent X:
  1. If X's provider or model differs, `bots.update` X with them. A provider change always sends an explicit account: the project's first allowed account of that provider, or (a project allowing any) that provider's default account. In step 1, a provider with no account the project allows is disabled with "No account allowed in this project".
  2. If X is not this chat's agent: `chat.handOver { botId: X, fromBotId: this }`, then open X's chat.
  3. A failed update (for example the agent is working on a task) leaves everything as it was and says why in the popover.

### 2. Catch-up

- New side table `chat_handovers (bot_id PRIMARY KEY, from_bot_id, created_at)`; new method `chat.handOver { botId, fromBotId } → {}` (replaces any earlier one for the bot). An older PC doesn't know the method: the app just opens the chat.
- The runner's turn note for an owner's chat turn (`WorkSource::You`, no task) gains a hand-over block, before the project brief, when a hand-over younger than 2 hours is waiting for this bot: the last 12 text messages of `from_bot_id`'s chat, up to and including the newest, formatted as `chat::build_recap` formats its lines, headed "Conversation so far, with <name>:", the whole block at most 3 000 characters (newest kept).
- The hand-over is deleted when that turn ends successfully (the runner's `turn_ended` hook); a failed or stopped turn keeps it for the next one. Older than 2 hours, it is ignored and deleted.
- A fresh session's own-chat recap stays as it is (it's the agent's own chat; the hand-over is the other one). Order of a turn: recap (if fresh), hand-over, project brief, the message.
- It's one turn: the agent reads all that and answers in the same reply. No extra waiting turn.
- The desktop shows "Catching up on the conversation…" as a quiet line above the message box after this app's own hand-over, or its own provider or account change on this agent, until the agent's next reply finishes (or the app restarts). A model change within the same provider and account keeps the session and shows nothing. Changes made elsewhere show nothing.

### 3. Add more…

A dialog with two choices:

- **Create agent:** opens the existing New agent form (project chat, task 12).
- **Describe it to AI:**
  - Fields: **What should the agent do?** (required) and **Rules** (optional, one per line).
  - **Project context:** a read-only summary of what the AI reads (repositories, team, open tasks: the brief's own lines), with a switch "Let it read the project" (on).
  - **Send to the lead** composes and sends (`chat.send`) one message to the project's lead: "Draft an agent for this project. What it should do: … Rules from me: … Read the project first, and add any rules it needs; put all the rules in its instructions." (the project line drops when the switch is off), then opens the lead's chat. The lead drafts with `draft_agent`; the draft card appears as it does today.
  - A project with no lead: the dialog says "This team has no lead to ask" and offers only Create agent.

### 4. Account pill

- The chat bar's chip becomes two pills: **account** (e.g. "Work account", or "No account" in the danger colour) and **model** (§1). An older PC without accounts shows only the model pill.
- Clicking the account pill opens a dialog, **Accounts for <provider>**:
  - every account of the agent's provider: label, kind (subscription or API key), "In use" on the active one, and "Not allowed in this project" (disabled) for ones the project's setup excludes;
  - choosing one sends `bots.update { accountId }` and closes; a refusal (the agent is busy) shows in the dialog;
  - **Add account** opens Add subscription or Add API key for that provider: the Settings dialogs, made reusable from the chat (they take Settings' accounts state today); the list follows the store's accounts, so a new one appears when added.
- A paired Mac shows the same; adding an account follows Settings' rules for a paired device.

## Calls made (owner to confirm)

1. OpenCode shows as "Coming soon" this round.
2. Step 3 shows only for agents in an active project; others pick provider and model only.
3. Catch-up reads the last 12 messages, at most 3 000 characters, in the same turn (no separate waiting turn).
4. "Describe it to AI" goes through the lead and its existing draft card.
5. The account pill's dialog reuses Settings' Add subscription / Add API key.

## Calls made after the builder check (owner to confirm)

6. The existing fresh-session recap stays; the catch-up adds only the hand-over block (no second own-chat block).
7. "Catching up…" shows only after this app's own hand-over, provider or account change, until the next reply.
8. A provider change sends an explicit account the project allows; providers with none allowed are disabled in step 1.
9. A hand-over is deleted when its turn succeeds, kept through a failed or stopped turn, and ignored after 2 hours.
10. The Settings add-account dialogs are refactored to open from the chat.

## Left to the builder

- Module layout, ids, test names, the popover's sizes within the theme.
- Exact wording of the catch-up headings.
- Protocol: the new method in zod and Rust, method count and manifest, as before; migration 16 for `chat_handovers`.
- CHANGELOG lines for each user-visible change.
