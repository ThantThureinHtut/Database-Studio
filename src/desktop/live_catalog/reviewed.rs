//! Native-only, single-use SQLite review. Model text never reaches sqlx.
use super::{
    Engine, Field, Kind, ProfileDraft,
    create_adapters::{SQLITE_WRITER, verify_open_sqlite},
    create_plan::{CreatePlan, quoted_identifier},
    relational::open_sqlite_file,
    sqlite_read::FileIdentity,
};
use crate::desktop::assistant::{Change, Operation, identifier};
use crate::desktop::storage::file::{publish_new, stage_file};
use serde_json::Value;
use sqlx::{AssertSqlSafe, Connection, Row, SqliteConnection};
use std::io::Write;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq)]
pub(in crate::desktop) enum Error {
    Denied,
    Changed,
    Unsupported,
    Values,
    Rejected,
    Busy,
    Unknown,
    File,
}
impl Error {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Denied => {
                "Enable Reviewed CREATE and Assistant edits in a Local / Test SQLite connection."
            }
            Self::Changed => "The file, table, row or review changed. Refresh and review again.",
            Self::Unsupported => {
                "Use a simple SQLite table with an INTEGER primary key named id and TEXT or INTEGER fields. Triggers, cascades and generated values are blocked."
            }
            Self::Values => {
                "Enter a list with an integer id followed by the requested values. Check data types, required values and unchanged fields."
            }
            Self::Rejected => {
                "SQLite rejected the change. Check the constraints and permission to edit."
            }
            Self::Busy => "Another writer is active. Wait for it to finish.",
            Self::Unknown => {
                "Outcome unknown. Reopen and inspect the file before making another change."
            }
            Self::File => {
                "Choose a new .sqlite file in a writable folder. Existing files are protected."
            }
        }
    }
}
impl From<sqlx::Error> for Error {
    fn from(_: sqlx::Error) -> Self {
        Self::Rejected
    }
}
type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, PartialEq, Eq)]
pub(in crate::desktop) struct Target {
    pub path: PathBuf,
    identity: FileIdentity,
    generation: u64,
}
impl Target {
    pub fn new(draft: &ProfileDraft, identity: FileIdentity, generation: u64) -> Option<Self> {
        let path = PathBuf::from(draft.value(Field::File));
        (draft.engine == Engine::Sqlite
            && draft.allows_live_creation()
            && draft.reviewed_edits
            && path.is_absolute())
        .then_some(Self {
            path,
            identity,
            generation,
        })
    }
    async fn open(&self, read: bool) -> Result<SqliteConnection> {
        self.identity
            .verify_path(&self.path)
            .await
            .map_err(|_| Error::Changed)?;
        let canonical = tokio::fs::canonicalize(&self.path)
            .await
            .map_err(|_| Error::Changed)?;
        let mut db = open_sqlite_file(&canonical, read)
            .await
            .map_err(|_| Error::Changed)?;
        self.verify(&mut db).await?;
        Ok(db)
    }
    async fn verify(&self, db: &mut SqliteConnection) -> Result<()> {
        verify_open_sqlite(db, &self.path, self.identity)
            .await
            .map_err(|_| Error::Changed)
    }
}
#[derive(PartialEq, Debug)]
struct Snapshot {
    revision: i64,
    ddl: String,
    before: Value,
    after: Value,
}
pub(in crate::desktop) struct Review {
    target: Target,
    change: Change,
    values: Value,
    snapshot: Snapshot,
    started: Instant,
}
fn quote(name: &str) -> String {
    quoted_identifier(Engine::Sqlite, name)
}

