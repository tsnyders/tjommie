# macOS Port Implementation Plan: Tjommie Rust Desktop App & Daemon

- **Status:** Approved by the owner, 2026-11-29 (all remaining decisions finalized, 2026-11-30).
- **Scope:** Port the Rust workspace in `tjommie-rs/` (`protocol`, `transport`, `client`, `credman`, `daemon`, `desktop-host`, `desktop`, version `0.6.0`, Rust edition `2024`, toolchain `1.97.1` pinned in `tjommie-rs/rust-toolchain.toml`) to **macOS 15 (Sequoia) and later** (`MACOSX_DEPLOYMENT_TARGET=15.0`, `LSMinimumSystemVersion` `15.0`), land native macOS Aegis chrome/menus/Settings/Notch, add the switchable **Kiln** (Glass) theme for macOS and Windows 11, and integrate CI, packaging, and releases.
- **Out of scope:** The Android companion app (`packages/mobile`) and iOS companion app, except verifying that the existing Android companion pairs with and connects to a macOS Tjommie host over LAN and relay without protocol changes.
- **Workspace rules (`AGENTS.md`):** No `any` in TypeScript; every user-visible change adds a plain-English entry under `## Unreleased` in `CHANGELOG.md` in the same PR; release builds run on GitHub Actions only (never packaged locally for release); run `cargo` from inside `tjommie-rs/` so `rust-toolchain.toml` applies.

---

## 1. Executive Summary

Tjommie's core protocol and networking crates (`protocol`, `transport`, `client`) are already 100% platform-independent, and the GPUI UI layer (`gpui-pre =0.3.12` + `gpui-kit` rev `39ab849a93b5f15507b969164d49891db8d5b470`) is macOS-first via Metal/AppKit. The workspace does not compile on macOS today because `windows` (`0.62.2`) and `webview2-com` (`=0.39.1`) are unconditional `[dependencies]` and `[dev-dependencies]` in `credman`, `daemon`, `desktop-host`, and `desktop`, with minimal `cfg(windows)` gating.

With the owner's approvals on 2026-11-29, execution proceeds across **three sequential macOS phases** plus an **independent cross-platform theme track (Track K)**:

1. **Track K — Kiln (Glass) Theme (Cross-platform; *can land on Windows 11 first, ahead of or in parallel with Phase 1*):** Aegis remains the default theme, and **Kiln** (`design/macos/glass/direction-2.html`, final tokens in `design/macos/glass/kiln-tokens.json`) ships as a second switchable theme in Settings → Appearance on macOS and Windows 11 using today's GPUI (`WindowBackgroundAppearance::Blurred` on macOS, `MicaAltBackdrop` on Windows 11, `Opaque` on Windows 10 and whenever OS transparency is reduced — translucent fills over a single whole-window backdrop, no in-window blur). Because its schema, alpha-composited WCAG AA checks, Windows 11 MicaAlt backdrop, and Settings switcher have zero macOS dependencies, Track K can ship on Windows 11 immediately and macOS inherits it automatically.
2. **Phase 1 (Compiles, tests pass on `macos-latest`, daemon + GPUI chat UI + remote bot-browser viewing work on Mac):** Move Windows crates to `[target.'cfg(windows)'.dependencies]`, introduce clean `cfg`-gated platform seams, implement macOS Keychain (using `security-framework`, already in `tjommie-rs/Cargo.lock`), macOS data directories and owner-safety rules, POSIX file identity (`fsid`), Unix process spawning/tree-kill/CLI discovery, macOS `pdfium` (`libpdfium.dylib` with pinned SHA-256), macOS single-instance/links/crash/content-protection, and a green `macos-latest` CI gate (`MACOSX_DEPLOYMENT_TARGET=15.0`) that prevents new unguarded Windows code from landing. **Early win:** because `desktop/src/ui/browser/remote.rs` has zero Windows API dependencies, keeping `panel.rs`'s remote path active lets a Mac watch and control a paired Windows PC's bot browsers live in Phase 1 — before macOS gets its own local browser in Phase 2.
3. **Phase 2 (Full macOS desktop product):** Implement Managed Chromium over CDP + in-panel screencast + pop-out window (Decision 1d), `WKWebView`/`AVPlayerView` media viewer, Metal-enabled local speech (`whisper-cli`), **native Aegis Mac chrome** (no title bar, traffic lights in a 264 px sidebar, macOS menus with `Agent` menu `Approve ⌘↩`/`Deny ⌘⌫`, separate `⌘,` Settings window + footer gear, macOS type scale from `mac-type-scale.json`, Dock badge for waiting approvals, plus a small Windows agent-palette/shape parity task), menu-bar status item, native notifications, login item (`SMAppService`), the **Tjommie Notch** (macOS-only, silent Dynamic-Island camera-notch overlay — always black at the notch, themed pill on non-notch screens, concurrency set to badge by priority, §7), `.app`/`.dmg` packaging targeting macOS 15+ (`MACOSX_DEPLOYMENT_TARGET=15.0`, `LSMinimumSystemVersion = 15.0`, `aarch64-apple-darwin` first), Developer ID signing & notarisation, custom `latest-mac.yml` auto-updater, and release integration into `.github/workflows/release.yml`.
4. **Phase 3 (Security parity / Worker isolation):** Port OS-level worker isolation to macOS (hidden local users + privileged `launchd` helper + APFS ACLs + Seatbelt), unlocking macOS Login Vault and Project Review (which stay fail-closed with a plain in-app explanation in macOS v1).

---

## 2. Owner Decisions & Open Questions

### Accepted Decisions (Approved by the Owner, 2026-11-29)

| Area | Approved Direction |
|---|---|
| **Decision 1 — Embedded Browser** | **Option (d)** (with Option (b) stepping stone in Phase 2a): Managed Chromium (installed Chrome/Chromium or on-demand Chrome for Testing) driven over CDP via `tokio-tungstenite`, rendered in-panel via Tjommie's existing screencast + input stream (`remote.rs`), plus a "Pop out window" toggle. |
| **Decision 2 — Worker Isolation** | **Option (a) for v1, Option (b) in Phase 3:** Ship macOS v1 unisolated with a plain in-app notice; keep **Login Vault** and **Project Review** fail-closed with honest macOS explanations until Phase 3 ports OS-level worker isolation. |
| **Decision 3 — Signing & Notarisation** | **Yes ($99/yr Apple Developer Program)** before Phase 2 public `.dmg` release (Developer ID Application + App Store Connect API notarisation). Phase 1 remains $0 ad-hoc. |
| **Decision 4 — Paseo Mac Host & Arch** | **Join the owner's MacBook as a Paseo host** once Phase 1 compiles on `macos-latest`; **ship Apple Silicon (`aarch64-apple-darwin`) first** (`Tjommie-<version>-arm64.dmg`). |
| **Media Viewer (`media.rs`)** | Lightweight native **`WKWebView` / `AVPlayerView`** (no Chromium required for chat audio/video previews). |
| **Speech Runtime (`whisper.cpp`)** | Compile pinned `whisper-cli` for macOS arm64 with **Metal enabled** (`-DGGML_METAL=ON -DGGML_METAL_EMBED_LIBRARY=ON`). |
| **macOS Auto-Updater** | **Custom Rust updater** reading sibling `latest-mac.yml` (SHA-512 + Team ID / bundle ID check + atomic `.app` swap), matching Windows' security model without Sparkle. |
| **Tjommie Notch Concept** | **Dynamic-Island live overlay** hugging the MacBook camera notch, with a floating top-centre pill on non-notch/external displays. |
| **Tjommie Notch Concurrency** | **Badge by priority** (`Approval` > `Failed`/`RoutineFailed` > `Limit` > `Done`, e.g., approval peek with `+N` overflow badge). |
| **Notch on Windows** | **Mac only** *(owner, 2026-11-30).* Windows gets no notch or floating pill; it keeps its system-tray icon and native Windows notifications. |
| **Notch Sound** | **Silent** *(owner, 2026-11-30).* The notch never plays audio. Sound comes only from the native macOS notification (`UNUserNotificationCenter`), respecting per-app notification sound, Focus, and Do Not Disturb so an event is never heard twice. |
| **Lowest macOS Version** | **macOS 15 (Sequoia)** *(macOS 15, owner, 2026-11-30).* Set `MACOSX_DEPLOYMENT_TARGET=15.0` across Rust and native (`whisper-cli`) builds and `LSMinimumSystemVersion = 15.0` in `Info.plist`. No macOS 14 fallbacks or macOS 14 CI runners are needed. |
| **Themes (Aegis & Kiln)** | **Aegis stays the default theme.** **Kiln** (`design/macos/glass/direction-2.html`, final tokens in `design/macos/glass/kiln-tokens.json`) is the chosen **Glass** second theme in Settings → Appearance on **macOS and Windows 11**. Directions 1 (Vellum) and 3 (Lens) are kept as a record only and are **not** to be built. |
| **Aegis on macOS Chrome & UX** | Native borderless chrome (`TitlebarOptions { appears_transparent, traffic_light_position }`) with traffic lights inside a **264 px** sidebar; real macOS menus via `cx.set_menus` including an **`Agent`** menu (`Approve ⌘↩`, `Deny ⌘⌫`); **separate Settings window** opened with `⌘,` and a footer gear beside `"This Mac"`; macOS sizing from `design/macos/aegis/mac-type-scale.json` without changing Windows values; **Dock badge** counting waiting approvals (`NSApp.dockTile.badgeLabel`); **notch always black**, **non-notch pill follows the active theme**; agents use Aegis colours and shapes (plus a small Windows parity task). |

### Open Questions (Awaiting Owner)

None; all decisions made as of 2026-11-30.

<details>
<summary>Archived Decision Trade-off Rationale (Decisions 1–4)</summary>

