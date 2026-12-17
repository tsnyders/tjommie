//! The Mac agent browser's helper process (plan B1); the desktop starts it. It does nothing on other systems.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(desktop_host::browser::webkit::helper_main())
}

#[cfg(not(target_os = "macos"))]
fn main() {}
