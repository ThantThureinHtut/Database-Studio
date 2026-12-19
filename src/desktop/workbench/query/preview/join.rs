//! Read only syntax nodes in the already parsed SELECT. No token guessing or SQL dispatch.
mod advanced;
use super::super::assist::identifier;
use super::{Engine, SyntaxHighlighter};
use crate::desktop::tools::trace::{Column, Source, Trace};
pub(super) use advanced::outline as advanced;

use super::{Outline, Step, UNSUPPORTED};
use crate::desktop::tools::trace::{Block, Output};
use std::collections::BTreeMap;

#[derive(Default)]
struct Description {
    title: &'static str,
    name: String,
    sql: Option<std::ops::Range<usize>>,
    clauses: Vec<&'static str>,
    rename: Vec<String>,
    notes: Vec<String>,
}

pub(super) fn nested(
    engine: Engine,
    sql: &str,
    grammar: &SyntaxHighlighter,
) -> Result<Outline, &'static str> {
    let (trace, steps) = parse(engine, sql, grammar).ok_or(UNSUPPORTED)?;
    if trace.blocks.len() < 2 {
        return Err(UNSUPPORTED);
    }
    let warning = trace.cross.then_some(super::CROSS);
    Ok(Outline {
        kind: "select",
        steps,
        warning,
        trace: Some(trace),
    })
}

