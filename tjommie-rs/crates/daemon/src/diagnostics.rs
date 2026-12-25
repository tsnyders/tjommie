//! `diagnostics.ts`: cached versions and one bounded, read-only database check. No account access, no CLI or model run.

use std::sync::LazyLock;

use protocol::diagnostics::{HostDiagnostics, ProviderVersion, StorageState};
use protocol::model::{Provider, ProviderSetup};
use protocol::remote::RelayState;
use protocol::wire::method;
use regex::Regex;
use rusqlite::Connection;

use crate::context::Context;
use crate::server::Handlers;
use crate::setup::NEW_PROVIDERS;

static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}(?:-(?:alpha|beta|rc)(?:\.[0-9]{1,4})?)?$")
        .unwrap()
});

/// `DiagnosticVersion`: a plain version number, so no path, URL or secret can ride along.
fn version(value: Option<&str>) -> Option<String> {
    value
        .filter(|value| VERSION.is_match(value))
        .map(str::to_owned)
}

/// `setup` holds the cached CLI versions; the check never runs a CLI.
pub fn host_diagnostics(
    db: Option<&Connection>,
    setup: &[(Provider, Option<String>)],
    relay: RelayState,
    app_version: Option<&str>,
    daemon_version: Option<&str>,
) -> HostDiagnostics {
    let storage = match db
        .map(|db| db.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0)))
    {
        None => StorageState::Unavailable,
        Some(Ok(result)) if result == "ok" => StorageState::Ok,
        Some(_) => StorageState::Error,
    };
    // A newer provider is listed once it has a setup, so an app from before them sees no change.
    let added = NEW_PROVIDERS
        .into_iter()
        .filter(|provider| setup.iter().any(|(entry, _)| entry == provider));
    let providers = [Provider::Claude, Provider::Codex]
        .into_iter()
        .chain(added)
        .map(|provider| ProviderVersion {
            provider,
            version: version(
                setup
                    .iter()
                    .find(|(entry, _)| *entry == provider)
                    .and_then(|(_, version)| version.as_deref()),
            ),
        })
        .collect();
    HostDiagnostics {
        app_version: version(app_version),
        daemon_version: version(daemon_version),
        providers,
        relay,
        storage,
    }
}

pub fn register(handlers: Handlers, context: &Context) -> Handlers {
    let context = context.clone();
    handlers.on::<method::DiagnosticsGet, _>(move |_, _| {
        // M7 passes the relay state (daemon.ts:382).
        let setup: Vec<(Provider, Option<String>)> = context
            .accounts
            .provider_setup()
            .into_iter()
            .filter_map(|setup| match setup {
                ProviderSetup::Claude(fields) => Some((Provider::Claude, fields.version)),
                ProviderSetup::Codex(codex) => Some((Provider::Codex, codex.setup.version)),
                ProviderSetup::Opencode(fields) => Some((Provider::Opencode, fields.version)),
                ProviderSetup::Antigravity(fields) => Some((Provider::Antigravity, fields.version)),
                ProviderSetup::Openrouter(fields) => Some((Provider::Openrouter, fields.version)),
                ProviderSetup::Unknown => None,
            })
            .collect();
        let report = context.with_db(|db| {
            Ok(host_diagnostics(
                Some(db),
                &setup,
                RelayState::Off,
                // The app and its daemon are built and installed together, so both are the app's version (the root
                // package.json, through build.rs), which releases bump. Cargo.toml's stays put.
                Some(env!("TJOMMIE_VERSION")),
                Some(env!("TJOMMIE_VERSION")),
            ))
        });
        async move { report }
    })
}
