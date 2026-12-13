# Handover: M3a (the daemon on macOS) and the Mac menus, Settings window and Dock badge

- **Date:** 2026-12-09.
- **Status:** Track B is done and in testing. Track A (the engine) is on hold at wave 2.
- **The plan:** `docs/superpowers/plans/2026-12-08-mac-m3a-and-menus.md`, on this branch. §10 records the owner's decisions, and they override older lines of the plan.
- **Before you start:** read `AGENTS.md` and `docs/DEVELOPMENT.md`.

## 1. Branches

| Branch | Head | What it holds |
|---|---|---|
| `mac/m3a` | this commit, on `287fc01c` | The integration branch, made from `dev` (`2df61d0a`). It holds the plan, the macOS `daemon` CI job (CI-2), Track B merged in, and the CHANGELOG lines. |
| `mac/m3a-ui` | `6e3da2a3` | Track B, B1–B4. It is reviewed, approved and merged into `mac/m3a`. |
| `mac/m3a-engine` | `889c84e2` | Track A. A1 is done; wave 2 (A2–A5) hasn't started on this branch. |
| `mac/m3a-a2` | `5c7c8ff7` | A2 has just started: a partial `paths.rs` change, not compiled and not reviewed. |
| `mac/m3a-a3`, `-a4`, `-a5` | not pushed | Create each one from `mac/m3a-engine` when you start the task. |

The flow:
1. Each task branch merges into `mac/m3a-engine` after an independent review.
2. A6 (the whole daemon suite on macOS) runs on `mac/m3a-engine`. Then `mac/m3a-engine` merges into `mac/m3a`.
3. `mac/m3a` merges into `dev` only when the macOS gates pass (plan §9).
4. `main` and releases are the owner's call.

## 2. Track B: done, awaiting the owner's Mac check

**Delivered:**
- **B1:** Approve and Deny answer the open chat's oldest waiting approval.
- **B3:** on a Mac, Settings opens in its own window, with a gear in the sidebar.
- **B2:** the native menu bar. The Agent menu holds New Agent, New Room, Approve ⌘↩, Deny ⌘⌫ and Show Browser ⇧⌘B; ⌘B also works.
- **B4:** the Dock badge counts the active host's `Waiting` agents. It updates where state lands, so it stays right while the window is hidden.

**Review:** three rounds, all approved. The review notes aren't in the repo.

**Still open, all Minor:**
- the shared motion clock;
- Settings is drawn under a blocking connection;
- zoom keys don't work in the Settings window;
- Show Browser picked from a Logins window.

**CI at `6e3da2a3`:**
- macOS `desktop`: 1374 tests pass.
- Windows `desktop`: 1331 tests pass, with `check-guarded` green.
- On `mac/**` branches, Windows `ci.yml` runs only when dispatched: `gh workflow run ci.yml --ref <branch>`.

**The test build:** `dev-0.7.2` at `287fc01c`, run 48242049271. It is in Drive at `gdrive:tjommie/dev-0.7.2/Mac/Tjommie-macos-arm64.dmg`.

### The owner's Mac check (B5 and SP4)
Report each line as ok or not ok.

**Keys and the menu bar:**
1. The menu bar reads Tjommie, Edit, View, Agent, Window. Agent holds New Agent…, New Room…, Approve, Deny and Show Browser (with ⇧⌘B shown). View holds the three zoom items.
2. With the keyboard on an approval card, ⌘↩ approves and ⌘⌫ denies.
3. **(SP4)** While typing in the composer, ⌘↩ approves nothing and doesn't beep, and ⌘⌫ deletes to the start of the line without denying.
4. Agent ▸ Approve and Agent ▸ Deny, picked with the mouse, answer the card.
5. In a dialog, with a button focused, ⌘↩ and ⌘⌫ do nothing; a mouse pick of Agent ▸ Approve still answers.
6. ⌘B and ⇧⌘B toggle the browser panel. Neither works in a Logins window.
7. ⌘N, ⇧⌘N, ⌘,, ⌘M, Window ▸ Zoom and ⌘H all work.
8. Edit ▸ Copy, Paste, Select All and Undo work in the composer.

**Settings window:**

