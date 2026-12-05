# Agent-led projects — design

Date: 2026-12-04 · Branch: `mac/gh-projects` (on top of the standalone-Mac and GitHub-sign-in work) · Status: draft for the owner's approval

## Intent

The owner wants projects to be **agent-oriented**. Setting up a project means: pick its repositories (cloned from one or more GitHub accounts), pick the subscriptions it may use (Claude, GPT/Codex, later OpenCode, from different companies), then create its **lead** agent. Only with a lead can work start. The lead then builds the rest of the team: it creates agents aimed at specific jobs, using the project's subscriptions, so the owner can call on them. When work needs another of the project's repositories (a frontend task that needs a backend change), the agent says so instead of quietly reaching across.

Why: the owner runs several projects for several companies, each with its own repos and subscriptions, and wants a lead agent to staff each project rather than hand-building every agent.

## Goals

1. A project can hold **several repositories**. Each task works in one of them, on its own branch, with the existing review, checks and integration.
2. A project has a list of **allowed subscription accounts**. Its agents use only those, and the owner can swap a project's agents from one account to another.
3. A new project is set up in **steps**: Repositories → Subscriptions → Lead agent → Start. Start is unavailable until the project has exactly one lead.
4. The **lead can create agents** for its project with a tool. By default each request waits for the owner's Approve/Deny on the team page; a per-project switch ("Lead may create agents without asking") lets it create them directly.
5. The **lead can create tasks** in any of the project's repositories, so cross-repo work becomes a task the owner can see and start.
6. Agents are told the project's repositories and the rule: name the repository and say why before working outside the task's own; ask the lead for a task there.

## Non-goals (later phases, their own designs)

- OpenCode as a third kind of agent.
- Linear: connecting a workspace, "a new chat per ticket" or normal working.
- One task that changes several repositories at once (approach C below).
- Agents getting GitHub logins (the owner ruled this out: GitHub logins only list and clone).

## Anti-goals (failure even if it works)

