use super::{
    DemoTable, MAX_DEMO_PROFILES, WorkspaceProfile,
    explorer::table_folders::TableFolders,
    query,
    query_files::{SavedTransferHistory, TransferHistory},
    tables::MAX_DEMO_TABLES,
    workspace_controls::Preferences,
};
use crate::desktop::{
    catalog,
    demo::{
        identifier, relational,
        rows::{Rows, history::SavedRows},
        structure::Target,
    },
    profile::{Engine, Environment, Field, ProfileDraft, TransactionMode},
    storage::ConnectionFolder,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const VERSION: u32 = 3;
const INLINE_VERSION: u32 = 2;
const MAX_STATE_BYTES: u64 = 32 * 1024 * 1024;
const SAVED_FIELDS: [Field; 11] = [
    Field::Name,
    Field::Host,
    Field::Port,
    Field::Database,
    Field::File,
    Field::Gateway,
    Field::Timeout,
    Field::ResponseTimeout,
    Field::ServerSelectionTimeout,
    Field::BusyTimeout,
    Field::KeepAlive,
];

pub(super) struct Snapshot {
    version: u32,
    preferences: Preferences,
    profiles: Vec<SavedProfile>,
}

#[derive(Serialize, Deserialize)]
struct WorkspaceIndex {
    version: u32,
    #[serde(default, deserialize_with = "read_preferences")]
    preferences: Preferences,
    profiles: Vec<StoredProfile>,
}

fn read_preferences<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Preferences, D::Error> {
    let value = serde_json::Value::deserialize(input)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum StoredProfile {
    Folder { folder: LocalPath },
    Inline(Box<SavedProfile>),
}

#[derive(Serialize, Deserialize)]
struct SavedProfile {
    #[serde(skip)]
    folder: Option<ConnectionFolder>,
    engine: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    live: bool,
    values: [String; SAVED_FIELDS.len()],
    production: bool,
    read_only: bool,
    manual_commit: bool,
    keep_alive: bool,
    ssh: bool,
    public_ca_path: Option<String>,
    catalog: Vec<(usize, usize)>,
    query_files: Vec<(String, LocalPath)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    named_query_files: Vec<(String, LocalPath)>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "SavedTransferHistory::deserialize_optional"
    )]
    query_transfer_history: Option<SavedTransferHistory>,
    #[serde(
        default,
        skip_serializing_if = "query::QueryHistory::is_empty",
        deserialize_with = "query::QueryHistory::deserialize"
    )]
    query_history: query::QueryHistory,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unlisted_queries: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    deleted_queries: Vec<(String, SavedTrash)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    redo_queries: Vec<(String, SavedTrash)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    demo: Vec<(String, SavedDemo)>,
}

#[derive(Serialize, Deserialize)]
struct SavedDemo {
    default_name: Option<String>,
    default_rows: Option<SavedRows>,
    tables: Vec<(String, SavedRows)>,
    #[serde(default, skip_serializing_if = "TableFolders::is_empty")]
    folders: TableFolders,
}

pub(super) struct RestoredDemo {
    pub engine: Engine,
    pub default_name: Option<String>,
    pub default_rows: Option<Rows>,
    pub tables: Vec<DemoTable>,
    pub folders: TableFolders,
}

#[derive(Serialize, Deserialize)]
struct SavedTrash {
    original: LocalPath,
    trash: LocalPath,
    identity: query::TrashIdentity,
}

impl SavedTrash {
    fn from_query(file: &query::TrashedQuery) -> Self {
        Self {
            original: LocalPath::from_path(&file.original),
            trash: LocalPath::from_path(&file.trash),
            identity: file.identity,
        }
    }

    fn into_query(self) -> Option<query::TrashedQuery> {
        let original = self.original.into_path();
        let trash = self.trash.into_path();
        if !original.is_absolute()
            || !trash.is_absolute()
            || original == trash
            || trash
                .components()
                .any(|part| part == std::path::Component::ParentDir)
            || !original
                .extension()
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case("sql"))
            || !trash.ancestors().skip(1).any(|path| {
                path.file_name()
                    .is_some_and(|name| name == ".Trash" || name == ".Trashes")
            })
        {
            return None;
        }
        Some(query::TrashedQuery {
            original,
            trash,
            identity: self.identity,
        })
    }
}

// Preserve native paths, including filenames that cannot be represented as UTF-8.
#[cfg(unix)]
type PathUnits = Vec<u8>;
#[cfg(windows)]
type PathUnits = Vec<u16>;

#[derive(Serialize, Deserialize)]
pub(super) struct LocalPath(PathUnits);

impl LocalPath {
    #[cfg(unix)]
    pub(super) fn from_path(path: &Path) -> Self {
        use std::os::unix::ffi::OsStrExt;
        Self(path.as_os_str().as_bytes().into())
    }

    #[cfg(unix)]
    pub(super) fn into_path(self) -> PathBuf {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(self.0).into()
    }

    #[cfg(windows)]
    pub(super) fn from_path(path: &Path) -> Self {
        use std::os::windows::ffi::OsStrExt;
        Self(path.as_os_str().encode_wide().collect())
    }