9. Opening Settings again brings the same window forward. The sidebar has a gear and no Settings row, and there is generous space above the traffic lights.
10. Check the Kiln look: the active and inactive frames, and the shadow.
11. Note what ⌘B and the zoom keys do in Settings. Zoom doing nothing there is a known gap.
12. ⌘↩ from Settings answers the approval in the main chat and brings the main window forward.
13. Opening an account link twice focuses its control both times.
14. Note what Settings shows while offline.

**Dock badge:**

15. The badge follows the number of waiting agents (1, 2, back to 1, then none).
16. The badge still changes while Tjommie is minimised, hidden, or on another Space.
17. The badge clears when the connection drops and when you quit.

## 3. Track A (engine): where to pick up

- **A1** is done (`889c84e2`):
  - the daemon's `windows` crates now sit behind `cfg(windows)`, with `libc` on Unix;
  - on Unix, every child leads its own process group;
  - `pins.rs` covers the daemon.
- **SP1 census** (Linux, `cargo check -p daemon --all-targets`), 66 errors:

| File | Errors | Task |
|---|---|---|
| `win/logon` | 20 | A5 |
| `attachments` | 7 | A2 |
| `fsid` | 6 | A2 |
| `account_quota` | 6 | A2 |
| `win/acl` | 4 | A5 |
| `remote_host` | 4 | A3 |
| `win/cred` | 3 | A3 |
| `win/worker` | 2 | A5 |
| `remote_identity` | 2 | A3 |
| `cli` | 2 | A4 |
| `worktrees` | 1 | A2 |
| `project_review_runtime` | 1 | A5 |

  Every file has an owner. More errors may surface as these clear.
- **Next:** A2–A5 run in parallel on disjoint files (plan §3 and §4). Then come A6, A7, and A8, which needs a real Mac.
- **The CI-2 job:** "M3a daemon on macOS" in `mac-dev.yml` is red until A6. That is expected.
- **Still to come:**
  - CI-1 and CI-3 (plan §5) go to the devOps agent when A6 is green;
  - spikes SP2 (Keychain prompts for an ad-hoc-signed daemon) and SP3 (firewall and Local Network prompts) need a real Mac before M3.1–M3.4.

## 4. How to work: the owner's rules

- **Agents:**
  - Use Sonnet 5.5 agents on high thinking, one per task. Each may spawn Haiku 5.5 subagents on high effort. Don't use OpenCode swarms.
  - At most 7 Paseo agents at once.
  - UI work goes through a Sonnet 5.5 (high) UI lead, who reviews and tests it before the independent review.
- **Review:** use an independent reviewer on Fable for each task before it merges. The reviewer only reads.
- **Release and CI:** owned by the devOps agent. Send it workflow changes; don't edit `.github/workflows/` yourself. Test builds come from a `dev-<version>` tag. Only `v*` tags release.
- **Memory on the Linux build machine:** it has 19 GB, and another service holds about 10 GB. Compiling GPUI there, or running more than two agents with cargo, has triggered the OOM killer several times, and each time it killed Paseo and every agent.
  - Allow one cargo process machine-wide, under a lock: `flock /tmp/tjommie-cargo.lock env CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR=<shared dir> cargo check …`.
  - Run `cargo check` only, and only for `daemon`, `credman` and `client`.
  - Never compile `desktop` or `desktop-host` there. Use CI.
  - Run at most two engine agents at a time.
- **Windows stays byte-identical.** Mac code sits behind `cfg(unix)` or `cfg(target_os = "macos")`, or behind `Chrome::Mac`. The Keychain is macOS-only.
- **Changelog:** every user-visible change gets a plain-English line under `## Unreleased`, added when the work merges. The daemon port has no visible change.
- **Commits and pushes:**
  - Commit as `TSnyders <218770960+tsnyders@users.noreply.github.com>` with a Co-Authored-By line.
  - Run the privacy scan before every push. Never put names, emails, device names, hostnames or home-directory paths in code, tests, commits or reports.
  - Push with the GitHub CLI's token for that one command; don't change the global git config.
- **On hold:** the Kiln native glass work (`mac/glass-spike`) waits for the owner's word.
