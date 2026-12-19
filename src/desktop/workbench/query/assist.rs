mod schema;
pub(super) use schema::identifier;

use super::{CompletionColumns, Workbench};
use crate::desktop::{demo, live_catalog::Object, profile::Engine};
use gpui_kit::{
    App, Context, HighlightStyle, SharedString, Task, WeakEntity, Window,
    component::input::{
        CompletionProvider, EditorState, FoldRange, HighlightStyleResolver, InputEdit,
        InputHighlighter, Rope, RopeExt,
    },
};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    CompletionTriggerKind, Range as TextRange, TextEdit,
};
use std::{ops::Range, rc::Rc};

const MAX_COMPLETION_LINE_BYTES: usize = 512;
const MAX_ITEMS: usize = 12;
const SQL_KEYWORDS: &[&str] = &[
    "FROM",
    "WHERE",
    "AND",
    "OR",
    "AS",
    "DISTINCT",
    "GROUP BY",
    "HAVING",
    "ORDER BY",
    "ASC",
    "DESC",
    "JOIN",
    "LEFT JOIN",
    "INNER JOIN",
    "ON",
    "WITH",
    "OFFSET",
    "IS NULL",
    "UNION",
];
const REDIS_COMMANDS: &[&str] = &[
    "GET", "MGET", "SET", "MSET", "EXISTS", "TYPE", "DEL", "UNLINK", "PING", "TTL", "PTTL",
    "EXPIRE", "PERSIST", "INCR", "DECR", "SCAN", "KEYS", "HGET", "HGETALL", "HSET", "HSCAN",
    "LPUSH", "RPUSH", "LPOP", "RPOP", "LRANGE", "SADD", "SMEMBERS", "SSCAN", "ZADD", "ZRANGE",
    "ZSCAN", "XADD", "XRANGE", "XREAD", "INFO", "SELECT",
];

pub(super) fn configure(
    key: super::QueryKey,
    profile: usize,
    owner: WeakEntity<Workbench>,
    editor: &mut EditorState,
    cx: &mut Context<EditorState>,
) {
    let engine = key.engine();
    editor.lsp_mut().completion_provider = Some(Rc::new(LocalCompletion {
        key,
        engine,
        profile,
        owner,
    }));
    if engine == Engine::Redis {
        editor.set_highlighter_factory(
            Rc::new(|_| Some(Box::new(RedisHighlighter(Rope::new())))),
            cx,
        );
    }
}

struct LocalCompletion {
    key: super::QueryKey,
    engine: Engine,
    profile: usize,
    owner: WeakEntity<Workbench>,
}

impl CompletionProvider for LocalCompletion {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let engine = self.engine;
        let invoked = trigger.trigger_kind == CompletionTriggerKind::INVOKED;
        if !demo::relational(engine) {
            return Task::ready(Ok(CompletionResponse::Array(suggestions(
                engine, text, offset, invoked,
            ))));
        }
        let text = text.clone();
        let owner = self.owner.clone();
        let profile = self.profile;
        let key = self.key;
        window.spawn(cx, async move |cx| {
            let items = owner
                .read_with(cx, |view, _| {
                    let source = view
                        .profiles
                        .get(profile)
                        .filter(|profile| profile.draft.engine == engine);
                    if let Some(source) = source.filter(|profile| !profile.draft.live) {
                        return suggestions(source.draft.engine, &text, offset, invoked);
                    }
                    let live = source.and_then(|p| p.completion_in(p.query_database(key)));
                    live_sql_suggestions(engine, &text, offset, invoked, live)
                })
                .unwrap_or_default();
            Ok(CompletionResponse::Array(items))
        })
    }

    fn is_completion_trigger(&self, _: usize, inserted: &str, _: &mut App) -> bool {
        inserted.len() <= 4 && inserted.chars().count() <= 1
    }
}

struct CompletionAt<'a> {
    text: &'a Rope,
    line_start: usize,
    line: String,
    column: usize,
    word: Range<usize>,
    items: Vec<CompletionItem>,
}

