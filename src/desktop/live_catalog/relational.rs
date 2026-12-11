use super::{Catalog, Credentials, Issue, Kind, ca_path, database, port, user};
use crate::desktop::profile::{Field, ProfileDraft};
use sqlx::{
    ConnectOptions, MySqlConnection, PgConnection, SqliteConnection,
    mysql::{MySqlConnectOptions, MySqlDatabaseError, MySqlSslMode},
    postgres::{PgConnectOptions, PgSslMode},
    sqlite::SqliteConnectOptions,
};
use std::{io, path::Path, time::Duration};
use tiberius::{AuthMethod, Client, Config, EncryptionLevel};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

pub(super) fn sql_issue(error: sqlx::Error) -> Issue {
    match error {
        sqlx::Error::Database(error) => {
            if let Some(error) = error.try_downcast_ref::<MySqlDatabaseError>() {
                return mysql_issue(error.number());
            }
            match error.code().as_deref() {
                Some("3D000") => Issue::DatabaseNotFound,
                Some("28000" | "28P01") => Issue::Authentication,
                Some("42501") => Issue::Permission,
                _ => Issue::Unavailable,
            }
        }
        sqlx::Error::Io(error) => Issue::network(error.kind()),
        sqlx::Error::Tls(_) => Issue::Tls,
        _ => Issue::Unavailable,
    }
}

fn mysql_issue(code: u16) -> Issue {
    match code {
        1044 | 1142 | 1143 | 1227 => Issue::Permission,
        1045 => Issue::Authentication,
        1049 => Issue::DatabaseNotFound,
        _ => Issue::Unavailable,
    }
}

pub(super) fn sqlite_issue(error: sqlx::Error) -> Issue {
    use libsqlite3_sys::{
        SQLITE_BUSY, SQLITE_CANTOPEN, SQLITE_CORRUPT, SQLITE_LOCKED, SQLITE_NOTADB, SQLITE_PERM,
    };
    match error {
        sqlx::Error::Database(error) => {
            let primary = error
                .code()
                .and_then(|code| code.parse::<i32>().ok())
                .map(|code| code & 0xff);
            match primary {
                Some(SQLITE_BUSY | SQLITE_LOCKED) => Issue::FileBusy,
                Some(SQLITE_CANTOPEN | SQLITE_CORRUPT | SQLITE_NOTADB) => Issue::InvalidFile,
                Some(SQLITE_PERM) => Issue::Permission,
                _ => Issue::Unavailable,
            }
        }
        sqlx::Error::Io(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            Issue::Permission
        }
        _ => Issue::Unavailable,
    }
}

pub(super) fn tds_issue(error: tiberius::error::Error) -> Issue {
    use tiberius::error::Error;
    match error {
        Error::Server(error) => match error.code() {
            229 | 916 => Issue::Permission,
            4060 | 4064 => Issue::DatabaseAccess,
            18456 => match error.state() {
                11 | 12 => Issue::Permission,
                38 | 46 | 126 => Issue::DatabaseAccess,
                _ => Issue::Authentication,
            },
            _ => Issue::Unavailable,
        },
        Error::Io { kind, .. } => Issue::network(kind),
        Error::Tls(_) => Issue::Tls,
        _ => Issue::Unavailable,
    }
}

type MetadataRow = (String, String, String);

fn append(catalog: &mut Catalog, rows: Vec<MetadataRow>, server: bool) {
    for (namespace, kind, name) in rows {
        let kind = match kind.as_str() {
            "table" => Kind::Table,
            "view" => Kind::View,
            "materialized view" => Kind::MaterializedView,
            "routine" => Kind::Routine,
            "sequence" => Kind::Sequence,
            "index" => Kind::Index,
            "trigger" => Kind::Trigger,
            "event" => Kind::Event,
            "type" => Kind::Type,
            "extension" => Kind::Extension,
            "assembly" => Kind::Assembly,
            "filegroup" => Kind::Filegroup,
            "database principal" => Kind::DatabasePrincipal,
            "role" => Kind::Role,
            "tablespace" => Kind::Tablespace,
            "login" => Kind::Login,
            "linked server" => Kind::LinkedServer,
            _ => continue,
        };
        catalog.push(server, namespace, kind, name);
    }
}