- **Decision 1 (Browser) audit basis:** ~24 of 33 files (~10k+ lines) in `desktop-host/src/browser/` are pure portable CDP Rust (`tools/*`, `access`, `policy`, `profiles`, `lifecycle`, `stream`, `host`, `host_bridge`, `keyboard`, `keys`, `login`, `permissions`). Only `com.rs`, `cdp.rs` transport, `engine.rs`, `engine/{commands,events,input,vault}.rs`, `tools/files.rs`, and `tools/reply.rs` touch WebView2/Win32. `WKWebView` lacks CDP; CEF adds ~200 MB + 4 nested helper `.app` bundles + Chromium CVE maintenance; Option (d) maximizes reuse with ~0 MB `.dmg` overhead using `tokio-tungstenite` + existing `desktop/src/ui/browser/remote.rs` screencast rendering and Chrome 136+-compliant per-bot `--user-data-dir`.
- **Decision 2 (Worker Isolation) audit basis:** Windows `daemon/src/win/*` (~6,600 lines) guarantees two dedicated OS principals, per-job ACLs, serialized `Preparation` with permanent poisoning (`BoundaryError::Termination`), suspended Job Object launch with stdin-only launch frame, out-of-band managed-policy observation, and verified two-round cross-denial acceptance receipts gating Login Vault and Project Review. macOS has no unprivileged `CreateProcessWithLogonW`, so full parity in Phase 3 requires hidden local users (`_tjommie_worker`, `_tjommie_review` via `dscl`) + privileged `SMAppService` `launchd` helper + APFS NFSv4 ACLs (`chmod +a`) + Seatbelt (`sandbox-exec`) + `proc_listpids` termination proof.
- **Decision 3 (Signing & Notarisation) audit basis:** macOS Sequoia 15+ removed Control-click → Open for unsigned apps, and ad-hoc signing changes `cdhash` on every rebuild/update (breaking macOS Keychain ACL continuity, `SMAppService`, and `UNUserNotificationCenter`). CI requires 5 GitHub Actions secrets (`APPLE_CERT_BASE64`, `APPLE_CERT_PASSWORD`, `APPLE_API_KEY_BASE64`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID`) + `APPLE_TEAM_ID`.
- **Decision 4 (Paseo MacBook & Arch) audit basis:** Headless `macos-latest` runners compile and run unit/integration tests but lack physical Metal displays, real Keychain/Notification/Menu-bar/Notch UI, and real CoreAudio capture. Shipping `aarch64-apple-darwin` first avoids doubling binary/PDFium/whisper size and avoids slow/deprecated Intel runners.

</details>

---

## 3. Design References

The following design wireframes and token files live under `design/macos/` (currently uncommitted in the working tree; to be committed alongside this plan):

| Reference | Role | Build Scope |
|---|---|---|
| `design/macos/aegis/index.html` + `design/macos/aegis/mac-type-scale.json` (and `shots/*.png`) | **Aegis, native on macOS.** Defines borderless window chrome with traffic lights in a 264 px sidebar, `Tjommie` + `Agent` macOS menus (`Approve ⌘↩`, `Deny ⌘⌫`, `Always Allow ⌥⌘↩`), separate `⌘,` Settings window + footer gear beside `"This Mac"`, Dock badge, macOS type scale (`type.mac`), always-black camera notch, and themed non-notch floating pill (`05-notch-pill-{dark,light}.png`). | **Build (Default theme).** Aegis stays the default theme on both Windows and macOS. |
| `design/macos/glass/direction-2.html` + `design/macos/glass/kiln-tokens.json` *(final)* | **Kiln — the chosen Glass theme.** Final token spec (`kiln-tokens.json`, generated by `design/macos/glass/build.mjs`) defines all Light/Dark `#RRGGBB`/`#RRGGBBAA` roles, 5 Kiln-only `glass` roles (`frameNeed`, `frameInactive`, `selection`, `edge`, `needGlow`), solid `reduceTransparency` overrides, per-window GPUI `backdrop` settings (**main:** macOS `Blurred` / Windows 11 `MicaAltBackdrop`; **settings:** macOS `Blurred` / Windows in-window; **notchPill:** macOS `Transparent` with opaque `color.*.surface.paper` at alpha 1 and no blur / Windows none; **reduceTransparency:** `Opaque` on both OSes), and **16 verified WCAG 2 AA contrast rows** worst-case over pure `#000000` and `#FFFFFF` backdrops (all 12 text rows `>= 4.5:1`, min `4.54:1` light / `4.62:1` dark in glass and `7.09:1` / `5.57:1` in solid; all 4 icon/marker rows `>= 3.0:1`, min `3.34:1` light / `4.34:1` dark in glass and `3.89:1` / `6.90:1` in solid). Keeps Aegis's 10 agent colours and 8 shapes. | **Build (Switchable second theme)** in Settings → Appearance on **macOS and Windows 11**. |
| `design/macos/glass/direction-1.html` (**Vellum**) & `design/macos/glass/direction-3.html` (**Lens**) | Alternative Glass explorations (cool frosted-paper Vellum; darker technical Lens). | **Do not build.** Kept in `design/macos/glass/` strictly as a design record. |

---

## 4. Complete File-by-File Inventory of Windows-Tied Items

Classification legend:
- **(A) Portable once `cfg`-gated:** Pure logic or small Win32 wrappers whose non-Windows path is either a trivial `cfg` branch, no-op, or stdlib call.
- **(B) Needs a macOS implementation:** Functional OS integration required on macOS (Keychain, POSIX file identity, process tree kill, PDFium dylib, Keychain/single-instance/links/crash/content-protection, browser, tray, notifications, login item, packaging, updater).
- **(C) Windows-only feature disabled on macOS with an honest in-app message** (or Windows-only test/CI/installer artifact kept `cfg(windows)` / `skipIf(!windows)`).

### 4.1 Workspace & Crate Manifests

| File | Lines / Details | Class | Notes |
|---|---|---|---|
| `tjommie-rs/Cargo.toml` | L19 `webview2-com = "=0.39.1"`; L48-70 release line-tables comment (PDBs) | **A** | Keep workspace pin; crate-level deps move under `[target.'cfg(windows)'.dependencies]`. Add `security-framework` / `libc` / `objc2` under `[target.'cfg(target_os = "macos")'.dependencies]` where needed. |
| `tjommie-rs/clippy.toml` | L1-7 `Command::new` & `CommandExt::creation_flags` ban | **A** | Already has `allow-invalid = true` for `std::os::windows::process::CommandExt::creation_flags`. Keep ban active on all platforms so every crate uses `spawn::command()`. |
| `tjommie-rs/crates/credman/Cargo.toml` | L12-17 unconditional `windows = "0.62.2"` | **B** | Move `windows` to `[target.'cfg(windows)'.dependencies]`; add `libc` under `[target.'cfg(unix)'.dependencies]` if using `flock` for cross-process Keychain serialization. |
| `tjommie-rs/crates/daemon/Cargo.toml` | L43-62 unconditional `windows`; L75 dev `windows` | **B** | Move both to `[target.'cfg(windows)'.dependencies]` / `dev-dependencies`; add `libc` under `[target.'cfg(unix)'.dependencies]` and `security-framework` under `[target.'cfg(target_os = "macos")'.dependencies]`. |
| `tjommie-rs/crates/desktop-host/Cargo.toml` | L40-63 unconditional `webview2-com` + `windows`; L82 dev `windows` | **B** | Move `webview2-com` + `windows` to `[target.'cfg(windows)'.dependencies]` / `dev-dependencies`; add `libc` (unix) and `security-framework` + `objc2`/`objc2-app-kit` (macos, Phase 1/2). |
| `tjommie-rs/crates/desktop/Cargo.toml` | L38-46 unconditional `windows`; L53 dev `windows` | **B** | Move both to `[target.'cfg(windows)'.dependencies]` / `dev-dependencies`. |
| `tjommie-rs/crates/desktop/build.rs` | L6-8 `/STACK:67108864` guarded by `CARGO_CFG_TARGET_ENV == "msvc"` | **A** | Already safe on macOS! On macOS add `-Wl,-stack_size,0x4000000` (64 MiB main thread stack, matching Windows' deep-layout backstop; default macOS main thread stack is 8 MiB). |
| `tjommie-rs/crates/protocol`, `transport`, `client` | Verified 0 Windows references across all `.rs` and `Cargo.toml` files | **A** | Already 100% portable. Note: `client` dev-depends on `daemon`, so its tests pass once `daemon` builds. |

### 4.2 `credman` Crate

| File | Windows Coupling | Class | Notes |
|---|---|---|---|
| `tjommie-rs/crates/credman/src/lib.rs` (305 L) | L11-19 Win32 `CreateMutexW`, `WaitForSingleObject`, `OpenProcessToken`, `ConvertSidToStringSidW` (`Global\Tjommie-credman-<SID>`); L186 test `CreateEventW` | **B** | Windows Credential Manager drops concurrent writes/deletes; macOS Keychain (`securityd`) is process-serialized internally, **but** Tjommie's `daemon` and `desktop` still both access namespaced entries (e.g. `import.rs` touches `login_target`). On macOS, implement `locked()` with an in-process `Mutex` + per-UID `flock` on `$TMPDIR/tjommie-keychain-<uid>.lock` (non-blocking retry up to `WAIT`, falling back to in-process lock on failure — identical contract to Windows). `delete_gone()` is already pure portable Rust (L44-55). |

### 4.3 `daemon` Crate — Source Files

| File | Windows Coupling | Class | Notes |
|---|---|---|---|
| `tjommie-rs/crates/daemon/src/spawn.rs` (78 L) | L6 `std::os::windows::process::CommandExt`, `CREATE_NO_WINDOW` | **A** | `cfg(windows)` applies `CREATE_NO_WINDOW`; on `cfg(not(windows))`, `NoWindowCommand` wraps `Command` with `creation_flags()` as a no-op (still recording `flags` if tests inspect it or `cfg(windows)` on Windows-only tests). Keeps `clippy.toml` ban universal. |
| `tjommie-rs/crates/daemon/src/paths.rs` (162 L) | L33-39 `LOCALAPPDATA` (`%LOCALAPPDATA%\Tjommie` / `Tjommie-rs`); L140-161 `read_or_create_token` ignores POSIX mode | **B** | On macOS: `TJOMMIE_HOME`, else `~/Library/Application Support/<APP_FOLDER>` (`Tjommie` or `Tjommie-rs`). On Unix, set `0o600` on `daemon-token` temp file (`OpenOptionsExt::mode(0o600)`) and `0o700` on `root`. |
| `tjommie-rs/crates/daemon/src/fsid.rs` (164 L) | L10-18 `CreateFileW`, `GetFileInformationByHandleEx(FileIdInfo)`, `GetFinalPathNameByHandleW`, `\\?\` stripping | **B** | On Unix/macOS: `(MetadataExt::dev(), MetadataExt::ino())` for `Identity`, `File::metadata()` for `is_open_file`, `std::fs::canonicalize()` for `real_path` & ancestor chain walk. Case-fold `rest` on macOS (APFS is case-insensitive by default) or compare via `canonicalize` + lowercase fallback. |
| `tjommie-rs/crates/daemon/src/win/cred.rs` (290 L) | L9-14 `CredReadW`/`CredWriteW`/`CredDeleteW`; L161 `resolve` (`\` separators); L271-286 `is_production_root` (`LOCALAPPDATA`) | **B** | Extract platform-neutral `cred` module (re-exported from `win::cred` or moved to `crate::cred`): Windows backend uses `Cred*W`; macOS backend uses `security-framework` (`generic_password` with service = `"Tjommie"`, account = `target`, `SecKeychain`/Data Protection notes in §5). Update `resolve()` for POSIX `/` paths and `is_production_root()` to protect `~/Library/Application Support/Tjommie` on macOS. Keep error text platform-aware ("macOS Keychain" vs "Windows Credential Manager"). |
| `tjommie-rs/crates/daemon/src/remote_identity.rs` (186 L) | L19 `crate::win::cred`; L64 Windows error message; L169-185 `GetComputerNameExW` | **B** | On Unix: `host_name()` calls `libc::gethostname` (trimming `.local` or keeping DNS hostname, fallback `"This Mac"`). Update `IdentityError` Display for macOS ("macOS Keychain"). |
| `tjommie-rs/crates/daemon/src/remote_host.rs` (1049 L) | L996-1049 `lan_addresses()` uses `GetAdaptersAddresses` | **B** | On Unix/macOS: use `libc::getifaddrs` filtering `IFF_UP`, non-`IFF_LOOPBACK`, `AF_INET` addresses. |
| `tjommie-rs/crates/daemon/src/account_quota.rs` (805 L) | L562-595 `identity_of`/`lstat` use `GetFileInformationByHandle` + `OpenOptionsExt`; L598 `cred::resolve` | **B** | On Unix: `std::fs::symlink_metadata` (`lstat`) and `file.metadata()` (`fstat`) with `MetadataExt::{dev, ino, nlink, size}` + `file_type().is_symlink()` / `is_dir()`. |
| `tjommie-rs/crates/daemon/src/attachments.rs` (1150+ L) | L13 `std::os::windows::fs::FileExt` (`seek_read`/`seek_write`); L1141 `FileTimesExt` (creation time) | **A** | On Unix: `std::os::unix::fs::FileExt` (`read_at`/`write_at`) and portable `FileTimes::set_modified` (macOS creation time optional/not required for core read/write). |
| `tjommie-rs/crates/daemon/src/cli.rs` (1265 L) | L507-574 `"win32"`, `codex-win32-<arch>`, `codex.exe`, `node.exe`, `{cli}.exe`; L987-1087 `system32("taskkill.exe")`; L1215-1232 `OpenProcess`/`GetExitCodeProcess`; L1234-1248 `rundll32.exe` | **B** | On macOS: runtime platform `"darwin"`, arch `"arm64"`/`"x64"`, `@openai/codex-darwin-<arch>` / `codex` / `claude` / `node` (no `.exe`), check PATH + `/opt/homebrew/bin` + `/usr/local/bin` + `~/.local/bin`; spawn CLIs in their own process group (`CommandExt::process_group(0)`) so `kill_tree` / `kill_tree_and_wait` uses `libc::kill(-(pid as i32), SIGKILL)` + `process_gone` (`libc::kill(pid, 0) == -1 && ESRCH`); `open_url` spawns `/usr/bin/open` with `https://` URL. |
| `tjommie-rs/crates/daemon/src/providers/claude.rs` (762 L) | L729-762 `restrict_session_folder` calls `whoami.exe` + `icacls.exe` | **B** | On Unix: `std::fs::set_permissions(folder, Permissions::from_mode(0o700))` (no subprocess needed). |
| `tjommie-rs/crates/daemon/src/providers/codex.rs` (812 L) | L84 comment / platform check (`win32`) | **A** | Audit platform branch to support `"darwin"` alongside `"win32"`. |
| `tjommie-rs/crates/daemon/src/worktrees.rs` (1002 L) | L10 `std::os::windows::fs::MetadataExt` (reparse point check); L47-49 `COMSPEC`/`USERPROFILE` env allowlist | **A** | On Unix: `symlink_metadata().file_type().is_symlink()`; include `HOME`, `SHELL`, `USER`, `TMPDIR` in Unix env allowlist. |
| `tjommie-rs/crates/daemon/src/import.rs` (395 L) | L15 `crate::win::cred`; L72 `LOCALAPPDATA` | **A** | Use portable `crate::cred` + `paths::default_base_dir()`. |
| `tjommie-rs/crates/daemon/src/main.rs` (186 L) | L140 `win::logon::provision`; L167 `win::acceptance::accept_worker` | **C** | Gate `--provision-worker` / `--accept-worker` on `cfg(windows)`; on macOS print an honest error explaining worker isolation is not yet supported on macOS and exit non-zero (until Phase 3). |
| `tjommie-rs/crates/daemon/src/project_checks.rs` (274 L) | L14 `BoundaryError`; L29 `COMSPEC` | **A** | Keep `BoundaryError` type portable; include Unix shell/env vars (`PATH`, `HOME`, `TMPDIR`) on macOS. |
| `tjommie-rs/crates/daemon/src/project_review_policy.rs` (416 L) | L13 `PolicyReceipt`; L339-341 already returns `review_platform_isolation_unavailable` on `!cfg!(windows)`; L383-416 already `cfg(windows)`-gated `policy_key_present()` | **C** | Already mostly gated! Just make `PolicyReceipt` / `BoundaryError` types portable so it compiles cleanly on macOS and returns `review_platform_isolation_unavailable` until Phase 3. |
| `tjommie-rs/crates/daemon/src/project_review_runtime.rs` (1264 L) | L42 `WorkerBoundary`; L339 `MetadataExt::file_attributes` (reparse); L387-391 `git.exe`; L488-520 `powershell.exe` trap; L1073 `.exe`; L1115 `"win32"` | **C** (Phase 1) / **B** (Phase 3) | In Phase 1, `cfg`-gate Windows-only reparse/PowerShell/git.exe helpers (refusing review on `!cfg(windows)`, matching `project_review_policy.rs:L339`). Revisit in Phase 3 if Project Review is ported to macOS. |
| `tjommie-rs/crates/daemon/src/protect.rs`, `account_handlers.rs`, `account_runtime.rs`, `bots.rs`, `m5.rs`, `project_review_cli.rs`, `relay_identity.rs`, `setup.rs`, `startup.rs` | Import `crate::win::{acl, boundary, cred, worker}` types | **A** | Decouple portable types (`Namespace`, `CredentialError`, `BoundaryError`, `Protection`, `BotHome`, `ProtectedPaths`) from `win/` so callers compile cleanly on macOS; `FolderProtection` on macOS applies `chmod 0700` to protected account/bot dirs (or no-op ACL stub in Phase 1). `startup.rs` installs no worker boundary on macOS (Phase 1/2), matching Windows when isolation is unconfigured. |
| `tjommie-rs/crates/daemon/src/win/{acl,logon,worker,acceptance,boundary,diag,policy_observer}.rs` (~6,100 L) | Deep Win32 ACL, `CreateProcessWithLogonW`, Job Objects, PowerShell probes, `icacls`, Registry | **C** (Phase 1–2) / **B** (Phase 3) | Gate `win/{acl,logon,worker,acceptance,diag,policy_observer}` on `#[cfg(windows)]`; keep shared pure types (`BoundaryError`, `PolicyReceipt`, `Protection`, `BotHome`, `ProtectedPaths`) in a portable `isolation` module. |

### 4.4 `desktop-host` Crate — Source Files

| File | Windows Coupling | Class | Notes |
|---|---|---|---|
| `tjommie-rs/crates/desktop-host/src/spawn.rs` (78 L) | L6 `CommandExt` + `CREATE_NO_WINDOW` | **A** | Same `cfg(windows)` split as `daemon/src/spawn.rs`. |
| `tjommie-rs/crates/desktop-host/src/identity.rs` (187 L) | L56-57 `PRODUCTION_FEED` (`latest.yml`); L64/79/95/108 Windows `app_id`; L66/81/97/110 `.exe` names; L135 `LOCALAPPDATA` | **B** | On macOS: use `dev.tjommie.app` for production (matching Android's `packages/mobile/capacitor.config.ts:6`), with `dev.tjommie.app.dev`, `dev.tjommie.app.updatetest`, and `dev.tjommie.app.e2e` for coexistence identities (Windows keeps its existing AUMID/GUID for R1 upgrade compatibility); non-`.exe` names (`"Tjommie"`, `"TjommieRS"`, `"Tjommie Update Test"`, `"tjommie-desktop"`); `DataRoot` resolves to `~/Library/Application Support/<folder>`; `PRODUCTION_FEED` points to `latest-mac.yml` (Phase 2). |
| `tjommie-rs/crates/desktop-host/src/app_dirs.rs` (206 L) | L48-52 `APPDATA` roaming folder for production | **B** | On macOS, production `user_data` = `~/Library/Application Support/Tjommie` (same as data root; no Local/Roaming split on macOS); non-production keeps `<data_root>/electron` and `<data_root>/speech`. |
| `tjommie-rs/crates/desktop-host/src/owner_safety.rs` (221 L) | L31 `LOCALAPPDATA`/`APPDATA`; L73-76 Windows drive `Prefix::Disk`; L178/194 `C:\` & UNC tests | **B** | On macOS: protect `~/Library/Application Support/Tjommie` (refuse when `HOME` is unset, mirroring F3); verify path is absolute under `/` (not `/Volumes/` network mount if desired, or canonicalized local path) and disposable roots stay under `std::env::temp_dir()`. |
| `tjommie-rs/crates/desktop-host/src/paths.rs` (117 L) | L9-19 `local_file_path` (Windows drive + UNC); L27 `same_folder` | **A** | Already accepts `/` rooted paths and rejects `//`; verify macOS tests pass (case-insensitive compare stays valid on APFS). |
| `tjommie-rs/crates/desktop-host/src/daemon_process.rs` (1141 L) | L202 `LOCALAPPDATA`; L215/226/278/799 `tjommie-daemon.exe` | **B** | Use `const DAEMON_BIN: &str = if cfg!(windows) { "tjommie-daemon.exe" } else { "tjommie-daemon" };`; inside `.app` bundle resolve `Contents/Resources/daemon/tjommie-daemon` (or `Contents/Helpers/tjommie-daemon`); use macOS `~/Library/Application Support` fallback. |
| `tjommie-rs/crates/desktop-host/src/device_keys.rs` (467 L) | L15-20 `CredReadW`/`CredWriteW`/`CredDeleteW` + `credman::locked`; L149 `resolve` | **B** | Add `MacOsKeychain` implementing `CredentialStore` via `security-framework` (`generic_password`, service `"Tjommie"`, account = target) inside `credman::locked`, behind a platform type alias `PlatformCredentials`. Make `resolve()` POSIX-aware on non-Windows. |
| `tjommie-rs/crates/desktop-host/src/vault/credential.rs` (259 L) | L11-16 `Cred*W` + `credman::locked`; L180 `resolve` | **B** | Same `security-framework` Keychain backend (wiping returned bytes via `Zeroizing<Vec<u8>>`). Note: `daemon/src/win/cred.rs`, `desktop-host/src/device_keys.rs`, and `desktop-host/src/vault/credential.rs` duplicate the low-level store — consider exposing the low-level `read_blob`/`write_blob`/`delete_blob` directly from `credman` so Keychain code lives in ONE crate! |
| `tjommie-rs/crates/desktop-host/src/vault/entry.rs` (447 L) | L18-25 `exclude_from_capture(hwnd: isize)` (`SetWindowDisplayAffinity`) | **B** | Replace signature with platform handle enum or `#[cfg(target_os = "macos")] pub fn exclude_from_capture_ns_window(ns_view: *mut c_void)` calling `[[ns_view window] setSharingType:NSWindowSharingNone]` via `objc2` / `objc2-app-kit` (blocks screenshots & ScreenCaptureKit). |
| `tjommie-rs/crates/desktop-host/src/pdf.rs` (506 L) | L26-30 `PDFIUM_SHA256` (Windows x64); L170 `OpenOptionsExt::share_mode` (`FILE_SHARE_READ`); L334-336 `"pdfium.dll"` messages | **B** | Pin `PDFIUM_SHA256` per target (`cfg(all(target_os = "macos", target_arch = "aarch64"))`, `x86_64`, `windows`) from `chromium/8125` (`pdfium-mac-arm64.tgz` → `lib/libpdfium.dylib`). On Unix, `held_open` checks `!symlink_metadata().is_symlink()`, opens read-only (and applies `flock(LOCK_SH)`). Update `PdfError` display string to `libpdfium.dylib` on macOS. Address Hardened Runtime `codesign` interaction in Phase 2 (see §8 Risk R2). |
| `tjommie-rs/crates/desktop-host/src/links.rs` (212 L) | L8-10 `ShellExecuteW`; L91-104 `explorer.exe /select` | **B** | On macOS: `shell_open` spawns `/usr/bin/open <target>`; `show_in_folder` spawns `/usr/bin/open -R <path>` (using `spawn::command` by absolute path `/usr/bin/open`). |
| `tjommie-rs/crates/desktop-host/src/crash.rs` (451 L) & `build_id.rs` (298 L) | `RtlCaptureStackBackTrace`, `GetModuleHandleW`, `RegisterApplicationRestart`, PE/PDB parsing | **B** | Phase 1: `std::backtrace::Backtrace::force_capture()` for stack, Mach-O `LC_UUID` parser in `build_id.rs` (pure file reads, ~60 lines, no unsafe) so crash logs match `.dSYM` bundles; skip `RegisterApplicationRestart` (macOS has no WER equivalent; optionally use `launchd` `KeepAlive` or document). |
| `tjommie-rs/crates/desktop-host/src/diagnostics.rs` (742 L) | L14-18 DXGI GPU adapter + `GetProcessMemoryInfo`; L66-71 WebView2 registry version | **B** | On macOS: memory via `libc::proc_pidinfo` (`PROC_PIDTASKINFO`) / `mach_task_basic_info`, GPU via `MTLCreateSystemDefaultDevice().name()` (or `ioreg` fallback), platform string `"macos (<arch>)"`, browser runtime version (Chrome/CEF version or `"not configured"` in Phase 1). |
| `tjommie-rs/crates/desktop-host/src/perf.rs` (87 L) | L5-58 `kernel32` QPC, `avrt` MMCSS, `FindWindowW(Shell_TrayWnd)` | **A** | On macOS: `qpc()` / `qpc_frequency()` via `Instant` or `mach_absolute_time` + `mach_timebase_info`; `mmcss_games` / `above_normal` / `put_taskbar_in_front` return `Ok(())` or no-op stub (Windows PresentMon motion bench only). |
| `tjommie-rs/crates/desktop-host/src/shell/single_instance.rs` (153 L) | Win32 `CreateMutexW` + `CreateEventW` (`Local\<appId>`) | **B** | On macOS: `flock(LOCK_EX | LOCK_NB)` on `$TMPDIR/tjommie-inst-<hash>.lock` + Unix domain socket `$TMPDIR/tjommie-inst-<hash>.sock` (second launch connects & sends `"show"`, first launch's listener thread invokes `on_show`). Note: on macOS, LaunchServices already enforces single instance for `.app` bundles, while the lock+socket keeps CLI/dev/e2e runs single-instance too. |
| `tjommie-rs/crates/desktop-host/src/shell/animation.rs` (203 L) | Win32 hidden window listening to `WM_SETTINGCHANGE` (`SPI_GETCLIENTAREAANIMATION`) | **B** | Phase 1: read `NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion` (or `defaults` / `CFPreferences` `reduceMotion` in `com.apple.universalaccess`) once; Phase 2: observe `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification`. |
| `tjommie-rs/crates/desktop-host/src/shell/tray.rs` (719 L) | Win32 `Shell_NotifyIconW` + hidden HWND message loop | **B** (Phase 2) | Phase 1: clean no-op `Tray` handle on macOS (keeping `hint_tray` marker logic portable). Phase 2: `NSStatusItem` (`NSStatusBar::systemStatusBar`) on the main thread (or `tray-icon` crate, audited for licenses). |
| `tjommie-rs/crates/desktop-host/src/shell/notify.rs` (893 L) | WinRT `Windows.UI.Notifications.ToastNotificationManager` | **B** (Phase 2) | Phase 1: stub notifier returning `Unsupported` / logging cleanly. Phase 2: `UNUserNotificationCenter` (requires `.app` bundle + bundle identifier). |
| `tjommie-rs/crates/desktop-host/src/shell/login_item.rs` (243 L) & `registry.rs` (257 L) | Win32 HKCU `Run` registry key (`RegOpenKeyExW`, `RegSetValueExW`) | **B** (Phase 2) / **C** (`registry.rs`) | Gate `registry.rs` on `cfg(windows)`. Phase 1: `login_item` returns unsupported/disabled on macOS. Phase 2: `SMAppService::mainAppService()` (via `objc2-service-management`, natively available on our macOS 15+ minimum). |
| `tjommie-rs/crates/desktop-host/src/browser/{com,cdp,engine,engine/*,tools/files,tools/reply}.rs` (~5,200 L of ~14.8k L) | `webview2_com`, `ICoreWebView2`, Win32 child `HWND` + GDI regions, `GetShortPathNameW` | **B** (Phase 2) | Phase 1: `cfg(windows)`-gate `com.rs` and WebView2 engine internals; expose a macOS stub `Engine` returning `EngineError::Refused("Embedded browser on macOS is coming in Phase 2.")` so all ~10k lines of portable `browser/` code and unit tests compile and run on macOS. Phase 2: implement Decision 1 backend. In `tools/files.rs:L187`, `cfg(windows)`-gate `GetShortPathNameW` (macOS has no 8.3 short paths). |
| `tjommie-rs/crates/desktop-host/src/media.rs` (766 L) | `webview2_com` + `SHCreateMemStream` | **B** (Phase 2) | Phase 1: stub returning unavailable on macOS. Phase 2: `WKWebView` with `WKURLSchemeHandler` streaming from `RangeSource`, or `AVPlayerView`. |
| `tjommie-rs/crates/desktop-host/src/speech/{model,resources,runtime,capture,permission}.rs` (~2,370 L) | `model.rs:L99` `GetDiskFreeSpaceExW`; `resources.rs:L14,62` `whisper-cli.exe` + `platform == "win32"`; `runtime.rs` `whisper-cli.exe`; `capture.rs` uses `cpal` (supports CoreAudio natively!) | **B** | Phase 1: `model.rs` free-space check via `libc::statvfs`; `resources.rs` + `runtime.rs` accept `"darwin"` + `"arm64"`/`"x64"` + `"whisper-cli"` (no `.exe`). Phase 2: macOS `whisper-cli` build script + `NSMicrophoneUsageDescription` in `Info.plist` + CoreAudio `AVCaptureDevice` permission prompt in `permission.rs`. |
| `tjommie-rs/crates/desktop-host/src/updater/{feed,http,mod,version_info}.rs` (~1,337 L) | `feed.rs:L64,133` `.exe` extension check; `mod.rs:L134-144` `DETACHED_PROCESS` + `OpenOptionsExt`; `version_info.rs` Win32 PE `RT_VERSION` `AppId` check | **B** (Phase 2) | Phase 1: `cfg(windows)`-gate `version_info.rs` and Windows installer launch; on macOS updater reports `"Auto-update on macOS is coming in Phase 2"`. Phase 2: accept `.zip`/`.dmg` in `feed.rs` (`latest-mac.yml`), verify Team ID / `Info.plist` `CFBundleIdentifier` instead of PE `RT_VERSION`, and swap `.app` atomically. |

### 4.5 `desktop` Crate — Source & Test Files

| File | Windows Coupling | Class | Notes |
|---|---|---|---|
| `tjommie-rs/crates/desktop/src/main.rs` (72 L) | L3 `#![windows_subsystem = "windows"]` | **A** | Change to `#![cfg_attr(windows, windows_subsystem = "windows")]` (already ignored by rustc on non-Windows, but `cfg_attr` is cleaner and explicit). |
| `tjommie-rs/crates/desktop/src/services.rs` (1471 L) | L56-85 `ShowWindowAsync` / `IsIconic` (`SW_SHOW`/`SW_RESTORE`/`SW_HIDE`); L360 `APPDATA` | **B** | On macOS: show/focus via GPUI `window.activate_window()` + `cx.activate(true)` (and `NSWindow::deminiaturize` / `orderOut` via AppKit handle if hiding to menu bar); `AppDirs` uses macOS `~/Library/Application Support`. |
| `tjommie-rs/crates/desktop/src/test_driver.rs` (972 L) | L11-42 Win32 Named Pipe (`\\.\pipe\tjommie-ui-<pid>`) with current-user SID DACL | **B** | On macOS/Unix (gated on `feature = "test-driver"`): Unix domain socket at `$TMPDIR/tjommie-ui-<pid>.sock` created with `umask 0o077` / `chmod 0o600` (same owner-only boundary as the Windows SID DACL). |
| `tjommie-rs/crates/desktop/src/speech.rs` (466 L) | L250 `APPDATA`; L290 `whisper-cli.exe` | **A** | Use `AppDirs` helper and `const WHISPER_BIN` (`"whisper-cli"` on macOS). |
| `tjommie-rs/crates/desktop/src/ui/browser/{local,panel,panel_variant}.rs` (~1,858 L) & `remote.rs` (245 L) | `local.rs`: `HWND`, `RECT`, `RawWindowHandle::Win32`; `panel.rs:L492`: `RECT`; `panel_variant.rs:L96`: `GetSystemTimes` (CPU%); `remote.rs`: **0 Windows APIs** | **B** (`local`, `panel_variant`) / **A** (`remote`, `panel` remote path) | Introduce a portable `desktop_host::browser::Bounds { left, top, right, bottom }` struct (replacing Win32 `RECT` at `panel.rs:L492` and in `local.rs`). Keep `remote.rs` + `panel.rs`'s `is_remote(cx)` rendering path (`RemotePicture` + `chrome.rs`) **100% enabled on macOS in Phase 1** so a Mac can watch a paired Windows PC's bot browsers immediately. `panel_variant.rs`: implement CPU% via `libc::host_statistics(HOST_CPU_LOAD_INFO)` on macOS (or `cfg`-gate fallback). Phase 1 `local.rs`: show clean "Local browser on macOS is coming in Phase 2" empty-state panel; Phase 2 wires Decision 1. |
| `tjommie-rs/crates/desktop/src/ui/files/media.rs` (332 L) | L20 `RECT`; L177 `window_hwnd` + WebView2 | **B** (Phase 2) | Use portable `Bounds`; Phase 1 shows "Open in system player / coming soon" placeholder; Phase 2 wires macOS `media.rs`. |
| `tjommie-rs/crates/desktop/src/ui/files/pdf.rs` (442 L) | L58-77 `resources/pdfium.dll`, `TJOMMIE_PDFIUM_DLL` | **B** | Resolve `Contents/Frameworks/libpdfium.dylib` (bundled `.app`) → `TJOMMIE_PDFIUM_LIB` (or `TJOMMIE_PDFIUM_DLL` for compat) → `tjommie-rs/resources/pdfium/libpdfium.dylib` (source run). |
| `tjommie-rs/crates/desktop/src/ui/vault_entry.rs` (591 L) | L345 `RawWindowHandle::Win32` → `exclude_from_capture` | **B** | Add `RawWindowHandle::AppKit(handle)` arm calling macOS `exclude_from_capture_ns_window(handle.ns_view.as_ptr())`. |
| `tjommie-rs/crates/desktop/src/ui/shell/data.rs` (179 L) & `ui/settings/general.rs` (451 L) | `data.rs:L41` `std::env::var("USERNAME")`; `general.rs:L21` `"Start Tjommie when you sign in to Windows"` | **A** | Fall back to `USER` env var on Unix for host-button initial; make sign-in label platform-aware (`"Start Tjommie when you log in to your Mac"` on macOS) and add macOS Notch toggle in Phase 2. |
| `tjommie-rs/crates/desktop/src/ui/files/{card,native}.rs`, `ui/settings/{about,diagnostics}.rs`, `live.rs` | Minor copy/labels (`USERPROFILE`, `pdfium.dll`, `.exe`) | **A** | Make user-facing labels platform-aware (`HOME` / `libpdfium.dylib` / `Tjommie`). |
| `tjommie-rs/crates/desktop/tests/` (13 files) | `pins.rs` & `theme_keys.rs` portable; `e2e_keyboard_navigation.rs` & `e2e_window.rs` use `windows::`; `tests/common/mod.rs` uses `.exe`/PowerShell/`LOCALAPPDATA` | **A / B** | `pins.rs` and `theme_keys.rs` run on macOS in Phase 1 immediately. Gate Windows-only `e2e_*` assertions (or port `tests/common/mod.rs` to Unix socket test-driver in Phase 1/2). |
| `tjommie-rs/crates/daemon/tests/` (~100 files) | ~80+ tests are portable once `daemon` compiles; ~15 `windows_*` / `cred_roundtrip` / `import` / `fsid` / `project_checks_host` / `cli` tests have Windows-specific fixtures or `#[cfg(windows)]` | **A / C** | Keep `windows_*` worker tests `#[cfg(windows)]` (already gated!); update portable tests (`attachments`, `bots`, `cli`, `paths`, `setup`, `startup`, `worktrees`, `providers_claude`, etc.) to use cross-platform temp paths & binaries (`sh`/`node` instead of `powershell`/`.exe`). |
| `tjommie-rs/crates/desktop-host/tests/` (27 files) | `browser_*` (10), `media_viewer`, `sleep_timer`, `vault_fill`, `daemon_process`, `common/mod.rs` use WebView2/HWND/PowerShell; `device_settings`, `host_bridge`, `hosts`, `login_unserved`, `remote_*`, `vault_host`, `vault_login`, `vault_storage`, `no_feed_in_binary` are mostly portable | **A / C** | Gate WebView2-only integration tests under `#[cfg(windows)]` in Phase 1 (re-enable for Decision 1 backend in Phase 2); run all non-WebView2 `desktop-host` tests on `macos-latest` in Phase 1. |

### 4.6 Non-Rust Tooling, Scripts, Tests, & Workflows

| File / Area | Windows Coupling | Class | Notes |
|---|---|---|---|
| `installer/*` (33 files: `tjommie.nsi`, `*.ps1`, `identities.json`, `r1-install-facts.json`) | Entire NSIS Windows installer + R1 upgrade acceptance harness | **C** | Remains Windows-only. Create sibling `installer/macos/` (Phase 2) for `.app` assembly, `Info.plist`, `entitlements.plist`, `.dmg` creation, signing/notarisation, and `dSYM` symbol packing. |
| `installer/tool-hashes.json` | Pins `nsis`, `pdfium` (win-x64), `cargo-about` (win-x64) | **B** | Add `pdfium-mac-arm64` (and `pdfium-mac-x64` if Intel supported) + `cargo-about-mac-arm64` (or `cargo install --locked` verification) entries, validated by `scripts/tool-hashes.test.ts`. |
| `installer/about.toml` | L24 `targets = ["x86_64-pc-windows-msvc"]` | **B** | Add `"aarch64-apple-darwin"` (or pass `--target` per platform job) and audit any new macOS-only transitive crate licenses before Phase 2 release. |
| `tjommie-rs/tools/fetch-pdfium.ps1` | Windows-only PowerShell fetching `pdfium-win-x64.tgz` via `System32\tar.exe` | **B** | Add `tjommie-rs/tools/fetch-pdfium.sh` (or Node script `scripts/fetch-pdfium.ts` working on both OSes!) fetching `pdfium-mac-arm64.tgz`, verifying archive + `lib/libpdfium.dylib` SHA-256, and extracting `LICENSE` + `licenses/*`. |
| `tjommie-rs/tools/check-guarded.ps1` | PowerShell script checking GPUI handler guards in `crates/desktop/src` | **A** | `pwsh` is preinstalled on GitHub `macos-latest` runners! Verify path separator handling (`Join-Path`, regexes) so the macOS CI job runs `pwsh ./tools/check-guarded.ps1 -SelfTest` and `./tools/check-guarded.ps1` too. |
| `tjommie-rs/tools/perf/*.ps1` | Windows PresentMon motion scripts (`frame-stats.py` is portable Python) | **C** | Windows-only perf harness; `frame-stats.py --self-test` runs on macOS too (`python3 -I`). |
| `packages/desktop/scripts/build-speech-runtime.ps1` | Hard-gated to `RUNNER_OS -eq 'Windows'` (L2), builds `whisper-cli.exe` via MSVC CMake | **B** (Phase 2) | Add `packages/desktop/scripts/build-speech-runtime-macos.sh` compiling the exact same pinned `whisper.cpp` commit (`d1be6fde11ac6e0407606b4e42fe72d34add8037`) for macOS arm64 + writing `manifest.json` (`platform: "darwin"`, `arch: "arm64"`). Update `check-speech-resources.ts` to accept both `win32/x64` and `darwin/arm64`. |
| `scripts/r1-facts.test.ts`, `installer-acceptance.test.ts`, `installer-nsis.test.ts`, `installer.test.ts`, `tool-hashes.test.ts` | Already use `describe.skipIf(!windows)` (via `scripts/ps-support.ts:L13`) for PowerShell tests; static workflow assertions run everywhere | **A** | Keep Windows-only installer tests skipped on macOS; update `tool-hashes.test.ts` and `third-party-notices.test.ts` to cover macOS `pdfium` entries in Phase 1/2. |
| `scripts/release-workflow.test.ts` & `scripts/release-assets.test.ts` | Strictly pin job list `["verify","windows","android","release"]`, exact 4 release assets, exact download-artifact names, and secret allowlist (`L269,285,415-426,449-471`) | **B** (Phase 2) | Must be updated in lockstep with `.github/workflows/release.yml` when adding the `macos` job and macOS release assets (see §9). |
| `scripts/workflows.test.ts` | Validates all `.github/workflows/*.yml` YAML syntax and structure | **A** | Automatically validates any new macOS CI job/workflow! |
| `scripts/make-latest-yml.ts` | Hardcodes `Tjommie-Setup-${version}.exe` | **B** (Phase 2) | Extend (e.g. `--platform macos` or sibling `scripts/make-latest-mac-yml.ts`) to emit `latest-mac.yml` for the macOS archive/DMG. |
| `scripts/make-third-party-notices.ts` | L41 hardcodes `resources\pdfium-licenses` text | **A** | Accept platform-neutral path text (`resources/pdfium-licenses`) or flag for macOS bundle layout. |
| `scripts/vault/*.ps1` | Windows worker provisioning helpers | **C** | Windows-only; Phase 3 adds macOS provisioning scripts if worker isolation is ported. |
| `tools/bump-version.ps1` | PowerShell script bumping `package.json`, `Cargo.toml`, `Cargo.lock`, Android `build.gradle` | **A** | Already uses cross-platform .NET APIs (runs under `pwsh` on macOS if needed; ensure line-ending/path-separator handling is clean). Generating `Info.plist` at build time from `package.json` avoids adding another file to `bump-version.ps1`. |
| `.github/workflows/ci.yml` & `rust-dev.yml` | Both `runs-on: windows-latest` only | **B** (Phase 1) | Add `rust-macos` job (`runs-on: macos-latest`) in `ci.yml` (and optional `dev-macos` in `rust-dev.yml`). |
| `.github/workflows/release.yml` | `verify`, `windows`, `android`, `release` | **B** (Phase 2) | Add `macos` job + `macos-assets` download + release assets (see §9). |
| `.github/workflows/{desktop-acceptance,phase4-acceptance,phase4-native-probe,r1-acceptance,readme-shots,worker-acceptance-admin}.yml` | All `windows-latest` Windows-specific acceptance harnesses | **C** | Remain Windows-only. |
| `packages/mobile/*` | Pairing QR (`tjommie://pair#<code>` in `scan.ts`), Noise handshake (`transport`), LAN port `47101`/`47201`, WebSocket client (`@tjommie/client`) | **A** | Zero Windows-specific host assumptions! Pairing works identically against a macOS host once `daemon::remote_host::lan_addresses()` and `daemon::remote_identity::host_name()` work on macOS. |

---

## 5. Phase 1 Implementation Plan (Full Detail)

**Phase 1 Goal:**
1. The entire `tjommie-rs` workspace compiles cleanly (`cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo build --workspace --locked`) on `macos-latest` (`aarch64-apple-darwin`) with zero regressions on `windows-latest`.
2. `cargo test --workspace --locked --no-fail-fast` runs and passes on `macos-latest` (including real `libpdfium.dylib` range-read tests, Keychain roundtrip/unit tests, daemon HTTP/WS/Noise/SQLite/chat/provider-fixture tests, and GPUI view tests).
3. Launching `tjommie-desktop` + `tjommie-daemon` on a real Mac opens the Aegis GPUI window, connects to the local daemon, stores API keys and Noise identity in macOS Keychain, runs chats with Claude/Codex CLIs, renders Markdown/code/PDF previews, and pairs with the Android companion app.
4. A mandatory `rust-macos` CI job in `.github/workflows/ci.yml` plus static guards prevents future unguarded Windows code from breaking macOS.

### Key Design Decisions Inside Phase 1

1. **Data directories on macOS:**
   - Production: `~/Library/Application Support/Tjommie` (override: `TJOMMIE_HOME`).
   - Dev: `~/Library/Application Support/Tjommie-rs` (override: `TJOMMIE_HOME`), ports `47200`/`47201`.
   - Disposable (`e2e`, `updatetest`): `TJOMMIE_HOME` under `std::env::temp_dir()`.
   - Owner safety (`desktop-host/src/owner_safety.rs` and `daemon/src/cred.rs::is_production_root`): Non-production identities refuse any path that resolves to or inside `~/Library/Application Support/Tjommie` (canonicalizing symlinks, folding `..`, comparing case-insensitively for APFS, failing closed when `HOME` is unset).

2. **macOS Keychain & `credman` Lock Design:**
   - **Library:** `security-framework` (`3.7.0` is **already in `tjommie-rs/Cargo.lock`** via `native-tls`, dual-licensed `MIT OR Apache-2.0` — already accepted in `installer/about.toml`).
   - **Consolidation:** Today `CredReadW`/`CredWriteW`/`CredDeleteW` is duplicated in three places: `daemon/src/win/cred.rs`, `desktop-host/src/device_keys.rs`, and `desktop-host/src/vault/credential.rs`. Keep their public APIs unchanged for callers, and either place a shared `store` module inside `credman` (`credman::store::{read_blob, write_blob, delete_blob}`) or implement parallel `#[cfg(target_os = "macos")]` helpers in each. **Recommended:** put the low-level generic-credential blob store in `credman` so Windows `Cred*W` and macOS `security-framework` (`set_generic_password` / `get_generic_password` / `delete_generic_password` with `service = "Tjommie"`, `account = target`) are maintained in one place!
   - **Does Keychain need `credman::locked`?** macOS `securityd` serializes Keychain DB transactions internally, unlike Windows Credential Manager's lost-write bug. However, keeping `credman::locked` active on macOS via an in-process `Mutex` + per-UID `flock` on `<temp_dir>/tjommie-credman-<uid>.lock` (with `WAIT = 10s` timeout and graceful fallback to in-process lock) preserves exact cross-process ordering between `tjommie-daemon` and `tjommie-desktop` (e.g., during `import.rs`) and keeps `credman`'s existing test suite meaningful on macOS.
   - **CI Keychain caveat:** On headless `macos-latest` runners, the default login Keychain may be locked or absent. Mirror Windows' `TJOMMIE_CI_HOSTED=1` pattern: unit tests use the in-memory `Vault`/`CredentialStore` traits; real Keychain integration tests either create a temporary unlocked test keychain (`security create-keychain` in a temp dir, removed in cleanup) or skip cleanly when `TJOMMIE_CI_HOSTED=1` if no unlocked keychain is available (verified in Spike S3).

3. **Guarding against Windows-only regressions:**
   - **Primary gate (compile-time proof):** The new `rust-macos` job in `.github/workflows/ci.yml` runs `cargo clippy --workspace --all-targets --locked -- -D warnings` on `macos-latest` on every PR and push to `main`. Because `windows` and `webview2-com` are only in `[target.'cfg(windows)'.dependencies]`, **any** unguarded `use windows::...`, `use webview2_com::...`, or `use std::os::windows::...` anywhere in the workspace immediately fails compilation on `macos-latest`.
   - **Secondary static gate (runs even on Windows-only local dev):** Add a Vitest/Node check (or Rust workspace test in `desktop/tests/pins.rs`) scanning `tjommie-rs/crates/*/Cargo.toml` to assert that `windows` and `webview2-com` NEVER appear outside `[target.'cfg(windows)'.dependencies]` / `[target.'cfg(windows)'.dev-dependencies]`. And keep `tjommie-rs/clippy.toml`'s `Command::new` ban active on all targets.

### Phase 1 Tasks (Bite-Sized)

#### Wave 0 — Pre-Flight Spikes (Run First; See §8)
- **T1.0 — Verify macOS GPUI build, PDFium arm64 hashes, and Keychain behavior on `macos-latest`**
  - **Files:** None committed yet (experimental branch or workflow dispatch spike; outputs recorded in `installer/tool-hashes.json` in T1.7).
  - **Change:** Confirm `gpui-pre =0.3.12` + `gpui-kit` compile on `macos-latest` with Rust `1.97.1` (and whether `xcodebuild -downloadComponent MetalToolchain` is needed); fetch `bblanchon/pdfium-binaries` `chromium/8125` `pdfium-mac-arm64.tgz` and record exact archive & `lib/libpdfium.dylib` SHA-256; test `security-framework` on `macos-latest`.
  - **Acceptance:** Go/no-go evidence recorded; exact `pdfium-mac-arm64` SHA-256 values known before T1.7.

---

#### Wave 1 — Foundation & Cargo Gating (Must land first, or in one foundation PR)

- **T1.1 — Target-gate `windows` and `webview2-com` dependencies + `spawn.rs` + `desktop/build.rs`**
  - **Files:**
    - `tjommie-rs/Cargo.toml`
    - `tjommie-rs/crates/credman/Cargo.toml`
    - `tjommie-rs/crates/daemon/Cargo.toml`
    - `tjommie-rs/crates/desktop-host/Cargo.toml`
    - `tjommie-rs/crates/desktop/Cargo.toml`
    - `tjommie-rs/crates/desktop/build.rs`
    - `tjommie-rs/crates/daemon/src/spawn.rs`
    - `tjommie-rs/crates/desktop-host/src/spawn.rs`
    - `tjommie-rs/crates/desktop/tests/pins.rs`
  - **Change:**
    - Move `windows` (in all 4 crates + dev-deps) and `webview2-com` (in `desktop-host`) under `[target.'cfg(windows)'.dependencies]` and `[target.'cfg(windows)'.dev-dependencies]`.
    - Add `[target.'cfg(unix)'.dependencies] libc = "0.2"` to `credman`, `daemon`, `desktop-host`; add `[target.'cfg(target_os = "macos")'.dependencies] security-framework = "3.7.0"` to `credman` (or `daemon` + `desktop-host`) and `objc2`/`objc2-app-kit` (matching versions already in `Cargo.lock`) to `desktop-host`.
    - Gate `CommandExt::creation_flags` inside `daemon/src/spawn.rs` and `desktop-host/src/spawn.rs` with `#[cfg(windows)]`; keep `NoWindowCommand::creation_flags()` callable everywhere (recording `self.flags` on all OSes so unit tests pass everywhere).
    - In `desktop/build.rs`, add macOS main-thread 64 MiB stack linker arg: `if target_os == "macos" { println!("cargo:rustc-link-arg-bins=-Wl,-stack_size,0x4000000"); }`.
    - Add a regression test in `desktop/tests/pins.rs` asserting that no workspace `Cargo.toml` lists `windows` or `webview2-com` outside a `target.'cfg(windows)'` section.
  - **Test:** `cargo test -p daemon spawn --locked`, `cargo test -p desktop-host spawn --locked`, `cargo test -p desktop --test pins --locked` (on Windows immediately; on macOS after Wave 2–3).
  - **Acceptance:** `Cargo.lock` resolves cleanly with `--locked`; Windows build & tests stay 100% green; `pins.rs` fails if someone adds an unguarded `windows` dependency.

---

#### Wave 2 — Core Cross-Platform Primitives (All 7 tasks touch disjoint files and can run IN PARALLEL!)

- **T1.2 — `credman` Unix lock + shared macOS Keychain backend**
  - **Files:**
    - `tjommie-rs/crates/credman/src/lib.rs` (split into `windows.rs` + `unix.rs` + optional `store.rs`)
  - **Change:**
    - Move Win32 mutex/SID code to `#[cfg(windows)] mod windows`.
    - Add `#[cfg(unix)] mod unix` implementing `Lock` via `Mutex<()>` + per-UID `flock` on `<temp_dir>/tjommie-credman-<uid>.lock` with polling timeout `WAIT` (10 s) and fallback-to-in-process-lock warning.
    - Add `#[cfg(target_os = "macos")] pub mod keychain` (using `security_framework::passwords::{get_generic_password, set_generic_password, delete_generic_password}` with service `"Tjommie"`, account = `target`, returning `Zeroizing<Vec<u8>>` and mapping `errSecItemNotFound` (`-25300`) to `Ok(None)`), wrapped inside `locked()`.
  - **Test:** Existing `credman` unit tests ported to run on Unix (lock contention, timeout fallback, `delete_gone` retry); macOS Keychain roundtrip test on a random test target (skipped if `TJOMMIE_CI_HOSTED=1` and keychain unavailable, or using ephemeral test keychain).
  - **Acceptance:** `cargo test -p credman --locked` passes on both `windows-latest` and `macos-latest`.

- **T1.3 — `daemon` POSIX paths, `fsid`, `attachments`, `account_quota`, `remote_identity`, `remote_host`**
  - **Files:**
    - `tjommie-rs/crates/daemon/src/paths.rs`
    - `tjommie-rs/crates/daemon/src/fsid.rs`
    - `tjommie-rs/crates/daemon/src/attachments.rs`
    - `tjommie-rs/crates/daemon/src/account_quota.rs`
    - `tjommie-rs/crates/daemon/src/remote_identity.rs`
    - `tjommie-rs/crates/daemon/src/remote_host.rs`
    - `tjommie-rs/crates/daemon/tests/{paths,fsid,attachments}.rs`
  - **Change:**
    - `paths.rs`: on `cfg(target_os = "macos")`, default base = `HOME/Library/Application Support`; set `0o600` on `daemon-token` and `0o700` on `root` on Unix.
    - `fsid.rs`: `#[cfg(unix)]` implementation using `(dev, ino)` from `std::os::unix::fs::MetadataExt`, `canonicalize`, and parent walk; preserves `same_location`, `is_open_file`, `is_within`, `real_path` semantics.
    - `attachments.rs`: `#[cfg(unix)]` `FileExt::read_at`/`write_at` and portable `FileTimes::set_modified`.
    - `account_quota.rs`: `#[cfg(unix)]` `lstat`/`identity_of` via `symlink_metadata`/`File::metadata` + `(dev, ino, nlink, is_symlink, is_dir, len)`.
    - `remote_identity.rs`: `#[cfg(unix)]` `host_name()` via `libc::gethostname` (fallback `"This Mac"`); platform-appropriate `IdentityError` Display string.
    - `remote_host.rs`: `#[cfg(unix)]` `lan_addresses()` via `libc::getifaddrs` returning up, non-loopback IPv4 addresses.
  - **Test:** `cargo test -p daemon --test paths --test fsid --test attachments --test remote_identity --test remote_host --test account_quota --locked`.
  - **Acceptance:** All 6 test suites pass on both Windows and macOS; `lan_addresses()` returns valid non-loopback IPv4s on macOS; `fsid` distinguishes replaced/swapped files by inode.

- **T1.4a — `daemon` credentials, CLI discovery/tree-kill, providers, worktrees, import, & project checks**
  - **Files:**
    - `tjommie-rs/crates/daemon/src/win/cred.rs`
    - `tjommie-rs/crates/daemon/src/cli.rs`
    - `tjommie-rs/crates/daemon/src/providers/{claude,codex}.rs`
    - `tjommie-rs/crates/daemon/src/worktrees.rs`
    - `tjommie-rs/crates/daemon/src/import.rs`
    - `tjommie-rs/crates/daemon/src/project_checks.rs`
    - `tjommie-rs/crates/daemon/tests/{cli,cli_worker,cred_roundtrip,import,worktrees,providers_claude,providers_codex_parse,project_checks_host,common/mod}.rs`
  - **Change:**
    - Wire `win/cred.rs` to `credman::keychain` on macOS (keeping `crate::win::cred` module path so callers and `win/mod.rs` stay untouched by this task), add POSIX `resolve()` on Unix, and update `is_production_root()` to protect `~/Library/Application Support/Tjommie`.
    - `cli.rs`: add `"darwin"` runtime detection, Unix executable names (`claude`, `codex`, `node`, `@openai/codex-darwin-<arch>`), Unix search paths (`/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`, `~/.npm-global/bin`), process-group spawning (`CommandExt::process_group(0)`) + `kill_tree`/`kill_tree_and_wait` via `killpg(SIGKILL)` + `process_gone` (`kill(pid, 0) == -1 && ESRCH`), and `open_url` via `/usr/bin/open`.
    - `providers/claude.rs`: `restrict_session_folder` uses `chmod 0o700` on Unix; `providers/codex.rs`: support `"darwin"` alongside `"win32"`.
    - `worktrees.rs`, `import.rs`, & `project_checks.rs`: Unix symlink check, macOS base-dir lookup, and Unix env allowlist (`HOME`, `SHELL`, `TMPDIR`, `USER`).
    - Update the listed `daemon/tests/*` files to spawn `/bin/sh` or `node` fixtures on Unix where Windows tests use `.exe`/PowerShell.
  - **Test:** `cargo test -p daemon --test cli --test cli_worker --test worktrees --test providers_claude --test providers_codex_parse --test project_checks_host --locked` (and `cred_roundtrip`/`import` with macOS keychain or mock seam).
  - **Acceptance:** CLI discovery, process-group tree kill, Claude session folder `0700`, worktrees, and credential namespacing pass on both `macos-latest` and `windows-latest`.

- **T1.4b — `daemon` `win/*` isolation gating, startup, folder protection, project review runtime, & CLI entry**
  - **Files:**
    - `tjommie-rs/crates/daemon/src/lib.rs`
    - `tjommie-rs/crates/daemon/src/main.rs`
    - `tjommie-rs/crates/daemon/src/win/mod.rs`
    - `tjommie-rs/crates/daemon/src/win/boundary.rs` (extract/gate Windows native impl; keep portable types + stub `WorkerBoundary`)
    - `tjommie-rs/crates/daemon/src/protect.rs`
    - `tjommie-rs/crates/daemon/src/startup.rs`
    - `tjommie-rs/crates/daemon/src/project_review_runtime.rs`
    - `tjommie-rs/crates/daemon/tests/{bots,setup,startup,main,project_review_runtime}.rs`
  - **Change:**
    - Split `win/mod.rs` so `acl`, `logon`, `worker`, `acceptance`, `diag`, `policy_observer` are `#[cfg(windows)]`; keep shared pure types (`BoundaryError`, `PolicyReceipt`, `Protection`, `BotHome`, `ProtectedAccount`, `ProtectedPaths`, and a `!windows` `WorkerBoundary` stub) portable so `startup.rs`, `protect.rs`, `m5.rs`, `project_review_*`, `bots.rs`, and `account_handlers.rs` compile cleanly without sprawling `#[cfg]` noise.
    - `protect.rs`: apply `chmod 0o700` to protected account/bot folders on Unix (replacing Windows `icacls` ACL pass).
    - `main.rs`: `--provision-worker` / `--accept-worker` exit non-zero with a clear macOS-not-supported message on `!cfg(windows)`.
    - `project_review_runtime.rs`: `cfg(windows)`-gate reparse-point & PowerShell trap helpers; fail closed on `!cfg(windows)` matching `project_review_policy.rs:L339`.
    - `startup.rs`: wire unisolated mode cleanly on macOS (same path Windows uses when worker isolation is not configured).
  - **Test:** `cargo test -p daemon --locked --no-fail-fast` and `cargo test -p daemon --features provider-fixtures --locked --no-fail-fast` on macOS and Windows.
  - **Acceptance:** `daemon` builds with `-D warnings` and passes its entire non-Windows-worker test suite on `macos-latest` and `windows-latest`; `tjommie-daemon --dev` starts on macOS, serves `/health`, and runs a provider-fixtures turn end-to-end.

- **T1.5 — `desktop-host` core OS services (dirs, owner_safety, daemon_process, Keychain, links, single_instance, crash/build_id, diagnostics, perf, speech, vault/entry)**
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/identity.rs`
    - `tjommie-rs/crates/desktop-host/src/app_dirs.rs`
    - `tjommie-rs/crates/desktop-host/src/owner_safety.rs`
    - `tjommie-rs/crates/desktop-host/src/daemon_process.rs`
    - `tjommie-rs/crates/desktop-host/src/device_keys.rs`
    - `tjommie-rs/crates/desktop-host/src/vault/credential.rs`
    - `tjommie-rs/crates/desktop-host/src/vault/entry.rs`
    - `tjommie-rs/crates/desktop-host/src/links.rs`
    - `tjommie-rs/crates/desktop-host/src/shell/single_instance.rs`
    - `tjommie-rs/crates/desktop-host/src/crash.rs`
    - `tjommie-rs/crates/desktop-host/src/build_id.rs`
    - `tjommie-rs/crates/desktop-host/src/diagnostics.rs`
    - `tjommie-rs/crates/desktop-host/src/perf.rs`
    - `tjommie-rs/crates/desktop-host/src/speech/{model,resources,runtime}.rs`
  - **Change:**
    - `identity.rs`, `app_dirs.rs`, `owner_safety.rs`: macOS `~/Library/Application Support/<folder>` paths, bundle IDs `dev.tjommie.app` (`production`), `dev.tjommie.app.dev` (`dev`), `dev.tjommie.app.updatetest` (`updatetest`), `dev.tjommie.app.e2e` (`e2e`) matching Android's `packages/mobile/capacitor.config.ts:6` (while keeping Windows AUMIDs unchanged for R1 compatibility), non-`.exe` names, and fail-closed `owner_safety` protecting `~/Library/Application Support/Tjommie` when `HOME` is unset or aliased via symlinks/`..`/case.
    - `daemon_process.rs`: `DAEMON_BIN` without `.exe`, bundle lookup `Contents/Resources/daemon/tjommie-daemon` (fallback to `target/debug/tjommie-daemon` from source).
    - `device_keys.rs` & `vault/credential.rs`: macOS Keychain backend via `credman::keychain` + POSIX `resolve()`.
    - `vault/entry.rs`: `#[cfg(target_os = "macos")] exclude_from_capture_ns_window` setting `NSWindowSharingNone` via `objc2-app-kit`.
    - `links.rs`: `/usr/bin/open` (`open_external`, `open_folder`, `open_notes`) and `/usr/bin/open -R` (`show_in_folder`).
    - `shell/single_instance.rs`: `flock` + Unix domain socket listener for `Launch::First` / `Launch::Second` + `on_show`.
    - `crash.rs` & `build_id.rs`: Mach-O `LC_UUID` reader in `build_id.rs`; `Backtrace::force_capture()` on `!windows`; skip `RegisterApplicationRestart`.
    - `diagnostics.rs`: macOS process RSS (`proc_pidinfo`), platform label, GPU name, browser runtime status.
    - `perf.rs`: `mach_absolute_time` / `Instant` counter on macOS; no-op stubs for MMCSS/taskbar.
    - `speech/{model,resources,runtime}.rs`: `statvfs` disk-space check; accept `"darwin"`/`"arm64"` + `"whisper-cli"`.
  - **Test:** `cargo test -p desktop-host --lib --locked` (specifically `owner_safety`, `app_dirs`, `identity`, `links`, `shell::single_instance`, `build_id`, `crash`, `device_keys`, `vault::credential`, `speech::model`).
  - **Acceptance:** Every unit test in those modules passes on both `macos-latest` and `windows-latest`; `second_launch_signals_first` passes with two spawned processes on macOS.

- **T1.6 — `desktop-host` `cfg`-gating of Phase-2 subsystems (browser, media, shell tray/notify/login/animation, updater) + portable `Bounds`**
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/browser/{mod,com,cdp,engine}.rs`
    - `tjommie-rs/crates/desktop-host/src/browser/engine/{commands,events,input,vault}.rs`
    - `tjommie-rs/crates/desktop-host/src/browser/tools/{files,reply}.rs`
    - `tjommie-rs/crates/desktop-host/src/media.rs`
    - `tjommie-rs/crates/desktop-host/src/shell/{mod,animation,login_item,notify,registry,tray}.rs`
    - `tjommie-rs/crates/desktop-host/src/updater/{feed,mod,version_info,tests}.rs`
    - `tjommie-rs/crates/desktop-host/tests/{browser_*,media_viewer,sleep_timer,vault_fill,daemon_process,common/mod}.rs`
  - **Change:**
    - Add a portable `pub struct Bounds { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }` in `desktop_host::browser` (with `From<Bounds> for RECT` under `cfg(windows)`).
    - `cfg(windows)`-gate `browser/com.rs` and WebView2 engine implementation; provide a clean `#[cfg(not(windows))]` `Engine` stub exposing the exact same public API (`EngineConfig`, `Engine`, `HostEvent`, `Reply`, etc.) that returns an honest `EngineError::Refused("Embedded browser on macOS is coming in Phase 2.")`. Keep all 24 portable `browser/` modules (`tools/*`, `access`, `policy`, `profiles`, `lifecycle`, `stream`, `host`, `host_bridge`, etc.) compiled and unit-tested on macOS!
    - `browser/tools/files.rs`: `cfg(windows)`-gate `GetShortPathNameW` (Unix passes path through directly).
    - `media.rs`: `#[cfg(not(windows))]` stub returning unavailable.
    - `shell/`: `cfg(windows)`-gate `registry.rs`; provide macOS `animation.rs` reading `reduceMotion` preference; provide honest no-op Phase-1 stubs for `tray.rs`, `notify.rs`, `login_item.rs`.
    - `updater/`: `cfg(windows)`-gate `version_info.rs` and Windows installer exec; on macOS return `UpdaterState::Disabled` / clear message until Phase 2.
    - Gate WebView2-dependent integration tests in `desktop-host/tests/` under `#![cfg(windows)]`; keep portable integration tests (`device_settings`, `host_bridge`, `hosts`, `login_unserved`, `no_feed_in_binary`, `remote_*`, `vault_host`, `vault_login`, `vault_storage`) enabled on macOS.
  - **Test:** `cargo test -p desktop-host --locked --no-fail-fast`.
  - **Acceptance:** `desktop-host` compiles cleanly with `-D warnings` and passes all portable lib + integration tests on `macos-latest`.

- **T1.7 — `pdfium` for macOS (`libpdfium.dylib` with pinned SHA-256 + fetch script)**
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/pdf.rs`
    - `tjommie-rs/crates/desktop/src/ui/files/pdf.rs`
    - `tjommie-rs/tools/fetch-pdfium.sh` (new, POSIX bash)
    - `installer/tool-hashes.json`
    - `scripts/tool-hashes.test.ts`
  - **Change:**
    - In `desktop-host/src/pdf.rs`: define platform-pinned `PDFIUM_SHA256` (`#[cfg(all(target_os = "macos", target_arch = "aarch64"))]` using the exact hash verified in Spike S2 for `chromium/8125`'s `pdfium-mac-arm64.tgz` → `lib/libpdfium.dylib`; optional `x86_64` pin if Decision 4 includes Intel). Implement `#[cfg(unix)] held_open()` (reject symlinks, open read-only, `flock(LOCK_SH)`). Make `PdfError` messages name `libpdfium.dylib` on macOS.
    - In `desktop/src/ui/files/pdf.rs`: locate `libpdfium.dylib` in `Contents/Frameworks/libpdfium.dylib` (bundled `.app`), `TJOMMIE_PDFIUM_LIB` (also honour `TJOMMIE_PDFIUM_DLL`), or `tjommie-rs/resources/pdfium/libpdfium.dylib` (source run).
    - Create `tjommie-rs/tools/fetch-pdfium.sh` mirroring `fetch-pdfium.ps1`: downloads `pdfium-mac-arm64.tgz` into `mktemp -d`, checks archive SHA-256 via `shasum -a 256`, extracts `lib/libpdfium.dylib`, checks dylib SHA-256, optionally extracts `LICENSE` + `licenses/*`, copies atomically to destination, cleans up temp dir.
    - Record `pdfium-mac-arm64` in `installer/tool-hashes.json` and cover its schema in `scripts/tool-hashes.test.ts`.
  - **Test:** `TJOMMIE_PDFIUM_DLL=<fetched libpdfium.dylib> cargo test -p desktop-host pdf:: --locked` on `macos-latest` (`range_reads_only`, `unreadable_and_damaged_pdfs_are_errors`, `a_dll_that_is_not_the_pinned_build_is_refused_before_it_loads`).
  - **Acceptance:** Real PDFium range-reads and BGRA rendering pass on `macos-latest` with hash verification enforced before `dlopen`.

---

#### Wave 3 — `desktop` GPUI App Port (Depends on T1.5, T1.6, T1.7)

- **T1.8 — `desktop` crate macOS compatibility + early win: live remote bot-browser pane (`remote.rs`)**
  - **Files:**
    - `tjommie-rs/crates/desktop/src/main.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
    - `tjommie-rs/crates/desktop/src/speech.rs`
    - `tjommie-rs/crates/desktop/src/test_driver.rs`
    - `tjommie-rs/crates/desktop/src/ui/browser/{local,panel,panel_variant}.rs` (keep `remote.rs`, `stream.rs`, `chrome.rs` active!)
    - `tjommie-rs/crates/desktop/src/ui/files/media.rs`
    - `tjommie-rs/crates/desktop/src/ui/vault_entry.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/data.rs`
    - `tjommie-rs/crates/desktop/src/ui/settings/{about,diagnostics,general}.rs`
    - `tjommie-rs/crates/desktop/tests/{e2e_keyboard_navigation,e2e_window,common/mod}.rs`
  - **Change:**
    - `main.rs`: `#![cfg_attr(windows, windows_subsystem = "windows")]`.
    - `services.rs`: `#[cfg(not(windows))]` show/hide using GPUI `window.activate_window()` / `cx.activate(true)` and `AppDirs` macOS paths (no `APPDATA`).
    - `speech.rs`: use `WHISPER_BIN` constant and macOS `AppDirs`.
    - **Remote browser early win (`ui/browser/{panel,local,panel_variant}.rs`):** Confirmed by audit that `remote.rs` has **0 Windows APIs** and `panel.rs`'s entire `is_remote(cx)` path (`panel.rs:L286,325,568,889-892,970,1003,1038`) already bypasses `LocalBrowser` and draws `RemotePicture` (`stream.rs`) + `chrome.rs`. Replace `windows::Win32::Foundation::RECT` at `panel.rs:L492` with portable `desktop_host::browser::Bounds`, `cfg(windows)`-gate `window_hwnd` and WebView2 engine calls inside `local.rs`, and keep `panel.rs` drawing the remote pane unconditionally on macOS! On macOS local hosts, `local.rs` shows a clean "Local browser on macOS is coming in Phase 2" empty-state panel; on paired remote hosts (such as a Windows PC), the Browser tab streams and controls the remote PC's bot browser live in Phase 1. Implement `panel_variant.rs` CPU sampling via `host_statistics` on macOS (or `cfg`-gated fallback).
    - `ui/files/media.rs`: switch to portable `Bounds` and show Phase-1 placeholder on macOS.
    - `ui/vault_entry.rs`: match `RawWindowHandle::AppKit(handle)` → `exclude_from_capture_ns_window`.
    - `ui/shell/data.rs:L41` & `ui/settings/general.rs:L21`: fall back to `USER` env var on Unix for the host-button initial; make the login-item copy platform-aware.
    - `test_driver.rs`: `#[cfg(unix)]` owner-only (`0o600`) Unix domain socket server at `$TMPDIR/tjommie-ui-<pid>.sock` speaking the exact same newline-delimited JSON protocol as the Windows named pipe (preserving the `pins.rs` invariant that `"tjommie-ui-"` appears in the binary *only* with `--features test-driver`).
    - Ensure every new GPUI handler registration obeys `tjommie-rs/tools/check-guarded.ps1`.
    - Gate Windows-only `e2e_*` tests cleanly where needed; keep `pins.rs`, `theme_keys.rs`, `ui::browser::panel_tests`, and GPUI `TestAppContext` view tests running on macOS.
  - **Test:** `cargo test -p desktop --lib --locked` (including `ui::browser::panel_tests` verifying remote browser frame rendering on macOS), `cargo test -p desktop --test pins --test theme_keys --locked`, `pwsh ./tools/check-guarded.ps1`.
  - **Acceptance:** `tjommie-desktop` compiles and passes all unit/view/pin tests on `macos-latest` and `windows-latest`; `check-guarded.ps1` passes with zero unguarded handlers; a GPUI view test on `macos-latest` proves `BrowserPanel` renders a streamed `RemotePicture` frame (`is_remote == true`) while gating local WebView2 calls cleanly.

---

#### Wave 4 — CI Gate, Verification, & Changelog (Depends on Wave 3)

- **T1.9 — Add `rust-macos` CI job to `.github/workflows/ci.yml` (+ optional `rust-dev.yml`)**
  - **Files:**
    - `.github/workflows/ci.yml`
    - `.github/workflows/rust-dev.yml` (optional: add `dev-macos` artifact job)
    - `CHANGELOG.md` (add `## Unreleased` plain-English line per `AGENTS.md` when Phase 1 lands user-facing macOS support)
  - **Change:**
    - Add `rust-macos` job in `ci.yml`:
      - `runs-on: macos-latest`, `timeout-minutes: 90`, `working-directory: tjommie-rs`, `env: { MACOSX_DEPLOYMENT_TARGET: '15.0' }`.
      - **Runner version policy:** GitHub Actions `macos-latest` already runs macOS 15 (Sequoia), so it covers our macOS 15 minimum directly with no macOS 14 runner job needed. If GitHub advances `macos-latest` to macOS 16 or newer during this work, pin `runs-on: macos-15` (or keep a pinned `macos-15` job alongside `macos-latest`) while keeping `MACOSX_DEPLOYMENT_TARGET=15.0` so CI continues testing on the minimum supported OS.
      - Steps: `actions/checkout` (pinned SHA, `persist-credentials: false`), `actions/setup-node` (Node 24), `npm ci` (at repo root, for interop tests), `rustup toolchain install`, verify Metal toolchain (`xcrun --find metal` / download if needed per Spike S1), `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo clippy -p daemon --all-targets --features provider-fixtures --locked -- -D warnings`, `pwsh ./tools/check-guarded.ps1 -SelfTest && pwsh ./tools/check-guarded.ps1`, `python3 -I tools/perf/frame-stats.py --self-test`, fetch pinned macOS `libpdfium.dylib` via `./tools/fetch-pdfium.sh` and export `TJOMMIE_PDFIUM_DLL`, `cargo test --workspace --locked --no-fail-fast` (`TJOMMIE_CI_HOSTED: '1'`), verify dev/e2e binaries have no update feed (same `Assert-NoFeed` check against `target/debug/tjommie-desktop`), `cargo test -p daemon --features provider-fixtures --locked --no-fail-fast`.
    - Validate workflow YAML via `scripts/workflows.test.ts`.
  - **Test:** PR run on GitHub Actions shows both `rust` (`windows-latest`) and `rust-macos` (`macos-latest`) green; `npm test` (TS suite) green.
  - **Acceptance:** Any PR introducing an unguarded `windows::`, `webview2_com`, or `std::os::windows` reference fails `rust-macos` automatically.

- **T1.10 — Real-Mac Smoke Verification (Manual / Paseo MacBook host if approved in Decision 4)**
  - **Files:** None (verification checklist; document any macOS dev setup notes in `docs/DEVELOPMENT.md` if needed).
  - **Checks:**
    1. Build `tjommie-daemon` and `tjommie-desktop` in dev identity; confirm data lands in `~/Library/Application Support/Tjommie-rs`, ports `47200`/`47201`, and `owner_safety` refuses `~/Library/Application Support/Tjommie`.
    2. Launch app: verify GPUI Metal rendering, fonts (Archivo + JetBrains Mono), Lucide icons, dark/light theme, single-instance focus-on-second-launch.
    3. Add API key → confirm stored in macOS Keychain under `Tjommie/<ns24>/account/...`; restart app → key loads cleanly.
    4. Run a chat turn with local `claude` or `codex` CLI; press Stop mid-turn → confirm child process tree exits cleanly (`killpg`).
    5. Open a PDF attachment → confirm `libpdfium.dylib` renders pages via range reads.
    6. Pair existing Android companion app over LAN (`47201`) and relay → confirm Noise handshake, chat sync, and host name display work identically to a Windows host.
    7. Pair the Mac with the Windows PC host and open the Browser panel for a Windows bot → confirm `remote.rs` + `panel.rs` streams live frames and forwards clicks/navigation from macOS in Phase 1.
  - **Acceptance:** All 7 smoke checks pass with zero crashes in `logs/desktop-crash.log`.

### Phase 1 Parallelization Map (Plus Independent Windows-First Track K)

```text
Independent / Can start immediately on Windows 11 (zero macOS blocker):
  [Track K: Kiln Glass Theme]  TK.0 (S7) -> TK.1 (schema/tokens) -> TK.2 (backdrop) + TK.3 (Reduce Transp.) + TK.4 (WCAG AA) -> TK.5 (Settings UI)
  [Windows Agent Parity]       T2.W1 (align Windows agent chips/avatars to Aegis bot colours & 8 shapes)

macOS Port Phase 1:
Wave 0:  [T1.0 Spikes: GPUI Metal CI, PDFium arm64 hash, Keychain CI]
                           |
Wave 1:  [T1.1 Cargo.toml target-gating + spawn.rs + build.rs + pins.rs]
                           |
         +--------+--------+--------+--------+--------+--------+
         |        |        |        |        |        |        |
Wave 2: [T1.2]  [T1.3]  [T1.4a]  [T1.4b]  [T1.5]   [T1.6]   [T1.7]
        credman daemon- daemon-  daemon-  d-host   d-host   pdfium
                core    cli/cred win/gate OS core  stubs    macOS
         +--------+--------+--------+--------+--------+--------+
                           |
Wave 3:  [T1.8 desktop crate GPUI/services/ui/remote-browser/test_driver]
                           |
Wave 4:  [T1.9 ci.yml rust-macos job]  --->  [T1.10 Real-Mac smoke + Android & Windows pairing]
```
*(Note: `T1.3`, `T1.4a`, and `T1.4b` touch completely disjoint files inside `daemon/src/` and `daemon/tests/`, and `T1.5`, `T1.6`, and `T1.7` touch completely disjoint files inside `desktop-host/src/`. All seven Wave 2 tasks can run concurrently in isolated worktrees with zero merge conflicts. Track K touches `scripts/aegis-theme.ts`, `design/themes/*`, `desktop/src/{theme,ui/style,ui/settings/appearance}.rs`, `desktop/tests/theme_keys.rs`, and `desktop-host/src/{device_settings,shell/transparency}.rs` — disjoint from Wave 1–2, sharing only `device_settings.rs` and `app.rs` at merge time.)*

---

## 6. Phase 2, Aegis Mac Chrome, Kiln (Glass) Theme, & Phase 3

### Phase 2: Full macOS Desktop Product & Distribution

1. **Embedded Browser (Approved: Decision 1d, with 1b stepping stone in Phase 2a):**
   - Extract `CdpTransport` trait in `desktop-host/src/browser/cdp.rs` (`WebView2Transport` on Windows; `WebSocketCdpTransport` using `tokio-tungstenite` on macOS).
   - Add `browser/chromium.rs` discovering `/Applications/Google Chrome.app` (or downloading pinned Chrome for Testing on demand) and spawning per-bot instances with `--remote-debugging-port=0 --user-data-dir=<bot_profile_dir>` (compliant with Chrome 136+).
   - Wire `desktop/src/ui/browser/local.rs` on macOS to reuse `remote.rs`'s screencast frame renderer + keyboard/mouse input forwarding, plus a "Pop out to Chrome" button for interactive logins/passkeys.

2. **Media Viewer (`desktop-host/src/media.rs`, `desktop/src/ui/files/media.rs` — Approved: `WKWebView` / `AVPlayerView`):**
   - Implement lightweight `WKWebView` (with `WKURLSchemeHandler` backed by `RangeSource` for HTTP `206 Partial Content` range streaming) or `AVPlayerView` attached to GPUI's `NSWindow`, independent of Chromium.

3. **Local Speech Runtime (`whisper.cpp` + CoreAudio — Approved: Metal enabled):**
   - Add `packages/desktop/scripts/build-speech-runtime-macos.sh` building pinned `whisper.cpp` commit `d1be6fde11ac6e0407606b4e42fe72d34add8037` statically with `-DGGML_METAL=ON -DGGML_METAL_EMBED_LIBRARY=ON -DCMAKE_OSX_DEPLOYMENT_TARGET=15.0` (and `MACOSX_DEPLOYMENT_TARGET=15.0`).
   - Update `packages/desktop/scripts/check-speech-resources.ts` to validate `platform: "darwin"` + `arch: "arm64"`.
   - Implement `desktop-host/src/speech/permission.rs` using `AVCaptureDevice::authorizationStatusForMediaType(AVMediaTypeAudio)` + `requestAccessForMediaType`, and add `NSMicrophoneUsageDescription` to `Info.plist`.
   - Verify `cpal` 0.18.2 CoreAudio capture & 16 kHz resampling on real Mac hardware.

4. **macOS Shell Integration (`desktop-host/src/shell/`):**
   - **Menu-bar item (`tray.rs`):** `NSStatusItem` (`NSStatusBar::systemStatusBar`) with template monochrome icon (adapts to light/dark menu bar automatically), Open / Hide / Quit menu items, badge indicator for active bots.
   - **Notifications (`notify.rs`):** `UNUserNotificationCenter` (requires `.app` bundle + bundle ID `dev.tjommie.app` + delegate handling click-to-focus on main run loop).
   - **Login item (`login_item.rs`):** `SMAppService::mainAppService()` (via `objc2-service-management`, natively supported on macOS 15+), honoring `Identity::login_item` (`true` only in production).
   - **Reduced motion (`animation.rs`) & Reduced transparency / Increase contrast (`transparency.rs`, see `TK.3`):** Live observers on `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification`.
   - **Dock badge (`dock.rs`, see `T2.M5`):** `NSApp.dockTile.badgeLabel` counting waiting approvals.
   - **Window lifecycle (`desktop/src/services.rs`):** Native macOS red-button close-to-menu-bar / Dock reopen (`applicationShouldHandleReopen`) behavior, plus native menus (`T2.M3`) and separate Settings window (`T2.M4`).

5. **Aegis on macOS Chrome, Menus, Separate Settings Window, Mac Type Scale, Dock Badge, & Windows Parity:** Full bite-sized tasks `T2.M1`–`T2.M5` and `T2.W1` below.

6. **Kiln (Glass) Theme (Cross-Platform — macOS & Windows 11):** Full bite-sized tasks `TK.0`–`TK.5` below (can land on Windows 11 first, before the Mac port finishes).

7. **Tjommie Notch (Dynamic-Island Live Surface — Full Plan in §7):**
   - Borderless, transparent, non-activating GPUI overlay hugging the MacBook camera notch (**always black** at the physical notch; **theme-following pill** on non-notch displays; concurrency set to **badge by priority**), showing live bot turn status, approvals, `done`/`failed` notices, and quick actions, with `NSWindowSharingNone` content protection and zero-GPU-wake idle budget. See §7 for states, AppKit mechanics, design pass, and bite-sized tasks `T2.N0`–`T2.N5`.

8. **Packaging (`.app` Bundle & `.dmg`), Signing, & Notarisation (Approved: Decision 3 Signed & Notarised, Decision 4 `aarch64-apple-darwin` first, macOS 15+ minimum):**
   - New `installer/macos/` scripts:
     - Generate `Tjommie.app` (`Contents/Info.plist` from `package.json` version + macOS bundle ID `dev.tjommie.app` + `LSMinimumSystemVersion` = `15.0`, `Contents/MacOS/Tjommie`, `Contents/Resources/daemon/tjommie-daemon`, `Contents/Resources/speech/whisper-cli` + licenses, `Contents/Resources/third-party-notices.txt`, `Contents/Frameworks/libpdfium.dylib` + `Contents/Resources/pdfium-licenses/`, `Contents/Resources/AppIcon.icns`), compiling all Rust and native binaries with `MACOSX_DEPLOYMENT_TARGET=15.0`.
     - Create `Tjommie-<version>-arm64.dmg` via `hdiutil create` (read-only compressed `UDZO` with `/Applications` symlink).
     - Extract `dSYM` bundles (`dsymutil` on `tjommie-desktop` & `tjommie-daemon`) into `Tjommie-<version>-macos-symbols.zip`.
   - **Developer ID Signing & Notarisation:**
     - Import Developer ID Application `.p12` into an ephemeral CI keychain; `codesign --force --options runtime --timestamp` inside-out (`libpdfium.dylib` → `whisper-cli` → `tjommie-daemon` → `Tjommie.app`, with hardened-runtime entitlements plist: `com.apple.security.device.audio-input` and `com.apple.security.cs.allow-jit` only if needed).
     - Submit `.dmg` with `xcrun notarytool submit --wait`, staple with `xcrun stapler staple`, verify with `spctl --assess --type open --context context:primary-signature`.
     - **PDFium Hardened Runtime note:** Because `codesign` modifies `libpdfium.dylib`, verify upstream `PDFIUM_SHA256` *before* signing in CI, and at runtime on signed macOS `.app` builds validate `libpdfium.dylib` via macOS Library Validation (`SecStaticCodeCheckValidity` matching the app's Team ID) or hash only the pre-signature Mach-O segments (see §8 Risk R2).

9. **macOS Auto-Updater (`desktop-host/src/updater/` — Approved: Custom Rust updater with `latest-mac.yml`):**
   - Production macOS builds point `PRODUCTION_FEED` at `https://github.com/tsnyders/tjommie/releases/latest/download/latest-mac.yml`.
   - Extend `updater/feed.rs` on macOS to accept `.zip` (for seamless in-place `.app` swap without mounting a DMG) or `.dmg`.
   - Verify SHA-512, extract to temp dir, verify `Info.plist` `CFBundleIdentifier == identity.app_id` (`dev.tjommie.app`) and `codesign --verify` Team ID match, then launch a detached shell helper that waits for current PID exit, atomically swaps `/Applications/Tjommie.app`, and runs `open -a /Applications/Tjommie.app --args --updated`.

---

### Aegis on macOS Chrome, Menus, Separate Settings Window, & Windows Parity (Phase 2 — Lane F + `T2.W1`)

Grounded in `design/macos/aegis/index.html` and `design/macos/aegis/mac-type-scale.json` (Aegis stays the default theme).

- **`T2.M1` — macOS Type Scale Overrides (`design/macos/aegis/mac-type-scale.json` → `aegis.json` `type.mac`)**
  - **Files:**
    - `scripts/aegis-theme.ts`
    - `tjommie-rs/design/themes/aegis.json` (regenerated via `node scripts/aegis-theme.ts`)
    - `tjommie-rs/crates/desktop/src/theme.rs`
    - `tjommie-rs/crates/desktop/src/ui/style.rs`
    - `tjommie-rs/crates/desktop/tests/theme_keys.rs`
  - **Change:**
    - Update `scripts/aegis-theme.ts` to merge `design/macos/aegis/mac-type-scale.json`'s `type.mac` block (all 15 role names matching `type.desktop`, overriding only `size` and `lineHeight` for macOS) into `tjommie-rs/design/themes/aegis.json` without modifying a single Windows `type.desktop` or `type.phone` value, so CI's `node scripts/aegis-theme.ts --check` stays green (see §8 Risk R4).
    - Extend `Typography` in `desktop/src/theme.rs` with `pub mac: TypeScale` (preserving `#[serde(deny_unknown_fields)]`), and update `ui/style.rs`'s `desktop_type` helper to select `theme.r#type.mac` under `#[cfg(target_os = "macos")]` and `theme.r#type.desktop` on Windows.
    - Keep `tests/theme_keys.rs` checking `type.desktop`, `type.mac`, and `type.phone` key parity across themes.
  - **Test:** `node scripts/aegis-theme.ts --check`, `cargo test -p desktop --test theme_keys --locked`, plus unit test asserting Windows `type.desktop` values are byte-identical to pre-change baselines while macOS reads `type.mac`.
  - **Acceptance:** macOS uses the exact `mac-type-scale.json` scale; Windows typography is unchanged; `aegis-theme.ts --check` and `theme_keys` pass on both OSes.

- **`T2.M2` — Native macOS Borderless Chrome & 264 px Sidebar with Traffic Lights** *(Depends on `T1.8`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/app.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/mod.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/sidebar.rs`
    - `tjommie-rs/crates/desktop/src/theme.rs` / `ui/style.rs`
  - **Change:**
    - In `app.rs` (`#[cfg(target_os = "macos")]`), set `WindowOptions.titlebar = Some(TitlebarOptions { title: None, appears_transparent: true, traffic_light_position: Some(point(px(16.0), px(18.0))) })` (matching `design/macos/aegis/index.html` sidebar inset; verify exact pixel coordinate against Retina traffic-light vertical centering on real Mac hardware).
    - In `ui/shell/mod.rs`: omit the 32 px top Windows titlebar strip and `caption_buttons(theme)` on macOS so main content runs flush to the top edge of the window with a subtle drag region; keep Windows' 32 px titlebar and caption buttons untouched.
    - In `ui/shell/sidebar.rs`: set sidebar width to **264 px** on macOS (keeping Windows at `theme.layout.sidebar` = 272 px), reserve top traffic-light clearance beside the sidebar collapse button, and add the **Settings gear button** in the sidebar footer beside `"This Mac"` (alongside `"New agent"`).
    - Keep every interactive handler wrapped in `guarded(` per `check-guarded.ps1`.
  - **Test:** GPUI view test verifying macOS sidebar width = 264 px, footer gear button presence, and absence of Windows caption buttons on macOS (while Windows tests still assert 272 px + caption buttons); `pwsh ./tools/check-guarded.ps1`.
  - **Acceptance:** No title bar renders on macOS; red/yellow/green traffic lights sit cleanly inside the 264 px sidebar; dragging the top strip moves the window; Windows layout is untouched.

- **`T2.M3` — Real macOS Menus (`cx.set_menus`) + `Agent` Menu & Keymap Parity** *(Depends on `T1.8`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/menus.rs` (new)
    - `tjommie-rs/crates/desktop/src/app.rs`
    - `tjommie-rs/crates/desktop/src/keymap.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
  - **Change:**
    - Register native macOS menus via `cx.set_menus(...)` on `#[cfg(target_os = "macos")]` matching `design/macos/aegis/build.mjs`:
      - **`Tjommie` app menu:** About Tjommie, Check for Updates…, Settings… (`⌘,`), Pair a Device…, Switch PC, Services, Hide (`⌘H`), Hide Others (`⌥⌘H`), Show All, Quit (`⌘Q`).
      - **`Edit` / `View` / `Window` standard menus:** Undo/Redo/Cut/Copy/Paste/Select All, Toggle Sidebar, Minimize/Zoom/Bring All to Front.
      - **`Agent` menu:** New Agent… (`⌘N`), New Room… (`⇧⌘N`), **Approve (`⌘↩`)**, **Deny (`⌘⌫`)**, Always Allow (`⌥⌘↩`), Pause/Resume active agent (`⇧⌘P`), Show Browser (`⇧⌘B`), Agent Settings… (`⌘I`), and quick-switch bots (`⌘1`–`⌘4`).
    - Add missing actions (`Deny`, `AlwaysAllow`, `OpenSettings`, `Quit`, `NewAgent`, `NewRoom`) to `desktop/src/keymap.rs` and bind macOS `cmd-*` shortcuts cleanly under `#[cfg(target_os = "macos")]` (explicitly resolving the conflict where `keymap.rs` today hardcodes `ctrl-enter` / `ctrl-b` and has no `Deny` or `OpenSettings` actions; Windows keeps its existing `ctrl-*` bindings untouched; note `Show Browser` is `⇧⌘B` on macOS vs `Ctrl+B` on Windows).
    - Update dynamic `Agent` menu labels/enabled states (e.g., `Pause <Bot>`) when active bot or pending approval state changes.
  - **Test:** Unit tests in `desktop/src/keymap.rs` and `desktop/src/menus.rs` verifying menu tree structure, `Approve` (`cmd-enter`) and `Deny` (`cmd-backspace`) action dispatch, and `OpenSettings` (`cmd-,`) dispatch; `check-guarded.ps1`.
  - **Acceptance:** Native macOS menu bar shows `Tjommie`, `Edit`, `Agent`, `View`, `Window`; `⌘↩` approves, `⌘⌫` denies, and `⌘,` opens the Settings window.

- **`T2.M4` — Separate macOS Settings Window (`⌘,` + Sidebar Footer Gear)** *(Depends on `T2.M2`, `T2.M3`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/ui/settings/window.rs` (new)
    - `tjommie-rs/crates/desktop/src/ui/settings/mod.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/sidebar.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/mod.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
  - **Change:**
    - Implement a singleton secondary GPUI window for Settings on macOS (`open_or_focus_settings_window(cx)`): if already open, activate/focus it; otherwise open a compact native-titled Settings window hosting the existing `ui/settings/` tabs (General, Appearance, Accounts, Devices, Diagnostics, About) with live theme/backdrop updates.
    - Wire `OpenSettings` (`⌘,`), the `Tjommie → Settings…` menu item, and the sidebar footer gear button beside `"This Mac"` to `open_or_focus_settings_window`.
    - On macOS, remove `"Settings"` from the top sidebar navigation list (leaving the 4 core sections: Agents, Rooms, Projects, Routines per `design/macos/aegis/index.html`) and intercept `Route::Settings` / `Route::Account` transitions to open/focus the Settings window instead of replacing the main conversation pane. Keep Windows' in-window `Route::Settings` unchanged so Windows UI and e2e tests do not regress.
  - **Test:** GPUI `TestAppContext` test verifying opening Settings via action/gear creates one Settings window, a second trigger reuses/focuses it rather than spawning duplicates, and closing cleans up the tracked `WindowHandle`; Windows test confirms in-window Settings route still works.
  - **Acceptance:** `⌘,` and the footer gear open a dedicated macOS Settings window; top sidebar has 4 nav items on macOS; Windows behavior is unchanged.

- **`T2.M5` — macOS Dock Badge for Waiting Approvals (`NSApp.dockTile.badgeLabel`)** *(Depends on `T1.8`)*
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/shell/dock.rs` (new)
    - `tjommie-rs/crates/desktop-host/src/shell/mod.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
  - **Change:**
    - Add `pub fn set_approval_badge(count: usize)` in `desktop-host/src/shell/dock.rs`: on `#[cfg(target_os = "macos")]`, uses `objc2-app-kit 0.3.2` (`NSApplication::sharedApplication(mtm).dockTile().setBadgeLabel(...)`) on the main thread to set `Some(&NSString::from_str(&count.to_string()))` when `count > 0` and `None` when `count == 0`. Provide a clean no-op on non-macOS targets.
    - Subscribe in `desktop/src/services.rs` to pending approval state changes (`ApprovalAdded`, `ApprovalResolved`, host switch, disconnect) and update the Dock badge immediately (clearing to empty on disconnect/quit).
  - **Test:** Unit tests for badge label formatting (`0` → cleared, `1` → `"1"`, `> 99` → `"99+"` or exact count per spec) + macOS integration smoke check on real Mac confirming Dock icon badge appears on `ApprovalAdded` and clears on `ApprovalResolved`.
  - **Acceptance:** Dock icon shows exact waiting-approval count in real time and clears cleanly when all approvals resolve or app exits.

- **`T2.W1` — Windows Parity: Align Windows Agents to Aegis Bot Colours & Shapes** *(Small, independent — can run anytime on Windows!)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/ui/primitives/avatar.rs`
    - `tjommie-rs/crates/desktop/src/ui/bots/{form,rows}.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/sidebar.rs` (agent rows / active indicators)
    - `tjommie-rs/design/themes/aegis.json` (verify only — do not drift from `aegis-theme.ts`)
  - **Change:**
    - Audit all agent list rows, chat headers, room chips, approval cards, and bot-creation colour/shape pickers in the Windows app against the Aegis spec (`design/macos/aegis/index.html`, `color.bot` 10-colour palette, and the 8 SVG bot shapes in `tjommie-rs/design/icons/bot/*`).
    - Fix any places where Windows uses fallback/accent colours, stale hex constants, or inconsistent avatar shapes so Windows agents match the macOS Aegis & Kiln wireframes identically.
  - **Test:** GPUI view test asserting every `BotColor` and `BotShape` renders its exact Aegis token color and SVG asset across sidebar rows, chat header, and bot form, under both Aegis and Kiln themes.
  - **Acceptance:** Windows and macOS display identical Aegis agent colours and shapes everywhere, in both Light and Dark modes and under both Aegis and Kiln themes.

---

### Track K: Kiln (Glass) Theme — Cross-Platform (macOS & Windows 11)

**Can Track K land on Windows 11 first, before the Mac port? Yes.**
Kiln's entire theme engine — alpha-capable theme roles, multi-theme loading (`Aegis` default + `Kiln`), `ThemeSkin` persistence in `device_settings.rs`, per-theme whole-window backdrop (`MicaAltBackdrop` on Windows 11; `Opaque` on Windows 10), Windows `"Transparency effects"` observation, alpha-composited WCAG AA contrast testing, and the Settings → Appearance theme switcher — is **100% independent of the macOS port** and can land and ship on **Windows 11 first** (ahead of or in parallel with Phase 1). Once Phase 1 compiles on macOS, macOS automatically inherits Kiln by wiring just two small macOS arms: `WindowBackgroundAppearance::Blurred` (`TK.2`) and `NSWorkspace` Reduce transparency / Increase contrast (`TK.3`).

**How `aegis.json` and the theme loader handle alpha today (codebase audit):**
- **Alpha parsing already works:** `scripts/aegis-theme.ts:L72` already accepts `#RRGGBB` or `#RRGGBBAA`, and `tjommie-rs/crates/desktop/src/theme.rs` already deserializes every colour into `gpui::Rgba` (which natively holds alpha; `aegis.json` already contains `#FFFFFF00`, `#191A1C0D`, `#191A1C61`).
- **Three concrete gaps Track K closes:**
  1. **Single-theme global (`ui/style.rs:L64-101`):** Today `ui/style.rs` loads only `aegis.json` into a single `Aegis(Theme)` global and only switches `Mode::{Dark, Light, System}`. It needs a `ThemeSkin` (`Aegis` default | `Kiln`) selector loading both `aegis.json` and `kiln.json`, plus a `reduced_transparency: bool` flag that substitutes `reduceTransparency` solid fills.
  2. **Strict schema parity (`theme.rs:L24` + `tests/theme_keys.rs:L37-55`):** `Theme` uses `#[serde(deny_unknown_fields)]`, and `every_theme_has_the_aegis_key_set` asserts every `.json` in `tjommie-rs/design/themes/` has the *exact same* leaf key set as `aegis.json`. The final `design/macos/glass/kiln-tokens.json` defines 5 Kiln-only `glass` roles (`frameNeed`, `frameInactive`, `selection`, `edge`, `needGlow`) plus solid `reduceTransparency` overrides for `surface.{background, paper, card, frame, panel, raised}` and `glass.{frameNeed, frameInactive}`. These must be added to the shared theme schema in both `aegis.json` and `kiln.json` via `scripts/aegis-theme.ts` (with opaque pass-through values in `aegis.json` so Aegis looks byte-identical).
  3. **Opaque-only WCAG contrast test (`tests/theme_keys.rs:L77-111`):** Today `luminance(Rgba)` ignores the alpha channel. For Kiln's translucent glass fills over a whole-window backdrop, `theme_keys.rs` must alpha-composite translucent surfaces (sRGB blending) over worst-case light (`#FFFFFF`) and dark (`#000000`) backings and verify solid fallback fills directly against all 16 combinations in `kiln-tokens.json`'s `contrast.rows`.

**GPUI rendering constraint & final per-window backdrops (`design/macos/glass/kiln-tokens.json`):** Kiln ships with **today's GPUI (`gpui-pre =0.3.12`)** — every glass surface is a translucent RGBA fill painted over the single whole-window OS backdrop with **zero in-window backdrop blur** (`backdrop-filter`):
- **Main window:** `WindowBackgroundAppearance::Blurred` on macOS; `WindowBackgroundAppearance::MicaAltBackdrop` on Windows 11 (`Opaque` on Windows 10 / unsupported).
- **Settings window:** `WindowBackgroundAppearance::Blurred` on macOS (on Windows, Settings opens inside the main window).
- **Non-notch floating pill (`notchPill`):** `WindowBackgroundAppearance::Transparent` on macOS — painted opaque with `color.*.surface.paper` at alpha 1, no blur (macOS only).
- **Reduce transparency / Transparency effects off:** `WindowBackgroundAppearance::Opaque` on both macOS and Windows, using `reduceTransparency` solid fills.

#### Track K Bite-Sized Tasks

- **`TK.0` — Spike S7: Verify `gpui-pre =0.3.12` Whole-Window Backdrops (`MicaAltBackdrop` / `Blurred`) & Dynamic Switching**
  - **Files:** Scratch spike / minimal check against `gpui-pre =0.3.12` on Windows 11 (and macOS once Phase 1 compiles).
  - **Change:** Confirm `gpui-pre =0.3.12` exposes `WindowBackgroundAppearance::{Opaque, Blurred, MicaAltBackdrop, Transparent}` and dynamic `window.set_background_appearance(...)` without bumping the pinned GPUI version, and verify that Windows 11 WebView2 child `HWND`s (`local.rs`) composite cleanly when the host GPUI window uses `MicaAltBackdrop` (and that Windows 10 gracefully falls back to `Opaque` without visual artifacts).
  - **Acceptance:** Go/no-go note confirming exact GPUI API calls (`MicaAltBackdrop` on Windows 11, `Blurred` on macOS) and clean WebView2 compositing on Windows 11.

- **`TK.1` — Alpha-Capable Multi-Theme Schema, Final `kiln-tokens.json` Ingestion, & `ThemeSkin` Setting** *(Ready to start immediately — `design/macos/glass/kiln-tokens.json` is final)*
  - **Files:**
    - `design/macos/glass/kiln-tokens.json` *(final colour, backdrop, and contrast spec)*
    - `scripts/aegis-theme.ts`
    - `tjommie-rs/design/themes/aegis.json` (shared schema keys only; existing Aegis visuals unchanged)
    - `tjommie-rs/design/themes/kiln.json` (generated from `design/macos/glass/kiln-tokens.json`)
    - `tjommie-rs/crates/desktop-host/src/device_settings.rs`
    - `tjommie-rs/crates/desktop/src/theme.rs`
    - `tjommie-rs/crates/desktop/src/ui/style.rs`
  - **Change:**
    - Extend `scripts/aegis-theme.ts` to validate and emit both `tjommie-rs/design/themes/aegis.json` and `tjommie-rs/design/themes/kiln.json` from the final `design/macos/glass/kiln-tokens.json`, keeping `#RRGGBB` and `#RRGGBBAA` alpha hex validation strict and keeping `node scripts/aegis-theme.ts --check` green.
    - Add the shared schema fields from `kiln-tokens.json` (`glass.{frameNeed, frameInactive, selection, edge, needGlow}` and `reduceTransparency` solid overrides for `surface.{background, paper, card, frame, panel, raised}` + `glass.{frameNeed, frameInactive}`) to `theme.rs` + both theme JSONs (opaque pass-through values in `aegis.json` so Aegis is visually untouched).
    - Add `theme_skin: ThemeSkin` (`Aegis` default | `Kiln`, serde default `Aegis`) to `DeviceSettings` in `desktop-host/src/device_settings.rs` without breaking existing `desktop-ui.json` files.
    - Update `desktop/src/theme.rs` and `ui/style.rs` to embed both `AEGIS` and `KILN` palettes, expose `active_palette(skin, mode, reduced_transparency)` (returning Kiln's `reduceTransparency` solid fills when `reduced_transparency` is true), and keep Aegis as the default on fresh installs.
  - **Test:** `node scripts/aegis-theme.ts --check`, `cargo test -p desktop-host device_settings --locked`, `cargo test -p desktop theme --locked` verifying alpha deserialization (`#RRGGBBAA` → `Rgba.a < 1.0`), `ThemeSkin::Aegis` default, and solid-fill substitution when `reduced_transparency == true`.
  - **Acceptance:** Both Aegis and Kiln parse cleanly with `#[serde(deny_unknown_fields)]`, existing `desktop-ui.json` files upgrade seamlessly to `Aegis`, and all Aegis colours remain unchanged.

- **`TK.2` — Per-Theme Whole-Window Backdrop (`Blurred` on macOS, `MicaAltBackdrop` on Windows 11, `Opaque` Fallback)** *(Depends on `TK.0`, `TK.1`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/ui/style.rs` (pure helper `window_background_for(window_role, skin, reduced_transparency, supports_backdrop) -> WindowBackgroundAppearance`)
    - `tjommie-rs/crates/desktop/src/app.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
    - `tjommie-rs/crates/desktop/src/ui/settings/window.rs` *(when `T2.M4` lands on macOS)*
  - **Change:**
    - Implement pure backdrop resolution matching `design/macos/glass/kiln-tokens.json`'s `backdrop` table:
      - `ThemeSkin::Aegis` → `WindowBackgroundAppearance::Opaque` (everywhere).
      - `ThemeSkin::Kiln` + `reduced_transparency == true` → `WindowBackgroundAppearance::Opaque` (solid Kiln fills).
      - `ThemeSkin::Kiln` + `reduced_transparency == false`:
        - **Main window:** macOS → `WindowBackgroundAppearance::Blurred`; Windows 11 (OS build >= 22000) → `WindowBackgroundAppearance::MicaAltBackdrop`; Windows 10 (build < 22000) or unsupported → `WindowBackgroundAppearance::Opaque` (solid Kiln fills).
        - **macOS Settings window:** `WindowBackgroundAppearance::Blurred`.
        - **macOS non-notch pill (`notchPill`):** `WindowBackgroundAppearance::Transparent` (painted opaque with `color.*.surface.paper` at alpha 1, no blur).
    - Apply on initial `WindowOptions.window_background` and propagate dynamically via `window.set_background_appearance(...)` across all open GPUI windows whenever theme or transparency preference changes.
  - **Test:** Unit tests for `window_background_for` across all `(window_role, skin, OS/build, reduced_transparency)` combinations; live visual check on Windows 11 (`MicaAltBackdrop`) and Windows 10 / unsupported (`Opaque`); live visual check on macOS (`Blurred`) once Phase 1 lands.
  - **Acceptance:** Switching Aegis ↔ Kiln updates the window backdrop live without restarting, never uses in-window blur, and falls back cleanly to `Opaque` + solid Kiln fills on Windows 10.

- **`TK.3` — OS Transparency-Reduction Listeners (`Reduce transparency` / `Increase contrast` on macOS, `Transparency effects` on Windows)** *(Depends on `TK.1`; can run in parallel with `TK.2` and `TK.4`)*
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/shell/transparency.rs` (new)
    - `tjommie-rs/crates/desktop-host/src/shell/mod.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
  - **Change:**
    - **Windows:** Read `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\EnableTransparency` (`DWORD == 0` ⇒ reduced transparency) and watch live updates via the existing hidden window's `WM_SETTINGCHANGE` message pump (mirroring `shell/animation.rs`!).
    - **macOS:** Read `NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency() || accessibilityDisplayShouldIncreaseContrast()` via `objc2-app-kit 0.3.2` and observe `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification` (matching `kiln-tokens.json`'s `reduceTransparency` contract).
    - Feed live state into `ui/style.rs` so toggling OS `"Reduce transparency"` / `"Increase contrast"` (macOS) or `"Transparency effects"` (Windows) immediately swaps Kiln between translucent glass + OS backdrop and solid `reduceTransparency` fills + `Opaque` backdrop.
  - **Test:** Unit tests covering registry value parsing (`0` / `1` / missing defaults to transparency enabled), fallback behavior, and live state propagation into `ui/style.rs`; manual toggle check in Windows Settings → Personalization → Colors → Transparency effects and macOS System Settings → Accessibility → Display → Reduce transparency / Increase contrast.
  - **Acceptance:** Toggling the OS transparency setting updates all open Tjommie windows live with zero restart and zero leftover translucent artifacts.

- **`TK.4` — Alpha-Composited WCAG AA Contrast Verification (`desktop/tests/theme_keys.rs`)** *(Depends on `TK.1`; can run in parallel with `TK.2` and `TK.3`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/tests/theme_keys.rs`
  - **Change:**
    - Add sRGB alpha-compositing (`src_over(fg, bg)`) helper to `theme_keys.rs` so every multi-layer translucent Kiln surface stack is composited over both worst-case light (`#FFFFFF`) and worst-case dark (`#000000`) wallpaper backings before computing WCAG 2.1 contrast ratios.
    - Codify and assert all **16 contrast rows** verified in `design/macos/glass/kiln-tokens.json` (`contrast.rows`) across **both** Light and Dark modes and **both** `glass` (translucent) and `solid` (`reduceTransparency`) fills — all 12 text combinations `>= 4.5:1` (verified minimums `4.54:1` light / `4.62:1` dark in glass; `7.09:1` / `5.57:1` in solid) and all 4 icon/marker combinations `>= 3.0:1` (verified minimums `3.34:1` light / `4.34:1` dark in glass; `3.89:1` / `6.90:1` in solid) — alongside existing `aegis.json` checks.
  - **Test:** `cargo test -p desktop --test theme_keys --locked` (runs automatically in CI on both Windows and macOS).
  - **Acceptance:** Automated CI test locks in all 16 WCAG AA contrast checks from `kiln-tokens.json` in Light/Dark and glass/solid modes; any future token edit that regresses contrast fails CI.

- **`TK.5` — Theme Switcher in Settings → Appearance + Live Preview** *(Depends on `TK.1`, `TK.2`, `TK.3`, `TK.4`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/ui/settings/appearance.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
    - `CHANGELOG.md` (add plain-English `## Unreleased` line for Kiln theme per `AGENTS.md`)
  - **Change:**
    - Add a **Theme** selector (`Aegis` *(Default)* / `Kiln (Glass)`) above or beside the existing Light / Dark / System mode selector in `desktop/src/ui/settings/appearance.rs`, using `guarded(` handlers.
    - Persist selection via `device_settings.rs`, refresh `ui/style.rs` global + call `window.set_background_appearance(...)` across open windows immediately, and show a concise note if OS transparency is currently disabled (or on Windows 10 where Kiln renders with solid opaque fills).
  - **Test:** GPUI `TestAppContext` view test in `desktop` verifying default selection is `Aegis`, clicking `Kiln` persists `ThemeSkin::Kiln` and updates resolved palette/backdrop, and clicking `Aegis` restores `Opaque`; `pwsh ./tools/check-guarded.ps1`.
  - **Acceptance:** Users on Windows 11 and macOS can switch smoothly between Aegis and Kiln in Settings → Appearance; choice persists across restarts; Aegis remains default.

---

### Phase 3: Worker Isolation on macOS (Approved: Decision 2b)

- **Mac v1 posture (Phase 1–2):**
  - Keep `daemon/src/win/*` Windows-only.
  - Surface a dedicated, non-alarmist status row in Settings & Diagnostics: *"Worker isolation: Not available on macOS yet (agents run under your macOS user account)."*
  - Keep Login Vault and Project Review fail-closed with honest macOS-specific messages until Phase 3 ships.
- **Full macOS Isolation Port (Phase 3):**
  - **Accounts:** Elevated one-time setup (`tjommie-daemon --provision-worker` or `SMAppService` privileged helper) creates two hidden local non-admin users (`_tjommie_worker`, `_tjommie_review` via `dscl`, unique UIDs, `IsHidden 1`, `/usr/bin/false` shell, dedicated homes with `0o700`).
  - **Filesystem ACLs:** `chmod +a` (APFS NFSv4 ACLs) granting per-job scoped read/write only to the target bot home / project folder; explicitly denying owner home, daemon binary dir, and sibling bot folders.
  - **Process launching & termination:** Privileged `launchd` helper daemon (registered via `SMAppService::daemon`, authenticated over owner-only Unix socket with peer UID verification via `LOCAL_PEERCRED`) spawns worker processes suspended/guarded under the target UID inside a fresh process group (`setsid`), wrapped in a strict Seatbelt (`sandbox-exec`) deny-default profile, passing the launch frame on stdin only. Termination sends `SIGKILL` to the process group and verifies zero remaining PIDs for that job (`proc_listpids`), preserving `Preparation` serialization and permanent poisoning (`BoundaryError::Termination`) if termination cannot be proven.
  - **Acceptance & Policy Observer:** Port the two-round cross-denial acceptance probe (`win/acceptance.rs`) and macOS Claude Code managed-policy observer (`/Library/Application Support/ClaudeCode/managed-settings.json` + MDM profiles) to write verified acceptance receipts before enabling isolated mode, unlocking Login Vault and Project Review with full security parity.

---

## 7. Tjommie Notch (macOS Live Dynamic-Island Surface)

A **macOS-only, strictly silent** live surface hugging the MacBook's camera notch (**always black** at the physical notch; falling back to a **theme-following floating top-centre pill** on non-notch/external displays) that lets the owner glance at bot activity, handle approvals, send quick replies, stop runaway turns, or drop files onto a bot without leaving their current app. Windows gets no notch or pill (keeping its system-tray icon and native Windows notifications). The notch never plays audio — sound comes exclusively from native macOS notifications (`UNUserNotificationCenter`), respecting per-app notification sound, Focus, and Do Not Disturb so an event is never heard twice.

### 7.1 What It Shows and Does (Grounded in Real Wire Events)

Every v1 feature below binds strictly to events and RPCs the Rust daemon and desktop **already publish**; anything needing new desktop or backend work is explicitly flagged.

**Real Event Sources in the Codebase:**
- **Bot turn status (`protocol::model::BotState`, `tjommie-rs/crates/protocol/src/model.rs:L64-71`):** `Idle`, `Working`, `Waiting` (waiting on approval / "Needs you"), `Paused`, `Limited`, `NeedsSetup` — updated live via `Event::BotUpdated(Bot)` (`wire.rs:L462`) and `Event::BotDeleted(Id)` (`wire.rs:L463`).
- **Done / failed / approval / limit notifications (`protocol::wire::Notify`, `wire.rs:L239-275, 468`, matching `docs/superpowers/plans/2026-10-27-done-and-failed-notifications.md` and `desktop/src/services.rs:L899`):**
  - `Notify::Approval { bot_id, title, body, approval_id }`
  - `Notify::Limit { bot_id, title, body }`
  - `Notify::RoutineFailed { bot_id, title, body, routine_id, run_id }` (plus `PendingNotification::RoutineFailed` at `wire.rs:L201-209` on reconnect)
  - `Notify::Done { bot_id, title, body, room_id }` (chain-level completion: `<Bot> is done` or `Done in <Room>`, 140-char preview)
  - `Notify::Failed { bot_id, title, body, room_id }` (`<Bot> ran into a problem` + error text)
- **Waiting on the owner:**
  - **Approvals:** `Event::ApprovalAdded(Approval)` and `Event::ApprovalResolved(Approval)` (`wire.rs:L464-465`), answered via `Request::ApprovalsRespond` (`wire.rs:L136-139, 414`).
  - **Setup / sign-in prompts:** `BotState::NeedsSetup` + `Event::SetupChanged` / `Event::SetupSignInEnded` (`wire.rs:L466-467`).
  - **Important gap (do not invent):** There are **no separate "permission prompt" or "incoming pairing request" wire events today**. Pairing is owner-initiated outbound (`pairing.create`, `wire.rs:L370`) and emits `Event::DevicesChanged` (`wire.rs:L453`) once completed.
- **Remote / paired-PC activity (showing the Windows PC's bots):**
  - **v1 (zero new client/backend work):** Today `ShellData` (`desktop/src/ui/shell/data.rs:L17-22`) connects to **one active host at a time** (local Mac daemon *or* a selected paired Windows PC via `Command::ConnectRemote`). The notch subscribes to the active store/notifier, so whenever the Mac is connected to the Windows PC, the notch automatically shows the Windows PC's bots, approvals, and `done`/`failed` notices (with a subtle host badge showing which PC it's connected to).
  - **Later (Phase 2b — needs new desktop-side multi-host background watcher, no daemon protocol change):** Keep lightweight read-only `client::Client` event subscriptions open to saved `RemoteHost` entries in `desktop_host::device_settings` (with reconnect backoff) so the Mac notch can surface the Windows PC's approvals/`done`/`failed`/running bots **even while** the main window is viewing the local Mac daemon.

**Visual States:**
1. **Compact (idle / ambient):**
   - When all bots are `Idle`/`Paused`: blends invisibly into the black camera housing (on notch displays, always `#000000`) or collapses to a minimal theme-following pill / hides completely on non-notch displays (matching `design/macos/aegis/shots/05-notch-pill-{dark,light}.png`).
   - When 1+ bots are `Working` or `Waiting`: extends ~24–36 px to the left and right "ears" of the notch, showing the active bot's small `BotAvatar` shape (left ear) and status indicator / waiting ochre badge or count (right ear).
2. **Event (transient peek, ~5 s for `Done`/`Failed`/`Limit`; persistent until dismissed or answered for `Approval` — concurrency: *badge by priority*, `Approval` > `Failed`/`RoutineFailed` > `Limit` > `Done` with `+N` badge):**
   - Blooms smoothly downward/outward from the notch (or floating pill) when `Event::Notify` arrives:
     - **Done:** living bot avatar + `<Bot> is done` (or `Done in <Room>`) + 1-line truncated preview + **Open** / **Reply** quick pills.
     - **Failed / RoutineFailed:** danger accent dot + `<Bot> ran into a problem` + concise error + **Open** button.
     - **Approval (Needs you):** ochre `accent.base` ring + `<Bot> needs approval` + summary + inline **Approve** / **Deny** buttons (plus `+N` badge when other events are queued).
3. **Expanded (hover dwell ~180 ms, click, file-drag hover, or global shortcut):**
   - Unfolds into a compact card anchored cleanly beneath the notch (always `#000000` outer shell on notch displays; active Aegis or Kiln Light/Dark surface on non-notch floating pills):
     - Header strip: active host name (`This Mac` or paired Windows PC name) + open main window button.
     - Pending Approvals section (if any): inline **Approve** / **Deny** controls.
     - Active / Recent Bots list (up to 4–5 rows): living avatar, bot name, `BotState` badge, and inline **Stop** (when `Working`) / **Open** / **Quick Reply** input.
     - File drop zone highlight when dragging files from Finder over the notch.

**Actions Matrix (v1 vs Later):**

| Action | Wire / App Mechanism | Scope | Notes |
|---|---|---|---|
| **Open bot / room** | `route::go(Route::Chat(bot_id) \| Route::Room(room_id))` + bring main window forward (same as `services::clicked_toast`, `services.rs:L925`) | **v1** | Zero backend work. |
| **Approve or Deny** | `Request::ApprovalsRespond` (`wire.rs:L136-139, 414`) | **v1** | Zero backend work; reuses `ui::chat::approval` stamp motion & optimistic settle. |
| **Stop a turn** | `Request::ChatStop { bot_id }` (`wire.rs:L121-123`) | **v1** | Zero backend work. |
| **Quick reply** | `Request::ChatSend { bot_id, text, files: [] }` (`wire.rs:L112-117`) or `RoomPost` (`wire.rs:L155-159`) | **v1** | Zero backend work; requires temporarily making the notch `NSPanel` key while the text field is focused without activating the main window. |
| **Drop file on notch → attach to local Mac bot** | GPUI `ExternalPaths` (`on_drop`, as in `ui/chat/composer.rs:L17,462`) → opens chat with file queued or sends via `ChatSend { files }` | **v1 (local Mac bots)** | Zero backend work for local Mac paths. |
| **Drop file on notch → attach to remote Windows PC bot** | Requires new binary upload RPC (today `composer.rs:L650,938` disables remote file attach because `ChatSend.files` carries host-local paths) | **Later** | Needs daemon + protocol upload method. |
| **Simultaneous multi-host monitoring** | Background `client::Client` event listeners to saved `RemoteHost`s while viewing local Mac | **Later** | New desktop-side watcher; zero daemon protocol changes. |

### 7.2 Technical Architecture with GPUI & AppKit

**Exact AppKit crates already in `tjommie-rs/Cargo.lock`:**
`objc2 = 0.6.5`, `objc2-app-kit = 0.3.2`, `objc2-foundation = 0.3.2`, `objc2-core-graphics = 0.3.2` (versions `0.5.3`/`0.2.2` also exist in the lockfile; target the `0.6`/`0.3` family so no new crates or licenses are added).

1. **GPUI Window Creation & AppKit Configuration:**
   - Open a dedicated secondary GPUI window with `WindowOptions`:
     - `kind: WindowKind::PopUp` (borderless, no titlebar/shadow)
     - `window_background: WindowBackgroundAppearance::Transparent` (Metal clear alpha channel)
     - `focus: false`, `is_movable: false`, `titlebar: None`
   - Obtain the underlying `NSWindow` via `raw_window_handle::HasWindowHandle` → `RawWindowHandle::AppKit(handle)` → `[[ns_view window] ...]` in a small `#[cfg(target_os = "macos")]` bridge module (`desktop-host/src/shell/notch.rs`), and configure:
     - **Window level:** `setLevel(NSMainMenuWindowLevel + 3)` (sits cleanly over the camera notch above the menu bar at level 24, yet stays below Screen Saver / Lock Screen / Spotlight overlays; confirm exact level against `NSStatusWindowLevel` = 25 in Spike S6).
     - **Non-activating panel:** `NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel` + `setHidesOnDeactivate(false)`. **Critical spike check (S6):** verify whether `gpui-pre 0.3.12`'s `WindowKind::PopUp` allocates an `NSPanel` or a plain `NSWindow` (`NonactivatingPanel` only takes effect on `NSPanel`). If GPUI allocates `NSWindow`, Spike S6 evaluates either a minimal custom `NSPanel` host or upstream-compatible GPUI option before building. For Quick Reply typing inside Expanded state, allow `canBecomeKeyWindow = true` only while the input is active, resigning key on Enter/Escape without activating the main Tjommie window.
     - **`collectionBehavior`:** `CanJoinAllSpaces | Stationary | FullScreenAuxiliary | IgnoresCycle` (follows across all macOS Spaces, stays pinned during Mission Control/Exposé, remains usable over full-screen apps, excluded from `Cmd+\`` window cycling).
     - **Transparency & shadows:** `setOpaque(false)`, `setBackgroundColor(NSColor::clearColor())`, `setHasShadow(false)` (GPUI paints Aegis shadows inside the expanded shape).

2. **Click-Through Outside the Painted Shape & Drag-Drop Coexistence:**
   - Allocate the transparent GPUI window at the maximum expanded bounding rect anchored at the notch (avoids jarring OS window-resize flicker during spring animation).
   - **Click-through outside the live shape:** Never leave `ignoresMouseEvents = true` statically (that blocks GPUI buttons and Finder drag-drop). Instead, Spike S6 verifies the cleaner of two AppKit strategies:
     - *Preferred:* Subclass/swizzle `NSView::hitTest:` on the notch content view (or install a transparent hit-test delegate) so points inside the current dynamic `CGRect` (compact / event / expanded) return the GPUI view while points outside return `nil` (passing clicks straight through to the menu bar and apps below), **plus** `NSDraggingDestination` registration so dragging a file near the notch expands it automatically.
     - *Fallback:* Dynamic `setIgnoresMouseEvents` driven by `NSEvent::addGlobalMonitorForEventsMatchingMask(MouseMoved | LeftMouseDragged)` checking cursor proximity to the active shape rect.

3. **Notch Geometry, Multi-Monitor, & Non-Notch Displays:**
   - Query the target `NSScreen`:
     - `safeAreaInsets.top > 0.0` detects a physical camera notch and its exact height (typically 32–38 pt).
     - `auxiliaryTopLeftArea` and `auxiliaryTopRightArea` yield the exact flanking menu-bar rects; the physical notch width is `aux_right.minX - aux_left.maxX`, centered at `(aux_left.maxX + aux_right.minX) / 2.0`.
   - **Displays without a notch** (older MacBooks, Mac Studio/Mini, external monitors where `safeAreaInsets.top == 0.0`): render a **theme-following floating pill** centred horizontally `6 pt` below the menu bar (`screen.visibleFrame.maxY - 6.0`), so it never overlaps menu-bar items or app menus. Per `design/macos/glass/kiln-tokens.json` (`backdrop.notchPill`), the pill window stays `WindowBackgroundAppearance::Transparent` with **no blur**: on Aegis it paints Aegis's active Light/Dark stone surface, and on Kiln it paints opaque `color.*.surface.paper` at alpha 1 (`#FCF9F3` light / `#2A241B` dark). On displays *with* a physical notch, the notch surface is **always `#000000`** regardless of theme or Light/Dark mode so it fuses seamlessly with the camera housing.
   - **Display changes:** Observe `NSApplicationDidChangeScreenParametersNotification` and `NSWorkspaceActiveSpaceDidChangeNotification` to recompute geometry on clamshell close, monitor plug/unplug, display scaling change, or moving focus between built-in and external displays.
   - **Full-screen apps:** `FullScreenAuxiliary` keeps the notch reachable, paired with a heuristic/setting to auto-hide in compact mode during full-screen media playback (when the menu bar is hidden and no urgent `Approval`/`Failed` event is active).

4. **Screen Sharing / Content Protection:**
   - Apply `desktop_host::vault::entry::exclude_from_capture_ns_window` (`[nsWindow setSharingType:NSWindowSharingNone]`, built in Phase 1 T1.5) to the notch window by default, so bot names, reply previews, and approval details never leak into Zoom/Meet/ScreenCaptureKit screen shares or recordings.

5. **Idle Performance Budget (Zero GPU Wake at Rest):**
   - Must obey Tjommie's strict frame discipline (`tjommie-rs/motion-map.md`, `desktop/src/motion/clock.rs:L7-30`):
     - **Idle / static state:** **0 frames/sec** (zero Metal redraws, zero timers, zero GPU wakeups; ambient eye blinks stop when the notch is not actively hovered/expanded, matching M7 review M5's "not in front: still, open eyes and no frames").
     - **Active spring transitions (~300–560 ms expand/collapse/event bloom):** run at display refresh rate only while `Spring::is_moving()` is true, then immediately stop requesting frames on settle.
     - **Unfocused updates (e.g., subtle working indicator when unfocused):** governed by `motion::clock`'s existing **30 fps unfocused cap** (`INACTIVE = 33.33 ms`), or static pose / event-driven state swaps only (`<= 1 fps` at rest, matching scenario `motion-idle`).
     - **Resource ceiling:** `0.0%` GPU at idle, `< 1%` CPU wakeups, `< 15 MB` incremental RSS (shares the single GPUI process & Metal device).

6. **Accessibility & Settings Toggle:**
   - **VoiceOver:** Every state and button carries `crate::semantic::SemanticExt` `Role` and `aria_label` (e.g., `"Tjommie status notch: 1 bot working, 1 approval waiting"`), posting an accessibility announcement on `Approval`/`Failed`/`Done` event peeks.
   - **Keyboard reachability:** Global macOS shortcut (e.g., `Cmd+Shift+J` via Carbon `RegisterEventHotKey` or `NSEvent` global monitor, with no Accessibility permission prompt required for `RegisterEventHotKey`) expands and focuses the notch; `Tab`/`Shift+Tab` navigates actions, `Enter` activates, `Escape` collapses and snaps back (`motion::keyboard::Trigger`).
   - **Settings toggle:** Add `notch_enabled: bool` (default `true` on macOS, ignored on Windows) to `desktop_host::device_settings` (`<root>/data/desktop-ui.json`, `device_settings.rs`) and expose a `Toggle` row in `desktop/src/ui/settings/general.rs` (*"Show Tjommie in the notch / top bar"*) that immediately opens or closes the notch window without restarting.

### 7.3 Motion, Design Tokens, & Pre-Build Design Pass

- **Design Tokens (`tjommie-rs/design/themes/aegis.json` & `kiln.json`, referencing `design/macos/aegis/shots/05-notch-*.png`):**
  - **Physical notch shell:** **Always `#000000`** (even in Light mode or when Kiln is active, so the hardware camera housing disappears seamlessly into the notch), transitioning cleanly to Aegis dark interior surfaces (`surface.paper` `#1D1C1A`, `surface.card` `#272724`, `line.base` `#363533`, `ink.base` `#EEEEEB`, `ink.muted` `#9F9E9A`), ochre `accent.base` (`#DDA351`) for `Approval` / "Needs you", and `danger.text` for `Failed` / `RoutineFailed`.
  - **Non-notch floating pill:** **Follows the active theme & Light/Dark mode** — Aegis stone in Light/Dark (`design/macos/aegis/shots/05-notch-pill-{light,dark}.png`) or Kiln's opaque `color.*.surface.paper` at alpha 1 over `WindowBackgroundAppearance::Transparent` with no blur (per `design/macos/glass/kiln-tokens.json` `backdrop.notchPill`), with hairline border contrast verified over both light and dark wallpapers.
  - Typography & icons: `Archivo` + `JetBrains Mono` (`tjommie-rs/design/fonts/*`), Aegis `BotAvatar` colours/shapes/eyes (`tjommie-rs/design/icons/bot/*`), and Lucide icons (`tjommie-rs/design/icons/i/*`).
- **Motion System (`tjommie-rs/motion-map.md`):**
  - Expand / collapse / height reflow: `spring.calm` (`260, 1.0`, settles in ~560 ms, velocity preserved on hover-in/hover-out interruption via `Spring::set_target`).
  - Event peek bloom & approval stamp: `spring.playful` (`380, 0.7`, matching `02 Approve` and `09 Toast and sheet`).
  - Button press fills & compact ear toggles: `spring.snappy` (`520, 0.8`, `distance.pressFill` `0.94`).
  - **Strict rules:** `motion::keyboard::Trigger` snaps keyboard-triggered expand/approve/collapse in 0 intermediate frames; `motion::reduced` (macOS Reduce Motion) snaps all transitions immediately; `tjommie-rs/tools/check-guarded.ps1` guards every GPUI handler closure.
- **Required Design Pass Before Implementation:**
  - **Owner / Direction:** **Imperial Architect — Design Lead** finalizes exact measurements & spring spec from the approved `design/macos/aegis/index.html` wireframes (`05-notch-*.png`) before coding `T2.N4`:
    1. Exact geometry for **Compact** (idle vs active ears), **Event** (Done / Failed / Approval + `+N` priority badge), **Expanded** (1–5 bots + approval card + quick reply bar), and **File-drop** target state.
    2. Top concave corner "ears" hugging the physical MacBook notch (always black) vs rounded floating pill proportions on non-notch displays (Aegis Light/Dark and Kiln Light/Dark + Reduce Transparency).
    3. Badge-by-priority overflow rules (`Approval` > `Failed`/`RoutineFailed` > `Limit` > `Done`, `+N` pill formatting).
    4. Contrast & hairline border treatment for the themed non-notch pill over light vs dark macOS wallpapers/menu bars.
    5. Expand/collapse spring choreography & dwell timings (hover open delay ~150–200 ms, hover leave close delay ~300 ms, event auto-dismiss ~5 s).
  - **Implementation:** **Master Artisan — UI Builder** builds the GPUI notch view, animations, and interactions (`T2.N4`–`T2.N5`) from the approved design spec.

### 7.4 Placement, Bite-Sized Tasks, & Phase 2 Parallel Map

- **Placement:** Ships in **Phase 2**, alongside macOS shell integration (menu bar, notifications, `.app` bundle, Aegis Mac chrome).
- **Early-start opportunity:** `T2.N0` (Spike S6 on a real Mac) and `T2.N2` (pure GPUI-free view model `desktop/src/model/notch.rs` + `device_settings` toggle) have **zero dependency** on `.app` packaging, browser, or notifications and can begin as soon as Phase 1 lands!

#### Notch Bite-Sized Tasks

- **`T2.N0` — Spike S6: Prove GPUI borderless transparent non-activating notch window on macOS**
  - **Files:** Scratch spike branch / `desktop-host/src/shell/notch.rs` prototype (disposable until proven).
  - **Change:** Open a `WindowKind::PopUp` + `WindowBackgroundAppearance::Transparent` GPUI window on a real MacBook, inspect whether GPUI creates an `NSPanel` or `NSWindow`, verify `NSMainMenuWindowLevel + 3` placement at `NSScreen.safeAreaInsets` / `auxiliaryTopLeftArea`, verify `FullScreenAuxiliary` + `CanJoinAllSpaces` + `NSWindowSharingNone`, verify click-through outside painted bounds + Finder drag-drop wake + Quick Reply keyboard focus without activating main window.
  - **Test:** Manual checklist on MacBook (notch display + external non-notch monitor + full-screen app + ScreenCaptureKit recording).
  - **Acceptance:** Written go/no-go note confirming exact AppKit strategy (no GPUI fork needed, or exact minimal patch scoped).

- **`T2.N1` — Design Pass: Tjommie Notch exact dimensions, themed pill tokens, and spring choreography**
  - **Owner:** **Imperial Architect — Design Lead**
  - **Files:** Design spec doc (`docs/superpowers/specs/` or `tjommie-rs/motion-map.md` addendum, refining `design/macos/aegis/shots/05-notch-*.png`).
  - **Change:** Finalize exact pixel sizes, corner radii, always-black physical notch ear curves vs theme-following floating pill (Aegis Light/Dark + Kiln Light/Dark), Compact/Event/Expanded/File-Drop layouts, badge-by-priority `+N` overflow rules, full-screen hide rules, and motion-map entries. Visual-only (silent): do not design notch audio cues or notch sound settings.
  - **Acceptance:** Owner signs off on exact measurements and motion before `T2.N4` starts.

- **`T2.N2` — Pure Notch View Model (`desktop/src/model/notch.rs`) + `notch_enabled` Device Setting** *(Can start right after Phase 1! Coordinate `device_settings.rs` with `TK.1`.)*
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/device_settings.rs`
    - `tjommie-rs/crates/desktop/src/model/notch.rs` (new, GPUI-free — obeys `check-guarded.ps1` model rule!)
    - `tjommie-rs/crates/desktop/src/model/mod.rs`
    - `tjommie-rs/crates/desktop/src/ui/settings/general.rs`
  - **Change:**
    - Add `notch_enabled: bool` (serde default `true`) to `DeviceSettings` without breaking existing `desktop-ui.json` files.
    - Implement pure state machine `NotchModel` reducing `Vec<Bot>`, pending `Vec<Approval>`, `Event::Notify`, active host name, hover/expand/dismiss/timeout events into `NotchMode::{Compact, Event, Expanded}` with **badge-by-priority** concurrency (`Approval` > `Failed`/`RoutineFailed` > `Limit` > `Done`, surfacing the highest-priority peek plus `+N` remaining-event badge count), and visual/command `NotchAction` intents (`OpenBot`, `OpenRoom`, `Approve`, `Deny`, `StopTurn`, `QuickReply`, `AttachLocalFiles`) with zero audio/sound intents.
    - Add Settings toggle in `ui/settings/general.rs` (`#[cfg(target_os = "macos")]` only; Windows keeps its tray icon and Windows notifications).
  - **Test:** Pure Rust unit tests in `desktop/src/model/notch.rs` covering every `Notify` kind, badge-by-priority ordering & `+N` counts, auto-dismiss timers, hover-pinning, approval resolution clearing the peek, and `device_settings` roundtrip backwards compatibility; `pwsh ./tools/check-guarded.ps1` confirms `model/notch.rs` stays GPUI-free.
  - **Acceptance:** `cargo test -p desktop-host device_settings --locked` and `cargo test -p desktop model::notch --locked` pass on both Windows and macOS; `NotchModel` produces no sound triggers or Windows UI hooks.

- **`T2.N3` — macOS AppKit Notch Window Bridge (`desktop-host/src/shell/notch.rs`)** *(Depends on `T2.N0`)*
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/shell/notch.rs` (new)
    - `tjommie-rs/crates/desktop-host/src/shell/mod.rs`
  - **Change:**
    - Implement `#[cfg(target_os = "macos")]` helpers using `objc2 0.6.5` / `objc2-app-kit 0.3.2` / `objc2-foundation 0.3.2`: `notch_geometry(ns_screen)` (`safeAreaInsets`, `auxiliaryTopLeftArea`, `auxiliaryTopRightArea`, returning `HasNotch` vs `FloatingPill` mode), `configure_notch_window(ns_view)` (window level, `collectionBehavior`, `NSWindowSharingNone`, non-activating panel flags, transparent clear background), dynamic hit-test / click-through region updater `set_interactive_rect(ns_view, rect)`, display-change notification subscriber (recomputing `HasNotch` vs `FloatingPill` when moving between built-in and external screens), and `RegisterEventHotKey` global toggle shortcut.
    - Provide clean no-op `#[cfg(not(target_os = "macos"))]` stub so Windows builds stay unaffected.
  - **Test:** Pure unit tests for notch vs non-notch rect math (notch present, notch absent, scaled Retina display, external monitor below/beside built-in display) + macOS smoke test verifying `NSWindowSharingNone` and level assignment.
  - **Acceptance:** `cargo test -p desktop-host shell::notch --locked` passes on Windows and macOS; geometry math handles Retina scaling and zero-inset monitors cleanly.

- **`T2.N4` — GPUI Notch Window, Compact/Event/Expanded Views, Theme-Aware Pill, v1 Actions, & Motion** *(Owner: **Master Artisan — UI Builder**; depends on `T2.N1`, `T2.N2`, `T2.N3`, and `TK.1`/`TK.2` for Kiln pill styling)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/ui/notch/mod.rs` (new)
    - `tjommie-rs/crates/desktop/src/ui/notch/view.rs` (new)
    - `tjommie-rs/crates/desktop/src/ui/notch/motion.rs` (new)
    - `tjommie-rs/crates/desktop/src/services.rs` (wire notch window lifecycle, `Notify`/`BotUpdated`/`Approval` feed, and Settings toggle)
    - `tjommie-rs/motion-map.md` (document notch motions & checks)
  - **Change:**
    - Spawn/close the GPUI notch window on macOS only according to `notch_enabled`; feed active store/notifier events into `NotchModel`.
    - Render Compact, Event (badge-by-priority with `+N`), and Expanded views: **always `#000000`** when `HasNotch`, and **active theme (`Aegis` Light/Dark or `Kiln` opaque `color.*.surface.paper` at alpha 1, no blur)** when `FloatingPill`, using Aegis `BotAvatar` colours/shapes, `spring.calm` / `spring.playful` / `spring.snappy` motion, `motion::keyboard::Trigger` snap, `motion::reduced` snap, and every handler wrapped in `guarded(` / `guarded_async(`.
    - Wire v1 actions: Open bot/room, Approve/Deny (`approvals.respond`), Stop turn (`chat.stop`), Quick reply (`chat.send` / `room.post`).
    - **Strictly silent:** the notch code path (`ui/notch/*`, `shell/notch.rs`, and notch wiring in `services.rs`) must never play sound (`NSSound`, `NSBeep`, `AudioServicesPlaySystemSound`, or audio output); notification audio stays exclusively on `UNUserNotificationCenter`.
  - **Test:** GPUI `TestAppContext` view tests covering Compact/Event/Expanded rendering, always-black notch vs theme-following pill selection, Approve/Deny/Stop/QuickReply command dispatch, keyboard-trigger 0-frame snap, reduced-motion snap, and `pwsh ./tools/check-guarded.ps1`.
  - **Acceptance:** All view tests + `check-guarded.ps1` pass on `macos-latest` and `windows-latest`; live Mac test confirms smooth spring expand/collapse with zero visual artifacts around the physical camera notch and clean themed pill on an external monitor; **code audit and live test confirm the notch code path plays no sound** (with Focus / Do Not Disturb / per-app notification sound muted, notch peeks are completely silent; with notification sound enabled, each event is heard at most once via `UNUserNotificationCenter`).

- **`T2.N5` — File Drag-and-Drop onto Notch, Accessibility (VoiceOver/Keyboard), & Idle Performance Gate** *(Depends on `T2.N4`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/ui/notch/view.rs`
    - `tjommie-rs/crates/desktop/src/ui/notch/drop.rs` (new)
    - `tjommie-rs/crates/desktop-host/src/shell/notch.rs`
  - **Change:**
    - Wire GPUI `ExternalPaths` (`on_drop`) so dragging a file from Finder onto the notch expands it, lets the user pick/drop onto a local Mac bot (or defaults to the active/recent bot), and attaches it (showing `"Attach files in Tjommie on that PC."` if connected to a remote Windows host, matching `composer.rs:L650`).
    - Add complete VoiceOver `Role` / `aria_label` semantics, live announcement on `Event` peek, and full keyboard focus loop (`Cmd+Shift+J` → `Tab` → `Enter` → `Escape`).
    - Verify idle frame rate through `motion::clock` log: confirm **0 frames drawn** over 10 s while Compact/idle and `<= 30 fps` when unfocused.
  - **Test:** View test for `ExternalPaths` drop attaching to a local bot and refusing remote host gracefully; accessibility semantics test; `clock` idle frame-count test asserting 0 frames drawn at rest.
  - **Acceptance:** Finder file drop attaches cleanly on a real Mac; VoiceOver reads every notch state and button; idle GPU usage measures 0 frames/sec at rest; notch plays no sound on event peeks or drops; `CHANGELOG.md` `## Unreleased` updated with a plain-English line for the Tjommie Notch.

#### Full Phase 2 & Track K Parallelization Map

```text
Independent (Can land on Windows 11 FIRST — ahead of or alongside Phase 1):
  [Track K: Kiln Glass Theme]       TK.0 (S7) -> TK.1 (kiln-tokens/schema) -> TK.2 (backdrop) + TK.3 (Reduce Transp.) + TK.4 (WCAG AA) -> TK.5 (Settings UI)
  [Windows Agent Parity]            T2.W1 (align Windows agents to Aegis bot colours & 8 shapes)

Phase 1 green on macos-latest
  |
  +---> [Lane A: Browser (1d)]      S4 Spike -> CdpTransport -> Chromium launcher -> Panel/Screencast + Pop-out
  |
  +---> [Lane B: Media & Speech]    WKWebView/AVPlayerView media.rs -> whisper-cli-macos.sh (Metal) -> CoreAudio perms
  |
  +---> [Lane C: Shell Integration] NSStatusItem tray -> UNUserNotificationCenter -> SMAppService login item
  |
  +---> [Lane D: Tjommie Notch]     T2.N0 (Spike S6) + T2.N1 (Design) + T2.N2 (Model/Settings)
  |                                     |
  |                                     v
  |                                 T2.N3 (AppKit bridge) -> T2.N4 (GPUI UI + themed pill + v1 actions) -> T2.N5 (Drop/A11y/Idle)
  |
  +---> [Lane E: Packaging/Release] installer/macos (.app/.dmg/dSYM) -> Signing/Notarisation -> latest-mac.yml -> release.yml
  |
  +---> [Lane F: Aegis Mac Chrome]  T2.M1 (mac-type-scale) + T2.M2 (borderless/264px sidebar) + T2.M3 (macOS menus/Agent menu) + T2.M5 (Dock badge)
                                        |
                                        v
                                    T2.M4 (Separate ⌘, Settings window + footer gear)
```
*(Track K and `T2.W1` require zero macOS dependencies and can merge on Windows 11 first. Once Phase 1 lands, Lanes A–F touch largely disjoint modules and execute in parallel; shared touchpoints `services.rs`, `app.rs`, `device_settings.rs`, and `scripts/aegis-theme.ts` merge sequentially at integration.)*

### 7.5 Notch-Specific Risks & Spikes

- **Spike S6 (Must run first):** Prove whether `gpui-pre 0.3.12`'s `WindowKind::PopUp` creates an `NSPanel` or plain `NSWindow`, and confirm non-activating click behavior + Quick Reply key-window focus + `NSMainMenuWindowLevel + 3` + `FullScreenAuxiliary` + `hitTest:` click-through + Finder drag-drop on a real MacBook.
- **Risk N1 — `NonactivatingPanel` vs Quick Reply typing:** If GPUI creates an `NSWindow` instead of an `NSPanel`, clicking the notch could activate Tjommie and pull the main window forward. Mitigate in S6 before committing to `T2.N3`.
- **Risk N2 — Click-through vs Finder drag-and-drop:** `ignoresMouseEvents = true` suppresses `NSDraggingDestination` callbacks. Mitigate by keeping the compact notch rect hit-testable (passing through only *outside* the painted shape) or toggling on `LeftMouseDragged` global monitor.
- **Risk N3 — Full-screen video obstruction:** Users watching full-screen video dislike persistent notch overlays. Mitigate with auto-hide during full-screen when idle (waking only for urgent `Approval`/`Failed` or hover) plus the one-click Settings toggle.
- **Risk N4 — Multi-host background polling battery cost (Later / Phase 2b):** Keeping remote Noise/WS connections alive purely for the notch could drain MacBook battery on sleep/wake. Defer to Phase 2b behind an opt-in setting and pause/backoff cleanly on `NSWorkspaceWillSleepNotification`.
- **Future ideas (not planned or scheduled):** A tray-icon panel on Windows could later reuse the GPUI-free `T2.N2` notch state machine (`desktop/src/model/notch.rs`).

---

## 8. Risks, Unknowns, and Spikes Worth Running First

| ID | Risk / Unknown | Impact | Spike to Run First |
|---|---|---|---|
| **S1** | **Does `gpui-pre =0.3.12` + `gpui-kit` (`39ab849a`) compile on GitHub Actions `macos-latest` with Rust `1.97.1`?** GPUI compiles `.metal` shaders at build time via `xcrun metal`. Recent Xcode 16+ images sometimes ship without the optional Metal Toolchain component pre-downloaded (`xcodebuild -downloadComponent MetalToolchain` may be required), or `gpui-pre 0.3.12` may hit an SDK/objc2 deprecation warning under `-D warnings`. | **High** (blocks Phase 1 CI) | Run a 1-job workflow spike on `macos-latest` checking `xcrun --find metal`, `xcodebuild -version`, and `cargo check -p desktop --locked` (after minimal dependency gating). |
| **S2** | **`bblanchon/pdfium-binaries` `chromium/8125` macOS assets & `pdfium-render 0.9.5` binding compatibility.** Web research confirms `chromium/8125` exists (`158.0.8125.0`) with `pdfium-mac-arm64.tgz`, `pdfium-mac-x64.tgz`, and `pdfium-mac-univ.tgz` containing `lib/libpdfium.dylib`, but the exact SHA-256 digests and `pdfium-render` symbol binding on macOS arm64 must be verified directly. | **Medium** (blocks T1.7) | Download `pdfium-mac-arm64.tgz` on `macos-latest`, record archive + `lib/libpdfium.dylib` SHA-256, and run `desktop-host`'s `pdf::range_reads_only` test against it. |
| **S3** | **macOS Keychain behavior on headless GitHub Actions `macos-latest` runners & cross-binary ACL prompts.** Unsigned test binaries or locked CI login keychains can hang waiting for GUI authorization prompts (`errSecInteractionNotAllowed` / `-25308`). | **Medium** (flaky/hanging CI) | Spike a minimal `security-framework` read/write/delete test on `macos-latest` with `kSecUseAuthenticationUIFail` (so CI fails fast instead of hanging) and test ephemeral keychain creation (`security create-keychain`). |
| **S4** | **Browser backend spike (Decision 1).** Before committing to Phase 2 browser architecture, measure frame rate, latency, and focus/keyboard handling of Chrome-for-Testing CDP screencast inside GPUI (Option d) vs CEF helper bundling (Option a). | **High** (Phase 2 scope) | 2-day spike after Phase 1 lands: spawn Chrome with `--remote-debugging-port=0 --user-data-dir=<tmp>`, connect `tokio-tungstenite`, run `Accessibility.getFullAXTree` + `Page.startScreencast` into a GPUI panel. |
| **S5** | **`installer/about.toml` license audit of macOS-only transitive crates & `cargo-about` 0.9.3 on macOS.** `Cargo.lock` already contains macOS crates (`objc2`, `core-foundation`, `cocoa`, `security-framework`), and `cargo-about` fails the release build if *any* macOS transitive crate carries a license outside `about.toml`'s `accepted` list. Also verify whether `EmbarkStudios/cargo-about` 0.9.3 publishes a prebuilt `aarch64-apple-darwin` tarball (otherwise CI installs via `cargo install --locked cargo-about --version 0.9.3` or pins the `x86_64-apple-darwin` release under Rosetta). | **Medium** (Phase 2 release gate) | Run `cargo-about generate --config installer/about.toml` targeting `aarch64-apple-darwin` once Phase 1 compiles, and review any newly surfaced licenses early. |
| **S6** | **GPUI Notch Window Spike (`T2.N0`, §7.5).** Verify whether `gpui-pre 0.3.12` `WindowKind::PopUp` uses `NSPanel` or `NSWindow`, and prove `NSMainMenuWindowLevel + 3`, `FullScreenAuxiliary`, `NSWindowSharingNone`, click-through outside the shape, Finder drag-drop wake, and Quick Reply key focus without activating the main window. | **High** (blocks Notch build) | Run on a real MacBook right after Phase 1 lands (before `T2.N3`–`T2.N5`). |
| **S7** | **GPUI Whole-Window Backdrop Spike (`TK.0`).** Verify `gpui-pre =0.3.12` exposes `WindowBackgroundAppearance::{Blurred, MicaAltBackdrop, Transparent, Opaque}` and dynamic `window.set_background_appearance(...)` without bumping the pinned GPUI version, and confirm Windows 11 WebView2 child `HWND`s composite cleanly over `MicaAltBackdrop`. | **High** (blocks Kiln `TK.2`) | Run immediately on Windows 11 before coding `TK.2` (and verify `Blurred` on macOS once Phase 1 compiles). |
| **R1** | **Keyboard shortcuts (`Cmd` vs `Ctrl`) & macOS `Agent` menu parity (`desktop/src/keymap.rs`).** Today `keymap.rs` hardcodes `ctrl-enter` (`Approve`), `ctrl-b` (`TogglePanel`), and has no `Deny`, `AlwaysAllow`, or `OpenSettings` actions; the approved macOS `Agent` menu requires `Approve ⌘↩`, `Deny ⌘⌫`, `Always Allow ⌥⌘↩`, `Settings ⌘,`, and `Show Browser ⇧⌘B` (vs Windows `Ctrl+B`). | **Medium** (UX / parity) | Audit `keymap.rs` in `T1.8` and wire platform-gated macOS menu actions in `T2.M3` without breaking Windows `ctrl-*` bindings. |
| **R2** | **Hardened Runtime `codesign` mutates `libpdfium.dylib` bytes.** Hashing raw file bytes against upstream `PDFIUM_SHA256` breaks once `codesign` embeds `LC_CODE_SIGNATURE` in Phase 2. | **High** (Phase 2 crash on first PDF open!) | Design the Mach-O pre-signature hash or Team-ID `SecStaticCodeCheckValidity` check during Phase 2 packaging; keep raw SHA-256 verification for unsigned/dev/CI runs and pre-sign supply-chain verification in `release.yml`. |
| **R3** | **Disk/runner time on `macos-latest`.** Cold GPUI builds on macOS take ~15–25 min and consume several GB; `tjommie-rs/Cargo.toml` already sets `debug = "line-tables-only"` for workspace crates and `debug = false` for dependencies, which helps substantially. Consider `Swatinem/rust-cache` (pinned commit SHA, added to `ALLOWED_ACTIONS` if used in `release.yml`) if CI times grow. | **Low–Medium** | Measure cold build time in Spike S1. |
| **R4** | **Theme pipeline lockstep (`scripts/aegis-theme.ts --check` in CI + `tests/theme_keys.rs` + `#[serde(deny_unknown_fields)]`).** Direct hand-edits to `tjommie-rs/design/themes/aegis.json` fail `node scripts/aegis-theme.ts --check`, and `tests/theme_keys.rs` enforces identical leaf keys across all theme JSONs while `theme.rs` rejects unknown fields. | **Medium** (CI breakage) | Route both `mac-type-scale.json` (`T2.M1`) and `kiln-tokens.json` (`TK.1`) through `scripts/aegis-theme.ts` and update `theme.rs` + `theme_keys.rs` in the same PR. |

---

## 9. Release Integration Plan

### How macOS Assets Join the Existing `v*` Tag Release

Today `.github/workflows/release.yml` builds on `v*` tags (and dry-runs on `release-dryrun-*` / `workflow_dispatch`) and publishes **4 assets**:
1. `Tjommie-Setup-<version>.exe` (Windows NSIS installer)
2. `latest.yml` (Windows updater feed — kept untouched so Windows R1 & Rust updaters never see macOS files!)
3. `Tjommie-Android-<version>.apk` (Android companion)
4. `Tjommie-<version>-symbols.zip` (Windows PDBs)

When Phase 2 ships macOS releases, the same `v<version>` tag publishes **4 additional macOS assets** (8 total, or 7 if `.zip` is omitted and updater uses `.dmg`):
5. `Tjommie-<version>-arm64.dmg` — primary user download (drag-to-Applications disk image, signed & notarised per Decision 3)
6. `Tjommie-<version>-arm64.zip` — updater payload (ditto-compressed `.app` bundle for atomic in-place auto-update without DMG mounting; optional if updater mounts `.dmg`)
7. `latest-mac.yml` — macOS updater feed in the same strict `electron-builder` YAML format (`version`, `files`, `path`, `sha512`, `size`, `releaseDate`) pointing only to the macOS update archive, completely isolated from Windows' `latest.yml`
8. `Tjommie-<version>-macos-symbols.zip` — `dSYM` bundles for `tjommie-desktop` and `tjommie-daemon` (never inside `.app` or `.dmg`)

*(If Intel macOS is added later under Decision 4, either ship universal `Tjommie-<version>-universal.dmg` or add `-x64.dmg` + multi-arch entries.)*

### Exact Changes Required Across Release Tooling & Guard Tests

1. **`.github/workflows/release.yml`:**
   - Add a `macos` job (`needs: verify`, `runs-on: macos-latest`, `timeout-minutes: 120`, `env: { DRY_RUN, VERSION, MACOSX_DEPLOYMENT_TARGET: '15.0' }`), positioned between `windows` and `android` (or after `android`, before `release`). Note: `macos-latest` already runs macOS 15 today; if GitHub advances `macos-latest` to macOS 16+ during this work, pin `runs-on: macos-15` (or add a pinned `macos-15` test job) so minimum-OS coverage stays intact alongside `MACOSX_DEPLOYMENT_TARGET=15.0`.
   - Steps mirror `windows`:
     - Verify `installer/macos/` files exist; `npm ci`; `npm run typecheck`; build pinned macOS speech runtime (`build-speech-runtime-macos.sh`, targeting `MACOSX_DEPLOYMENT_TARGET=15.0`); `rustup toolchain install`; `cargo build --release --locked -p daemon -p desktop` (`TJOMMIE_IDENTITY: production`, `MACOSX_DEPLOYMENT_TARGET: '15.0'`); verify production binaries have `latest-mac.yml` update feed, no `tjommie-ui-` test driver, no `provider-fixtures` marker; run `node scripts/check-release-version.ts`; fetch pinned macOS `libpdfium.dylib` + check SHA-256 against `installer/tool-hashes.json`; generate `third-party-notices.txt` via `cargo-about` + `scripts/make-third-party-notices.ts`; assemble `Tjommie.app` (setting `LSMinimumSystemVersion` = `15.0` in `Contents/Info.plist`); pack `dSYM`s into `Tjommie-<version>-macos-symbols.zip`; sign & notarise `.app`/`.dmg`/`.zip` (on real releases, or if signed in dry runs, follow Android's dry-run discipline below!); write `latest-mac.yml`; write `macos-release-manifest.json`; always remove temporary keychain / decoded `.p12` & `.p8` key files in `if: always()`.
   - **Dry-run security discipline (public repo!):**
     - If Decision 3 is **Signed & Notarised**, follow the exact Android precedent (`release.yml:L276-280,364-398`): a dry run builds, signs, notarises, and verifies the `.dmg`/`.zip`, writes `macos-release-manifest.json` (hashes, sizes, verified Team ID, notarisation status, `dryRun: true`, `published: false`), and uploads **only** `release-dryrun-macos-manifest` (never a release-signed binary of unreleased code on a public repo).
     - On a real `v*` tag (`dry_run == 'false'`), upload `macos-assets` containing `Tjommie-<version>-arm64.dmg`, `Tjommie-<version>-arm64.zip`, `latest-mac.yml`, and `Tjommie-<version>-macos-symbols.zip`.
   - **`release` job:**
     - `needs: [verify, windows, macos, android]`
     - Download `macos-assets` into `release-assets/`
     - Pass the new macOS assets to `gh release create "$tag" ...`

2. **`scripts/make-latest-yml.ts`:**
   - Add `--platform macos` (or a sibling `scripts/make-latest-mac-yml.ts`) accepting `Tjommie-<version>-arm64.zip` / `.dmg` and emitting `latest-mac.yml` while keeping Windows `latest.yml` byte-identical to `scripts/fixtures/latest-v0.5.1.yml`.

3. **Release manifest (`installer/write-release-manifest.ps1` / `installer/macos/write-release-manifest.mjs`):**
   - Emit `macos-release-manifest.json` with the same `schema: 1` contract (`dryRun`, `published: false`, `version`, `commit`, `runner`, `build: { identity, profile, locked, rustc, xcode }`, `dmg`, `zip`, `latestMacYml`, `binaries: { desktop, daemon }`, `signing: { teamId, notarised }`, `checks`).

4. **Repository guard tests (must update in the same PR as `release.yml`):**
   - `scripts/release-workflow.test.ts`:
     - L269: `jobNames` → `["verify", "windows", "macos", "android", "release"]`
     - L285: `needsOf(release).sort()` → `["android", "macos", "verify", "windows"]`
     - L415–418: expected `gh release create` asset list & count
     - L425: expected `download-artifact` names → include `"macos-assets"`
     - L449–471: add explicit `macosSecrets` allowlist (`APPLE_CERT_BASE64`, `APPLE_CERT_PASSWORD`, `APPLE_API_KEY_BASE64`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID`) for the `macos` job, proving no write token or unlisted secret ever leaks outside `release`
   - `scripts/release-assets.test.ts`:
     - L134–141: update published asset list; add test verifying Windows `latest.yml` never lists `.dmg`/`.zip` and macOS `latest-mac.yml` never lists `.exe`/`.apk`/symbols.
   - `scripts/tool-hashes.test.ts` & `scripts/third-party-notices.test.ts`:
     - Cover `pdfium-mac-arm64` in `installer/tool-hashes.json` and `aarch64-apple-darwin` in `installer/about.toml`.
   - `tools/bump-version.ps1`:
     - No changes needed if `Info.plist` (`CFBundleShortVersionString` / `CFBundleVersion`) is generated at build time from `package.json` (just as `daemon/build.rs` reads `package.json` today).

---

## 10. External References

- **GPUI / Zed macOS build & Metal toolchain requirements:** [Zed macOS Development Docs](https://zed.dev/docs/development/macos), [`gpui-pre` on crates.io](https://crates.io/crates/gpui-pre), [`longbridge/gpui-kit`](https://github.com/longbridge/gpui-kit).
- **PDFium macOS binaries (`chromium/8125`):** [`bblanchon/pdfium-binaries`](https://github.com/bblanchon/pdfium-binaries) (`pdfium-mac-arm64.tgz`, `pdfium-mac-x64.tgz`, `pdfium-mac-univ.tgz` → `lib/libpdfium.dylib`), [`pdfium-render` crate](https://crates.io/crates/pdfium-render).
- **CEF & CDP in Rust on macOS:** [`longbridge/wef`](https://github.com/longbridge/wef), [Chrome 136+ remote debugging `--user-data-dir` security change](https://developer.chrome.com/blog/remote-debugging-port).
- **macOS Keychain & Code Signing / Gatekeeper:** [`security-framework` crate](https://crates.io/crates/security-framework), [Apple Developer — Notarizing macOS software before distribution](https://developer.apple.com/documentation/security/notarizing_macos_software_before_distribution), [Apple Support — Safely open apps on your Mac (macOS Sequoia 15+)](https://support.apple.com/en-us/102445).
- **macOS Shell, Window, & Notch APIs:** [`objc2` / `objc2-app-kit` / `objc2-service-management`](https://docs.rs/objc2), [Apple `SMAppService` documentation](https://developer.apple.com/documentation/servicemanagement/smappservice), [Apple `UNUserNotificationCenter`](https://developer.apple.com/documentation/usernotifications/unusernotificationcenter), [Apple `NSWindow.SharingType.none`](https://developer.apple.com/documentation/appkit/nswindow/sharingtype/none), [Apple `NSPanel`](https://developer.apple.com/documentation/appkit/nspanel), [Apple `NSWindow.CollectionBehavior`](https://developer.apple.com/documentation/appkit/nswindow/collectionbehavior), [Apple `NSScreen.safeAreaInsets` & `auxiliaryTopLeftArea`](https://developer.apple.com/documentation/appkit/nsscreen/safeareainsets).
- **GitHub Actions macOS runners & `cargo-about`:** [GitHub Actions runner images (`macos-15` / `macos-15-intel`)](https://github.com/actions/runner-images), [`EmbarkStudios/cargo-about`](https://github.com/EmbarkStudios/cargo-about).
