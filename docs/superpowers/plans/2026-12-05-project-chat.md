# Project chat, team panel and chat polish — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A project chat that knows its project (brief, memory gauge, team panel, new and drafted agents), plus account names on the chat chip, every model, and copy buttons on code.

**Architecture:** The daemon adds a per-turn project brief through the existing `RunnerHooks::turn_note`, a per-agent memory gauge fed by a new `ProviderEvent::Context`, side tables for descriptions and lead drafts (migration 15) and seven new wire methods; nothing is added to existing wire objects, events or message kinds. The desktop adds a project panel to the chat's side panel, a New agent form, a draft card and the smaller chat fixes.

**Tech Stack:** Rust (tokio, rusqlite, serde), GPUI + gpui-kit 0.9.1, zod protocol schemas (`packages/protocol`) with the generated `tjommie-rs/protocol/manifest.json`.

**Spec:** `docs/superpowers/specs/2026-12-05-project-chat-design.md`

## Global Constraints

- Never add a field to an existing wire object, a new event, or a new enum value (MessageKind, WorkSource…): older clients reject them. New data = new methods + side tables.
- Never use `any` as a TypeScript type.
- Every user-visible change adds a plain-English line under `## Unreleased` in `CHANGELOG.md`, in the same task.
- Agents never receive GitHub logins.
- No commit, push or PR without the owner's word for that step; the "Commit" steps below run only once the owner has authorized commits on this branch. Otherwise skip them and record that in the ledger.
- Test env (run from `tjommie-rs`): `MACOSX_DEPLOYMENT_TARGET=15.0 CARGO_BUILD_JOBS=6`; daemon tests need `TMPDIR=/private/tmp/cwt/`. On a Mac, 46 daemon tests fail for Windows-only reasons (`/tmp/cw/known.txt`); `/tmp/cw/only_known.sh` passes when only those fail.
- Brief ≤ 1 500 characters; at most 15 open tasks listed ("and N more"); description ≤ 140 characters; at most 5 pending drafts per project; lead drafts only while the project has fewer than 8 members.
- Gauge warning at more than 80% used, with the line "Memory nearly full — the agent will start forgetting the start of the chat".

## Review Focus

1. A project with no lead and a member chatted with directly: the member still gets the brief and the panel (Task 6, `brief_goes_to_any_member_of_an_active_project`).
2. A Claude model the window table doesn't know (typed via Other model…): gauge shows "42k used", never a made-up total (Task 5, `unknown_window_reports_used_only`; Task 11, `gauge_without_window_shows_used_only`).
3. Save to team pressed while another member is mid-task: succeeds; changing a busy member still refused (Task 8, `adding_a_new_agent_does_not_wait_for_busy_members`).
4. A draft whose name is already taken, then saved unchanged: refused with the name named, draft stays pending (Task 9, `saving_a_draft_with_a_taken_name_is_refused_and_kept`).
5. Codex not signed in when a model menu opens: menus show "Sign in to Codex to see its models", no error toast (Task 4, `codex_lists_are_empty_when_not_signed_in`).

---

### Task 0: Workspace

- [ ] **Step 1:** With the owner's commit authorization, commit the current `mac/gh-projects` work locally; then create a worktree `/Users/clyde/Projects/coding/tjommie-project-chat` on new branch `mac/project-chat` from `mac/gh-projects` HEAD. Without it, stop and report: the work can't be separated from stage 1.
- [ ] **Step 2:** Create the ledger `.superpowers/sdd/2026-12-05-project-chat/progress.md` (git-excluded). Run `cargo test -p desktop --lib ui::projects` from `tjommie-rs` with the test env: expect 29 passed (baseline).

### Task 1: Protocol — new types and methods

**Files:**
- Create: `packages/protocol/src/projectChat.ts`, `tjommie-rs/crates/protocol/src/project_chat.rs`
- Modify: `packages/protocol/src/wire.ts`, `tjommie-rs/crates/protocol/src/{lib.rs,wire.rs}`, `tjommie-rs/crates/protocol/tests/contract.rs:53`, `scripts/protocol-manifest.test.ts:17`, `tjommie-rs/protocol/manifest.json` (regenerated)

