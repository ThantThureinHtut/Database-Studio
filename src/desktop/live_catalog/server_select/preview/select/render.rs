//! Bind names independently in each SELECT. Keep native values through every
//! intermediate block. Only the outer read converts them to grid text.
use super::*;
use std::{cell::RefCell, collections::BTreeSet};
mod stage;

const INVALID: ReadIssue = ReadIssue::InvalidQuery;
type Scope<'s, 't> = &'s [&'s [Binding<'t>]];

#[derive(Clone, Copy)]
enum Kind<'t> {
    Stored(&'t Column),
    Null,
    Number(&'static str),
    Text,
}

impl Kind<'_> {
    fn label(self) -> &'static str {
        match self {
            Self::Stored(c) => c.label,
            Self::Number(label) => label,
            Self::Text => "TEXT",
            Self::Null => "NULL",
        }
    }
    fn numeric(self) -> bool {
        matches!(self, Self::Number(_)) || matches!(self, Self::Stored(c) if c.integer)
    }
    fn text(self) -> bool {
        matches!(self, Self::Text) || matches!(self, Self::Stored(c) if c.text)
    }
    fn check(self) -> Checked<()> {
        if matches!(self, Self::Stored(c) if !c.usable) {
            return Err(ReadIssue::UnsupportedObject);
        }
        Ok(())
    }
    fn comparable(self) -> Checked<()> {
        self.check()?;
        if matches!(self, Self::Stored(c) if !c.comparable) {
            return Err(DENY);
        }
        Ok(())
    }
    fn display(self, engine: Engine, raw: &str) -> (String, Option<String>) {
        if let Self::Stored(c) = self {
            // These are adapter-generated templates, never user SQL. Substitute
            // the final slot for the original qualified catalog reference.
            return (
                c.display.replace(&c.raw, raw),
                c.truncation.as_ref().map(|s| s.replace(&c.raw, raw)),
            );
        }
        match engine {
            Engine::Postgres => (
                format!("pg_catalog.left({raw}::pg_catalog.text, 2049)"),
                None,
            ),
            Engine::Mysql => (
                format!("LEFT(CAST({raw} AS CHAR CHARACTER SET utf8mb4), 2049)"),
                None,
            ),
            Engine::SqlServer => (
                format!("CONVERT(nvarchar(2048), {raw})"),
                Some(format!("DATALENGTH({raw}) > 4096")),
            ),
            _ => (format!("CAST({raw} AS TEXT)"), None),
        }
    }
}

#[derive(Clone)]
struct Value<'t> {
    sql: String,
    name: String,
    kind: Kind<'t>,
}

struct Binding<'t> {
    name: String,
    // INNER/LEFT USING exposes one unqualified key while preserving both
    // original columns for references with a table alias.
    merged: Vec<String>,
    base: bool,
    columns: Vec<Value<'t>>,
}
struct ResultSet<'t> {
    sql: String,
    columns: Vec<Value<'t>>,
    sort: String,
}

struct Compiler<'a, 't> {
    engine: Engine,
    ignore_case: bool,
    guard: &'a str,
    params: &'a [Literal],
    tables: &'t [Table],
    ctes: Vec<Vec<Value<'t>>>,
    slots: Option<Vec<usize>>,
    references: RefCell<BTreeSet<String>>,
    join_columns: Option<(usize, BTreeSet<String>)>,
    track: bool,
    emulate_top: bool,
}

struct Rendered<'t> {
    with: Vec<String>,
    recursive: bool,
    root: ResultSet<'t>,
    cap: usize,
    guarded: bool,
}

impl Block {
    fn cap(&self, engine: Engine) -> usize {
        if engine == Engine::SqlServer && !self.arms.is_empty() {
            MAX_ROWS + 1
        } else {
            self.limit.unwrap_or(MAX_ROWS + 1).min(MAX_ROWS + 1)
        }
    }
}

