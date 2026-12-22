//! Chrome as the Mac's backup engine (0.9.0 plan B4, SP7 §1, §5 and §7): used when WebKit's private calls fail the
//! helper's check and Google Chrome is installed. `launch` finds Chrome and starts one per bot with its own profile;
//! `pipe` speaks CDP to it over `--remote-debugging-pipe`, so no port is ever open;
//! `backend` answers the Mac engine's page requests with them.

pub mod backend;
pub mod launch;
pub mod pipe;
