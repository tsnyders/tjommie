# Many Agents Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Many agents run safely (a turn limit with a line), every agent has a description and thinking level, and the Agents tab imports all Paseo profiles onto matching accounts and removes duplicates.

**Architecture:** The limit lives in the daemon runner's `pump`, the one place every queued turn starts. The line is published as a small `TurnLine` over new methods and an event (strict wire: no new fields on existing objects). Thinking level and Paseo origin live in a side table `bot_details` (migration 18) beside the existing `bot_descriptions`. Import all and Remove duplicates are desktop dialogs built from pure planning functions.

**Tech Stack:** Rust (daemon, GPUI desktop, protocol), zod protocol in `packages/protocol`, SQLite.

**Spec:** `docs/superpowers/specs/2026-12-07-many-agents-design.md`

## Global Constraints

- Default limit 3, range 1–10, Settings → Agents, label "Agents working at once".
- Waiting text: "Waiting for a turn (Nth in line)" (1st, 2nd, 3rd, 4th … 11th, 12th, 13th, 21st).
- More CLIs loaded than 2 × limit: the one idle longest shuts down.
- @everyone that would wake more than 10 agents asks first: heading "Wake N agents?", body "This wakes N agents. They take turns, L at a time.", buttons Cancel / Send.
- Thinking level choices: Default, Low, Medium, High, Extra high, Max (wire `low|medium|high|xhigh|max`; Default = none sent). Builder's call: Extra high added because 9 Paseo profiles use `xhigh`.
- Only what the provider covers (person, 2026-12-07): Claude and Antigravity Low–Max; Codex Low–Extra high; OpenCode none (no Thinking row). Imports clamp to the provider's list (Max on Codex → Extra high; anything on OpenCode → Default).
- Import: Kuumba Claude → Claude account whose label contains "kuumba", ShelfTech Claude → label contains "shelftech", else the default Claude account; codex/antigravity/opencode → that provider's default account. Mode `plan` → Ask, else Own folder; never Full. Paseo is never written.
- Duplicates: same effective account, provider, model and non-empty trimmed instructions; the oldest (`created_at`) stays.
- Strict wire: no new fields on `Bot`, `BotInput`, `Settings`. `PaseoProfile` is unreleased and may change.
- Never `any` in TypeScript. Every visible change adds a CHANGELOG line under `## Unreleased` in its task.
- One test suite at a time; `CARGO_BUILD_JOBS=6`, target dir `/Users/clyde/Projects/coding/tjommie-mac-standalone/tjommie-rs/target`, `MACOSX_DEPLOYMENT_TARGET=15.0`; daemon tests also `TMPDIR=/private/tmp/cwt/`.

## Review Focus

1. A paused, limited or setup-blocked agent at the head of the line must not hold the line: the next one starts (Task 1 `a_blocked_agent_does_not_hold_the_line`).
2. An agent deleted or stopped while waiting leaves the line (Task 1 `stop_and_delete_leave_the_line`).
3. Lowering the limit below the number running stops nothing; new turns wait until below it (Task 1 `lowering_the_limit_stops_nothing`).
4. Turns a CLI starts by itself count as running, and their end frees a slot (Task 1 `a_turn_the_cli_started_frees_its_slot`).
5. Import all run twice makes no duplicates; profiles with no matching account are counted, not dropped silently (Task 5 `importing_twice_updates_instead_of_copying`, `profiles_without_an_account_are_counted`).

---

### Task 1: Turn limit and line in the daemon

**Files:**
- Create: `tjommie-rs/crates/protocol/src/turns.rs`, `packages/protocol/src/turns.ts`, `tjommie-rs/crates/daemon/src/turn_line.rs`, `tjommie-rs/crates/daemon/tests/runner/turn_line.rs`
- Modify: `protocol/src/lib.rs`, `protocol/src/wire.rs` (methods + event), `packages/protocol/src/wire.ts` (spread methods, add event), `daemon/src/lib.rs`, `daemon/src/runner.rs` (`State`, `Live`, `pump`, `finish_turn`, `forget`, register), `daemon/tests/runner/main.rs` (`mod turn_line;`), method/event counts in `protocol/tests/contract.rs` and `scripts/protocol-manifest.test.ts`, `tjommie-rs/protocol/manifest.json` (regenerated), `CHANGELOG.md`

