//! The performance counter (QPC), the clock PresentMon stamps presents with, so the app's frame log lines up with
//! PresentMon's (`tools/perf/frame-stats.py`). The two kernel32 calls are declared here: the windows crate's
//! `Win32_System_Performance` feature would change the feature set GPUI is built with, and rebuild it.
//!
//! On macOS (plan M1.3) the counter is `mach_absolute_time`, the clock Instruments and Core Animation stamp frames with, at
//! the rate `mach_timebase_info` gives (24 MHz on Apple silicon). It is declared here too: libc marks its own copies
//! deprecated. The Windows experiments (MMCSS, thread priority, the taskbar) say they are Windows-only there.

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(count: *mut i64) -> i32;
    fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
    fn GetCurrentThread() -> isize;
    fn SetThreadPriority(thread: isize, priority: i32) -> i32;
}

#[cfg(windows)]
#[link(name = "avrt")]
unsafe extern "system" {
    fn AvSetMmThreadCharacteristicsW(task: *const u16, index: *mut u32) -> isize;
}

/// `mach_timebase_info_data_t`: ticks times `numer` over `denom` are nanoseconds.
#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Default)]
struct Timebase {
    numer: u32,
    denom: u32,
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

#[cfg(not(windows))]
const WINDOWS_ONLY: &str = "This experiment is Windows-only.";

/// macOS: none of the T7.3 experiments exist there.
#[cfg(not(windows))]
pub fn mmcss_games() -> Result<(), String> {
    Err(WINDOWS_ONLY.into())
}

#[cfg(not(windows))]
pub fn above_normal() -> Result<(), String> {
    Err(WINDOWS_ONLY.into())
}

#[cfg(not(windows))]
pub fn put_taskbar_in_front() -> Result<(), String> {
    Err(WINDOWS_ONLY.into())
}

/// The counter now.
#[cfg(target_os = "macos")]
pub fn qpc() -> i64 {
    // SAFETY: reads the clock; no arguments.
    i64::try_from(unsafe { mach_absolute_time() }).unwrap_or(i64::MAX)
}

/// The counter's ticks per second: 1e9 × denom / numer.
#[cfg(target_os = "macos")]
pub fn qpc_frequency() -> i64 {
    let mut base = Timebase::default();
    // SAFETY: writes one `mach_timebase_info_data_t` through the pointer.
    let failed = unsafe { mach_timebase_info(&mut base) } != 0;
    if failed || base.numer == 0 {
        // Apple silicon's documented rate, rather than a division by zero.
        return 24_000_000;
    }
    i64::try_from(1_000_000_000 * u64::from(base.denom) / u64::from(base.numer)).unwrap_or(i64::MAX)
}

/// The heavy-load experiment (Phase 3 plan T7.3): registers this thread with MMCSS as a "Games" task, which the
/// scheduler favours while the system is busy. The registration lasts for the thread's life.
#[cfg(windows)]
pub fn mmcss_games() -> Result<(), String> {
    let task: Vec<u16> = "Games".encode_utf16().chain(std::iter::once(0)).collect();
    let mut index = 0u32;
    // SAFETY: a NUL-terminated wide string that outlives the call, and a u32 to write the task index into.
    let handle = unsafe { AvSetMmThreadCharacteristicsW(task.as_ptr(), &mut index) };
    if handle == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

/// T7.3's second option: this thread at above-normal priority.
#[cfg(windows)]
pub fn above_normal() -> Result<(), String> {
    const THREAD_PRIORITY_ABOVE_NORMAL: i32 = 1;
    // SAFETY: the pseudo handle of the calling thread, which needs no closing.
    let done = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
    if done == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

/// The motion-idle check (M7 review m8): puts the taskbar in front, so the app's window stays visible but is no longer
/// the active one. A process in the foreground may hand the foreground on.
#[cfg(windows)]
pub fn put_taskbar_in_front() -> Result<(), String> {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow};
    // SAFETY: a lookup by class name, and a foreground request for the window it found.
    unsafe {
        let taskbar = FindWindowW(
            windows::core::w!("Shell_TrayWnd"),
            windows::core::PCWSTR::null(),
        )
        .map_err(|error| format!("no taskbar: {error}"))?;
        if !SetForegroundWindow(taskbar).as_bool() {
            return Err("Windows kept the app in front".to_owned());
        }
    }
    Ok(())
}

/// The counter now.
#[cfg(windows)]
pub fn qpc() -> i64 {
    let mut count = 0;
    // SAFETY: writes one i64 through the pointer; it can't fail since Windows XP.
    unsafe { QueryPerformanceCounter(&mut count) };
    count
}

/// The counter's ticks per second.
#[cfg(windows)]
pub fn qpc_frequency() -> i64 {
    let mut frequency = 0;
    // SAFETY: as above.
    unsafe { QueryPerformanceFrequency(&mut frequency) };
    frequency
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_up_at_its_frequency() {
        let first = qpc();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let elapsed = (qpc() - first) as f64 / qpc_frequency() as f64;
        assert!((0.015..1.0).contains(&elapsed), "{elapsed} s");
    }

    #[cfg(not(windows))]
    #[test]
    fn the_windows_experiments_say_so() {
        assert!(
            mmcss_games().is_err() && above_normal().is_err() && put_taskbar_in_front().is_err()
        );
    }
}