pub(super) fn parse(
    engine: Engine,
    sql: &str,
    grammar: &SyntaxHighlighter,
) -> Option<(Trace, Vec<Step>)> {
    let mut trace = Trace::default();
    let root = grammar.tree()?.root_node();
    let mut todo = vec![(root, 0usize, None::<usize>)];
    let mut descriptions = vec![Description {
        title: "Result",
        name: "Result".to_owned(),
        ..Default::default()
    }];
    trace.blocks.push(Block::default());
    let mut ctes = BTreeMap::new();
    let mut derived = BTreeMap::new();
    let name = |range| identifier(engine, &sql[range]);
    let key = |s: &str| {
        if matches!(engine, Engine::Sqlite | Engine::SqlServer | Engine::Mysql) {
            s.to_ascii_lowercase()
        } else {
            s.to_owned()
        }
    };
    let mut steps = 0;
    while let Some((node, mut scope, mut term)) = todo.pop() {
        let parent = node.parent();
        let kind = node.kind();
        if matches!(
            kind,
            "keyword_recursive"
                | "set_operation"
                | "insert"
                | "delete"
                | "update"
                | "keyword_into"
                | "keyword_natural"
                | "lateral_join"
                | "lateral_cross_join"
                | "pivot"
                | "unpivot"
                | "window_clause"
                | "qualify"
                | "keyword_replace"
                | "keyword_overwrite"
                | "create_table"
                | "alter_table"
                | "drop_table"
        ) {
            return None;
        }
        if matches!(kind, "cte" | "subquery") {
            if trace.blocks.len() >= 16 {
                return None;
            }
            let outer = scope;
            scope = trace.blocks.len();
            let mut description = Description::default();
            let mut block = Block::default();
            if kind == "cte" {
                if outer != 0 || parent?.parent()?.kind() != "program" {
                    return None;
                }
                description.title = "CTE";
                description.name = name(node.named_child(0)?.byte_range())?;
                if ctes.insert(key(&description.name), scope).is_some() {
                    return None;
                }
                for i in 1..node.named_child_count() {
                    let child = node.named_child(i as u32)?;
                    if child.kind() == "identifier" {
                        description.rename.push(name(child.byte_range())?);
                    }
                }
            } else {
                let relation = parent?.kind() == "relation";
                description.title = if relation {
                    "Derived table"
                } else if parent?.kind() == "exists" {
                    "Exists"
                } else {
                    "Subquery"
                };
                let source = if relation {
                    *derived.get(&node.start_byte())?
                } else {
                    block.parent = Some(outer);
                    let i = trace.sources.len();
                    trace.sources.push(Source {
                        schema: None,
                        table: format!("Query {scope}"),
                        alias: None,
                    });
                    if let Some(term) = term {
                        trace.blocks[outer].outputs[term].scalars.push(i);
                    } else {
                        let compare = parent?
                            .child_by_field_name("left")
                            .filter(|n| n.kind() == "field")
                            .map(|n| n.start_byte());
                        trace.predicates.push((i, outer, compare));
                    }
                    i
                };
                trace.derived.insert(source, scope);
                let input = &trace.sources[source];
                description.name = input.alias.as_ref().unwrap_or(&input.table).clone();
            }
            descriptions.push(description);
            trace.blocks.push(block);
            term = None;
        }
        if kind == "term" && parent?.kind() == "select_expression" {
            let outputs = &mut trace.blocks[scope].outputs;
            if outputs.len() >= 128 {
                return None;
            }
            let value = node.child_by_field_name("value")?;
            let label = node.child_by_field_name("alias").or_else(|| {
                (value.kind() == "field")
                    .then(|| value.child_by_field_name("name"))
                    .flatten()
            });
            let label = match label {
                Some(label) => name(label.byte_range())?,
                None if value.kind() == "all_fields" => "*".to_string(),
                None if value.kind() == "invocation" => {
                    format!("{}(…)", &sql[value.named_child(0)?.byte_range()])
                }
                None => format!("Expression {}", outputs.len() + 1),
            };
            term = Some(outputs.len());
            outputs.push(Output {
                name: label,
                ..Default::default()
            });
        }
        for i in (0..node.named_child_count()).rev() {
            todo.push((node.named_child(i as u32)?, scope, term));
        }
        if matches!(
            kind,
            "select"
                | "relation"
                | "join"
                | "cross_join"
                | "where"
                | "group_by"
                | "having"
                | "order_by"
                | "limit"
        ) {
            steps += 1;
            if steps > super::MAX_STEPS {
                return None;
            }
            let d = &mut descriptions[scope];
            if kind == "select" {
                if !matches!(parent?.kind(), "statement" | "subquery") || d.sql.is_some() {
                    return None;
                }
                // Preserve the original text, including predicates, quoted values and nested expressions.
                let last =
                    parent?.named_child(parent?.named_child_count().checked_sub(1)? as u32)?;
                d.sql = Some(node.start_byte()..last.end_byte());
            } else {
                if kind == "cross_join" {
                    trace.cross = true;
                }
                let clause = if kind == "join" {
                    (0..node.named_child_count())
                        .filter_map(|i| node.named_child(i as u32))
                        .map(|n| n.kind())
                        .find(|k| matches!(*k, "keyword_left" | "keyword_right" | "keyword_full"))
                        .unwrap_or(kind)
                } else {
                    kind
                };
                d.clauses.push(clause);
            }
        }
        let object = node
            .named_child(0)
            .filter(|n| n.kind() == "object_reference");
        let schema = object.and_then(|n| n.child_by_field_name("schema"));
        let table = object.and_then(|n| n.child_by_field_name("name"));
        let alias = node.child_by_field_name("alias");
        match node.kind() {
            "relation" => {
                let i = trace.sources.len();
                if parent?.kind() == "join" {
                    trace.joins.push(i);
                }
                let sub = node.named_child(0)?.kind() == "subquery";
                let alias = match alias {
                    Some(n) => Some(name(n.byte_range())?),
                    None => None,
                };
                let source = if sub {
                    derived.insert(node.named_child(0)?.start_byte(), i);
                    Source {
                        schema: None,
                        table: alias.unwrap_or_else(|| format!("Query {}", trace.blocks.len())),
                        alias: None,
                    }
                } else {
                    if object?.child_by_field_name("database").is_some() {
                        return None;
                    }
                    Source {
                        schema: match schema {
                            Some(n) => Some(name(n.byte_range())?),
                            None => None,
                        },
                        table: name(table?.byte_range())?,
                        alias,
                    }
                };
                if !sub
                    && source.schema.is_none()
                    && let Some(&cte) = ctes.get(&key(&source.table))
                {
                    if cte == scope {
                        return None;
                    }
                    trace.derived.insert(i, cte);
                }
                trace.blocks[scope].sources.push(i);
                trace.sources.push(source);
            }
            "all_fields"
                if parent
                    .and_then(|p| p.parent())
                    .is_none_or(|p| p.kind() != "select_expression") =>
            {
                // COUNT(*) refers to rows, not every column.
            }
            "field" | "all_fields" => {
                if object.is_some_and(|n| n.child_by_field_name("database").is_some()) {
                    return None;
                }
                let column = if node.kind() == "field" {
                    Some(name(node.child_by_field_name("name")?.byte_range())?)
                } else {
                    if node.named_child_count() > usize::from(object.is_some()) {
                        return None;
                    }
                    None
                };
                trace.blocks[scope].refs.insert(node.start_byte());
                if let Some(t) = term {
                    trace.blocks[scope].outputs[t].refs.push(node.start_byte());
                }
                trace.fields.insert(
                    node.start_byte(),
                    Column {
                        may_be_output: parent.is_some_and(|n| {
                            matches!(n.kind(), "order_target" | "group_by" | "having")
                        }),
                        schema: match schema {
                            Some(n) => Some(name(n.byte_range())?),
                            None => None,
                        },
                        qualifier: match table {
                            Some(n) => Some(name(n.byte_range())?),
                            None => None,
                        },
                        name: column,
                    },
                );
            }
            "join" | "where" if kind == "join" || trace.blocks[scope].parent.is_some() => {
                // Only direct equality conjuncts can represent a complete FK match.
                let mut tests: Vec<_> = node.child_by_field_name("predicate").into_iter().collect();
                while let Some(test) = tests.pop() {
                    if test.kind() == "parenthesized_expression" {
                        tests.push(test.named_child(0)?);
                        continue;
                    }
                    if test.kind() != "binary_expression" {
                        continue;
                    }
                    let a = test.child_by_field_name("left")?;
                    let b = test.child_by_field_name("right")?;
                    match test.child_by_field_name("operator")?.kind() {
                        "keyword_and" => tests.extend([a, b]),
                        "=" if a.kind() == "field" && b.kind() == "field" => {
                            trace.equalities.push((a.start_byte(), b.start_byte()));
                        }
                        _ => {}
                    }
                }
            }
            "column"
                if parent.is_some_and(|p| {
                    p.kind() == "list" && p.parent().is_some_and(|p| p.kind() == "join")
                }) =>
            {
                trace.using.push((
                    *trace.blocks[scope].sources.last()?,
                    name(node.byte_range())?,
                ));
            }
            "term" if alias.is_some() && parent?.kind() == "select_expression" => {
                let label = name(alias?.byte_range())?;
                trace.blocks[scope].aliases.push(label.clone());
                if scope == 0 {
                    trace.outputs.push(label);
                }
            }
            _ => {}
        }
    }
    if trace.blocks.len() == 1 {
        return (!trace.sources.is_empty()).then_some((trace, vec![]));
    }
    describe(trace, descriptions, sql)
}

