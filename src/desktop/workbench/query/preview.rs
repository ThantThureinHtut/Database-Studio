//! Local syntax and diagram. Only an explicit data action requests a bounded read.
mod data;
mod examples;
pub(super) use examples::examples_button;
mod steps;
use super::{Engine, QuerySource, Workbench, statement};
use gpui_kit::component::{
    Sizable,
    button::{Button, ButtonVariants},
};
mod join;
use crate::desktop::{
    dialog,
    tools::{Relationships, trace::Trace},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, Rope, WindowExt, dialog::DialogEntrance, highlighter::SyntaxHighlighter,
    },
    *,
};
use std::rc::Rc;
use std::time::Duration;

#[derive(Debug, PartialEq)]
struct Step {
    title: &'static str,
    sql: String,
    hint: String,
}
#[derive(Debug)]
struct Outline {
    kind: &'static str,
    steps: Vec<Step>,
    warning: Option<&'static str>,
    trace: Option<Trace>,
}
const UNSUPPORTED: &str = "This SQL shape is outside the preview. Try one SELECT, WITH, UPDATE, DELETE or INSERT VALUES statement.";
const ONE: &str = "Select one complete statement to preview.";
const ALL: &str = "No WHERE filter. This statement could change every row in the target table.";
const CROSS: &str =
    "Every combination of rows is possible. Check the join condition and the result size.";
const MAX_STEPS: usize = 64;

fn explain(engine: Engine, text: &str) -> Result<Outline, &'static str> {
    describe(engine, text, false)
}

