//! Keeping the computer awake: when it is held (0.10.0).

// Tests may panic. clippy.toml allows that inside #[test] functions, but not in the helpers beside them.
#![allow(clippy::unwrap_used)]

use std::collections::HashMap;

use desktop_host::keep_awake::wanted;
use protocol::model::BotState;

fn agents(states: &[BotState]) -> HashMap<String, BotState> {
    (0..states.len())
        .map(|n| n.to_string())
        .zip(states.iter().copied())
        .collect()
}

#[test]
fn held_only_while_on_and_an_agent_of_this_computer_works() {
    use BotState::{Idle, Limited, NeedsSetup, Paused, Waiting, Working};
    assert!(wanted(true, Some(&agents(&[Idle, Working]))));
    assert!(!wanted(false, Some(&agents(&[Working]))), "switched off");
    assert!(!wanted(true, None), "the connection is lost");
    assert!(!wanted(true, Some(&agents(&[]))), "no agents here");
    let others = agents(&[Idle, Waiting, Paused, Limited, NeedsSetup]);
    assert!(!wanted(true, Some(&others)));
}

/// The Mac has no way to read the request back: taking and dropping it is all a test can do.
#[cfg(target_os = "macos")]
#[test]
fn a_mac_takes_and_drops_the_request() {
    drop(desktop_host::keep_awake::KeepAwake::new());
}

/// `SetThreadExecutionState` returns what this thread asked for before the call.
#[cfg(windows)]
#[test]
fn windows_asks_for_the_system_and_lets_it_go() {
    use windows::Win32::System::Power::{
        ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };
    let asked = ES_CONTINUOUS | ES_SYSTEM_REQUIRED;
    let held = desktop_host::keep_awake::KeepAwake::new();
    // SAFETY: takes flags only, for this test's own thread.
    assert_eq!(unsafe { SetThreadExecutionState(asked) }, asked);
    drop(held);
    // SAFETY: as above.
    assert_eq!(
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) },
        ES_CONTINUOUS
    );
}
