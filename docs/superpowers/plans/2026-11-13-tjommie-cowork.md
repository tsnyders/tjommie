# Tjommie CoWork Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let two people's Tjommie installs share a tiny status note through their shared Git remote so each person's developer bots get a short overlap warning about the friend's work and GitHub branches.

**Architecture:** A pure note module (build, parse, sanitise, overlap, prompt block), a small git module (publish/fetch hidden refs, fetch friend branches, branch file lists) using a network-capable git env, and a `Cowork` service that stores per-project settings and friends in SQLite, syncs at most once a minute, injects a per-turn note through a new runner hook, and exposes a `cowork_status` MCP tool and four RPC methods for a UI card on the project page.

**Tech Stack:** TypeScript (Node 24 `--experimental-strip-types` style, no `any`), zod, node:sqlite, git CLI, Next.js UI (React, Tailwind), vitest.

**Spec:** `docs/superpowers/specs/2026-11-13-tjommie-cowork-design.md`

## Global Constraints

- Never use `any`. `npm run check:no-any` must pass.
- Every user-visible change adds a plain-English line under `## Unreleased` in `CHANGELOG.md`.
- CoWork never pushes code or real branches; the only ref it writes is `refs/tjommie/cowork/<id>`.
- Note limits: max 10 work items, 50 files per item, 20 branches, task title ≤ 80 chars, name 1–40 chars, serialized note ≤ 16 KiB; paths repo-relative.
- Sync at most once per 60 s per project; notes older than 30 min are "idle".
- Nothing goes into session instructions (would change `executionKey`); CoWork text is per-turn only.
- Only developer-phase turns of project members get CoWork text; reviewers/testers do not.
- Only notes from friends the person approved reach bots.
- Git network calls: `GIT_TERMINAL_PROMPT=0`, timeout 20 s; env = existing allowlist + `SSH_AUTH_SOCK`, `GIT_SSH_COMMAND`, `GIT_ASKPASS`, `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY` (any case) and `GCM_*`.
- Branch is local only: no commits unless the user asks, never push.

## Review Focus

1. Remote missing / offline / no push permission → task work continues; card shows a short sanitised reason; no exception escapes the timer. (Task 3 test: fetch from a nonexistent remote returns `{ problem }`.)
2. Hostile note (newlines/instructions in name or title, `../` paths, absolute paths, 1 MB blob) → dropped or sanitised, never reaches a prompt verbatim. (Task 1 tests.)
3. Friend branch deleted or force-pushed on GitHub → branch files recomputed or dropped, no crash. (Task 3 test: deleted branch yields no files.)
4. CoWork turned off mid-task → next sync pushes an empty note; no further turn notes. (Task 4 test.)
5. Same overlap on consecutive turns → note sent once, not every turn. (Task 4 test.)

---

### Task 1: Note module (pure)

**Files:**
- Create: `packages/protocol/src/cowork.ts`
- Create: `packages/daemon/src/cowork-note.ts`
- Test: `packages/daemon/src/cowork-note.test.ts`

**Interfaces:**
- Produces (protocol): zod `CoworkNote` = `{ v: 1, id: /^[a-z0-9]{8,32}$/, name, updatedAt: datetime, work: { task, branch, base, files: string[] }[], branches: string[] }`; `CoworkSettings` = `{ enabled: boolean, name: string, remote: string (default "origin", /^[A-Za-z0-9._-]{1,64}$/), id: string }`; `CoworkFriend` = `{ id, name, state: "pending" | "friend" | "ignored", updatedAt: string | null, idle: boolean, work: CoworkNote["work"], branches: { name: string, files: string[] }[], overlap: string[] }`; `CoworkView` = `{ projectId, settings: CoworkSettings | null, friends: CoworkFriend[], lastSyncAt: string | null, problem: string | null }`.
- Produces (daemon): `buildNote(input: { id: string; name: string; now: Date; work: CoworkNote["work"]; branches: string[] }): CoworkNote` (applies limits), `parseNote(text: string): CoworkNote | null` (size check, JSON, schema, sanitise), `safeText(s: string, max: number): string`, `safePath(p: string): string | null`, `overlap(friendFiles: Iterable<string>, mine: Iterable<string>, taskText: string): string[]` (sorted, dedup; a friend file overlaps if it is in `mine` or appears verbatim in `taskText`), `coworkBlock(friends: { name: string; task: string | null; branch: string | null; files: string[] }[]): string` (≤ 8 lines, starts with `CoWork:`).

