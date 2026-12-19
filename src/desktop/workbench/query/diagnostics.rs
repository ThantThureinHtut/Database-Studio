use super::{Engine, MAX_SYNTAX_BYTES, statement};
use crate::desktop::chrome::HOVER_HINT_DELAY;
use gpui_kit::base::input::{
    Diagnostic, DiagnosticEntry, DiagnosticSet, DiagnosticSeverity, EditorState, InputHitArea,
    LineDecoration, LineDecorationProvider, Rope, RopeExt,
};
use gpui_kit::*;
use gpui_kit::{
    assets::IconName,
    component::{ActiveTheme, Icon},
};
use std::{collections::BTreeMap, ops::Range, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Severity {
    Warning,
    Error,
}

pub(super) struct Problem {
    pub severity: Severity,
    pub diagnostic: Diagnostic,
}

actions!(datastudio_query, [NextProblem, PreviousProblem]);

pub(super) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("f8", NextProblem, Some("DataStudioQuery")),
        KeyBinding::new("shift-f8", PreviousProblem, Some("DataStudioQuery")),
    ]);
}

// Codes keep the detailed explanation independent of the short inline wording.
const WILDCARD: &str = "sql.wildcard";
const INCOMPLETE: &str = "sql.incomplete";
const TRAILING: &str = "sql.trailing-token";
const UNEXPECTED: &str = "sql.unexpected-token";
const SYNTAX: &str = "sql.syntax";
const JSON_SYNTAX: &str = "json.syntax";

fn guidance(diagnostic: &Diagnostic) -> Option<&'static str> {
    match diagnostic.code.as_deref()? {
        WILDCARD => Some("Name the columns you need to fetch less data."),
        INCOMPLETE => Some("Check for a missing value, keyword or closing bracket."),
        TRAILING => Some("Remove the extra text after the semicolon or finish the next statement."),
        UNEXPECTED => Some("Check the spelling and the SQL just before this word."),
        SYNTAX => Some("Check the nearby keywords, commas and matching quotes."),
        JSON_SYNTAX => Some("Check double quotes, commas and matching braces."),
        _ => None,
    }
}

fn location(diagnostic: &Diagnostic) -> String {
    let start = diagnostic.range.start;
    format!("Line {}  ·  Col {}", start.line + 1, start.character + 1)
}

fn problem_card(entry: &DiagnosticEntry, window: &Window, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let accent = ink(entry.severity, cx);
    let (icon, title) = match entry.severity {
        DiagnosticSeverity::Error => (IconName::CircleX, "Syntax error"),
        DiagnosticSeverity::Warning => (IconName::TriangleAlert, "Query warning"),
        _ => (IconName::Info, "Information"),
    };
    let position = location(entry);
    let hint = guidance(entry);
    let description = format!(
        "{title}, {position}. {} {}",
        entry.message,
        hint.unwrap_or_default()
    );
    let width = (window.viewport_size().width - px(16.)).clamp(px(0.), px(336.));
    div()
        .id("query-problem-details")
        .role(Role::Tooltip)
        .aria_label(description)
        .flex()
        .flex_col()
        .w(width)
        .rounded(px(8.))
        .overflow_hidden()
        .border_1()
        .border_color(theme.border.blend(accent.alpha(0.20)))
        .bg(theme.popover)
        .shadow_md()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(theme.popover_foreground)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .px(px(12.))
                .h(px(32.))
                .bg(accent.alpha(0.055))
                .border_b_1()
                .border_color(theme.border)
                .child(Icon::new(icon).size(px(15.)).text_color(accent))
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(accent)
                        .child(title),
                )
                .child(div().text_color(theme.muted_foreground).child(position)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .px(px(12.))
                .py(px(9.))
                .gap(px(3.))
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .child(entry.message.clone()),
                )
                .children(hint.map(|text| div().text_color(theme.muted_foreground).child(text))),
        )
}

#[derive(Default)]
pub(super) struct DiagnosticHover {
    target: Option<DiagnosticEntry>,
    pending: Option<Task<()>>,
    shown: Option<(DiagnosticEntry, Rope)>,
}

impl DiagnosticHover {
    fn set_target(&mut self, target: Option<DiagnosticEntry>) -> bool {
        if self.target == target {
            return false;
        }
        self.pending = None;
        self.target = target;
        self.shown = None;
        true
    }

