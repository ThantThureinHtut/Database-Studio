pub(in crate::desktop) mod details;
mod sample;
pub(in crate::desktop) use sample::Sample;
mod sql_server;
mod sqlx;

use super::{
    Credentials, Issue, JOBS, Object, check_direct_target, mongo_browse, redis_browse, runtime,
    server_select::SelectPlan, sqlite_read,
};
use crate::desktop::profile::{Engine, ProfileDraft};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::task::JoinHandle;

pub use super::mongo_browse::{
    MAX_PAGE as MAX_DOCUMENT_PAGE, PAGE_SIZE as DOCUMENT_PAGE_SIZE, Page as DocumentPage,
};
pub use super::redis_browse::{KeyPage, KeyPreview, KeyTtl};

pub const MAX_ROWS: usize = 256;
pub(super) const MAX_COLUMNS: usize = 64;
pub(super) const MAX_RESULT_BYTES: usize = 2 * 1024 * 1024;
const SERVER_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadIssue {
    WrongTarget,
    InvalidFile,
    ChangedFile,
    Unsupported,
    UnsupportedObject,
    InvalidQuery,
    MissingObject,
    TooLarge,
    Locked,
    Busy,
    Timeout,
    Canceled,
    Unavailable,
    Catalog(Issue),
    InvalidDocumentFilter,
    InvalidKeyPrefix,
    InvalidKeyName,
    KeyListingDisabled,
    KeyUnavailable,
    MissingKey,
    KeyTypeChanged,
    UnsupportedKeyType,
}

impl ReadIssue {
    pub fn message(self) -> &'static str {
        match self {
            Self::WrongTarget => {
                "The SQL names a different schema. Change the query target or check the SQL."
            }
            Self::InvalidFile => "Choose an existing, readable SQLite database file.",
            Self::ChangedFile => "The SQLite file changed. Disconnect and reconnect to read it.",
            Self::Unsupported => "Select one supported read-only SELECT.",
            Self::UnsupportedObject => {
                "Data is available for supported local base tables. Open Structure to inspect this object."
            }
            Self::InvalidQuery => {
                "The database could not read the selection. Check the SQL, table and column names."
            }
            Self::MissingObject => {
                "This table or view changed. Refresh Database Objects and try again."
            }
            Self::TooLarge => "The read exceeded the query, column, or value size limit.",
            Self::Locked => {
                "The data is locked by another operation. Try again after the other operation finishes."
            }
            Self::Busy => "Wait for another database operation to finish, then try again.",
            Self::Timeout => "The read reached its time or work limit.",
            Self::Canceled => "Read canceled.",
            Self::Unavailable => {
                "DataStudio could not read this database. Check the connection and read permissions."
            }
            Self::Catalog(issue) => issue.message(),
            Self::InvalidDocumentFilter => {
                "Use a JSON object with field names and text, numbers, booleans, or null."
            }
            Self::InvalidKeyPrefix => "Enter a text key prefix of up to 1,024 bytes.",
            Self::InvalidKeyName => {
                "Enter an exact text key of 1–1,024 bytes without control characters."
            }
            Self::KeyListingDisabled => "Enter an exact key name to read from production Redis.",
            Self::KeyUnavailable => {
                "Could not read this key. Check its name and your read permissions."
            }
            Self::MissingKey => "This key no longer exists. Search again to refresh the list.",
            Self::KeyTypeChanged => "The key changed type. Refresh the preview and try again.",
            Self::UnsupportedKeyType => "Value preview is unavailable for this key type.",
        }
    }
}

fn check_browser_target(draft: &ProfileDraft, engine: Engine) -> Result<(), ReadIssue> {
    check_direct_target(draft).map_err(ReadIssue::Catalog)?;
    if draft.engine != engine {
        return Err(ReadIssue::UnsupportedObject);
    }
    Ok(())
}

