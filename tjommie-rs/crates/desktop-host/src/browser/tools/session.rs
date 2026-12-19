//! One tool call's context (`Context` in `native-browser-automation.ts`): its 22-second deadline, its cancellation, the
//! epochs it started under, and the DevTools call that is bounded, interruptible by a page dialog and checked before and
//! after. Time here is the real clock: the engine's clock is a seam that tests move, and a page does not wait on it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::future::{Either, select};
use protocol::browser::BrowserControl;

use super::protocol::RuntimeTerminateExecution;
use super::reply::ToolError;
use crate::browser::BotIdentity;
use crate::browser::cdp::{Method, NoParams};
use crate::browser::engine::{Engine, TabHandle};

/// How long one DevTools command may take.
pub const ACTION: Duration = Duration::from_secs(10);
/// The whole call: past it, the tool says so and stops.
pub const DEADLINE: Duration = Duration::from_secs(22);
/// A navigation's whole call on macOS: a slow site may take 15 seconds to load and its snapshot a few more.
#[cfg(target_os = "macos")]
pub const NAVIGATION_DEADLINE: Duration = Duration::from_secs(30);
/// How often a waiting command looks at the guard and at the page's dialogs.
const POLL: Duration = Duration::from_millis(50);
/// How long cleanup commands may take; they never hold the tool.
const CLEANUP: Duration = Duration::from_millis(500);

pub struct Context {
    pub engine: Rc<Engine>,
    pub bot: BotIdentity,
    pub deadline: Instant,
    /// Set when the call is cancelled (`cancel_tools`, or the person took control).
    pub cancelled: Rc<Cell<bool>>,
    pub control_epoch: Cell<Option<u64>>,
    pub private_epoch: Cell<Option<u64>>,
    pub viewport_revision: Cell<Option<u64>>,
    /// How long this call may take in all, for the deadline's message.
    #[cfg(target_os = "macos")]
    pub allowed: Duration,
}

impl Context {
    pub fn new(engine: Rc<Engine>, bot: BotIdentity, cancelled: Rc<Cell<bool>>) -> Self {
        Self {
            engine,
            bot,
            deadline: Instant::now() + DEADLINE,
            cancelled,
            control_epoch: Cell::new(None),
            private_epoch: Cell::new(None),
            viewport_revision: Cell::new(None),
            #[cfg(target_os = "macos")]
            allowed: DEADLINE,
        }
    }

    /// A navigation tool gets [`NAVIGATION_DEADLINE`]: a real site's page may load for longer than other tools take.
    #[cfg(target_os = "macos")]
    pub fn for_tool(mut self, name: &str) -> Self {
        if matches!(
            name,
            "browser_navigate"
                | "browser_navigate_back"
                | "browser_navigate_forward"
                | "browser_reload"
                | "browser_tabs"
        ) {
            self.deadline += NAVIGATION_DEADLINE - DEADLINE;
            self.allowed = NAVIGATION_DEADLINE;
        }
        self
    }

    /// Fails if this call may no longer act: cancelled, a private interaction began or ended, the person took or returned
    /// the browser, the panel resized, or the deadline passed. Run before and after every step.
    pub fn guard(&self) -> Result<(), ToolError> {
        if self.cancelled.get() {
            return Err(ToolError::new(
                "The browser tool was cancelled. Take a fresh snapshot before continuing.",
            ));
        }
        let view = self.engine.tool_view(&self.bot.id)?;
        if view.private_active
            || self
                .private_epoch
                .get()
                .is_some_and(|epoch| epoch != view.private_epoch)
            || self
                .control_epoch
                .get()
                .is_some_and(|epoch| epoch != view.control_epoch)
        {
            return Err(ToolError::new(
                "The browser interaction changed; this tool result was discarded.",
            ));
        }
        if view.control != BrowserControl::Bot {
            return Err(ToolError::new(
                "The person has taken browser control. Return control to the agent before continuing.",
            ));
        }
        if self
            .viewport_revision
            .get()
            .is_some_and(|revision| revision != view.viewport_revision)
        {
            return Err(ToolError::new(
                "The browser panel resized during this action. Take a fresh snapshot before retrying.",
            ));
        }
        #[cfg(target_os = "macos")]
        if Instant::now() >= self.deadline {
            return Err(ToolError::new(&format!(
                "The browser tool exceeded its {}-second deadline. Take a fresh snapshot before retrying.",
                self.allowed.as_secs()
            )));
        }
        #[cfg(not(target_os = "macos"))]
        if Instant::now() >= self.deadline {
            return Err(ToolError::new(
                "The browser tool exceeded its 22-second deadline. Take a fresh snapshot before retrying.",
            ));
        }
        Ok(())
    }

    /// Whether the page is blocked on a JavaScript dialog (also true if the bot's browser is gone).
    pub fn dialog_open(&self) -> bool {
        self.engine
            .tool_view(&self.bot.id)
            .map_or(true, |view| view.dialog.is_some())
    }

