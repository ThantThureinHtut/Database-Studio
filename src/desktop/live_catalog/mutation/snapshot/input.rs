//! Materialize a bounded join with bound literals, never user SQL.
//! Keep the complete multiset, including unused columns and repeated matches,
//! so a change hidden by projection or DELETE deduplication invalidates approval.
use super::*;
mod formula;
use sourced::{Expr, FieldRef, Input, Join, Wildcard};

#[derive(PartialEq, Eq)]
pub(super) struct Evidence {
    sources: Vec<Vec<Column>>,
    matches: Vec<Row>,
}
pub(super) struct Read {
    pub evidence: Evidence,
    pub before: Vec<Row>,
    pub values: Vec<Row>,
}

struct Scope<'a> {
    aliases: Vec<&'a str>,
    optional: Vec<bool>,
    visible: std::ops::Range<usize>,
    columns: Vec<(usize, &'a Column)>,
}
impl<'a> Scope<'a> {
    fn add(&mut self, alias: &'a str, cols: &'a [Column]) {
        let index = self.aliases.len();
        self.aliases.push(alias);
        self.columns.extend(cols.iter().map(|c| (index, c)));
    }
    fn resolve(&self, field: &FieldRef) -> Result<usize> {
        let mut found = self.columns.iter().enumerate().filter(|(_, (i, c))| {
            self.visible.contains(i)
                && field.name == c.name
                && field.owner.as_deref().is_none_or(|a| a == self.aliases[*i])
        });
        let (i, _) = found.next().ok_or(Error::Column)?;
        if found.next().is_some() {
            return Err(Error::Join);
        }
        Ok(i)
    }
    fn sql(&self, r: &Request, i: usize) -> String {
        let (table, c) = self.columns[i];
        format!("t{table}.{}", r.quote(&c.name))
    }
    // Keep ON predicates attached to their own join. A WHERE on the optional
    // side can deliberately remove null-extended rows.
    fn from(&mut self, r: &Request, input: &Input, q: &mut Query, lock: bool) -> Result<String> {
        let e = r.draft.engine;
        let offset = usize::from(input.target.is_some());
        let separate = offset == 1 && e == Engine::Postgres && !input.sources.is_empty();
        let table = |name: &str, i| format!("{} AS t{i}{}", r.qualified_table(name), hint(e, lock));
        let mut from = String::new();
        if offset == 1 {
            from = table(r.table(), 0);
            if separate {
                from.push_str(" CROSS JOIN ");
                if input.sources.len() > 1 {
                    from.push('(');
                }
            }
        }
        for (i, s) in input.sources.iter().enumerate() {
            let next = i + offset;
            from.push_str(match s.join {
                Join::First => "",
                Join::Inner => " INNER JOIN ",
                Join::Left => " LEFT JOIN ",
                Join::Right => " RIGHT JOIN ",
            });
            from.push_str(&table(&s.table, next));
            if s.join != Join::First {
                self.visible = usize::from(separate)..next + 1;
                let on = self.conditions(r, input, q, Some(i + 1), Some(next))?;
                from.push_str(" ON ");
                from.push_str(&on.join(" AND "));
            }
        }
        if separate && input.sources.len() > 1 {
            from.push(')');
        }
        self.visible = 0..self.aliases.len();
        let mut filters = self.conditions(r, input, q, None, separate.then_some(0))?;
        if offset == 1 && self.optional[0] {
            // A right-only source is evidence for an INSERT, never a
            // destination for UPDATE or DELETE. Exclude it before LIMIT.
            let i = self
                .columns
                .iter()
                .position(|(t, c)| *t == 0 && c.key)
                .ok_or(Error::Column)?;
            filters.push(format!("{} IS NOT NULL", self.sql(r, i)));
        }
        if !filters.is_empty() {
            from.push_str(" WHERE ");
            from.push_str(&filters.join(" AND "));
        }
        Ok(from)
    }
    fn conditions(
        &self,
        r: &Request,
        input: &Input,
        q: &mut Query,
        on: Option<usize>,
        link: Option<usize>,
    ) -> Result<Vec<String>> {
        let mut connected = link.is_none();
        let mut parts = vec![];
        for t in input.tests.iter().filter(|t| t.on_sources == on) {
            if let (Expr::Field(a), Expr::Field(b)) = (&t.lhs, &t.rhs)
                && t.op == Comparison::Equal
            {
                let a = self.columns[self.resolve(a)?].0;
                let b = self.columns[self.resolve(b)?].0;
                connected |= a != b && (Some(a) == link || Some(b) == link);
            }
            parts.push(self.condition(r, q, t)?);
        }
        connected.then_some(parts).ok_or(Error::Join)
    }
}

