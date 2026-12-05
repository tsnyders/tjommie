# Project chat, team panel and chat polish — design

Date: 2026-12-05 · Builds on: agent-led projects stage 1 (`mac/gh-projects`, uncommitted) · Status: draft for the owner's approval

## Intent

The owner tested stage 1 on the Mac and wants working with a project to feel like talking to its lead:

- Open a chat that already knows the project, and see what it knows and how full the agent's memory is.
- See the project's agents (role, model, account, description), make a new one by hand, or ask the lead to draft one and save it to the team.
- Small fixes found while testing: the chat bar doesn't say which subscription (account) the agent runs on; only three Claude models can be picked; code in replies can't be copied with one press.

## Goals

1. **Chat about this project** on the project page opens the lead's chat, which gets a fresh project brief before every turn.
2. The chat's side panel shows the **project panel**: project context, a memory gauge, the team, **New agent** and **Ask the lead**.
3. **Team list**: each member's roles, model, account and a one-line description.
4. **New agent** form: name, role, model (full list), account, description, instructions.
5. **Ask the lead**: the lead drafts an agent; the owner edits and saves or discards it.
6. The composer's chip shows the account: "Claude · Work account · Opus 5.5".
7. Every model can be picked: all current Claude models plus the Codex app's full list.
8. Every code block in a reply has a copy button.

## Non-goals

