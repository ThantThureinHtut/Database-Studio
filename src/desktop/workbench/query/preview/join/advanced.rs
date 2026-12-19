//! Project the validated SELECT tree into the existing ER workspace. Rendering
//! needs no server connection and cannot turn an expression into executable SQL.
use super::*;
use crate::desktop::live_catalog::server_select::{
    Comparison,
    preview::{Field, Plan, select as ast},
};
use ast::{Expr, PredicateTerm as Term, Relation};

pub(in crate::desktop::workbench::query::preview) fn outline(
    engine: Engine,
    sql: &str,
    plan: &Plan,
    query: &ast::Statement,
) -> Option<Outline> {
    let mut flow = Flow {
        plan,
        trace: Trace::default(),
        descriptions: vec![],
        definitions: BTreeMap::new(),
        previous: BTreeMap::new(),
    };
    let root = flow.scope("Result");
    for def in &query.definitions {
        let title = if def.recursive {
            "Recursive CTE"
        } else {
            "CTE"
        };
        let id = flow.scope(title);
        flow.definitions.insert(def.id, (id, def.name.clone()));
        flow.trace.blocks[id].rename.clone_from(&def.rename);
        flow.query(id, &def.query, def.recursive.then_some(def.id))?;
    }
    flow.query(root, &query.root, None)?;
    let (trace, mut steps) = describe(flow.trace, flow.descriptions, sql)?;
    if engine == Engine::SqlServer && query.nested {
        steps.first_mut()?.hint.push_str(
            " · SQL Server preview uses one top-level WITH and leaves the editor unchanged",
        );
    }
    Some(Outline {
        kind: "select",
        warning: trace.cross.then_some(super::super::CROSS),
        trace: Some(trace),
        steps,
    })
}

struct Flow<'a> {
    plan: &'a Plan,
    trace: Trace,
    descriptions: Vec<Description>,
    definitions: BTreeMap<usize, (usize, String)>,
    previous: BTreeMap<usize, usize>,
}

