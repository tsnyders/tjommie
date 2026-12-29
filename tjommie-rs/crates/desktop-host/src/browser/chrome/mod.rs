//! Google Chrome as the Mac's agent browser (0.9.0 plan B4, SP7 §1, §5 and §7): `own` is the copy Tjommie
//! brings, `launch` starts it once per bot with the bot's own profile; `pipe` speaks CDP to it over `--remote-debugging-pipe`, so no port is ever
//! open; `backend` answers the Mac engine's page requests with them, in the types of `wire`; `stores` remembers which
//! bots have a browser.

pub mod backend;
pub mod launch;
pub mod own;
pub mod pipe;
pub mod stores;
pub mod wire;
