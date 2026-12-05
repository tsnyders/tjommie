# Tjommie CoWork — design

Date: 2026-11-13 · Branch: `clyde369/tjommie-cowork` · Status: approved approach (git status refs), awaiting plan

## Intent

Two people, each running their own Tjommie on their own PC, work on the same Git repository. Each person's bots should know, cheaply, what the other person's bots are doing — which branch, which task, which files — so they avoid editing the same files at the same time, avoid duplicating work, and build on each other's branches instead of colliding.

## Goals

- Opt-in per Tjommie project: "CoWork" on/off plus a display name.
- Each Tjommie publishes a tiny status note about its active work to the shared Git remote and reads the friend's notes.
- Bots get a short overlap warning only when it matters; a tool gives the full picture on demand.
- A small panel on the project shows the friend's current work and overlapping files.
- Cheap: near-zero extra tokens when there is no overlap; one small `git fetch`/`git push` per minute at most while work is active; no new process, server or dependency.

## Non-goals

- Chat or messaging between the two people.
- Controlling, approving or seeing the friend's bots, chats, prompts or diffs.
- Automatic merging, locking or rebasing.
- Live (sub-second) updates.
- More than a handful of collaborators (works for N, tuned for 2–5).

## Anti-goals (failure even if it "works")

- Pushing anything to real branches, or pushing code.
- Leaking prompts, chat text, secrets, file contents or absolute local paths.
- Restarting bot sessions or bloating every turn with status text.
- Any network listener or new trust relationship between the two PCs.

## Constraints from the existing code

- Original spec: one person per install, no syncing between hosts (`docs/superpowers/specs/2026-09-25-tjommie-design.md:66-67`). CoWork does not change that: hosts never talk to each other; they only share a note through the Git remote both already use.
- Session instructions are hashed into `executionKey` (`packages/daemon/src/task-execution.ts:7-9`); changing them forces a new provider session. CoWork context must therefore go in per-turn text (as `roomPrompt` does in `team.ts`) or behind a tool, never into the system prompt.
- Bot tools are declared with `defineTool` in `team.ts` and served from the daemon's MCP endpoint.
- Projects already know the repo (`project_repositories`), `baseRef`/`targetRef`, and each task attempt's worktree branch `refs/heads/tjommie/<attemptId>` plus `changedFiles` (`worktrees.ts`).
- Git runs with the user's own credentials; Tjommie stores none.

## Approaches considered

1. **Status notes in a hidden Git ref (chosen).** Each Tjommie writes a small JSON note to `refs/tjommie/cowork/<id>` on the shared remote and fetches `refs/tjommie/cowork/*`. No server, no pairing, no inbound connection; access equals repo access. Trade-off: ~1-minute freshness; status visible to anyone who can read the repo.
2. **Host-to-host over the relay.** Live, but needs a new daemon-as-client mode and a scoped "friend" principal (today a paired device has full owner authority). Large security surface; rejected.
3. **Shared single PC.** Trivial, but isn't working with a friend; rejected.

## Design

### Settings (per project)

- `cowork.enabled` (default off), `cowork.name` (display name, 1–40 chars), `cowork.remote` (default `origin`).
- A stable `cowork.id` (random, generated on enable) names this person's ref so renames don't orphan notes.
- Enabling shows: "Your task titles, branch names and changed file paths are pushed to `<remote>` where anyone with access to the repo can read them."

### The note

```json
{ "v": 1, "id": "k3f9…", "name": "Clyde", "updatedAt": "2026-11-13T10:00:00Z",
  "work": [ { "task": "Login page", "branch": "tjommie/abc123", "base": "main",
              "files": ["packages/ui/app/login/page.tsx", "…"] } ] }
```

