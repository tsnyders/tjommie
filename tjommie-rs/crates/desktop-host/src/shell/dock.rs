//! The Dock badge (plan M3a B4): the number on the Mac's Dock icon. `badge_label` is the same everywhere; `set_badge`
//! writes it through AppKit on a Mac, from the main thread, and does nothing elsewhere.

/// The most the badge counts; above it the label says "99+".
const MOST: usize = 99;

/// What the badge says for `count`: nothing for none, the number up to 99, and "99+" above that.
pub fn badge_label(count: usize) -> Option<String> {
    match count {
        0 => None,
        1..=MOST => Some(count.to_string()),
        _ => Some(format!("{MOST}+")),
    }
}

/// Shows `count` on the Dock icon, or clears the badge for none. Called on the app's main thread (GPUI's is the main
/// thread); off it, AppKit isn't touched and the refusal is logged. Nothing happens off a Mac.
#[cfg(target_os = "macos")]
pub fn set_badge(count: usize) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;

    let Some(mtm) = MainThreadMarker::new() else {
        log::error!("The Dock badge must be set on the main thread; it was left as it was.");
        return;
    };
    let label = badge_label(count).map(|text| NSString::from_str(&text));
    NSApplication::sharedApplication(mtm)
        .dockTile()
        .setBadgeLabel(label.as_deref());
}

/// Nothing to show a badge on.
#[cfg(not(target_os = "macos"))]
pub fn set_badge(_count: usize) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_is_the_count_up_to_ninety_nine() {
        assert_eq!(badge_label(0), None);
        assert_eq!(badge_label(1).as_deref(), Some("1"));
        assert_eq!(badge_label(42).as_deref(), Some("42"));
        assert_eq!(badge_label(99).as_deref(), Some("99"));
    }

    #[test]
    fn above_ninety_nine_it_says_ninety_nine_plus() {
        assert_eq!(badge_label(100).as_deref(), Some("99+"));
        assert_eq!(badge_label(5000).as_deref(), Some("99+"));
    }
}
