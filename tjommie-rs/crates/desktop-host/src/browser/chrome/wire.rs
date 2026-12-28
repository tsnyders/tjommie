//! What the engine asks of the browser ([`Request`]), what it answers ([`Answer`]) and what it tells on its own
//! ([`PageEvent`]), plus a person's own input on the panel's page ([`PersonInput`]).

use std::collections::VecDeque;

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

/// How far a hand drifts while it scrolls one thing, in the page's pixels.
const NEAR: f64 = 20.;

/// A person's inputs waiting their turn, oldest first, each with the page it is for. Moves and scrolls arrive faster
/// than a page takes them one by one, so a new one joins one still waiting: the page would fall ever further behind the
/// hand. None joins across a click, a key or another page, and scrolls over two places stay apart.
#[derive(Default)]
pub struct Waiting(VecDeque<(String, PersonInput)>);

impl Waiting {
    /// Adds an input. `false` if it joined one already waiting.
    pub fn add(&mut self, page: &str, input: &PersonInput) -> bool {
        use MouseEvent::{Dragged, Moved};
        use PersonInput::{Mouse, Wheel};
        for (of, waiting) in self.0.iter_mut().rev() {
            if of != page {
                break;
            }
            match (waiting, input) {
                (
                    Wheel { x, y, dx, dy },
                    Wheel {
                        x: to_x,
                        y: to_y,
                        dx: more_x,
                        dy: more_y,
                    },
                ) => {
                    if (to_x - *x).hypot(to_y - *y) > NEAR {
                        break;
                    }
                    (*x, *y) = (*to_x, *to_y);
                    *dx += more_x;
                    *dy += more_y;
                    return false;
                }
                (
                    Mouse {
                        event: was @ (Moved | Dragged),
                        x,
                        y,
                        mods: held,
                        ..
                    },
                    Mouse {
                        event,
                        x: to_x,
                        y: to_y,
                        mods,
                        ..
                    },
                ) if was == event && held == mods => {
                    (*x, *y) = (*to_x, *to_y);
                    return false;
                }
                // A scroll and a move pass each other: a hand drifts while it scrolls. A drag doesn't: what it takes
                // hold of has scrolled by then.
                (Wheel { .. }, Mouse { event: Moved, .. })
                | (Mouse { event: Moved, .. }, Wheel { .. }) => {}
                _ => break,
            }
        }
        self.0.push_back((page.to_owned(), input.clone()));
        true
    }

    /// The next input to send.
    pub fn take(&mut self) -> Option<(String, PersonInput)> {
        self.0.pop_front()
    }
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

    fn mouse(event: MouseEvent, x: f64, mods: u64) -> PersonInput {
        PersonInput::Mouse {
            event,
            x,
            y: 5.0,
            clicks: 1,
            mods,
        }
    }

    fn moved(x: f64) -> PersonInput {
        mouse(MouseEvent::Moved, x, 0)
    }

    fn wheel(x: f64, dy: f64) -> PersonInput {
        PersonInput::Wheel {
            x,
            y: 5.0,
            dx: 1.0,
            dy,
        }
    }

    /// What is left to send after `inputs` for page "p" arrived while the page was busy.
    fn left(inputs: &[PersonInput]) -> Vec<PersonInput> {
        let mut waiting = Waiting::default();
        let turns = inputs
            .iter()
            .filter(|input| waiting.add("p", input))
            .count();
        let left: Vec<_> = std::iter::from_fn(|| waiting.take())
            .map(|(_, input)| input)
            .collect();
        assert_eq!(turns, left.len(), "one turn for each input left");
        left
    }

    #[test]
    fn waiting_moves_become_the_newest_and_waiting_scrolls_add_up() {
        assert_eq!(left(&[moved(1.0), moved(2.0), moved(3.0)]), [moved(3.0)]);
        // A hand on a trackpad drifts while it scrolls.
        let mut sum = wheel(4.0, 35.0);
        if let PersonInput::Wheel { dx, .. } = &mut sum {
            *dx = 3.0;
        }
        assert_eq!(
            left(&[
                wheel(1.0, 10.0),
                moved(2.0),
                wheel(2.0, 20.0),
                moved(4.0),
                wheel(4.0, 5.0)
            ]),
            [sum, moved(4.0)]
        );
    }

    #[test]
    fn nothing_joins_across_a_click_a_key_or_another_page() {
        let key = PersonInput::Key {
            down: true,
            chars: "a".to_owned(),
            chars_ign: "a".to_owned(),
            code: 0,
            mods: 0,
            repeat: false,
        };
        for between in [
            mouse(MouseEvent::Down, 1.0, 0),
            mouse(MouseEvent::Up, 1.0, 0),
            mouse(MouseEvent::RightDown, 1.0, 0),
            mouse(MouseEvent::RightUp, 1.0, 0),
            key,
        ] {
            let inputs = [
                moved(1.0),
                wheel(1.0, 10.0),
                between.clone(),
                between,
                moved(2.0),
                wheel(2.0, 10.0),
            ];
            assert_eq!(left(&inputs), inputs);
        }
        let mut waiting = Waiting::default();
        assert!(waiting.add("p", &moved(1.0)));
        assert!(waiting.add("q", &moved(2.0)));
        assert!(waiting.add("p", &moved(3.0)));
    }

    #[test]
    fn a_drag_is_not_a_move_and_a_modifier_starts_anew() {
        let inputs = [
            moved(1.0),
            mouse(MouseEvent::Dragged, 2.0, 0),
            mouse(MouseEvent::Dragged, 3.0, 1),
        ];
        assert_eq!(left(&inputs), inputs);
    }

    #[test]
    fn drags_join_but_never_pass_a_scroll() {
        let drag = |x| mouse(MouseEvent::Dragged, x, 0);
        assert_eq!(left(&[drag(1.0), drag(2.0)]), [drag(2.0)]);
        // The page puts a drag where its content is by then.
        let inputs = [drag(1.0), wheel(1.0, 10.0), drag(2.0), wheel(2.0, 10.0)];
        assert_eq!(left(&inputs), inputs);
    }

    #[test]
    fn scrolls_over_two_places_stay_apart() {
        let inputs = [wheel(1.0, 400.0), moved(300.0), wheel(300.0, 20.0)];
        assert_eq!(left(&inputs), inputs);
    }

    #[test]
    fn an_input_being_sent_is_joined_no_more() {
        let mut waiting = Waiting::default();
        assert!(waiting.add("p", &moved(1.0)));
        assert_eq!(waiting.take(), Some(("p".to_owned(), moved(1.0))));
        assert!(waiting.add("p", &moved(2.0)));
        assert_eq!(waiting.take(), Some(("p".to_owned(), moved(2.0))));
        assert_eq!(waiting.take(), None);
    }
}
