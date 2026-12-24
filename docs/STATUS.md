# Tjommie status

Last updated: 2026-12-12. Update this file in the same PR as any change that makes it wrong.

## What ships today

- **Windows:** the Rust desktop app (GPUI) and the Rust daemon. Current release: 0.7.2.
- **Mac:** a dev build only, ad-hoc signed. No public Mac release yet.
- **Android:** the companion app, kept. It pairs with a desktop and can send and approve.
- **Old Electron app (`packages/desktop`):** no longer shipped. It is to be removed. Some CI, scripts and Rust cross-checks still use it, so the removal needs its own plan.

## Current milestone: Mac M3

M3a is done (A1-A8). The Mac checks B5 1-17 pass on a real Mac. Windows ci.yml is green on `dev`.

Done since M3a: spikes SP2 and SP3, and S2 lane L1 (the Mac starts its own daemon; PR #60, Mac CI green, checked on a real Mac).

Next steps:

1. CI-5: put the daemon inside the .app.
2. L2.
3. 0.8.0: Mac-local agents, "start fresh" only. Agents run under the user's own account, so they default to "ask me first". Phones pair with the Mac (L4) in 0.8.0.
4. 0.8.1: import, folder import first. Imported agents land at the strictest autonomy.

Findings of 2026-12-12 (owner's Mac):

- SP2: a rebuilt daemon reading a Keychain item the previous build made triggers a macOS password prompt. Signing both builds with the same self-signed certificate did not avoid it. Only an Apple Team ID (Developer ID) would. So every Mac update prompts once per Keychain item.
- How to handle that prompt (keep the Keychain with one item, or use a private file) is on hold by the owner.
- SP3: a phone paired over the LAN with a Mac running its own daemon, with no Local Network, firewall or Keychain dialogs.

Decisions of 2026-12-12:

- No Apple Developer ID for now. The Mac app stays ad-hoc signed.
- The Mac auto-updater (S3) stays on hold, because of the SP2 prompt.
- Import straight from a PC only if Windows users ask for it.
- Android: one real-phone pair, send and approve check on a dev APK before any release that changes the protocol.
- Postponed: agent browser (S4), media and speech (S5), Liquid Glass.
- Mac work runs at most 3-4 agents at once. Large files are split only in separate commits that change no behaviour.

## Where the plans are

Files in `docs/superpowers/plans/`. Current first.

- `2026-12-09-mac-m3.md`: the M3 plan (Mac-local agents, import, browser, updater). Its §9 has the owner's answers. Current.
- `2026-12-08-mac-m3a-and-menus.md`: M3a (the daemon on macOS) and the Mac menus. Done.
- `2026-12-09-mac-m3a-handover.md`: handover notes for M3a.
- `2026-11-13-tjommie-rs-phase3-gpui-desktop.md`: the GPUI desktop UI. Shipped.
- `2026-11-09-tjommie-rs-phase2-gpui-spike.md`: the GPUI spike. Done.
- `2026-11-09-tjommie-rs-phase1-daemon.md`: the Rust daemon replaces the Node daemon. Shipped.
- `2026-11-03-phase4-workspace-and-computer.md`: files, developer teams, settings, dictation, computer. Historical.
- `2026-10-27-done-and-failed-notifications.md`: done and failed notifications. Historical.
- `2026-10-25-team-rooms.md`: multiple team rooms. Historical.
- `2026-10-25-phase3-remote-access.md`: remote access, relay and push. Historical.
- `2026-10-25-phase3-delivery-verification.md`: Phase 3 test delivery. Historical.
- `2026-10-22-*.md` (android-companion, android-delivery-verification, browser-usability, codex-startup-crash-fix, mobile-appearance-delivery, native-browser, phase1-gaps-and-embedded-browser, phase2-accounts-and-phone-ui, ui-bughunt-mobile-motion): the October TypeScript-era work. Historical.
- `2026-10-21-phase1-completion.md`: Phase 1 completion. Historical.
- `2026-09-25` and `2026-09-27` `tjommie-phase1*.md` (1a to 1e): the first Phase 1 plans. Historical.

The macOS port plan (`2026-11-29-macos-port.md`) is only on branch `docs/macos-port-plan-and-design`. It is not on `dev`.

## How work merges

- `dev` is protected. Changes go in by pull request only.
- Required checks: `check`, `rust` and `rust-macos-client` (ci.yml, Windows and macOS). They must pass.
- The owner says "merge" to merge a PR and "release" to start a release. Agents do neither on their own.
- Every user-visible change adds a line under `## Unreleased` in `CHANGELOG.md`.
- Releases are built by GitHub Actions only, which has Codemagic build the Mac app.
