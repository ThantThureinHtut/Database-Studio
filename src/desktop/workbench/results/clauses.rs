//! Local grid expressions. Nothing typed here goes to a database.
use super::{
    sort::{Direction, Sort},
    *,
};
use gpui_kit::component::Icon;
use std::cmp::Ordering;

#[derive(Clone)]
enum Test {
    IsNull(bool),
    Compare(&'static str, Cell),
    Like(String, bool, bool),
}
#[derive(Clone)]
pub(super) struct Condition {
    column: usize,
    kind: &'static str,
    test: Test,
}

impl Condition {
    pub(super) fn matches(&self, cell: impl FnOnce(usize) -> Cell) -> bool {
        let value = cell(self.column);
        match &self.test {
            Test::IsNull(yes) => value.is_none() == *yes,
            _ if value.is_none() => false,
            Test::Like(text, left, right) => {
                let value = value.unwrap().to_lowercase();
                match (left, right) {
                    (true, true) => value.contains(text),
                    (true, false) => value.ends_with(text),
                    (false, true) => value.starts_with(text),
                    _ => value == *text,
                }
            }
            Test::Compare(op, expected) => {
                let order = sort::compare_cells(self.kind, value, expected.clone());
                match *op {
                    "=" => order == Ordering::Equal,
                    "!=" | "<>" => order != Ordering::Equal,
                    ">" => order.is_gt(),
                    "<" => order.is_lt(),
                    ">=" => order.is_ge(),
                    _ => order.is_le(),
                }
            }
        }
    }
}

type Parsed<T> = Result<T, &'static str>;
fn word<'a>(s: &'a str, w: &str) -> Option<&'a str> {
    let s = s.trim_start();
    if !s.get(..w.len())?.eq_ignore_ascii_case(w) {
        return None;
    }
    let tail = &s[w.len()..];
    (tail.is_empty() || tail.starts_with(char::is_whitespace)).then(|| tail.trim_start())
}
fn token(s: &str, literal: bool) -> Parsed<(String, &str)> {
    let s = s.trim_start();
    let first = s.chars().next().ok_or("Enter a column or value.")?;
    if (literal && first == '\'') || (!literal && matches!(first, '"' | '[' | '`')) {
        let close = if first == '[' { ']' } else { first };
        let mut tail = &s[1..];
        let mut text = String::new();
        loop {
            let (part, next) = tail
                .split_once(close)
                .ok_or("Close the quoted name or value.")?;
            text.push_str(part);
            if let Some(rest) = next.strip_prefix(close) {
                text.push(close);
                tail = rest;
            } else {
                return Ok((text, next.trim_start()));
            }
        }
    }
    let end = s
        .find(|c: char| c.is_whitespace() || ",<>=!".contains(c))
        .unwrap_or(s.len());
    let raw = &s[..end];
    if raw.is_empty()
        || !raw
            .chars()
            .all(|c| c.is_alphanumeric() || "_.$+-".contains(c))
    {
        return Err("Quote text values with single quotes.");
    }
    Ok((raw.into(), s[end..].trim_start()))
}
fn column<'a>(s: &'a str, cols: &[Column]) -> Parsed<(usize, &'a str)> {
    let (name, tail) = token(s, false)?;
    let mut found = cols
        .iter()
        .enumerate()
        .filter(|(_, c)| c.name.eq_ignore_ascii_case(&name));
    let i = found.next().ok_or("Use a column from this grid.")?.0;
    if found.next().is_some() {
        return Err("Duplicate column name. Use the header control.");
    }
    Ok((i, tail))
}
fn parse(mut s: &str, mut order: &str, cols: &[Column]) -> Parsed<(Vec<Condition>, Vec<Sort>)> {
    let mut conditions = vec![];
    let mut sorts = vec![];
    if s.len() + order.len() > 2048 {
        return Err("Use a shorter filter or sort.");
    }
    s = s.trim();
    order = order.trim();
    if !s.is_empty() {
        loop {
            if conditions.len() >= 12 {
                return Err("Use up to 12 conditions.");
            }
            let (i, tail) = column(s, cols)?;
            let kind = cols[i].data_type;
            let test = if let Some(t) = word(tail, "is") {
                let negative = word(t, "not");
                s = word(negative.unwrap_or(t), "null").ok_or("Use IS NULL or IS NOT NULL.")?;
                Test::IsNull(negative.is_none())
            } else if let Some(t) = word(tail, "like") {
                let (v, rest) = token(t, true)?;
                s = rest;
                let pattern = v.trim_matches('%');
                if pattern.contains(['%', '_']) {
                    return Err("Use % only at the start or end of a LIKE value.");
                }
                Test::Like(pattern.to_lowercase(), v.starts_with('%'), v.ends_with('%'))
            } else {
                let op = ["<>", "!=", ">=", "<=", "=", ">", "<"]
                    .into_iter()
                    .find(|op| tail.starts_with(op))
                    .ok_or("Use =, <>, <, >, LIKE or IS NULL.")?;
                let value = tail[op.len()..].trim_start();
                let (v, rest) = token(value, true)?;
                if v.eq_ignore_ascii_case("null") && !value.starts_with('\'') {
                    return Err("Use IS NULL or IS NOT NULL.");
                }
                s = rest;
                if !sort::valid_literal(kind, &v) {
                    return Err("Enter a valid number or Boolean for this column.");
                }
                Test::Compare(op, Some(v.into()))
            };
            conditions.push(Condition {
                column: i,
                kind,
                test,
            });
            if s.is_empty() {
                break;
            }
            s = word(s, "and")
                .ok_or("Join filters with AND. Example: id > 1 AND name LIKE 'S%'.")?;
        }
    }
    if !order.is_empty() {
        loop {
            let (column, tail) = column(order, cols)?;
            if sorts.len() >= 4 || sorts.iter().any(|s: &Sort| s.column == column) {
                return Err("Use up to four different sort columns.");
            }
            let (d, rest) = tail
                .split_once(',')
                .map_or((tail, None), |(d, r)| (d, Some(r)));
            let direction = match d.trim().to_ascii_lowercase().as_str() {
                "" | "asc" => Direction::Ascending,
                "desc" => Direction::Descending,
                _ => return Err("Use a column name followed by ASC or DESC."),
            };
            sorts.push(Sort { column, direction });
            if let Some(next) = rest {
                order = next
            } else {
                break;
            }
        }
    }
    Ok((conditions, sorts))
}

