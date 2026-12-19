use super::catalog::CatalogScope;
use super::driver_limits::{self, DriverLimits, LimitError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Postgres,
    Mysql,
    SqlServer,
    Sqlite,
    Mongo,
    Redis,
}

impl Engine {
    pub const ALL: [Self; 6] = [
        Self::Postgres,
        Self::Mysql,
        Self::SqlServer,
        Self::Sqlite,
        Self::Mongo,
        Self::Redis,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Postgres => "PostgreSQL",
            Self::Mysql => "MySQL",
            Self::SqlServer => "Microsoft SQL Server",
            Self::Sqlite => "SQLite",
            Self::Mongo => "MongoDB",
            Self::Redis => "Redis",
        }
    }

    pub fn port(self) -> &'static str {
        match self {
            Self::Postgres => "5432",
            Self::Mysql => "3306",
            Self::SqlServer => "1433",
            Self::Sqlite => "",
            Self::Mongo => "27017",
            Self::Redis => "6379",
        }
    }

    pub fn network_endpoint(self) -> Option<NetworkEndpoint> {
        let (scheme, database_label) = match self {
            Self::Postgres => ("postgresql", Some("Database")),
            Self::Mysql => ("mysql", Some("Database")),
            Self::SqlServer => ("sqlserver", Some("Database")),
            Self::Sqlite => return None,
            Self::Mongo => ("mongodb", Some("Database scope")),
            Self::Redis => ("rediss", None),
        };
        Some(NetworkEndpoint {
            scheme,
            default_port: self.port(),
            database_label,
        })
    }

    pub fn demo_session_capabilities(self) -> SessionCapabilities {
        SessionCapabilities {
            transaction_mode: matches!(
                self,
                Self::Postgres | Self::Mysql | Self::SqlServer | Self::Sqlite
            ),
            keep_alive: self.network_endpoint().is_some(),
        }
    }

    pub fn object(self) -> &'static str {
        if self == Self::Redis {
            "Keyspace"
        } else {
            "customers"
        }
    }

    pub fn editor(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::SqlServer => (
                "query.sql",
                "sql",
                "SELECT TOP (25) id, name, email\nFROM customers;",
            ),
            Self::Mongo => (
                "find.mongo.json",
                "json",
                "{\n  \"collection\": \"customers\",\n  \"projection\": [\"name\", \"active\"],\n  \"limit\": 25\n}",
            ),
            Self::Redis => ("query.redis.txt", "text", "GET demo:greeting"),
            _ => (
                "query.sql",
                "sql",
                "SELECT id, name, email\nFROM customers\nLIMIT 25;",
            ),
        }
    }
}

pub struct SessionCapabilities {
    pub transaction_mode: bool,
    pub keep_alive: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Environment {
    #[default]
    Local,
    Production,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransactionMode {
    #[default]
    AutoCommit,
    Manual,
}

#[derive(Clone, Copy, Default)]
pub struct SessionOptions {
    pub environment: Environment,
    pub local_read_only: bool,
    pub transaction_mode: TransactionMode,
    pub keep_alive: bool,
}

/// An enabled demo interval in whole seconds, validated before profile save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeepAliveInterval(u16);

impl KeepAliveInterval {
    pub const DEFAULT: &'static str = "60";
    pub const RANGE_HINT: &'static str = "15–300 seconds";

    fn parse(value: &str) -> Option<Self> {
        if !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        match value.parse::<u16>() {
            Ok(seconds @ 15..=300) => Some(Self(seconds)),
            _ => None,
        }
    }

    pub fn seconds(self) -> u16 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportError {
    SshHostKey,
    Tcp,
    CertificateTrust,
    Timeout,
}

impl TransportError {
    pub const ALL: [Self; 4] = [
        Self::SshHostKey,
        Self::Tcp,
        Self::CertificateTrust,
        Self::Timeout,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SshHostKey => "SSH host key",
            Self::Tcp => "TCP",
            Self::CertificateTrust => "Certificate trust",
            Self::Timeout => "Timeout",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::SshHostKey => "SSH host key mismatch. Check the gateway’s known host key.",
            Self::Tcp => "TCP connection failed. Check the host and port.",
            Self::CertificateTrust => "Certificate chain is untrusted. Check the selected CA.",
            Self::Timeout => "Connection timed out. Check the route and connection limit.",
        }
    }
}

/// Supported network controls in the offline engine demo.
#[derive(Clone, Copy)]
pub struct NetworkEndpoint {
    scheme: &'static str,
    default_port: &'static str,
    pub database_label: Option<&'static str>,
}

struct NetworkTarget<'a> {
    host: &'a str,
    port: u16,
    database: &'a str,
}

impl NetworkEndpoint {
    fn parse_url(self, url: &str) -> Option<NetworkTarget<'_>> {
        if url.len() > 1024 {
            return None;
        }
        let (scheme, endpoint) = url.split_once("://")?;
        if !scheme.eq_ignore_ascii_case(self.scheme) {
            return None;
        }
        let (authority, database) = endpoint.split_once('/').unwrap_or((endpoint, ""));
        let (host, port) = authority
            .split_once(':')
            .unwrap_or((authority, self.default_port));
        if !valid_host(host) || !self.valid_database(database) {
            return None;
        }
        Some(NetworkTarget {
            host,
            port: parse_port(port)?,
            database,
        })
    }

