# Linear per Project Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Read-only Linear per project: Linear accounts in Settings, a Linear row on a project's Setup card, watched tickets in every project agent's brief and two read-only agent tools.

**Architecture:** The daemon owns Linear: keys in Keychain / Credential Manager, a `LinearApi` trait (real GraphQL over reqwest; faked in tests), side tables for accounts and project links (migration 19), an in-memory ticket cache refreshed every 5 minutes. The brief reads the cache; the tools read the cache or fetch one ticket live, checked against the project's team.

**Tech Stack:** Rust daemon/desktop/protocol, zod protocol, SQLite, reqwest (native-tls), Linear GraphQL `https://api.linear.app/graphql`.

**Spec:** `docs/superpowers/specs/2026-12-07-linear-per-project-design.md`

## Global Constraints

- Read only: no Linear mutation is ever sent.
- The key: sent once in `linear.addAccount` (as `ApiKey`), stored under `Tjommie/{short}/linear/{sha256(id)}`, never returned, logged or put in any tool output (a tool answer containing the key is refused).
- Watched: team issues whose state type is not `completed`/`canceled`, in any chosen Linear project and with any chosen label (no choice = no narrowing), most recently updated first. Refresh every 5 minutes and right after a link changes.
- Brief: "Linear tickets (TEAMKEY):" then at most 20 lines `- KEY-12 [Status] Title — Assignee` (no assignee: `— unassigned`), then "and N more" when there are more, then "Read one in full with the linear_ticket tool." Own cap 1500 characters, beside the existing brief's.
- Strict wire; never `any`; CHANGELOG line per visible change; one suite at a time with `CARGO_BUILD_JOBS=6`, target `/Users/clyde/Projects/coding/tjommie-mac-standalone/tjommie-rs/target`, `MACOSX_DEPLOYMENT_TARGET=15.0`, daemon tests `TMPDIR=/private/tmp/cwt/`; tests never use the network.

## Review Focus

1. A key Linear refuses (401/403) is never stored, and a stored key Linear later refuses shows on the Setup card as "Linear refused this account's key. Add it again in Settings, Accounts." (Task 3 `a_refused_key_is_not_kept`, `a_later_refusal_is_said_on_the_project`).
2. `linear_ticket` for an identifier of another team answers "That ticket isn't in this project's Linear team." without its contents (Task 4 `a_ticket_of_another_team_is_refused`).
3. Removing a Linear account disconnects the projects that used it and deletes its key (Task 3 `removing_an_account_disconnects_its_projects`).
4. An agent not in a linked project gets "This project has no Linear connection." from both tools (Task 4 `tools_say_when_there_is_no_link`).
5. Linear unreachable keeps the last tickets read and says why on the card; the brief keeps working (Task 3 `a_failed_refresh_keeps_the_last_tickets`).

---

### Task 1: Protocol, storage and key target

**Files:**
- Create: `tjommie-rs/crates/protocol/src/linear.rs`, `packages/protocol/src/linear.ts`, `tjommie-rs/crates/daemon/migrations/19.sql`, `tjommie-rs/crates/daemon/src/linear_store.rs`, `tjommie-rs/crates/daemon/tests/linear_store.rs`
- Modify: protocol `lib.rs`, `wire.rs` (+7 methods: 139 → 146; counts in `protocol/tests/contract.rs`, `scripts/protocol-manifest.test.ts`), `packages/protocol/src/wire.ts`, manifest; daemon `lib.rs`, `db.rs` (19), `win/cred.rs` (`linear_target`), DB tests pinning 18 (`tests/db.rs`, `tests/db_fixture.rs` incl. `RUST_ONLY` and the `added` list)

