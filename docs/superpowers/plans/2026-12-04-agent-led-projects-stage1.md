# Agent-led projects, stage 1 — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A project can hold several repositories (each task works in one, with that repository's own branches and checks), has a list of allowed subscription accounts with a swap action, and new projects are made through four setup steps that require exactly one lead.

**Architecture:** All new data lives in side tables (migration 14) behind new methods, never as new fields on the strict `Project`/`ProjectTask` wire objects, so older apps keep working. A task's flows load an *overlaid* project: a copy whose `repository_id`, `base_ref`, `target_ref` and `checks` are the task's repository's, so the existing worktree, review, check and integration code runs unchanged. The desktop app (GPUI, Mac and Windows) gets a guided New-project dialog and a Setup card on the team page.

**Tech Stack:** Rust (daemon, protocol, GPUI desktop), SQLite migrations, zod protocol manifest (`packages/protocol`), vitest for the manifest.

**Spec:** `docs/superpowers/specs/2026-12-04-agent-led-projects-design.md` (sections 1–3 and the six "Calls made after the builder check").

## Global Constraints

- Work in `/Users/clyde/Projects/coding/tjommie-gh-projects` (branch `mac/gh-projects`). Do not commit or push without the owner's say-so; the "Commit" steps below are checkpoints to run only once the owner authorizes commits, otherwise skip them.
- Run cargo from inside `tjommie-rs` with `MACOSX_DEPLOYMENT_TARGET=15.0 CARGO_BUILD_JOBS=6`.
- No new event names, and no new values in enums that are sent to clients. No new fields on `Project`, `ProjectInput`, `ProjectTask`, `TaskInput`.
- Never use `any` in TypeScript. Every user-visible change adds a plain-English line under `## Unreleased` in `CHANGELOG.md`.
- A project has at most 10 repositories (main + 9 extra). Extra repositories are distinct, registered, and never the main one.
- "Needs a lead" applies only to projects created by `projects.createGuided` (`lead_required = 1`); old projects and projects other apps create are unaffected.
- An empty allowed-accounts list means "any account" (today's behaviour).
- Desktop UI only; the TypeScript UI and phone app don't change (their schemas gain the methods so the contract stays whole).
- Every GPUI handler is wrapped in `guarded`/`guarded_async` (`tools/check-guarded.ps1`).

## Review Focus

1. **Old projects** with no setup rows must behave exactly as before: the overlay is a no-op, start needs no lead, setup reads as empty. (Task 3 test `an_old_project_reads_and_starts_as_before`.)
2. **Removing an extra repository that a task still uses** must be refused, not leave tasks pointing at nothing. (Task 1 test `refuses_to_drop_a_repository_a_task_uses`.)
3. **An allowed account that was deleted** must not block reading the setup or crash; it is dropped from the list on read. (Task 1 test `drops_deleted_accounts_on_read`.)
4. **A lead chosen in the setup steps who already belongs to another active project** must fail with the existing "This agent already belongs to another active project." and create nothing (no project row, no setup rows). (Task 4 test `guided_create_is_all_or_nothing`.)
5. **Editing a guided project so it has zero or two leads** must be refused. (Task 4 test `a_guided_project_keeps_exactly_one_lead`.)

---

### Task 1: Side tables and the setup store

**Files:**
- Create: `tjommie-rs/crates/daemon/migrations/14.sql`
- Create: `tjommie-rs/crates/daemon/src/project_setup.rs`
- Modify: `tjommie-rs/crates/daemon/src/db.rs` (`MIGRATIONS: [&str; 14]`, include `14.sql`), `src/lib.rs` (`pub mod project_setup;`)
- Modify: `tjommie-rs/crates/daemon/tests/db.rs`, `tests/db_fixture.rs` (expected `user_version` 13 → 14, as CoWork's migration did for 12 → 13)
- Test: `tjommie-rs/crates/daemon/tests/project_setup.rs`

**Interfaces:**
- Produces (Rust, `daemon::project_setup`), using the protocol types from Task 2:
  - `pub fn get(db: &Connection, project: &Project) -> Result<ProjectSetup, RpcError>`
  - `pub fn set(db: &Connection, projects: &Projects, project: &Project, input: &ProjectSetupInput) -> Result<ProjectSetup, RpcError>`
  - `pub fn mark_guided(db: &Connection, project_id: &str) -> Result<(), RpcError>` (sets `lead_required = 1`)
  - `pub fn task_repository(db: &Connection, task_id: &str) -> Result<Option<String>, RpcError>`
  - `pub fn set_task_repository(db: &Connection, project: &Project, task: &ProjectTask, repository_id: Option<&str>) -> Result<(), RpcError>`
  - `pub fn overlay(db: &Connection, project: Project, task_id: &str) -> Result<Project, RpcError>`: returns `project` unchanged when the task has no repository or it is the main one; otherwise a copy with `input.repository_id`, `input.base_ref`, `input.target_ref`, `input.checks` replaced by that repository's settings.

- [ ] **Step 1: Migration 14**

```sql
CREATE TABLE project_extra_repositories (project_id TEXT NOT NULL REFERENCES projects(id), repository_id TEXT NOT NULL REFERENCES project_repositories(id), position INTEGER NOT NULL, base_ref TEXT NOT NULL, target_ref TEXT NOT NULL, checks TEXT NOT NULL CHECK(json_valid(checks)), PRIMARY KEY(project_id, repository_id));
CREATE TABLE project_accounts (project_id TEXT NOT NULL REFERENCES projects(id), account_id TEXT NOT NULL, position INTEGER NOT NULL, PRIMARY KEY(project_id, account_id));
CREATE TABLE project_flags (project_id TEXT PRIMARY KEY REFERENCES projects(id), lead_required INTEGER NOT NULL DEFAULT 0 CHECK(lead_required IN (0,1)), lead_may_create INTEGER NOT NULL DEFAULT 0 CHECK(lead_may_create IN (0,1)));
CREATE TABLE task_repositories (task_id TEXT PRIMARY KEY REFERENCES project_tasks(id), repository_id TEXT NOT NULL REFERENCES project_repositories(id));
```

- [ ] **Step 2: Write the failing tests** in `tests/project_setup.rs`, on the `project_support` fixture (`Fixture`, which seeds a git repo and a project):
  - `reads_an_empty_setup_for_an_old_project`: `get` → `repositories == []`, `account_ids == []`, `lead_required == false`, `lead_may_create == false`.
  - `saves_extra_repositories_in_order_with_their_own_refs_and_checks`: register a second git repo (fixture's `git` helper, branch `trunk`); `set` with it (`base_ref: "refs/heads/trunk"`, `target_ref: "refs/heads/trunk"`, one check) → `get` returns it with those values.
  - `refuses_bad_repositories`: the main repo as an extra; a duplicate; an unregistered id; 10 extras; a ref that doesn't resolve; duplicate check ids → each `Err` with `ErrorCode::BadParams` and nothing saved.
  - `refuses_to_drop_a_repository_a_task_uses` (Review Focus 2): set task repository to the extra, then `set` without it → `Err(BadParams)`, message `"A task still works in <name>. Move or delete the task first."`.
  - `drops_deleted_accounts_on_read` (Review Focus 3): `set` with two real account ids, delete one from `accounts`, `get` → only the other.
  - `overlays_a_tasks_repository`: task in the extra → `overlay` gives the extra's id, refs and checks; task with none or the main → unchanged.

- [ ] **Step 3: Run** `cargo test -p daemon --test project_setup` → FAIL (module missing).
- [ ] **Step 4: Implement `project_setup.rs`.** Validation reuses `Projects::repository` and `worktrees.resolve_ref` per extra; accounts must exist in the accounts table; write inside `crate::projects::transaction`. `set` replaces the extra list and account list wholesale and upserts `lead_may_create` (never touches `lead_required`).
- [ ] **Step 5: Run** the new tests and `cargo test -p daemon --test db --test db_fixture` → PASS.
- [ ] **Step 6: Commit** (only if authorized): `feat(daemon): project setup side tables`.

### Task 2: Protocol types and methods

**Files:**
- Create: `packages/protocol/src/projectSetup.ts`, `tjommie-rs/crates/protocol/src/project_setup.rs`
- Modify: `packages/protocol/src/wire.ts`, `tjommie-rs/crates/protocol/src/{lib.rs,wire.rs}`, `tjommie-rs/crates/protocol/tests/contract.rs` (methods 119 → 124), `scripts/protocol-manifest.test.ts` (119 → 124), regenerate `tjommie-rs/protocol/manifest.json` with `npm run protocol:manifest`

**Interfaces:**
- Produces (Rust names; TS mirrors them camelCase, `z.strictObject`):
  - `ProjectRepositorySettings { repository_id: String, base_ref: String, target_ref: String, checks: Vec<ProjectCheck> }`
  - `ProjectSetup { project_id: String, repositories: Vec<ProjectRepositorySettings>, account_ids: Vec<String>, lead_required: bool, lead_may_create: bool }`
  - `ProjectSetupInput { project_id: String, repositories: Vec<ProjectRepositorySettings>, account_ids: Vec<String>, lead_may_create: bool }`
  - `GuidedProject { input: ProjectInput, repositories: Vec<ProjectRepositorySettings>, account_ids: Vec<String>, lead_may_create: bool }`
  - `TaskRepository { task_id: String, repository_id: Option<String> }`
  - Methods: `"projects.setup" => ProjectsSetup(projects::ProjectId) -> ProjectSetup`, `"projects.setSetup" => ProjectsSetSetup(ProjectSetupInput) -> ProjectSetup`, `"projects.createGuided" => ProjectsCreateGuided(GuidedProject) -> projects::Project`, `"tasks.repository" => TasksRepository(Id) -> TaskRepository`, `"tasks.setRepository" => TasksSetRepository(TaskRepository) -> TaskRepository`.
  - Limits in the zod schemas: `repositories` max 9, `accountIds` max 20, ids as the existing `Id`.

- [ ] **Step 1:** Update the two count assertions (124); run `cargo test -p protocol --test contract` and `npx vitest run scripts/protocol-manifest.test.ts` → FAIL.
- [ ] **Step 2:** Add the TS module and Rust module, register both, regenerate the manifest.
- [ ] **Step 3:** Run both → PASS; `npm run -s typecheck` → OK.
- [ ] **Step 4: Commit** (only if authorized): `feat(protocol): project setup methods`.

### Task 3: Tasks use their repository

**Files:**
- Modify: `tjommie-rs/crates/daemon/src/projects.rs` (add `get_for_task`, `active_for_task`), `src/tasks.rs`, `src/task_integration.rs`, `src/project_handlers.rs` (register the five methods; `projects.createGuided` calls Task 4's function)
- Test: `tjommie-rs/crates/daemon/tests/project_setup.rs` (more tests), existing `tests/tasks.rs`, `tests/task_integration.rs`, `tests/task_continuation.rs` must still pass

**Interfaces:**
- Consumes: `project_setup::overlay` (Task 1).
- Produces: `Projects::get_for_task(&self, db: &Connection, task: &ProjectTask) -> Result<Project, RpcError>` and `Projects::active_for_task(...)` (same, but refuses archived as `active` does).

- [ ] **Step 1: Write the failing tests:**
  - `a_task_in_another_repository_starts_there`: project with an extra repo on branch `trunk`; task set to it; `tasks.start` → the attempt's worktree is a worktree of the extra repo (its `git rev-parse --git-common-dir` is the extra's) at the extra's `trunk` head.
  - `checks_and_integration_follow_the_tasks_repository`: the extra's check list (one check writing `check-output.txt` via `/bin/sh -c` on unix, `cmd /d /c` on Windows, as `project_support` does) is what an evaluation of that task runs, and integration targets the extra's `target_ref`.
  - `an_old_project_reads_and_starts_as_before` (Review Focus 1): a project with no setup rows starts and integrates exactly as the existing tests expect (reuse one existing start/integrate path and assert the same refs).
  - `tasks_repository_methods_check_the_project`: `tasks.setRepository` with a repo not in the task's project → `BadParams`; after an attempt exists → `BadState` "A started task keeps its repository."
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Replace** every task-scoped `self.projects.active(db, &task.input.project_id)` / `get(...)` in `tasks.rs` (lines near 330, 463, 535, 734, 793, 907, 1397, 1527, 1758) and `task_integration.rs` (near 155, 288, 532) with `active_for_task(db, &task)` / `get_for_task(db, &task)`. Project-level reads that aren't for one task (e.g. `tasks.rs:242`, `:679`, the revision check at `:1936`) stay as they are. Register the handlers: `projects.setup`/`setSetup` any connection; `setSetup` refuses with `Busy` while `projects.busy` is true (as `projects.update` does); `tasks.repository`/`setRepository` any connection.
- [ ] **Step 4: Run** the new tests plus `cargo test -p daemon --test tasks --test task_integration --test task_continuation --test cowork` → PASS.
- [ ] **Step 5: Commit** (only if authorized): `feat(daemon): a task works in its own repository`.

### Task 4: Guided create, the lead rule, allowed accounts

**Files:**
- Modify: `tjommie-rs/crates/daemon/src/project_setup.rs`, `src/projects.rs` (`members` validation hook), `src/tasks.rs` (`start`), `src/bots.rs` (the `BotsUpdate` handler near line 726)
- Test: `tjommie-rs/crates/daemon/tests/project_setup.rs`

**Interfaces:**
- Produces: `pub fn create_guided(db: &Connection, projects: &Projects, input: &GuidedProject) -> Result<Project, RpcError>`; `pub fn assert_lead(db: &Connection, project: &Project) -> Result<(), RpcError>`; `pub fn assert_allowed_account(db: &Connection, project_id: &str, bot: &StoredBot) -> Result<(), RpcError>`.
- Messages (exact copy): `"This project needs a lead agent first."`, `"A project made with the setup steps keeps exactly one lead."`, `"<agent> must use one of this project's accounts."`

- [ ] **Step 1: Write the failing tests:**
  - `guided_create_is_all_or_nothing` (Review Focus 4): lead already in another active project → `Err(Busy)` and no new row in `projects`, `project_extra_repositories`, `project_accounts`, `project_flags`.
  - `guided_create_needs_exactly_one_lead`: zero leads or two → `BadParams` with the "keeps exactly one lead" message; one → project created and `projects.setup` reads `lead_required: true`.
  - `a_guided_project_keeps_exactly_one_lead` (Review Focus 5): `projects.update` removing the lead role or adding a second → `BadParams`; the same edit on an old project → allowed.
  - `start_needs_a_lead_on_a_guided_project`: lead removed directly in the DB → `tasks.start` → `BadState` "This project needs a lead agent first."; an old project with no lead starts.
  - `members_use_the_projects_accounts`: with allowed `[A]`, adding a member pinned to `B` or unpinned → `BadParams` with the account message; pinned to `A` → OK; `bots.update` moving a member to `B` → refused; empty list → anything allowed.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement.** `create_guided` runs `projects.create`, `project_setup::set`, `mark_guided` in one `transaction`, after checking the lead count and members' accounts. `Projects::members` calls `assert_allowed_account` for each member and, for guided projects, the lead count. `tasks.start` calls `assert_lead` after loading the project. The `BotsUpdate` handler checks the bot's active project (if any) before saving a changed `account_id`.
- [ ] **Step 4: Run** the tests plus `cargo test -p daemon --test bots --test bot_guards --test tasks` → PASS.
- [ ] **Step 5: Commit** (only if authorized): `feat(daemon): guided projects need one lead and use their accounts`.

### Task 5: Setup steps in the desktop app

**Files:**
- Create: `tjommie-rs/crates/desktop/src/ui/projects/setup.rs`
- Modify: `ui/projects/mod.rs` (`mod setup;`; the **New project** pill opens `setup::open_setup` instead of `editors::open_project_editor(None)`), `ui/projects/github.rs` (OnCloned keeps working; the picker gains a "Cloned" mark for repos already in the list), `ui/projects/editors.rs` (reuse `new_agent`/`make_agent` with a provider *and account* argument)
- Test: `ui/projects/tests.rs`

**Interfaces:**
- Consumes: `GithubPicker`/`picker_for` (existing), `method::{GithubClone, ProjectsRegisterRepository, AccountsList, ModelsList, BotsCreate, ProjectsCreateGuided}`.
- Produces: `pub(super) fn open_setup(screen: Entity<ProjectsScreen>, window: &mut Window, cx: &mut App)`.
- Step ids for tests: `project_setup.step` (heading text `"1 of 4 · Repositories"` … `"4 of 4 · Start"`), `project_setup.back`, `project_setup.continue`, `project_setup.create`, `project_setup.repo.<id>` (with `project_setup.repo.<id>.remove`), `project_setup.account.<id>` (toggle), `project_setup.lead.<bot id>` (radio), `project_setup.lead_may_create` (toggle).

- [ ] **Step 1: Write the failing tests** (FakeRpc as the existing GitHub tests do):
  - `setup_walks_four_steps_and_creates_a_guided_project`: clone two repos (first becomes main), Continue; tick one Claude account, Continue; make a lead with the new-agent row (lead picked automatically), Continue; Create → exactly one `projects.createGuided` call whose `input.repositoryId` is the first repo, `repositories[0].repositoryId` the second, `accountIds` the ticked one, `input.members` holds the lead with roles `["lead"]`, `leadMayCreate` false.
  - `continue_waits_for_each_step`: Continue disabled with no repository; with no account; Create disabled with no lead.
  - `the_new_agent_uses_a_chosen_account`: the created lead's `bots.create` call has `accountId` = the ticked account of its provider.
- [ ] **Step 2: Run** `cargo test -p desktop --lib projects` → FAIL.
- [ ] **Step 3: Implement** the four steps in one dialog entity (`SetupForm { step: u8, repositories: Vec<ProjectRepository>, account_ids: Vec<String>, lead: Option<String>, extra: Vec<String>, lead_may_create: bool, ... }`), each extra repository saved with refs `refs/heads/main` by default and an editable branch field per repo; checks start empty. The project name field sits on step 1 (default: main repo's name).
- [ ] **Step 4: Run** → PASS; `cargo clippy -p desktop --all-targets -- -D warnings` clean.
- [ ] **Step 5: Commit** (only if authorized): `feat(desktop): new projects are set up in four steps`.

### Task 6: Setup card, account swap and a task's repository

**Files:**
- Create: `tjommie-rs/crates/desktop/src/ui/projects/setup_card.rs`
- Modify: `ui/projects/mod.rs` (card above CoWork when the project is active), `ui/projects/editors.rs` (task editor: Repository picker when the project has extra repositories; after save, `tasks.setRepository`)
- Test: `ui/projects/tests.rs`

**Interfaces:**
- Consumes: `method::{ProjectsSetup, ProjectsSetSetup, BotsUpdate, TasksRepository, TasksSetRepository, AccountsList}`.
- Ids: `project_setup_card` (group), `project_setup_card.repo.<id>`, `project_setup_card.edit`, `project_setup_card.lead_may_create`, `project_setup_card.move.<provider>` (pill "Move agents to …", opens a menu of that provider's allowed accounts), `task_form.repository`.

- [ ] **Step 1: Write the failing tests:**
  - `the_setup_card_lists_repositories_and_accounts`: `projects.setup` answer shown; an older PC answering `unknown_method` → card says `"Update Tjommie on that PC to use project setup."` and the page still works (as CoWork's card does).
  - `moving_agents_repins_each_member_of_that_provider`: two Claude members, one Codex; Move Claude agents to `acct-2` → two `bots.update` calls with `accountId: "acct-2"`, none for the Codex agent.
  - `a_task_can_choose_its_repository`: task editor shows `task_form.repository` only when the project has an extra repository; saving with the extra chosen → `tasks.setRepository` with it.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS, clippy clean.
- [ ] **Step 5: Commit** (only if authorized): `feat(desktop): project setup card, account swap, task repository`.

### Task 7: Changelog, full checks, install for the owner

**Files:** `CHANGELOG.md`

- [ ] **Step 1:** Add under `## Unreleased`: "Projects can now hold several repositories, each with its own branches and checks, and each task works in one of them." / "A project can be limited to chosen subscription accounts, and its agents moved to another account in one step." / "New projects are set up in four steps — repositories, subscriptions, a lead agent, start — and can't start work without their lead."
- [ ] **Step 2:** Run: `cargo fmt --all --check`; `cargo clippy -p protocol -p desktop -p desktop-host -p daemon --all-targets -- -D warnings`; `cargo test -p protocol`; `cargo test -p desktop --lib`; `cargo test -p desktop-host --lib`; `TMPDIR=/private/tmp/cwt/ cargo test -p daemon --no-fail-fast` (expected: only the 46 known Windows-only failures); `npx vitest run scripts packages/protocol`; `npm run -s typecheck`. Expected: all clean apart from the known Windows-only daemon failures.
- [ ] **Step 3:** Release build, bundle with the daemon (`installer/macos/bundle-app.sh --identity dev ... --daemon`), `codesign --verify --deep --strict`, install to `~/Applications/Tjommie RS.app`, launch and confirm `ui ready` in the log.
- [ ] **Step 4:** Completion review (Kuumba Completion Reviewer) and a cross-family (GPT) review of the diff before reporting.