    fn valid_database(self, name: &str) -> bool {
        if self.database_label.is_some() {
            simple_name(name)
        } else {
            name.is_empty()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Endpoint,
    Session,
    Transport,
    Catalog,
    Limits,
}

impl Section {
    pub const ALL: [Self; 5] = [
        Self::Endpoint,
        Self::Session,
        Self::Transport,
        Self::Catalog,
        Self::Limits,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Endpoint => "Endpoint",
            Self::Session => "Session",
            Self::Transport => "Transport",
            Self::Catalog => "Catalog",
            Self::Limits => "Driver limits",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Host,
    Port,
    Database,
    File,
    Url,
    User,
    Gateway,
    Timeout,
    ResponseTimeout,
    ServerSelectionTimeout,
    BusyTimeout,
    KeepAlive,
}

impl Field {
    pub const ALL: [Self; 13] = [
        Self::Name,
        Self::Host,
        Self::Port,
        Self::Database,
        Self::File,
        Self::Url,
        Self::User,
        Self::Gateway,
        Self::Timeout,
        Self::ResponseTimeout,
        Self::ServerSelectionTimeout,
        Self::BusyTimeout,
        Self::KeepAlive,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Profile name",
            Self::Host => "Host",
            Self::Port => "Port",
            Self::Database => "Database",
            Self::File => "Database file",
            Self::Url => "Sample URL",
            Self::User => "Sample user",
            Self::Gateway => "Gateway hostname",
            Self::Timeout => "Connection timeout",
            Self::ResponseTimeout => "Response timeout",
            Self::ServerSelectionTimeout => "Server selection timeout",
            Self::BusyTimeout => "Busy timeout",
            Self::KeepAlive => "Keep-alive interval",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Issue {
    pub section: Section,
    pub field: Field,
    pub message: &'static str,
}

impl Issue {
    fn new(section: Section, field: Field, message: &'static str) -> Self {
        Self {
            section,
            field,
            message,
        }
    }
}

#[derive(Clone)]
pub struct ProfileDraft {
    pub engine: Engine,
    pub live: bool,
    /// Explicit, process-only permission for reviewing a single CREATE.
    pub live_create: bool,
    pub reviewed_edits: bool,
    pub reviewed_sql: bool,
    pub url_mode: bool,
    pub session: SessionOptions,
    pub ssh: bool,
    sample_ca: Option<String>,
    pub catalog_scope: CatalogScope,
    /// Present only on the per-operation clone used by a pinned SQL tab.
    pub query_schema: Option<String>,
    values: [String; Field::ALL.len()],
}

impl Default for ProfileDraft {
    fn default() -> Self {
        Self {
            engine: Engine::Postgres,
            live: false,
            live_create: false,
            reviewed_edits: false,
            reviewed_sql: false,
            url_mode: false,
            session: SessionOptions::default(),
            ssh: false,
            sample_ca: None,
            catalog_scope: CatalogScope::default(),
            query_schema: None,
            values: [
                "Development",
                "localhost",
                "5432",
                "",
                "fixtures/sample.db",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                KeepAliveInterval::DEFAULT,
            ]
            .map(str::to_owned),
        }
    }
}

impl ProfileDraft {
    pub fn value(&self, field: Field) -> &str {
        &self.values[field as usize]
    }

    pub fn set(&mut self, field: Field, value: String) {
        self.values[field as usize] = value;
    }

    pub fn allows_redis_key_scan(&self) -> bool {
        self.engine == Engine::Redis && self.session.environment == Environment::Local
    }

    pub fn allows_live_creation(&self) -> bool {
        self.live
            && self.live_create
            && self.session.environment == Environment::Local
            && !self.session.local_read_only
            && !self.ssh
            && !self.url_mode
            && self.supports_live_creation()
    }

    pub fn allows_sql_changes(&self) -> bool {
        self.live
            && self.reviewed_sql
            && self.session.environment == Environment::Local
            && !self.session.local_read_only
            && !self.ssh
            && !self.url_mode
            && self.supports_live_creation()
    }

    pub fn supports_live_creation(&self) -> bool {
        match self.engine {
            Engine::Sqlite => cfg!(unix),
            Engine::Postgres | Engine::Mysql | Engine::SqlServer => true,
            Engine::Mongo | Engine::Redis => false,
        }
    }

    pub fn is_read_only(&self) -> bool {
        if self.live {
            return !self.allows_live_creation() && !self.allows_sql_changes();
        }
        self.session.environment == Environment::Production || self.session.local_read_only
    }

    pub fn environment_label(&self) -> &'static str {
        if self.live {
            return if self.allows_sql_changes() {
                "Live · reviewed SQL changes"
            } else if self.allows_live_creation()
                && self.reviewed_edits
                && self.engine == Engine::Sqlite
            {
                "Live · reviewed changes"
            } else if self.allows_live_creation() {
                "Live · reviewed CREATE"
            } else if self.session.environment == Environment::Production {
                "Live · Production · read only"
            } else {
                "Live · read only"
            };
        }
        match self.session.environment {
            Environment::Production => "Production · read only",
            Environment::Local if self.is_read_only() => "Local / Test · read only",
            Environment::Local => "Local / Test",
        }
    }

    pub fn keep_alive_interval(&self) -> Result<Option<KeepAliveInterval>, Issue> {
        if !self.session.keep_alive || !self.engine.demo_session_capabilities().keep_alive {
            return Ok(None);
        }
        KeepAliveInterval::parse(self.value(Field::KeepAlive))
            .map(Some)
            .ok_or_else(|| {
                Issue::new(
                    Section::Session,
                    Field::KeepAlive,
                    "Enter a whole number from 15 to 300 seconds.",
                )
            })
    }

    fn clear_unsupported_session_options(&mut self) {
        let capabilities = self.engine.demo_session_capabilities();
        if !capabilities.transaction_mode {
            self.session.transaction_mode = TransactionMode::default();
        }
        if !capabilities.keep_alive {
            self.session.keep_alive = false;
            self.set(Field::KeepAlive, KeepAliveInterval::DEFAULT.into());
        }
    }

    pub fn database_hostname(&self) -> Option<&str> {
        Some(
            self.network_target(self.engine.network_endpoint()?)
                .ok()?
                .host,
        )
    }

    pub fn has_sample_ca(&self) -> bool {
        self.sample_ca.is_some()
    }

    pub fn sample_ca_path(&self) -> Option<&str> {
        self.sample_ca.as_deref()
    }

    pub fn set_sample_ca(&mut self, path: Option<&str>) -> Result<(), &'static str> {
        let Some(path) = path else {
            self.sample_ca = None;
            return Ok(());
        };
        if self.engine.network_endpoint().is_none() {
            return Err("This profile does not use TLS.");
        }
        let supported = std::path::Path::new(path)
            .extension()
            .and_then(std::ffi::OsStr::to_str)
            .is_some_and(|extension| {
                ["pem", "crt", "cer"]
                    .iter()
                    .any(|allowed| extension.eq_ignore_ascii_case(allowed))
            });
        if !valid_file(path) || !supported {
            return Err("Choose a public CA certificate (.pem, .crt or .cer).");
        }
        self.sample_ca = Some(path.to_owned());
        Ok(())
    }

    pub fn transport_fixture(&self, failure: Option<TransportError>) -> Result<(), TransportError> {
        match failure {
            _ if self.engine.network_endpoint().is_none() => Ok(()),
            Some(TransportError::SshHostKey) if !self.ssh => Ok(()),
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    pub fn matches_workspace_settings(&self, saved: &Self) -> bool {
        self.engine == saved.engine
            && self.live == saved.live
            && self.live_create == saved.live_create
            && self.reviewed_edits == saved.reviewed_edits
            && self.reviewed_sql == saved.reviewed_sql
            && (!self.live || self.session.environment == saved.session.environment)
            && self.url_mode == saved.url_mode
            && self.ssh == saved.ssh
            && self.sample_ca == saved.sample_ca
            && Field::ALL
                .into_iter()
                .filter(|field| *field != Field::KeepAlive)
                .all(|field| self.value(field) == saved.value(field))
    }

    pub fn select_engine(&mut self, engine: Engine) {
        if self.engine == engine {
            return;
        }
        self.engine = engine;
        self.live_create = false;
        self.reviewed_edits = false;
        self.reviewed_sql = false;
        for field in driver_limits::FIELDS {
            if !driver_limits::specs(engine)
                .iter()
                .any(|spec| spec.field == field)
            {
                self.set(field, String::new());
            }
        }
        self.clear_unsupported_session_options();
        self.url_mode = false;
        self.ssh = false;
        self.sample_ca = None;
        self.catalog_scope = CatalogScope::default();
        for field in [Field::Database, Field::Url, Field::User, Field::Gateway] {
            self.set(field, String::new());
        }
        self.set(Field::Port, engine.port().to_owned());
        if engine.network_endpoint().is_none() {
            self.set(Field::Host, String::new());
            self.set(Field::File, "fixtures/sample.db".to_owned());
        } else {
            self.set(Field::File, String::new());
            if self.value(Field::Host).is_empty() {
                self.set(Field::Host, "localhost".to_owned());
            }
        }
    }

    fn network_target(&self, network: NetworkEndpoint) -> Result<NetworkTarget<'_>, Issue> {
        let issue = |field, message| Issue::new(Section::Endpoint, field, message);
        if self.url_mode {
            return network.parse_url(self.value(Field::Url)).ok_or_else(|| issue(
                Field::Url,
                "Use the engine’s sample scheme and one host. Leave out credentials and options.",
            ));
        }

        let host = self.value(Field::Host);
        let database = self.value(Field::Database);
        if !valid_host(host) && !(self.live && host.parse::<std::net::IpAddr>().is_ok()) {
            return Err(issue(Field::Host, "Enter a hostname or IP address."));
        }
        let port = parse_port(self.value(Field::Port))
            .ok_or_else(|| issue(Field::Port, "Enter a port from 1 to 65535."))?;
        if self.live && network.database_label.is_some() {
            if database.trim().is_empty()
                || database.len() > 128
                || database.chars().any(char::is_control)
            {
                return Err(issue(
                    Field::Database,
                    "Enter a database name of 1–128 bytes.",
                ));
            }
        } else if !network.valid_database(database) {
            return Err(issue(
                Field::Database,
                "Use up to 128 letters, digits, hyphens or underscores.",
            ));
        }
        Ok(NetworkTarget {
            host,
            port,
            database,
        })
    }

    pub fn endpoint_preview(&self) -> Option<String> {
        let Some(network) = self.engine.network_endpoint() else {
            let path = self.value(Field::File);
            if !valid_file(path) {
                return None;
            }
            if self.live {
                return std::path::Path::new(path)
                    .is_absolute()
                    .then(|| path.to_owned());
            }
            return Some(std::path::Path::new(path).file_name()?.to_str()?.to_owned());
        };
        let target = self.network_target(network).ok()?;
        let host = target.host.to_ascii_lowercase();
        let port = target.port;
        let address = if host.contains(':') {
            format!("{}://[{host}]:{port}", network.scheme)
        } else {
            format!("{}://{host}:{port}", network.scheme)
        };
        Some(if target.database.is_empty() {
            address
        } else {
            format!("{address}/{}", target.database)
        })
    }

    pub fn validate(&self) -> Result<(), Issue> {
        use Field::*;
        let get = |field| self.value(field);
        let endpoint = |field, message| Issue::new(Section::Endpoint, field, message);
        if get(Name).trim().is_empty()
            || get(Name).chars().count() > 64
            || get(Name).chars().any(char::is_control)
        {
            return Err(endpoint(Name, "Enter a profile name of 1–64 characters."));
        }
        if self.live && (self.ssh || self.url_mode) {
            return Err(endpoint(
                Host,
                "Use direct address fields for live discovery.",
            ));
        }
        if let Some(network) = self.engine.network_endpoint() {
            self.network_target(network)?;
        } else if !valid_file(get(File))
            || (self.live && !std::path::Path::new(get(File)).is_absolute())
        {
            return Err(endpoint(
                File,
                if self.live {
                    "Choose a local database file or enter its full path."
                } else {
                    "Enter or choose a sample database file path."
                },
            ));
        }
        self.keep_alive_interval()?;
        if self.ssh && self.engine != Engine::Sqlite && !valid_host(get(Gateway)) {
            return Err(Issue::new(
                Section::Transport,
                Gateway,
                "Enter a sample gateway hostname.",
            ));
        }
        self.driver_limits()?;
        Ok(())
    }

    fn driver_limits(&self) -> Result<DriverLimits, Issue> {
        let overrides = driver_limits::FIELDS
            .into_iter()
            .map(|field| (field, self.value(field)))
            .filter(|(_, raw)| !raw.is_empty());
        DriverLimits::parse(self.engine, overrides).map_err(|error| {
            let (field, message) = match error {
                LimitError::Invalid(field) => {
                    (field, "Enter a whole number within the valid range.")
                }
                LimitError::Duplicate(field) => (field, "This limit has more than one override."),
                LimitError::Unsupported(_) => (
                    driver_limits::specs(self.engine)[0].field,
                    "This engine has an unsupported limit. Reset the driver limits.",
                ),
            };
            Issue::new(Section::Limits, field, message)
        })
    }

    pub fn normalized(mut self) -> Result<Self, Issue> {
        self.validate()?;
        let limits = self.driver_limits()?;
        for (field, value) in limits.overrides() {
            self.set(field, value.to_string());
        }
        self.clear_unsupported_session_options();
        let interval = self.keep_alive_interval()?.map_or_else(
            || KeepAliveInterval::DEFAULT.into(),
            |interval| interval.seconds().to_string(),
        );
        self.set(Field::KeepAlive, interval);
        if let Some(network) = self.engine.network_endpoint() {
            let target = self.network_target(network)?;
            let host = target.host.to_ascii_lowercase();
            let port = target.port.to_string();
            let database = target.database.to_owned();
            self.set(Field::Host, host);
            self.set(Field::Port, port);
            self.set(Field::Database, database);
            self.set(Field::File, String::new());
        } else {
            self.ssh = false;
            self.sample_ca = None;
            for field in [Field::Host, Field::Port, Field::Database, Field::User] {
                self.set(field, String::new());
            }
        }
        self.url_mode = false;
        self.set(Field::Url, String::new());
        if !self.ssh {
            self.set(Field::Gateway, String::new());
        }
        Ok(self)
    }
}

fn valid_file(path: &str) -> bool {
    !path.trim().is_empty()
        && path.len() <= 1024
        && !path.chars().any(char::is_control)
        && !path.ends_with('/')
        && std::path::Path::new(path).file_name().is_some()
}

fn valid_host(host: &str) -> bool {
    (1..=253).contains(&host.len())
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn parse_port(port: &str) -> Option<u16> {
    if !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    port.parse::<u16>().ok().filter(|port| *port > 0)
}

fn simple_name(name: &str) -> bool {
    name.len() <= 128
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_ca_reference_rejects_unsupported_paths_without_replacing_the_selection() {
        let mut draft = ProfileDraft::default();
        draft
            .set_sample_ca(Some("/fixtures/authority.CRT"))
            .unwrap();
        for path in ["", "/fixtures/private.key", "fixture\n.pem", "fixture.pem/"] {
            assert!(draft.set_sample_ca(Some(path)).is_err());
            assert!(draft.has_sample_ca());
        }
        let saved = draft.clone().normalized().unwrap();
        assert!(saved.has_sample_ca());
        draft.select_engine(Engine::Sqlite);
        assert!(!draft.has_sample_ca());
        assert!(draft.set_sample_ca(Some("authority.pem")).is_err());
        assert!(saved.has_sample_ca());
    }

    #[test]
    fn engine_controls_reset_incompatible_values_and_sample_dialects() {
        let mut draft = ProfileDraft::default();
        for engine in Engine::ALL {
            draft.set(Field::Url, "old://example".to_owned());
            draft.url_mode = true;
            draft.select_engine(if engine == Engine::Postgres {
                Engine::Mysql
            } else {
                Engine::Postgres
            });
            draft.select_engine(engine);
            assert_eq!(draft.value(Field::Port), engine.port());
            assert!(!draft.url_mode);
            assert!(draft.value(Field::Url).is_empty());
            assert_eq!(draft.validate(), Ok(()));
        }
        assert!(Engine::SqlServer.editor().2.contains("TOP"));
        assert_eq!(Engine::Mongo.editor().0, "find.mongo.json");
        assert_eq!(Engine::Redis.editor().2, "GET demo:greeting");
    }

    #[test]
    fn url_validation_rejects_credentials_and_options() {
        let mut draft = ProfileDraft {
            url_mode: true,
            ..ProfileDraft::default()
        };
        for url in [
            "postgresql://user:secret@localhost",
            "postgresql://localhost?sslmode=disable",
            "postgresql://localhost:65536",
            "postgresql://localhost:0",
            "mysql://localhost",
            "postgresql://localhost/data?option=1",
            "postgresql://a..b",
            "postgresql://localhost//data",
        ] {
            draft.set(Field::Url, url.to_owned());
            assert_eq!(draft.validate().unwrap_err().field, Field::Url);
            assert_eq!(draft.endpoint_preview(), None);
        }
        draft.set(Field::Url, "postgresql://localhost:5432/sample".to_owned());
        assert_eq!(draft.validate(), Ok(()));
    }

    #[test]
    fn endpoint_validation_picks_the_first_invalid_field_and_bounds_ports() {
        let mut draft = ProfileDraft::default();
        draft.set(Field::Name, "  ".into());
        draft.set(Field::Host, "bad host".into());
        draft.set(Field::Port, "65536".into());
        assert_eq!(draft.validate().unwrap_err().field, Field::Name);
        draft.set(Field::Name, "Fixture".into());
        assert_eq!(draft.validate().unwrap_err().field, Field::Host);
        draft.set(Field::Host, "localhost".into());
        assert_eq!(draft.validate().unwrap_err().field, Field::Port);
        draft.set(Field::Port, "65535".into());
        assert_eq!(draft.validate(), Ok(()));

        draft.select_engine(Engine::Sqlite);
        for path in ["", ".", "/", "fixture.db/", "fixture\n.db"] {
            draft.set(Field::File, path.into());
            assert_eq!(draft.validate().unwrap_err().field, Field::File);
            assert_eq!(draft.endpoint_preview(), None);
        }
    }

    #[test]
    fn sqlite_live_target_distinguishes_files_with_the_same_name() {
        let mut draft = ProfileDraft::default();
        draft.select_engine(Engine::Sqlite);
        assert_eq!(draft.endpoint_preview().as_deref(), Some("sample.db"));
        draft.live = true;
        assert_eq!(draft.endpoint_preview(), None);
        for directory in ["first", "second"] {
            let path = std::env::temp_dir().join(directory).join("sample.db");
            let path = path.to_str().unwrap();
            draft.set(Field::File, path.to_owned());
            assert_eq!(draft.endpoint_preview().as_deref(), Some(path));
        }
    }

    #[test]
    fn url_capabilities_use_engine_defaults_and_keep_redis_scope_separate() {
        for engine in Engine::ALL {
            let mut draft = ProfileDraft::default();
            draft.select_engine(engine);
            let Some(network) = engine.network_endpoint() else {
                assert_eq!(engine, Engine::Sqlite);
                continue;
            };
            draft.url_mode = true;
            draft.set(Field::Url, format!("{}://LOCALHOST", network.scheme));
            assert_eq!(
                draft.endpoint_preview().unwrap(),
                format!("{}://localhost:{}", network.scheme, engine.port()),
            );
        }

        let mut redis = ProfileDraft::default();
        redis.select_engine(Engine::Redis);
        redis.url_mode = true;
        for url in ["redis://localhost", "rediss://localhost/7"] {
            redis.set(Field::Url, url.into());
            assert_eq!(redis.validate().unwrap_err().field, Field::Url);
        }
    }

    #[test]
    fn sections_report_the_exact_field_and_preserve_draft_isolation() {
        let saved = ProfileDraft::default();
        let mut draft = saved.clone();
        draft.ssh = true;
        assert_eq!(draft.validate().unwrap_err().section, Section::Transport);
        draft.set(Field::Gateway, "gateway.example.test".to_owned());
        draft.set(Field::Timeout, "61".to_owned());
        assert_eq!(draft.validate().unwrap_err().section, Section::Limits);
        assert_eq!(saved.validate(), Ok(()));
        assert!(!saved.ssh);
    }

    #[test]
    fn saved_fields_discard_inactive_address_and_tunnel_drafts() {
        let mut draft = ProfileDraft::default();
        draft.set(Field::Url, "obsolete".to_owned());
        draft.set(Field::Gateway, "obsolete".to_owned());
        assert_eq!(
            draft.endpoint_preview().as_deref(),
            Some("postgresql://localhost:5432")
        );
        let saved = draft.normalized().unwrap();
        assert!(saved.value(Field::Url).is_empty());
        assert!(saved.value(Field::Gateway).is_empty());
    }

    #[test]
    fn keep_alive_is_opt_in_and_validates_whole_seconds() {
        let mut draft = ProfileDraft::default();
        assert_eq!(draft.value(Field::KeepAlive), "60");
        assert_eq!(draft.keep_alive_interval(), Ok(None));

        draft.session.keep_alive = true;
        for input in ["", "14", "301", "65536", "+60", "1.5", " 60"] {
            draft.set(Field::KeepAlive, input.into());
            let issue = draft.validate().unwrap_err();
            assert_eq!(
                (issue.section, issue.field),
                (Section::Session, Field::KeepAlive)
            );
            assert!(draft.clone().normalized().is_err());
        }
        for (input, seconds) in [("15", 15), ("00060", 60), ("300", 300)] {
            draft.set(Field::KeepAlive, input.into());
            assert_eq!(
                draft.keep_alive_interval().unwrap().unwrap().seconds(),
                seconds
            );
            assert_eq!(
                draft.clone().normalized().unwrap().value(Field::KeepAlive),
                seconds.to_string()
            );
        }

        draft.session.keep_alive = false;
        draft.set(Field::KeepAlive, "invalid".into());
        let saved = draft.normalized().unwrap();
        assert_eq!(saved.keep_alive_interval(), Ok(None));
        assert_eq!(saved.value(Field::KeepAlive), "60");
    }

    #[test]
    fn redis_key_listing_is_only_available_for_local_redis_profiles() {
        let mut draft = ProfileDraft::default();
        for engine in Engine::ALL {
            draft.select_engine(engine);
            draft.session.environment = Environment::Local;
            assert_eq!(draft.allows_redis_key_scan(), engine == Engine::Redis);
            draft.session.environment = Environment::Production;
            assert!(!draft.allows_redis_key_scan());
        }
    }

    #[test]
    fn engine_changes_keep_compatible_session_choices_and_clear_unsupported_ones() {
        let mut draft = ProfileDraft::default();
        draft.session.environment = Environment::Production;
        draft.session.transaction_mode = TransactionMode::Manual;
        draft.session.keep_alive = true;
        draft.set(Field::KeepAlive, "90".into());

        draft.select_engine(Engine::Mysql);
        assert_eq!(draft.session.transaction_mode, TransactionMode::Manual);
        assert_eq!(draft.keep_alive_interval(), Ok(Some(KeepAliveInterval(90))));

        draft.select_engine(Engine::Mongo);
        assert_eq!(draft.session.transaction_mode, TransactionMode::AutoCommit);
        assert_eq!(draft.keep_alive_interval(), Ok(Some(KeepAliveInterval(90))));

        draft.select_engine(Engine::Sqlite);
        assert!(!draft.session.keep_alive);
        assert_eq!(draft.keep_alive_interval(), Ok(None));
        assert_eq!(draft.value(Field::KeepAlive), "60");
        assert_eq!(draft.session.environment, Environment::Production);
        assert!(draft.is_read_only());

        // Normalization also handles unsupported choices if a caller constructed them.
        draft.session.keep_alive = true;
        draft.set(Field::KeepAlive, "invalid".into());
        assert!(!draft.normalized().unwrap().session.keep_alive);
    }
}
