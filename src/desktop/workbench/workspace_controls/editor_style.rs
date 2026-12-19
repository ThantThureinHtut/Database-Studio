use super::*;
use gpui_kit::base::ElementExt;
use gpui_kit::component::input::{Editor, EditorState, GutterStyle, Input, InputEvent, InputState};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum LetterSpacing {
    #[default]
    Default,
    Wide,
    ExtraWide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::desktop::workbench) struct EditorStyle {
    font_size: u8,
    letter_spacing: LetterSpacing,
    line_height: u8,
    line_numbers: bool,
    highlight_line: bool,
    wrap_lines: bool,
}

impl Default for EditorStyle {
    fn default() -> Self {
        Self {
            font_size: 13,
            letter_spacing: LetterSpacing::Default,
            line_height: 170,
            line_numbers: true,
            highlight_line: true,
            wrap_lines: true,
        }
    }
}

impl EditorStyle {
    const FONT_SIZE: std::ops::RangeInclusive<u8> = 10..=24;
    const LINE_HEIGHT: std::ops::RangeInclusive<u8> = 110..=220;

    pub(in crate::desktop::workbench) fn font_size(self) -> Pixels {
        px(f32::from(
            self.font_size
                .clamp(*Self::FONT_SIZE.start(), *Self::FONT_SIZE.end()),
        ))
    }

    pub(in crate::desktop::workbench) fn font_family(self, cx: &App) -> SharedString {
        match self.letter_spacing {
            LetterSpacing::Default => cx.theme().mono_font_family.clone(),
            LetterSpacing::Wide => "DataStudio Mono Wide".into(),
            LetterSpacing::ExtraWide => "DataStudio Mono Extra Wide".into(),
        }
    }

    fn row_height(self) -> Pixels {
        let ratio = self
            .line_height
            .clamp(*Self::LINE_HEIGHT.start(), *Self::LINE_HEIGHT.end());
        (self.font_size() * (f32::from(ratio) / 100.)).round()
    }

    pub(in crate::desktop::workbench) fn highlight_line(self) -> bool {
        self.highlight_line
    }

    pub(in crate::desktop::workbench) fn line_numbers(self) -> bool {
        self.line_numbers
    }

    // GPUI calibrates wrapping by shaping thousands of character pairs the
    // first time a font is wrapped. A blank editor needs no wrap map. For
    // short plain text, allow one em per byte plus room for the gutter and
    // margins. Let GPUI measure everything else, including tabs and Unicode.
    fn needs_wrap(self, text: &gpui_kit::component::Rope, width: Pixels) -> bool {
        if !self.wrap_lines || text.len() == 0 {
            return false;
        }
        if self.font_size() * (text.len() as f32 + 8.) > width {
            return true;
        }
        let (chunk, _) = text.chunk(0);
        chunk.len() != text.len() || !chunk.bytes().all(|b| matches!(b, b' '..=b'~' | b'\n'))
    }

    pub(in crate::desktop::workbench) fn sync_layout(
        self,
        editor: &Entity<EditorState>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let last = window.use_keyed_state(("editor-display", editor.entity_id()), cx, |_, _| None);
        let previous = *last.read(cx);
        let state = editor.read(cx);
        let wrap = self.needs_wrap(state.text(), state.input_bounds().size.width);
        let display = (self.line_numbers, wrap);
        if previous != Some(display) {
            last.update(cx, |last, _| *last = Some(display));
            editor.update(cx, |editor, cx| {
                if previous.is_none_or(|(line_numbers, _)| line_numbers != self.line_numbers) {
                    editor.set_line_number(self.line_numbers, window, cx);
                }
                if previous.is_none_or(|(_, wrap_lines)| wrap_lines != wrap) {
                    editor.set_soft_wrap(wrap, window, cx);
                }
            });
        }
    }

    pub(in crate::desktop::workbench) fn apply(self, editor: Editor, cx: &App) -> Editor {
        editor
            .font_family(self.font_family(cx))
            .text_size(self.font_size())
            .line_height(self.row_height())
    }
}

fn change_style(draft: &Entity<Preferences>, change: impl FnOnce(&mut EditorStyle), cx: &mut App) {
    draft.update(cx, |preferences, cx| {
        change(&mut preferences.editor);
        cx.notify();
    });
}

#[derive(Clone, Copy)]
enum Metric {
    FontSize,
    LineHeight,
}

