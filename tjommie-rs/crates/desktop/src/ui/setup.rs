//! The first-run setup (Phase 3 plan T5.5, M5 review M6; `components/setup/provider-cards.tsx` and the first run of
//! `app/page.tsx`): Claude Code's and Codex's cards side by side, each saying what's missing and offering the one thing
//! that fixes it, then Create your first agent. The Agents screen shows it until the first agent exists (`wanted`), as
//! the TypeScript's home page did: signing in doesn't end it.

use std::borrow::Cow;

use gpui::{
    AnyElement, App, Entity, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, svg,
};
use protocol::accounts::{AccountAttempt, AccountInfo, SignInState};
use protocol::model::{Provider, ProviderSetup};
use protocol::wire::{Empty, ProviderParams, method};

use crate::guard::guarded_async;
use crate::model::accounts::{accounts_of, signs_in_here};
use crate::model::labels::error_text;
use crate::model::setup::{
    CardView, LocalState, SandboxView, SignIn, SignIns, card_view, live_sign_ins, plan_label,
    provider_name, report_of,
};
use crate::model::state::AppState;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::Link;
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::shell::Chrome;
use crate::ui::shell::route::{Navigate as _, Route};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, shadows, theme};

const PROVIDERS: [Provider; 5] = [
    Provider::Claude,
    Provider::Codex,
    Provider::Opencode,
    Provider::Antigravity,
    Provider::Openrouter,
];

const CLAUDE_CODE: &str = "https://claude.com/claude-code";
const NPM: &str = "npm install -g @openai/codex";

/// What this window is doing for the cards (`ProviderCards`' state).
#[derive(Default)]
struct Cards {
    /// Each provider's sign-in in progress.
    signing: SignIns,
    /// The providers whose `setup.signIn` hasn't answered yet: their Sign in waits, so a second click can't open a
    /// second sign-in.
    pending: Vec<Provider>,
    /// The attempts whose cancel hasn't been answered yet: one Cancel is enough.
    cancelling: Vec<String>,
    preparing: bool,
    /// `setup.status` checks both providers, so one check runs for both cards.
    checking: bool,
    /// The last failed request, on its provider's card.
    problem: Option<(Provider, String)>,
}

impl Cards {
    /// The answer to the cancel of `attempt`. That sign-in may be over by now, or another started since: a late answer
    /// touches neither.
    fn cancelled(&mut self, provider: Provider, attempt: &str, done: Result<(), String>) {
        self.cancelling.retain(|each| each != attempt);
        if self
            .signing
            .get(&provider)
            .is_none_or(|sign_in| sign_in.attempt != attempt)
        {
            return;
        }
        match done {
            Ok(()) => {
                self.signing.remove(&provider);
            }
            Err(why) => self.problem = Some((provider, why)),
        }
    }

    /// A new try on `provider`'s card clears its last problem, and only its own.
    fn clear_problem(&mut self, provider: Provider) {
        if self.problem.as_ref().is_some_and(|(at, _)| *at == provider) {
            self.problem = None;
        }
    }
}

fn key_of(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "claude",
        Provider::Codex => "codex",
        Provider::Opencode => "opencode",
        Provider::Antigravity => "antigravity",
        Provider::Openrouter => "openrouter",
        Provider::Unknown => "unknown",
    }
}

/// `provider`'s report, if the check has answered.
fn entry_for(setup: Option<&[ProviderSetup]>, provider: Provider) -> Option<&ProviderSetup> {
    setup?.iter().find(|entry| {
        matches!(
            (entry, provider),
            (ProviderSetup::Claude(_), Provider::Claude)
                | (ProviderSetup::Codex(_), Provider::Codex)
                | (ProviderSetup::Opencode(_), Provider::Opencode)
                | (ProviderSetup::Antigravity(_), Provider::Antigravity)
                | (ProviderSetup::Openrouter(_), Provider::Openrouter)
        )
    })
}

/// Whether the Agents screen shows the first run: until the first agent exists (`app/page.tsx`).
pub fn wanted(state: &AppState) -> bool {
    state.bots.is_empty()
}

/// Whether this is a Mac paired with a PC: what opens a window, keeps a secret or has to be installed does so on that
/// PC, and the screens say so (plan 0.7.S1). Windows keeps 0.7.1's words under this gate, paired or not.
pub(crate) fn remote_mac(cx: &App) -> bool {
    Chrome::of(cx) == Chrome::Mac && store::state(cx).host.is_some()
}

/// What Codex's card says while its sandbox isn't set up, here and in Settings, Accounts.
pub(crate) fn sandbox_needed(remote: bool) -> &'static str {
    if remote {
        "Codex's sandbox isn't set up yet. Codex agents at Own folder need it, and Windows asks for admin permission \
         once, on the host PC's screen. Someone at that PC must approve it."
    } else {
        "Codex's sandbox isn't set up yet. Codex agents at Own folder need it, and Windows asks for admin permission \
         once."
    }
}

/// The first run, in the Agents screen's scroll area: what Tjommie needs, the two cards, and Create your first agent.
pub fn first_run(window: &mut Window, cx: &mut App) -> AnyElement {
    if let Some(import) = crate::ui::import::first_run(window, cx) {
        return import;
    }
    let cards = provider_cards(window, cx);
    let intro = if remote_mac(cx) {
        "Tjommie runs your agents with Claude Code and Codex on the host PC. Sign in to each one once. Tjommie keeps \
         its own sign-in, separate from how you use these tools yourself, and never sees your password."
    } else if crate::ui::this_mac::this_mac(cx) {
        "Tjommie runs your agents with Claude Code and Codex on this Mac. Sign in to each one once. Tjommie keeps its \
         own sign-in, separate from how you use these tools yourself, and never sees your password."
    } else {
        "Tjommie runs your agents with Claude Code and Codex on this PC. Sign in to each one once. Tjommie keeps its \
         own sign-in, separate from how you use these tools yourself, and never sees your password."
    };
    let theme = theme(cx);
    let colors = palette(cx);
    let paragraph = |id: &'static str, text: &'static str, small: bool| {
        div()
            .semantic(id, Role::Paragraph)
            .aria_label(text)
            .type_style(if small {
                &theme.typography.desktop.small
            } else {
                &theme.typography.desktop.ui
            })
            .text_color(hsla(colors.text.secondary))
            .child(text)
    };
    div()
        .mx_auto()
        .w_full()
        .max_w(r(808.))
        .pt(r(theme.space.s24))
        .flex()
        .flex_col()
        .child(
            div()
                .semantic("setup.title", Role::Heading)
                .aria_label("Set up Tjommie")
                .type_style(&theme.typography.desktop.display_m)
                .text_color(hsla(colors.text.primary))
                .child("Set up Tjommie"),
        )
        .child(paragraph("setup.intro", intro, false).mt(r(theme.space.s8)))
        .child(div().mt(r(theme.space.s32)).child(cards))
        .child(
            div().mt(r(theme.space.s40)).flex().child(
                Pill::new("setup.create", "Create your first agent")
                    .variant(PillVariant::Primary)
                    .on_press(|_, cx| cx.navigate(Route::NewBot)),
            ),
        )
        .child(
            paragraph(
                "setup.later",
                "You can sign in to the other one later in Settings.",
                true,
            )
            .mt(r(theme.space.s12)),
        )
        .child(paragraph(
            "setup.more",
            "You can also use OpenCode, Antigravity or OpenRouter: add them in Settings → Accounts.",
            true,
        ))
        .into_any_element()
}

/// Claude Code and Codex side by side (`ProviderCards`), then each other provider that has an account.
pub fn provider_cards(window: &mut Window, cx: &mut App) -> AnyElement {
    let cards = window.use_keyed_state("setup.cards", cx, |_, _| Cards::default());
    let (setup, ended) = {
        let state = store::state(cx);
        (state.setup.clone(), state.sign_ins_ended.clone())
    };
    // Signing in lasts until the daemon reports the provider signed in (or as another account), or says the sign-in
    // ended: a closed window, the time running out or a failed login change nothing else. Once over it stays over.
    let over = match live_sign_ins(&cards.read(cx).signing, &ended, setup.as_deref()) {
        Cow::Owned(live) => Some(live),
        Cow::Borrowed(_) => None,
    };
    if let Some(live) = over {
        cards.update(cx, |cards, _| {
            // A reason about a sign-in that is now over (a cancel that failed) goes with it.
            for provider in PROVIDERS {
                if cards.signing.contains_key(&provider) && !live.contains_key(&provider) {
                    cards.clear_problem(provider);
                }
            }
            cards.signing = live;
        });
    }
    let shown: Vec<AnyElement> = PROVIDERS
        .iter()
        .filter(|provider| {
            // The daemon sends no entry for one of the others until it has an account.
            signs_in_here(**provider) || entry_for(setup.as_deref(), **provider).is_some()
        })
        .map(|provider| card(&cards, *provider, setup.as_deref(), cx))
        .collect();
    div()
        .flex()
        .flex_wrap()
        .gap(r(theme(cx).space.s20))
        .children(shown)
        .into_any_element()
}

