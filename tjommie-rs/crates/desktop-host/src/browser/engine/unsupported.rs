//! macOS has no local bot browser yet (the macOS plan's M3): the Mac watches and drives a Windows PC's bot browsers
//! through their stream. What it needs from here is the engine's shape, so the code that would drive a local browser
//! compiles and `Engine::new` says why nothing opens.
//!
//! None of these types can be made: each holds an `Infallible`. So every method past `Engine::new` is unreachable by
//! construction (`match self.never {}`), not by a check that could be wrong at run time.

use std::convert::Infallible;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::future::LocalBoxFuture;
use protocol::browser::BrowserState;
use protocol::native_browser::{NativeBrowserCommand, NativeBrowserUiCommand};
use protocol::vault::{LoginOrigin, VaultFillTarget};

use super::{
    Actor, BotEvent, Check, EngineConfig, EngineError, HostEvent, Notification, Panel, PruneReport,
    Reply, Shield, ToolView, VaultFinish,
};
use crate::browser::cdp::{CdpError, Method};
use crate::browser::keyboard::Chord;
use crate::browser::{BotIdentity, ComError};
use crate::vault::storage::VaultSecret;

/// What a Mac says when something asks it for a local bot browser.
pub const REFUSAL: &str = "Local browser on macOS is coming in Milestone M3.";

pub struct Engine {
    never: Infallible,
}

impl Engine {
    /// Always refused: there is no WebView2 on macOS.
    pub fn new(
        _config: EngineConfig,
        _events: async_channel::Sender<HostEvent>,
        _notify: async_channel::Sender<Notification>,
    ) -> Result<Rc<Self>, EngineError> {
        Err(EngineError::refused(REFUSAL))
    }

    pub async fn open(self: &Rc<Self>, _bot: &BotIdentity) -> Result<(), EngineError> {
        match self.never {}
    }

    pub fn state(&self, _bot_id: &str, _owner: &str) -> Result<BrowserState, EngineError> {
        match self.never {}
    }

    pub async fn execute(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _command: NativeBrowserCommand,
    ) -> Result<Reply, EngineError> {
        match self.never {}
    }

    pub async fn act(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _command: &NativeBrowserUiCommand,
        _actor: Actor,
        _check: Option<Check<'_>>,
        _owner: &str,
    ) -> Result<BrowserState, EngineError> {
        match self.never {}
    }

    pub async fn mount(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _panel: Option<Panel>,
    ) -> Result<BrowserState, EngineError> {
        match self.never {}
    }

    pub async fn resize(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _width: u32,
        _height: u32,
        _check: Option<Check<'_>>,
    ) -> Result<BrowserState, EngineError> {
        match self.never {}
    }

    pub fn set_panel(&self, _id: &str, _panel: Option<Panel>) -> Result<(), EngineError> {
        match self.never {}
    }

    pub async fn hide_bot(self: &Rc<Self>, _id: &str) {
        match self.never {}
    }

    pub fn set_window_visible(&self, _visible: bool) {
        match self.never {}
    }

    pub async fn apply_event(self: &Rc<Self>, _event: HostEvent) {
        match self.never {}
    }

    pub async fn tick(&self, _now: Instant) {
        match self.never {}
    }

    pub async fn raise_shield(self: &Rc<Self>, _id: &str) -> Shield {
        match self.never {}
    }

    pub fn lower_shield(&self, _id: &str) {
        match self.never {}
    }

    pub async fn capture_preview(&self, _id: &str) -> Result<Vec<u8>, EngineError> {
        match self.never {}
    }

    pub fn focus_app(&self) {
        match self.never {}
    }

    pub fn set_forwarded_chords(&self, _chords: Vec<Chord>) {
        match self.never {}
    }

    pub fn dpi_changed(&self) {
        match self.never {}
    }

    pub fn bot_is_off(&self, _id: &str) -> bool {
        match self.never {}
    }

    pub async fn on_bot_event(self: &Rc<Self>, _event: BotEvent) {
        match self.never {}
    }

    pub async fn on_bot_list(self: &Rc<Self>, _listed: &[(String, bool)]) {
        match self.never {}
    }