impl<'a> CompletionAt<'a> {
    fn new(text: &'a Rope, offset: usize, engine: Engine) -> Option<Self> {
        if offset > text.len() || !text.is_char_boundary(offset) {
            return None;
        }
        let point = text.offset_to_point(offset);
        if text.line_len(point.row) > MAX_COMPLETION_LINE_BYTES {
            return None;
        }
        let line_start = text.line_start_offset(point.row);
        let line = text.slice_line(point.row).to_string();
        let column = point.column;
        let part_of_word = |ch: char| {
            ch.is_alphanumeric()
                || ch == '_'
                || (engine == Engine::Redis && matches!(ch, ':' | '-'))
        };
        let word_start = column
            - line[..column]
                .chars()
                .rev()
                .take_while(|&ch| part_of_word(ch))
                .map(char::len_utf8)
                .sum::<usize>();
        let word_end = column
            + line[column..]
                .chars()
                .take_while(|&ch| part_of_word(ch))
                .map(char::len_utf8)
                .sum::<usize>();
        Some(Self {
            text,
            line_start,
            line,
            column,
            word: word_start..word_end,
            items: Vec::new(),
        })
    }

    fn prefix(&self) -> &str {
        &self.line[self.word.start..self.column]
    }

    fn before_word(&self) -> &str {
        &self.line[..self.word.start]
    }

    fn matches(&self, label: &str) -> bool {
        label
            .get(..self.prefix().len())
            .is_some_and(|start| start.eq_ignore_ascii_case(self.prefix()))
    }

    fn add(&mut self, label: &str, detail: &str, kind: CompletionItemKind, replacement: &str) {
        if self.items.len() == MAX_ITEMS || !self.matches(label) {
            return;
        }
        self.offer(label, detail, kind, replacement);
    }

    fn offer(&mut self, label: &str, detail: &str, kind: CompletionItemKind, replacement: &str) {
        if self.items.len() >= MAX_ITEMS {
            return;
        }
        let start = self
            .text
            .offset_to_position(self.line_start + self.word.start);
        let end = self
            .text
            .offset_to_position(self.line_start + self.word.end);
        self.items.push(CompletionItem {
            label: label.into(),
            detail: Some(detail.into()),
            filter_text: Some(self.prefix().into()),
            kind: Some(kind),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                range: TextRange::new(start, end),
                new_text: replacement.into(),
            })),
            ..Default::default()
        });
    }

    fn words(&mut self, labels: &[&str], detail: &str, kind: CompletionItemKind) {
        for label in labels {
            self.add(label, detail, kind, label);
        }
    }
}

fn suggestions(engine: Engine, text: &Rope, offset: usize, invoked: bool) -> Vec<CompletionItem> {
    let Some(mut at) = CompletionAt::new(text, offset, engine) else {
        return Vec::new();
    };
    match engine {
        Engine::Mongo => mongo_suggestions(&mut at, invoked),
        Engine::Redis => redis_suggestions(&mut at, invoked),
        _ => sql_suggestions(engine, &mut at, invoked),
    }
    at.items
}

fn sql_suggestions(engine: Engine, at: &mut CompletionAt<'_>, invoked: bool) {
    let before = at.before_word();
    if in_sql_literal_or_comment(before, engine) {
        return;
    }
    let previous = before.split_ascii_whitespace().last();
    if previous
        .is_some_and(|word| word.eq_ignore_ascii_case("FROM") || word.eq_ignore_ascii_case("JOIN"))
    {
        at.words(
            &["customers", "customers_large"],
            "Sample table",
            CompletionItemKind::CLASS,
        );
        return;
    }
    if at.prefix().is_empty() && !invoked {
        return;
    }
    let at_statement_start = before.trim().is_empty() || before.trim_end().ends_with(';');
    at.add(
        "SELECT",
        "SQL keyword",
        CompletionItemKind::KEYWORD,
        "SELECT",
    );
    if at_statement_start {
        at.add(
            "SELECT · sample rows",
            "Snippet",
            CompletionItemKind::SNIPPET,
            engine.editor().2,
        );
    }
    sql_keywords(engine, at);
    let fixture = demo::fixture(engine);
    at.words(fixture.headers, "Sample column", CompletionItemKind::FIELD);
}

