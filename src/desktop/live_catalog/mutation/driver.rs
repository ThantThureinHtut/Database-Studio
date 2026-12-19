//! One fresh connection per read or settlement. Never reuse a transaction.
use super::*;
use crate::desktop::live_catalog::{
    create_adapters::{tds_batch, verify_open_sqlite},
    relational,
};
use sqlx::{AssertSqlSafe, Row};
use std::path::Path;
use tokio::net::TcpStream;
use tokio_util::compat::Compat;

pub(super) enum Db {
    Pg(sqlx::PgConnection),
    My(sqlx::MySqlConnection),
    Ms(Box<tiberius::Client<Compat<TcpStream>>>),
    Lite(sqlx::SqliteConnection),
}
pub(super) struct Query {
    pub text: String,
    pub params: Vec<Value>,
}
impl Query {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            params: vec![],
        }
    }
    pub fn bind(&mut self, e: Engine, v: &Value) -> String {
        if *v == Value::Null {
            return "NULL".into();
        }
        self.params.push(v.clone());
        let n = self.params.len();
        let parameter = match e {
            Engine::Postgres => format!("${n}"),
            Engine::SqlServer => format!("@P{n}"),
            _ => "?".into(),
        };
        if let Value::Decimal(d) = v {
            let p = d.bytes().filter(u8::is_ascii_digit).count();
            let scale = d.split_once('.').map_or(0, |(_, s)| s.len());
            format!("CAST({parameter} AS DECIMAL({p},{scale}))")
        } else {
            parameter
        }
    }
    fn tds(&self) -> tiberius::Query<'_> {
        let mut q = tiberius::Query::new(self.text.as_str());
        for v in &self.params {
            match v {
                Value::Int(n) => q.bind(*n),
                Value::Text(t) | Value::Decimal(t) => q.bind(t.as_str()),
                Value::Null => unreachable!(),
            }
        }
        q
    }
}
// Text contains constants, quoted catalog names and positional parameters only.
macro_rules! sql_query {
    ($q:expr) => {{
        let mut query = sqlx::query(AssertSqlSafe($q.text));
        for v in $q.params {
            query = match v {
                Value::Int(n) => query.bind(n),
                Value::Text(t) | Value::Decimal(t) => query.bind(t),
                Value::Null => unreachable!(),
            };
        }
        query
    }};
}
macro_rules! fetch_text {
    ($q:expr,$c:expr) => {{
        let rows = sql_query!($q)
            .fetch_all($c)
            .await
            .map_err(|_| Error::Rejected)?;
        rows.into_iter()
            .map(|r| {
                (0..r.len())
                    .map(|i| {
                        r.try_get::<Option<String>, _>(i)
                            .map_err(|_| Error::Unsupported)
                    })
                    .collect()
            })
            .collect()
    }};
}
pub(super) type Raw = Vec<Vec<Option<String>>>;
impl Db {
    pub async fn start(req: &Request, write: bool) -> Result<Self> {
        let d = &req.draft;
        let mut db = match (&req.session, d.engine) {
            (ReadSession::Server(auth), Engine::Postgres) => Self::Pg(
                relational::connect_postgres(d, auth)
                    .await
                    .map_err(|_| Error::Denied)?,
            ),
            (ReadSession::Server(auth), Engine::Mysql) => Self::My(
                relational::connect_mysql(d, auth)
                    .await
                    .map_err(|_| Error::Denied)?,
            ),
            (ReadSession::Server(auth), Engine::SqlServer) => Self::Ms(Box::new(
                relational::connect_sql_server(d, auth)
                    .await
                    .map_err(|_| Error::Denied)?,
            )),
            (ReadSession::Sqlite(id), Engine::Sqlite) => {
                let path = Path::new(d.value(Field::File));
                id.verify_path(path).await.map_err(|_| Error::Changed)?;
                Self::Lite(
                    relational::open_sqlite_file(path, !write)
                        .await
                        .map_err(|_| Error::Denied)?,
                )
            }
            _ => return Err(Error::Denied),
        };
        db.file(req).await?;
        match db {
            Self::Pg(_) => {
                db.command(if write {
                    "BEGIN ISOLATION LEVEL READ COMMITTED"
                } else {
                    "BEGIN READ ONLY"
                })
                .await?;
                db.command("SET LOCAL search_path TO pg_catalog").await?;
                db.command("SET LOCAL lock_timeout = '4s'").await?;
                db.command("SET LOCAL statement_timeout = '8s'").await?;
            }
            Self::My(_) => {
                db.command("SET SESSION innodb_lock_wait_timeout=4").await?;
                db.command("SET SESSION lock_wait_timeout=4").await?;
                db.command("SET SESSION sql_mode='STRICT_ALL_TABLES,NO_ENGINE_SUBSTITUTION,ERROR_FOR_DIVISION_BY_ZERO'")
                    .await?;
                if write && req.plan.input.as_ref().is_some_and(sourced::Input::outer) {
                    db.command("SET TRANSACTION ISOLATION LEVEL SERIALIZABLE")
                        .await?;
                }
                db.command(if write {
                    "START TRANSACTION READ WRITE"
                } else {
                    "START TRANSACTION READ ONLY"
                })
                .await?;
            }
            Self::Ms(ref mut c) => {
                tds_batch(c,"SET IMPLICIT_TRANSACTIONS OFF; SET LOCK_TIMEOUT 4000; SET XACT_ABORT ON; SET NOCOUNT OFF; SET ANSI_WARNINGS ON; SET ARITHABORT ON; SET CONCAT_NULL_YIELDS_NULL ON; SET TRANSACTION ISOLATION LEVEL SERIALIZABLE; BEGIN TRANSACTION;").await.map_err(|_|Error::Denied)?;
            }
            Self::Lite(_) => {
                db.command(if write { "BEGIN IMMEDIATE" } else { "BEGIN" })
                    .await?
            }
        }
        Ok(db)
    }
    pub async fn file(&mut self, req: &Request) -> Result<()> {
        if let (Self::Lite(c), ReadSession::Sqlite(id)) = (self, &req.session) {
            verify_open_sqlite(c, Path::new(req.draft.value(Field::File)), *id)
                .await
                .map_err(|_| Error::Changed)?;
        }
        Ok(())
    }
    pub async fn rows(&mut self, q: Query) -> Result<Raw> {
        match self {
            Self::Pg(c) => fetch_text!(q, c),
            Self::My(c) => fetch_text!(q, c),
            Self::Lite(c) => fetch_text!(q, c),
            Self::Ms(c) => {
                let rows = q
                    .tds()
                    .query(c)
                    .await
                    .map_err(|_| Error::Rejected)?
                    .into_first_result()
                    .await
                    .map_err(|_| Error::Rejected)?;
                rows.iter()
                    .map(|r| {
                        (0..r.len())
                            .map(|i| {
                                r.try_get::<&str, _>(i)
                                    .map(|s| s.map(str::to_owned))
                                    .map_err(|_| Error::Unsupported)
                            })
                            .collect()
                    })
                    .collect()
            }
        }
    }
    // SELECT can warn and return NULL or a clipped number even under strict mode.
    pub async fn check_calculation(&mut self) -> Result<()> {
        if let Self::My(c) = self {
            let row = sqlx::raw_sql("SELECT CAST(@@warning_count AS CHAR)")
                .fetch_one(c)
                .await
                .map_err(|_| Error::Rejected)?;
            if row.try_get::<String, _>(0).map_err(|_| Error::Rejected)? != "0" {
                return Err(Error::Rejected);
            }
        }
        Ok(())
    }
    pub async fn change(&mut self, q: Query) -> Result<u64> {
        match self {
            Self::Pg(c) => sql_query!(q)
                .execute(c)
                .await
                .map(|r| r.rows_affected())
                .map_err(|_| Error::Rejected),
            Self::My(c) => sql_query!(q)
                .execute(c)
                .await
                .map(|r| r.rows_affected())
                .map_err(|_| Error::Rejected),
            Self::Lite(c) => sql_query!(q)
                .execute(c)
                .await
                .map(|r| r.rows_affected())
                .map_err(|_| Error::Rejected),
            Self::Ms(c) => q
                .tds()
                .execute(c)
                .await
                .map(|r| r.total())
                .map_err(|_| Error::Rejected),
        }
    }
    pub async fn command(&mut self, s: &'static str) -> Result<()> {
        if let Self::My(c) = self {
            // START TRANSACTION uses the text protocol. This path accepts static commands only.
            sqlx::raw_sql(s)
                .execute(c)
                .await
                .map(|_| ())
                .map_err(|_| Error::Rejected)
        } else if let Self::Ms(c) = self {
            let command = match s {
                "ROLLBACK" => "IF @@TRANCOUNT>0 ROLLBACK TRANSACTION;",
                "COMMIT" => {
                    "IF @@TRANCOUNT<>1 OR XACT_STATE()<>1 THROW 50001, 'Invalid transaction', 1; COMMIT TRANSACTION;"
                }
                _ => return Err(Error::Unsupported),
            };
            tds_batch(c, command).await.map_err(|_| Error::Rejected)
        } else {
            self.change(Query::new(s)).await.map(|_| ())
        }
    }
}