async fn read_row(
    db: &mut SqliteConnection,
    table: &str,
    names: &[String],
    id: i64,
) -> Result<Value> {
    // Bound each cell in SQLite, before the driver allocates it. Preserve storage classes.
    let fields = names
        .iter()
        .map(|name| {
            let n = quote(name);
            format!("typeof({n}), CASE WHEN length(CAST({n} AS BLOB)) <= 512 THEN {n} END")
        })
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT {fields} FROM main.{} WHERE id = ? LIMIT 2",
        quote(table)
    );
    let rows = sqlx::query(AssertSqlSafe(sql))
        .bind(id)
        .fetch_all(db)
        .await?;
    if rows.is_empty() {
        return Ok(Value::Null);
    }
    let [row] = rows.as_slice() else {
        return Err(Error::Unsupported);
    };
    let mut object = serde_json::Map::new();
    for (i, name) in names.iter().enumerate() {
        let value = match row.try_get::<String, _>(2 * i)?.as_str() {
            "null" => Value::Null,
            "integer" => Value::from(row.try_get::<i64, _>(2 * i + 1)?),
            "text" => Value::from(row.try_get::<String, _>(2 * i + 1)?),
            _ => return Err(Error::Unsupported),
        };
        object.insert(name.clone(), value);
    }
    Ok(Value::Object(object))
}

async fn inspect(db: &mut SqliteConnection, change: &Change, values: &Value) -> Result<Snapshot> {
    let revision = sqlx::query_scalar("PRAGMA main.schema_version")
        .fetch_one(&mut *db)
        .await?;
    let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(&mut *db)
        .await?;
    let unsafe_schema: i64 = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema
          WHERE type='trigger' OR upper(sql) LIKE 'CREATE VIRTUAL%'
             OR (type='table' AND upper(sql) LIKE '%REFERENCES%'))",
    )
    .fetch_one(&mut *db)
    .await?;
    if enabled != 1 || unsafe_schema != 0 {
        return Err(Error::Unsupported);
    }
    let ddl: String = sqlx::query_scalar(
        "SELECT sql FROM main.sqlite_schema
         WHERE type='table' AND name=? AND length(CAST(sql AS BLOB))<=8192",
    )
    .bind(&change.table)
    .fetch_optional(&mut *db)
    .await?
    .ok_or(Error::Changed)?;
    CreatePlan::parse(Engine::Sqlite, &ddl).map_err(|_| Error::Unsupported)?;
    let indexes: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pragma_index_list(?, 'main') WHERE origin='c'")
            .bind(&change.table)
            .fetch_one(&mut *db)
            .await?;
    if indexes != 0 {
        return Err(Error::Unsupported);
    }
    let fields = sqlx::query(
        "SELECT name,upper(type),pk,hidden,dflt_value IS NOT NULL
         FROM pragma_table_xinfo(?, 'main') LIMIT 18",
    )
    .bind(&change.table)
    .fetch_all(&mut *db)
    .await?;
    if fields.is_empty() || fields.len() > 17 {
        return Err(Error::Unsupported);
    }
    let mut names = Vec::new();
    for field in fields {
        let name = field.try_get::<String, _>(0)?;
        let kind = field.try_get::<String, _>(1)?;
        let pk = field.try_get::<i64, _>(2)?;
        if !identifier(&name)
            || field.try_get::<i64, _>(3)? != 0
            || field.try_get::<i64, _>(4)? != 0
            || !matches!(kind.as_str(), "TEXT" | "INTEGER")
            || (if name == "id" {
                pk != 1 || kind != "INTEGER"
            } else {
                pk != 0
            })
        {
            return Err(Error::Unsupported);
        }
        if let Some(value) = values.get(&name)
            && !(value.is_null()
                || (kind == "INTEGER" && value.is_i64())
                || (kind == "TEXT" && value.as_str().is_some_and(|s| s.len() <= 512)))
        {
            return Err(Error::Values);
        }
        names.push(name);
    }
    if let Operation::AddColumn(_) = change.op {
        if names
            .iter()
            .any(|n| n.eq_ignore_ascii_case(&change.columns[0]))
        {
            return Err(Error::Changed);
        }
        return Ok(Snapshot {
            revision,
            ddl,
            before: Value::Null,
            after: Value::Null,
        });
    }
    if !names.iter().any(|n| n == "id")
        || !change
            .columns
            .iter()
            .all(|n| names.contains(n) && values.get(n).is_some())
        || values.as_object().map(|m| m.len()) != Some(change.columns.len() + 1)
    {
        return Err(Error::Values);
    }
    let id = values["id"].as_i64().ok_or(Error::Values)?;
    let before = read_row(db, &change.table, &names, id).await?;
    if before.is_null() != (change.op == Operation::Insert) {
        return Err(Error::Changed);
    }
    let after = match change.op {
        Operation::Delete => Value::Null,
        _ => Value::Object(
            names
                .into_iter()
                .map(|n| {
                    let value = values.get(&n).unwrap_or(&before[&n]).clone();
                    (n, value)
                })
                .collect(),
        ),
    };
    if before == after {
        return Err(Error::Values);
    }
    Ok(Snapshot {
        revision,
        ddl,
        before,
        after,
    })
}