impl Metric {
    fn label(self) -> &'static str {
        match self {
            Self::FontSize => "Font size",
            Self::LineHeight => "Line height",
        }
    }

    fn unit(self) -> &'static str {
        match self {
            Self::FontSize => "px",
            Self::LineHeight => "%",
        }
    }

    fn range(self) -> std::ops::RangeInclusive<u8> {
        match self {
            Self::FontSize => EditorStyle::FONT_SIZE,
            Self::LineHeight => EditorStyle::LINE_HEIGHT,
        }
    }

    fn step(self) -> u8 {
        match self {
            Self::FontSize => 1,
            Self::LineHeight => 10,
        }
    }

    fn field(self, style: &mut EditorStyle) -> &mut u8 {
        match self {
            Self::FontSize => &mut style.font_size,
            Self::LineHeight => &mut style.line_height,
        }
    }

    fn value(self, mut style: EditorStyle) -> u8 {
        let range = self.range();
        (*self.field(&mut style)).clamp(*range.start(), *range.end())
    }

    fn parse(self, text: &str) -> Option<u8> {
        let text = text.trim().trim_end_matches(self.unit()).trim();
        let value = text.parse::<u8>().ok()?;
        self.range().contains(&value).then_some(value)
    }
}

struct EditorField {
    metric: Metric,
    input: Entity<InputState>,
    _subscription: Subscription,
}

pub(super) struct EditorFields([EditorField; 2]);

impl EditorFields {
    pub(super) fn set_style(&self, style: EditorStyle, window: &mut Window, cx: &mut App) {
        for field in &self.0 {
            let text = field.metric.value(style).to_string();
            field
                .input
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }

    pub(super) fn valid(&self, cx: &App) -> bool {
        self.0
            .iter()
            .all(|field| field.metric.parse(&field.input.read(cx).value()).is_some())
    }

    pub(super) fn new<T: 'static>(
        draft: &Entity<Preferences>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let style = draft.read(cx).editor;
        Self([Metric::FontSize, Metric::LineHeight].map(|metric| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .validate(|text, _| text.len() <= 8)
                    .default_value(metric.value(style).to_string())
            });
            let draft = draft.clone();
            let subscription = cx.subscribe(&input, move |_, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(value) = metric.parse(&input.read(cx).value()) {
                        change_style(&draft, |style| *metric.field(style) = value, cx);
                    }
                    cx.notify();
                }
            });
            EditorField {
                metric,
                input,
                _subscription: subscription,
            }
        }))
    }
}

fn numeric_row(
    draft: &Entity<Preferences>,
    field: &EditorField,
    style: EditorStyle,
    cx: &App,
) -> Div {
    let metric = field.metric;
    let value = metric.value(style);
    let range = metric.range();
    let error = metric.parse(&field.input.read(cx).value()).is_none();
    let [minus, plus] = [
        (
            IconName::Minus,
            "Decrease",
            value.saturating_sub(metric.step()).max(*range.start()),
        ),
        (
            IconName::Plus,
            "Increase",
            value.saturating_add(metric.step()).min(*range.end()),
        ),
    ]
    .map(|(icon, action, next)| {
        let draft = draft.clone();
        let input = field.input.clone();
        let name = format!("{action} {}", metric.label().to_lowercase());
        icon_button(SharedString::from(name.clone()), icon, name)
            .disabled(!error && value == next)
            .on_click(move |_, window, cx| {
                change_style(&draft, |style| *metric.field(style) = next, cx);
                input.update(cx, |input, cx| {
                    input.set_value(next.to_string(), window, cx)
                });
            })
    });
    pane()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(Label::new(metric.label()).flex_1())
                .child(minus)
                .child(
                    Input::new(&field.input)
                        .aria_label(metric.label())
                        .small()
                        .h(px(26.))
                        .w(px(88.))
                        .suffix(Label::new(metric.unit()).text_color(cx.theme().muted_foreground)),
                )
                .child(plus),
        )
        .when(error, |row| {
            row.child(
                Label::new(format!(
                    "Enter {}–{} {}.",
                    range.start(),
                    range.end(),
                    metric.unit()
                ))
                .text_color(cx.theme().danger),
            )
        })
}

fn editor_checkbox(
    label: &'static str,
    draft: &Entity<Preferences>,
    checked: bool,
    field: fn(&mut EditorStyle) -> &mut bool,
) -> Checkbox {
    let draft = draft.clone();
    Checkbox::new(label)
        .label(label)
        .checked(checked)
        .on_change(move |value: &bool, _, cx| {
            change_style(&draft, |style| *field(style) = *value, cx);
        })
}

