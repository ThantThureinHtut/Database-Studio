//! Manual SQL changes. Preview releases its connection before native confirmation.
mod catalog;
mod driver;
mod snapshot;
use super::{
    Engine, Field, ProfileDraft,
    create_plan::{check_identifier, quoted_identifier},
    read::ReadSession,
    server_select::{
        Comparison,
        mutation::{Kind, LIMIT, Statement, Value, sourced},
    },
};
use driver::{Db, Query};
use snapshot::Snapshot;
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::desktop) enum Error {
    Denied,
    Target,
    Syntax,
    Unsupported,
    Column,
    Duplicate,
    Ambiguous,
    Join,
    Limit,
    Changed,
    Rejected,
    Busy,
    Unknown,
    RolledBack,
}
impl Error {
    pub fn message(self) -> &'static str {
        match self {
            Self::Denied => {
                "Reconnect in Local / Test with SQL row changes set to Review each. Check your database permissions."
            }
            Self::Target => {
                "Choose a database and schema in the query toolbar. The SQL must match that target."
            }
            Self::Syntax => {
                "Select one INSERT, UPDATE or DELETE. For server joins, use one target, INNER, LEFT or RIGHT JOIN, simple calculations and AND conditions."
            }
            Self::Unsupported => {
                "Cannot verify this table. Check metadata permissions, primary key, triggers, cascades and column types. Use integer, fixed decimal or text columns."
            }
            Self::Column => {
                "Check exact column names, required fields and value types. Primary keys cannot be updated. Supply explicit values for defaults except a single generated integer key."
            }
            Self::Ambiguous => {
                "Several source rows match the same UPDATE target. Narrow the join or filter and preview again."
            }
            Self::Join => {
                "Connect every table with a column equality and qualify ambiguous columns with table aliases."
            }
            Self::Duplicate => {
                "An insert key already exists or appears twice. No rows were inserted."
            }
            Self::Limit => {
                "Review up to 100 rows including repeated join matches. Cells must be at most 512 bytes without control characters."
            }
            Self::Changed => {
                "The review expired or the target, SQL, table or rows changed. Open a fresh preview."
            }
            Self::Rejected => {
                "The database rejected the request. Check permissions, constraints and column types."
            }
            Self::RolledBack => {
                "The database rejected a change or returned unexpected values. The transaction was rolled back."
            }
            Self::Busy => {
                "The review timed out or another operation is busy. Check the connection and preview again."
            }
            Self::Unknown => {
                "Outcome unknown. Reconnect and inspect the rows before making another change. Do not repeat the statement automatically."
            }
        }
    }
}
type Result<T> = std::result::Result<T, Error>;

