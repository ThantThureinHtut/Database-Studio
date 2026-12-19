//! Server-level creation is separate from the editor grammar and table plans.
//! DDL uses a fresh TLS session, one statement, and no retry on lost replies.
use super::{
    CREATIONS, Credentials, Engine, Field, JOBS, MAX_TIME, ProfileDraft, WriteIssue,
    create_adapters::{
        connection_issue, mysql_rejection, postgres_rejection, tds_batch, tds_rejection,
    },
    create_plan::{check_identifier, quoted_identifier},
    relational, runtime, unsafe_control,
};
use std::sync::Arc;
use tokio::task::JoinHandle;

pub(in crate::desktop) const MAX_VISIBLE: usize = 6;

pub(in crate::desktop) fn network_sql(engine: Engine) -> bool {
    matches!(engine, Engine::Postgres | Engine::Mysql | Engine::SqlServer)
}

pub(super) fn safe_database(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.trim() == name
        && !name.chars().any(unsafe_control)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Scope {
    Database,
    Schema,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Database => "Database",
            Self::Schema => "Schema",
        }
    }
}

pub(in crate::desktop) struct Plan {
    draft: ProfileDraft,
    pub(super) scope: Scope,
    pub(super) name: String,
    sql: String,
}

impl Plan {
    pub fn new(draft: ProfileDraft, scope: Scope, name: String) -> Result<Self, &'static str> {
        let engine = draft.engine;
        if !draft.allows_live_creation()
            || !network_sql(engine)
            || !safe_database(draft.value(Field::Database))
        {
            return Err("Connect in Local / Test with Reviewed CREATE enabled.");
        }
        if !safe_database(&name) || check_identifier(engine, &name).is_err() || name.contains('.') {
            return Err("Use a single valid name without dots or surrounding spaces.");
        }
        let fold = name.to_ascii_lowercase();
        let db = draft.value(Field::Database).to_ascii_lowercase();
        if match engine {
            Engine::Postgres => {
                fold.starts_with("pg_")
                    || matches!(
                        fold.as_str(),
                        "template0" | "template1" | "information_schema"
                    )
                    || matches!(db.as_str(), "template0" | "template1")
            }
            Engine::SqlServer => {
                matches!(
                    fold.as_str(),
                    "sys" | "information_schema" | "master" | "tempdb" | "msdb" | "model"
                ) || (scope == Scope::Schema
                    && matches!(db.as_str(), "master" | "tempdb" | "msdb" | "model"))
            }
            Engine::Mysql => {
                scope == Scope::Schema
                    || matches!(
                        fold.as_str(),
                        "mysql" | "sys" | "information_schema" | "performance_schema"
                    )
                    || name.ends_with(' ')
            }
            _ => true,
        } {
            return Err("Choose a user database or schema. This location is reserved.");
        }
        let sql = format!(
            "CREATE {} {}",
            scope.label().to_ascii_uppercase(),
            quoted_identifier(engine, &name)
        );
        Ok(Self {
            draft,
            scope,
            name,
            sql,
        })
    }
    pub fn sql(&self) -> &str {
        &self.sql
    }
    pub fn database(&self) -> &str {
        self.draft.value(Field::Database)
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn scope(&self) -> Scope {
        self.scope
    }
    pub fn start(self, auth: Arc<Credentials>) -> Result<Job, WriteIssue> {
        if !self.draft.allows_live_creation() {
            return Err(WriteIssue::Denied);
        }
        let runtime = runtime().ok_or(WriteIssue::Unavailable)?;
        let writer = CREATIONS.try_acquire().map_err(|_| WriteIssue::Busy)?;
        let permit = JOBS.try_acquire().map_err(|_| WriteIssue::Busy)?;
        Ok(Job(runtime.spawn(async move {
            let _permits = (writer, permit);
            tokio::time::timeout(MAX_TIME, self.apply(&auth))
                .await
                .map_err(|_| WriteIssue::Unknown)?
        })))
    }

    async fn apply(self, auth: &Credentials) -> Result<(), WriteIssue> {
        let d = &self.draft;
        let database = self.database();
        let created = match d.engine {
            Engine::Postgres => {
                let mut c = relational::connect_postgres(d, auth)
                    .await
                    .map_err(connection_issue)?;
                let actual: String =
                    sqlx::query_scalar("SELECT pg_catalog.current_database()::text")
                        .fetch_one(&mut c)
                        .await
                        .map_err(|_| WriteIssue::Unavailable)?;
                if actual != database {
                    return Err(WriteIssue::Denied);
                }
                sqlx::query("SET lock_timeout = '5s'")
                    .execute(&mut c)
                    .await
                    .map_err(|_| WriteIssue::Unavailable)?;
                sqlx::query(sqlx::AssertSqlSafe(self.sql.clone()))
                    .persistent(false)
                    .execute(&mut c)
                    .await
                    .map_err(|e| postgres_rejection(&e))?;
                let probe = match self.scope {
                    Scope::Database => {
                        "SELECT datname::text FROM pg_catalog.pg_database WHERE datname::text = $1"
                    }
                    Scope::Schema => {
                        "SELECT nspname::text FROM pg_catalog.pg_namespace WHERE nspname::text = $1"
                    }
                };
                sqlx::query_scalar::<_, String>(probe)
                    .bind(&self.name)
                    .fetch_one(&mut c)
                    .await
                    .map_err(|_| WriteIssue::Unknown)?
            }
            Engine::Mysql => {
                let mut c = relational::connect_mysql(d, auth)
                    .await
                    .map_err(connection_issue)?;
                let (actual,auto,mode):(String,i64,i64)=sqlx::query_as(
                    "SELECT DATABASE(), CAST(@@autocommit AS SIGNED), CAST(@@lower_case_table_names AS SIGNED)"
                ).fetch_one(&mut c).await.map_err(|_|WriteIssue::Unavailable)?;
                if actual != database
                    || auto != 1
                    || (mode == 1 && self.name.to_lowercase() != self.name)
                {
                    return Err(WriteIssue::Denied);
                }
                sqlx::query("SET SESSION lock_wait_timeout = 5")
                    .execute(&mut c)
                    .await
                    .map_err(|_| WriteIssue::Unavailable)?;
                sqlx::query(sqlx::AssertSqlSafe(self.sql.clone()))
                    .persistent(false)
                    .execute(&mut c)
                    .await
                    .map_err(|e| mysql_rejection(&e))?;
                sqlx::query_scalar::<_,String>(
                    "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE BINARY SCHEMA_NAME = BINARY ?"
                ).bind(&self.name).fetch_one(&mut c).await.map_err(|_|WriteIssue::Unknown)?
            }
            Engine::SqlServer => {
                let mut c = relational::connect_sql_server(d, auth)
                    .await
                    .map_err(connection_issue)?;
                tds_batch(
                    &mut c,
                    "SET IMPLICIT_TRANSACTIONS OFF; SET LOCK_TIMEOUT 5000;",
                )
                .await
                .map_err(|_| WriteIssue::Unavailable)?;
                // A catalog SELECT can itself enter a system transaction.
                let row = c
                    .query(
                        "DECLARE @depth int = @@TRANCOUNT, @state smallint = XACT_STATE();
                     SELECT DB_NAME() WHERE DB_ID() = DB_ID(@P1) AND @depth = 0 AND @state = 0",
                        &[&database],
                    )
                    .await
                    .map_err(|_| WriteIssue::Unavailable)?
                    .into_row()
                    .await
                    .map_err(|_| WriteIssue::Unavailable)?
                    .ok_or(WriteIssue::Unsupported)?;
                if row.get::<&str, _>(0) != Some(database) {
                    return Err(WriteIssue::Denied);
                }
                tds_batch(&mut c, &self.sql)
                    .await
                    .map_err(|e| tds_rejection(&e))?;
                let probe = match self.scope {
                    Scope::Database => "SELECT name FROM sys.databases WHERE name = @P1",
                    Scope::Schema => "SELECT name FROM sys.schemas WHERE name = @P1",
                };
                c.query(probe, &[&self.name.as_str()])
                    .await
                    .map_err(|_| WriteIssue::Unknown)?
                    .into_row()
                    .await
                    .map_err(|_| WriteIssue::Unknown)?
                    .and_then(|r| r.get::<&str, _>(0).map(str::to_owned))
                    .ok_or(WriteIssue::Unknown)?
            }
            _ => return Err(WriteIssue::Denied),
        };
        if created != self.name {
            return Err(WriteIssue::Unknown);
        }
        Ok(())
    }
}