// PostgreSQL cannot lock the nullable side with FOR UPDATE. Take short
// transaction-scoped locks in a stable order before reading any evidence.
pub(super) async fn lock_outer(r: &Request, db: &mut Db, input: &Input) -> Result<()> {
    let mut names = input
        .sources
        .iter()
        .map(|s| s.table.as_str())
        .collect::<BTreeSet<_>>();
    names.insert(r.table());
    for name in names {
        let mode = if name == r.table() {
            "SHARE ROW EXCLUSIVE"
        } else {
            "SHARE"
        };
        db.change(Query::new(format!(
            "LOCK TABLE ONLY {} IN {mode} MODE",
            r.qualified_table(name)
        )))
        .await?;
    }
    Ok(())
}

pub(super) async fn read(
    r: &Request,
    db: &mut Db,
    lock: bool,
    input: &Input,
    target: &[Column],
    indexes: &[usize],
) -> Result<Read> {
    let e = r.draft.engine;
    let mut sources = vec![];
    for s in &input.sources {
        sources.push(catalog::source_columns(db, r, &s.table).await?);
    }
    let mut scope = Scope {
        aliases: vec![],
        columns: vec![],
        optional: vec![],
        visible: 0..0,
    };
    if let Some(alias) = &input.target {
        scope.add(alias, target);
        scope.optional.push(false);
    }
    let start = usize::from(e == Engine::Postgres && input.target.is_some());
    for (s, cols) in input.sources.iter().zip(&sources) {
        if s.join == Join::Right {
            scope.optional[start..].fill(true);
        }
        scope.add(&s.alias, cols);
        scope.optional.push(s.join == Join::Left);
    }
    scope.visible = 0..scope.aliases.len();
    if scope.columns.len() > 96 {
        return Err(Error::Unsupported);
    }
    let mut q = Query::new("");
    let mut fields = scope
        .columns
        .iter()
        .enumerate()
        .map(|(i, (_, c))| encode(e, c, scope.sql(r, i)))
        .collect::<Vec<_>>();
    // Parameter order matters for MySQL. Render SELECT once, before ON and WHERE.
    fields.extend(scope.projections(r, input, target, indexes, &mut q)?);
    let from = scope.from(r, input, &mut q, lock)?;
    let row_lock = lock && !(e == Engine::Postgres && input.outer());
    q.text = select(e, row_lock, &fields.join(","), &from);
    let columns = scope
        .columns
        .iter()
        .map(|(_, c)| *c)
        .chain(indexes.iter().map(|&i| &target[i]))
        .collect::<Vec<_>>();
    let raw = db.rows(q).await?;
    db.check_calculation().await?;
    let mut matches = decode(raw, &columns, |i| {
        scope
            .columns
            .get(i)
            .is_some_and(|(t, _)| scope.optional[*t])
    })?;
    if lock {
        for (s, cols) in input.sources.iter().zip(&sources) {
            if catalog::source_columns(db, r, &s.table).await? != *cols {
                return Err(Error::Changed);
            }
        }
    }
    // Stable ordering also groups rows by the complete target record.
    matches.sort();
    let mut before: Vec<Row> = vec![];
    let mut values = vec![];
    for row in &matches {
        if input.target.is_some() {
            let old = &row[..target.len()];
            if before.last().is_some_and(|previous| previous == old) {
                if r.plan.kind == Kind::Update {
                    return Err(Error::Ambiguous);
                }
                continue;
            }
            before.push(old.to_vec());
        }
        let proposed = &row[scope.columns.len()..];
        if indexes
            .iter()
            .zip(proposed)
            .any(|(&i, v)| !target[i].accepts(v))
        {
            return Err(Error::Column);
        }
        values.push(proposed.to_vec());
    }
    Ok(Read {
        evidence: Evidence { sources, matches },
        before,
        values,
    })
}
