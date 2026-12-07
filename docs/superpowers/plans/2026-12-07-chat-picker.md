# Chat picker, hand-over and accounts — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The chat bar's model button becomes a Provider → Model → Agent picker that hands the conversation to the chosen agent, with Add more… (create or describe to AI) and an account pill with an accounts dialog.

**Architecture:** One new wire method (`chat.handOver`) and side table (migration 16); the hand-over block joins the runner's existing turn note before the project brief and is cleared on a successful turn. The desktop composer's model menu gains steps (menu rows that keep the menu open), an account pill with its own dialog, and an Add more… dialog that reuses New agent and the lead's drafts.

**Tech Stack:** Rust (daemon, rusqlite), GPUI + gpui-kit 0.9.1, zod protocol + manifest.

**Spec:** `docs/superpowers/specs/2026-12-07-chat-picker-design.md`

## Global Constraints

- No new field on an existing wire object, no new event, no new enum value on the wire.
- The hand-over text goes in the turn note (`RunnerHooks::turn_note`), never in session instructions.
- Hand-over block: last 12 text messages of the source chat, newest included, lines as `chat::build_recap` formats them, headed "Conversation so far, with <name>:", at most 3 000 characters with the newest kept; ignored and deleted after 2 hours; deleted when its turn ends successfully.
- Order of a turn's text: existing recap (fresh session) → hand-over → project brief → the message.
- Catching-up line text: "Catching up on the conversation…".
- OpenCode row: disabled, "Coming soon".
- Never `any` in TypeScript; a CHANGELOG line per user-visible change; commits local only.
- Test env as in the project-chat plan (`/tmp/cw/only_known_pc.sh -p daemon` for the daemon suite).

## Review Focus

1. Picking another agent while it is working on a task: the refusal shows in the picker, nothing is handed over, the chat doesn't move (Task 3, `a_busy_agent_refuses_and_nothing_moves`).
2. A hand-over to an agent whose turn then fails: the next turn still carries it (Task 2, `a_failed_turn_keeps_the_hand_over`).
3. A provider whose only accounts the project excludes: disabled in step 1 with the reason (Task 3, `a_provider_with_no_allowed_account_is_disabled`).
4. An older PC without `chat.handOver`: the chat still opens on the chosen agent (Task 3, `an_older_pc_still_opens_the_agent`).
5. Describe it to AI with Rules left empty: the message omits the rules line (Task 4, `empty_rules_are_left_out`).

---

### Task 1: Protocol — `chat.handOver`

**Files:** `packages/protocol/src/projectChat.ts`, `tjommie-rs/crates/protocol/src/{project_chat.rs,wire.rs}`, `tjommie-rs/crates/protocol/tests/contract.rs`, `scripts/protocol-manifest.test.ts`, manifest.

**Interfaces — Produces:** `HandOver { bot_id: String, from_bot_id: String }` (camelCase); method `"chat.handOver" => ChatHandOver(project_chat::HandOver) -> Empty`.

- [ ] Steps: counts 133 → 134 in both count tests (RED) → add type + method, regenerate manifest → `cargo test -p protocol`, `npx vitest run scripts/protocol-manifest.test.ts`, `npm run typecheck` pass → commit.

### Task 2: Daemon — hand-overs

**Files:** `daemon/migrations/16.sql`, `daemon/src/db.rs`, `daemon/tests/{db.rs,db_fixture.rs}`, `daemon/src/project_chat.rs`, `daemon/src/m5.rs` (turn_note, turn_ended), handler registration beside `ChatContext` in `runner.rs`. Tests: `daemon/tests/project_chat.rs`.

**Interfaces — Produces:**
- Table `chat_handovers (bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE, from_bot_id TEXT NOT NULL, created_at TEXT NOT NULL)` (RUST_ONLY in the fixture test; version 16).
- `pub fn hand_over(db, bot_id: &str, from_bot_id: &str) -> Result<(), RpcError>` (both bots must exist; replaces any earlier row).
- `pub fn hand_over_block(db, bot_id: &str) -> Result<Option<String>, RpcError>` — the block per Global Constraints; an expired row is deleted and gives `None`.
- `pub fn turn_note(...)` (existing) returns hand-over block then brief, joined by a blank line, for `WorkSource::You` without execution; a bot outside any project still gets its hand-over block.
- `pub fn turn_finished(db, item: &WorkItem, ok: bool)` deletes the bot's hand-over when `ok` and the item is `WorkSource::You`; wired in m5's `turn_ended` hook.

- [ ] Steps: tests `hand_over_block_reads_the_other_chat` (14 messages in A's chat → block has the newest 12, header with A's name, "Person:" lines), `hand_over_block_keeps_the_newest_within_3000`, `an_old_hand_over_is_ignored` (created_at 3 h ago → None, row gone), `the_hand_over_goes_before_the_brief` (turn_note for a project member: block first, then "Project: …"), `a_bot_outside_projects_still_gets_its_hand_over`, `a_failed_turn_keeps_the_hand_over` (turn_finished(ok=false) keeps it; ok=true removes it) → RED → implement (migration, functions, m5 wiring, `chat.handOver` handler) → pass + `only_known_pc.sh` + db tests → commit.

### Task 3: Desktop — the stepped picker and catching up