pub(in crate::desktop) struct Job(JoinHandle<Result<(), WriteIssue>>);
impl Job {
    pub async fn finish(self) -> Result<(), WriteIssue> {
        self.0.await.map_err(|_| WriteIssue::Unknown)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_reviewed_single_location_names() {
        for engine in [Engine::Postgres, Engine::SqlServer, Engine::Mysql] {
            let mut d = ProfileDraft::default();
            d.select_engine(engine);
            d.set(Field::Database, "sales".into());
            d.live = true;
            let plan = |d: &ProfileDraft, s, n: &str| Plan::new(d.clone(), s, n.into());
            assert!(plan(&d, Scope::Database, "test").is_err());
            d.live_create = true;
            d.session.local_read_only = false;
            assert!(plan(&d, Scope::Database, "Store Reports").is_ok());
            assert_eq!(
                plan(&d, Scope::Schema, "reports").is_ok(),
                engine != Engine::Mysql
            );
            for name in [
                "",
                "sales.a",
                "a; DROP TABLE t",
                "\n",
                "\u{202e}reports",
                " reports",
                "information_schema",
            ] {
                assert!(plan(&d, Scope::Database, name).is_err());
            }
            d.session.environment = crate::desktop::profile::Environment::Production;
            assert!(plan(&d, Scope::Database, "test").is_err());
        }
    }
}