    pub(super) fn cancel(hover: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let was_visible = hover.update(cx, |hover, _| {
            let was_visible = hover.shown.take().is_some();
            hover.set_target(None);
            was_visible
        });
        if was_visible {
            window.refresh();
        }
    }

    pub(super) fn popup(
        &self,
        editor: &EditorState,
        window: &Window,
        cx: &App,
    ) -> Option<(DiagnosticEntry, impl IntoElement)> {
        let (entry, text) = self.shown.as_ref()?;
        if !window.is_window_active() || editor.text() != text {
            return None;
        }
        // Anchor to the start even when a long diagnostic ends outside the viewport.
        let start = entry.range.start;
        let bounds = editor.range_to_bounds(&(start..start))?;
        let card = deferred(
            anchored()
                .anchor(Anchor::BottomLeft)
                .attach(bounds, Anchor::TopLeft)
                .offset(point(px(-12.), px(-7.)))
                .snap_to_window_with_margin(px(8.))
                .child(problem_card(entry, window, cx)),
        )
        .with_priority(gpui_kit::base::POPUP_PRIORITY);
        Some((entry.clone(), card))
    }

    pub(super) fn pointer_at(
        hover: &Entity<Self>,
        editor: &Entity<EditorState>,
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let target = position.and_then(|point| under_pointer(editor.read(cx), point).cloned());
        // The editor proposes its built-in popup first. The query editor uses
        // the same diagnostic entry in its own neutral popup after the delay.
        editor.update(cx, |editor, cx| editor.clear_diagnostic_popover(cx));
        let changed = hover.update(cx, |hover, _| hover.set_target(target.clone()));
        if changed {
            window.refresh();
        }
        let Some(target) = target.filter(|_| changed) else {
            return;
        };
        let weak_hover = hover.downgrade();
        let weak_editor = editor.downgrade();
        let text = editor.read(cx).text().clone();
        let task = window.spawn(cx, async move |cx| {
            cx.background_executor().timer(HOVER_HINT_DELAY).await;
            let _ = cx.update(|window, cx| {
                let (Some(hover), Some(editor)) = (weak_hover.upgrade(), weak_editor.upgrade())
                else {
                    return;
                };
                let state = editor.read(cx);
                let still_hovering = window.is_window_active()
                    && state.text() == &text
                    && under_pointer(state, window.mouse_position()) == Some(&target);
                hover.update(cx, |hover, _| {
                    hover.pending = None;
                    if still_hovering {
                        hover.shown = Some((target, text));
                    } else {
                        hover.target = None;
                    }
                });
                if still_hovering {
                    window.refresh();
                }
            });
        });
        hover.update(cx, |hover, _| hover.pending = Some(task));
    }
}

fn under_pointer(editor: &EditorState, point: Point<Pixels>) -> Option<&DiagnosticEntry> {
    let hit = editor.hit_test(point)?;
    let InputHitArea::Text { offset, .. } = hit.area else {
        return None;
    };
    let set = editor.diagnostics()?;
    if hit.spacer {
        return None;
    }
    // A caret hit rounds to the nearest character boundary. The right half of a
    // one-character underline can therefore return the offset *after* the mark.
    set.range(offset.saturating_sub(1)..offset + 1)
        .find(|entry| {
            if let Some(bounds) = editor.range_to_bounds(&entry.range)
                && let Some(start) = editor.range_to_bounds(&(entry.range.start..entry.range.start))
                && bounds.size.height == start.size.height
            {
                return bounds.contains(&point);
            }
            // A wrapped or multiline range can't be tested with one rectangle.
            entry.range.contains(&offset)
        })
}

pub(super) fn jump_to_problem(
    editor: &Entity<EditorState>,
    hover: &Entity<DiagnosticHover>,
    backward: bool,
    window: &mut Window,
    cx: &mut App,
) {
    DiagnosticHover::cancel(hover, window, cx);
    let shown = editor.update(cx, |editor, cx| {
        let entry = next_problem(editor.diagnostics()?, editor.cursor(), backward)?.clone();
        editor.set_cursor_position(entry.diagnostic.range.start, window, cx);
        Some((entry, editor.text().clone()))
    });
    hover.update(cx, |hover, _| hover.shown = shown);
    window.refresh();
}

