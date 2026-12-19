use super::{
    Credentials, Issue, Kind, Object, create_plan::CreatePlan, database, relational,
    sqlite_read::FileIdentity,
};
use crate::desktop::profile::{Engine, ProfileDraft};
use futures_util::TryStreamExt;
use sqlx::{Connection, Executor, SqlSafeStr, SqliteConnection, mysql::MySqlDatabaseError};
use std::{
    ffi::CStr,
    path::{Path, PathBuf},
};
use tiberius::{Client, error::Error as TdsError};
use tokio::{net::TcpStream, sync::Semaphore};
use tokio_util::compat::Compat;

// Tests on independent fixtures share the same process-wide write permit.
#[cfg(all(test, unix))]
pub(super) static SQLITE_WRITE_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

// SQLite allows one writer. The same file can also appear under two profiles.
pub(super) static SQLITE_WRITER: Semaphore = Semaphore::const_new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum WriteIssue {
    Denied,
    ChangedFile,
    Rejected,
    Unavailable,
    Busy,
    Unsupported,
    Unknown,
}

impl WriteIssue {
    pub(in crate::desktop) fn message(self) -> &'static str {
        match self {
            Self::Denied => {
                "Creation is blocked by the connection mode, database scope, or account permissions."
            }
            Self::ChangedFile => {
                "This SQLite file no longer matches the connection. Reconnect and review the change again."
            }
            Self::Rejected => {
                "The database rejected the create statement. Check for a conflicting name or an invalid definition."
            }
            Self::Unavailable => {
                "Could not prepare the connection. Check the database address, credentials, and TLS settings."
            }
            Self::Busy => {
                "A create operation is already running. Wait for its result before reviewing another change."
            }
            Self::Unsupported => {
                "This connection does not support the required atomic create operation."
            }
            Self::Unknown => {
                "DataStudio could not confirm the outcome. Refresh the catalog before reviewing any further change."
            }
        }
    }
}

pub(super) async fn apply(
    draft: &ProfileDraft,
    credentials: &Credentials,
    plan: &CreatePlan,
    sqlite_identity: Option<FileIdentity>,
) -> Result<Object, WriteIssue> {
    if !draft.allows_live_creation() || draft.ssh || draft.url_mode || draft.engine != plan.engine()
    {
        return Err(WriteIssue::Denied);
    }
    match plan.kind() {
        Kind::Table | Kind::View => {}
        _ => return Err(WriteIssue::Unsupported),
    }

    match plan.engine() {
        Engine::Sqlite => {
            let identity = sqlite_identity.ok_or(WriteIssue::ChangedFile)?;
            sqlite(draft, plan, identity).await
        }
        Engine::Postgres => postgres(draft, credentials, plan).await,
        Engine::Mysql => mysql(draft, credentials, plan).await,
        Engine::SqlServer => sql_server(draft, credentials, plan).await,
        Engine::Mongo | Engine::Redis => Err(WriteIssue::Unsupported),
    }
}

fn approved_sql(plan: &CreatePlan, object: &Object) -> sqlx::AssertSqlSafe<String> {
    // Only the reviewed CREATE grammar can produce this SQL. Its identifiers
    // are quoted for the selected engine and never interpolated by the adapter.
    sqlx::AssertSqlSafe(plan.sql_in_namespace(&object.namespace))
}

pub(super) fn connection_issue(issue: Issue) -> WriteIssue {
    match issue {
        Issue::Authentication | Issue::Permission => WriteIssue::Denied,
        _ => WriteIssue::Unavailable,
    }
}

fn reject_system_namespace(engine: Engine, name: &str) -> Result<(), WriteIssue> {
    let normalized = name.to_ascii_lowercase();
    let reserved = match engine {
        Engine::Postgres => normalized == "information_schema" || normalized.starts_with("pg_"),
        Engine::Mysql => matches!(
            normalized.as_str(),
            "mysql" | "information_schema" | "performance_schema" | "sys"
        ),
        Engine::SqlServer => matches!(normalized.as_str(), "sys" | "information_schema"),
        Engine::Sqlite => normalized != "main",
        Engine::Mongo | Engine::Redis => true,
    };
    if reserved || name.is_empty() || name.chars().any(char::is_control) {
        return Err(WriteIssue::Denied);
    }
    Ok(())
}

