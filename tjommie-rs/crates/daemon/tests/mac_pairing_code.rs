//! A helper, `#[ignore]` by default so CI never runs it: it asks a daemon that is already running for a pairing code and
//! prints it. With no Windows PC, this lets the Mac app pair with a daemon run from source on the same Mac.
//!
//! Terminal 1, the daemon (it keeps running; the A8 data root already has its Claude sign-in):
//!
//!     TJOMMIE_HOME="$HOME/.tjommie-a8-test" cargo run --locked -p daemon --bin tjommie-daemon -- --dev
//!
//! Terminal 2, the code:
//!
//!     TJOMMIE_HOME="$HOME/.tjommie-a8-test" cargo test --locked -p daemon --test mac_pairing_code -- --ignored --nocapture
//!
//! Paste the printed `tjommie://pair#…` into the Mac app's Pairing code and click Pair & Connect. The code expires,
//! and making a new one cancels the old one. The daemon's port is `TJOMMIE_PORT` when set, else the debug default.

mod common;

use std::path::PathBuf;

use common::connect;
use daemon::paths::{DEFAULT_PORT, data_paths};
use serde_json::json;

#[tokio::test]
#[ignore = "helper: needs a running daemon; see the header of this file"]
async fn print_a_pairing_code_from_the_running_daemon() {
    let root = std::env::var_os("TJOMMIE_HOME").map(PathBuf::from).expect(
        "Set TJOMMIE_HOME to the data root the running daemon uses; see the header of this file.",
    );
    let port = std::env::var("TJOMMIE_PORT")
        .ok()
        .map(|port| {
            port.trim()
                .parse::<u16>()
                .expect("TJOMMIE_PORT is a port number")
        })
        .unwrap_or(DEFAULT_PORT);
    let token_file = data_paths(&root).expect("the data root's paths").token;
    let token = std::fs::read_to_string(&token_file).unwrap_or_else(|error| {
        panic!("No daemon token at {token_file:?} ({error}). Start the daemon with --dev and the same TJOMMIE_HOME first.")
    });
    let mut client = connect(port).await;
    let hello = client.hello(token.trim()).await;
    assert_eq!(
        hello["type"], "welcome",
        "the daemon refused the token: {hello}"
    );
    let invite = client.call(1, "pairing.create", json!({})).await;
    assert_eq!(invite["ok"], true, "pairing.create failed: {invite}");
    let result = &invite["result"];
    println!(
        "\nPairing code (expires {}):\n\n{}\n",
        result["expires"].as_str().unwrap_or("?"),
        result["uri"].as_str().expect("the invite has a uri")
    );
}