fn next_problem(set: &DiagnosticSet, offset: usize, backward: bool) -> Option<&DiagnosticEntry> {
    if backward {
        set.iter()
            .take_while(|entry| entry.range.start < offset)
            .last()
            .or_else(|| set.iter().last())
    } else {
        set.iter()
            .find(|entry| entry.range.start > offset)
            .or_else(|| set.iter().next())
    }
}

fn ink(severity: DiagnosticSeverity, cx: &App) -> Hsla {
    match severity {
        DiagnosticSeverity::Error => cx.theme().danger,
        DiagnosticSeverity::Warning => cx.theme().warning,
        _ => cx.theme().primary,
    }
}

fn problems_by_line(set: &DiagnosticSet, rows: Range<usize>) -> BTreeMap<usize, &DiagnosticEntry> {
    let mut lines = BTreeMap::new();
    for entry in set
        .iter()
        .take_while(|entry| (entry.diagnostic.range.start.line as usize) < rows.end)
    {
        let row = entry.diagnostic.range.start.line as usize;
        if row < rows.start {
            continue;
        }
        let primary = lines.entry(row).or_insert(entry);
        if primary.severity != DiagnosticSeverity::Error
            && entry.severity == DiagnosticSeverity::Error
        {
            *primary = entry;
        }
    }
    lines
}

struct ProblemLines(WeakEntity<EditorState>);