pub(super) fn editor_settings(
    draft: &Entity<Preferences>,
    preferences: Preferences,
    fields: &EditorFields,
    preview: &Entity<EditorState>,
    cx: &App,
) -> Div {
    let style = preferences.editor;
    pane()
        .gap_3()
        .child(
            settings::section("Typography", cx)
                .children(
                    fields
                        .0
                        .iter()
                        .map(|field| numeric_row(draft, field, style, cx)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_1()
                        .child(Label::new("Letter spacing").flex_1())
                        .children(
                            [
                                (LetterSpacing::Default, "Default"),
                                (LetterSpacing::Wide, "Wide"),
                                (LetterSpacing::ExtraWide, "Extra wide"),
                            ]
                            .map(|(spacing, label)| {
                                let draft = draft.clone();
                                Button::new(("editor-spacing", spacing as usize))
                                    .small()
                                    .ghost()
                                    .label(label)
                                    .selected(style.letter_spacing == spacing)
                                    .toggled(style.letter_spacing == spacing)
                                    .h(px(26.))
                                    .on_click(move |_, _, cx| {
                                        change_style(
                                            &draft,
                                            |style| style.letter_spacing = spacing,
                                            cx,
                                        )
                                    })
                            }),
                        ),
                ),
        )
        .child(
            settings::section("Display", cx).child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(20.))
                    .gap_y_2()
                    .child(editor_checkbox(
                        "Line numbers",
                        draft,
                        style.line_numbers,
                        |style| &mut style.line_numbers,
                    ))
                    .child(editor_checkbox(
                        "Highlight active line",
                        draft,
                        style.highlight_line,
                        |style| &mut style.highlight_line,
                    ))
                    .child(editor_checkbox(
                        "Wrap long lines",
                        draft,
                        style.wrap_lines,
                        |style| &mut style.wrap_lines,
                    )),
            ),
        )
        .child(
            settings::section("Editor preview", cx).child(editor_preview(
                preferences,
                preview,
                px(158.),
                cx,
            )),
        )
}

pub(super) fn editor_preview(
    preferences: Preferences,
    preview: &Entity<EditorState>,
    height: Pixels,
    cx: &App,
) -> Div {
    let style = preferences.editor;
    let (colors, mut input_style) = preferences
        .appearance
        .sql_editor_style(preferences.sql_theme, cx);
    if !style.highlight_line {
        input_style.editor_active_line = None;
    }
    let preview_state = preview.clone();
    div()
        .relative()
        .w_full()
        .h(height)
        .overflow_hidden()
        .on_prepaint(move |_, window, cx| {
            style.sync_layout(&preview_state, window, cx);
            preview_state.update(cx, |state, _| state.set_editor_style(input_style));
        })
        .child(
            style
                .apply(Editor::new(preview), cx)
                .text_color(colors.foreground)
                .bg(colors.background)
                .gutter_style(
                    GutterStyle::default()
                        .with_line_number_color(colors.line_number)
                        .with_active_line_number_color(colors.active_line_number),
                )
                .readonly(true)
                .tab_index(-1)
                .aria_label("SQL editor preview")
                .h(height)
                .w_full(),
        )
}

#[cfg(test)]
mod tests {
    use super::{EditorStyle, LetterSpacing, Metric};
    use gpui_kit::px;

    #[test]
    fn wrapping_skips_blank_and_fitting_text_and_respects_the_preference() {
        use gpui_kit::component::Rope;
        let style = EditorStyle::default();
        assert!(!style.needs_wrap(&Rope::new(), px(0.)));
        let text = Rope::from("SELECT 42");
        assert!(!style.needs_wrap(&text, px(640.)));
        assert!(style.needs_wrap(&text, px(100.)));
        assert!(style.needs_wrap(&Rope::from("SELECT\t1"), px(640.)));
        assert!(style.needs_wrap(&Rope::from("မြန်မာ"), px(640.)));
        let off = EditorStyle {
            wrap_lines: false,
            ..style
        };
        assert!(!off.needs_wrap(&text, px(50.)));
    }

    #[test]
    fn direct_numeric_entries_accept_units_and_validate_limits() {
        assert_eq!(Metric::FontSize.parse(" 18 px "), Some(18));
        assert_eq!(Metric::FontSize.parse("100"), None);
        assert_eq!(Metric::LineHeight.parse("145%"), Some(145));
        assert_eq!(Metric::LineHeight.parse(""), None);
    }

    #[test]
    fn editor_preferences_round_trip_and_bound_layout_measurements() {
        let defaults: EditorStyle = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(defaults, EditorStyle::default());
        assert_eq!(defaults.row_height(), px(22.));

        let style = EditorStyle {
            font_size: 255,
            letter_spacing: LetterSpacing::Wide,
            line_height: 0,
            ..EditorStyle::default()
        };
        let restored: EditorStyle =
            serde_json::from_value(serde_json::to_value(style).unwrap()).unwrap();
        assert_eq!(restored, style);
        assert_eq!(style.font_size(), px(24.));
        assert_eq!(style.row_height(), px(26.));
    }
}