**Files:** `desktop/src/ui/primitives/menu.rs` (`MenuItem::keep_open`), `desktop/src/ui/chat/composer.rs` (picker), `desktop/src/ui/chat/project_panel.rs` (`project_of`), `desktop/src/ui/chat/mod.rs` (catching-up line), `CHANGELOG.md`; tests in `ui/chat/tests.rs` (`mod picker`).

**Interfaces — Produces:**
- `MenuItem::keep_open(self) -> Self`: selecting the row runs its handler and leaves the menu open.
- `project_panel::project_of(bot_id: &str, cx: &App) -> Option<(Project, Vec<String>)>` (project and its allowed account ids).
- Composer state `step: PickerStep` with `enum PickerStep { Provider, Model(Provider), Agent(Provider, String) }`; reset to `Provider` when the menu opens.
- Ids: `composer.{id}.provider.{claude|codex|opencode}`, `composer.{id}.model.{modelId}` (as now), `composer.{id}.agent.{botId}`, `composer.{id}.add_more`, `composer.{id}.back`, `composer.{id}.picker.problem`.
- `pub fn account_for(provider, allowed: &[String], accounts: &[AccountInfo]) -> Option<String>`: first allowed account of that provider, or (allowed empty) that provider's default, else its first.
- Global `CatchingUp(HashSet<String>)`: `catching_up::start(bot_id, cx)`, cleared when that bot's next reply finishes; the chat shows `chat.{id}.catching_up` with the text above the message box while set.

- [ ] Steps: tests `picker_goes_provider_model_agent` (open → provider rows incl. OpenCode disabled "Coming soon"; Claude → model rows; Opus 5.5 → agent rows with "this chat" on b1 and Add more…), `choosing_another_agent_applies_and_hands_over` (bots.update {id b2, patch {provider claude, model claude-opus-5-5, accountId a1}}, chat.handOver {botId b2, fromBotId b1}, route Chat(b2), catching-up line on b2's chat), `choosing_this_agent_stays` (no hand-over, no navigation), `an_agent_outside_a_project_applies_at_step_two`, `a_provider_with_no_allowed_account_is_disabled`, `a_busy_agent_refuses_and_nothing_moves`, `an_older_pc_still_opens_the_agent` (chat.handOver unknown → still Chat(b2)), `catching_up_clears_after_the_reply`, plus a menu test `keep_open_rows_leave_the_menu_open` → RED → implement → update the existing composer layout tests that measured the old menu (ledger each) → pass full `cargo test -p desktop --lib` → CHANGELOG → commit.

### Task 4: Desktop — Add more…

**Files:** create `desktop/src/ui/chat/add_more.rs`; `composer.rs` (row opens it); `CHANGELOG.md`; tests in `ui/chat/tests.rs`.

**Interfaces — Produces:** `add_more::open(project: Project, allowed: Vec<String>, from_bot: String, window, cx)`. Ids `add_more.create`, `add_more.describe`, `add_more.what`, `add_more.rules`, `add_more.context` (the read-only summary: repositories, team, open task count), `add_more.read_project` (switch, on), `add_more.send`, `add_more.no_lead`.
Sent text (exact):
`Draft an agent for this project.\nWhat it should do: {what}\nRules from me:\n- {rule}…\nRead the project first, and add any rules it needs; put all the rules in its instructions.` — the "Rules from me" lines only when rules are given; the last line is `Add any rules it needs; put all the rules in its instructions.` when the switch is off. Sent with `chat.send` to the lead, then the lead's chat opens.

- [ ] Steps: tests `create_opens_new_agent`, `describe_sends_the_composed_message_to_the_lead`, `empty_rules_are_left_out`, `reading_the_project_can_be_turned_off`, `no_lead_offers_only_create`, `add_more_fits` → RED → implement → pass → CHANGELOG → commit.

### Task 5: Desktop — account pill and accounts dialog

**Files:** `composer.rs` (two pills), create `desktop/src/ui/chat/accounts_dialog.rs`, `desktop/src/ui/settings/{accounts.rs,account_dialogs.rs}` (make Add subscription / Add API key openable from the chat: `pub(crate)` with an accounts state the chat can create), `CHANGELOG.md`; tests in `ui/chat/tests.rs`.

**Interfaces — Produces:** pill id `composer.{id}.account` (text: account label, or "No account"); dialog ids `accounts.row.{id}` (text includes "In use" / "Not allowed in this project"), `accounts.add.subscription`, `accounts.add.key`, `accounts.problem`. Choosing a row → `bots.update { id, patch { accountId } }`, starts catching up for that bot, closes.
The model pill keeps the model alone (the account moves to its own pill); `chip_label` stays for the Project pane and tests that use it.

- [ ] Steps: tests `account_pill_shows_the_active_account`, `choosing_an_account_updates_the_agent`, `a_disallowed_account_is_disabled`, `add_account_opens_add_subscription` (dialog title "Add a Claude subscription" or the Settings dialog's own title), `accounts_dialog_fits`, `an_older_pc_shows_only_the_model_pill` → RED → implement → update composer layout tests touched by the second pill (ledger) → full desktop suite → CHANGELOG → commit.

### Task 6: Verify, install, review

- [ ] fmt, clippy (7 crates), protocol/desktop/desktop-host/small crates tests, daemon via `only_known_pc.sh`, typecheck, vitest; release build, bundle, codesign verify, install, check "ui ready"; GPT final review (Code Quality Reviewer, codex/gpt-6.1-sol) then the Kuumba Completion Reviewer; fix findings with RED→GREEN tests; report.