- [ ] **Step 1: Write failing tests** — `buildNote` caps (11 work items → 10, 60 files → 50, title of 200 chars → 80); `parseNote` returns null for >16 KiB, bad JSON, `v: 2`; strips `\n`/control chars from name/title; drops `../x`, `/etc/x`, `C:\\x`, `a\\b` paths and branch names failing `/^[A-Za-z0-9][A-Za-z0-9/._-]{0,199}$/` or containing `..`; `overlap(["a.ts","b.ts"], ["b.ts"], "edit a.ts please")` → `["a.ts","b.ts"]`; `coworkBlock` output contains `friend "Sam"` and the file, ≤ 8 lines, quotes the task title.
- [ ] **Step 2:** `npx vitest run packages/daemon/src/cowork-note.test.ts` → FAIL (module missing).
- [ ] **Step 3:** Implement protocol types and the functions above.
- [ ] **Step 4:** Re-run → PASS.

### Task 2: Storage + settings

**Files:**
- Modify: `packages/daemon/src/project-schema.ts` (add `COWORK_MIGRATION`), `packages/daemon/src/db.ts` (append to `migrations`)
- Create: `packages/daemon/src/cowork-store.ts`
- Test: `packages/daemon/src/cowork-store.test.ts`

**Interfaces:**
- Migration: `CREATE TABLE cowork_settings (project_id TEXT PRIMARY KEY REFERENCES projects(id), data TEXT NOT NULL CHECK(json_valid(data))); CREATE TABLE cowork_friends (project_id TEXT NOT NULL REFERENCES projects(id), friend_id TEXT NOT NULL, name TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN ('pending','friend','ignored')), PRIMARY KEY(project_id, friend_id));`
- Produces: `class CoworkStore(db: Db)` with `settings(projectId): CoworkSettings | null`, `configure(projectId, { enabled, name, remote }): CoworkSettings` (creates `id` once via random 16 lowercase alnum, keeps it on later calls), `friends(projectId): { id, name, state }[]`, `seen(projectId, id, name): void` (inserts `pending` if unknown; updates name), `setFriend(projectId, id, state: "friend" | "ignored" | "removed"): void` (`removed` deletes the row).

- [ ] **Step 1: Failing tests** — configure twice keeps the same `id`; name trimmed and 1–40 enforced (`bad_params` RpcError); `seen` on unknown id → pending, on known friend keeps `friend`; `removed` deletes.
- [ ] **Step 2:** run → FAIL. **Step 3:** implement. **Step 4:** run → PASS; also `npx vitest run packages/daemon/src/db.test.ts` → PASS.

### Task 3: Git transport

**Files:**
- Create: `packages/daemon/src/cowork-git.ts`
- Test: `packages/daemon/src/cowork-git.test.ts`

**Interfaces:**
- Produces: `coworkGitEnv(source?: NodeJS.ProcessEnv): NodeJS.ProcessEnv`; `class CoworkGit` with
  - `publish(repo: string, remote: string, id: string, note: CoworkNote): void` — `hash-object -w --stdin`, `mktree` with one blob `note.json`, `commit-tree` (parent = current local `refs/tjommie/cowork/<id>` if any; parentless once 50 ancestors), `update-ref`, then `push <remote> +refs/tjommie/cowork/<id>:refs/tjommie/cowork/<id>`. Skips the push when the blob id equals the last pushed blob.
  - `fetchNotes(repo, remote): { id: string; text: string }[]` — `fetch --no-tags <remote> +refs/tjommie/cowork/*:refs/tjommie/cowork-remote/*`, then `for-each-ref` + `cat-file blob <ref>:note.json` (≤ 16 KiB).
  - `fetchBranches(repo, remote, branches: string[]): void` — `fetch --no-tags <remote>` with explicit `+refs/heads/<b>:refs/remotes/<remote>/<b>` refspecs; branches missing on the remote are ignored.
  - `branchFiles(repo, remote, base: string, branch: string): string[]` — `merge-base` then `diff --name-only -z`; cached per head SHA; `[]` if the ref is missing.
  - `myBranches(repo, remote, exclude: string[]): string[]` — remote branches whose tip committer email equals `git config user.email`, plus the checked-out branch if it exists on the remote; max 20; minus `exclude`.
  - Every method throws `CoworkSyncError(reason)` where reason is git's first stderr line with URLs and absolute paths replaced by `…`.