    #[cfg(windows)]
    pub(super) fn into_path(self) -> PathBuf {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&self.0).into()
    }
}

pub(super) struct RestoredProfile {
    pub draft: ProfileDraft,
    pub folder: Option<ConnectionFolder>,
    pub query_files: Vec<(Engine, PathBuf)>,
    pub named_query_files: Vec<(Engine, PathBuf)>,
    pub query_transfer_history: TransferHistory,
    pub query_history: query::QueryHistory,
    pub unlisted_queries: Vec<Engine>,
    pub deleted_queries: Vec<(Engine, query::TrashedQuery)>,
    pub redo_queries: Vec<(Engine, query::TrashedQuery)>,
    pub demo: Vec<RestoredDemo>,
}

pub(super) fn engine_named(name: &str) -> Option<Engine> {
    Engine::ALL.into_iter().find(|engine| engine.name() == name)
}

impl SavedProfile {
    fn capture(
        draft: &ProfileDraft,
        query_files: impl Iterator<Item = (Engine, LocalPath)>,
    ) -> Option<Self> {
        let draft = draft.clone().normalized().ok()?;
        Some(Self {
            folder: None,
            engine: draft.engine.name().to_owned(),
            live: draft.live,
            values: SAVED_FIELDS.map(|field| draft.value(field).to_owned()),
            production: draft.session.environment == Environment::Production,
            read_only: draft.session.local_read_only,
            manual_commit: draft.session.transaction_mode == TransactionMode::Manual,
            keep_alive: draft.session.keep_alive,
            ssh: draft.ssh,
            public_ca_path: draft.sample_ca_path().map(str::to_owned),
            catalog: draft
                .catalog_scope
                .selected(&catalog::fixture(draft.engine))
                .map(|(branch, (leaf, _))| (branch, leaf))
                .collect(),
            query_files: query_files
                .map(|(engine, path)| (engine.name().to_owned(), path))
                .collect(),
            named_query_files: Vec::new(),
            query_transfer_history: None,
            query_history: query::QueryHistory::default(),
            unlisted_queries: Vec::new(),
            deleted_queries: Vec::new(),
            redo_queries: Vec::new(),
            demo: Vec::new(),
        })
    }

    fn restore(self) -> Option<RestoredProfile> {
        let engine = engine_named(&self.engine)?;
        let mut draft = ProfileDraft::default();
        draft.select_engine(engine);
        draft.live = self.live;
        for (field, value) in SAVED_FIELDS.into_iter().zip(self.values) {
            draft.set(field, value);
        }
        if self.production {
            draft.session.environment = Environment::Production;
        }
        if self.manual_commit {
            draft.session.transaction_mode = TransactionMode::Manual;
        }
        draft.session.local_read_only = self.read_only;
        draft.session.keep_alive = self.keep_alive;
        draft.ssh = self.ssh;
        draft.set_sample_ca(self.public_ca_path.as_deref()).ok()?;
        let fixture = catalog::fixture(engine);
        for (branch, group) in fixture.branches.iter().enumerate() {
            draft.catalog_scope.set_group(branch, group, false);
        }
        for (branch, leaf) in self.catalog {
            if let Some(group) = fixture.branches.get(branch) {
                draft.catalog_scope.set_leaf(branch, group, leaf, true);
            }
        }
        let query_files: Vec<_> = self
            .query_files
            .into_iter()
            .filter_map(|(engine, path)| {
                let path = path.into_path();
                if !path.is_absolute() || path.file_name().is_none() {
                    return None;
                }
                Some((engine_named(&engine)?, path))
            })
            .collect();
        let redo_queries = self
            .redo_queries
            .into_iter()
            .filter_map(|(name, trash)| {
                let engine = engine_named(&name)?;
                let restored = trash.into_query()?;
                query_files
                    .iter()
                    .any(|(linked_engine, path)| {
                        *linked_engine == engine && path == &restored.original
                    })
                    .then_some((engine, restored))
            })
            .collect();
        let draft = draft.normalized().ok()?;
        let mut used_engines = Vec::new();
        let demo = self
            .demo
            .into_iter()
            .map(|(name, demo)| {
                let engine = engine_named(&name)
                    .filter(|engine| relational(*engine) && !used_engines.contains(engine))?;
                used_engines.push(engine);
                demo.restore(engine, &draft)
            })
            .collect::<Option<Vec<_>>>()?;
        let query_transfer_history = self
            .query_transfer_history
            .map(|history| history.restore(self.folder.as_ref()))
            .unwrap_or_default();
        Some(RestoredProfile {
            draft,
            query_transfer_history,
            folder: self.folder,
            query_files,
            named_query_files: self
                .named_query_files
                .into_iter()
                .take(super::query_files::MAX_ENTRIES)
                .filter_map(|(engine, path)| {
                    let path = path.into_path();
                    (path.is_absolute() && path.file_name().is_some())
                        .then_some((engine_named(&engine)?, path))
                })
                .collect(),
            query_history: self.query_history,
            unlisted_queries: self
                .unlisted_queries
                .iter()
                .filter_map(|name| engine_named(name))
                .collect(),
            deleted_queries: self
                .deleted_queries
                .into_iter()
                .filter_map(|(name, trash)| Some((engine_named(&name)?, trash.into_query()?)))
                .collect(),
            redo_queries,
            demo,
        })
    }
}