fn describe(engine: Engine, text: &str, sample: bool) -> Result<Outline, &'static str> {
    if !crate::desktop::demo::relational(engine) {
        return Err(UNSUPPORTED);
    }
    let batch = statement::split(engine, text).map_err(|_| ONE)?;
    let [sql] = batch.as_slice() else {
        return Err(ONE);
    };
    // Use the same scoped tree for both diagram and read admission when the
    // generic highlighter cannot represent the engine's complete syntax.
    let validated = crate::desktop::live_catalog::server_select::preview::Plan::parse(engine, sql);
    if let Ok(plan) = &validated
        && let Some(query) = plan.statement()
        && (query.blocks > 1 || query.advanced)
        && (sample || engine != Engine::Sqlite || !query.advanced)
    {
        return join::advanced(engine, sql, plan, query).ok_or(UNSUPPORTED);
    }
    // The generic grammar accepts a dangling FROM as a column name.
    let body = sql.trim_end_matches(';');
    let tokens = statement::preview_tokens(engine, body).ok_or(ONE)?;
    if tokens
        .first()
        .is_some_and(|t| t.text.eq_ignore_ascii_case("select"))
        && tokens
            .get(1)
            .is_some_and(|t| t.text.eq_ignore_ascii_case("from"))
    {
        return Err("Name the columns to return before FROM.");
    }
    // The generic grammar reads TOP (25) id as an aliased function. Mask the
    // numeric modifier for local syntax only, preserving original SQL byte offsets.
    let mut syntax = sql.clone();
    if engine == Engine::SqlServer {
        for (i, token) in tokens.iter().enumerate() {
            // Treat bracketed identifiers as single identifiers in the generic
            // tree. Labels and the data planner always read the original text.
            if token.text.starts_with('[') {
                syntax.replace_range(token.range.clone(), &"x".repeat(token.range.len()));
            }
            if !token.text.eq_ignore_ascii_case("select") {
                continue;
            }
            let mut next = i + 1;
            if tokens
                .get(next)
                .is_some_and(|t| t.text.eq_ignore_ascii_case("distinct"))
            {
                next += 1;
            }
            let Some(top) = tokens
                .get(next)
                .filter(|t| t.text.eq_ignore_ascii_case("top"))
            else {
                continue;
            };
            let suffix = &sql[top.range.end..];
            let number = suffix.trim_start();
            let literal = number.strip_prefix('(').unwrap_or(number).trim_start();
            let digits = literal.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return Err(UNSUPPORTED);
            }
            let mut rest = &literal[digits..];
            if number.starts_with('(') {
                rest = rest.trim_start().strip_prefix(')').ok_or(UNSUPPORTED)?;
            }
            let range = top.range.start..sql.len() - rest.len();
            syntax.replace_range(range.clone(), &" ".repeat(range.len()));
        }
    }
    let mut grammar = SyntaxHighlighter::new(engine.editor().1);
    if !grammar.update(
        None,
        &Rope::from(syntax.as_str()),
        Some(Duration::from_millis(20)),
    ) {
        return Err(UNSUPPORTED);
    }
    let tree = grammar.tree().ok_or(UNSUPPORTED)?;
    if tree.root_node().has_error() {
        return Err(
            "The local parser could not read this statement. Check the syntax or try a simpler selection.",
        );
    }
    let mut cursor = tree.walk();
    let mut kind = None;
    let mut steps = Vec::new();
    let mut projection = None;
    let mut filter = false;
    let mut wildcard = false;
    let mut sources = 0;
    let mut joined = false;
    let mut bindings = vec![];
    let mut outputs = vec![];
    let mut warning = None;
    let mut inserted = false;
    loop {
        let node = cursor.node();
        let parent = node.parent().map(|p| p.kind()).unwrap_or_default();
        let raw = &sql[node.byte_range()];
        let step = |title, hint: &str| Step {
            title,
            sql: raw.to_string(),
            hint: hint.to_owned(),
        };
        match node.kind() {
            "cte" | "subquery" => return join::nested(engine, sql, &grammar),
            "relation" if node.named_child(0).is_some_and(|n| n.kind() == "subquery") => {
                return join::nested(engine, sql, &grammar);
            }
            "set_operation" | "lateral_join" | "lateral_cross_join" | "pivot" | "unpivot"
            | "window_clause" | "qualify" | "keyword_replace" | "keyword_conflict"
            | "keyword_duplicate" | "keyword_overwrite" | "keyword_ignore" => {
                return Err(UNSUPPORTED);
            }
            "select" | "delete" | "insert" | "update" => {
                if parent != "statement" || kind.replace(node.kind()).is_some() {
                    return Err(UNSUPPORTED);
                }
                if node.kind() == "select" {
                    projection = Some(step("Result columns", "One column per expression."));
                }
            }
            "keyword_into" if kind != Some("insert") => return Err(UNSUPPORTED),
            "all_fields"
                if parent == "term"
                    && node
                        .parent()
                        .and_then(|p| p.parent())
                        .is_some_and(|p| p.kind() == "select_expression") =>
            {
                wildcard = true
            }
            "field" if parent == "term" && kind == Some("select") => {
                if let Some(column) = node.child_by_field_name("name") {
                    let qualifier = node
                        .named_child(0)
                        .filter(|n| n.kind() == "object_reference")
                        .map(|n| &sql[n.byte_range()]);
                    let alias = node
                        .parent()
                        .and_then(|n| n.child_by_field_name("alias"))
                        .map(|n| &sql[n.byte_range()]);
                    outputs.push((qualifier, &sql[column.byte_range()], alias));
                }
            }
            "relation" => {
                let table = node
                    .named_child(0)
                    .filter(|n| n.kind() == "object_reference")
                    .ok_or(UNSUPPORTED)?;
                let qualifier = node
                    .child_by_field_name("alias")
                    .or_else(|| table.child_by_field_name("name"))
                    .ok_or(UNSUPPORTED)?;
                bindings.push((&sql[qualifier.byte_range()], &sql[table.byte_range()]));
                if parent == "update" {
                    if sources > 0 {
                        return Err(UNSUPPORTED);
                    }
                    sources += 1;
                    steps.push(step(
                        "Update rows in",
                        "Matching rows may change. Check each assignment below.",
                    ));
                } else if parent == "from" {
                    if kind != Some("select") {
                        return Err(UNSUPPORTED);
                    }
                    sources += 1;
                    if sources > 1 {
                        warning = Some(CROSS);
                    }
                    steps.push(step(
                        if sources == 1 {
                            "Start with"
                        } else {
                            "Combine with"
                        },
                        "",
                    ));
                }
            }
            "object_reference" if parent == "from" && kind == Some("delete") => {
                steps.push(step(
                    "Delete rows from",
                    "Every matching row is a possible deletion.",
                ));
            }
            "object_reference" if parent == "insert" => {
                steps.push(step("Insert into", "New rows may be added to this table."));
            }
            "keyword_values" if parent == "insert" => inserted = true,
            "list" if parent == "insert" => {
                steps.push(if inserted {
                    step("Values to add", "Values follow the target column order.")
                } else {
                    step(
                        "Target columns",
                        "Each value maps to a column in this order.",
                    )
                });
            }
            "assignment" if parent == "update" => steps.push(step(
                "Set column",
                "The expression on the right gives the new value.",
            )),
            "join" | "cross_join" => {
                if parent != "from" || kind != Some("select") {
                    return Err(UNSUPPORTED);
                }
                joined = true;
                let has = |name| {
                    (0..node.named_child_count())
                        .any(|i| node.named_child(i as u32).is_some_and(|c| c.kind() == name))
                };
                let (title, hint) = if node.kind() == "cross_join" {
                    warning = Some(CROSS);
                    (
                        "Cross join",
                        "Pair each row on the left with every row on the right.",
                    )
                } else if has("keyword_natural") {
                    return Err(UNSUPPORTED);
                } else if has("keyword_left") {
                    (
                        "Left join",
                        "All left rows. Missing right values become NULL.",
                    )
                } else if has("keyword_right") {
                    (
                        "Right join",
                        "Keep every row from the right. Missing left values become NULL.",
                    )
                } else if has("keyword_full") {
                    (
                        "Full join",
                        "Keep rows from both sides. Missing values become NULL.",
                    )
                } else {
                    (
                        "Inner join",
                        "Matching rows only. Multiple matches can repeat a row.",
                    )
                };
                steps.push(step(title, hint));
            }
            "where" => {
                filter = true;
                steps.push(step(
                    "Filter rows",
                    "Keeps rows where this condition is true.",
                ));
            }
            "group_by" => steps.push(step(
                "Group rows",
                "Summaries such as COUNT or SUM are calculated per group.",
            )),
            "having" => steps.push(step(
                "Filter groups",
                "Only groups passing this test remain.",
            )),
            "order_by" => steps.push(step("Sort", "ASC sorts upward and DESC sorts downward.")),
            "limit" => steps.push(step("Limit rows", "Caps the number of rows returned.")),
            "returning" => steps.push(step(
                "Return columns",
                "These values are requested from changed rows.",
            )),
            _ => {}
        }
        if steps.len() >= MAX_STEPS {
            return Err(UNSUPPORTED);
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                let kind = kind.ok_or(UNSUPPORTED)?;
                if matches!(kind, "update" | "delete") && !filter {
                    warning = Some(ALL);
                }
                if kind == "insert" && !inserted {
                    return Err(UNSUPPORTED);
                }
                if let Some(mut result) = projection {
                    if wildcard {
                        result.hint = "* requests all available columns. An alias before .* limits it to that source.".into();
                    } else {
                        // Resolve only direct fields with a unique source. Never guess unqualified join columns.
                        let mut fields = vec![];
                        for (qualifier, name, alias) in outputs {
                            let mut matches = bindings
                                .iter()
                                .filter(|(binding, _)| qualifier.is_none_or(|q| q == *binding));
                            if let Some((binding, table)) = matches.next()
                                && matches.next().is_none()
                            {
                                let mut field = format!("{table}.{name}");
                                if bindings.iter().filter(|(_, t)| t == table).count() > 1 {
                                    field.push_str(&format!(" ({binding})"));
                                }
                                if let Some(alias) = alias {
                                    field.push_str(&format!(" as {alias}"));
                                }
                                fields.push(field);
                            }
                        }
                        if !fields.is_empty() {
                            result.hint = format!("Direct columns from {}", fields.join(", "));
                        }
                    }
                    steps.push(result);
                }
                if steps.is_empty() {
                    return Err(UNSUPPORTED);
                }
                let mut trace = (kind == "select" && sources > 0)
                    .then(|| join::parse(engine, sql, &grammar).map(|p| p.0))
                    .flatten();
                if joined
                    && let Some(t) = &mut trace
                    && let Some(query) = validated.as_ref().ok().and_then(|p| p.statement())
                    && query.blocks == 1
                    && t.blocks.len() == 1
                    && query.root.inputs.len() == t.sources.len()
                {
                    t.blocks[0].join_inputs = query
                        .root
                        .inputs
                        .iter()
                        .enumerate()
                        .skip(1)
                        .map(|(i, input)| (i, input.id))
                        .collect();
                }
                if joined && trace.is_none() {
                    warning.get_or_insert(
                        "The JOIN diagram is unavailable for this syntax. Check the SQL steps.",
                    );
                }
                return Ok(Outline {
                    kind,
                    steps,
                    warning,
                    trace,
                });
            }
        }
    }
}