fn live_sql_suggestions(
    engine: Engine,
    text: &Rope,
    offset: usize,
    invoked: bool,
    live: Option<(&[Object], &CompletionColumns)>,
) -> Vec<CompletionItem> {
    let Some(mut at) = CompletionAt::new(text, offset, engine) else {
        return Vec::new();
    };
    if !schema::complete(engine, &mut at, invoked, live) && (invoked || !at.prefix().is_empty()) {
        at.add(
            "SELECT",
            "SQL keyword",
            CompletionItemKind::KEYWORD,
            "SELECT",
        );
        sql_keywords(engine, &mut at);
    }
    at.items
}

fn sql_keywords(engine: Engine, at: &mut CompletionAt<'_>) {
    let dialect_keyword = if engine == Engine::SqlServer {
        "TOP"
    } else {
        "LIMIT"
    };
    at.words(
        &[dialect_keyword],
        engine.name(),
        CompletionItemKind::KEYWORD,
    );
    at.words(SQL_KEYWORDS, "SQL keyword", CompletionItemKind::KEYWORD);
    let prefix = at.prefix();
    if at.items.is_empty()
        && (3..=10).contains(&prefix.len())
        && prefix.bytes().all(|b| b.is_ascii_alphabetic())
    {
        for candidate in [
            "SELECT",
            "WHERE",
            "FROM",
            "JOIN",
            "HAVING",
            "ORDER",
            "GROUP",
            "DISTINCT",
            "OFFSET",
            dialect_keyword,
        ] {
            if one_typo(at.prefix().as_bytes(), candidate.as_bytes()) {
                at.offer(
                    candidate,
                    "Correct spelling",
                    CompletionItemKind::KEYWORD,
                    candidate,
                );
            }
        }
    }
    if at.prefix().is_empty()
        && at
            .before_word()
            .split_whitespace()
            .last()
            .is_some_and(|word| {
                word.eq_ignore_ascii_case("GROUP") || word.eq_ignore_ascii_case("ORDER")
            })
    {
        at.items.clear();
        at.add("BY", "Complete clause", CompletionItemKind::KEYWORD, "BY");
    }
}

// ASCII keywords only. Compare one missing, extra, substituted or transposed letter.
fn one_typo(a: &[u8], b: &[u8]) -> bool {
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let n = a
        .iter()
        .zip(b)
        .take_while(|(x, y)| x.eq_ignore_ascii_case(y))
        .count();
    let (a, b) = (&a[n..], &b[n..]);
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Greater => a[1..].eq_ignore_ascii_case(b),
        std::cmp::Ordering::Less => a.eq_ignore_ascii_case(&b[1..]),
        std::cmp::Ordering::Equal => {
            !a.is_empty()
                && (a[1..].eq_ignore_ascii_case(&b[1..])
                    || (a.len() > 1
                        && a[0].eq_ignore_ascii_case(&b[1])
                        && a[1].eq_ignore_ascii_case(&b[0])
                        && a[2..].eq_ignore_ascii_case(&b[2..])))
        }
    }
}

fn in_sql_literal_or_comment(before: &str, engine: Engine) -> bool {
    let mut chars = before.chars().peekable();
    let mut delimiter = None;
    while let Some(ch) = chars.next() {
        if let Some(end) = delimiter {
            if end == '*' && ch == '*' && chars.peek() == Some(&'/') {
                chars.next();
                delimiter = None;
            } else if end != '*' && ch == end {
                delimiter = None;
            } else if end != '*' && engine == Engine::Mysql && ch == '\\' {
                chars.next();
            }
            continue;
        }
        delimiter = match ch {
            '\'' | '"' => Some(ch),
            '`' if engine == Engine::Mysql || engine == Engine::Sqlite => Some('`'),
            '[' if engine == Engine::SqlServer || engine == Engine::Sqlite => Some(']'),
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                Some('*')
            }
            '-' if chars.peek() == Some(&'-') => return true,
            '#' if engine == Engine::Mysql => return true,
            _ => None,
        };
    }
    delimiter.is_some()
}