pub(super) async fn connect_sqlite(
    draft: &ProfileDraft,
    read_only: bool,
) -> Result<SqliteConnection, Issue> {
    open_sqlite_file(Path::new(draft.value(Field::File)), read_only).await
}

pub(super) async fn open_sqlite_file(
    file: &Path,
    read_only: bool,
) -> Result<SqliteConnection, Issue> {
    if !file.is_absolute()
        || !tokio::fs::metadata(file)
            .await
            .is_ok_and(|entry| entry.is_file())
    {
        return Err(Issue::InvalidFile);
    }
    let options = SqliteConnectOptions::new()
        .filename(file)
        .read_only(read_only)
        .create_if_missing(false)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(2))
        .pragma("trusted_schema", "OFF")
        .disable_statement_logging();
    options.connect().await.map_err(sqlite_issue)
}

pub(super) async fn verified_sqlite_reader(
    draft: &ProfileDraft,
) -> Result<(SqliteConnection, super::sqlite_read::FileIdentity), Issue> {
    use super::sqlite_read::FileIdentity;
    let path = Path::new(draft.value(Field::File));
    if !path.is_absolute() {
        return Err(Issue::InvalidFile);
    }
    let identity = FileIdentity::read(path)
        .await
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::PermissionDenied {
                Issue::Permission
            } else {
                Issue::InvalidFile
            }
        })?
        .ok_or(Issue::UnverifiedFile)?;
    let connection = connect_sqlite(draft, true).await?;
    #[cfg(windows)]
    let connection = {
        let mut connection = connection;
        identity.verify_sqlx(&mut connection).await?;
        connection
    };
    Ok((connection, identity))
}

pub(super) async fn sqlite(draft: &ProfileDraft) -> Result<Catalog, Issue> {
    let path = Path::new(draft.value(Field::File));
    let (mut connection, identity) = verified_sqlite_reader(draft).await?;
    let rows = sqlx::query_as::<_, MetadataRow>(
        "SELECT 'main', type, substr(name, 1, 1025)
         FROM main.sqlite_schema
         WHERE type IN ('table','view','index','trigger') AND name NOT GLOB 'sqlite_*'
         ORDER BY type, name LIMIT 1001",
    )
    .fetch_all(&mut connection)
    .await
    .map_err(sql_issue)?;
    identity.verify_path(path).await?;
    let mut catalog = Catalog {
        sqlite_identity: Some(identity),
        ..Catalog::default()
    };
    append(&mut catalog, rows, false);
    Ok(catalog)
}

pub(super) async fn connect_postgres(
    draft: &ProfileDraft,
    credentials: &Credentials,
) -> Result<PgConnection, Issue> {
    // The SQLx constructor imports libpq-style environment options. The connection
    // dialog is the authority for the target, startup options and TLS identity.
    if [
        "PGHOSTADDR",
        "PGOPTIONS",
        "PGSSLCERT",
        "PGSSLKEY",
        "PGSSLROOTCERT",
        "PGREPLICATION",
    ]
    .into_iter()
    .any(|name| std::env::var_os(name).is_some())
    {
        return Err(Issue::ConflictingDriverSettings);
    }
    let mut options = PgConnectOptions::new_without_pgpass()
        .host(draft.value(Field::Host))
        .port(port(draft)?)
        .username(user(credentials)?)
        .password(&credentials.password)
        .database(database(draft)?)
        .ssl_mode(PgSslMode::VerifyFull)
        .disable_statement_logging();
    if let Some(ca) = ca_path(draft).await? {
        options = options.ssl_root_cert(ca);
    }
    options.connect().await.map_err(sql_issue)
}

