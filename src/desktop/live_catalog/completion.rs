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
    pub references: Option<(String, String)>,
    pub primary: bool,
    pub keys: Vec<ForeignKey>,
    pub incomplete: bool,
}

/// One constraint, stored on its first child column. Indices are local to this snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct ForeignKey {
    pub name: String,
    pub pairs: Vec<(usize, usize)>,
    pub optional: bool,
    pub unique: bool,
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
                Ok(Self(Job::Server(ServerJob(runtime.spawn(async move {
                    // Multiple visible catalogs may exceed the four active driver slots.
                    let _permit = tokio::time::timeout(SERVER_TIMEOUT, JOBS.acquire())
                        .await
                        .map_err(|_| Issue::Busy)?
                        .map_err(|_| Issue::Unavailable)?;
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
    !name.is_empty() && name.len() <= MAX_NAME_BYTES && !name.chars().any(super::unsafe_control)
}

#[derive(Default)]
pub(super) struct ColumnList {
    columns: Vec<SchemaColumn>,
    bytes: usize,
    incomplete: bool,
}

impl ColumnList {
    fn add(&mut self, ns: &str, table: &str, name: &str, primary: bool) -> bool {
        let last = self.columns.len();
        if !self.push(ns, table, name) {
            return false;
        }
        if let Some(column) = self.columns.get_mut(last) {
            column.primary = primary;
        }
        true
    }

    /// Return false once the snapshot's row or byte budget is full.
    pub(super) fn push(&mut self, namespace: &str, relation: &str, name: &str) -> bool {
        if ![namespace, relation, name].into_iter().all(usable_name) {
            self.incomplete = true;
            return true;
        }
        let bytes = size_of::<SchemaColumn>() + namespace.len() + relation.len() + name.len();
        if self.columns.len() >= MAX_COLUMNS || self.bytes + bytes > MAX_METADATA_BYTES {
            self.incomplete = true;
            return false;
        }
        self.columns.push(SchemaColumn {
            namespace: namespace.to_owned(),
            relation: relation.to_owned(),
            name: name.to_owned(),
            references: None,
            primary: false,
            keys: vec![],
            incomplete: false,
        });
        self.bytes += bytes;
        true
    }

    pub(super) fn finish(mut self) -> Vec<SchemaColumn> {
        if (self.incomplete || self.columns.len() == MAX_COLUMNS)
            && let Some(first) = self.columns.first_mut()
        {
            first.incomplete = true;
        }
        self.columns
    }
}

// Namespace, child, column, parent namespace, parent, column, constraint, ordinal, arity, flags.
// Bit 0 = nullable child column, bit 1 = an unconditional unique key covers the child tuple.
pub(super) type Link = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    i32,
    i32,
    i32,
);
pub(super) fn attach_links(
    mut columns: Vec<SchemaColumn>,
    links: Option<Vec<Link>>,
) -> Vec<SchemaColumn> {
    use std::collections::{BTreeMap, HashMap};
    let mut incomplete = links.as_ref().is_none_or(|links| links.len() > 512);
    let indices: HashMap<_, _> = columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            (
                (c.namespace.as_str(), c.relation.as_str(), c.name.as_str()),
                i,
            )
        })
        .collect();
    let mut groups = BTreeMap::new();
    for (ns, t, c, pns, p, k, name, pos, n, flags) in links.into_iter().flatten().take(512) {
        let child = indices.get(&(ns.as_str(), t.as_str(), c.as_str()));
        let parent = indices.get(&(pns.as_str(), p.as_str(), k.as_str()));
        if let (Some(&i), Some(&j)) = (child, parent)
            && usable_name(&name)
        {
            groups
                .entry((ns, t, name))
                .or_insert_with(Vec::new)
                .push((pos, n, i, j, flags));
        } else {
            incomplete = true;
        }
    }
    let mut seen = std::collections::HashSet::new();
    for ((_, _, name), mut parts) in groups {
        parts.sort_unstable();
        let first_parent = &columns[parts[0].3];
        if !parts
            .iter()
            .enumerate()
            .all(|(offset, &(pos, n, _, j, _))| {
                pos == offset as i32 + 1
                    && n == parts.len() as i32
                    && columns[j].namespace == first_parent.namespace
                    && columns[j].relation == first_parent.relation
            })
        {
            incomplete = true;
            continue;
        }
        let i = parts[0].2;
        // Completion still offers only unambiguous single-column, same-schema joins.
        if parts.len() == 1 && columns[i].namespace == first_parent.namespace {
            let reference = (first_parent.relation.clone(), first_parent.name.clone());
            columns[i].references = seen.insert(i).then_some(reference);
        }
        columns[i].keys.push(ForeignKey {
            name,
            optional: parts.iter().any(|p| p.4 & 1 != 0),
            unique: parts.iter().all(|p| p.4 & 2 != 0),
            pairs: parts.into_iter().map(|(_, _, i, j, _)| (i, j)).collect(),
        });
    }
    if incomplete && let Some(first) = columns.first_mut() {
        first.incomplete = true;
    }
    columns
}

const PG_LINKS: &str = "
 SELECT n.nspname::text,c.relname::text,a.attname::text,m.nspname::text,p.relname::text,b.attname::text,
 f.conname::text,i.pos,cardinality(f.conkey),
 CASE WHEN a.attnotnull OR (f.confmatchtype='f' AND EXISTS (
 SELECT FROM pg_attribute z WHERE z.attrelid=c.oid AND z.attnum=ANY(f.conkey) AND z.attnotnull
 )) THEN 0 ELSE 1 END +
 CASE WHEN EXISTS (SELECT FROM pg_index u WHERE u.indrelid=c.oid AND u.indisunique
 AND u.indisvalid AND u.indpred IS NULL AND u.indexprs IS NULL
 AND NOT EXISTS (SELECT FROM unnest(u.indkey) WITH ORDINALITY AS k(num,ord)
 WHERE ord<=u.indnkeyatts AND NOT (num=ANY(f.conkey)))) THEN 2 ELSE 0 END
 FROM pg_catalog.pg_constraint f
 CROSS JOIN LATERAL generate_subscripts(f.conkey,1) i(pos)
 JOIN pg_catalog.pg_class c ON c.oid=f.conrelid
 JOIN pg_catalog.pg_class p ON p.oid=f.confrelid
 JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
 JOIN pg_catalog.pg_namespace m ON m.oid=p.relnamespace
 JOIN pg_catalog.pg_attribute a ON a.attrelid=c.oid AND a.attnum=f.conkey[i.pos]
 JOIN pg_catalog.pg_attribute b ON b.attrelid=p.oid AND b.attnum=f.confkey[i.pos]
 WHERE f.contype='f' AND f.convalidated
 AND has_column_privilege(c.oid,a.attnum,'SELECT') AND has_column_privilege(p.oid,b.attnum,'SELECT')
 ORDER BY f.oid,i.pos LIMIT 513";
const MYSQL_LINKS:&str = "SELECT /*+ MAX_EXECUTION_TIME(1000) */ k.TABLE_SCHEMA,k.TABLE_NAME,k.COLUMN_NAME,k.REFERENCED_TABLE_SCHEMA,k.REFERENCED_TABLE_NAME,k.REFERENCED_COLUMN_NAME,
 k.CONSTRAINT_NAME, CAST(k.ORDINAL_POSITION AS SIGNED),
 (SELECT COUNT(*) FROM information_schema.KEY_COLUMN_USAGE x WHERE x.TABLE_SCHEMA=k.TABLE_SCHEMA
 AND x.TABLE_NAME=k.TABLE_NAME AND x.CONSTRAINT_NAME=k.CONSTRAINT_NAME),
 CAST(IF(col.IS_NULLABLE='YES',1,0) + IF(EXISTS(
 SELECT 1 FROM information_schema.STATISTICS u
 WHERE u.TABLE_SCHEMA=k.TABLE_SCHEMA AND u.TABLE_NAME=k.TABLE_NAME AND u.NON_UNIQUE=0
 AND u.SEQ_IN_INDEX=1 AND NOT EXISTS (
 SELECT 1 FROM information_schema.STATISTICS z
 WHERE z.TABLE_SCHEMA=u.TABLE_SCHEMA AND z.TABLE_NAME=u.TABLE_NAME AND z.INDEX_NAME=u.INDEX_NAME
 AND NOT EXISTS (SELECT 1 FROM information_schema.KEY_COLUMN_USAGE v
 WHERE v.TABLE_SCHEMA=k.TABLE_SCHEMA AND v.TABLE_NAME=k.TABLE_NAME
 AND v.CONSTRAINT_NAME=k.CONSTRAINT_NAME AND v.COLUMN_NAME=z.COLUMN_NAME))
 ),2,0) AS SIGNED)
 FROM information_schema.KEY_COLUMN_USAGE k
 JOIN information_schema.COLUMNS col ON col.TABLE_SCHEMA=k.TABLE_SCHEMA AND col.TABLE_NAME=k.TABLE_NAME AND col.COLUMN_NAME=k.COLUMN_NAME
 WHERE k.TABLE_SCHEMA=DATABASE() AND k.REFERENCED_TABLE_SCHEMA=k.TABLE_SCHEMA
 ORDER BY k.TABLE_NAME,k.CONSTRAINT_NAME,k.ORDINAL_POSITION LIMIT 513";
const TDS_LINKS: &str = "SELECT TOP (513) s.name,t.name,c.name,r.name,p.name,b.name,f.name,
 a.constraint_column_id, COUNT(*) OVER (PARTITION BY f.object_id),
 CAST(c.is_nullable AS int) + CASE WHEN EXISTS (
 SELECT 1 FROM sys.indexes u WHERE u.object_id=t.object_id AND u.is_unique=1
 AND u.is_disabled=0 AND u.has_filter=0 AND u.is_hypothetical=0 AND u.type IN (1,2)
 AND NOT EXISTS (SELECT 1 FROM sys.index_columns z WHERE z.object_id=t.object_id
 AND z.index_id=u.index_id AND z.key_ordinal>0 AND NOT EXISTS (
 SELECT 1 FROM sys.foreign_key_columns v WHERE v.constraint_object_id=f.object_id
 AND v.parent_column_id=z.column_id))) THEN 2 ELSE 0 END
 FROM sys.foreign_keys f JOIN sys.foreign_key_columns a ON a.constraint_object_id=f.object_id
 JOIN sys.tables t ON t.object_id=a.parent_object_id
 JOIN sys.schemas s ON s.schema_id=t.schema_id
 JOIN sys.columns c ON c.object_id=t.object_id AND c.column_id=a.parent_column_id
 JOIN sys.tables p ON p.object_id=a.referenced_object_id
 JOIN sys.schemas r ON r.schema_id=p.schema_id
 JOIN sys.columns b ON b.object_id=p.object_id AND b.column_id=a.referenced_column_id
 WHERE f.is_disabled=0 AND f.is_not_trusted=0
 ORDER BY f.object_id,a.constraint_column_id";

const POSTGRES_COLUMNS: &str = "
    SELECT n.nspname::text, c.relname::text, a.attname::text,
      CASE WHEN EXISTS (SELECT 1 FROM pg_constraint pk WHERE pk.conrelid=c.oid AND pk.contype='p' AND a.attnum=ANY(pk.conkey)) THEN '1' ELSE '0' END
    FROM pg_catalog.pg_class AS c
    JOIN pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace
    JOIN pg_catalog.pg_attribute AS a ON a.attrelid = c.oid
    WHERE c.relkind IN ('r', 'p', 'f', 'v', 'm') AND a.attnum > 0 AND NOT a.attisdropped
      AND n.nspname <> 'information_schema' AND pg_catalog.left(n.nspname::text, 3) <> 'pg_'
      AND pg_catalog.has_schema_privilege(n.oid, 'USAGE')
      AND pg_catalog.has_column_privilege(c.oid, a.attnum, 'SELECT')
    ORDER BY n.nspname, c.relname, a.attnum
    LIMIT $1";

type MetadataRow = (String, String, String, String);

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
    while let Some((namespace, relation, name, pk)) =
        rows.try_next().await.map_err(postgres_issue)?
    {
        if !columns.add(&namespace, &relation, &name, pk == "1") {
            break;
        }
    }
    drop(rows);
    let links = sqlx::query_as::<_, Link>(PG_LINKS)
        .fetch_all(&mut *transaction)
        .await
        .ok();
    transaction
        .rollback()
        .await
        .map_err(relational::sql_issue)?;
    Ok(attach_links(columns.finish(), links))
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
    SELECT /*+ MAX_EXECUTION_TIME(2500) */ TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, IF(COLUMN_KEY='PRI','1','0')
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
    while let Some((namespace, relation, name, pk)) = rows.try_next().await.map_err(mysql_issue)? {
        if !columns.add(&namespace, &relation, &name, pk == "1") {
            break;
        }
    }
    drop(rows);
    let links = sqlx::query_as::<
        _,
        (
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            i64,
            i64,
            i64,
        ),
    >(MYSQL_LINKS)
    .fetch_all(&mut connection)
    .await
    .ok()
    .map(|rows| {
        rows.into_iter()
            .map(|(a, b, c, d, e, f, g, h, i, j)| {
                (a, b, c, d, e, f, g, h as i32, i as i32, j as i32)
            })
            .collect()
    });
    Ok(attach_links(columns.finish(), links))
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
    SELECT TOP (@P1) s.name, o.name, c.name,
    CASE WHEN EXISTS (SELECT 1 FROM sys.indexes i JOIN sys.index_columns k ON i.object_id=k.object_id AND i.index_id=k.index_id
    WHERE i.is_primary_key=1 AND i.object_id=c.object_id AND k.column_id=c.column_id AND k.key_ordinal>0) THEN 1 ELSE 0 END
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
            && !columns.add(
                namespace,
                relation,
                name,
                row.try_get::<i32, _>(3).map_err(tds_issue)? == Some(1),
            )
        {
            break;
        }
    }
    drop(rows);
    let mut links = None;
    if let Ok(stream) = connection.simple_query(TDS_LINKS).await {
        let links = links.insert(Vec::new());
        let mut stream = stream.into_row_stream();
        while let Some(row) = stream.try_next().await.map_err(tds_issue)? {
            let field = |i| row.try_get::<&str, _>(i).ok().flatten().map(str::to_owned);
            if let (
                Some(n),
                Some(t),
                Some(c),
                Some(m),
                Some(p),
                Some(k),
                Some(key),
                Some(pos),
                Some(count),
                Some(flags),
            ) = (
                field(0),
                field(1),
                field(2),
                field(3),
                field(4),
                field(5),
                field(6),
                row.try_get::<i32, _>(7).map_err(tds_issue)?,
                row.try_get::<i32, _>(8).map_err(tds_issue)?,
                row.try_get::<i32, _>(9).map_err(tds_issue)?,
            ) {
                links.push((n, t, c, m, p, k, key, pos, count, flags));
            }
        }
    }
    Ok(attach_links(columns.finish(), links))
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
    fn links_require_visible_unambiguous_endpoints_in_one_schema() {
        let mut list = ColumnList::default();
        list.push("app", "orders", "buyer");
        list.push("app", "users", "id");
        let columns = list.finish();
        let link: Link = (
            "app".into(),
            "orders".into(),
            "buyer".into(),
            "app".into(),
            "users".into(),
            "id".into(),
            "fk".into(),
            1,
            1,
            0,
        );
        assert!(
            attach_links(columns.clone(), Some(vec![link.clone()]))[0]
                .references
                .is_some()
        );
        assert!(
            attach_links(columns.clone(), Some(vec![link.clone(), link.clone()]))[0]
                .references
                .is_none()
        );
        assert!(
            attach_links(columns[..1].to_vec(), Some(vec![link]))[0]
                .references
                .is_none()
        );
    }
    #[test]
    fn composite_references_require_all_visible_columns_and_keep_schema_identity() {
        let mut list = ColumnList::default();
        for (ns, t, c) in [
            ("shop", "orders", "x"),
            ("shop", "orders", "y"),
            ("shop", "people", "a"),
            ("crm", "people", "a"),
            ("crm", "people", "b"),
        ] {
            list.push(ns, t, c);
        }
        let columns = list.finish();
        let part = |c: &str, k: &str, pos| -> Link {
            (
                "shop".into(),
                "orders".into(),
                c.into(),
                "crm".into(),
                "people".into(),
                k.into(),
                "customer".into(),
                pos,
                2,
                2 + i32::from(pos == 2),
            )
        };
        let one = part("x", "b", 1);
        let two = part("y", "a", 2);
        let partial = attach_links(columns.clone(), Some(vec![one.clone()]));
        assert!(partial[0].incomplete && partial[0].keys.is_empty());
        let full = attach_links(columns, Some(vec![two, one]));
        assert!(full[0].keys[0].optional && full[0].keys[0].unique);
        assert_eq!(full[0].keys[0].pairs, [(0, 4), (1, 3)]);
        assert!(full.iter().all(|c| c.references.is_none()));
    }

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
                references: None,
                primary: false,
                keys: vec![],
                incomplete: true,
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