**Interfaces:**
- Produces (protocol `linear`): `LinearAccount { id, name, email }`, `AddLinearAccount { key: accounts::ApiKey }`, `LinearAccountId { account_id }`, `LinearTeam { id, key, name }`, `LinearChoice { id, name }`, `LinearTeamParams { account_id, team_id }`, `LinearTeamFilters { projects: Vec<LinearChoice>, labels: Vec<LinearChoice> }`, `ProjectLinearLink { account_id, team_id, project_ids: Vec<String>, label_ids: Vec<String> }`, `ProjectLinear { project_id, link: ProjectLinearLink, team_key, team_name, watching: u32, read_at: Option<String>, problem: Option<String> }`, `ProjectLinearState { linear: Option<ProjectLinear> }`, `SetProjectLinear { project_id, link: Option<ProjectLinearLink> }`.
- Methods: `"linear.accounts"(Empty) -> Vec<LinearAccount>`, `"linear.addAccount"(AddLinearAccount) -> LinearAccount`, `"linear.removeAccount"(Id) -> Empty`, `"linear.teams"(LinearAccountId) -> Vec<LinearTeam>`, `"linear.teamFilters"(LinearTeamParams) -> LinearTeamFilters`, `"projects.linear"(ProjectId) -> ProjectLinearState`, `"projects.setLinear"(SetProjectLinear) -> ProjectLinearState`.
- Migration 19: `linear_accounts (id TEXT PRIMARY KEY, name TEXT NOT NULL, email TEXT NOT NULL, created_at TEXT NOT NULL)`; `project_linear (project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE, account_id TEXT NOT NULL REFERENCES linear_accounts(id) ON DELETE CASCADE, team_id TEXT NOT NULL, team_key TEXT NOT NULL, team_name TEXT NOT NULL, project_ids TEXT NOT NULL, label_ids TEXT NOT NULL)` (JSON arrays).
- Produces (daemon `linear_store`): `accounts(db) -> Result<Vec<LinearAccount>, RpcError>`, `insert_account(db, &LinearAccount) -> Result<(), RpcError>` (same id again → `BadParams` "That Linear account is already added."), `delete_account(db, id) -> Result<(), RpcError>`, `link_of(db, project_id) -> Result<Option<StoredLink>, RpcError>`, `set_link(db, project_id, Option<&StoredLink>) -> Result<(), RpcError>`, `links(db) -> Result<Vec<StoredLink>, RpcError>`; `StoredLink { project_id, link: ProjectLinearLink, team_key, team_name }`. `cred::linear_target(&Namespace, id) -> String`.

- [ ] **Step 1: Failing tests** (`tests/linear_store.rs`): `accounts_are_kept_listed_and_refused_twice`, `a_link_is_kept_and_cleared`, `removing_an_account_drops_its_links` (cascade), `deleting_a_project_drops_its_link`; contract `linear_shapes_validate`; DB tests at 19 with both tables.
- [ ] **Step 2: Run** `cargo test -p daemon --test linear_store` → FAIL (no module).
- [ ] **Step 3: Implement** per Interfaces; regenerate the manifest.
- [ ] **Step 4: Run** the store, db, db_fixture and protocol tests → PASS.
- [ ] **Step 5: Commit** `feat: Linear accounts and project links (storage, protocol)`.

### Task 2: The Linear API client

**Files:**
- Create: `tjommie-rs/crates/daemon/src/linear_api.rs`, `tjommie-rs/crates/daemon/tests/linear_api.rs`

**Interfaces:**
- Produces: `Ticket { identifier, title, state, assignee: Option<String>, updated_at, url }`; `TicketDetail { ticket: Ticket, team_id, description, labels: Vec<String>, comments: Vec<Comment> }`; `Comment { author, created_at, body }`; `LinearError { Refused, Unreachable(String), Failed(String) }` with `message()` ("Linear refused this account's key. Add it again in Settings, Accounts." / "Linear couldn't be reached: …" / "Linear said: …").
- `trait LinearApi: Send + Sync { fn viewer(&self, key) -> BoxFuture<Result<LinearAccount, LinearError>>; fn teams(&self, key) -> …Vec<LinearTeam>; fn filters(&self, key, team_id) -> …LinearTeamFilters; fn tickets(&self, key, &ProjectLinearLink) -> …Vec<Ticket>; fn ticket(&self, key, identifier) -> …Option<TicketDetail> }`.
- `HttpsLinear` implements it: POST `https://api.linear.app/graphql`, headers `Authorization: <key>`, `Content-Type: application/json`, no redirects, https only, 20 s timeout, body ≤ 1 MiB; 401/403 → `Refused`; GraphQL `errors` → `Failed(first message)`.
- Pure, tested: `tickets_query(&ProjectLinearLink) -> Value` (variables `filter`: `team.id.eq`, `state.type.nin ["completed","canceled"]`, `project.id.in` only when chosen, `labels.some.id.in` only when chosen), `parse_viewer/parse_teams/parse_filters/parse_tickets/parse_ticket(&Value) -> Result<…, LinearError>`.

