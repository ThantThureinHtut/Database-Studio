use super::super::{
    CompletionColumns,
    statement::{CompletionToken, completion_tokens},
};
use super::CompletionAt;
use crate::desktop::{
    live_catalog::{Kind, Object, create_plan::quoted_identifier},
    profile::Engine,
};
use lsp_types::CompletionItemKind;
use std::{borrow::Cow, collections::BTreeSet};

const MAX_CONTEXT_BYTES: usize = 32 * 1024;
const MAX_RELATIONS: usize = 16;

struct Name<'a> {
    value: Cow<'a, str>,
    quoted: bool,
}

impl<'a> Name<'a> {
    fn parse(engine: Engine, token: &'a str) -> Option<Self> {
        let (close, doubled) = match token.chars().next()? {
            '"' if engine != Engine::Mysql => ('"', true),
            '`' if matches!(engine, Engine::Mysql | Engine::Sqlite) => ('`', true),
            '[' if matches!(engine, Engine::SqlServer | Engine::Sqlite) => {
                (']', engine == Engine::SqlServer)
            }
            first if first.is_alphabetic() || first == '_' => {
                if token
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$'))
                {
                    return Some(Self {
                        value: if engine == Engine::Postgres {
                            Cow::Owned(token.to_ascii_lowercase())
                        } else {
                            Cow::Borrowed(token)
                        },
                        quoted: false,
                    });
                }
                return None;
            }
            _ => return None,
        };
        if token.len() <= 2 || !token.ends_with(close) {
            return None;
        }
        let inner = &token[1..token.len() - 1];
        let value = if doubled && inner.contains(close) {
            Cow::Owned(inner.replace(&format!("{close}{close}"), &close.to_string()))
        } else {
            Cow::Borrowed(inner)
        };
        safe_identifier(&value).then_some(Self {
            value,
            quoted: true,
        })
    }

    fn matches(&self, engine: Engine, actual: &str) -> bool {
        if self.quoted || engine == Engine::Postgres || engine == Engine::Mysql {
            self.value == actual
        } else {
            self.value.eq_ignore_ascii_case(actual)
        }
    }
}

pub(in crate::desktop::workbench::query) fn identifier(
    engine: Engine,
    token: &str,
) -> Option<String> {
    Name::parse(engine, token).map(|name| name.value.into_owned())
}

struct Binding<'a> {
    object: &'a Object,
    alias: Option<Name<'a>>,
}

impl Binding<'_> {
    fn qualifier(&self) -> &str {
        self.alias
            .as_ref()
            .map_or(self.object.name.as_str(), |alias| alias.value.as_ref())
    }
}

