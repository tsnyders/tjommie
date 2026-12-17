//! The Mac agent browser's helper process (plan B1); the desktop starts it. On other systems it says so and exits with code 2.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(desktop_host::browser::webkit::helper_main())
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("macOS only");
    std::process::ExitCode::from(2)
}