- Only active work (tasks `running` or `review`). Max 10 work items, 50 files each, paths repo-relative. Task titles truncated to 80 chars. No prompts, chat, diffs, absolute paths.
- Stored as a one-file commit on `refs/tjommie/cowork/<id>` (parent = previous note, so `--force` is not needed except on first create; history is capped by writing a parentless commit when it exceeds ~50 notes — builder's call).
- Pushed only when the note content changes, at most once a minute; a final push with empty `work` when the last task finishes or CoWork is turned off.

### Reading

- `git fetch <remote> +refs/tjommie/cowork/*:refs/tjommie/cowork-remote/*` at most once a minute while the project has active work, and when the project panel is opened.
- Notes older than 30 minutes are shown as "idle"; notes that fail to parse or exceed size limits are ignored.

### GitHub branches (decided by the user: "branches" means branches on GitHub)

- Each note lists the person's branches on the remote (`branches: ["feat/login", …]`, max 20), i.e. branches they have pushed to GitHub themselves. Tjommie's local task branches (`tjommie/<attemptId>`) are never pushed by CoWork.
- The same once-a-minute fetch also updates `refs/remotes/<remote>/<branch>` for each friend branch named in a fresh note (`git fetch <remote> <branch>…`, only those refs).
- For each friend branch, the files it changes are computed locally and cheaply: `git diff --name-only $(git merge-base <base> <remote>/<branch>) <remote>/<branch>` (cached by branch head SHA). These files join the friend's note files for overlap. They come from Git itself, not from the friend's note text.
- Bots are told which friend branch touches an overlapping file and that the branch is on GitHub, so they can avoid the file, build on that branch, or plan to merge after it.

### Friends (trust) — designer's call

- Any note under `refs/tjommie/cowork/*` from an unknown id appears in the panel as "Add <name> as a friend?". Only approved friend ids reach bots; others are ignored. Removing a friend stops it immediately.
- Text from notes is sanitised before it reaches a prompt: names and task titles stripped of control characters and newlines, length-capped, and shown in quotes as data; file paths and branch names must match a strict path/ref pattern or are dropped.

### Git environment for sync — designer's call

- Network git calls (fetch/push) use their own environment: the existing allowlist plus `SSH_AUTH_SOCK`, `GIT_SSH_COMMAND`, `GIT_ASKPASS`, `HTTP(S)_PROXY`, `NO_PROXY` and Git Credential Manager variables, with `GIT_TERMINAL_PROMPT=0`. Local git calls keep the strict helper.
- On failure the panel shows git's first stderr line with URLs and absolute paths removed.

### What bots see — when (designer's call)

- Developer bots get the CoWork block in the turn text when a task attempt starts (overlap against files named in the task) and again on later project turns for that bot only when the overlapping set changes (overlap against the attempt worktree's actual `git diff --name-only`). Reviewers and testers do not get it.
- The `cowork_status` tool description asks bots to call it before editing a file they suspect is shared.

### What bots see — content

- The daemon computes overlap: friend files (note files ∪ friend GitHub branch files) ∩ (this task's changed files ∪ files named in the task). 
  - Overlap → prepend a block of at most ~8 lines to the turn text, e.g.  
    `CoWork: friend "Sam" is working on "Signup form"; their GitHub branch feat/signup changes packages/ui/app/login/page.tsx, which this task also touches. Avoid editing it, build on origin/feat/signup, or plan to merge after it; mention the overlap in your report.`
  - No overlap but friend active → one line: `CoWork: Sam is active on 1 task (cowork_status for details).` — sent only once per task, not every turn.
  - Friend idle/none → nothing.
- Tool `cowork_status` (project members only): returns all fresh notes, compact text, ≤ ~40 lines.

### What the person sees

- Project page: a "CoWork" card listing each friend: name, last updated, task titles with branch, and files that overlap with this project's active tasks (highlighted).
- Project settings: the enable toggle, name, remote, and the visibility notice above.

### Failure handling

- Push/fetch failures (offline, no permission, no remote) never block tasks; the card shows "Couldn't sync: <short reason>" and retries next minute.
- Git commands run with the existing project git helpers, a timeout, and no prompts (`GIT_TERMINAL_PROMPT=0`).

## Left to the builder

- Exact module split (suggested: `packages/daemon/src/cowork.ts` + protocol types + one UI card), DB columns vs. a settings JSON, and where the per-turn hook sits in `tasks.ts`.
- Note-history capping strategy.
- Tests: note build/limits/redaction, overlap computation, turn-text injection only on overlap, fetch/push against a local bare repo with two clones.

## Demo (acceptance)

Two clones of one local bare repo, two Tjommie data folders (`TJOMMIE_HOME`) on different ports, CoWork on in both, one task each touching a shared file: screenshot each project's CoWork card showing the other person and the overlapping file, and show the overlap line in a bot's turn context.
