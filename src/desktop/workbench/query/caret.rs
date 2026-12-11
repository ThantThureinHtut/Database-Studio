use gpui_kit::base::input::{DiagnosticColors, InputEditorStyle};
use gpui_kit::component::{
    ActiveTheme,
    input::{Editor, EditorState},
};
use gpui_kit::{prelude::FluentBuilder, *};
use std::time::{Duration, Instant};

const IDLE_LIMIT: Duration = Duration::from_secs(8);

struct Activity {
    position: Option<(usize, usize)>,
    since: Instant,
}

#[derive(IntoElement)]
pub(super) struct QueryEditor {
    editor: Entity<EditorState>,
    square_corners: bool,
    read_only: bool,
}

pub(super) fn query_editor(
    editor: &Entity<EditorState>,
    square_corners: bool,
    read_only: bool,
) -> QueryEditor {
    QueryEditor {
        editor: editor.clone(),
        square_corners,
        read_only,
    }
}

impl RenderOnce for QueryEditor {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let editor = self.editor;
        let activity =
            window.use_keyed_state(("query-caret", editor.entity_id()), cx, |_, _| Activity {
                position: None,
                since: Instant::now(),
            });
        div()
            .size_full()
            .child(
                Editor::new(&editor)
                    .readonly(self.read_only)
                    .size_full()
                    .when(self.square_corners, |editor| editor.rounded(px(0.))),
            )
            .on_children_prepainted(move |_, window, cx| {
                let state = editor.read(cx);
                let playing = !cx.reduce_motion()
                    && window.is_window_active()
                    && state.focus_handle(cx).is_focused(window);
                let position = playing.then(|| (state.cursor(), state.text().len()));
                let now = Instant::now();
                let elapsed = activity.update(cx, |activity, _| {
                    if activity.position != position {
                        activity.position = position;
                        activity.since = now;
                    }
                    now.duration_since(activity.since)
                });
                if !playing || elapsed >= IDLE_LIMIT {
                    return;
                }
                window.request_animation_frame();
                let theme = cx.theme();
                let highlight = &theme.highlight_theme;
                let style = InputEditorStyle {
                    foreground: theme.foreground,
                    muted_foreground: theme.muted_foreground,
                    background: highlight
                        .style
                        .editor_background
                        .unwrap_or(theme.background),
                    border: theme.border,
                    selection: theme.selection,
                    caret: theme.caret.opacity(caret_opacity(elapsed)),
                    diagnostics: DiagnosticColors {
                        error: highlight.style.status.error(cx),
                        warning: highlight.style.status.warning(cx),
                        info: highlight.style.status.info(cx),
                        hint: highlight.style.status.hint(cx),
                    },
                    highlight_styles: highlight.clone(),
                    editor_invisible: highlight.style.editor_invisible,
                    editor_active_line: highlight.style.editor_active_line,
                    editor_gutter_background: highlight.style.editor_gutter_background,
                    fold_icon_renderer: None,
                };
                // The component has already laid out the editor. Its paint pass reads the
                // refreshed caret color while keeping GPUI's own selection and caret geometry.
                editor.update(cx, |state, _| state.set_editor_style(style));
            })
    }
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
