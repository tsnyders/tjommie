//! `tjommie-browser-helper --probe`: runs the start-up SPI check on its own and prints it as one JSON line, for CI
//! and for a person checking a new macOS.

use objc2::MainThreadMarker;

use super::spi;

pub(super) fn run(_mtm: MainThreadMarker) -> u8 {
    let report = spi::report();
    println!(
        "{}",
        serde_json::json!({ "spi": report, "choice": format!("{:?}", spi::choose(&report)) })
    );
    0
}