fn target(plan: &CreatePlan, namespace: String) -> Result<Object, WriteIssue> {
    reject_system_namespace(plan.engine(), &namespace)?;
    if let Some(source) = plan.source_namespace() {
        reject_system_namespace(plan.engine(), source)?;
    }
    Ok(Object {
        namespace,
        kind: plan.kind(),
        name: plan.name().to_owned(),
    })
}

async fn sqlite(
    draft: &ProfileDraft,
    plan: &CreatePlan,
    identity: FileIdentity,
) -> Result<Object, WriteIssue> {
    let _writer = SQLITE_WRITER.try_acquire().map_err(|_| WriteIssue::Busy)?;
    let object = target(plan, "main".into())?;
    let path = Path::new(draft.value(super::Field::File));
    if !path.is_absolute() {
        return Err(WriteIssue::ChangedFile);
    }
    let canonical = tokio::fs::canonicalize(path)
        .await
        .map_err(|_| WriteIssue::ChangedFile)?;
    verify_sqlite_path(&canonical, identity).await?;
    let mut connection = relational::open_sqlite_file(&canonical, false)
        .await
        .map_err(connection_issue)?;
    let mut transaction = connection
        .begin()
        .await
        .map_err(|_| WriteIssue::Unavailable)?;

    let validation = async {
        verify_open_sqlite(&mut transaction, path, identity).await?;
        sqlx::query(approved_sql(plan, &object))
            .persistent(false)
            .execute(&mut *transaction)
            .await
            .map_err(|error| sqlite_rejection(&error))?;
        if object.kind == Kind::View {
            (&mut *transaction)
                .prepare(sqlite_view_probe(&object.name))
                .await
                .map_err(|error| sqlite_rejection(&error))?;
        }
        verify_open_sqlite(&mut transaction, path, identity).await
    }
    .await;
    if let Err(issue) = validation {
        return match transaction.rollback().await {
            Ok(()) => Err(issue),
            Err(_) => Err(WriteIssue::Unknown),
        };
    }
    transaction
        .commit()
        .await
        .map_err(|_| WriteIssue::Unknown)?;
    Ok(object)
}

async fn verify_sqlite_path(path: &Path, identity: FileIdentity) -> Result<(), WriteIssue> {
    identity
        .verify_path(path)
        .await
        .map_err(|_| WriteIssue::ChangedFile)
}

pub(super) async fn verify_open_sqlite(
    connection: &mut SqliteConnection,
    path: &Path,
    identity: FileIdentity,
) -> Result<(), WriteIssue> {
    let opened_path = {
        let mut handle = connection
            .lock_handle()
            .await
            .map_err(|_| WriteIssue::Unavailable)?;
        let db = handle.as_raw_handle().as_ptr();
        let mut moved: std::ffi::c_int = 0;
        // SQLx pauses its worker while the lock is held. HAS_MOVED writes one int.
        let result = unsafe {
            libsqlite3_sys::sqlite3_file_control(
                db,
                c"main".as_ptr(),
                libsqlite3_sys::SQLITE_FCNTL_HAS_MOVED,
                (&mut moved as *mut std::ffi::c_int).cast(),
            )
        };
        if result != libsqlite3_sys::SQLITE_OK || moved != 0 {
            return Err(WriteIssue::ChangedFile);
        }
        // SQLite owns this string until detach or close. Copy it under the lock.
        let name = unsafe { libsqlite3_sys::sqlite3_db_filename(db, c"main".as_ptr()) };
        if name.is_null() {
            return Err(WriteIssue::ChangedFile);
        }
        let name = unsafe { CStr::from_ptr(name) }
            .to_str()
            .map_err(|_| WriteIssue::ChangedFile)?;
        PathBuf::from(name)
    };
    verify_sqlite_path(&opened_path, identity).await?;
    verify_sqlite_path(path, identity).await
}

fn sqlite_view_probe(name: &str) -> sqlx::SqlStr {
    // SQLite allows declaring a view with unresolved sources. Preparing a
    // bound-scope, zero-row probe resolves its columns before commit.
    let name = name.replace('`', "``");
    sqlx::AssertSqlSafe(format!("SELECT * FROM `main`.`{name}` LIMIT 0")).into_sql_str()
}

