//! The GPUI pins (plan §"Pins and upgrades"): `gpui-pre` and `gpui-kit` move only together, in one reviewed PR.

const LOCK: &str = include_str!("../../../Cargo.lock");

/// The trimmed lines of every `[[package]]` block in Cargo.lock named `name`.
fn packages(name: &str) -> Vec<Vec<&'static str>> {
    let name_line = format!("name = \"{name}\"");
    LOCK.split("[[package]]")
        .map(|block| block.lines().map(str::trim).collect::<Vec<_>>())
        .filter(|lines| lines.contains(&name_line.as_str()))
        .collect()
}

#[test]
fn gpui_pre_is_pinned() {
    let found = packages("gpui-pre");
    assert_eq!(
        found.len(),
        1,
        "exactly one gpui-pre in Cargo.lock: {found:?}"
    );
    assert!(found[0].contains(&"version = \"0.3.12\""), "{:?}", found[0]);
}

#[test]
fn gpui_kit_is_pinned() {
    let found = packages("gpui-kit");
    assert_eq!(
        found.len(),
        1,
        "exactly one gpui-kit in Cargo.lock: {found:?}"
    );
    let source = found[0].iter().find(|line| line.starts_with("source = "));
    assert!(
        source.is_some_and(|line| line.contains("rev=39ab849a")),
        "{:?}",
        found[0]
    );
}

/// The test driver's pipe is in the app only when built with `test-driver` (Phase 3 plan T0.5): the binary this test
/// run built has the pipe name exactly when the feature is on. CI also checks the release build (rust-dev.yml).
#[test]
fn test_driver_only_with_its_feature() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_tjommie-desktop")).unwrap();
    let needle = b"tjommie-ui-";
    let has_pipe = exe.windows(needle.len()).any(|bytes| bytes == needle);
    assert_eq!(has_pipe, cfg!(feature = "test-driver"));
}

/// The test driver's answer to a path prompt (`AnswerPathPrompt`, M5 review M8) stands in for the system's picker only
/// in a test-driver build: its tag is in the binary exactly when the feature is on. CI checks the release build too.
#[test]
fn path_prompt_answers_only_with_the_test_driver() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_tjommie-desktop")).unwrap();
    let needle = b"tjommie-test-path-answer";
    let has_hook = exe.windows(needle.len()).any(|bytes| bytes == needle);
    assert_eq!(has_hook, cfg!(feature = "test-driver"));
}

/// The motion checks' switches are in the app only with the test driver (M7 review m6): a production binary has no
/// `--trace` to write a file wherever it is told, nor `--force-reduced` to override Windows' motion setting.
#[test]
fn motion_switches_only_with_the_test_driver() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_tjommie-desktop")).unwrap();
    for needle in [&b"--trace"[..], &b"--force-reduced"[..]] {
        let has = exe.windows(needle.len()).any(|bytes| bytes == needle);
        assert_eq!(
            has,
            cfg!(feature = "test-driver"),
            "{}",
            String::from_utf8_lossy(needle)
        );
    }
}

/// The Mac client's crates (macOS plan M1.1) keep Windows-only crates behind `cfg(windows)`, so a Mac build never pulls
/// them in. The daemon builds on a Mac too, so its manifest is pinned as well.
const CLIENT_MANIFESTS: [(&str, &str); 7] = [
    ("protocol", include_str!("../../protocol/Cargo.toml")),
    ("transport", include_str!("../../transport/Cargo.toml")),
    ("client", include_str!("../../client/Cargo.toml")),
    ("credman", include_str!("../../credman/Cargo.toml")),
    ("daemon", include_str!("../../daemon/Cargo.toml")),
    (
        "desktop-host",
        include_str!("../../desktop-host/Cargo.toml"),
    ),
    ("desktop", include_str!("../Cargo.toml")),
];
const WINDOWS_ONLY: [&str; 2] = ["windows", "webview2-com"];
const DEPENDENCY_TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

/// `cfg(windows)` however it is spaced (TOML's quotes are gone once it is parsed).
fn is_windows_cfg(target: &str) -> bool {
    target
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .eq("cfg(windows)".chars())
}

