//! The live editor's column suggestions come from bounded, read-only metadata.

use super::{
    Credentials, Engine, Issue, JOBS, MAX_NAME_BYTES, ProfileDraft, check_direct_target, database,
    read::ReadIssue, relational, runtime, sqlite_read,
};
use futures_util::TryStreamExt;
use sqlx::Connection;
use std::{sync::Arc, time::Duration};
use tokio::task::JoinHandle;

const MAX_COLUMNS: usize = 4096;
const MAX_METADATA_BYTES: usize = 2 * 1024 * 1024;
const SERVER_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct SchemaColumn {
    pub namespace: String,
    pub relation: String,
    pub name: String,
}

pub(in crate::desktop) struct ColumnJob(Job);

enum Job {
    Sqlite(sqlite_read::ReadJob<Vec<SchemaColumn>>),
    Server(ServerJob),
}

struct ServerJob(JoinHandle<Result<Vec<SchemaColumn>, Issue>>);

impl Drop for ServerJob {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl ColumnJob {
    pub(in crate::desktop) fn start(
        draft: ProfileDraft,
        auth: Arc<Credentials>,
        sqlite_identity: Option<sqlite_read::FileIdentity>,
    ) -> Result<Self, Issue> {
        check_direct_target(&draft)?;
        match draft.engine {
            Engine::Sqlite => Ok(Self(Job::Sqlite(
                sqlite_read::ReadJob::completion(draft, sqlite_identity.ok_or(Issue::InvalidFile)?)
                    .map_err(sqlite_read_issue)?,
            ))),
            Engine::Postgres | Engine::Mysql | Engine::SqlServer => {
                let runtime = runtime().ok_or(Issue::Unavailable)?;
                let permit = JOBS.try_acquire().map_err(|_| Issue::Busy)?;
                Ok(Self(Job::Server(ServerJob(runtime.spawn(async move {
                    let _permit = permit;
                    tokio::time::timeout(SERVER_TIMEOUT, server_columns(&draft, &auth))
                        .await
                        .map_err(|_| Issue::Timeout)?
                })))))
            }
            _ => Err(Issue::UnsupportedTransport),
        }
    }