impl Flow<'_> {
    fn scope(&mut self, title: &'static str) -> usize {
        let id = self.trace.blocks.len();
        self.trace.blocks.push(Block::default());
        self.descriptions.push(Description {
            title,
            ..Default::default()
        });
        id
    }

    fn card(&mut self, owner: usize, table: String, alias: Option<String>) -> usize {
        let i = self.trace.sources.len();
        self.trace.sources.push(Source {
            schema: None,
            table,
            alias,
        });
        self.trace.derived.insert(i, owner);
        i
    }

    fn query(&mut self, id: usize, q: &ast::Block, recursion: Option<usize>) -> Option<()> {
        self.trace.blocks[id].query_id = Some(q.id);
        if q.arms.is_empty() {
            return self.member(id, q);
        }
        self.trace.blocks[id].union = true;
        let mut stages = vec![];
        let mut operators = vec![];
        let seed = self.scope(if recursion.is_some() {
            "Anchor"
        } else {
            "Input"
        });
        self.trace.blocks[seed].parent = self.trace.blocks[id].parent;
        self.trace.blocks[seed].query_id = Some(q.id);
        self.trace.blocks[seed].member = true;
        self.member(seed, q)?;
        let first = if let Some(cte) = recursion {
            let input = q
                .arms
                .first()?
                .1
                .inputs
                .iter()
                .find(|i| matches!(i.source, Relation::Cte(k) if k == cte))?;
            // The anchor supplies the first iteration. Draw feedback as a flow,
            // never as a catalog relationship or a dependency to expand again.
            self.trace.blocks[seed].rename = self.trace.blocks[id].rename.clone();
            self.descriptions[seed]
                .notes
                .push("Starts the first iteration".into());
            let card = self.card(seed, "Previous rows".into(), Some(input.name.clone()));
            self.previous.insert(input.id, card);
            card
        } else {
            self.card(seed, "Branch 1".into(), None)
        };
        stages.push(first);
        for (i, (all, arm)) in q.arms.iter().enumerate() {
            let title = if recursion.is_some() {
                "Recursive step"
            } else {
                "Input"
            };
            let next = self.scope(title);
            self.trace.blocks[next].parent = self.trace.blocks[id].parent;
            self.trace.blocks[next].query_id = Some(arm.id);
            self.trace.blocks[next].member = true;
            self.member(next, arm)?;
            let name = if recursion.is_some() {
                "Next rows".into()
            } else {
                format!("Branch {}", i + 2)
            };
            let card = self.card(next, name, None);
            if recursion.is_some() {
                self.trace.blocks[next].rename = self.trace.blocks[id].rename.clone();
                self.trace.feedback.push((card, first));
                self.descriptions[next].notes.push(
                    "Repeats with the previous rows until the step returns no new rows".into(),
                );
            }
            stages.push(card);
            operators.push(if *all { "UNION ALL" } else { "UNION" });
        }
        self.trace.blocks[id].sources = stages;
        let d = &mut self.descriptions[id];
        d.sql = Some(q.span.end..q.arms.first()?.1.span.start);
        if operators.iter().all(|op| *op == operators[0]) {
            if d.title == "Result" {
                d.title = operators[0];
            }
            d.notes.push(
                if operators[0] == "UNION ALL" {
                    "Keeps duplicate rows"
                } else {
                    "Removes duplicate rows"
                }
                .into(),
            );
        } else {
            d.notes.push(format!(
                "Combines branches in order using {}",
                operators.join(", ")
            ));
        }
        if !q.order.is_empty() {
            d.clauses.push("order_by");
        }
        if q.limit.is_some() {
            d.clauses.push("limit");
        }
        Some(())
    }

    fn member(&mut self, id: usize, q: &ast::Block) -> Option<()> {
        self.descriptions[id].sql = Some(q.span.clone());
        for input in &q.inputs {
            let i = match &input.source {
                Relation::Base(k) => {
                    let base = self.plan.sources.get(*k)?;
                    self.trace.sources.push(Source {
                        schema: base.schema.clone(),
                        table: base.name.clone(),
                        alias: base.alias.clone(),
                    });
                    self.trace.sources.len() - 1
                }
                Relation::Cte(k) => {
                    if let Some(&source) = self.previous.get(&input.id) {
                        source
                    } else {
                        let (owner, name) = self.definitions.get(k)?.clone();
                        let alias = (name != input.name).then(|| input.name.clone());
                        self.card(owner, name, alias)
                    }
                }
                Relation::Derived(query) => {
                    let inner = self.scope("Derived table");
                    self.query(inner, query, None)?;
                    self.card(inner, input.name.clone(), None)
                }
            };
            self.trace.blocks[id].sources.push(i);
            if !input.join.is_empty() {
                self.trace.blocks[id].join_inputs.push((i, input.id));
                let clause = match input.join {
                    " LEFT JOIN " => "keyword_left",
                    " RIGHT JOIN " => "keyword_right",
                    " FULL JOIN " => "keyword_full",
                    " CROSS JOIN " => {
                        self.trace.cross = true;
                        "cross_join"
                    }
                    _ => "join",
                };
                self.descriptions[id].clauses.push(clause);
                if clause != "cross_join" {
                    self.trace.joins.push(i);
                }
            }
            self.trace
                .using
                .extend(input.using.iter().map(|n| (i, n.clone())));
            if let Some(terms) = &input.on {
                self.tests(id, terms, true)?;
            }
        }
        for (index, (expr, alias)) in q.items.iter().enumerate() {
            let name = alias.clone().unwrap_or_else(|| match expr {
                Expr::Field(field) => field.name.clone().unwrap_or_else(|| "*".into()),
                Expr::Aggregate(name, ..) => format!("{name}(…)"),
                Expr::Window(w) => format!("{}(…)", w.function),
                _ => format!("Expression {}", index + 1),
            });
            let mut output = Output {
                name,
                ..Default::default()
            };
            if let Some(n) = alias {
                self.trace.blocks[id].aliases.push(n.clone());
            }
            self.expr(id, expr, &mut output)?;
            self.trace.blocks[id].outputs.push(output);
        }
        if let Some(terms) = &q.filter {
            self.descriptions[id].clauses.push("where");
            self.tests(id, terms, self.trace.blocks[id].parent.is_some())?;
        }
        if !q.group.is_empty() {
            self.descriptions[id].clauses.push("group_by");
            for field in &q.group {
                self.field(id, field, false);
            }
        }
        if let Some(terms) = &q.having {
            self.descriptions[id].clauses.push("having");
            self.tests(id, terms, false)?;
        }
        if q.arms.is_empty() && !q.order.is_empty() {
            self.descriptions[id].clauses.push("order_by");
            for (expr, _) in &q.order {
                if let Expr::Field(field) = expr {
                    self.field(id, field, true);
                } else {
                    self.expr(id, expr, &mut Output::default())?;
                }
            }
        }
        if q.arms.is_empty() && q.limit.is_some() {
            self.descriptions[id].clauses.push("limit");
        }
        Some(())
    }

    fn field(&mut self, id: usize, field: &Field, may_be_output: bool) -> usize {
        let key = self.trace.fields.len();
        self.trace.fields.insert(
            key,
            Column {
                schema: None,
                qualifier: field.owner.clone(),
                name: field.name.clone(),
                may_be_output,
            },
        );
        self.trace.blocks[id].refs.insert(key);
        key
    }

    fn subquery(&mut self, id: usize, query: &ast::Block, title: &'static str) -> Option<usize> {
        let inner = self.scope(title);
        self.trace.blocks[inner].parent = Some(id);
        self.query(inner, query, None)?;
        Some(self.card(inner, format!("Query {inner}"), None))
    }
    fn expr(&mut self, id: usize, expr: &Expr, out: &mut Output) -> Option<()> {
        match expr {
            Expr::Field(f) => out.refs.push(self.field(id, f, false)),
            Expr::Scalar(q) => out.scalars.push(self.subquery(id, q, "Subquery")?),
            Expr::Aggregate(_, _, arg) => {
                if !matches!(arg.as_ref(), Expr::Field(Field { name: None, .. })) {
                    self.expr(id, arg, out)?;
                }
            }
            Expr::Math(l, _, r) => {
                self.expr(id, l, out)?;
                self.expr(id, r, out)?;
            }
            Expr::Coalesce(args) => {
                for arg in args {
                    self.expr(id, arg, out)?;
                }
            }
            Expr::Window(w) => {
                for arg in &w.args {
                    if !matches!(arg, Expr::Field(Field { name: None, .. })) {
                        self.expr(id, arg, out)?;
                    }
                }
                let mut note = match w.function {
                    "ROW_NUMBER" => "Numbers rows".to_owned(),
                    "DENSE_RANK" => "Ranks ties together without gaps".to_owned(),
                    "RANK" => "Ranks ties together with gaps".to_owned(),
                    "LAG" => "Reads an earlier row".to_owned(),
                    "LEAD" => "Reads a later row".to_owned(),
                    _ => format!("Calculates {} for each row", w.function),
                };
                for f in &w.spec.partition {
                    out.refs.push(self.field(id, f, false));
                }
                for (f, _) in &w.spec.order {
                    out.refs.push(self.field(id, f, false));
                }
                if !w.spec.partition.is_empty() {
                    let names = w
                        .spec
                        .partition
                        .iter()
                        .filter_map(|f| {
                            let column = f.name.as_ref()?;
                            Some(match &f.owner {
                                Some(owner) => format!("{owner}.{column}"),
                                None => column.clone(),
                            })
                        })
                        .collect::<Vec<_>>();
                    note.push_str(&format!(" within each {}", names.join(", ")));
                }
                self.descriptions[id].notes.push(note);
            }
            Expr::Param(_) | Expr::Null | Expr::Ordinal(_) => {}
        }
        Some(())
    }

    fn tests(&mut self, id: usize, terms: &ast::Conditions, matching: bool) -> Option<()> {
        let matching = matching && !terms.iter().any(|(op, _)| *op == " OR ");
        for (_, term) in terms {
            let mut refs = Output::default();
            match term {
                Term::Group(g) => self.tests(id, g, matching)?,
                Term::Exists(_, q) => {
                    let card = self.subquery(id, q, "Exists")?;
                    self.trace.predicates.push((card, id, None));
                }
                Term::In(_, left, q) => {
                    self.expr(id, left, &mut refs)?;
                    let card = self.subquery(id, q, "Subquery")?;
                    self.trace
                        .predicates
                        .push((card, id, refs.refs.first().copied()));
                }
                Term::Compare(Expr::Field(a), Comparison::Equal, Expr::Field(b)) if matching => {
                    let x = self.field(id, a, false);
                    let y = self.field(id, b, false);
                    self.trace.equalities.push((x, y));
                }
                Term::Compare(l, _, r) | Term::Like(l, _, r) => {
                    self.expr(id, l, &mut refs)?;
                    self.expr(id, r, &mut refs)?;
                }
                Term::Between(e, _, a, b) => {
                    self.expr(id, e, &mut refs)?;
                    self.expr(id, a, &mut refs)?;
                    self.expr(id, b, &mut refs)?;
                }
                Term::Null(e, _) | Term::List(_, e, _) => self.expr(id, e, &mut refs)?,
            }
            self.trace
                .predicates
                .extend(refs.scalars.into_iter().map(|i| (i, id, None)));
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::explain;
    use super::*;

    #[test]
    fn recursive_trace_has_a_finite_seed_step_loop_and_result() {
        for engine in [Engine::Postgres, Engine::Mysql, Engine::SqlServer] {
            let prefix = if engine == Engine::SqlServer {
                ";WITH"
            } else {
                "WITH RECURSIVE"
            };
            let sql = format!(
                "{prefix} seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<4)
                 SELECT n, SUM(n) OVER (ORDER BY n ROWS UNBOUNDED PRECEDING) AS total FROM seq"
            );
            let outline = explain(engine, &sql).unwrap();
            assert_eq!(outline.steps.len(), 4);
            assert_eq!(outline.steps[0].sql, "SELECT 1");
            assert_eq!(outline.steps[1].title, "Recursive step");
            assert_eq!(outline.steps[2].sql, "UNION ALL");
            let trace = outline.trace.unwrap();
            assert!(trace.labels.values().any(|&tag| tag == "Step"));
            assert!(outline.steps.iter().all(|s| !s.hint.contains("Returns  ·")));
            assert_eq!(trace.feedback.len(), 1);
            assert_eq!(trace.order.len(), 4);
            let lines = trace.routes_for_test();
            assert!(
                lines.iter().any(|s| s.contains("Result (total)")),
                "{lines:?}"
            );
            assert!(
                lines
                    .iter()
                    .any(|s| s.contains("Next rows") && s.contains("Previous rows")),
                "{lines:?}"
            );
        }
    }

    #[test]
    fn nested_windows_trace_partition_sort_values_and_union_positions() {
        let sql = "WITH combined AS (WITH recent AS (
            SELECT customer_id, id FROM orders
            UNION ALL SELECT id, tenant_id FROM orders)
            SELECT customer_id, RANK() OVER w AS pos FROM recent
            WINDOW w AS (PARTITION BY customer_id ORDER BY id DESC))
            SELECT c.name, x.pos FROM customers c JOIN combined x ON c.id=x.customer_id";
        for engine in [Engine::Postgres, Engine::Mysql, Engine::SqlServer] {
            let outline = explain(engine, sql).unwrap();
            assert!(outline.steps.iter().any(|s| s.hint.contains("Ranks ties")));
            assert_eq!(
                outline
                    .steps
                    .first()
                    .unwrap()
                    .hint
                    .contains("SQL Server preview"),
                engine == Engine::SqlServer
            );
            let trace = outline.trace.unwrap();
            let lines = trace.routes_for_test();
            for (start, end) in [
                ("Branch 2 (id)", "recent (customer_id)"),
                ("Branch 2 (tenant_id)", "recent (id)"),
                ("recent (customer_id)", "(pos)"),
                ("recent (id)", "(pos)"),
                ("(pos)", "Result (pos)"),
            ] {
                assert!(
                    lines.iter().any(|s| s.contains(start) && s.contains(end)),
                    "{start} {end} {lines:?}"
                );
            }
            assert_eq!(trace.equalities.len(), 1);
        }
    }
}
