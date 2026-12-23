//! What the engine asks of the browser ([`Request`]), what it answers ([`Answer`]) and what it tells on its own
//! ([`PageEvent`]), plus a person's own input on the panel's page ([`PersonInput`]).

/// A navigation a person or a tool asks for (the Mac's side of `NativeBrowserUiCommand`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Nav {
    Navigate { url: String },
    Back,
    Forward,
    Reload,
    Stop,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Opens a page for a bot and starts loading `url`. Answers when the page exists.
    OpenPage {
        page: String,
        bot: String,
        url: String,
    },
    ClosePage {
        page: String,
    },
    /// One DevTools-shaped command; `params` and the answer are JSON text, as with WebView2.
    Cdp {
        page: String,
        method: String,
        params: String,
    },
    /// A navigation; answers `true` when it ended well, `false` when it failed.
    Ui {
        page: String,
        nav: Nav,
    },
    /// A PNG of the page, `width` points wide.
    Snapshot {
        page: String,
        width: u32,
    },
}

/// A request's answer: JSON text, or the bytes of a picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Text(String),
    Bytes(Vec<u8>),
}

impl Answer {
    pub fn text(self) -> Result<String, String> {
        match self {
            Self::Text(text) => Ok(text),
            Self::Bytes(_) => Err("the browser sent bytes where text was due".to_owned()),
        }
    }

    pub fn bytes(self) -> Result<Vec<u8>, String> {
        match self {
            Self::Bytes(bytes) => Ok(bytes),
            Self::Text(_) => Err("the browser sent text where a picture was due".to_owned()),
        }
    }
}

/// What a page tells on its own.
#[derive(Debug, Clone, PartialEq)]
pub enum PageEvent {
    /// A DevTools-shaped event (`Runtime.bindingCalled`, `Page.frameNavigated`, ...).
    Cdp {
        page: String,
        method: String,
        params: String,
    },
    /// A main-frame document began loading.
    NewDocument { page: String },
    Navigated {
        page: String,
        url: String,
        title: String,
    },
    /// The page's process died; the browser is reloading it.
    Crashed { page: String },
}

/// What the browser tells its listener.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Page(PageEvent),
    /// The browser is up again after a crash: every page is gone and must be reopened.
    Restarted,
    /// The browser crashed too often and stays down; the text says so.
    Stopped(String),
}

/// Which mouse event a person made on the panel's page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEvent {
    Down,
    Up,
    Dragged,
    Moved,
    RightDown,
    RightUp,
}

/// One of a person's own input events on the panel's page, in the page's points from its top left. `mods` is the
/// `NSEventModifierFlags` bits.
#[derive(Debug, Clone, PartialEq)]
pub enum PersonInput {
    Mouse {
        event: MouseEvent,
        x: f64,
        y: f64,
        clicks: i64,
        mods: u64,
    },
    /// A scroll: how far, in CSS pixels, down and right positive.
    Wheel { x: f64, y: f64, dx: f64, dy: f64 },
    /// A key: what it types (`chars`), what it would type without modifiers, its key code and modifiers.
    Key {
        down: bool,
        chars: String,
        chars_ign: String,
        code: u16,
        mods: u64,
        repeat: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_refuse_the_wrong_kind() {
        assert_eq!(Answer::Text("{}".to_owned()).text(), Ok("{}".to_owned()));
        assert_eq!(Answer::Bytes(vec![1]).bytes(), Ok(vec![1]));
        assert!(Answer::Bytes(vec![1]).text().is_err());
        assert!(Answer::Text("{}".to_owned()).bytes().is_err());
    }
}
