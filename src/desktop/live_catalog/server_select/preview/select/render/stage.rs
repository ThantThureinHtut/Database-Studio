//! A step is a second output boundary on the validated tree. Never splice SQL
//! from the diagram. Retain only definitions and bindings needed at this boundary.
use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
struct References<'a> {
    children: Vec<(&'a Block, Option<&'a [Input]>)>,
    definitions: BTreeSet<usize>,
    params: BTreeSet<usize>,
}

impl<'a> References<'a> {
    fn scan(block: &'a Block, parent: Option<&'a [Input]>) -> Self {
        let mut refs = Self::default();
        let inputs = &block.inputs[..];
        for (expr, _) in &block.items {
            refs.expr(expr, inputs);
        }
        refs.inputs(inputs);
        for terms in [&block.filter, &block.having].into_iter().flatten() {
            refs.conditions(terms, inputs);
        }
        for (expr, _) in &block.order {
            refs.expr(expr, inputs);
        }
        for (_, arm) in &block.arms {
            refs.children.push((arm, parent));
        }
        refs
    }

    fn inputs(&mut self, inputs: &'a [Input]) {
        for (n, input) in inputs.iter().enumerate() {
            match &input.source {
                Relation::Cte(id) => {
                    self.definitions.insert(*id);
                }
                Relation::Derived(q) => self.children.push((q, None)),
                Relation::Base(_) => {}
            }
            if let Some(on) = &input.on {
                // An ON subquery cannot use its own join as outer input.
                self.conditions(on, &inputs[..n]);
            }
        }
    }

    fn expr(&mut self, e: &'a Expr, inputs: &'a [Input]) {
        match e {
            Expr::Field(_) | Expr::Null | Expr::Ordinal(_) => {}
            Expr::Param(i) => {
                self.params.insert(*i);
            }
            Expr::Scalar(q) => self.children.push((q, Some(inputs))),
            Expr::Math(a, _, b) => {
                self.expr(a, inputs);
                self.expr(b, inputs);
            }
            Expr::Aggregate(_, _, arg) => self.expr(arg, inputs),
            Expr::Coalesce(args) => {
                for e in args {
                    self.expr(e, inputs);
                }
            }
            Expr::Window(w) => {
                for e in &w.args {
                    self.expr(e, inputs);
                }
            }
        }
    }
    fn conditions(&mut self, terms: &'a Conditions, inputs: &'a [Input]) {
        use PredicateTerm::*;
        for (_, term) in terms {
            match term {
                Group(g) => self.conditions(g, inputs),
                Exists(_, q) => self.children.push((q, Some(inputs))),
                In(_, e, q) => {
                    self.expr(e, inputs);
                    self.children.push((q, Some(inputs)));
                }
                Compare(a, _, b) | Like(a, _, b) => {
                    self.expr(a, inputs);
                    self.expr(b, inputs);
                }
                Between(a, _, b, c) => {
                    self.expr(a, inputs);
                    self.expr(b, inputs);
                    self.expr(c, inputs);
                }
                List(_, a, values) => {
                    self.expr(a, inputs);
                    for v in values {
                        self.expr(v, inputs);
                    }
                }
                Null(a, _) => self.expr(a, inputs),
            }
        }
    }

    fn collect(mut self, needed: &mut BTreeSet<usize>) -> Vec<usize> {
        while let Some((child, _)) = self.children.pop() {
            let refs = Self::scan(child, None);
            self.children.extend(refs.children);
            self.params.extend(refs.params);
            self.definitions.extend(refs.definitions);
        }
        needed.extend(self.definitions);
        // Parser IDs are assigned in token order within each lifted definition.
        self.params.into_iter().collect()
    }
}

struct Selection<'a> {
    block: Block,
    parent: Option<&'a [Input]>,
    rename: &'a [String],
    seed_only: Option<usize>,
    join: bool,
}

impl Statement {
    fn selection(&self, stage: Stage, engine: Engine) -> Checked<Selection<'_>> {
        let mut pending = vec![(&self.root, None, None)];
        for def in &self.definitions {
            pending.push((&def.query, None, Some(def)));
        }
        while let Some((q, parent, def)) = pending.pop() {
            let join = match stage {
                Stage::Query(id) | Stage::Member(id) if id == q.id => None,
                Stage::Join(id) if q.inputs.iter().any(|i| i.id == id && !i.join.is_empty()) => {
                    Some(q.inputs.iter().position(|i| i.id == id).ok_or(DENY)?)
                }
                _ => {
                    for (child, outer) in References::scan(q, parent).children {
                        pending.push((child, outer, def));
                    }
                    continue;
                }
            };
            let mut block = q.clone();
            if let Some(index) = join {
                block.inputs.truncate(index + 1);
                block.items = vec![(
                    Expr::Field(Field {
                        owner: None,
                        name: None,
                    }),
                    None,
                )];
                block.distinct = false;
                block.group.clear();
                block.filter = None;
                block.having = None;
                block.arms.clear();
                block.order.clear();
                block.limit = None;
            } else if matches!(stage, Stage::Member(_)) && !block.arms.is_empty() {
                // Only T-SQL TOP belongs to branch one. ORDER BY and LIMIT
                // on the set belong to its combined result.
                block.arms.clear();
                block.order.clear();
                if engine != Engine::SqlServer {
                    block.limit = None;
                }
            }
            let mut rename = &[][..];
            let mut seed_only = None;
            if let Some(d) = def {
                let step = d.recursive && d.query.arms[0].1.id == q.id;
                if (step || d.query.id == q.id)
                    && join.is_none()
                    && (d.recursive || matches!(stage, Stage::Query(_)))
                {
                    rename = &d.rename;
                }
                // Show the first expansion against the anchor, never feed
                // all completed iterations back into the recursive member.
                if d.recursive && (step || d.query.id != q.id) {
                    seed_only = Some(d.id);
                }
            }
            if let Some(d) = def
                && d.recursive
                && stage == Stage::Query(d.query.id)
            {
                // Read the complete fixed point directly. Never apply the
                // recursive expression a second time to the full result.
                block.arms.clear();
                block.distinct = false;
                block.filter = None;
                block.group.clear();
                block.having = None;
                block.inputs = vec![Input {
                    name: d.name.clone(),
                    id: MAX_INPUTS,
                    source: Relation::Cte(d.id),
                    join: "",
                    on: None,
                    using: vec![],
                }];
                block.items = vec![(
                    Expr::Field(Field {
                        owner: None,
                        name: None,
                    }),
                    None,
                )];
            }
            return Ok(Selection {
                block,
                parent,
                rename,
                seed_only,
                join: join.is_some(),
            });
        }
        Err(DENY)
    }
}

