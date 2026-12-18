//! The Mac agent browser's WebKit side (plan B1): a helper process that owns every agent page in a `WKWebView`,
//! the wire format the desktop uses to drive it, and the desktop's record of each bot's data store.

pub mod client;
mod helper_main;
pub mod host;
mod input;
mod layer;
mod page;
mod probe;
mod recorder;
mod rt;
pub(crate) mod shim;
pub mod spi;
pub mod stores;
mod window;
pub mod wire;

pub use helper_main::run as helper_main;