**Interfaces — Produces (Rust in `protocol::project_chat`, camelCase on the wire, zod mirrors):**
- `ChatContext { used: Option<u64>, window: Option<u64>, model: String }`
- `BotDescription { bot_id: String, text: String }`; `SetDescription { bot_id: String, text: String }`
- `AgentDraftFields { name: String, role: ProjectRole, provider: Provider, model: String, account_id: Option<String>, description: String, instructions: String }`
- `AgentDraft { id: String, project_id: String, lead_id: String, fields: AgentDraftFields, name_taken: bool, created_at: String }` (pending drafts only)
- `SaveDraft { id: String, fields: AgentDraftFields }`
- Methods: `chat.context` (Id → ChatContext), `bots.descriptions` (Empty → Vec<BotDescription>), `bots.setDescription` (SetDescription → Empty), `models.more` (ProviderParams → Vec<ModelInfo>), `projects.drafts` (Id → Vec<AgentDraft>), `projects.saveDraft` (SaveDraft → model::Bot), `projects.discardDraft` (Id → Empty). Wire variants: `ChatContext`, `BotsDescriptions`, `BotsSetDescription`, `ModelsMore`, `ProjectsDrafts`, `ProjectsSaveDraft`, `ProjectsDiscardDraft`.

- [ ] **Step 1:** Change both method-count assertions from 126 to 133 and add a contract test `project_chat_shapes_round_trip` that serializes an `AgentDraft` and checks `"accountId"`, `"nameTaken"` and `"role":"developer"` keys.
- [ ] **Step 2:** Run `cargo test -p protocol` → FAIL (count 126, missing types).
- [ ] **Step 3:** Add the zod schemas and Rust types; `SetDescription.text` max 140 in zod; regenerate with `npm run protocol:manifest`.
- [ ] **Step 4:** Run `cargo test -p protocol`, `npx vitest run scripts/protocol-manifest.test.ts`, `npm run typecheck` → all pass.
- [ ] **Step 5:** Commit `feat(protocol): project chat methods`.

### Task 2: Copy buttons on code blocks

**Files:** Modify `tjommie-rs/crates/desktop/src/ui/files/markdown.rs` (`styled`), `CHANGELOG.md`; test in the same file's `tests`.

**Interfaces — Produces:** `fn copy_action(block: &CodeBlock, window: &mut Window, cx: &mut App) -> AnyElement` registered through `TextView::code_block_actions` inside `styled`, so replies and Markdown files both get it. Button id `code.copy.<hash>` where `<hash>` is a stable hash of `block.code()`; icon `copy`, swapping to `check` for 1.5 s (`window.use_keyed_state`).

- [ ] **Step 1:** Test `code_blocks_have_a_copy_button_that_copies_the_code`: render `reply("m1", "Run:\n```bash\nsudo tailscale set --snat-subnet-routes=false\n```", false, …)`, click the `code.copy.*` button, assert `cx.read_from_clipboard()` text == `"sudo tailscale set --snat-subnet-routes=false"` (no fence, no `bash`, no trailing newline). Second test `inline_code_has_no_copy_button`: "Use `ls`" renders no `code.copy.*` element.
- [ ] **Step 2:** Run `cargo test -p desktop --lib files::markdown` → FAIL.
- [ ] **Step 3:** Implement; trim exactly one trailing `\n` from `block.code()` if present.
- [ ] **Step 4:** Tests pass; CHANGELOG: "Code in agent replies has a copy button."
- [ ] **Step 5:** Commit.

### Task 3: Account on the chat chip

**Files:** Modify `tjommie-rs/crates/desktop/src/model/labels.rs`, `tjommie-rs/crates/desktop/src/ui/chat/composer.rs:1487-1495`, `CHANGELOG.md`.

**Interfaces — Produces:** `pub fn chip_label(bot: &Bot, accounts: Option<&[AccountInfo]>) -> String` in `labels.rs`: `"<Provider> · <account label>[ (fallback)] · <model label>"`; when `effective_account_id` is absent/None or not in `accounts`, returns `model_label(...)` unchanged. The composer splits on the first and last `" · "` to style provider, account and model.