impl Statement {
    pub(in crate::desktop::live_catalog::server_select::preview) fn build(
        &self,
        engine: Engine,
        tables: &[Table],
        ignore_case: bool,
        guard: &str,
        stage: Option<Stage>,
    ) -> Checked<Query<'_>> {
        let mut compiler = Compiler {
            engine,
            tables,
            ignore_case,
            guard,
            params: &self.params,
            slots: None,
            references: RefCell::default(),
            join_columns: None,
            track: stage.is_some(),
            emulate_top: self.dialect == Engine::SqlServer && engine == Engine::Sqlite,
            ctes: vec![vec![]; self.definitions.len()],
        };
        let mut with = Vec::new();
        for def in &self.definitions {
            let i = def.id;
            let mut result = compiler.member(&def.query, &[], false)?;
            if !def.rename.is_empty() {
                if result.columns.len() != def.rename.len() {
                    return Err(INVALID);
                }
                for (column, name) in result.columns.iter_mut().zip(&def.rename) {
                    column.name.clone_from(name);
                }
            }
            compiler.validate_names(&result.columns)?;
            // Only the seed's typed output is visible in the recursive member.
            if def.recursive {
                compiler.ctes[i] = result.columns.clone();
            }
            compiler.combine(&def.query, &[], false, &mut result)?;
            compiler.ctes[i] = result.columns;
            with.push(format!("w{i} AS ({})", result.sql));
        }

        let root = compiler.block(&self.root, &[], true)?;
        // Validate the complete statement before selecting a different output.
        // All physical sources remain attached to the adapter's permission checks.
        let Rendered {
            with,
            recursive,
            root,
            cap,
            guarded,
        } = if let Some(stage) = stage {
            compiler.stage(self, stage)?
        } else {
            Rendered {
                with,
                recursive: self.definitions.iter().any(|d| d.recursive),
                root,
                cap: self.root.cap(self.dialect),
                guarded: self.root.arms.is_empty(),
            }
        };
        let mut header = vec![];
        let mut items = vec![];
        let mut caps = vec![];
        for (i, column) in root.columns.iter().enumerate() {
            let (display, cap) = column.kind.display(engine, &format!("ds_out.c{i}"));
            items.push(display);
            caps.extend(cap);
            header.push(ReadColumn {
                name: column.name.clone(),
                data_type: column.kind.label(),
            });
        }
        if engine == Engine::SqlServer {
            items.push(if caps.is_empty() {
                "CONVERT(bit, 0)".into()
            } else {
                format!(
                    "CONVERT(bit, CASE WHEN {} THEN 1 ELSE 0 END)",
                    caps.join(" OR ")
                )
            });
        }
        let mut sql = String::new();
        if !with.is_empty() {
            let recursive = recursive && matches!(engine, Engine::Postgres | Engine::Mysql);
            sql.push_str(if recursive {
                "WITH RECURSIVE "
            } else {
                "WITH "
            });
            sql.push_str(&with.join(", "));
            sql.push(' ');
        }
        sql.push_str("SELECT ");
        if engine == Engine::SqlServer {
            sql.push_str(&format!("TOP ({cap}) "));
        }
        sql.push_str(&format!(
            "{} FROM ({}) AS ds_out",
            items.join(", "),
            root.sql
        ));
        // A set-wide identity check covers every SQL Server operand.
        if !guarded && !guard.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(guard);
        }
        sql.push_str(&root.sort);
        if engine != Engine::SqlServer {
            sql.push_str(&format!(" LIMIT {cap}"));
        }
        if sql.len() > 128 * 1024 {
            return Err(ReadIssue::TooLarge);
        }
        Ok(Query {
            sql,
            header,
            params: if let Some(slots) = compiler.slots {
                slots.into_iter().map(|i| &self.params[i]).collect()
            } else if matches!(engine, Engine::Mysql | Engine::Sqlite) {
                self.bind_order.iter().map(|&i| &self.params[i]).collect()
            } else {
                self.params.iter().collect()
            },
        })
    }
}

