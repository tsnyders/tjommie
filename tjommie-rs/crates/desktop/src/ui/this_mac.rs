//! "This Mac": a Mac that runs its own daemon (plan M3, L2). Its agents run under the Mac account, so the screens say
//! so once, as a notice, and keep it as a quiet row in Settings and Diagnostics. A Mac paired with a PC (`remote_mac`)
//! and a Windows PC are not "This Mac".

use gpui::{
    AnyElement, App, AppContext as _, IntoElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, div,
};

use crate::semantic::SemanticExt as _;

use crate::ui::primitives::settings_row::SettingsRow;
use crate::ui::shell::{Chrome, pair_pc};
use crate::ui::store;

/// The one-time notice, as plain as the plan words it.
pub(crate) const AGENTS_NOTICE: &str =
    "Agents on this Mac run under your Mac account, with your files. Isolating them is planned.";

/// The quiet row in Settings and Diagnostics.
pub(crate) const ISOLATION_ROW: &str = "Worker isolation: not available on macOS yet";

/// The quiet row for Settings and Diagnostics: the limit, then why. `id` names it for a screen reader and the tests.
pub(crate) fn isolation_row(id: &'static str) -> AnyElement {
    div()
        .semantic(id, Role::Group)
        .aria_label(format!("{ISOLATION_ROW}. {AGENTS_NOTICE}"))
        .child(
            SettingsRow::new(ISOLATION_ROW)
                .description(AGENTS_NOTICE)
                .ruled(),
        )
        .into_any_element()
}

/// How a Mac installs the agents' tools: Claude Code's own installer and Codex's Homebrew cask, neither of which needs
/// Node first (npm is the Windows way).
pub(crate) const CLAUDE_INSTALL: &str = "curl -fsSL https://claude.ai/install.sh | bash";
pub(crate) const CODEX_INSTALL: &str = "brew install --cask codex";

/// Whether this device's own Tjommie is a Mac's: a Mac, on its own host (no saved PC chosen), that found a daemon of its
/// own. The host kind decides, never the client's build (Windows' words must stay as they are).
pub(crate) fn host_is_this_mac(chrome: Chrome, host: Option<&str>, remote_only: bool) -> bool {
    chrome == Chrome::Mac && host.is_none() && !remote_only
}

/// [`host_is_this_mac`] for the window's current host.
pub(crate) fn this_mac(cx: &App) -> bool {
    host_is_this_mac(
        Chrome::of(cx),
        store::state(cx).host.as_deref(),
        pair_pc::remote_only(cx),
    )
}

/// Shows [`AGENTS_NOTICE`] the first time this Mac's own Tjommie opens, and remembers it on this device.
pub(crate) fn announce(cx: &mut App) {
    if !this_mac(cx) {
        return;
    }
    let Some(file) = cx.try_global::<crate::live::DeviceFile>() else {
        return;
    };
    let file = std::sync::Arc::clone(&file.0);
    if file.read().mac_agents_notice_shown {
        return;
    }
    crate::notices::raise(crate::notices::Notice::MacAgents);
    cx.background_spawn(async move {
        if file
            .try_update(|stored| stored.mac_agents_notice_shown = true)
            .is_err()
        {
            log::warn!("Could not remember that the Mac agents notice was shown");
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_mac_on_its_own_host_with_a_daemon_is_this_mac() {
        assert!(host_is_this_mac(Chrome::Mac, None, false));
        // A Mac with no daemon, or looking at a saved PC, is not.
        assert!(!host_is_this_mac(Chrome::Mac, None, true));
        assert!(!host_is_this_mac(Chrome::Mac, Some("pc"), false));
        // Windows is never.
        assert!(!host_is_this_mac(Chrome::Windows, None, false));
    }

    #[test]
    fn the_notice_and_the_row_are_the_plans_words() {
        assert_eq!(
            AGENTS_NOTICE,
            "Agents on this Mac run under your Mac account, with your files. Isolating them is planned."
        );
        assert_eq!(
            ISOLATION_ROW,
            "Worker isolation: not available on macOS yet"
        );
    }
}
