//! The desktop shell side of the app: single instance, the tray, notifications, the login item and the Animation effects
//! setting. Every module builds on Windows and macOS; each gates its own platform code (the tray and the login item are
//! inert on macOS until the macOS plan's M2 and M3, and only the registry's trait and test double exist there).

pub mod animation;
pub mod login_item;
pub mod notify;
pub mod registry;
pub mod single_instance;
pub mod tray;
