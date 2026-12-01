# macOS Port Implementation Plan: Tjommie Rust Desktop App & Daemon

- **Status:** Approved by the owner, 2026-11-29 (re-ordered to Mac remote client first and updated with M1 implementation decisions, 2026-11-30).
- **Progress (2026-12-01):**
  - **M1 is RELEASED** in `v0.7.0` (2026-11-30): the Mac remote client, with uploads (`v0.6.1`), Pair with your PC, notifications, the native Mac window chrome and the ad-hoc signed `.dmg`.
  - **`v0.7.1` is RELEASED** (2026-12-01, tag on `main` `c29756e`). It brings forward from **M2**:
    - Kiln (frosted, Track K);
    - the Mac type scale and spacing (`M2.M1`);
    - the menu-bar icon (`M2.S1`, as part of close-window behaviour);
    - full-screen handling.
  - M2's other tasks (real macOS menus `M2.M3`, the `⌘,` Settings window `M2.M4`, the Dock badge `M2.M5`, the Notch `M2.N0`–`M2.N5`) are still to do.
  - Next is `0.7.2` (`docs/superpowers/plans/2026-11-30-mac-0.7.x.md`), then **M3**.
- **Scope:** Port Tjommie's Rust workspace in `tjommie-rs/` (`protocol`, `transport`, `client`, `credman`, `daemon`, `desktop-host`, `desktop`, Rust edition `2024`, toolchain **`1.98.1`** pinned in `tjommie-rs/rust-toolchain.toml` — bumped from `1.97.1` on `mac/m1` because GPUI's macOS half requires 1.98) to **macOS 15 (Sequoia) and later** (`MACOSX_DEPLOYMENT_TARGET=15.0`, `LSMinimumSystemVersion` `15.0`), starting with the **Mac app as the everyday remote client for the Windows PC's bots** (shipping publicly in **`0.7.0`** as an ad-hoc signed `.dmg`), followed by native Mac polish + macOS-only **Kiln** (Glass) theme + Notch, then Mac-local bots + Mac auto-updater, and finally Mac worker isolation.
- **Out of scope:** The Android companion app (`packages/mobile`) and iOS companion app, except verifying in Milestone M3 that the existing Android companion pairs with and connects to a macOS Tjommie host over LAN and relay without protocol changes.
- **Workspace rules (`AGENTS.md`):** No `any` in TypeScript; every user-visible change adds a plain-English entry under `## Unreleased` in `CHANGELOG.md` in the same PR; release and distributable builds run on GitHub Actions only (never packaged locally for release); run `cargo` from inside `tjommie-rs/` so `rust-toolchain.toml` applies.

---

## 1. Executive Summary

Tjommie's core protocol and networking crates (`protocol`, `transport`, `client`) are already 100% platform-independent, the GPUI UI layer (`gpui-pre =0.3.12` + `gpui-kit` rev `39ab849a93b5f15507b969164d49891db8d5b470`, requiring Rust `1.98.1` on macOS) is macOS-first via Metal/AppKit, and **`desktop` does not depend on `daemon` at all** (only `desktop-host` and `client` list `daemon` in `[dev-dependencies]`). Meanwhile, `desktop/src/ui/browser/remote.rs` already renders streamed remote bot browsers with zero Windows APIs, and `desktop-host/src/remote_hosts.rs` already implements LAN+relay Noise pairing and resuming.

Because the owner's MacBook is their everyday device and the Windows PC already hosts their bots, browser engine, worker isolation, and setup, nothing is dropped — the work proceeds across **four macOS milestones** (with Windows `0.6.1` already shipped 2026-11-30 for remote file uploads, and Kiln + every new theme scoped to **macOS-only**):

1. **Milestone M1 — Mac Remote Client (`M1.0`–`M1.9`, `M1.M2`, `M1.U1`–`M1.U4`, Ships Publicly in `0.7.0`):** Ships a production ad-hoc signed `Tjommie-<version>-arm64.dmg` from `.github/workflows/release.yml` (no Apple Developer Program for now; users click *Open Anyway* once and *"Always Allow"* on Keychain after updates; no Mac auto-update until M3). Pairs with the Windows PC (already updated to **`v0.6.1`**, 2026-11-30, with the upload path) via a new Mac-side **"Pair with your PC"** flow, includes **native macOS borderless chrome pulled forward from M2 (`M1.M2`)** (generous top spacing below traffic lights, only macOS window controls), and lets the owner chat, attach files from the Mac to Windows PC bots, approve/deny, stop turns, watch & control bot browsers live (`remote.rs`), browse rooms & files (including PDFs via `libpdfium.dylib`), and receive native macOS notifications (`UNUserNotificationCenter`). No local daemon runs on the Mac (`daemon` is scoped to `[target.'cfg(windows)'.dev-dependencies]` in `client` and `desktop-host`; porting `daemon` to macOS stays in M3).
2. **Milestone M2 — Mac Native Feel & Track K (`M2.M1`, `M2.M3`–`M2.M5`, `M2.S1`, `TK.0`–`TK.5`, `M2.N0`–`M2.N5`, plus independent Windows parity `T2.W1`):** Completes the native macOS experience — all working directly against the Windows PC's bots: macOS type scale (`mac-type-scale.json`), real macOS menus (`cx.set_menus` + `Agent` menu `Approve ⌘↩`/`Deny ⌘⌫`), separate `⌘,` Settings window + footer gear, Dock badge for waiting approvals (`NSApp.dockTile.badgeLabel`), menu-bar `NSStatusItem`, the **macOS-only Kiln (Glass) theme (Track K; ships in `0.7.x`, merged only after the `v0.7.0` tag — owner, 2026-11-30)** (`WindowBackgroundAppearance::Blurred` + macOS Reduce transparency / Increase contrast; Windows stays Aegis-only with no Mica backdrop and no theme switch), and the **Tjommie Notch** (macOS-only, silent, always-black camera notch / themed opaque pill on non-notch displays, badge-by-priority, §7 — v1 follows the active host so it shows the Windows PC's bots immediately).
3. **Milestone M3 — Mac-Local Bots & Mac Auto-Updater (`M3.1`–`M3.9`):** Ports the Rust `daemon` crate to macOS (formerly `T1.3`, `T1.4a`, `T1.4b`), restores unconditional `daemon` dev-deps and full `cargo test --workspace` CI on `macos-latest`, unlocks `"This Mac"` local agents (Claude/Codex CLIs, worktrees, Android↔Mac LAN/relay pairing), adds the Mac local browser engine (Managed Chromium over CDP + in-panel screencast + pop-out, Decision 1d), native `WKWebView`/`AVPlayerView` media viewer, Metal-enabled local speech (`whisper-cli`), `SMAppService` login item, custom `latest-mac.yml` Mac auto-updater, and extends `release.yml`'s `macos` job to bundle `tjommie-daemon`, `whisper-cli`, and `.zip`/`latest-mac.yml` (§10).
4. **Milestone M4 — Mac Worker Isolation (Formerly Phase 3, Decision 2b):** Ports OS-level worker isolation to macOS (hidden local users + privileged `launchd` helper + APFS ACLs + Seatbelt + cross-denial acceptance + managed-policy observer), unlocking macOS Login Vault and Project Review (which stay fail-closed with a plain in-app explanation until M4).

---

## 2. Owner Decisions & Open Questions

### Accepted Decisions (Approved by the Owner, 2026-11-29 / 2026-11-30)

