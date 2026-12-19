//! Blank SQL tabs never need a compiled color query. Use the registered SQL
//! grammar directly and resolve colors only over the visible part of its tree.
mod colors;

use gpui_kit::component::{
    highlighter::LanguageRegistry,
    input::{
        EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope, RopeExt,
    },
};
use gpui_kit::{BackgroundExecutor, Context, HighlightStyle, SharedString, Task, Window};
use std::{
    cell::RefCell,
    ops::{Range, RangeInclusive},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use tree_sitter::{ParseOptions, Parser, Tree};

pub(super) fn parser(language: &str) -> Option<Parser> {
    let grammar = LanguageRegistry::singleton().language(language)?.language?;
    let mut parser = Parser::new();
    parser.set_language(&grammar).ok()?;
    Some(parser)
}

pub(super) fn install(editor: &mut EditorState) {
    editor.ensure_highlighter_factory(Rc::new(|language| {
        (language == "sql").then(|| Box::<Sql>::default() as Box<dyn InputHighlighter>)
    }));
}

#[derive(Default)]
struct Sql {
    parser: Option<Parser>,
    tree: Rc<RefCell<Option<Tree>>>,
    text: Rope,
    task: Option<(Task<()>, BackgroundExecutor)>,
}

fn parse(
    parser: &mut Parser,
    text: &Rope,
    old: Option<&Tree>,
    mut cancelled: impl FnMut() -> bool,
) -> Option<Tree> {
    let mut progress = |_: &tree_sitter::ParseState| {
        if cancelled() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    };
    parser.parse_with_options(
        &mut |offset, _| {
            if offset >= text.len() {
                return &[][..];
            }
            let (chunk, start) = text.chunk(offset);
            &chunk.as_bytes()[offset - start..]
        },
        old,
        Some(ParseOptions::new().progress_callback(&mut progress)),
    )
}

impl Drop for Sql {
    fn drop(&mut self) {
        self.retire_worker();
    }
}

impl Sql {
    // The worker may have finished and left a large tree in its slot. Avoid
    // editing or freeing that whole tree on the input thread on paste/close.
    fn retire_worker(&mut self) {
        if let Some((task, executor)) = self.task.take() {
            drop(task);
            let slot = std::mem::take(&mut self.tree);
            if let Some(tree) = slot.borrow_mut().take() {
                executor.spawn(async move { drop(tree) }).detach();
            }
        }
    }

    fn reparse(&mut self, text: &Rope, folding: bool, cx: &mut Context<EditorState>) {
        self.text = text.clone();
        if text.len() == 0 {
            self.tree.borrow_mut().take();
            return;
        }
        // Match GPUI's synchronous input budget. Reuse the previous tree for
        // edits and never resume a timed-out parse against another snapshot.
        if text.len() <= 256 * 1024 {
            let start = Instant::now();
            if self.parser.is_none() {
                self.parser = parser("sql");
            }
            if let Some(parser) = &mut self.parser {
                let next = parse(parser, text, self.tree.borrow().as_ref(), || {
                    start.elapsed() >= Duration::from_millis(2)
                });
                if next.is_some() {
                    self.tree.replace(next);
                    return;
                }
                parser.reset();
            }
        }
        // Replacing the slot isolates each generation. Dropping the GPUI
        // task cancels publication and the worker stops at its next check.
        self.tree = Rc::default();
        let slot = Rc::downgrade(&self.tree);
        let snapshot = text.clone();
        let task = cx.spawn(async move |editor, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let token = Arc::new(());
            let cancel = Arc::downgrade(&token);
            let result = cx
                .background_executor()
                .spawn(async move {
                    let tree = parse(&mut parser("sql")?, &snapshot, None, || {
                        cancel.strong_count() == 0
                    })?;
                    if cancel.strong_count() == 0 {
                        return None;
                    }
                    let folds = if folding {
                        folds(&tree, &snapshot, 0..=usize::MAX, || {
                            cancel.strong_count() == 0
                        })
                    } else {
                        Vec::new()
                    };
                    (cancel.strong_count() != 0).then_some((tree, folds))
                })
                .await;
            drop(token);
            if let (Some((tree, folds)), Some(slot)) = (result, slot.upgrade()) {
                slot.replace(Some(tree));
                let _ = editor.update(cx, |state, cx| {
                    state.apply_highlighter_fold_candidates(folds, cx)
                });
            }
        });
        self.task = Some((task, cx.background_executor().clone()));
    }
}

impl InputHighlighter for Sql {
    fn language(&self) -> SharedString {
        "sql".into()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        folding: bool,
        _: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        self.retire_worker();
        if let Some(edit) = edit {
            if let Some(tree) = self.tree.borrow_mut().as_mut() {
                tree.edit(&to_edit(edit));
            }
        } else {
            self.tree.borrow_mut().take();
        }
        self.reparse(text, folding, cx);
    }

    fn update_batch(
        &mut self,
        edits: &[(InputEdit, Rope)],
        folding: bool,
        _: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        if let Some((_, text)) = edits.last() {
            self.retire_worker();
            if let Some(tree) = self.tree.borrow_mut().as_mut() {
                for (edit, _) in edits {
                    tree.edit(&to_edit(*edit));
                }
            }
            self.reparse(text, folding, cx);
        }
    }

