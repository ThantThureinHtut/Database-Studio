use super::catalog::Column;
use super::*;
use std::collections::BTreeSet;

mod input;
type Row = Vec<Value>;
#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
    pub fields: Vec<Column>,
    pub before: Vec<Row>,
    pub after: Vec<Row>,
    evidence: Option<input::Evidence>,
    pub generated: Option<usize>,
}
impl Snapshot {
    fn index(&self, name: &str) -> Result<usize> {
        self.fields
            .iter()
            .position(|c| c.name == name)
            .ok_or(Error::Column)
    }
    fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.fields
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.key.then_some(i))
    }
    fn checked_changes(&self, r: &Request) -> Result<Vec<usize>> {
        if r.plan.kind == Kind::Insert && r.plan.input.is_some() && r.plan.names.is_empty() {
            return Ok(self
                .fields
                .iter()
                .enumerate()
                .filter_map(|(i, c)| {
                    (!(c.auto && r.draft.engine == Engine::SqlServer)).then_some(i)
                })
                .collect());
        }
        let mut indexes = Vec::new();
        for (j, n) in r.plan.names.iter().enumerate() {
            let i = self.index(n)?;
            let c = &self.fields[i];
            if c.key && r.plan.kind == Kind::Update
                || c.auto && r.draft.engine == Engine::SqlServer
                || r.plan.values.iter().any(|row| !c.accepts(&row[j]))
            {
                return Err(Error::Column);
            }
            indexes.push(i);
        }
        Ok(indexes)
    }
    fn predicates(&self, r: &Request, q: &mut Query) -> Result<String> {
        let mut sql = String::new();
        for f in &r.plan.filters {
            let c = &self.fields[self.index(&f.column)?];
            sql.push_str(if sql.is_empty() {
                " WHERE "
            } else if f.or {
                " OR "
            } else {
                " AND "
            });
            sql.push_str(&r.quote(&c.name));
            if f.value == Value::Null {
                sql.push_str(if f.op == Comparison::Equal {
                    " IS NULL"
                } else {
                    " IS NOT NULL"
                });
            } else {
                if !c.accepts(&f.value) {
                    return Err(Error::Column);
                }
                sql.push_str(f.op.sql());
                sql.push_str(&q.bind(r.draft.engine, &f.value));
            }
        }
        Ok(sql)
    }
    fn key_where(&self, r: &Request, q: &mut Query, rows: &[Row]) -> String {
        let tests = rows
            .iter()
            .map(|row| {
                let key = self
                    .keys()
                    .map(|i| {
                        format!(
                            "{}={}",
                            r.quote(&self.fields[i].name),
                            q.bind(r.draft.engine, &row[i])
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" AND ");
                format!("({key})")
            })
            .collect::<Vec<_>>()
            .join(" OR ");
        format!(" WHERE {tests}")
    }
    async fn fetch(
        &self,
        r: &Request,
        db: &mut Db,
        keys: Option<&[Row]>,
        lock: bool,
    ) -> Result<Vec<Row>> {
        let e = r.draft.engine;
        let fields = self
            .fields
            .iter()
            .map(|c| encode(e, c, r.quote(&c.name)))
            .collect::<Vec<_>>()
            .join(",");
        let mut q = Query::new("");
        let predicate = if let Some(rows) = keys {
            self.key_where(r, &mut q, rows)
        } else {
            self.predicates(r, &mut q)?
        };
        let order = self
            .keys()
            .map(|i| r.quote(&self.fields[i].name))
            .collect::<Vec<_>>()
            .join(",");
        let from = format!(
            "{}{}{predicate} ORDER BY {order}",
            r.qualified(),
            hint(e, lock)
        );
        q.text = select(e, lock, &fields, &from);
        decode(
            db.rows(q).await?,
            &self.fields.iter().collect::<Vec<_>>(),
            |_| false,
        )
    }

    pub async fn load(r: &Request, db: &mut Db, lock: bool) -> Result<Self> {
        if lock
            && r.draft.engine == Engine::Postgres
            && let Some(input) = &r.plan.input
            && input.outer()
        {
            input::lock_outer(r, db, input).await?;
        }
        let mut s = Self {
            fields: catalog::columns(db, r).await?,
            before: vec![],
            after: vec![],
            generated: None,
            evidence: None,
        };
        let indexes = s.checked_changes(r)?;
        let values = if let Some(input) = &r.plan.input {
            let read = input::read(r, db, lock, input, &s.fields, &indexes).await?;
            s.evidence = Some(read.evidence);
            s.before = read.before;
            read.values
        } else {
            if r.plan.kind != Kind::Insert {
                s.before = s.fetch(r, db, None, lock).await?;
            }
            r.plan.values.clone()
        };
        if r.plan.kind == Kind::Insert {
            for (i, c) in s.fields.iter().enumerate() {
                if !indexes.contains(&i) {
                    if c.key
                        && c.auto
                        && c.integer
                        && s.keys().count() == 1
                        && (values.len() == 1 || r.plan.input.is_some())
                    {
                        s.generated = Some(i);
                    } else if c.required || c.key || c.auto {
                        return Err(Error::Column);
                    }
                }
            }
            let mut seen = BTreeSet::new();
            for values in &values {
                let mut row = vec![Value::Null; s.fields.len()];
                for (&i, v) in indexes.iter().zip(values) {
                    row[i] = v.clone();
                }
                if s.generated.is_none()
                    && !seen.insert(s.keys().map(|i| row[i].clone()).collect::<Vec<_>>())
                {
                    return Err(Error::Duplicate);
                }
                s.after.push(row);
            }
            if s.generated.is_none() {
                if r.plan.input.is_some() {
                    // A RIGHT JOIN can sort missing source rows first. Display
                    // inserts by destination key, independent of join order.
                    let keys = s.keys().collect::<Vec<_>>();
                    s.after.sort_by(|a, b| {
                        keys.iter().map(|&i| &a[i]).cmp(keys.iter().map(|&i| &b[i]))
                    });
                }
                if !s.after.is_empty() && !s.fetch(r, db, Some(&s.after), lock).await?.is_empty() {
                    return Err(Error::Duplicate);
                }
            } else {
                // Also take a metadata lock before applying an auto-key insert.
                let sql = if r.draft.engine == Engine::SqlServer {
                    format!(
                        "SELECT TOP (1) N'x' FROM {} WITH (UPDLOCK,HOLDLOCK)",
                        r.qualified()
                    )
                } else {
                    format!("SELECT 'x' FROM {} LIMIT 1", r.qualified())
                };
                if lock {
                    db.rows(Query::new(sql)).await?;
                }
            }
        } else if r.plan.kind == Kind::Update {
            s.after = s.before.clone();
            for (pos, row) in s.after.iter_mut().enumerate() {
                let proposed = &values[if r.plan.input.is_some() { pos } else { 0 }];
                for (&i, v) in indexes.iter().zip(proposed) {
                    row[i] = v.clone();
                }
            }
        }
        if lock && catalog::columns(db, r).await? != s.fields {
            return Err(Error::Changed);
        }
        Ok(s)
    }

    pub fn changes(&self) -> usize {
        if self.before.is_empty() {
            self.after.len()
        } else if self.after.is_empty() {
            self.before.len()
        } else {
            self.before
                .iter()
                .zip(&self.after)
                .filter(|(a, b)| a != b)
                .count()
        }
    }
    pub async fn execute(mut self, r: &Request, db: &mut Db) -> Result<usize> {
        let plan = &r.plan;
        let e = r.draft.engine;
        let name = r.qualified();
        let mut q = Query::new("");
        let abort = if e == Engine::Sqlite { " OR ABORT" } else { "" };
        let n = self.changes();
        let count = match plan.kind {
            Kind::Insert => {
                let indexes = self.checked_changes(r)?;
                let fields = indexes
                    .iter()
                    .map(|&i| r.quote(&self.fields[i].name))
                    .collect::<Vec<_>>()
                    .join(",");
                // Fetch each generated id directly. Keep batches below server parameter limits.
                let batch = if self.generated.is_some() { 1 } else { 50 };
                let mut changed = 0;
                for rows in self.after.chunks_mut(batch) {
                    let mut q = Query::new("");
                    let values = rows
                        .iter()
                        .map(|row| {
                            let v = indexes
                                .iter()
                                .map(|&i| q.bind(e, &row[i]))
                                .collect::<Vec<_>>()
                                .join(",");
                            format!("({v})")
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                    q.text = format!("INSERT{abort} INTO {name} ({fields}) VALUES {values}");
                    changed += if let Some(i) = self.generated {
                        let key = r.quote(&self.fields[i].name);
                        let id = if e == Engine::Mysql {
                            if db.change(q).await? != 1 {
                                return Err(Error::Changed);
                            }
                            db.rows(Query::new("SELECT CAST(LAST_INSERT_ID() AS CHAR)"))
                                .await?
                        } else {
                            q.text = match e {
                                Engine::Postgres => format!("{} RETURNING {key}::text", q.text),
                                Engine::SqlServer => format!(
                                    "INSERT INTO {name} ({fields}) OUTPUT CONVERT(nvarchar(48),INSERTED.{key}) VALUES {values}"
                                ),
                                _ => format!("{} RETURNING CAST({key} AS TEXT)", q.text),
                            };
                            db.rows(q).await?
                        };
                        let id = id
                            .first()
                            .and_then(|row| row.first())
                            .and_then(|v| v.as_ref())
                            .and_then(|v| v.parse().ok())
                            .ok_or(Error::Changed)?;
                        rows[0][i] = Value::Int(id);
                        1
                    } else {
                        db.change(q).await?
                    };
                }
                changed
            }
            Kind::Update if plan.input.is_some() => {
                // Each key has its own reviewed assignment, even if several use the same source.
                let indexes = self.checked_changes(r)?;
                let mut changed = 0;
                for (old, new) in self.before.iter().zip(&self.after).filter(|(a, b)| a != b) {
                    let mut q = Query::new("");
                    let sets = indexes
                        .iter()
                        .map(|&i| {
                            format!("{}={}", r.quote(&self.fields[i].name), q.bind(e, &new[i]))
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                    let filter = self.key_where(r, &mut q, std::slice::from_ref(old));
                    q.text = format!("UPDATE {name} SET {sets}{filter}");
                    if db.change(q).await? != 1 {
                        return Err(Error::Changed);
                    }
                    changed += 1;
                }
                changed
            }
            Kind::Update | Kind::Delete => {
                // Never replay the user's broad predicate on newly matching rows.
                let keys: Vec<_> = self
                    .before
                    .iter()
                    .enumerate()
                    .filter(|(i, row)| self.after.get(*i) != Some(*row))
                    .map(|(_, row)| row.clone())
                    .collect();
                let op = if plan.kind == Kind::Delete {
                    format!("DELETE FROM {name}")
                } else {
                    let sets = plan
                        .names
                        .iter()
                        .zip(&plan.values[0])
                        .map(|(name, v)| format!("{}={}", r.quote(name), q.bind(e, v)))
                        .collect::<Vec<_>>()
                        .join(",");
                    format!("UPDATE{abort} {name} SET {sets}")
                };
                q.text = format!("{op}{}", self.key_where(r, &mut q, &keys));
                db.change(q).await?
            }
        };
        if count != n as u64 {
            return Err(Error::Changed);
        }
        let keys = if self.after.is_empty() {
            &self.before
        } else {
            &self.after
        };
        let mut actual = self.fetch(r, db, Some(keys), true).await?;
        actual.sort();
        self.after.sort();
        if actual != self.after {
            return Err(Error::Changed);
        }
        db.file(r).await?;
        Ok(n)
    }
}

fn encode(e: Engine, c: &Column, n: String) -> String {
    // Never truncate a value and then compare the truncated prefix.
    match e {
        Engine::Postgres => {
            format!("CASE WHEN octet_length({n}::text)>512 THEN '!' ELSE 'v'||{n}::text END")
        }
        Engine::Mysql => format!(
            "CASE WHEN OCTET_LENGTH({n})>512 THEN '!' ELSE CONCAT('v',CAST({n} AS CHAR CHARACTER SET utf8mb4)) END"
        ),
        Engine::SqlServer => format!(
            "CASE WHEN DATALENGTH({n})>1024 THEN N'!' ELSE N'v'+CONVERT(nvarchar(1024),{n}) END"
        ),
        _ => {
            let ty = if c.integer { "integer" } else { "text" };
            format!(
                "CASE WHEN {n} IS NULL THEN NULL WHEN typeof({n})<>'{ty}' OR length(CAST({n} AS BLOB))>512 THEN '!' ELSE 'v'||{n} END"
            )
        }
    }
}
fn hint(e: Engine, lock: bool) -> &'static str {
    if e == Engine::SqlServer && lock {
        " WITH (UPDLOCK,HOLDLOCK)"
    } else {
        ""
    }
}
fn select(e: Engine, lock: bool, fields: &str, from: &str) -> String {
    let top = if e == Engine::SqlServer {
        format!("TOP ({}) ", LIMIT + 1)
    } else {
        String::new()
    };
    let limit = if e == Engine::SqlServer {
        String::new()
    } else {
        format!(" LIMIT {}", LIMIT + 1)
    };
    let suffix = if lock && matches!(e, Engine::Postgres | Engine::Mysql) {
        " FOR UPDATE"
    } else {
        ""
    };
    format!("SELECT {top}{fields} FROM {from}{limit}{suffix}")
}
fn decode(
    rows: driver::Raw,
    fields: &[&Column],
    optional: impl Fn(usize) -> bool,
) -> Result<Vec<Row>> {
    if rows.len() > LIMIT {
        return Err(Error::Limit);
    }
    rows.into_iter()
        .map(|row| {
            if row.len() != fields.len() {
                return Err(Error::Changed);
            }
            row.into_iter()
                .zip(fields)
                .enumerate()
                .map(|(i, (opt, c))| {
                    let Some(s) = opt else {
                        return if c.key && !optional(i) {
                            Err(Error::Unsupported)
                        } else {
                            Ok(Value::Null)
                        };
                    };
                    let raw = s.strip_prefix('v').ok_or(Error::Limit)?;
                    if raw.len() > 512
                        || raw
                            .chars()
                            .any(crate::desktop::live_catalog::unsafe_control)
                    {
                        return Err(Error::Limit);
                    }
                    if c.integer {
                        Ok(Value::Int(raw.parse().map_err(|_| Error::Unsupported)?))
                    } else {
                        if let Some((p, s)) = c.decimal {
                            let d = raw.strip_prefix('-').unwrap_or(raw);
                            let (whole, frac) = d.split_once('.').unwrap_or((d, ""));
                            if whole.is_empty()
                                || !whole
                                    .bytes()
                                    .chain(frac.bytes())
                                    .all(|b| b.is_ascii_digit())
                                || whole.trim_start_matches('0').len() > usize::from(p - s)
                                || frac.len() != s as usize
                            {
                                return Err(Error::Unsupported);
                            }
                            return Ok(Value::Decimal(raw.to_owned()));
                        }
                        Ok(Value::Text(raw.to_owned()))
                    }
                })
                .collect()
        })
        .collect()
}