/// One provider's card: its name and version, what it says, what it offers, and a failed request's reason.
fn card(
    cards: &Entity<Cards>,
    provider: Provider,
    setup: Option<&[ProviderSetup]>,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let key = key_of(provider);
    let entry = entry_for(setup, provider);
    let local = cards.read(cx);
    let view = card_view(
        entry,
        LocalState {
            signing_in: local.signing.contains_key(&provider),
            preparing: provider == Provider::Codex && local.preparing,
        },
    );
    let (body, actions) = content(
        cards,
        provider,
        &view,
        local.checking,
        local.pending.contains(&provider),
        cx,
    );
    let problem = local
        .problem
        .as_ref()
        .filter(|(at, _)| *at == provider)
        .map(|(_, text)| {
            div()
                .semantic(format!("setup.{key}.problem"), Role::Alert)
                .aria_label(text.clone())
                .mt(r(theme.space.s8))
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.danger.text))
                .child(text.clone())
        });
    let version = entry
        .and_then(report_of)
        .and_then(|report| report.version.clone())
        .filter(|version| !version.is_empty())
        .map(|version| format!("Version {version}"))
        .or_else(|| (view == CardView::NotInstalled).then(|| "Not installed".to_owned()));
    let small = &theme.typography.desktop.small;
    let version: AnyElement = match version {
        Some(text) => div()
            .semantic(format!("setup.{key}.version"), Role::Paragraph)
            .aria_label(text.clone())
            .type_style(small)
            .text_color(hsla(colors.text.secondary))
            .child(text)
            .into_any_element(),
        // As tall as the line, so both cards' text starts at the same height.
        None => div().h(r(small.line_height)).into_any_element(),
    };
    let name = provider_name(provider);
    let header = div()
        .flex()
        .items_center()
        .gap(r(theme.space.s16))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(r(36.))
                .rounded(r(theme.radius.md))
                .bg(hsla(colors.surface.sunk))
                .child(
                    svg()
                        .path(match provider {
                            Provider::Claude => "icons/i/175/sparkles.svg",
                            Provider::Codex => "icons/i/175/terminal.svg",
                            Provider::Opencode => "icons/i/175/terminal.svg",
                            Provider::Antigravity => "icons/i/175/sparkles.svg",
                            Provider::Openrouter => "icons/i/175/terminal.svg",
                            Provider::Unknown => "icons/i/175/sparkles.svg",
                        })
                        .size(r(18.))
                        .text_color(hsla(colors.icon.base)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .semantic(format!("setup.{key}.name"), Role::Heading)
                        .aria_label(name)
                        .type_style(&theme.typography.desktop.ui_strong)
                        .text_color(hsla(colors.text.primary))
                        .child(name),
                )
                .child(version),
        );
    div()
        .semantic(format!("setup.{key}"), Role::Group)
        .aria_label(name)
        .flex()
        .flex_col()
        .flex_grow_1()
        .flex_basis(r(300.))
        .min_h(r(200.))
        .p(r(theme.space.s20))
        .bg(hsla(colors.surface.raised))
        .rounded(r(theme.radius.card))
        .border_t_1()
        .border_color(hsla(colors.overlay.highlight))
        .shadow(shadows(&theme.shadow.light.card))
        .child(header)
        .child(
            div()
                .mt(r(theme.space.s28))
                .flex_1()
                .flex()
                .flex_col()
                .gap(r(theme.space.s4))
                .children(body),
        )
        // As tall as a pill even when it holds only a link, so both cards' last line sits in the same place.
        .children((!actions.is_empty()).then(|| {
            div()
                .mt(r(theme.space.s16))
                .min_h(r(32.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(r(theme.space.s12))
                .children(actions)
        }))
        .children(problem)
        .into_any_element()
}

/// What a card says and offers for its view (`content`). `checking`: a check is running; `requesting`: this card's
/// Sign in hasn't been answered yet.
fn content(
    cards: &Entity<Cards>,
    provider: Provider,
    view: &CardView,
    checking: bool,
    requesting: bool,
    cx: &App,
) -> (Vec<AnyElement>, Vec<AnyElement>) {
    let key = key_of(provider);
    let claude = provider == Provider::Claude;
    let remote = remote_mac(cx);
    // Sign-in and its prompts open on the paired computer, whatever this one runs.
    let paired = store::state(cx).host.is_some();
    let body = |text: String, icon: Option<&'static str>, helper: bool| {
        line(format!("setup.{key}.body"), icon, text, helper, cx)
    };
    let note = |text: String| {
        div()
            .pl(r(theme(cx).space.s24))
            .child(line(format!("setup.{key}.note"), None, text, true, cx))
            .into_any_element()
    };
    let check_again = || {
        let cards = cards.clone();
        Pill::new(format!("setup.{key}.check"), "Check again")
            .disabled(checking)
            .on_press(move |_, cx| check(&cards, provider, cx))
            .into_any_element()
    };
    let sign_in = |label: &'static str| {
        let cards = cards.clone();
        Pill::new(format!("setup.{key}.sign_in"), label)
            .variant(PillVariant::Primary)
            .disabled(requesting)
            .on_press(move |_, cx| start_sign_in(&cards, provider, cx))
            .into_any_element()
    };
    if !signs_in_here(provider) {
        return terminal_content(provider, view, check_again(), &body, cx);
    }
    match view {
        CardView::Checking => (
            vec![body("Checking".into(), Some("loader-circle"), false)],
            Vec::new(),
        ),
        CardView::NotInstalled if claude && crate::ui::this_mac::this_mac(cx) => (
            vec![install_line(
                "claude",
                "Install Claude Code with",
                crate::ui::this_mac::CLAUDE_INSTALL,
                cx,
            )],
            vec![check_again()],
        ),
        CardView::NotInstalled if claude => (
            vec![body(
                if remote {
                    "Install Claude Code on the host PC from claude.com/claude-code, then check again."
                } else {
                    "Install Claude Code from claude.com/claude-code, then check again."
                }
                .into(),
                None,
                true,
            )],
            vec![
                check_again(),
                Link::new("setup.claude.install", "claude.com/claude-code")
                    .quiet()
                    .on_press(|_, _| open(CLAUDE_CODE))
                    .into_any_element(),
            ],
        ),
        CardView::NotInstalled => (vec![install_codex(cx)], vec![check_again()]),
        CardView::Problem { reason } => {
            (vec![body(reason.clone(), None, true)], vec![check_again()])
        }
        CardView::SignedOut => (
            vec![body(
                match (claude, paired) {
                    (true, false) => "Opens Claude's sign-in page in your browser.",
                    (false, false) => "Opens OpenAI's sign-in page in your browser.",
                    (true, true) => "Opens Claude's sign-in page in the host PC's browser.",
                    (false, true) => "Opens OpenAI's sign-in page in the host PC's browser.",
                }
                .into(),
                None,
                true,
            )],
            vec![sign_in(if claude {
                "Sign in to Claude"
            } else {
                "Sign in to Codex"
            })],
        ),
        CardView::SigningIn => {
            let cards = cards.clone();
            // No second try beside it: the host refuses another sign-in while this one waits. Cancel, then Sign in.
            let cancel = Link::new(format!("setup.{key}.cancel"), "Cancel")
                .quiet()
                .on_press(move |_, cx| cancel_sign_in(&cards, provider, cx))
                .into_any_element();
            let waiting = if paired {
                "Finish signing in in the host PC's browser"
            } else {
                "Finish signing in in your browser"
            };
            (
                vec![
                    body(waiting.into(), Some("loader-circle"), false),
                    note("Tjommie notices as soon as you're done.".into()),
                ],
                vec![cancel],
            )
        }
        CardView::SignedIn {
            account,
            plan,
            sandbox,
        } => {
            let mut said = vec![body(
                account.as_ref().map_or_else(
                    || "Signed in".to_owned(),
                    |account| format!("Signed in as {account}"),
                ),
                Some("check"),
                false,
            )];
            said.extend(plan_label(plan.as_deref()).map(note));
            let sandbox_line = |text: &str, icon: Option<&'static str>, helper: bool| {
                div()
                    .mt(r(theme(cx).space.s8))
                    .child(line(
                        format!("setup.{key}.sandbox"),
                        icon,
                        text.to_owned(),
                        helper,
                        cx,
                    ))
                    .into_any_element()
            };
            let mut offered = Vec::new();
            match sandbox {
                Some(SandboxView::Needed) => {
                    said.push(sandbox_line(sandbox_needed(paired), None, true));
                    let cards = cards.clone();
                    offered.push(
                        Pill::new("setup.codex.prepare", "Set up Codex's sandbox")
                            .variant(PillVariant::Primary)
                            .on_press(move |_, cx| prepare(&cards, cx))
                            .into_any_element(),
                    );
                }
                Some(SandboxView::Preparing) => said.push(sandbox_line(
                    if paired {
                        "Setting up Codex's sandbox. Answer the Windows prompt on the host PC."
                    } else {
                        "Setting up Codex's sandbox. Answer the Windows prompt."
                    },
                    Some("loader-circle"),
                    false,
                )),
                Some(SandboxView::Unavailable) => {
                    said.push(sandbox_line(
                        "Tjommie couldn't check Codex's sandbox, so Codex agents at Own folder can't run yet.",
                        None,
                        true,
                    ));
                    offered.push(check_again());
                }
                Some(SandboxView::Ready) | None => {}
            }
            if paired {
                said.push(
                    div()
                        .mt(r(theme(cx).space.s8))
                        .child(line(
                            format!("setup.{key}.signin_note"),
                            None,
                            "Use a different account opens sign-in in the host PC's browser.".to_owned(),
                            true,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            // ponytail: hidden while a sign-in request is on its way (Link has no unavailable state); it lasts only
            // until the daemon answers, and then the card is signing in.
            if !requesting {
                let cards = cards.clone();
                offered.push(
                    Link::new(
                        format!("setup.{key}.other_account"),
                        "Use a different account",
                    )
                    .on_press(move |_, cx| start_sign_in(&cards, provider, cx))
                    .into_any_element(),
                );
            }
            (said, offered)
        }
    }
}

/// A card of a provider that signs in by itself, in a terminal, or with a key: only Check again is offered. The
/// daemon's words are shown as they are; "Sign-in not checked" comes with a signed-in report.
fn terminal_content(
    provider: Provider,
    view: &CardView,
    check_again: AnyElement,
    body: &dyn Fn(String, Option<&'static str>, bool) -> AnyElement,
    cx: &App,
) -> (Vec<AnyElement>, Vec<AnyElement>) {
    let state = store::state(cx);
    let error = entry_for(state.setup.as_deref(), provider)
        .and_then(report_of)
        .and_then(|report| report.error.clone())
        .filter(|error| !error.is_empty());
    match view {
        CardView::Checking => (
            vec![body("Checking".into(), Some("loader-circle"), false)],
            Vec::new(),
        ),
        CardView::NotInstalled => {
            // OpenRouter runs through OpenCode.
            let (program, address) = if provider == Provider::Antigravity {
                ("Antigravity", "antigravity.google/docs/cli/install")
            } else {
                ("OpenCode", "opencode.ai/docs")
            };
            let on_host = if remote_mac(cx) {
                " on the host PC"
            } else {
                ""
            };
            let link = Link::new(format!("setup.{}.install", key_of(provider)), address)
                .quiet()
                .on_press(move |_, _| open(&format!("https://{address}")))
                .into_any_element();
            let text = format!("Install {program}{on_host} from {address}, then check again.");
            (vec![body(text, None, true)], vec![check_again, link])
        }
        CardView::SignedIn { .. } if error.is_none() => (
            vec![body("Signed in".into(), Some("check"), false)],
            Vec::new(),
        ),
        _ => (
            vec![body(
                error.unwrap_or_else(|| "Not signed in.".into()),
                None,
                true,
            )],
            vec![check_again],
        ),
    }
}

/// One line of a card, read as `id`, after `icon` when it has one (`Line`); a helper line is smaller and quieter.
fn line(
    id: String,
    icon: Option<&'static str>,
    text: String,
    helper: bool,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let (style, color) = if helper {
        (&theme.typography.desktop.small, colors.text.secondary)
    } else {
        (&theme.typography.desktop.ui, colors.text.primary)
    };
    let text = SharedString::from(text);
    div()
        .semantic(id, Role::Paragraph)
        .aria_label(text.clone())
        .flex()
        .items_center()
        .gap(r(theme.space.s8))
        .type_style(style)
        .text_color(hsla(color))
        // ponytail: the loader stands still, as Accounts' does; spinners are kept for tools and connections.
        .children(icon.map(|icon| {
            svg()
                .path(format!("icons/i/175/{icon}.svg"))
                .size(r(16.))
                .flex_none()
                .text_color(hsla(colors.icon.base))
        }))
        .child(div().flex_1().min_w_0().child(text))
        .into_any_element()
}

/// Codex's install line: on a Mac's own Tjommie its Homebrew cask, elsewhere npm.
fn install_codex(cx: &App) -> AnyElement {
    if crate::ui::this_mac::this_mac(cx) {
        return install_line(
            "codex",
            "Install Codex with",
            crate::ui::this_mac::CODEX_INSTALL,
            cx,
        );
    }
    let lead = if remote_mac(cx) {
        "Install Codex on the host PC with"
    } else {
        "Install Codex with"
    };
    install_line("codex", lead, NPM, cx)
}

/// A provider's install line, with its command in the code face.
fn install_line(key: &str, lead: &'static str, command: &'static str, cx: &App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    div()
        .semantic(format!("setup.{key}.body"), Role::Paragraph)
        .aria_label(format!("{lead} {command}, then check again."))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(r(theme.space.s4))
        .type_style(&theme.typography.desktop.small)
        .text_color(hsla(colors.text.secondary))
        .child(lead)
        .child(
            div()
                .px(r(theme.space.s4))
                .rounded(r(theme.radius.xs))
                .bg(hsla(colors.surface.sunk))
                .type_style(&theme.typography.desktop.code)
                .text_color(hsla(colors.text.primary))
                .child(command),
        )
        .child(", then check again.")
        .into_any_element()
}

/// Opens a web page in the default browser; one that can't open is only logged, as Settings' About does.
fn open(url: &str) {
    if let Err(why) = desktop_host::links::open_external(url) {
        log::warn!("Setup: a link did not open ({why})");
    }
}

/// Starts `provider`'s sign-in (`signIn`): the daemon opens its page in the browser. The daemon can take seconds to
/// answer (Codex starts its app server first); until then this card's Sign in waits.
fn start_sign_in(cards: &Entity<Cards>, provider: Provider, cx: &mut App) {
    let since = entry_for(store::state(cx).setup.as_deref(), provider).cloned();
    cards.update(cx, |cards, cx| {
        cards.pending.push(provider);
        cards.clear_problem(provider);
        cx.notify();
    });
    let call = store::request::<method::SetupSignIn>(cx, ProviderParams { provider });
    after(
        cards,
        "start a provider's sign-in",
        call,
        move |cards, done| {
            cards.pending.retain(|each| *each != provider);
            match done {
                Ok(started) => {
                    cards.signing.insert(
                        provider,
                        SignIn {
                            since,
                            attempt: started.attempt,
                        },
                    );
                }
                Err(why) => cards.problem = Some((provider, why)),
            }
        },
        cx,
    );
}

/// Whether `account` is the one waiting on `attempt`.
fn waits_on(account: &AccountInfo, attempt: &str) -> bool {
    account
        .sign_in
        .as_ref()
        .is_some_and(|sign_in| sign_in.state == SignInState::Waiting && sign_in.attempt == attempt)
}

/// Cancel (`accounts.cancelSignIn`): the host ends the waiting sign-in, so Sign in works again at once. The card keeps
/// waiting until it has, and says why if it couldn't.
fn cancel_sign_in(cards: &Entity<Cards>, provider: Provider, cx: &mut App) {
    let local = cards.read(cx);
    let Some(attempt) = local
        .signing
        .get(&provider)
        .map(|sign_in| sign_in.attempt.clone())
    else {
        return;
    };
    if local.cancelling.contains(&attempt) {
        return;
    }
    // The account waiting on the attempt; before its list says so, the default one, which `setup.signIn` signs in.
    let id = store::state(cx).accounts.as_deref().and_then(|accounts| {
        accounts
            .iter()
            .find(|account| waits_on(account, &attempt))
            .or_else(|| accounts_of(accounts, provider).first().copied())
            .map(|account| account.id.clone())
    });
    let Some(id) = id else {
        // A host from before accounts has none to name: the card only lets go.
        cards.update(cx, |cards, cx| {
            cards.signing.remove(&provider);
            cx.notify();
        });
        return;
    };
    cards.update(cx, |cards, cx| {
        cards.cancelling.push(attempt.clone());
        cards.clear_problem(provider);
        cx.notify();
    });
    let params = AccountAttempt {
        id,
        attempt: attempt.clone(),
    };
    let cancel = store::request::<method::AccountsCancelSignIn>(cx, params);
    let list = store::request::<method::AccountsList>(cx, Empty {});
    let asked = attempt.clone();
    let call = async move {
        let Err(why) = cancel.await else {
            return Ok(());
        };
        // The host also refuses when nothing waits any more (the sign-in finished or ran out, or the host restarted):
        // ask it which it was.
        match list.await {
            Ok(accounts) if !accounts.iter().any(|account| waits_on(account, &asked)) => Ok(()),
            _ => Err(why),
        }
    };
    after(
        cards,
        "cancel a provider's sign-in",
        call,
        move |cards, done| cards.cancelled(provider, &attempt, done),
        cx,
    );
}

/// Sets up Codex's sandbox (`prepare`): Windows asks for admin permission once.
fn prepare(cards: &Entity<Cards>, cx: &mut App) {
    cards.update(cx, |cards, cx| {
        cards.preparing = true;
        cards.clear_problem(Provider::Codex);
        cx.notify();
    });
    let call = store::request::<method::SetupPrepareCodexSandbox>(cx, Empty {});
    after(
        cards,
        "set up Codex's sandbox",
        call,
        |cards, done| {
            cards.preparing = false;
            if let Err(why) = done {
                cards.problem = Some((Provider::Codex, why));
            }
        },
        cx,
    );
}

/// Check again (`checkAgain`): `setup.status` runs both CLIs' checks, so only this button asks for it. A failure shows
/// on the card that asked.
fn check(cards: &Entity<Cards>, provider: Provider, cx: &mut App) {
    cards.update(cx, |cards, cx| {
        cards.checking = true;
        cards.clear_problem(provider);
        cx.notify();
    });
    let call = store::request::<method::SetupStatus>(cx, Empty {});
    after(
        cards,
        "check the providers again",
        call,
        move |cards, done| {
            cards.checking = false;
            if let Err(why) = done {
                cards.problem = Some((provider, why));
            }
        },
        cx,
    );
}

/// Waits for `call`, then hands `then` its answer (a failure as words) and redraws the cards.
fn after<T: 'static, E: std::fmt::Display + 'static>(
    cards: &Entity<Cards>,
    what: &'static str,
    call: impl Future<Output = Result<T, E>> + 'static,
    then: impl FnOnce(&mut Cards, Result<T, String>) + 'static,
    cx: &mut App,
) {
    let cards = cards.downgrade();
    cx.spawn(async move |cx| {
        guarded_async(what, async move {
            let done = call.await.map_err(|error| error_text(&error));
            cx.update(|cx| {
                let _ = cards.update(cx, |cards, cx| {
                    then(cards, done);
                    cx.notify();
                });
            });
        })
        .await;
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use gpui::{
        App, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
        PlatformInput, Point, TestAppContext, VisualTestContext, Window,
    };
    use protocol::accounts::{AccountInfo, SignInStart};
    use protocol::model::{
        BotState, CodexSandboxReadiness, CodexSetup, Provider, ProviderSetup, SetupFields,
    };
    use protocol::wire::{Empty, SetupSignInEnded, method};
    use serde_json::{Value, json};

    use super::wanted;
    use crate::model::setup::SignIn;
    use crate::model::testing::FakeRpc;
    use crate::ui::shell::Chrome;
    use crate::ui::testing::{bot, click, draw, node, state, text};

    /// An installed, signed-out report, then `edit`ed. Invented versions and accounts.
    fn fields(version: &str, edit: impl FnOnce(&mut SetupFields)) -> SetupFields {
        let mut fields = SetupFields {
            installed: true,
            version: Some(version.to_owned()),
            signed_in: false,
            account: None,
            plan: None,
            error: None,
        };
        edit(&mut fields);
        fields
    }

    fn claude(edit: impl FnOnce(&mut SetupFields)) -> ProviderSetup {
        ProviderSetup::Claude(fields("2.1.280", edit))
    }

    fn codex(sandbox: CodexSandboxReadiness, edit: impl FnOnce(&mut SetupFields)) -> ProviderSetup {
        ProviderSetup::Codex(CodexSetup {
            setup: fields("0.157.1", edit),
            sandbox,
        })
    }

    fn missing(fields: &mut SetupFields) {
        fields.installed = false;
        fields.version = None;
    }

    /// The two cards alone, over the store's fake with `setup`. Returns the window and the calls made.
    fn cards(
        cx: &mut TestAppContext,
        setup: Vec<ProviderSetup>,
        rpc: FakeRpc,
    ) -> (&mut VisualTestContext, Arc<FakeRpc>) {
        let mut connected = state(vec![], vec![], vec![]);
        connected.setup = Some(setup);
        let calls = cx.update(|cx| crate::ui::store::fake(cx, connected, rpc));
        let cx = crate::ui::primitives::test_window(cx, super::provider_cards);
        draw(cx);
        (cx, calls)
    }

    fn asked(calls: &FakeRpc, method: &str) -> Vec<Value> {
        calls
            .calls()
            .into_iter()
            .filter(|(name, _)| *name == method)
            .map(|(_, params)| params)
            .collect()
    }

    fn started() -> FakeRpc {
        FakeRpc::new().on::<method::SetupSignIn>(|_| {
            Ok(SignInStart {
                url: None,
                attempt: "attempt-1".into(),
            })
        })
    }

    /// A click as the platform delivers it, without running what it starts: the frame after it is drawn before any
    /// answer comes back.
    fn press_at(position: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let (modifiers, button) = (Modifiers::default(), MouseButton::Left);
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button,
                position,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button,
                position,
                modifiers,
                click_count: 1,
            }),
            cx,
        );
    }

    /// `provider-cards`: a signed-out provider says where Sign in goes, a missing one how to install it; Sign in asks
    /// the daemon for that provider's sign-in.
    #[gpui::test]
    fn a_signed_out_and_a_missing_provider_say_so_and_sign_in_asks_for_that_one(
        cx: &mut TestAppContext,
    ) {
        let (cx, calls) = cards(
            cx,
            vec![
                claude(|_| {}),
                codex(CodexSandboxReadiness::NotConfigured, missing),
            ],
            started(),
        );
        assert_eq!(text("setup.claude.version"), "Version 2.1.280");
        assert_eq!(
            text("setup.claude.body"),
            "Opens Claude's sign-in page in your browser."
        );
        assert_eq!(text("setup.claude.sign_in"), "Sign in to Claude");
        assert_eq!(text("setup.codex.version"), "Not installed");
        // A test window takes its build's platform's chrome: a Mac's own Tjommie suggests Homebrew.
        let install = if cfg!(target_os = "macos") {
            "brew install --cask codex"
        } else {
            "npm install -g"
        };
        assert!(
            text("setup.codex.body").contains(install),
            "{}",
            text("setup.codex.body")
        );
        assert!(node("setup.codex.check").is_some(), "Check again");
        assert!(
            node("setup.codex.sign_in").is_none(),
            "nothing to sign in to yet"
        );
        click(cx, "setup.claude.sign_in");
        assert_eq!(
            asked(&calls, "setup.signIn"),
            [json!({ "provider": "claude" })]
        );
    }

    /// While signing in, the card says to finish in the browser; Cancel puts it back.
    #[gpui::test]
    fn signing_in_says_to_finish_in_the_browser_and_cancel_puts_it_back(cx: &mut TestAppContext) {
        let (cx, _) = cards_with_accounts(
            cx,
            vec![claude(|_| {}), codex(CodexSandboxReadiness::Ready, |_| {})],
            accounts(),
            started().on::<method::AccountsCancelSignIn>(|_| Ok(Empty {})),
        );
        click(cx, "setup.claude.sign_in");
        draw(cx);
        assert_eq!(
            text("setup.claude.body"),
            "Finish signing in in your browser"
        );
        assert_eq!(
            text("setup.claude.note"),
            "Tjommie notices as soon as you're done."
        );
        assert!(
            node("setup.claude.sign_in").is_none(),
            "the host refuses a second sign-in while this one waits, so none is offered"
        );
        assert_eq!(
            text("setup.codex.body"),
            "Opens OpenAI's sign-in page in your browser.",
            "the other card is untouched"
        );
        click(cx, "setup.claude.cancel");
        assert_eq!(
            text("setup.claude.body"),
            "Opens Claude's sign-in page in your browser."
        );
        assert_eq!(text("setup.claude.sign_in"), "Sign in to Claude");
    }

    /// A request that fails says why on its own card only, and the card can be tried again.
    #[gpui::test]
    fn a_failed_request_says_why_on_that_card(cx: &mut TestAppContext) {
        let rpc = FakeRpc::new().on::<method::SetupSignIn>(|_| {
            Err(client::RpcError::Daemon {
                code: protocol::ErrorCode::Internal,
                message: "The sign-in could not start".into(),
            })
        });
        let (cx, _) = cards(
            cx,
            vec![claude(|_| {}), codex(CodexSandboxReadiness::Ready, |_| {})],
            rpc,
        );
        click(cx, "setup.claude.sign_in");
        assert_eq!(text("setup.claude.problem"), "The sign-in could not start");
        assert!(
            node("setup.codex.problem").is_none(),
            "only on the card that asked"
        );
        assert_eq!(
            text("setup.claude.body"),
            "Opens Claude's sign-in page in your browser.",
            "still signed out"
        );
        assert!(
            node("setup.claude.sign_in").is_some_and(|node| node.enabled),
            "Sign in can be tried again"
        );
    }

    /// Signed in says as whom and on which plan. Codex's sandbox that isn't set up offers Set up, which asks the daemon.
    #[gpui::test]
    fn signed_in_says_as_whom_and_codex_offers_its_sandbox(cx: &mut TestAppContext) {
        let signed_in = |fields: &mut SetupFields| {
            fields.signed_in = true;
            fields.account = Some("fixture-codex".into());
        };
        let ready = codex(CodexSandboxReadiness::Ready, signed_in);
        let rpc = FakeRpc::new().on::<method::SetupPrepareCodexSandbox>(move |_| Ok(ready.clone()));
        let claude_in = claude(|fields| {
            fields.signed_in = true;
            fields.account = Some("fixture-account".into());
            fields.plan = Some("max".into());
        });
        let (cx, calls) = cards(
            cx,
            vec![
                claude_in,
                codex(CodexSandboxReadiness::NotConfigured, signed_in),
            ],
            rpc,
        );
        assert_eq!(text("setup.claude.body"), "Signed in as fixture-account");
        assert_eq!(text("setup.claude.note"), "Max plan");
        assert!(
            node("setup.claude.other_account").is_some(),
            "Use a different account"
        );
        assert!(
            node("setup.claude.sandbox").is_none(),
            "Claude has no sandbox"
        );
        assert!(text("setup.codex.sandbox").contains("sandbox isn't set up yet"));
        click(cx, "setup.codex.prepare");
        assert_eq!(asked(&calls, "setup.prepareCodexSandbox").len(), 1);
        assert!(node("setup.codex.problem").is_none());
    }

    /// Check again asks for a fresh check, and it's unavailable on both cards until the check answers.
    #[gpui::test]
    fn check_again_asks_for_a_check_and_waits_for_it(cx: &mut TestAppContext) {
        let rpc = FakeRpc::new().on::<method::SetupStatus>(|_| Ok(Vec::new()));
        let failed = claude(|fields| fields.error = Some("The check failed".into()));
        let (cx, calls) = cards(
            cx,
            vec![failed, codex(CodexSandboxReadiness::NotConfigured, missing)],
            rpc,
        );
        assert_eq!(text("setup.claude.body"), "The check failed");
        // The click and the frame after it, before the daemon's answer is read.
        let at = cx
            .debug_bounds("setup.claude.check")
            .expect("Check again")
            .center();
        cx.update(|window, cx| {
            press_at(at, window, cx);
            window.draw(cx).clear(cx);
        });
        assert!(
            !node("setup.claude.check").unwrap().enabled,
            "unavailable while it runs"
        );
        assert!(
            !node("setup.codex.check").unwrap().enabled,
            "on both cards: one check runs both"
        );
        draw(cx);
        assert_eq!(asked(&calls, "setup.status").len(), 1);
        assert!(
            node("setup.claude.check").unwrap().enabled,
            "available again once it answered"
        );
    }

    /// The first run under `chrome`, on the paired PC `host` or this computer's own Tjommie.
    fn first_run_as<'a>(
        cx: &'a mut TestAppContext,
        chrome: Chrome,
        host: Option<&str>,
        setup: Vec<ProviderSetup>,
        rpc: FakeRpc,
    ) -> (&'a mut VisualTestContext, Arc<FakeRpc>) {
        cx.update(|cx| cx.set_global(chrome));
        let mut connected = state(vec![], vec![], vec![]);
        connected.setup = Some(setup);
        connected.host = host.map(str::to_owned);
        let calls = cx.update(|cx| crate::ui::store::fake(cx, connected, rpc));
        let cx = crate::ui::primitives::test_window(cx, super::first_run);
        draw(cx);
        (cx, calls)
    }

    /// Claude Code signed out and Codex not installed.
    fn signed_out_and_missing() -> Vec<ProviderSetup> {
        vec![
            claude(|_| {}),
            codex(CodexSandboxReadiness::NotConfigured, missing),
        ]
    }

    /// Claude Code not installed and Codex signed out.
    fn missing_and_signed_out() -> Vec<ProviderSetup> {
        vec![
            ProviderSetup::Claude(fields("", missing)),
            codex(CodexSandboxReadiness::Ready, |_| {}),
        ]
    }

    /// Both signed in, Codex's sandbox not set up.
    fn signed_in_without_sandbox() -> Vec<ProviderSetup> {
        let signed_in = |fields: &mut SetupFields| {
            fields.signed_in = true;
            fields.account = Some("fixture-account".into());
        };
        vec![
            claude(signed_in),
            codex(CodexSandboxReadiness::NotConfigured, signed_in),
        ]
    }

    fn preparing_rpc() -> FakeRpc {
        let ready = codex(CodexSandboxReadiness::Ready, |fields| {
            fields.signed_in = true
        });
        FakeRpc::new().on::<method::SetupPrepareCodexSandbox>(move |_| Ok(ready.clone()))
    }

    /// What Codex's card says between the press on Set up and the host's answer.
    fn preparing_line(cx: &mut VisualTestContext) -> String {
        let at = cx
            .debug_bounds("setup.codex.prepare")
            .expect("Set up Codex's sandbox")
            .center();
        cx.update(|window, cx| {
            press_at(at, window, cx);
            window.draw(cx).clear(cx);
        });
        text("setup.codex.sandbox")
    }

    /// Plan 0.7.S1: a Mac paired with a PC with no agents yet reaches the first run, which says every step is the PC's.
    #[gpui::test]
    fn a_mac_remotes_first_run_says_the_host_pc_runs_the_agents(cx: &mut TestAppContext) {
        first_run_as(
            cx,
            Chrome::Mac,
            Some("pc-1"),
            signed_out_and_missing(),
            started(),
        );
        assert_eq!(
            text("setup.intro"),
            "Tjommie runs your agents with Claude Code and Codex on the host PC. Sign in to each one once. Tjommie keeps its own sign-in, separate from how you use these tools yourself, and never sees your password."
        );
        assert_eq!(
            text("setup.claude.body"),
            "Opens Claude's sign-in page in the host PC's browser."
        );
        assert_eq!(
            text("setup.codex.body"),
            "Install Codex on the host PC with npm install -g @openai/codex, then check again."
        );
    }

    #[gpui::test]
    fn a_mac_remotes_first_run_says_where_to_install_claude_code(cx: &mut TestAppContext) {
        first_run_as(
            cx,
            Chrome::Mac,
            Some("pc-1"),
            missing_and_signed_out(),
            started(),
        );
        assert_eq!(
            text("setup.claude.body"),
            "Install Claude Code on the host PC from claude.com/claude-code, then check again."
        );
        assert_eq!(
            text("setup.codex.body"),
            "Opens OpenAI's sign-in page in the host PC's browser."
        );
    }

    /// The host refuses a second sign-in while one waits, and its page is on the PC: a paired Mac offers only Cancel.
    #[gpui::test]
    fn a_mac_remotes_waiting_sign_in_offers_no_second_try(cx: &mut TestAppContext) {
        let (cx, calls) = first_run_as(
            cx,
            Chrome::Mac,
            Some("pc-1"),
            signed_out_and_missing(),
            started(),
        );
        click(cx, "setup.claude.sign_in");
        draw(cx);
        assert_eq!(asked(&calls, "setup.signIn").len(), 1);
        assert_eq!(
            text("setup.claude.body"),
            "Finish signing in in the host PC's browser"
        );
        assert!(node("setup.claude.sign_in").is_none());
        assert!(node("setup.claude.cancel").is_some());
    }

    #[gpui::test]
    fn a_mac_remotes_first_run_says_where_sign_in_and_the_sandbox_prompt_open(
        cx: &mut TestAppContext,
    ) {
        let (cx, _) = first_run_as(
            cx,
            Chrome::Mac,
            Some("pc-1"),
            signed_in_without_sandbox(),
            preparing_rpc(),
        );
        for key in ["claude", "codex"] {
            assert_eq!(
                text(&format!("setup.{key}.signin_note")),
                "Use a different account opens sign-in in the host PC's browser."
            );
        }
        assert_eq!(
            text("setup.codex.sandbox"),
            "Codex's sandbox isn't set up yet. Codex agents at Own folder need it, and Windows asks for admin permission once, on the host PC's screen. Someone at that PC must approve it."
        );
        assert_eq!(
            preparing_line(cx),
            "Setting up Codex's sandbox. Answer the Windows prompt on the host PC."
        );
    }

    /// Windows paired with another PC: sign-in opens on that PC, and the card says so. The other words are 0.7.1's
    /// (`c29756e`). No second try, which is refused.
    #[gpui::test]
    fn a_windows_clients_first_run_says_sign_in_opens_on_the_host_pc(cx: &mut TestAppContext) {
        let (cx, _) = first_run_as(
            cx,
            Chrome::Windows,
            Some("pc-1"),
            signed_out_and_missing(),
            started(),
        );
        assert_eq!(
            text("setup.intro"),
            "Tjommie runs your agents with Claude Code and Codex on this PC. Sign in to each one once. Tjommie keeps its own sign-in, separate from how you use these tools yourself, and never sees your password."
        );
        assert_eq!(
            text("setup.claude.body"),
            "Opens Claude's sign-in page in the host PC's browser."
        );
        assert_eq!(
            text("setup.codex.body"),
            "Install Codex with npm install -g @openai/codex, then check again."
        );
        click(cx, "setup.claude.sign_in");
        draw(cx);
        assert_eq!(
            text("setup.claude.body"),
            "Finish signing in in the host PC's browser"
        );
        assert!(node("setup.claude.sign_in").is_none());
        assert!(node("setup.claude.cancel").is_some());
    }

    #[gpui::test]
    fn a_windows_client_keeps_071s_install_line_and_names_the_host_pc_for_codex_sign_in(
        cx: &mut TestAppContext,
    ) {
        first_run_as(
            cx,
            Chrome::Windows,
            Some("pc-1"),
            missing_and_signed_out(),
            started(),
        );
        assert_eq!(
            text("setup.claude.body"),
            "Install Claude Code from claude.com/claude-code, then check again."
        );
        assert_eq!(
            text("setup.codex.body"),
            "Opens OpenAI's sign-in page in the host PC's browser."
        );
    }

    #[gpui::test]
    fn a_windows_clients_first_run_says_the_sandbox_prompt_opens_on_the_host_pc(
        cx: &mut TestAppContext,
    ) {
        let (cx, _) = first_run_as(
            cx,
            Chrome::Windows,
            Some("pc-1"),
            signed_in_without_sandbox(),
            preparing_rpc(),
        );
        for key in ["claude", "codex"] {
            assert_eq!(
                text(&format!("setup.{key}.signin_note")),
                "Use a different account opens sign-in in the host PC's browser."
            );
        }
        assert_eq!(
            text("setup.codex.sandbox"),
            "Codex's sandbox isn't set up yet. Codex agents at Own folder need it, and Windows asks for admin permission once, on the host PC's screen. Someone at that PC must approve it."
        );
        assert_eq!(
            preparing_line(cx),
            "Setting up Codex's sandbox. Answer the Windows prompt on the host PC."
        );
    }

    /// A Windows computer's own window keeps 0.7.1's words (`c29756e`) for where sign-in opens.
    #[gpui::test]
    fn a_windows_computers_own_first_run_keeps_071s_sign_in_lines(cx: &mut TestAppContext) {
        first_run_as(
            cx,
            Chrome::Windows,
            None,
            signed_out_and_missing(),
            started(),
        );
        assert_eq!(
            text("setup.claude.body"),
            "Opens Claude's sign-in page in your browser."
        );
    }

    #[gpui::test]
    fn a_windows_computers_own_first_run_keeps_071s_codex_sign_in_line(cx: &mut TestAppContext) {
        first_run_as(
            cx,
            Chrome::Windows,
            None,
            missing_and_signed_out(),
            started(),
        );
        assert_eq!(
            text("setup.codex.body"),
            "Opens OpenAI's sign-in page in your browser."
        );
    }

    #[gpui::test]
    fn a_windows_computers_own_first_run_keeps_071s_sandbox_lines(cx: &mut TestAppContext) {
        let (cx, _) = first_run_as(
            cx,
            Chrome::Windows,
            None,
            signed_in_without_sandbox(),
            preparing_rpc(),
        );
        assert!(node("setup.claude.signin_note").is_none());
        assert!(node("setup.codex.signin_note").is_none());
        assert_eq!(
            text("setup.codex.sandbox"),
            "Codex's sandbox isn't set up yet. Codex agents at Own folder need it, and Windows asks for admin permission once."
        );
        assert_eq!(
            preparing_line(cx),
            "Setting up Codex's sandbox. Answer the Windows prompt."
        );
    }

    /// A Mac's own Tjommie suggests each tool's own Mac installer, not npm.
    #[gpui::test]
    fn a_macs_own_first_run_suggests_codexs_cask(cx: &mut TestAppContext) {
        first_run_as(cx, Chrome::Mac, None, signed_out_and_missing(), started());
        assert_eq!(
            text("setup.codex.body"),
            "Install Codex with brew install --cask codex, then check again."
        );
    }

    #[gpui::test]
    fn a_macs_own_first_run_suggests_claudes_installer(cx: &mut TestAppContext) {
        first_run_as(cx, Chrome::Mac, None, missing_and_signed_out(), started());
        assert_eq!(
            text("setup.claude.body"),
            "Install Claude Code with curl -fsSL https://claude.ai/install.sh | bash, then check again."
        );
    }

    /// A Mac's own Tjommie (no paired PC) is This Mac: its first run says so, and names no host PC.
    #[gpui::test]
    fn a_macs_own_first_run_has_no_host_words(cx: &mut TestAppContext) {
        first_run_as(
            cx,
            Chrome::Mac,
            None,
            signed_in_without_sandbox(),
            preparing_rpc(),
        );
        assert!(text("setup.intro").contains("on this Mac."));
        assert!(!text("setup.intro").contains("PC"));
        assert!(node("setup.claude.signin_note").is_none());
        assert!(!text("setup.codex.sandbox").contains("host PC"));
    }

    /// An account of `provider`, signing in on `waiting` when given. Invented ids.
    fn account(id: &str, provider: &str, is_default: bool, waiting: Option<&str>) -> AccountInfo {
        serde_json::from_value(json!({
            "id": id, "provider": provider, "label": id, "kind": "subscription", "isDefault": is_default,
            "isFallback": false, "spendingCapUsd": null, "createdAt": "2026-10-01T00:00:00.000Z",
            "hasCredential": false, "setup": null, "limits": [],
            "signIn": waiting.map(|attempt| json!({ "attempt": attempt, "state": "waiting" })),
            "spending": { "knownUsd": 0, "unknownRows": 0, "capUsd": null, "blocked": false }
        }))
        .unwrap()
    }

    /// Each provider's default account, and a second Claude account listed first.
    fn accounts() -> Vec<AccountInfo> {
        vec![
            account("claude-spare", "claude", false, None),
            account("claude-main", "claude", true, None),
            account("codex-main", "codex", true, None),
        ]
    }

    fn cards_with_accounts(
        cx: &mut TestAppContext,
        setup: Vec<ProviderSetup>,
        accounts: Vec<AccountInfo>,
        rpc: FakeRpc,
    ) -> (&mut VisualTestContext, Arc<FakeRpc>) {
        let mut connected = state(vec![], vec![], vec![]);
        connected.setup = Some(setup);
        connected.accounts = Some(accounts);
        let calls = cx.update(|cx| crate::ui::store::fake(cx, connected, rpc));
        let cx = crate::ui::primitives::test_window(cx, super::provider_cards);
        draw(cx);
        (cx, calls)
    }

    fn both_signed_out() -> Vec<ProviderSetup> {
        vec![claude(|_| {}), codex(CodexSandboxReadiness::Ready, |_| {})]
    }

    fn refused(message: &str) -> client::RpcError {
        client::RpcError::Daemon {
            code: protocol::ErrorCode::BadState,
            message: message.into(),
        }
    }

    /// A host as the daemon behaves: it refuses a sign-in while one waits, until that attempt is cancelled.
    fn one_attempt_host() -> FakeRpc {
        let waiting = Arc::new(Mutex::new(None::<String>));
        let mut made = 0;
        let (starts, cancels) = (Arc::clone(&waiting), waiting);
        FakeRpc::new()
            .on::<method::SetupSignIn>(move |_| {
                let mut waiting = starts.lock().unwrap();
                if waiting.is_some() {
                    return Err(refused("Sign-in is already waiting for this account."));
                }
                made += 1;
                let attempt = format!("attempt-{made}");
                *waiting = Some(attempt.clone());
                Ok(SignInStart { url: None, attempt })
            })
            .on::<method::AccountsCancelSignIn>(move |params| {
                let mut waiting = cancels.lock().unwrap();
                if waiting.as_deref() != params["attempt"].as_str() {
                    return Err(refused("That sign-in attempt is no longer active."));
                }
                *waiting = None;
                Ok(Empty {})
            })
    }

    /// Presses `id` and draws, without running what the press starts.
    fn press_without_running(cx: &mut VisualTestContext, id: &'static str) {
        let at = cx.debug_bounds(id).expect(id).center();
        cx.update(|window, cx| {
            press_at(at, window, cx);
            window.draw(cx).clear(cx);
        });
    }

    /// The host says attempt `attempt` of Claude's sign-in is over.
    fn ended(cx: &mut VisualTestContext, attempt: &str) {
        let event = protocol::Event::SetupSignInEnded(SetupSignInEnded {
            provider: Provider::Claude,
            attempt: attempt.into(),
        });
        cx.update(|window, cx| {
            crate::ui::store::fake_event(cx, &event);
            window.draw(cx).clear(cx);
        });
    }

    /// Cancel ends the attempt on the host: the provider's default account, and the attempt the card holds.
    #[gpui::test]
    fn cancel_asks_the_host_to_end_that_attempt(cx: &mut TestAppContext) {
        let (cx, calls) =
            cards_with_accounts(cx, both_signed_out(), accounts(), one_attempt_host());
        click(cx, "setup.claude.sign_in");
        draw(cx);
        click(cx, "setup.claude.cancel");
        draw(cx);
        assert_eq!(
            asked(&calls, "accounts.cancelSignIn"),
            [json!({ "id": "claude-main", "attempt": "attempt-1" })]
        );
        click(cx, "setup.codex.sign_in");
        draw(cx);
        click(cx, "setup.codex.cancel");
        draw(cx);
        assert_eq!(
            asked(&calls, "accounts.cancelSignIn")[1],
            json!({ "id": "codex-main", "attempt": "attempt-2" })
        );
    }

    /// The account that holds the attempt is the one cancelled, even when the default has changed since.
    #[gpui::test]
    fn cancel_goes_to_the_account_that_holds_the_attempt(cx: &mut TestAppContext) {
        let accounts = vec![
            account("claude-spare", "claude", false, Some("attempt-1")),
            account("claude-main", "claude", true, None),
        ];
        let (cx, calls) = cards_with_accounts(cx, both_signed_out(), accounts, one_attempt_host());
        click(cx, "setup.claude.sign_in");
        draw(cx);
        click(cx, "setup.claude.cancel");
        draw(cx);
        assert_eq!(
            asked(&calls, "accounts.cancelSignIn"),
            [json!({ "id": "claude-spare", "attempt": "attempt-1" })]
        );
    }

    #[gpui::test]
    fn sign_in_right_after_cancel_is_not_refused(cx: &mut TestAppContext) {
        let (cx, calls) =
            cards_with_accounts(cx, both_signed_out(), accounts(), one_attempt_host());
        click(cx, "setup.claude.sign_in");
        draw(cx);
        click(cx, "setup.claude.cancel");
        draw(cx);
        click(cx, "setup.claude.sign_in");
        draw(cx);
        assert!(node("setup.claude.problem").is_none(), "not refused");
        assert_eq!(
            text("setup.claude.body"),
            "Finish signing in in your browser"
        );
        assert_eq!(asked(&calls, "setup.signIn").len(), 2);
    }

    /// A paired Mac's Cancel goes to the host too, and Sign in works again.
    #[gpui::test]
    fn a_mac_remotes_cancel_ends_the_attempt_on_the_host_pc(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Chrome::Mac));
        let mut connected = state(vec![], vec![], vec![]);
        connected.setup = Some(both_signed_out());
        connected.accounts = Some(accounts());
        connected.host = Some("pc-1".into());
        let calls = cx.update(|cx| crate::ui::store::fake(cx, connected, one_attempt_host()));
        let cx = crate::ui::primitives::test_window(cx, super::first_run);
        draw(cx);
        click(cx, "setup.claude.sign_in");
        draw(cx);
        click(cx, "setup.claude.cancel");
        draw(cx);
        assert_eq!(asked(&calls, "accounts.cancelSignIn").len(), 1);
        assert_eq!(text("setup.claude.sign_in"), "Sign in to Claude");
    }

    /// The card waits for the host's answer, and one Cancel is sent however often it is pressed meanwhile.
    #[gpui::test]
    fn a_cancel_on_its_way_keeps_the_card_and_is_sent_once(cx: &mut TestAppContext) {
        let (cx, calls) =
            cards_with_accounts(cx, both_signed_out(), accounts(), one_attempt_host());
        click(cx, "setup.claude.sign_in");
        draw(cx);
        press_without_running(cx, "setup.claude.cancel");
        assert_eq!(
            text("setup.claude.body"),
            "Finish signing in in your browser",
            "still waiting until the host has cancelled"
        );
        press_without_running(cx, "setup.claude.cancel");
        draw(cx);
        assert_eq!(asked(&calls, "accounts.cancelSignIn").len(), 1);
        assert!(node("setup.claude.problem").is_none());
    }

    /// The host could not close the sign-in and it still waits: the card says so, stays, and Cancel can be tried again.
    #[gpui::test]
    fn a_cancel_that_fails_says_so_and_keeps_waiting(cx: &mut TestAppContext) {
        let mut tries = 0;
        let rpc = started()
            .on::<method::AccountsCancelSignIn>(move |_| {
                tries += 1;
                if tries == 1 {
                    Err(refused(
                        "The sign-in process could not be closed. Try cancelling again.",
                    ))
                } else {
                    Ok(Empty {})
                }
            })
            .on::<method::AccountsList>(|_| {
                Ok(vec![account(
                    "claude-main",
                    "claude",
                    true,
                    Some("attempt-1"),
                )])
            });
        let (cx, calls) = cards_with_accounts(cx, both_signed_out(), accounts(), rpc);
        click(cx, "setup.claude.sign_in");
        draw(cx);
        click(cx, "setup.claude.cancel");
        draw(cx);
        assert_eq!(
            text("setup.claude.problem"),
            "The sign-in process could not be closed. Try cancelling again."
        );
        assert_eq!(
            text("setup.claude.body"),
            "Finish signing in in your browser",
            "it does not pretend to have cancelled"
        );
        click(cx, "setup.claude.cancel");
        draw(cx);
        assert_eq!(asked(&calls, "accounts.cancelSignIn").len(), 2);
        assert_eq!(text("setup.claude.sign_in"), "Sign in to Claude");
        assert!(node("setup.claude.problem").is_none());
    }

    /// When the host can't be asked what is waiting either, the card stays and says why the cancel failed.
    #[gpui::test]
    fn a_cancel_that_cannot_be_checked_keeps_the_card(cx: &mut TestAppContext) {
        let rpc = started()
            .on::<method::AccountsCancelSignIn>(|_| Err(refused("The host did not answer.")))
            .on::<method::AccountsList>(|_| Err(refused("The host did not answer.")));
        let (cx, _) = cards_with_accounts(cx, both_signed_out(), accounts(), rpc);
        click(cx, "setup.claude.sign_in");
        draw(cx);
        click(cx, "setup.claude.cancel");
        draw(cx);
        assert_eq!(text("setup.claude.problem"), "The host did not answer.");
        assert!(node("setup.claude.cancel").is_some());
    }

    /// A host that restarted, or whose sign-in already ran out, refuses the cancel because nothing waits: the card lets
    /// go.
    #[gpui::test]
    fn a_cancel_of_a_sign_in_the_host_no_longer_has_lets_the_card_go(cx: &mut TestAppContext) {
        let rpc = started()
            .on::<method::AccountsCancelSignIn>(|_| {
                Err(refused("That sign-in attempt is no longer active."))
            })
            .on::<method::AccountsList>(|_| Ok(accounts()));
        let (cx, _) = cards_with_accounts(cx, both_signed_out(), accounts(), rpc);
        click(cx, "setup.claude.sign_in");
        draw(cx);
        click(cx, "setup.claude.cancel");
        draw(cx);
        assert_eq!(text("setup.claude.sign_in"), "Sign in to Claude");
        assert!(node("setup.claude.problem").is_none());
    }

    /// A host from before accounts has no attempt to cancel by account: Cancel puts the card back, as in 0.7.1.
    #[gpui::test]
    fn cancel_on_a_host_without_accounts_puts_the_card_back(cx: &mut TestAppContext) {
        let (cx, calls) = cards(cx, both_signed_out(), started());
        click(cx, "setup.claude.sign_in");
        draw(cx);
        click(cx, "setup.claude.cancel");
        draw(cx);
        assert_eq!(text("setup.claude.sign_in"), "Sign in to Claude");
        assert!(asked(&calls, "accounts.cancelSignIn").is_empty());
        assert!(node("setup.claude.problem").is_none());
    }

    /// The sign-in ends by itself while its cancel is on the way: the late refusal shows nothing and revives nothing.
    #[gpui::test]
    fn a_late_cancel_refusal_does_not_revive_an_ended_card(cx: &mut TestAppContext) {
        let rpc = started()
            .on::<method::AccountsCancelSignIn>(|_| Err(refused("Too late.")))
            .on::<method::AccountsList>(|_| {
                Ok(vec![account(
                    "claude-main",
                    "claude",
                    true,
                    Some("attempt-1"),
                )])
            });
        let (cx, _) = cards_with_accounts(cx, both_signed_out(), accounts(), rpc);
        click(cx, "setup.claude.sign_in");
        draw(cx);
        press_without_running(cx, "setup.claude.cancel");
        ended(cx, "attempt-1");
        draw(cx);
        assert_eq!(text("setup.claude.sign_in"), "Sign in to Claude");
        assert!(node("setup.claude.problem").is_none());
    }

    /// A cancel's answer that arrives after another sign-in has started leaves it waiting, with nothing to say. (The
    /// test executor answers calls in the order they were made, so this order can't be driven through the view.)
    #[test]
    fn a_late_cancel_answer_leaves_a_newer_sign_in_alone() {
        for done in [Ok(()), Err("Too late.".to_owned())] {
            let newer = SignIn {
                since: None,
                attempt: "attempt-2".into(),
            };
            let mut cards = super::Cards::default();
            cards.signing.insert(Provider::Claude, newer.clone());
            cards.cancelling.push("attempt-1".into());
            cards.cancelled(Provider::Claude, "attempt-1", done);
            assert_eq!(cards.signing.get(&Provider::Claude), Some(&newer));
            assert!(cards.problem.is_none());
            assert!(cards.cancelling.is_empty());
        }
    }

    /// A failed cancel's reason goes when the sign-in it was about is over.
    #[gpui::test]
    fn a_failed_cancels_reason_goes_when_the_sign_in_ends(cx: &mut TestAppContext) {
        let rpc = started()
            .on::<method::AccountsCancelSignIn>(|_| Err(refused("Try cancelling again.")))
            .on::<method::AccountsList>(|_| {
                Ok(vec![account(
                    "claude-main",
                    "claude",
                    true,
                    Some("attempt-1"),
                )])
            });
        let (cx, _) = cards_with_accounts(cx, both_signed_out(), accounts(), rpc);
        click(cx, "setup.claude.sign_in");
        draw(cx);
        click(cx, "setup.claude.cancel");
        draw(cx);
        assert!(node("setup.claude.problem").is_some());
        ended(cx, "attempt-1");
        draw(cx);
        assert_eq!(text("setup.claude.sign_in"), "Sign in to Claude");
        assert!(node("setup.claude.problem").is_none());
    }

    /// A Windows computer's own window gets no second try either: its host refuses it the same way.
    #[gpui::test]
    fn a_windows_computers_own_waiting_sign_in_offers_only_cancel(cx: &mut TestAppContext) {
        let (cx, _) = first_run_as(
            cx,
            Chrome::Windows,
            None,
            signed_out_and_missing(),
            started(),
        );
        click(cx, "setup.claude.sign_in");
        draw(cx);
        assert_eq!(
            text("setup.claude.body"),
            "Finish signing in in your browser"
        );
        assert_eq!(
            text("setup.claude.note"),
            "Tjommie notices as soon as you're done."
        );
        assert!(node("setup.claude.sign_in").is_none());
        assert_eq!(text("setup.claude.cancel"), "Cancel");
    }

    #[gpui::test]
    fn unknown_provider_setup_is_omitted_and_does_not_count_as_signed_in(cx: &mut TestAppContext) {
        let mut s = state(vec![], vec![], vec![]);
        s.setup = Some(vec![ProviderSetup::Unknown]);
        assert!(wanted(&s), "no agents yet");
        let (cx, _) = first_run_as(
            cx,
            Chrome::Windows,
            None,
            vec![ProviderSetup::Unknown],
            FakeRpc::new(),
        );
        draw(cx);
        assert!(node("setup.claude").is_some());
        assert!(node("setup.codex").is_some());
        assert!(node("setup.unknown").is_none());

        let mut with_unknown_bot = bot("b1", "FutureBot", BotState::NeedsSetup);
        with_unknown_bot.provider = Provider::Unknown;
        let with_bot = state(vec![with_unknown_bot], vec![], vec![]);
        assert!(!wanted(&with_bot), "an unknown agent still exists");
    }

    #[gpui::test]
    fn a_new_provider_has_a_card_only_with_an_entry_and_only_offers_a_check(
        cx: &mut TestAppContext,
    ) {
        let note = "Sign-in not checked. If you are already signed in, choose Check again.";
        let mut setup = both_signed_out();
        setup.push(ProviderSetup::Opencode(fields("1.0.0", |report| {
            report.signed_in = true;
            report.error = Some(note.into());
        })));
        cards_with_accounts(cx, setup, vec![], started());
        assert_eq!(text("setup.opencode.body"), note);
        assert!(node("setup.opencode.check").is_some());
        assert!(node("setup.opencode.sign_in").is_none());
        assert!(node("setup.antigravity").is_none());
    }
}
