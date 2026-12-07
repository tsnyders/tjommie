//! The composer (Phase 3 plan T4.3; chat-composer.html; `composer.tsx`, `dictation-button.tsx`, `use-draft.ts`): the
//! large white card pinned under the chat. A hint says what the agent is doing to your message; the field takes it at
//! the Aegis body size; one row of round controls attaches files, mentions an agent, shows the agent's model (a menu
//! changes it), dictates, and sends. Enter sends at once and Shift+Enter starts a line. A working agent gets your
//! message as steering, or queues it; with the field empty the round button stops the turn instead, and only a press
//! stops it. Dictated words land in the draft for you to edit; dictation never sends, and while it runs a line says
//! what it's doing, with a way to cancel it.
//!
//! The draft is kept across a send (`use-draft.ts`): the send carries what was in the box when it was pressed, its
//! success clears the text only if nothing was typed since, and only the files that went. One send at a time; the field
//! is never disabled meanwhile.
//!
//! On this PC's chat a file goes as its path. On another PC's chat it is uploaded to that PC as soon as it is attached
//! (`model::upload`, off the UI thread), its chip showing how far it got, and the message claims the uploads by id. Send
//! waits until every upload there has finished; a failed one says why and offers Retry. A PC from before uploads makes
//! Attach say to update it.
//!
//! Kiln on a Mac (`style::liquid`, plan 0.7.LG2; design/macos/liquid/index.html) draws it as one row instead: a round
//! glass +, a glass field that holds the files, the text, the @ and the model chip, and one round ink button. That
//! button is Send while there is text, else it finishes a running dictation, else it stops a working agent, else it is
//! the mic ([`Round`]). On a device with no dictation (a Mac until M3) it has no mic: with nothing to send or stop it is
//! an unavailable Send. Every other theme, and every Windows build, keeps the card with its separate mic and Send.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use futures::StreamExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, ExternalPaths, Focusable as _, Global,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, PathPromptOptions,
    Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    canvas, div, px, svg,
};
use gpui_kit::base::input::{InputEditorStyle, InputEvent, Textarea, TextareaState};
use protocol::attachments::{
    AttachmentUploadCancel, MAX_ATTACHMENT_BYTES, MAX_UPLOAD_FILES_PER_MESSAGE,
    MAX_UPLOAD_MESSAGE_BYTES,
};
use protocol::model::{
    ApprovalData, ApprovalStatus, Bot, BotPatch, BotState, Message, MessageData, MessageKind,
    ModelInfo, Provider, message_data,
};
use protocol::speech::{SpeechEvent, SpeechPhase};
use protocol::wire::{BotsUpdate, ChatSend, ChatStop, ProviderParams, method};

use super::voice;
use crate::guard::{guarded, guarded_async};
use crate::keymap::{self, MentionClose, MentionDown, MentionPick, MentionUp, Send};
use crate::model::attachments::{MAX_FILES, add_files, file_name};
use crate::model::dictation::{
    DraftEdit, InsertionRange, TRANSCRIPT_ADDED, TRANSCRIPT_MOVED, insert_transcript, move_range,
};
use crate::model::document_ranges::Signal;
use crate::model::labels::{error_text, model_label};
use crate::model::logins::LiveState as _;
use crate::model::mentions::{insert_mention, mention_options, typed_mention};
use crate::model::state::Connection;
use crate::model::upload::{
    ProgressSteps, UPLOADS_UNSUPPORTED, UploadError, UploadSupport, percent, upload_file,
    uploads_to_start,
};
use crate::motion::{clock, reduced, spring::Spring};
use crate::semantic::{SemanticExt as _, SemanticFocus as _};
use crate::theme::TextStyle;
use crate::ui::fields::Link;
use crate::ui::primitives::avatar::{BotAvatar, Pose};
use crate::ui::primitives::button::{IconButton, IconVariant};
use crate::ui::primitives::focus_handle;
use crate::ui::primitives::liquid::{self, Liquid as _, Look};
use crate::ui::primitives::menu::{Menu, MenuItem};
use crate::ui::shell::Chrome;
use crate::ui::store;
use crate::ui::style::{
    TypeExt as _, focus_visible, hsla, palette, r, ring_or_reveal, shadows, spacing, theme,
};

/// Whether the agent has a turn to stop: it's working, or waiting on a tool card in its chat, which holds its turn. An
/// agent waiting only on a routine it proposed isn't running anything.
pub fn can_stop(state: BotState, messages: &[Message]) -> bool {
    match state {
        BotState::Working => true,
        BotState::Waiting => messages.iter().any(holds_turn),
        _ => false,
    }
}

fn holds_turn(message: &Message) -> bool {
    message.kind == MessageKind::Approval
        && matches!(
            message_data(message),
            Ok(MessageData::Approval(ApprovalData::Tool(tool))) if tool.status == ApprovalStatus::Pending
        )
}

/// Kiln's glass field (design/macos/liquid/index.html, `.lq.field`): its corners.
const FIELD_RADIUS: f32 = 20.;
/// How far inside the field's glass its @, its model chip and its files sit.
const FIELD_INSET: f32 = 5.;
/// The room a line of the message asks for beside the @ and the model chip. In a field with less, they go under the
/// text, at its right end.
const TEXT_ROOM: f32 = 120.;
/// The least the row is wide with the round buttons beside the field: both of them, their gaps and a field of 140 pt.
/// In anything narrower (the narrowest window with larger text or a zoom) the field takes the row and they go under it.
const STACK_BELOW: f32 = 2. * (liquid::LARGE + 8.) + 140.;

/// Whether Kiln's round buttons go under the field: the row, as it was last laid out (`width` px at `rem` times the
/// design's size), is under [`STACK_BELOW`]. A row not laid out yet is taken to be wide.
fn stacks(width: Option<f32>, rem: f32) -> bool {
    width.is_some_and(|width| width / rem.max(0.1) < STACK_BELOW)
}

/// How far the round button's glyph has popped (motion.html "Composer"): whole while there is something to send or to
/// stop, and at 86 % while there is not. Kiln's glyph is always whole: its one button is the mic, or dims.
fn pop_target(kiln: bool, stop: bool, has_text: bool) -> f32 {
    if kiln || stop || has_text { 1. } else { 0.86 }
}

/// What Kiln's one round button does now (plan 0.7.LG2). The card's separate mic and Send are one button there, under
/// one id, so it keeps the focus whatever it turns into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Round {
    /// There is text: send it. A working agent takes it as steering, or queues it. On a device with no dictation it
    /// is also what the button is with nothing to send or stop: unavailable, as the card's Send is.
    Send,
    /// A dictation is running: finish it, so its words land in the draft.
    StopDictating,
    /// The agent has a turn to stop.
    Stop,
    /// Nothing to send or stop: the mic.
    Dictate,
}

impl Round {
    /// The owner's order: text sends; else a running dictation is finished; else a working agent is stopped; else
    /// the button is the mic. A device with no dictation (a Mac until M3) has no mic: the button stays Send.
    fn now(has_text: bool, dictating: bool, stoppable: bool, can_dictate: bool) -> Round {
        if has_text {
            Round::Send
        } else if dictating {
            Round::StopDictating
        } else if stoppable {
            Round::Stop
        } else if can_dictate {
            Round::Dictate
        } else {
            Round::Send
        }
    }

    /// Its icon, whether the design draws that in its 2 pt stroke (Send's arrow), and its name for a chat with `bot`.
    /// Finishing a dictation is a tick and stopping the agent a square: the same button a moment apart never shows one
    /// glyph for both.
    fn face(self, bot: &str) -> (&'static str, bool, SharedString) {
        match self {
            Round::Send => ("arrow-up", true, "Send".into()),
            Round::StopDictating => ("check", false, "Stop dictating".into()),
            Round::Stop => ("square", false, format!("Stop {bot}").into()),
            Round::Dictate => ("mic", false, "Start dictation".into()),
        }
    }
}

/// What the mic says on a device with no dictation. A Mac is no PC.
fn no_dictation(chrome: Chrome) -> &'static str {
    match chrome {
        Chrome::Windows => "Dictation isn't available on this PC yet.",
        Chrome::Mac => "Dictation isn't available on this Mac yet.",
    }
}

/// The field's type: the Aegis body size, for the text and the placeholder alike (gpui-kit's input draws its
/// placeholder in the field's own text style).
pub fn field_type(cx: &App) -> &TextStyle {
    &theme(cx).typography.desktop.body
}

/// The edit that turned `before` into `after`, in UTF-16 units: the span between what they share at each end.
fn draft_edit(before: &str, after: &str) -> DraftEdit {
    let (a, b): (Vec<u16>, Vec<u16>) = (
        before.encode_utf16().collect(),
        after.encode_utf16().collect(),
    );
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let most = a.len().min(b.len()) - start;
    let same_tail = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(most)
        .take_while(|(x, y)| x == y)
        .count();
    DraftEdit {
        before: before.to_owned(),
        start,
        end: a.len() - same_tail,
    }
}

/// The byte offset of UTF-16 unit `unit` in `text`, or its end.
fn byte_of(text: &str, unit: usize) -> usize {
    let mut seen = 0;
    for (index, character) in text.char_indices() {
        if seen >= unit {
            return index;
        }
        seen += character.len_utf16();
    }
    text.len()
}

/// A file to send. Its chip shows the name only, as the TypeScript's did: nothing is read from the disk on the UI thread
/// (M4 review A3).
#[derive(Clone)]
struct Attachment {
    id: u64,
    /// Where it is on this computer.
    path: String,
    /// `None`: it goes to this PC by path. Otherwise its upload to the PC whose chat it was attached in.
    upload: Option<Upload>,
}

impl Attachment {
    /// Whether it goes with a message on `host`'s chat (`None`: this PC's).
    fn goes_to(&self, host: &Option<String>) -> bool {
        match (&self.upload, host) {
            (None, None) => true,
            (Some(upload), Some(host)) => upload.host == *host,
            _ => false,
        }
    }
}

#[derive(Clone)]
struct Upload {
    host: String,
    /// The connection its latest attempt went over, for remembering that a PC can't take uploads.
    link: Option<u64>,
    state: UploadState,
    /// Aborted to cancel it.
    signal: Signal,
    /// The file's size, once measured (off the UI thread): it starts only then, within the message's 200 MB.
    size: Option<u64>,
}

#[derive(Clone, PartialEq)]
enum UploadState {
    /// Measuring, or waiting for one of the two running uploads to finish.
    Queued,
    Sending {
        sent: u64,
        total: u64,
    },
    /// On that PC, waiting for the message to claim it.
    Ready {
        attachment_id: String,
    },
    Failed(String),
}

/// What a running upload reports to the composer.
enum Uploaded {
    Progress(u64, u64),
    Done(Result<protocol::attachments::AttachmentInfo, UploadError>),
}

/// The connection that said it can't take uploads, for every chat's composer.
#[derive(Default)]
struct Refusals(UploadSupport);

impl Global for Refusals {}

/// The PC shown and its connection's generation, as uploads go over it.
fn connection_now(cx: &App) -> (Option<String>, Option<u64>) {
    let live = store::live_state(cx);
    (live.selected_host(), live.daemon_generation())
}

/// Whether the PC shown, on this connection, said it can't take uploads.
fn uploads_refused(cx: &App) -> bool {
    let (host, link) = connection_now(cx);
    cx.try_global::<Refusals>()
        .is_some_and(|refusals| refusals.0.refused(&host, link))
}

/// Cancels an upload on the PC that holds it, whenever the call gets there.
fn forget_upload(upload_id: String, cx: &App) {
    let call =
        store::request::<method::AttachmentsUploadCancel>(cx, AttachmentUploadCancel { upload_id });
    cx.background_spawn(async move {
        let _ = call.await;
    })
    .detach();
}

/// The "@..." being typed, and the highlighted completion.
struct Mention {
    start: usize,
    query: String,
    highlighted: usize,
}

/// A dictation in progress: its session, and where its words will go in the draft (`None` once an edit overlapped it).
struct Dictating {
    session: String,
    range: Option<InsertionRange>,
    phase: Option<SpeechPhase>,
}

pub struct Composer {
    bot_id: SharedString,
    field: Entity<TextareaState>,
    /// The agent's name as the placeholder says it ("Message <name>"), which follows a rename.
    named: String,
    /// The draft as of its last change, to move a dictation's range by each edit.
    text: String,
    files: Vec<Attachment>,
    next_file: u64,
    /// Goes up with every edit, so a send clears only a draft that's unchanged since.
    revision: u64,
    sending: bool,
    stopping: bool,
    problem: Option<SharedString>,
    mention: Option<Mention>,
    /// The agent's models, and the PC (`None`: this one) and provider they were asked of: a list is never shown for
    /// another PC or provider.
    models: Option<Vec<ModelInfo>>,
    /// The provider's hidden models (`models.more`), under More models; an older PC has none.
    more: Vec<ModelInfo>,
    /// The picker's step while its menu is open; back to the provider once it closes.
    step: PickerStep,
    /// Another provider's models, read when the picker shows them: listed, then hidden.
    picker_models: std::collections::HashMap<Provider, (Vec<ModelInfo>, Vec<ModelInfo>)>,
    /// Set by the model pill while its menu is closed.
    picker_closed: std::rc::Rc<std::cell::Cell<bool>>,
    models_for: Option<(Option<String>, Provider)>,
    /// Whether the connection was Ready when last drawn: a list that never came is asked for again when it's back.
    ready: bool,
    dictation: Option<Dictating>,
    /// The dictation the runtime last ended: why it ended can come after the end (a microphone that wouldn't open).
    ended: Option<String>,
    /// What dictation last said ("Transcript added to your draft. ..."), and a transcript that lost its place.
    voice_note: Option<SharedString>,
    recovered: Option<String>,
    focused: bool,
    lift: Spring,
    /// How wide Kiln's row was last laid out, in px: what decides whether the round buttons stand beside the field.
    row_width: Rc<Cell<Option<f32>>>,
    _subscriptions: Vec<Subscription>,
}

impl Composer {
    pub fn new(bot: &Bot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = format!("Message {}", bot.name);
        let editor = editor_style(cx);
        let field = cx.new(|cx| {
            let mut field = TextareaState::new(window, cx)
                .placeholder(placeholder)
                .submit_on_enter(true)
                .auto_grow(1, 8);
            field.set_editor_style(editor);
            field
        });
        let voice = voice::voice(cx);
        let subscriptions = vec![
            cx.subscribe_in(&field, window, |this, _, event: &InputEvent, window, cx| {
                guarded("follow the draft", || this.follow_input(event, window, cx));
            }),
            cx.subscribe_in(&voice, window, |this, _, event, window, cx| {
                guarded("follow dictation", || this.follow_speech(event, window, cx));
            }),
        ];
        // Leaving the chat ends its dictation: the microphone never listens for a chat that's gone. Its uploads go too,
        // on the way or waiting on another PC: nothing can send them any more.
        cx.on_release(|this, cx| {
            guarded("end a chat's dictation and uploads", || {
                this.cancel_dictation(cx);
                this.drop_uploads(cx);
            });
        })
        .detach();
        let calm = &theme(cx).motion.spring.calm;
        Composer {
            bot_id: SharedString::from(bot.id.clone()),
            field,
            named: bot.name.clone(),
            text: String::new(),
            files: Vec::new(),
            next_file: 0,
            revision: 0,
            sending: false,
            stopping: false,
            problem: None,
            mention: None,
            models: None,
            more: Vec::new(),
            step: PickerStep::Provider,
            picker_models: std::collections::HashMap::new(),
            picker_closed: std::rc::Rc::new(std::cell::Cell::new(true)),
            models_for: None,
            ready: false,
            dictation: None,
            ended: None,
            voice_note: None,
            recovered: None,
            focused: false,
            lift: Spring::new(0., calm),
            row_width: Rc::default(),
            _subscriptions: subscriptions,
        }
    }

    /// Asks for the agent's models once the connection is Ready, and again when it comes back if the list never came.
    /// The list is for one PC and provider: on another PC's chat, or after a provider change, it's asked for afresh
    /// and the old one isn't shown meanwhile (M4 review A2).
    fn list_models(&mut self, provider: Provider, cx: &mut Context<Self>) {
        let state = store::state(cx);
        let ready = state.connection == Connection::Ready;
        let current = self
            .models_for
            .as_ref()
            .is_some_and(|(host, listed)| *host == state.host && *listed == provider);
        if !current {
            self.models = None;
            self.more.clear();
        }
        let ask = ready && (!current || (self.models.is_none() && !self.ready));
        self.ready = ready;
        if !ask {
            return;
        }
        let wanted = (state.host.clone(), provider);
        self.models_for = Some(wanted.clone());
        let call = store::request::<method::ModelsList>(cx, ProviderParams { provider });
        let more = store::request::<method::ModelsMore>(cx, ProviderParams { provider });
        cx.spawn(async move |this, cx| {
            guarded_async("list the models", async move {
                if let Ok(models) = call.await {
                    // An older PC doesn't know `models.more`: it lists none.
                    let more = more.await.unwrap_or_default();
                    let _ = this.update(cx, |this, cx| {
                        // A list for a PC or provider no longer shown is dropped.
                        if this.models_for.as_ref() == Some(&wanted) {
                            this.models = Some(models);
                            this.more = more;
                            cx.notify();
                        }
                    });
                }
            })
            .await;
        })
        .detach();
    }

    /// The placeholder follows a rename from another device, as the field's name does (exchange.rs does the same).
    fn follow_name(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.named == name {
            return;
        }
        self.named = name.to_owned();
        let placeholder = format!("Message {name}");
        self.field.update(cx, |field, cx| {
            field.set_placeholder(placeholder, window, cx)
        });
    }

    fn draft(&self, cx: &App) -> String {
        self.field.read(cx).value().to_string()
    }

    fn follow_input(&mut self, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => {
                self.revision += 1;
                let text = self.draft(cx);
                if let Some(dictation) = &mut self.dictation {
                    let edit = draft_edit(&self.text, &text);
                    dictation.range = move_range(dictation.range, Some(&edit), &self.text, &text);
                }
                self.text = text;
                self.follow_mention(cx);
                // The agent glances at what you write to it.
                crate::motion::eyes::glance(&self.bot_id, cx);
                cx.notify();
            }
            InputEvent::PressEnter {
                secondary: false,
                shift: false,
            } => self.send(window, cx),
            InputEvent::Focus => {
                self.focused = true;
                cx.notify();
            }
            InputEvent::Blur => {
                self.focused = false;
                self.mention = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {}
        }
    }

    /// Opens, narrows or closes the mention list for the "@..." before the caret. Your own agent and @everyone (a
    /// room's) aren't offered here.
    fn follow_mention(&mut self, cx: &App) {
        let caret = self.field.read(cx).cursor();
        let typed = typed_mention(&self.text, caret);
        self.mention = typed.and_then(|typed| {
            let count = self.options(&typed.query, cx).len();
            (count > 0).then(|| Mention {
                start: typed.start,
                highlighted: self
                    .mention
                    .as_ref()
                    .map_or(0, |open| open.highlighted.min(count - 1)),
                query: typed.query,
            })
        });
    }

    fn options(&self, query: &str, cx: &App) -> Vec<Bot> {
        let bots = &store::state(cx).bots;
        mention_options(query, bots)
            .into_iter()
            .filter_map(|option| option.bot.cloned())
            .filter(|bot| *bot.id != *self.bot_id)
            .collect()
    }

    fn move_mention(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(mention) = &self.mention else { return };
        let count = self.options(&mention.query, cx).len();
        if let Some(mention) = &mut self.mention
            && count > 0
        {
            mention.highlighted =
                (mention.highlighted as isize + step).rem_euclid(count as isize) as usize;
        }
        cx.notify();
    }