async fn postgres(
    draft: &ProfileDraft,
    credentials: &Credentials,
    plan: &CreatePlan,
) -> Result<Object, WriteIssue> {
    let mut connection = relational::connect_postgres(draft, credentials)
        .await
        .map_err(connection_issue)?;
    let mut transaction = connection
        .begin()
        .await
        .map_err(|_| WriteIssue::Unavailable)?;

    let (actual_database, namespace, version) = sqlx::query_as::<_, (String, String, i32)>(
        "SELECT pg_catalog.current_database()::text, nspname::text,
                pg_catalog.current_setting('server_version_num')::integer
         FROM pg_catalog.pg_namespace
         WHERE nspname::text = COALESCE($1, pg_catalog.current_schema()::text)",
    )
    .bind(plan.namespace())
    .fetch_one(&mut *transaction)
    .await
    .map_err(|_| WriteIssue::Unavailable)?;
    if actual_database != database(draft).map_err(connection_issue)?
        || matches!(actual_database.as_str(), "template0" | "template1")
    {
        return Err(WriteIssue::Denied);
    }
    if plan.kind() == Kind::View && version < 150000 {
        return Err(WriteIssue::Unsupported);
    }
    let object = target(plan, namespace)?;

    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *transaction)
        .await
        .map_err(|_| WriteIssue::Unavailable)?;
    if let Err(error) = sqlx::query(approved_sql(plan, &object))
        .persistent(false)
        .execute(&mut *transaction)
        .await
    {
        let issue = postgres_rejection(&error);
        return match transaction.rollback().await {
            Ok(()) => Err(issue),
            Err(_) => Err(WriteIssue::Unknown),
        };
    }
    transaction
        .commit()
        .await
        .map_err(|_| WriteIssue::Unknown)?;
    Ok(object)
}

async fn mysql(
    draft: &ProfileDraft,
    credentials: &Credentials,
    plan: &CreatePlan,
) -> Result<Object, WriteIssue> {
    let mut connection = relational::connect_mysql(draft, credentials)
        .await
        .map_err(connection_issue)?;
    let (actual_database, version, product, name_mode) =
        sqlx::query_as::<_, (String, String, String, u64)>(
            "SELECT DATABASE(), VERSION(), @@version_comment,
                    CAST(@@lower_case_table_names AS UNSIGNED)",
        )
        .fetch_one(&mut connection)
        .await
        .map_err(|_| WriteIssue::Unavailable)?;
    if !mysql_atomic_ddl(&version, &product) {
        return Err(WriteIssue::Unsupported);
    }
    let configured = database(draft).map_err(connection_issue)?;
    if !mysql_database_matches(configured, &actual_database, name_mode) {
        return Err(WriteIssue::Denied);
    }
    let mut object = target(plan, actual_database)?;
    if name_mode == 1 {
        object.name = object.name.to_lowercase();
    }

    // DDL is its own atomic operation on MySQL 8. The plan selects InnoDB.
    // Prevent engine substitution and bound the time spent waiting for metadata locks.
    sqlx::query(
        "SET SESSION sql_mode = IF(
            FIND_IN_SET('NO_ENGINE_SUBSTITUTION', @@sql_mode) > 0,
            @@sql_mode,
            CONCAT_WS(',', NULLIF(@@sql_mode, ''), 'NO_ENGINE_SUBSTITUTION')
        ), SESSION lock_wait_timeout = 5",
    )
    .execute(&mut connection)
    .await
    .map_err(|_| WriteIssue::Unavailable)?;

    sqlx::query(approved_sql(plan, &object))
        .persistent(false)
        .execute(&mut connection)
        .await
        .map_err(|error| mysql_rejection(&error))?;
    Ok(object)
}

fn mysql_atomic_ddl(version: &str, product: &str) -> bool {
    version
        .split('.')
        .next()
        .and_then(|major| major.parse::<u32>().ok())
        .is_some_and(|major| major >= 8)
        && product.to_ascii_lowercase().contains("mysql")
        && !version.to_ascii_lowercase().contains("mariadb")
}

fn mysql_database_matches(configured: &str, actual: &str, name_mode: u64) -> bool {
    match name_mode {
        0 => configured == actual,
        1 | 2 => configured.eq_ignore_ascii_case(actual),
        _ => false,
    }
}

