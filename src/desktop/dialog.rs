use super::{
    chrome::UI_TEXT,
    theme::{Appearance, EditorColors},
};
use gpui_kit::assets::IconName;
use gpui_kit::base::async_util::{Receiver, unbounded};
use gpui_kit::component::{
    ActiveTheme, Icon, Rope, WindowExt,
    button::{Button, ButtonVariants},
    dialog::{Dialog, DialogEntrance},
    highlighter::SyntaxHighlighter,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::{cell::RefCell, ops::Range, time::Duration};

fn compact_surface<T: Styled>(surface: T) -> T {
    surface.p(px(10.)).gap(px(6.)).min_h_0()
}

pub(super) fn open(
    window: &mut Window,
    cx: &mut App,
    build: impl Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
) {
    window.open_dialog(cx, move |dialog, window, cx| {
        build(compact_surface(dialog), window, cx)
    });
}

pub(super) fn preview_width(text: &str) -> Pixels {
    // A 13-point monospace glyph is about 8 points wide. Longer lines wrap at the cap.
    let columns = text
        .lines()
        .map(|line| line.chars().take(64).count())
        .max()
        .unwrap_or(0);
    px((columns as f32 * 8. + 36.).clamp(320., 540.))
}

pub(super) fn action_button(id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .h(px(26.))
        .w(px(84.))
        .px_2()
        .text_size(px(UI_TEXT))
}

pub(super) fn actions() -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_2()
}

const MAX_HIGHLIGHT_BYTES: usize = 64 * 1024;

thread_local! {
    static SQL_HIGHLIGHTER: RefCell<SyntaxHighlighter> =
        RefCell::new(SyntaxHighlighter::new("sql"));
}

fn sql_highlights(
    text: &str,
    theme: &dyn gpui_kit::base::input::HighlightStyleResolver,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if text.is_empty() || text.len() > MAX_HIGHLIGHT_BYTES {
        return Vec::new();
    }
    SQL_HIGHLIGHTER.with_borrow_mut(|highlighter| {
        if !highlighter.update(None, &Rope::from(text), Some(Duration::from_millis(8))) {
            return Vec::new();
        }
        highlighter.styles(&(0..text.len()), theme)
    })
}

pub(super) struct Preview {
    pub text: SharedString,
    colors: Option<EditorColors>,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
}