**Interfaces:**
- Produces (protocol): `TurnLine { limit: u32, running: Vec<String>, waiting: Vec<String> }` (bot ids; `waiting` in line order), `SetTurnLimit { limit: u32 }`; methods `"turns.line" => TurnsLine(Empty) -> turns::TurnLine`, `"turns.setLimit" => TurnsSetLimit(turns::SetTurnLimit) -> turns::TurnLine`; event `"turns.changed" => TurnsChanged(turns::TurnLine)`. TS zod mirrors with `limit: z.number().int().min(1).max(10)`.
- Produces (daemon): `turn_line::{DEFAULT_TURN_LIMIT: u32 = 3, MAX_TURN_LIMIT: u32 = 10, get_turn_limit(db: &Connection) -> Result<u32, RpcError>, set_turn_limit(db: &Connection, limit: u32) -> Result<(), RpcError>}` (settings table key `"turnLimit"`, out of range → `BadParams` "Choose between 1 and 10 agents"); `Runner::turn_line(&self) -> TurnLine`; `Runner::set_turn_limit(&self, limit: u32)`.

- [ ] **Step 1: Write the failing tests** in `tests/runner/turn_line.rs` with the existing runner harness (fake sessions), limit set to 2 unless stated:
  - `turns_beyond_the_limit_wait_in_line`: queue work for bots A, B, C, D → A and B running; `turn_line().waiting == [C, D]`; C's work item still `Queued`.
  - `a_freed_slot_goes_to_the_first_in_line`: A finishes → C starts (not A's second queued item, which joins the line after D).
  - `a_blocked_agent_does_not_hold_the_line`: C paused while waiting; A finishes → D starts; C stays waiting until unpaused.
  - `stop_and_delete_leave_the_line`: stop C (clears its queued work) and delete D → `waiting == []`.
  - `lowering_the_limit_stops_nothing`: 2 running, `set_turn_limit(1)` → both keep running; A finishes → nothing new starts until B finishes too.
  - `a_turn_the_cli_started_frees_its_slot`: a Text event on an idle bot counts in `running`; its TurnDone starts the head of the line.
  - `the_longest_idle_cli_unloads`: limit 1, five bots each finish a turn one after another → at most 2 sessions loaded; the first finished is the one closed.
  - `turns_changed_tells_clients`: a `turns.changed` event follows each start, finish and line join.
  - In `tests/settings.rs` (or the file that tests `settings.rs`): `the_turn_limit_defaults_to_3_and_stays_between_1_and_10`.
- [ ] **Step 2: Run** `cargo test -p daemon --test runner turn_line` → FAIL (missing `turn_line`).
- [ ] **Step 3: Implement.** Protocol types and methods; `turn_line.rs`. In `runner.rs`: `State` gains `line: VecDeque<String>` and `turn_limit: u32` (loaded with `get_turn_limit` when the runner becomes ready); `Live` gains `idle_since: Option<Instant>` (set when a turn ends, cleared when one starts). In `pump`, just before `state.busy = true`: count lives with `busy`; start only if `running < turn_limit` and (`line` is empty or its head is this bot); otherwise push the bot to the back of `line` if absent, emit `TurnsChanged`, return `Ok(())`. Remove the bot from `line` when it starts, has no queued item, or is forgotten. Add `fn drain_line(&mut self)`: while a slot is free, pump the head; a head that does not start (blocked, nothing queued) is removed or rotated behind so the loop moves on. Call `drain_line` in `finish_turn` before `self.pump(bot_id)`, after a CLI-started turn ends, and from `set_turn_limit`. Add `fn trim_loaded(&mut self)` after each finish: while lives with a session > `2 * turn_limit`, `close_session` the idle one with the oldest `idle_since`. Register `TurnsLine` / `TurnsSetLimit` handlers. Run `npm run protocol:manifest`; counts 135 → 137 methods, 27 → 28 events.
- [ ] **Step 4: Run** the Step 2 command and the settings test → PASS; then the whole runner test binary → PASS.
- [ ] **Step 5: CHANGELOG** "Agents take turns: at most 3 work at once (change it in Settings, Agents), and the rest wait in line, so an @everyone in a big team no longer starts every agent together." **Commit** `feat(daemon): turn limit and line for many agents`.

### Task 2: Desktop — limit setting, waiting text, @everyone confirm

**Files:**
- Modify: `desktop/src/model/state.rs` (`AppState.turn_line: Option<TurnLine>`), `desktop/src/model/store.rs` (load `TurnsLine` on connect, apply `TurnsChanged`), `desktop/src/model/labels.rs`, `desktop/src/ui/agents/cards.rs` (`state_pill`), `desktop/src/ui/chat/header.rs` (`state_pill`), `desktop/src/ui/settings/bots.rs`, `desktop/src/ui/rooms/composer.rs` (`send`), tests beside each (`ui/agents/tests.rs`, `ui/settings/bots.rs` tests, `ui/rooms/tests.rs`, labels tests), `CHANGELOG.md`

**Interfaces:**
- Consumes: Task 1 `TurnLine`, `method::TurnsLine`, `method::TurnsSetLimit`, `Event::TurnsChanged`.
- Produces: `labels::line_place(line: &TurnLine, bot_id: &str) -> Option<usize>` (1-based), `labels::waiting_label(place: usize) -> String`.

- [ ] **Step 1: Failing tests:**
  - labels: `waiting_label(1) == "Waiting for a turn (1st in line)"`, `(2) "2nd"`, `(3) "3rd"`, `(4) "4th"`, `(11) "11th"`, `(12) "12th"`, `(13) "13th"`, `(21) "21st"`, `(22) "22nd"`.
  - agents: `a_waiting_agent_says_its_place` — idle bot b2 second in `waiting` → `text("agents.b2.state") == "Waiting for a turn (2nd in line)"`; chat header `chat.b2.state` the same.
  - settings: `the_turn_limit_stepper_sets_it` — `settings.bots.turn_limit` shows 3; choosing 5 sends `turns.setLimit {limit:5}`.
  - rooms: `everyone_in_a_big_room_asks_first` — Everyone room with 12 members, text "@everyone hi", send → `dialog.confirm` text "Send", body contains "This wakes 12 agents. They take turns, 3 at a time."; nothing posted until confirm, then one `room.post`. `everyone_in_a_small_room_sends_at_once` — 10 members → posts without a dialog.
- [ ] **Step 2: Run** `cargo test -p desktop --lib waiting_label a_waiting_agent turn_limit_stepper everyone_in_a` → FAIL.
- [ ] **Step 3: Implement.** Waiting text shows only while the bot's state is `Idle` and it is in `waiting`. Stepper `Stepper::new("settings.bots.turn_limit", "Agents working at once", limit, 1, 10)` with description "The rest wait in line and start as each one finishes." in the existing Agents card. In `send`, when `find_mentions` reports @everyone and the room has more than 10 members, `open_confirm(window, cx, heading, body, "Send", false, …)` and post only on confirm (const `EVERYONE_ASKS_OVER: usize = 10`).
- [ ] **Step 4: Run** Step 2 → PASS; then `cargo test -p desktop --lib` → PASS.
- [ ] **Step 5: CHANGELOG** "An agent waiting for its turn says so, with its place in line. An @everyone that would wake more than 10 agents asks before sending." **Commit** `feat(desktop): turn limit, waiting place and @everyone check`.

### Task 3: Agent details — thinking level and Paseo origin

**Files:**
- Create: `daemon/migrations/18.sql`, `daemon/src/bot_details.rs`, `protocol/src/bot_details.rs`, `packages/protocol/src/botDetails.ts`, `daemon/tests/bot_details.rs`
- Modify: `daemon/src/db.rs` (MIGRATIONS 18 + doc), DB tests that pin 17 (`tests/db.rs`, `tests/db_fixture.rs` incl. `RUST_ONLY` and the `added` list), `daemon/src/bots.rs` (register handlers), `daemon/src/providers/mod.rs` (`StartOptions.effort: Option<Effort>`), `daemon/src/runner.rs` (`turn_create` fills it), `providers/claude.rs` (`claude_args`), `providers/codex.rs` (`codex_config`), `providers/acp.rs` (`set_model` follow-up), their tests (`tests/providers_acp.rs` and the files testing `claude_args` / `codex_config`), protocol wire + counts (137 → 139) + manifest, `daemon/src/paseo.rs` + `protocol` `PaseoProfile` (+ `mode`, `thinking` strings, `""` when absent) + `tests/paseo.rs`

**Interfaces:**
- Produces (protocol): `enum Effort { Low, Medium, High, Xhigh, Max }` (serde lowercase: `low|medium|high|xhigh|max`); `BotDetails { bot_id: String, effort: Option<Effort>, paseo_id: Option<String> }`; methods `"bots.details" => BotsDetails(Empty) -> Vec<bot_details::BotDetails>`, `"bots.setDetails" => BotsSetDetails(bot_details::BotDetails) -> Empty`; `PaseoProfile` gains `mode: String`, `thinking: String`.
- Produces (daemon): `bot_details::{all(db) -> Result<Vec<BotDetails>, RpcError>, of(db, bot_id: &str) -> Result<Option<BotDetails>, RpcError>, set(db, details: &BotDetails) -> Result<(), RpcError>}` (unknown bot → `NotFound`; both fields `None` deletes the row).
- Migration 18: `CREATE TABLE IF NOT EXISTS bot_details (bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE, effort TEXT, paseo_id TEXT);`

- [ ] **Step 1: Failing tests:**
  - `tests/bot_details.rs`: `details_are_kept_and_cleared` (set effort High + paseo id → `all` returns it; set both None → gone), `details_go_with_their_agent` (delete bot → row gone), `an_unknown_agent_is_refused`.
  - Claude: `claude_args_pass_the_thinking_level` — effort `Xhigh` → args contain `["--effort", "xhigh"]` right after the model pair; None → no `--effort`.
  - Codex: `codex_config_sets_the_reasoning_effort` — High → `config["model_reasoning_effort"] == "high"`; Max → `"xhigh"`; None → key absent.
  - ACP: `sets_the_thinking_level_when_offered` — `configOptions: [{id:"model"}, {id:"effort", category:"thought_level", options:[{value:"low"},{value:"high"}]}]`, effort High → a `session/set_config_option {configId:"effort", value:"high"}` after the model; `ignores_the_thinking_level_when_not_offered` — no such option → no request.
  - Paseo: `reads_paseo_profiles` extended: `mode == "auto"`, `thinking == "low"`; absent → `""`.
  - DB tests updated to version 18 with `bot_details` in the expected schema.
- [ ] **Step 2: Run** each test file → FAIL.
- [ ] **Step 3: Implement** per Interfaces. `turn_create` sets `options.effort` from `bot_details::of`. ACP picks the option whose `value` (case-insensitive) equals the effort word; none → nothing sent. `BotsSetDetails` then calls `runner.bot_changed(&id, false)` (applies from the next session). Regenerate manifest.
- [ ] **Step 4: Run** the touched test files, then the daemon suite through `/tmp/cw/only_known_pc.sh -p daemon --features provider-fixtures` in the background → no new failures beyond `/tmp/cw/known.txt` and the known Mac-only `without_the_variable_the_real_providers_are_used`.
- [ ] **Step 5: Commit** `feat: agent thinking level and Paseo origin` (CHANGELOG comes with Task 4, where it becomes visible).

### Task 4: Desktop — description and thinking level on agents

**Files:**
- Modify: `desktop/src/model/state.rs` (`bot_details: Vec<BotDetails>`, `bot_descriptions: Vec<BotDescription>` unless already held — reuse if present), `model/store.rs` (load both on connect; reload after the desktop sets them), `model/bot_form.rs` (`BotForm.description: String`, `BotForm.effort: Option<Effort>`, filled in `form_from_bot` from the store), `ui/bots/form.rs` (fields), `ui/bots/new.rs` and `ui/bots/settings.rs` (save), `ui/agents/cards.rs` (description line), tests in `ui/bots/` and `ui/agents/tests.rs`, `CHANGELOG.md`

**Interfaces:**
- Consumes: Task 3 `BotDetails`, `Effort`, `method::BotsDetails`, `method::BotsSetDetails`; existing `method::BotsDescriptions`, `method::BotsSetDescription`.
- Produces: `labels::effort_label(effort: Option<Effort>) -> &'static str` ("Default", "Low", "Medium", "High", "Extra high", "Max"); `labels::efforts_for(provider: Provider) -> &'static [Effort]`; `labels::clamp_effort(effort: Option<Effort>, provider: Provider) -> Option<Effort>` (highest offered at or below it; none offered → None).

- [ ] **Step 1: Failing tests:**
  - `new_agent_saves_description_and_thinking` — fill `bot_form.description` "Reviews pull requests", choose `bot_form.effort` High, save → `bots.create`, then `bots.setDescription {botId, text}` and `bots.setDetails {botId, effort:"high", paseoId:null}`.
  - `editing_keeps_the_paseo_origin` — bot with details `{effort:"low", paseoId:"p1"}`, change thinking to Max, save → `bots.setDetails {effort:"max", paseoId:"p1"}`.
  - `thinking_follows_the_provider` — `efforts_for(Codex)` has no Max; `efforts_for(OpenCode)` is empty and an OpenCode agent's form has no `bot_form.effort`; `clamp_effort(Some(Max), Codex) == Some(Xhigh)`; switching an agent from Claude (Max) to Codex shows Extra high chosen.
  - `a_card_shows_its_description` — `text("agents.b1.description") == "Reviews pull requests"`; no description → no node.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement.** Description: one-line `TextInput` `bot_form.description`, placeholder "What this agent is for", under the name, max 120 characters. Thinking: a `rows::row` titled "Thinking" with `RadioGroup` `bot_form.effort` (Segmented) of the six choices. Saves send only what changed, after the create/update succeeds.
- [ ] **Step 4: Run** Step 2 → PASS; `cargo test -p desktop --lib` → PASS.
- [ ] **Step 5: CHANGELOG** "Agents have a description, shown on their card, and a thinking level (Default to Max) that Claude Code, Codex and, where offered, Antigravity and OpenCode use." **Commit** `feat(desktop): agent description and thinking level`.

### Task 5: Import all on the Agents tab

**Files:**
- Create: `desktop/src/ui/agents/import_all.rs`
- Modify: `ui/agents/mod.rs` (header button, `pub mod import_all;`), `ui/settings/import_agents.rs` (make `unique_name` `pub(crate)`), `ui/settings/import_paseo.rs` (export `family`, `role`, `tjommie_provider` as `pub(crate)` if not already), `ui/agents/tests.rs`, `CHANGELOG.md`

**Interfaces:**
- Consumes: Task 3 `PaseoProfile.mode/thinking`, `BotDetails`; Task 4 store fields; `import_agents::{unique_name, create_all-like sequencing}`.
- Produces (pure, unit-tested):
  - `account_for<'a>(profile: &PaseoProfile, accounts: &'a [AccountInfo]) -> Option<&'a AccountInfo>`
  - `description_of(notes: &str) -> String` — first sentence of the first line containing a lowercase letter, at most 120 characters.
  - `effort_of(thinking: &str, provider: Provider) -> Option<Effort>` (parsed, then `clamp_effort`); `autonomy_of(mode: &str) -> Autonomy`.
  - `plan_import(profiles: &[PaseoProfile], accounts: &[AccountInfo], bots: &[Bot], details: &[BotDetails], models: &HashMap<Provider, Vec<ModelInfo>>) -> ImportPlan`
  - `struct ImportPlan { steps: Vec<ImportStep>, skipped: usize }`; `enum ImportStep { Create { account_id: String, input: BotInput, description: String, details: BotDetails }, Update { bot_id: String, patch: BotPatch, description: String, details: BotDetails } }` (`details.bot_id` empty for Create, filled after creating).

- [ ] **Step 1: Failing tests** (unit, in `import_all.rs`):
  - `kuumba_and_shelftech_go_to_their_accounts` — accounts "Claude Kuumba" (default) and "Claude Shelftech"; Kuumba profile → Kuumba account; ShelfTech `claude-shelftech` → Shelftech; a "General" Claude profile → default Claude.
  - `profiles_without_an_account_are_counted` — a codex profile with no Codex account → `skipped == 1`, no step.
  - `an_imported_agent_matches_by_its_paseo_id` — bot with details `paseoId == profile.id` → `Update` for that bot.
  - `an_earlier_import_is_adopted_by_its_instructions` — bot on the target account, no paseo id, instructions == notes (trimmed) → `Update` with `details.paseo_id == Some(profile.id)`.
  - `importing_twice_updates_instead_of_copying` — apply plan 1's creates to the fixture, plan again → only `Update` steps.
  - `mode_thinking_and_description_carry_over` — mode "plan" → `Autonomy::Ask`, "auto" → `Folder`; thinking "xhigh" → `Xhigh`, "default" → None; notes "KUUMBA ONLY\n\nCOMPLETION REVIEWER\nMandatory final check on finished work. Runs after…" → description "Mandatory final check on finished work."
  - View test `import_all_previews_then_imports` — Agents tab, click `agents.import_all` → `import_all.account.a1` reads "Claude Kuumba: 2 agents — 1 new, 1 updated"; `import_all.skipped` "1 profile has no matching account. Add one in Settings, Accounts."; click `import_all.go` ("Import 3 agents") → calls in order `bots.create`, `bots.setDescription`, `bots.setDetails`, then `bots.update`, `bots.setDescription`, `bots.setDetails`; dialog closes.
- [ ] **Step 2: Run** `cargo test -p desktop --lib import_all` → FAIL.
- [ ] **Step 3: Implement** per Interfaces. Creates: name `unique_name(role(&profile.name), &account.label, &taken)` (taken grows as names are made); model kept when the account's provider lists it, else its default (`copy_input` rule); autonomy from `autonomy_of`. Updates patch instructions, model and autonomy, never the name. The dialog fetches `PaseoProfiles` and each needed provider's `ModelsList`, shows the preview, runs steps one by one with `import_all.progress` "Importing N of M…", stops at the first refusal and shows it in `import_all.problem` (running it again is safe: plans are idempotent). Header: `Pill::new("agents.import_all", "Import all")` (small) beside New agent; on Kiln a matching `IconButton` with icon "download".
- [ ] **Step 4: Run** Step 2 → PASS; `cargo test -p desktop --lib` → PASS.
- [ ] **Step 5: CHANGELOG** "Import all, on the Agents tab, copies every Paseo agent onto its matching account (Kuumba and ShelfTech to the Claude accounts named for them) with its rules, model, thinking level and a description, after showing what it will do. Importing again updates those agents instead of copying them." **Commit** `feat(desktop): Import all from Paseo`.

### Task 6: Remove duplicates on the Agents tab

**Files:**
- Create: `desktop/src/ui/agents/duplicates.rs`
- Modify: `ui/agents/mod.rs` (header button, module), `ui/agents/tests.rs`, `CHANGELOG.md`

**Interfaces:**
- Produces: `duplicates(bots: &[Bot]) -> Vec<Vec<&Bot>>` — groups of 2+, each sorted by `created_at` (oldest first = kept), key (effective account id, provider, model, trimmed instructions), empty instructions never grouped.

- [ ] **Step 1: Failing tests:**
  - unit: `same_account_model_and_rules_are_duplicates`, `another_account_or_model_is_not`, `empty_instructions_are_never_duplicates`, `the_oldest_is_kept`.
  - view: `remove_duplicates_lists_then_deletes` — two groups (3 and 2 bots) → `duplicates.group.<keptId>` headings read "Keeping <name>"; toggles `duplicates.bot.<id>` ticked for the 3 extras; note `duplicates.note` "Their chats are deleted with them."; untick one, click `duplicates.go` ("Remove 2 agents") → two `bots.delete`, closes. `no_duplicates_says_so` → `duplicates.none` "No duplicate agents."
- [ ] **Step 2: Run** `cargo test -p desktop --lib duplicates` → FAIL.
- [ ] **Step 3: Implement.** Header `Pill::new("agents.duplicates", "Remove duplicates")` (small; Kiln `IconButton` icon "copy"). Deletes run one by one; a refusal stops and shows in `duplicates.problem`.
- [ ] **Step 4: Run** Step 2 → PASS; `cargo test -p desktop --lib` → PASS.
- [ ] **Step 5: CHANGELOG** "Remove duplicates, on the Agents tab, finds agents with the same account, model and instructions, keeps the oldest of each and removes the ones you leave ticked." **Commit** `feat(desktop): remove duplicate agents`.

### Task 7: Verify, install, review

- [ ] fmt; clippy `--workspace --all-targets --features daemon/provider-fixtures -D warnings`; desktop suite; daemon suite (background, known list); protocol cargo tests; `npm run typecheck`; protocol vitest.
- [ ] Release build, bundle as `/tmp/cw/app24`, `codesign --verify --deep --strict`, quit, install to `~/Applications/Tjommie RS.app`, open, check start times.
- [ ] GPT code review (codex gpt-6.1-sol, Code Quality Reviewer notes), fixes RED → GREEN; then the Kuumba Completion Reviewer; report. The person then presses Import all themselves.