impl ReadJob<DocumentPage> {
    pub fn documents(
        draft: ProfileDraft,
        auth: Arc<Credentials>,
        object: Object,
        expression: &str,
        page: u32,
    ) -> Result<Self, ReadIssue> {
        check_browser_target(&draft, Engine::Mongo)?;
        let filter = mongo_browse::Filter::parse(expression)?;
        Self::server(async move { mongo_browse::page(&draft, &auth, object, filter, page).await })
    }
}

impl ReadJob<KeyPage> {
    pub fn keys(
        draft: ProfileDraft,
        auth: Arc<Credentials>,
        prefix: String,
        cursor: u64,
    ) -> Result<Self, ReadIssue> {
        redis_browse::check_scan_target(&draft)?;
        Self::server(async move { redis_browse::scan(&draft, &auth, prefix, cursor).await })
    }
}

impl ReadJob<KeyPreview> {
    pub fn key(
        draft: ProfileDraft,
        auth: Arc<Credentials>,
        key: String,
    ) -> Result<Self, ReadIssue> {
        check_browser_target(&draft, Engine::Redis)?;
        Self::server(async move { redis_browse::inspect(&draft, &auth, key).await })
    }
}

#[derive(Debug)]
pub struct ReadColumn {
    pub name: String,
    pub data_type: &'static str,
}

#[derive(Debug)]
pub struct ReadResults {
    pub columns: Vec<ReadColumn>,
    pub rows: Vec<Vec<Option<String>>>,
    pub limited: bool,
}

#[derive(Debug)]
pub struct StructureColumn {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub primary_key: i64,
    pub default_value: Option<String>,
}

#[derive(Debug)]
pub struct TableRead {
    pub ddl: Option<String>,
    pub data: Result<ReadResults, ReadIssue>,
    pub columns: Vec<StructureColumn>,
}

pub enum ReadSession {
    Sqlite(sqlite_read::FileIdentity),
    Server(Arc<Credentials>),
}

pub struct ReadJob<T> {
    task: JobKind<T>,
}

enum JobKind<T> {
    Sqlite(sqlite_read::ReadJob<T>),
    Server(ServerJob<T>),
}

struct ServerJob<T>(JoinHandle<Result<T, ReadIssue>>);

impl<T> Drop for ServerJob<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl<T: Send + 'static> ReadJob<T> {
    fn server(
        work: impl Future<Output = Result<T, ReadIssue>> + Send + 'static,
    ) -> Result<Self, ReadIssue> {
        let permit = JOBS.try_acquire().map_err(|_| ReadIssue::Busy)?;
        let runtime = runtime().ok_or(ReadIssue::Unavailable)?;
        let task = runtime.spawn(async move {
            let _permit = permit;
            tokio::time::timeout(SERVER_TIMEOUT, work)
                .await
                .map_err(|_| ReadIssue::Timeout)?
        });
        Ok(Self {
            task: JobKind::Server(ServerJob(task)),
        })
    }

    pub async fn finish(self) -> Result<T, ReadIssue> {
        match self.task {
            JobKind::Sqlite(job) => job.finish().await,
            JobKind::Server(mut task) => (&mut task.0).await.map_err(|_| ReadIssue::Canceled)?,
        }
    }
}

fn pin_schema(schema: &mut Option<String>, selected: Option<&str>) -> Result<(), ReadIssue> {
    if let Some(selected) = selected {
        if schema.as_deref().is_some_and(|s| s != selected) {
            return Err(ReadIssue::WrongTarget);
        }
        *schema = Some(selected.to_owned());
    }
    Ok(())
}

fn server_engine(draft: &ProfileDraft) -> Result<Engine, ReadIssue> {
    if !draft.live || draft.url_mode || draft.ssh {
        return Err(ReadIssue::Unsupported);
    }
    match draft.engine {
        engine @ (Engine::Postgres | Engine::Mysql | Engine::SqlServer) => Ok(engine),
        _ => Err(ReadIssue::Unsupported),
    }
}