impl Review {
    pub async fn prepare(target: Target, change: Change, input: String) -> Result<Self> {
        if input.len() > 8192 {
            return Err(Error::Values);
        }
        if !identifier(&change.table)
            || change
                .columns
                .iter()
                .any(|n| !identifier(n) || n.eq_ignore_ascii_case("id"))
            || matches!(&change.op,Operation::AddColumn(kind) if !matches!(kind.as_str(),"TEXT"|"INTEGER")||change.columns.len()!=1)
        {
            return Err(Error::Unsupported);
        }
        let values = if matches!(change.op, Operation::AddColumn(_)) {
            Value::Null
        } else {
            let parts: Vec<Value> = serde_json::from_str(&input).map_err(|_| Error::Values)?;
            if parts.len() != change.columns.len() + 1 {
                return Err(Error::Values);
            }
            Value::Object(
                std::iter::once("id".to_string())
                    .chain(change.columns.iter().cloned())
                    .zip(parts)
                    .collect(),
            )
        };
        let mut db = target.open(true).await?;
        let mut tx = db.begin().await?;
        let snapshot = inspect(&mut tx, &change, &values).await?;
        target.verify(&mut tx).await?;
        tx.rollback().await?;
        Ok(Self {
            target,
            change,
            values,
            snapshot,
            started: Instant::now(),
        })
    }
    pub fn target(&self) -> &Target {
        &self.target
    }
    pub fn confirmation(&self) -> String {
        let action = match self.change.op {
            Operation::Insert => "INSERT",
            Operation::Update => "UPDATE",
            Operation::Delete => "DELETE",
            Operation::AddColumn(_) => "ALTER",
        };
        format!("{action} {}", self.change.table)
    }
    pub fn description(&self) -> String {
        let sql = self.change.sql(Engine::Sqlite);
        if matches!(self.change.op, Operation::AddColumn(_)) {
            return format!("{sql}\nOne new nullable column. Existing rows will show NULL.");
        }
        let display = |v: &Value| {
            if v.is_null() {
                "(no row)".to_string()
            } else {
                let json = serde_json::to_string_pretty(v).unwrap_or_default();
                json.chars()
                    .map(|c| {
                        if c.is_ascii() {
                            c.to_string()
                        } else {
                            c.escape_unicode().to_string()
                        }
                    })
                    .collect::<String>()
            }
        };
        format!(
            "{sql}\nExactly 1 row by id.\nBefore\n{}\nAfter\n{}",
            display(&self.snapshot.before),
            display(&self.snapshot.after)
        )
    }
    async fn execute(&self, db: &mut SqliteConnection) -> Result<()> {
        self.target.verify(db).await?;
        if self.started.elapsed() > Duration::from_secs(120)
            || inspect(db, &self.change, &self.values).await? != self.snapshot
        {
            return Err(Error::Changed);
        }
        let mut query = sqlx::query(AssertSqlSafe(self.change.sql(Engine::Sqlite)));
        if !matches!(self.change.op, Operation::AddColumn(_)) {
            for field in &self.change.columns {
                let value = &self.values[field];
                query = match value {
                    Value::Null => query.bind(None::<String>),
                    Value::String(s) => query.bind(s.clone()),
                    _ => query.bind(value.as_i64().ok_or(Error::Values)?),
                };
            }
            query = query.bind(self.values["id"].as_i64().ok_or(Error::Values)?);
        }
        let affected = query.execute(&mut *db).await?.rows_affected();
        if !matches!(self.change.op, Operation::AddColumn(_)) {
            let row = if self.snapshot.before.is_null() {
                &self.snapshot.after
            } else {
                &self.snapshot.before
            };
            let names = row
                .as_object()
                .ok_or(Error::Changed)?
                .keys()
                .cloned()
                .collect::<Vec<_>>();
            if affected != 1
                || read_row(
                    db,
                    &self.change.table,
                    &names,
                    self.values["id"].as_i64().ok_or(Error::Values)?,
                )
                .await?
                    != self.snapshot.after
            {
                return Err(Error::Changed);
            }
        }
        self.target.verify(db).await
    }
    pub async fn apply(self, current: Target, confirmation: String) -> Result<()> {
        if current != self.target || confirmation != self.confirmation() {
            return Err(Error::Denied);
        }
        let _writer = SQLITE_WRITER.try_acquire().map_err(|_| Error::Busy)?;
        let mut db = self.target.open(false).await?;
        // Acquire the writer lock BEFORE re-reading all original values. No lock during review.
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        if let Err(e) = self.execute(&mut tx).await {
            tx.rollback().await.map_err(|_| Error::Unknown)?;
            return Err(e);
        }
        tx.commit().await.map_err(|_| Error::Unknown)
    }
}