impl SavedDemo {
    fn capture(profile: &WorkspaceProfile, engine: Engine) -> Option<Self> {
        let i = engine as usize;
        let default_name = profile.table_names[i].clone();
        let default_rows = profile.rows[i].as_ref().and_then(Rows::saved);
        let tables = profile.tables[i]
            .iter()
            .filter_map(|table| Some((table.name.clone(), table.rows.saved()?)))
            .collect::<Vec<_>>();
        let folders = profile.table_folders[i]
            .clone()
            .validated(engine, tables.len());
        (default_name.is_some()
            || default_rows.is_some()
            || !tables.is_empty()
            || !folders.is_empty())
        .then_some(Self {
            default_name,
            default_rows,
            tables,
            folders,
        })
    }

    fn restore(self, engine: Engine, draft: &ProfileDraft) -> Option<RestoredDemo> {
        if self.tables.len() > MAX_DEMO_TABLES {
            return None;
        }
        let default = self.default_name.as_deref().unwrap_or(engine.object());
        if !identifier(&default.to_ascii_lowercase())
            || default.eq_ignore_ascii_case("customers_large")
        {
            return None;
        }
        let mut configured = draft.clone();
        if configured.engine != engine {
            configured.select_engine(engine);
        }
        let target = Target::from_profile(&configured);
        let mut names = vec![default.to_ascii_lowercase(), "customers_large".into()];
        let default_rows = self
            .default_rows
            .map(|saved| Rows::from_saved(target.clone().with_object(default), saved, false))
            .transpose()
            .ok()?;
        let tables = self
            .tables
            .into_iter()
            .map(|(name, saved)| {
                let normal = name.to_ascii_lowercase();
                if !identifier(&normal) || names.contains(&normal) {
                    return None;
                }
                names.push(normal);
                let rows = Rows::from_saved(target.clone().with_object(&name), saved, true).ok()?;
                Some(DemoTable { name, rows })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(RestoredDemo {
            engine,
            default_name: self.default_name,
            default_rows,
            folders: self.folders.validated(engine, tables.len()),
            tables,
        })
    }
}

impl Snapshot {
    pub fn capture(profiles: &[WorkspaceProfile], preferences: Preferences) -> Self {
        Self {
            version: VERSION,
            preferences,
            profiles: profiles
                .iter()
                .filter_map(|profile| {
                    let mut saved = SavedProfile::capture(
                        &profile.draft,
                        Engine::ALL.into_iter().filter_map(|engine| {
                            let path = profile.queries[engine as usize].as_ref()?.file_path()?;
                            Some((engine, LocalPath::from_path(path)))
                        }),
                    )?;
                    saved.folder = profile.folder.clone();
                    saved.query_transfer_history =
                        profile.query_files.history.capture(profile.folder.as_ref());
                    saved.query_history = profile.query_history.clone();
                    saved.named_query_files = profile
                        .query_files
                        .external_paths()
                        .map(|(engine, path)| {
                            (engine.name().to_owned(), LocalPath::from_path(path))
                        })
                        .collect();
                    saved.unlisted_queries = Engine::ALL
                        .into_iter()
                        .filter_map(|engine| {
                            let query = profile.queries[engine as usize].as_ref()?;
                            (!query.query_listed()).then(|| engine.name().to_owned())
                        })
                        .collect();
                    saved.deleted_queries = Engine::ALL
                        .into_iter()
                        .filter_map(|engine| {
                            let file = profile.queries[engine as usize]
                                .as_ref()?
                                .last_deleted_query()?;
                            Some((engine.name().to_owned(), SavedTrash::from_query(file)))
                        })
                        .collect();
                    saved.redo_queries = Engine::ALL
                        .into_iter()
                        .filter_map(|engine| {
                            let file = profile.queries[engine as usize]
                                .as_ref()?
                                .restored_query_for_redo()?;
                            Some((engine.name().to_owned(), SavedTrash::from_query(file)))
                        })
                        .collect();
                    saved.demo = Engine::ALL
                        .into_iter()
                        .filter(|engine| relational(*engine))
                        .filter_map(|engine| {
                            Some((
                                engine.name().to_owned(),
                                SavedDemo::capture(profile, engine)?,
                            ))
                        })
                        .collect();
                    Some(saved)
                })
                .collect(),
        }
    }
}

#[derive(Clone)]
pub(super) struct Store {
    path: PathBuf,
    preferences: Preferences,
    unavailable: usize,
    writer: Arc<Mutex<Writer>>,
}

struct Writer {
    expected: Option<Vec<u8>>,
    folders: HashMap<ConnectionFolder, Vec<u8>>,
    unavailable: Vec<ConnectionFolder>,
    saved_revision: u64,
}

fn read_state(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_STATE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(Some(bytes))
}

fn read_connection(folder: &ConnectionFolder) -> io::Result<Option<Vec<u8>>> {
    let path = folder.profile_file()?;
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() => read_state(&path),
        Ok(_) => Err(io::ErrorKind::InvalidData.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

impl Store {
    pub fn default_path() -> Option<PathBuf> {
        // A separate file is useful for diagnostics and portable installations.
        if let Some(path) = std::env::var_os("DATASTUDIO_SESSION_FILE") {
            return Some(PathBuf::from(path)).filter(|path| path.is_absolute());
        }
        let base = if cfg!(target_os = "macos") {
            std::env::home_dir()?.join("Library/Application Support")
        } else if cfg!(windows) {
            PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        } else {
            std::env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or(std::env::home_dir()?.join(".local/state"))
        };
        Some(base.join("DataStudio").join("workspace-v1.json"))
    }

    pub fn open(path: PathBuf) -> io::Result<(Self, Vec<RestoredProfile>)> {
        let expected = read_state(&path)?;
        let mut profiles = Vec::new();
        let mut folders = HashMap::new();
        let mut unavailable = Vec::new();
        let mut preferences = Preferences::default();
        if let Some(bytes) = &expected {
            let index: WorkspaceIndex = serde_json::from_slice(bytes)?;
            if !(1..=VERSION).contains(&index.version) || index.profiles.len() > MAX_DEMO_PROFILES {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut seen = HashSet::new();
            preferences = index.preferences;
            let mut size = bytes.len() as u64;
            for entry in index.profiles {
                match entry {
                    StoredProfile::Inline(profile) => {
                        profiles.push(profile.restore().ok_or(io::ErrorKind::InvalidData)?);
                    }
                    StoredProfile::Folder { folder } if index.version == VERSION => {
                        let folder = ConnectionFolder::restore(folder.into_path())
                            .filter(|folder| seen.insert(folder.clone()))
                            .ok_or(io::ErrorKind::InvalidData)?;
                        let loaded = read_connection(&folder)
                            .ok()
                            .flatten()
                            .filter(|record| size + record.len() as u64 <= MAX_STATE_BYTES)
                            .and_then(|record| {
                                let mut data: SavedProfile =
                                    serde_json::from_slice(&record).ok()?;
                                data.folder = Some(folder.clone());
                                Some((record, data.restore()?))
                            });
                        if let Some((record, profile)) = loaded {
                            size += record.len() as u64;
                            folders.insert(folder, record);
                            profiles.push(profile);
                        } else {
                            unavailable.push(folder);
                        }
                    }
                    StoredProfile::Folder { .. } => return Err(io::ErrorKind::InvalidData.into()),
                }
            }
        }
        Ok((
            Self {
                path,
                preferences,
                unavailable: unavailable.len(),
                writer: Arc::new(Mutex::new(Writer {
                    expected,
                    folders,
                    unavailable,
                    saved_revision: 0,
                })),
            },
            profiles,
        ))
    }

    pub fn unavailable_count(&self) -> usize {
        self.unavailable
    }

    pub fn preferences(&self) -> Preferences {
        self.preferences
    }

    pub fn connection_parent(&self) -> Option<PathBuf> {
        Some(self.path.parent()?.join("Connections"))
    }

    pub fn save(&self, revision: u64, snapshot: Snapshot) -> io::Result<()> {
        let mut writer = self.writer.lock().map_err(|_| io::ErrorKind::Other)?;
        if revision <= writer.saved_revision {
            return Ok(());
        }
        let parent = self.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(parent)?;
        let lock_path = self.path.with_extension("lock");
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let lock = options.open(lock_path)?;
        lock.lock()?;
        if read_state(&self.path)? != writer.expected {
            return Err(io::ErrorKind::AlreadyExists.into());
        }

        let (bytes, changes) = writer.prepare(snapshot)?;
        for (folder, bytes) in changes {
            let previous = writer.folders.get(&folder).map(Vec::as_slice);
            let path = folder.profile_file()?;
            query::write_connection_file(&path, &bytes, previous.is_some(), || {
                if read_connection(&folder)?.as_deref() == previous {
                    Ok(())
                } else {
                    Err(io::ErrorKind::AlreadyExists.into())
                }
            })?;
            writer.folders.insert(folder, bytes);
        }
        if writer.expected.as_deref() != Some(bytes.as_slice()) {
            query::write_private_file(&self.path, &bytes)?;
            writer.expected = Some(bytes);
        }
        writer.saved_revision = revision;
        Ok(())
    }
}

type FolderWrites = Vec<(ConnectionFolder, Vec<u8>)>;

// Serialize inline legacy profiles by reference so optional histories can be
// reduced before retrying an oversized workspace snapshot.
#[derive(Serialize)]
struct WrittenWorkspaceIndex<'a> {
    version: u32,
    preferences: Preferences,
    profiles: Vec<WrittenProfile<'a>>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum WrittenProfile<'a> {
    Folder { folder: LocalPath },
    Inline(&'a SavedProfile),
}

impl Writer {
    fn prepare(&self, mut snapshot: Snapshot) -> io::Result<(Vec<u8>, FolderWrites)> {
        loop {
            let result = self.prepare_snapshot(&snapshot);
            if !result
                .as_ref()
                .is_err_and(|error| error.kind() == io::ErrorKind::FileTooLarge)
            {
                return result;
            }
            let mut trimmed = false;
            for profile in &mut snapshot.profiles {
                if !profile.query_history.is_empty() {
                    profile.query_history.trim();
                    trimmed = true;
                }
            }
            if trimmed {
                continue;
            }
            for profile in &mut snapshot.profiles {
                if let Some(history) = &mut profile.query_transfer_history {
                    trimmed = true;
                    if history.trim() {
                        profile.query_transfer_history = None;
                    }
                }
            }
            if !trimmed {
                return result;
            }
        }
    }

    fn prepare_snapshot(&self, snapshot: &Snapshot) -> io::Result<(Vec<u8>, FolderWrites)> {
        let mut index = WrittenWorkspaceIndex {
            version: INLINE_VERSION,
            preferences: snapshot.preferences,
            profiles: Vec::new(),
        };
        let mut seen = HashSet::new();
        let mut changes = Vec::new();
        let mut size = 0;
        for profile in &snapshot.profiles {
            if let Some(folder) = profile.folder.clone() {
                if !seen.insert(folder.clone()) {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let bytes = serde_json::to_vec(profile)?;
                size += bytes.len() as u64;
                if size > MAX_STATE_BYTES {
                    return Err(io::ErrorKind::FileTooLarge.into());
                }
                let previous = self.folders.get(&folder).map(Vec::as_slice);
                if previous != Some(&bytes) {
                    changes.push((folder.clone(), bytes));
                }
                index.profiles.push(WrittenProfile::Folder {
                    folder: LocalPath::from_path(folder.path()),
                });
            } else {
                index.profiles.push(WrittenProfile::Inline(profile));
            }
        }
        for folder in &self.unavailable {
            if !seen.insert(folder.clone()) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            index.profiles.push(WrittenProfile::Folder {
                folder: LocalPath::from_path(folder.path()),
            });
        }
        if !seen.is_empty() {
            index.version = snapshot.version;
        }
        if index.profiles.len() > MAX_DEMO_PROFILES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let bytes = serde_json::to_vec(&index)?;
        if size + bytes.len() as u64 > MAX_STATE_BYTES {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        Ok((bytes, changes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::demo::{
        Action,
        rows::{Outcome, Scenario},
        structure::FieldDraft,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempWorkspace(PathBuf);

    impl TempWorkspace {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "datastudio-session-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn store_path(&self) -> PathBuf {
            self.0.join("workspace.json")
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn workspace_preferences_round_trip_and_older_files_use_defaults() {
        let temp = TempWorkspace::new();
        for (stored, expected) in [
            (
                serde_json::json!({"version": 2, "profiles": []}),
                Preferences::default(),
            ),
            (
                serde_json::json!({"version": 2, "profiles": [], "preferences": {"appearance": 9}}),
                Preferences::default(),
            ),
        ] {
            fs::write(temp.store_path(), stored.to_string()).unwrap();
            let (store, profiles) = Store::open(temp.store_path()).unwrap();
            assert!(profiles.is_empty());
            assert_eq!(store.preferences(), expected);
        }
        let (store, _) = Store::open(temp.store_path()).unwrap();
        let mut preferences = Preferences::default();
        preferences.appearance = crate::desktop::theme::Appearance::TokyoNight;
        preferences.sql_theme = Some(crate::desktop::theme::Appearance::CatppuccinLatte);
        preferences.open_output_on_run = false;
        preferences.output_dock = super::super::OutputDock::Right;
        store.save(1, Snapshot::capture(&[], preferences)).unwrap();
        let (restored, _) = Store::open(temp.store_path()).unwrap();
        assert_eq!(restored.preferences(), preferences);
        assert_eq!(
            restored.preferences().sql_theme,
            Some(crate::desktop::theme::Appearance::CatppuccinLatte)
        );
    }

    #[test]
    fn malformed_transfer_history_does_not_hide_the_connection() {
        let draft = ProfileDraft::default();
        let saved = SavedProfile::capture(&draft, std::iter::empty()).unwrap();
        let mut value = serde_json::to_value(saved).unwrap();
        value["query_transfer_history"] = serde_json::json!({"version": 1, "undo": "old data"});
        let saved: SavedProfile = serde_json::from_value(value).unwrap();
        assert!(saved.query_transfer_history.is_none());
        assert!(saved.restore().is_some());
    }

    #[test]
    fn executed_query_history_round_trips_separately_for_same_engine_connections() {
        let temp = TempWorkspace::new();
        let queries = ["SELECT id FROM customers;", "SELECT name FROM customers;"];
        let profiles = queries
            .into_iter()
            .enumerate()
            .map(|(index, text)| {
                let mut saved =
                    SavedProfile::capture(&ProfileDraft::default(), std::iter::empty()).unwrap();
                saved.folder =
                    Some(ConnectionFolder::create(&temp.0, &format!("Profile-{index}")).unwrap());
                saved
                    .query_history
                    .record(Engine::Postgres, vec![text.into()]);
                saved
            })
            .collect();
        let (store, old) = Store::open(temp.store_path()).unwrap();
        assert!(old.is_empty());
        store
            .save(
                1,
                Snapshot {
                    preferences: Preferences::default(),
                    version: VERSION,
                    profiles,
                },
            )
            .unwrap();
        let (_, restored) = Store::open(temp.store_path()).unwrap();
        assert_eq!(restored.len(), 2);
        for (profile, text) in restored.iter().zip(queries) {
            let entries = serde_json::to_value(&profile.query_history).unwrap();
            assert_eq!(entries.as_array().unwrap().len(), 1);
            assert_eq!(entries[0]["text"], text);
        }
    }

    #[test]
    fn restores_query_links_for_distinct_profiles_with_the_same_name() {
        let temp = TempWorkspace::new();
        let file = temp.0.join("picker-check.sql");
        let missing = temp.0.join("missing.sql");
        let mut draft = ProfileDraft::default();
        draft.set(Field::User, "private-sample-username".into());
        draft.session.environment = Environment::Production;
        let snapshot = Snapshot {
            preferences: Preferences::default(),
            version: VERSION,
            profiles: [&file, &missing]
                .into_iter()
                .map(|file| {
                    SavedProfile::capture(
                        &draft,
                        [(Engine::Postgres, LocalPath::from_path(file))].into_iter(),
                    )
                    .unwrap()
                })
                .collect(),
        };
        let (store, _) = Store::open(temp.store_path()).unwrap();
        store.save(1, snapshot).unwrap();
        let (_, profiles) = Store::open(temp.store_path()).unwrap();
        assert_eq!(profiles.len(), 2);
        assert!(profiles[0].draft.is_read_only());
        assert_eq!(profiles[0].draft.value(Field::User), "");
        assert_eq!(profiles[0].query_files, [(Engine::Postgres, file)]);
        assert_eq!(profiles[1].query_files, [(Engine::Postgres, missing)]);
    }

    #[test]
    fn restores_an_empty_query_files_group_after_a_deletion() {
        let temp = TempWorkspace::new();
        let mut profile =
            SavedProfile::capture(&ProfileDraft::default(), std::iter::empty()).unwrap();
        profile.unlisted_queries = vec![Engine::Postgres.name().to_owned()];
        let (store, _) = Store::open(temp.store_path()).unwrap();
        store
            .save(
                1,
                Snapshot {
                    preferences: Preferences::default(),
                    version: VERSION,
                    profiles: vec![profile],
                },
            )
            .unwrap();
        let (_, profiles) = Store::open(temp.store_path()).unwrap();
        assert!(profiles[0].query_files.is_empty());
        assert_eq!(profiles[0].unlisted_queries, [Engine::Postgres]);
        assert!(profiles[0].redo_queries.is_empty());
    }

    #[test]
    fn saves_new_tables_independently_and_restores_pending_changes() {
        let temp = TempWorkspace::new();
        let draft = ProfileDraft::default();
        let engine = draft.engine;
        let mut profile = SavedProfile::capture(&draft, std::iter::empty()).unwrap();
        let mut tables = Vec::new();
        for (name, count, apply) in [("orders", "3", true), ("invoices", "7", false)] {
            let target = Target::from_profile(&draft).with_object(name);
            let mut rows = Rows::empty_table(
                engine,
                &[FieldDraft {
                    name: "order_id".into(),
                    kind: "INTEGER",
                    required: true,
                }],
            );
            rows.stage(&target, Action::Add, None, vec![count.into()])
                .unwrap();
            if apply {
                let mut plan = rows.plan(target.clone()).unwrap();
                assert_eq!(
                    rows.simulate(&mut plan, &target, true, "", Scenario::Normal),
                    Outcome::Applied(1)
                );
            }
            tables.push((name.into(), rows.saved().unwrap()));
        }
        profile.demo.push((
            engine.name().into(),
            SavedDemo {
                default_name: None,
                default_rows: None,
                folders: Default::default(),
                tables,
            },
        ));
        let (store, _) = Store::open(temp.store_path()).unwrap();
        store
            .save(
                1,
                Snapshot {
                    preferences: Preferences::default(),
                    version: VERSION,
                    profiles: vec![profile],
                },
            )
            .unwrap();
        let (_, mut profiles) = Store::open(temp.store_path()).unwrap();
        let tables = &mut profiles[0].demo[0].tables;
        assert_eq!(tables[0].name, "orders");
        assert_eq!(tables[0].rows.snapshot()[0][0].as_deref(), Some("3"));
        assert_eq!(tables[1].name, "invoices");
        assert_eq!(tables[1].rows.count(), 1);
        let order_target = Target::from_profile(&draft).with_object("orders");
        tables[0].rows.step_history(&order_target, false).unwrap();
        assert!(tables[0].rows.snapshot().is_empty());
        assert_eq!(tables[1].rows.count(), 1);
    }

    #[test]
    fn accepts_version_one_workspaces_without_demo_table_history() {
        let temp = TempWorkspace::new();
        let draft = ProfileDraft::default();
        let sql_file = temp.0.join("sample.sql");
        let saved = SavedProfile::capture(
            &draft,
            [(draft.engine, LocalPath::from_path(&sql_file))].into_iter(),
        )
        .unwrap();
        let (store, _) = Store::open(temp.store_path()).unwrap();
        store
            .save(
                1,
                Snapshot {
                    preferences: Preferences::default(),
                    version: 1,
                    profiles: vec![saved],
                },
            )
            .unwrap();
        let (_, profiles) = Store::open(temp.store_path()).unwrap();
        assert_eq!(profiles[0].query_files, [(draft.engine, sql_file)]);
        assert!(profiles[0].demo.is_empty());
    }

    #[test]
    fn live_profile_keeps_its_endpoint_without_serializing_authentication() {
        let mut draft = ProfileDraft::default();
        draft.live = true;
        draft.live_create = true;
        draft.reviewed_sql = true;
        assert!(draft.allows_live_creation());
        draft.set(Field::Database, "fixture database".into());
        draft.set(Field::User, "fixture-login-excluded".into());
        let saved = SavedProfile::capture(&draft, std::iter::empty()).unwrap();
        let encoded = serde_json::to_string(&saved).unwrap();
        assert!(!encoded.contains("fixture-login-excluded"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&encoded).unwrap()["live"],
            true
        );
        let restored = serde_json::from_str::<SavedProfile>(&encoded)
            .unwrap()
            .restore()
            .unwrap();
        assert!(restored.draft.live);
        assert_eq!(restored.draft.value(Field::Database), "fixture database");
        assert_eq!(restored.draft.value(Field::User), "");
        assert!(restored.draft.is_read_only());
        assert!(!restored.draft.reviewed_sql);
        assert!(!restored.draft.allows_live_creation());
    }

    #[test]
    fn older_profiles_with_a_removed_view_keep_their_queries_and_tables() {
        let mut draft = ProfileDraft::default();
        draft.select_engine(Engine::SqlServer);
        let sql_file = std::env::temp_dir().join("archive.sql");
        let mut profile = SavedProfile::capture(
            &draft,
            [(draft.engine, LocalPath::from_path(&sql_file))].into_iter(),
        )
        .unwrap();
        let rows = Rows::empty_table(
            draft.engine,
            &[FieldDraft {
                name: "id".into(),
                kind: "INT",
                required: true,
            }],
        );
        profile.demo.push((
            draft.engine.name().into(),
            SavedDemo {
                default_name: None,
                default_rows: None,
                folders: Default::default(),
                tables: vec![("orders".into(), rows.saved().unwrap())],
            },
        ));
        let mut legacy = serde_json::to_value(profile).unwrap();
        legacy["summary_name"] = serde_json::json!("renamed_summary");
        let restored = serde_json::from_value::<SavedProfile>(legacy)
            .unwrap()
            .restore()
            .unwrap();
        assert_eq!(restored.demo[0].tables[0].name, "orders");
        assert_eq!(restored.query_files, [(draft.engine, sql_file)]);
    }

    #[test]
    fn reopens_redo_history_only_for_the_matching_profile_and_query_link() {
        let temp = TempWorkspace::new();
        let original = temp.0.join("picker-check-renamed.sql");
        let other = temp.0.join("other.sql");
        let restored = query::TrashedQuery {
            original: original.clone(),
            trash: temp.0.join(".Trash").join("picker-check-renamed.sql"),
            identity: serde_json::from_value(serde_json::json!({
                "device": 1, "inode": 2, "len": 27, "modified": null
            }))
            .unwrap(),
        };
        let profile = |engine: Engine, path: &Path| {
            SavedProfile::capture(
                &ProfileDraft::default(),
                [(engine, LocalPath::from_path(path))].into_iter(),
            )
            .unwrap()
        };
        let mut linked = profile(Engine::Postgres, &original);
        linked.redo_queries = vec![(
            Engine::Postgres.name().to_owned(),
            SavedTrash::from_query(&restored),
        )];
        let mut mismatched = profile(Engine::Postgres, &other);
        mismatched.query_files.push((
            Engine::SqlServer.name().to_owned(),
            LocalPath::from_path(&original),
        ));
        mismatched.redo_queries = vec![(
            Engine::Postgres.name().to_owned(),
            SavedTrash::from_query(&restored),
        )];
        let (store, _) = Store::open(temp.store_path()).unwrap();
        store
            .save(
                1,
                Snapshot {
                    preferences: Preferences::default(),
                    version: VERSION,
                    profiles: vec![linked, mismatched, profile(Engine::Postgres, &original)],
                },
            )
            .unwrap();
        let (_, profiles) = Store::open(temp.store_path()).unwrap();
        assert_eq!(profiles[0].redo_queries, [(Engine::Postgres, restored)]);
        assert!(profiles[1].redo_queries.is_empty());
        assert!(profiles[2].redo_queries.is_empty());
    }

    #[test]
    fn older_writes_and_other_instances_cannot_overwrite_a_saved_session() {
        let temp = TempWorkspace::new();
        let (store, _) = Store::open(temp.store_path()).unwrap();
        let (other, _) = Store::open(temp.store_path()).unwrap();
        let snapshot = || Snapshot {
            preferences: Preferences::default(),
            version: VERSION,
            profiles: Vec::new(),
        };
        let mut draft = ProfileDraft::default();
        draft.set(Field::Name, "Latest profile".into());
        store
            .save(
                2,
                Snapshot {
                    preferences: Preferences::default(),
                    profiles: vec![SavedProfile::capture(&draft, std::iter::empty()).unwrap()],
                    ..snapshot()
                },
            )
            .unwrap();
        store.save(1, snapshot()).unwrap();
        assert_eq!(
            other.save(1, snapshot()).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        let (_, profiles) = Store::open(temp.store_path()).unwrap();
        assert_eq!(profiles[0].draft.value(Field::Name), "Latest profile");
    }

    #[test]
    fn managed_profiles_keep_data_in_their_folder_and_preserve_offline_connections() {
        let temp = TempWorkspace::new();
        let parent = temp.store_path().parent().unwrap().canonicalize().unwrap();
        let first = ConnectionFolder::create(&parent, "Demo").unwrap();
        let second = ConnectionFolder::create(&parent, "Demo").unwrap();
        assert_ne!(first, second);
        let linked = parent.join("outside.sql");
        fs::write(&linked, "SELECT 1;").unwrap();
        let profile = |name: &str, folder: Option<ConnectionFolder>| {
            let mut draft = ProfileDraft::default();
            draft.set(Field::Name, name.into());
            let mut saved = SavedProfile::capture(
                &draft,
                [(draft.engine, LocalPath::from_path(&linked))].into_iter(),
            )
            .unwrap();
            saved.folder = folder;
            saved
        };
        let (store, _) = Store::open(temp.store_path()).unwrap();
        store
            .save(
                1,
                Snapshot {
                    preferences: Preferences::default(),
                    version: VERSION,
                    profiles: vec![
                        profile("Legacy", None),
                        profile("First managed", Some(first.clone())),
                        profile("Second managed", Some(second.clone())),
                    ],
                },
            )
            .unwrap();
        let index = String::from_utf8(read_state(&temp.store_path()).unwrap().unwrap()).unwrap();
        assert!(index.contains("Legacy"));
        assert!(!index.contains("First managed"));
        assert!(
            fs::read_to_string(first.profile_file().unwrap())
                .unwrap()
                .contains("First managed")
        );

        let away = parent.join("temporarily-unmounted");
        fs::rename(second.path(), &away).unwrap();
        let (store, loaded) = Store::open(temp.store_path()).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(store.unavailable_count(), 1);
        store
            .save(
                1,
                Snapshot {
                    preferences: Preferences::default(),
                    version: VERSION,
                    profiles: vec![
                        profile("Legacy", None),
                        profile("Updated managed", Some(first)),
                    ],
                },
            )
            .unwrap();
        assert!(!second.path().exists());
        fs::rename(away, second.path()).unwrap();
        let (_, loaded) = Store::open(temp.store_path()).unwrap();
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[1].draft.value(Field::Name), "Updated managed");
        assert_eq!(loaded[2].draft.value(Field::Name), "Second managed");
        assert_eq!(loaded[2].query_files, [(Engine::Postgres, linked.clone())]);
        assert_eq!(fs::read_to_string(&linked).unwrap(), "SELECT 1;");
    }

    #[test]
    fn managed_profile_updates_detect_outside_changes_even_when_the_index_is_unchanged() {
        let temp = TempWorkspace::new();
        let parent = temp.store_path();
        let folder = ConnectionFolder::create(parent.parent().unwrap(), "Managed").unwrap();
        let snapshot = |name: &str| {
            let mut draft = ProfileDraft::default();
            draft.set(Field::Name, name.into());
            let mut saved = SavedProfile::capture(&draft, std::iter::empty()).unwrap();
            saved.folder = Some(folder.clone());
            Snapshot {
                preferences: Preferences::default(),
                version: VERSION,
                profiles: vec![saved],
            }
        };
        let (first, _) = Store::open(temp.store_path()).unwrap();
        first.save(1, snapshot("Initial")).unwrap();
        let (stale, _) = Store::open(temp.store_path()).unwrap();
        first.save(2, snapshot("First update")).unwrap();
        assert_eq!(
            stale.save(1, snapshot("Second update")).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        let (_, profiles) = Store::open(temp.store_path()).unwrap();
        assert_eq!(profiles[0].draft.value(Field::Name), "First update");
    }
}
