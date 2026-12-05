//! Other model…: any model id the provider's CLI accepts, typed and saved as the agent's model (the model menu lists
//! the ones the PC knows; this is for the rest).

use gpui::{
    App, AppContext as _, Entity, ParentElement as _, SharedString, Styled as _, Window, div,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::InputState;
use protocol::model::BotPatch;
use protocol::wire::{BotsUpdate, method};

use crate::guard::guarded_async;
use crate::model::labels::error_text;
use crate::ui::fields::{TextField, problem};
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::dialog::{self, title};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

struct OtherModel {
    field: Entity<InputState>,
    busy: bool,
    problem: Option<SharedString>,
}

/// Opens the dialog for `bot_id`; Use saves the trimmed id and closes it, a refusal stays with its reason.
pub fn open(bot_id: SharedString, window: &mut Window, cx: &mut App) {
    let field = cx.new(|cx| InputState::new(window, cx).placeholder("claude-opus-4-1"));
    let form = cx.new(|_| OtherModel {
        field: field.clone(),
        busy: false,
        problem: None,
    });
    let handle = window.window_handle();
    let save = {
        let form = form.clone();
        std::rc::Rc::new(move |_: &mut Window, cx: &mut App| {
            let model = form.read(cx).field.read(cx).value().trim().to_owned();
            if model.is_empty() || form.read(cx).busy {
                return;
            }
            form.update(cx, |form, cx| {
                form.busy = true;
                form.problem = None;
                cx.notify();
            });
            let call = store::request::<method::BotsUpdate>(
                cx,
                BotsUpdate {
                    id: bot_id.to_string(),
                    patch: BotPatch {
                        model: Some(model),
                        ..BotPatch::default()
                    },
                },
            );
            let form = form.clone();
            cx.spawn(async move |cx| {
                guarded_async("save another model", async move {
                    let saved = call.await;
                    cx.update(|cx| {
                        form.update(cx, |form, cx| {
                            form.busy = false;
                            if let Err(error) = &saved {
                                form.problem = Some(error_text(error).into());
                            }
                            cx.notify();
                        });
                        if saved.is_ok() {
                            let _ = handle.update(cx, |_, window, cx| window.close_dialog(cx));
                        }
                    });
                })
                .await;
            })
            .detach();
        })
    };
    dialog::open_dialog(window, cx, move |surface, window, cx| {
        let theme = theme(cx);
        let colors = palette(cx);
        let state = form.read(cx);
        let (busy, failed) = (state.busy, state.problem.clone());
        let use_it = {
            let save = save.clone();
            Pill::new("other_model.use", "Use this model")
                .variant(PillVariant::Primary)
                .disabled(busy)
                .on_press(move |window, cx| save(window, cx))
        };
        let submit = save.clone();
        surface
            .w(window.rem_size() * 26.)
            .title(title("Other model", cx))
            .on_submit(move |window, cx| submit(window, cx))
            .child(
                div()
                    .mt(r(theme.space.s8))
                    .mb(r(theme.space.s12))
                    .type_style(&theme.typography.desktop.body)
                    .text_color(hsla(colors.text.secondary))
                    .child("Type a model's name exactly as its provider writes it."),
            )
            .child(TextField::new("other_model.field", "Model name", &field))
            .problem(failed.map(|why| problem("other_model.problem", why, cx)))
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(r(theme.space.s8))
                    .child(
                        Pill::new("dialog.cancel", "Cancel")
                            .on_press(|window, cx| window.close_dialog(cx)),
                    )
                    .child(use_it),
            )
    });
}
