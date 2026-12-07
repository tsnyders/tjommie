# Antigravity and OpenCode, agents per account, imports — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Antigravity and OpenCode run as Tjommie providers (ACP), with their own Settings → Accounts sections; each account lists its agents and can import agents from another account or from Paseo (picked per account, grouped by family and flow).

**Architecture:** One ACP provider session (`providers/acp.rs`) drives both CLIs over JSON-RPC on stdio (`agy acp`, `opencode acp`). `Provider` gains `antigravity` and `opencode`; each has one account (the CLI's own sign-in). A new daemon method reads Paseo's agent profiles (`~/.paseo/config.json`); the desktop groups them and creates the chosen ones with `bots.create`. Account-to-account import copies agents with `bots.create`.

**Tech Stack:** Rust (daemon, tokio, serde_json), GPUI desktop, zod protocol.

**Spec:** this document (the owner opted out of further questions: "just make the features work"). Owner's words: agents belong to an account ("b"), can be imported from one account to another, "there can be an ai that will be able to make it"; check for Paseo agents and choose which to import per account, sorted by uniform setups and their flow; an OpenCode (and Antigravity/Gemini) section in Settings → Accounts like Claude Code and Codex.

## Global Constraints

- `Provider` wire values: `"claude"`, `"codex"`, `"antigravity"`, `"opencode"`. Older apps don't know the new two (accepted: a paired PC or phone needs this update to show those agents).
- CLIs: Antigravity `agy` (PATH, then `/opt/homebrew/bin/agy`), OpenCode `opencode` (PATH, then `~/.opencode/bin/opencode`); both started as `<cli> acp` in the agent's working folder.
- One account per new provider in this build, labelled "Antigravity" / "OpenCode", kind subscription, its sign-in the CLI's own; adding a second is refused with "One <provider> account for now: it uses the sign-in of the <cli> command."
- ACP: `initialize` (protocolVersion 1, fs and terminal capabilities false) → `session/new {cwd, mcpServers}` or `session/load {sessionId, cwd, mcpServers}` to resume (updates replayed during load are ignored) → model set with `session/set_config_option {configId:"model"}` when the session offered config options, else `session/set_model {modelId}` → `session/prompt` per turn. `session/update` maps: `agent_message_chunk` text → Text; turn end → TextEnd; `tool_call` → Tool; `tool_call_update` completed/failed → ToolDone. `session/request_permission` → Approval; answers pick the first option of kind allow_once (allow) or reject_once (deny), or `{outcome:"cancelled"}` on Stop. Stop sends `session/cancel`. Prompt result → TurnDone (stopReason end_turn ok; cancelled → interrupted; else failed with the reason).
- System prompt: the agent's instructions go first in the first prompt of a new session (ACP has no system-prompt field), headed "[Tjommie instructions]".
- Usage, cost and limits aren't reported by these CLIs: none are recorded; the account card says "Usage isn't reported by <cli>."
- Paseo: read-only, `~/.paseo/config.json` on the daemon host, `daemon.agentProfiles[]` (`id, name, notes, provider, model, modeId, thinkingOptionId`). Provider map: `claude`, `claude-*` → Claude; `codex` → Codex; `antigravity` → Antigravity; `opencode` → OpenCode. Family from the name prefix `Kuumba - `, `ShelfTech - `, `General - `, else "Other". Role = name without prefix and without a trailing ` — <model word>`.
- Flow groups, in order: Leads (`… Lead`, `Lead Developer`, `Prompt Architect`), Workers (`Small/Medium/Large Worker`), Specialists (Investigator, UI Investigator, Database, AI & Retrieval, Frontend & UX, Mobile UI, DevOps, Test & Verification, Technical Writer, Local CI Runner), Security (Security Triage, Security Engineer, Security Critical), Review (Code Quality Reviewer, Independent Reviewer, Completion Reviewer, Fix Hardener, Deep Analyst); anything else "Other".
- Imported and copied agents: name kept, " (<account label>)" added when taken; instructions = the source's (Paseo: `notes`); model = the source's when the target provider lists it, else the target provider's default; autonomy and the rest the New agent defaults.
- AI-assisted import is not in this build (the copy is exact); said in the report.
- No `any` in TypeScript; CHANGELOG line per user-visible change; local commits only.

## Review Focus

1. An ACP CLI that exits mid-turn: the turn fails with the CLI's last stderr line, not a hang (Task 2, `a_cli_that_exits_mid_turn_fails_the_turn`).
2. Resuming a saved session whose id the CLI no longer knows: a fresh session starts (Task 2, `an_unknown_session_starts_fresh`).
3. Paseo not installed, or its config unreadable: the import says "No Paseo agents found on this computer." (Task 5, `no_paseo_says_so`).
4. Importing an agent whose name exists: it gets the account suffix, not an error (Task 4/5, `a_taken_name_gets_the_account`).
5. A Paseo profile for a provider with no account here: shown under "Other providers", not importable into this account (Task 5, `other_providers_are_listed_apart`).

---

### Task 1: Protocol

Files: `packages/protocol/src/model.ts` (Provider), `packages/protocol/src/projectChat.ts` (`PaseoProfile`, method), Rust `protocol/src/model.rs`, `protocol/src/project_chat.rs`, `wire.rs`, count tests (134 → 135), manifest.
Produces: `Provider::{Antigravity, OpenCode}` (serde lowercase `antigravity`, `opencode`); `PaseoProfile { id, name, provider: String, model: String, notes: String }`; method `"paseo.profiles" => PaseoProfiles(Empty) -> Vec<PaseoProfile>`.
- [ ] count tests RED → types/method → protocol tests, manifest test, typecheck GREEN → commit.

### Task 2: Daemon — the ACP session

Files: create `daemon/src/providers/acp.rs` (+ `mod.rs`), tests `daemon/tests/providers_acp.rs` with the providers' fake child (as `providers_claude.rs`).
Produces: `AcpSession::new(host, cmd, options, provider) -> AcpSession` implementing `ProviderSession`.
- [ ] tests: `starts_and_streams_a_turn` (initialize → session/new → set model → prompt; chunks → Text, result end_turn → TextEnd + TurnDone ok), `instructions_lead_the_first_prompt`, `resumes_with_session_load` (resume_id → session/load; replayed updates ignored), `an_unknown_session_starts_fresh`, `tool_calls_become_activity`, `permission_requests_become_approvals_and_answers_pick_options`, `stop_cancels_the_turn`, `a_cli_that_exits_mid_turn_fails_the_turn` → RED → implement → GREEN → commit.

### Task 3: Daemon — providers wired in

Files: `cli.rs` (find_cli, mac_path), `runner.rs` (`cli_session_factory`), `setup.rs` (accounts ensured, setup check: installed + version + "signed in" when the CLI lists a model; models via a short ACP probe, cached), `account_handlers.rs` (adding a second refused), labels and every `Provider` match the compiler names.
- [ ] tests: `ensures_one_account_for_each_new_provider`, `a_second_antigravity_account_is_refused`, `acp_models_come_from_the_cli` (fixture), `the_factory_starts_acp_for_new_providers` → RED → implement → daemon suite (only known failures) → commit.

### Task 4: Desktop — providers, Accounts sections, agents per account, import between accounts

Files: `model/labels.rs`, `ui/settings/accounts.rs` (sections for Antigravity and OpenCode, each card's agents list `settings.accounts.<id>.agents`, buttons `settings.accounts.<id>.import` and `settings.accounts.<id>.paseo`), create `ui/settings/import_agents.rs` (from another account: source account picker, agent checkboxes `import.agent.<id>`, `import.go`), composer picker (Antigravity and OpenCode enabled), New agent and bot form provider choices.
- [ ] tests: `accounts_show_antigravity_and_opencode_sections`, `an_account_lists_its_agents`, `import_copies_the_chosen_agents_onto_this_account` (bots.create with this account, the model mapped), `a_taken_name_gets_the_account`, `picker_offers_antigravity_and_opencode` → RED → implement → desktop suite → commit.

### Task 5: Paseo import

Files: daemon `paseo.rs` (+ handler), desktop `ui/settings/import_paseo.rs`.
- [ ] tests (daemon): `reads_paseo_profiles`, `no_paseo_gives_none`; (desktop) `groups_by_family_and_flow` (headings `paseo.group.<flow>`, family filter `paseo.family.<f>`), `imports_the_ticked_profiles_onto_this_account`, `other_providers_are_listed_apart`, `no_paseo_says_so`, `paseo_import_fits` → RED → implement → suites → commit.

### Task 6: Verify, install, review

- [ ] fmt, clippy (7 crates), all suites, typecheck, vitest; release, sign, install; GPT review then the Completion Reviewer; fixes RED→GREEN; report.