/// Recognize SQL Server read syntax that the generic editor grammar can reject.
pub(in crate::desktop) fn is_supported_tsql_read(sql: &str) -> bool {
    SelectPlan::parse(Engine::SqlServer, sql).is_ok()
}

impl ReadJob<ReadResults> {
    /// SQL Preview never submits a mutation. SQLite SELECT uses the existing
    /// authorizer. All network previews and counts require a typed read plan.
    pub(in crate::desktop) fn preview(
        draft: ProfileDraft,
        session: ReadSession,
        sql: &str,
        count: bool,
    ) -> Result<Self, ReadIssue> {
        if draft.engine == Engine::Sqlite && !count && matches!(session, ReadSession::Sqlite(_)) {
            return Self::query(draft, session, sql.to_owned());
        }
        let plan = super::server_select::preview::Plan::parse(draft.engine, sql)?;
        if plan.count != count {
            return Err(ReadIssue::Unsupported);
        }
        Self::planned_preview(draft, session, plan)
    }

    pub(in crate::desktop) fn preview_step(
        draft: ProfileDraft,
        session: ReadSession,
        sql: &str,
        stage: super::server_select::preview::select::Stage,
    ) -> Result<Self, ReadIssue> {
        let plan = super::server_select::preview::Plan::parse(draft.engine, sql)?.at(stage)?;
        Self::planned_preview(draft, session, plan)
    }

    fn planned_preview(
        draft: ProfileDraft,
        session: ReadSession,
        mut plan: super::server_select::preview::Plan,
    ) -> Result<Self, ReadIssue> {
        for source in &mut plan.sources {
            pin_schema(&mut source.schema, draft.query_schema.as_deref())?;
        }
        match session {
            ReadSession::Sqlite(identity) if draft.engine == Engine::Sqlite => Ok(Self {
                task: JobKind::Sqlite(sqlite_read::ReadJob::preview(draft, identity, plan)?),
            }),
            ReadSession::Sqlite(_) => Err(ReadIssue::Unsupported),
            ReadSession::Server(auth) => {
                let engine = server_engine(&draft)?;
                Self::server(async move {
                    match engine {
                        Engine::SqlServer => sql_server::inspect_query(&draft, &auth, plan).await,
                        _ => sqlx::preview(&draft, &auth, plan).await,
                    }
                })
            }
        }
    }

    pub fn query(
        draft: ProfileDraft,
        session: ReadSession,
        sql: String,
    ) -> Result<Self, ReadIssue> {
        match session {
            ReadSession::Sqlite(identity) => Ok(Self {
                task: JobKind::Sqlite(sqlite_read::ReadJob::query(draft, identity, sql)?),
            }),
            ReadSession::Server(auth) => {
                let engine = server_engine(&draft)?;
                let mut plan = SelectPlan::parse(engine, &sql)?;
                pin_schema(&mut plan.schema, draft.query_schema.as_deref())?;
                Self::server(async move {
                    match engine {
                        Engine::SqlServer => sql_server::query(&draft, &auth, plan).await,
                        _ => sqlx::query(&draft, &auth, plan).await,
                    }
                })
            }
        }
    }
}

impl ReadJob<TableRead> {
    pub fn table(
        draft: ProfileDraft,
        session: ReadSession,
        object: Object,
    ) -> Result<Self, ReadIssue> {
        match session {
            ReadSession::Sqlite(identity) if object.namespace == "main" => Ok(Self {
                task: JobKind::Sqlite(sqlite_read::ReadJob::table(
                    draft,
                    identity,
                    object.name,
                    object.kind,
                )?),
            }),
            ReadSession::Sqlite(_) => Err(ReadIssue::UnsupportedObject),
            ReadSession::Server(auth) => {
                let engine = server_engine(&draft)?;
                Self::server(async move {
                    match engine {
                        Engine::SqlServer => sql_server::table(&draft, &auth, object).await,
                        _ => sqlx::table(&draft, &auth, object).await,
                    }
                })
            }
        }
    }
}