- [ ] **Step 1: Failing tests** with invented JSON: `the_tickets_query_narrows_only_when_asked`, `parses_viewer_teams_and_filters`, `parses_tickets_newest_first`, `parses_a_ticket_with_comments`, `graphql_errors_and_refusals_say_why`.
- [ ] **Step 2: Run** `cargo test -p daemon --test linear_api` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(daemon): Linear GraphQL client`.

### Task 3: The Linear service (accounts, links, refresh)

**Files:**
- Create: `tjommie-rs/crates/daemon/src/linear.rs`, `tjommie-rs/crates/daemon/tests/linear.rs`
- Modify: `daemon/src/startup.rs` (build `Linear` with `HttpsLinear` and the credential namespace, register handlers, spawn the 5-minute refresh), `lib.rs`, `CHANGELOG.md`

**Interfaces:**
- Consumes: Task 1 store/protocol, Task 2 `LinearApi`.
- Produces: `Linear::new(db: Db, api: Arc<dyn LinearApi>, keys: Arc<dyn LinearKeys>) -> Arc<Linear>`; `trait LinearKeys: Send + Sync { read(id) -> io::Result<Option<String>>; write(id, key) -> io::Result<()>; delete(id) -> io::Result<()> }` (real: `cred` with `linear_target`); `Linear::refresh(&self, project_id) -> BoxFuture<()>`, `Linear::refresh_all(&self) -> BoxFuture<()>`; `Linear::watched(&self, project_id) -> Option<Watched>` (sync, cache) with `Watched { team_key, tickets: Vec<Ticket>, read_at: Option<String>, problem: Option<String> }`; `Linear::ticket(&self, project_id, identifier) -> BoxFuture<Result<TicketDetail, String>>`; `register(handlers, Arc<Linear>) -> Handlers`.
- `addAccount`: `api.viewer(key)` first; refused → `BadParams` with the message, nothing stored; then key, then row. `removeAccount`: key deleted, row deleted (links cascade), caches of its projects dropped. `setLinear`: checks the account exists and the team is among `api.teams`, keeps team key/name, refreshes that project, answers the state. `projects.linear`: link + cache (`watching` = cached count).

- [ ] **Step 1: Failing tests** (FakeLinear + in-memory keys): `adding_checks_the_key_with_linear_first`, `a_refused_key_is_not_kept`, `removing_an_account_disconnects_its_projects`, `a_link_reads_its_tickets_at_once`, `a_failed_refresh_keeps_the_last_tickets`, `a_later_refusal_is_said_on_the_project`, `no_answer_ever_carries_the_key`.
- [ ] **Step 2: Run** `cargo test -p daemon --test linear` → FAIL.
- [ ] **Step 3: Implement**; wire into startup.
- [ ] **Step 4: Run** → PASS; then the daemon suite in the background (known list + the pre-existing Mac-only test only).
- [ ] **Step 5: Commit** `feat(daemon): Linear per project — accounts, links, watched tickets`.

### Task 4: Agents see the tickets

**Files:**
- Modify: `daemon/src/project_chat.rs` (`brief` gets the tickets block), `daemon/src/m5.rs` (pass `Arc<Linear>` to the turn-note hook), `daemon/src/startup.rs` (tools), `daemon/src/linear.rs` (`tools(cell) -> Vec<McpTool>`, `ticket_lines(&Watched) -> String`), tests `tests/linear.rs` and the project_chat brief tests, `CHANGELOG.md`

**Interfaces:**
- Produces: `linear::brief_block(watched: &Watched) -> String` (Global Constraints format); tools `linear_tickets` (no input; every watched ticket, one line each, or "No open tickets in KEY.") and `linear_ticket` (input `{ "identifier": string }`; title, status, assignee, labels, URL, description, then comments "author (date): body"), both answering "This project has no Linear connection." for an agent outside a linked project.

- [ ] **Step 1: Failing tests:** `the_brief_lists_up_to_20_tickets`, `tools_say_when_there_is_no_link`, `linear_tickets_lists_every_watched_ticket`, `linear_ticket_reads_one_in_full`, `a_ticket_of_another_team_is_refused`.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS; runner and project-chat tests still pass.
- [ ] **Step 5: CHANGELOG** "Projects can watch a Linear team's open tickets (optionally only some Linear projects or labels). Every agent in the project sees them in its brief and can read any of them in full, read only, without its own Linear link." **Commit** `feat(daemon): project agents read Linear tickets`.

### Task 5: Desktop — Linear accounts in Settings

**Files:**
- Create: `tjommie-rs/crates/desktop/src/ui/settings/linear.rs`
- Modify: `ui/settings/mod.rs`, `ui/settings/accounts.rs` (`section()` renders the Linear group after the providers), tests in `linear.rs`, `CHANGELOG.md`

**Interfaces:**
- Ids: region `settings.linear`; heading "Linear"; note `settings.linear.note` "Linear accounts let a project's agents read its tickets. Tjommie uses the key to read only and never gives it to agents."; rows `settings.linear.{id}` "Name · email" with `settings.linear.{id}.remove` (confirm "Remove this Linear account? Projects using it stop watching their tickets."); `settings.linear.none` "No Linear accounts yet."; `settings.linear.add` → dialog: masked `linear_form.key` (show/hide `linear_form.show_key`), help "Make a personal API key in Linear: Settings, Account, Security & access.", `linear_form.save` / `linear_form.cancel`, problem `linear_form.problem`. An older daemon (`UnknownMethod`) shows `settings.linear.unsupported` "Update Tjommie on that PC to use Linear."

- [ ] **Step 1: Failing tests:** `lists_linear_accounts_and_says_none`, `adding_sends_the_key_once_and_clears_the_field`, `a_refused_key_says_why_and_keeps_the_dialog`, `removing_asks_first`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS; desktop suite → PASS.
- [ ] **Step 5: CHANGELOG** "Settings, Accounts has a Linear section: add a Linear account with a personal API key (Tjommie checks it with Linear first), and remove it." **Commit** `feat(desktop): Linear accounts in Settings`.

### Task 6: Desktop — the project's Linear row

**Files:**
- Create: `tjommie-rs/crates/desktop/src/ui/projects/linear.rs`
- Modify: `ui/projects/mod.rs` (mount beside the Setup card), `ui/projects/mod.rs` tests or `linear.rs` tests, `CHANGELOG.md`

**Interfaces:**
- Ids: card `project_linear`; state `project_linear.state` ("Watching 12 open tickets in SHE · read 3 min ago", or the problem, or "Not connected."); `project_linear.connect` → dialog: `project_linear.account` picker (none: `project_linear.no_account` "Add a Linear account in Settings, Accounts first."), `project_linear.team` picker (after an account), toggles `project_linear.project.{id}` and `project_linear.label.{id}`, `project_linear.save`, `project_linear.cancel`, `project_linear.problem`; `project_linear.change` (opens the dialog filled in) and `project_linear.off` (confirm "Stop watching Linear for this project?").

- [ ] **Step 1: Failing tests:** `an_unlinked_project_offers_connect`, `connecting_picks_account_team_and_filters`, `a_linked_project_says_what_it_watches`, `disconnect_asks_first`, `no_linear_account_points_to_settings`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS; desktop suite → PASS.
- [ ] **Step 5: CHANGELOG** "A project's page has a Linear card: connect a Linear account and team, optionally narrow to Linear projects or labels, change or disconnect it, and see how many open tickets it watches." **Commit** `feat(desktop): connect a project to Linear`.

### Task 7: Verify, install, review

- [ ] fmt; workspace clippy (`--features daemon/provider-fixtures`); desktop suite; daemon suite (background); protocol; typecheck; vitest.
- [ ] Release build, bundle `/tmp/cw/app25`, verify, install, open, check start times.
- [ ] GPT whole-branch review (codex gpt-6.1-sol, Code Quality Reviewer notes), fixes RED → GREEN; Kuumba Completion Reviewer; report.
