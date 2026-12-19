//! The read-only preview is a fixed example. Resolve the token colors against
//! the current theme without compiling a SQL grammar on the UI thread.
use gpui_kit::component::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope,
};
use gpui_kit::{Context, HighlightStyle, SharedString, Window};
use std::{ops::Range, rc::Rc};

const SAMPLE: &[(&str, &str)] = &[
    ("-- Open orders", "comment"),
    ("\nSELECT", "keyword"),
    (" id", "field"),
    (",", "punctuation.delimiter"),
    (" total", "field"),
    ("\nFROM", "keyword"),
    (" orders", "type"),
    ("\nWHERE", "keyword"),
    (" status", "field"),
    (" =", "operator"),
    (" 'open'", "string"),
    ("\n  AND", "keyword.operator"),
    (" total", "field"),
    (" >", "operator"),
    (" 100", "number"),
    (";", "punctuation.delimiter"),
];

fn text() -> String {
    SAMPLE.iter().map(|&(token, _)| token).collect()
}

pub(super) fn editor(window: &mut Window, cx: &mut Context<EditorState>) -> EditorState {
    let mut editor = EditorState::new(window, cx)
        .language("sql")
        .line_number(true)
        .default_value(text());
    editor.ensure_highlighter_factory(Rc::new(|_| Some(Box::new(Preview))));
    editor
}

struct Preview;

impl InputHighlighter for Preview {
    fn language(&self) -> SharedString {
        "sql".into()
    }

    fn update(
        &mut self,
        _: Option<InputEdit>,
        _: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        // The statement, FROM and WHERE clauses all end on the last line.
        // GPUI keeps one fold per starting line, excluding the grammar root.
        vec![
            FoldRange::new(1, 5),
            FoldRange::new(2, 5),
            FoldRange::new(3, 5),
        ]
    }

    fn styles(
        &self,
        range: &Range<usize>,
        theme: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut runs = Vec::new();
        let mut offset = 0;
        for &(token, kind) in SAMPLE {
            let end = offset + token.len();
            let start = end - token.trim_start().len();
            let space = offset.max(range.start)..start.min(range.end);
            if !space.is_empty() {
                runs.push((space, HighlightStyle::default()));
            }
            let part = start.max(range.start)..end.min(range.end);
            if !part.is_empty() {
                runs.push((part, theme.style(kind).unwrap_or_default()));
            }
            if end >= range.end {
                break;
            }
            offset = end;
        }
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::highlighter::{HighlightTheme, SyntaxHighlighter};

    #[test]
    fn preview_matches_the_query_editor_including_clipped_lines() {
        crate::desktop::theme::register_sql_highlights();
        let sql = text();
        let mut parser = SyntaxHighlighter::new("sql");
        let rope = Rope::from(sql.as_str());
        assert!(parser.update(None, &rope, None));
        // This example has no trailing code or closing brackets. Each
        // multi-line node therefore includes its last line in the fold.
        let mut nodes = vec![parser.tree().unwrap().root_node()];
        let mut folds = Vec::new();
        while let Some(node) = nodes.pop() {
            for child in node.named_children(&mut node.walk()) {
                let first = child.start_position().row;
                let last = child.end_position().row;
                if last > first {
                    folds.push(FoldRange::new(first, last + 1));
                    nodes.push(child);
                }
            }
        }
        folds.sort_by_key(|fold| fold.start_line);
        folds.dedup_by_key(|fold| fold.start_line);
        assert_eq!(Preview.fold_ranges(&rope), folds);
        for theme in [
            HighlightTheme::default_dark(),
            HighlightTheme::default_light(),
        ] {
            let expected = parser.styles(&(0..sql.len()), &*theme);
            for range in [0..sql.len(), 4..23, 17..sql.len() - 2] {
                let actual = Preview.styles(&range, &*theme);
                let mut pos = range.start;
                for (part, style) in actual {
                    assert_eq!(part.start, pos);
                    for byte in part.clone() {
                        let (_, want) = expected.iter().find(|(r, _)| r.contains(&byte)).unwrap();
                        assert_eq!(style, *want, "sample byte {byte}");
                    }
                    pos = part.end;
                }
                assert_eq!(pos, range.end);
            }
        }
    }
}
