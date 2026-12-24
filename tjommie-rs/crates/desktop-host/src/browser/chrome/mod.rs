//! Google Chrome as the Mac's agent browser (0.9.0 plan B4, SP7 §1, §5 and §7): `launch` finds the installed Chrome and
//! starts one per bot with its own profile; `pipe` speaks CDP to it over `--remote-debugging-pipe`, so no port is ever
//! open; `backend` answers the Mac engine's page requests with them, in the types of `wire`; `stores` remembers which
//! bots have a browser.

pub mod backend;
pub mod launch;
pub mod pipe;
pub mod stores;
pub mod wire;