impl<'t> Compiler<'_, 't> {
    pub(super) fn stage(&mut self, statement: &Statement, stage: Stage) -> Checked<Rendered<'t>> {
        let selection = statement.selection(stage, statement.dialect)?;
        let used = self.references.take();
        if selection.join {
            self.join_columns = Some((selection.block.id, used));
        }
        // The full plan has already resolved every name. A scalar or predicate
        // that also resolves in isolation is independent of the outer row.
        let correlated = selection.parent.is_some_and(|p| !p.is_empty())
            && self.block(&selection.block, &[], true).is_err();
        let parent = selection.parent.filter(|_| correlated);
        let mut needed = BTreeSet::new();
        let mut params = References::scan(&selection.block, None).collect(&mut needed);
        if let Some(inputs) = parent {
            let mut refs = References::default();
            refs.inputs(inputs);
            let mut outer = refs.collect(&mut needed);
            if self.engine == Engine::Sqlite {
                // A scalar expression alone cannot distinguish no row from
                // one NULL. The existence check repeats the same bindings.
                let inner = params.clone();
                params.extend(outer);
                params.extend(inner);
            } else {
                outer.extend(params);
                params = outer;
            }
        }
        let mut defs = vec![];
        for def in statement.definitions.iter().rev() {
            if !needed.remove(&def.id) {
                continue;
            }
            let mut q = def.query.clone();
            if selection.seed_only == Some(def.id) {
                q.arms.clear();
            }
            let mut bindings = References::scan(&q, None).collect(&mut needed);
            needed.remove(&def.id);
            bindings.extend(params);
            params = bindings;
            defs.push((
                def.id,
                q,
                def.recursive && selection.seed_only != Some(def.id),
            ));
        }
        if !needed.is_empty() || params.len() > 128 {
            return Err(DENY);
        }
        self.slots = Some(params);
        let mut with = vec![];
        let mut recursive = false;
        for (id, q, cycle) in defs.into_iter().rev() {
            let result = self.block(&q, &[], false)?;
            with.push(format!("w{id} AS ({})", result.sql));
            recursive |= cycle;
        }
        let q = &selection.block;
        let (mut root, cap, guarded) = if let Some(inputs) = parent {
            (self.correlated(q, inputs)?, MAX_ROWS + 1, false)
        } else {
            (
                self.block(q, &[], true)?,
                q.cap(statement.dialect),
                q.arms.is_empty(),
            )
        };
        if !selection.rename.is_empty() {
            if selection.rename.len() != root.columns.len() {
                return Err(INVALID);
            }
            for (col, name) in root.columns.iter_mut().zip(selection.rename) {
                col.name.clone_from(name);
            }
        }
        Ok(Rendered {
            with,
            recursive,
            root,
            cap,
            guarded,
        })
    }

    fn correlated(&self, q: &Block, inputs: &[Input]) -> Checked<ResultSet<'t>> {
        let (from, outer) = self.inputs(inputs, &[])?;
        self.references.borrow_mut().clear();
        let inner = self.block(q, &[&outer], false)?;
        let mut fields = vec![];
        let mut columns = vec![];
        for input in outer {
            for mut col in input.columns {
                if self.references.borrow().contains(&col.sql) {
                    fields.push(format!("{} AS c{}", col.sql, fields.len()));
                    col.name = format!("{}.{}", input.name, col.name);
                    columns.push(col);
                }
            }
        }
        if columns.is_empty() || columns.len() + inner.columns.len() > MAX_COLUMNS {
            return Err(DENY);
        }
        let mut source = from;
        if self.engine == Engine::Sqlite {
            // SQLite has no lateral FROM operand. Only a genuine single-value
            // calculation is safe here, never truncate a multi-row predicate.
            if !q.arms.is_empty()
                || !q.group.is_empty()
                || inner.columns.len() != 1
                || !(matches!(q.items[0].0, Expr::Aggregate(..)) || q.limit == Some(1))
            {
                return Err(DENY);
            }
            fields.push(format!("({}) AS c{}", inner.sql, fields.len()));
            source.push_str(&format!(" WHERE EXISTS ({})", inner.sql));
        } else {
            let apply = if self.engine == Engine::SqlServer {
                "CROSS APPLY"
            } else {
                "CROSS JOIN LATERAL"
            };
            source.push_str(&format!(" {apply} ({}) AS ds_step", inner.sql));
            for i in 0..inner.columns.len() {
                fields.push(format!("ds_step.c{i} AS c{}", fields.len()));
            }
        }
        columns.extend(inner.columns);
        Ok(ResultSet {
            sql: format!("SELECT {} FROM {source}", fields.join(", ")),
            columns,
            sort: String::new(),
        })
    }
}
