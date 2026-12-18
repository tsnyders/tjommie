//! Which engine runs the Mac's agent browser (0.9.0 plan, "Engine switch" and B4): decided once per app run, from the
//! helper's start-up check (B1's `HelloReply.spi`), whether Google Chrome is installed, and `TJOMMIE_BROWSER_ENGINE`.
//! Once per run and never per bot, so a bot's stores never split between engines.
//!
//! | Forced (`TJOMMIE_BROWSER_ENGINE`) | Start-up check | Chrome installed | Engine |
//! |---|---|---|---|
//! | `webkit` | either | either | WebKit, or degraded WebKit if the check failed |
//! | `chrome` | either | yes | Chrome |
//! | `chrome` | either | no | refused: nothing is downloaded (owner Q2) |
//! | none | passes | either | WebKit |
//! | none | fails | yes | Chrome |
//! | none | fails | no | degraded WebKit, with [`DEGRADED_NOTICE`] in the panel (owner Q2) |
//!
//! The check passes when `occlusion` and `hover` both work ([`spi::choose`]).

use std::path::{Path, PathBuf};

use super::chrome::launch;
use super::webkit::spi::{self, Choice};
use super::webkit::wire::SpiReport;

/// Forces one engine, for development and Duet runs: `webkit` or `chrome`.
pub const ENGINE_ENV: &str = "TJOMMIE_BROWSER_ENGINE";

/// The panel's one line when WebKit runs without its private calls (owner Q2).
pub const DEGRADED_NOTICE: &str = "This Mac's WebKit lacks calls the agent browser needs: pages slow down while hidden and hover does not work.";

/// What `TJOMMIE_BROWSER_ENGINE` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forced {
    WebKit,
    Chrome,
}

impl Forced {
    /// `webkit` or `chrome`; anything else is an error that names the value.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "webkit" => Ok(Self::WebKit),
            "chrome" => Ok(Self::Chrome),
            other => Err(format!(
                "{ENGINE_ENV}={other} is not an engine this Mac build has (webkit or chrome)."
            )),
        }
    }
}

/// The engine picked for this run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selected {
    /// WebKit at full speed, with hover.
    WebKit,
    /// WebKit with pages slowed while hidden and no hover; the panel shows [`DEGRADED_NOTICE`].
    Degraded,
    /// The installed Google Chrome, at this executable.
    Chrome(PathBuf),
    /// Chrome was forced and none is installed.
    NoChrome,
}

impl Selected {
    /// The panel's notice for this engine, if it has one.
    pub fn notice(&self) -> Option<&'static str> {
        matches!(self, Self::Degraded).then_some(DEGRADED_NOTICE)
    }
}

/// The table in the module docs.
pub fn select(forced: Option<Forced>, spi: &SpiReport, chrome: Option<PathBuf>) -> Selected {
    let webkit = match spi::choose(spi) {
        Choice::WebKit => Selected::WebKit,
        Choice::Degraded => Selected::Degraded,
    };
    match (forced, webkit, chrome) {
        (Some(Forced::WebKit), webkit, _) => webkit,
        (Some(Forced::Chrome), _, Some(chrome)) => Selected::Chrome(chrome),
        (Some(Forced::Chrome), _, None) => Selected::NoChrome,
        (None, Selected::Degraded, Some(chrome)) => Selected::Chrome(chrome),
        (None, webkit, _) => webkit,
    }
}

/// The installed Google Chrome: `/Applications`, then `~/Applications` (B4's [`launch::find_chrome`]).
pub fn installed_chrome() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    launch::find_chrome(home.as_deref())
}

/// The desktop log's line for a choice: the engine, what forced it, the start-up check, and where Chrome is.
pub fn log_line(
    selected: &Selected,
    forced: Option<Forced>,
    spi: &SpiReport,
    chrome: Option<&Path>,
) -> String {
    let forced = forced.map_or_else(|| "no".to_owned(), |forced| format!("{forced:?}"));
    let chrome = chrome.map_or_else(
        || "not installed".to_owned(),
        |path| path.display().to_string(),
    );
    format!(
        "browser engine: {selected:?} (forced: {forced}; start-up check {spi:?}; Chrome: {chrome})"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(occlusion: bool, hover: bool) -> SpiReport {
        SpiReport {
            occlusion,
            hover,
            ..SpiReport::default()
        }
    }

    fn chrome() -> Option<PathBuf> {
        Some(PathBuf::from("/Applications").join(launch::CHROME_IN_APPLICATIONS))
    }

    #[test]
    fn the_choice_table() {
        let pass = check(true, true);
        let no_hover = check(true, false);
        let no_occlusion = check(false, true);
        let found = chrome().unwrap();
        let rows: [(Option<Forced>, &SpiReport, Option<PathBuf>, Selected); 12] = [
            (Some(Forced::WebKit), &pass, chrome(), Selected::WebKit),
            (Some(Forced::WebKit), &pass, None, Selected::WebKit),
            (
                Some(Forced::WebKit),
                &no_hover,
                chrome(),
                Selected::Degraded,
            ),
            (
                Some(Forced::WebKit),
                &no_occlusion,
                None,
                Selected::Degraded,
            ),
            (
                Some(Forced::Chrome),
                &pass,
                chrome(),
                Selected::Chrome(found.clone()),
            ),
            (
                Some(Forced::Chrome),
                &no_hover,
                chrome(),
                Selected::Chrome(found.clone()),
            ),
            (Some(Forced::Chrome), &pass, None, Selected::NoChrome),
            (None, &pass, chrome(), Selected::WebKit),
            (None, &pass, None, Selected::WebKit),
            (None, &no_hover, chrome(), Selected::Chrome(found.clone())),
            (None, &no_occlusion, chrome(), Selected::Chrome(found)),
            (None, &no_occlusion, None, Selected::Degraded),
        ];
        for (forced, spi, chrome, expected) in rows {
            assert_eq!(
                select(forced, spi, chrome.clone()),
                expected,
                "{forced:?} {spi:?} {chrome:?}"
            );
        }
    }

    #[test]
    fn only_degraded_webkit_has_a_notice() {
        assert_eq!(Selected::Degraded.notice(), Some(DEGRADED_NOTICE));
        for selected in [
            Selected::WebKit,
            Selected::Chrome(PathBuf::from("/c")),
            Selected::NoChrome,
        ] {
            assert_eq!(selected.notice(), None, "{selected:?}");
        }
    }

    #[test]
    fn the_override_is_webkit_or_chrome() {
        assert_eq!(Forced::parse("webkit"), Ok(Forced::WebKit));
        assert_eq!(Forced::parse("chrome"), Ok(Forced::Chrome));
        let error = Forced::parse("firefox").unwrap_err();
        assert!(error.contains("TJOMMIE_BROWSER_ENGINE=firefox"), "{error}");
    }

    #[test]
    fn the_log_line_names_the_choice_the_check_and_chrome() {
        let line = log_line(&Selected::Degraded, None, &check(true, false), None);
        assert!(
            line.starts_with("browser engine: Degraded (forced: no;"),
            "{line}"
        );
        assert!(line.contains("hover: false"), "{line}");
        assert!(line.ends_with("Chrome: not installed)"), "{line}");
        let path = chrome().unwrap();
        let line = log_line(
            &Selected::Chrome(path.clone()),
            Some(Forced::Chrome),
            &check(true, true),
            Some(&path),
        );
        assert!(line.contains("forced: Chrome;"), "{line}");
        assert!(
            line.contains("Google Chrome.app/Contents/MacOS/Google Chrome"),
            "{line}"
        );
    }
}