    pub(in crate::desktop) async fn finish(self) -> Result<Vec<SchemaColumn>, Issue> {
        match self.0 {
            Job::Sqlite(job) => job.finish().await.map_err(sqlite_read_issue),
            Job::Server(mut job) => (&mut job.0).await.map_err(|_| Issue::Canceled)?,
        }
    }
}

fn sqlite_read_issue(issue: ReadIssue) -> Issue {
    match issue {
        ReadIssue::InvalidFile => Issue::InvalidFile,
        ReadIssue::ChangedFile => Issue::FileChanged,
        ReadIssue::Locked => Issue::FileBusy,
        ReadIssue::Canceled => Issue::Canceled,
        ReadIssue::Timeout => Issue::Timeout,
        ReadIssue::Busy => Issue::Busy,
        _ => Issue::Unavailable,
    }
}

async fn server_columns(
    draft: &ProfileDraft,
    auth: &Credentials,
) -> Result<Vec<SchemaColumn>, Issue> {
    match draft.engine {
        Engine::Postgres => postgres(draft, auth).await,
        Engine::Mysql => mysql(draft, auth).await,
        Engine::SqlServer => sql_server(draft, auth).await,
        _ => Err(Issue::UnsupportedTransport),
    }
}

pub(super) fn usable_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && !name.chars().any(|character| {
            character.is_control()
                || matches!(character, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

#[derive(Default)]
pub(super) struct ColumnList {
    columns: Vec<SchemaColumn>,
    bytes: usize,
}

impl ColumnList {
    /// Return false once the snapshot's row or byte budget is full.
    pub(super) fn push(&mut self, namespace: &str, relation: &str, name: &str) -> bool {
        if ![namespace, relation, name].into_iter().all(usable_name) {
            return true;
        }
        let bytes = size_of::<SchemaColumn>() + namespace.len() + relation.len() + name.len();
        if self.columns.len() >= MAX_COLUMNS || self.bytes + bytes > MAX_METADATA_BYTES {
            return false;
        }
        self.columns.push(SchemaColumn {
            namespace: namespace.to_owned(),
            relation: relation.to_owned(),
            name: name.to_owned(),
        });
        self.bytes += bytes;
        true
    }

    pub(super) fn finish(self) -> Vec<SchemaColumn> {
        self.columns
    }
}

const POSTGRES_COLUMNS: &str = "
    SELECT n.nspname::text, c.relname::text, a.attname::text
    FROM pg_catalog.pg_class AS c
    JOIN pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace
    JOIN pg_catalog.pg_attribute AS a ON a.attrelid = c.oid
    WHERE c.relkind IN ('r', 'p', 'f', 'v', 'm') AND a.attnum > 0 AND NOT a.attisdropped
      AND n.nspname <> 'information_schema' AND pg_catalog.left(n.nspname::text, 3) <> 'pg_'
      AND pg_catalog.has_schema_privilege(n.oid, 'USAGE')
      AND pg_catalog.has_column_privilege(c.oid, a.attnum, 'SELECT')
    ORDER BY n.nspname, c.relname, a.attnum
    LIMIT $1";

type MetadataRow = (String, String, String);

async fn postgres(draft: &ProfileDraft, auth: &Credentials) -> Result<Vec<SchemaColumn>, Issue> {
    let mut connection = relational::connect_postgres(draft, auth).await?;
    let mut transaction = connection.begin().await.map_err(relational::sql_issue)?;
    for setting in [
        "SET TRANSACTION READ ONLY",
        "SET LOCAL search_path = pg_catalog",
        "SET LOCAL lock_timeout = '750ms'",
        "SET LOCAL statement_timeout = '2500ms'",
    ] {
        sqlx::query(setting)
            .execute(&mut *transaction)
            .await
            .map_err(relational::sql_issue)?;
    }
    let mut rows = sqlx::query_as::<_, MetadataRow>(POSTGRES_COLUMNS)
        .bind(MAX_COLUMNS as i64)
        .fetch(&mut *transaction);
    let mut columns = ColumnList::default();
    while let Some((namespace, relation, name)) = rows.try_next().await.map_err(postgres_issue)? {
        if !columns.push(&namespace, &relation, &name) {
            break;
        }
    }
    drop(rows);
    transaction
        .rollback()
        .await
        .map_err(relational::sql_issue)?;
    Ok(columns.finish())
}

fn postgres_issue(error: sqlx::Error) -> Issue {
    if let sqlx::Error::Database(database) = &error
        && matches!(database.code().as_deref(), Some("57014" | "55P03"))
    {
        return Issue::Timeout;
    }
    relational::sql_issue(error)
}

const MYSQL_COLUMNS: &str = "
    SELECT /*+ MAX_EXECUTION_TIME(2500) */ TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME
    FROM information_schema.COLUMNS
    WHERE TABLE_SCHEMA = ? AND CAST(TABLE_SCHEMA AS BINARY) = CAST(DATABASE() AS BINARY)
      AND FIND_IN_SET('select', PRIVILEGES) > 0
    ORDER BY TABLE_NAME, ORDINAL_POSITION
    LIMIT ?";

async fn mysql(draft: &ProfileDraft, auth: &Credentials) -> Result<Vec<SchemaColumn>, Issue> {
    let mut connection = relational::connect_mysql(draft, auth).await?;
    let mut rows = sqlx::query_as::<_, MetadataRow>(MYSQL_COLUMNS)
        .bind(database(draft)?)
        .bind(MAX_COLUMNS as u64)
        .fetch(&mut connection);
    let mut columns = ColumnList::default();
    while let Some((namespace, relation, name)) = rows.try_next().await.map_err(mysql_issue)? {
        if !columns.push(&namespace, &relation, &name) {
            break;
        }
    }
    Ok(columns.finish())
}

fn mysql_issue(error: sqlx::Error) -> Issue {
    if let sqlx::Error::Database(database) = &error
        && database
            .try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>()
            .is_some_and(|mysql| matches!(mysql.number(), 1205 | 3024))
    {
        return Issue::Timeout;
    }
    relational::sql_issue(error)
}

const SQL_SERVER_COLUMNS: &str = "
    SELECT TOP (@P1) s.name, o.name, c.name
    FROM sys.columns AS c
    JOIN sys.objects AS o ON o.object_id = c.object_id
    JOIN sys.schemas AS s ON s.schema_id = o.schema_id
    WHERE o.is_ms_shipped = 0 AND o.type IN ('U', 'V', 'ET') AND c.is_hidden = 0
      AND HAS_PERMS_BY_NAME(QUOTENAME(s.name) + N'.' + QUOTENAME(o.name),
                            'OBJECT', 'SELECT', c.name, 'COLUMN') = 1
    ORDER BY s.name, o.name, c.column_id";

async fn sql_server(draft: &ProfileDraft, auth: &Credentials) -> Result<Vec<SchemaColumn>, Issue> {
    let mut connection = relational::connect_sql_server(draft, auth).await?;
    connection
        .simple_query("SET LOCK_TIMEOUT 750; SET QUERY_GOVERNOR_COST_LIMIT 3;")
        .await
        .map_err(relational::tds_issue)?
        .into_results()
        .await
        .map_err(relational::tds_issue)?;
    let mut rows = connection
        .query(SQL_SERVER_COLUMNS, &[&(MAX_COLUMNS as i32)])
        .await
        .map_err(tds_issue)?
        .into_row_stream();
    let mut columns = ColumnList::default();
    while let Some(row) = rows.try_next().await.map_err(tds_issue)? {
        let field = |index| row.try_get::<&str, _>(index).map_err(tds_issue);
        if let (Some(namespace), Some(relation), Some(name)) = (field(0)?, field(1)?, field(2)?)
            && !columns.push(namespace, relation, name)
        {
            break;
        }
    }
    Ok(columns.finish())
}

fn tds_issue(error: tiberius::error::Error) -> Issue {
    if let tiberius::error::Error::Server(server) = &error
        && matches!(server.code(), 8649 | 1222)
    {
        return Issue::Timeout;
    }
    relational::tds_issue(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_preserve_case_quotes_and_unicode_but_skip_control_or_bidi_text() {
        let mut columns = ColumnList::default();
        assert!(columns.push("App", "Mixed \"Case\"", "Order N°"));
        assert!(columns.push("App", "Mixed \"Case\"", "bad\nname"));
        assert!(columns.push("App", "\u{202e}fake", "name"));
        assert!(columns.push("App", "Table", &"x".repeat(MAX_NAME_BYTES + 1)));
        assert_eq!(
            columns.finish(),
            [SchemaColumn {
                namespace: "App".into(),
                relation: "Mixed \"Case\"".into(),
                name: "Order N°".into(),
            }]
        );
    }

    #[test]
    fn metadata_budget_bounds_both_counts_and_bytes() {
        let mut columns = ColumnList::default();
        for _ in 0..MAX_COLUMNS {
            assert!(columns.push("main", "table", "column"));
        }
        assert!(!columns.push("main", "table", "column"));
        assert_eq!(columns.finish().len(), MAX_COLUMNS);

        let long_name = "a".repeat(MAX_NAME_BYTES);
        let mut columns = ColumnList::default();
        for _ in 0..MAX_COLUMNS {
            if !columns.push(&long_name, &long_name, &long_name) {
                break;
            }
        }
        assert!(columns.bytes <= MAX_METADATA_BYTES);
        assert!(!columns.push(&long_name, &long_name, &long_name));
        assert!(columns.finish().len() < MAX_COLUMNS);
    }

    #[test]
    #[ignore = "requires the disposable PostgreSQL schema completion TLS fixture"]
    fn postgres_metadata_respects_column_grants_and_quoted_names() {
        use crate::desktop::profile::Field;

        let fixture = std::path::PathBuf::from(
            std::env::var_os("DATASTUDIO_SCHEMA_COMPLETE_FIXTURE").expect("disposable TLS fixture"),
        );
        let password = std::fs::read_to_string(fixture.join("input/qa-password.txt"))
            .expect("disposable fixture credentials");
        let mut draft = ProfileDraft::default();
        draft.select_engine(Engine::Postgres);
        draft.live = true;
        draft.set(Field::Host, "localhost".into());
        draft.set(Field::Port, "45019".into());
        draft.set(Field::Database, "schema_qa".into());
        draft
            .set_sample_ca(fixture.join("input/qa-ca.pem").to_str())
            .expect("disposable fixture trust root");
        let auth = Credentials::new("schema_reader".into(), password.trim_end().into());
        let columns = runtime()
            .expect("read runtime")
            .block_on(server_columns(&draft, &auth))
            .expect("metadata from the disposable fixture");

        let inventory = columns
            .iter()
            .filter(|column| column.namespace == "public" && column.relation == "inventory_orders")
            .map(|column| column.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            inventory,
            ["item_id", "warehouse_code", "warehouse_bin", "item_qty"]
        );
        assert!(
            columns
                .iter()
                .any(|column| column.relation == "Warehouse Ledger")
        );
        assert!(
            columns
                .iter()
                .any(|column| column.relation == "inventory_view")
        );
        assert!(columns.iter().any(|column| column.namespace == "audit"));
    }
}
