pub(super) mod completion;
mod create_adapters;
pub(super) mod create_plan;
mod document;
pub(super) mod location;
mod mongo_browse;
pub(super) mod mutation;
#[cfg(test)]
mod nosql_security_fixture;
mod probe;
pub(super) mod read;
mod redis_browse;
mod relational;
pub(super) mod reviewed;
pub(super) mod server_select;
#[cfg(test)]
mod sql_security_fixture;
#[cfg(test)]
mod sql_server_fixture;
pub(super) mod sqlite_read;

use super::profile::{Engine, Field, ProfileDraft};
pub(super) use probe::Probe;

use std::{
    io::ErrorKind,
    path::Path,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{runtime::Runtime, sync::Semaphore, task::JoinHandle};
use zeroize::Zeroizing;

const MAX_OBJECTS: usize = 1000;
const MAX_NAME_BYTES: usize = 1024;
const MAX_CA_BYTES: u64 = 1024 * 1024;
const MAX_TIME: Duration = Duration::from_secs(15);
static RUNTIME: OnceLock<Result<Runtime, std::io::Error>> = OnceLock::new();
static JOBS: Semaphore = Semaphore::const_new(4);
static CREATIONS: Semaphore = Semaphore::const_new(1);

pub(super) struct Credentials {
    user: String,
    password: Zeroizing<String>,
}

impl Credentials {
    pub(super) fn new(user: String, password: String) -> Self {
        Self {
            user,
            password: Zeroizing::new(password),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Issue {
    InvalidFile,
    UnverifiedFile,
    FileChanged,
    FileBusy,
    InvalidCa,
    MissingDatabase,
    DatabaseNotFound,
    DatabaseAccess,
    MissingUser,
    MissingPassword,
    UnsupportedTransport,
    ConflictingDriverSettings,
    Authentication,
    Permission,
    Network,
    ConnectionRefused,
    Dns,
    Tls,
    Unavailable,
    Timeout,
    Busy,
    Canceled,
}

impl Issue {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::InvalidFile => "Choose an existing SQLite database file.",
            Self::UnverifiedFile => "DataStudio could not verify this SQLite file’s identity.",
            Self::FileChanged => "The SQLite file was replaced. Reconnect to open it.",
            Self::FileBusy => {
                "The SQLite file is busy. Wait for the other operation, then try again."
            }
            Self::InvalidCa => "Choose a readable public CA certificate (PEM or DER).",
            Self::MissingDatabase => "Enter the database name.",
            Self::DatabaseNotFound => "The database was not found. Check its name.",
            Self::DatabaseAccess => {
                "The database could not be opened. Check its name and your access."
            }
            Self::MissingUser => "Enter a database user.",
            Self::MissingPassword => "Enter the password for the production database user.",
            Self::UnsupportedTransport => "A live connection needs a direct address.",
            Self::ConflictingDriverSettings => {
                "Restart DataStudio without PostgreSQL connection overrides in its environment."
            }
            Self::Authentication => "The server rejected the login. Check the user and password.",
            Self::Permission => {
                "The account lacks permission to open the database or read its metadata."
            }
            Self::ConnectionRefused => "The destination refused the TCP connection.",
            Self::Dns => "The server name could not be resolved.",
            Self::Network => "Could not reach the server. Check the host, port, and network.",
            Self::Tls => "Could not verify the TLS connection. Check the hostname and trusted CA.",
            Self::Unavailable => {
                "Could not connect to the database. Check the address and TLS settings."
            }
            Self::Timeout => "The database did not respond in time.",
            Self::Busy => "Wait for another database task to finish, then try again.",
            Self::Canceled => "Database task canceled.",
        }
    }

    fn network(kind: ErrorKind) -> Self {
        match kind {
            ErrorKind::TimedOut => Self::Timeout,
            ErrorKind::ConnectionRefused => Self::ConnectionRefused,
            _ => Self::Network,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    Table,
    View,
    MaterializedView,
    Collection,
    Key,
    Collation,
    Module,
    Routine,
    Sequence,
    Index,
    Trigger,
    Event,
    Type,
    Extension,
    Assembly,
    Filegroup,
    DatabasePrincipal,
    Role,
    Tablespace,
    LinkedServer,
    Login,
    Sessions,
}

impl Kind {
    pub(super) fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Table => ("Table", "Tables"),
            Self::View => ("View", "Views"),
            Self::MaterializedView => ("Materialized View", "Materialized Views"),
            Self::Collection => ("Collection", "Collections"),
            Self::Key => ("Key", "Keys"),
            Self::Collation => ("Collation", "Collations"),
            Self::Module => ("Module", "Modules"),
            Self::Routine => ("Routine", "Routines"),
            Self::Sequence => ("Sequence", "Sequences"),
            Self::Index => ("Index", "Indexes"),
            Self::Trigger => ("Trigger", "Triggers"),
            Self::Event => ("Event", "Events"),
            Self::Type => ("Type", "Types"),
            Self::Extension => ("Extension", "Extensions"),
            Self::Assembly => ("Assembly", "Assemblies"),
            Self::Filegroup => ("Filegroup", "Filegroups"),
            Self::DatabasePrincipal => ("Database Principal", "Database Principals"),
            Self::Role => ("Role", "Roles"),
            Self::Tablespace => ("Tablespace", "Tablespaces"),
            Self::Login => ("Login", "Logins"),
            Self::Sessions => ("Virtual View", "Virtual Views"),
            Self::LinkedServer => ("Linked Server", "Linked Servers"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Object {
    pub(super) namespace: String,
    pub(super) kind: Kind,
    pub(super) name: String,
}

#[derive(Default)]
pub(super) struct Catalog {
    pub(super) databases: Vec<String>,
    pub(super) schemas: Vec<String>,
    // These SQL Server schemas are visible in Explorer only. Keep them
    // outside the allow-list used by the editor and creation plans.
    pub(super) display_only_schemas: Vec<String>,
    pub(super) collations: Vec<String>,
    pub(super) user_sessions: Option<i32>,
    pub(super) attached: Vec<(String, Catalog)>,
    pub(super) database: Vec<Object>,
    pub(super) server: Vec<Object>,
    pub(super) has_server_groups: bool,
    pub(super) server_limited: bool,
    pub(super) limited: bool,
    pub(super) sqlite_identity: Option<sqlite_read::FileIdentity>,
}

impl Catalog {
    fn push(&mut self, server: bool, namespace: String, kind: Kind, name: String) {
        let target = if server {
            &mut self.server
        } else {
            &mut self.database
        };
        if target.len() == MAX_OBJECTS
            || name.len() > MAX_NAME_BYTES
            || namespace.len() > MAX_NAME_BYTES
            || name.is_empty()
        {
            self.limited = true;
            return;
        }
        target.push(Object {
            namespace,
            kind,
            name,
        });
    }

    fn finalize(&mut self) {
        self.schemas.extend(
            self.database
                .iter()
                .filter(|o| !o.namespace.is_empty())
                .map(|o| o.namespace.clone()),
        );
        self.display_only_schemas.sort();
        self.display_only_schemas.dedup();
        self.schemas
            .retain(|s| self.display_only_schemas.binary_search(s).is_err());
        self.schemas.sort();
        self.schemas.dedup();
        self.databases.sort();
        self.databases.dedup();
        self.database.sort_unstable();
        self.database.dedup();
        self.server.sort_unstable();
        self.server.dedup();
    }
}

pub(super) fn unsafe_control(character: char) -> bool {
    character.is_control()
        || matches!(character, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub(super) fn display_identifier(value: String) -> String {
    if !value.chars().any(unsafe_control) {
        return value;
    }
    let mut display = String::with_capacity(value.len());
    for character in value.chars() {
        if unsafe_control(character) {
            display.extend(character.escape_default());
        } else {
            display.push(character);
        }
    }
    display
}

pub(super) struct Job(JoinHandle<Result<Catalog, Issue>>);

impl Drop for Job {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Job {
    pub(super) fn start(draft: ProfileDraft, credentials: Arc<Credentials>) -> Result<Self, Issue> {
        Self::start_visible(draft, credentials, Vec::new())
    }

    pub(super) fn start_visible(
        draft: ProfileDraft,
        credentials: Arc<Credentials>,
        others: Vec<String>,
    ) -> Result<Self, Issue> {
        if others.len() >= location::MAX_VISIBLE {
            return Err(Issue::Busy);
        }
        let runtime = runtime().ok_or(Issue::Unavailable)?;
        let permit = JOBS.try_acquire().map_err(|_| Issue::Busy)?;
        Ok(Self(runtime.spawn(async move {
            let _permit = permit;
            tokio::time::timeout(MAX_TIME, async {
                let mut catalog = discover(&draft, &credentials).await?;
                for name in others {
                    if !catalog.databases.contains(&name)
                        || name == draft.value(Field::Database)
                        || catalog.attached.iter().any(|(db, _)| *db == name)
                    {
                        catalog.limited = true;
                        continue;
                    }
                    let mut other = draft.clone();
                    other.set(Field::Database, name.clone());
                    match discover_scope(&other, &credentials, false).await {
                        Ok(child) => catalog.attached.push((name, child)),
                        Err(_) => catalog.limited = true,
                    }
                }
                Ok(catalog)
            })
            .await
            .map_err(|_| Issue::Timeout)?
        })))
    }

    pub(super) async fn finish(mut self) -> Result<Catalog, Issue> {
        (&mut self.0).await.map_err(|_| Issue::Canceled)?
    }
}

pub(super) fn runtime() -> Option<&'static Runtime> {
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
        })
        .as_ref()
        .ok()
}

pub(super) use create_adapters::WriteIssue;

/// An approved CREATE consumes its plan exactly once. The worker keeps track
/// of the outcome even if the UI task holding this handle is closed.
pub(super) struct CreateJob(JoinHandle<Result<Object, WriteIssue>>);

impl CreateJob {
    pub(super) fn start(
        draft: ProfileDraft,
        credentials: Arc<Credentials>,
        plan: create_plan::CreatePlan,
        sqlite_identity: Option<sqlite_read::FileIdentity>,
    ) -> Result<Self, WriteIssue> {
        if !draft.allows_live_creation() || plan.engine() != draft.engine {
            return Err(WriteIssue::Denied);
        }
        if draft.engine == Engine::Sqlite && sqlite_identity.is_none() {
            return Err(WriteIssue::ChangedFile);
        }
        let runtime = runtime().ok_or(WriteIssue::Unavailable)?;
        let writer = CREATIONS.try_acquire().map_err(|_| WriteIssue::Busy)?;
        let permit = JOBS.try_acquire().map_err(|_| WriteIssue::Busy)?;
        Ok(Self(runtime.spawn(async move {
            let _permits = (permit, writer);
            tokio::time::timeout(
                MAX_TIME,
                create_adapters::apply(&draft, &credentials, &plan, sqlite_identity),
            )
            .await
            .map_err(|_| WriteIssue::Unknown)?
        })))
    }

    pub(super) async fn finish(self) -> Result<Object, WriteIssue> {
        self.0.await.map_err(|_| WriteIssue::Unknown)?
    }
}

async fn discover(draft: &ProfileDraft, credentials: &Credentials) -> Result<Catalog, Issue> {
    discover_scope(draft, credentials, true).await
}

async fn discover_scope(
    draft: &ProfileDraft,
    credentials: &Credentials,
    primary: bool,
) -> Result<Catalog, Issue> {
    check_direct_target(draft)?;

    let mut catalog = match draft.engine {
        Engine::Sqlite => relational::sqlite(draft).await,
        Engine::Postgres => relational::postgres(draft, credentials).await,
        Engine::Mysql => relational::mysql(draft, credentials).await,
        Engine::SqlServer => relational::sql_server(draft, credentials, primary).await,
        Engine::Mongo => document::mongo(draft, credentials).await,
        Engine::Redis => document::redis(draft, credentials).await,
    }?;
    if location::network_sql(draft.engine) {
        catalog.databases.retain(|n| location::safe_database(n));
        catalog.databases.push(database(draft)?.to_owned());
        catalog
            .schemas
            .retain(|n| !n.is_empty() && !n.chars().any(unsafe_control));
    }
    catalog.finalize();
    Ok(catalog)
}

fn check_direct_target(draft: &ProfileDraft) -> Result<(), Issue> {
    if !draft.live || draft.ssh || draft.url_mode {
        return Err(Issue::UnsupportedTransport);
    }
    Ok(())
}

fn database(draft: &ProfileDraft) -> Result<&str, Issue> {
    let name = draft.value(Field::Database);
    if name.is_empty() {
        Err(Issue::MissingDatabase)
    } else {
        Ok(name)
    }
}

fn user(credentials: &Credentials) -> Result<&str, Issue> {
    let user = credentials.user.trim();
    if user.is_empty() {
        Err(Issue::MissingUser)
    } else {
        Ok(user)
    }
}

fn port(draft: &ProfileDraft) -> Result<u16, Issue> {
    draft
        .value(Field::Port)
        .parse()
        .map_err(|_| Issue::Unavailable)
}

async fn ca_path(draft: &ProfileDraft) -> Result<Option<&Path>, Issue> {
    let Some(path) = draft.sample_ca_path().map(Path::new) else {
        return Ok(None);
    };
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|_| Issue::InvalidCa)?;
    if !metadata.is_file() || !(1..=MAX_CA_BYTES).contains(&metadata.len()) {
        return Err(Issue::InvalidCa);
    }
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_only_names_stay_out_of_target_schemas_after_finalization() {
        let mut catalog = Catalog {
            display_only_schemas: vec!["sys".into()],
            ..Catalog::default()
        };
        catalog.push(false, "sys".into(), Kind::Routine, "routine".into());
        catalog.push(false, "dbo".into(), Kind::Table, "orders".into());
        catalog.finalize();
        assert_eq!(catalog.schemas, ["dbo"]);
        assert_eq!(catalog.display_only_schemas, ["sys"]);
    }

    #[test]
    fn catalog_bounds_saved_metadata_and_keeps_duplicate_names_in_different_schemas() {
        let mut catalog = Catalog::default();
        catalog.push(false, "app".into(), Kind::Table, "customers".into());
        catalog.push(false, "reports".into(), Kind::View, "customers".into());
        catalog.push(false, "app".into(), Kind::Table, "customers".into());
        catalog.push(
            true,
            String::new(),
            Kind::Role,
            "x".repeat(MAX_NAME_BYTES + 1),
        );
        catalog.finalize();
        assert_eq!(catalog.database.len(), 2);
        assert!(catalog.server.is_empty());
        assert!(catalog.limited);
    }

    #[test]
    fn live_connections_never_accept_demo_transport_settings() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut draft = ProfileDraft::default();
        draft.live = true;
        draft.ssh = true;
        let result = runtime.block_on(discover(
            &draft,
            &Credentials::new(String::new(), String::new()),
        ));
        assert_eq!(result.err(), Some(Issue::UnsupportedTransport));
    }

    /// Run against an explicitly provisioned, disposable loopback listener.
    /// The password is read from a private file and is never printed.
    #[test]
    #[ignore = "requires the disposable TLS fixture and its private control files"]
    fn live_mysql_discovers_real_tables_views_and_preserves_permission_limits() {
        let root = std::env::var_os("DATASTUDIO_MYSQL_FIXTURE")
            .map(std::path::PathBuf::from)
            .expect("disposable fixture directory");
        let password =
            std::fs::read_to_string(root.join("fixture-password")).expect("fixture password");
        let mut draft = ProfileDraft::default();
        draft.select_engine(Engine::Mysql);
        draft.live = true;
        draft.set(Field::Host, "127.0.0.1".into());
        draft.set(Field::Port, "33761".into());
        draft.set(Field::Database, "datastudio_live_fixture".into());
        let runtime = test_runtime();

        let auth = || Credentials::new("datastudio_catalog_fixture".into(), password.trim().into());
        assert!(
            runtime.block_on(discover(&draft, &auth())).is_err(),
            "verify the TLS peer"
        );
        draft
            .set_sample_ca(Some(root.join("ca.pem").to_str().unwrap()))
            .unwrap();
        let catalog = runtime
            .block_on(discover(&draft, &auth()))
            .expect("verified fixture catalog");
        assert!(
            catalog
                .database
                .iter()
                .any(|row| row.kind == Kind::Table && row.name == "fixture_orders")
        );
        assert!(
            catalog
                .database
                .iter()
                .any(|row| row.kind == Kind::View && row.name == "fixture_summary")
        );
        assert!(catalog.server_limited);
        assert!(catalog.server.is_empty());
        let wrong = Credentials::new(
            "datastudio_catalog_fixture".into(),
            "bad-fixture-password".into(),
        );
        assert_eq!(
            runtime.block_on(discover(&draft, &wrong)).err(),
            Some(Issue::Authentication)
        );
    }

    #[test]
    fn live_sqlite_reads_an_existing_catalog_and_never_creates_a_missing_file() {
        use sqlx::ConnectOptions;
        struct TempDir(std::path::PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = TempDir(std::env::temp_dir().join(format!(
            "datastudio-live-test-{}-{stamp}",
            std::process::id()
        )));
        std::fs::create_dir(&root.0).unwrap();
        let file = root.0.join("catalog fixture.sqlite");
        let mut draft = ProfileDraft::default();
        draft.select_engine(Engine::Sqlite);
        draft.live = true;
        draft.set(Field::File, file.to_str().unwrap().into());
        let runtime = test_runtime();
        let auth = Credentials::new(String::new(), String::new());
        assert_eq!(
            runtime.block_on(discover(&draft, &auth)).err(),
            Some(Issue::InvalidFile)
        );
        assert!(!file.exists());
        runtime.block_on(async {
            let mut connection = sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&file)
                .create_if_missing(true)
                .connect()
                .await
                .unwrap();
            sqlx::raw_sql("CREATE TABLE fixture_orders (id INTEGER PRIMARY KEY); CREATE VIEW fixture_summary AS SELECT id FROM fixture_orders;")
                .execute(&mut connection).await.unwrap();
        });
        let before = std::fs::read(&file).unwrap();
        let probe = |draft| {
            runtime.block_on(
                Probe::start(draft, Credentials::new(String::new(), String::new()))
                    .unwrap()
                    .finish(),
            )
        };
        if cfg!(not(any(unix, windows))) {
            assert_eq!(probe(draft.clone()), Err(Issue::UnverifiedFile));
            assert_eq!(
                runtime.block_on(discover(&draft, &auth)).err(),
                Some(Issue::UnverifiedFile),
            );
            assert_eq!(std::fs::read(&file).unwrap(), before);
            return;
        }
        assert_eq!(probe(draft.clone()), Ok(()));
        let mut invalid = draft.clone();
        let missing = root.0.join("missing.sqlite");
        invalid.set(Field::File, missing.to_str().unwrap().into());
        assert_eq!(probe(invalid.clone()), Err(Issue::InvalidFile));
        assert!(!missing.exists());
        let text = root.0.join("not sqlite.txt");
        std::fs::write(&text, "This file is not a database").unwrap();
        invalid.set(Field::File, text.to_str().unwrap().into());
        assert_eq!(probe(invalid), Err(Issue::InvalidFile));
        assert_eq!(std::fs::read(&file).unwrap(), before);
        let catalog = runtime
            .block_on(discover(&draft, &auth))
            .expect("real SQLite catalog");
        assert_eq!(
            catalog.database,
            [
                Object {
                    namespace: "main".into(),
                    kind: Kind::Table,
                    name: "fixture_orders".into()
                },
                Object {
                    namespace: "main".into(),
                    kind: Kind::View,
                    name: "fixture_summary".into()
                },
            ]
        );
        assert!(catalog.has_server_groups && !catalog.server_limited);
        assert!(catalog.server.iter().any(|item| item.kind == Kind::Module));
        for (kind, name) in [(Kind::Collation, "BINARY"), (Kind::Routine, "count")] {
            let matches = catalog
                .server
                .iter()
                .filter(|item| item.namespace.is_empty() && item.kind == kind && item.name == name)
                .count();
            assert_eq!(matches, 1, "{kind:?} {name}");
        }
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }

    #[test]
    #[ignore = "requires the disposable Kiri PostgreSQL TLS fixture"]
    fn live_postgres_discovers_same_named_tables_in_two_schemas() {
        let root = std::env::var_os("DATASTUDIO_KIRI_FIXTURE")
            .map(std::path::PathBuf::from)
            .expect("disposable fixture directory");
        let secret = Zeroizing::new(
            std::fs::read_to_string(root.join("pg-password")).expect("fixture authentication"),
        );
        let mut draft = loopback(Engine::Postgres, "34761", "datastudio_live_fixture", &root);
        let auth = || Credentials::new("postgres".into(), secret.trim().into());
        let runtime = test_runtime();
        let catalog = runtime
            .block_on(discover(&draft, &auth()))
            .expect("Kiri PostgreSQL catalog");
        for namespace in ["app", "reporting"] {
            assert!(catalog.database.iter().any(|row| row.kind == Kind::Table
                && row.name == "fixture_orders"
                && row.namespace == namespace));
        }
        assert!(
            catalog
                .database
                .iter()
                .any(|row| row.kind == Kind::View && row.name == "fixture_summary")
        );
        assert!(
            catalog
                .server
                .iter()
                .any(|row| row.kind == Kind::Role && row.name == "postgres")
        );
        draft.set_sample_ca(None).unwrap();
        assert!(
            runtime.block_on(discover(&draft, &auth())).is_err(),
            "verify Kiri PostgreSQL's TLS certificate"
        );
    }

    #[test]
    #[ignore = "requires the disposable Kiri MongoDB TLS fixture"]
    fn live_mongo_discovers_collections_and_views() {
        let root = std::env::var_os("DATASTUDIO_KIRI_FIXTURE")
            .map(std::path::PathBuf::from)
            .expect("disposable fixture directory");
        let draft = loopback(Engine::Mongo, "35761", "datastudio_live_fixture", &root);
        let catalog = test_runtime()
            .block_on(discover(
                &draft,
                &Credentials::new(String::new(), String::new()),
            ))
            .expect("Kiri MongoDB catalog");
        assert!(
            catalog
                .database
                .iter()
                .any(|row| row.kind == Kind::Collection && row.name == "fixture_orders")
        );
        assert!(
            catalog
                .database
                .iter()
                .any(|row| row.kind == Kind::View && row.name == "fixture_summary")
        );
        assert!(!catalog.has_server_groups);
    }

    #[test]
    #[ignore = "requires the disposable Kiri Redis TLS fixture"]
    fn live_redis_connects_without_listing_keys() {
        let root = std::env::var_os("DATASTUDIO_KIRI_FIXTURE")
            .map(std::path::PathBuf::from)
            .expect("disposable fixture directory");
        let draft = loopback(Engine::Redis, "36761", "", &root);
        let catalog = test_runtime()
            .block_on(discover(
                &draft,
                &Credentials::new(String::new(), String::new()),
            ))
            .expect("Kiri Redis catalog");
        assert!(catalog.database.is_empty());
        assert!(!catalog.has_server_groups);
    }

    fn loopback(engine: Engine, port: &str, database: &str, root: &Path) -> ProfileDraft {
        let mut draft = ProfileDraft::default();
        draft.select_engine(engine);
        draft.live = true;
        draft.set(Field::Host, "127.0.0.1".into());
        draft.set(Field::Port, port.into());
        draft.set(Field::Database, database.into());
        draft
            .set_sample_ca(Some(root.join("fixture-tls/ca.pem").to_str().unwrap()))
            .unwrap();
        draft
    }

    pub(super) fn test_runtime() -> Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }
}