    /// Puts the highlighted agent's name in place of the "@..." being typed.
    fn pick_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mention) = self.mention.take() else {
            return;
        };
        let Some(bot) = self
            .options(&mention.query, cx)
            .into_iter()
            .nth(mention.highlighted)
        else {
            return;
        };
        let caret = self.field.read(cx).cursor();
        if let Some(insertion) = insert_mention(&self.text, mention.start, caret, &bot.name) {
            self.field.update(cx, |field, cx| {
                field.set_value(insertion.text.clone(), window, cx);
                field.set_selected_range(insertion.caret..insertion.caret, cx);
            });
            self.revision += 1;
            self.text = insertion.text;
        }
        cx.notify();
    }

    /// The @ button: an "@" at the caret, which opens the list.
    fn start_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let caret = self.field.read(cx).cursor();
        let needs_space = self
            .text
            .get(..caret)
            .and_then(|head| head.chars().next_back())
            .is_some_and(|previous| !previous.is_whitespace() && previous != '(');
        let at = if needs_space { " @" } else { "@" };
        self.field.update(cx, |field, cx| {
            field.insert(at, window, cx);
            field.focus(window, cx);
        });
    }

    /// Why Send waits on another PC's chat: a file still uploading, or one that failed and wants Retry or Remove.
    fn held(&self, host: &Option<String>) -> Option<&'static str> {
        let states = self
            .files
            .iter()
            .filter(|file| host.is_some() && file.goes_to(host))
            .filter_map(|file| file.upload.as_ref().map(|upload| &upload.state));
        let mut held = None;
        for state in states {
            match state {
                UploadState::Queued | UploadState::Sending { .. } => {
                    return Some("Wait for the files to finish uploading.");
                }
                UploadState::Failed(_) => {
                    held = Some("Retry or remove the files that didn't upload.")
                }
                UploadState::Ready { .. } => {}
            }
        }
        held
    }

    /// Sends the draft (Enter or Send). A working agent takes it as steering, or queues it.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.draft(cx);
        if self.sending || text.trim().is_empty() {
            return;
        }
        let host = store::state(cx).host.clone();
        if let Some(held) = self.held(&host) {
            self.problem = Some(held.into());
            cx.notify();
            return;
        }
        self.sending = true;
        self.problem = None;
        self.mention = None;
        self.cancel_dictation(cx);
        // What this send carries, fixed now. Its success clears the text only if nothing was typed since, and only
        // these files: on this PC's chat by path, on another PC's by the ids of what was uploaded there.
        let sent_revision = self.revision;
        let sent: Vec<Attachment> = self
            .files
            .iter()
            .filter(|file| file.goes_to(&host))
            .cloned()
            .collect();
        let attachment_ids = sent
            .iter()
            .filter_map(
                |file| match file.upload.as_ref().map(|upload| &upload.state) {
                    Some(UploadState::Ready { attachment_id }) => Some(attachment_id.clone()),
                    _ => None,
                },
            )
            .collect();
        let paths = sent
            .iter()
            .filter(|file| file.upload.is_none())
            .map(|file| file.path.clone())
            .collect();
        let call = store::request::<method::ChatSend>(
            cx,
            ChatSend {
                bot_id: self.bot_id.to_string(),
                text,
                files: paths,
                attachment_ids,
            },
        );
        let sent_ids: Vec<u64> = sent.iter().map(|file| file.id).collect();
        cx.spawn_in(window, async move |this, cx| {
            guarded_async("send a message", async move {
                let outcome = call.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.sending = false;
                    match outcome {
                        Ok(_) => {
                            if this.revision == sent_revision {
                                this.field
                                    .update(cx, |field, cx| field.set_value("", window, cx));
                                this.text.clear();
                            }
                            this.files.retain(|file| !sent_ids.contains(&file.id));
                        }
                        Err(error) => this.problem = Some(error_text(&error).into()),
                    }
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
        cx.notify();
    }

    /// Stops the agent's turn; stopping clears nothing.
    fn stop(&mut self, cx: &mut Context<Self>) {
        if self.stopping {
            return;
        }
        self.stopping = true;
        self.problem = None;
        let call = store::request::<method::ChatStop>(
            cx,
            ChatStop {
                bot_id: self.bot_id.to_string(),
            },
        );
        cx.spawn(async move |this, cx| {
            guarded_async("stop a turn", async move {
                let outcome = call.await;
                let _ = this.update(cx, |this, cx| {
                    this.stopping = false;
                    this.problem = outcome.err().map(|error| error_text(&error).into());
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
        cx.notify();
    }

    /// Adds files, as the attachments are now, so a file a send cleared never comes back. On another PC's chat each one
    /// is measured off the UI thread, then uploads to that PC, two at a time; a failed one attached again is retried.
    fn attach(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let host = store::state(cx).host.clone();
        if host.is_some() && uploads_refused(cx) {
            self.problem = Some(UPLOADS_UNSUPPORTED.into());
            cx.notify();
            return;
        }
        let incoming: Vec<String> = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        let again: Vec<u64> = self
            .files
            .iter()
            .filter(|file| file.goes_to(&host) && incoming.contains(&file.path))
            .filter(|file| {
                file.upload
                    .as_ref()
                    .is_some_and(|upload| matches!(upload.state, UploadState::Failed(_)))
            })
            .map(|file| file.id)
            .collect();
        for file_id in again {
            self.retry_upload(file_id, cx);
        }
        let current: Vec<String> = self
            .files
            .iter()
            .filter(|file| file.goes_to(&host))
            .map(|file| file.path.clone())
            .collect();
        let most = if host.is_some() {
            MAX_UPLOAD_FILES_PER_MESSAGE
        } else {
            MAX_FILES
        };
        let Some(next) = add_files(&current, &incoming).filter(|next| next.len() <= most) else {
            self.problem = Some(format!("A message can carry up to {most} files.").into());
            cx.notify();
            return;
        };
        let mut added = Vec::new();
        for path in next.into_iter().skip(current.len()) {
            self.next_file += 1;
            let upload = host.clone().map(|host| Upload {
                host,
                link: None,
                state: UploadState::Queued,
                signal: Signal::new(),
                size: None,
            });
            self.files.push(Attachment {
                id: self.next_file,
                path,
                upload,
            });
            added.push(self.next_file);
        }
        if !added.is_empty() {
            self.problem = None;
            if host.is_some() {
                self.measure(added, cx);
            }
        }
        cx.notify();
    }

    /// Measures files of another PC's chat off the UI thread, then checks them against the message's limits.
    fn measure(&mut self, file_ids: Vec<u64>, cx: &mut Context<Self>) {
        let paths: Vec<(u64, PathBuf)> = self
            .files
            .iter()
            .filter(|file| file_ids.contains(&file.id))
            .map(|file| (file.id, PathBuf::from(&file.path)))
            .collect();
        let measured = cx.background_spawn(async move {
            paths
                .into_iter()
                .map(|(file_id, path)| {
                    let size = std::fs::metadata(&path)
                        .ok()
                        .filter(|metadata| metadata.is_file())
                        .map(|metadata| metadata.len());
                    (file_id, size)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            guarded_async("measure attached files", async move {
                let sizes = measured.await;
                let _ = this.update(cx, |this, cx| this.follow_sizes(sizes, cx));
            })
            .await;
        })
        .detach();
    }

    /// The measured files: one too large, or that would take the message past its 200 MB, is refused at once, before
    /// a byte of it goes; one that can't be read fails with Retry. The rest wait their turn to upload.
    fn follow_sizes(&mut self, sizes: Vec<(u64, Option<u64>)>, cx: &mut Context<Self>) {
        for (file_id, size) in sizes {
            // A file removed meanwhile is gone.
            let Some((name, host)) =
                self.files
                    .iter()
                    .find(|file| file.id == file_id)
                    .and_then(|file| {
                        let upload = file.upload.as_ref()?;
                        Some((file_name(&file.path).to_owned(), upload.host.clone()))
                    })
            else {
                continue;
            };
            let others: u64 = self
                .files
                .iter()
                .filter(|file| file.id != file_id)
                .filter_map(|file| file.upload.as_ref())
                .filter(|upload| upload.host == host)
                .filter_map(|upload| upload.size)
                .sum();
            let refused = match size {
                Some(size) if size > MAX_ATTACHMENT_BYTES => {
                    Some(format!("{name} is larger than the 200 MB a file can be."))
                }
                Some(size) if others.saturating_add(size) > MAX_UPLOAD_MESSAGE_BYTES => {
                    Some(format!(
                        "{name} doesn't fit: the files in one message can total at most 200 MB."
                    ))
                }
                _ => None,
            };
            if let Some(refused) = refused {
                self.files.retain(|file| file.id != file_id);
                self.problem = Some(refused.into());
                continue;
            }
            let Some(upload) = self
                .files
                .iter_mut()
                .find(|file| file.id == file_id)
                .and_then(|file| file.upload.as_mut())
            else {
                continue;
            };
            match size {
                Some(size) => upload.size = Some(size),
                None => {
                    let why = "The file couldn't be read.";
                    upload.state = UploadState::Failed(why.to_owned());
                    self.problem = Some(format!("{name} couldn't be uploaded. {why}").into());
                }
            }
        }
        self.start_waiting(cx);
        cx.notify();
    }

    /// Starts waiting uploads of the PC shown, measured and in order, while fewer than two run. An upload of another
    /// PC's chat waits until that PC is shown again: uploads go over the connection shown.
    fn start_waiting(&mut self, cx: &mut Context<Self>) {
        let host = store::state(cx).host.clone();
        if host.is_none() || uploads_refused(cx) {
            return;
        }
        let running = self
            .files
            .iter()
            .filter_map(|file| file.upload.as_ref())
            .filter(|upload| matches!(upload.state, UploadState::Sending { .. }))
            .count();
        let waiting: Vec<u64> = self
            .files
            .iter()
            .filter(|file| file.goes_to(&host))
            .filter(|file| {
                file.upload.as_ref().is_some_and(|upload| {
                    upload.state == UploadState::Queued && upload.size.is_some()
                })
            })
            .map(|file| file.id)
            .collect();
        for file_id in uploads_to_start(running, waiting) {
            self.start_upload(file_id, cx);
        }
    }

    /// Uploads a file of another PC's chat to that PC, off the UI thread, and follows how far it gets.
    fn start_upload(&mut self, file_id: u64, cx: &mut Context<Self>) {
        // The connection this attempt goes over, now: not the one of an attempt before (I1).
        let link = connection_now(cx).1;
        let Some(file) = self.files.iter_mut().find(|file| file.id == file_id) else {
            return;
        };
        let Some(upload) = file.upload.as_mut() else {
            return;
        };
        upload.signal.abort();
        let signal = Signal::new();
        upload.signal = signal.clone();
        upload.link = link;
        upload.state = UploadState::Sending {
            sent: 0,
            total: upload.size.unwrap_or(0),
        };
        let path = PathBuf::from(&file.path);
        let rpc = store::rpc(cx);
        let (events, mut arrivals) = futures::channel::mpsc::unbounded();
        cx.background_spawn(async move {
            let report = events.clone();
            // The chip hears only a new percentage, not every chunk.
            let mut steps = ProgressSteps::default();
            let outcome = upload_file(&rpc, &path, &signal, |sent, total| {
                if steps.next(sent, total).is_some() {
                    let _ = report.unbounded_send(Uploaded::Progress(sent, total));
                }
            })
            .await;
            let _ = events.unbounded_send(Uploaded::Done(outcome));
        })
        .detach();
        cx.spawn(async move |this, cx| {
            guarded_async("follow an upload", async move {
                while let Some(event) = arrivals.next().await {
                    let committed = match &event {
                        Uploaded::Done(Ok(info)) => Some(info.id.clone()),
                        _ => None,
                    };
                    let followed =
                        this.update(cx, |this, cx| this.follow_upload(file_id, event, cx));
                    // The chat closed: nothing can send this upload any more. It hears on until its end, and if it
                    // committed anyway, its PC deletes it.
                    if followed.is_err()
                        && let Some(upload_id) = committed
                    {
                        cx.update(|cx| forget_upload(upload_id, cx));
                    }
                }
            })
            .await;
        })
        .detach();
    }

    /// What an upload reported: how far it got, or how it ended. Then the next waiting upload may start.
    fn follow_upload(&mut self, file_id: u64, event: Uploaded, cx: &mut Context<Self>) {
        let Some(file) = self.files.iter_mut().find(|file| file.id == file_id) else {
            // Removed while it committed: nothing can send it, so its PC deletes it.
            if let Uploaded::Done(Ok(info)) = event {
                forget_upload(info.id, cx);
            }
            self.start_waiting(cx);
            return;
        };
        let name = file_name(&file.path).to_owned();
        let Some(upload) = file.upload.as_mut() else {
            return;
        };
        let ended = matches!(event, Uploaded::Done(_));
        match event {
            Uploaded::Progress(sent, total) => {
                upload.state = UploadState::Sending { sent, total };
            }
            Uploaded::Done(Ok(info)) => {
                upload.state = UploadState::Ready {
                    attachment_id: info.id,
                };
            }
            Uploaded::Done(Err(UploadError::Cancelled)) => {
                self.files.retain(|file| file.id != file_id);
            }
            Uploaded::Done(Err(UploadError::Unsupported)) => {
                // That PC predates uploads: it isn't asked again on this connection, and its files waiting to upload
                // go with this one.
                let (host, link) = (upload.host.clone(), upload.link);
                cx.default_global::<Refusals>()
                    .0
                    .refuse(Some(host.clone()), link);
                self.files.retain(|file| {
                    file.id != file_id
                        && !file.upload.as_ref().is_some_and(|upload| {
                            upload.host == host && upload.state == UploadState::Queued
                        })
                });
                self.problem = Some(UPLOADS_UNSUPPORTED.into());
            }
            Uploaded::Done(Err(UploadError::Failed(why))) => {
                self.problem = Some(format!("{name} couldn't be uploaded. {why}").into());
                upload.state = UploadState::Failed(why);
            }
        }
        if ended {
            self.start_waiting(cx);
        }
        cx.notify();
    }

    /// Removes a file. An upload on its way is cancelled (it tells its PC), and one waiting on its PC is deleted there.
    fn remove_file(&mut self, file_id: u64, cx: &mut Context<Self>) {
        if let Some(upload) = self
            .files
            .iter()
            .find(|file| file.id == file_id)
            .and_then(|file| file.upload.as_ref())
        {
            upload.signal.abort();
            if let UploadState::Ready { attachment_id } = &upload.state {
                forget_upload(attachment_id.clone(), cx);
            }
        }
        self.files.retain(|file| file.id != file_id);
        self.start_waiting(cx);
        cx.notify();
    }

    /// Uploads a file that failed again, from the start: measured again, then in its turn. Not on a PC that said it
    /// can't take uploads (the file goes, and Attach says why).
    fn retry_upload(&mut self, file_id: u64, cx: &mut Context<Self>) {
        let Some(upload) = self
            .files
            .iter_mut()
            .find(|file| file.id == file_id)
            .and_then(|file| file.upload.as_mut())
            .filter(|upload| matches!(upload.state, UploadState::Failed(_)))
        else {
            return;
        };
        if uploads_refused(cx) {
            self.files.retain(|file| file.id != file_id);
            self.problem = Some(UPLOADS_UNSUPPORTED.into());
            cx.notify();
            return;
        }
        upload.state = UploadState::Queued;
        upload.size = None;
        self.problem = None;
        self.measure(vec![file_id], cx);
        cx.notify();
    }

    /// Ends every upload of this chat, on its way or waiting on its PC.
    fn drop_uploads(&mut self, cx: &mut App) {
        for upload in self.files.iter().filter_map(|file| file.upload.as_ref()) {
            upload.signal.abort();
            if let UploadState::Ready { attachment_id } = &upload.state {
                forget_upload(attachment_id.clone(), cx);
            }
        }
    }

    /// The + button: the file picker. On another PC's chat the files it picks upload to that PC.
    fn pick_files(&mut self, cx: &mut Context<Self>) {
        if store::state(cx).host.is_some() && uploads_refused(cx) {
            self.problem = Some(UPLOADS_UNSUPPORTED.into());
            cx.notify();
            return;
        }
        let picked = crate::ui::prompt_for_paths(
            PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: None,
            },
            cx,
        );
        cx.spawn(async move |this, cx| {
            guarded_async("attach files", async move {
                if let Ok(Ok(Some(paths))) = picked.await {
                    let _ = this.update(cx, |this, cx| this.attach(paths, cx));
                }
            })
            .await;
        })
        .detach();
    }

    /// The mic: starts dictating where the caret is, or finishes; the words land in the draft.
    fn toggle_dictation(&mut self, cx: &mut Context<Self>) {
        let Some(backend) = voice::backend(cx) else {
            self.voice_note = Some(no_dictation(Chrome::of(cx)).into());
            cx.notify();
            return;
        };
        if let Some(dictation) = &self.dictation {
            backend.finish(&dictation.session, cx);
            return;
        }
        let selected = self.field.read(cx).selected_range();
        let units = |byte: usize| {
            self.text
                .get(..byte)
                .map_or(0, |head| head.encode_utf16().count())
        };
        let session = session_id();
        self.dictation = Some(Dictating {
            session: session.clone(),
            range: Some(InsertionRange {
                start: units(selected.start),
                end: units(selected.end),
            }),
            phase: None,
        });
        self.ended = None;
        self.voice_note = None;
        self.recovered = None;
        backend.begin(&session, cx);
        cx.notify();
    }

    fn cancel_dictation(&mut self, cx: &mut App) {
        if let Some(dictation) = self.dictation.take()
            && let Some(backend) = voice::backend(cx)
        {
            backend.cancel(&dictation.session, cx);
        }
    }

    fn follow_speech(&mut self, event: &SpeechEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mine = |session: &str| {
            self.dictation
                .as_ref()
                .is_some_and(|d| d.session == session)
        };
        match event {
            SpeechEvent::Session {
                session_id,
                phase,
                problem,
            } if mine(session_id) => {
                if matches!(phase, SpeechPhase::Cancelled | SpeechPhase::Error) {
                    self.dictation = None;
                    self.ended = Some(session_id.clone());
                    self.voice_note = problem
                        .as_ref()
                        .map(|problem| problem.message.clone().into());
                } else if let Some(dictation) = &mut self.dictation {
                    dictation.phase = Some(*phase);
                }
                cx.notify();
            }
            // Why a dictation the runtime ended stopped, said after the end: a microphone that wouldn't open is
            // cancelled first, and its reason follows.
            SpeechEvent::Session {
                session_id,
                problem: Some(problem),
                ..
            } if self.ended.as_deref() == Some(session_id.as_str()) => {
                self.voice_note = Some(problem.message.clone().into());
                cx.notify();
            }
            SpeechEvent::Final { session_id, text } if mine(session_id) => {
                let range = self.dictation.take().and_then(|dictation| dictation.range);
                let draft = self.draft(cx);
                match range.map(|range| insert_transcript(&draft, range, text)) {
                    Some(Ok(insertion)) => {
                        let caret = byte_of(&insertion.text, insertion.caret);
                        self.field.update(cx, |field, cx| {
                            field.set_value(insertion.text.clone(), window, cx);
                            field.set_selected_range(caret..caret, cx);
                        });
                        self.revision += 1;
                        self.text = insertion.text;
                        self.voice_note = Some(TRANSCRIPT_ADDED.into());
                    }
                    _ => {
                        self.recovered = Some(text.clone());
                        self.voice_note = Some(TRANSCRIPT_MOVED.into());
                    }
                }
                cx.notify();
            }
            _ => {}
        }
    }

    /// Puts a transcript that lost its place at the caret.
    fn insert_recovered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.recovered.take() {
            self.field.update(cx, |field, cx| {
                field.insert(text, window, cx);
                field.focus(window, cx);
            });
            self.voice_note = Some(TRANSCRIPT_ADDED.into());
            cx.notify();
        }
    }
}

/// A new dictation session's id.
fn session_id() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    format!(
        "dictation-{}",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}

fn editor_style(cx: &App) -> InputEditorStyle {
    let colors = palette(cx);
    InputEditorStyle {
        foreground: hsla(colors.text.primary),
        muted_foreground: hsla(colors.text.tertiary),
        selection: hsla(colors.state.pressed),
        caret: hsla(colors.text.primary),
        ..InputEditorStyle::default()
    }
}

/// Where the chat bar's picker is: choosing a provider, then one of its models, then (in a project) the agent.
#[derive(Debug, Clone, PartialEq)]
enum PickerStep {
    Provider,
    Model(Provider),
    Agent(Provider, String),
}

/// The account an agent moving to `provider` uses: the first the project allows of that provider, or (a project that
/// allows any) that provider's default, else its first. `None` when there is none.
pub fn account_for(
    provider: Provider,
    allowed: &[String],
    accounts: &[protocol::accounts::AccountInfo],
) -> Option<String> {
    let of: Vec<&protocol::accounts::AccountInfo> = accounts
        .iter()
        .filter(|account| account.provider == provider)
        .collect();
    if allowed.is_empty() {
        return of
            .iter()
            .find(|account| account.is_default)
            .or_else(|| of.first())
            .map(|account| account.id.clone());
    }
    allowed
        .iter()
        .find(|id| of.iter().any(|account| &account.id == *id))
        .cloned()
}

impl Composer {
    /// Step 1 → 2: the provider's models, read if this composer hasn't them.
    fn choose_provider(&mut self, provider: Provider, cx: &mut Context<Self>) {
        self.step = PickerStep::Model(provider);
        let own = store::state(cx)
            .bots
            .iter()
            .find(|bot| *bot.id == *self.bot_id)
            .map(|bot| bot.provider);
        if own != Some(provider) && !self.picker_models.contains_key(&provider) {
            let listed = store::request::<method::ModelsList>(cx, ProviderParams { provider });
            let more = store::request::<method::ModelsMore>(cx, ProviderParams { provider });
            cx.spawn(async move |this, cx| {
                guarded_async("list a provider's models", async move {
                    let listed = listed.await.unwrap_or_default();
                    let more = more.await.unwrap_or_default();
                    let _ = this.update(cx, |this, cx| {
                        this.picker_models.insert(provider, (listed, more));
                        cx.notify();
                    });
                })
                .await;
            })
            .detach();
        }
        cx.notify();
    }

    /// Step 2 → 3 in a project; outside one the choice is this agent's.
    fn choose_model(
        &mut self,
        provider: Provider,
        model: String,
        in_project: bool,
        cx: &mut Context<Self>,
    ) {
        if in_project {
            self.step = PickerStep::Agent(provider, model);
            cx.notify();
        } else {
            let me = self.bot_id.to_string();
            self.apply_choice(me, provider, model, cx);
        }
    }

    /// Gives `target` the provider and model (a new provider with an account the project allows), then, for another
    /// agent, hands the conversation over and opens its chat. A refusal stays here, in the problem line.
    fn apply_choice(
        &mut self,
        target: String,
        provider: Provider,
        model: String,
        cx: &mut Context<Self>,
    ) {
        let state = store::state(cx);
        let Some(bot) = state.bots.iter().find(|bot| bot.id == target).cloned() else {
            return;
        };
        let mut patch = BotPatch::default();
        let mut fresh = false;
        if bot.provider != provider {
            let allowed = super::project_panel::project_of(&self.bot_id, cx)
                .map(|(_, allowed)| allowed)
                .unwrap_or_default();
            let accounts = state.accounts.clone().unwrap_or_default();
            patch.provider = Some(provider);
            patch.model = Some(model);
            patch.account_id = account_for(provider, &allowed, &accounts).map(Some);
            fresh = true;
        } else if bot.model != model {
            patch.model = Some(model);
        }
        let here = target == *self.bot_id;
        // Another agent is always asked, even with nothing to change: its update refuses while it works on a task.
        let update = (!here || patch != BotPatch::default()).then(|| {
            store::request::<method::BotsUpdate>(
                cx,
                BotsUpdate {
                    id: target.clone(),
                    patch,
                },
            )
        });
        let from = self.bot_id.to_string();
        self.problem = None;
        cx.spawn(async move |this, cx| {
            guarded_async("apply the picker's choice", async move {
                if let Some(update) = update
                    && let Err(error) = update.await
                {
                    let _ = this.update(cx, |this, cx| {
                        this.problem = Some(error_text(&error).into());
                        cx.notify();
                    });
                    return;
                }
                if here {
                    if fresh {
                        cx.update(|cx| super::catching_up::start(&target, cx));
                    }
                    return;
                }
                // An older PC doesn't know hand-overs: the chat still opens.
                let handed = cx.update(|cx| {
                    store::request::<method::ChatHandOver>(
                        cx,
                        protocol::project_chat::HandOver {
                            bot_id: target.clone(),
                            from_bot_id: from.clone(),
                        },
                    )
                });
                let _ = handed.await;
                cx.update(|cx| {
                    super::catching_up::start(&target, cx);
                    crate::ui::shell::route::Navigate::navigate(
                        cx,
                        crate::ui::shell::route::Route::Chat(target.clone()),
                    );
                });
            })
            .await;
        })
        .detach();
    }
}

/// Text waiting to start a bot's draft (Ask the lead): its composer takes it, at the end of what is typed, and the
/// keyboard, the next time it draws.
#[derive(Default)]
struct Starters(std::collections::HashMap<String, String>);

impl gpui::Global for Starters {}

/// Starts `bot_id`'s draft with `text`, in its chat's message box.
pub fn start_with(bot_id: &str, text: &str, cx: &mut App) {
    cx.default_global::<Starters>()
        .0
        .insert(bot_id.to_owned(), text.to_owned());
    cx.refresh_windows();
}

/// Each bot's composer while its chat shows, for tests that read the draft.
#[cfg(test)]
#[derive(Default)]
struct Shown(std::collections::HashMap<String, gpui::WeakEntity<Composer>>);

#[cfg(test)]
impl gpui::Global for Shown {}

/// What is typed in `bot_id`'s message box, while its chat shows.
#[cfg(test)]
pub fn draft_of(bot_id: &str, cx: &App) -> Option<String> {
    let composer = cx.try_global::<Shown>()?.0.get(bot_id)?.upgrade()?;
    Some(composer.read(cx).draft(cx))
}

impl Composer {
    /// Takes a waiting starter: the draft becomes it (after what is typed), and the field the keyboard.
    fn take_starter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            let me = cx.entity().downgrade();
            cx.default_global::<Shown>()
                .0
                .insert(self.bot_id.to_string(), me);
        }
        let Some(text) = cx
            .try_global::<Starters>()
            .and_then(|starters| starters.0.get(self.bot_id.as_ref()).cloned())
        else {
            return;
        };
        cx.default_global::<Starters>()
            .0
            .remove(self.bot_id.as_ref());
        let typed = self.draft(cx);
        let value = if typed.trim().is_empty() {
            text
        } else {
            format!("{typed} {text}")
        };
        self.field.update(cx, |field, cx| {
            field.set_value(value, window, cx);
            field.focus(window, cx);
        });
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.take_starter(window, cx);
        let Some(bot) = store::state(cx)
            .bots
            .iter()
            .find(|bot| *bot.id == *self.bot_id)
            .cloned()
        else {
            return div().into_any_element();
        };
        self.list_models(bot.provider, cx);
        self.follow_name(&bot.name, window, cx);
        let state = store::state(cx);
        let messages = state
            .conversations
            .get(self.bot_id.as_ref())
            .map(|conversation| conversation.messages.as_slice())
            .unwrap_or_default();
        let has_text = !self.text.trim().is_empty();
        let stop = !has_text && can_stop(bot.state, messages);
        let waiting_on_you = bot.state == BotState::Waiting && messages.iter().any(holds_turn);
        let local = state.host.is_none();
        let host = state.host.clone();
        let refused = !local && uploads_refused(cx);
        let held = self.held(&host).is_some();
        let options = self
            .mention
            .as_ref()
            .map(|mention| self.options(&mention.query, cx))
            .unwrap_or_default();

        // The card lifts 2 px while the field has the focus (Aegis composer focus), on the calm spring.
        let lift = if self.focused {
            theme(cx).motion.distance.lift
        } else {
            0.
        };
        // Focus by Tab is a keyboard action: the card is lifted at once (the plan's T2.3 rule), as under reduced motion.
        if self.lift.target != lift {
            if crate::motion::keyboard::Trigger::of(window).snaps(cx) {
                self.lift.snap(lift);
            } else {
                self.lift.set_target(lift);
            }
        }
        if self.lift.step(clock::dt(cx)) {
            clock::keep_moving(window, cx);
        }

        // Kiln on a Mac draws the one-row composer on its glass and chip recipes (plan 0.7.LG2).
        let glass = crate::ui::style::liquid(cx).map(|set| (set.glass.clone(), set.chip.clone()));
        let kiln = glass.is_some();
        // Whether this device has dictation: without it Kiln's one button has no mic.
        let can_dictate = voice::backend(cx).is_some();

        // The send button wakes with a snappy pop when there is something to send (motion.html "Composer"). Typing is no
        // command, so only reduced motion lands it at once. Kiln's glyph is always whole: with nothing to do it dims.
        let snappy = theme(cx).motion.spring.snappy.clone();
        let pop = crate::motion::keyed::spring(
            &format!("composer.{}.round.pop", self.bot_id),
            pop_target(kiln, stop, has_text),
            &snappy,
            24.,
            reduced::is_on(cx),
            window,
            cx,
        );

        // The model pill is a Tab stop, as every menu's trigger is: Enter or Space opens its menu.
        let model_focus = focus_handle(&format!("composer.{}.model.open", self.bot_id), window, cx);
        // The field's handle is kept under its id, so an answered approval can hand the keys back to it (A4).
        let field_id = format!("composer.{}.field", self.bot_id);
        let field_focus = self.field.focus_handle(cx);
        crate::ui::primitives::remember_focus(&field_id, &field_focus, cx);
        let theme = theme(cx);
        let colors = palette(cx);
        let spacing = spacing(cx);
        let id = self.bot_id.clone();
        let entity = cx.entity().downgrade();

        let hint = if waiting_on_you {
            Some((true, format!("{} is waiting for your approval", bot.name)))
        } else if bot.state == BotState::Working {
            Some((
                false,
                format!(
                    "{} is working. Your message joins this turn, or queues if it can't.",
                    bot.name
                ),
            ))
        } else {
            None
        };

        // The files of this chat's PC: on another PC's chat, each with how its upload is going.
        let chips: Vec<AnyElement> = self
            .files
            .iter()
            .filter(|file| file.goes_to(&host))
            .map(|file| {
                let name = SharedString::from(file_name(&file.path).to_owned());
                let state = file.upload.as_ref().map(|upload| upload.state.clone());
                let (status, failed) = match &state {
                    Some(UploadState::Queued) => (Some("Waiting".to_owned()), false),
                    Some(UploadState::Sending { sent, total }) => {
                        (Some(format!("{}%", percent(*sent, *total))), false)
                    }
                    Some(UploadState::Failed(_)) => (Some("Couldn't upload".to_owned()), true),
                    _ => (None, false),
                };
                let label = match &state {
                    Some(UploadState::Queued) => format!("{name}, waiting to upload"),
                    Some(UploadState::Sending { .. }) => {
                        format!("{name}, uploading {}", status.clone().unwrap_or_default())
                    }
                    Some(UploadState::Failed(why)) => format!("{name}, couldn't upload: {why}"),
                    _ => name.to_string(),
                };
                let remove = {
                    let (entity, file_id) = (entity.clone(), file.id);
                    let sending = matches!(
                        state,
                        Some(UploadState::Queued | UploadState::Sending { .. })
                    );
                    IconButton::new(
                        format!("composer.{id}.file.{}.remove", file.id),
                        "x",
                        if sending {
                            format!("Cancel uploading {name}")
                        } else {
                            format!("Remove {name}")
                        },
                    )
                    .on_press(move |_, cx| {
                        let _ = entity.update(cx, |this, cx| this.remove_file(file_id, cx));
                    })
                };
                let retry = failed.then(|| {
                    let (entity, file_id) = (entity.clone(), file.id);
                    IconButton::new(
                        format!("composer.{id}.file.{}.retry", file.id),
                        "rotate-cw",
                        format!("Retry uploading {name}"),
                    )
                    .on_press(move |_, cx| {
                        let _ = entity.update(cx, |this, cx| this.retry_upload(file_id, cx));
                    })
                });
                div()
                    .semantic(format!("composer.{id}.file.{}", file.id), Role::ListItem)
                    .aria_label(SharedString::from(label))
                    .h(r(36.))
                    .max_w(r(280.))
                    .flex()
                    .items_center()
                    .gap(r(theme.space.s8))
                    .pl(r(theme.space.s12))
                    .pr(r(theme.space.s4))
                    .rounded(r(theme.radius.field))
                    // On Kiln's glass field too: the chip recipe's fill is too dark there for "Couldn't upload".
                    .bg(hsla(colors.surface.panel))
                    .type_style(&theme.typography.desktop.small)
                    .text_color(hsla(colors.text.primary))
                    .child(
                        svg()
                            .path(if failed {
                                "icons/i/175/circle-alert.svg"
                            } else {
                                "icons/i/175/file-text.svg"
                            })
                            .size(r(15.))
                            .flex_none()
                            .text_color(hsla(if failed {
                                colors.danger.text
                            } else {
                                colors.icon.base
                            })),
                    )
                    .child(div().min_w_0().truncate().child(name))
                    .when_some(status, |chip, status| {
                        chip.child(
                            div()
                                .flex_none()
                                .text_color(hsla(if failed {
                                    colors.danger.text
                                } else {
                                    colors.text.secondary
                                }))
                                .child(status),
                        )
                    })
                    .children(retry)
                    .child(remove)
                    .into_any_element()
            })
            .collect();

        let mention_list = self
            .mention
            .as_ref()
            .filter(|_| !options.is_empty())
            .map(|mention| {
                // A listbox the field owns, as the TypeScript's was (M4 review C2): the arrows move the selected
                // option while the field keeps the keyboard.
                let rows = options.iter().enumerate().map(|(index, option)| {
                    let highlighted = index == mention.highlighted;
                    let pick = entity.clone();
                    div()
                        .semantic(
                            format!("composer.{id}.mention.{}", option.id),
                            Role::ListBoxOption,
                        )
                        .aria_label(SharedString::from(option.name.clone()))
                        .aria_selected(highlighted)
                        // The screen reader's current option. gpui honours the claim only while an ancestor holds
                        // the focus, and the field's input is a sibling of this list, so for now it is a no-op.
                        .when(highlighted, |row| row.aria_active_descendant())
                        .h(r(36.))
                        .flex()
                        .items_center()
                        .gap(r(theme.space.s10))
                        .px(r(theme.space.s10))
                        .rounded(r(theme.radius.sm))
                        .cursor_pointer()
                        .when(highlighted, |row| row.bg(hsla(colors.state.hover)))
                        .type_style(&theme.typography.desktop.ui)
                        .text_color(hsla(colors.text.primary))
                        .on_click(move |_, window, cx| {
                            guarded("pick a mention", || {
                                let _ = pick.update(cx, |this, cx| {
                                    if let Some(mention) = &mut this.mention {
                                        mention.highlighted = index;
                                    }
                                    this.pick_mention(window, cx);
                                });
                            });
                        })
                        .child(
                            BotAvatar::new(option.color, option.shape, theme.size.avatar20)
                                .pose(Pose::of(option.state)),
                        )
                        .child(SharedString::from(option.name.clone()))
                });
                div()
                    .semantic(format!("composer.{id}.mentions"), Role::ListBox)
                    .aria_label("Mention an agent")
                    .absolute()
                    .bottom_full()
                    .left(r(theme.space.s12))
                    .mb(r(theme.space.s8))
                    .min_w(r(240.))
                    .p(r(theme.space.s6))
                    .bg(hsla(colors.surface.raised))
                    .rounded(r(theme.radius.md))
                    .border_t_1()
                    .border_color(hsla(colors.overlay.highlight))
                    .shadow(shadows(&theme.shadow.light.raised))
                    .children(rows)
            });
        let listing = mention_list.is_some();

        // "Claude" and "Opus (latest)": the model pill names the model; the account has its own pill.
        let (provider, model, account) = {
            let label = model_label(bot.provider, &bot.model);
            match label.split_once(" · ") {
                Some((provider, model)) => (provider.to_owned(), model.to_owned(), None::<String>),
                None => (label, String::new(), None),
            }
        };
        // The account pill: the account in use, opening the provider's accounts. An older PC without accounts has none.
        let account_pill = store::state(cx).accounts.clone().map(|accounts| {
            let in_use = bot
                .effective_account_id
                .clone()
                .flatten()
                .and_then(|id| accounts.iter().find(|account| account.id == id).cloned());
            let label: SharedString = in_use
                .map_or_else(|| "No account".to_owned(), |account| account.label)
                .into();
            let bot_id = bot.id.clone();
            let missing = label.as_ref() == "No account";
            crate::ui::primitives::button::Pill::new(format!("composer.{id}.account"), label)
                .small()
                .variant(if missing {
                    crate::ui::primitives::button::PillVariant::Danger
                } else {
                    crate::ui::primitives::button::PillVariant::Grey
                })
                .on_press(move |window, cx| super::accounts_dialog::open(&bot_id, window, cx))
                .into_any_element()
        });
        if self.picker_closed.get() {
            self.step = PickerStep::Provider;
        }
        let model_pill = {
            let closed = self.picker_closed.clone();
            let trigger_id = format!("composer.{id}.model.open");
            let (provider, model) = (SharedString::from(provider), SharedString::from(model));
            let chip = glass.as_ref().map(|(_, chip)| chip.clone());
            let pill = move |open: bool, window: &Window, cx: &App| {
                closed.set(!open);
                let theme = crate::ui::style::theme(cx);
                let colors = palette(cx);
                let trigger = div()
                    .semantic(trigger_id.clone(), Role::Button)
                    .aria_label(SharedString::from(format!("Model: {provider} {model}")))
                    .aria_expanded(open)
                    .track_focus(&model_focus)
                    .relative();
                // Kiln: a 28 pt chip at the field's right end that names the model alone (the header names the
                // provider beside it), or the provider when no model is named. In a field too narrow for the name it
                // ends with an ellipsis.
                if let Some(chip) = &chip {
                    let (label, colour) = if model.is_empty() {
                        (provider.clone(), chip.content)
                    } else if let Some(account) = &account {
                        (
                            SharedString::from(format!("{account} · {model}")),
                            colors.text.primary,
                        )
                    } else {
                        (model.clone(), colors.text.primary)
                    };
                    let (hover, pressed) =
                        (liquid::gradient(chip.hover), liquid::gradient(chip.pressed));
                    return trigger
                        .h(r(liquid::GHOST))
                        .pl(r(theme.space.s10))
                        .pr(r(theme.space.s8))
                        .flex()
                        .items_center()
                        .gap(r(3.))
                        .rounded_full()
                        .cursor_pointer()
                        .bg(liquid::gradient(if open { chip.hover } else { chip.fill }))
                        .hover(move |style| style.bg(hover))
                        .active(move |style| style.bg(pressed))
                        .type_style(&theme.typography.desktop.small)
                        .font_weight(gpui::FontWeight(500.))
                        .text_color(hsla(colour))
                        .whitespace_nowrap()
                        .child(div().min_w_0().truncate().child(label))
                        .child(
                            svg()
                                .path("icons/i/175/chevron-down.svg")
                                .size(r(14.))
                                .flex_none()
                                .text_color(hsla(colors.icon.muted)),
                        )
                        .children(liquid::ring_or_reveal_inside(&model_focus, window, cx))
                        .into_any_element();
                }
                trigger
                    .h(r(36.))
                    .px(r(theme.space.s14))
                    .flex()
                    .items_center()
                    .gap(r(theme.space.s8))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(hsla(if open {
                        colors.state.panel_hover
                    } else {
                        colors.surface.panel
                    }))
                    .hover(|style| style.bg(hsla(colors.state.panel_hover)))
                    .type_style(&theme.typography.desktop.ui)
                    .text_color(hsla(colors.text.secondary))
                    .whitespace_nowrap()
                    .child(provider.clone())
                    .child(
                        div()
                            .font_weight(gpui::FontWeight(500.))
                            .text_color(hsla(colors.text.primary))
                            .child(model.clone()),
                    )
                    .children(ring_or_reveal(&model_focus, theme.radius.pill, window, cx))
                    .into_any_element()
            };
            // The chip sits at the field's right end, so its menu opens above it from its right edge.
            let mut menu = Menu::new(SharedString::from(format!("composer.{id}.model")), pill)
                .anchor(if kiln {
                    gpui::Anchor::BottomRight
                } else {
                    gpui::Anchor::BottomLeft
                })
                .offset(px(8.));
            if kiln {
                menu = menu.shrinks();
            }
            let project = super::project_panel::project_of(&self.bot_id, cx);
            let in_project = project.is_some();
            let state = store::state(cx);
            let accounts = state.accounts.clone();
            let bots = state.bots.clone();
            let back = |step: PickerStep| {
                let pick = entity.clone();
                MenuItem::new(format!("composer.{id}.back"), "Back", move |_, cx| {
                    let _ = pick.update(cx, |this, cx| {
                        this.step = step.clone();
                        cx.notify();
                    });
                })
                .icon("chevron-left")
                .keep_open()
            };
            match self.step.clone() {
                // Step 1: the providers. One with no account this agent may use is shown but can't be chosen.
                PickerStep::Provider => {
                    let allowed = project
                        .as_ref()
                        .map(|(_, allowed)| allowed.clone())
                        .unwrap_or_default();
                    for (provider, word, key) in [
                        (Provider::Claude, "Claude", "claude"),
                        (Provider::Codex, "Codex (GPT)", "codex"),
                        (Provider::Antigravity, "Antigravity (Gemini)", "antigravity"),
                        (Provider::OpenCode, "OpenCode", "opencode"),
                    ] {
                        // Disabled only when the provider has accounts and the project allows none of them; a provider
                        // with no account at all offers to add one in its step.
                        let usable = accounts.as_ref().is_none_or(|accounts| {
                            !accounts.iter().any(|account| account.provider == provider)
                                || account_for(provider, &allowed, accounts).is_some()
                        });
                        let pick = entity.clone();
                        let mut item = MenuItem::new(
                            format!("composer.{id}.provider.{key}"),
                            word,
                            move |_, cx| {
                                let _ =
                                    pick.update(cx, |this, cx| this.choose_provider(provider, cx));
                            },
                        )
                        .keep_open()
                        .checked(bot.provider == provider);
                        if !usable {
                            item = item.disabled(true).detail(if in_project {
                                "No account allowed in this project"
                            } else {
                                "No account"
                            });
                        }
                        menu = menu.item(item);
                    }
                    menu
                }
                // Step 2: the provider's models, then its hidden ones, then (this agent's provider) Other model….
                PickerStep::Model(provider) => {
                    menu = menu.item(back(PickerStep::Provider));
                    let own = provider == bot.provider;
                    let none = accounts.as_ref().is_some_and(|accounts| {
                        !accounts.iter().any(|account| account.provider == provider)
                    });
                    if none {
                        let word = match provider {
                            Provider::Claude => "Claude",
                            Provider::Codex => "Codex",
                            Provider::Antigravity => "Antigravity",
                            Provider::OpenCode => "OpenCode",
                        };
                        menu = menu.item(
                            MenuItem::new(
                                format!("composer.{id}.add_account"),
                                format!("Add an account for {word} first"),
                                move |window, cx| {
                                    if matches!(
                                        provider,
                                        Provider::Antigravity | Provider::OpenCode
                                    ) {
                                        // Their account is their command's sign-in: Settings says how.
                                        crate::ui::shell::route::Navigate::navigate(
                                            cx,
                                            crate::ui::shell::route::Route::Settings(
                                                crate::ui::shell::route::Section::Accounts,
                                            ),
                                        );
                                    } else {
                                        crate::ui::settings::open_add_account(
                                            provider, false, window, cx,
                                        )
                                    }
                                },
                            )
                            .icon("plus"),
                        );
                    }
                    let (listed, more) = if own {
                        (self.models.clone(), self.more.clone())
                    } else {
                        match self.picker_models.get(&provider) {
                            Some((listed, more)) => (Some(listed.clone()), more.clone()),
                            None => (None, Vec::new()),
                        }
                    };
                    let models = listed.clone().unwrap_or_default();
                    if listed.is_none() {
                        menu = menu.note("The models show once this PC lists them.");
                    } else if models.is_empty() && provider == Provider::Codex {
                        menu = menu.note("Sign in to Codex to see its models.");
                    }
                    let more_heading = (!more.is_empty()).then_some(models.len());
                    let all: Vec<ModelInfo> = models.into_iter().chain(more).collect();
                    for (place, model) in all.into_iter().enumerate() {
                        if more_heading == Some(place) {
                            menu = menu
                                .rule()
                                .note_with_id(format!("composer.{id}.model.more"), "More models");
                        }
                        let (pick, value) = (entity.clone(), model.id.clone());
                        let mut item = MenuItem::new(
                            format!("composer.{id}.model.{}", model.id),
                            model.label.clone(),
                            move |_, cx| {
                                let _ = pick.update(cx, |this, cx| {
                                    this.choose_model(provider, value.clone(), in_project, cx)
                                });
                            },
                        )
                        .checked(own && model.id == bot.model);
                        if in_project {
                            item = item.keep_open();
                        }
                        menu = menu.item(item);
                    }
                    if own {
                        let other = SharedString::from(bot.id.clone());
                        menu = menu.rule().item(MenuItem::new(
                            format!("composer.{id}.model.other"),
                            "Other model…",
                            move |window, cx| super::other_model::open(other.clone(), window, cx),
                        ));
                    }
                    menu
                }
                // Step 3 (a project): which agent gets it, this chat's first; then Add more….
                PickerStep::Agent(provider, model) => {
                    menu = menu.item(back(PickerStep::Model(provider)));
                    if let Some((project, allowed)) = project {
                        let mut members = project.input.members.clone();
                        members.sort_by_key(|member| member.bot_id != *self.bot_id);
                        for member in members {
                            let name = bots
                                .iter()
                                .find(|bot| bot.id == member.bot_id)
                                .map_or_else(|| member.bot_id.clone(), |bot| bot.name.clone());
                            let roles: Vec<&str> = member
                                .roles
                                .iter()
                                .map(|role| match role {
                                    protocol::projects::ProjectRole::Lead => "Lead",
                                    protocol::projects::ProjectRole::Developer => "Developer",
                                    protocol::projects::ProjectRole::Reviewer => "Reviewer",
                                    protocol::projects::ProjectRole::Tester => "Tester",
                                })
                                .collect();
                            let (pick, target, value) =
                                (entity.clone(), member.bot_id.clone(), model.clone());
                            let mut item = MenuItem::new(
                                format!("composer.{id}.agent.{}", member.bot_id),
                                format!("{name} · {}", roles.join(", ")),
                                move |_, cx| {
                                    let _ = pick.update(cx, |this, cx| {
                                        this.apply_choice(
                                            target.clone(),
                                            provider,
                                            value.clone(),
                                            cx,
                                        )
                                    });
                                },
                            );
                            if member.bot_id == *self.bot_id {
                                item = item.detail("this chat");
                            }
                            menu = menu.item(item);
                        }
                        let me = self.bot_id.to_string();
                        menu = menu.rule().item(
                            MenuItem::new(
                                format!("composer.{id}.add_more"),
                                "Add more…",
                                move |window, cx| {
                                    super::add_more::open(
                                        project.clone(),
                                        allowed.clone(),
                                        me.clone(),
                                        window,
                                        cx,
                                    )
                                },
                            )
                            .icon("plus"),
                        );
                    }
                    menu
                }
            }
        };

        // Attach works on every chat: another PC's takes the files as uploads. A PC from before uploads can't, and then
        // Attach is unavailable and its name says what to do (the TypeScript's aria-disabled with its reason).
        let attach = {
            let entity = entity.clone();
            let name = if refused {
                UPLOADS_UNSUPPORTED.trim_end_matches('.')
            } else {
                "Attach files"
            };
            // Kiln's is the 40 pt glass one; `large` changes nothing anywhere else.
            IconButton::new(format!("composer.{id}.attach"), "plus", name)
                .variant(IconVariant::Grey)
                .large()
                .disabled(refused)
                .on_press(move |_, cx| {
                    let _ = entity.update(cx, |this, cx| this.pick_files(cx));
                })
        };
        let mention = {
            let entity = entity.clone();
            IconButton::new(
                format!("composer.{id}.mention"),
                "at-sign",
                "Mention an agent",
            )
            .variant(IconVariant::Grey)
            // Inside Kiln's glass field it is a ghost; `ghost` changes nothing anywhere else.
            .ghost()
            .on_press(move |window, cx| {
                let _ = entity.update(cx, |this, cx| this.start_mention(window, cx));
            })
        };
        let dictating = self.dictation.is_some();
        let mic = {
            let entity = entity.clone();
            IconButton::new(
                format!("composer.{id}.dictate"),
                "mic",
                if dictating {
                    "Stop dictating"
                } else {
                    "Start dictation"
                },
            )
            .variant(if dictating {
                IconVariant::Dark
            } else {
                IconVariant::Grey
            })
            .on_press(move |_, cx| {
                let _ = entity.update(cx, |this, cx| this.toggle_dictation(cx));
            })
        };
        // Stop and Send are one button under one id, so a focused Stop that turns into Send keeps the focus (M4 review
        // A4). Send with nothing to send is unavailable: no Tab stop, though a focused one keeps the focus.
        let round = if kiln {
            // Kiln: the same button is also the mic where the device has dictation, and always ink. Send waits for the
            // files as the card's does, and with nothing to send it is unavailable as the card's is.
            let entity = entity.clone();
            let action = Round::now(has_text, dictating, stop, can_dictate);
            let (icon, bold, name) = action.face(&bot.name);
            let button = IconButton::new(format!("composer.{id}.round"), icon, name)
                .variant(IconVariant::Dark)
                .large()
                .disabled(action == Round::Send && (held || !has_text))
                .on_press(move |window, cx| {
                    let _ = entity.update(cx, |this, cx| match action {
                        Round::Send => this.send(window, cx),
                        Round::Stop => this.stop(cx),
                        Round::StopDictating | Round::Dictate => this.toggle_dictation(cx),
                    });
                });
            if bold { button.bold() } else { button }
        } else {
            let entity = entity.clone();
            let (icon, name): (&'static str, SharedString) = if stop {
                ("square", format!("Stop {}", bot.name).into())
            } else {
                ("arrow-up", "Send".into())
            };
            // Send waits while a file of this chat is still uploading, or failed.
            let can_send = has_text && !held;
            IconButton::new(format!("composer.{id}.round"), icon, name)
                .icon_scale(pop)
                .variant(if stop || can_send {
                    IconVariant::Dark
                } else {
                    IconVariant::Grey
                })
                .disabled(!stop && !can_send)
                .on_press(move |window, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        if stop {
                            this.stop(cx);
                        } else {
                            this.send(window, cx);
                        }
                    });
                })
        };

        // While dictating: what it's doing, and a way out (the TypeScript's `DictationStatus`).
        let dictation_line = self.dictation.as_ref().map(|dictation| {
            let doing = match dictation.phase {
                Some(SpeechPhase::Listening) => "Listening…",
                Some(SpeechPhase::Transcribing) => "Transcribing…",
                _ => "Preparing voice…",
            };
            let cancel = entity.clone();
            // Kiln's round button is Send while there is text, so the line itself then offers to finish.
            let finish = (kiln && has_text).then(|| {
                let finish = entity.clone();
                Link::new(format!("composer.{id}.dictation.stop"), "Stop dictating").on_press(
                    move |_, cx| {
                        let _ = finish.update(cx, |this, cx| this.toggle_dictation(cx));
                    },
                )
            });
            div()
                .semantic(format!("composer.{id}.dictation"), Role::Status)
                .aria_label(doing)
                .flex()
                .items_center()
                .gap(r(theme.space.s12))
                .px(r(theme.space.s6))
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.secondary))
                .child(div().flex_1().min_w_0().child(doing))
                .children(finish)
                .child(
                    Link::new(
                        format!("composer.{id}.dictation.cancel"),
                        "Cancel dictation",
                    )
                    .quiet()
                    .on_press(move |window, cx| {
                        let _ = cancel.update(cx, |this, cx| {
                            this.cancel_dictation(cx);
                            // The line goes with the dictation, so the keyboard carries on from the field.
                            this.field.update(cx, |field, cx| field.focus(window, cx));
                            cx.notify();
                        });
                    }),
                )
        });

        let voice_line = self.voice_note.clone().map(|note| {
            let recovered = self.recovered.is_some();
            let (insert, discard) = (entity.clone(), entity.clone());
            div()
                .semantic(format!("composer.{id}.voice"), Role::Status)
                .aria_label(note.clone())
                .flex()
                .items_center()
                .gap(r(theme.space.s12))
                .px(r(theme.space.s6))
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.secondary))
                .child(div().flex_1().min_w_0().child(note))
                .when(recovered, |line| {
                    line.child(
                        Link::new(format!("composer.{id}.voice.insert"), "Insert transcript")
                            .on_press(move |window, cx| {
                                let _ =
                                    insert.update(cx, |this, cx| this.insert_recovered(window, cx));
                            }),
                    )
                    .child(
                        Link::new(format!("composer.{id}.voice.discard"), "Discard")
                            .quiet()
                            .on_press(move |_, cx| {
                                let _ = discard.update(cx, |this, cx| {
                                    this.recovered = None;
                                    this.voice_note = None;
                                    cx.notify();
                                });
                            }),
                    )
                })
        });

        let body = field_type(cx).clone();
        // The field owns the mention list (a combo box, as the room composer's is) and reports its input's focus to
        // the test driver (M4 review C4).
        let field = div()
            .semantic(field_id, Role::ComboBox)
            .aria_label(SharedString::from(format!("Message {}", bot.name)))
            .aria_expanded(listing)
            .semantic_focus(&field_focus)
            .when(self.mention.is_some(), |field| {
                field.key_context(keymap::MENTIONS)
            })
            .map(|field| {
                if !kiln {
                    return field
                        .px(r(theme.space.s6))
                        .pt(r(theme.space.s6))
                        .pb(r(spacing.composer_text_to_buttons));
                }
                // Kiln: the text starts 16 pt in, and one line of it stands as high as the @ and the chip beside it,
                // 5 pt inside the glass. A press on that room puts the caret in the field.
                let line = ((liquid::GHOST - body.line_height) / 2.).max(0.);
                let input = self.field.clone();
                field
                    .flex_grow(1.)
                    .flex_shrink(1.)
                    .flex_basis(r(TEXT_ROOM))
                    .min_w_0()
                    .pl(r(theme.space.s16))
                    .py(r(FIELD_INSET + line))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        guarded("put the caret in the message", || {
                            input.update(cx, |input, cx| input.focus(window, cx));
                            // The field has the keys now: nothing it sits in may take them on the same press.
                            window.prevent_default();
                        });
                    })
            })
            .type_style(&body)
            .text_color(hsla(colors.text.primary))
            .map(|field| {
                if !kiln {
                    return field.child(Textarea::new(&self.field));
                }
                // Kiln: the text's own box has a name, so its place in the glass can be measured.
                let text = format!("composer.{id}.text");
                field.child(
                    div()
                        .debug_selector(move || text)
                        .child(Textarea::new(&self.field)),
                )
            });

        let on_send = entity.clone();
        let (up, down, pick, close) = (
            entity.clone(),
            entity.clone(),
            entity.clone(),
            entity.clone(),
        );
        let drop = entity.clone();
        let composer = div()
            .key_context(keymap::COMPOSER)
            .on_action(move |_: &Send, window, cx| {
                guarded("send by Enter", || {
                    let _ = on_send.update(cx, |this, cx| this.send(window, cx));
                });
            })
            .on_action(move |_: &MentionUp, _, cx| {
                guarded("move the mention up", || {
                    let _ = up.update(cx, |this, cx| this.move_mention(-1, cx));
                });
            })
            .on_action(move |_: &MentionDown, _, cx| {
                guarded("move the mention down", || {
                    let _ = down.update(cx, |this, cx| this.move_mention(1, cx));
                });
            })
            .on_action(move |_: &MentionPick, window, cx| {
                guarded("pick the mention", || {
                    let _ = pick.update(cx, |this, cx| this.pick_mention(window, cx));
                });
            })
            .on_action(move |_: &MentionClose, _, cx| {
                guarded("close the mentions", || {
                    let _ = close.update(cx, |this, cx| {
                        this.mention = None;
                        cx.notify();
                    });
                });
            })
            .flex_none()
            .w_full()
            .px(r(spacing.composer_outer.sides))
            .pt(r(spacing.composer_outer.top))
            .pb(r(spacing.composer_outer.bottom));
        let hint = hint.map(|(dot, hint)| {
            div()
                .semantic(format!("composer.{id}.hint"), Role::Status)
                .aria_label(SharedString::from(hint.clone()))
                .flex()
                .items_center()
                .gap(r(theme.space.s8))
                .px(r(theme.space.s6))
                // On the card the hint has 2 px over it; Kiln's stands in a column of its own.
                .when(!kiln, |hint| hint.pt(r(theme.space.s2)))
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.secondary))
                .when(dot, |hint| {
                    hint.child(
                        div()
                            .size(r(8.))
                            .flex_none()
                            .rounded_full()
                            .bg(hsla(colors.accent.marker)),
                    )
                })
                .child(hint)
        });
        let files = (!chips.is_empty()).then(|| {
            // Kiln's sit 5 pt inside the glass, as the @ and the chip do.
            let inset = if kiln { FIELD_INSET } else { theme.space.s4 };
            div()
                .semantic(format!("composer.{id}.files"), Role::List)
                .aria_label("Attached files")
                .flex()
                .flex_wrap()
                .gap(r(theme.space.s6))
                .px(r(inset))
                .pt(r(inset))
                .children(chips)
        });
        let composer = match &glass {
            None => composer.child(
                div()
                    .id(SharedString::from(format!("composer.{id}.card")))
                    .debug_selector({
                        let card = format!("composer.{id}.card");
                        move || card
                    })
                    .relative()
                    .top(px(-self.lift.value))
                    .w_full()
                    .flex()
                    .flex_col()
                    .px(r(spacing.composer_card.sides))
                    .pt(r(spacing.composer_card.top))
                    .pb(r(spacing.composer_card.bottom))
                    .bg(hsla(colors.surface.raised))
                    .rounded(r(theme.radius.card))
                    .border_t_1()
                    .border_color(hsla(colors.overlay.highlight))
                    .shadow(shadows(if self.focused {
                        &theme.shadow.light.raised_focus
                    } else {
                        &theme.shadow.light.raised
                    }))
                    // Files dropped on the card come in as attachments; on another PC's chat they upload to it.
                    .drag_over::<ExternalPaths>(|style, _, _, cx| {
                        style.bg(hsla(palette(cx).surface.panel))
                    })
                    .on_drop(move |paths: &ExternalPaths, _, cx| {
                        guarded("drop files", || {
                            let _ = drop.update(cx, |this, cx| {
                                this.attach(paths.paths().to_vec(), cx);
                            });
                        });
                    })
                    .children(mention_list)
                    .children(hint)
                    .children(files)
                    .child(field)
                    .children(dictation_line)
                    .children(voice_line)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(r(theme.space.s8))
                            .child(attach)
                            .child(mention)
                            .children(account_pill)
                            .child(model_pill)
                            .child(div().flex_1())
                            .child(mic)
                            .child(round),
                    ),
            ),
            // Kiln (plan 0.7.LG2): what the card says around its field is said above the row, in line with the field's
            // text. The row is the round +, the glass field and the one round button, their feet level; the field
            // holds the files, the text, the @ and the model chip, and grows with its lines.
            Some((glass, _)) => {
                let rem = f32::from(window.rem_size()) / 16.;
                let stacked = stacks(self.row_width.get(), rem);
                let said = hint.is_some() || dictation_line.is_some() || voice_line.is_some();
                let ring = focus_visible(&field_focus, window).then(|| {
                    let ring = format!("composer.{id}.ring");
                    liquid::ring_around(FIELD_RADIUS, cx).debug_selector(move || ring)
                });
                let lit = liquid::gradient(glass.hover);
                let capsule = div()
                    .debug_selector({
                        let capsule = format!("composer.{id}.capsule");
                        move || capsule
                    })
                    .relative()
                    .map(|capsule| {
                        if stacked {
                            capsule.w_full()
                        } else {
                            capsule.flex_1().min_w_0()
                        }
                    })
                    .min_h(r(liquid::LARGE))
                    .flex()
                    .flex_col()
                    .rounded(r(FIELD_RADIUS))
                    .liquid(glass, Look::Rest)
                    .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(lit))
                    .children(mention_list)
                    .children(files)
                    .child(
                        // The text, then the @ and the chip at its right end: under it when the field is narrow.
                        div()
                            .flex()
                            .flex_wrap()
                            .items_end()
                            .justify_end()
                            .gap(r(theme.space.s4))
                            .pr(r(FIELD_INSET))
                            .child(field)
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w_full()
                                    .flex()
                                    .items_center()
                                    .gap(r(theme.space.s4))
                                    .pb(r(FIELD_INSET))
                                    .child(mention)
                                    .children(account_pill)
                                    .child(model_pill),
                            ),
                    )
                    .children(ring);
                // The field's border and its 16 pt, less each line's own 6 pt: where the field's text starts. Beside
                // the round buttons the field starts after the + and its gap, and ends before the other.
                let beside = if stacked {
                    0.
                } else {
                    liquid::LARGE + theme.space.s8
                };
                // Draws nothing: it reads how wide the row came out. If that asks for the other arrangement, the
                // next frame draws it.
                let measured = {
                    let width = self.row_width.clone();
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            let now = Some(f32::from(bounds.size.width));
                            width.set(now);
                            if stacks(now, rem) != stacked {
                                window.request_animation_frame();
                            }
                        },
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h_0()
                };
                let row = div()
                    .id(SharedString::from(format!("composer.{id}.card")))
                    .debug_selector({
                        let card = format!("composer.{id}.card");
                        move || card
                    })
                    .relative()
                    .w_full()
                    .flex()
                    .gap(r(theme.space.s8))
                    // Files dropped anywhere on the row come in as attachments, as on the card.
                    .on_drop(move |paths: &ExternalPaths, _, cx| {
                        guarded("drop files", || {
                            let _ = drop.update(cx, |this, cx| {
                                this.attach(paths.paths().to_vec(), cx);
                            });
                        });
                    })
                    .child(measured);
                let row = if stacked {
                    row.flex_col().child(capsule).child(
                        div()
                            .flex()
                            .items_center()
                            .child(attach)
                            .child(div().flex_1())
                            .child(round),
                    )
                } else {
                    row.items_end().child(attach).child(capsule).child(round)
                };
                composer
                    .when(said, |composer| {
                        composer.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(r(theme.space.s4))
                                .pl(r(beside + 1. + theme.space.s16 - theme.space.s6))
                                .pr(r(beside))
                                .pb(r(theme.space.s6))
                                .children(hint)
                                .children(dictation_line)
                                .children(voice_line),
                        )
                    })
                    .child(row)
            }
        };
        composer
            .when_some(self.problem.clone(), |composer, problem| {
                composer.child(
                    div()
                        .semantic(format!("composer.{id}.problem"), Role::Alert)
                        .aria_label(problem.clone())
                        .mt(r(theme.space.s6))
                        .px(r(theme.space.s12))
                        .type_style(&theme.typography.desktop.small)
                        .text_color(hsla(theme.color.bot.red))
                        .child(problem),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn card(id: &str, data: serde_json::Value) -> Message {
        let mut base =
            json!({ "approvalId": format!("a-{id}"), "tool": "Write", "detail": "hello.txt" });
        if let (Some(base), Some(extra)) = (base.as_object_mut(), data.as_object()) {
            base.extend(extra.clone());
        }
        Message {
            id: id.into(),
            conversation_id: "b1".into(),
            author: "b1".into(),
            kind: MessageKind::Approval,
            body: "Write hello.txt".into(),
            data: base.as_object().cloned(),
            status: protocol::model::MessageStatus::Done,
            created_at: "2026-09-27T07:14:00.000Z".into(),
        }
    }

    #[test]
    fn offers_stop_while_the_agent_works_or_waits_on_a_tool_card_that_holds_its_turn() {
        let tool = card("m1", json!({ "status": "pending", "rule": null }));
        let answered = card("m3", json!({ "status": "allowed", "rule": null }));
        let typed = card(
            "m4",
            json!({ "status": "pending", "rule": null, "kind": "tool" }),
        );
        assert!(can_stop(BotState::Working, &[]));
        assert!(can_stop(
            BotState::Waiting,
            &[answered.clone(), tool.clone()]
        ));
        assert!(can_stop(BotState::Waiting, &[typed]));
    }

    #[test]
    fn offers_no_stop_for_an_agent_that_only_waits_on_its_routine_or_isnt_running() {
        let tool = card("m1", json!({ "status": "pending", "rule": null }));
        let routine = card("m2", json!({ "status": "pending", "kind": "routine" }));
        let answered = card("m3", json!({ "status": "allowed", "rule": null }));
        assert!(!can_stop(BotState::Waiting, &[routine, answered]));
        assert!(!can_stop(BotState::Waiting, &[]));
        assert!(!can_stop(BotState::Idle, std::slice::from_ref(&tool)));
        assert!(!can_stop(BotState::Paused, &[tool]));
    }

    /// Plan 0.7.LG2, the owner's order for Kiln's one round button: text sends; else a running dictation is finished;
    /// else a working agent is stopped; else it is the mic. Where the device has no dictation (a Mac until M3) there is
    /// no mic: with nothing to send or stop the button is Send still, which has nothing to send.
    #[test]
    fn kilns_round_button_sends_else_stops_dictating_else_stops_the_agent_else_dictates() {
        for can_dictate in [true, false] {
            for (has_text, dictating, stoppable, does) in [
                (true, false, false, Round::Send),
                (true, true, false, Round::Send),
                (true, false, true, Round::Send),
                (true, true, true, Round::Send),
                (false, true, false, Round::StopDictating),
                (false, true, true, Round::StopDictating),
                (false, false, true, Round::Stop),
            ] {
                assert_eq!(
                    Round::now(has_text, dictating, stoppable, can_dictate),
                    does,
                    "text {has_text}, dictating {dictating}, stoppable {stoppable}, dictation {can_dictate}"
                );
            }
        }
        assert_eq!(Round::now(false, false, false, true), Round::Dictate);
        assert_eq!(Round::now(false, false, false, false), Round::Send);
    }

    /// What the mic says where the device has no dictation. Windows' words are origin/main's
    /// (`Composer::toggle_dictation`); a Mac is no PC.
    #[test]
    fn a_device_without_dictation_is_called_what_it_is() {
        assert_eq!(
            no_dictation(Chrome::Windows),
            "Dictation isn't available on this PC yet."
        );
        assert_eq!(
            no_dictation(Chrome::Mac),
            "Dictation isn't available on this Mac yet."
        );
    }

    /// Each thing Kiln's round button does has its own glyph and its own name for a screen reader. Send's arrow is the
    /// design's 2 pt one; the files the app asks for are bundled.
    #[test]
    fn each_of_kilns_round_buttons_has_its_own_glyph_and_name() {
        let faces = [
            (Round::Send, "arrow-up", true, "Send"),
            (Round::StopDictating, "check", false, "Stop dictating"),
            (Round::Stop, "square", false, "Stop Forge"),
            (Round::Dictate, "mic", false, "Start dictation"),
        ];
        for (does, icon, bold, name) in faces {
            assert_eq!(does.face("Forge"), (icon, bold, name.into()), "{does:?}");
            let stroke = if bold { "200" } else { "175" };
            let path = format!("icons/i/{stroke}/{icon}.svg");
            assert!(crate::assets::icon(&path).is_some(), "{path}");
        }
        for (index, one) in faces.iter().enumerate() {
            for other in faces.iter().skip(index + 1) {
                assert_ne!(one.1, other.1, "two of them share a glyph");
                assert_ne!(one.3, other.3, "two of them share a name");
            }
        }
    }

    /// Kiln's round buttons stand beside the field while the row has room for both and a field of 140 pt, and go
    /// under it in anything narrower, at any zoom. A row not laid out yet is taken to be wide.
    #[test]
    fn kilns_round_buttons_go_under_the_field_in_a_row_under_236_pt() {
        assert_eq!(STACK_BELOW, 236.);
        assert!(!stacks(None, 1.));
        assert!(!stacks(Some(236.), 1.));
        assert!(stacks(Some(235.), 1.));
        // At a rem of 25 px (larger text and a zoom) the same 300 px hold only 192 pt.
        assert!(!stacks(Some(300.), 1.));
        assert!(stacks(Some(300.), 25. / 16.));
    }

    /// The round button's glyph: origin/main's `if stop || has_text { 1. } else { 0.86 }` outside Kiln (it rests at 86 %
    /// with nothing to send or stop, and pops whole when there is), and always whole in Kiln, whose one button is the
    /// mic or dims.
    #[test]
    fn the_round_buttons_glyph_rests_at_86_percent_only_outside_kiln_with_nothing_to_do() {
        assert_eq!(pop_target(false, false, false), 0.86);
        assert_eq!(pop_target(false, true, false), 1.);
        assert_eq!(pop_target(false, false, true), 1.);
        assert_eq!(pop_target(false, true, true), 1.);
        for (stop, has_text) in [(false, false), (true, false), (false, true), (true, true)] {
            assert_eq!(
                pop_target(true, stop, has_text),
                1.,
                "Kiln: {stop} {has_text}"
            );
        }
    }

    mod views {
        use std::cell::RefCell;
        use std::rc::Rc;

        use gpui::TestAppContext;
        use protocol::model::{BotState, ModelInfo};
        use protocol::speech::{SpeechEvent, SpeechPhase, SpeechProblem};
        use protocol::wire::method;

        use desktop_host::device_settings::Density;
        use gpui::{px, size};

        use crate::model::dictation::TRANSCRIPT_ADDED;
        use crate::model::state::Connection;
        use crate::model::testing::FakeRpc;
        use crate::ui::chat::tests::{calls_to, chat, message, turns};
        use crate::ui::chat::voice::{self, VoiceBackend};
        use crate::ui::shell::Chrome;
        use crate::ui::shell::route::Route;
        use crate::ui::store;
        use crate::ui::style::{Appearance, spacing};
        use crate::ui::testing::{app, bot, click, draw, node, state, text};

        fn sends() -> FakeRpc {
            FakeRpc::new().on::<method::ChatSend>(|params| {
                Ok(message(
                    "sent",
                    "you",
                    params["text"].as_str().unwrap_or(""),
                    1,
                ))
            })
        }

        /// Checkpoint A's question for the message box, answered from what is painted: what you type, the placeholder
        /// and the caret are the theme's own in light and in dark, each readable on the card. The box takes the
        /// placeholder's and the caret's colours when its chat opens; Settings is another screen, so the chat opens
        /// again after a mode is chosen there, which is the way taken here.
        #[test]
        fn the_message_boxs_text_hint_and_caret_can_be_read_in_light_and_dark() {
            use crate::ui::primitives::painted::{PaintedText, caret_in, contrast, fill_under};
            use crate::ui::shell::route::{Navigate as _, Section};
            use crate::ui::style::{LessTransparency, hsla, palette};
            for chrome in [Chrome::Windows, Chrome::Mac] {
                PaintedText::test(move |cx, painted| {
                    cx.update(|cx| {
                        cx.set_global(chrome);
                        cx.set_global(LessTransparency(false));
                    });
                    let (cx, _) = app(cx, Route::Chat("b1".into()), chat(turns(2), false), sends());
                    for (choice, dark) in [
                        ("settings.appearance.theme.dark", true),
                        ("settings.appearance.theme.light", false),
                    ] {
                        let why = format!("{chrome:?}, dark {dark}");
                        cx.update(|_, cx| cx.navigate(Route::Settings(Section::Appearance)));
                        draw(cx);
                        click(cx, choice);
                        cx.update(|_, cx| cx.navigate(Route::Chat("b1".into())));
                        draw(cx);
                        let (primary, tertiary) = cx.update(|_, cx| {
                            let colors = palette(cx);
                            (hsla(colors.text.primary), hsla(colors.text.tertiary))
                        });
                        assert_eq!(
                            primary.l > 0.5,
                            dark,
                            "{why}: the mode chosen is the mode shown"
                        );
                        painted.forget();
                        draw(cx);
                        let fill = fill_under(cx, "composer.b1.card");
                        let hint = painted.colour_of("Message Forge");
                        // A caret shows in the window that has the keys.
                        cx.update(|window, _| window.activate_window());
                        click(cx, "composer.b1.field");
                        cx.simulate_input("ζζζ");
                        painted.forget();
                        draw(cx);
                        let typed = painted.colour_of("ζζζ");
                        let caret = caret_in(cx, "composer.b1.field");
                        assert_eq!(typed, primary, "{why}: what is typed");
                        assert_eq!(hint, tertiary, "{why}: the placeholder");
                        assert_eq!(caret, primary, "{why}: the caret");
                        for (what, ink, least) in [
                            ("typed", typed, 4.5),
                            ("placeholder", hint, 4.5),
                            ("caret", caret, 3.),
                        ] {
                            let ratio = contrast(ink, fill);
                            assert!(
                                ratio >= least,
                                "{why}: the {what} is {ratio:.2}:1 on the card"
                            );
                        }
                        // Nothing typed is left for the next mode.
                        cx.simulate_keystrokes("backspace backspace backspace");
                    }
                });
            }
        }

        #[gpui::test]
        fn enter_sends_once(cx: &mut TestAppContext) {
            let (cx, calls) = app(cx, Route::Chat("b1".into()), chat(turns(2), false), sends());
            click(cx, "composer.b1.field");
            cx.simulate_input("Run the tests");
            cx.simulate_keystrokes("enter");
            draw(cx);
            // The draft went and was cleared, so a second Enter has nothing to send.
            cx.simulate_keystrokes("enter");
            draw(cx);
            let sent = calls_to(&calls, "chat.send");
            assert_eq!(sent.len(), 1, "{sent:?}");
            assert_eq!(sent[0]["text"], "Run the tests");
            assert_eq!(sent[0]["botId"], "b1");
        }

        #[gpui::test]
        fn shift_enter_starts_a_line_and_sends_nothing(cx: &mut TestAppContext) {
            let (cx, calls) = app(cx, Route::Chat("b1".into()), chat(turns(2), false), sends());
            click(cx, "composer.b1.field");
            cx.simulate_input("First");
            cx.simulate_keystrokes("shift-enter");
            cx.simulate_input("second");
            draw(cx);
            assert!(calls_to(&calls, "chat.send").is_empty());
            cx.simulate_keystrokes("enter");
            draw(cx);
            assert_eq!(calls_to(&calls, "chat.send")[0]["text"], "First\nsecond");
        }

        #[gpui::test]
        fn the_draft_typed_while_a_send_is_on_its_way_stays(cx: &mut TestAppContext) {
            let (cx, calls) = app(cx, Route::Chat("b1".into()), chat(turns(2), false), sends());
            click(cx, "composer.b1.field");
            cx.simulate_input("One");
            // Enter, then more typing before the send's answer is applied: the edit isn't cleared with what went.
            cx.update(|window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
            });
            cx.simulate_input(" more");
            draw(cx);
            cx.simulate_keystrokes("enter");
            draw(cx);
            let sent = calls_to(&calls, "chat.send");
            assert_eq!(sent.len(), 2, "{sent:?}");
            assert_eq!(
                sent[1]["text"], "One more",
                "the edited draft stayed, whole"
            );
        }

        /// A dictation backend that records what it was asked.
        #[derive(Default)]
        struct FakeVoice(RefCell<Vec<String>>);

        impl VoiceBackend for FakeVoice {
            fn begin(&self, session_id: &str, _: &mut gpui::App) {
                self.0.borrow_mut().push(format!("begin {session_id}"));
            }
            fn finish(&self, session_id: &str, _: &mut gpui::App) {
                self.0.borrow_mut().push(format!("finish {session_id}"));
            }
            fn cancel(&self, session_id: &str, _: &mut gpui::App) {
                self.0.borrow_mut().push(format!("cancel {session_id}"));
            }
            fn blur(&self, _: &mut gpui::App) {
                self.0.borrow_mut().push("blur".to_owned());
            }
        }

        /// M4 re-review R2: the window losing focus tells dictation, which stops a recording that has heard something.
        #[gpui::test]
        fn the_window_losing_focus_tells_dictation(cx: &mut TestAppContext) {
            let (cx, _) = app(cx, Route::Chat("b1".into()), chat(turns(2), false), sends());
            let fake = Rc::new(FakeVoice::default());
            let backend: Rc<dyn VoiceBackend> = fake.clone();
            cx.update(|_, cx| voice::install(backend, cx));
            click(cx, "composer.b1.dictate");
            // A test window starts inactive: it's activated first, then the person goes elsewhere.
            cx.update(|window, _| window.activate_window());
            draw(cx);
            assert!(
                fake.0
                    .borrow()
                    .last()
                    .is_some_and(|call| call.starts_with("begin ")),
                "dictating, nothing else asked yet"
            );
            cx.deactivate_window();
            draw(cx);
            assert_eq!(fake.0.borrow().last().map(String::as_str), Some("blur"));
        }

        /// The session the fake was asked to begin.
        fn began(fake: &FakeVoice) -> String {
            let calls = fake.0.borrow();
            let session = calls.iter().find_map(|call| call.strip_prefix("begin "));
            session.expect("dictation began").to_owned()
        }

        /// M4 review P1: while dictating, a status line says what it's doing; its Cancel is the Tab stop after the
        /// field, ends the dictation and gives the keyboard back to the field (which reports its focus, review C4).
        #[gpui::test]
        fn dictation_says_what_it_is_doing_and_cancel_ends_it(cx: &mut TestAppContext) {
            let (cx, _) = app(cx, Route::Chat("b1".into()), chat(turns(2), false), sends());
            let fake = Rc::new(FakeVoice::default());
            let backend: Rc<dyn VoiceBackend> = fake.clone();
            cx.update(|_, cx| voice::install(backend, cx));
            click(cx, "composer.b1.dictate");
            let session = began(&fake);
            assert_eq!(text("composer.b1.dictation"), "Preparing voice…");
            for (phase, says) in [
                (SpeechPhase::Listening, "Listening…"),
                (SpeechPhase::Transcribing, "Transcribing…"),
            ] {
                let event = SpeechEvent::Session {
                    session_id: session.clone(),
                    phase,
                    problem: None,
                };
                cx.update(|_, cx| voice::emit(event, cx));
                draw(cx);
                assert_eq!(text("composer.b1.dictation"), says);
            }
            click(cx, "composer.b1.field");
            assert!(
                node("composer.b1.field").unwrap().focused,
                "the field reports its focus"
            );
            cx.simulate_keystrokes("tab");
            draw(cx);
            let cancel = node("composer.b1.dictation.cancel").unwrap();
            assert!(cancel.focused, "Cancel is the next Tab stop");
            assert_eq!(cancel.text, "Cancel dictation");
            cx.simulate_keystrokes("enter");
            draw(cx);
            assert!(fake.0.borrow().contains(&format!("cancel {session}")));
            assert!(node("composer.b1.dictation").is_none(), "it went");
            assert!(
                node("composer.b1.field").unwrap().focused,
                "the keyboard is back in the field"
            );
        }

        /// A microphone that wouldn't open: the runtime cancels the session first, then dictation says why.
        #[gpui::test]
        fn a_dictation_that_could_not_start_says_why(cx: &mut TestAppContext) {
            let (cx, _) = app(cx, Route::Chat("b1".into()), chat(turns(2), false), sends());
            let fake = Rc::new(FakeVoice::default());
            let backend: Rc<dyn VoiceBackend> = fake.clone();
            cx.update(|_, cx| voice::install(backend, cx));
            click(cx, "composer.b1.dictate");
            let session = began(&fake);
            let why = "No microphone could be opened.";
            for (phase, problem) in [
                (SpeechPhase::Listening, None),
                (SpeechPhase::Cancelled, None),
                (SpeechPhase::Error, Some(why)),
            ] {
                let event = SpeechEvent::Session {
                    session_id: session.clone(),
                    phase,
                    problem: problem.map(|message| SpeechProblem {
                        code: "start_failed".into(),
                        message: message.into(),
                    }),
                };
                cx.update(|_, cx| voice::emit(event, cx));
            }
            draw(cx);
            assert!(node("composer.b1.dictation").is_none(), "it ended");
            assert_eq!(text("composer.b1.voice"), why);
        }

        #[gpui::test]
        fn dictation_never_sends(cx: &mut TestAppContext) {
            let (cx, calls) = app(cx, Route::Chat("b1".into()), chat(turns(2), false), sends());
            let fake = Rc::new(FakeVoice::default());
            let backend: Rc<dyn VoiceBackend> = fake.clone();
            cx.update(|_, cx| voice::install(backend, cx));
            click(cx, "composer.b1.field");
            cx.simulate_input("Please ");
            click(cx, "composer.b1.dictate");
            let session = fake
                .0
                .borrow()
                .first()
                .and_then(|call| call.strip_prefix("begin ").map(str::to_owned));
            let session = session.expect("dictation began");
            cx.update(|_, cx| {
                voice::emit(
                    SpeechEvent::Final {
                        session_id: session.clone(),
                        text: "run cargo test again".into(),
                    },
                    cx,
                )
            });
            draw(cx);
            assert!(
                calls_to(&calls, "chat.send").is_empty(),
                "the words landed; nothing was sent"
            );
            assert_eq!(node("composer.b1.voice").unwrap().text, TRANSCRIPT_ADDED);
            // Sending is still yours: Enter sends the draft with the words in it.
            click(cx, "composer.b1.field");
            cx.simulate_keystrokes("enter");
            draw(cx);
            assert_eq!(
                calls_to(&calls, "chat.send")[0]["text"],
                "Please run cargo test again"
            );
        }

        #[gpui::test]
        fn placeholder_body_size(cx: &mut TestAppContext) {
            // Windows' type: a Mac shows the Mac scale (plan 0.7.P2), pinned in `ui::style`'s tests.
            cx.update(|cx| cx.set_global(crate::ui::shell::Chrome::Windows));
            let (cx, _) = app(
                cx,
                Route::Chat("b1".into()),
                chat(turns(2), false),
                FakeRpc::new(),
            );
            // The empty field shows its placeholder in the field's own text style: one row of the Aegis body type
            // (14.5 on 22) between the field's 6 and 10 px of padding.
            let field = cx.debug_bounds("composer.b1.field").unwrap();
            let body = cx.update(|_, cx| super::super::field_type(cx).clone());
            assert_eq!((body.size, body.line_height), (14.5, 22.));
            assert!(
                (f32::from(field.size.height) - (6. + body.line_height + 10.)).abs() < 1.,
                "{field:?}"
            );
            assert_eq!(node("composer.b1.field").unwrap().text, "Message Forge");
        }

        #[gpui::test]
        fn typing_at_offers_the_other_agents_and_enter_picks_one(cx: &mut TestAppContext) {
            let mut team = chat(turns(2), false);
            team.bots.push(bot("b2", "Scout", BotState::Idle));
            let (cx, calls) = app(cx, Route::Chat("b1".into()), team, sends());
            click(cx, "composer.b1.field");
            cx.simulate_input("Ask @Sc");
            draw(cx);
            let scout = node("composer.b1.mention.b2").expect("Scout is offered");
            assert_eq!(scout.role, "ListBoxOption");
            assert!(scout.selected, "the highlighted one is selected");
            assert!(
                node("composer.b1.mention.b1").is_none(),
                "not the agent you're talking to"
            );
            cx.simulate_keystrokes("enter");
            draw(cx);
            assert!(
                node("composer.b1.mentions").is_none(),
                "picking closes the list"
            );
            assert!(
                calls_to(&calls, "chat.send").is_empty(),
                "Enter picked; it didn't send"
            );
            cx.simulate_keystrokes("enter");
            draw(cx);
            let sent = calls_to(&calls, "chat.send");
            assert!(
                sent[0]["text"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("Ask @Scout"),
                "{sent:?}"
            );
        }

        #[gpui::test]
        fn an_empty_field_stops_a_working_agent_and_stopping_clears_nothing(
            cx: &mut TestAppContext,
        ) {
            let mut working = state(vec![bot("b1", "Forge", BotState::Working)], vec![], vec![]);
            working.conversations = chat(turns(2), false).conversations;
            let rpc = sends().on::<method::ChatStop>(|_| Ok(protocol::wire::Empty {}));
            let (cx, calls) = app(cx, Route::Chat("b1".into()), working, rpc);
            assert_eq!(text("composer.b1.round"), "Stop Forge");
            assert_eq!(
                node("composer.b1.hint").unwrap().text,
                "Forge is working. Your message joins this turn, or queues if it can't."
            );
            click(cx, "composer.b1.round");
            assert_eq!(calls_to(&calls, "chat.stop").len(), 1);
            // Enter never stops an agent: with text it sends (steering), and an empty field does nothing on Enter.
            click(cx, "composer.b1.field");
            cx.simulate_keystrokes("enter");
            draw(cx);
            assert_eq!(calls_to(&calls, "chat.stop").len(), 1);
            cx.simulate_input("Check the main branch");
            draw(cx);
            assert_eq!(
                text("composer.b1.round"),
                "Send",
                "with text, the round button sends"
            );
        }

        /// M4 review A4 / C1: Stop and Send are one button, so a focused Stop that turns into Send keeps the focus.
        /// With nothing to send, Send is unavailable and says so (review A-N5).
        #[gpui::test]
        fn the_round_button_keeps_the_focus_when_stop_turns_to_send(cx: &mut TestAppContext) {
            let mut working = state(vec![bot("b1", "Forge", BotState::Working)], vec![], vec![]);
            working.conversations = chat(turns(2), false).conversations;
            let (cx, _) = app(cx, Route::Chat("b1".into()), working, FakeRpc::new());
            let found = cx.update(|window, cx| {
                crate::ui::primitives::focus_by_id("composer.b1.round", window, cx)
            });
            assert!(found, "the round button is drawn");
            draw(cx);
            assert_eq!(text("composer.b1.round"), "Stop Forge");
            assert!(node("composer.b1.round").unwrap().focused);
            // The turn ends.
            cx.update(|_, cx| {
                store::update(cx, |state| {
                    state.bots[0].state = BotState::Idle;
                    true
                })
            });
            draw(cx);
            let round = node("composer.b1.round").unwrap();
            assert_eq!(round.text, "Send, unavailable");
            assert!(!round.enabled, "nothing to send");
            assert!(round.focused, "the same button, still focused");
        }

        fn listed_and_more() -> FakeRpc {
            let model = |id: &str, label: &str| ModelInfo {
                id: id.into(),
                label: label.into(),
                is_default: false,
            };
            FakeRpc::new()
                .on::<method::ModelsList>(move |_| Ok(vec![model("opus", "Claude Opus (latest)")]))
                .on::<method::ModelsMore>(move |_| Ok(vec![model("x-hidden", "Hidden one")]))
                .on::<method::BotsUpdate>(|_| Ok(bot("b1", "Forge", BotState::Idle)))
        }

        /// Every model: the listed ones, then More models (a provider's hidden ones), then Other model… for any id.
        #[gpui::test]
        fn menu_has_more_models_and_other(cx: &mut TestAppContext) {
            let (cx, _) = app(
                cx,
                Route::Chat("b1".into()),
                chat(turns(2), false),
                listed_and_more(),
            );
            draw(cx);
            draw(cx);
            click(cx, "composer.b1.model.open");
            click(cx, "composer.b1.provider.claude");
            draw(cx);
            assert!(node("composer.b1.model.opus").is_some());
            assert_eq!(text("composer.b1.model.more"), "More models");
            assert!(node("composer.b1.model.x-hidden").is_some());
            assert!(node("composer.b1.model.other").is_some());
        }

        /// Other model… takes any id the CLI accepts and saves it as typed.
        #[gpui::test]
        fn other_model_saves_the_typed_id(cx: &mut TestAppContext) {
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                chat(turns(2), false),
                listed_and_more(),
            );
            draw(cx);
            draw(cx);
            click(cx, "composer.b1.model.open");
            click(cx, "composer.b1.provider.claude");
            draw(cx);
            click(cx, "composer.b1.model.other");
            click(cx, "other_model.field");
            cx.simulate_input("claude-opus-4-1");
            click(cx, "other_model.use");
            draw(cx);
            let updates = calls_to(&calls, "bots.update");
            assert_eq!(updates.len(), 1, "{updates:?}");
            assert_eq!(updates[0]["patch"]["model"], "claude-opus-4-1");
        }

        /// M4 review A2: a model list that didn't come is asked for again on the next connection. A list is for one
        /// PC: another PC's chat asks for its own and never shows this one's.
        #[gpui::test]
        fn the_model_menu_fills_after_a_failed_list_and_a_new_connection(cx: &mut TestAppContext) {
            let mut lists = 0;
            let rpc = FakeRpc::new().on::<method::ModelsList>(move |_| {
                lists += 1;
                let model = |id: &str, label: &str| ModelInfo {
                    id: id.into(),
                    label: label.into(),
                    is_default: false,
                };
                match lists {
                    1 => Err(client::RpcError::Daemon {
                        code: protocol::ErrorCode::Unavailable,
                        message: "The models couldn't be listed.".into(),
                    }),
                    2 => Ok(vec![model("opus", "Opus")]),
                    _ => Ok(vec![model("haiku", "Haiku")]),
                }
            });
            let (cx, calls) = app(cx, Route::Chat("b1".into()), chat(turns(2), false), rpc);
            draw(cx);
            assert_eq!(
                calls_to(&calls, "models.list").len(),
                1,
                "asked once; it failed"
            );
            // The connection drops and comes back.
            for connection in [Connection::Reconnecting, Connection::Ready] {
                cx.update(|_, cx| {
                    store::update(cx, |state| {
                        state.connection = connection;
                        true
                    })
                });
                draw(cx);
                draw(cx);
            }
            assert_eq!(
                calls_to(&calls, "models.list").len(),
                2,
                "asked again once Ready"
            );
            click(cx, "composer.b1.model.open");
            click(cx, "composer.b1.provider.claude");
            draw(cx);
            assert!(node("composer.b1.model.opus").is_some(), "the menu fills");
            // Another PC's chat, for an agent with the same id.
            cx.update(|_, cx| {
                store::update(cx, |state| {
                    state.host = Some("pc-2".into());
                    true
                })
            });
            draw(cx);
            draw(cx);
            assert_eq!(calls_to(&calls, "models.list").len(), 3);
            assert!(
                node("composer.b1.model.opus").is_none(),
                "not this PC's list"
            );
            assert!(
                node("composer.b1.model.haiku").is_some(),
                "but that PC's own"
            );
            // There, a file goes up to that PC (M1.U3): Attach stays available until that PC says it can't take
            // uploads, which `an_older_pc_refuses_uploads_once_and_attach_says_to_update` covers.
            assert_eq!(text("composer.b1.attach"), "Attach files");
        }

        use std::path::PathBuf;

        use gpui::{ExternalPaths, FileDropEvent, PlatformInput, VisualTestContext};
        use protocol::attachments::{
            AttachmentInfo, AttachmentUploadAck, AttachmentUploadCommitted, AttachmentUploadOpen,
            MAX_ATTACHMENT_BYTES, MAX_UPLOAD_MESSAGE_BYTES,
        };
        use protocol::wire::Empty;

        use crate::model::upload::UPLOADS_UNSUPPORTED;
        use crate::ui::testing::ids;

        const UPLOADED: &str = "41f8bac7-358c-48cf-9f48-a3a358804da6";

        /// The chat of b1 on another PC.
        fn on_another_pc() -> crate::model::state::AppState {
            let mut state = chat(turns(2), false);
            state.host = Some("pc-2".into());
            state
        }

        /// A folder of the test's own, deleted with it.
        struct Folder(PathBuf);

        impl Folder {
            fn new() -> Self {
                static NEXT: std::sync::atomic::AtomicUsize =
                    std::sync::atomic::AtomicUsize::new(0);
                let folder = std::env::temp_dir().join(format!(
                    "tjommie-composer-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                ));
                std::fs::create_dir_all(&folder).unwrap();
                Folder(folder)
            }

            /// A file named `name` holding `bytes`.
            fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
                let path = self.0.join(name);
                std::fs::write(&path, bytes).unwrap();
                path
            }

            /// A file named `name` of `len` bytes, sized without writing them.
            fn sized(&self, name: &str, len: u64) -> PathBuf {
                let path = self.0.join(name);
                std::fs::File::create(&path).unwrap().set_len(len).unwrap();
                path
            }
        }

        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        /// Runs one task at a time until `arrived`, so a test can act between two of them (the upload's own task and
        /// the composer's that follows it).
        fn step_until(cx: &mut VisualTestContext, arrived: impl Fn() -> bool) {
            for _ in 0..10_000 {
                if arrived() {
                    return;
                }
                if !cx.executor().tick() {
                    break;
                }
            }
            assert!(arrived(), "it never arrived");
        }

        /// `rpc`, on a PC that takes uploads in chunks of `chunk` bytes. Its first `failing` commits fail as a full disk
        /// does.
        fn takes_uploads(rpc: FakeRpc, chunk: u32, mut failing: usize) -> FakeRpc {
            rpc.on::<method::AttachmentsUploadBegin>(move |params| {
                Ok(AttachmentUploadOpen {
                    upload_id: "u1".into(),
                    chunk_bytes: chunk,
                    max_bytes: params["byteLength"].as_u64().unwrap_or(0),
                    expires_at: "2026-11-30T00:05:00.000Z".into(),
                })
            })
            .on::<method::AttachmentsUploadWrite>(|params| {
                use base64::Engine as _;
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(params["bytes"].as_str().unwrap_or(""))
                    .unwrap_or_default();
                Ok(AttachmentUploadAck {
                    upload_id: "u1".into(),
                    received_bytes: params["offset"].as_u64().unwrap_or(0) + bytes.len() as u64,
                })
            })
            .on::<method::AttachmentsUploadCommit>(move |params| {
                if failing > 0 {
                    failing -= 1;
                    return Err(client::RpcError::Daemon {
                        code: protocol::ErrorCode::Unavailable,
                        message: "The PC is low on disk space.".into(),
                    });
                }
                Ok(AttachmentUploadCommitted {
                    attachment: AttachmentInfo {
                        id: UPLOADED.into(),
                        host_id: "pc-2".into(),
                        name: "notes.md".into(),
                        size: 10,
                        content_type: "text/markdown".into(),
                        sha256: params["sha256"].as_str().unwrap_or("").into(),
                    },
                })
            })
            .on::<method::AttachmentsUploadCancel>(|_| Ok(Empty {}))
        }

        /// Drops `paths` on the composer's field as the platform does (the pointer moves in, the files enter, drop and
        /// leave), without running what that starts: the uploads wait until the test draws.
        fn drop_files(cx: &mut VisualTestContext, paths: Vec<PathBuf>) {
            let position = cx
                .debug_bounds("composer.b1.field")
                .unwrap_or_else(|| panic!("the field is on screen"))
                .center();
            cx.update(|window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: gpui::Modifiers::none(),
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::FileDrop(FileDropEvent::Entered {
                        position,
                        paths: ExternalPaths(paths.into()),
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::FileDrop(FileDropEvent::Submit { position }),
                    cx,
                );
                // The platform ends its drag session after the drop.
                window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Exited), cx);
            });
        }

        /// A frame of what's on screen now, without running anything pending.
        fn frame(cx: &mut VisualTestContext) {
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }

        /// Clicks `id` without running anything pending between the press and the release (`click` runs it all, and
        /// an upload that finishes meanwhile shrinks its chip under the pointer).
        fn press_now(cx: &mut VisualTestContext, id: &'static str) {
            let position = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("{id} is on screen"))
                .center();
            cx.update(|window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseDown(gpui::MouseDownEvent {
                        button: gpui::MouseButton::Left,
                        position,
                        modifiers: gpui::Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseUp(gpui::MouseUpEvent {
                        button: gpui::MouseButton::Left,
                        position,
                        modifiers: gpui::Modifiers::none(),
                        click_count: 1,
                    }),
                    cx,
                );
            });
        }

        /// M1.U3: on another PC's chat a dropped file is measured, uploads to that PC in the chunks it chose, Send waits
        /// for it, and the message claims it by id: no path of this computer goes.
        #[gpui::test]
        fn another_pcs_chat_uploads_a_dropped_file_and_sends_it_by_id(cx: &mut TestAppContext) {
            let folder = Folder::new();
            let path = folder.file("notes.md", b"0123456789");
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                on_another_pc(),
                takes_uploads(sends(), 4, 0),
            );
            click(cx, "composer.b1.field");
            cx.simulate_input("Read this");
            drop_files(cx, vec![path]);
            frame(cx);
            assert_eq!(text("composer.b1.file.1"), "notes.md, waiting to upload");
            assert!(
                !node("composer.b1.round").is_some_and(|round| round.enabled),
                "Send waits for the upload"
            );
            cx.update(|window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
            });
            frame(cx);
            assert_eq!(
                text("composer.b1.problem"),
                "Wait for the files to finish uploading."
            );
            assert!(calls_to(&calls, "chat.send").is_empty());
            // The upload runs: three chunks of at most 4 bytes, in order.
            draw(cx);
            assert_eq!(text("composer.b1.file.1"), "notes.md");
            let begun = calls_to(&calls, "attachments.uploadBegin");
            assert_eq!(begun.len(), 1);
            assert_eq!(begun[0]["name"], "notes.md");
            assert_eq!(begun[0]["byteLength"], 10);
            let offsets: Vec<u64> = calls_to(&calls, "attachments.uploadWrite")
                .iter()
                .filter_map(|write| write["offset"].as_u64())
                .collect();
            assert_eq!(offsets, [0, 4, 8]);
            cx.simulate_keystrokes("enter");
            draw(cx);
            let sent = calls_to(&calls, "chat.send");
            assert_eq!(sent.len(), 1, "{sent:?}");
            assert_eq!(sent[0]["text"], "Read this");
            assert_eq!(sent[0]["attachmentIds"], serde_json::json!([UPLOADED]));
            assert_eq!(sent[0]["files"], serde_json::json!([]));
            assert!(ids("composer.b1.file.").is_empty(), "the file went");
        }

        /// Review I4: this PC's own chat still attaches a dropped file by its path, and uploads nothing.
        #[gpui::test]
        fn this_pcs_chat_attaches_a_dropped_file_by_its_path(cx: &mut TestAppContext) {
            let folder = Folder::new();
            let path = folder.file("notes.md", b"0123456789");
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                chat(turns(2), false),
                takes_uploads(sends(), 4, 0),
            );
            click(cx, "composer.b1.field");
            cx.simulate_input("Read this");
            drop_files(cx, vec![path.clone()]);
            draw(cx);
            assert_eq!(text("composer.b1.file.1"), "notes.md");
            cx.simulate_keystrokes("enter");
            draw(cx);
            let sent = calls_to(&calls, "chat.send");
            assert_eq!(sent.len(), 1, "{sent:?}");
            assert_eq!(
                sent[0]["files"],
                serde_json::json!([path.to_string_lossy()])
            );
            assert!(sent[0].get("attachmentIds").is_none());
            assert!(
                calls
                    .calls()
                    .iter()
                    .all(|(method, _)| !method.starts_with("attachments.")),
                "nothing uploads on this PC's chat"
            );
        }

        /// Review I3: another PC's chat takes at most 8 files, and no file over 200 MB or past the message's 200 MB, said
        /// at once and before a byte of it goes.
        #[gpui::test]
        fn refuses_a_ninth_file_and_files_past_the_messages_200_mb(cx: &mut TestAppContext) {
            let folder = Folder::new();
            let nine: Vec<PathBuf> = (0..9)
                .map(|n| folder.file(&format!("{n}.txt"), b"nine"))
                .collect();
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                on_another_pc(),
                takes_uploads(sends(), 64, 0),
            );
            drop_files(cx, nine);
            draw(cx);
            assert_eq!(
                text("composer.b1.problem"),
                "A message can carry up to 8 files."
            );
            assert!(ids("composer.b1.file.").is_empty());
            assert!(calls_to(&calls, "attachments.uploadBegin").is_empty());
            // A small file fits; 200 MB more doesn't, and one over 200 MB never does.
            let small = folder.file("small.txt", b"0123456789");
            let full = folder.sized("full.bin", MAX_UPLOAD_MESSAGE_BYTES);
            drop_files(cx, vec![small, full]);
            draw(cx);
            assert_eq!(
                text("composer.b1.problem"),
                "full.bin doesn't fit: the files in one message can total at most 200 MB."
            );
            assert_eq!(
                ids("composer.b1.file."),
                ["composer.b1.file.1", "composer.b1.file.1.remove"]
            );
            let huge = folder.sized("huge.bin", MAX_ATTACHMENT_BYTES + 1);
            drop_files(cx, vec![huge]);
            draw(cx);
            assert_eq!(
                text("composer.b1.problem"),
                "huge.bin is larger than the 200 MB a file can be."
            );
            assert_eq!(
                calls_to(&calls, "attachments.uploadBegin").len(),
                1,
                "only the small file went"
            );
        }

        /// Review I3: of three files, two upload at once and the third waits its turn; then all three go.
        #[gpui::test]
        fn uploads_two_files_at_a_time_and_then_the_rest(cx: &mut TestAppContext) {
            let folder = Folder::new();
            let three: Vec<PathBuf> = ["a.txt", "b.txt", "c.txt"]
                .into_iter()
                .map(|name| folder.file(name, b"0123456789"))
                .collect();
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                on_another_pc(),
                takes_uploads(sends(), 64, 0),
            );
            click(cx, "composer.b1.field");
            cx.simulate_input("Three files");
            drop_files(cx, three);
            // The first upload's own task has run; the composer hasn't heard of its end yet.
            step_until(cx, || {
                calls_to(&calls, "attachments.uploadCommit").len() == 1
            });
            frame(cx);
            assert_eq!(text("composer.b1.file.3"), "c.txt, waiting to upload");
            draw(cx);
            assert_eq!(calls_to(&calls, "attachments.uploadBegin").len(), 3);
            cx.simulate_keystrokes("enter");
            draw(cx);
            let sent = calls_to(&calls, "chat.send");
            assert_eq!(sent[0]["attachmentIds"].as_array().map(Vec::len), Some(3));
        }

        /// Review I2: leaving the chat deletes its uploads on that PC, a finished one and one that committed as the chat
        /// closed alike; so does removing a file whose upload is committing.
        #[gpui::test]
        fn leaving_the_chat_or_removing_a_file_leaves_no_upload_on_that_pc(
            cx: &mut TestAppContext,
        ) {
            use crate::ui::shell::route::Navigate as _;
            let folder = Folder::new();
            let path = folder.file("notes.md", b"0123456789");
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                on_another_pc(),
                takes_uploads(sends(), 64, 0),
            );
            let cancels = || calls_to(&calls, "attachments.uploadCancel");
            let commits = || calls_to(&calls, "attachments.uploadCommit").len();
            // Finished, then the chat closes.
            drop_files(cx, vec![path.clone()]);
            draw(cx);
            cx.update(|_, cx| cx.navigate(Route::Agents));
            draw(cx);
            assert_eq!(cancels(), [serde_json::json!({ "uploadId": UPLOADED })]);
            // Committed as the chat closed: the composer hears of it only after it's gone.
            cx.update(|_, cx| cx.navigate(Route::Chat("b1".into())));
            draw(cx);
            drop_files(cx, vec![path.clone()]);
            step_until(cx, || commits() == 2);
            cx.update(|_, cx| cx.navigate(Route::Agents));
            frame(cx);
            assert!(ids("composer.b1.").is_empty(), "the chat closed");
            draw(cx);
            assert_eq!(cancels().len(), 2, "{:?}", cancels());
            // Committed as its file was removed.
            cx.update(|_, cx| cx.navigate(Route::Chat("b1".into())));
            draw(cx);
            drop_files(cx, vec![path]);
            step_until(cx, || commits() == 3);
            frame(cx);
            press_now(cx, "composer.b1.file.1.remove");
            draw(cx);
            assert!(ids("composer.b1.file.").is_empty());
            assert_eq!(cancels().len(), 3, "{:?}", cancels());
        }

        /// M1.U3: a PC from before uploads (0.6.0) answers `unknown_method`. Attach then says to update it, and that
        /// PC isn't asked again on this connection; another PC's connection is.
        #[gpui::test]
        fn an_older_pc_refuses_uploads_once_and_attach_says_to_update(cx: &mut TestAppContext) {
            let folder = Folder::new();
            let path = folder.file("notes.md", b"0123456789");
            // No upload answers: the fake answers them unknown_method, as a 0.6.0 daemon does.
            let (cx, calls) = app(cx, Route::Chat("b1".into()), on_another_pc(), sends());
            drop_files(cx, vec![path.clone()]);
            draw(cx);
            assert_eq!(
                text("composer.b1.attach"),
                "Update Tjommie on that PC to 0.6.1 or later to attach files, unavailable"
            );
            assert_eq!(text("composer.b1.problem"), UPLOADS_UNSUPPORTED);
            assert!(ids("composer.b1.file.").is_empty());
            drop_files(cx, vec![path]);
            draw(cx);
            assert_eq!(
                calls_to(&calls, "attachments.uploadBegin").len(),
                1,
                "asked once on this connection"
            );
            cx.update(|_, cx| {
                store::update(cx, |state| {
                    state.host = Some("pc-3".into());
                    true
                })
            });
            draw(cx);
            assert_eq!(text("composer.b1.attach"), "Attach files");
        }

        /// Review I1: Retry on a PC that has said it can't take uploads asks it nothing; the file goes and Attach says
        /// why.
        #[gpui::test]
        fn a_retry_on_a_pc_that_refused_uploads_asks_it_nothing(cx: &mut TestAppContext) {
            let folder = Folder::new();
            let (first, second) = (
                folder.file("first.md", b"0123456789"),
                folder.file("second.md", b"0123456789"),
            );
            let mut begins = 0;
            let rpc =
                takes_uploads(sends(), 64, 1).on::<method::AttachmentsUploadBegin>(move |_| {
                    begins += 1;
                    if begins == 1 {
                        Ok(AttachmentUploadOpen {
                            upload_id: "u1".into(),
                            chunk_bytes: 64,
                            max_bytes: 10,
                            expires_at: "2026-11-30T00:05:00.000Z".into(),
                        })
                    } else {
                        Err(client::RpcError::Daemon {
                            code: protocol::ErrorCode::UnknownMethod,
                            message: "Unknown method".into(),
                        })
                    }
                });
            let (cx, calls) = app(cx, Route::Chat("b1".into()), on_another_pc(), rpc);
            // The first upload fails at its commit, and waits for Retry.
            drop_files(cx, vec![first]);
            draw(cx);
            assert_eq!(
                text("composer.b1.file.1"),
                "first.md, couldn't upload: The PC is low on disk space."
            );
            // The second finds that the PC can't take uploads.
            drop_files(cx, vec![second]);
            draw(cx);
            assert_eq!(text("composer.b1.problem"), UPLOADS_UNSUPPORTED);
            click(cx, "composer.b1.file.1.retry");
            assert_eq!(calls_to(&calls, "attachments.uploadBegin").len(), 2);
            assert!(ids("composer.b1.file.").is_empty());
            assert_eq!(text("composer.b1.problem"), UPLOADS_UNSUPPORTED);
        }

        /// Review I1: a file that failed while the PC was offline, retried once it's back, goes over the new connection,
        /// and that connection's refusal is remembered.
        #[gpui::test]
        fn a_retry_after_reconnecting_remembers_the_new_connections_refusal(
            cx: &mut TestAppContext,
        ) {
            let folder = Folder::new();
            let path = folder.file("notes.md", b"0123456789");
            let mut begins = 0;
            let rpc = sends().on::<method::AttachmentsUploadBegin>(move |_| {
                begins += 1;
                Err(if begins == 1 {
                    client::RpcError::Closed(client::CloseReason {
                        code: 1006,
                        reason: String::new(),
                        opened: true,
                    })
                } else {
                    client::RpcError::Daemon {
                        code: protocol::ErrorCode::UnknownMethod,
                        message: "Unknown method".into(),
                    }
                })
            });
            let mut offline = on_another_pc();
            offline.connection = Connection::Reconnecting;
            let (cx, _) = app(cx, Route::Chat("b1".into()), offline, rpc);
            drop_files(cx, vec![path]);
            draw(cx);
            assert_eq!(
                text("composer.b1.file.1"),
                "notes.md, couldn't upload: That PC is offline. Reconnect and try again."
            );
            cx.update(|_, cx| {
                store::update(cx, |state| {
                    state.connection = Connection::Ready;
                    true
                })
            });
            draw(cx);
            click(cx, "composer.b1.file.1.retry");
            assert_eq!(
                text("composer.b1.attach"),
                "Update Tjommie on that PC to 0.6.1 or later to attach files, unavailable"
            );
        }

        /// M1.U3: a failed upload says why and offers Retry; removing an uploaded file deletes it on that PC; a file
        /// removed before its upload began asks that PC nothing.
        #[gpui::test]
        fn a_failed_upload_retries_and_a_removed_one_is_cancelled_on_that_pc(
            cx: &mut TestAppContext,
        ) {
            let folder = Folder::new();
            let path = folder.file("notes.md", b"0123456789");
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                on_another_pc(),
                takes_uploads(sends(), 64, 1),
            );
            click(cx, "composer.b1.field");
            cx.simulate_input("Read this");
            drop_files(cx, vec![path.clone()]);
            draw(cx);
            assert_eq!(
                text("composer.b1.file.1"),
                "notes.md, couldn't upload: The PC is low on disk space."
            );
            assert_eq!(
                text("composer.b1.problem"),
                "notes.md couldn't be uploaded. The PC is low on disk space."
            );
            assert!(!node("composer.b1.round").is_some_and(|round| round.enabled));
            click(cx, "composer.b1.file.1.retry");
            assert_eq!(text("composer.b1.file.1"), "notes.md");
            assert!(node("composer.b1.round").is_some_and(|round| round.enabled));
            click(cx, "composer.b1.file.1.remove");
            assert!(ids("composer.b1.file.").is_empty());
            let cancelled = calls_to(&calls, "attachments.uploadCancel");
            assert_eq!(
                cancelled.last(),
                Some(&serde_json::json!({ "uploadId": UPLOADED })),
                "the uploaded file is deleted on that PC: {cancelled:?}"
            );
            // Removed before its upload began: nothing reaches that PC.
            let begun = calls_to(&calls, "attachments.uploadBegin").len();
            drop_files(cx, vec![path]);
            frame(cx);
            assert_eq!(
                node("composer.b1.file.2.remove").map(|remove| remove.text),
                Some("Cancel uploading notes.md".to_owned())
            );
            press_now(cx, "composer.b1.file.2.remove");
            draw(cx);
            assert!(ids("composer.b1.file.").is_empty());
            assert_eq!(calls_to(&calls, "attachments.uploadBegin").len(), begun);
        }

        /// Plan 0.7.P2: composer spacing (outer container padding, card inner padding, and text-to-buttons gap)
        /// driven by `spacing(cx)`.
        struct ComposerMetrics {
            outer_sides: f32,
            outer_top: f32,
            outer_bottom: f32,
            card_sides: f32,
            card_top: f32,
            card_bottom: f32,
            total_side_inset: f32,
            total_bottom_inset: f32,
            text_to_buttons: f32,
        }

        fn measure_composer(
            cx: &mut TestAppContext,
            chrome: Chrome,
            density: Density,
        ) -> ComposerMetrics {
            cx.update(|cx| {
                cx.set_global(chrome);
                cx.set_global(Appearance {
                    density,
                    ..Default::default()
                });
            });
            let (cx, _) = app(
                cx,
                Route::Chat("b1".into()),
                chat(turns(2), false),
                FakeRpc::new(),
            );
            cx.simulate_resize(size(px(1000.), px(600.)));
            draw(cx);

            let s = cx.update(|_, cx| spacing(cx));
            let screen = node("screen.chat").expect("screen.chat").bounds;
            let thread = node("chat.thread").expect("chat.thread").bounds;
            let field = node("composer.b1.field").expect("composer.b1.field").bounds;
            let attach = node("composer.b1.attach")
                .expect("composer.b1.attach")
                .bounds;
            let round = node("composer.b1.round").expect("composer.b1.round").bounds;
            let card = cx
                .debug_bounds("composer.b1.card")
                .expect("composer.b1.card bounds");
            let (card_x, card_y) = (f32::from(card.origin.x), f32::from(card.origin.y));
            let card_h = f32::from(card.size.height);

            ComposerMetrics {
                outer_sides: card_x - screen.x,
                outer_top: card_y - (thread.y + thread.height),
                outer_bottom: (screen.y + screen.height) - (card_y + card_h),
                card_sides: field.x - card_x,
                // The card's 1 px lit top border sits above its top padding.
                card_top: field.y - card_y - 1.,
                card_bottom: (card_y + card_h) - (round.y + round.height),
                total_side_inset: attach.x - screen.x,
                total_bottom_inset: (screen.y + screen.height) - (round.y + round.height),
                // The empty field is one line of body under its 6 px top padding; what is left of its height is the gap
                // to the buttons.
                text_to_buttons: field.height - 6. - s.body_line_height,
            }
        }

        #[gpui::test]
        fn windows_composer_keeps_070_spacing(cx: &mut TestAppContext) {
            let m = measure_composer(cx, Chrome::Windows, Density::Comfortable);
            assert!(
                (m.outer_sides - 16.).abs() < 0.5,
                "Windows outer sides: {}",
                m.outer_sides
            );
            assert!(
                (m.outer_top - 0.).abs() < 0.5,
                "Windows outer top: {}",
                m.outer_top
            );
            assert!(
                (m.outer_bottom - 16.).abs() < 0.5,
                "Windows outer bottom: {}",
                m.outer_bottom
            );
            assert!(
                (m.card_sides - 12.).abs() < 0.5,
                "Windows card sides: {}",
                m.card_sides
            );
            assert!(
                (m.card_top - 12.).abs() < 0.5,
                "Windows card top: {}",
                m.card_top
            );
            assert!(
                (m.card_bottom - 10.).abs() < 0.5,
                "Windows card bottom: {}",
                m.card_bottom
            );
            assert!(
                (m.total_side_inset - 28.).abs() < 0.5,
                "Windows total side inset: {}",
                m.total_side_inset
            );
            assert!(
                (m.total_bottom_inset - 26.).abs() < 0.5,
                "Windows total bottom inset: {}",
                m.total_bottom_inset
            );
            assert!(
                (m.text_to_buttons - 10.).abs() < 0.5,
                "text to buttons: {}",
                m.text_to_buttons
            );
        }

        #[gpui::test]
        fn windows_compact_composer_keeps_070_spacing(cx: &mut TestAppContext) {
            let m = measure_composer(cx, Chrome::Windows, Density::Compact);
            assert!(
                (m.outer_sides - 16.).abs() < 0.5,
                "Windows compact outer sides: {}",
                m.outer_sides
            );
            assert!(
                (m.outer_top - 0.).abs() < 0.5,
                "Windows compact outer top: {}",
                m.outer_top
            );
            assert!(
                (m.outer_bottom - 16.).abs() < 0.5,
                "Windows compact outer bottom: {}",
                m.outer_bottom
            );
            assert!(
                (m.card_sides - 12.).abs() < 0.5,
                "Windows compact card sides: {}",
                m.card_sides
            );
            assert!(
                (m.card_top - 12.).abs() < 0.5,
                "Windows compact card top: {}",
                m.card_top
            );
            assert!(
                (m.card_bottom - 10.).abs() < 0.5,
                "Windows compact card bottom: {}",
                m.card_bottom
            );
            assert!(
                (m.text_to_buttons - 10.).abs() < 0.5,
                "text to buttons: {}",
                m.text_to_buttons
            );
        }

        #[gpui::test]
        fn mac_comfortable_composer_matches_spacing_spec(cx: &mut TestAppContext) {
            let m = measure_composer(cx, Chrome::Mac, Density::Comfortable);
            assert!(
                (m.outer_sides - 24.).abs() < 0.5,
                "Mac Comf outer sides: {}",
                m.outer_sides
            );
            assert!(
                (m.outer_top - 6.).abs() < 0.5,
                "Mac Comf outer top: {}",
                m.outer_top
            );
            assert!(
                (m.outer_bottom - 16.).abs() < 0.5,
                "Mac Comf outer bottom: {}",
                m.outer_bottom
            );
            assert!(
                (m.card_sides - 16.).abs() < 0.5,
                "Mac Comf card sides: {}",
                m.card_sides
            );
            assert!(
                (m.card_top - 14.).abs() < 0.5,
                "Mac Comf card top: {}",
                m.card_top
            );
            assert!(
                (m.card_bottom - 14.).abs() < 0.5,
                "Mac Comf card bottom: {}",
                m.card_bottom
            );
            assert!(
                (m.total_side_inset - 40.).abs() < 0.5,
                "Mac Comf total side inset: {}",
                m.total_side_inset
            );
            assert!(
                (m.total_bottom_inset - 30.).abs() < 0.5,
                "Mac Comf total bottom inset: {}",
                m.total_bottom_inset
            );
            assert!(
                (m.text_to_buttons - 10.).abs() < 0.5,
                "text to buttons: {}",
                m.text_to_buttons
            );
        }

        #[gpui::test]
        fn mac_compact_composer_matches_spacing_spec(cx: &mut TestAppContext) {
            let m = measure_composer(cx, Chrome::Mac, Density::Compact);
            assert!(
                (m.outer_sides - 20.).abs() < 0.5,
                "Mac Comp outer sides: {}",
                m.outer_sides
            );
            assert!(
                (m.outer_top - 4.).abs() < 0.5,
                "Mac Comp outer top: {}",
                m.outer_top
            );
            assert!(
                (m.outer_bottom - 12.).abs() < 0.5,
                "Mac Comp outer bottom: {}",
                m.outer_bottom
            );
            assert!(
                (m.card_sides - 14.).abs() < 0.5,
                "Mac Comp card sides: {}",
                m.card_sides
            );
            assert!(
                (m.card_top - 10.).abs() < 0.5,
                "Mac Comp card top: {}",
                m.card_top
            );
            assert!(
                (m.card_bottom - 10.).abs() < 0.5,
                "Mac Comp card bottom: {}",
                m.card_bottom
            );
            assert!(
                (m.total_side_inset - 34.).abs() < 0.5,
                "Mac Comp total side inset: {}",
                m.total_side_inset
            );
            assert!(
                (m.total_bottom_inset - 22.).abs() < 0.5,
                "Mac Comp total bottom inset: {}",
                m.total_bottom_inset
            );
            assert!(
                (m.text_to_buttons - 8.).abs() < 0.5,
                "text to buttons: {}",
                m.text_to_buttons
            );
        }

        /// Where `id` is on screen: its left, top, width and height.
        fn rect(cx: &mut VisualTestContext, id: &'static str) -> (f32, f32, f32, f32) {
            let bounds = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("{id} is not on screen"));
            (
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            )
        }

        /// "Aegis and Windows unchanged" (plan 0.7.LG2, test 6): outside Kiln on a Mac the composer is 0.7.1's card.
        /// The expected values are origin/main's `Composer::render`: under the field, a row of Attach, Mention, the
        /// model pill, a spacer, the mic and the round button, each 36 px high (`theme.size.icon_button`; the pill's
        /// `h(r(36.))`) and 8 px apart (`theme.space.s8`), with 20 px icons in the 1.75 px stroke; the mic is its own
        /// button ("Start dictation" / "Stop dictating") whatever the field holds; the round button is "Send,
        /// unavailable" with nothing to send; and the dictation line offers Cancel only.
        #[gpui::test]
        fn outside_kiln_on_a_mac_the_composer_is_the_card_with_its_own_mic(
            cx: &mut TestAppContext,
        ) {
            use crate::ui::style::{LessTransparency, show_appearance};
            use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
            for (chrome, skin) in [
                (Chrome::Mac, ThemeSkin::Aegis),
                (Chrome::Windows, ThemeSkin::Aegis),
                (Chrome::Windows, ThemeSkin::Kiln),
            ] {
                let why = format!("{chrome:?} {skin:?}");
                cx.update(|cx| cx.set_global(chrome));
                let (cx, calls) = app(cx, Route::Chat("b1".into()), chat(turns(2), false), sends());
                let fake = Rc::new(FakeVoice::default());
                let backend: Rc<dyn VoiceBackend> = fake.clone();
                cx.update(|_, cx| {
                    voice::install(backend, cx);
                    cx.set_global(LessTransparency(false));
                    show_appearance(
                        Appearance {
                            skin,
                            mode: Mode::Light,
                            ..Appearance::default()
                        },
                        cx,
                    );
                });
                cx.simulate_resize(size(px(1000.), px(600.)));
                draw(cx);
                assert!(cx.debug_bounds("composer.b1.capsule").is_none(), "{why}");
                assert!(cx.debug_bounds("composer.b1.text").is_none(), "{why}");
                assert!(cx.debug_bounds("composer.b1.card").is_some(), "{why}");
                let [attach, mention, model, mic, round] = [
                    "composer.b1.attach",
                    "composer.b1.mention",
                    "composer.b1.model.open",
                    "composer.b1.dictate",
                    "composer.b1.round",
                ]
                .map(|id| rect(cx, id));
                for (button, wide) in [
                    (attach, Some(36.)),
                    (mention, Some(36.)),
                    (model, None),
                    (mic, Some(36.)),
                    (round, Some(36.)),
                ] {
                    assert_eq!(button.3, 36., "{why}");
                    assert_eq!(button.1, attach.1, "{why}: one row");
                    if let Some(wide) = wide {
                        assert_eq!(button.2, wide, "{why}");
                    }
                }
                assert_eq!(mention.0, attach.0 + 36. + 8., "{why}");
                assert_eq!(model.0, mention.0 + 36. + 8., "{why}");
                assert_eq!(round.0, mic.0 + 36. + 8., "{why}");
                assert!(mic.0 > model.0 + model.2, "{why}: the mic is at the right");
                let field = rect(cx, "composer.b1.field");
                assert!(field.1 + field.3 <= attach.1, "{why}: the field is above");
                for icon in [
                    "composer.b1.attach.icon.175",
                    "composer.b1.mention.icon.175",
                    "composer.b1.dictate.icon.175",
                    "composer.b1.round.icon.175",
                ] {
                    let icon = rect(cx, icon);
                    assert_eq!((icon.2, icon.3), (20., 20.), "{why}");
                }
                assert_eq!(text("composer.b1.dictate"), "Start dictation", "{why}");
                assert_eq!(text("composer.b1.round"), "Send, unavailable", "{why}");
                assert_eq!(
                    text("composer.b1.model.open"),
                    "Model: Claude Sonnet (latest)",
                    "{why}"
                );
                // Dictating with text typed: the mic finishes it, the round button sends, and the line has no link
                // of Kiln's.
                click(cx, "composer.b1.dictate");
                let session = began(&fake);
                click(cx, "composer.b1.field");
                cx.simulate_input("Run");
                draw(cx);
                assert_eq!(text("composer.b1.dictate"), "Stop dictating", "{why}");
                assert_eq!(text("composer.b1.round"), "Send", "{why}");
                assert!(node("composer.b1.dictation.stop").is_none(), "{why}");
                assert_eq!(
                    text("composer.b1.dictation.cancel"),
                    "Cancel dictation",
                    "{why}"
                );
                assert!(
                    cx.debug_bounds("composer.b1.round.icon.175").is_some(),
                    "{why}: Send's arrow keeps its stroke"
                );
                click(cx, "composer.b1.dictate");
                assert!(
                    fake.0.borrow().contains(&format!("finish {session}")),
                    "{why}"
                );
                click(cx, "composer.b1.round");
                assert_eq!(calls_to(&calls, "chat.send").len(), 1, "{why}");
            }
        }

        /// The card's mic on a device with no dictation says so, and names the device for what it is. Windows' words
        /// are origin/main's (`Composer::toggle_dictation`). No backend is installed here: the device has none.
        #[gpui::test]
        fn the_cards_mic_says_dictation_isnt_on_this_device(cx: &mut TestAppContext) {
            for (chrome, says) in [
                (Chrome::Windows, "Dictation isn't available on this PC yet."),
                (Chrome::Mac, "Dictation isn't available on this Mac yet."),
            ] {
                cx.update(|cx| cx.set_global(chrome));
                let (cx, _) = app(cx, Route::Chat("b1".into()), chat(turns(2), false), sends());
                assert!(
                    cx.update(|_, cx| voice::backend(cx).is_none()),
                    "{chrome:?}: this device has no dictation"
                );
                click(cx, "composer.b1.dictate");
                assert_eq!(text("composer.b1.voice"), says, "{chrome:?}");
                assert_eq!(
                    text("composer.b1.dictate"),
                    "Start dictation",
                    "{chrome:?}: nothing started"
                );
            }
        }

        /// "Aegis and Windows unchanged" (plan 0.7.LG2, test 6), the card's parts. The expected values are
        /// origin/main's `Composer::render`: the card pads `composer_card` under its 1 px top border; the hint is first
        /// in it, the small type's line with 2 px over it (`pt(s2)`); the files' list pads 4 px (`px(s4)`, `pt(s4)`)
        /// around its 36 px chips; the field is as wide as the card's inside and pads 6 px over its text and
        /// `composer_text_to_buttons` under it; the model's menu opens above its pill from the pill's left edge, 8 px
        /// clear (`Anchor::BottomLeft`, `offset(px(8.))`), its rows 6 px inside it (`primitives/menu.rs`'s `p(s6)`); and
        /// the pill never gives way: it is as wide in the narrowest window as in a wide one.
        #[gpui::test]
        fn outside_kiln_on_a_mac_the_cards_parts_are_where_0_7_1_put_them(cx: &mut TestAppContext) {
            use crate::ui::style::{LessTransparency, show_appearance, spacing, theme};
            use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
            for (chrome, skin) in [
                (Chrome::Mac, ThemeSkin::Aegis),
                (Chrome::Windows, ThemeSkin::Aegis),
                (Chrome::Windows, ThemeSkin::Kiln),
            ] {
                let why = format!("{chrome:?} {skin:?}");
                cx.update(|cx| cx.set_global(chrome));
                let folder = Folder::new();
                let path = folder.file("notes.md", b"0123456789");
                let mut working = on_another_pc();
                working.bots[0].state = BotState::Working;
                let rpc = takes_uploads(sends(), 4, 0).on::<method::ModelsList>(|_| {
                    Ok(vec![ModelInfo {
                        id: "opus".into(),
                        label: "Opus".into(),
                        is_default: false,
                    }])
                });
                let (cx, _) = app(cx, Route::Chat("b1".into()), working, rpc);
                cx.update(|_, cx| {
                    cx.set_global(LessTransparency(false));
                    show_appearance(
                        Appearance {
                            skin,
                            mode: Mode::Light,
                            ..Appearance::default()
                        },
                        cx,
                    );
                });
                cx.simulate_resize(size(px(1000.), px(600.)));
                draw(cx);
                let (pad, under_text, line, small) = cx.update(|_, cx| {
                    let spacing = spacing(cx);
                    (
                        spacing.composer_card,
                        spacing.composer_text_to_buttons,
                        crate::ui::chat::composer::field_type(cx).line_height,
                        theme(cx).typography.desktop.small.line_height,
                    )
                });
                let card = rect(cx, "composer.b1.card");
                let hint = rect(cx, "composer.b1.hint");
                assert_eq!(
                    (hint.0, hint.1, hint.2, hint.3),
                    (
                        card.0 + pad.sides,
                        card.1 + 1. + pad.top,
                        card.2 - 2. * pad.sides,
                        2. + small
                    ),
                    "{why}: the hint"
                );
                let field = rect(cx, "composer.b1.field");
                assert_eq!(
                    (field.0, field.1, field.2, field.3),
                    (hint.0, hint.1 + hint.3, hint.2, 6. + line + under_text),
                    "{why}: the field"
                );
                let pill = rect(cx, "composer.b1.model.open");

                // A file: its list is between the hint and the field, the chip 4 px inside it.
                drop_files(cx, vec![path]);
                frame(cx);
                // The card grows upwards, so the hint is measured again.
                let hint = rect(cx, "composer.b1.hint");
                let files = rect(cx, "composer.b1.files");
                let chip = rect(cx, "composer.b1.file.1");
                assert_eq!(
                    (files.0, files.1, files.2, files.3),
                    (hint.0, hint.1 + hint.3, hint.2, 4. + 36.),
                    "{why}: the files"
                );
                assert_eq!(
                    (chip.0, chip.1, chip.3),
                    (files.0 + 4., files.1 + 4., 36.),
                    "{why}: the file"
                );
                assert_eq!(rect(cx, "composer.b1.field").1, files.1 + files.3, "{why}");

                // The models open above the pill, from its left edge.
                click(cx, "composer.b1.model.open");
                click(cx, "composer.b1.provider.claude");
                draw(cx);
                draw(cx);
                let pill_now = rect(cx, "composer.b1.model.open");
                let opus = rect(cx, "composer.b1.model.opus");
                assert_eq!(
                    opus.0,
                    pill_now.0 + 6.,
                    "{why}: the menu's left edge is the pill's"
                );
                // Other model… is the menu's last row.
                let last = rect(cx, "composer.b1.model.other");
                assert_eq!(
                    last.1 + last.3,
                    pill_now.1 - 8. - 6.,
                    "{why}: 8 px over the pill"
                );
                cx.simulate_keystrokes("escape");
                draw(cx);

                // The narrowest window: the pill is as wide as it was.
                cx.simulate_resize(size(px(chrome.min_width()), px(600.)));
                draw(cx);
                assert_eq!(
                    rect(cx, "composer.b1.model.open").2,
                    pill.2,
                    "{why}: the pill keeps its width"
                );
            }
        }

        /// Plan 0.7.LG2: Kiln's composer on a Mac (design/macos/liquid/index.html, the chat's composer).
        #[cfg(target_os = "macos")]
        mod kiln {
            use std::sync::Arc;

            use desktop_host::device_settings::Theme as Mode;

            use super::*;
            use crate::model::state::AppState;
            use crate::ui::primitives::liquid;
            use crate::ui::style::{appearance, show_appearance};
            use crate::ui::testing::next_frame;

            /// Forge's chat (`state`) in Kiln on a Mac, light, in a window 1000 pt wide.
            fn kiln_chat(
                cx: &mut TestAppContext,
                state: AppState,
                rpc: FakeRpc,
            ) -> (&mut VisualTestContext, Arc<FakeRpc>) {
                cx.update(|cx| cx.set_global(Chrome::Mac));
                let (cx, calls) = app(cx, Route::Chat("b1".into()), state, rpc);
                liquid::show_kiln(cx, Mode::Light);
                cx.simulate_resize(size(px(1000.), px(600.)));
                settle(cx);
                (cx, calls)
            }

            /// Draws, and then every frame the app asks for (the composer measures its row and may ask for one more).
            fn settle(cx: &mut VisualTestContext) {
                draw(cx);
                let mut frames = 0;
                while next_frame(cx) {
                    frames += 1;
                    assert!(frames < 60, "it settles");
                }
            }

            /// Forge at work, with its chat.
            fn working() -> AppState {
                let mut working =
                    state(vec![bot("b1", "Forge", BotState::Working)], vec![], vec![]);
                working.conversations = chat(turns(2), false).conversations;
                working
            }

            fn set_state(cx: &mut VisualTestContext, to: BotState) {
                cx.update(|_, cx| {
                    store::update(cx, |state| {
                        state.bots[0].state = to;
                        true
                    })
                });
                draw(cx);
            }

            /// Gives the device dictation, and draws the composer again: its round button reads that as it draws.
            fn dictation(cx: &mut VisualTestContext) -> Rc<FakeVoice> {
                let fake = Rc::new(FakeVoice::default());
                let backend: Rc<dyn VoiceBackend> = fake.clone();
                cx.update(|_, cx| voice::install(backend, cx));
                draw(cx);
                fake
            }

            /// One row, its feet level: a 40 pt round glass +, the glass field (40 pt high with one line, 20 pt
            /// corners, the text 16 pt in, the 28 pt @ and the 28 pt model chip 5 pt inside its right end and 4 pt
            /// apart) and one 40 pt round button, 8 pt apart, inside the Mac's composer margins (24, 6 and 16 pt;
            /// Compact 20, 4 and 12). There is no separate mic. The icons are 20 pt, the @ 18 pt.
            #[gpui::test]
            fn kilns_composer_is_one_row_of_a_glass_plus_a_glass_field_and_one_round_button(
                cx: &mut TestAppContext,
            ) {
                let (cx, _) = kiln_chat(cx, chat(turns(2), false), FakeRpc::new());
                // A device with dictation: the round button is the mic.
                dictation(cx);
                assert_eq!(text("composer.b1.round"), "Start dictation");
                for (density, sides, top, bottom) in [
                    (Density::Comfortable, 24., 6., 16.),
                    (Density::Compact, 20., 4., 12.),
                ] {
                    cx.update(|_, cx| {
                        show_appearance(
                            Appearance {
                                density,
                                ..appearance(cx)
                            },
                            cx,
                        )
                    });
                    settle(cx);
                    let screen = node("screen.chat").expect("the chat").bounds;
                    let thread = node("chat.thread").expect("the thread").bounds;
                    let attach = rect(cx, "composer.b1.attach");
                    let capsule = rect(cx, "composer.b1.capsule");
                    let round = rect(cx, "composer.b1.round");
                    assert_eq!((attach.2, attach.3), (40., 40.), "{density:?}");
                    assert_eq!((round.2, round.3), (40., 40.), "{density:?}");
                    assert_eq!(capsule.3, 40., "{density:?}: one line high");
                    assert_eq!(attach.0, screen.x + sides, "{density:?}");
                    assert_eq!(capsule.0, attach.0 + 40. + 8., "{density:?}");
                    assert_eq!(round.0, capsule.0 + capsule.2 + 8., "{density:?}");
                    assert_eq!(
                        round.0 + 40.,
                        screen.x + screen.width - sides,
                        "{density:?}"
                    );
                    let foot = screen.y + screen.height - bottom;
                    for (name, control) in [("+", attach), ("field", capsule), ("round", round)] {
                        assert_eq!(
                            control.1 + control.3,
                            foot,
                            "{density:?}: the {name}'s foot"
                        );
                    }
                    assert_eq!(capsule.1, thread.y + thread.height + top, "{density:?}");
                    let field = rect(cx, "composer.b1.field");
                    let mention = rect(cx, "composer.b1.mention");
                    let chip = rect(cx, "composer.b1.model.open");
                    // The field's own box starts inside the glass's 1 pt border and is as high as the glass inside.
                    assert_eq!(
                        (field.0, field.1, field.3),
                        (capsule.0 + 1., capsule.1 + 1., 38.)
                    );
                    // The text starts 16 pt inside the glass, and its one line stands in the middle of the 28 pt
                    // the @ and the chip stand in.
                    let line =
                        cx.update(|_, cx| crate::ui::chat::composer::field_type(cx).line_height);
                    let typed = rect(cx, "composer.b1.text");
                    assert_eq!(
                        (typed.0, typed.1, typed.3),
                        (
                            capsule.0 + 1. + 16.,
                            capsule.1 + 1. + 5. + (28. - line) / 2.,
                            line
                        ),
                        "{density:?}: the text"
                    );
                    assert_eq!(typed.0 + typed.2, field.0 + field.2, "{density:?}");
                    assert_eq!((mention.2, mention.3), (28., 28.), "{density:?}");
                    assert_eq!(chip.3, 28., "{density:?}");
                    assert_eq!(mention.0, field.0 + field.2 + 4., "{density:?}");
                    assert_eq!(chip.0, mention.0 + 28. + 4., "{density:?}");
                    assert_eq!(
                        chip.0 + chip.2,
                        capsule.0 + capsule.2 - 1. - 5.,
                        "{density:?}"
                    );
                    for small in [mention, chip] {
                        assert_eq!(small.1, capsule.1 + 1. + 5., "{density:?}");
                    }
                    for (icon, side) in [
                        ("composer.b1.attach.icon.175", 20.),
                        ("composer.b1.round.icon.175", 20.),
                        ("composer.b1.mention.icon.175", 18.),
                    ] {
                        let icon = rect(cx, icon);
                        assert_eq!((icon.2, icon.3), (side, side), "{density:?}");
                    }
                }
                assert!(node("composer.b1.dictate").is_none(), "no second mic");
                let field = node("composer.b1.field").expect("the field");
                assert_eq!(
                    (field.role.as_str(), field.text.as_str()),
                    ("ComboBox", "Message Forge")
                );
                assert_eq!(text("composer.b1.attach"), "Attach files");
                assert_eq!(text("composer.b1.mention"), "Mention an agent");
                assert_eq!(
                    text("composer.b1.model.open"),
                    "Model: Claude Sonnet (latest)"
                );
            }

            /// Plan 0.7.LG2, tests 1 and 2, on a device with dictation: empty and idle, the round button is the mic;
            /// typing makes it Send (the 2 pt arrow) and the keys stay in the field; clearing the text, or leaving
            /// only spaces, makes it the mic again; a press sends what is typed. With the keys on the button it is
            /// still the one button when the agent starts and ends a turn, so the focus stays on it.
            #[gpui::test]
            fn kilns_round_button_is_the_mic_until_you_type_and_then_sends(
                cx: &mut TestAppContext,
            ) {
                let (cx, calls) = kiln_chat(cx, chat(turns(2), false), sends());
                dictation(cx);
                let round = node("composer.b1.round").expect("the round button");
                assert_eq!(round.text, "Start dictation");
                assert!(round.enabled);
                click(cx, "composer.b1.field");
                cx.simulate_input("Run");
                draw(cx);
                assert_eq!(text("composer.b1.round"), "Send");
                assert!(
                    cx.debug_bounds("composer.b1.round.icon.200").is_some(),
                    "Send's arrow is the 2 pt one"
                );
                assert!(
                    node("composer.b1.field").unwrap().focused,
                    "the keys stay in the field"
                );
                cx.simulate_keystrokes("backspace backspace backspace");
                draw(cx);
                assert_eq!(text("composer.b1.round"), "Start dictation");
                assert!(node("composer.b1.field").unwrap().focused);
                cx.simulate_input("  ");
                draw(cx);
                assert_eq!(
                    text("composer.b1.round"),
                    "Start dictation",
                    "spaces are nothing to send"
                );
                cx.simulate_keystrokes("backspace backspace");
                cx.simulate_input("Run the tests");
                draw(cx);
                click(cx, "composer.b1.round");
                let sent = calls_to(&calls, "chat.send");
                assert_eq!(sent.len(), 1, "{sent:?}");
                assert_eq!(sent[0]["text"], "Run the tests");
                assert_eq!(
                    text("composer.b1.round"),
                    "Start dictation",
                    "the draft went"
                );
                // The keys on the button itself.
                let found = cx.update(|window, cx| {
                    crate::ui::primitives::focus_by_id("composer.b1.round", window, cx)
                });
                assert!(found);
                draw(cx);
                for (state, says) in [
                    (BotState::Working, "Stop Forge"),
                    (BotState::Idle, "Start dictation"),
                ] {
                    set_state(cx, state);
                    let round = node("composer.b1.round").unwrap();
                    assert_eq!(round.text, says);
                    assert!(round.focused, "{says}: the same button, still focused");
                }
            }

            /// The owner's choice for a device with no dictation (a Mac until M3): Kiln's round button has no mic.
            /// Empty and idle it is Send with nothing to send, dimmed and unavailable as 0.7.1's is, with Send's 2 pt
            /// arrow; a press does nothing and says nothing. Typing makes it Send, and a working agent makes it Stop.
            /// With the keys on it, it is still the one button when the agent's turn ends, so the focus stays. Once
            /// the device has dictation the mic is there by itself.
            #[gpui::test]
            fn without_dictation_kilns_round_button_is_a_dimmed_send_until_there_is_something_to_do(
                cx: &mut TestAppContext,
            ) {
                let rpc = sends().on::<method::ChatStop>(|_| Ok(protocol::wire::Empty {}));
                let (cx, calls) = kiln_chat(cx, chat(turns(2), false), rpc);
                assert!(
                    cx.update(|_, cx| voice::backend(cx).is_none()),
                    "this device has no dictation"
                );
                let idle = |cx: &mut VisualTestContext, when: &str| {
                    let round = node("composer.b1.round").expect("the round button");
                    assert_eq!(round.text, "Send, unavailable", "{when}");
                    assert!(!round.enabled, "{when}: nothing to send");
                    let arrow = rect(cx, "composer.b1.round.icon.200");
                    assert_eq!((arrow.2, arrow.3), (20., 20.), "{when}: Send's arrow");
                    assert!(
                        cx.debug_bounds("composer.b1.round.icon.175").is_none(),
                        "{when}: no mic"
                    );
                };
                idle(cx, "empty and idle");
                let round = rect(cx, "composer.b1.round");
                assert_eq!((round.2, round.3), (40., 40.));
                assert!(node("composer.b1.dictate").is_none(), "no mic of its own");
                click(cx, "composer.b1.round");
                assert!(node("composer.b1.voice").is_none(), "a press says nothing");
                assert!(node("composer.b1.dictation").is_none());
                assert!(calls_to(&calls, "chat.send").is_empty());
                // Typing: Send. Spaces are nothing to send.
                click(cx, "composer.b1.field");
                cx.simulate_input("  ");
                draw(cx);
                idle(cx, "only spaces");
                cx.simulate_keystrokes("backspace backspace");
                cx.simulate_input("Run");
                draw(cx);
                let round = node("composer.b1.round").unwrap();
                assert_eq!(round.text, "Send");
                assert!(round.enabled);
                click(cx, "composer.b1.round");
                let sent = calls_to(&calls, "chat.send");
                assert_eq!(sent.len(), 1, "{sent:?}");
                assert_eq!(sent[0]["text"], "Run");
                idle(cx, "the draft went");
                // A working agent: Stop. The keys on the button stay on it when the turn ends.
                set_state(cx, BotState::Working);
                assert_eq!(text("composer.b1.round"), "Stop Forge");
                let found = cx.update(|window, cx| {
                    crate::ui::primitives::focus_by_id("composer.b1.round", window, cx)
                });
                assert!(found);
                draw(cx);
                click(cx, "composer.b1.round");
                assert_eq!(calls_to(&calls, "chat.stop").len(), 1);
                set_state(cx, BotState::Idle);
                idle(cx, "the turn ended");
                assert!(
                    node("composer.b1.round").unwrap().focused,
                    "the same button, still focused"
                );
                // The device gets dictation: the mic.
                dictation(cx);
                let round = node("composer.b1.round").unwrap();
                assert_eq!(round.text, "Start dictation");
                assert!(round.enabled);
                assert!(cx.debug_bounds("composer.b1.round.icon.175").is_some());
            }

            /// Plan 0.7.LG2, test 1, on a device with dictation: the mic starts a dictation; the same button then
            /// finishes it ("Stop dictating"), while the line above the row says what it is doing and offers Cancel.
            /// The words land in the draft and the button offers to send them: dictation never sends.
            #[gpui::test]
            fn kilns_mic_starts_a_dictation_and_the_same_button_finishes_it(
                cx: &mut TestAppContext,
            ) {
                let (cx, calls) = kiln_chat(cx, chat(turns(2), false), sends());
                let fake = dictation(cx);
                assert_eq!(text("composer.b1.round"), "Start dictation");
                click(cx, "composer.b1.round");
                let session = began(&fake);
                assert_eq!(text("composer.b1.round"), "Stop dictating");
                assert_eq!(text("composer.b1.dictation"), "Preparing voice…");
                assert_eq!(text("composer.b1.dictation.cancel"), "Cancel dictation");
                assert!(
                    node("composer.b1.dictation.stop").is_none(),
                    "the round button finishes it"
                );
                let line = rect(cx, "composer.b1.dictation");
                let capsule = rect(cx, "composer.b1.capsule");
                assert!(line.1 + line.3 <= capsule.1, "the line is above the row");
                assert_eq!(capsule.3, 40., "and the field keeps its height");
                click(cx, "composer.b1.round");
                assert!(fake.0.borrow().contains(&format!("finish {session}")));
                cx.update(|_, cx| {
                    voice::emit(
                        SpeechEvent::Final {
                            session_id: session.clone(),
                            text: "run cargo test again".into(),
                        },
                        cx,
                    )
                });
                draw(cx);
                assert!(node("composer.b1.dictation").is_none(), "it ended");
                assert_eq!(text("composer.b1.round"), "Send");
                assert!(
                    calls_to(&calls, "chat.send").is_empty(),
                    "the words landed; nothing was sent"
                );
                click(cx, "composer.b1.round");
                assert_eq!(
                    calls_to(&calls, "chat.send")[0]["text"],
                    "run cargo test again"
                );
            }

            /// The owner's order: with text the button is Send even while a dictation runs, so the dictation's line
            /// then offers "Stop dictating" beside Cancel; a press of it finishes the dictation and sends nothing.
            #[gpui::test]
            fn while_dictating_with_text_typed_kilns_button_sends_and_the_line_can_finish(
                cx: &mut TestAppContext,
            ) {
                let (cx, calls) = kiln_chat(cx, chat(turns(2), false), sends());
                let fake = dictation(cx);
                click(cx, "composer.b1.round");
                let session = began(&fake);
                click(cx, "composer.b1.field");
                cx.simulate_input("Please ");
                draw(cx);
                assert_eq!(text("composer.b1.round"), "Send");
                assert_eq!(text("composer.b1.dictation.stop"), "Stop dictating");
                assert_eq!(text("composer.b1.dictation.cancel"), "Cancel dictation");
                click(cx, "composer.b1.dictation.stop");
                assert!(fake.0.borrow().contains(&format!("finish {session}")));
                assert!(calls_to(&calls, "chat.send").is_empty());
            }

            /// Plan 0.7.LG2, test 3: empty, with the agent at work, the button is Stop and a press stops the turn;
            /// typing makes it Send, and a press then sends (steering) and stops nothing. The line above the row says
            /// what happens to the message.
            #[gpui::test]
            fn kilns_round_button_stops_a_working_agent_and_sends_once_you_type(
                cx: &mut TestAppContext,
            ) {
                let rpc = sends().on::<method::ChatStop>(|_| Ok(protocol::wire::Empty {}));
                let (cx, calls) = kiln_chat(cx, working(), rpc);
                assert_eq!(text("composer.b1.round"), "Stop Forge");
                assert_eq!(
                    text("composer.b1.hint"),
                    "Forge is working. Your message joins this turn, or queues if it can't."
                );
                let hint = rect(cx, "composer.b1.hint");
                let capsule = rect(cx, "composer.b1.capsule");
                let small = cx.update(|_, cx| {
                    crate::ui::style::theme(cx)
                        .typography
                        .desktop
                        .small
                        .line_height
                });
                assert_eq!(hint.3, small, "the hint is one line of the small type");
                assert_eq!(hint.1 + hint.3, capsule.1 - 6., "6 pt over the row");
                // In line with the field's text: the glass's border and the text's 16 pt, less the hint's own 6 pt.
                assert_eq!(hint.0, capsule.0 + 1. + 16. - 6.);
                click(cx, "composer.b1.round");
                assert_eq!(calls_to(&calls, "chat.stop").len(), 1);
                click(cx, "composer.b1.field");
                cx.simulate_input("Check the main branch");
                draw(cx);
                assert_eq!(text("composer.b1.round"), "Send");
                click(cx, "composer.b1.round");
                let sent = calls_to(&calls, "chat.send");
                assert_eq!(sent.len(), 1, "{sent:?}");
                assert_eq!(sent[0]["text"], "Check the main branch");
                assert_eq!(
                    calls_to(&calls, "chat.stop").len(),
                    1,
                    "sending stops nothing"
                );
            }

            /// The owner's order: a running dictation comes before the agent's turn. A press finishes the dictation
            /// and stops nothing; only once it has ended is the button Stop.
            #[gpui::test]
            fn kilns_round_button_finishes_a_dictation_before_it_stops_the_agent(
                cx: &mut TestAppContext,
            ) {
                let rpc = sends().on::<method::ChatStop>(|_| Ok(protocol::wire::Empty {}));
                let (cx, calls) = kiln_chat(cx, chat(turns(2), false), rpc);
                let fake = dictation(cx);
                click(cx, "composer.b1.round");
                let session = began(&fake);
                set_state(cx, BotState::Working);
                assert_eq!(text("composer.b1.round"), "Stop dictating");
                click(cx, "composer.b1.round");
                assert!(fake.0.borrow().contains(&format!("finish {session}")));
                assert!(calls_to(&calls, "chat.stop").is_empty());
                // Nothing was heard: the runtime ends the session.
                cx.update(|_, cx| {
                    voice::emit(
                        SpeechEvent::Session {
                            session_id: session.clone(),
                            phase: SpeechPhase::Cancelled,
                            problem: None,
                        },
                        cx,
                    )
                });
                draw(cx);
                assert_eq!(text("composer.b1.round"), "Stop Forge");
                click(cx, "composer.b1.round");
                assert_eq!(calls_to(&calls, "chat.stop").len(), 1);
            }

            /// Plan 0.7.LG2, test 4: on another PC's chat Send waits while a file is still uploading, as the card's
            /// does: unavailable, and Enter says why. The file is a chip inside the glass field, over the text, and
            /// the field grows for it with the round buttons' feet still level. Once it has uploaded, Send sends.
            #[gpui::test]
            fn kilns_send_waits_for_a_file_that_is_still_uploading(cx: &mut TestAppContext) {
                let folder = Folder::new();
                let path = folder.file("notes.md", b"0123456789");
                let (cx, calls) = kiln_chat(cx, on_another_pc(), takes_uploads(sends(), 4, 0));
                click(cx, "composer.b1.field");
                cx.simulate_input("Read this");
                drop_files(cx, vec![path]);
                frame(cx);
                assert_eq!(text("composer.b1.file.1"), "notes.md, waiting to upload");
                let round = node("composer.b1.round").unwrap();
                assert_eq!(round.text, "Send, unavailable");
                assert!(!round.enabled, "Send waits for the upload");
                let capsule = rect(cx, "composer.b1.capsule");
                let file = rect(cx, "composer.b1.file.1");
                let field = rect(cx, "composer.b1.field");
                assert_eq!((file.0, file.1), (capsule.0 + 1. + 5., capsule.1 + 1. + 5.));
                assert!(file.1 + file.3 <= field.1, "the file is over the text");
                assert!(capsule.3 > 40., "the field grew");
                for id in ["composer.b1.attach", "composer.b1.round"] {
                    let button = rect(cx, id);
                    assert_eq!(button.1 + button.3, capsule.1 + capsule.3, "{id}'s foot");
                }
                cx.update(|window, cx| {
                    window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
                });
                frame(cx);
                assert_eq!(
                    text("composer.b1.problem"),
                    "Wait for the files to finish uploading."
                );
                assert!(calls_to(&calls, "chat.send").is_empty());
                // The upload runs.
                draw(cx);
                assert_eq!(text("composer.b1.file.1"), "notes.md");
                let round = node("composer.b1.round").unwrap();
                assert_eq!(round.text, "Send");
                assert!(round.enabled);
                click(cx, "composer.b1.round");
                let sent = calls_to(&calls, "chat.send");
                assert_eq!(sent.len(), 1, "{sent:?}");
                assert_eq!(sent[0]["attachmentIds"], serde_json::json!([UPLOADED]));
            }

            /// Plan 0.7.LG2, test 5: the @ in the field opens the mentions over the field, by a click and by the
            /// keyboard (it is the Tab stop after the field), and the keys go back to the field.
            #[gpui::test]
            fn kilns_at_opens_the_mentions_by_mouse_and_by_keys(cx: &mut TestAppContext) {
                let mut team = chat(turns(2), false);
                team.bots.push(bot("b2", "Scout", BotState::Idle));
                let (cx, _) = kiln_chat(cx, team, sends());
                click(cx, "composer.b1.mention");
                let scout = node("composer.b1.mention.b2").expect("Scout is offered");
                assert_eq!(scout.role, "ListBoxOption");
                assert!(node("composer.b1.field").unwrap().focused);
                let list = rect(cx, "composer.b1.mentions");
                let capsule = rect(cx, "composer.b1.capsule");
                assert!(list.1 + list.3 <= capsule.1, "the list is over the field");
                assert_eq!(list.0, capsule.0 + 1. + 12.);
                cx.simulate_keystrokes("escape");
                draw(cx);
                assert!(node("composer.b1.mentions").is_none(), "Escape closes it");
                cx.simulate_keystrokes("backspace");
                draw(cx);
                cx.simulate_keystrokes("tab");
                draw(cx);
                assert!(
                    node("composer.b1.mention").unwrap().focused,
                    "the @ is the Tab stop after the field"
                );
                cx.simulate_keystrokes("enter");
                draw(cx);
                assert!(node("composer.b1.mention.b2").is_some(), "Enter opens it");
                assert!(node("composer.b1.field").unwrap().focused);
            }

            /// Plan 0.7.LG2, test 5: the model chip is the Tab stop after the @; Enter or a click opens the models
            /// over the field, their right edge on the chip's, and choosing one asks the PC for it.
            #[gpui::test]
            fn kilns_model_chip_opens_the_models_by_mouse_and_by_keys(cx: &mut TestAppContext) {
                let rpc = sends()
                    .on::<method::ModelsList>(|_| {
                        Ok(vec![ModelInfo {
                            id: "opus".into(),
                            label: "Opus".into(),
                            is_default: false,
                        }])
                    })
                    .on::<method::BotsUpdate>(|_| Ok(bot("b1", "Forge", BotState::Idle)));
                let (cx, calls) = kiln_chat(cx, chat(turns(2), false), rpc);
                click(cx, "composer.b1.field");
                cx.simulate_keystrokes("tab tab");
                draw(cx);
                let chip = node("composer.b1.model.open").expect("the chip");
                assert!(chip.focused, "the chip is the Tab stop after the @");
                assert_eq!(chip.expanded, Some(false));
                cx.simulate_keystrokes("enter");
                settle(cx);
                assert_eq!(
                    node("composer.b1.model.open").unwrap().expanded,
                    Some(true),
                    "Enter opens it"
                );
                // The picker opens on its first step, the providers.
                assert!(node("composer.b1.provider.claude").is_some());
                cx.simulate_keystrokes("escape");
                settle(cx);
                assert!(
                    node("composer.b1.provider.claude").is_none(),
                    "Escape closes it"
                );
                click(cx, "composer.b1.model.open");
                settle(cx);
                click(cx, "composer.b1.provider.claude");
                settle(cx);
                let chip = rect(cx, "composer.b1.model.open");
                let opus = rect(cx, "composer.b1.model.opus");
                assert!(
                    opus.1 + opus.3 <= chip.1 - 8.,
                    "the models are over the chip"
                );
                // The menu's right edge is the chip's; its rows sit 6 pt inside it.
                assert_eq!(opus.0 + opus.2, chip.0 + chip.2 - 6.);
                click(cx, "composer.b1.model.opus");
                let asked = calls_to(&calls, "bots.update");
                assert_eq!(asked.len(), 1, "{asked:?}");
                assert_eq!(asked[0]["patch"]["model"], "opus");
            }

            /// Plan 0.7.LG2: Attach keeps its guard. A PC from before uploads makes the + unavailable, its name
            /// saying to update that PC, at the same size and place.
            #[gpui::test]
            fn kilns_plus_says_to_update_a_pc_that_takes_no_uploads(cx: &mut TestAppContext) {
                let folder = Folder::new();
                let path = folder.file("notes.md", b"0123456789");
                // No upload answers: the fake answers them unknown_method, as a 0.6.0 daemon does.
                let (cx, _) = kiln_chat(cx, on_another_pc(), sends());
                let before = rect(cx, "composer.b1.attach");
                assert_eq!((before.2, before.3), (40., 40.));
                assert!(node("composer.b1.attach").unwrap().enabled);
                drop_files(cx, vec![path]);
                draw(cx);
                let attach = node("composer.b1.attach").unwrap();
                assert_eq!(
                    attach.text,
                    "Update Tjommie on that PC to 0.6.1 or later to attach files, unavailable"
                );
                assert!(!attach.enabled);
                assert_eq!(text("composer.b1.problem"), UPLOADS_UNSUPPORTED);
                // What went wrong is said under the row, so the row moves up; the + keeps its place in it.
                let after = rect(cx, "composer.b1.attach");
                assert_eq!((after.0, after.2, after.3), (before.0, before.2, before.3));
                let capsule = rect(cx, "composer.b1.capsule");
                assert_eq!(after.1 + after.3, capsule.1 + capsule.3);
            }

            /// The field grows with the message's lines; the round buttons, the @ and the chip stay at its foot.
            #[gpui::test]
            fn kilns_field_grows_with_its_lines_and_the_buttons_keep_to_its_foot(
                cx: &mut TestAppContext,
            ) {
                let (cx, _) = kiln_chat(cx, chat(turns(2), false), sends());
                click(cx, "composer.b1.field");
                cx.simulate_input("One");
                cx.simulate_keystrokes("shift-enter");
                cx.simulate_input("two");
                cx.simulate_keystrokes("shift-enter");
                cx.simulate_input("three");
                settle(cx);
                let capsule = rect(cx, "composer.b1.capsule");
                assert_eq!(capsule.3, 40. + 2. * 22., "two more lines of 22 pt");
                let foot = capsule.1 + capsule.3;
                for id in ["composer.b1.attach", "composer.b1.round"] {
                    let button = rect(cx, id);
                    assert_eq!(button.1 + button.3, foot, "{id}'s foot");
                }
                for id in ["composer.b1.mention", "composer.b1.model.open"] {
                    let small = rect(cx, id);
                    assert_eq!(small.1 + small.3, foot - 1. - 5., "{id}'s foot");
                }
            }

            /// The keyboard's focus on the field shows the app's ring around the glass (2 pt, 2 pt off); a click
            /// alone shows none.
            #[gpui::test]
            fn kilns_field_shows_the_focus_ring_for_the_keyboard_only(cx: &mut TestAppContext) {
                let (cx, _) = kiln_chat(cx, chat(turns(2), false), sends());
                click(cx, "composer.b1.field");
                assert!(node("composer.b1.field").unwrap().focused);
                assert!(cx.debug_bounds("composer.b1.ring").is_none(), "a click");
                cx.simulate_keystrokes("tab");
                draw(cx);
                cx.simulate_keystrokes("shift-tab");
                draw(cx);
                assert!(node("composer.b1.field").unwrap().focused);
                let capsule = rect(cx, "composer.b1.capsule");
                assert_eq!(
                    rect(cx, "composer.b1.ring"),
                    (
                        capsule.0 - 4.,
                        capsule.1 - 4.,
                        capsule.2 + 8.,
                        capsule.3 + 8.
                    )
                );
            }

            /// Whether `inner` lies between `outer`'s left and right edges.
            fn within(inner: (f32, f32, f32, f32), outer: (f32, f32, f32, f32)) -> bool {
                inner.0 >= outer.0 - 0.5 && inner.0 + inner.2 <= outer.0 + outer.2 + 0.5
            }

            /// A press on the glass beside the text (its 16 pt at the left) puts the caret in the field, and what is
            /// typed lands there.
            #[gpui::test]
            fn a_press_on_kilns_glass_beside_the_text_puts_the_caret_in_the_field(
                cx: &mut TestAppContext,
            ) {
                let (cx, _) = kiln_chat(cx, chat(turns(2), false), sends());
                assert!(!node("composer.b1.field").unwrap().focused);
                let capsule = rect(cx, "composer.b1.capsule");
                let typed = rect(cx, "composer.b1.text");
                let beside = gpui::point(px(capsule.0 + 1. + 8.), px(capsule.1 + capsule.3 / 2.));
                assert!(f32::from(beside.x) < typed.0, "left of the text's own box");
                cx.simulate_click(beside, gpui::Modifiers::none());
                draw(cx);
                assert!(
                    node("composer.b1.field").unwrap().focused,
                    "the field has the keys"
                );
                cx.simulate_input("Run");
                draw(cx);
                assert_eq!(text("composer.b1.round"), "Send");
            }

            /// Makes the window as wide as gives the glass field `wide` pt.
            fn field_as_wide_as(cx: &mut VisualTestContext, wide: f32) {
                for _ in 0..4 {
                    let now = rect(cx, "composer.b1.capsule").2;
                    if now == wide {
                        return;
                    }
                    let window = f32::from(cx.update(|window, _| window.viewport_size().width));
                    cx.simulate_resize(size(px(window + wide - now), px(700.)));
                    settle(cx);
                }
                assert_eq!(rect(cx, "composer.b1.capsule").2, wide);
            }

            /// The @ and the chip stand beside the text for as long as the text keeps 120 pt, and go under it in a
            /// field one point narrower: the glass's two borders, the 5 pt inside its right end, the text's 120 pt,
            /// 4 pt, and the @ and the chip.
            #[gpui::test]
            fn kilns_at_and_chip_stay_beside_the_text_while_it_keeps_120_pt(
                cx: &mut TestAppContext,
            ) {
                let (cx, _) = kiln_chat(cx, chat(turns(2), false), sends());
                let mention = rect(cx, "composer.b1.mention");
                let chip = rect(cx, "composer.b1.model.open");
                let tools = chip.0 + chip.2 - mention.0;
                let least = 2. + 5. + 120. + 4. + tools;
                field_as_wide_as(cx, least);
                let capsule = rect(cx, "composer.b1.capsule");
                let field = rect(cx, "composer.b1.field");
                let mention = rect(cx, "composer.b1.mention");
                assert_eq!(field.2, 120., "the text has its 120 pt");
                assert_eq!(mention.1, capsule.1 + 1. + 5., "the @ is beside it");
                assert_eq!(capsule.3, 40., "one line high");
                field_as_wide_as(cx, least - 1.);
                let field = rect(cx, "composer.b1.field");
                let mention = rect(cx, "composer.b1.mention");
                assert!(mention.1 >= field.1 + field.3, "the @ is under the text");
            }

            const CONTROLS: [&str; 5] = [
                "composer.b1.attach",
                "composer.b1.field",
                "composer.b1.mention",
                "composer.b1.model.open",
                "composer.b1.round",
            ];

            /// In the narrowest Mac window (386 pt) the row still holds the round buttons beside the field; the field
            /// has no room for the @ and the chip beside its text, so they go under it, at its right end, and the
            /// chip gives way before anything leaves the glass.
            #[gpui::test]
            fn in_the_narrowest_window_kilns_at_and_chip_go_under_the_text(
                cx: &mut TestAppContext,
            ) {
                let (cx, _) = kiln_chat(cx, chat(turns(2), false), sends());
                cx.simulate_resize(size(px(Chrome::Mac.min_width()), px(700.)));
                settle(cx);
                let row = rect(cx, "composer.b1.card");
                let attach = rect(cx, "composer.b1.attach");
                let capsule = rect(cx, "composer.b1.capsule");
                let round = rect(cx, "composer.b1.round");
                assert_eq!(attach.0, row.0);
                assert_eq!(capsule.0, attach.0 + 40. + 8., "the + is beside the field");
                assert_eq!(round.0 + 40., row.0 + row.2, "and so is the round button");
                assert!(capsule.2 >= 140., "the field keeps 140 pt: {capsule:?}");
                let field = rect(cx, "composer.b1.field");
                let mention = rect(cx, "composer.b1.mention");
                let chip = rect(cx, "composer.b1.model.open");
                assert!(mention.1 >= field.1 + field.3, "the @ is under the text");
                assert_eq!(
                    field.2,
                    capsule.2 - 2. - 5.,
                    "the text has the field's width"
                );
                assert_eq!(chip.0 + chip.2, capsule.0 + capsule.2 - 1. - 5.);
                assert_eq!(chip.0, mention.0 + 28. + 4.);
                for id in ["composer.b1.mention", "composer.b1.model.open"] {
                    assert!(within(rect(cx, id), capsule), "{id} is inside the glass");
                }
                for id in ["composer.b1.attach", "composer.b1.round"] {
                    let button = rect(cx, id);
                    assert_eq!(button.1 + button.3, capsule.1 + capsule.3, "{id}'s foot");
                }
            }

            /// In the narrowest window with larger text and a zoom (a rem of 25 px) the row has no room for the round
            /// buttons beside a usable field: the field takes the row and they go under it, the + at its left and
            /// the round button at its right. Nothing leaves the chat's column. Back in a wide window at the usual
            /// size it is one row again.
            #[gpui::test]
            fn with_larger_text_and_zoom_in_the_narrowest_window_kilns_buttons_go_under_the_field(
                cx: &mut TestAppContext,
            ) {
                use crate::ui::testing::larger_text_and_zoom;
                let (cx, _) = kiln_chat(cx, chat(turns(2), false), sends());
                larger_text_and_zoom(cx, true);
                settle(cx);
                cx.simulate_resize(size(px(Chrome::Mac.min_width()), px(700.)));
                draw(cx);
                // That frame was laid out for the row the wide window had. It measured the narrow one, and asks for
                // the frame that rearranges it: nothing else would draw again.
                assert!(
                    next_frame(cx),
                    "the row asks for the frame that rearranges it"
                );
                settle(cx);
                let rem = 25. / 16.;
                let screen = node("screen.chat").expect("the chat").bounds;
                let screen = (screen.x, screen.y, screen.width, screen.height);
                let row = rect(cx, "composer.b1.card");
                let capsule = rect(cx, "composer.b1.capsule");
                let attach = rect(cx, "composer.b1.attach");
                let round = rect(cx, "composer.b1.round");
                assert!(row.2 / rem < 236., "a row under 236 pt: {row:?}");
                assert_eq!(
                    (capsule.0, capsule.2),
                    (row.0, row.2),
                    "the field has the row"
                );
                assert_eq!(
                    attach.1,
                    capsule.1 + capsule.3 + 8. * rem,
                    "the + is under it"
                );
                assert_eq!(attach.0, row.0);
                assert_eq!(round.1, attach.1);
                assert_eq!(round.0 + round.2, row.0 + row.2);
                for id in CONTROLS {
                    assert!(
                        within(rect(cx, id), screen),
                        "{id} is inside the chat's column"
                    );
                }
                for id in ["composer.b1.mention", "composer.b1.model.open"] {
                    assert!(within(rect(cx, id), capsule), "{id} is inside the glass");
                }
                larger_text_and_zoom(cx, false);
                cx.simulate_resize(size(px(1000.), px(600.)));
                settle(cx);
                let capsule = rect(cx, "composer.b1.capsule");
                let attach = rect(cx, "composer.b1.attach");
                assert_eq!(capsule.0, attach.0 + 40. + 8., "one row again");
                assert_eq!(capsule.3, 40.);
            }
        }
    }

    #[test]
    fn an_edit_is_the_span_the_two_drafts_dont_share() {
        let edit = draft_edit("Run the tests", "Run all the tests");
        assert_eq!((edit.start, edit.end), (4, 4), "inserted after 'Run '");
        let edit = draft_edit("abc", "abc");
        assert_eq!((edit.start, edit.end), (3, 3));
        let edit = draft_edit("héllo", "hello");
        assert_eq!((edit.start, edit.end), (1, 2), "UTF-16 units");
        assert_eq!(byte_of("héllo", 2), 3, "'é' is two bytes");
    }
}
