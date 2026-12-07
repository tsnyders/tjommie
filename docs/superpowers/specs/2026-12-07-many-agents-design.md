# Many agents: safe @everyone, agent details, Import all — design

Approved in chat on 2026-12-07. Linear per project and per-project agent limits are a separate design that follows this one.

## Why

The person has ~70 agents and will import all 133 Paseo profiles. An @everyone in the Everyone room started every agent's CLI at
once (one process each, kept loaded 10 minutes after its turn) and nearly froze the Mac. Imported agents lose what made each
Paseo profile useful: its thinking level, its mode and a readable description. Re-importing duplicates.

## Goals

1. Many agents safely: at most N agent turns run at once (default 3, Settings → Agents, 1–10). The rest wait in line, first come
   first served, shown as "Waiting for a turn (Nth in line)"; Stop clears an agent's waiting work as today. When more CLIs are
   loaded than the limit allows (2 × N), the one idle longest shuts down. An @everyone that would wake more than 10 agents asks
   first in the composer: "This wakes 70 agents. They take turns, 3 at a time." with Send and Cancel.
2. Agent details: every agent has a one-line description and a thinking level (Default, Low, Medium, High, Max), shown on the
   Agents tab and in the agent's form. Claude gets `--effort`; Codex gets the turn's reasoning effort; Antigravity and OpenCode
   get it when their ACP session offers a `thought_level` config option, else it is ignored. Default sends nothing.
3. Import all (Agents tab): every Paseo profile onto its matching account — Kuumba Claude → the Claude account named for
   Kuumba, ShelfTech Claude → the one named for ShelfTech (else the default Claude account), codex → default Codex,
   antigravity → Antigravity, opencode → OpenCode. A preview lists counts per account and what is new or updated before anything
   is made. Agents remember their Paseo profile id; importing again updates name-independent details (instructions,
   description, model, thinking level, autonomy) instead of copying. The 49 agents already imported are matched by account and
   identical instructions and adopted. Description = the profile's role line, or the notes' first sentence. Mode: `plan` → Ask,
   anything else → Own folder; Full autonomy is never given by an import.
4. Remove duplicates (Agents tab): agents on the same account with the same model and instructions; the oldest stays, the rest are
   listed ticked; the person confirms; their chats go with them (said in the dialog).

## Non-goals

Paseo is never written. No AI-assisted import. No Linear here. No change to who answers @everyone (every member still answers,
in turn). No new limit per project.

## Constraints

Strict wire: no new fields on existing objects (`Bot`, `BotInput`); details travel in new methods and a side table. Never `any`.
CHANGELOG line per visible change. The Mac is weak: one test suite at a time. Builds for release only on GitHub Actions.

## Approaches considered

- Limit at the runner (chosen): one place every turn passes through (rooms, chats, routines, tasks), so nothing escapes the cap.
- Limit only @everyone fan-out: simpler, but chats, routines and tasks could still pile up.
- @everyone as a broadcast that wakes nobody: lightest, but changes what @everyone means; left for later if wanted.

## Left to the builder

Table and method names; where the limit setting is stored; how waiting is surfaced (bot state vs work item status) as long as the
agent list and chat show it; the effort parameter name per provider, checked against the installed CLIs.
