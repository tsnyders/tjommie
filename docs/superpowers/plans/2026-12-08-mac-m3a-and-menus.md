# Mac M3a (daemon on macOS) and Mac menus, Settings window and Dock badge

- **Date:** 2026-12-08.
- **Branch:** `dev` at 0.7.2.
- **Sources:**
  - `docs/superpowers/plans/2026-11-29-macos-port.md`: §2, §4, §6 M2a, §8 M3a and the owner's M3 decisions, §9 and §10.
  - `docs/superpowers/plans/2026-11-30-mac-0.7.x.md`.
  - Both files live on branch `docs/macos-port-plan-and-design`; they are **not on `dev`**, and this plan was read from there.

## 0. Context

- Today the Mac app is a remote client only: `desktop/src/live.rs:53` `remote_only()` is `cfg!(not(windows))`. The Rust `daemon` crate builds on Windows only.
- The owner wants the Mac independent of the Windows PC, which is sometimes off. M3a is the base for that: the daemon compiles, runs and passes `cargo test` on macOS 15+ (Apple Silicon, Rust 1.98.1, `MACOSX_DEPLOYMENT_TARGET=15.0`), and the whole workspace is tested on macOS CI.
- Track B finishes M2a's native feel:
  - real menus;
  - a separate ⌘, Settings window;
  - a Dock badge for approvals that wait for the user.
- **Non-goals:**
  - the browser (M3.5);
  - worker isolation (M4);
  - Kiln or any glass work: it is on hold, and the Settings window reuses the existing `ui/style.rs:437` `window_background()` unchanged;
  - turning on "This Mac" in the UI (sketched in §7).

## 1. Order of work

1. **Wave 1:**
   - A1 gates the daemon's manifest and its process spawning. It goes straight to `dev`, because Windows behaviour is unchanged and the Mac gate doesn't build the daemon yet.
   - Its Linux `cargo check` census (SP1) confirms the file split for A2–A5.
   - B1 and B3 run beside it. The Mac spikes SP2–SP4 run on the Mac Paseo host.
2. **Wave 2:**
   - A2–A5 port the daemon's files in parallel on `mac/m3a`, each against its own files.
   - B2 adds the native menu bar on top of B1 and B3.
3. **Wave 3:**
   - A6 makes the whole daemon suite and clippy pass on macOS, with devOps request CI-2 giving the feedback on `mac/m3a`.
   - B4 adds the Dock badge.
   - Then `mac/m3a` merges into `dev` with request CI-1 (the new gate).
4. **Wave 4:**
   - A7 restores the daemon dev-dependencies and turns on the daemon-backed tests of `client` and `desktop-host` on macOS.
   - A8 and B5 are acceptance on a real Mac and Windows. They are followed by a `dev-<version>` test build.

## 2. Inventory check (against `dev` @ 0.7.2)

Verified by reading the files and by `cargo check` on Linux.
- `protocol`, `transport`, `credman` and `client --all-targets` compile cleanly on Linux.
- `daemon` cannot be checked yet: `windows-future 0.3.2` (from the unconditional `windows` dependency) fails to compile off Windows.

