//! Index the pinned Sequel grammar's flat capture groups once. The remaining
//! captures depend on the node's field, parent or literal text.
use crate::desktop::theme::SQL_NUMBER_PATTERN;
use gpui_kit::{
    HighlightStyle,
    component::{
        highlighter::LanguageRegistry,
        input::{HighlightStyleResolver, Rope},
    },
};
use regex::Regex;
use std::{
    borrow::Cow,
    ops::Range,
    sync::{Arc, LazyLock},
};
use tree_sitter::{Tree, TreeCursor};

static GROUPS: LazyLock<Vec<Option<Arc<str>>>> = LazyLock::new(|| {
    let Some(sql) = LanguageRegistry::singleton().language("sql") else {
        return vec![];
    };
    let Some(grammar) = sql.language else {
        return vec![];
    };
    let mut groups = vec![None; grammar.node_kind_count()];
    for block in sql.highlights.split("\n[\n").skip(1) {
        let Some((tokens, tail)) = block.split_once("] @") else {
            continue;
        };
        let Some(name) = tail.split_whitespace().next() else {
            continue;
        };
        let capture: Arc<str> = name.into();
        for token in tokens.split_whitespace() {
            let named = token.starts_with('(');
            let kind = if named {
                token.trim_matches(['(', ')'])
            } else {
                token.trim_matches('"')
            };
            let id = grammar.id_for_node_kind(kind, named);
            if id != 0 {
                groups[id as usize].get_or_insert_with(|| capture.clone());
            }
        }
    }
    groups
});

type Role = (&'static str, Option<&'static str>);

fn capture(cursor: &TreeCursor<'_>, text: &Rope, parents: &[Role]) -> Option<&'static str> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(SQL_NUMBER_PATTERN).unwrap());
    let node = cursor.node();
    match node.kind() {
        "literal" => {
            if matches!(
                text.get_byte(node.start_byte()),
                Some(b'0'..=b'9' | b'.' | b'+' | b'-')
            ) && NUMBER.is_match(&Cow::<str>::from(text.slice(node.byte_range())))
            {
                Some("number")
            } else {
                Some("string")
            }
        }
        "comment" | "marginalia" => Some("comment"),
        "parameter" => Some("parameter"),
        "identifier" => match (parents.last()?.0, cursor.field_name()?) {
            // The outer invocation pattern starts before object_reference.
            ("object_reference", "name") if matches!(parents, [.., ("invocation", _), _]) => {
                Some("function.call")
            }
            ("object_reference", "name") => Some("type"),
            ("relation" | "pivot" | "unpivot" | "term" | "rename_columns", "alias") => {
                Some("variable")
            }
            ("field" | "rename_columns", "name") | ("path_expression", "key") => Some("field"),
            ("named_argument", "name") => Some("parameter"),
            _ => None,
        },
        "keyword_cast"
            if matches!(parents, [.., ("term", _), ("cast", Some("value"))])
                && cursor.field_name() == Some("name") =>
        {
            Some("function.call")
        }
        _ => GROUPS.get(node.kind_id() as usize)?.as_deref(),
    }
}

pub(super) fn styles(
    tree: &Tree,
    text: &Rope,
    range: &Range<usize>,
    resolver: &dyn HighlightStyleResolver,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut runs = Vec::new();
    let mut offset = text.floor_char_boundary(range.start.min(text.len()));
    let end = text.ceil_char_boundary(range.end.min(text.len()));
    let mut cursor = tree.walk();
    let mut parents = Vec::new();
    while offset < end {
        let node = cursor.node();
        if node.start_byte() >= end {
            break;
        }
        if node.end_byte() > offset {
            if let Some(name) = capture(&cursor, text, &parents) {
                // GPUI keeps the first capture for identical ranges.
                let start = node.start_byte().max(offset);
                if start > offset {
                    runs.push((offset..start, HighlightStyle::default()));
                }
                let stop = node.end_byte().min(end);
                runs.push((start..stop, resolver.style(name).unwrap_or_default()));
                offset = stop;
            } else {
                let role = (node.kind(), cursor.field_name());
                if cursor.goto_first_child_for_byte(offset).is_some() {
                    parents.push(role);
                    continue;
                }
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break;
            }
            parents.pop();
        }
        if parents.is_empty() {
            break;
        }
    }
    if offset < end {
        runs.push((offset..end, HighlightStyle::default()));
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::highlighter::{HighlightTheme, SyntaxHighlighter};

    #[test]
    fn visible_styles_match_gpui_sql() {
        crate::desktop::theme::register_sql_highlights();
        let theme = HighlightTheme::default_dark();
        let mut parser = SyntaxHighlighter::new("sql");
        for sql in [
            "SELECT c.id, c.name AS label, COUNT(*) AS n\nFROM customers AS c\nWHERE c.id >= 42 AND c.name != 'မြန်မာ'; -- café",
            "SELECT *, CAST(12 AS INT), CAST(price AS DECIMAL), '42', 12.50, -3, 1e5, true, NULL /* x */ FROM sales;",
            "SELECT a + b * 3, ? FROM users WHERE id =",
        ] {
            let text = Rope::from(sql);
            assert!(parser.update(None, &text, None));
            for range in [0..sql.len(), 3..sql.floor_char_boundary(sql.len() - 3)] {
                let expected = parser.styles(&range, &*theme);
                let actual = styles(parser.tree().unwrap(), &text, &range, &*theme);
                for byte in range {
                    let reference = expected.iter().find(|(r, _)| r.contains(&byte)).unwrap();
                    let ours = actual.iter().find(|(r, _)| r.contains(&byte)).unwrap();
                    assert_eq!(
                        ours.1,
                        reference.1,
                        "byte {byte} in {sql} {:?}",
                        parser.tree().unwrap().root_node().to_sexp()
                    );
                }
            }
        }
    }
}