async fn sql_server(
    draft: &ProfileDraft,
    credentials: &Credentials,
    plan: &CreatePlan,
) -> Result<Object, WriteIssue> {
    let mut connection = relational::connect_sql_server(draft, credentials)
        .await
        .map_err(connection_issue)?;
    // A metadata SELECT can enter a system transaction while evaluating its expressions.
    // Capture transaction state before that SELECT to check the session itself.
    let identity = connection
        .query(
            "DECLARE @before_count INT = @@TRANCOUNT, @before_state SMALLINT = XACT_STATE();
             SELECT DB_NAME(), CASE WHEN @P1 IS NULL THEN SCHEMA_NAME()
                    ELSE (SELECT name FROM sys.schemas WHERE schema_id = SCHEMA_ID(@P1)) END,
                    @before_count, @before_state WHERE DB_ID() = DB_ID(@P2)",
            &[
                &plan.namespace(),
                &database(draft).map_err(connection_issue)?,
            ],
        )
        .await
        .map_err(|_| WriteIssue::Unavailable)?
        .into_row()
        .await
        .map_err(|_| WriteIssue::Unavailable)?
        .ok_or(WriteIssue::Unavailable)?;
    let actual_database = identity
        .try_get::<&str, _>(0)
        .map_err(|_| WriteIssue::Unavailable)?
        .ok_or(WriteIssue::Unavailable)?;
    let namespace = identity
        .try_get::<&str, _>(1)
        .map_err(|_| WriteIssue::Unavailable)?
        .ok_or(WriteIssue::Denied)?;
    let transaction_count = identity
        .try_get::<i32, _>(2)
        .map_err(|_| WriteIssue::Unavailable)?;
    let transaction_state = identity
        .try_get::<i16, _>(3)
        .map_err(|_| WriteIssue::Unavailable)?;
    if transaction_count != Some(0)
        || transaction_state != Some(0)
        || database(draft).map_err(connection_issue)? != actual_database
        || plan
            .namespace()
            .is_some_and(|expected| expected != namespace)
        || matches!(
            actual_database.to_ascii_lowercase().as_str(),
            "master" | "msdb" | "model" | "tempdb"
        )
    {
        return Err(WriteIssue::Denied);
    }
    let object = target(plan, namespace.to_owned())?;

    // Session settings must stay active across the subsequent batches.
    tds_batch(
        &mut connection,
        "SET IMPLICIT_TRANSACTIONS OFF; SET LOCK_TIMEOUT 5000;
         SET XACT_ABORT ON; SET ANSI_NULLS ON; SET QUOTED_IDENTIFIER ON;
         BEGIN TRANSACTION;",
    )
    .await
    .map_err(|_| WriteIssue::Unavailable)?;

    // CREATE VIEW must be sent in its own batch.
    if let Err(error) = tds_batch(&mut connection, &plan.sql_in_namespace(&object.namespace)).await
    {
        let issue = tds_rejection(&error);
        return match tds_batch(&mut connection, "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION").await {
            Ok(()) => Err(issue),
            Err(_) => Err(WriteIssue::Unknown),
        };
    }
    tds_batch(
        &mut connection,
        "IF @@TRANCOUNT <> 1 OR XACT_STATE() <> 1
            THROW 50001, 'Expected one committable transaction.', 1;
         COMMIT TRANSACTION;",
    )
    .await
    .map_err(|_| WriteIssue::Unknown)?;
    Ok(object)
}

pub(super) async fn tds_batch(
    connection: &mut Client<Compat<TcpStream>>,
    sql: &str,
) -> Result<(), TdsError> {
    let mut results = connection.simple_query(sql).await?;
    while results.try_next().await?.is_some() {}
    Ok(())
}

fn sqlite_rejection(error: &sqlx::Error) -> WriteIssue {
    if let sqlx::Error::Database(error) = error
        && let Some(code) = error.code().and_then(|code| code.parse::<u16>().ok())
    {
        return match code & 0xff {
            3 | 8 | 23 => WriteIssue::Denied,
            1 | 5 | 6 | 19 => WriteIssue::Rejected,
            _ => WriteIssue::Unknown,
        };
    }
    WriteIssue::Unknown
}

pub(super) fn postgres_rejection(error: &sqlx::Error) -> WriteIssue {
    if let sqlx::Error::Database(error) = error {
        return match error.code().as_deref() {
            Some("42501" | "25006") => WriteIssue::Denied,
            Some(
                "42P04" | "42P06" | "3F000" | "42601" | "42701" | "42703" | "42704" | "42P01"
                | "42P07" | "55P03",
            ) => WriteIssue::Rejected,
            _ => WriteIssue::Unknown,
        };
    }
    WriteIssue::Unknown
}