impl Workbench {
    pub(super) fn preview_query(
        &self,
        source: QuerySource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_preview(source, None, window, cx);
    }

    fn open_preview(
        &self,
        source: QuerySource,
        example: Option<(&'static str, &'static str)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.query_document(source) else {
            return;
        };
        let engine = source.key.engine();
        if !crate::desktop::demo::relational(engine)
            || draft.waiting_for_linked_file()
            || draft.file.busy()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let editor = draft.editor.read(cx);
        let range = editor.selected_range();
        let (scope, range) = if range.is_empty() {
            ("Whole editor", 0..editor.text().len())
        } else {
            ("Selection", range)
        };
        let mut text = String::new();
        if example.is_some() && self.profiles[source.profile].draft.live {
            return;
        }
        let scope = example.map_or(scope, |(name, _)| name);
        let result = if let Some((_, sql)) = example {
            text = sql.to_owned();
            describe(engine, &text, true)
        } else if range.len() > super::policy::MAX_QUERY_BYTES {
            Err("Highlight a single statement of up to 4 KiB.")
        } else {
            text = editor.text().slice(range).to_string();
            if self.profiles[source.profile].draft.allows_sql_changes()
                && crate::desktop::live_catalog::server_select::mutation::candidate(&text)
                && crate::desktop::live_catalog::server_select::mutation::Statement::parse(
                    engine, &text,
                )
                .is_ok()
            {
                self.review_sql_change(source, text, false, window, cx);
                return;
            }
            if self.profiles[source.profile].draft.live {
                explain(engine, &text)
            } else {
                describe(engine, &text, true)
            }
        };
        let mut title = "SQL preview".to_owned();
        let mut read = None;
        let profile = &self.profiles[source.profile];
        let mode = match (profile.draft.live, profile.draft.session.environment) {
            (false, _) => "Sample data",
            (true, crate::desktop::profile::Environment::Production) => "Live · Production",
            (true, _) => "Live",
        };
        let context = format!(
            "{}   ·   {}{}   ·   {mode}   ·   {scope}   ·   Read only",
            profile.draft.value(crate::desktop::profile::Field::Name),
            engine.name(),
            if profile.draft.live && crate::desktop::live_catalog::location::network_sql(engine) {
                format!("   ·   {}", profile.destination_label(source.key))
            } else {
                String::new()
            }
        );
        let mut rows = Vec::new();
        let mut reads = vec![];
        let mut diagram = None;
        let warning = match result {
            Ok(plan) => {
                reads = steps::targets(&plan);
                let mut targets = vec![];
                if let Some(trace) = &plan.trace {
                    if trace.order.is_empty() {
                        let mut sources = trace.sources.iter().enumerate();
                        for step in &plan.steps {
                            let next = if matches!(step.title, "Start with" | "Combine with")
                                || step.title.ends_with(" join")
                            {
                                sources.next().map(|(i, s)| (i, s.table.clone()))
                            } else {
                                None
                            };
                            targets.push(next);
                        }
                    } else {
                        for id in &trace.order {
                            targets.push(trace.derived.iter().find_map(|(&i, owner)| {
                                (owner == id).then(|| (i, trace.sources[i].table.clone()))
                            }));
                        }
                    }
                }
                title = format!("SQL preview  ·  {}", plan.kind.to_uppercase());

                if let Some(mut trace) = plan.trace {
                    if let Some(pin) = &draft.destination {
                        for (i, src) in trace.sources.iter_mut().enumerate() {
                            if !trace.derived.contains_key(&i) && src.schema.is_none() {
                                src.schema = Some(pin.schema.clone());
                            }
                        }
                    }
                    let profile = &self.profiles[source.profile];
                    let owner = cx.entity();
                    diagram = Some(cx.new(|cx| {
                        let target = super::Target::profile(source.profile, engine, "SQL preview");
                        let mut view = Relationships::new(&profile.draft, target, window, cx);
                        let mut catalog = profile
                            .live_graph_in(profile.query_database(source.key))
                            .ok();
                        view.show_trace(&trace, engine, catalog.as_deref(), cx);
                        if profile.draft.live {
                            cx.observe(&owner, move |view, owner, cx| {
                                let next = owner
                                    .read(cx)
                                    .profiles
                                    .get(source.profile)
                                    .filter(|p| {
                                        p.draft.live
                                            && p.draft.engine == engine
                                            && p.query_for(source.key).is_some()
                                    })
                                    .and_then(|p| {
                                        p.live_graph_in(p.query_database(source.key)).ok()
                                    });
                                match (&catalog, &next) {
                                    (Some(a), Some(b)) if Rc::ptr_eq(a, b) => return,
                                    (None, None) => return,
                                    _ => {}
                                }
                                catalog = next;
                                view.show_trace(&trace, engine, catalog.as_deref(), cx);
                            })
                            .detach();
                        }
                        view
                    }));
                }

                if matches!(plan.kind, "select" | "update" | "delete") {
                    read = Some(data::Data::open(
                        profile,
                        source,
                        data::Statement {
                            sql: text,
                            count: plan.kind != "select",
                            example: example.is_some(),
                        },
                        (diagram.clone(), &reads),
                        window,
                        cx,
                    ));
                }
                for (idx, step) in plan.steps.into_iter().enumerate() {
                    rows.push((
                        step.title,
                        self.preferences.sql_preview(step.sql, cx),
                        step.hint,
                        targets.get(idx).cloned().flatten(),
                    ));
                }
                plan.warning
            }
            Err(reason) => Some(reason),
        };
        let focus = cx.focus_handle();
        let close = focus.clone();
        dialog::open(window, cx, move |dialog, window, cx| {
            let theme = cx.theme();
            let steps = div()
                .id("sql-preview-steps")
                .max_h(window.viewport_size().height * 0.61)
                .overflow_y_scroll()
                .children(
                    rows.iter()
                        .enumerate()
                        .map(|(i, (title, sql, hint, target))| {
                            let code = div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(sql.background(theme.muted));
                            let mut heading = div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_family(theme.mono_font_family.clone())
                                        .text_color(theme.muted_foreground)
                                        .child(format!("{:02}", i + 1)),
                                )
                                .when(target.as_ref().is_none_or(|(_, name)| name != title), |r| {
                                    r.child(div().font_weight(FontWeight::MEDIUM).child(*title))
                                })
                                .when_some(target.as_ref(), |r, (index, label)| {
                                    let color = Relationships::preview_ink(*index, cx);
                                    r.child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(color)
                                            .font_family(theme.mono_font_family.clone())
                                            .text_size(px(12.))
                                            .child(label.clone()),
                                    )
                                });
                            let mut joins = vec![];
                            if let Some(data) = read.as_ref().filter(|v| v.read(cx).available()) {
                                let mut seen = Vec::new();
                                for (n, action) in
                                    reads.iter().enumerate().filter(|(_, a)| a.step == i)
                                {
                                    if seen.contains(&action.stage) {
                                        continue;
                                    }
                                    seen.push(action.stage);
                                    let join = matches!(
                                        action.action,
                                        crate::desktop::tools::trace::Inspect::Join(_)
                                    ) && !title.ends_with(" join");
                                    let label = if join {
                                        action.label.clone()
                                    } else {
                                        "Rows".to_owned()
                                    };
                                    let data = data.clone();
                                    let action = action.clone();
                                    let selected = data.read(cx).active(&action);
                                    let button = Button::new(("inspect-step", n))
                                        .small()
                                        .ghost()
                                        .label(label)
                                        .max_w(px(175.))
                                        .accessibility_label(format!(
                                            "Read rows for {}",
                                            action.label
                                        ))
                                        .toggled(selected)
                                        .when(selected, |b| b.bg(theme.muted))
                                        .on_click(move |_, w, cx| {
                                            cx.stop_propagation();
                                            data.update(cx, |data, cx| {
                                                data.inspect(&action, w, cx)
                                            });
                                        });
                                    if join {
                                        joins.push(button);
                                    } else {
                                        heading = heading.child(button);
                                    }
                                }
                            }
                            let mut row = div()
                                .id(("sql-step", i))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .p_2()
                                .border_b_1()
                                .border_color(theme.border)
                                .child(heading)
                                .when(!joins.is_empty(), |r| {
                                    r.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(joins),
                                    )
                                })
                                .child(sql.render(code, cx))
                                .when(!hint.is_empty(), |r| {
                                    r.child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(theme.muted_foreground)
                                            .child(hint.clone()),
                                    )
                                });
                            if let (Some(view), Some((index, label))) = (&diagram, target) {
                                let view = view.clone();
                                let read = read.clone();
                                let index = *index;
                                row = row
                                    .cursor_pointer()
                                    .role(Role::Button)
                                    .aria_label(format!("Show {label} in diagram"))
                                    .hover(|r| r.bg(theme.muted.alpha(0.5)))
                                    .on_click(move |_, _, cx| {
                                        if let Some(read) = &read {
                                            read.update(cx, |v, cx| v.diagram(cx));
                                        }
                                        view.update(cx, |v, cx| v.focus_source(index, cx));
                                    });
                            }
                            row
                        }),
                );
            let done = dialog::action_button("close-sql-preview")
                .label("Done")
                .track_focus(&close)
                .on_click(|_, w, cx| w.close_dialog(cx));
            let width = if diagram.is_some() {
                1250.
            } else if read.is_some() {
                940.
            } else {
                590.
            };
            let body = if let Some(view) = &read {
                let wide = window.viewport_size().width >= px(880.);
                div()
                    .flex()
                    .gap_3()
                    .min_h_0()
                    .h(window.viewport_size().height * if diagram.is_some() { 0.64 } else { 0.49 })
                    .when(!wide, |row| row.flex_col())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .rounded_md()
                            .overflow_hidden()
                            .border_1()
                            .border_color(theme.border)
                            .child(view.clone()),
                    )
                    .child(
                        steps
                            .border_1()
                            .rounded_md()
                            .border_color(theme.border)
                            .min_w_0()
                            .min_h_0()
                            .pr_2()
                            .when(wide, |col| {
                                col.w(relative(if diagram.is_some() { 0.34 } else { 0.48 }))
                            })
                            .when(!wide, |col| col.h(relative(0.34))),
                    )
            } else {
                div().min_h_0().child(steps)
            };
            dialog
                .title(title.clone())
                .width(px(width).min(window.viewport_size().width - px(28.)))
                .entrance(DialogEntrance::None)
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.muted_foreground)
                        .child(context.clone()),
                )
                .children(warning.map(|w| {
                    div()
                        .text_color(theme.warning)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(w)
                }))
                .child(body)
                .footer(dialog::actions().child(done))
        });
        window.on_next_frame(move |w, cx| focus.focus(w, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::{ALL, CROSS, Engine, Outline, explain};
    fn preview(s: &str) -> Outline {
        explain(Engine::Postgres, s).unwrap()
    }
    #[test]
    fn traces_joins_filters_and_projection_in_logical_order() {
        let p = preview(
            "SELECT c.name, o.id AS order_id FROM customers c LEFT JOIN orders o ON c.id = o.customer_id WHERE c.active = true ORDER BY c.name LIMIT 5;",
        );
        assert_eq!(
            p.steps.iter().map(|s| s.title).collect::<Vec<_>>(),
            [
                "Start with",
                "Left join",
                "Filter rows",
                "Sort",
                "Limit rows",
                "Result columns"
            ]
        );
        assert!(p.steps[1].sql.contains("o.customer_id"));
        assert!(p.steps[5].sql.contains("AS order_id"));
        assert_eq!(p.warning, None);
        assert_eq!(
            p.steps[5].hint,
            "Direct columns from customers.name, orders.id as order_id"
        );
        assert!(
            !preview("SELECT id FROM t JOIN u ON t.id=u.id")
                .steps
                .last()
                .unwrap()
                .hint
                .contains("t.id")
        );
        let p = preview("SELECT a.* FROM a JOIN b ON b.a=a.id JOIN c ON c.id=b.c");
        assert_eq!(
            p.steps.iter().filter(|s| s.title == "Inner join").count(),
            2
        );
        assert!(p.steps.last().unwrap().hint.contains("all available"));
        assert_eq!(preview("SELECT * FROM a CROSS JOIN b").warning, Some(CROSS));
    }
    #[test]
    fn single_source_top_projects_all_three_fields_including_the_first() {
        let p = explain(
            Engine::SqlServer,
            "SELECT TOP (25) id, name, email jj FROM customers",
        )
        .unwrap();
        assert_eq!(
            p.steps.last().unwrap().hint,
            "Direct columns from customers.id, customers.name, customers.email as jj"
        );
        assert!(p.steps.last().unwrap().sql.starts_with("SELECT TOP (25)"));
        assert_eq!(p.trace.unwrap().fields.len(), 3);
        assert!(preview("SELECT name FROM customers").trace.is_some());
    }

    #[test]
    fn change_scope_comes_from_syntax_and_never_from_literals() {
        assert_eq!(
            preview("UPDATE item SET label='WHERE id=1' /* WHERE id=1 */").warning,
            Some(ALL)
        );
        assert_eq!(preview("DELETE FROM item").warning, Some(ALL));
        assert_eq!(preview("DELETE FROM item WHERE id=3").warning, None);
        assert_eq!(
            preview("INSERT INTO item(id,label) VALUES (1,';')")
                .steps
                .len(),
            3
        );
    }
    #[test]
    fn rejects_partial_or_misleading_previews() {
        for sql in [
            "SELECT FROM",
            "SELECT FROM;",
            "SELECT 1; DELETE FROM t",
            "SELECT a INTO b FROM c",
            "WITH RECURSIVE x AS (SELECT 1) SELECT * FROM x",
            "SELECT * FROM (SELECT * FROM users UNION SELECT * FROM users) u",
            "DROP TABLE users",
            "",
        ] {
            assert!(explain(Engine::Sqlite, sql).is_err(), "{sql}");
        }
        assert!(explain(Engine::Mongo, "SELECT 1").is_err());
    }
}

#[cfg(test)]
mod workspace_test;
