use gpui_kit::assets::IconName;
use gpui_kit::base::async_util::{Receiver, unbounded};
use gpui_kit::component::{
    ActiveTheme, Icon, WindowExt,
    button::{Button, ButtonVariants},
    dialog::DialogEntrance,
    label::Label,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(super) fn confirm(
    title: &'static str,
    target: String,
    detail: String,
    loss: Option<&'static str>,
    action: &'static str,
    window: &mut Window,
    cx: &mut App,
) -> Receiver<bool> {
    let (send, receive) = unbounded();
    let cancel_focus = cx.focus_handle();
    let button_focus = cancel_focus.clone();
    let confirm_focus = cx.focus_handle();
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let accepted = send.clone();
        let keyboard_send = send.clone();
        let keyboard_cancel = button_focus.clone();
        let keyboard_confirm = confirm_focus.clone();
        alert
            .width(px(450.))
            .centered()
            .entrance(DialogEntrance::None)
            .title(title)
            .description(target.clone())
            .when(loss.is_some(), |alert| {
                alert.icon(
                    Icon::new(IconName::TriangleAlert)
                        .size(px(20.))
                        .text_color(cx.theme().warning),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(loss.map(|message| {
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().warning)
                            .child(message)
                    }))
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(detail.clone()),
                    ),
            )
            .on_ok(move |_, window, cx| {
                if keyboard_confirm.is_focused(window) {
                    let _ = keyboard_send.try_send(true);
                    window.close_dialog(cx);
                } else if keyboard_cancel.is_focused(window) {
                    window.close_dialog(cx);
                }
                false
            })
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-warning")
                            .label("Cancel")
                            .track_focus(&button_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("confirm-warning")
                            .label(action)
                            .danger()
                            .track_focus(&confirm_focus)
                            .on_click(move |_, window, cx| {
                                let _ = accepted.try_send(true);
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
    window.on_next_frame(move |window, cx| cancel_focus.focus(window, cx));
    receive
}

#[derive(Clone, Copy)]
pub(super) enum SaveChoice {
    Save,
    Discard,
    Cancel,
}

pub(super) fn save_before_close(
    name: String,
    window: &mut Window,
    cx: &mut App,
) -> Receiver<SaveChoice> {
    let (send, receive) = unbounded();
    let cancel = cx.focus_handle();
    let focus = cancel.clone();
    window.open_alert_dialog(cx, move |alert, _, _| {
        let cancel_send = send.clone();
        let discard_send = send.clone();
        let save_send = send.clone();
        alert
            .centered()
            .entrance(DialogEntrance::None)
            .width(px(430.))
            .title("Save changes before closing?")
            .description(name.clone())
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("close-keep-editing")
                            .label("Cancel")
                            .track_focus(&cancel)
                            .on_click(move |_, window, cx| {
                                let _ = cancel_send.try_send(SaveChoice::Cancel);
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("close-discard-draft")
                            .label("Don’t Save")
                            .on_click(move |_, window, cx| {
                                let _ = discard_send.try_send(SaveChoice::Discard);
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("close-save-draft")
                            .label("Save")
                            .primary()
                            .on_click(move |_, window, cx| {
                                let _ = save_send.try_send(SaveChoice::Save);
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
    window.on_next_frame(move |window, cx| focus.focus(window, cx));
    receive
}

pub(super) fn save_before_quit(count: usize, window: &mut Window, cx: &mut App) -> Receiver<bool> {
    let noun = if count == 1 { "item has" } else { "items have" };
    review_plan(
        "Save changes before quitting?",
        format!("{count} {noun} unsaved changes."),
        None,
        ReviewButton::Primary("Save Changes"),
        window,
        cx,
    )
}

pub(super) enum ReviewButton {
    Primary(&'static str),
    Danger(&'static str),
}

pub(super) fn review_plan(
    title: &'static str,
    description: String,
    plan: Option<String>,
    action: ReviewButton,
    window: &mut Window,
    cx: &mut App,
) -> Receiver<bool> {
    let (send, receive) = unbounded();
    let cancel = cx.focus_handle();
    let save = cx.focus_handle();
    let focus = cancel.clone();
    window.open_alert_dialog(cx, move |alert, window, cx| {
        let clicked = send.clone();
        let keyboard = send.clone();
        let keyboard_cancel = cancel.clone();
        let keyboard_save = save.clone();
        alert
            .centered()
            .entrance(DialogEntrance::None)
            .width((window.viewport_size().width - px(48.)).clamp(px(220.), px(540.)))
            .title(title)
            .description(description.clone())
            .children(plan.as_ref().map(|plan| {
                div()
                    .id("review-plan")
                    .max_h(window.viewport_size().height * 0.45)
                    .overflow_y_scroll()
                    .p_3()
                    .rounded_md()
                    .bg(cx.theme().muted)
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(12.))
                    .child(Label::new(plan.clone()))
            }))
            .on_ok(move |_, window, cx| {
                if keyboard_save.is_focused(window) {
                    let _ = keyboard.try_send(true);
                    window.close_dialog(cx);
                } else if keyboard_cancel.is_focused(window) {
                    window.close_dialog(cx);
                }
                false
            })
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-plan")
                            .label("Cancel")
                            .track_focus(&cancel)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        match action {
                            ReviewButton::Danger(label) => {
                                Button::new("accept-plan").label(label).danger()
                            }
                            ReviewButton::Primary(label) => {
                                Button::new("accept-plan").label(label).primary()
                            }
                        }
                        .track_focus(&save)
                        .on_click(move |_, window, cx| {
                            let _ = clicked.try_send(true);
                            window.close_dialog(cx);
                        }),
                    ),
            )
    });
    window.on_next_frame(move |window, cx| focus.focus(window, cx));
    receive
}