    fn styles(
        &self,
        range: &Range<usize>,
        theme: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        match self.tree.borrow().as_ref() {
            Some(tree) => colors::styles(tree, &self.text, range, theme),
            None => vec![(range.clone(), HighlightStyle::default())],
        }
    }

    fn fold_ranges(&self, text: &Rope) -> Vec<FoldRange> {
        self.tree
            .borrow()
            .as_ref()
            .map(|tree| folds(tree, text, 0..=usize::MAX, || false))
            .unwrap_or_default()
    }

    fn fold_ranges_for_edit(&self, range: Range<usize>, text: &Rope) -> Vec<FoldRange> {
        let rows = text.offset_to_point(range.start).row
            ..=text.offset_to_point(range.end.min(text.len())).row;
        self.tree
            .borrow()
            .as_ref()
            .map(|tree| folds(tree, text, rows, || false))
            .unwrap_or_default()
    }
}

fn to_edit(edit: InputEdit) -> tree_sitter::InputEdit {
    let point = |p: gpui_kit::component::input::Point| tree_sitter::Point::new(p.row, p.column);
    tree_sitter::InputEdit {
        start_byte: edit.start_byte,
        old_end_byte: edit.old_end_byte,
        new_end_byte: edit.new_end_byte,
        start_position: point(edit.start_position),
        old_end_position: point(edit.old_end_position),
        new_end_position: point(edit.new_end_position),
    }
}

// Keep the outermost fold on each line. Leave a closing bracket and any
// following statement visible, just as the native editor does.
fn folds(
    tree: &Tree,
    text: &Rope,
    rows: RangeInclusive<usize>,
    mut cancelled: impl FnMut() -> bool,
) -> Vec<FoldRange> {
    let mut ranges = Vec::new();
    let mut cursor = tree.walk();
    if !cursor.goto_first_child() {
        return ranges;
    }
    loop {
        if cancelled() {
            return Vec::new();
        }
        let node = cursor.node();
        let first = node.start_position().row;
        let last = node.end_position().row;
        if node.is_named() && first < last && first <= *rows.end() && last + 1 >= *rows.start() {
            if ranges
                .last()
                .is_none_or(|range: &FoldRange| range.start_line != first)
            {
                let head = text.slice_line(first);
                let tail = text.slice_line(last);
                let bracket = matches!(
                    (
                        head.chars_at(head.len())
                            .reversed()
                            .find(|c| !c.is_whitespace()),
                        tail.chars().find(|c| !c.is_whitespace())
                    ),
                    (Some('('), Some(')')) | (Some('['), Some(']')) | (Some('{'), Some('}'))
                );
                let mut rest = tail
                    .chars_at(tail.floor_char_boundary(node.end_position().column.min(tail.len())))
                    .skip_while(|c| c.is_whitespace() || matches!(c, ';' | ','));
                let code = !matches!(
                    (rest.next(), rest.next()),
                    (None | Some('#'), _) | (Some('-'), Some('-')) | (Some('/'), Some('/'))
                );
                let end = if bracket || code { last } else { last + 1 };
                if end > first + 1 {
                    ranges.push(FoldRange::new(first, end));
                }
            }
            if cursor.goto_first_child() {
                continue;
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return ranges;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_sql_matches_a_fresh_parse_and_keeps_folds_local() {
        let mut parser = parser("sql").unwrap();
        let prefix = "SELECT 'မြန်မာ'";
        let first = Rope::from(prefix);
        let mut old = parse(&mut parser, &first, None, || false).unwrap();
        assert!(folds(&old, &first, 0..=0, || false).is_empty());

        let sql = Rope::from(
            format!("{prefix},\n title\nFROM orders\nWHERE id = 1\n AND total > 2;").as_str(),
        );
        let start = first.offset_to_point(first.len());
        old.edit(&to_edit(InputEdit {
            start_byte: first.len(),
            old_end_byte: first.len(),
            new_end_byte: sql.len(),
            start_position: start,
            old_end_position: start,
            new_end_position: sql.offset_to_point(sql.len()),
        }));
        let changed = parse(&mut parser, &sql, Some(&old), || false).unwrap();
        let fresh = parse(&mut parser, &sql, None, || false).unwrap();
        assert_eq!(changed.root_node().to_sexp(), fresh.root_node().to_sexp());
        assert_eq!(changed.root_node().end_byte(), sql.len());
        let ranges = folds(&changed, &sql, 1..=1, || false);
        assert_eq!(ranges[0].start_line, 0);
        let mut visits = 0;
        assert!(
            folds(&changed, &sql, 0..=usize::MAX, || {
                visits += 1;
                visits > 1
            })
            .is_empty()
        );
        assert_eq!(visits, 2);
        assert!(
            ranges
                .windows(2)
                .all(|pair| pair[0].start_line < pair[1].start_line)
        );
        assert!(folds(&changed, &sql, 6..=7, || false).is_empty());
    }

    #[test]
    fn cancelled_parse_does_not_resume_on_later_input() {
        let mut parser = parser("sql").unwrap();
        let large = Rope::from("SELECT 5;\n".repeat(1000).as_str());
        assert!(parse(&mut parser, &large, None, || true).is_none());
        parser.reset();
        let sql = Rope::from("SELECT 1;");
        let tree = parse(&mut parser, &sql, None, || false).unwrap();
        assert!(!tree.root_node().has_error());
        assert_eq!(tree.root_node().end_byte(), sql.len());
    }
}