/// Every Windows-only crate a Cargo.toml declares outside `cfg(windows)`, by key or by `package`, in any of TOML's
/// spellings (inline and dotted tables, quoted keys, `[dependencies.windows]`): its dotted path, e.g.
/// `target.cfg(unix).dependencies.windows`.
fn unguarded(manifest: &str) -> Result<Vec<String>, toml::de::Error> {
    let manifest: toml::Table = toml::from_str(manifest)?;
    let mut found = Vec::new();
    let mut scan = |place: &str, tables: &toml::Table| {
        for kind in DEPENDENCY_TABLES {
            let Some(dependencies) = tables.get(kind).and_then(toml::Value::as_table) else {
                continue;
            };
            for (key, spec) in dependencies {
                let package = spec.get("package").and_then(toml::Value::as_str);
                if WINDOWS_ONLY.contains(&key.as_str())
                    || package.is_some_and(|name| WINDOWS_ONLY.contains(&name))
                {
                    found.push(format!("{place}{kind}.{key}"));
                }
            }
        }
    };
    scan("", &manifest);
    let targets = manifest.get("target").and_then(toml::Value::as_table);
    for (cfg, tables) in targets.into_iter().flatten() {
        if let Some(tables) = tables.as_table().filter(|_| !is_windows_cfg(cfg)) {
            scan(&format!("target.{cfg}."), tables);
        }
    }
    Ok(found)
}

#[test]
fn windows_only_crates_stay_behind_cfg_windows() {
    for (name, manifest) in CLIENT_MANIFESTS {
        assert_eq!(
            unguarded(manifest).unwrap(),
            Vec::<String>::new(),
            "{name}/Cargo.toml: move these under [target.'cfg(windows)'.dependencies] or .dev-dependencies"
        );
    }
}

/// The check has teeth: each spelling of an unguarded declaration is caught once, and guarded ones are not.
#[test]
fn the_windows_only_check_catches_each_form() {
    let unguarded_forms = [
        "[dependencies]\nwindows = \"0.62.2\"",
        "[dev-dependencies]\nwebview2-com.workspace = true",
        "[build-dependencies]\nwindows = { version = \"0.62.2\" }",
        "[dependencies.windows]\nversion = \"0.62.2\"",
        "[ dependencies.windows ] # for now\nversion = \"0.62.2\"",
        "[dependencies.\"windows\"]\nversion = \"0.62.2\"",
        "[dependencies]\n\"windows\" = \"0.62.2\"",
        "[dependencies]\nwindows\t= \"0.62.2\"",
        "[dependencies]\nwin = { package = \"windows\", version = \"0.62.2\" }",
        "[dependencies.win]\npackage = \"windows\"\nversion = \"0.62.2\"",
        "dependencies = { windows = \"0.62.2\" }",
        "dependencies.windows = \"0.62.2\"",
        "[target.'cfg(unix)']\ndependencies = { windows = \"0.62.2\" }",
        "[target.'cfg(unix)']\ndependencies.windows.workspace = true",
        "[target.'cfg(target_os = \"macos\")'.dev-dependencies]\nwebview2-com = \"0.39.1\"",
    ];
    for form in unguarded_forms {
        assert_eq!(unguarded(form).unwrap().len(), 1, "{form}");
    }
    let guarded_forms = [
        "[target.'cfg(windows)'.dependencies]\nwindows = \"0.62.2\"",
        "[target.\"cfg(windows)\".dependencies]\nwindows = \"0.62.2\"",
        "[target.'cfg( windows )'.dev-dependencies.webview2-com]\nworkspace = true",
        "[target.'cfg(windows)']\ndependencies = { win = { package = \"windows\", version = \"0.62.2\" } }",
        "[features]\nwindows = []",
        "[dependencies]\nwindows-sys = \"0.61.2\"\nlog = \"0.4.35\"",
    ];
    for form in guarded_forms {
        assert_eq!(unguarded(form).unwrap(), Vec::<String>::new(), "{form}");
    }
}