    pub async fn daemon_restarted(self: &Rc<Self>) {
        match self.never {}
    }

    pub async fn close_bot(self: &Rc<Self>, _id: &str) -> Result<(), EngineError> {
        match self.never {}
    }

    pub async fn close_all(self: &Rc<Self>) -> Result<(), EngineError> {
        match self.never {}
    }

    pub async fn prune_profiles(
        self: &Rc<Self>,
        _valid_ids: &[String],
    ) -> Result<PruneReport, EngineError> {
        match self.never {}
    }

    pub fn tool_view(&self, _bot_id: &str) -> Result<ToolView, EngineError> {
        match self.never {}
    }

    pub fn tab_ids(&self, _bot_id: &str) -> Vec<String> {
        match self.never {}
    }

    pub fn sleep(&self, _duration: Duration) -> LocalBoxFuture<'static, ()> {
        match self.never {}
    }

    pub async fn automation(
        self: &Rc<Self>,
        _bot: &BotIdentity,
    ) -> Result<AutomationSession, EngineError> {
        match self.never {}
    }

    pub fn vault_destination(
        &self,
        _bot: &BotIdentity,
        _target: &VaultFillTarget,
        _owner: &str,
    ) -> Result<LoginOrigin, EngineError> {
        match self.never {}
    }

    pub async fn begin_vault(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _target: &VaultFillTarget,
        _owner: &str,
        _origin: &LoginOrigin,
        _check: Check<'_>,
    ) -> Result<u64, EngineError> {
        match self.never {}
    }

    pub async fn write_vault(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _epoch: u64,
        _secret: &VaultSecret,
        _check: Check<'_>,
    ) -> Result<(), EngineError> {
        match self.never {}
    }

    pub async fn finish_vault(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _generation: &str,
        _epoch: u64,
        _mode: VaultFinish,
        _check: Check<'_>,
    ) -> Result<(), EngineError> {
        match self.never {}
    }
}

#[derive(Clone)]
pub struct TabHandle {
    never: Infallible,
}

impl TabHandle {
    pub fn id(&self) -> &str {
        match self.never {}
    }

    pub async fn call(&self, _method: &str, _params: &str) -> Result<String, ComError> {
        match self.never {}
    }

    pub async fn navigate(&self, _url: &str) -> Result<bool, ComError> {
        match self.never {}
    }

    pub fn source(&self) -> Result<String, ComError> {
        match self.never {}
    }

    pub fn title(&self) -> Result<String, ComError> {
        match self.never {}
    }

    pub async fn cdp<M: Method>(&self, _params: &M::Params) -> Result<M::Reply, CdpError> {
        match self.never {}
    }

    pub fn is_loading(&self) -> bool {
        match self.never {}
    }

    pub fn intercepts_file_chooser(&self) -> bool {
        match self.never {}
    }

    pub fn note_file_chooser_interception(&self, _on: bool) {
        match self.never {}
    }

    pub fn subscribe(
        &self,
        _events: &[&'static str],
        _sink: Rc<dyn Fn(&'static str, String)>,
    ) -> Result<(), ComError> {
        match self.never {}
    }

    pub fn on_new_document(&self, _on_content: impl FnMut() + 'static) -> Result<(), ComError> {
        match self.never {}
    }
}

pub struct AutomationSession {
    never: Infallible,
}

impl AutomationSession {
    pub fn tab(&self) -> &TabHandle {
        match self.never {}
    }

    pub fn tab_by_id(&self, _id: &str) -> Result<TabHandle, EngineError> {
        match self.never {}
    }

    pub fn finish(self) -> Result<(), EngineError> {
        match self.never {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mac_engine_refuses_to_start_and_says_when_it_comes() {
        let root = std::env::temp_dir().join("tjommie-engine-refusal");
        let config = EngineConfig::new(root, crate::identity::E2E);
        let (events, _) = async_channel::unbounded();
        let (notify, _) = async_channel::unbounded();
        let refused = Engine::new(config, events, notify)
            .err()
            .map(|error| error.to_string());
        assert_eq!(refused.as_deref(), Some(REFUSAL));
    }
}