- Uses the same `--no-replace-objects -c core.hooksPath=<empty> -c core.fsmonitor=false` hardening as `Worktrees.#args` (pass hooks dir in the constructor).

- [ ] **Step 1: Failing tests** with a temp bare repo and two clones (A, B): A publishes, B `fetchNotes` gets A's note text; second identical publish does not create a new commit; B pushes `feat/x` changing `x.ts`, A `fetchBranches(["feat/x"])` + `branchFiles(..., "main", "feat/x")` → `["x.ts"]`; after deleting `feat/x` on the remote and refetching, `branchFiles` → `[]`; `fetchNotes` against remote `nope` throws `CoworkSyncError` whose reason has no absolute path; `coworkGitEnv({ SSH_AUTH_SOCK: "s", SECRET: "x" })` keeps `SSH_AUTH_SOCK`, drops `SECRET`, sets `GIT_TERMINAL_PROMPT=0`.
- [ ] **Step 2:** run → FAIL. **Step 3:** implement. **Step 4:** run → PASS.

### Task 4: Cowork service, runner hook, tool, RPC

**Files:**
- Create: `packages/daemon/src/cowork.ts`
- Modify: `packages/protocol/src/cowork.ts` (methods/events), `packages/protocol/src/wire.ts` (spread `coworkMethods`, `coworkEvents`), `packages/daemon/src/runner.ts` (hook), `packages/daemon/src/daemon.ts` (wire service, handlers, tool, timer, close)
- Test: `packages/daemon/src/cowork.test.ts`

**Interfaces:**
- Protocol methods: `"cowork.get": { projectId } → CoworkView`, `"cowork.configure": { projectId, enabled, name, remote } → CoworkView`, `"cowork.setFriend": { projectId, friendId, state: "friend"|"ignored"|"removed" } → CoworkView`, `"cowork.sync": { projectId } → CoworkView`. Event `"cowork.updated": CoworkView`.
- Runner: add `turnNote?: (bot: StoredBot, item: WorkItem, execution: TaskExecutionContext | null) => string | null` to the hooks type; at `let text = item.text;` prefix `note + "\n\n"` when non-null.
- `class Cowork(projects: Projects, store: CoworkStore, git: CoworkGit, emit: Broadcast, now = () => new Date())` with
  - `view(projectId): CoworkView`, `configure(...)`, `setFriend(...)`, `sync(projectId, force = false): Promise<CoworkView>` (skips if < 60 s since last unless `force`; publishes my note built from tasks in `running`/`review` with their current attempt branch, `project.baseRef` short name, and `worktrees.changedFiles` vs `baseSha`; fetches notes; `store.seen` each; for friends fetches their branches and computes `branchFiles` against `project.baseRef`; stores the result in memory; emits `cowork.updated`; on `CoworkSyncError` records `problem` and still emits). When disabled after being enabled, the next sync publishes an empty-work note once.
  - `tick(): Promise<void>` — syncs every enabled project where `projects.busy(id)`; never throws.
  - `turnNote(bot, item, execution): string | null` — only `execution?.phase === "develop"`; finds the project of the attempt; mine = attempt worktree changed files; taskText = task title + instructions; per fresh friend (state `friend`, not idle) compute overlap over note files ∪ branch files; if overlap set (as a sorted key) differs from the last one sent for this attempt → `coworkBlock`; if empty and a friend is active and nothing was sent yet for this attempt → one line `CoWork: <n> friend(s) active in this repo (call cowork_status for details).`; else null.
  - `tool(): McpTool` named `cowork_status`, description: "Shows what your person's CoWork friends are doing in this project's repository: their tasks, GitHub branches and the files those change. Call it before editing a file you think a friend may also be changing." Returns ≤ 40 lines; for bots not in an enabled project returns "CoWork is off for your project."