#[derive(Default, Clone)]
pub(super) struct Bar {
    pub conditions: Vec<Condition>,
    pub extra: Vec<Sort>,
    pub hidden: bool,
    pub predicate: String,
    fields: Option<[Entity<InputState>; 2]>,
    pub error: Option<&'static str>,
}
impl Bar {
    pub fn focused(&self, window: &Window, cx: &App) -> bool {
        self.fields.as_ref().is_some_and(|fields| {
            fields
                .iter()
                .any(|f| f.read(cx).focus_handle(cx).is_focused(window))
        })
    }
    pub fn reset_inputs(&mut self) {
        self.fields = None;
        self.error = None;
    }
}
impl ResultsView {
    pub(super) fn order_label(&self) -> String {
        self.sort
            .iter()
            .chain(self.bar.extra.iter())
            .map(|sort| {
                let name = &self.columns[sort.column].name;
                let id = if name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    name.to_string()
                } else {
                    format!("\"{}\"", name.replace('"', "\"\""))
                };
                format!(
                    "{} {}",
                    id,
                    if sort.direction == Direction::Ascending {
                        "ASC"
                    } else {
                        "DESC"
                    }
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
    fn apply_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_sort.is_some() || self.editing.is_some() {
            return;
        }
        let Some([filter, sort]) = &self.bar.fields else {
            return;
        };
        let filter = filter.read(cx).value().to_string();
        match parse(&filter, &sort.read(cx).value(), &self.columns) {
            Err(e) => {
                self.bar.error = Some(e);
                cx.notify();
            }
            Ok((conditions, sorts)) => {
                self.bar.error = None;
                self.bar.predicate = filter;
                self.bar.conditions = conditions;
                let mut sorts = sorts.into_iter();
                self.sort = sorts.next();
                self.bar.extra = sorts.collect();
                self.focus.focus(window, cx);
                self.refresh_order(window, cx);
            }
        }
    }
    pub(super) fn clause_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let labels = ["WHERE", "ORDER BY"];
        let values = [self.bar.predicate.clone(), self.order_label()];
        let surface = self.grid_surface(cx);
        let fields = self.bar.fields.get_or_insert_with(|| {
            std::array::from_fn(|i| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .default_value(values[i].clone())
                        .placeholder(labels[i])
                        .validate(|s, _| s.len() <= 2048)
                })
            })
        });
        let blocked = self.pending_sort.is_some() || self.editing.is_some();
        let line = table_controls(cx)
            .bg(surface)
            .gap_0()
            .px_0()
            .flex_nowrap()
            .children(fields.iter().enumerate().map(|(i, input)| {
                let hint = if i == 0 {
                    "Filter loaded rows. Example: id >= 2 AND name LIKE 'S%'. Press Enter to apply."
                } else {
                    "Sort loaded rows. Example: name ASC, id DESC. Press Enter to apply."
                };
                hover_hint(
                    div()
                        .id(("clause", i))
                        .min_w_0()
                        .flex_1()
                        .when(i == 0, |field| field.flex_grow(1.65))
                        .flex()
                        .items_center()
                        .h(px(28.))
                        .px_2()
                        .gap_1()
                        .border_r_1()
                        .border_color(cx.theme().border)
                        .child(
                            Icon::default()
                                .path(if i == 0 { Glyph::Where } else { Glyph::Order }.path())
                                .size(px(16.))
                                .text_color(if values[i].trim().is_empty() {
                                    cx.theme().muted_foreground
                                } else {
                                    cx.theme().info
                                }),
                        )
                        .child(
                            Input::new(input)
                                .aria_label(labels[i])
                                .appearance(false)
                                .small()
                                .min_w_0()
                                .font_family(cx.theme().mono_font_family.clone())
                                .disabled(blocked),
                        )
                        .capture_key_down(cx.listener(|view, e: &KeyDownEvent, w, cx| {
                            match e.keystroke.key.as_str() {
                                "enter" => view.apply_bar(w, cx),
                                "escape" => {
                                    view.bar.reset_inputs();
                                    view.focus.focus(w, cx);
                                    cx.notify();
                                }
                                _ => return,
                            }
                            cx.stop_propagation();
                        })),
                    hint,
                    None,
                )
            }))
            .child(
                hover_hint(
                    icon_button(
                        "apply-clauses",
                        IconName::ArrowRight,
                        "Apply filter and order",
                    ),
                    "Apply to loaded rows (Enter)",
                    None,
                )
                .size(px(24.))
                .disabled(blocked)
                .on_click(cx.listener(|v, _, w, c| v.apply_bar(w, c))),
            )
            .child(
                hover_hint(
                    icon_button("reset-clauses", IconName::X, "Clear filters and sorting"),
                    "Clear filters and sorting",
                    None,
                )
                .size(px(24.))
                .disabled(blocked)
                .on_click(cx.listener(|v, _, w, c| {
                    v.bar = Bar::default();
                    v.filters.clear();
                    v.sort = None;
                    v.focus.focus(w, c);
                    v.refresh_order(w, c)
                })),
            );
        pane().flex_shrink_0().child(line).children(
            self.bar
                .error
                .map(|e| div().px_2().py_1().text_color(cx.theme().danger).child(e)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cols() -> Vec<Column> {
        ["id", "Full name"]
            .map(|s| Column {
                name: s.into(),
                width: 100.,
                data_type: if s == "id" { "INT" } else { "TEXT" },
            })
            .to_vec()
    }
    #[core::prelude::v1::test]
    fn local_clauses_handle_quoted_names_and_exact_numbers() {
        let (conditions, orders) = parse(
            "id >= 12 AND [Full name] LIKE 'O''Br%'",
            "\"Full name\" ASC, id DESC",
            &cols(),
        )
        .unwrap();
        assert!(
            conditions
                .iter()
                .all(|c| c.matches(|i| Some(["13", "O'Brien"][i].into())))
        );
        assert!(!conditions[0].matches(|_| Some("2".into())));
        assert!(!conditions[1].matches(|_| None));
        assert_eq!(orders[1].direction, Direction::Descending);
        assert!(parse("id is null", "", &cols()).unwrap().0[0].matches(|_| None));
    }
    #[core::prelude::v1::test]
    fn malformed_or_unsupported_grid_clauses_are_rejected() {
        for s in [
            "id = 1; DELETE FROM users",
            "id = xyz",
            "id = NULL",
            "id < 1 OR id > 3",
            "id=1 AND",
            "wrong IS NULL",
            "id = '",
        ] {
            assert!(parse(s, "", &cols()).is_err(), "{s}");
        }
        for s in ["id ASC,", "id, id", "id LIMIT 5", "id; DELETE"] {
            assert!(parse("", s, &cols()).is_err())
        }
    }
}