fn native_spelling(at: &mut CompletionAt<'_>, words: &[&str]) {
    if !at.items.is_empty()
        || !(3..=12).contains(&at.prefix().len())
        || !at.prefix().bytes().all(|b| b.is_ascii_alphabetic())
    {
        return;
    }
    for word in words {
        if one_typo(at.prefix().as_bytes(), word.as_bytes()) {
            at.offer(word, "Correct spelling", CompletionItemKind::KEYWORD, word);
        }
    }
}

fn redis_suggestions(at: &mut CompletionAt<'_>, invoked: bool) {
    let before = at.before_word().trim();
    if before.eq_ignore_ascii_case("GET") || before.eq_ignore_ascii_case("TYPE") {
        at.words(&["demo:greeting"], "Sample key", CompletionItemKind::VALUE);
    } else if before.is_empty() && (!at.prefix().is_empty() || invoked) {
        at.add("GET", "Redis command", CompletionItemKind::KEYWORD, "GET");
        at.add(
            "GET · sample value",
            "Snippet",
            CompletionItemKind::SNIPPET,
            Engine::Redis.editor().2,
        );
        at.add("TYPE", "Redis command", CompletionItemKind::KEYWORD, "TYPE");
        native_spelling(at, &["GET", "TYPE"]);
    }
}

fn mongo_suggestions(at: &mut CompletionAt<'_>, invoked: bool) {
    let before = at.before_word().trim();
    if at.line_start == 0
        && before.is_empty()
        && at.text.lines_len() == 1
        && at.line[at.word.end..].trim().is_empty()
        && (!at.prefix().is_empty() || invoked)
    {
        at.add(
            "find · sample customers",
            "Snippet",
            CompletionItemKind::SNIPPET,
            Engine::Mongo.editor().2,
        );
        if at.items.is_empty() && one_typo(at.prefix().as_bytes(), b"find") {
            at.offer(
                "find · sample customers",
                "Correct spelling",
                CompletionItemKind::SNIPPET,
                Engine::Mongo.editor().2,
            );
        }
        return;
    }

    // Match the native editor's JSON input format. Quotes added by the editor
    // remain in place because the replacement range covers only the current word.
    let Some(before_quote) = before.strip_suffix('"') else {
        return;
    };
    let before_quote = before_quote.trim_end();
    if before_quote.ends_with("\"collection\":") {
        at.words(
            &["customers"],
            "Sample collection",
            CompletionItemKind::CLASS,
        );
    } else if before_quote.ends_with("\"projection\": [")
        || before_quote.ends_with("\"projection\":[")
    {
        at.words(
            &["name", "active"],
            "Sample field",
            CompletionItemKind::FIELD,
        );
    } else if before_quote.is_empty() || before_quote.ends_with('{') || before_quote.ends_with(',')
    {
        at.words(
            &["collection", "projection", "limit"],
            "Find property",
            CompletionItemKind::PROPERTY,
        );
        native_spelling(at, &["collection", "projection", "limit"]);
    }
}

struct RedisHighlighter(Rope);