/// Return true when keyword completion would be inappropriate at the caret.
pub(super) fn complete(
    engine: Engine,
    at: &mut CompletionAt<'_>,
    invoked: bool,
    live: Option<(&[Object], &CompletionColumns)>,
) -> bool {
    if at.text.len() > MAX_CONTEXT_BYTES {
        return true;
    }
    let source = at.text.to_string();
    let caret = at.line_start + at.column;
    let word_start = at.line_start + at.word.start;
    let word_end = at.line_start + at.word.end;
    let Some(tokens) = completion_tokens(engine, &source, caret) else {
        return true;
    };
    // CompletionAt may recognize fewer characters than a dialect's lexer.
    // Never replace only part of an existing identifier.
    if tokens.iter().any(|token| {
        token.range.start < caret
            && caret <= token.range.end
            && Name::parse(engine, token.text).is_some_and(|name| !name.quoted)
            && (token.range.start != word_start || token.range.end != word_end)
    }) {
        return true;
    }
    let before = &tokens[..tokens.partition_point(|token| token.range.end <= word_start)];
    let relations = live.map_or(&[][..], |(objects, _)| objects);
    if let Some((objects, columns)) = live
        && let [left @ .., join] = before
        && join.text.eq_ignore_ascii_case("JOIN")
        && !left
            .iter()
            .any(|t| keyword(t.text, &["WITH", "UNION", "CROSS", "NATURAL", "JOIN"]))
        && let Some(bindings) = bindings(engine, left, objects)
        && let [source] = bindings.as_slice()
        && safe_relation(source.object)
    {
        let q = |s: &str| quoted_identifier(engine, s);
        for (ns, child, field, parent, key) in &columns.joins {
            if *ns != source.object.namespace {
                continue;
            }
            if at.items.len() >= 4 {
                break;
            }
            let (other, from, to) = if source.object.name == *child {
                (parent, field, key)
            } else if source.object.name == *parent {
                (child, key, field)
            } else {
                continue;
            };
            if !at.matches(other)
                || other.eq_ignore_ascii_case(source.qualifier())
                || ![other, from, to].iter().all(|s| safe_identifier(s))
            {
                continue;
            }
            let Some(tables) = columns.names.get(ns) else {
                continue;
            };
            if !tables.get(other).is_some_and(|cols| cols.contains(to))
                || !tables
                    .get(&source.object.name)
                    .is_some_and(|cols| cols.contains(from))
            {
                continue;
            }
            let clause = format!(
                "{}.{} ON {}.{} = {}.{}",
                q(ns),
                q(other),
                q(source.qualifier()),
                q(from),
                q(other),
                q(to)
            );
            at.add(
                &format!("{other} · {from} = {to}"),
                "Foreign key",
                CompletionItemKind::SNIPPET,
                &clause,
            );
        }
    }
    if let Some(namespace) = relation_slot(engine, before) {
        complete_relation(engine, at, relations, namespace);
        return true;
    }

    let qualifier = before
        .split_last()
        .filter(|(last, _)| last.text == ".")
        .and_then(|(_, prefix)| prefix.split_last())
        .filter(|(_, rest)| rest.last().is_none_or(|last| last.text != "."))
        .and_then(|(token, _)| Name::parse(engine, token.text));
    let follows_dot = before.last().is_some_and(|token| token.text == ".");
    if let Some((_, columns)) = live
        && (follows_dot || invoked || !at.prefix().is_empty())
        && column_slot(before)
        && !tokens
            .iter()
            .any(|token| keyword(token.text, &["WITH", "UNION", "EXCEPT", "INTERSECT"]))
        && let Some(bindings) = bindings(engine, &tokens, relations)
    {
        complete_column(
            engine,
            at,
            &bindings,
            columns,
            qualifier.as_ref(),
            follows_dot,
        );
    }
    follows_dot
}

fn relation_slot<'a>(engine: Engine, before: &[CompletionToken<'a>]) -> Option<Option<Name<'a>>> {
    match before {
        [.., last] if starts_relation(last.text) => Some(None),
        [.., keyword, namespace, dot] if starts_relation(keyword.text) && dot.text == "." => {
            Name::parse(engine, namespace.text).map(Some)
        }
        _ => None,
    }
}

fn column_slot(before: &[CompletionToken<'_>]) -> bool {
    before
        .iter()
        .rev()
        .find_map(|token| {
            if starts_relation(token.text) {
                return Some(false);
            }
            keyword(
                token.text,
                &["SELECT", "WHERE", "ON", "BY", "HAVING", "RETURNING"],
            )
            .then_some(true)
        })
        .unwrap_or(false)
}

fn starts_relation(token: &str) -> bool {
    keyword(token, &["FROM", "JOIN"])
}

fn keyword(token: &str, words: &[&str]) -> bool {
    words.iter().any(|word| token.eq_ignore_ascii_case(word))
}

fn alias_boundary(token: &str) -> bool {
    keyword(
        token,
        &[
            "FROM",
            "JOIN",
            "WHERE",
            "ON",
            "LEFT",
            "RIGHT",
            "FULL",
            "INNER",
            "OUTER",
            "NATURAL",
            "CROSS",
            "GROUP",
            "ORDER",
            "LIMIT",
            "OFFSET",
            "HAVING",
            "USING",
            "UNION",
            "EXCEPT",
            "INTERSECT",
            "FETCH",
            "FOR",
            "WITH",
            "WINDOW",
            "RETURNING",
            "OPTION",
        ],
    )
}

fn safe_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 1024
        && !value.chars().any(|ch| {
            ch.is_control()
                || matches!(ch,
                    '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' |
                    '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' |
                    '\u{fff9}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}' |
                    '\u{1d173}'..='\u{1d17a}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}'
                )
        })
}