impl<'t> Compiler<'_, 't> {
    fn eq(&self, a: &str, b: &str) -> bool {
        a == b || self.ignore_case && a.eq_ignore_ascii_case(b)
    }

    fn validate_names(&self, columns: &[Value<'t>]) -> Checked<()> {
        for (i, column) in columns.iter().enumerate() {
            if columns[..i]
                .iter()
                .any(|other| self.eq(&other.name, &column.name))
            {
                return Err(INVALID);
            }
        }
        Ok(())
    }

    fn resolve(&self, field: &Field, scopes: Scope<'_, 't>) -> Checked<Value<'t>> {
        let name = field.name.as_deref().ok_or(DENY)?;
        for scope in scopes.iter().rev() {
            let mut found = None;
            let mut owner_in_scope = false;
            for binding in *scope {
                if field
                    .owner
                    .as_ref()
                    .is_some_and(|q| !self.eq(q, &binding.name))
                {
                    continue;
                }
                if field.owner.is_none() && binding.merged.iter().any(|n| self.eq(name, n)) {
                    continue;
                }
                owner_in_scope = true;
                for col in &binding.columns {
                    if self.eq(name, &col.name) && found.replace(col).is_some() {
                        return Err(INVALID);
                    }
                }
            }
            if let Some(value) = found {
                value.kind.check()?;
                if self.track {
                    self.references.borrow_mut().insert(value.sql.clone());
                }
                return Ok(value.clone());
            }
            // A local alias hides an outer alias even if it lacks the field.
            if owner_in_scope && field.owner.is_some() {
                break;
            }
        }
        Err(INVALID)
    }

    fn input(&self, input: &Input, from: &mut String) -> Checked<Binding<'t>> {
        from.push_str(input.join);
        let mut columns = match &input.source {
            Relation::Base(i) => {
                let table = &self.tables[*i];
                from.push_str(&format!("{} AS s{i}", table.sql));
                let columns = table
                    .columns
                    .iter()
                    .map(|c| Value {
                        name: c.name.clone(),
                        sql: c.raw.clone(),
                        kind: Kind::Stored(c),
                    })
                    .collect();
                return Ok(Binding {
                    base: true,
                    merged: vec![],
                    name: input.name.clone(),
                    columns,
                });
            }
            Relation::Derived(query) => {
                // A FROM subquery is independent. LATERAL/APPLY are not admitted.
                let result = self.block(query, &[], false)?;
                self.validate_names(&result.columns)?;
                from.push_str(&format!("({})", result.sql));
                result.columns
            }
            Relation::Cte(i) => {
                from.push_str(&format!("w{i}"));
                self.ctes
                    .get(*i)
                    .filter(|v| !v.is_empty())
                    .ok_or(DENY)?
                    .clone()
            }
        };
        from.push_str(&format!(" AS r{}", input.id));
        for (i, v) in columns.iter_mut().enumerate() {
            v.sql = format!("r{}.c{i}", input.id);
        }
        Ok(Binding {
            base: false,
            merged: vec![],
            name: input.name.clone(),
            columns,
        })
    }

    fn block(&self, block: &Block, outer: Scope<'_, 't>, root: bool) -> Checked<ResultSet<'t>> {
        let mut first = self.member(block, outer, root)?;
        self.combine(block, outer, root, &mut first)?;
        Ok(first)
    }

    fn combine(
        &self,
        block: &Block,
        outer: Scope<'_, 't>,
        root: bool,
        result: &mut ResultSet<'t>,
    ) -> Checked<()> {
        let emulate = self.emulate_top && !block.arms.is_empty();
        let limit_member = |sql: &mut String, limit: Option<usize>| {
            if emulate && let Some(n) = limit {
                *sql = format!("SELECT * FROM ({sql} LIMIT {n})");
            }
        };
        limit_member(&mut result.sql, block.limit);
        for (all, branch) in &block.arms {
            let mut next = self.member(branch, outer, false)?;
            limit_member(&mut next.sql, branch.limit);
            if next.columns.len() != result.columns.len() {
                return Err(INVALID);
            }
            for (a, b) in result.columns.iter_mut().zip(next.columns) {
                // Keep native UNION type resolution on the server. Use a
                // common display codec only for compatible types.
                a.kind = match (a.kind, b.kind) {
                    (Kind::Null, x) | (x, Kind::Null) => x,
                    (x, y) if x.label() == y.label() => x,
                    (x, y) if x.numeric() && y.numeric() => Kind::Number("NUMBER"),
                    (x, y) if x.text() && y.text() => Kind::Text,
                    _ => return Err(DENY),
                };
            }
            result
                .sql
                .push_str(if *all { " UNION ALL " } else { " UNION " });
            result.sql.push_str(&next.sql);
        }
        if !root {
            result.sql.push_str(&result.sort);
            if self.engine != Engine::SqlServer
                && !emulate
                && let Some(limit) = block.limit
            {
                result.sql.push_str(&format!(" LIMIT {limit}"));
            }
        }
        Ok(())
    }

    fn inputs(
        &self,
        inputs: &[Input],
        outer: Scope<'_, 't>,
    ) -> Checked<(String, Vec<Binding<'t>>)> {
        let mut from = String::new();
        let mut local = Vec::<Binding>::new();
        for input in inputs {
            if local.iter().any(|s| self.eq(&s.name, &input.name)) {
                return Err(INVALID);
            }
            let mut right = self.input(input, &mut from)?;
            if !input.using.is_empty() {
                let mut pairs = vec![];
                for name in &input.using {
                    let field = Field {
                        owner: None,
                        name: Some(name.clone()),
                    };
                    let a = self.resolve(&field, &[&local])?;
                    let b = self.resolve(&field, &[std::slice::from_ref(&right)])?;
                    a.kind.comparable()?;
                    b.kind.comparable()?;
                    pairs.push(format!(
                        "{} {} {}",
                        a.sql,
                        operator(self.engine, "="),
                        b.sql
                    ));
                }
                from.push_str(&format!(" ON {}", pairs.join(" AND ")));
                right.merged.clone_from(&input.using);
            }
            local.push(right);
            if let Some(on) = &input.on {
                // ON can only see this input and the sources already joined.
                let mut scope = outer.to_vec();
                scope.push(&local);
                from.push_str(" ON ");
                from.push_str(&self.conditions(on, &scope)?);
            }
        }
        Ok((from, local))
    }

    fn member(&self, block: &Block, outer: Scope<'_, 't>, root: bool) -> Checked<ResultSet<'t>> {
        let (from, local) = self.inputs(&block.inputs, outer)?;
        let join = self.join_columns.as_ref().filter(|(id, _)| *id == block.id);
        let mut scope = outer.to_vec();
        scope.push(&local);
        let mut columns = Vec::new();
        for (expr, alias) in &block.items {
            if let Expr::Field(Field { owner, name: None }) = expr {
                let before = columns.len();
                for binding in &local {
                    if owner.as_ref().is_some_and(|q| !self.eq(q, &binding.name)) {
                        continue;
                    }
                    for value in &binding.columns {
                        if matches!(value.kind, Kind::Stored(c) if c.hidden) && binding.base {
                            continue;
                        }
                        if join.is_none()
                            && owner.is_none()
                            && binding.merged.iter().any(|n| self.eq(n, &value.name))
                        {
                            continue;
                        }
                        // Only expose fields used by this statement at a JOIN.
                        if join.is_some_and(|(_, used)| !used.contains(&value.sql)) {
                            continue;
                        }
                        value.kind.check()?;
                        if self.track {
                            self.references.borrow_mut().insert(value.sql.clone());
                        }
                        let mut col = value.clone();
                        if join.is_some() {
                            col.name = format!("{}.{}", binding.name, value.name);
                        }
                        columns.push(col);
                    }
                }
                if owner.is_none() {
                    for input in &block.inputs {
                        if !input.using.is_empty() {
                            columns[before..].sort_by_key(|v| {
                                input
                                    .using
                                    .iter()
                                    .position(|n| self.eq(n, &v.name))
                                    .unwrap_or(usize::MAX)
                            });
                        }
                    }
                }
                if before == columns.len() {
                    if join.is_none() {
                        return Err(INVALID);
                    }
                    // COUNT(*) over a Cartesian product needs no stored values.
                    columns.push(Value {
                        sql: "1".into(),
                        name: "Match".into(),
                        kind: Kind::Number("INTEGER"),
                    });
                }
            } else {
                let mut value = self.expr(expr, &scope)?;
                if let Some(alias) = alias {
                    value.name.clone_from(alias);
                }
                if value.name.is_empty() {
                    value.name = format!("Expression {}", columns.len() + 1);
                }
                columns.push(value);
            }
            if columns.len() > MAX_COLUMNS {
                return Err(ReadIssue::TooLarge);
            }
        }
        let mut items: Vec<_> = columns
            .iter()
            .enumerate()
            .map(|(i, v)| format!("{} AS c{i}", v.sql))
            .collect();
        let mut orders = Vec::new();
        for (expr, desc) in &block.order {
            let mut output = if let Expr::Ordinal(i) = expr {
                if *i >= columns.len() {
                    return Err(INVALID);
                }
                Some(*i)
            } else {
                None
            };
            if let Expr::Field(Field {
                owner: None,
                name: Some(n),
            }) = expr
            {
                for (i, col) in columns.iter().enumerate() {
                    if self.eq(n, &col.name) && output.replace(i).is_some() {
                        return Err(INVALID);
                    }
                }
            }
            // A set is ordered by its output names, never a hidden sort
            // column that could change UNION duplicate elimination.
            if !block.arms.is_empty() && output.is_none() {
                return Err(INVALID);
            }
            let value = if let Some(i) = output {
                columns[i].clone()
            } else {
                self.expr(expr, &scope)?
            };
            value.kind.comparable()?;
            let slot = output.or_else(|| columns.iter().position(|c| c.sql == value.sql));
            let mut order = if root {
                let index = if let Some(i) = slot {
                    i
                } else {
                    if block.distinct || items.len() >= MAX_COLUMNS * 2 {
                        return Err(DENY);
                    }
                    let index = items.len();
                    items.push(format!("{} AS c{index}", value.sql));
                    index
                };
                format!("ds_out.c{index}")
            } else if let Some(index) = slot {
                format!("c{index}")
            } else {
                value.sql
            };
            if *desc {
                order.push_str(" DESC");
            }
            orders.push(order);
        }
        let mut sql = "SELECT ".to_owned();
        if block.distinct {
            sql.push_str("DISTINCT ");
        }
        if (!root || !block.arms.is_empty())
            && self.engine == Engine::SqlServer
            && let Some(limit) = block.limit
        {
            sql.push_str(&format!("TOP ({limit}) "));
        }
        sql.push_str(&items.join(", "));
        if !from.is_empty() {
            sql.push_str(" FROM ");
            sql.push_str(&from);
        }
        let mut filters = vec![];
        if root && block.arms.is_empty() && !self.guard.is_empty() {
            filters.push(self.guard.to_string());
        }
        if let Some(condition) = &block.filter {
            filters.push(format!("({})", self.conditions(condition, &scope)?));
        }
        if !filters.is_empty() {
            sql.push_str(&format!(" WHERE {}", filters.join(" AND ")));
        }
        if !block.group.is_empty() {
            let group = block
                .group
                .iter()
                .map(|f| self.resolve(f, &scope).map(|v| v.sql))
                .collect::<Checked<Vec<_>>>()?;
            sql.push_str(&format!(" GROUP BY {}", group.join(", ")));
        }
        if let Some(condition) = &block.having {
            sql.push_str(&format!(" HAVING {}", self.conditions(condition, &scope)?));
        }
        let mut sort = String::new();
        if !orders.is_empty() {
            sort = format!(" ORDER BY {}", orders.join(", "));
        }
        Ok(ResultSet { sql, columns, sort })
    }

    fn expr(&self, expr: &Expr, scope: Scope<'_, 't>) -> Checked<Value<'t>> {
        let mut name = String::new();
        let (sql, kind) = match expr {
            Expr::Field(field) => return self.resolve(field, scope),
            Expr::Window(w) => return self.window(w, scope),
            Expr::Ordinal(_) => return Err(INVALID),
            Expr::Null => ("NULL".to_owned(), Kind::Null),
            Expr::Param(i) => {
                let slot = if let Some(order) = &self.slots {
                    order.iter().position(|n| n == i).ok_or(DENY)?
                } else {
                    *i
                };
                let bind = placeholder(self.engine, self.tables.len(), slot + 1);
                let (kind, cast) = match &self.params[*i] {
                    Literal::Integer(_) => (Kind::Number("INTEGER"), "int8"),
                    Literal::Text(_) => (Kind::Text, "text"),
                };
                let sql = if self.engine == Engine::Postgres {
                    format!("({bind}::pg_catalog.{cast})")
                } else {
                    bind
                };
                (sql, kind)
            }
            Expr::Scalar(block) => {
                let result = self.block(block, scope, false)?;
                let [value] = result.columns.as_slice() else {
                    return Err(INVALID);
                };
                (format!("({})", result.sql), value.kind)
            }
            Expr::Aggregate(function, distinct, arg) => {
                name = format!("{function}(…)");
                let (column, kind) = if matches!(
                    arg.as_ref(),
                    Expr::Field(Field {
                        owner: None,
                        name: None
                    })
                ) {
                    if *function != "COUNT" || *distinct {
                        return Err(DENY);
                    }
                    ("*".to_owned(), Kind::Number("INTEGER"))
                } else {
                    let column = self.expr(arg, scope)?;
                    let kind = match *function {
                        "COUNT" => Kind::Number("INTEGER"),
                        "MAX" | "MIN" => {
                            column.kind.comparable()?;
                            column.kind
                        }
                        "SUM" | "AVG" if column.kind.numeric() => Kind::Number("NUMBER"),
                        _ => return Err(DENY),
                    };
                    (column.sql, kind)
                };
                let prefix = if self.engine == Engine::Postgres {
                    "pg_catalog."
                } else {
                    ""
                };
                let mode = if *distinct { "DISTINCT " } else { "" };
                (format!("{prefix}{function}({mode}{column})"), kind)
            }
            Expr::Math(left, op, right) => {
                let l = self.expr(left, scope)?;
                let r = self.expr(right, scope)?;
                if !l.kind.numeric() || !r.kind.numeric() {
                    return Err(DENY);
                }
                let op = operator(self.engine, op);
                (
                    format!("({} {op} {})", l.sql, r.sql),
                    Kind::Number("NUMBER"),
                )
            }
            Expr::Coalesce(args) => {
                let args = args
                    .iter()
                    .map(|arg| self.expr(arg, scope))
                    .collect::<Checked<Vec<_>>>()?;
                let kind = if args.iter().all(|v| v.kind.numeric()) {
                    Kind::Number("NUMBER")
                } else if args.iter().all(|v| v.kind.text()) {
                    Kind::Text
                } else {
                    return Err(DENY);
                };
                let values = args.into_iter().map(|v| v.sql).collect::<Vec<_>>();
                (format!("COALESCE({})", values.join(", ")), kind)
            }
        };
        Ok(Value { sql, name, kind })
    }

    fn window(&self, w: &Window, scope: Scope<'_, 't>) -> Checked<Value<'t>> {
        let mut args = vec![];
        let mut input = None;
        for (i, expr) in w.args.iter().enumerate() {
            if matches!(
                expr,
                Expr::Field(Field {
                    name: None,
                    owner: None
                })
            ) && w.function == "COUNT"
            {
                args.push("*".to_owned());
                continue;
            }
            let arg = self.expr(expr, scope)?;
            arg.kind.check()?;
            if i == 0 {
                input = Some(arg.kind);
            }
            args.push(arg.sql);
        }
        if let Some(n) = w.offset {
            args.insert(usize::from(!args.is_empty()), n.to_string());
        }
        let kind = match w.function {
            "COUNT" | "ROW_NUMBER" | "RANK" | "DENSE_RANK" | "NTILE" => Kind::Number("INTEGER"),
            "PERCENT_RANK" | "CUME_DIST" => Kind::Number("NUMBER"),
            "SUM" | "AVG" => {
                if !input.is_some_and(Kind::numeric) {
                    return Err(DENY);
                }
                Kind::Number("NUMBER")
            }
            _ => input.ok_or(DENY)?,
        };
        let mut spec = vec![];
        let mut partition = vec![];
        for key in &w.spec.partition {
            let value = self.resolve(key, scope)?;
            value.kind.comparable()?;
            partition.push(value.sql);
        }
        if !partition.is_empty() {
            spec.push(format!("PARTITION BY {}", partition.join(", ")));
        }
        let mut orders = vec![];
        for (field, desc) in &w.spec.order {
            let mut value = self.resolve(field, scope)?;
            value.kind.comparable()?;
            if *desc {
                value.sql.push_str(" DESC");
            }
            orders.push(value.sql);
        }
        if !orders.is_empty() {
            spec.push(format!("ORDER BY {}", orders.join(", ")));
        }
        if !w.spec.frame.is_empty() {
            spec.push(w.spec.frame.clone());
        }
        let prefix = if self.engine == Engine::Postgres {
            "pg_catalog."
        } else {
            ""
        };
        Ok(Value {
            sql: format!(
                "{prefix}{}({}) OVER ({})",
                w.function,
                args.join(", "),
                spec.join(" ")
            ),
            name: format!("{}(…)", w.function),
            kind,
        })
    }

    fn conditions(&self, terms: &Conditions, scope: Scope<'_, 't>) -> Checked<String> {
        let negation = |neg: bool| if neg { "NOT " } else { "" };
        let mut sql = String::new();
        for (join, term) in terms {
            sql.push_str(join);
            let condition = match term {
                PredicateTerm::Group(group) => format!("({})", self.conditions(group, scope)?),
                PredicateTerm::Exists(neg, q) => {
                    format!(
                        "{}EXISTS ({})",
                        negation(*neg),
                        self.block(q, scope, false)?.sql
                    )
                }
                PredicateTerm::In(neg, expr, q) => {
                    let left = self.expr(expr, scope)?;
                    let result = self.block(q, scope, false)?;
                    let [right] = result.columns.as_slice() else {
                        return Err(INVALID);
                    };
                    left.kind.comparable()?;
                    right.kind.comparable()?;
                    format!("{} {}IN ({})", left.sql, negation(*neg), result.sql)
                }
                PredicateTerm::List(neg, expr, args) => {
                    let left = self.expr(expr, scope)?;
                    left.kind.comparable()?;
                    let mut values = vec![];
                    for arg in args {
                        let value = self.expr(arg, scope)?;
                        if !compatible(value.kind, left.kind) {
                            return Err(DENY);
                        }
                        values.push(value.sql);
                    }
                    format!("{} {}IN ({})", left.sql, negation(*neg), values.join(", "))
                }
                PredicateTerm::Compare(left, cmp, right) => {
                    let l = self.expr(left, scope)?;
                    let r = self.expr(right, scope)?;
                    l.kind.comparable()?;
                    r.kind.comparable()?;
                    if matches!(left, Expr::Param(_)) && !compatible(l.kind, r.kind)
                        || matches!(right, Expr::Param(_)) && !compatible(r.kind, l.kind)
                    {
                        return Err(DENY);
                    }
                    format!("{} {} {}", l.sql, operator(self.engine, cmp.sql()), r.sql)
                }
                PredicateTerm::Null(expr, neg) => {
                    format!("{} IS {}NULL", self.expr(expr, scope)?.sql, negation(*neg))
                }
                PredicateTerm::Like(expr, neg, pattern) => {
                    let l = self.expr(expr, scope)?;
                    let r = self.expr(pattern, scope)?;
                    if !l.kind.text() || !r.kind.text() {
                        return Err(DENY);
                    }
                    format!("{} {}LIKE {}", l.sql, negation(*neg), r.sql)
                }
                PredicateTerm::Between(expr, neg, low, high) => {
                    let v = self.expr(expr, scope)?;
                    let a = self.expr(low, scope)?;
                    let b = self.expr(high, scope)?;
                    v.kind.comparable()?;
                    a.kind.comparable()?;
                    b.kind.comparable()?;
                    format!(
                        "{} {}BETWEEN {} AND {}",
                        v.sql,
                        negation(*neg),
                        a.sql,
                        b.sql
                    )
                }
            };
            sql.push_str(&condition);
        }
        Ok(sql)
    }
}

fn compatible(value: Kind<'_>, column: Kind<'_>) -> bool {
    value.numeric() && column.numeric() || value.text() && column.text()
}