pub(super) async fn postgres(
    draft: &ProfileDraft,
    credentials: &Credentials,
) -> Result<Catalog, Issue> {
    let mut connection = connect_postgres(draft, credentials).await?;
    let rows = sqlx::query_as::<_, MetadataRow>(
        "SELECT schema_name, kind, object_name FROM (
             SELECT n.nspname::text AS schema_name,
                    CASE c.relkind WHEN 'v' THEN 'view' WHEN 'm' THEN 'materialized view'
                         WHEN 'S' THEN 'sequence' ELSE 'table' END AS kind,
                    c.relname::text AS object_name
             FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
             WHERE c.relkind IN ('r','p','f','v','m','S')
               AND n.nspname NOT IN ('information_schema', 'pg_catalog')
               AND left(n.nspname::text, 3) <> 'pg_'
               AND pg_catalog.has_schema_privilege(n.oid, 'USAGE')
               AND CASE WHEN c.relkind = 'S' THEN pg_catalog.has_sequence_privilege(c.oid, 'USAGE, SELECT')
                        ELSE pg_catalog.has_table_privilege(c.oid, 'SELECT')
                             OR pg_catalog.has_any_column_privilege(c.oid, 'SELECT') END
             UNION ALL
             SELECT n.nspname::text, 'routine', p.proname::text
             FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace
             WHERE n.nspname <> 'information_schema' AND left(n.nspname::text, 3) <> 'pg_'
               AND pg_catalog.has_schema_privilege(n.oid, 'USAGE')
               AND pg_catalog.has_function_privilege(p.oid, 'EXECUTE')
             UNION ALL
             SELECT '', 'extension', extname::text FROM pg_catalog.pg_extension
         ) metadata ORDER BY schema_name, kind, object_name LIMIT 1001"
    ).fetch_all(&mut connection).await.map_err(sql_issue)?;
    let mut catalog = Catalog {
        has_server_groups: true,
        ..Catalog::default()
    };
    append(&mut catalog, rows, false);
    let server = sqlx::query_as::<_, MetadataRow>(
        "SELECT ''::text, kind, object_name FROM (
             SELECT 'role' AS kind, rolname::text AS object_name FROM pg_catalog.pg_roles
             UNION ALL
             SELECT 'tablespace', spcname::text FROM pg_catalog.pg_tablespace
         ) metadata ORDER BY kind, object_name LIMIT 1001",
    )
    .fetch_all(&mut connection)
    .await;
    match server {
        Ok(rows) => append(&mut catalog, rows, true),
        Err(_) => catalog.server_limited = true,
    }
    Ok(catalog)
}

pub(super) async fn connect_mysql(
    draft: &ProfileDraft,
    credentials: &Credentials,
) -> Result<MySqlConnection, Issue> {
    let mut options = MySqlConnectOptions::new()
        .host(draft.value(Field::Host))
        .port(port(draft)?)
        .username(user(credentials)?)
        .password(&credentials.password)
        .database(database(draft)?)
        .ssl_mode(MySqlSslMode::VerifyIdentity)
        .disable_statement_logging();
    if let Some(ca) = ca_path(draft).await? {
        options = options.ssl_ca(ca);
    }
    options.connect().await.map_err(sql_issue)
}

pub(super) async fn mysql(
    draft: &ProfileDraft,
    credentials: &Credentials,
) -> Result<Catalog, Issue> {
    let name = database(draft)?;
    let mut connection = connect_mysql(draft, credentials).await?;
    let rows = sqlx::query_as::<_, MetadataRow>(
        "SELECT namespace, kind, object_name FROM (
             SELECT TABLE_SCHEMA AS namespace,
                    IF(TABLE_TYPE = 'VIEW', 'view', 'table') AS kind, TABLE_NAME AS object_name
             FROM information_schema.TABLES
             WHERE TABLE_SCHEMA = ? AND TABLE_TYPE IN ('BASE TABLE','VIEW','SYSTEM VIEW')
             UNION ALL SELECT ROUTINE_SCHEMA, 'routine', ROUTINE_NAME
             FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = ?
             UNION ALL SELECT TRIGGER_SCHEMA, 'trigger', TRIGGER_NAME
             FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = ?
             UNION ALL SELECT EVENT_SCHEMA, 'event', EVENT_NAME
             FROM information_schema.EVENTS WHERE EVENT_SCHEMA = ?
         ) metadata ORDER BY kind, object_name LIMIT 1001",
    )
    .bind(name)
    .bind(name)
    .bind(name)
    .bind(name)
    .fetch_all(&mut connection)
    .await
    .map_err(sql_issue)?;
    let mut catalog = Catalog {
        has_server_groups: true,
        ..Catalog::default()
    };
    append(&mut catalog, rows, false);
    let server = sqlx::query_as::<_, MetadataRow>(
        "SELECT '', 'login', CONCAT(User, '@', Host) FROM mysql.user ORDER BY User, Host LIMIT 1001"
    ).fetch_all(&mut connection).await;
    match server {
        Ok(rows) => append(&mut catalog, rows, true),
        Err(_) => catalog.server_limited = true,
    }
    Ok(catalog)
}

