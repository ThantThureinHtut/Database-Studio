use super::{
    Credentials, Engine, Issue, JOBS, ProfileDraft, check_direct_target, document, relational,
    runtime,
};
use sqlx::Connection;
use std::{io, path::Path, time::Duration};
use tokio::task::JoinHandle;

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

pub(in crate::desktop) struct Probe(JoinHandle<Result<(), Issue>>);

impl Drop for Probe {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Probe {
    pub(in crate::desktop) fn start(
        draft: ProfileDraft,
        credentials: Credentials,
    ) -> Result<Self, Issue> {
        check_direct_target(&draft)?;
        let runtime = runtime().ok_or(Issue::Unavailable)?;
        let permit = JOBS.try_acquire().map_err(|_| Issue::Busy)?;
        Ok(Self(runtime.spawn(async move {
            let _permit = permit;
            tokio::time::timeout(PROBE_TIMEOUT, test_connection(&draft, &credentials))
                .await
                .map_err(|_| Issue::Timeout)?
        })))
    }

    pub(in crate::desktop) async fn finish(mut self) -> Result<(), Issue> {
        (&mut self.0).await.map_err(|_| Issue::Canceled)?
    }
}

async fn test_connection(draft: &ProfileDraft, auth: &Credentials) -> Result<(), Issue> {
    match draft.engine {
        Engine::Sqlite => sqlite(draft).await,
        Engine::Postgres => {
            let mut connection = relational::connect_postgres(draft, auth).await?;
            sqlx::query("SELECT 1 FROM pg_catalog.pg_class LIMIT 1")
                .fetch_optional(&mut connection)
                .await
                .map_err(relational::sql_issue)?;
            connection.close().await.map_err(relational::sql_issue)
        }
        Engine::Mysql => {
            let mut connection = relational::connect_mysql(draft, auth).await?;
            sqlx::query(
                "SELECT 1 FROM information_schema.schemata WHERE schema_name = DATABASE() LIMIT 1",
            )
            .fetch_optional(&mut connection)
            .await
            .map_err(relational::sql_issue)?;
            connection.close().await.map_err(relational::sql_issue)
        }
        Engine::SqlServer => {
            let mut connection = relational::connect_sql_server(draft, auth).await?;
            connection
                .simple_query("SELECT TOP (1) 1 FROM sys.objects")
                .await
                .map_err(relational::tds_issue)?
                .into_first_result()
                .await
                .map_err(relational::tds_issue)?;
            Ok(())
        }
        Engine::Mongo => document::probe_mongo(draft, auth).await,
        Engine::Redis => document::probe_redis(draft, auth).await,
    }
}

async fn sqlite(draft: &ProfileDraft) -> Result<(), Issue> {
    use super::{Field, sqlite_read::FileIdentity};

    let path = Path::new(draft.value(Field::File));
    if !path.is_absolute() {
        return Err(Issue::InvalidFile);
    }
    let before = tokio::fs::metadata(path)
        .await
        .map_err(|error| match error.kind() {
            io::ErrorKind::PermissionDenied => Issue::Permission,
            _ => Issue::InvalidFile,
        })?;
    let identity = FileIdentity::from_metadata(&before).ok_or(Issue::UnverifiedFile)?;
    let mut connection = relational::connect_sqlite(draft, true).await?;
    sqlx::query("SELECT 1 FROM main.sqlite_schema LIMIT 1")
        .fetch_optional(&mut connection)
        .await
        .map_err(relational::sqlite_issue)?;
    connection.close().await.map_err(relational::sqlite_issue)?;
    let after = tokio::fs::metadata(path)
        .await
        .map_err(|_| Issue::FileChanged)?;
    if FileIdentity::from_metadata(&after) != Some(identity) {
        return Err(Issue::FileChanged);
    }
    Ok(())
}