pub(in crate::desktop) struct Request {
    draft: ProfileDraft,
    session: ReadSession,
    plan: Statement,
    database: String,
    schema: String,
}
impl Request {
    pub fn new(draft: ProfileDraft, session: ReadSession, sql: &str) -> Result<Self> {
        if !draft.allows_sql_changes() {
            return Err(Error::Denied);
        }
        let e = draft.engine;
        let plan = Statement::parse(e, sql).map_err(|_| Error::Syntax)?;
        let (database, schema) = if e == Engine::Sqlite {
            ("main".into(), "main".into())
        } else {
            (
                draft.value(Field::Database).to_owned(),
                draft.query_schema.clone().ok_or(Error::Target)?,
            )
        };
        for name in [&database, &schema, &plan.table] {
            check_identifier(e, name).map_err(|_| Error::Target)?;
        }
        if let Some(input) = &plan.input {
            if let Some(alias) = &input.target {
                check_identifier(e, alias).map_err(|_| Error::Target)?;
            }
            for s in &input.sources {
                if s.schema.as_ref().is_some_and(|a| a != &schema) {
                    return Err(Error::Target);
                }
                check_identifier(e, &s.table).map_err(|_| Error::Target)?;
                check_identifier(e, &s.alias).map_err(|_| Error::Target)?;
            }
        }
        let lower = schema.to_ascii_lowercase();
        if plan.schema.as_ref().is_some_and(|s| *s != schema)
            || matches!(
                lower.as_str(),
                "sys" | "information_schema" | "mysql" | "performance_schema"
            )
            || lower.starts_with("pg_")
            || e == Engine::Mysql && database != schema
            || e == Engine::SqlServer
                && matches!(
                    database.to_ascii_lowercase().as_str(),
                    "master" | "tempdb" | "msdb" | "model"
                )
            || e == Engine::Postgres && matches!(database.as_str(), "template0" | "template1")
            || plan.table.to_ascii_lowercase().starts_with("sqlite_")
        {
            return Err(Error::Target);
        }
        Ok(Self {
            draft,
            session,
            plan,
            database,
            schema,
        })
    }
    fn quote(&self, name: &str) -> String {
        quoted_identifier(self.draft.engine, name)
    }
    fn qualified(&self) -> String {
        self.qualified_table(self.table())
    }
    fn qualified_table(&self, table: &str) -> String {
        format!("{}.{}", self.quote(&self.schema), self.quote(table))
    }
    pub fn sources(&self) -> Option<String> {
        self.plan
            .input
            .as_ref()
            .filter(|input| !input.sources.is_empty())
            .map(|input| {
                input
                    .sources
                    .iter()
                    .map(|s| {
                        let mut label = self.qualified_table(&s.table);
                        if s.alias != s.table {
                            label.push_str(&format!(" AS {}", self.quote(&s.alias)));
                        }
                        label
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            })
    }
    pub fn table(&self) -> &str {
        &self.plan.table
    }
    pub fn action(&self) -> &'static str {
        self.plan.kind.label()
    }
    pub fn database_label(&self) -> &str {
        if self.draft.engine == Engine::Sqlite {
            self.draft.value(Field::File)
        } else {
            &self.database
        }
    }
    pub fn schema(&self) -> &str {
        &self.schema
    }
    pub fn unfiltered(&self) -> bool {
        self.plan.kind != Kind::Insert
            && self.plan.filters.is_empty()
            && self
                .plan
                .input
                .as_ref()
                .is_none_or(|i| i.sources.is_empty() && !i.filtered)
    }
    pub fn start(self) -> Result<Inspection> {
        let rt = super::runtime().ok_or(Error::Busy)?;
        let permit = super::JOBS.try_acquire().map_err(|_| Error::Busy)?;
        Ok(Inspection(rt.spawn(async move {
            let _permit = permit;
            tokio::time::timeout(super::MAX_TIME, async {
                let mut db = Db::start(&self, false).await?;
                let snapshot = Snapshot::load(&self, &mut db, false).await?;
                db.command("ROLLBACK").await?;
                Ok(Review {
                    req: self,
                    snapshot,
                    at: Instant::now(),
                })
            })
            .await
            .map_err(|_| Error::Busy)?
        })))
    }
}
pub(in crate::desktop) struct Inspection(JoinHandle<Result<Review>>);
impl Inspection {
    pub async fn finish(mut self) -> Result<Review> {
        (&mut self.0).await.map_err(|_| Error::Busy)?
    }
}
impl Drop for Inspection {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(in crate::desktop) struct Review {
    req: Request,
    snapshot: Snapshot,
    at: Instant,
}
pub(in crate::desktop) struct Apply(JoinHandle<Result<usize>>);
impl Apply {
    pub async fn finish(self) -> Result<usize> {
        self.0.await.map_err(|_| Error::Unknown)?
    }
}
impl Review {
    pub fn affected(&self) -> usize {
        self.snapshot.changes()
    }
    pub fn matched(&self) -> usize {
        self.snapshot.before.len().max(self.snapshot.after.len())
    }
    pub fn typed(&self) -> bool {
        self.req.plan.kind == Kind::Delete
            || self.matched() > 1
            || self.req.unfiltered()
            || self.req.plan.kind == Kind::Update
                && self.req.plan.input.as_ref().is_some_and(|p| !p.filtered)
    }
    pub fn destructive(&self) -> bool {
        self.req.plan.kind == Kind::Delete
    }
    pub fn columns(&self) -> Vec<String> {
        self.snapshot
            .fields
            .iter()
            .map(|c| c.name.clone())
            .collect()
    }
    pub fn display(&self, index: usize) -> Vec<(String, String)> {
        let s = &self.snapshot;
        let cell = |rows: &[Vec<Value>], i: usize| match rows.get(index).map(|r| &r[i]) {
            None => "—".into(),
            Some(Value::Null) if s.generated == Some(i) => "Generated".into(),
            Some(Value::Null) => "NULL".into(),
            Some(Value::Int(n)) => n.to_string(),
            Some(Value::Decimal(n)) => n.clone(),
            Some(Value::Text(t)) => format!("'{}'", t.replace('\'', "''")),
        };
        (0..s.fields.len())
            .map(|i| (cell(&s.before, i), cell(&s.after, i)))
            .collect()
    }
    pub fn approve(self, confirmation: &str) -> Result<Apply> {
        if !self.req.draft.allows_sql_changes()
            || self.affected() == 0
            || self.typed() && confirmation != self.req.table()
        {
            return Err(Error::Denied);
        }
        if self.at.elapsed() > Duration::from_secs(120) {
            return Err(Error::Changed);
        }
        let rt = super::runtime().ok_or(Error::Busy)?;
        let permit = super::JOBS.try_acquire().map_err(|_| Error::Busy)?;
        let writer = super::CREATIONS.try_acquire().map_err(|_| Error::Busy)?;
        let lite = if self.req.draft.engine == Engine::Sqlite {
            Some(
                super::create_adapters::SQLITE_WRITER
                    .try_acquire()
                    .map_err(|_| Error::Busy)?,
            )
        } else {
            None
        };
        Ok(Apply(rt.spawn(async move {
            let _keep = (permit, writer, lite);
            let mut dispatched = false;
            let result = tokio::time::timeout(super::MAX_TIME, async {
                let r = &self.req;
                let mut db = Db::start(r, true).await?;
                let current = Snapshot::load(r, &mut db, true).await;
                if current.as_ref().ok() != Some(&self.snapshot)
                    || self.at.elapsed() > Duration::from_secs(120)
                {
                    db.command("ROLLBACK").await?;
                    return Err(current.err().unwrap_or(Error::Changed));
                }
                dispatched = true;
                match self.snapshot.execute(r, &mut db).await {
                    Ok(n) => {
                        db.command("COMMIT").await.map_err(|_| Error::Unknown)?;
                        Ok(n)
                    }
                    Err(_) => {
                        db.command("ROLLBACK").await.map_err(|_| Error::Unknown)?;
                        Err(Error::RolledBack)
                    }
                }
            })
            .await;
            result.unwrap_or(Err(if dispatched {
                Error::Unknown
            } else {
                Error::Busy
            }))
        })))
    }
}

#[cfg(test)]
pub(super) mod tests;