impl Preview {
    pub fn text(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            colors: None,
            highlights: Vec::new(),
        }
    }

    pub fn sql(
        text: impl Into<SharedString>,
        appearance: Appearance,
        syntax: Option<Appearance>,
        cx: &App,
    ) -> Self {
        let text = text.into();
        let (colors, style) = appearance.sql_editor_style(syntax, cx);
        let highlights = sql_highlights(&text, &*style.highlight_styles);
        Self {
            text,
            colors: Some(colors),
            highlights,
        }
    }

    pub fn background(&self, default: Hsla) -> Hsla {
        self.colors.map_or(default, |colors| colors.background)
    }

    pub fn render(&self, surface: Div, cx: &App) -> Div {
        surface
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(px(UI_TEXT))
            .when_some(self.colors, |surface, colors| {
                surface.text_color(colors.foreground)
            })
            .child(StyledText::new(self.text.clone()).with_highlights(self.highlights.clone()))
    }
}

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
        compact_surface(alert)
            .width(px(376.))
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
                actions()
                    .child(
                        action_button("cancel-warning")
                            .label("Cancel")
                            .track_focus(&button_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        action_button("confirm-warning")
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
        compact_surface(alert)
            .centered()
            .entrance(DialogEntrance::None)
            .width(px(320.))
            .title("Save changes before closing?")
            .description(name.clone())
            .footer(
                actions()
                    .child(
                        action_button("close-keep-editing")
                            .label("Cancel")
                            .track_focus(&cancel)
                            .on_click(move |_, window, cx| {
                                let _ = cancel_send.try_send(SaveChoice::Cancel);
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        action_button("close-discard-draft")
                            .label("Don’t Save")
                            .on_click(move |_, window, cx| {
                                let _ = discard_send.try_send(SaveChoice::Discard);
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        action_button("close-save-draft")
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
        ReviewButton::Primary("Save"),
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
    plan: Option<Preview>,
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
        compact_surface(alert)
            .centered()
            .entrance(DialogEntrance::None)
            .width(px(470.))
            .title(title)
            .description(description.clone())
            .children(plan.as_ref().map(|plan| {
                div()
                    .id("review-plan")
                    .max_h(window.viewport_size().height * 0.45)
                    .overflow_y_scroll()
                    .child(
                        plan.render(
                            div()
                                .p(px(6.))
                                .rounded_md()
                                .bg(plan.background(cx.theme().muted)),
                            cx,
                        ),
                    )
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
                actions()
                    .child(
                        action_button("cancel-plan")
                            .label("Cancel")
                            .track_focus(&cancel)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        match action {
                            ReviewButton::Danger(label) => {
                                action_button("accept-plan").label(label).danger()
                            }
                            ReviewButton::Primary(label) => {
                                action_button("accept-plan").label(label).primary()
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

#[cfg(test)]
mod tests {
    use super::{MAX_HIGHLIGHT_BYTES, Preview, action_button, preview_width, sql_highlights};
    use gpui_kit::{HighlightStyle, Styled, base::input::HighlightStyleResolver, px, rgb};

    #[test]
    fn popup_actions_use_the_same_compact_size() {
        for label in ["Cancel", "Don’t Save", "Save", "Copy", "Done"] {
            let mut button = action_button(label).label(label);
            let size = &button.style().size;
            assert_eq!(size.width, Some(px(84.).into()));
            assert_eq!(size.height, Some(px(26.).into()));
        }
    }

    #[test]
    fn preview_width_grows_for_content_with_room_for_actions_and_a_cap() {
        assert_eq!(preview_width("id"), px(320.));
        assert_eq!(preview_width(&format!("id\n{}", "a".repeat(48))), px(420.));
        assert_eq!(preview_width(&"a".repeat(200)), px(540.));
    }

    struct TestTheme;

    impl HighlightStyleResolver for TestTheme {
        fn style(&self, name: &str) -> Option<HighlightStyle> {
            let color = match name.split('.').next()? {
                "keyword" => rgb(0xcc8844).into(),
                "string" => rgb(0x44aa66).into(),
                _ => return None,
            };
            Some(HighlightStyle {
                color: Some(color),
                ..HighlightStyle::default()
            })
        }
    }

    #[test]
    fn sql_preview_uses_token_colors_and_preserves_unicode_ranges() {
        let sql = "SELECT 'မြန်မာ' FROM customers;";
        let styles = sql_highlights(sql, &TestTheme);
        assert!(styles.iter().any(|(range, style)| {
            &sql[range.clone()] == "SELECT" && style.color == Some(rgb(0xcc8844).into())
        }));
        assert!(styles.iter().any(|(range, style)| {
            sql[range.clone()].contains("မြန်မာ") && style.color == Some(rgb(0x44aa66).into())
        }));
        let ddl = "CREATE TABLE products (id INTEGER);";
        assert!(
            sql_highlights(ddl, &TestTheme)
                .iter()
                .any(|(range, style)| {
                    &ddl[range.clone()] == "CREATE" && style.color == Some(rgb(0xcc8844).into())
                })
        );
    }

    #[test]
    fn very_large_sql_previews_skip_parsing_and_keep_the_original_text() {
        let sql = "SELECT 1;\n".repeat(MAX_HIGHLIGHT_BYTES / 10 + 1);
        assert!(sql_highlights(&sql, &TestTheme).is_empty());
        assert_eq!(Preview::text(sql.as_str()).text.as_ref(), sql);
    }
}
