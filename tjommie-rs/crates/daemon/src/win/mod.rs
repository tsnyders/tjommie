//! Windows' own pieces: the isolated worker (a separate Windows user), its folder permissions and diagnostics, and
//! Credential Manager. On a Mac `logon` and `acceptance` (the worker account itself) aren't built; the rest keeps its
//! shared types, `cred` is the Keychain, and agents run as the signed-in user, as they do on Windows when isolation isn't
//! set up (macOS plan M3.3b).
#[cfg(windows)]
pub mod acceptance;
pub mod acl;
pub mod boundary;
pub mod cred;
pub mod diag;
#[cfg(windows)]
pub mod logon;
pub mod policy_observer;
pub mod worker;