| Old row (§4) | Status today | Notes |
|---|---|---|
| 4.1 `credman/Cargo.toml` | **Done (M1.2)** | `windows` is under `cfg(windows)`; there is a `libc` flock for Unix and `security-framework` for macOS. |
| 4.1 `daemon/Cargo.toml` | **Still to do** | `windows` is unconditional in both deps and dev-deps. → A1 |
| 4.1 `desktop-host`, `desktop` manifests; `desktop/build.rs` | **Done (M1)** | |
| 4.1 `client`/`desktop-host` dev-dependency on `daemon` | **Gated `cfg(windows)` (M1)** | Restore it **last** (A7), not first as old M3.1 does. |
| 4.2 `credman/src/lib.rs` | **Done (M1.2)** | `credman::keychain::{read_blob,write_blob,delete_blob}` exist, with the Unix flock lock. |
| 4.3 `spawn.rs` | Correct | `std::os::windows::process::CommandExt` at L6. → A1 |
| 4.3 `paths.rs` | Correct, and worse than the row says | On a Mac the base falls back to `~/.local/share`, not Application Support (L33). There is no file mode on the token (L140). → A2 |
| 4.3 `fsid.rs` | Correct | Win32 only, with no cfg. → A2 |
| 4.3 `attachments.rs` | **Incomplete** | `FileExt` at L20 and the test-only `FileTimesExt` at L2105. **Missing row:** `GetDiskFreeSpaceExW` at L233. Reuse the `statvfs` pattern of `desktop-host/src/speech/model.rs:119`. → A2 |
| 4.3 `account_quota.rs` | Correct (L563–598) | → A2 |
| 4.3 `worktrees.rs` | Correct (L10, L47–49) | `tests/worktrees.rs` is entirely `cfg(windows)`. → A2 |
| 4.3 `win/cred.rs` | Correct, **with a new constraint** | The Unix `resolve()` must equal `desktop-host/src/device_keys.rs:329`'s POSIX `resolve()` byte for byte, so the daemon and the desktop share Keychain namespaces. Other users: `cli.rs:605`, `setup.rs:289` (a missing row) and `account_quota.rs:598`. → A3 |
| 4.3 `remote_identity.rs` | Correct (L19, L170) | Reuse the `gethostname` approach of `desktop/src/ui/shell/pair_pc.rs:93`. → A3 |
| 4.3 `remote_host.rs` | Correct (L997) | → A3 |
| 4.3 `import.rs` | Correct (L15, L72) | → A3 |
| 4.3 `cli.rs` | Correct | Runtime platform at L506. `npm_codex` is win32-only at L548. `.exe` names at L692–746. `taskkill` at L997 and L1065. `process_gone` at L1215. `rundll32` at L1239. → A4 |
| 4.3 `providers/claude.rs` | Correct (L734, L749: `whoami`, `icacls`) | → A4 |
| 4.3 `providers/codex.rs` | **Stale** | `codex_config(options, cfg!(windows))` is already parameterised (L577). The real gap is `cli.rs`'s `npm_codex`. |
| 4.3 `main.rs` | **Wrong detail** | The subcommands are `provision` (L29) and `accept-worker` (L32), and they call `daemon::win::{logon::provision, acceptance::accept_worker}`. → A5 |
| 4.3 `project_checks.rs`, `project_review_policy.rs`, `project_review_runtime.rs` | Correct | `project_review_policy.rs:339` already refuses off Windows. → A5 |
| 4.3 Portable-type importers | Correct | `protect`, `account_handlers`, `account_runtime`, `bots`, `m5`, `project_review_cli`, `relay_identity`, `setup`, `startup` all import `crate::win::*`. **Missing:** `startup.rs:614` hard-wires `WindowsNative`. → A5 |
| 4.3 `win/*` | Correct | `win/boundary.rs` mixes portable types (`BoundaryError`, `PolicyReceipt`, `WorkerBoundary` over `dyn WorkerNative`) with `WindowsNative` (L1202). → A5 |
| **Missing row:** `runner.rs:411` `mark_from_internet` | Already `cfg(windows)` | The Mac equivalent (the `com.apple.quarantine` xattr) is deferred to M3.x. No M3a change. |
| **Missing:** files new since 2026-11-29 | Portable in source | `remote_sign_in.rs`, `native_browser_*.rs`, `vault_host_broker.rs`, `worker_boundary_host.rs`, `diagnostics.rs`, `google.rs`. Their tests have Windows fixtures. → A6 |
| 4.5 `daemon/tests` | **Stale counts** | 123 files. 15 are wholly `cfg(windows)`, including `fsid`, `worktrees` and `cred_roundtrip`, which should run on macOS. 29 ungated files carry Windows-isms (`.exe`, `C:\`, PowerShell). `tests/common/mod.rs:268` starts `tjommie-daemon.exe`. |
| 4.4 `desktop-host` rows | **Done for M1/0.7.x** except feature rows | `tray` (0.7.C1), `login_item` (0.7.L1), `notify` (M1.3), single instance, `pdf`, `links` and `crash` are done. Still to do: `daemon_process.rs` (M3.4: `kill_tree` is a no-op off Windows, and the paths use `.exe` and `LOCALAPPDATA`), plus `browser`/`media`/`speech`/`updater` (M3.5–M3.8). |
| 4.6 `ci.yml` | **Changed** | `rust-macos-client` (macos-15) runs clippy and tests for protocol, transport, client, credman, desktop-host and desktop, with an ephemeral keychain. `scripts/workflows.test.ts` pins this set. |
| §6 M2.M3 keymap | Partly done | ⌘ Zoom, ⌘B and ⌘Q are bound on macOS (`keymap.rs:155`). There are no `Deny`/`OpenSettings` actions, and `Approve` is handled only inside a focused card (`ui/chat/approval.rs:460`). |
| §6 M2.S1 | **Done** (0.7.C1, K0.5) | The status item is `desktop-host/src/shell/tray.rs`. Track B doesn't change it. |

## 3. Tasks

**Shared rules for every task:**
- Windows code is unchanged or moved verbatim. New code sits behind `cfg(unix)` or `cfg(target_os = "macos")`, or a runtime `Chrome::Mac`.
- The Windows CI (`ci.yml` `rust`, `check`) stays green.
- No `any` in TypeScript.
- A task with a user-visible change hands its `CHANGELOG.md` line to the controller, who adds it in the same merge.
- `cargo` runs from inside `tjommie-rs/`. On Linux, use `CARGO_TARGET_DIR` outside the checkout.

**Verification key:**
- **L:** Linux (`cargo check`/`tree`).
- **W:** Windows CI.
- **M:** macOS CI.
- **R:** a real Mac (the Paseo Mac host or the owner).

### Track A — M3a: the daemon on macOS

#### A1 — Gate the daemon's manifest and its process spawning (S)
- **Branch:** `dev`. **Depends on:** nothing.
- **Files:**
  - `crates/daemon/Cargo.toml`
  - `crates/daemon/src/spawn.rs`
  - `crates/desktop/tests/pins.rs`
  - `Cargo.lock`
- **Change:**
  - Move `windows` (deps and dev-deps) under `[target.'cfg(windows)']`. Add `libc = "0.2"` under `cfg(unix)`.
  - `spawn.rs`: `CommandExt` and `creation_flags` go under `cfg(windows)`.
    - On Unix, `NoWindowCommand` still records `flags`, so tests read the same value.
    - Every child gets `process_group(0)`. This is the daemon's single spawn point, so a stop can `killpg` the whole tree (A4).
  - `pins.rs`: add `daemon` to the manifests that must keep Windows crates behind `cfg(windows)`, and update its doc line 78.
- **Tests:**
  - `pins.rs` covers the daemon.
  - A `spawn` unit test asserts that a Unix child leads its own process group (`cfg(unix)`, `getpgid(child) == child`).
- **Acceptance:**
  - `cargo tree -p daemon --target aarch64-apple-darwin -e normal,dev` has no `windows*` crate.
  - Windows CI is green.
  - **SP1:** `cargo check -p daemon --all-targets` on Linux yields the per-file error census, attached to the PR, which confirms the A2–A5 file split.
- **Verify:** L, W.

#### A2 — POSIX file identity, data root and attachments (M)
- **Branch:** `mac/m3a`. **Depends on:** A1.
- **Files:**
  - `crates/daemon/src/{paths,fsid,attachments,account_quota,worktrees}.rs`
  - `crates/daemon/tests/{paths,fsid,attachments,account_quota,worktrees}.rs`
- **Change:**
  - `paths.rs`:
    - On macOS, the base is `$HOME/Library/Application Support` (folder `Tjommie`, or `Tjommie-rs` in debug), matching `desktop-host/src/identity.rs:179`.
    - On Unix, the token is created `0o600` and the root `0o700`.
  - `fsid.rs`: under `cfg(unix)`, identity is `(dev, ino)`, `real_path` is `canonicalize`, and the ancestor walk keeps `same_location`/`is_within` semantics. Canonicalise both sides, because `/var` is `/private/var` on macOS.
  - `attachments.rs`:
    - Under `cfg(unix)`, use `read_at`/`write_at`.
    - Free space comes from `statvfs`.
    - The test's `FileTimesExt` goes under `cfg(windows)`.
  - `account_quota.rs`: Unix `lstat`/`identity_of` through `symlink_metadata` and `MetadataExt`.
  - `worktrees.rs`: a Unix symlink check in place of the reparse point. The Unix env allowlist adds `HOME`, `SHELL`, `USER`, `TMPDIR` and `LANG`.
- **Tests:**
  - Remove the whole-file `cfg(windows)` from `fsid.rs` and `worktrees.rs`; add Unix cases (a swapped file has a new inode, a symlink escape is refused).
  - `paths` checks the Mac base and the modes.
- **Acceptance:** no compile errors in these files (Linux census filtered to them), and Windows CI is green. The full suite runs in A6.
- **Verify:** L, W; M in A6.

#### A3 — Credentials, namespaces, host identity and LAN addresses (M)
- **Branch:** `mac/m3a`. **Depends on:** A1.
- **Files:**
  - `crates/daemon/src/win/cred.rs`
  - `crates/daemon/src/{import,remote_identity,remote_host}.rs`
  - `crates/credman/src/lib.rs`
  - `crates/desktop-host/src/device_keys.rs` (its non-Windows `resolve` only)
  - `crates/daemon/tests/{cred_roundtrip,import,remote_identity,remote_host,relay_identity}.rs`
- **Change:**
  - `win/cred.rs` backends:
    - Windows `Cred*W` is unchanged.
    - macOS uses `credman::keychain` inside `credman::locked`. Keychain calls leave the async workers, the way `device_keys::off_the_workers` does (`block_in_place` on a multi-thread runtime), so a Keychain dialog never stalls the daemon.
    - Other Unix returns `Unavailable`.
  - Move the POSIX `resolve()` into `credman` (for example `credman::posix_root`), used by the daemon and by `device_keys.rs`, so the namespaces match.
  - `is_production_root()` protects `~/Library/Application Support/Tjommie`.
  - `CredentialError`'s text names "macOS Keychain" on a Mac.
  - `import.rs` uses `paths::data_root_from` in place of `LOCALAPPDATA`.
  - `remote_identity.rs`:
    - `host_name()` through `libc::gethostname`, with `.local` trimmed and a fallback of "This Mac".
    - The error text is platform-aware.
  - `remote_host.rs`: `lan_addresses()` through `getifaddrs`, keeping interfaces that are up, not loopback, and IPv4.
- **Tests:**
  - `cred_roundtrip` runs on macOS against CI's ephemeral keychain.
  - A test proves the daemon's and the desktop's namespaces are equal for the same root.
  - `remote_host` returns at least one address, or empty on a runner with none (a pinned fixture for the filter).
- **Acceptance:** the same as A2. On Windows, `resolve` is unchanged (its tests are byte-identical).
- **Verify:** L (except the Keychain), W; M in A6.

#### A4 — Provider CLI discovery, process-tree stop and opening URLs (L)
- **Branch:** `mac/m3a`. **Depends on:** A1.
- **Files:**
  - `crates/daemon/src/cli.rs`
  - `crates/daemon/src/providers/{claude,codex}.rs`
  - `crates/daemon/tests/common/mod.rs`
  - `crates/daemon/tests/{cli,cli_worker,providers_claude,providers_claude_parse,providers_codex,providers_codex_parse}.rs`
- **Change:**
  - `cli.rs`:
    - runtime `darwin` with `arm64`/`x64`, and `npm_codex` for `@openai/codex-darwin-<arch>`;
    - Unix names without `.exe`;
    - search paths `PATH`, `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin` and `~/.npm-global/bin`;
    - `kill_tree` and `kill_tree_and_wait` send `killpg(SIGKILL)` to the process group A1 creates, then wait on `process_gone` (`kill(pid, 0)` with `ESRCH`);
    - `open_url` runs `/usr/bin/open` through `spawn::command`;
    - `system32()` goes under `cfg(windows)`.
  - `providers/claude.rs`: `restrict_session_folder` sets mode `0o700` on Unix.
  - `tests/common/mod.rs`: the daemon binary through `env!("CARGO_BIN_EXE_tjommie-daemon")`, and per-OS shells and fixture names.
- **Tests:**
  - CLI discovery with fixture installs laid out per OS.
  - A tree-kill test: a `sh` parent with a sleeping grandchild has no live PIDs after the stop.
  - The Claude session folder is `0700`.
- **Acceptance:** the same as A2.
- **Verify:** L, W; M in A6.

#### A5 — Isolation types, startup and the refusing entry points (L)
- **Branch:** `mac/m3a`. **Depends on:** A1 (and the SP1 census).
- **Files:**
  - `crates/daemon/src/win/{mod,boundary,acl,worker}.rs` (and `logon`, `acceptance`, `diag`, `policy_observer` only to add `cfg`)
  - `crates/daemon/src/{main,startup,protect,project_checks,project_review_runtime,project_review_policy}.rs`
  - `crates/daemon/tests/{bots,setup,startup,main,protect,accept_worker_refused,project_checks,project_checks_host,project_checks_stop,project_review_runtime,project_review_policy,project_review_cli,project_review}.rs`
- **Change:**
  - Keep the module paths (`crate::win::acl::BotHome` and the rest), so callers don't change.
  - `win/mod.rs` gates `logon`, `acceptance`, `diag` and `policy_observer` on `cfg(windows)`.
  - In `boundary`, `acl` and `worker`, the portable types compile everywhere, and the Win32 implementations (`WindowsNative`, `WindowsLaunch`, ACL calls) are `cfg(windows)`.
  - `startup.rs`: under `cfg(not(windows))`, `real_providers` builds `SystemCli` directly, with no `host_boundary` and no `review_worker`. That is today's "isolation not set up" path, so reviews and checks refuse with the existing `*_isolation_unavailable` reasons, and the Login Vault stays fail-closed.
  - `protect.rs`: Unix applies `chmod 0o700` in place of ACLs.
  - `main.rs`: off Windows, `provision` and `accept-worker` exit non-zero with "Worker isolation isn't available on macOS yet. Agents run under your macOS user account; Login Vault and Project Review stay off."
  - `project_review_runtime.rs`: the reparse-point, PowerShell and `git.exe` helpers go under `cfg(windows)`, and it fails closed off Windows.
  - `project_checks.rs`: Unix env allowlist.
- **Tests:**
  - `accept_worker_refused` and `main` assert the macOS message and exit code.
  - `startup` asserts there is no worker boundary off Windows and that a review is refused with `review_isolation_unavailable`.
- **Acceptance:** the same as A2. On Windows, `startup` still installs `WindowsNative` (its existing tests are unchanged).
- **Verify:** L, W; M in A6.

#### A6 — The whole daemon suite and clippy pass on macOS (M)
- **Branch:** `mac/m3a`. **Depends on:** A2–A5 and request CI-2.
- **Files:** the rest of `crates/daemon/tests/*` with Windows fixtures (`team_deletion`, `team_snapshots`, `remote_sign_in`, `diagnostics`, `bot_guards`, `provider_fixtures`, `account_runtime`, `attachments` leftovers), plus small fixes in `crates/daemon/src/**` that the macOS compile still flags. Those fixes are coordinated: A2–A5 have finished.
- **Acceptance:** on macOS CI (`mac-dev.yml` on `mac/m3a`):
  - `cargo clippy -p daemon --all-targets -- -D warnings` passes, and with `--features provider-fixtures` too;
  - `cargo test -p daemon --locked --no-fail-fast` passes, and with `--features provider-fixtures` too.

  Windows CI is green. Tests that are Windows by nature stay `cfg(windows)` with a one-line reason.
- **Verify:** M, W.

#### A7 — Restore the daemon dev-dependencies; run the client's and host's daemon-backed tests on a Mac (M)
- **Branch:** `dev`, after `mac/m3a` has merged. **Depends on:** A6, CI-1 and B4 (shared `desktop-host/Cargo.toml`).
- **Files:**
  - `crates/client/Cargo.toml`
  - `crates/desktop-host/Cargo.toml`
  - `Cargo.lock`
  - `crates/client/tests/{local,remote_lan}.rs`
  - `crates/desktop-host/tests/{hosts,host_bridge,remote_hosts_lan,remote_dialer_race}.rs`
- **Change:**
  - `daemon` goes back to unconditional `[dev-dependencies]`.
  - Drop `#![cfg(windows)]` from the listed tests where nothing Windows-only remains.
  - Keep `browser_*`, `vault_*`, `media_viewer`, `sleep_timer`, `measure_hold`, `daemon_process`, `e2e_restart` and `cred_probe` gated, each with a comment naming the M3 task that frees it.
- **Acceptance:** `cargo test --workspace --locked --no-fail-fast` passes on macos-15 under CI-1's final form, and Windows is green.
- **Verify:** M, W.

#### A8 — The daemon runs on a real Mac (S, verification only)
- **Depends on:** A6.
- **Steps:**
  - On the Paseo Mac host: `cargo run -p daemon --bin tjommie-daemon -- --dev` with `TJOMMIE_HOME` set to a temporary folder.
  - `/health` answers on 47200.
  - A provider-fixtures turn runs from start to finish.
  - If `claude` is installed, a real turn runs and Stop leaves no child (`pgrep -g`).
  - The Keychain write and read is checked under the dev namespace.
- **Output:** a short report. No repo change.
- **Verify:** R.

### Track B — Mac menus, Settings window and Dock badge

#### B1 — Approve and Deny reach the open chat's waiting approval (M)
- **Branch:** `dev`. **Depends on:** nothing.
- **Files:**
  - `crates/desktop/src/keymap.rs`
  - `crates/desktop/src/ui/chat/approval.rs`
  - `crates/desktop/src/ui/chat/tests.rs`
- **Change:**
  - Add the `Deny` action.
  - The card handles `Deny` next to `Approve` (`approval.rs:460`), using the same `respond` path.
  - Add `pub fn answer_open_chat(decision, window, cx) -> bool`. It answers the oldest waiting approval of the chat on screen and does nothing (returns `false`) when there is none. The menu uses it when the focus isn't on a card.
  - No new Windows binding.
- **Tests:**
  - With a card focused, `Deny` denies.
  - With the composer focused, `answer_open_chat` answers the oldest approval.
  - With no approval waiting, it does nothing.
- **Acceptance:** Windows behaviour is unchanged (the existing approval tests pass), and `check-guarded.ps1` passes.
- **Verify:** W, M.

#### B3 — A separate Settings window on a Mac, plus the footer gear (L)
- **Branch:** `dev`. **Depends on:** nothing.
- **Files:**
  - `crates/desktop/src/ui/settings/window.rs` (new)
  - `crates/desktop/src/ui/settings/mod.rs`
  - `crates/desktop/src/ui/shell/{route,sidebar,mod}.rs`
- **Change:**
  - `actions!(settings, [OpenSettings])` lives in `window.rs`, to keep `keymap.rs` out of this task.
  - `open_or_focus(section, account_link, cx)` opens a single window with `gpui_kit::open_window`, following the pattern of `ui/vault_entry.rs:273`:
    - the backdrop is `style::window_background(cx)`;
    - there is generous top spacing below the traffic lights;
    - it hosts `settings::screen`.
  - Under `Chrome::Mac`:
    - `navigate(Route::Settings | Route::Account)` sets a Settings-window route and opens or focuses the window, and the main pane keeps its route. This covers the 129 `navigate` call sites, so deep links from the setup banner and limit notices land in the window.
    - The sidebar drops "Settings" from the top navigation.
    - A gear icon button sits beside the host switcher (`sidebar.rs` `host_menu`), with a tooltip "Settings".
  - Windows keeps its in-window Settings.
- **Tests** (view tests with `Chrome::Mac` forced, so they run on every OS):
  - a second open focuses the same window and doesn't make a new one;
  - `Route::Account{action}` opens Accounts with the action;
  - closing clears the handle;
  - under `Chrome::Windows`, the in-window route is unchanged.
- **Acceptance:** under `Chrome::Mac`, the top navigation has 4 items, the gear and `OpenSettings` open one window, and Windows is unchanged.
- **Changelog:** "On a Mac, Settings now opens in its own window, from ⌘, or the gear beside the PC switcher."
- **Verify:** W (logic), M, R (look).

#### B2 — The native macOS menu bar (M)
- **Branch:** `dev`. **Depends on:** B1, B3 and SP4.
- **Files:**
  - `crates/desktop/src/menus.rs` (new)
  - `crates/desktop/src/app.rs`
  - `crates/desktop/src/lib.rs`
- **Change:** under `cfg(target_os = "macos")`, call `cx.set_menus` (gpui-pre 0.3.12 has `set_menus`, `MenuItem::{action, os_submenu, separator}` and `SystemMenuType`).
  - **Tjommie menu:**
    - About Tjommie (Settings → About)
    - Check for Updates… (the existing 0.7.U1 check)
    - Settings… ⌘,
    - Pair with a PC…
    - Services
    - Hide ⌘H, Hide Others ⌥⌘H, Show All
    - Quit ⌘Q (the existing `QuitApp`)
  - **Edit:** Undo, Redo, Cut, Copy, Paste and Select All, as `OsAction`s (gpui-kit's input actions).
  - **View:** Zoom In, Zoom Out, Actual Size, Show Browser.
  - **Agent:** New Agent… ⌘N, New Room… ⇧⌘N, Approve ⌘↩, Deny ⌘⌫ (scope per Q5).
  - **Window:** Minimize ⌘M, Zoom, Bring All to Front.
  - The menu bindings are Mac-only, in `menus::bindings()`.
    - `cmd-enter` → `Approve` and `cmd-backspace` → `Deny` are bound **outside text fields** (`!Input`), so ⌘⌫ still deletes to line start while typing.
    - Global handlers call `approval::answer_open_chat`.
  - Every handler is `guarded`.
- **Tests** (unit, macOS-only where they touch GPUI menus):
  - the menu tree's names and order;
  - each item's action;
  - inside an `Input`, ⌘⌫ is not `Deny`;
  - ⌘, dispatches `OpenSettings`.
- **Acceptance:** the menu bar shows Tjommie, Edit, View, Agent and Window; ⌘↩ and ⌘⌫ answer the open chat's approval; ⌘, opens Settings. Windows gets no menus and no new bindings.
- **Changelog:** "On a Mac, Tjommie has a full menu bar, including an Agent menu: Approve (⌘↩) and Deny (⌘⌫)."
- **Verify:** M, R.

#### B4 — The Dock badge counts approvals waiting for you (S–M)
- **Branch:** `dev`. **Depends on:** nothing in code. It is scheduled in wave 3 to avoid `Cargo.lock` clashing with A1 and `desktop-host/Cargo.toml` clashing with A7.
- **Files:**
  - `crates/desktop-host/src/shell/dock.rs` (new)
  - `crates/desktop-host/src/shell/mod.rs`
  - `crates/desktop-host/Cargo.toml` (`objc2-app-kit` features `NSApplication`, `NSDockTile`)
  - `Cargo.lock` if it changes
  - `crates/desktop/src/services.rs`
- **Change:**
  - `badge_label(count) -> Option<String>` is pure: `0` gives `None`; up to 99 gives the number; above that, "99+".
  - `set_badge(count)`:
    - on macOS, `NSApplication::sharedApplication(mtm).dockTile().setBadgeLabel(...)` on the main thread, getting `mtm` the way `tray.rs` does;
    - a no-op elsewhere.
  - `services.rs` watches the app state:
    - the count is the agents of the active host in `BotState::Waiting`, per Q4;
    - it updates on every change;
    - it clears on disconnect, on a host switch and on quit.
- **Tests:**
  - `badge_label` cases (all OSes).
  - A services test that the count follows waiting agents and clears on disconnect, through a seam that replaces the setter.
- **Acceptance:** the Dock shows the exact count live, including for the PC's agents, and clears when none wait. Nothing changes on Windows.
- **Changelog:** "On a Mac, the Dock icon shows how many approvals are waiting for you."
- **Verify:** W (logic), M, R.

#### B5 — Acceptance on a real Mac and on Windows (S, verification only)
- **Depends on:** B1–B4.
- **Steps:**
  - Ask devOps for a `dev-<version>` tag build.
  - Run the B2, B3 and B4 acceptance on the Mac:
    - ⌘⌫ in the composer deletes text and denies nothing;
    - ⌘↩ approves only when an approval waits;
    - the badge clears on resolve and on quit.
  - A Windows element probe shows 0 differences from 0.7.2, as was done for 0.7.1.
- **Verify:** R, W.

## 4. Parallelization map

The controller owns `CHANGELOG.md` and merges. The spikes edit no files.

| Wave | Agents (≤ 5) | Files each one alone touches | Lands on |
|---|---|---|---|
| 1 | A1 · B1 · B3 · (SP2–SP4 on the Mac host, no edits) | A1: `daemon/Cargo.toml`, `daemon/src/spawn.rs`, `desktop/tests/pins.rs`, `Cargo.lock` — B1: `keymap.rs`, `ui/chat/{approval,tests}.rs` — B3: `ui/settings/{window,mod}.rs`, `ui/shell/{route,sidebar,mod}.rs` | `dev` |
| 2 | A2 · A3 · A4 · A5 · B2 | A2: `paths`, `fsid`, `attachments`, `account_quota`, `worktrees` (+ their tests) — A3: `win/cred.rs`, `import`, `remote_identity`, `remote_host`, `credman/src/lib.rs`, `desktop-host/src/device_keys.rs` (+ tests) — A4: `cli.rs`, `providers/{claude,codex}.rs`, `tests/common/mod.rs` (+ tests) — A5: `win/{mod,boundary,acl,worker,…}`, `main`, `startup`, `protect`, `project_checks`, `project_review_{runtime,policy}` (+ tests) — B2: `menus.rs`, `app.rs`, `lib.rs` | A2–A5 → `mac/m3a`; B2 → `dev` |
| 3 | A6 · B4 | A6: the remaining `daemon/tests/*` + flagged `daemon/src` fixes — B4: `desktop-host/src/shell/{dock,mod}.rs`, `desktop-host/Cargo.toml`, `Cargo.lock`, `desktop/src/services.rs` | A6 → `mac/m3a`, then `mac/m3a` → `dev` with CI-1 |
| 4 | A7 · A8 (R) · B5 (R/W) | A7: `client/Cargo.toml`, `desktop-host/Cargo.toml`, `Cargo.lock`, the listed client and host tests | `dev` |

**Notes on the map:**
- In wave 2, A2–A5 can't run the daemon's tests until all four have landed, because the crate compiles as one unit. Each one proves "no errors in my files" with the Linux census, plus Windows CI. A6 is the integration.
- The `Cargo.lock` holders run in waves 1, 3 and 4, one per wave.

## 5. CI changes: requests to the devOps agent

None of the tasks edits `.github/workflows/`.

1. **CI-2 (before A6, on `mac/m3a`).**
   - In `mac-dev.yml`, add a `daemon` job on **macos-15**, following the 0.7.K0.7 runner rule.
   - The job runs:
     - `cargo clippy -p daemon --all-targets -D warnings`, plain and with `--features provider-fixtures`;
     - `cargo build -p daemon --bin tjommie-daemon`;
     - `cargo test -p daemon --locked --no-fail-fast`, plain and with `--features provider-fixtures`.
   - Use the same ephemeral-keychain step as `rust-macos-client`, and `MACOSX_DEPLOYMENT_TARGET=15.0`.
   - It may be red until A6. It gives feedback; it isn't a gate.
   - Update `scripts/workflows.test.ts` to match.
2. **CI-1 (lands with `mac/m3a` → `dev`).**
   - In `ci.yml` `rust-macos-client`, add `-p daemon` to `CLIPPY` and `TEST`.
   - Add the daemon's provider-fixtures clippy and test steps, and `cargo build -p daemon --bin tjommie-daemon` (and its fixtures build) before the tests, as the Windows job does at L106 and L115.
   - Raise `timeout-minutes` if cold runs need it.
   - Update `scripts/workflows.test.ts`, which pins this job's set.
   - **After A7:** switch the job to `cargo clippy --workspace --all-targets` and `cargo test --workspace --locked --no-fail-fast`.
3. **CI-3.** In `mac-dev.yml` `client-crates`, add `-p daemon` to `CRATES`, for the newer-macOS signal on `macos-latest`.
4. **CI-4 (Track B).** Run a `dev-<version>` build to Drive for B5, and the Windows element probe against 0.7.2.
5. **No change** to `release.yml` or `dev-drive-builds.yml` in M3a. Bundling `tjommie-daemon` into the `.app` belongs to M3.1–M3.4 (§7).
6. **Optional (Q7).** An `ubuntu-latest` job running `cargo check -p daemon --all-targets`, so agents on Linux get the same signal.

## 6. Risks and spikes (run first)

| ID | Where | Risk | Spike / mitigation |
|---|---|---|---|
| SP1 | L, in A1 | The A2–A5 split misses files, so parallel tasks collide. | The census after A1; reassign stray files before wave 2. |
| SP2 | R | The daemon is a separate ad-hoc-signed binary. Keychain may prompt for it on every update, with no window open, and items written by the desktop prompt the daemon. | On the Mac: build the daemon, write and read a key, rebuild (the cdhash changes), and read again. Record the prompts. This decides Q3 before M3.1–M3.4. |
| SP3 | R | The macOS 15 firewall and Local Network privacy for the daemon's LAN listener (47201 dev, 47101 production), and for phone pairing. | On the Mac: start the dev daemon and pair the Android app over LAN. Record any prompt. This feeds M3.4. |
| SP4 | R | GPUI menu key equivalents beat text-field bindings, so ⌘⌫ denies while the user types. And: does `set_badge` from GPUI's main thread work? | On the Mac, a scratch build with a menu bound to ⌘⌫ and ⌘↩: type in the composer and check the binding order. Call `dockTile().setBadgeLabel`. This blocks B2's merge. |
| R1 | A2 | Temporary paths are symlinks on macOS (`/var` → `/private/var`), and APFS may be case-sensitive or not. | Compare `(dev, ino)` and canonicalised paths, never raw strings. Tests use canonical temporary roots. |
| R2 | A4 | `process_group(0)` for every child: Ctrl-C in a terminal no longer reaches children. | The daemon already kills its trees on stop. This is documented in `spawn.rs`. |
| R3 | A3 | A Keychain dialog blocks a Tokio worker. | Calls leave the workers (the pattern of `device_keys::off_the_workers`). CI uses the ephemeral keychain. |
| R4 | all | Windows behaviour drifts. | Code moves are verbatim; new code is behind cfg. Windows CI runs the full and e2e suites; B5 runs the element probe. |
| R5 | B3 | Settings code reads the main window's route. With 129 navigate sites, a deep link lands in the wrong window. | Settings sections read the Settings route. A test covers every `Route::Account` action under `Chrome::Mac`. |
| R6 | A6 | macOS CI time grows (GPUI plus the daemon). | Track cold runs; devOps may add a pinned `rust-cache`. |

## 7. How M3a sets up M3.0 and M3.1–M3.4 (sketch only)

- **M3.1–M3.4, "This Mac" agents without the browser:**
  - `desktop-host/src/daemon_process.rs`:
    - the binary is `tjommie-daemon` with no `.exe`;
    - the packaged path is `Contents/Resources/daemon/tjommie-daemon`;
    - the dev path is `target/debug/tjommie-daemon`;
    - Unix `kill_tree` with `killpg`, reusing A4's helpers.
  - `live::remote_only()` becomes false on a Mac that has its daemon.
  - The host switcher lists "This Mac" beside the paired PCs, and "Pair with a PC" stays first-class.
  - The daemon is bundled into the dev and release `.app` (devOps requests).
  - Settings and Diagnostics get an "isolation not available on macOS yet" row, and Logins and Project Review explain why they're off. The daemon refusals already exist after A5.
  - Android↔Mac pairing over LAN and relay works once SP3 is resolved.
  - The daemon's Keychain posture is settled by Q3 and SP2.
  - M3a supplies:
    - the data root under Application Support, shared with the desktop (the desktop passes `TJOMMIE_HOME`);
    - matching Keychain namespaces (A3);
    - `gethostname` and `getifaddrs` for pairing (A3);
    - fail-closed review and vault behaviour (A5);
    - full CI (A7).
- **M3.0, first start: start fresh or import:**
  - On the first local daemon start, the Mac asks the user to choose.
  - "Import" asks a paired daemon, over the existing Noise channel, for an export of agents, settings, routines and chat history. Accounts and saved logins are never copied; the Mac signs in again.
  - Attachments reuse the 0.6.1 upload path.
  - M3a supplies:
    - a clean empty data root on the Mac (A2's `paths`);
    - the same schema on both sides (one crate);
    - the namespace parity that keeps "never copy secrets" checkable.
  - The protocol and its tasks come from the owner's planned pass before M3 begins.

## 8. Open questions for the owner (each with a recommendation)

1. **Q1 — Integration branch.** Should A2–A6 land on `mac/m3a` and merge to `dev` only when the daemon is green on macOS? **Recommended: yes.** `dev` stays testable, and `mac-dev.yml` already builds `mac/**`.
2. **Q2 — `cfg(unix)` or `cfg(target_os = "macos")` for POSIX code?** **Recommended: `cfg(unix)`, with the Keychain macOS-only.** Off a Mac, credentials say "unavailable". This is not a Linux product; it only lets agents on Linux compile-check the daemon.
3. **Q3 — The daemon's secrets on macOS.** The choice is the login Keychain (like Credential Manager, but the ad-hoc-signed daemon may prompt "Always Allow" after each update) or a `0600` file. **Recommended: Keychain**, confirmed by SP2 before M3.4. Revisit if SP2 shows prompts with no window open.
4. **Q4 — What the Dock badge counts.** **Recommended:** agents of the active host waiting on an approval (`Waiting`). It doesn't count "needs setup", and it doesn't count other PCs, which aren't connected.
5. **Q5 — Agent menu scope now.** **Recommended:** New Agent, New Room, Approve, Deny and Show Browser now. Always Allow (⌥⌘↩), Pause/Resume (⇧⌘P), Agent Settings (⌘I) and ⌘1–⌘4 come later.
6. **Q6 — Show Browser key on a Mac.** **Recommended:** the menu shows ⇧⌘B as designed, and the ⌘B shipped in 0.7.0 keeps working as an unlisted alias.
7. **Q7 — A Linux check-only CI job for the daemon.** **Recommended: no for now.** Agents run the check locally; ask again if cross-platform breakage repeats.

## 9. Verification end to end

- **Per task:** as listed in §3.
- **The gates:**
  - Windows CI (`rust`, `check`, e2e) is green on every merge.
  - `mac-dev.yml` daemon job: green at A6.
  - `ci.yml rust-macos-client` with the daemon: green at the `mac/m3a` → `dev` merge.
  - `--workspace` on macOS: green at A7.
- **Real devices:** A8 (the daemon on a Mac), B5 (a `dev-<version>` build on the Mac and the Windows element probe). Releases remain the owner's call.

**Not verified here:**
- No macOS compile: Linux can't check `daemon` until A1, and nothing Mac-only ran.
- GPUI menu and key-equivalent behaviour on a real Mac (SP4).
- Keychain prompts for the daemon (SP2).
- The 129 `Route::Settings` call sites, which were counted but not each read.
- Whether `objc2-app-kit`'s `NSApplication`/`NSDockTile` features change `Cargo.lock`.

## 10. Owner decisions (2026-12-08)

- **Q1–Q7:** all as recommended. That means:
  - an integration branch;
  - `cfg(unix)`, with the Keychain macOS-only;
  - the Keychain for the daemon's secrets, after SP2;
  - the badge counts `Waiting` agents of the active host;
  - the Agent menu has New Agent, New Room, Approve, Deny and Show Browser;
  - ⇧⌘B shown, with ⌘B as an alias;
  - no Linux CI job.
- **Branching** (this replaces "Lands on" in §1 and §4):
  - All work, Track A and Track B, lands on the integration branch `mac/m3a`, created from `dev` by the devOps agent.
  - Track A works on `mac/m3a-engine`. Track B works on `mac/m3a-ui`.
  - Each merges into `mac/m3a` after the controller's review.
  - `mac/m3a` merges into `dev` only when the Mac gates pass.
  - A7 runs on `mac/m3a`, after A6.
- **Who does the work:**
  - Track A: an OpenCode swarm led by a Swarm Commander.
  - Track B (all UI work): a Sonnet 5.5 (high) UI lead with its own OpenCode swarm. The lead guides the swarm, and reviews and tests the UI work before the controller's review.