fn safe_relation(object: &Object) -> bool {
    matches!(
        object.kind,
        Kind::Table | Kind::View | Kind::MaterializedView
    ) && safe_identifier(&object.namespace)
        && safe_identifier(&object.name)
}

fn complete_relation(
    engine: Engine,
    at: &mut CompletionAt<'_>,
    objects: &[Object],
    namespace: Option<Name<'_>>,
) {
    // Collect each schema once. Relations are offered first for a typed prefix.
    for object in objects.iter().filter(|object| safe_relation(object)) {
        if !at.matches(&object.name)
            || namespace
                .as_ref()
                .is_some_and(|name| !name.matches(engine, &object.namespace))
        {
            continue;
        }
        let name = quoted_identifier(engine, &object.name);
        let replacement = if namespace.is_some() {
            name
        } else {
            let schema = quoted_identifier(engine, &object.namespace);
            format!("{schema}.{name}")
        };
        at.add(
            &object.name,
            &format!("{} · {}", object.namespace, object.kind.names().0),
            CompletionItemKind::CLASS,
            &replacement,
        );
    }
    if namespace.is_none() {
        let namespaces: BTreeSet<_> = objects
            .iter()
            .filter(|object| safe_relation(object) && at.matches(&object.namespace))
            .map(|object| object.namespace.as_str())
            .collect();
        for name in namespaces {
            at.add(
                name,
                "Schema",
                CompletionItemKind::MODULE,
                &quoted_identifier(engine, name),
            );
        }
    }
}

fn bindings<'a>(
    engine: Engine,
    tokens: &'a [CompletionToken<'a>],
    objects: &'a [Object],
) -> Option<Vec<Binding<'a>>> {
    let mut bindings = Vec::new();
    for (index, _) in tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| starts_relation(token.text))
    {
        if bindings.len() == MAX_RELATIONS {
            return None;
        }
        let mut remaining = &tokens[index + 1..];
        let first = Name::parse(engine, remaining.first()?.text)?;
        remaining = &remaining[1..];
        let (namespace, name) = if remaining.first().is_some_and(|token| token.text == ".") {
            let name = Name::parse(engine, remaining.get(1)?.text)?;
            remaining = &remaining[2..];
            (Some(first), name)
        } else {
            (None, first)
        };
        if remaining
            .first()
            .is_some_and(|token| matches!(token.text, "." | "("))
        {
            return None;
        }
        let mut objects = objects.iter().filter(|object| {
            safe_relation(object)
                && name.matches(engine, &object.name)
                && namespace
                    .as_ref()
                    .is_none_or(|scope| scope.matches(engine, &object.namespace))
        });
        let object = objects.next()?;
        if objects.next().is_some() {
            return None;
        }
        let explicit_alias = remaining
            .first()
            .is_some_and(|token| keyword(token.text, &["AS"]));
        let alias = if explicit_alias {
            Some(Name::parse(engine, remaining.get(1)?.text)?)
        } else {
            remaining
                .first()
                .filter(|token| !alias_boundary(token.text))
                .and_then(|token| Name::parse(engine, token.text))
        };
        let alias_tokens = usize::from(explicit_alias) + usize::from(alias.is_some());
        if remaining
            .get(alias_tokens)
            .is_some_and(|token| token.text == ",")
        {
            return None;
        }
        bindings.push(Binding { object, alias });
    }
    Some(bindings)
}