| Area | Approved Direction |
|---|---|
| **First Mac Milestone & Order** | **First Mac milestone: the Mac app as the remote client for the Windows PC's bots; Mac-local bots later** *(owner, 2026-11-30).* Nothing is dropped; work runs M1 (Mac remote client + native borderless chrome, shipping in `0.7.0`) → M2 (Mac native feel + macOS-only Kiln + Notch) → M3 (Mac-local bots + Mac auto-updater) → M4 (Mac worker isolation). |
| **Rust Toolchain** | **`1.98.1`** *(spike `S1` finding, done on `mac/m1`, 2026-11-30).* Pinned GPUI's macOS half requires Rust 1.98 (`tjommie-rs/rust-toolchain.toml` updated from `1.97.1` to `1.98.1`). |
| **Remote Chat File Uploads (M1) & `v0.6.1`** | **Required in M1** *(owner, 2026-11-30).* **`0.6.1` released 2026-11-30** with the upload path only (PR #44, #45; tag `v0.6.1` on `1f106cb`). M1 Mac composer (`M1.U3`) and M2 Notch Finder-drop (`M2.N5`) build directly on it. |
| **Decision 3 (Superseded) — No Apple Developer Program for Now** | **No Apple Developer Program for now** *(owner, 2026-11-30 — supersedes the earlier "enroll before public release" recommendation).* The Mac app ships **ad-hoc signed** as `Tjommie-<version>-arm64.dmg`; users click **Open Anyway** once, and macOS Keychain asks **"Always Allow"** after each update. Developer ID signing & notarisation can be added later without changing the app architecture. |
| **First Public Mac Release (`0.7.0`)** | **Mac app ships in `0.7.0`** *(owner, 2026-11-30):* a production `"Tjommie"` `Tjommie-<version>-arm64.dmg` (ad-hoc signed) built by a `macos` job in `.github/workflows/release.yml` and attached to the GitHub release. **No Mac auto-update (`latest-mac.yml`) until M3** (see §10). |
| **Keychain Prompt Policy** | **User interaction allowed; never on GPUI main thread** *(owner, 2026-11-30).* Every macOS Keychain call is refused on the GPUI main thread (must run on a background worker thread) while the UI displays `"Waiting for Keychain permission…"` so prompts never freeze the UI. |
| **Native Mac Chrome Pulled into M1 & Standing UI Rule** | **`M2.M2` pulled into M1 (`M1.M2`)** *(owner, 2026-11-30, after first real-Mac launch).* Content sat too close to the top bar and Windows caption buttons appeared on macOS. **Standing UI rule for all Mac work:** generous top spacing below the traffic lights, and **only** the macOS window controls (never Windows caption buttons). |
| **Themes (Aegis & Kiln) — macOS-Only** | **Aegis stays the default theme. Kiln — and every new theme for now — is macOS-only** *(owner, 2026-11-30).* **Windows keeps Aegis only: no Mica backdrop and no theme switch.** Kiln (`design/macos/glass/direction-2.html`, final tokens in `design/macos/glass/kiln-tokens.json`) ships in Settings → Appearance on **macOS only**. Directions 1 (Vellum) and 3 (Lens) are kept as a record only and are **not** to be built. |
| **Decision 1 — Embedded Browser** | **Option (d)** (with Option (b) stepping stone; lands in **M3** for Mac-local bots, while **M1** uses `remote.rs` for the Windows PC's browsers): Managed Chromium (installed Chrome/Chromium or on-demand Chrome for Testing) driven over CDP via `tokio-tungstenite`, rendered in-panel via Tjommie's existing screencast + input stream (`remote.rs`), plus a "Pop out window" toggle. |
| **Decision 2 — Worker Isolation** | **Option (a) for v1, Option (b) in M4:** Ship Mac-local bots (M3) unisolated with a plain in-app notice; keep **Login Vault** and **Project Review** fail-closed with honest macOS explanations until M4 ports OS-level worker isolation. |
| **Decision 4 — Paseo Mac Host & Arch** | **Join the owner's MacBook as a Paseo host** once M1 compiles on `macos-latest`; **ship Apple Silicon (`aarch64-apple-darwin`) first** (`Tjommie-<version>-arm64.dmg`). |
| **Media Viewer (`media.rs`)** | Lightweight native **`WKWebView` / `AVPlayerView`** (no Chromium required for chat audio/video previews; lands in M3). |
| **Speech Runtime (`whisper.cpp`)** | Compile pinned `whisper-cli` for macOS arm64 with **Metal enabled** (`-DGGML_METAL=ON -DGGML_METAL_EMBED_LIBRARY=ON`; lands in M3). |
| **macOS Auto-Updater** | **Custom Rust updater** reading sibling `latest-mac.yml` (SHA-512 + bundle ID check + atomic `.app` swap, plus Team ID check if Developer ID is adopted later), matching Windows' security model without Sparkle (lands in M3). |
| **Tjommie Notch Concept** | **Dynamic-Island live overlay** hugging the MacBook camera notch, with a floating top-centre pill on non-notch/external displays (lands in M2; works immediately with the Windows PC's bots). |
| **Tjommie Notch Concurrency** | **Badge by priority** (`Approval` > `Failed`/`RoutineFailed` > `Limit` > `Done`, e.g., approval peek with `+N` overflow badge). |
| **Notch on Windows** | **Mac only** *(owner, 2026-11-30).* Windows gets no notch or floating pill; it keeps its system-tray icon and native Windows notifications. |
| **Notch Sound** | **Silent** *(owner, 2026-11-30).* The notch never plays audio. Sound comes only from the native macOS notification (`UNUserNotificationCenter`), respecting per-app notification sound, Focus, and Do Not Disturb so an event is never heard twice. |
| **Lowest macOS Version** | **macOS 15 (Sequoia)** *(macOS 15, owner, 2026-11-30).* Set `MACOSX_DEPLOYMENT_TARGET=15.0` across Rust and native (`whisper-cli`) builds and `LSMinimumSystemVersion = 15.0` in `Info.plist`. No macOS 14 fallbacks or macOS 14 CI runners are needed. |
| **Aegis on macOS Chrome & UX** | Native borderless chrome (`TitlebarOptions { appears_transparent, traffic_light_position }`) with generous top spacing below the traffic lights inside a **264 px** sidebar and only macOS window controls (pulled into M1 as `M1.M2`); real macOS menus via `cx.set_menus` including an **`Agent`** menu (`Approve ⌘↩`, `Deny ⌘⌫`); **separate Settings window** opened with `⌘,` and a footer gear beside the host switcher; macOS sizing from `design/macos/aegis/mac-type-scale.json` without changing Windows values; **Dock badge** counting waiting approvals (`NSApp.dockTile.badgeLabel`); **notch always black**, **non-notch pill follows the active theme**; agents use Aegis colours and shapes (plus a small Windows parity task `T2.W1`). |

### Open Questions (Awaiting Owner)

None; all decisions made as of 2026-11-30.

<details>
<summary>Archived Decision Trade-off Rationale (Decisions 1–4)</summary>

- **Decision 1 (Browser) audit basis:** ~24 of 33 files (~10k+ lines) in `desktop-host/src/browser/` are pure portable CDP Rust (`tools/*`, `access`, `policy`, `profiles`, `lifecycle`, `stream`, `host`, `host_bridge`, `keyboard`, `keys`, `login`, `permissions`). Only `com.rs`, `cdp.rs` transport, `engine.rs`, `engine/{commands,events,input,vault}.rs`, `tools/files.rs`, and `tools/reply.rs` touch WebView2/Win32. `WKWebView` lacks CDP; CEF adds ~200 MB + 4 nested helper `.app` bundles + Chromium CVE maintenance; Option (d) maximizes reuse with ~0 MB `.dmg` overhead using `tokio-tungstenite` + existing `desktop/src/ui/browser/remote.rs` screencast rendering and Chrome 136+-compliant per-bot `--user-data-dir`.
- **Decision 2 (Worker Isolation) audit basis:** Windows `daemon/src/win/*` (~6,600 lines) guarantees two dedicated OS principals, per-job ACLs, serialized `Preparation` with permanent poisoning (`BoundaryError::Termination`), suspended Job Object launch with stdin-only launch frame, out-of-band managed-policy observation, and verified two-round cross-denial acceptance receipts gating Login Vault and Project Review. macOS has no unprivileged `CreateProcessWithLogonW`, so full parity in M4 requires hidden local users (`_tjommie_worker`, `_tjommie_review` via `dscl`) + privileged `SMAppService` `launchd` helper + APFS NFSv4 ACLs (`chmod +a`) + Seatbelt (`sandbox-exec`) + `proc_listpids` termination proof.
- **Decision 3 (Signing & Notarisation) audit basis (superseded for now on 2026-11-30):** macOS Sequoia 15+ removed Control-click → Open for unsigned apps, and ad-hoc signing changes `cdhash` on every rebuild/update (requiring *Open Anyway* once and Keychain *"Always Allow"* after updates). Owner chose **no Apple Developer Program for now**, accepting the ad-hoc `.dmg` flow for `0.7.0`; if enrolled later, CI requires 5 GitHub Actions secrets (`APPLE_CERT_BASE64`, `APPLE_CERT_PASSWORD`, `APPLE_API_KEY_BASE64`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID`) + `APPLE_TEAM_ID`.
- **Decision 4 (Paseo MacBook & Arch) audit basis:** Headless `macos-latest` runners compile and run unit/integration tests but lack physical Metal displays, real Keychain/Notification/Menu-bar/Notch UI, and real CoreAudio capture. Shipping `aarch64-apple-darwin` first avoids doubling binary/PDFium/whisper size and avoids slow/deprecated Intel runners.

</details>

---

## 3. Design References

The following design wireframes and token files live under `design/macos/` (committed on `docs/macos-port-plan-and-design`):

| Reference | Role | Build Scope |
|---|---|---|
| `design/macos/aegis/index.html` + `design/macos/aegis/mac-type-scale.json` (and `shots/*.png`) | **Aegis, native on macOS.** Defines borderless window chrome with traffic lights in a 264 px sidebar (standing rule: generous top spacing below traffic lights, macOS window controls only), `Tjommie` + `Agent` macOS menus (`Approve ⌘↩`, `Deny ⌘⌫`, `Always Allow ⌥⌘↩`), separate `⌘,` Settings window + footer gear, Dock badge, macOS type scale (`type.mac`), always-black camera notch, and themed non-notch floating pill (`05-notch-pill-{dark,light}.png`). | **Build (Default theme).** Aegis stays the default theme on macOS and the **only** theme on Windows. |
| `design/macos/glass/direction-2.html` + `design/macos/glass/kiln-tokens.json` *(final)* | **Kiln — the chosen Glass theme (macOS-only).** Final token spec (`kiln-tokens.json`, generated by `design/macos/glass/build.mjs`) defines all Light/Dark `#RRGGBB`/`#RRGGBBAA` roles, 5 Kiln-only `glass` roles (`frameNeed`, `frameInactive`, `selection`, `edge`, `needGlow`), solid `reduceTransparency` overrides, macOS per-window GPUI `backdrop` settings (**main:** `Blurred`; **settings:** `Blurred`; **notchPill:** `Transparent` with opaque `color.*.surface.paper` at alpha 1 and no blur; **reduceTransparency:** `Opaque` — its `windows: "MicaAltBackdrop"` note is **not used**, as Windows stays Aegis-only), and **16 verified WCAG 2 AA contrast rows** worst-case over pure `#000000` and `#FFFFFF` backdrops (all 12 text rows `>= 4.5:1`, min `4.54:1` light / `4.62:1` dark in glass and `7.09:1` / `5.57:1` in solid; all 4 icon/marker rows `>= 3.0:1`, min `3.34:1` light / `4.34:1` dark in glass and `3.89:1` / `6.90:1` in solid). Keeps Aegis's 10 agent colours and 8 shapes. | **Build (Switchable second theme) in Settings → Appearance on macOS only.** Windows keeps Aegis only (no Mica backdrop, no theme switch). |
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
| `tjommie-rs/crates/desktop-host/src/pdf.rs` (506 L) | L26-30 `PDFIUM_SHA256` (Windows x64); L170 `OpenOptionsExt::share_mode` (`FILE_SHARE_READ`); L334-336 `"pdfium.dll"` messages | **B** | Pin `PDFIUM_SHA256` per target (`cfg(all(target_os = "macos", target_arch = "aarch64"))`, `x86_64`, `windows`) from `chromium/8125` (`pdfium-mac-arm64.tgz` → `lib/libpdfium.dylib`). On Unix, `held_open` checks `!symlink_metadata().is_symlink()`, opens read-only (and applies `flock(LOCK_SH)`). Update `PdfError` display string to `libpdfium.dylib` on macOS. Address Hardened Runtime `codesign` interaction in M3 signed release (see §9 Risk R2). |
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
| `scripts/release-workflow.test.ts` & `scripts/release-assets.test.ts` | Strictly pin job list `["verify","windows","android","release"]`, exact 4 release assets, exact download-artifact names, and secret allowlist (`L269,285,415-426,449-471`) | **B** (M3) | Must be updated in lockstep with `.github/workflows/release.yml` when adding the `macos` job and macOS release assets (see §10). |
| `scripts/workflows.test.ts` | Validates all `.github/workflows/*.yml` YAML syntax and structure | **A** | Automatically validates any new macOS CI job/workflow! |
| `scripts/make-latest-yml.ts` | Hardcodes `Tjommie-Setup-${version}.exe` | **B** (M3) | Extend (e.g. `--platform macos` or sibling `scripts/make-latest-mac-yml.ts`) to emit `latest-mac.yml` for the macOS archive/DMG. |
| `scripts/make-third-party-notices.ts` | L41 hardcodes `resources\pdfium-licenses` text | **A** | Accept platform-neutral path text (`resources/pdfium-licenses`) or flag for macOS bundle layout. |
| `scripts/vault/*.ps1` | Windows worker provisioning helpers | **C** | Windows-only; M4 adds macOS provisioning scripts when worker isolation is ported. |
| `tools/bump-version.ps1` | PowerShell script bumping `package.json`, `Cargo.toml`, `Cargo.lock`, Android `build.gradle` | **A** | Already uses cross-platform .NET APIs (runs under `pwsh` on macOS if needed; ensure line-ending/path-separator handling is clean). Generating `Info.plist` at build time from `package.json` avoids adding another file to `bump-version.ps1`. |
| `.github/workflows/ci.yml` & `rust-dev.yml` | Both `runs-on: windows-latest` only | **B** (M1 → M3) | M1 adds `rust-macos-client` in `ci.yml` + ad-hoc `dev-macos` artifact in `rust-dev.yml`; M3 upgrades `ci.yml` to full `rust-macos` workspace tests. |
| `.github/workflows/release.yml` | `verify`, `windows`, `android`, `release` | **B** (M3) | Add `macos` job + `macos-assets` download + release assets (see §10). |
| `.github/workflows/{desktop-acceptance,phase4-acceptance,phase4-native-probe,r1-acceptance,readme-shots,worker-acceptance-admin}.yml` | All `windows-latest` Windows-specific acceptance harnesses | **C** | Remain Windows-only. |
| `packages/mobile/*` | Pairing QR (`tjommie://pair#<code>` in `scan.ts`), Noise handshake (`transport`), LAN port `47101`/`47201`, WebSocket client (`@tjommie/client`) | **A** | Zero Windows-specific host assumptions! Pairing works identically against a macOS host once `daemon::remote_host::lan_addresses()` and `daemon::remote_identity::host_name()` work on macOS. |

---

## 5. Milestone M1: Mac Remote Client (Full Detail — First Mac Deliverable) — ✅ RELEASED in `v0.7.0` (2026-11-30)

**M1 Goal:**
1. The owner installs the production ad-hoc signed `Tjommie-0.7.0-arm64.dmg` built by `.github/workflows/release.yml` on **GitHub Actions** (`macos-15`, `MACOSX_DEPLOYMENT_TARGET=15.0`, `LSMinimumSystemVersion = 15.0`, bundle ID `dev.tjommie.app`), opens it once via **System Settings → Privacy & Security → Open Anyway**, and pairs the MacBook with their Windows PC (already updated to **`v0.6.1`** with the upload path) using a new Mac-side **"Pair with your PC"** UI.
2. From the MacBook, the app renders with **native macOS borderless chrome (`M1.M2`, pulled into M1)** (generous top spacing below the traffic lights, only macOS window controls — zero Windows caption buttons), and the owner can chat with the Windows PC's bots, **attach files from the Mac to a Windows PC bot** (via Attach picker and drag-and-drop with progress/cancel, backed by **`v0.6.1`**), approve or deny tool requests, stop runaway turns, watch and take control of the Windows PC's bot browsers live (`desktop/src/ui/browser/remote.rs`), browse rooms and files (including PDF previews via `libpdfium.dylib`), and receive native macOS notifications (`UNUserNotificationCenter`).
3. **No local daemon runs on the Mac in M1** (the upload path `M1.U1`+`M1.U2` already shipped for the Windows daemon in **`v0.6.1`** on 2026-11-30; porting `daemon` to compile and run on macOS stays in Milestone M3).
4. A mandatory `rust-macos-client` CI job in `.github/workflows/ci.yml` compiles, clippies (`-D warnings`), and runs the scoped M1 macOS test suite on every PR so unguarded Windows code cannot regress `credman`, `desktop-host`, or `desktop`.

### Verified Real Pairing Path & What Needs New UI (Codebase Audit)

- **Backend & credential storage already exist (portable once Keychain is wired):**
  - `desktop-host/src/remote_hosts.rs` already implements `Hosts::pair(input, name, now_ms, private_key)` (`L278`), `Hosts::open(id)` (`L358`), `Hosts::forget(id)` (`L412`), `Hosts::all()` (`L225`), and `NetworkDialer` (`L444`, LAN + relay race via `client::remote` Noise handshake).
  - `desktop-host/src/device_keys.rs` stores each paired PC's sealed identity envelope under `Tjommie/<ns24>/device/identity-<host_id>` (and `identity-<host_id>.pending` during pairing confirmation), holding `{ v: 1, hostId, hostKey, privateKey }` (`encode_identity`/`decode_identity` at `remote_hosts.rs:L164-207`) — cryptographically binding this Mac's per-PC X25519 private key to the pinned `host_key` in macOS Keychain.
  - `desktop-host/src/device_settings.rs` stores `hosts: Vec<RemoteHost>` and `pending: Vec<RemoteHost>` in `<root>/data/desktop-ui.json`.
  - `desktop/src/model/connection.rs` **already implements a remote-only mode** via `Environment::is_android()` (`L241, 937-940, 963-966, 980-1000, 1036`): on startup it skips local daemon launch, connects automatically to the first saved PC, reconnects remotely on Retry, and lands on `Connection::Outside` when no PC is saved.
- **Gap found — NEW UI required in M1:**
  - **Zero production callers of `Hosts::pair(...)` exist in `desktop/src/` today** (only unit tests inside `desktop-host/src/remote_hosts.rs:L797-939` call it).
  - Clicking `"Connect to another computer…"` in the sidebar Host Switcher (`sidebar.rs:L733-736`) or `"Pair again"` on the Removed screen (`ui/shell/connection.rs:L98-100`) emits `Command::ConnectAnother` / `Command::PairAgain` → `live.rs:L880-883` routes to `Route::Settings(Section::Devices)` (`desktop/src/ui/settings/devices.rs`).
  - **`desktop/src/ui/settings/devices.rs` ONLY implements the *host* side** (`open_pair` → calls `method::PairingCreate` on the connected daemon to display a QR code + pairing code for *other* devices to pair *with* that PC), and `devices.rs:L133` does not even load unless `connection == Connection::Ready`. There is **no client-side "Enter pairing code" UI** and **no UI to list/forget this device's saved PCs** when disconnected!
  - `ui/shell/connection.rs:L90-95` currently renders `Connection::Outside` as `"Open Tjommie from the desktop app"` (legacy browser-tab copy) rather than a first-run **"Pair with your PC"** screen.

### Remote-Only Mode & Native-Feel Split (M1 vs M2)

1. **Remote-only mode on macOS (M1–M2, until M3 adds local Mac bots):**
   - Generalize `Environment::is_android()` → `remote_only()` in `desktop/src/model/connection.rs` (`true` on macOS in M1–M2, `false` on Windows).
   - In `desktop/src/live.rs::start`: when `remote_only()` is `true`, **do not look up `daemon_exe`, do not start `Supervisor`, do not start local `crate::hosts` (local vault/browser broker), and do not start local `speech`**. Load `DeviceKeys` + `LocalSettings`, wire `NetworkDialer`, expose `Live::pair_remote(code, device_name)` calling `Hosts::pair` + `connect_remote(Some(&host.id))`, and start `AppConnection`.
   - First run with 0 saved PCs renders the new **"Pair with your PC"** screen (`ui/shell/connection.rs`) pointing the owner to Windows PC → *Settings → Devices → Pair a device*, accepting the pasted code (`tjommie://pair#...` or raw code) and device name (defaulting to the Mac's hostname).
   - In `ui/shell/sidebar.rs`, hide `"This PC"` as an active daemon target (showing an honest disabled row `"This Mac — local agents coming later"` in the Host Switcher alongside saved Windows PCs, `"Pair with another PC…"`, and `"Forget"`), and display the paired Windows PC's name on the footer host button.
2. **How M1 macOS CI handles `daemon` as a `[dev-dependencies]` entry (Decision: Scoped dev-dep + scoped M1 test set):**
   - Audit confirmed `desktop/Cargo.toml` has **zero** `daemon` dependency, while **both** `desktop-host/Cargo.toml` (`L70`) and `client/Cargo.toml` (`L21`) list `daemon = { path = "../daemon" }` in `[dev-dependencies]` (used by 7 `desktop-host/tests/` files and `client/tests/`). In Cargo, `cargo test -p desktop-host --lib` still compiles `[dev-dependencies]` unless target-gated.
   - **Chosen strategy for M1:** Move `daemon = { path = "../daemon" }` under `[target.'cfg(windows)'.dev-dependencies]` in `desktop-host/Cargo.toml` and `client/Cargo.toml`, and `#![cfg(windows)]`-gate the 7 `daemon`-backed integration tests (`e2e_restart`, `hosts`, `host_bridge`, `remote_dialer_race`, `remote_hosts_lan`, `vault_fill`, `vault_host`) and `client/tests/` until M3.
   - **Why this beats a minimal `daemon` compile in M1:** Making `daemon` compile on macOS requires porting/gating ~15 daemon source files (~20k+ lines including `win/*`) just to run loopback Noise tests that are already covered on `windows-latest` CI. Scoping the dev-dep keeps M1 laser-focused on the Mac client while still running **every macOS-relevant test** (`protocol`, `transport`, `client --lib`, `credman`, all `desktop-host --lib` unit tests including `remote_hosts`, `device_keys`, `owner_safety`, `pdf::range_reads_only`, `single_instance`, `links`, non-daemon integration tests, and all `desktop` GPUI view tests + `pins.rs` + `theme_keys.rs`). In **M3 (`M3.1`)**, `daemon` moves back to unconditional `[dev-dependencies]` and full `cargo test --workspace` runs on macOS.
3. **What lands in M1 vs follows in M2 ("Mac Native Feel"):**
   - **Lands in M1:** **Native macOS borderless chrome & 264 px sidebar (`M1.M2`, pulled into M1 after the owner's first real-Mac launch — standing Mac UI rule: generous top spacing below the traffic lights and only macOS window controls)**, `UNUserNotificationCenter` (`shell/notify.rs`), basic `Cmd` clipboard/edit/quit keymap (`keymap.rs`), `libpdfium.dylib` (`pdf.rs`), `NSWindowSharingNone` (`vault/entry.rs`), `/usr/bin/open` (`links.rs`), Unix `single_instance.rs`, Mach-O `build_id.rs`/`crash.rs`, Unix socket `test_driver.rs`, and the **`0.7.0`** ad-hoc signed `Tjommie-<version>-arm64.dmg` built by `release.yml` on GitHub Actions.
   - **Follows right after in M2 ("Mac Native Feel"):** macOS type scale (`M2.M1`), real macOS menus + `Agent` menu (`M2.M3`), separate `⌘,` Settings window (`M2.M4`), Dock badge (`M2.M5`), menu-bar `NSStatusItem` (`M2.S1`), the **macOS-only Kiln (Glass) theme** (Track K, `TK.0`–`TK.5`), and the silent macOS-only **Tjommie Notch** (`M2.N0`–`M2.N5` — works immediately with the Windows PC's bots!).
4. **M1 Public Packaging (`0.7.0`) & Ad-Hoc Signing Policy (No Apple Developer Program for Now):**
   - M1 ships publicly in **`0.7.0`** as a production **ad-hoc signed** (`codesign --force --deep --sign -`) `Tjommie.app` packaged into **`Tjommie-<version>-arm64.dmg`** by `.github/workflows/release.yml` (`MACOSX_DEPLOYMENT_TARGET=15.0`, `LSMinimumSystemVersion = 15.0`, bundle ID `dev.tjommie.app`, no local daemon binary yet, **no Mac auto-update until M3**). Never packaged locally (`AGENTS.md`).
   - On macOS 15 (Sequoia), users open each downloaded `.dmg` build via **System Settings → Privacy & Security → Open Anyway** once.
   - **Ad-hoc Keychain prompt policy (§9 Risk R5):** Because ad-hoc signing changes the app's `cdhash` on every update, macOS Keychain prompts for the user's login password (*"Always Allow"*) to read saved PC keys (`identity-<host_id>`) after each update. User interaction is explicitly allowed, and every Keychain call runs off the GPUI main thread (see below). Enrolling the Apple Developer Program later removes both prompts without architectural changes.

### Key Design Decisions Inside M1 (Data Dirs, Keychain, & Regression Guard)

1. **Data directories on macOS:**
   - Production: `~/Library/Application Support/Tjommie` (override: `TJOMMIE_HOME`).
   - Dev: `~/Library/Application Support/Tjommie-rs` (override: `TJOMMIE_HOME`), ports `47200`/`47201`.
   - Disposable (`e2e`, `updatetest`): `TJOMMIE_HOME` under `std::env::temp_dir()`.
   - Owner safety (`desktop-host/src/owner_safety.rs`): Non-production identities refuse any path that resolves to or inside `~/Library/Application Support/Tjommie` (canonicalizing symlinks, folding `..`, comparing case-insensitively for APFS, failing closed when `HOME` is unset).
2. **macOS Keychain & `credman` Lock Design:**
   - **Library:** `security-framework` (`3.7.0` is **already in `tjommie-rs/Cargo.lock`** via `native-tls`, dual-licensed `MIT OR Apache-2.0` — already accepted in `installer/about.toml`).
   - **Consolidation:** Put the low-level generic-credential blob store (`read_blob`/`write_blob`/`delete_blob`, service = `"Tjommie"`, account = `target`, returning `Zeroizing<Vec<u8>>`) in `credman::keychain` so `desktop-host/src/device_keys.rs` (M1), `desktop-host/src/vault/credential.rs` (M1), and `daemon/src/win/cred.rs` (M3) share one macOS Keychain implementation.
   - **Keychain prompt & threading policy (owner, 2026-11-30):** User interaction is **allowed** in production/interactive runs (so users can click *"Always Allow"* after ad-hoc updates), and **every Keychain call is refused on the GPUI main thread** (enforced at runtime so a blocking macOS Keychain dialog can never deadlock the AppKit/GPUI event loop). Callers dispatch Keychain I/O onto the background Tokio/blocking pool while the UI displays **`"Waiting for Keychain permission…"`**.
   - **`credman::locked`:** Implemented on Unix via an in-process `Mutex` + per-UID `flock` on `<temp_dir>/tjommie-credman-<uid>.lock` (`WAIT = 10s` timeout + graceful fallback to in-process lock).
   - **CI Keychain caveat:** Mirror Windows' `TJOMMIE_CI_HOSTED=1` pattern using in-memory `CredentialStore` traits for unit tests and an ephemeral unlocked test keychain (or clean CI skip with `kSecUseAuthenticationUIFail` in CI only) for Keychain roundtrip tests, verified in Spike `S3`.
3. **Guarding against Windows-only regressions:**
   - `rust-macos-client` in `.github/workflows/ci.yml` runs `cargo clippy` (`-D warnings`) on `protocol`, `transport`, `client`, `credman`, `desktop-host`, and `desktop` on every PR.
   - `desktop/tests/pins.rs` asserts that `windows` and `webview2-com` NEVER appear outside `[target.'cfg(windows)'.dependencies]` / `[target.'cfg(windows)'.dev-dependencies]` in the M1 client crates (extended to `daemon` in M3).

### Milestone M1 Bite-Sized Tasks

#### Wave 0 — M1 Pre-Flight Spikes (Run First; See §9)

- **`M1.0` — Run M1 Spikes (`S1` GPUI Metal CI [Done on `mac/m1`], `S2` PDFium arm64 hash, `S3` Keychain CI)**
  - **Files:** `tjommie-rs/rust-toolchain.toml` (bumped to **`1.98.1`** on `mac/m1`); PDFium hashes recorded in `installer/tool-hashes.json` in `M1.5`.
  - **Change:** Confirm `gpui-pre =0.3.12` + `gpui-kit` compile on `macos-latest` with Rust **`1.98.1`** (Spike `S1` found pinned GPUI's macOS half requires Rust 1.98 — done on `mac/m1`) and `MACOSX_DEPLOYMENT_TARGET=15.0`; fetch `bblanchon/pdfium-binaries` `chromium/8125` `pdfium-mac-arm64.tgz` and record exact archive & `lib/libpdfium.dylib` SHA-256; verify `security-framework` behavior on headless `macos-latest` (`S3`).
  - **Acceptance:** Go/no-go evidence recorded; exact `pdfium-mac-arm64` SHA-256 values known before `M1.5`.

---

#### Wave 1 — Client Crate Foundation & Cargo Gating (Must land first)

- **`M1.1` — Target-gate `windows`/`webview2-com` in `credman`/`desktop-host`/`desktop` + scope `daemon` dev-dep + `spawn.rs` + `desktop/build.rs`**
  - **Files:**
    - `tjommie-rs/crates/credman/Cargo.toml`
    - `tjommie-rs/crates/client/Cargo.toml`
    - `tjommie-rs/crates/desktop-host/Cargo.toml`
    - `tjommie-rs/crates/desktop/Cargo.toml`
    - `tjommie-rs/crates/desktop/build.rs`
    - `tjommie-rs/crates/desktop-host/src/spawn.rs`
    - `tjommie-rs/crates/desktop/tests/pins.rs`
  - **Change:**
    - Move `windows` (in `credman`, `desktop-host`, `desktop` + dev-deps) and `webview2-com` (in `desktop-host`) under `[target.'cfg(windows)'.dependencies]` and `[target.'cfg(windows)'.dev-dependencies]`.
    - Move `daemon = { path = "../daemon" }` in `client/Cargo.toml` and `desktop-host/Cargo.toml` under `[target.'cfg(windows)'.dev-dependencies]` for M1 (restored unconditionally in `M3.1`).
    - Add `[target.'cfg(unix)'.dependencies] libc = "0.2"` to `credman` and `desktop-host`; add `[target.'cfg(target_os = "macos")'.dependencies] security-framework = "3.7.0"` to `credman` and `objc2`/`objc2-app-kit`/`objc2-foundation`/`objc2-user-notifications` (matching `Cargo.lock` where present, audited against `about.toml`) to `desktop-host`.
    - Gate `CommandExt::creation_flags` inside `desktop-host/src/spawn.rs` with `#[cfg(windows)]` while keeping `NoWindowCommand::creation_flags()` callable everywhere.
    - In `desktop/build.rs`, add macOS main-thread 64 MiB stack linker arg: `if target_os == "macos" { println!("cargo:rustc-link-arg-bins=-Wl,-stack_size,0x4000000"); }`.
    - Add a regression test in `desktop/tests/pins.rs` asserting `credman`, `desktop-host`, and `desktop` never list `windows` or `webview2-com` outside `[target.'cfg(windows)']`.
  - **Test:** `cargo test -p desktop-host spawn --locked`, `cargo test -p desktop --test pins --locked` (Windows immediately; macOS after Wave 2–3).
  - **Acceptance:** `Cargo.lock` resolves cleanly with `--locked`; Windows build & tests stay 100% green; `pins.rs` catches unguarded Windows deps.

---

#### Wave 2 — Client Cross-Platform Primitives (All 4 tasks touch disjoint files and run IN PARALLEL!)

- **`M1.2` — `credman` Unix lock + shared macOS Keychain backend** *(formerly `T1.2`)*
  - **Files:**
    - `tjommie-rs/crates/credman/src/lib.rs` (split into `windows.rs` + `unix.rs` + `keychain.rs`)
  - **Change:**
    - Move Win32 mutex/SID code to `#[cfg(windows)] mod windows`.
    - Add `#[cfg(unix)] mod unix` implementing `Lock` via `Mutex<()>` + per-UID `flock` on `<temp_dir>/tjommie-credman-<uid>.lock` with polling timeout `WAIT` (10 s) and fallback-to-in-process-lock warning.
    - Add `#[cfg(target_os = "macos")] pub mod keychain` (`get_generic_password` / `set_generic_password` / `delete_generic_password`, service `"Tjommie"`, account = `target`, returning `Zeroizing<Vec<u8>>`, mapping `errSecItemNotFound` `-25300` to `Ok(None)`), wrapped inside `locked()`, **allowing user interaction** in interactive runs and **refusing any call invoked on the GPUI/AppKit main thread** (`pthread_main_np() != 0`) so a Keychain dialog can never deadlock the UI.
  - **Test:** Ported `credman` unit tests on Unix (lock contention, timeout fallback, `delete_gone` retry) + main-thread refusal test + macOS Keychain roundtrip test (respecting `TJOMMIE_CI_HOSTED=1` / ephemeral keychain per `S3`).
  - **Acceptance:** `cargo test -p credman --locked` passes on both `windows-latest` and `macos-latest`; any accidental Keychain call on the main thread fails fast instead of hanging GPUI.

- **`M1.3` — `desktop-host` client OS core + macOS Keychain (`device_keys`) + `UNUserNotificationCenter` notifications** *(evolved from `T1.5` + M1 notifications)*
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/identity.rs`
    - `tjommie-rs/crates/desktop-host/src/app_dirs.rs`
    - `tjommie-rs/crates/desktop-host/src/owner_safety.rs`
    - `tjommie-rs/crates/desktop-host/src/device_keys.rs`
    - `tjommie-rs/crates/desktop-host/src/vault/credential.rs`
    - `tjommie-rs/crates/desktop-host/src/vault/entry.rs`
    - `tjommie-rs/crates/desktop-host/src/links.rs`
    - `tjommie-rs/crates/desktop-host/src/shell/single_instance.rs`
    - `tjommie-rs/crates/desktop-host/src/shell/animation.rs`
    - `tjommie-rs/crates/desktop-host/src/shell/notify.rs`
    - `tjommie-rs/crates/desktop-host/src/crash.rs`
    - `tjommie-rs/crates/desktop-host/src/build_id.rs`
    - `tjommie-rs/crates/desktop-host/src/diagnostics.rs`
    - `tjommie-rs/crates/desktop-host/src/perf.rs`
  - **Change:**
    - `identity.rs`, `app_dirs.rs`, `owner_safety.rs`: macOS `~/Library/Application Support/<folder>` paths, bundle IDs `dev.tjommie.app` (`production`), `dev.tjommie.app.dev` (`dev`), `dev.tjommie.app.updatetest` (`updatetest`), `dev.tjommie.app.e2e` (`e2e`), non-`.exe` names, fail-closed `owner_safety` protecting `~/Library/Application Support/Tjommie`.
    - `device_keys.rs` & `vault/credential.rs`: macOS Keychain backend (`MacOsKeychain` implementing `CredentialStore` via `credman::keychain`) storing `Tjommie/<ns24>/device/identity-<host_id>` (per-PC private key + pinned `host_key`) + POSIX `resolve()`. All calls run off the GPUI main thread (with desktop connection/pairing UI displaying `"Waiting for Keychain permission…"` while waiting on Keychain I/O).
    - `vault/entry.rs`: `#[cfg(target_os = "macos")] exclude_from_capture_ns_window` setting `NSWindowSharingNone` via `objc2-app-kit`.
    - `links.rs`: `/usr/bin/open` (`open_external`, `open_folder`, `open_notes`) and `/usr/bin/open -R` (`show_in_folder`).
    - `shell/single_instance.rs`: `flock` + Unix domain socket listener for `Launch::First` / `Launch::Second` + `on_show`.
    - `shell/animation.rs`: read-once macOS Reduce Motion preference (upgraded to live observer in `M2.S1`).
    - `shell/notify.rs`: implement macOS `UNUserNotificationCenter` backend (requests authorization when packaged in `.app` with bundle ID `dev.tjommie.app`, posts `Notify::{Approval, Done, Failed, Limit, RoutineFailed}` with sound controlled solely by macOS notification settings, forwards click-to-focus + chat/room navigation to `services.rs`; degrades cleanly to no-op/log when running unbundled from `target/debug`).
    - `crash.rs` & `build_id.rs`: Mach-O `LC_UUID` reader in `build_id.rs`; `Backtrace::force_capture()` on `!windows`; skip `RegisterApplicationRestart`.
    - `diagnostics.rs` & `perf.rs`: macOS process RSS (`proc_pidinfo`), platform label (`macos (arm64)`), GPU name, `Instant`/`mach_absolute_time` counter.
  - **Test:** `cargo test -p desktop-host --lib --locked` (`owner_safety`, `app_dirs`, `identity`, `links`, `shell::single_instance`, `shell::notify`, `build_id`, `crash`, `device_keys`, `remote_hosts`, `vault::credential`).
  - **Acceptance:** Every client OS unit test passes on both `windows-latest` and `macos-latest`; `second_launch_signals_first` passes with two processes on macOS; `UNUserNotificationCenter` delivers and routes click callbacks inside a bundled `.app`.

- **`M1.4` — `desktop-host` `cfg`-gating of local-host subsystems (WebView2, `daemon_process`, `media`, `speech`, `tray`/`login_item`/`registry`, `updater`) + portable `Bounds`** *(evolved from `T1.6`)*
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/browser/{mod,com,cdp,engine}.rs`
    - `tjommie-rs/crates/desktop-host/src/browser/engine/{commands,events,input,vault}.rs`
    - `tjommie-rs/crates/desktop-host/src/browser/tools/{files,reply}.rs`
    - `tjommie-rs/crates/desktop-host/src/daemon_process.rs`
    - `tjommie-rs/crates/desktop-host/src/media.rs`
    - `tjommie-rs/crates/desktop-host/src/shell/{mod,login_item,registry,tray}.rs`
    - `tjommie-rs/crates/desktop-host/src/speech/{model,resources,runtime}.rs`
    - `tjommie-rs/crates/desktop-host/src/updater/{feed,mod,version_info,tests}.rs`
    - `tjommie-rs/crates/desktop-host/tests/{browser_*,daemon_process,e2e_restart,hosts,host_bridge,media_viewer,remote_dialer_race,remote_hosts_lan,sleep_timer,vault_fill,vault_host,vault_storage,common/mod}.rs`
    - `tjommie-rs/crates/client/tests/*.rs` (gate `daemon`-dependent tests on `cfg(windows)` until `M3.1`)
  - **Change:**
    - Add portable `pub struct Bounds { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }` in `desktop_host::browser` (with `From<Bounds> for RECT` under `cfg(windows)`).
    - `cfg(windows)`-gate `browser/com.rs`, WebView2 engine, and `GetShortPathNameW` in `tools/files.rs`; expose a `!windows` `Engine` stub returning `EngineError::Refused("Local browser on macOS is coming in Milestone M3.")` while keeping all 24 portable `browser/` modules compiled and unit-tested on macOS.
    - `cfg`-gate Windows-only `daemon_process.rs` paths so it compiles cleanly on macOS (stubbed for M1 remote-only mode; macOS bundle lookup added in `M3.4`).
    - Stub `media.rs` (M3), `shell/tray.rs` (M2), `shell/login_item.rs` (M3), `updater/` (M3), and gate `shell/registry.rs` on `cfg(windows)`.
    - `speech/{model,resources,runtime}.rs`: `statvfs` disk-space check on Unix + `"darwin"`/`"arm64"` + `"whisper-cli"` constants so speech compiles cleanly on macOS even though local dictation activates in M3.
    - Gate WebView2- and `daemon`-dependent integration tests under `#![cfg(windows)]` for M1; keep non-daemon portable tests (`device_settings`, `login_unserved`, `no_feed_in_binary`, `vault_login`, plus all `--lib` tests) active on macOS.
  - **Test:** `cargo test -p desktop-host --locked --no-fail-fast` and `cargo test -p client --lib --locked` on `macos-latest` and `windows-latest`.
  - **Acceptance:** `desktop-host` and `client` compile with `-D warnings` and pass the scoped M1 test suite on `macos-latest` with zero regressions on `windows-latest`.

- **`M1.5` — `pdfium` for macOS (`libpdfium.dylib` with pinned SHA-256 + fetch script)** *(formerly `T1.7`)*
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/pdf.rs`
    - `tjommie-rs/crates/desktop/src/ui/files/pdf.rs`
    - `tjommie-rs/tools/fetch-pdfium.sh` (new, POSIX bash)
    - `installer/tool-hashes.json`
    - `scripts/tool-hashes.test.ts`
  - **Change:**
    - In `desktop-host/src/pdf.rs`: define platform-pinned `PDFIUM_SHA256` for `aarch64-apple-darwin` (from Spike `S2` for `chromium/8125`'s `pdfium-mac-arm64.tgz` → `lib/libpdfium.dylib`), implement `#[cfg(unix)] held_open()` (reject symlinks, open read-only, `flock(LOCK_SH)`), and make `PdfError` name `libpdfium.dylib` on macOS.
    - In `desktop/src/ui/files/pdf.rs`: locate `libpdfium.dylib` in `Contents/Frameworks/libpdfium.dylib` (bundled `.app`), `TJOMMIE_PDFIUM_LIB` (also honour `TJOMMIE_PDFIUM_DLL`), or `tjommie-rs/resources/pdfium/libpdfium.dylib` (source run).
    - Create `tjommie-rs/tools/fetch-pdfium.sh` mirroring `fetch-pdfium.ps1` (downloads `pdfium-mac-arm64.tgz`, checks archive + dylib SHA-256 via `shasum -a 256`, extracts `LICENSE` + `licenses/*`, atomic copy).
    - Record `pdfium-mac-arm64` in `installer/tool-hashes.json` and cover its schema in `scripts/tool-hashes.test.ts`.
  - **Test:** `TJOMMIE_PDFIUM_DLL=<fetched libpdfium.dylib> cargo test -p desktop-host --lib pdf:: --locked` on `macos-latest`.
  - **Acceptance:** Real PDFium range-reads and BGRA rendering pass on `macos-latest` with hash verification enforced before `dlopen`, enabling PDF previews of files from the Windows PC's bots in M1.

---

#### Wave 3 — `desktop` GPUI Port, Remote-Only Mode, & Client-Side Pairing UI (Depends on `M1.2`–`M1.5`)

- **`M1.6` — `desktop` crate macOS compatibility + live remote bot-browser pane (`remote.rs`) + Unix `test_driver`** *(evolved from `T1.8`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/main.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
    - `tjommie-rs/crates/desktop/src/speech.rs`
    - `tjommie-rs/crates/desktop/src/keymap.rs` (basic `Cmd` clipboard/select-all/quit bindings so typing feels natural in M1; full `Agent` menu bindings land in `M2.M3`)
    - `tjommie-rs/crates/desktop/src/test_driver.rs`
    - `tjommie-rs/crates/desktop/src/ui/browser/{local,panel,panel_variant}.rs` (keeping `remote.rs`, `stream.rs`, `chrome.rs` 100% active!)
    - `tjommie-rs/crates/desktop/src/ui/files/media.rs`
    - `tjommie-rs/crates/desktop/src/ui/vault_entry.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/data.rs`
    - `tjommie-rs/crates/desktop/src/ui/settings/{about,diagnostics,general}.rs`
    - `tjommie-rs/crates/desktop/tests/{e2e_keyboard_navigation,e2e_window,common/mod}.rs`
  - **Change:**
    - `main.rs`: `#![cfg_attr(windows, windows_subsystem = "windows")]`.
    - `services.rs`: `#[cfg(not(windows))]` show/hide via GPUI `window.activate_window()` / `cx.activate(true)`, `AppDirs` macOS paths, wire macOS `UNUserNotificationCenter` toast backend from `M1.3` (click jumps to the remote bot's chat or room and activates the window).
    - **Live remote bot-browser pane (`ui/browser/{panel,local,panel_variant}.rs`):** Replace `windows::Win32::Foundation::RECT` at `panel.rs:L492` with portable `desktop_host::browser::Bounds`, `cfg(windows)`-gate `window_hwnd` and WebView2 calls inside `local.rs`, and keep `panel.rs`'s `is_remote(cx)` path drawing `RemotePicture` (`remote.rs` + `stream.rs` + `chrome.rs`) unconditionally on macOS so watching and taking control of the Windows PC's bot browsers works live in M1. Implement `panel_variant.rs` CPU sampling via `host_statistics` on macOS (or `cfg`-gated fallback).
    - `ui/files/media.rs`: switch to portable `Bounds` and show clean "Open in system player / coming in M3" placeholder on macOS.
    - `ui/vault_entry.rs`: match `RawWindowHandle::AppKit(handle)` → `exclude_from_capture_ns_window`.
    - `ui/shell/data.rs:L41` & `ui/settings/general.rs:L21`: fall back to `USER` env var on Unix; make login-item copy platform-aware (disabled with note until M3).
    - `test_driver.rs`: `#[cfg(unix)]` owner-only (`0o600`) Unix domain socket at `$TMPDIR/tjommie-ui-<pid>.sock` speaking the same newline-delimited JSON protocol as the Windows named pipe (preserving the `pins.rs` invariant).
    - Ensure every GPUI handler closure obeys `tjommie-rs/tools/check-guarded.ps1`.
  - **Test:** `cargo test -p desktop --lib --locked` (including `ui::browser::panel_tests` proving `RemotePicture` renders on macOS), `cargo test -p desktop --test pins --test theme_keys --locked`, `pwsh ./tools/check-guarded.ps1`.
  - **Acceptance:** `tjommie-desktop` compiles and passes all unit/view/pin tests on `macos-latest` and `windows-latest`; `BrowserPanel` streams and controls a remote PC's bot browser live.

- **`M1.7` — Remote-Only Mode & New Client-Side Pairing UI ("Pair with your PC" + Saved PCs Management)** *(Can run in parallel with `M1.6` once `M1.3` lands, merging into `live.rs`/`ui/shell/`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/model/connection.rs`
    - `tjommie-rs/crates/desktop/src/live.rs`
    - `tjommie-rs/crates/desktop/src/app.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/connection.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/sidebar.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/pair_pc.rs` (new — reusable client-side "Pair with a PC" form/dialog & saved-PCs Forget controls)
    - `tjommie-rs/crates/desktop/src/ui/shell/mod.rs`
  - **Change:**
    - **Remote-only mode (`model/connection.rs`, `live.rs`, `app.rs`):**
      - Rename/generalize `Environment::is_android()` → `remote_only()` (`true` on macOS in M1–M2, `false` on Windows).
      - When `remote_only()` is `true`, `live::start` skips `daemon_exe`, `Supervisor`, local `crate::hosts`, and local `speech`, and `app::run` skips `LocalBrowser::start`; `AppConnection::start_connection()` goes straight to the first saved PC or `Connection::Outside` when no PC is paired yet.
      - Add `Live::pair_remote(code: String, device_name: String) -> Result<RemoteHost, HostError>` calling `desktop_host::remote_hosts::Hosts::pair` (generating a fresh key via `new_private_key()`, sealing `identity-<host_id>` in macOS Keychain via `DeviceKeys`, saving `RemoteHost` into `desktop-ui.json`) and immediately calling `live.connect_remote(Some(&host.id))` on success!
    - **First-run "Pair with your PC" onboarding screen (`ui/shell/connection.rs` + `pair_pc.rs`):**
      - When `remote_only()` is `true` and `connection == Connection::Outside` (zero saved PCs), render a clean Aegis **"Pair with your PC"** screen instead of `"Open Tjommie from the desktop app"`:
        - Clear instructions: *"On your Windows PC, open Tjommie → Settings → Devices → Pair a device, then copy the pairing code."*
        - Monospace pairing code input (accepts `tjommie://pair#...` or raw code validated by `protocol::remote::parse_pairing_code`), editable device name input (pre-filled with the Mac's hostname via `libc::gethostname`, fallback `"My Mac"`), **"Pair & Connect"** primary button, inline spinner while handshaking over LAN/relay, and honest error text (`HostError`: expired/invalid code, PC offline/unreachable, key changed).
    - **Reusable "Pair with a PC" dialog & Host Switcher updates (`sidebar.rs`, `live.rs`, `pair_pc.rs`):**
      - Wire `Command::ConnectAnother` (Host Switcher → `"Pair with another PC…"`) and `Command::PairAgain` (Removed screen → `"Pair again"`) to open the new **"Pair with a PC"** dialog directly instead of navigating to host-only `Settings → Devices` (also benefits Windows desktop-to-desktop pairing!).
      - In `sidebar.rs` under `remote_only()`: show the active paired PC's name on the footer host button; inside the Host Switcher menu, list saved PCs (with a `"Forget"` action / confirmation), `"Pair with another PC…"`, and an honest disabled row `"This Mac — local agents coming later"` (no broken `"This PC"` daemon connect attempt).
  - **Test:**
    - Unit tests in `model/connection.rs` verifying `remote_only()` startup (0 saved PCs → `Outside`; >=1 saved PC → auto-connects first PC; Forget last PC → returns to `Outside` without starting local daemon).
    - GPUI `TestAppContext` view tests in `desktop` verifying: first-run "Pair with your PC" screen renders when `remote_only && saved.is_empty()`, code/name validation & error display work, submitting invokes `pair_remote`, and Host Switcher hides local daemon connect + shows `"This Mac — local agents coming later"`.
    - `pwsh ./tools/check-guarded.ps1`.
  - **Acceptance:** Fresh Mac app never attempts to launch a local daemon, boots straight into **"Pair with your PC"**, pairs with a live Windows PC over LAN or relay using a code from the PC's *Settings → Devices*, saves the identity in macOS Keychain, and reconnects automatically on next launch.

- **`M1.M2` *(pulled into M1 from `M2.M2` / formerly `T2.M2`)* — Native macOS Borderless Chrome & 264 px Sidebar with Traffic Lights** *(Depends on `M1.6`)*
  - **Why pulled into M1 (owner, 2026-11-30):** On the owner's first real-Mac launch, content sat too close to the top bar and Windows caption buttons rendered on macOS.
  - **Standing UI rule for all Mac work:** Maintain generous top spacing below the traffic lights, and render **only** the native macOS window controls (never Windows caption buttons).
  - **Files:**
    - `tjommie-rs/crates/desktop/src/app.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/mod.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/sidebar.rs`
    - `tjommie-rs/crates/desktop/src/theme.rs` / `ui/style.rs`
  - **Change:**
    - In `app.rs` (`#[cfg(target_os = "macos")]`), set `WindowOptions.titlebar = Some(TitlebarOptions { title: None, appears_transparent: true, traffic_light_position: Some(point(px(16.0), px(18.0))) })` (matching `design/macos/aegis/index.html` sidebar inset; verify exact Retina traffic-light vertical centering on real Mac hardware).
    - In `ui/shell/mod.rs`: omit Windows `caption_buttons(theme)` on macOS so only native macOS window controls appear, provide a clean top drag strip, and apply generous top spacing below the traffic lights across all Mac screens; keep Windows' 32 px titlebar and caption buttons untouched.
    - In `ui/shell/sidebar.rs`: set sidebar width to **264 px** on macOS (keeping Windows at `theme.layout.sidebar` = 272 px) with generous top traffic-light clearance beside the sidebar collapse button (and footer gear slot wired in `M2.M4`).
    - Keep every interactive handler wrapped in `guarded(` per `check-guarded.ps1`.
  - **Test:** GPUI view test verifying macOS sidebar width = 264 px, generous top clearance below traffic lights, and absence of Windows caption buttons on macOS (while Windows tests still assert 272 px + caption buttons); `pwsh ./tools/check-guarded.ps1`.
  - **Acceptance:** No Windows titlebar or caption buttons render on macOS; red/yellow/green traffic lights sit cleanly inside the 264 px sidebar with generous spacing above content; dragging the top strip moves the window; Windows layout is untouched.

---

#### Wave 3b — Remote Chat File Uploads (`M1.U1`–`M1.U4`, Owner M1 Requirement; `v0.6.1` Shipped 2026-11-30)

**Codebase audit findings that shape the upload design:**
- **Noise framing (`transport/src/channel.rs:L11-88`):** `MAX_NOISE_FRAME = 65_535` (`CHUNK_BYTES = 65_514`), and `Channel::send()` / `Channel::receive()` **already fragment and reassemble JSON-RPC messages up to `MAX_MESSAGE_BYTES = 16 MiB`** across multiple Noise frames. That is how `attachments.read` sends `ATTACHMENT_CHUNK_BYTES = 256 KiB` (~349 KiB base64 JSON, ~6 Noise frames) today. Mirroring `attachments.open`, `attachments.uploadBegin` returns the server-chosen `chunkBytes` (defaulting to `48 KiB` raw = `~64 KiB` base64 JSON so each upload RPC fits inside a single Noise frame without head-of-line blocking live browser frames, or up to `ATTACHMENT_CHUNK_BYTES = 256 KiB` over LAN — client obeys `chunkBytes` strictly).
- **`ChatSend` inbox & worker-isolation coupling (`daemon/src/runner.rs:L1187-1237, 3383`, `win/acl.rs:L280`):** Today `ChatSend` only copies host-local paths into `<bot.home_folder>/inbox` (never calling `attachments.link`) and its handler (`L3383`) ignores `RequestContext`. Because Windows isolated workers have read ACLs on `<bot.home_folder>/inbox` (not `shared-files\attachments`), claiming an uploaded `attachmentId` in `ChatSend` MUST: (1) pass `RequestContext` to verify `owner_of(&context)` matches the uploader and device is not revoked, (2) link via `attachments.link_in(db, &message.id, index, &attachment_id)` so the file is reachable only through that message (and previewable back on the Mac/phone), AND (3) copy `<id>.bin` into `<bot.home_folder>/inbox/<sanitized_name>` so the bot's provider CLI can read it!
- **No existing disk-quota module (`daemon/src/account_quota.rs:L1`):** `account_quota.rs` tracks AI provider subscription usage, **not disk space**. `M1.U2` therefore implements a dedicated attachment storage-quota + OS free-disk-space check directly in `daemon/src/attachments.rs` (mirroring `desktop-host/src/speech/model.rs:L99`'s `GetDiskFreeSpaceExW` / `statvfs`).
- **Windows filename sanitization (`daemon/src/attachments.rs:L80-87`):** Existing `basename()` only strips `/` and `\` and drive prefixes; it does **not** reject NTFS reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`L9`), NTFS illegal chars (`< > : " | ? *`), control chars, trailing dots/spaces, or oversized names before `copy_into_inbox`. `M1.U2` adds strict sanitization.
- **Protocol manifest CI gate (`.github/workflows/ci.yml:L28`):** Adding RPC methods or fields to `ChatSend`/`RoomPost` requires updating the protocol schemas and running `npm run protocol:manifest` so `node scripts/protocol-manifest.ts --check` stays green.

- **`M1.U1` — Protocol: Chunked Attachment Upload RPCs (`attachments.upload*`), `ChatSend`/`RoomPost` `attachmentIds`, & Protocol Manifest**
  - **Files:**
    - `tjommie-rs/crates/protocol/src/attachments.rs`
    - `tjommie-rs/crates/protocol/src/wire.rs`
    - `packages/protocol/` *(or TypeScript schema sources consumed by `scripts/protocol-manifest.ts`)* + regenerated manifest via `npm run protocol:manifest`
  - **Change:**
    - Add upload wire types & constants in `protocol/src/attachments.rs`:
      - `MAX_UPLOAD_FILES_PER_MESSAGE: usize = 8` (matching `desktop/src/model/attachments.rs::MAX_FILES`), `MAX_UPLOAD_MESSAGE_BYTES: u64 = 200 * 1024 * 1024` (or capped per-file + per-message ceiling), `UPLOAD_CHUNK_BYTES: u32 = 48 * 1024` (single Noise frame, <= `ATTACHMENT_CHUNK_BYTES`).
      - `AttachmentUploadBegin { name: String, byte_length: u64, sha256: Option<String> }` → `AttachmentUploadOpen { upload_id: String, chunk_bytes: u32, max_bytes: u64, expires_at: String }`.
      - `AttachmentUploadWrite { upload_id: String, offset: u64, bytes: String }` (standard base64, mirroring `AttachmentChunk.bytes`) → `AttachmentUploadAck { upload_id: String, received_bytes: u64 }`.
      - `AttachmentUploadCommit { upload_id: String, sha256: String }` → `AttachmentUploadCommitted { attachment: AttachmentInfo }`.
      - `AttachmentUploadCancel { upload_id: String }` → `Empty`.
    - Register `"attachments.uploadBegin"`, `"attachments.uploadWrite"`, `"attachments.uploadCommit"`, and `"attachments.uploadCancel"` in `protocol/src/wire.rs`.
    - Extend `ChatSend` (`wire.rs:L112`) and `RoomPost` (`wire.rs:L155`) with `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub attachment_ids: Vec<String>` (keeping `ChatSend.files: Vec<String>` intact so local desktop sends and older clients stay 100% compatible).
    - **Backwards compatibility:** Older daemons (`0.6.0`) answer `ErrorCode::UnknownMethod` to `attachments.uploadBegin`; older clients never send `attachmentIds` (`#[serde(default)]`).
    - Regenerate protocol manifest (`npm run protocol:manifest`) and verify `node scripts/protocol-manifest.ts --check` passes.
  - **Test:** `cargo test -p protocol --locked` (serde round-trip for all 4 upload methods + `ChatSend`/`RoomPost` with and without `attachmentIds`) and `node scripts/protocol-manifest.ts --check` + `npm test` (TS protocol tests).
  - **Acceptance:** Protocol compiles cleanly on Windows & macOS, manifest check passes, and older clients/daemons remain wire-compatible.

- **`M1.U2` — Daemon (Windows PC `0.6.1`): Attachment Upload Store, Principal/Revocation Checks, Size & Disk-Quota Guards, Filename Sanitization, Link-on-Send + Inbox Copy, & Abandoned-Upload Sweep** *(Depends on `M1.U1`)*
  - **Files:**
    - `tjommie-rs/crates/daemon/src/attachments.rs`
    - `tjommie-rs/crates/daemon/src/db.rs` (schema migration for pending/unlinked upload ownership + TTL metadata)
    - `tjommie-rs/crates/daemon/src/runner.rs` (`ChatSend` handler passes `RequestContext` + claims `attachment_ids` → links via `message_attachments` + copies into `<bot.home_folder>/inbox/<sanitized_name>`)
    - `tjommie-rs/crates/daemon/src/team.rs` (`RoomPost` wire support for optional `attachment_ids` — or explicit clean validation/linking when supplied)
    - `tjommie-rs/crates/daemon/tests/attachments.rs` (and new upload test module)
  - **Change:**
    - **Storage & leases (`attachments.rs`):** Store in-flight uploads as `<id>.upload.part` inside `shared-files\attachments` tracked by an `UploadLease` owned by `owner_of(&context)` (`device:<id>` or `local:<connection_id>`) and bound to `connection_id` + `CancellationToken` (enforcing per-owner and global concurrent-upload caps, mirroring `MAX_LEASES` / `LEASES_PER_OWNER`).
    - **Revocation on every call:** Re-check `devices.revoked_at IS NULL` for `Principal::Device { device_id }` on every `uploadBegin`, `uploadWrite`, `uploadCommit`, AND on `ChatSend` claim; if revoked mid-upload, immediately close the lease, delete `<id>.upload.part`, and return `ErrorCode::Forbidden`.
    - **Strict limits & disk-quota guard:**
      - Enforce per-file limit (`MAX_ATTACHMENT_BYTES`), per-message file count (`MAX_UPLOAD_FILES_PER_MESSAGE` = 8) & per-message total bytes, sequential offset verification (`offset == received_bytes`, rejecting gaps/overwrites/oversized chunks), and `sha256` + `byte_length` verification on `uploadCommit` (plus `attachment_content_type` magic-byte sniffing, never trusting client MIME types).
      - Add a dedicated **attachment disk-quota + free-space guard** in `attachments.rs` (since `account_quota.rs` is AI provider usage, not disk quota): cap total uncommitted + committed-unlinked upload bytes on disk AND check free volume space on `shared-files\attachments` (`GetDiskFreeSpaceExW` on Windows / `statvfs` on Unix) leaving a safety headroom before accepting `uploadBegin` or writing chunks.
    - **Strict filename sanitization:** Reject empty names, path separators (`/` / `\`), `..` traversal, drive prefixes, control characters (`0x00–0x1F`, `0x7F`), NTFS illegal characters (`< > : " | ? *`), trailing dots/spaces, Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1–9`, `LPT1–9`, with or without extension), and names > 180 UTF-16 units; normalize safely before storing `original_name` and passing to `copy_into_inbox`.
    - **Link-on-send & reachability invariant:** `uploadCommit` atomically renames `<id>.upload.part` → `<id>.bin` and records the row as `owner = device:<id>`, `linked = false`, `expires_at = now + 30 min`. Unlinked uploads are **never** served by `attachments.metadata`/`.open`/`.read` (existing `message_attachments` join enforces this!). When `ChatSend` receives `attachment_ids`, `runner.rs` verifies every ID is committed, unexpired, unlinked, and owned by `owner_of(&context)`, copies `<id>.bin` into `<bot.home_folder>/inbox/<sanitized_name>` (never overwriting existing inbox files), links `(message_id, index, attachment_id)` in `message_attachments` inside the same transaction, and marks it claimed so it cannot be re-claimed by another message.
    - **Abandoned-upload sweep:** Immediately unlink `.upload.part` on `uploadCancel`, connection drop (`CancellationToken`), or lease expiry; run a periodic sweeper + daemon-startup sweep deleting stale `.upload.part` files and expired committed-but-never-linked upload rows + `.bin` files.
  - **Test:** Exhaustive daemon tests covering: full `uploadBegin → uploadWrite → uploadCommit → ChatSend` round-trip (verifying inbox copy + `message_attachments` link + subsequent `attachments.open`/`.read` download), per-file / per-message / total disk-quota & low-disk-space refusal, path-traversal & NTFS reserved-name rejection, **device revocation mid-upload** (asserting `Forbidden` + `.upload.part` deleted), cross-principal claim refusal, double-claim refusal, and abandoned `.upload.part` + expired unlinked upload sweep.
  - **Acceptance:** `cargo test -p daemon --test attachments --locked` passes on Windows (and later macOS in M3); zero unlinked uploads leak on disk or become downloadable via `attachments.open`.

- **`M1.U3` — Mac (and Cross-Platform Remote) Composer File Attach & Drag-and-Drop with Progress, Cancel, & Legacy-Daemon Fallback** *(Depends on `M1.U1`, `M1.6`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/model/upload.rs` (new, GPUI-free upload queue/progress/cancel controller — obeys `check-guarded.ps1`)
    - `tjommie-rs/crates/desktop/src/model/mod.rs`
    - `tjommie-rs/crates/desktop/src/ui/chat/composer.rs`
    - `tjommie-rs/crates/desktop/src/ui/chat/mod.rs`
  - **Change:**
    - Enable the composer's **Attach** button (`pick_files`) and `ExternalPaths` **drag-and-drop** on paired remote PC chats (`!local`) as well as local chats!
    - When attaching on a remote host (`!local`):
      - Stream each file on a background task using `attachments.uploadBegin` → chunked `attachments.uploadWrite` (honoring server `chunkBytes`, computing streaming `sha256`) → `attachments.uploadCommit`, updating per-chip **progress** (`0–100%`) and exposing a **Cancel** (`×`) button that aborts the stream and calls `attachments.uploadCancel`.
      - Hold `Send` disabled (or queue cleanly) while uploads are in flight, display honest per-file errors (oversized, disk full, offline, revoked) with Retry / Remove, and on `Send` submit `ChatSend { bot_id, text, files: vec![], attachment_ids }`.
    - **Older-daemon (`0.6.0`) graceful fallback:** Mirror `desktop/src/model/browser_session.rs:L302,1162` — if `attachments.uploadBegin` returns `ErrorCode::UnknownMethod`, cache `remote_uploads_unsupported = true` for that connection, disable remote Attach with an honest tooltip/message (`"Update Tjommie on that PC to 0.6.1+ to attach files."`), and never spam `uploadBegin` again until reconnect.
    - Update `composer.rs` view tests (including `L1722`) to test BOTH upload-capable remote hosts (Attach enabled, progress, cancel, `ChatSend.attachment_ids`) and legacy `UnknownMethod` fallback.
  - **Test:** Unit tests in `model/upload.rs` (chunking, sha256, progress, cancel calling `uploadCancel`, `UnknownMethod` latching) + GPUI `TestAppContext` view tests in `ui/chat/composer.rs` + `pwsh ./tools/check-guarded.ps1`.
  - **Acceptance:** On a paired PC's chat, the Mac composer picks and drops files, renders live upload progress & cancel, sends via `ChatSend.attachmentIds`, and falls back cleanly on `0.6.0` daemons.

- **`M1.U4` — Windows Release `0.6.1` *(Shipped 2026-11-30)* & Mac-to-PC End-to-End Upload Verification** *(Depends on `M1.U1`, `M1.U2`, `M1.U3`)*
  - **Release status:** **Shipped in `v0.6.1` on 2026-11-30** (PR #44, #45; tag `v0.6.1` on `1f106cb`) with the upload path only (`M1.U1` + `M1.U2`), so the Windows PC's daemon already serves `attachments.upload*` and `ChatSend.attachmentIds`. Older `0.6.0` Windows PCs still work gracefully via `ErrorCode::UnknownMethod`.
  - **End-to-end check (part of `M1.9` MacBook sign-off):**
    1. From the Mac app paired to the `v0.6.1`+ Windows PC, attach a Markdown file, a PNG image, and a multi-MB PDF (testing both Attach picker and Finder drag-and-drop), verifying live progress and cancelling one upload mid-flight.
    2. Confirm the Windows bot (running under Windows worker isolation) receives the prompt and reads the sanitized file from `<bot.home_folder>\inbox`.
    3. Confirm the sent file card previews cleanly back on the Mac via `attachments.open`/`.read` + `libpdfium.dylib`.
    4. Revoke the Mac device mid-upload on the Windows PC → confirm upload aborts with an honest error and zero `.upload.part` files remain in `shared-files\attachments`.
  - **Future idea (not M1, not scheduled):** The **Android companion app** (`packages/mobile`, whose README currently states file picking is desktop-only) can later reuse this exact `attachments.uploadBegin`/`.uploadWrite`/`.uploadCommit` + `ChatSend.attachmentIds` protocol with zero daemon changes.

---

#### Wave 4 — M1 CI Gate, `0.7.0` Public Ad-Hoc `.dmg` Release Job, & Real-Mac Verification (Depends on Wave 3 & 3b)

- **`M1.8` — Add `rust-macos-client` CI job (`ci.yml`) + Ad-Hoc `.dmg` Packaging (`rust-dev.yml` & `0.7.0` `release.yml`)**
  - **Files:**
    - `.github/workflows/ci.yml`
    - `.github/workflows/rust-dev.yml` (add `dev-macos` artifact job)
    - `.github/workflows/release.yml` (add `macos` job producing production ad-hoc signed `Tjommie-<version>-arm64.dmg` + `Tjommie-<version>-macos-symbols.zip` for **`0.7.0`** — no `latest-mac.yml` / Mac auto-update until M3; see §10)
    - `scripts/release-workflow.test.ts` & `scripts/release-assets.test.ts` (update in lockstep with `release.yml`)
    - `installer/macos/bundle-app.sh` (new — `.app` + `.dmg` assembler: `Contents/Info.plist` with `CFBundleIdentifier = dev.tjommie.app` / `dev.tjommie.app.dev`, `LSMinimumSystemVersion = 15.0`, `CFBundleShortVersionString` from `package.json`, `Contents/MacOS/Tjommie`, `Contents/Frameworks/libpdfium.dylib` + licenses, `Contents/Resources/AppIcon.icns`, ad-hoc `codesign --force --deep --sign -`, `hdiutil create` compressed `UDZO` `.dmg` with `/Applications` symlink, `dsymutil` symbols zip)
    - `CHANGELOG.md` (add plain-English `## Unreleased` line for Mac remote client support per `AGENTS.md`)
  - **Change:**
    - Add `rust-macos-client` job in `ci.yml`:
      - `runs-on: macos-15`, `timeout-minutes: 90`, `working-directory: tjommie-rs`, `env: { MACOSX_DEPLOYMENT_TARGET: '15.0' }`.
      - **Runner version policy (as built):** `macos-latest` had already moved past macOS 15, so the gate and `release.yml`'s `macos` job are both pinned to `runs-on: macos-15` with `MACOSX_DEPLOYMENT_TARGET=15.0`, so CI tests and builds on the minimum supported OS.
      - Steps: `actions/checkout` (pinned SHA, `persist-credentials: false`), `actions/setup-node` (Node 24), `npm ci`, `rustup toolchain install` (`1.98.1`), verify Metal toolchain (`xcrun --find metal` / download if needed per `S1`), `cargo fmt --all --check`, `cargo clippy -p protocol -p transport -p client -p credman -p desktop-host -p desktop --all-targets --locked -- -D warnings`, `pwsh ./tools/check-guarded.ps1 -SelfTest && pwsh ./tools/check-guarded.ps1`, `python3 -I tools/perf/frame-stats.py --self-test`, fetch pinned macOS `libpdfium.dylib` via `./tools/fetch-pdfium.sh` and export `TJOMMIE_PDFIUM_DLL`, `cargo test -p protocol -p transport -p credman -p desktop-host -p desktop --locked --no-fail-fast` + `cargo test -p client --lib --locked` (`TJOMMIE_CI_HOSTED: '1'`), verify no update feed in dev binary.
    - Add `dev-macos` job in `rust-dev.yml` and the production `macos` job in `release.yml` (built on GitHub Actions only per `AGENTS.md`), shipping ad-hoc signed `Tjommie-0.7.0-arm64.dmg` (no Mac auto-updater yet; see §10 Stage 2).
    - Validate workflow YAML via `scripts/workflows.test.ts` and release invariants via `scripts/release-workflow.test.ts` & `scripts/release-assets.test.ts`.
  - **Test:** PR run on GitHub Actions shows `rust` (`windows-latest`), `rust-macos-client` (`macos-latest`), and `npm test` all green; dry-run of `release.yml` verifies `Tjommie-<version>-arm64.dmg` assembly.
  - **Acceptance:** Unguarded Windows code in client crates fails `rust-macos-client` automatically; `v0.7.0` publishes a runnable production `Tjommie-0.7.0-arm64.dmg` directly on the GitHub release.

- **`M1.9` — Real-Mac Everyday-Driver Smoke Verification on Owner's MacBook** *(Join MacBook as Paseo host per Decision 4)*
  - **Files:** None (verification checklist; document Mac first-launch steps in `docs/DEVELOPMENT.md` if needed).
  - **Checks:**
    1. Download `Tjommie-<version>-arm64.dmg` from GitHub Actions (`dev-macos` or `0.7.0` release), drag `Tjommie.app` to `/Applications`, open once via **System Settings → Privacy & Security → Open Anyway**, confirm GPUI Metal rendering, Archivo + JetBrains Mono fonts, Lucide icons, **native borderless Mac chrome (`M1.M2`: generous top spacing below traffic lights, zero Windows caption buttons)**, and single-instance focus-on-second-launch.
    2. Confirm app launches straight into **"Pair with your PC"** (no local daemon started, no error banner).
    3. On Windows PC (`v0.6.1`+): open *Settings → Devices → Pair a device* → copy pairing code. Paste on Mac → confirm UI displays `"Waiting for Keychain permission…"` off the main thread if Keychain prompts, Noise handshake succeeds over LAN (and test relay fallback), key is stored in macOS Keychain under `Tjommie/<ns24>/device/identity-<host_id>`, and restarting the Mac app auto-reconnects to the Windows PC.
    4. Exercise everyday workflows against the Windows PC's bots (`v0.6.1`+ installed): send chat messages, **attach files from the Mac (Attach picker & Finder drag-and-drop, verifying upload progress, cancel, bot inbox read, and PDF/image preview back on the Mac)**, approve & deny tool approvals, stop an active turn, switch rooms, browse files, and open a PDF attachment (verifying `libpdfium.dylib` renders pages cleanly).
    5. Open the Browser panel for an active Windows bot → confirm `remote.rs` streams live frames and forwards clicks, scroll, and typing cleanly from macOS.
    6. Trigger a `done`/`failed`/approval event while the Mac window is unfocused → confirm native macOS `UNUserNotificationCenter` notification appears and clicking it brings Tjommie forward and navigates to that bot/room.
    7. Confirm ad-hoc Keychain *"Always Allow"* prompt after replacing `Tjommie.app` with a newer `.dmg` build never freezes the GPUI main thread and displays `"Waiting for Keychain permission…"` cleanly.
  - **Acceptance:** All 7 checks pass with zero crashes in `logs/desktop-crash.log`; the owner can drive the Windows PC's bots (including attaching files) from the MacBook daily.

### Milestone M1 Parallelization Map

```text
Independent (Windows-only small parity task):
  [Windows Agent Parity]       T2.W1 (align Windows agents to Aegis bot colours & 8 shapes — Aegis only)

Milestone M1 — Mac Remote Client (Ships publicly in 0.7.0):
  Upload Track:
    [M1.U1 protocol + manifest] -> [M1.U2 Windows daemon upload] -> [v0.6.1 SHIPPED 2026-11-30 (PR #44, #45, 1f106cb)]
                                -> [M1.U3 Mac/remote composer attach/drop/progress/cancel] (after M1.6)

  Mac Client Port:
  Wave 0:  [M1.0 Spikes: S1 Rust 1.98.1 (DONE on mac/m1), S2 PDFium arm64 hash, S3 Keychain CI]
                             |
  Wave 1:  [M1.1 Cargo.toml target-gating (credman/client/desktop-host/desktop) + spawn.rs + build.rs + pins.rs]
                             |
           +--------+--------+--------+--------+
           |        |        |        |        |
  Wave 2: [M1.2]  [M1.3]   [M1.4]   [M1.5]
          credman d-host   d-host   pdfium
          Keychain OS+Notify stubs  macOS
           +--------+--------+--------+--------+
                             |
           +-----------------+-----------------+-----------------+-----------------+
           |                                   |                 |                 |
  Wave 3: [M1.6 desktop GPUI/remote.rs/driver] [M1.M2 Mac chrome] [M1.7 Pair PC UI] [M1.U3 Remote composer]
                             |
  Wave 4:  [M1.8 ci.yml rust-macos-client + 0.7.0 release.yml ad-hoc .dmg] ---> [M1.9 Owner MacBook smoke (+ M1.U4 E2E)]
```
*(Note: `M1.2`, `M1.3`, `M1.4`, and `M1.5` touch disjoint files and run in parallel. `M1.U1`+`M1.U2` already shipped in Windows `v0.6.1`. Porting `daemon` to macOS itself remains in M3; Track K Kiln is macOS-only and executes in M2.)*

---

## 6. Milestone M2: Mac Native Feel & Track K (Kiln Glass Theme)

Once M1 is in the owner's hands, **Milestone M2** turns the Mac remote client into a true native macOS app — every feature below works immediately against the Windows PC's bots (no local Mac daemon required yet):

### M2a — Aegis on macOS Menus, Separate Settings Window, Type Scale, Dock Badge, & Shell Polish (`M2.M1`, `M2.M3`–`M2.M5`, `M2.S1`, plus independent `T2.W1`)

Grounded in `design/macos/aegis/index.html` and `design/macos/aegis/mac-type-scale.json` (Aegis stays the default theme on macOS and the only theme on Windows; **standing Mac UI rule** from `M1.M2`: generous top spacing below the traffic lights and only macOS window controls).

- **`M2.M1` *(formerly `T2.M1`)* — macOS Type Scale Overrides (`design/macos/aegis/mac-type-scale.json` → `aegis.json` `type.mac`)**
  - **Files:**
    - `scripts/aegis-theme.ts`
    - `tjommie-rs/design/themes/aegis.json` (regenerated via `node scripts/aegis-theme.ts`)
    - `tjommie-rs/crates/desktop/src/theme.rs`
    - `tjommie-rs/crates/desktop/src/ui/style.rs`
    - `tjommie-rs/crates/desktop/tests/theme_keys.rs`
  - **Change:**
    - Update `scripts/aegis-theme.ts` to merge `design/macos/aegis/mac-type-scale.json`'s `type.mac` block (all 15 role names matching `type.desktop`, overriding only `size` and `lineHeight` for macOS) into `tjommie-rs/design/themes/aegis.json` without modifying a single Windows `type.desktop` or `type.phone` value, so CI's `node scripts/aegis-theme.ts --check` stays green (see §9 Risk R4).
    - Extend `Typography` in `desktop/src/theme.rs` with `pub mac: TypeScale` (preserving `#[serde(deny_unknown_fields)]`), and update `ui/style.rs`'s `desktop_type` helper to select `theme.r#type.mac` under `#[cfg(target_os = "macos")]` and `theme.r#type.desktop` on Windows.
    - Keep `tests/theme_keys.rs` checking `type.desktop`, `type.mac`, and `type.phone` key parity across themes.
  - **Test:** `node scripts/aegis-theme.ts --check`, `cargo test -p desktop --test theme_keys --locked`, plus unit test asserting Windows `type.desktop` values are byte-identical to pre-change baselines while macOS reads `type.mac`.
  - **Acceptance:** macOS uses the exact `mac-type-scale.json` scale; Windows typography is unchanged; `aegis-theme.ts --check` and `theme_keys` pass on both OSes.

- **`M2.M2` — *Pulled into M1 as `M1.M2` (2026-11-30).* See §5 Wave 3 for Native macOS Borderless Chrome & 264 px Sidebar with Traffic Lights.**

- **`M2.M3` *(formerly `T2.M3`)* — Real macOS Menus (`cx.set_menus`) + `Agent` Menu & Keymap Parity** *(Depends on `M1.6`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/menus.rs` (new)
    - `tjommie-rs/crates/desktop/src/app.rs`
    - `tjommie-rs/crates/desktop/src/keymap.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
  - **Change:**
    - Register native macOS menus via `cx.set_menus(...)` on `#[cfg(target_os = "macos")]` matching `design/macos/aegis/build.mjs`:
      - **`Tjommie` app menu:** About Tjommie, Check for Updates…, Settings… (`⌘,`), Pair with a PC…, Switch PC, Services, Hide (`⌘H`), Hide Others (`⌥⌘H`), Show All, Quit (`⌘Q`).
      - **`Edit` / `View` / `Window` standard menus:** Undo/Redo/Cut/Copy/Paste/Select All, Toggle Sidebar, Minimize/Zoom/Bring All to Front.
      - **`Agent` menu:** New Agent… (`⌘N`), New Room… (`⇧⌘N`), **Approve (`⌘↩`)**, **Deny (`⌘⌫`)**, Always Allow (`⌥⌘↩`), Pause/Resume active agent (`⇧⌘P`), Show Browser (`⇧⌘B`), Agent Settings… (`⌘I`), and quick-switch bots (`⌘1`–`⌘4`).
    - Add missing actions (`Deny`, `AlwaysAllow`, `OpenSettings`, `Quit`, `NewAgent`, `NewRoom`) to `desktop/src/keymap.rs` and bind macOS `cmd-*` shortcuts cleanly under `#[cfg(target_os = "macos")]` (explicitly resolving the conflict where `keymap.rs` today hardcodes `ctrl-enter` / `ctrl-b` and has no `Deny` or `OpenSettings` actions; Windows keeps its existing `ctrl-*` bindings untouched; note `Show Browser` is `⇧⌘B` on macOS vs `Ctrl+B` on Windows).
    - Update dynamic `Agent` menu labels/enabled states (e.g., `Pause <Bot>`) when active bot or pending approval state changes.
  - **Test:** Unit tests in `desktop/src/keymap.rs` and `desktop/src/menus.rs` verifying menu tree structure, `Approve` (`cmd-enter`) and `Deny` (`cmd-backspace`) action dispatch, and `OpenSettings` (`cmd-,`) dispatch; `check-guarded.ps1`.
  - **Acceptance:** Native macOS menu bar shows `Tjommie`, `Edit`, `Agent`, `View`, `Window`; `⌘↩` approves, `⌘⌫` denies, and `⌘,` opens the Settings window.

- **`M2.M4` *(formerly `T2.M4`)* — Separate macOS Settings Window (`⌘,` + Sidebar Footer Gear)** *(Depends on `M1.M2`, `M2.M3`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/ui/settings/window.rs` (new)
    - `tjommie-rs/crates/desktop/src/ui/settings/mod.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/sidebar.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/mod.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
  - **Change:**
    - Implement a singleton secondary GPUI window for Settings on macOS (`open_or_focus_settings_window(cx)`): if already open, activate/focus it; otherwise open a compact native-titled Settings window hosting the existing `ui/settings/` tabs (General, Appearance, Accounts, Devices, Diagnostics, About) with generous top spacing below the traffic lights and live theme/backdrop updates (`WindowBackgroundAppearance::Blurred` when Kiln is active and Reduce Transparency is off).
    - Wire `OpenSettings` (`⌘,`), the `Tjommie → Settings…` menu item, and the sidebar footer gear button to `open_or_focus_settings_window`.
    - On macOS, remove `"Settings"` from the top sidebar navigation list (leaving the 4 core sections: Agents, Rooms, Projects, Routines per `design/macos/aegis/index.html`) and intercept `Route::Settings` / `Route::Account` transitions to open/focus the Settings window instead of replacing the main conversation pane. Keep Windows' in-window `Route::Settings` unchanged so Windows UI and e2e tests do not regress.
  - **Test:** GPUI `TestAppContext` test verifying opening Settings via action/gear creates one Settings window, a second trigger reuses/focuses it rather than spawning duplicates, and closing cleans up the tracked `WindowHandle`; Windows test confirms in-window Settings route still works.
  - **Acceptance:** `⌘,` and the footer gear open a dedicated macOS Settings window; top sidebar has 4 nav items on macOS; Windows behavior is unchanged.

- **`M2.M5` *(formerly `T2.M5`)* — macOS Dock Badge for Waiting Approvals (`NSApp.dockTile.badgeLabel`)** *(Depends on `M1.6`)*
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/shell/dock.rs` (new)
    - `tjommie-rs/crates/desktop-host/src/shell/mod.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
  - **Change:**
    - Add `pub fn set_approval_badge(count: usize)` in `desktop-host/src/shell/dock.rs`: on `#[cfg(target_os = "macos")]`, uses `objc2-app-kit 0.3.2` (`NSApplication::sharedApplication(mtm).dockTile().setBadgeLabel(...)`) on the main thread to set `Some(&NSString::from_str(&count.to_string()))` when `count > 0` and `None` when `count == 0`. Provide a clean no-op on non-macOS targets.
    - Subscribe in `desktop/src/services.rs` to pending approval state changes (`ApprovalAdded`, `ApprovalResolved`, host switch, disconnect) and update the Dock badge immediately (clearing to empty on disconnect/quit).
  - **Test:** Unit tests for badge label formatting (`0` → cleared, `1` → `"1"`, `> 99` → `"99+"` or exact count per spec) + macOS integration smoke check on real Mac confirming Dock icon badge appears on `ApprovalAdded` and clears on `ApprovalResolved`.
  - **Acceptance:** Dock icon shows exact waiting-approval count in real time (including for the paired Windows PC's bots) and clears cleanly when all approvals resolve or app exits.

- **`M2.S1` — Menu-Bar Status Item (`NSStatusItem`), Live Display-Accessibility Observers, & Native Window Lifecycle** *(Depends on `M1.6`)*
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/shell/tray.rs`
    - `tjommie-rs/crates/desktop-host/src/shell/animation.rs`
    - `tjommie-rs/crates/desktop-host/src/shell/transparency.rs` *(macOS Reduce transparency / Increase contrast observer for Track K `TK.3`)*
    - `tjommie-rs/crates/desktop/src/services.rs`
  - **Change:**
    - Implement `NSStatusItem` (`NSStatusBar::systemStatusBar`) with template monochrome icon (adapts to light/dark menu bar automatically), Open / Hide / Quit menu items, and active-bot indicator.
    - Upgrade `animation.rs` (Reduce Motion) and complete `transparency.rs` (Reduce transparency / Increase contrast) with live `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification` observers, wiring macOS `WindowBackgroundAppearance::Blurred` for Kiln (`TK.2`/`TK.3`).
    - Wire native macOS red-button close-to-menu-bar and Dock reopen (`applicationShouldHandleReopen`) in `services.rs`.
  - **Acceptance:** Closing the Mac window keeps remote connection & notifications/notch alive in the menu bar; clicking Dock or menu-bar icon restores the window; toggling Reduce Motion / Reduce Transparency updates live.

- **`T2.W1` — Windows Parity: Align Windows Agents to Aegis Bot Colours & Shapes** *(Small, independent — can run anytime on Windows!)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/ui/primitives/avatar.rs`
    - `tjommie-rs/crates/desktop/src/ui/bots/{form,rows}.rs`
    - `tjommie-rs/crates/desktop/src/ui/shell/sidebar.rs` (agent rows / active indicators)
    - `tjommie-rs/design/themes/aegis.json` (verify only — do not drift from `aegis-theme.ts`)
  - **Change:**
    - Audit all agent list rows, chat headers, room chips, approval cards, and bot-creation colour/shape pickers in the Windows app against the Aegis spec (`design/macos/aegis/index.html`, `color.bot` 10-colour palette, and the 8 SVG bot shapes in `tjommie-rs/design/icons/bot/*`).
    - Fix any places where Windows uses fallback/accent colours, stale hex constants, or inconsistent avatar shapes so Windows agents match the macOS Aegis & Kiln wireframes identically.
  - **Test:** GPUI view test asserting every `BotColor` and `BotShape` renders its exact Aegis token color and SVG asset across sidebar rows, chat header, and bot form.
  - **Acceptance:** Windows (Aegis) and macOS (Aegis & Kiln) display identical Aegis agent colours and shapes everywhere, in both Light and Dark modes.

---

### Track K: Kiln (Glass) Theme — macOS-Only (Part of Milestone M2)

**Scope decision (owner, 2026-11-30):** **Kiln — and every new theme for now — is macOS-only.** Windows keeps **Aegis only**: no Mica / `MicaAltBackdrop` backdrop, no Windows transparency listener, and no theme switch in Windows Settings → Appearance. Track K therefore lands in **Milestone M2** right alongside the other native macOS feel work (with `TK.1` and `TK.4` still compiling and running theme-schema/WCAG tests on both Windows and macOS CI so token invariants never drift).

**How `aegis.json` and the theme loader handle alpha today (codebase audit):**
- **Alpha parsing already works:** `scripts/aegis-theme.ts:L72` already accepts `#RRGGBB` or `#RRGGBBAA`, and `tjommie-rs/crates/desktop/src/theme.rs` already deserializes every colour into `gpui::Rgba` (which natively holds alpha; `aegis.json` already contains `#FFFFFF00`, `#191A1C0D`, `#191A1C61`).
- **Three concrete gaps Track K closes:**
  1. **Single-theme global (`ui/style.rs:L64-101`):** Today `ui/style.rs` loads only `aegis.json` into a single `Aegis(Theme)` global and only switches `Mode::{Dark, Light, System}`. On macOS, it needs a `ThemeSkin` (`Aegis` default | `Kiln`) selector loading both `aegis.json` and `kiln.json`, plus a `reduced_transparency: bool` flag that substitutes `reduceTransparency` solid fills (while Windows always resolves `ThemeSkin::Aegis`).
  2. **Strict schema parity (`theme.rs:L24` + `tests/theme_keys.rs:L37-55`):** `Theme` uses `#[serde(deny_unknown_fields)]`, and `every_theme_has_the_aegis_key_set` asserts every `.json` in `tjommie-rs/design/themes/` has the *exact same* leaf key set as `aegis.json`. The final `design/macos/glass/kiln-tokens.json` defines 5 Kiln-only `glass` roles (`frameNeed`, `frameInactive`, `selection`, `edge`, `needGlow`) plus solid `reduceTransparency` overrides for `surface.{background, paper, card, frame, panel, raised}` and `glass.{frameNeed, frameInactive}`. These must be added to the shared theme schema in both `aegis.json` and `kiln.json` via `scripts/aegis-theme.ts` (with opaque pass-through values in `aegis.json` so Aegis looks byte-identical).
  3. **Opaque-only WCAG contrast test (`tests/theme_keys.rs:L77-111`):** Today `luminance(Rgba)` ignores the alpha channel. For Kiln's translucent glass fills over macOS's whole-window backdrop, `theme_keys.rs` must alpha-composite translucent surfaces (sRGB blending) over worst-case light (`#FFFFFF`) and dark (`#000000`) backings and verify solid fallback fills directly against all 16 combinations in `kiln-tokens.json`'s `contrast.rows`.

**GPUI rendering constraint & macOS per-window backdrops (`design/macos/glass/kiln-tokens.json`):** Kiln ships with **today's GPUI (`gpui-pre =0.3.12`)** — every glass surface is a translucent RGBA fill painted over the single whole-window macOS backdrop with **zero in-window backdrop blur** (`backdrop-filter`):
- **Main window (macOS):** `WindowBackgroundAppearance::Blurred`.
- **Settings window (macOS):** `WindowBackgroundAppearance::Blurred`.
- **Non-notch floating pill (`notchPill`, macOS):** `WindowBackgroundAppearance::Transparent` — painted opaque with `color.*.surface.paper` at alpha 1, no blur.
- **Reduce transparency / Increase contrast on (macOS):** `WindowBackgroundAppearance::Opaque`, using `reduceTransparency` solid fills.
- **Windows:** Always **Aegis** + `WindowBackgroundAppearance::Opaque` (no Mica backdrop; no theme switch).

#### Track K Bite-Sized Tasks (macOS-Only, Milestone M2)

- **`TK.0` — Spike S7: Verify `gpui-pre =0.3.12` macOS Whole-Window Backdrops (`Blurred` / `Transparent` / `Opaque`) & Dynamic Switching**
  - **Files:** Scratch spike / minimal check against `gpui-pre =0.3.12` on macOS.
  - **Change:** Confirm `gpui-pre =0.3.12` exposes `WindowBackgroundAppearance::{Opaque, Blurred, Transparent}` and dynamic `window.set_background_appearance(...)` on macOS without bumping the pinned GPUI version, and verify smooth Aegis ↔ Kiln switching on both the main window and secondary Settings window.
  - **Acceptance:** Go/no-go note confirming exact GPUI API calls on macOS with zero visual artifacts.

- **`TK.1` — Alpha-Capable Multi-Theme Schema, Final `kiln-tokens.json` Ingestion, & `ThemeSkin` Setting** *(Ready to start — `design/macos/glass/kiln-tokens.json` is final)*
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
    - Add `theme_skin: ThemeSkin` (`Aegis` default | `Kiln`, serde default `Aegis`) to `DeviceSettings` in `desktop-host/src/device_settings.rs` without breaking existing `desktop-ui.json` files (ignored on Windows, which always uses `Aegis`).
    - Update `desktop/src/theme.rs` and `ui/style.rs` to embed both `AEGIS` and `KILN` palettes, expose `active_palette(skin, mode, reduced_transparency)` (always returning `AEGIS` on Windows; on macOS returning Kiln's `reduceTransparency` solid fills when `reduced_transparency` is true), and keep Aegis as the default on fresh installs.
  - **Test:** `node scripts/aegis-theme.ts --check`, `cargo test -p desktop-host --lib device_settings --locked`, `cargo test -p desktop --lib theme --locked` verifying alpha deserialization (`#RRGGBBAA` → `Rgba.a < 1.0`), `ThemeSkin::Aegis` default, Windows always resolving `Aegis`, and solid-fill substitution when `reduced_transparency == true`.
  - **Acceptance:** Both Aegis and Kiln parse cleanly with `#[serde(deny_unknown_fields)]`, existing `desktop-ui.json` files upgrade seamlessly to `Aegis`, and all Windows/Aegis colours remain unchanged.

- **`TK.2` — macOS Per-Theme Whole-Window Backdrop (`Blurred`, `Transparent` Pill, `Opaque` Fallback)** *(Depends on `TK.0`, `TK.1`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/ui/style.rs` (pure helper `window_background_for(window_role, skin, reduced_transparency) -> WindowBackgroundAppearance`)
    - `tjommie-rs/crates/desktop/src/app.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
    - `tjommie-rs/crates/desktop/src/ui/settings/window.rs` *(when `M2.M4` lands)*
  - **Change:**
    - Implement pure backdrop resolution:
      - **Windows (all windows):** Always `WindowBackgroundAppearance::Opaque` (Aegis only, no Mica).
      - **macOS `ThemeSkin::Aegis` or `reduced_transparency == true`:** `WindowBackgroundAppearance::Opaque` (solid fills).
      - **macOS `ThemeSkin::Kiln` + `reduced_transparency == false`:**
        - **Main window:** `WindowBackgroundAppearance::Blurred`.
        - **Settings window:** `WindowBackgroundAppearance::Blurred`.
        - **Non-notch pill (`notchPill`):** `WindowBackgroundAppearance::Transparent` (painted opaque with `color.*.surface.paper` at alpha 1, no blur).
    - Apply on initial `WindowOptions.window_background` and propagate dynamically via `window.set_background_appearance(...)` across all open macOS GPUI windows whenever theme or transparency preference changes.
  - **Test:** Unit tests for `window_background_for` across all `(window_role, skin, reduced_transparency)` combinations; live visual check on macOS (`Blurred` ↔ `Opaque`).
  - **Acceptance:** Switching Aegis ↔ Kiln on macOS updates the window backdrop live without restarting and never uses in-window blur; Windows stays `Opaque` Aegis.

- **`TK.3` — macOS Transparency-Reduction Listener (`Reduce transparency` / `Increase contrast`)** *(Depends on `TK.1`; can run in parallel with `TK.2` and `TK.4`)*
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/shell/transparency.rs` (new; `#[cfg(target_os = "macos")]` implementation + no-op stub on non-macOS)
    - `tjommie-rs/crates/desktop-host/src/shell/mod.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
  - **Change:**
    - **macOS:** Read `NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency() || accessibilityDisplayShouldIncreaseContrast()` via `objc2-app-kit 0.3.2` and observe `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification` (matching `kiln-tokens.json`'s `reduceTransparency` contract).
    - **Windows:** No-op stub (Windows stays Aegis-only; no registry or `WM_SETTINGCHANGE` transparency listener needed).
    - Feed live state into `ui/style.rs` so toggling macOS *"Reduce transparency"* or *"Increase contrast"* immediately swaps Kiln between translucent glass + `Blurred` backdrop and solid `reduceTransparency` fills + `Opaque` backdrop.
  - **Test:** Unit tests for state propagation into `ui/style.rs`; manual toggle check in macOS System Settings → Accessibility → Display → Reduce transparency / Increase contrast.
  - **Acceptance:** Toggling macOS transparency/contrast settings updates all open Tjommie windows live with zero restart and zero leftover translucent artifacts.

- **`TK.4` — Alpha-Composited WCAG AA Contrast Verification (`desktop/tests/theme_keys.rs`)** *(Depends on `TK.1`; can run in parallel with `TK.2` and `TK.3`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/tests/theme_keys.rs`
  - **Change:**
    - Add sRGB alpha-compositing (`src_over(fg, bg)`) helper to `theme_keys.rs` so every multi-layer translucent Kiln surface stack is composited over both worst-case light (`#FFFFFF`) and worst-case dark (`#000000`) wallpaper backings before computing WCAG 2.1 contrast ratios.
    - Codify and assert all **16 contrast rows** verified in `design/macos/glass/kiln-tokens.json` (`contrast.rows`) across **both** Light and Dark modes and **both** `glass` (translucent) and `solid` (`reduceTransparency`) fills — all 12 text combinations `>= 4.5:1` (verified minimums `4.54:1` light / `4.62:1` dark in glass; `7.09:1` / `5.57:1` in solid) and all 4 icon/marker combinations `>= 3.0:1` (verified minimums `3.34:1` light / `4.34:1` dark in glass; `3.89:1` / `6.90:1` in solid) — alongside existing `aegis.json` checks.
  - **Test:** `cargo test -p desktop --test theme_keys --locked` (runs automatically in CI on both Windows and macOS).
  - **Acceptance:** Automated CI test locks in all 16 WCAG AA contrast checks from `kiln-tokens.json` in Light/Dark and glass/solid modes; any future token edit that regresses contrast fails CI.

- **`TK.5` — macOS-Only Theme Switcher in Settings → Appearance + Live Preview** *(Depends on `TK.1`, `TK.2`, `TK.3`, `TK.4`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/ui/settings/appearance.rs`
    - `tjommie-rs/crates/desktop/src/services.rs`
    - `CHANGELOG.md` (add plain-English `## Unreleased` line for Kiln theme on macOS per `AGENTS.md`)
  - **Change:**
    - Under `#[cfg(target_os = "macos")]` only, add a **Theme** selector (`Aegis` *(Default)* / `Kiln (Glass)`) above or beside the existing Light / Dark / System mode selector in `desktop/src/ui/settings/appearance.rs`, using `guarded(` handlers. **Windows renders no theme switch** and stays Aegis-only.
    - Persist selection via `device_settings.rs`, refresh `ui/style.rs` global + call `window.set_background_appearance(...)` across open macOS windows immediately, and show a concise note if macOS Reduce transparency / Increase contrast is currently active.
  - **Test:** GPUI `TestAppContext` view test verifying macOS default is `Aegis`, switching to `Kiln` persists `ThemeSkin::Kiln` and updates resolved palette/backdrop, switching back restores `Opaque`, and Windows renders no theme switcher; `pwsh ./tools/check-guarded.ps1`.
  - **Acceptance:** macOS users can switch smoothly between Aegis and Kiln in Settings → Appearance; choice persists across restarts; Aegis remains default on macOS and sole theme on Windows.

---

## 7. Tjommie Notch (macOS Live Dynamic-Island Surface — Part of Milestone M2)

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
  - **Later (post-M3 — needs new desktop-side multi-host background watcher, no daemon protocol change):** Keep lightweight read-only `client::Client` event subscriptions open to saved `RemoteHost` entries in `desktop_host::device_settings` (with reconnect backoff) so the Mac notch can surface the Windows PC's approvals/`done`/`failed`/running bots **even while** the main window is viewing the local Mac daemon.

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
| **Drop file on notch → attach to remote Windows PC bot** | GPUI `ExternalPaths` (`on_drop`) → streams via `M1.U1`–`M1.U3` (`attachments.uploadBegin`/`.uploadWrite`/`.uploadCommit` + `ChatSend.attachmentIds`, with progress/cancel & `UnknownMethod` fallback on `0.6.0` daemons) | **v1 (M2 — reuses M1 upload path)** | Built directly on M1's upload pipeline (`M1.U1`–`M1.U3`). |
| **Drop file on notch → attach to local Mac bot** | GPUI `ExternalPaths` (`on_drop`, as in `ui/chat/composer.rs:L17,462`) → opens chat with file queued or sends via `ChatSend { files }` | **M3 (local Mac bots)** | Zero backend work for local Mac paths once M3 lands. |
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
   - Apply `desktop_host::vault::entry::exclude_from_capture_ns_window` (`[nsWindow setSharingType:NSWindowSharingNone]`, built in `M1.3`) to the notch window by default, so bot names, reply previews, and approval details never leak into Zoom/Meet/ScreenCaptureKit screen shares or recordings.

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
  - **Owner / Direction:** **Imperial Architect — Design Lead** finalizes exact measurements & spring spec from the approved `design/macos/aegis/index.html` wireframes (`05-notch-*.png`) before coding `M2.N4`:
    1. Exact geometry for **Compact** (idle vs active ears), **Event** (Done / Failed / Approval + `+N` priority badge), **Expanded** (1–5 bots + approval card + quick reply bar), and **File-drop** target state.
    2. Top concave corner "ears" hugging the physical MacBook notch (always black) vs rounded floating pill proportions on non-notch displays (Aegis Light/Dark and Kiln Light/Dark + Reduce Transparency).
    3. Badge-by-priority overflow rules (`Approval` > `Failed`/`RoutineFailed` > `Limit` > `Done`, `+N` pill formatting).
    4. Contrast & hairline border treatment for the themed non-notch pill over light vs dark macOS wallpapers/menu bars.
    5. Expand/collapse spring choreography & dwell timings (hover open delay ~150–200 ms, hover leave close delay ~300 ms, event auto-dismiss ~5 s).
  - **Implementation:** **Master Artisan — UI Builder** builds the GPUI notch view, animations, and interactions (`M2.N4`–`M2.N5`) from the approved design spec.

### 7.4 Placement, Bite-Sized Tasks, & Full Master Parallelization Map

- **Placement:** Ships in **Milestone M2 (Mac Native Feel)**, alongside native Aegis Mac chrome, menu-bar status item, and Kiln macOS backdrop. Because notch v1 subscribes to the active host store/notifier, **it works immediately with the Windows PC's bots** in M2 (before Mac-local bots arrive in M3!).
- **Early-start opportunity:** `M2.N0` (Spike S6 on a real Mac) and `M2.N2` (pure GPUI-free view model `desktop/src/model/notch.rs` + `device_settings` toggle) have **zero dependency** on browser, local daemon, or signed packaging and can begin as soon as M1 lands!

#### Notch Bite-Sized Tasks

- **`M2.N0` *(formerly `T2.N0`)* — Spike S6: Prove GPUI borderless transparent non-activating notch window on macOS**
  - **Files:** Scratch spike branch / `desktop-host/src/shell/notch.rs` prototype (disposable until proven).
  - **Change:** Open a `WindowKind::PopUp` + `WindowBackgroundAppearance::Transparent` GPUI window on a real MacBook, inspect whether GPUI creates an `NSPanel` or `NSWindow`, verify `NSMainMenuWindowLevel + 3` placement at `NSScreen.safeAreaInsets` / `auxiliaryTopLeftArea`, verify `FullScreenAuxiliary` + `CanJoinAllSpaces` + `NSWindowSharingNone`, verify click-through outside painted bounds + Finder drag-drop wake + Quick Reply keyboard focus without activating main window.
  - **Test:** Manual checklist on MacBook (notch display + external non-notch monitor + full-screen app + ScreenCaptureKit recording).
  - **Acceptance:** Written go/no-go note confirming exact AppKit strategy (no GPUI fork needed, or exact minimal patch scoped).

- **`M2.N1` *(formerly `T2.N1`)* — Design Pass: Tjommie Notch exact dimensions, themed pill tokens, and spring choreography**
  - **Owner:** **Imperial Architect — Design Lead**
  - **Files:** Design spec doc (`docs/superpowers/specs/` or `tjommie-rs/motion-map.md` addendum, refining `design/macos/aegis/shots/05-notch-*.png`).
  - **Change:** Finalize exact pixel sizes, corner radii, always-black physical notch ear curves vs theme-following floating pill (Aegis Light/Dark + Kiln Light/Dark), Compact/Event/Expanded/File-Drop layouts, badge-by-priority `+N` overflow rules, full-screen hide rules, and motion-map entries. Visual-only (silent): do not design notch audio cues or notch sound settings.
  - **Acceptance:** Owner signs off on exact measurements and motion before `M2.N4` starts.

- **`M2.N2` *(formerly `T2.N2`)* — Pure Notch View Model (`desktop/src/model/notch.rs`) + `notch_enabled` Device Setting** *(Can start right after M1! Coordinate `device_settings.rs` with `TK.1`.)*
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
  - **Acceptance:** `cargo test -p desktop-host --lib device_settings --locked` and `cargo test -p desktop --lib model::notch --locked` pass on both Windows and macOS; `NotchModel` produces no sound triggers or Windows UI hooks.

- **`M2.N3` *(formerly `T2.N3`)* — macOS AppKit Notch Window Bridge (`desktop-host/src/shell/notch.rs`)** *(Depends on `M2.N0`)*
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/shell/notch.rs` (new)
    - `tjommie-rs/crates/desktop-host/src/shell/mod.rs`
  - **Change:**
    - Implement `#[cfg(target_os = "macos")]` helpers using `objc2 0.6.5` / `objc2-app-kit 0.3.2` / `objc2-foundation 0.3.2`: `notch_geometry(ns_screen)` (`safeAreaInsets`, `auxiliaryTopLeftArea`, `auxiliaryTopRightArea`, returning `HasNotch` vs `FloatingPill` mode), `configure_notch_window(ns_view)` (window level, `collectionBehavior`, `NSWindowSharingNone`, non-activating panel flags, transparent clear background), dynamic hit-test / click-through region updater `set_interactive_rect(ns_view, rect)`, display-change notification subscriber (recomputing `HasNotch` vs `FloatingPill` when moving between built-in and external screens), and `RegisterEventHotKey` global toggle shortcut.
    - Provide clean no-op `#[cfg(not(target_os = "macos"))]` stub so Windows builds stay unaffected.
  - **Test:** Pure unit tests for notch vs non-notch rect math (notch present, notch absent, scaled Retina display, external monitor below/beside built-in display) + macOS smoke test verifying `NSWindowSharingNone` and level assignment.
  - **Acceptance:** `cargo test -p desktop-host --lib shell::notch --locked` passes on Windows and macOS; geometry math handles Retina scaling and zero-inset monitors cleanly.

- **`M2.N4` *(formerly `T2.N4`)* — GPUI Notch Window, Compact/Event/Expanded Views, Theme-Aware Pill, v1 Actions, & Motion** *(Owner: **Master Artisan — UI Builder**; depends on `M2.N1`, `M2.N2`, `M2.N3`, and `TK.1`/`TK.2` for Kiln pill styling)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/ui/notch/mod.rs` (new)
    - `tjommie-rs/crates/desktop/src/ui/notch/view.rs` (new)
    - `tjommie-rs/crates/desktop/src/ui/notch/motion.rs` (new)
    - `tjommie-rs/crates/desktop/src/services.rs` (wire notch window lifecycle, `Notify`/`BotUpdated`/`Approval` feed, and Settings toggle)
    - `tjommie-rs/motion-map.md` (document notch motions & checks)
  - **Change:**
    - Spawn/close the GPUI notch window on macOS only according to `notch_enabled`; feed active store/notifier events (including the paired Windows PC's bots) into `NotchModel`.
    - Render Compact, Event (badge-by-priority with `+N`), and Expanded views: **always `#000000`** when `HasNotch`, and **active theme (`Aegis` Light/Dark or `Kiln` opaque `color.*.surface.paper` at alpha 1, no blur)** when `FloatingPill`, using Aegis `BotAvatar` colours/shapes, `spring.calm` / `spring.playful` / `spring.snappy` motion, `motion::keyboard::Trigger` snap, `motion::reduced` snap, and every handler wrapped in `guarded(` / `guarded_async(`.
    - Wire v1 actions: Open bot/room, Approve/Deny (`approvals.respond`), Stop turn (`chat.stop`), Quick reply (`chat.send` / `room.post`).
    - **Strictly silent:** the notch code path (`ui/notch/*`, `shell/notch.rs`, and notch wiring in `services.rs`) must never play sound (`NSSound`, `NSBeep`, `AudioServicesPlaySystemSound`, or audio output); notification audio stays exclusively on `UNUserNotificationCenter`.
  - **Test:** GPUI `TestAppContext` view tests covering Compact/Event/Expanded rendering, always-black notch vs theme-following pill selection, Approve/Deny/Stop/QuickReply command dispatch, keyboard-trigger 0-frame snap, reduced-motion snap, and `pwsh ./tools/check-guarded.ps1`.
  - **Acceptance:** All view tests + `check-guarded.ps1` pass on `macos-latest` and `windows-latest`; live Mac test confirms smooth spring expand/collapse with zero visual artifacts around the physical camera notch and clean themed pill on an external monitor; **code audit and live test confirm the notch code path plays no sound** (with Focus / Do Not Disturb / per-app notification sound muted, notch peeks are completely silent; with notification sound enabled, each event is heard at most once via `UNUserNotificationCenter`).

- **`M2.N5` *(formerly `T2.N5`)* — File Drag-and-Drop onto Notch, Accessibility (VoiceOver/Keyboard), & Idle Performance Gate** *(Depends on `M2.N4`)*
  - **Files:**
    - `tjommie-rs/crates/desktop/src/ui/notch/view.rs`
    - `tjommie-rs/crates/desktop/src/ui/notch/drop.rs` (new)
    - `tjommie-rs/crates/desktop-host/src/shell/notch.rs`
  - **Change:**
    - Wire GPUI `ExternalPaths` (`on_drop`) so dragging a file from Finder onto the notch expands it, lets the user pick/drop onto a paired Windows PC bot (or defaults to the active/recent bot), and uploads & attaches it via the `M1.U1`–`M1.U3` chunked upload controller (`desktop/src/model/upload.rs` → `attachments.upload*` + `ChatSend.attachmentIds`, showing compact progress/cancel and falling back to `"Update Tjommie on that PC to 0.6.1+ to attach files."` only on `ErrorCode::UnknownMethod`). Once M3 adds local Mac bots, drops onto `"This Mac"` bots pass local paths directly.
    - Add complete VoiceOver `Role` / `aria_label` semantics, live announcement on `Event` peek, and full keyboard focus loop (`Cmd+Shift+J` → `Tab` → `Enter` → `Escape`).
    - Verify idle frame rate through `motion::clock` log: confirm **0 frames drawn** over 10 s while Compact/idle and `<= 30 fps` when unfocused.
  - **Test:** View test for `ExternalPaths` drop uploading to a remote Windows PC bot (progress, cancel, `UnknownMethod` fallback) and attaching to a local bot; accessibility semantics test; `clock` idle frame-count test asserting 0 frames drawn at rest.
  - **Acceptance:** Finder drop uploads and attaches cleanly to a Windows PC bot on a real Mac in M2 (and attaches locally in M3); VoiceOver reads every notch state and button; idle GPU usage measures 0 frames/sec at rest; notch plays no sound on event peeks or drops; `CHANGELOG.md` `## Unreleased` updated with a plain-English line for the Tjommie Notch.

#### Full Master Parallelization Map (Milestones M1 → M2 → M3 → M4)

```text
Independent (Windows-only Aegis parity):
  [Windows Agent Parity]       T2.W1 (align Windows agents to Aegis bot colours & 8 shapes — Aegis only)

Milestone M1 — Mac Remote Client (Ships publicly in 0.7.0 as ad-hoc .dmg):
  [M1.U1 + M1.U2] -> [v0.6.1 SHIPPED 2026-11-30 (PR #44, #45, 1f106cb)]
  M1.0 (S1 1.98.1 DONE, S2, S3) -> M1.1 (client Cargo gating) -> [M1.2 credman | M1.3 d-host OS+Notify | M1.4 d-host stubs | M1.5 pdfium]
      -> [M1.6 desktop GPUI/remote.rs/driver | M1.M2 Mac chrome | M1.7 Pair PC UI | M1.U3 remote composer] -> M1.8 (CI + 0.7.0 release.yml .dmg) -> M1.9 (MacBook smoke)
          |
          v
Milestone M2 — Mac Native Feel & macOS-Only Kiln (All works immediately with Windows PC's bots!):
  +---> [Lane M2-A: Aegis Mac Chrome]  M2.M1 (mac-type-scale) + M2.M3 (menus/Agent) + M2.M5 (Dock badge) -> M2.M4 (⌘, Settings)
  +---> [Lane M2-B: Shell & Kiln Mac]  M2.S1 (NSStatusItem + live Reduce Motion/Transparency) + Track K macOS-only (TK.0 S7 -> TK.1 -> TK.2+TK.3+TK.4 -> TK.5)
  +---> [Lane M2-C: Tjommie Notch]     M2.N0 (S6) + M2.N1 (Design) + M2.N2 (Model/Settings) -> M2.N3 (AppKit) -> M2.N4 (Silent GPUI UI) -> M2.N5 (Remote Drop/A11y/Idle)
          |
          v
Milestone M3 — Mac-Local Bots & Mac Auto-Updater:
  +---> [Lane M3-A: Daemon on macOS]   M3.1 (daemon Cargo + restore dev-deps) -> [M3.2 daemon core | M3.3a cli/cred | M3.3b win/gate] -> M3.4 ("This Mac" + full CI)
  +---> [Lane M3-B: Local Browser]     M3.5 (S4 Spike -> CdpTransport -> Chromium launcher -> Screencast + Pop-out)
  +---> [Lane M3-C: Media & Speech]    M3.6 (WKWebView/AVPlayerView media.rs) + M3.7 (whisper-cli Metal + CoreAudio perms)
  +---> [Lane M3-D: Login/Updater/Rel] M3.8 (SMAppService login item + latest-mac.yml updater) + M3.9 (S5 cargo-about + bundle daemon/whisper/zip/latest-mac.yml in release.yml)
          |
          v
Milestone M4 — Mac Worker Isolation:
  Hidden local users (_tjommie_worker/_tjommie_review) + privileged launchd helper + APFS ACLs + Seatbelt + Acceptance -> Unlock Login Vault & Project Review
```
*(Lanes within each milestone touch largely disjoint modules and execute in parallel; shared touchpoints `services.rs`, `app.rs`, `device_settings.rs`, and `scripts/aegis-theme.ts` merge sequentially at integration.)*

### 7.5 Notch-Specific Risks & Spikes

- **Spike S6 (Must run first for Notch in M2):** Prove whether `gpui-pre 0.3.12`'s `WindowKind::PopUp` creates an `NSPanel` or plain `NSWindow`, and confirm non-activating click behavior + Quick Reply key-window focus + `NSMainMenuWindowLevel + 3` + `FullScreenAuxiliary` + `hitTest:` click-through + Finder drag-drop on a real MacBook.
- **Risk N1 — `NonactivatingPanel` vs Quick Reply typing:** If GPUI creates an `NSWindow` instead of an `NSPanel`, clicking the notch could activate Tjommie and pull the main window forward. Mitigate in S6 before committing to `M2.N3`.
- **Risk N2 — Click-through vs Finder drag-and-drop:** `ignoresMouseEvents = true` suppresses `NSDraggingDestination` callbacks. Mitigate by keeping the compact notch rect hit-testable (passing through only *outside* the painted shape) or toggling on `LeftMouseDragged` global monitor.
- **Risk N3 — Full-screen video obstruction:** Users watching full-screen video dislike persistent notch overlays. Mitigate with auto-hide during full-screen when idle (waking only for urgent `Approval`/`Failed` or hover) plus the one-click Settings toggle.
- **Risk N4 — Multi-host background polling battery cost (Later / Phase 2b):** Keeping remote Noise/WS connections alive purely for the notch could drain MacBook battery on sleep/wake. Defer behind an opt-in setting and pause/backoff cleanly on `NSWorkspaceWillSleepNotification`.
- **Future ideas (not planned or scheduled):**
  - A tray-icon panel on Windows could later reuse the GPUI-free `M2.N2` notch state machine (`desktop/src/model/notch.rs`).
  - The **Android companion app** (`packages/mobile`, whose README currently notes file picking is desktop-only) could later reuse the exact `M1.U1`–`M1.U2` attachment upload RPCs (`attachments.uploadBegin`/`.uploadWrite`/`.uploadCommit` + `ChatSend.attachmentIds`) with zero daemon changes.

---

## 8. Milestone M3 (Mac-Local Bots) & Milestone M4 (Mac Worker Isolation)

All local-daemon, local-browser, media, speech, login-item, updater, public-release, and worker-isolation work from the original plan is preserved in full here and executes once the Mac remote client (M1) and native feel (M2) are live.

> **Owner decisions for M3 (2026-12-01):**
> - **Order:** M3 starts after `0.7.2`.
> - **Why M3:** the owner wants the Mac independent of the Windows PC, which is sometimes off.
> - **Ships in two steps:**
>   1. Mac-local agents first, **without** the agent browser (M3.1–M3.4 plus the setup choice below).
>   2. The browser (`M3.5`) right after.
> - **New task, `M3.0` — set up the Mac's own agents.** When the Mac's daemon first starts, the user chooses one of:
>   - **start fresh**, or
>   - **import agents from another Tjommie daemon** (for example, the paired Windows PC). The import covers agents and
>     their settings, routines and chat history. Accounts and saved logins are signed in again on the Mac and never
>     copied. A planning pass fills in the protocol and tasks before M3 begins.

### Milestone M3a: `daemon` Crate on macOS & Full Workspace CI

- **`M3.1` — Target-gate `daemon/Cargo.toml` + `daemon/src/spawn.rs` & Restore Unconditional `daemon` Dev-Dependencies**
  - **Files:**
    - `tjommie-rs/crates/daemon/Cargo.toml`
    - `tjommie-rs/crates/daemon/src/spawn.rs`
    - `tjommie-rs/crates/client/Cargo.toml` (move `daemon` back to unconditional `[dev-dependencies]`)
    - `tjommie-rs/crates/desktop-host/Cargo.toml` (move `daemon` back to unconditional `[dev-dependencies]`)
    - `tjommie-rs/crates/desktop/tests/pins.rs` (extend no-unguarded-Windows-dep check to `daemon/Cargo.toml`)
  - **Change:** Move `windows` in `daemon/Cargo.toml` (`dependencies` + `dev-dependencies`) under `[target.'cfg(windows)']`, add `libc = "0.2"` under `[target.'cfg(unix)'.dependencies]`, gate `CommandExt::creation_flags` in `daemon/src/spawn.rs` under `#[cfg(windows)]`, and re-enable `daemon` as a cross-platform dev-dependency in `client` and `desktop-host`.
  - **Test:** `cargo test -p daemon spawn --locked`, `cargo test -p desktop --test pins --locked`.

- **`M3.2` *(formerly `T1.3`)* — `daemon` POSIX paths, `fsid`, `attachments`, `account_quota`, `remote_identity`, `remote_host`**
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

- **`M3.3a` *(formerly `T1.4a`)* — `daemon` credentials, CLI discovery/tree-kill, providers, worktrees, import, & project checks**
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
  - **Test:** `cargo test -p daemon --test cli --test cli_worker --test worktrees --test providers_claude --test providers_codex_parse --test project_checks_host --locked` (and `cred_roundtrip`/`import` with macOS Keychain or mock seam).
  - **Acceptance:** CLI discovery, process-group tree kill, Claude session folder `0700`, worktrees, and credential namespacing pass on both `macos-latest` and `windows-latest`.

- **`M3.3b` *(formerly `T1.4b`)* — `daemon` `win/*` isolation gating, startup, folder protection, project review runtime, & CLI entry**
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

- **`M3.4` — Enable `"This Mac"` Local Daemon Mode, Full `cargo test --workspace` CI, & Android↔Mac Pairing Smoke**
  - **Files:**
    - `tjommie-rs/crates/desktop-host/src/daemon_process.rs` (`DAEMON_BIN = "tjommie-daemon"`, bundle lookup `Contents/Resources/daemon/tjommie-daemon` → `target/debug/tjommie-daemon`)
    - `tjommie-rs/crates/desktop/src/live.rs`, `ui/shell/sidebar.rs` (enable `"This Mac"` alongside paired Windows PCs; keep `"Pair with a PC"` first-class!)
    - `tjommie-rs/crates/desktop-host/tests/{e2e_restart,hosts,host_bridge,remote_dialer_race,remote_hosts_lan,vault_host}.rs` & `client/tests/*.rs` (re-enable on macOS!)
    - `.github/workflows/ci.yml` (upgrade `rust-macos-client` → full `rust-macos` running `cargo clippy --workspace`, `cargo test --workspace --locked --no-fail-fast`, and `cargo test -p daemon --features provider-fixtures --locked --no-fail-fast`)
    - `CHANGELOG.md`
  - **Acceptance:** Full `cargo test --workspace --locked` passes on `macos-latest`; Mac can run local `claude`/`codex` turns, stop turns cleanly (`killpg`), switch seamlessly between `"This Mac"` and the paired Windows PC, and pair with the existing Android companion app over LAN (`47201`) and relay.

### Milestone M3b: Local Mac Bot Capabilities & Signed Public Release

- **`M3.5` — Embedded Browser on Mac (Approved: Decision 1d, after Spike `S4`):**
  - Extract `CdpTransport` trait in `desktop-host/src/browser/cdp.rs` (`WebView2Transport` on Windows; `WebSocketCdpTransport` using `tokio-tungstenite` on macOS).
  - Add `browser/chromium.rs` discovering `/Applications/Google Chrome.app` (or downloading pinned Chrome for Testing on demand) and spawning per-bot instances with `--remote-debugging-port=0 --user-data-dir=<bot_profile_dir>` (compliant with Chrome 136+).
  - Wire `desktop/src/ui/browser/local.rs` on macOS to reuse `remote.rs`'s screencast frame renderer + keyboard/mouse input forwarding, plus a "Pop out to Chrome" button for interactive logins/passkeys.

- **`M3.6` — Media Viewer (`desktop-host/src/media.rs`, `desktop/src/ui/files/media.rs` — Approved: `WKWebView` / `AVPlayerView`):**
  - Implement lightweight `WKWebView` (with `WKURLSchemeHandler` backed by `RangeSource` for HTTP `206 Partial Content` range streaming) or `AVPlayerView` attached to GPUI's `NSWindow`, independent of Chromium.

- **`M3.7` — Local Speech Runtime (`whisper.cpp` Metal + CoreAudio — Approved: Metal enabled):**
  - Add `packages/desktop/scripts/build-speech-runtime-macos.sh` building pinned `whisper.cpp` commit `d1be6fde11ac6e0407606b4e42fe72d34add8037` statically with `-DGGML_METAL=ON -DGGML_METAL_EMBED_LIBRARY=ON -DCMAKE_OSX_DEPLOYMENT_TARGET=15.0` (and `MACOSX_DEPLOYMENT_TARGET=15.0`).
  - Update `packages/desktop/scripts/check-speech-resources.ts` to validate `platform: "darwin"` + `arch: "arm64"`.
  - Implement `desktop-host/src/speech/permission.rs` using `AVCaptureDevice::authorizationStatusForMediaType(AVMediaTypeAudio)` + `requestAccessForMediaType`, and add `NSMicrophoneUsageDescription` to `Info.plist`.
  - Verify `cpal` 0.18.2 CoreAudio capture & 16 kHz resampling on real Mac hardware.

- **`M3.8` — macOS Login Item (`SMAppService`) & Custom Auto-Updater (`latest-mac.yml`):**
  - **Login item (`desktop-host/src/shell/login_item.rs`):** `SMAppService::mainAppService()` (via `objc2-service-management`, natively supported on macOS 15+), honoring `Identity::login_item` (`true` only in production).
  - **Auto-updater (`desktop-host/src/updater/`):** Production macOS builds point `PRODUCTION_FEED` at `https://github.com/tsnyders/tjommie/releases/latest/download/latest-mac.yml`; extend `updater/feed.rs` to accept `.zip` (for atomic in-place `.app` swap without mounting a DMG) or `.dmg`; verify SHA-512, `Info.plist` `CFBundleIdentifier == identity.app_id` (`dev.tjommie.app`), and (when Developer ID signing is enabled later) `codesign --verify` Team ID match; launch detached helper waiting for PID exit, swapping `/Applications/Tjommie.app`, and running `open -a /Applications/Tjommie.app --args --updated`.

- **`M3.9` — Full Mac-Local `.app`/`.dmg` + Auto-Updater Payload in `release.yml` (See §10 Stage 3):**
  - Extend the existing `0.7.0` `installer/macos/` + `release.yml` `macos` job to bundle `tjommie-daemon`, `whisper-cli` + licenses, `third-party-notices.txt` (after Spike `S5` `cargo-about` license audit), plus `Tjommie-<version>-arm64.zip` and `latest-mac.yml` for Mac auto-update (`M3.8`).
  - Remains ad-hoc signed until/unless the Apple Developer Program is enrolled later (at which point inside-out Developer ID `codesign --force --options runtime --timestamp`, `notarytool`, `stapler`, and Hardened Runtime PDFium validation §9 Risk R2 slot directly into this job).

---

### Milestone M4: Mac Worker Isolation (Formerly Phase 3 — Approved: Decision 2b)

- **Mac v1 posture (M3):**
  - Keep `daemon/src/win/*` Windows-only.
  - Surface a dedicated, non-alarmist status row in Settings & Diagnostics: *"Worker isolation: Not available on macOS yet (agents run under your macOS user account)."*
  - Keep Login Vault and Project Review fail-closed with honest macOS-specific messages until M4 ships.
- **Full macOS Isolation Port (M4):**
  - **Accounts:** Elevated one-time setup (`tjommie-daemon --provision-worker` or `SMAppService` privileged helper) creates two hidden local non-admin users (`_tjommie_worker`, `_tjommie_review` via `dscl`, unique UIDs, `IsHidden 1`, `/usr/bin/false` shell, dedicated homes with `0o700`).
  - **Filesystem ACLs:** `chmod +a` (APFS NFSv4 ACLs) granting per-job scoped read/write only to the target bot home / project folder; explicitly denying owner home, daemon binary dir, and sibling bot folders.
  - **Process launching & termination:** Privileged `launchd` helper daemon (registered via `SMAppService::daemon`, authenticated over owner-only Unix socket with peer UID verification via `LOCAL_PEERCRED`) spawns worker processes suspended/guarded under the target UID inside a fresh process group (`setsid`), wrapped in a strict Seatbelt (`sandbox-exec`) deny-default profile, passing the launch frame on stdin only. Termination sends `SIGKILL` to the process group and verifies zero remaining PIDs for that job (`proc_listpids`), preserving `Preparation` serialization and permanent poisoning (`BoundaryError::Termination`) if termination cannot be proven.
  - **Acceptance & Policy Observer:** Port the two-round cross-denial acceptance probe (`win/acceptance.rs`) and macOS Claude Code managed-policy observer (`/Library/Application Support/ClaudeCode/managed-settings.json` + MDM profiles) to write verified acceptance receipts before enabling isolated mode, unlocking Login Vault and Project Review with full security parity.

---

## 9. Risks, Unknowns, and Spikes Worth Running First

Spikes are ordered by which milestone they unblock: **M1 runs `S1` (done), `S2`, `S3` first**; **M2 runs `S6` and `S7` (macOS-only)**; **M3 runs `S4`, `S5`**.

| ID | Milestone | Risk / Unknown | Impact | Spike / Mitigation |
|---|---|---|---|---|
| **S1** | **M1 *(Done on `mac/m1`)*** | **Does `gpui-pre =0.3.12` + `gpui-kit` (`39ab849a`) compile on GitHub Actions `macos-latest` with `MACOSX_DEPLOYMENT_TARGET=15.0`?** **Finding:** GPUI's macOS half requires **Rust `1.98.1`** (bumped from `1.97.1` on `mac/m1`). | **Resolved** | `tjommie-rs/rust-toolchain.toml` updated to `1.98.1` on `mac/m1`. |
| **S2** | **M1** | **`bblanchon/pdfium-binaries` `chromium/8125` macOS assets & `pdfium-render 0.9.5` binding compatibility.** Exact SHA-256 digests for `pdfium-mac-arm64.tgz` → `lib/libpdfium.dylib` and runtime binding on arm64 must be verified directly. | **Medium** (blocks `M1.5`) | Download `pdfium-mac-arm64.tgz` on `macos-latest`, record archive + `lib/libpdfium.dylib` SHA-256, and run `desktop-host`'s `pdf::range_reads_only` test. |
| **S3** | **M1** | **macOS Keychain behavior on headless GitHub Actions `macos-latest` runners & main-thread UI prompts.** Headless CI keychains can hang waiting for GUI prompts (`errSecInteractionNotAllowed` / `-25308`), and interactive Keychain dialogs on the GPUI main thread would freeze the UI. | **Medium** (CI & UX) | In CI, use `kSecUseAuthenticationUIFail` + ephemeral keychain (`security create-keychain`). In the app, allow user interaction, **refuse every Keychain call on the GPUI main thread**, and show `"Waiting for Keychain permission…"`. |
| **S7** | **M2 (Track K)** | **GPUI macOS Whole-Window Backdrop Spike (`TK.0`).** Verify `gpui-pre =0.3.12` exposes `WindowBackgroundAppearance::{Blurred, Transparent, Opaque}` and dynamic `window.set_background_appearance(...)` cleanly on macOS without bumping GPUI. *(Windows stays Aegis-only — no Mica spike needed.)* | **High** (blocks macOS Kiln `TK.2`) | Run on the owner's MacBook before coding `TK.2`. |
| **S6** | **M2** | **GPUI Notch Window Spike (`M2.N0`, §7.5).** Verify whether `gpui-pre 0.3.12` `WindowKind::PopUp` uses `NSPanel` or `NSWindow`, and prove `NSMainMenuWindowLevel + 3`, `FullScreenAuxiliary`, `NSWindowSharingNone`, click-through outside the shape, Finder drag-drop wake, and Quick Reply key focus without activating the main window. | **High** (blocks Notch build) | Run on the owner's MacBook right after M1 lands (before `M2.N3`–`M2.N5`). |
| **S4** | **M3** | **Browser backend spike (Decision 1d).** Measure frame rate, latency, and focus/keyboard handling of Chrome-for-Testing CDP screencast inside GPUI vs pop-out window. | **High** (M3 browser scope) | 2-day spike before `M3.5`: spawn Chrome with `--remote-debugging-port=0 --user-data-dir=<tmp>`, connect `tokio-tungstenite`, run `Accessibility.getFullAXTree` + `Page.startScreencast` into a GPUI panel. |
| **S5** | **M3** | **`installer/about.toml` license audit of macOS-only transitive crates & `cargo-about` 0.9.3 on macOS.** `cargo-about` fails public release builds if any macOS transitive crate carries an unlisted license, and `aarch64-apple-darwin` prebuilt availability must be verified. | **Medium** (0.7.0 / M3 release gate) | Run `cargo-about generate --config installer/about.toml` targeting `aarch64-apple-darwin` before `0.7.0` / `M3.9` and review any newly surfaced licenses early. |
| **R1** | **M1→M2** | **Keyboard shortcuts (`Cmd` vs `Ctrl`) & macOS `Agent` menu parity (`desktop/src/keymap.rs`).** Today `keymap.rs` hardcodes `ctrl-enter` (`Approve`), `ctrl-b` (`TogglePanel`), and has no `Deny`, `AlwaysAllow`, or `OpenSettings` actions; the approved macOS `Agent` menu requires `Approve ⌘↩`, `Deny ⌘⌫`, `Always Allow ⌥⌘↩`, `Settings ⌘,`, and `Show Browser ⇧⌘B` (vs Windows `Ctrl+B`). | **Medium** (UX / parity) | Land basic `Cmd` edit/quit keys in `M1.6`, and wire full platform-gated macOS menu actions in `M2.M3` without breaking Windows `ctrl-*` bindings. |
| **R2** | **M1 (`0.7.0`) / M3** | **`codesign` mutates `libpdfium.dylib` bytes.** Hashing raw file bytes against upstream `PDFIUM_SHA256` breaks if `codesign --deep` re-signs `libpdfium.dylib` in-place (both for ad-hoc signing in `0.7.0` and Developer ID Hardened Runtime later). | **High** (crash on first PDF open!) | In `0.7.0` ad-hoc packaging, verify `PDFIUM_SHA256` before bundling and avoid re-signing `libpdfium.dylib` (sign `Tjommie.app` without mutating `libpdfium.dylib`, or hash pre-signature Mach-O segments). When Developer ID Hardened Runtime is enabled later, validate `libpdfium.dylib` via Team-ID `SecStaticCodeCheckValidity` or pre-signature Mach-O segment hashing. |
| **R3** | **M1+** | **Disk/runner time on `macos-latest`.** Cold GPUI builds on macOS take ~15–25 min and consume several GB (`Cargo.toml` already uses `debug = "line-tables-only"` for workspace crates and `debug = false` for deps). Consider pinned `Swatinem/rust-cache` if CI times grow. | **Low–Medium** | Track cold build time in `rust-macos-client` CI. |
| **R4** | **M2 (Track K)** | **Theme pipeline lockstep (`scripts/aegis-theme.ts --check` in CI + `tests/theme_keys.rs` + `#[serde(deny_unknown_fields)]`).** Direct hand-edits to `tjommie-rs/design/themes/aegis.json` fail `node scripts/aegis-theme.ts --check`, and `tests/theme_keys.rs` enforces identical leaf keys across all theme JSONs while `theme.rs` rejects unknown fields. | **Medium** (CI breakage) | Route both `mac-type-scale.json` (`M2.M1`) and `kiln-tokens.json` (`TK.1`) through `scripts/aegis-theme.ts` and update `theme.rs` + `theme_keys.rs` in the same PR. |
| **R5** | **0.7.0+** | **Ad-hoc signing Gatekeeper & Keychain prompts across updates.** With no Apple Developer Program for now (owner, 2026-11-30), every ad-hoc signed `.dmg` gets a new `cdhash`: users click **System Settings → Privacy & Security → Open Anyway** once per version, and macOS Keychain prompts *"Always Allow"* after each update. | **Medium** (accepted UX trade-off) | Document clearly in release notes; keep Keychain off the GPUI main thread with `"Waiting for Keychain permission…"` so prompts never hang. Eliminated automatically if/when Developer ID signing is added later. |

---

## 10. Release & Artifact Integration Plan

### Stage 1 (`v0.6.1`, Shipped 2026-11-30): Windows Daemon Upload Path

- **Done:** Tag `v0.6.1` on commit `1f106cb` (PR #44, #45) shipped the attachment upload protocol and Windows daemon endpoint (`M1.U1` + `M1.U2`) only, so the owner's Windows PC is already ready for Mac remote file attachments.

### Stage 2 (`0.7.0`, Released 2026-11-30 — Ad-Hoc Signed Mac Remote Client `.dmg`)

Per owner decision (2026-11-30), the **Mac app ships publicly in `0.7.0`** as a production `"Tjommie"` ad-hoc signed **`Tjommie-<version>-arm64.dmg`** built by a new `macos` job in `.github/workflows/release.yml` and attached to the GitHub release (**no Apple Developer Program for now**, and **no Mac auto-update / `latest-mac.yml` until M3**).

Today `.github/workflows/release.yml` builds on `v*` tags (and dry-runs on `release-dryrun-*` / `workflow_dispatch`) and publishes **4 assets**:
1. `Tjommie-Setup-<version>.exe` (Windows NSIS installer)
2. `latest.yml` (Windows updater feed — kept untouched so Windows R1 & Rust updaters never see macOS files!)
3. `Tjommie-Android-<version>.apk` (Android companion)
4. `Tjommie-<version>-symbols.zip` (Windows PDBs)

In **`0.7.0` (M1 public release)**, the same `v<version>` tag adds **2 macOS assets** (6 total):
5. `Tjommie-<version>-arm64.dmg` — production `"Tjommie"` (`dev.tjommie.app`), ad-hoc signed drag-to-Applications disk image (`MACOSX_DEPLOYMENT_TARGET=15.0`, `LSMinimumSystemVersion = 15.0`, bundling `Contents/Frameworks/libpdfium.dylib`; users open once via *System Settings → Privacy & Security → Open Anyway* and click *"Always Allow"* on Keychain after updates)
6. `Tjommie-<version>-macos-symbols.zip` — `dSYM` bundle for `tjommie-desktop` (never inside `.app` or `.dmg`)

*(Note: `rust-dev.yml`'s `dev-macos` job can still emit dev-identity `Tjommie.app` artifacts between releases for fast testing on `mac/m1`.)*

### Stage 3 (Milestone M3 — Mac-Local Bots & Mac Auto-Updater)

When Milestone M3 lands Mac-local bots and the custom Rust Mac auto-updater (`M3.8`–`M3.9`), the `macos` job in `.github/workflows/release.yml` expands to bundle `tjommie-daemon` and Metal `whisper-cli` inside `Tjommie.app`, pack `tjommie-daemon` `dSYM`s into `Tjommie-<version>-macos-symbols.zip`, and publish **2 additional macOS updater assets** (8 total):
7. `Tjommie-<version>-arm64.zip` — updater payload (ditto-compressed `.app` bundle for atomic in-place auto-update without DMG mounting)
8. `latest-mac.yml` — macOS updater feed in the same strict `electron-builder` YAML format (`version`, `files`, `path`, `sha512`, `size`, `releaseDate`) pointing only to the macOS update archive, completely isolated from Windows' `latest.yml`

*(If Intel macOS is added later under Decision 4, either ship universal `Tjommie-<version>-universal.dmg` or add `-x64.dmg` + multi-arch entries. If the Apple Developer Program is enrolled later, swap ad-hoc signing in `release.yml` to Developer ID `codesign --force --options runtime --timestamp` + `xcrun notarytool submit --wait` + `xcrun stapler staple`, following Android's dry-run discipline so unreleased signed binaries are never uploaded on a public repo.)*

### Exact Changes Required Across Release Tooling & Guard Tests

1. **`.github/workflows/release.yml` (`0.7.0` Stage 2, expanded in M3 Stage 3):**
   - Add a `macos` job (`needs: verify`, `runs-on: macos-latest`, `timeout-minutes: 120`, `env: { DRY_RUN, VERSION, MACOSX_DEPLOYMENT_TARGET: '15.0' }`), positioned between `windows` and `android` (or after `android`, before `release`). Note: `macos-latest` already runs macOS 15 today; if GitHub advances `macos-latest` to macOS 16+ during this work, pin `runs-on: macos-15` (or add a pinned `macos-15` test job) so minimum-OS coverage stays intact alongside `MACOSX_DEPLOYMENT_TARGET=15.0`.
   - **`0.7.0` Stage 2 steps (no Apple Developer secrets, no `latest-mac.yml`, no daemon/whisper yet):**
     - Verify `installer/macos/` files exist; `npm ci`; `npm run typecheck`; `rustup toolchain install` (`1.98.1`); `cargo build --release --locked -p desktop` (`TJOMMIE_IDENTITY: production`, `MACOSX_DEPLOYMENT_TARGET: '15.0'`); verify production binary has no `tjommie-ui-` test driver, no `provider-fixtures` marker, and no Mac update feed yet; run `node scripts/check-release-version.ts`; fetch pinned macOS `libpdfium.dylib` + check SHA-256 against `installer/tool-hashes.json`; generate `third-party-notices.txt` via `cargo-about` + `scripts/make-third-party-notices.ts`; assemble `Tjommie.app` (`CFBundleIdentifier = dev.tjommie.app`, `LSMinimumSystemVersion = 15.0`, preserving `libpdfium.dylib` hash per §9 Risk R2); ad-hoc sign (`codesign --force --sign -`); create compressed `Tjommie-<version>-arm64.dmg` via `hdiutil create`; pack `tjommie-desktop` `dSYM` into `Tjommie-<version>-macos-symbols.zip`; write `macos-release-manifest.json`.
     - On a dry run (`dry_run == 'true'`), upload `release-dryrun-macos-manifest`; on a real `v*` tag (`dry_run == 'false'`), upload `macos-assets` containing `Tjommie-<version>-arm64.dmg` and `Tjommie-<version>-macos-symbols.zip`.
   - **M3 Stage 3 additions:** Build pinned macOS speech runtime (`build-speech-runtime-macos.sh`, `MACOSX_DEPLOYMENT_TARGET=15.0`), build `-p daemon -p desktop`, bundle `tjommie-daemon` + `whisper-cli`, verify `latest-mac.yml` update feed, produce `Tjommie-<version>-arm64.zip` + `latest-mac.yml`, and (if Developer ID signing is enrolled later) import `.p12`/`.p8` into an ephemeral keychain, sign inside-out, notarise/staple, and clean up keys in `if: always()`.
   - **`release` job:**
     - `needs: [verify, windows, macos, android]`
     - Download `macos-assets` into `release-assets/`
     - Pass the macOS assets (`Tjommie-<version>-arm64.dmg`, `Tjommie-<version>-macos-symbols.zip` in `0.7.0`; plus `.zip` & `latest-mac.yml` in M3) to `gh release create "$tag" ...`

2. **`scripts/make-latest-yml.ts` (M3 Stage 3 only — not needed for `0.7.0`):**
   - Add `--platform macos` (or a sibling `scripts/make-latest-mac-yml.ts`) accepting `Tjommie-<version>-arm64.zip` / `.dmg` and emitting `latest-mac.yml` while keeping Windows `latest.yml` byte-identical to `scripts/fixtures/latest-v0.5.1.yml`.

3. **Release manifest (`installer/macos/write-release-manifest.mjs`):**
   - Emit `macos-release-manifest.json` with the same `schema: 1` contract (`dryRun`, `published: false`, `version`, `commit`, `runner`, `build: { identity, profile, locked, rustc, xcode }`, `dmg`, `binaries: { desktop }` [plus `daemon`, `zip`, `latestMacYml` in M3], `signing: { mode: "ad-hoc" }`, `checks`).

4. **Repository guard tests (must update in the same PR as `release.yml` in `0.7.0`, then extend in M3):**
   - `scripts/release-workflow.test.ts`:
     - L269: `jobNames` → `["verify", "windows", "macos", "android", "release"]`
     - L285: `needsOf(release).sort()` → `["android", "macos", "verify", "windows"]`
     - L415–418: expected `gh release create` asset list & count (`0.7.0`: 6 assets including `.dmg` + macOS symbols; M3: 8 assets adding `.zip` + `latest-mac.yml`)
     - L425: expected `download-artifact` names → include `"macos-assets"`
     - L449–471: `macos` job uses **no secrets** in `0.7.0` (ad-hoc signed); if Developer ID signing is added later, add explicit `macosSecrets` allowlist (`APPLE_CERT_BASE64`, `APPLE_CERT_PASSWORD`, `APPLE_API_KEY_BASE64`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID`).
   - `scripts/release-assets.test.ts`:
     - L134–141: update published asset list; assert Windows `latest.yml` never lists `.dmg`/`.zip`/macOS symbols (and in M3, assert `latest-mac.yml` never lists `.exe`/`.apk`/symbols).
   - `scripts/tool-hashes.test.ts` & `scripts/third-party-notices.test.ts`:
     - Cover `pdfium-mac-arm64` in `installer/tool-hashes.json` and `aarch64-apple-darwin` in `installer/about.toml`.
   - `tools/bump-version.ps1`:
     - No changes needed if `Info.plist` (`CFBundleShortVersionString` / `CFBundleVersion`) is generated at build time from `package.json` (just as `daemon/build.rs` reads `package.json` today).

---

## 11. External References

- **GPUI / Zed macOS build & Metal toolchain requirements:** [Zed macOS Development Docs](https://zed.dev/docs/development/macos), [`gpui-pre` on crates.io](https://crates.io/crates/gpui-pre), [`longbridge/gpui-kit`](https://github.com/longbridge/gpui-kit).
- **PDFium macOS binaries (`chromium/8125`):** [`bblanchon/pdfium-binaries`](https://github.com/bblanchon/pdfium-binaries) (`pdfium-mac-arm64.tgz`, `pdfium-mac-x64.tgz`, `pdfium-mac-univ.tgz` → `lib/libpdfium.dylib`), [`pdfium-render` crate](https://crates.io/crates/pdfium-render).
- **CEF & CDP in Rust on macOS:** [`longbridge/wef`](https://github.com/longbridge/wef), [Chrome 136+ remote debugging `--user-data-dir` security change](https://developer.chrome.com/blog/remote-debugging-port).
- **macOS Keychain & Code Signing / Gatekeeper:** [`security-framework` crate](https://crates.io/crates/security-framework), [Apple Developer — Notarizing macOS software before distribution](https://developer.apple.com/documentation/security/notarizing_macos_software_before_distribution), [Apple Support — Safely open apps on your Mac (macOS Sequoia 15+)](https://support.apple.com/en-us/102445).
- **macOS Shell, Window, & Notch APIs:** [`objc2` / `objc2-app-kit` / `objc2-service-management`](https://docs.rs/objc2), [Apple `SMAppService` documentation](https://developer.apple.com/documentation/servicemanagement/smappservice), [Apple `UNUserNotificationCenter`](https://developer.apple.com/documentation/usernotifications/unusernotificationcenter), [Apple `NSWindow.SharingType.none`](https://developer.apple.com/documentation/appkit/nswindow/sharingtype/none), [Apple `NSPanel`](https://developer.apple.com/documentation/appkit/nspanel), [Apple `NSWindow.CollectionBehavior`](https://developer.apple.com/documentation/appkit/nswindow/collectionbehavior), [Apple `NSScreen.safeAreaInsets` & `auxiliaryTopLeftArea`](https://developer.apple.com/documentation/appkit/nsscreen/safeareainsets).
- **GitHub Actions macOS runners & `cargo-about`:** [GitHub Actions runner images (`macos-15` / `macos-15-intel`)](https://github.com/actions/runner-images), [`EmbarkStudios/cargo-about`](https://github.com/EmbarkStudios/cargo-about).