- [ ] **Step 1:** Tests in `labels.rs`: `chip_shows_the_account` (Opus bot on account "Work account" → `"Claude · Work account · Opus (latest)"`), `chip_marks_a_fallback` (`using_fallback: Some(true)` → `"… · Work account (fallback) · …"`), `chip_without_accounts_is_unchanged` (`None` → `"Claude · Opus (latest)"`).
- [ ] **Step 2:** FAIL. **Step 3:** Implement and use it in the composer. **Step 4:** `cargo test -p desktop --lib labels chat` pass; CHANGELOG "The chat bar shows which account an agent is using." **Step 5:** Commit.

### Task 4: Every model (daemon + menus)

**Files:** Modify `daemon/src/models.rs`, `daemon/src/setup.rs` (`list_models`, new `more_models`), `daemon/src/account_handlers.rs`, `desktop/src/model/labels.rs` (`model_label`), `desktop/src/ui/chat/composer.rs`, `desktop/src/ui/bots/form.rs`, `CHANGELOG.md`. Tests: `daemon/tests/setup.rs`, composer tests.

**Interfaces — Produces:**
- `claude_models()` returns, in order: `sonnet` "Claude Sonnet (latest)" (default), `opus` "Claude Opus (latest)", `haiku` "Claude Haiku (latest)", `claude-fable-5-2` "Claude Fable 5.2", `claude-opus-5-5` "Claude Opus 5.5", `claude-sonnet-5-5` "Claude Sonnet 5.5", `claude-haiku-5-5` "Claude Haiku 5.5".
- `model_label` maps those four ids to "Fable 5.2", "Opus 5.5", "Sonnet 5.5", "Haiku 5.5".
- `Setup::more_models(&self, db, provider) -> BoxFuture<Result<Vec<ModelInfo>, RpcError>>`: Codex models with `hidden == true`; Claude → empty. Both Codex lists come from one `model/list` call cached per account id in `Setup` (`Mutex<HashMap<String, Vec<Value>>>`), cleared when that account changes (`accounts.changed` path) or signs in.
- Not signed in / no Codex: `models.list` and `models.more` return `Ok(vec![])` for Codex instead of an error.
- Desktop `pub fn model_menu_items(listed: &[ModelInfo], more: &[ModelInfo]) -> Vec<MenuItem>` (shared by composer and bot form): listed, then a "More models" divider + more (if any), then "Other model…" opening a one-line field; an empty `listed` for Codex shows the disabled line "Sign in to Codex to see its models".