impl LineDecorationProvider for ProblemLines {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        self.0
            .upgrade()
            .and_then(|editor| editor.read(cx).diagnostics())
            .map(|set| {
                problems_by_line(set, rows)
                    .into_iter()
                    .map(|(row, entry)| {
                        LineDecoration::new(row)
                            .with_background(ink(entry.severity, cx).opacity(0.12))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

pub(super) fn decorate_editor(editor: &mut EditorState, cx: &mut Context<EditorState>) {
    editor.create_line_decorations_collection(Rc::new(ProblemLines(cx.entity().downgrade())), cx);
}

pub(super) fn inline_messages(
    editor: Entity<EditorState>,
    style: super::super::workspace_controls::EditorStyle,
    appearance: crate::desktop::theme::Appearance,
    displayed: Option<DiagnosticEntry>,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let editor = editor.read(cx);
            let (Some(set), Some(rows)) = (editor.diagnostics(), editor.visible_row_range()) else {
                return Vec::new();
            };
            let problems = problems_by_line(set, rows);
            if problems.is_empty() {
                return Vec::new();
            }
            let font_size = style.font_size();
            let font = font(style.font_family(cx));
            let (_, editor_style) = appearance.editor_style(cx);
            problems
                .into_iter()
                .filter_map(|(row, entry)| {
                    if displayed.as_ref() == Some(entry) {
                        return None;
                    }
                    let text = editor.text();
                    let end = text.line_start_offset(row) + text.slice_line(row).len();
                    let line_end = editor.range_to_bounds(&(end..end))?;
                    let origin = line_end.origin + point(px(20.), px(0.));
                    if origin.x < bounds.left() || origin.x + px(50.) > bounds.right() {
                        return None;
                    }
                    let message = entry.message.clone();
                    let run = TextRun {
                        len: message.len(),
                        font: font.clone(),
                        color: if entry.severity == DiagnosticSeverity::Error {
                            editor_style.diagnostics.error
                        } else {
                            editor_style.diagnostics.warning
                        },
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line = window
                        .text_system()
                        .shape_line(message, font_size, &[run], None);
                    Some((line, origin, line_end.size.height))
                })
                .collect()
        },
        |bounds, messages, window, cx| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for (line, origin, height) in messages {
                    let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

pub(super) fn selected_error(set: &DiagnosticSet, selection: Range<usize>) -> Option<u32> {
    if selection.is_empty() {
        return None;
    }
    set.iter()
        .take_while(|entry| entry.range.start < selection.end)
        .find(|entry| {
            entry.severity == DiagnosticSeverity::Error
                && (entry.range.end > selection.start
                    || entry.range.is_empty() && selection.contains(&entry.range.start))
        })
        .map(|entry| entry.diagnostic.range.start.line + 1)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum RunSyntaxError {
    Line(u32),
    Unavailable,
}

impl RunSyntaxError {
    pub(super) fn message(self) -> SharedString {
        match self {
            Self::Line(line) => {
                format!("Fix the SQL syntax error on line {line} before running.").into()
            }
            Self::Unavailable => {
                "Could not check the selected SQL. Try a smaller selection.".into()
            }
        }
    }
}

pub(super) fn check_before_run(
    engine: Engine,
    text: &Rope,
    selection: Range<usize>,
    diagnostics: Option<&DiagnosticSet>,
) -> Result<(), RunSyntaxError> {
    if let Some(line) = diagnostics.and_then(|set| selected_error(set, selection.clone())) {
        return Err(RunSyntaxError::Line(line));
    }
    let first_line = text.offset_to_position(selection.start).line + 1;
    let selected = Rope::from(text.slice(selection).to_string().as_str());
    let problems = analyze(engine, &selected).ok_or(RunSyntaxError::Unavailable)?;
    match problems
        .iter()
        .find(|problem| problem.severity == Severity::Error)
    {
        Some(problem) => Err(RunSyntaxError::Line(
            first_line + problem.diagnostic.range.start.line,
        )),
        None => Ok(()),
    }
}

pub(super) fn check(engine: Engine, text: &Rope) -> Vec<Problem> {
    if engine == Engine::Redis || text.len() > MAX_SYNTAX_BYTES || text == engine.editor().2 {
        return Vec::new();
    }
    analyze(engine, text).unwrap_or_default()
}

// Diagnostics only walk the syntax tree. Building an editor highlighter here
// would compile the complete set of color rules on every check and Run.
fn parse(parser: &mut tree_sitter::Parser, source: &str) -> Option<tree_sitter::Tree> {
    let start = std::time::Instant::now();
    let mut budget = |_: &tree_sitter::ParseState| {
        if start.elapsed() >= std::time::Duration::from_millis(20) {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    };
    let bytes = source.as_bytes();
    parser.parse_with_options(
        &mut |offset, _| bytes.get(offset..).unwrap_or_default(),
        None,
        Some(tree_sitter::ParseOptions::new().progress_callback(&mut budget)),
    )
}

fn analyze(engine: Engine, text: &Rope) -> Option<Vec<Problem>> {
    if text.len() == 0 {
        return None;
    }
    let mut parser = super::highlighting::parser(engine.editor().1)?;
    let source = text.to_string();
    let mut tree = parse(&mut parser, &source)?;
    if matches!(engine, Engine::SqlServer | Engine::Postgres | Engine::Mysql)
        && tree.root_node().has_error()
        && let Some(masked) = statement::mask_supported_dialect(engine, &source)
    {
        tree = parse(&mut parser, &masked)?;
    }

    let mut problems = Vec::new();
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        let issue = if node.is_error() || node.is_missing() {
            Some((
                Severity::Error,
                DiagnosticSeverity::Error,
                "Check SQL syntax here.",
            ))
        } else if node.kind() == "all_fields"
            && node
                .parent()
                .and_then(|term| term.parent())
                .is_some_and(|parent| parent.kind() == "select_expression")
        {
            Some((
                Severity::Warning,
                DiagnosticSeverity::Warning,
                "The wildcard selects every column.",
            ))
        } else {
            None
        };
        if let Some((severity, kind, message)) = issue {
            let mut range = node.byte_range();
            if range.is_empty() {
                // Missing tokens have no width. Mark the nearest character on the line.
                if let Some(next) = source.get(range.end..).and_then(|tail| tail.chars().next())
                    && !next.is_whitespace()
                {
                    range.end += next.len_utf8();
                } else if let Some(prev) = source
                    .get(..range.start)
                    .and_then(|head| head.chars().next_back())
                    && !matches!(prev, '\r' | '\n')
                {
                    range.start -= prev.len_utf8();
                }
            }
            let token = source.get(range.clone()).unwrap_or_default();
            let (message, code): (SharedString, _) = if engine == Engine::Mongo {
                ("Invalid JSON syntax.".into(), JSON_SYNTAX)
            } else if node.is_missing() {
                ("SQL syntax is incomplete here.".into(), INCOMPLETE)
            } else if severity == Severity::Error
                && !token.is_empty()
                && token.len() <= 24
                && token
                    .chars()
                    .all(|character| character.is_alphanumeric() || character == '_')
            {
                let code = if source[..range.start].trim_end().ends_with(';') {
                    TRAILING
                } else {
                    UNEXPECTED
                };
                (format!("Unexpected token “{token}”.").into(), code)
            } else if severity == Severity::Warning {
                (message.into(), WILDCARD)
            } else {
                (message.into(), SYNTAX)
            };
            problems.push(Problem {
                severity,
                diagnostic: Diagnostic::new(
                    text.offset_to_position(range.start)..text.offset_to_position(range.end),
                    message,
                )
                .with_severity(kind)
                .with_code(code),
            });
        } else if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                problems.sort_by_key(|problem| problem.diagnostic.range.start);
                return Some(problems);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DiagnosticHover, DiagnosticSet, DiagnosticSeverity, Engine, Rope, RopeExt, RunSyntaxError,
        Severity, check, check_before_run, guidance, location, next_problem, problems_by_line,
        selected_error,
    };

    fn syntax_error(engine: Engine, text: &Rope) -> bool {
        check(engine, text)
            .iter()
            .any(|problem| problem.severity == Severity::Error)
    }

    #[test]
    fn parser_only_checks_fail_closed_on_empty_input_and_keep_unicode_offsets() {
        assert_eq!(
            check_before_run(Engine::SqlServer, &Rope::new(), 0..0, None),
            Err(RunSyntaxError::Unavailable)
        );
        let prefix = "SELECT 'မြန်မာ'; ";
        let text = Rope::from(format!("{prefix}dd").as_str());
        let problems = check(Engine::SqlServer, &text);
        assert_eq!(problems.len(), 1);
        assert_eq!(
            problems[0].diagnostic.range.start,
            text.offset_to_position(prefix.len())
        );
        assert_eq!(
            check_before_run(Engine::SqlServer, &text, 0..text.len(), None),
            Err(RunSyntaxError::Line(1))
        );
    }

    #[test]
    fn sql_server_marks_trailing_text_and_preserves_the_valid_top_query() {
        let prefix = "SELECT TOP (25) id, name, email\nFROM customers; ";
        let text = Rope::from(format!("{prefix}dd").as_str());
        let problems = check(Engine::SqlServer, &text);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].severity, Severity::Error);
        assert_eq!(
            problems[0].diagnostic.message.as_str(),
            "Unexpected token “dd”."
        );
        assert_eq!(
            problems[0].diagnostic.range,
            text.offset_to_position(prefix.len())..text.offset_to_position(text.len())
        );
    }

    #[test]
    fn hover_explains_the_trailing_token_at_its_one_based_location() {
        let text = Rope::from("SELECT TOP (25) id, name, email\nFROM customers; s");
        let problems = check(Engine::SqlServer, &text);
        let diagnostic = &problems[0].diagnostic;
        assert_eq!(location(diagnostic), "Line 2  ·  Col 17");
        assert_eq!(diagnostic.message.as_str(), "Unexpected token “s”.");
        assert!(guidance(diagnostic).unwrap().contains("semicolon"));
    }

    #[test]
    fn wildcard_warning_offers_column_guidance_without_blocking_run() {
        let text = Rope::from("SELECT * FROM customers;");
        let problems = check(Engine::Postgres, &text);
        let diagnostic = &problems[0].diagnostic;
        assert_eq!(location(diagnostic), "Line 1  ·  Col 8");
        assert!(guidance(diagnostic).unwrap().contains("columns"));
        assert_eq!(
            check_before_run(Engine::Postgres, &text, 0..text.len(), None),
            Ok(())
        );
    }

    #[test]
    fn wildcard_projection_is_a_warning_and_count_star_is_valid() {
        let text = Rope::from("SELECT * FROM customers;");
        let problems = check(Engine::Postgres, &text);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].severity, Severity::Warning);
        assert_eq!(
            problems[0].diagnostic.range,
            text.offset_to_position(7)..text.offset_to_position(8)
        );
        assert!(
            check(
                Engine::Postgres,
                &Rope::from("SELECT COUNT(*) FROM customers;")
            )
            .is_empty()
        );
    }

    #[test]
    fn sql_server_keeps_a_wildcard_warning_and_a_later_error() {
        let text = Rope::from("SELECT * FROM customers; dd");
        let problems = check(Engine::SqlServer, &text);
        assert_eq!(
            problems
                .iter()
                .map(|problem| problem.severity)
                .collect::<Vec<_>>(),
            vec![Severity::Warning, Severity::Error]
        );
    }

    #[test]
    fn inline_messages_use_the_first_problem_of_the_highest_severity_on_each_visible_line() {
        let text = Rope::from("SELECT * FROM customers; dd\nSELECT * FROM customers;");
        let mut set = DiagnosticSet::new(&text);
        set.extend(
            check(Engine::SqlServer, &text)
                .into_iter()
                .map(|problem| problem.diagnostic),
        );
        assert_eq!(
            problems_by_line(&set, 0..1)[&0].severity,
            DiagnosticSeverity::Error
        );
        assert_eq!(
            problems_by_line(&set, 1..2)[&1].severity,
            DiagnosticSeverity::Warning
        );
        assert_eq!(set.len(), 3);
    }

    #[test]
    fn hover_keeps_one_target_until_the_pointer_moves_to_another_problem() {
        let text = Rope::from("SELECT * FROM customers; dd");
        let mut set = DiagnosticSet::new(&text);
        set.extend(
            check(Engine::SqlServer, &text)
                .into_iter()
                .map(|problem| problem.diagnostic),
        );
        let first = set.iter().next().cloned();
        let second = set.iter().last().cloned();
        let mut hover = DiagnosticHover::default();
        assert!(!hover.set_target(None));
        assert!(hover.set_target(first.clone()));
        assert!(!hover.set_target(first));
        assert!(hover.set_target(second));
        assert!(hover.set_target(None));
        assert!(!hover.set_target(None));
    }

    #[test]
    fn problem_navigation_wraps_and_keeps_both_problems_on_one_line() {
        let text = Rope::from("SELECT * FROM customers; dd");
        let mut set = DiagnosticSet::new(&text);
        assert!(next_problem(&set, 0, false).is_none());
        set.extend(
            check(Engine::SqlServer, &text)
                .into_iter()
                .map(|problem| problem.diagnostic),
        );
        let first = next_problem(&set, 0, false).unwrap();
        let last = next_problem(&set, first.range.start, false).unwrap();
        assert_eq!(first.severity, DiagnosticSeverity::Warning);
        assert_eq!(last.severity, DiagnosticSeverity::Error);
        assert_eq!(next_problem(&set, last.range.start, false), Some(first));
        assert_eq!(next_problem(&set, first.range.start, true), Some(last));
    }

    #[test]
    fn run_checks_the_current_selection_before_debounced_diagnostics_arrive() {
        let text = Rope::from("-- Demo\nSELECT * FROM customers; dd");
        let start = text.line_start_offset(1);
        let end = text.len();
        assert_eq!(
            check_before_run(Engine::SqlServer, &text, start..end, None),
            Err(RunSyntaxError::Line(2))
        );
        assert_eq!(
            check_before_run(Engine::SqlServer, &text, start..end - 3, None),
            Ok(())
        );
    }

    #[test]
    fn joined_writes_can_run_without_hiding_other_syntax_errors() {
        for (engine, sql) in [
            (
                Engine::SqlServer,
                "UPDATE i SET qty=COALESCE(p.qty,0)+1 FROM items i LEFT JOIN prices p ON i.id=p.id;",
            ),
            (
                Engine::Mysql,
                "DELETE i FROM items i RIGHT JOIN prices p ON i.id=p.id WHERE i.qty*2<p.qty;",
            ),
            (
                Engine::Postgres,
                "INSERT INTO t(id,n) SELECT a.id,ROUND(b.n*1.1,2) FROM a LEFT OUTER JOIN b ON a.id=b.id;",
            ),
            (
                Engine::Mysql,
                "DELETE i FROM items i JOIN prices p ON i.id = p.id WHERE p.id = 3;",
            ),
            (
                Engine::SqlServer,
                "DELETE i FROM [dbo].[items] i JOIN [dbo].[prices] p ON i.id = p.id;",
            ),
            (
                Engine::Postgres,
                "DELETE FROM items i USING prices p WHERE i.id=p.id;",
            ),
            (
                Engine::Mysql,
                "UPDATE items i JOIN prices p ON i.id=p.id SET i.qty=p.qty;",
            ),
            (
                Engine::Postgres,
                "UPDATE items i SET qty=p.qty FROM prices p WHERE i.id=p.id;",
            ),
            (
                Engine::SqlServer,
                "UPDATE i SET qty=p.qty FROM [items] i JOIN [prices] p ON i.id=p.id;",
            ),
            (
                Engine::SqlServer,
                "INSERT INTO [items] (id) SELECT p.id FROM [prices] p;",
            ),
        ] {
            let text = Rope::from(sql);
            assert!(!syntax_error(engine, &text), "{sql}");
            assert_eq!(check_before_run(engine, &text, 0..text.len(), None), Ok(()));
            let script = Rope::from(format!("{sql}\nSELECT * FROM ;").as_str());
            let mut set = DiagnosticSet::new(&script);
            set.extend(check(engine, &script).into_iter().map(|p| p.diagnostic));
            assert_eq!(selected_error(&set, 0..sql.len()), None, "{sql}");
            assert_eq!(
                selected_error(&set, sql.len()..script.len()),
                Some(2),
                "{sql}"
            );
        }
    }

    #[test]
    fn run_accepts_supported_sql_server_dialect_and_reviewable_create() {
        for sql in [
            "SELECT TOP (8) * FROM [Sales].[Customer]]List] WHERE [ID] <> -9223372036854775808;",
            "CREATE TABLE [dbo].[orders] ([id] INT NOT NULL PRIMARY KEY);",
        ] {
            let text = Rope::from(sql);
            assert!(!syntax_error(Engine::SqlServer, &text), "{sql}");
            assert_eq!(
                check_before_run(Engine::SqlServer, &text, 0..text.len(), None),
                Ok(())
            );
        }
    }

    #[test]
    fn selected_error_blocks_only_an_intersecting_error_and_ignores_warnings() {
        let text = Rope::from("SELECT * FROM customers; dd");
        let mut set = DiagnosticSet::new(&text);
        set.extend(
            check(Engine::SqlServer, &text)
                .into_iter()
                .map(|problem| problem.diagnostic),
        );
        let end = text.len();
        assert_eq!(selected_error(&set, 0..end - 2), None);
        assert_eq!(selected_error(&set, end - 1..end), Some(1));
        assert_eq!(selected_error(&set, end - 2..end - 2), None);
        assert_eq!(
            check_before_run(Engine::SqlServer, &text, end - 1..end, Some(&set)),
            Err(RunSyntaxError::Line(1))
        );
    }

    #[test]
    fn query_status_detects_syntax_without_running_the_query() {
        for engine in [
            Engine::Postgres,
            Engine::SqlServer,
            Engine::Mysql,
            Engine::Sqlite,
        ] {
            assert!(syntax_error(
                engine,
                &Rope::from("SELECT ( FROM customers;")
            ));
            assert!(!syntax_error(
                engine,
                &Rope::from("SELECT name FROM customers;")
            ));
        }
        assert!(!syntax_error(
            Engine::SqlServer,
            &Rope::from("SELECT TOP (3) [email] FROM [customers];")
        ));
        assert!(syntax_error(Engine::Mongo, &Rope::from(r#"{"limit": }"#)));
        assert!(!syntax_error(Engine::Mongo, &Rope::from(r#"{"limit": 1}"#)));
        assert!(!syntax_error(
            Engine::Redis,
            &Rope::from("GET demo:greeting")
        ));
    }

    #[test]
    fn sql_server_reviewable_create_file_has_no_false_syntax_error() {
        let table = "CREATE TABLE [dbo].[kiri_ui_orders] (\n    [id] INT NOT NULL PRIMARY KEY,\n    [customer_name] NVARCHAR(80) NULL\n);";
        let view = "CREATE VIEW [dbo].[kiri_ui_order_summary] AS\nSELECT [id], [customer_name] FROM [dbo].[kiri_ui_orders];";
        let file = Rope::from(format!("{table}\n\n{view}\n").as_str());
        assert!(!syntax_error(Engine::SqlServer, &file));
        let broken = Rope::from(format!("{table}\n\n{view}\nSELECT ( FROM orders;").as_str());
        assert!(syntax_error(Engine::SqlServer, &broken));
    }
}