- daemon.ts: construct after `tasks`; add handlers; append `cowork.tool()` to MCP tools; `setInterval(() => void cowork.tick(), 60_000)` cleared on close; pass `turnNote` in runner hooks.

- [ ] **Step 1: Failing tests** (fake `CoworkGit` implementing the class's public methods, real db via existing test helpers in `project-test-support.ts`): friend pending → `turnNote` null; after `setFriend(friend)` with overlapping file → block containing the file; same overlap next turn → null; reviewer phase → null; disable → next `sync` publishes `work: []`; `sync` within 60 s without force does not call git; `CoworkSyncError` → `view().problem` set and `tick()` resolves.
- [ ] **Step 2:** run → FAIL. **Step 3:** implement + wire. **Step 4:** run → PASS, then `npx vitest run packages/daemon` → PASS, `npx tsc -p .` clean.

### Task 5: UI card

**Files:**
- Create: `packages/ui/components/projects/cowork-card.tsx`
- Modify: `packages/ui/app/projects/page.tsx` (render `<CoworkCard project={project} />` under the project header)
- Test: `packages/ui/components/projects/cowork-card.test.tsx`
- Modify: `CHANGELOG.md`

**Interfaces:**
- Consumes `request("cowork.get" | "cowork.configure" | "cowork.setFriend" | "cowork.sync")` and subscribes to `cowork.updated` for the project.
- Card (existing `Pill`, card classes `rounded-[14px] border border-card-stroke bg-card p-4`, text tokens `text-title/text-secondary/text-danger/text-accent`):
  - Off: one line "Work alongside a friend on this repository." + "Turn on CoWork" pill → inline form (name, remote, notice text exactly: "Your task titles, branch names and changed file paths are pushed to <remote>, where anyone with access to the repository can read them.").
  - On: "CoWork as <name> · synced <relative time>" + "Sync now" + "Turn off"; problem line in `text-danger` with `role="alert"`; pending friends: "Add <name> as a friend?" with "Add" / "Ignore"; friends: name, "idle" or task titles with branch, branch rows with file counts, overlapping files highlighted with `text-accent` under "Also changed by your tasks".
- CHANGELOG line: "CoWork lets you and a friend share what your bots are working on through your shared Git repository, so bots avoid editing the same files."

- [ ] **Step 1: Failing tests** — renders off state; renders pending friend with Add button that calls `cowork.setFriend` with `state: "friend"`; renders overlap file; renders problem with role alert.
- [ ] **Step 2:** run `npm run test -- packages/ui/components/projects/cowork-card.test.tsx` → FAIL. **Step 3:** implement. **Step 4:** PASS; `npm run typecheck`, `npm run lint` pass.

### Task 6: Demo and screenshots

- [ ] Temp folder: bare repo `remote.git` with a small project, clones `clyde/` and `sam/`.
- [ ] Two daemons: `TJOMMIE_HOME=<tmp>/A TJOMMIE_PORT=47110` and `<tmp>/B` on 47120, both `--dev`, sharing the user's signed-in provider accounts via `TJOMMIE_ACCOUNTS_DIR` only if needed for a real task; otherwise drive via RPC.
- [ ] In each: register the clone, create a project, enable CoWork (names Clyde / Sam), Sam pushes `feat/signup` touching `src/login.ts`; Clyde creates and starts a task naming `src/login.ts` with a cheap model.
- [ ] Sync both, approve friends, capture: Clyde's CoWork card, Sam's CoWork card, and the turn text the bot received (from the work item / runner log) showing the `CoWork:` block.
- [ ] Save screenshots under `docs/screenshots/cowork/` (not committed unless asked) and report.