fn describe(
    mut trace: Trace,
    mut descriptions: Vec<Description>,
    sql: &str,
) -> Option<(Trace, Vec<Step>)> {
    // Bind the result and intermediate names without using the live catalog.
    let result = trace.sources.len();
    trace.sources.push(Source {
        schema: None,
        table: "Result".into(),
        alias: None,
    });
    trace.derived.insert(result, 0);
    let mut ordered: Vec<usize> = vec![];
    let mut pending = vec![0];
    while let Some(&id) = pending.last() {
        let block = &trace.blocks[id];
        let dependencies = block
            .sources
            .iter()
            .copied()
            .chain(block.outputs.iter().flat_map(|o| o.scalars.iter().copied()))
            .chain(
                trace
                    .predicates
                    .iter()
                    .filter_map(|&(i, outer, _)| (outer == id).then_some(i)),
            );
        if let Some(&dep) = dependencies
            .filter_map(|i| trace.derived.get(&i))
            .find(|dep| !ordered.contains(dep))
        {
            if pending.contains(&dep) {
                return None;
            }
            pending.push(dep);
        } else {
            ordered.push(id);
            pending.pop();
        }
    }
    if ordered.len() != trace.blocks.len() {
        return None;
    }
    let mut steps = vec![];
    for &id in &ordered {
        let d = &mut descriptions[id];
        let b = &mut trace.blocks[id];
        if !d.rename.is_empty() {
            if d.rename.len() != b.outputs.len() || b.outputs.iter().any(|o| o.name == "*") {
                return None;
            }
            for (output, label) in b.outputs.iter_mut().zip(d.rename.drain(..)) {
                output.name = label;
            }
        }
        let code = sql[d.sql.take()?].trim().to_owned();
        let names = b
            .sources
            .iter()
            .map(|&i| trace.sources[i].table.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let columns = b
            .outputs
            .iter()
            .map(|o| o.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let mut parts = vec![];
        if !names.is_empty() {
            parts.push(format!("Reads {names}"));
        }
        for (clause, label) in [
            ("join", "Matching rows"),
            ("keyword_left", "All left rows"),
            ("keyword_right", "All right rows"),
            ("keyword_full", "Both sides"),
            ("cross_join", "Every combination"),
            ("where", "Filters rows"),
            ("group_by", "One row per group"),
            ("having", "Filters groups"),
            ("order_by", "Sorts rows"),
            ("limit", "Limits rows"),
        ] {
            if d.clauses.contains(&clause) {
                parts.push(label.into());
            }
        }
        if d.title == "Exists" {
            parts.push("Tests for a matching row".into());
        } else if !columns.is_empty() && columns != "*" && !columns.contains("Expression ") {
            parts.push(format!("Returns {columns}"));
        }
        parts.append(&mut d.notes);
        let hint = parts.join(" · ");
        steps.push(Step {
            title: d.title,
            sql: code,
            hint,
        });
        for (&i, &owner) in &trace.derived {
            if owner == id {
                let tag = match d.title {
                    "Recursive step" => "Step",
                    "Derived table" => "Nested",
                    "Recursive CTE" => "CTE",
                    other => other,
                };
                trace.labels.insert(i, tag);
            }
        }
    }
    trace.order = ordered;
    Some((trace, steps))
}

#[cfg(test)]
mod tests {
    use super::super::explain;
    use super::*;

    fn trace(sql: &str) -> Trace {
        explain(Engine::Postgres, sql).unwrap().trace.unwrap()
    }

    #[test]
    fn separates_projected_joined_and_filtered_names_from_sql_text() {
        let t = trace(
            r#"SELECT c.name, sum(o.total) AS amount, count(*)
            FROM "Store".customers c LEFT JOIN orders o ON c.id=o.customer_id
            WHERE c.region='o.hidden' GROUP BY c.name ORDER BY amount"#,
        );
        assert_eq!(t.sources[0].schema.as_deref(), Some("Store"));
        assert_eq!(t.sources[0].alias.as_deref(), Some("c"));
        assert_eq!(t.sources[1].table, "orders");
        assert_eq!(t.outputs, ["amount"]);
        assert_eq!(
            t.fields
                .values()
                .map(|f| f.name.as_deref().unwrap())
                .collect::<Vec<_>>(),
            [
                "name",
                "total",
                "id",
                "customer_id",
                "region",
                "name",
                "amount"
            ]
        );
        let [(a, b)] = t.equalities[..] else {
            panic!("expected one equality")
        };
        assert_eq!(t.fields[&a].qualifier.as_deref(), Some("c"));
        assert_eq!(t.fields[&b].name.as_deref(), Some("customer_id"));
    }

    #[test]
    fn takes_only_direct_join_conjuncts() {
        let t = trace(
            "SELECT a.* FROM a JOIN b ON (a.k=b.k AND b.id=a.id) JOIN c ON c.id=b.id WHERE a.id=c.id",
        );
        assert_eq!(t.equalities.len(), 3);
        assert_eq!(t.sources.len(), 3);
        let star = t.fields.values().next().unwrap();
        assert!(star.name.is_none());
        assert_eq!(star.qualifier.as_deref(), Some("a"));
        for condition in [
            "a.id=b.id OR a.k=b.k",
            "a.id<>b.id",
            "a.id=b.id+1",
            "a.id=42",
        ] {
            assert!(
                trace(&format!("SELECT * FROM a JOIN b ON {condition}"))
                    .equalities
                    .is_empty()
            );
        }
        assert_eq!(
            trace("SELECT * FROM a JOIN b USING (id,k)").using,
            [(1, "id".into()), (1, "k".into())]
        );
        assert!(trace("SELECT * FROM a CROSS JOIN b").equalities.is_empty());
        assert!(trace("SELECT * FROM a").equalities.is_empty());
        for sql in ["UPDATE a SET k=1", "DELETE FROM a"] {
            assert!(explain(Engine::Postgres, sql).unwrap().trace.is_none());
        }
    }
}

#[cfg(test)]
mod nested_tests {
    use super::*;
    fn plan(sql: &str) -> Outline {
        super::super::explain(Engine::Postgres, sql).unwrap()
    }
    #[test]
    fn follows_chained_ctes_renames_and_grouping() {
        let p = plan(
            "WITH s AS (SELECT customer_id, COUNT(*) AS n FROM orders GROUP BY customer_id), hi AS (SELECT * FROM s WHERE n>1) SELECT c.name,h.n FROM customers c JOIN hi h ON h.customer_id=c.id",
        );
        assert_eq!(
            p.steps.iter().map(|s| s.title).collect::<Vec<_>>(),
            ["CTE", "CTE", "Result"]
        );
        let lines = p.trace.unwrap().routes_for_test();
        for expected in [
            "orders (customer_id)  →  s (customer_id)",
            "s (n)  →  hi  ·  h (n)",
            "hi  ·  h (n)  →  Result (n)",
            "c  ·  customers (name)  →  Result (name)",
        ] {
            assert!(lines.iter().any(|s| s == expected), "{lines:?}");
        }
        let p = plan("WITH a(x) AS (SELECT id FROM orders) SELECT x FROM a");
        assert!(
            p.trace
                .unwrap()
                .routes_for_test()
                .contains(&"orders (id)  →  a (x)".to_owned())
        );
    }
    #[test]
    fn handles_scalar_exists_in_derived_and_scoped_aliases() {
        let p = plan(
            "SELECT c.name, (SELECT MAX(o.id) FROM orders o WHERE o.customer_id=c.id) AS latest FROM customers c WHERE EXISTS(SELECT 1 FROM orders o WHERE o.customer_id=c.id)",
        );
        let lines = p.trace.unwrap().routes_for_test();
        assert_eq!(
            lines
                .iter()
                .filter(|s| s.contains("o  ·  orders (customer_id)  →  c  ·  customers (id)"))
                .count(),
            2,
            "{lines:?}"
        );
        assert!(lines.iter().any(|s| s.ends_with("Result (latest)")));
        let p = plan(
            "SELECT x.id FROM (SELECT id FROM customers) AS x WHERE x.id IN (SELECT customer_id FROM orders x)",
        );
        let lines = p.trace.unwrap().routes_for_test();
        assert!(
            lines
                .iter()
                .any(|s| s.contains("customers (id)  →  x (id)")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|s| s.contains("Query 2 (customer_id)  →  x (id)"))
        );
    }
    #[test]
    fn unsupported_nested_sql_does_not_masquerade_as_a_read() {
        for sql in [
            "WITH d AS (DELETE FROM orders RETURNING id) SELECT * FROM d",
            "WITH t AS (SELECT * FROM t) SELECT * FROM t",
            "WITH t AS (SELECT id FROM orders) UPDATE orders SET id=3",
            "SELECT * FROM (SELECT 1 UNION DELETE FROM orders) t",
        ] {
            assert!(
                super::super::explain(Engine::Postgres, sql).is_err(),
                "{sql}"
            );
        }
    }
}

#[cfg(test)]
mod server_preview {
    use super::*;
    use crate::desktop::live_catalog::server_select::preview::Plan;

    #[test]
    fn the_same_query_reaches_the_diagram_and_the_read_plan() {
        for engine in [Engine::SqlServer, Engine::Mysql, Engine::Postgres] {
            for sql in [
                "WITH totals AS (SELECT customer_id, COUNT(*) AS n FROM orders GROUP BY customer_id HAVING COUNT(*) > 1),
                 active AS (SELECT * FROM totals WHERE n >= 2)
                 SELECT c.name, a.n FROM customers c LEFT JOIN active a ON c.id = a.customer_id ORDER BY a.n DESC",
                "SELECT c.name, (SELECT MAX(o.id) FROM orders o WHERE o.customer_id = c.id) AS latest
                 FROM customers c WHERE EXISTS (SELECT 1 FROM orders o WHERE o.customer_id=c.id)",
                "SELECT x.id FROM (SELECT id FROM customers) AS x WHERE x.id IN (SELECT customer_id FROM orders x)",
                "WITH items AS (SELECT customer_id, tenant_id, warehouse_code FROM orders)
                 SELECT c.name,w.name AS warehouse FROM customers c JOIN items i ON c.id=i.customer_id
                 LEFT JOIN warehouses w ON (i.tenant_id=w.tenant_id AND i.warehouse_code=w.code) WHERE c.id>0",
            ] {
                let outline = super::super::explain(engine, sql).unwrap_or_else(|e| panic!("{engine:?} {sql} {e}"));
                let trace = outline.trace.unwrap();
                assert!(trace.order.len() >= 2);
                assert!(!trace.routes_for_test().is_empty());
                let plan = Plan::parse(engine, sql).unwrap();
                assert!(!plan.count);
                assert_eq!(plan.sources.len(), trace.sources.len()-trace.derived.len());
            }
        }
    }

    #[test]
    fn tsql_top_stays_in_both_blocks_without_hiding_the_first_field() {
        let sql =
            ";WITH recent AS (SELECT TOP (8) [id], [name] FROM [dbo].[customers] ORDER BY [id])
            SELECT TOP (2) r.id, r.name FROM recent r ORDER BY r.id";
        let outline = super::super::explain(Engine::SqlServer, sql).unwrap();
        assert!(outline.steps[0].sql.contains("TOP (8)"));
        assert!(outline.steps[1].sql.contains("TOP (2)"));
        let lines = outline.trace.unwrap().routes_for_test();
        assert!(
            lines.iter().any(|line| line.contains("customers (id)")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|line| line.ends_with("Result (id)")),
            "{lines:?}"
        );
        assert!(Plan::parse(Engine::SqlServer, sql).is_ok());
    }
}
