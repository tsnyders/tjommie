//! The desktop shell side of the app: single instance, the tray, notifications, the login item, the Animation effects
//! setting and macOS's Reduce transparency (which the Kiln theme follows). Every module but `reopen` (the Mac's Dock)
//! builds on Windows and macOS; each gates its own platform code (the tray and the login item are inert on macOS until
//! the macOS plan's M2 and M3, and only the registry's trait and test double exist there).

pub mod animation;
#[cfg(target_os = "macos")]
pub mod glass;
pub mod login_item;
pub mod notify;
pub mod registry;
#[cfg(target_os = "macos")]
pub mod reopen;
pub mod single_instance;
pub mod transparency;
pub mod tray;