- Agents creating agents beyond the lead: only lead-role members get the tool; agents the lead makes are never leads.
- A runaway lead: at most **8 agents per project** (counting the lead), and created agents only ever use the project's allowed accounts.
- Breaking older Tjommie apps (the phone app, an un-updated PC or Mac). The protocol rejects unknown event names and unknown enum values (CoWork's `cowork.updated` event did exactly this). So nothing here adds an event, or a value to an existing enum that is sent to clients: agent requests do **not** become a new `ApprovalKind`.
- Work starting without the owner: a task the lead creates is saved but not started, as tasks are today.

## Constraints from the code

- Projects today have one repository: `projects.repository_id` (NOT NULL, migration 11) and `ProjectInput.repository_id`. Worktrees, integration, checks, CoWork and reviews all read the project's repository.
- Project and task data are JSON in `projects.data` / `project_tasks.data`; new optional fields fit there with `#[serde(default)]`, so old rows still read.
- Agents pin an account with `Bot.account_id` (None = the provider's default). Approval cards (`approvals.rs`, `ApprovalKind::{Tool, Routine}`) are a shared, strictly-typed client feature.
- Agent tools are MCP tools served by the daemon (`team/tools.rs`); `propose_routine` already shows the pattern of a bot asking and the owner approving.
- The lead role (`ProjectRole::Lead`) exists but has no behaviour yet. Saving a task never starts provider work.
- GitHub repositories are cloned and registered by `github.clone` (this branch); folder repositories by `projects.registerRepository`.

## Approaches considered (owner picked B)

- **A. Linked repositories:** the project keeps one main repo; agents get the other repos' folders to read. Smallest, but changes in a linked repo land straight in the owner's clone with no branch or review. Rejected: unsafe.
- **B. Repository per task (chosen):** the project lists several repos; each task names one; worktrees, branches, checks and integration follow the task's repo. Cross-repo needs become tasks the lead creates. Keeps every change on a reviewable branch with the machinery that exists.
- **C. One task spans repos:** a task holds a worktree per repo and integrates them together. Most flexible; a deep rewrite of tasks and integration. Deferred.

## Calls made after the builder check (owner to confirm)

1. **Older apps keep working.** `Project` and `ProjectTask` are strict objects on the wire, so new fields on them would break every un-updated app, as `cowork.updated` did. All new data lives **outside** them, in side tables with their own methods, as CoWork's does: `projects.setup.get/set` (repositories, accounts, the lead switch, per-repository settings) and `tasks.repository.get/set`. Old apps simply don't see it.
2. **A lead adds agents while work runs, without upsetting it.** Changing members raises the project's revision, which marks passed reviews stale and blocks integrations in progress. So an agent the lead creates (or the owner approves) joins at once if the project is idle; if work is running, it is created and **joins the team when the running work finishes**, and the lead is told so.
3. **Branches and checks are per repository.** Each repository in a project has its own base and target branch (default: the repository's default branch) and its own checks list. The project's existing refs and checks become the main repository's.
4. **The new screens are in the desktop app (GPUI, Mac and Windows).** The phone and the old TypeScript UI are unchanged in this phase; the new methods go into the shared protocol so the contract stays whole.
5. **Old projects keep working.** "Needs a lead" applies only to projects created through the new setup steps (they are marked so). Existing projects, and projects old apps create, are unaffected. For marked projects the daemon enforces exactly one lead on start and on edits.
6. **How the lead learns things.** The repositories and the rules go in the `create_agent` and `create_task` tool descriptions, which the lead always sees, not in every turn. "The owner approved/denied <name>" arrives as a one-off note in the lead's next turn, in whatever conversation that is. A developer asks the lead with the existing `message_bot` tool.

## Design

### 1. Several repositories per project

- (Per call 1, stored in side tables, not on `ProjectInput`/`TaskInput`.) A project has an ordered list of repositories, at most 10; the first is its **main** repository and always equals `projects.repository_id`; an old project reads as just that one.
- A task may name one of them (`tasks.repository.set`); unset means the main repository. It must be one of the project's repositories, checked on create and update, and can't change once the task has an attempt.
- Everything that today reads "the project's repository" for a task reads the task's: worktree creation, attempt branches, checks, review, integration and target refs (`base_ref`/`target_ref` are branch names, applied per repository).
- CoWork stays on the main repository in this phase (builder may extend it if it falls out naturally).
- UI: the team page shows the project's repositories; the task editor gets a Repository picker (default main).

### 2. Subscriptions per project

- A project has a list of allowed accounts (side table; empty = any account, today's behaviour). Each must be an existing account.
- An agent added to the project (by the owner or the lead) must be pinned to one of the project's accounts of its provider when the list is non-empty. Adding an agent that can't comply is refused with a clear reason.
- **Swap:** on the team page, per provider, "Move this project's agents to <account>" re-pins every member of that provider to the chosen allowed account (an ordinary bot update per agent; the existing per-bot switching rules apply).

### 3. Setup in steps

The New project dialog becomes four steps with Back/Continue:

1. **Repositories:** GitHub sign-in and clone (already built), now **multi-select** (clone several, each added to the list), plus "Choose a repository folder". The first chosen is the main one; the owner can reorder or remove. Project name defaults to the main repo's name.
2. **Subscriptions:** the signed-in accounts grouped by provider with checkboxes, and a link to Settings → Accounts to add one. At least one required.
3. **Lead agent:** create the lead (name, provider/account from step 2, the provider's default model) or choose an existing agent not in another project. Optional extra agents with the quick "new agent" row. The switch "Lead may create agents without asking" (off by default) lives here.
4. **Start:** a summary; **Create project** saves it. A project without exactly one lead can't be saved from this dialog, and `tasks.start` refuses for a project without a lead (`bad_state`, "This project needs a lead agent first.").

Editing an existing project keeps today's single-form editor, with the new fields added (repositories, accounts, the switch).

### 4. The lead creates agents

- New MCP tool **`create_agent`**, listed only for an agent that is the lead of an active project: `{ name, job, provider }` (`job` becomes the agent's instructions; `provider` is `claude` or `codex` and must have an allowed account).
- Checks: caller is the project's lead; project has fewer than 8 members; name valid and free; provider has an allowed account. The new agent gets the provider's default model, the first allowed account of that provider, the New-agent defaults otherwise, and joins the project as **developer**.
- If the project's switch is on: the agent is created at once and the tool returns its name.
- If off (default): a **project agent request** is stored (new table `project_agent_requests`: id, project_id, lead_id, name, job, provider, state pending/approved/denied, created_at) and the tool returns "Asked the owner; you'll be told." The team page shows pending requests with Approve/Deny. New methods `projects.agentRequests {projectId}`, `projects.decideAgentRequest {id, approve}`; approving creates the agent as above (re-checking the cap and accounts), denying records it. The lead gets a short note in its next turn text ("The owner approved/denied <name>"). Clients learn of changes through the existing `project.updated` event (no new event).
- Requests expire with the project's archive; at most 20 pending per project.

### 5. The lead creates tasks

- New MCP tool **`create_task`** for the lead only: `{ repository, title, instructions, assignee }` where `repository` is a project repository's name and `assignee` a member's name. Creates the task (not started) exactly as the owner's task editor would. Returns the task title and id.

### 6. Telling agents about repositories

- The task turn text for a developer (where CoWork's per-turn note already goes, never the system prompt) gets one short block when the project has more than one repository: the task's repository, the others' names, and the rule: "Work only in this task's repository. If the work needs another one, name it and say why in your report, and ask the lead for a task there." Leads get the same list plus a line about `create_task` and `create_agent`.

## Phasing

1. (Done on this branch) GitHub sign-in fix: each login's token in its own folder.
2. Sections 1–3: several repositories, subscriptions, the setup steps, the lead requirement. Installed for testing.
3. Sections 4–6: the lead's tools, agent requests, repo notes. Installed for testing.
4. Later designs: OpenCode, Linear.

## Left to the builder

- Exact UI layout of the steps, and whether step dialogs reuse the existing form pieces.
- Migration numbering (14 is free on this branch) and table details.
- How `tasks.*` and integration thread the task's repository through (a helper that resolves a task's repository is suggested).
- Test split, as long as each section has runnable checks: the lead-only tool gating, the 8-agent cap, request approve/deny, the lead requirement on start, the task-repository check, and the old-project read path.