- [ ] **Step 1:** Tests: daemon `claude_lists_pinned_models` (7 entries, ids above), `codex_more_lists_hidden_models` (fixture `model/list` with one hidden → `models.more` returns it, `models.list` doesn't), `codex_lists_are_empty_when_not_signed_in`, `codex_model_list_is_cached_per_account` (two calls start the fake server once). Desktop `menu_has_more_models_and_other` and `other_model_saves_the_typed_id` (typing `claude-opus-4-1` + Enter calls `bots.update` with that model).
- [ ] **Step 2:** FAIL. **Step 3:** Implement; wire `models.more` handler beside `ModelsList`. **Step 4:** pass. CHANGELOG "Every Claude and Codex model can be picked, and any other model by its name." **Step 5:** Commit.

### Task 5: Memory gauge (daemon)

**Files:** Modify `daemon/src/providers/{mod.rs,claude_parse.rs,claude.rs,codex_parse.rs}`, `daemon/src/runner.rs`, `daemon/src/models.rs`, new `daemon/src/context_gauge.rs`, handler wiring (`daemon/src/account_handlers.rs` or the chat handlers' registration). Tests: `daemon/tests/providers_claude.rs`, `daemon/tests/context_gauge.rs`.

**Interfaces — Produces:**
- `ProviderEvent::Context { used: u64, window: Option<u64> }` (internal enum; update `redact_provider_event` and every match).
- Claude: `ClaudeLine::Assistant` gains `context: Option<u64>` = `input_tokens + cache_creation_input_tokens + cache_read_input_tokens` of `message.usage` (main-thread lines only, not subagent lines); `claude.rs` emits `Context { used, window: models::claude_window(&model) }` after each such line.
- Codex: `thread/tokenUsage/updated` also emits `Context { used: last.totalTokens (else inputTokens + outputTokens), window: tokenUsage.modelContextWindow }`.
- `pub fn claude_window(model: &str) -> Option<u64>` in `models.rs`: values for the seven ids from Anthropic's current model docs (load the `claude-api` skill at build time; cite the source in a comment); aliases resolve through the model name the result line reports; anything else `None`.
- `ContextGauge` (`context_gauge.rs`): `record(bot_id, used, window, model)`, `get(bot_id) -> ChatContext`, `clear(bot_id)`; in memory, shared via `Arc`. The runner records on `Context` events for live sessions, and the `SessionClosedHook` path clears the bot's entry.
- `chat.context` handler → `gauge.get(bot_id)`; unknown → `{ used: None, window: None, model: <bot's model> }`.

- [ ] **Step 1:** Tests: `assistant_line_reports_context` (usage 1 000 + 2 000 + 39 000 → 42 000), `subagent_lines_report_no_context`, `codex_usage_reports_context_and_window`, `gauge_clears_when_the_session_closes`, `unknown_window_reports_used_only` (model `claude-opus-4-1` → `window: None`, `used: Some(..)`).
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** pass, plus `/tmp/cw/only_known.sh`. **Step 5:** Commit.

### Task 6: Project brief (daemon)

**Files:** Create `daemon/src/project_chat.rs` (+ `lib.rs` mod), modify `daemon/src/m5.rs:58-62`. Test: `daemon/tests/project_chat.rs`.

**Interfaces — Produces:**
- `pub fn active_project_of(db: &Connection, bot_id: &str) -> Result<Option<Project>, RpcError>` (the bot's one active project, via `project_members.active = 1` and an unarchived project).
- `pub fn brief(db: &Connection, project: &Project, bot_id: &str) -> Result<String, RpcError>`: plain text, headed `Project: <name>`, then `Repositories:` (name, base → target, "(main)" on the main one, from `project_setup::get`), `Team:` (name — roles — model label — description or first instructions line), `Open tasks:` (title — state — assignee — repository; ≤ 15 newest, then "and N more"), `Accounts:` (label by provider), and any untold draft outcomes ("The owner saved Backend dev." / "…discarded…", marking them told). Truncated to 1 500 chars at a line boundary.
- m5 `turn_note`: `if item.source == WorkSource::You && execution.is_none()` → project brief (if `active_project_of` is Some); else existing CoWork note. Never both.

- [ ] **Step 1:** Tests: `brief_lists_repositories_team_tasks_and_accounts`, `brief_goes_to_any_member_of_an_active_project` (non-lead, no-lead project), `no_brief_for_room_routine_or_task_turns` (WorkSource::Room/Routine/Task → None/CoWork), `brief_stays_under_1500_characters` (40 tasks → 15 listed + "and 25 more", len ≤ 1 500), `archived_project_gives_no_brief`, `brief_does_not_change_the_session_key` (instructions hash unchanged across two turns with different project states).
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** pass. **Step 5:** Commit.

### Task 7: Descriptions (daemon)

**Files:** Create `daemon/migrations/15.sql` (both tables below), modify `daemon/src/db.rs` (MIGRATIONS 15), `daemon/tests/db.rs`, `daemon/tests/db_fixture.rs` (RUST_ONLY + `bot_descriptions`, `project_agent_drafts`; version 15), `daemon/src/bots.rs` (methods). Test: `daemon/tests/bots.rs`.

**Interfaces — Produces:**
- `bot_descriptions(bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE, text TEXT NOT NULL)`.
- `project_agent_drafts(id TEXT PRIMARY KEY, project_id TEXT NOT NULL, lead_id TEXT NOT NULL, name, role, provider, model, account_id, description, instructions TEXT, state TEXT NOT NULL CHECK(state IN ('pending','saved','discarded')), told INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL)`.
- `bots.descriptions` / `bots.setDescription` handlers; empty text deletes the row; > 140 chars → BadParams "A description is at most 140 characters."; unknown bot → NotFound.

- [ ] Steps: tests `descriptions_round_trip`, `empty_description_removes_it`, `long_description_is_refused`, `deleting_a_bot_drops_its_description` → FAIL → implement → pass (+ db and fixture tests) → Commit.

### Task 8: Adding a new agent doesn't wait for busy members

**Files:** Modify `daemon/src/projects.rs:403-439` (`members`). Test: `daemon/tests/projects.rs` (or `project_setup.rs`).

**Interfaces:** `members(db, project, except, before: Option<&Project>)`: `assert_bot_idle` runs only for members not in `before` or whose roles/instructions differ from `before`'s. Callers pass the stored project on update, `None` on create.

- [ ] Steps: tests `adding_a_new_agent_does_not_wait_for_busy_members` (member A has a running work item; update adds idle B → Ok), `changing_a_busy_member_is_still_refused` (change A's roles → Busy), `removing_a_busy_member_is_still_refused` → FAIL → implement (removal keeps its existing check wherever it lives; add one if the test shows none) → pass → Commit.

### Task 9: Lead drafts (daemon)

**Files:** Create `daemon/src/project_drafts.rs`, modify `daemon/src/startup.rs:1012` (add the tool), `daemon/src/project_handlers.rs` (three methods), `daemon/src/projects.rs` (archive discards pending drafts). Test: `daemon/tests/project_drafts.rs`.

**Interfaces — Produces:**
- MCP tool `draft_agent` (`McpTool::define`, like `cowork::tool`), input schema `{ name, role: "developer"|"reviewer"|"tester"|"lead", provider: "claude"|"codex", model, description, instructions }`; listed for every agent but answers "Only a project's lead can draft agents." for non-leads. Success text: `Drafted <name>; the owner will review it.`
- Checks (exact messages): project has < 8 members ("This project already has 8 agents."), < 5 pending ("The owner already has 5 drafts to review."), provider has an allowed account ("This project has no <Provider> account."); a model not in `models.list`/`models.more`/known ids → provider default with the description suffixed " (model <x> unknown; using the default)"; `lead` role only if the project has no lead. Account = first allowed of that provider (any of that provider if the project allows any).
- `projects.drafts {id: projectId}` → pending drafts with `name_taken`.
- `projects.saveDraft { id, fields }` → creates the bot as the New agent form does (`bots.create`, description, then the member add through Task 8's rule, project account rule applies); refuses a taken name with "<name> is already taken." leaving the draft pending; on success state `saved`, emits `project.updated`, returns the Bot.
- `projects.discardDraft {id}` → state `discarded`, emits `project.updated`.
- Drafts never create agents directly, whatever `lead_may_create` is.

- [ ] Steps: tests `lead_drafts_an_agent`, `non_lead_cannot_draft`, `draft_ignores_lead_may_create`, `draft_caps_members_and_pending`, `unknown_model_falls_back_with_a_note`, `saving_a_draft_creates_and_adds_the_agent`, `saving_a_draft_with_a_taken_name_is_refused_and_kept`, `discarding_and_archiving_close_drafts`, `next_brief_tells_the_lead_once` → FAIL → implement → pass + `/tmp/cw/only_known.sh` → Commit.

### Task 10: Chat about this project (desktop)

**Files:** Modify `desktop/src/ui/projects/mod.rs` (button), `desktop/src/ui/projects/tests.rs`, `CHANGELOG.md`.

**Interfaces:** Button id `project.chat` beside Edit team (hidden for archived projects). With a lead → navigates to that bot's chat. Without → popover of members (`project.chat.member.<botId>`); the choice is kept in a desktop-local map `project_chat_member: HashMap<project_id, bot_id>` in the UI store (not persisted to the daemon).

- [ ] Steps: tests `chat_button_opens_the_leads_chat`, `chat_button_without_lead_asks_and_remembers`, `archived_project_has_no_chat_button` → FAIL → implement → pass → CHANGELOG "Chat about this project opens the lead's chat, which already knows the project." → Commit.

### Task 11: Project panel in the chat (desktop)

**Files:** Create `desktop/src/ui/chat/project_panel.rs`, modify `desktop/src/ui/chat/mod.rs:142` (panel content), `desktop/src/ui/chat/tests.rs`.

**Interfaces — Produces:** `ProjectPanel` view shown when the chat's bot is in an active project and neither the exchange viewer nor the browser holds the panel; the panel button opens it by default for such chats. Sections: `project_panel.context` (repositories `name · base → target`, "N open tasks · N accounts", gauge `project_panel.gauge`), `project_panel.team` (rows `project_panel.member.<botId>`: name, roles, model label, account label, description — falling back to the first instructions line, trimmed to 140, in secondary text; click opens that chat), buttons `project_panel.new_agent`, `project_panel.ask_lead` (lead's chat only). Data: `projects.list` state, `project_setup` (`projects.setup`), `bots.descriptions`, `chat.context` — fetched on open and when a reply in this chat finishes (`message.updated` with a finished status for this bot).
Gauge text: `"{used}k of {window}k"`; without window `"{used}k used"`; unknown `"Memory: not known yet"`; > 80% warning colour + the Global Constraints line.

- [ ] Steps: tests `panel_shows_project_context_and_team`, `gauge_shows_used_of_window`, `gauge_without_window_shows_used_only`, `gauge_warns_over_80_percent`, `exchange_viewer_takes_the_panel_and_gives_it_back`, `description_falls_back_to_instructions` → FAIL → implement → pass → CHANGELOG "A project's chats show the project, its team and how full the agent's memory is." → Commit.

### Task 12: New agent form (desktop)

**Files:** Create `desktop/src/ui/chat/new_agent.rs`, tests in `desktop/src/ui/chat/tests.rs`, `CHANGELOG.md`.

**Interfaces:** Dialog ids `new_agent.{name,role.<role>,provider.<p>,model,account.<id>,description,instructions,save,cancel}`; role Lead offered only when the project has no lead; model menu = Task 4's `model_menu_items`; accounts = the project's allowed accounts of that provider, or all of that provider's when none are set. Save = `bots.create` → `bots.setDescription` (if non-empty) → `projects.update` with the new member. A failure after `bots.create` keeps the dialog open with "The agent is saved, but <step> didn't: <error>. Save again to try once more." and a second Save skips steps already done.

- [ ] Steps: tests `new_agent_creates_describes_and_adds`, `lead_role_only_without_a_lead`, `accounts_follow_the_project`, `failed_member_add_keeps_the_dialog_and_retries_only_that` → FAIL → implement → pass → CHANGELOG "Make a new agent from a project's chat, with its role, model, account and description." → Commit.

### Task 13: Ask the lead and the draft card (desktop)

**Files:** Create `desktop/src/ui/chat/draft_card.rs`, modify `desktop/src/ui/chat/composer.rs` (starter text), `project_panel.rs` (drafts at top of Team), tests, `CHANGELOG.md`.

**Interfaces:** `project_panel.ask_lead` sets the composer text to `"Draft an agent for this project: "` and focuses it (cursor at end). Pending drafts (`projects.drafts`, fetched with the panel data) show as cards above the composer in the lead's chat and atop the panel's Team: ids `draft.<id>.{name,role,model,account,description,instructions,save,discard}`, every field editable inline, the name flagged "Name taken" when `name_taken`; Save → `projects.saveDraft { id, fields }`, Discard → `projects.discardDraft`. Errors show on the card; the card stays.

- [ ] Steps: tests `ask_the_lead_fills_the_composer`, `pending_draft_shows_above_the_composer`, `edited_draft_saves_with_the_edits`, `taken_name_is_flagged_and_refusal_keeps_the_card`, `discard_removes_the_card` → FAIL → implement → pass → CHANGELOG "Ask a project's lead to draft an agent, then edit it and save it to the team." → Commit.

### Task 14: Verify, install, review

- [ ] **Step 1:** From `tjommie-rs`: `cargo fmt --all --check`; `cargo clippy -p daemon -p desktop -p protocol -p desktop-host --all-targets -- -D warnings`; `cargo test -p protocol`; `cargo test -p desktop`; `cargo test -p desktop-host`; daemon with `/tmp/cw/only_known.sh`; at the repo root `npm run typecheck` and `npx vitest run scripts packages/protocol` (only the 13 known Windows packaging failures). Record each count in the ledger.
- [ ] **Step 2:** Build and install the release app per the standing procedure (`cargo build --release --locked -p daemon -p desktop --bins`, `installer/macos/bundle-app.sh … --out /tmp/cw/appN`, `codesign --verify --deep --strict`, `ditto` to `~/Applications/Tjommie RS.app`, open, wait for "ui ready" in `desktop.log`).
- [ ] **Step 3:** Cross-family review (GPT) of the branch diff, then the Kuumba Completion Reviewer; fix findings with tests; report to the owner per the completion format.
