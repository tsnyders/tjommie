# Working in Tjommie

- Never use `any` as a TypeScript type.
- Every user-visible change adds a plain-English line under `## Unreleased` in `CHANGELOG.md`, in the same change.
- Releases: no release branches. On `dev`, bump versions, add `<version>` → next versionCode in `packages/mobile/scripts/apply-native.mjs`, rename `## Unreleased` to `## <version> — <date>`, add a fresh empty `## Unreleased`. Merge `dev` into `main` by pull request, then push tag `v<version>` on `main`: only the tag builds and publishes, a push to `main` alone builds nothing.
- Dev builds: every push to `dev` builds Mac, Windows and Android test apps (`dev-drive-builds.yml`), labels the commit with a SemVer tag (`0.7.3`, then `0.7.3-dev.2` ...) and copies the builds to Google Drive at `gdrive:tjommie/<label>/`. A dev build that passes testing is what gets merged to `main` and released.
- Builds and releases run on GitHub Actions only, which has Codemagic build the Mac app (`codemagic.yaml`); don't package locally for release.
- The daemon is Rust, in `tjommie-rs`. Build it with `cargo build -p daemon --bin tjommie-daemon` inside `tjommie-rs`; a run from source (`npm run desktop`) starts `tjommie-rs\target\debug\tjommie-daemon.exe`, or the exe named by `TJOMMIE_DAEMON_EXE`. It keeps its data in `%LOCALAPPDATA%\Tjommie-rs` and uses ports 47200/47201, so it never touches an installed Tjommie.
- Tests: `cargo test --workspace` inside `tjommie-rs` for the daemon (run cargo from that folder so its pinned toolchain applies); `npm test` (vitest) for the TypeScript packages.
- The TypeScript daemon and the pre-Rust structure live on the `legacy` branch, for reference.