impl InputHighlighter for RedisHighlighter {
    fn language(&self) -> SharedString {
        "text".into()
    }

    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        self.0 = text.clone();
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        if range.is_empty() {
            return Vec::new();
        }
        let rows = self.0.offset_to_point(range.start).row..=self.0.offset_to_point(range.end).row;
        let mut styles = Vec::new();
        let mut position = range.start;
        for row in rows {
            let offset = self.0.line_start_offset(row);
            let line: String = self.0.slice_line(row).chars().take(256).collect();
            for (token, style) in redis_tokens(&line) {
                let start = (offset + token.start).max(range.start);
                let end = (offset + token.end).min(range.end);
                if start >= end {
                    continue;
                }
                if start > position {
                    styles.push((position..start, HighlightStyle::default()));
                }
                styles.push((start..end, resolver.style(style).unwrap_or_default()));
                position = end;
            }
        }
        if position < range.end {
            styles.push((position..range.end, HighlightStyle::default()));
        }
        styles
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

fn redis_tokens(line: &str) -> Vec<(Range<usize>, &'static str)> {
    let content = line.trim_start_matches([' ', '\t']);
    let command = content.split_ascii_whitespace().next().unwrap_or_default();
    if !REDIS_COMMANDS
        .iter()
        .any(|name| name.eq_ignore_ascii_case(command))
    {
        return Vec::new();
    }
    let command_start = line.len() - content.len();
    let command_end = command_start + command.len();
    let mut tokens = vec![(command_start..command_end, "keyword")];
    let key = line[command_end..].trim_start_matches([' ', '\t']);
    let token_length = redis_argument_len(key);
    if token_length > 0 {
        let start = line.len() - key.len();
        tokens.push((start..start + token_length, "string"));
    }
    tokens
}

fn redis_argument_len(argument: &str) -> usize {
    if !matches!(argument.as_bytes().first(), Some(b'\'' | b'"')) {
        return argument.split_ascii_whitespace().next().map_or(0, str::len);
    }
    let quote = argument.as_bytes()[0];
    let mut escaped = false;
    for (index, byte) in argument.bytes().enumerate().skip(1) {
        if !escaped && byte == quote {
            return index + 1;
        }
        escaped = !escaped && byte == b'\\';
    }
    argument.trim_end_matches(['\r', '\n']).len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(engine: Engine, input: &str, offset: usize) -> Vec<CompletionItem> {
        suggestions(engine, &Rope::from(input), offset, false)
    }

    fn text_edit(item: &CompletionItem) -> &TextEdit {
        let Some(CompletionTextEdit::Edit(edit)) = &item.text_edit else {
            panic!("Completion should include an explicit replacement range");
        };
        edit
    }

    #[test]
    fn corrects_keywords_without_touching_values() {
        for (source, expected) in [
            ("SELETC", "SELECT"),
            ("SELCT", "SELECT"),
            ("SELECT x FORM", "FROM"),
            ("SELECT x ORDER ", "BY"),
        ] {
            let items = live_sql_suggestions(
                Engine::Sqlite,
                &Rope::from(source),
                source.len(),
                true,
                None,
            );
            assert_eq!(text_edit(&items[0]).new_text, expected);
        }
        for source in ["SELECT 'SELCT", "-- SELCT", "SELECT /* SELCT"] {
            assert!(
                live_sql_suggestions(
                    Engine::Sqlite,
                    &Rope::from(source),
                    source.len(),
                    true,
                    None
                )
                .is_empty()
            );
        }
    }

    #[test]
    fn sql_completion_matches_case_and_replaces_the_whole_word() {
        for engine in [
            Engine::Postgres,
            Engine::SqlServer,
            Engine::Mysql,
            Engine::Sqlite,
        ] {
            let items = list(engine, "sElect FROM customers", 2);
            assert_eq!(items[0].label, "SELECT");
            assert_eq!(text_edit(&items[0]).range.end.character, 6);
            assert_eq!(text_edit(&items[1]).new_text, engine.editor().2);
            assert_eq!(items[1].kind, Some(CompletionItemKind::SNIPPET));
        }
        assert!(list(Engine::Postgres, "-- SE", 5).is_empty());
        assert!(list(Engine::Postgres, "SELECT 'SE", 10).is_empty());
        assert!(list(Engine::Postgres, "/* SE", 5).is_empty());
    }

    #[test]
    fn sql_completion_uses_dialect_and_sample_context() {
        assert_eq!(list(Engine::SqlServer, "SELECT TO", 9)[0].label, "TOP");
        assert!(list(Engine::SqlServer, "SELECT LI", 9).is_empty());
        assert_eq!(
            list(Engine::Mysql, "SELECT * FROM cus", 17)[0].label,
            "customers"
        );
        assert_eq!(list(Engine::Sqlite, "SELECT * FROM ", 14).len(), 2);
    }

    #[test]
    fn live_completion_without_a_catalog_keeps_keywords_and_drops_demo_objects() {
        let live = |text: &str| {
            live_sql_suggestions(Engine::Postgres, &Rope::from(text), text.len(), true, None)
        };
        assert_eq!(
            live("SE")
                .iter()
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            ["SELECT"]
        );
        assert!(live("SELECT * FROM cus").is_empty());
    }

    #[test]
    fn native_spelling_only_corrects_commands_or_properties() {
        assert_eq!(list(Engine::Redis, "tyep", 4)[0].label, "TYPE");
        assert!(list(Engine::Redis, "GET tyep", 8).is_empty());
        assert_eq!(list(Engine::Mongo, r#"{"limti"#, 7)[0].label, "limit");
        assert!(list(Engine::Mongo, r#"{"collection":"limti"#, 20).is_empty());
    }

    #[test]
    fn non_sql_completion_uses_the_case_insensitive_command_or_json_context() {
        let redis = list(Engine::Redis, "ge", 2);
        assert_eq!(redis[0].label, "GET");
        assert_eq!(text_edit(&redis[1]).new_text, Engine::Redis.editor().2);
        assert_eq!(
            list(Engine::Redis, "GET demo:", 9)[0].label,
            "demo:greeting"
        );
        let mongo = list(Engine::Mongo, "fi", 2);
        assert_eq!(text_edit(&mongo[0]).new_text, Engine::Mongo.editor().2);
        assert_eq!(list(Engine::Mongo, "  \"co\"", 5)[0].label, "collection");
        assert_eq!(
            list(Engine::Mongo, "  \"collection\": \"cus\"", 20)[0].label,
            "customers"
        );
        assert!(list(Engine::Redis, "SEL", 3).is_empty());
    }

    #[test]
    fn redis_highlights_a_known_command_and_key_with_separate_styles() {
        assert_eq!(
            redis_tokens("  get demo:héllo"),
            vec![(2..5, "keyword"), (6..17, "string")]
        );
        assert_eq!(
            redis_tokens(r#"GET "two words""#),
            vec![(0..3, "keyword"), (4..15, "string")]
        );
        assert!(redis_tokens("getter key").is_empty());
    }

    #[test]
    fn completion_ignores_invalid_offsets_and_long_lines() {
        assert!(list(Engine::Postgres, "é", 1).is_empty());
        assert!(
            list(
                Engine::Postgres,
                &"s".repeat(MAX_COMPLETION_LINE_BYTES + 1),
                1
            )
            .is_empty()
        );
    }

    #[test]
    fn redis_styles_cover_visible_ranges_across_line_boundaries() {
        struct Resolver;
        impl HighlightStyleResolver for Resolver {
            fn style(&self, name: &str) -> Option<HighlightStyle> {
                let color = match name {
                    "keyword" => 0x8bb7ff,
                    "string" => 0x8bcc99,
                    _ => return None,
                };
                Some(HighlightStyle {
                    color: Some(gpui_kit::rgb(color).into()),
                    ..Default::default()
                })
            }
        }
        let highlighter = RedisHighlighter(Rope::from("GET key\nGET other"));
        let styles = highlighter.styles(&(1..13), &Resolver);
        assert_eq!(
            styles
                .iter()
                .map(|(range, _)| range.clone())
                .collect::<Vec<_>>(),
            vec![1..3, 3..4, 4..7, 7..8, 8..11, 11..12, 12..13]
        );
        assert_ne!(styles[0].1.color, styles[2].1.color);
        assert_eq!(styles[5].1, HighlightStyle::default());
    }
}