pub(super) fn mysql_rejection(error: &sqlx::Error) -> WriteIssue {
    if let sqlx::Error::Database(error) = error
        && let Some(error) = error.try_downcast_ref::<MySqlDatabaseError>()
    {
        return match error.number() {
            1044 | 1045 | 1142 | 1143 | 1227 | 1290 => WriteIssue::Denied,
            1007 | 1005 | 1050 | 1054 | 1060 | 1064 | 1146 | 1205 | 1213 => WriteIssue::Rejected,
            _ => WriteIssue::Unknown,
        };
    }
    WriteIssue::Unknown
}

pub(super) fn tds_rejection(error: &TdsError) -> WriteIssue {
    if let TdsError::Server(error) = error {
        return match error.code() {
            229 | 262 | 916 | 15151 | 2760 | 3906 => WriteIssue::Denied,
            1801 | 102 | 156 | 207 | 208 | 1205 | 1222 | 2714 => WriteIssue::Rejected,
            _ => WriteIssue::Unknown,
        };
    }
    WriteIssue::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::profile::Field;

    #[test]
    fn rejects_system_scopes_and_unsupported_mysql_variants() {
        assert_eq!(
            reject_system_namespace(Engine::SqlServer, "INFORMATION_SCHEMA"),
            Err(WriteIssue::Denied)
        );
        assert_eq!(
            reject_system_namespace(Engine::Mysql, "mySQL"),
            Err(WriteIssue::Denied)
        );
        assert_eq!(
            reject_system_namespace(Engine::Postgres, "pg_temp_13"),
            Err(WriteIssue::Denied)
        );
        assert!(!mysql_atomic_ddl("5.7.44", "MySQL Community Server"));
        assert!(!mysql_atomic_ddl("11.6.0-MariaDB", "MariaDB Server"));
        assert!(mysql_atomic_ddl("8.4.1", "MySQL Community Server"));
        assert!(!mysql_database_matches("Sales", "sales", 0));
        assert!(mysql_database_matches("Sales", "sales", 1));
    }

    #[cfg(unix)]
    #[test]
    fn live_sqlite_create_requires_approval_and_reports_real_catalog_identity() {
        let _serial = SQLITE_WRITE_TEST.lock().unwrap();
        use crate::desktop::profile::Environment;
        let path = std::env::temp_dir().join(format!(
            "datastudio-approved-create-{}-{}.sqlite",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        let mut draft = ProfileDraft::default();
        draft.select_engine(Engine::Sqlite);
        draft.set(Field::File, path.to_str().unwrap().into());
        draft.live = true;
        let auth = Credentials::new(String::new(), String::new());
        let plan = CreatePlan::parse(
            Engine::Sqlite,
            "CREATE TABLE approved_orders (id INTEGER PRIMARY KEY)",
        )
        .ok()
        .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        assert_eq!(
            runtime.block_on(apply(&draft, &auth, &plan, None)),
            Err(WriteIssue::Denied),
        );
        draft.live_create = true;
        draft.session.environment = Environment::Production;
        assert_eq!(
            runtime.block_on(apply(&draft, &auth, &plan, None)),
            Err(WriteIssue::Denied),
        );
        draft.session.environment = Environment::Local;
        assert_eq!(
            runtime.block_on(apply(&draft, &auth, &plan, None)),
            Err(WriteIssue::ChangedFile),
        );
        assert!(!path.exists());

        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let _cleanup = Cleanup(path);

        let identity = runtime.block_on(FileIdentity::read(&_cleanup.0)).unwrap();
        let object = runtime
            .block_on(apply(&draft, &auth, &plan, identity))
            .unwrap();
        assert_eq!(
            object,
            Object {
                namespace: "main".into(),
                kind: Kind::Table,
                name: "approved_orders".into(),
            },
        );
        assert_eq!(
            runtime.block_on(apply(&draft, &auth, &plan, identity)),
            Err(WriteIssue::Rejected),
        );
        let broken_view = CreatePlan::parse(
            Engine::Sqlite,
            "CREATE VIEW broken_summary AS SELECT id FROM missing_orders",
        )
        .ok()
        .unwrap();
        assert_eq!(
            runtime.block_on(apply(&draft, &auth, &broken_view, identity)),
            Err(WriteIssue::Rejected),
        );
        let broken_column = CreatePlan::parse(
            Engine::Sqlite,
            "CREATE VIEW broken_column AS SELECT wrong_column FROM approved_orders",
        )
        .ok()
        .unwrap();
        assert_eq!(
            runtime.block_on(apply(&draft, &auth, &broken_column, identity)),
            Err(WriteIssue::Rejected),
        );
        let catalog = runtime.block_on(relational::sqlite(&draft)).ok().unwrap();
        assert_eq!(catalog.database, vec![object]);

        let original = _cleanup.0.with_extension("reviewed.sqlite");
        let reviewed_file = Cleanup(original);
        std::fs::rename(&_cleanup.0, &reviewed_file.0).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&_cleanup.0)
            .unwrap();
        let second_plan = CreatePlan::parse(
            Engine::Sqlite,
            "CREATE TABLE must_not_exist (id INTEGER PRIMARY KEY)",
        )
        .ok()
        .unwrap();
        assert_eq!(
            runtime.block_on(apply(&draft, &auth, &second_plan, identity)),
            Err(WriteIssue::ChangedFile),
        );
        assert_eq!(std::fs::metadata(&_cleanup.0).unwrap().len(), 0);
        runtime.block_on(async {
            let mut other = relational::open_sqlite_file(&_cleanup.0, true)
                .await
                .unwrap();
            assert_eq!(
                verify_open_sqlite(&mut other, &reviewed_file.0, identity.unwrap()).await,
                Err(WriteIssue::ChangedFile),
            );
        });
        draft.set(Field::File, reviewed_file.0.to_str().unwrap().into());
        assert_eq!(
            runtime
                .block_on(relational::sqlite(&draft))
                .unwrap()
                .database,
            catalog.database,
        );
    }

    #[test]
    #[ignore = "requires disposable PostgreSQL and MySQL Kiri fixtures with verified TLS"]
    fn live_network_create_commits_and_reconciles_tables_and_views() {
        let root = std::env::var_os("DATASTUDIO_CREATE_ENGINE_FIXTURES")
            .map(std::path::PathBuf::from)
            .expect("disposable fixture directory");
        let secret = zeroize::Zeroizing::new(
            std::fs::read_to_string(root.join("fixture-password"))
                .expect("disposable fixture password file"),
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let table_name = format!("approved_orders_{suffix}");
        let view_name = format!("approved_summary_{suffix}");
        for (engine, port, name, expected_scope) in [
            (Engine::Postgres, "34779", "postgres", "public"),
            (
                Engine::Mysql,
                "33779",
                "ds_fixture",
                "datastudio_create_fixture",
            ),
        ] {
            let mut draft = ProfileDraft::default();
            draft.select_engine(engine);
            draft.set(Field::Host, "127.0.0.1".into());
            draft.set(Field::Port, port.into());
            draft.set(Field::Database, "datastudio_create_fixture".into());
            draft.live = true;
            draft.live_create = true;
            draft
                .set_sample_ca(Some(root.join("tls/ca.pem").to_str().unwrap()))
                .unwrap();
            let auth = Credentials::new(name.into(), secret.trim().into());
            let table = CreatePlan::parse(
                engine,
                &format!("CREATE TABLE {table_name} (id INTEGER PRIMARY KEY)"),
            )
            .ok()
            .unwrap();
            let view = CreatePlan::parse(
                engine,
                &format!("CREATE VIEW {view_name} AS SELECT id FROM {table_name}"),
            )
            .ok()
            .unwrap();
            let (table_object, view_object, metadata) = runtime.block_on(async {
                let created = apply(&draft, &auth, &table, None).await.unwrap();
                assert_eq!(
                    apply(&draft, &auth, &table, None).await,
                    Err(WriteIssue::Rejected)
                );
                let view = apply(&draft, &auth, &view, None).await.unwrap();
                let catalog = match engine {
                    Engine::Postgres => relational::postgres(&draft, &auth).await,
                    Engine::Mysql => relational::mysql(&draft, &auth).await,
                    _ => unreachable!("only two disposable network fixtures"),
                }
                .ok()
                .unwrap();
                (created, view, catalog)
            });
            assert_eq!(table_object.namespace, expected_scope);
            assert_eq!(view_object.namespace, expected_scope);
            assert_eq!(table_object.kind, Kind::Table);
            assert_eq!(view_object.kind, Kind::View);
            assert!(metadata.database.contains(&table_object));
            assert!(metadata.database.contains(&view_object));
        }
    }
}