- Several chats per agent (approach B, rejected).
- The lead creating agents on its own and creating tasks (stage 2 §4's unprompted path and §5 stay in stage 2).
- OpenCode, Linear, Slack.
- A gauge outside the project chat (normal agent chats can get it later; the data is per agent, so it's cheap to add then).

## Anti-goals

- A brief that restarts the agent's session or is stored in its instructions (the session key hashes instructions; a brief there would restart the session every time the project changes).
- A new message kind, event or field on an existing wire object: older clients reject them (strict wire). New data goes in new methods and side tables, as in stage 1.
- A gauge that shows a number the provider didn't report. Unknown stays "Memory: not known yet".
- Agents receiving GitHub logins (owner's earlier ruling).

## Constraints from the code

- Each agent has exactly one chat (`chat.history`/`chat.send` by `bot_id`). There is no session list.
- The runner already supports a short per-turn note before the turn text (`RunnerHooks::turn_note`, used by CoWork for developer task turns). It is outside the instructions, so it never restarts the session.
- The chat's side panel (`chat.<id>.panel` button) today shows the exchange viewer or the browser pane.
- `Bot` has `instructions`, `provider`, `model`, `effective_account_id`; no description. Project roles live on `ProjectMember.roles` (Lead, Developer, Reviewer, Tester).
- Claude's model list is three aliases (`daemon/src/models.rs`). Codex's list comes from the Codex app's `model/list`, with hidden models filtered out (`setup.rs::list_models`).
- Claude reports usage once per turn in its `result` line; that total sums every API call in the turn, so it is **not** the memory in use. Each `assistant` line carries that call's `message.usage`; the last one's `input_tokens + cache_creation_input_tokens + cache_read_input_tokens` is the memory in use. Codex sends `thread/tokenUsage/updated` with the last call's usage and `modelContextWindow`.
- Replies render through gpui-kit's `TextView`, which has `code_block_actions` for per-block buttons.
- Agent tools are served by Tjommie's MCP server (`daemon/src/team/tools.rs`).

## Approaches considered (owner picked A)

- **A. The lead's chat knows the project.** A per-turn brief for the lead's chat, a project panel beside it. No change to how chats work. Chosen.
- **B. A separate project chat per agent.** Cleanest split, but every place that assumes one chat per agent changes; about three times the work.
- **C. A pre-written first message.** Cheapest, but goes stale, spends memory each send, clutters the chat.

## Design

### 1. Chat about this project

- Project page: a **Chat about this project** button beside Edit team. It opens the chat of the project's lead (the member with the Lead role).
- A project with no lead (older projects) opens a small picker of its members; the choice is remembered on this device only (not a project setting).
- An archived project has no button.
- An agent belongs to at most one active project (`projects.rs::members` already refuses a second), so "this agent's project" is always unambiguous.

### 2. The project brief

- New turn-note source in the daemon: when an agent is a member (any role) of an active project and the turn comes from the owner's chat (a `chat.send` message — not a task turn, routine run, room post or another agent's message), the turn text gets the brief before it. Members, not only leads, so a project with no lead still works.
- The project brief and CoWork's note never meet: CoWork's note is for task turns only, the brief for chat turns only. The hook returns whichever applies.
- Brief contents, kept under about 1 500 characters, plain text:
  - project name; repositories (name, base → target branch, which is main);
  - team: name, roles, model, one-line description;
  - open tasks: title, state, assignee, repository (at most 15, newest first, then "and N more");
  - allowed accounts by provider (names only).
- The brief is rebuilt every turn, so it's never stale. It's never shown as a message in the chat; the panel shows what's included.
- CoWork's existing note for developer task turns is unchanged; a lead turn in a task gets no project brief (the task text already carries it).

### 3. The project panel

When the chat is opened for a project (or the agent leads one), the side panel's default content is the project panel. The exchange viewer and browser still take the panel when opened, and closing them returns to the project panel.

```
┌ Home Lab ─────────────────────────┐
│ Project context                   │
│ home-lab-dashboard · main → main  │
│ 3 open tasks · 2 accounts         │
│ Memory ▓▓▓░░░░░░░ 42k of 200k     │
│───────────────────────────────────│
│ Team                              │
│ ● Lead dev   Lead · Claude Opus 5.5│
│   Work account                    │
│   Plans work and splits tasks     │
│ ● Tester     Tester · GPT-6.1 Sol │
│   Writes and runs the tests       │
│                                   │
│ [New agent]  [Ask the lead]       │
└───────────────────────────────────┘
```

- **Project context**: repositories with branches, open task count, allowed account count, and the memory gauge.
- The panel shows for any agent that's in an active project, whether or not the chat was opened from the project page.
- **Team**: one row per member: name (with its colour dot), roles, model label, account label, description. Clicking a row opens that agent's chat.
- Drafts from the lead appear at the top of the Team section and as a card above the message box (§6).

### 4. The memory gauge

- New method `chat.context { botId } → { used: number | null, window: number | null, model: string }`.
- The daemon keeps, per agent, the last reported memory in use and window (in memory; a daemon restart, a new session — model or instructions changed — or Clear shows "not known yet" until the next turn). Mid-turn the gauge keeps the last finished value; a failed or stopped turn keeps whatever the provider last reported. Claude: from the last `assistant` line's usage in the turn. Codex: from `thread/tokenUsage/updated` (`last` total and `modelContextWindow`).
- Claude's window comes from a table in `daemon/src/models.rs` per model id (aliases resolve through the result line's model). The builder fills it from Anthropic's current model documentation at build time and cites it in a comment; an unknown model's window is null, and the gauge then shows "42k used".
- The desktop asks `chat.context` when the panel opens and when a reply in that chat finishes (it already sees `message.updated` for that). No new event.
- Shown as a bar plus "42k of 200k". Over 80% the bar turns to the warning colour and the line reads "Memory nearly full — the agent will start forgetting the start of the chat".

### 5. Team details and New agent

- **Description**: new side table `bot_descriptions (bot_id, text ≤ 140 chars)`, methods `bots.descriptions {} → [{botId, text}]` and `bots.setDescription { botId, text }`. With none stored, the panel shows the first line of the agent's instructions (trimmed to 140) in the secondary colour.
- **New agent** opens a form: name, role (Developer/Reviewer/Tester; Lead only if the project has no lead), model (§7's list for the chosen provider), account (the project's allowed accounts for that provider; all of that provider's accounts if the project allows any), description, instructions.
- Saving: `bots.create` with name, provider, model, account, instructions; then `bots.setDescription`; then adds the member through the existing `projects.members` update with the role.
- `projects.members` today refuses any change while a member is busy. Adding a **new** agent (one with no work and no project) no longer waits for the others: the idle check covers only members being removed or changed. Removing or changing a member keeps today's rule. Each step's failure leaves what already saved and says what didn't, like the task editor's repository step.
- The existing account rule (stage 1) applies: an account the project doesn't allow is refused.

### 6. Ask the lead to draft an agent

- **Ask the lead** puts a starter in the composer: "Draft an agent for this project: " and focuses it. The owner finishes the sentence and sends it as a normal message.
- New MCP tool **`draft_agent`**, listed only for an agent that leads an active project: `{ name, role, provider, model, description, instructions }`. It stores a draft (new table `project_agent_drafts`: id, project_id, lead_id, fields above, account_id, state pending/saved/discarded, told (0/1), created_at) and returns "Drafted <name>; the owner will review it." It never creates the agent, whatever the "Lead may create agents without asking" switch says.
- Checks on the draft: provider has an allowed account; model is in that provider's list (else the provider's default, noted in the draft); name is valid (a taken name is allowed in the draft and flagged on the card); project has fewer than 8 members (a new cap on lead drafts only, as stage 2 planned; agents you make yourself have no cap); at most 5 pending drafts per project.
- The draft's account starts as the first allowed account of its provider (any of that provider's accounts if the project allows any); the card has an account field.
- Methods `projects.drafts { projectId } → [Draft]`, `projects.saveDraft { id, fields }` (creates the agent exactly as §5 does with the edited fields, marks it saved), `projects.discardDraft { id }`. The desktop learns of new drafts by asking `projects.drafts` when a reply in the lead's chat finishes; `project.updated` is emitted on save and discard.
- The card (above the message box in the lead's chat, and in the panel): every field editable, the name flagged if taken, **Save to team** and **Discard**.
- The lead's next chat turn's brief says "The owner saved/discarded <name>" once: the draft's `told` is set when that brief is built. A turn that then fails doesn't repeat it (acceptable: the panel still shows the team).
- Drafts are discarded when the project is archived.

### 7. All the models

- Claude: aliases (`sonnet`, `opus`, `haiku`, labelled "latest") plus pinned current models: Fable 5.2 (`claude-fable-5-2`), Opus 5.5 (`claude-opus-5-5`), Sonnet 5.5 (`claude-sonnet-5-5`), Haiku 5.5 (`claude-haiku-5-5`). Default stays `sonnet`.
- Every model menu ends with **Other model…**, a field for any model id the CLI accepts; the id is saved as typed and labelled as typed.
- Codex: `models.list` stays as it is (visible models). New method `models.more { provider } → ModelInfo[]` returns the hidden ones (empty for Claude), shown under a "More models" divider. No field is added to `ModelInfo`.
- The daemon caches Codex's list per account until the account changes or the daemon restarts, since every call starts a Codex app server. With Codex not signed in, both lists are empty and the menu says "Sign in to Codex to see its models".
- One list feeds the composer's chip, the New agent form, the draft card and Agent settings.

### 8. Account on the chat bar

- The composer chip becomes "Claude · <account label> · <model label>". The label comes from the agent's `effective_account_id` and the accounts already in the desktop's state. When the agent is on a fallback account (`using_fallback`), the label gets "(fallback)".
- No account known (older PC): the chip stays as today.

### 9. Copy buttons on code

- Every fenced code block in a reply gets a copy icon at its top right (gpui-kit `code_block_actions`). Pressing it copies the block's text exactly (no fence, no language tag) and the icon becomes a check for 1.5 s.
- Also applies to Markdown files in the file viewer (same renderer).
- Inline code (single backticks) gets no button; it can be selected and copied as today.

## Phasing

All in one round, built and installed for testing together. Order for the builder: 9 and 8 (small, independent), 7, then 4, 1–3, 5, 6.

## Calls made after the builder check (owner to confirm)

1. No per-agent project choice: an agent is in at most one active project, so `chat.setProject` was dropped.
2. Every project member gets the brief in its own chat, not only the lead.
3. Adding a new agent to a team no longer waits for busy members.
4. The 8-member cap applies to lead drafts only.
5. Drafts get an account field, defaulting to the first allowed account.
6. Hidden Codex models come from a new method, so no wire object gains a field; the Codex list is cached.
7. The gauge clears when the agent's session restarts.
8. Claude's memory sizes come from Anthropic's documentation at build time; any not found show "used" only.

## Left to the builder

- Names and layout of new Rust modules, test names, panel spacing within the theme.
- How the remembered per-device lead choice (§1) is stored on the desktop.
- Exact wording of the brief's headings.
- Protocol: new methods go in both the zod schemas and Rust, with the method count tests and manifest updated, as in stage 1.
- CHANGELOG lines for each user-visible change.