pub(in crate::desktop) async fn create_file(path: &Path, tables: Vec<String>) -> Result<()> {
    if !path.is_absolute()
        || !matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("sqlite" | "db" | "sqlite3")
        )
        || tables.len() > 8
    {
        return Err(Error::File);
    }
    let mut db = SqliteConnection::connect("sqlite::memory:").await?;
    sqlx::query("PRAGMA user_version=0")
        .execute(&mut db)
        .await?;
    for sql in tables {
        let plan = CreatePlan::parse(Engine::Sqlite, &sql).map_err(|_| Error::Unsupported)?;
        if plan.kind() != Kind::Table || plan.namespace().is_some() {
            return Err(Error::Unsupported);
        }
        sqlx::query(AssertSqlSafe(plan.sql().to_owned()))
            .execute(&mut db)
            .await?;
    }
    let bytes = db.serialize(None).await?;
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        stage_file(
            &path,
            None,
            |file| file.write_all(&bytes),
            |temp| publish_database(temp, &path),
        )
        .map(|_| ())
        .map_err(|_| Error::File)
    })
    .await
    .map_err(|_| Error::Unknown)?
}

fn publish_database(temp: &Path, path: &Path) -> std::io::Result<()> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        match std::fs::symlink_metadata(sidecar) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err(std::io::ErrorKind::AlreadyExists.into()),
        }
    }
    publish_new(temp, path)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::desktop::{
        assistant::{Plan, parse},
        profile::Environment,
    };
    fn change(text: &str) -> Change {
        let Plan::Change(c) = parse(Engine::Sqlite, text).unwrap() else {
            panic!()
        };
        c
    }
    #[test]
    fn reviewed_changes_require_current_permission_identity_and_exact_row() {
        let _serial = super::super::create_adapters::SQLITE_WRITE_TEST
            .lock()
            .unwrap();
        super::super::tests::test_runtime().block_on(async {
            let path = std::env::temp_dir().join(format!(
                "review-{}.sqlite",
                crate::desktop::assistant::inbox::code().unwrap()
            ));
            let tables =
                vec!["CREATE TABLE staff (id INTEGER PRIMARY KEY, name TEXT NOT NULL)".to_owned()];
            create_file(&path, tables.clone()).await.unwrap();
            assert_eq!(create_file(&path, tables.clone()).await, Err(Error::File));
            let identity = FileIdentity::read(&path).await.unwrap().unwrap();
            let mut p = ProfileDraft::default();
            p.select_engine(Engine::Sqlite);
            p.live = true;
            p.live_create = true;
            p.session.local_read_only = false;
            p.set(Field::File, path.to_str().unwrap().into());
            assert!(Target::new(&p, identity, 1).is_none());
            p.reviewed_edits = true;
            p.session.environment = Environment::Production;
            assert!(Target::new(&p, identity, 1).is_none());
            p.session.environment = Environment::Local;
            let target = Target::new(&p, identity, 1).unwrap();
            let prepare =
                |text: &str, data: &str| Review::prepare(target.clone(), change(text), data.into());
            let insert = r#"{"op":"insert","table":"staff","columns":["name"]}"#;
            let update = r#"{"op":"update","table":"staff","columns":["name"]}"#;
            let delete = r#"{"op":"delete","table":"staff"}"#;
            let add = r#"{"op":"add_column","table":"staff","column":"city","kind":"TEXT"}"#;
            let input = r#"[1,"Sam"]"#;
            let proposal = prepare(insert, input).await.unwrap();
            assert_eq!(
                proposal.apply(target.clone(), "INSERT other".into()).await,
                Err(Error::Denied)
            );
            let proposal = prepare(insert, input).await.unwrap();
            let mut other = target.clone();
            other.generation += 1;
            assert_eq!(
                proposal.apply(other, "INSERT staff".into()).await,
                Err(Error::Denied)
            );
            prepare(insert, input)
                .await
                .unwrap()
                .apply(target.clone(), "INSERT staff".into())
                .await
                .unwrap();
            let mut db = target.open(false).await.unwrap();
            let mut stale = prepare(delete, "[1]").await.unwrap();
            stale.started -= Duration::from_secs(121);
            assert_eq!(
                stale.apply(target.clone(), "DELETE staff".into()).await,
                Err(Error::Changed)
            );
            let outdated = prepare(delete, "[1]").await.unwrap();
            let edit = prepare(update, r#"[1,"Jo"]"#).await.unwrap();
            assert!(edit.description().contains("Sam") && edit.description().contains("Jo"));
            edit.apply(target.clone(), "UPDATE staff".into())
                .await
                .unwrap();
            assert_eq!(
                outdated.apply(target.clone(), "DELETE staff".into()).await,
                Err(Error::Changed)
            );
            let stale = prepare(delete, "[1]").await.unwrap();
            prepare(add, "")
                .await
                .unwrap()
                .apply(target.clone(), "ALTER staff".into())
                .await
                .unwrap();
            assert_eq!(
                stale.apply(target.clone(), "DELETE staff".into()).await,
                Err(Error::Changed)
            );
            let failure = prepare(update, "[1,null]").await.unwrap();
            assert_eq!(
                failure.apply(target.clone(), "UPDATE staff".into()).await,
                Err(Error::Rejected)
            );
            assert_eq!(
                sqlx::query_scalar::<_, String>("SELECT name FROM staff")
                    .fetch_one(&mut db)
                    .await
                    .unwrap(),
                "Jo"
            );
            let stale = prepare(delete, "[1]").await.unwrap();
            sqlx::query("CREATE TRIGGER stop AFTER DELETE ON staff BEGIN DELETE FROM staff; END")
                .execute(&mut db)
                .await
                .unwrap();
            assert_eq!(
                stale.apply(target.clone(), "DELETE staff".into()).await,
                Err(Error::Unsupported)
            );
            sqlx::query("DROP TRIGGER stop")
                .execute(&mut db)
                .await
                .unwrap();
            let replaced = prepare(delete, "[1]").await.unwrap();
            prepare(delete, "[1]")
                .await
                .unwrap()
                .apply(target.clone(), "DELETE staff".into())
                .await
                .unwrap();
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM staff")
                    .fetch_one(&mut db)
                    .await
                    .unwrap(),
                0
            );
            db.close().await.unwrap();
            let old = path.with_extension("previous");
            std::fs::rename(&path, &old).unwrap();
            create_file(&path, tables).await.unwrap();
            assert_eq!(
                replaced.apply(target, "DELETE staff".into()).await,
                Err(Error::Changed)
            );
            std::fs::remove_file(old).unwrap();
            std::fs::remove_file(path).unwrap();
        });
    }
}