    /// Waits `ms` milliseconds, checking the guard every 50.
    pub async fn delay(&self, ms: u64) -> Result<(), ToolError> {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            self.guard()?;
            let left = end.saturating_duration_since(Instant::now());
            self.engine.sleep(left.min(POLL)).await;
            if Instant::now() >= end {
                break;
            }
        }
        self.guard()
    }

    /// One typed DevTools command, bounded to 10 s, ended early by a page dialog or a failed guard, and checked before
    /// and after. A page-script command that did not finish is terminated, so it cannot run on after the tool.
    pub async fn cdp<M: Method>(
        &self,
        tab: &TabHandle,
        params: &M::Params,
    ) -> Result<M::Reply, ToolError> {
        self.guard()?;
        let deadline = Instant::now() + ACTION;
        let call = tab.cdp::<M>(params);
        futures::pin_mut!(call);
        let mut dialog = false;
        let outcome = loop {
            match select(call.as_mut(), self.engine.sleep(POLL)).await {
                // WebView2 words every protocol error "The parameter is incorrect": the method says which call it was.
                Either::Left((reply, _)) => {
                    #[cfg(not(target_os = "macos"))]
                    break reply.map_err(|error| ToolError(format!("{}: {error}", M::NAME)));
                    #[cfg(target_os = "macos")]
                    break reply.map_err(|error| protocol_error(M::NAME, &error.to_string()));
                }
                Either::Right(((), _)) => {
                    if let Err(error) = self.guard() {
                        break Err(error);
                    }
                    if self.dialog_open() {
                        dialog = true;
                        break Err(ToolError::new(
                            "The page opened a dialog. Use browser_handle_dialog before continuing.",
                        ));
                    }
                    if Instant::now() >= deadline {
                        break Err(ToolError::new(
                            "The browser operation timed out. Check for a page dialog, then take a fresh snapshot.",
                        ));
                    }
                }
            }
        };
        match outcome {
            Ok(reply) => {
                self.guard()?;
                Ok(reply)
            }
            Err(error) => {
                // End a running page script before the tool lets go of the page (a dialog needs the page as it is).
                let script = matches!(M::NAME, "Runtime.evaluate" | "Runtime.callFunctionOn");
                if script && !dialog && !self.dialog_open() {
                    self.cleanup::<RuntimeTerminateExecution>(tab, &NoParams {})
                        .await;
                }
                Err(error)
            }
        }
    }

    /// A command whose failure and delay do not matter: it is given half a second and its answer is dropped.
    pub async fn cleanup<M: Method>(&self, tab: &TabHandle, params: &M::Params) {
        let call = tab.cdp::<M>(params);
        futures::pin_mut!(call);
        let _ = select(call.as_mut(), self.engine.sleep(CLEANUP)).await;
    }
}

/// What a failed DevTools command means, said plainly: Google Chrome's errors (`message (-32000)`) are put in words a
/// person can act on and logged as they were; others (the WebKit helper's, the backend's own) are kept.
#[cfg(target_os = "macos")]
fn protocol_error(method: &str, error: &str) -> ToolError {
    let coded = error
        .strip_suffix(')')
        .and_then(|head| head.rsplit_once(" ("))
        .is_some_and(|(_, code)| {
            let digits = code.strip_prefix('-').unwrap_or(code);
            !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
        });
    if !coded {
        return ToolError(format!("{method}: {error}"));
    }
    log::warn!("browser command {method} failed: {error}");
    let lower = error.to_lowercase();
    let said = if lower.contains("no node found at given location") {
        "Nothing is at that point of the page now; take a fresh snapshot and retry."
    } else if [
        "no node with given id",
        "could not find node",
        "detached",
        "cannot find context",
        "does not belong to the document",
        "no node found",
        "node is not an element",
    ]
    .iter()
    .any(|known| lower.contains(known))
    {
        "This element ref is stale: the element is gone or detached. Take a fresh snapshot."
    } else if lower.contains("could not compute box model")
        || lower.contains("could not compute content quads")
    {
        "The element has no visible box."
    } else {
        "The browser could not finish that step; take a fresh snapshot and retry."
    };
    ToolError::new(said)
}

#[cfg(all(test, target_os = "macos"))]
mod protocol_error_tests {
    use super::protocol_error;

    #[test]
    fn chrome_errors_are_said_plainly_and_others_are_kept() {
        let point = protocol_error(
            "DOM.getNodeForLocation",
            "No node found at given location (-32000)",
        );
        assert!(
            !point.0.contains("-32000") && point.0.contains("fresh snapshot"),
            "{}",
            point.0
        );
        let stale = protocol_error("DOM.resolveNode", "No node with given id found (-32000)");
        assert!(stale.0.contains("stale"), "{}", stale.0);
        let kept = protocol_error(
            "DOM.resolveNode",
            "This element ref is stale or belongs to another tab.",
        );
        assert!(kept.0.ends_with("belongs to another tab."), "{}", kept.0);
    }
}
