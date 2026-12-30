//! Keeps the computer awake while agents work (Settings > General). The screen may still turn off, and a closed lid or
//! the Sleep command still puts the computer to sleep.

use std::collections::HashMap;
use std::marker::PhantomData;

use protocol::model::BotState;

/// Whether to hold the computer awake. `agents` are the agents that run on this computer, as its own daemon reports
/// them (`None` with no connection to it); agents on a paired computer are never among them.
pub fn wanted(setting: bool, agents: Option<&HashMap<String, BotState>>) -> bool {
    setting && agents.is_some_and(|agents| agents.values().any(|state| *state == BotState::Working))
}

/// Holds the computer awake from creation until dropped. Not `Send`: Windows ties the request to the thread that made it.
pub struct KeepAwake {
    #[cfg(target_os = "macos")]
    activity:
        objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2::runtime::NSObjectProtocol>>,
    thread: PhantomData<*const ()>,
}

#[allow(clippy::new_without_default)] // taking the computer's sleep away is never a default
impl KeepAwake {
    #[cfg(target_os = "macos")]
    pub fn new() -> KeepAwake {
        use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

        let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::IdleSystemSleepDisabled,
            &NSString::from_str("Agents are working"),
        );
        KeepAwake {
            activity,
            thread: PhantomData,
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn new() -> KeepAwake {
        #[cfg(windows)]
        {
            use windows::Win32::System::Power::{
                ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
            };
            // SAFETY: takes flags only; it changes this thread's own sleep request.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        }
        KeepAwake {
            thread: PhantomData,
        }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        // SAFETY: the token `beginActivityWithOptions` returned, ended once.
        #[cfg(target_os = "macos")]
        unsafe {
            objc2_foundation::NSProcessInfo::processInfo().endActivity(&self.activity);
        }
        #[cfg(windows)]
        {
            use windows::Win32::System::Power::{ES_CONTINUOUS, SetThreadExecutionState};
            // SAFETY: takes flags only; it clears this thread's sleep request.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        }
    }
}