fn complete_column(
    engine: Engine,
    at: &mut CompletionAt<'_>,
    bindings: &[Binding<'_>],
    columns: &CompletionColumns,
    qualifier: Option<&Name<'_>>,
    follows_dot: bool,
) {
    let count = |name: &Name<'_>| {
        bindings
            .iter()
            .filter(|binding| name.matches(engine, binding.qualifier()))
            .count()
    };
    if follows_dot && qualifier.is_none_or(|name| count(name) != 1) {
        return;
    }
    for binding in bindings
        .iter()
        .filter(|binding| qualifier.is_none_or(|name| name.matches(engine, binding.qualifier())))
    {
        let object = binding.object;
        let Some(names) = columns
            .names
            .get(&object.namespace)
            .and_then(|tables| tables.get(&object.name))
        else {
            continue;
        };
        let prefix = if follows_dot || bindings.len() == 1 {
            None
        } else {
            let name = binding.qualifier();
            if count(&Name {
                value: Cow::Borrowed(name),
                quoted: false,
            }) != 1
            {
                continue;
            }
            Some(quoted_identifier(engine, name))
        };
        let detail = format!("{}.{} · Column", object.namespace, object.name);
        for name in names {
            if !safe_identifier(name) || !at.matches(name) {
                continue;
            }
            let name_sql = quoted_identifier(engine, name);
            let replacement = match &prefix {
                Some(prefix) => format!("{prefix}.{name_sql}"),
                None => name_sql,
            };
            at.add(name, &detail, CompletionItemKind::FIELD, &replacement);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CompletionAt, CompletionColumns, Engine, Kind, Object, complete};
    use gpui_kit::component::input::Rope;
    use lsp_types::{CompletionItem, CompletionTextEdit};

    fn object(namespace: &str, name: &str, kind: Kind) -> Object {
        Object {
            namespace: namespace.into(),
            name: name.into(),
            kind,
        }
    }

    fn proposals(
        engine: Engine,
        sql: &str,
        objects: &[Object],
        columns: &CompletionColumns,
    ) -> (bool, Vec<CompletionItem>) {
        let caret = sql.find('|').expect("Test SQL needs a caret");
        let rope = Rope::from(sql.replacen('|', "", 1).as_str());
        let mut at = CompletionAt::new(&rope, caret, engine).expect("Valid editor location");
        let handled = complete(engine, &mut at, false, Some((objects, columns)));
        (handled, at.items)
    }

    fn replacement(item: &CompletionItem) -> &str {
        let Some(CompletionTextEdit::Edit(edit)) = item.text_edit.as_ref() else {
            panic!("Schema completion must declare its replacement range");
        };
        &edit.new_text
    }

    #[test]
    fn join_uses_a_verified_link_and_alias() {
        let objects = [
            object("main", "orders", Kind::Table),
            object("main", "customers", Kind::Table),
        ];
        let mut columns = CompletionColumns::default();
        columns.names.insert(
            "main".into(),
            [
                ("orders".into(), vec!["buyer".into()]),
                ("customers".into(), vec!["id".into()]),
            ]
            .into(),
        );
        columns.joins.push((
            "main".into(),
            "orders".into(),
            "buyer".into(),
            "customers".into(),
            "id".into(),
        ));
        for engine in [
            Engine::Sqlite,
            Engine::Postgres,
            Engine::Mysql,
            Engine::SqlServer,
        ] {
            let (_, items) = proposals(
                engine,
                "SELECT * FROM orders o JOIN cu|",
                &objects,
                &columns,
            );
            assert!(replacement(&items[0]).contains(" ON "), "{engine:?}");
        }
        let (_, items) = proposals(
            Engine::Sqlite,
            "SELECT * FROM orders o JOIN cu|",
            &objects,
            &columns,
        );
        assert_eq!(
            replacement(&items[0]),
            r#""main"."customers" ON "o"."buyer" = "customers"."id""#
        );
    }

    #[test]
    fn relation_completion_uses_live_schema_and_quotes_each_dialect() {
        for (engine, expected) in [
            (Engine::Sqlite, "\"main\".\"invoices\""),
            (Engine::Postgres, "\"main\".\"invoices\""),
            (Engine::Mysql, "`main`.`invoices`"),
            (Engine::SqlServer, "[main].[invoices]"),
        ] {
            let objects = [object("main", "invoices", Kind::View)];
            let columns = CompletionColumns::default();
            let (handled, matches) =
                proposals(engine, "SELECT *\r\n FROM inv|", &objects, &columns);
            assert!(handled);
            assert_eq!(matches[0].label, "invoices");
            assert_eq!(replacement(&matches[0]), expected);
            let (_, matches) = proposals(engine, "SELECT * FROM main.inv|oic", &objects, &columns);
            assert_eq!(
                replacement(&matches[0]),
                &expected[expected.find('.').unwrap() + 1..]
            );
            let Some(CompletionTextEdit::Edit(edit)) = matches[0].text_edit.as_ref() else {
                panic!("Missing editor range");
            };
            assert_eq!(edit.range.end.character, 25);
        }
    }

    #[test]
    fn live_column_completion_resolves_aliases_after_the_caret() {
        let objects = [
            object("public", "shipments", Kind::Table),
            object("public", "invoices", Kind::Table),
        ];
        let columns = CompletionColumns {
            names: std::collections::BTreeMap::from([(
                "public".into(),
                [
                    (
                        "shipments".into(),
                        vec!["shipping date".into(), "tracking_code".into()],
                    ),
                    (
                        "invoices".into(),
                        vec!["shipping_cost".into(), "invoice_id".into()],
                    ),
                ]
                .into(),
            )]),
            ..Default::default()
        };
        let (handled, matches) = proposals(
            Engine::Postgres,
            "SELECT s.shi| FROM public.shipments AS s JOIN public.invoices i ON s.tracking_code = i.invoice_id",
            &objects,
            &columns,
        );
        assert!(handled);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].label, "shipping date");
        assert_eq!(replacement(&matches[0]), "\"shipping date\"");

        let (_, matches) = proposals(
            Engine::Postgres,
            "SELECT shi| FROM public.shipments S JOIN public.invoices I ON S.tracking_code = I.invoice_id",
            &objects,
            &columns,
        );
        assert_eq!(matches.len(), 2);
        assert_eq!(replacement(&matches[0]), "\"s\".\"shipping date\"");
        assert_eq!(replacement(&matches[1]), "\"i\".\"shipping_cost\"");
    }

    #[test]
    fn unsafe_or_ambiguous_contexts_do_not_offer_unrelated_columns() {
        let objects = [
            object("first", "shipments", Kind::Table),
            object("second", "shipments", Kind::Table),
            object("first", "in\u{202e}voices", Kind::Table),
        ];
        let columns = CompletionColumns {
            names: std::collections::BTreeMap::from([(
                "first".into(),
                [("shipments".into(), vec!["tracking".into()])].into(),
            )]),
            ..Default::default()
        };
        for sql in [
            "SELECT tr| FROM shipments",
            "SELECT tr|; SELECT * FROM first.shipments",
            "SELECT 'tr|acking' FROM first.shipments",
            "SELECT * FROM first.shipments /* nested /* block */ tracking|",
            "SELECT * FROM first.shipments -- tracking|",
            "SELECT $tag$ tracking| $tag$ FROM first.shipments",
            "SELECT (SELECT tr| FROM first.shipments)",
            "SELECT * FROM first.in|",
        ] {
            assert!(
                proposals(Engine::Postgres, sql, &objects, &columns)
                    .1
                    .is_empty(),
                "{sql}"
            );
        }
    }
}
