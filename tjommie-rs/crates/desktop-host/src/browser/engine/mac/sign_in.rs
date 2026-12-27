//! Signing in to a site that refuses a browser an app controls, as Google does. The bot's Chrome closes, the same profile
//! opens in an ordinary Chrome window that nothing controls, and when the person is done the bot's tabs come back, signed in.

use std::rc::Rc;
use std::time::Duration;

use futures::channel::oneshot;
use futures::future::{Either, select};
use protocol::browser::{BrowserControl, BrowserState};

use super::{Actor, BotIdentity, Engine, EngineError, LOCAL};

/// Chrome writes new cookies to its profile only every 30 seconds, and a sign-in is worth nothing before that.
const COOKIE_WRITE: Duration = Duration::from_secs(31);
/// What the bot hears while its person signs in.
pub(super) const SIGNING_IN: &str = "The person is signing in with Chrome. Wait until they finish.";

impl Engine {
    /// Opens the bot's profile at `urls` in an ordinary Chrome window until the person is done ([`Self::signed_in`]) or
    /// quits that Chrome. Then the bot's browser opens at `urls` again, with the person in control.
    pub async fn sign_in(
        self: &Rc<Self>,
        bot: &BotIdentity,
        urls: Vec<String>,
    ) -> Result<BrowserState, EngineError> {
        if self.signing.borrow().contains_key(&bot.id) {
            return Err(EngineError::refused(SIGNING_IN));
        }
        self.require_control(&bot.id, Actor::Human)?;
        let (done, pressed) = oneshot::channel();
        // Before the browser closes, so no tool opens it again in between.
        self.signing.borrow_mut().insert(bot.id.clone(), Some(done));
        let window = self.sign_in_window(&bot.id, &urls, pressed).await;
        if !self.signing.borrow().contains_key(&bot.id) {
            // The bot was closed or deleted meanwhile.
            return Err(EngineError::NotOpen);
        }
        let reopened = self.open_again(bot, &urls).await;
        self.signing.borrow_mut().remove(&bot.id);
        window?;
        reopened
    }

    /// The person is done in the window of [`Self::sign_in`]. False while no sign-in waits for that.
    pub fn signed_in(&self, id: &str) -> bool {
        let done = self.signing.borrow_mut().get_mut(id).and_then(Option::take);
        done.is_some_and(|done| done.send(()).is_ok())
    }

    async fn sign_in_window(
        self: &Rc<Self>,
        id: &str,
        urls: &[String],
        pressed: oneshot::Receiver<()>,
    ) -> Result<(), EngineError> {
        self.close_pages(id).await?;
        if !self.signing.borrow().contains_key(id) {
            return Err(EngineError::NotOpen);
        }
        let quit = self
            .backend
            .open_window(id, urls)
            .await
            .map_err(EngineError::Refused)?;
        match select(pressed, quit).await {
            // A Chrome the person quits writes everything itself.
            Either::Right((quit, _)) => quit.map_err(EngineError::Refused),
            Either::Left((pressed, quit)) => {
                // Dropped, not pressed: the bot was closed while the window opened, and nothing is worth saving.
                if pressed.is_ok() {
                    select(self.sleep(COOKIE_WRITE), quit).await;
                }
                self.backend
                    .end_window(id)
                    .await
                    .map_err(EngineError::Refused)
            }
        }
    }

    async fn open_again(
        self: &Rc<Self>,
        bot: &BotIdentity,
        urls: &[String],
    ) -> Result<BrowserState, EngineError> {
        let (first, others) = match urls.split_first() {
            Some((first, others)) => (first.clone(), others),
            None => (self.config.start_url.clone(), urls),
        };
        self.open_at(bot, &first).await?;
        for url in others {
            if let Err(error) = self.add_tab(&bot.id, url).await {
                log::warn!("could not open a tab again after a sign-in: {error}");
            }
        }
        self.with_bot(&bot.id, |bot| bot.active = 0)?;
        self.control_open(&bot.id, BrowserControl::Human, LOCAL, true, None)
            .await
    }
}
