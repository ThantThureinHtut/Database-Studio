use super::super::workspace_controls::EditorStyle;
use super::diagnostics;
use crate::desktop::theme::Appearance;
use gpui_kit::base::ElementExt;
use gpui_kit::component::input::{Editor, EditorState, GutterStyle, RopeExt};
use gpui_kit::{prelude::FluentBuilder, *};
use std::time::{Duration, Instant};

const IDLE_LIMIT: Duration = Duration::from_secs(8);
const GUTTER_TEXT_INSET: Pixels = px(5.);

struct Activity {
    position: Option<(usize, usize)>,
    since: Instant,
}

#[derive(IntoElement)]
pub(super) struct QueryEditor {
    editor: Entity<EditorState>,
    square_corners: bool,
    read_only: bool,
    style: EditorStyle,
    appearance: Appearance,
    syntax: Option<Appearance>,
}

pub(super) fn query_editor(
    editor: &Entity<EditorState>,
    square_corners: bool,
    read_only: bool,
    style: EditorStyle,
    appearance: Appearance,
    syntax: Option<Appearance>,
) -> QueryEditor {
    QueryEditor {
        editor: editor.clone(),
        square_corners,
        read_only,
        style,
        appearance,
        syntax,
    }
}

impl RenderOnce for QueryEditor {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let editor = self.editor;
        self.style.sync_layout(&editor, window, cx);
        let (colors, mut input_style) = self.appearance.sql_editor_style(self.syntax, cx);
        let styled_state = editor.clone();
        let highlight_line = self.style.highlight_line();
        let activity =
            window.use_keyed_state(("query-caret", editor.entity_id()), cx, |_, _| Activity {
                position: None,
                since: Instant::now(),
            });
        let hover = window.use_keyed_state(
            ("query-diagnostic-hover", editor.entity_id()),
            cx,
            |_, _| diagnostics::DiagnosticHover::default(),
        );
        let next = (editor.clone(), hover.clone());
        let previous = (editor.clone(), hover.clone());
        let pointer = (editor.clone(), hover.clone());
        let release = pointer.clone();
        let exit = hover.clone();
        let dismiss = hover.clone();
        let (displayed, popup) = hover.read(cx).popup(editor.read(cx), window, cx).unzip();
        div()
            .id(("query-editor", editor.entity_id()))
            .size_full()
            .on_action(move |_: &diagnostics::NextProblem, window, cx| {
                diagnostics::jump_to_problem(&next.0, &next.1, false, window, cx);
            })
            .on_action(move |_: &diagnostics::PreviousProblem, window, cx| {
                diagnostics::jump_to_problem(&previous.0, &previous.1, true, window, cx);
            })
            .on_mouse_move(move |event, window, cx| {
                let position = event.pressed_button.is_none().then_some(event.position);
                diagnostics::DiagnosticHover::pointer_at(
                    &pointer.1, &pointer.0, position, window, cx,
                );
            })
            .on_mouse_up(MouseButton::Left, move |event, window, cx| {
                let position = release
                    .0
                    .read(cx)
                    .selected_range()
                    .is_empty()
                    .then_some(event.position);
                diagnostics::DiagnosticHover::pointer_at(
                    &release.1, &release.0, position, window, cx,
                );
            })
            .on_hover(move |inside, window, cx| {
                if !inside {
                    diagnostics::DiagnosticHover::cancel(&exit, window, cx);
                }
            })
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .capture_key_down(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    diagnostics::DiagnosticHover::cancel(&dismiss, window, cx);
                }
            })
            .child(
                div()
                    .relative()
                    .size_full()
                    .on_prepaint(move |_, window, cx| {
                        let state = styled_state.read(cx);
                        let playing = !cx.reduce_motion()
                            && window.is_window_active()
                            && state.focus_handle(cx).is_focused(window);
                        let position = playing.then(|| (state.cursor(), state.text().len()));
                        let problem_on_active_line = state.diagnostics().is_some_and(|set| {
                            let active_line = state.cursor_position().line;
                            set.iter()
                                .any(|entry| entry.diagnostic.range.start.line == active_line)
                        });
                        let now = Instant::now();
                        let elapsed = activity.update(cx, |activity, _| {
                            if activity.position != position {
                                activity.position = position;
                                activity.since = now;
                            }
                            now.duration_since(activity.since)
                        });
                        let animate = playing && elapsed < IDLE_LIMIT;
                        if animate {
                            window.request_animation_frame();
                        }
                        if animate {
                            input_style.caret = input_style.caret.opacity(caret_opacity(elapsed));
                        }
                        if problem_on_active_line || !highlight_line {
                            input_style.editor_active_line = None;
                        }
                        styled_state.update(cx, |state, _| state.set_editor_style(input_style));
                    })
                    .child(
                        self.style
                            .apply(Editor::new(&editor), cx)
                            .bordered(false)
                            .readonly(self.read_only)
                            .text_align(TextAlign::Left)
                            .text_color(colors.foreground)
                            .bg(colors.background)
                            .gutter_style(
                                GutterStyle::default()
                                    .with_gap(px(16.))
                                    .with_line_number_color(colors.line_number)
                                    .with_active_line_number_color(colors.active_line_number)
                                    .with_line_number_font_size(self.style.font_size() - px(1.)),
                            )
                            .size_full()
                            .when(self.square_corners, |editor| editor.rounded(px(0.))),
                    )
                    .when(self.style.line_numbers(), |pane| {
                        pane.child(gutter_divider(editor.clone(), colors.gutter_divider))
                    })
                    .child(diagnostics::inline_messages(
                        editor.clone(),
                        self.style,
                        self.appearance,
                        displayed,
                    )),
            )
            .children(popup)
    }
}

fn gutter_divider(editor: Entity<EditorState>, color: Hsla) -> impl IntoElement {
    canvas(
        move |bounds, _, cx| {
            let editor = editor.read(cx);
            let row = editor.visible_row_range()?.start;
            let start = editor.text().line_start_offset(row);
            let text = editor.range_to_bounds(&(start..start))?;
            // The text position includes horizontal scroll, while the gutter stays fixed.
            let x = text.left() - editor.scroll_offset().x - GUTTER_TEXT_INSET;
            let input = editor.input_bounds();
            let top = bounds.top().max(input.top());
            let bottom = bounds.bottom();
            (x > bounds.left() && x < bounds.right() && top < bottom)
                .then(|| Bounds::new(point(x, top), size(px(1.), bottom - top)))
        },
        move |_, divider, window, _| {
            if let Some(divider) = divider {
                window.paint_quad(fill(divider, color));
            }
        },
    )
    .absolute()
    .inset_0()
}

fn caret_opacity(elapsed: Duration) -> f32 {
    let phase = elapsed.as_secs_f32() % 1.6;
    let progress = ((phase - 0.55) / 0.3).clamp(0., 1.) - ((phase - 1.15) / 0.3).clamp(0., 1.);
    1. - progress * progress * (3. - 2. * progress)
}

#[cfg(test)]
mod tests {
    use super::{Duration, caret_opacity};

    #[test]
    fn caret_holds_fades_out_and_fades_back_in() {
        let opacity = |millis| caret_opacity(Duration::from_millis(millis));
        assert_eq!(opacity(0), 1.);
        assert!(opacity(620) > opacity(760));
        assert_eq!(opacity(1000), 0.);
        assert!(opacity(1220) < opacity(1400));
        assert_eq!(opacity(1500), 1.);
    }
}