pub(super) async fn connect_sql_server(
    draft: &ProfileDraft,
    credentials: &Credentials,
) -> Result<Client<Compat<TcpStream>>, Issue> {
    crate::desktop::initialize_tls_provider();
    let host = draft.value(Field::Host);
    let mut config = Config::new();
    config.host(host);
    config.port(port(draft)?);
    config.database(database(draft)?);
    config.authentication(AuthMethod::sql_server(
        user(credentials)?,
        credentials.password.as_str(),
    ));
    config.encryption(EncryptionLevel::Required);
    if let Some(ca) = ca_path(draft).await? {
        config.trust_cert_ca(ca.to_string_lossy());
    }
    let socket = TcpStream::connect((host, port(draft)?))
        .await
        .map_err(|error| Issue::network(error.kind()))?;
    Client::connect(config, socket.compat_write())
        .await
        .map_err(tds_issue)
}

pub(super) async fn sql_server(
    draft: &ProfileDraft,
    credentials: &Credentials,
) -> Result<Catalog, Issue> {
    let mut connection = connect_sql_server(draft, credentials).await?;
    let rows = connection.simple_query(
        "SELECT TOP (1001) namespace, kind, object_name FROM (
             SELECT s.name AS namespace,
                    CASE o.type WHEN 'V' THEN 'view' WHEN 'SO' THEN 'sequence'
                         WHEN 'U' THEN 'table' WHEN 'ET' THEN 'table'
                         ELSE 'routine' END AS kind,
                    o.name AS object_name
             FROM sys.objects o JOIN sys.schemas s ON o.schema_id = s.schema_id
             WHERE o.is_ms_shipped = 0 AND o.type IN ('U','ET','V','SO','P','PC','FN','IF','TF','FS','FT')
             UNION ALL SELECT '', 'filegroup', name FROM sys.filegroups
             UNION ALL SELECT '', 'assembly', name FROM sys.assemblies WHERE is_user_defined = 1
             UNION ALL SELECT '', 'database principal', name FROM sys.database_principals
         ) metadata ORDER BY namespace, kind, object_name"
    ).await.map_err(tds_issue)?.into_first_result().await.map_err(tds_issue)?;
    let mut catalog = Catalog {
        has_server_groups: true,
        ..Catalog::default()
    };
    append(
        &mut catalog,
        rows.iter().filter_map(tds_row).collect(),
        false,
    );
    let server = async {
        connection.simple_query(
            "SELECT TOP (1001) '', kind, object_name FROM (
                 SELECT CASE WHEN type = 'R' THEN 'role' ELSE 'login' END AS kind, name AS object_name
                 FROM sys.server_principals WHERE type IN ('S','U','G','E','X','R')
                 UNION ALL SELECT 'linked server', name FROM sys.servers WHERE is_linked = 1
             ) metadata ORDER BY kind, object_name"
        ).await?.into_first_result().await
    }.await;
    match server {
        Ok(rows) => append(
            &mut catalog,
            rows.iter().filter_map(tds_row).collect(),
            true,
        ),
        Err(_) => catalog.server_limited = true,
    }
    Ok(catalog)
}

fn tds_row(row: &tiberius::Row) -> Option<MetadataRow> {
    Some((
        row.try_get::<&str, _>(0).ok()??.to_owned(),
        row.try_get::<&str, _>(1).ok()??.to_owned(),
        row.try_get::<&str, _>(2).ok()??.to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mysql_login_database_and_permissions_are_distinct() {
        assert_eq!(mysql_issue(1045), Issue::Authentication);
        assert_eq!(mysql_issue(1049), Issue::DatabaseNotFound);
        assert_eq!(mysql_issue(1044), Issue::Permission);
        assert_eq!(mysql_issue(1142), Issue::Permission);
        assert_eq!(mysql_issue(1064), Issue::Unavailable);
    }

    #[test]
    fn connection_diagnostics_never_echo_transport_details() {
        let synthetic_private_text = "fixture password and host";
        let network = sql_issue(sqlx::Error::Io(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            synthetic_private_text,
        )));
        let tls = tds_issue(tiberius::error::Error::Tls(synthetic_private_text.into()));
        assert_eq!(network, Issue::Network);
        assert_eq!(tls, Issue::Tls);
        assert!(!network.message().contains(synthetic_private_text));
        assert!(!tls.message().contains(synthetic_private_text));
    }
}
