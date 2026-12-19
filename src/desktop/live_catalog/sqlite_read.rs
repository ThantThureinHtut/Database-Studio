use super::read::details::{Details, Role};
use super::server_select::{Literal, preview};
#[cfg(windows)]
mod windows_identity;

use super::{
    JOBS, Kind, MAX_OBJECTS,
    completion::{ColumnList, SchemaColumn, attach_links, usable_name},
    read::{
        MAX_RESULT_BYTES, MAX_ROWS, ReadColumn, ReadIssue, ReadResults, StructureColumn, TableRead,
    },
    runtime,
};
use crate::desktop::profile::{Engine, Field, ProfileDraft};
use libsqlite3_sys as sqlite;
use std::{
    cell::Cell,
    collections::HashSet,
    ffi::{CStr, CString, c_char, c_int, c_void},
    io,
    path::Path,
    ptr::{self, NonNull},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;

const MAX_SQL_BYTES: usize = 4096;
const MAX_COLUMNS: usize = 128;
const SQLITE_VALUE_BYTES: c_int = 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const PROGRESS_STEPS: c_int = 1024;
const MAX_PROGRESS_CALLBACKS: u32 = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileIdentity(u64, u128);

impl FileIdentity {
    fn at_path(path: &Path) -> io::Result<Option<Self>> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let metadata = std::fs::metadata(path)?;
            Ok(metadata
                .is_file()
                .then(|| Self(metadata.dev(), metadata.ino().into())))
        }
        #[cfg(windows)]
        {
            windows_identity::at_path(path)
        }
        #[cfg(not(any(unix, windows)))]
        {
            std::fs::metadata(path)?;
            Ok(None)
        }
    }

    pub(super) async fn read(path: &Path) -> io::Result<Option<Self>> {
        let path = path.to_owned();
        tokio::task::spawn_blocking(move || Self::at_path(&path)).await?
    }

    pub(super) async fn verify_path(self, path: &Path) -> Result<(), super::Issue> {
        if Self::read(path).await.ok().flatten() == Some(self) {
            Ok(())
        } else {
            Err(super::Issue::FileChanged)
        }
    }

    #[cfg(windows)]
    pub(super) async fn verify_sqlx(
        self,
        db: &mut sqlx::SqliteConnection,
    ) -> Result<(), super::Issue> {
        let mut handle = db
            .lock_handle()
            .await
            .map_err(|_| super::Issue::Unavailable)?;
        // The SQLx worker cannot access the live SQLite connection while locked.
        if unsafe { windows_identity::from_sqlite(handle.as_raw_handle()) } == Some(self) {
            Ok(())
        } else {
            Err(super::Issue::FileChanged)
        }
    }

    fn check(self, path: &Path) -> Result<(), ReadIssue> {
        match Self::at_path(path) {
            Ok(Some(actual)) if actual == self => Ok(()),
            Ok(_) => Err(ReadIssue::ChangedFile),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(ReadIssue::ChangedFile)
            }
            Err(_) => Err(ReadIssue::InvalidFile),
        }
    }
}

pub struct ReadJob<T> {
    task: JoinHandle<Result<T, ReadIssue>>,
    canceled: Arc<AtomicBool>,
}

impl<T> Drop for ReadJob<T> {
    fn drop(&mut self) {
        self.canceled.store(true, Ordering::Relaxed);
        self.task.abort();
    }
}

impl<T: Send + 'static> ReadJob<T> {
    fn start(
        draft: ProfileDraft,
        identity: FileIdentity,
        read: impl FnOnce(&Connection) -> Result<T, ReadIssue> + Send + 'static,
    ) -> Result<Self, ReadIssue> {
        if !draft.live || draft.engine != Engine::Sqlite || draft.ssh || draft.url_mode {
            return Err(ReadIssue::Unsupported);
        }
        let runtime = runtime().ok_or(ReadIssue::Unavailable)?;
        let permit = JOBS.try_acquire().map_err(|_| ReadIssue::Busy)?;
        let canceled = Arc::new(AtomicBool::new(false));
        let control = ReadControl::new(canceled.clone());
        let task = runtime.spawn_blocking(move || {
            let _permit = permit;
            let filename = draft.value(Field::File);
            let connection = Connection::open(filename, identity, control)?;
            let result = read(&connection)?;
            if connection.control.canceled.load(Ordering::Relaxed) {
                return Err(ReadIssue::Canceled);
            }
            connection.check_identity(Path::new(filename), identity)?;
            Ok(result)
        });
        Ok(Self { task, canceled })
    }

    pub async fn finish(mut self) -> Result<T, ReadIssue> {
        (&mut self.task).await.map_err(|_| ReadIssue::Canceled)?
    }
}

impl ReadJob<ReadResults> {
    pub(super) fn preview(
        draft: ProfileDraft,
        identity: FileIdentity,
        plan: preview::Plan,
    ) -> Result<Self, ReadIssue> {
        Self::start(draft, identity, move |db| {
            db.fixed("BEGIN")?;
            let quote = |s: &str| format!(r#""{}""#, s.replace('"', r#""""#));
            let mut tables = Vec::new();
            for (i, source) in plan.sources.iter().enumerate() {
                if source
                    .schema
                    .as_ref()
                    .is_some_and(|s| !s.eq_ignore_ascii_case("main"))
                {
                    return Err(ReadIssue::Unsupported);
                }
                let (columns, _, _) = db.inspect_in_snapshot(&source.name, Kind::Table)?;
                tables.push(preview::Table {
                    sql: format!("main.{}", quote(&source.name)),
                    columns: columns
                        .into_iter()
                        .map(|column| {
                            let name = column.name;
                            // Keep SQLite's original storage class for the native binary reader.
                            let mut col = preview::Column::local(
                                format!("s{i}.{}", quote(&name)),
                                name,
                                "Value",
                            );
                            col.display.clone_from(&col.raw);
                            col
                        })
                        .collect(),
                });
            }
            let query = plan.build(Engine::Sqlite, &tables, true, "")?;
            db.authorize(true)?;
            let mut stmt = db.prepare(&query.sql, sqlite::SQLITE_PREPARE_NO_VTAB)?;
            if stmt.checked_width(query.params.len() as c_int)? as usize != query.header.len() {
                return Err(ReadIssue::Unsupported);
            }
            for (i, param) in query.params.into_iter().enumerate() {
                let slot = (i + 1) as c_int;
                match param {
                    Literal::Text(text) => stmt.bind_text(slot, text)?,
                    Literal::Integer(n) => {
                        // The prepared statement remains owned by this worker.
                        let code =
                            unsafe { sqlite::sqlite3_bind_int64(stmt.raw.as_ptr(), slot, *n) };
                        db.check_code(code)?;
                    }
                }
            }
            if !plan.count {
                return db.collect_rows(stmt, query.header);
            }
            if !stmt.step()? {
                return Err(ReadIssue::InvalidQuery);
            }
            let count = stmt.integer(0);
            if count < 0 || stmt.step()? {
                return Err(ReadIssue::InvalidQuery);
            }
            Ok(ReadResults {
                columns: query.header,
                rows: vec![vec![Some(count.to_string())]],
                limited: false,
            })
        })
    }
    pub fn query(
        draft: ProfileDraft,
        identity: FileIdentity,
        sql: String,
    ) -> Result<Self, ReadIssue> {
        if sql.len() > MAX_SQL_BYTES {
            return Err(ReadIssue::TooLarge);
        }
        Self::start(draft, identity, move |connection| connection.query(&sql))
    }
}

impl ReadJob<Details> {
    pub(super) fn details(
        draft: ProfileDraft,
        identity: FileIdentity,
        name: String,
    ) -> Result<Self, ReadIssue> {
        Self::start(draft, identity, move |connection| connection.details(&name))
    }
}

impl ReadJob<TableRead> {
    pub fn table(
        draft: ProfileDraft,
        identity: FileIdentity,
        name: String,
        kind: Kind,
    ) -> Result<Self, ReadIssue> {
        if !matches!(kind, Kind::Table | Kind::View) {
            return Err(ReadIssue::Unsupported);
        }
        Self::start(draft, identity, move |connection| {
            connection.table(&name, kind)
        })
    }
}

impl ReadJob<Vec<SchemaColumn>> {
    pub(super) fn completion(
        draft: ProfileDraft,
        identity: FileIdentity,
    ) -> Result<Self, ReadIssue> {
        Self::start(draft, identity, Connection::completion_columns)
    }
}

struct ReadControl {
    canceled: Arc<AtomicBool>,
    deadline: Instant,
    callbacks: Cell<u32>,
}

impl ReadControl {
    fn new(canceled: Arc<AtomicBool>) -> Self {
        Self {
            canceled,
            deadline: Instant::now() + READ_TIMEOUT,
            callbacks: Cell::new(0),
        }
    }

    fn check(&self) -> Result<(), ReadIssue> {
        if self.canceled.load(Ordering::Relaxed) {
            Err(ReadIssue::Canceled)
        } else if Instant::now() >= self.deadline || self.callbacks.get() >= MAX_PROGRESS_CALLBACKS
        {
            Err(ReadIssue::Timeout)
        } else {
            Ok(())
        }
    }
}

struct Connection {
    raw: NonNull<sqlite::sqlite3>,
    control: Box<ReadControl>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        // Statements borrow the connection, so no statement is live at close.
        // The progress callback's context stays allocated until close returns.
        unsafe { sqlite::sqlite3_close(self.raw.as_ptr()) };
    }
}

impl Connection {
    fn open(
        filename: &str,
        identity: FileIdentity,
        control: ReadControl,
    ) -> Result<Self, ReadIssue> {
        control.check()?;
        let path = Path::new(filename);
        if !path.is_absolute() {
            return Err(ReadIssue::InvalidFile);
        }
        identity.check(path)?;
        let canonical = path.canonicalize().map_err(|_| ReadIssue::ChangedFile)?;
        identity.check(&canonical)?;
        let filename = CString::new(canonical.as_os_str().as_encoded_bytes())
            .map_err(|_| ReadIssue::InvalidFile)?;
        let mut raw = ptr::null_mut();
        // Open only a pre-existing file, by absolute path without URI parameters.
        let code = unsafe {
            sqlite::sqlite3_open_v2(
                filename.as_ptr(),
                &mut raw,
                sqlite::SQLITE_OPEN_READONLY | sqlite::SQLITE_OPEN_PRIVATECACHE,
                ptr::null(),
            )
        };
        let raw = NonNull::new(raw).ok_or(ReadIssue::Unavailable)?;
        let connection = Self {
            raw,
            control: Box::new(control),
        };
        connection.check_code(code)?;
        identity.check(&canonical)?;
        connection.check_identity(path, identity)?;
        connection.configure()?;
        Ok(connection)
    }

    fn check_identity(&self, path: &Path, identity: FileIdentity) -> Result<(), ReadIssue> {
        identity.check(path)?;
        #[cfg(windows)]
        {
            // This Connection owns the live SQLite handle for the entire call.
            if unsafe { windows_identity::from_sqlite(self.raw) } == Some(identity) {
                return Ok(());
            }
            Err(ReadIssue::ChangedFile)
        }
        #[cfg(not(windows))]
        {
            let mut moved = 0;
            // On the standard Unix VFS, compare the real handle with its on-disk path.
            let code = unsafe {
                sqlite::sqlite3_file_control(
                    self.raw.as_ptr(),
                    c"main".as_ptr(),
                    sqlite::SQLITE_FCNTL_HAS_MOVED,
                    ptr::from_mut(&mut moved).cast(),
                )
            };
            match code {
                sqlite::SQLITE_OK if moved != 0 => Err(ReadIssue::ChangedFile),
                sqlite::SQLITE_NOTFOUND => Ok(()),
                _ => self.check_code(code),
            }
        }
    }

    fn configure(&self) -> Result<(), ReadIssue> {
        let db = self.raw.as_ptr();
        // No other threads share this handle. The boxed progress context remains
        // at a stable address and this handle is closed before the box is dropped.
        unsafe {
            if sqlite::sqlite3_db_readonly(db, c"main".as_ptr()) != 1 {
                return Err(ReadIssue::Unavailable);
            }
            for (option, value) in [
                (sqlite::SQLITE_DBCONFIG_TRUSTED_SCHEMA, 0),
                (sqlite::SQLITE_DBCONFIG_ENABLE_LOAD_EXTENSION, 0),
                (sqlite::SQLITE_DBCONFIG_DEFENSIVE, 1),
            ] {
                let mut applied = -1;
                self.check_code(sqlite::sqlite3_db_config(
                    db,
                    option,
                    value,
                    &mut applied as *mut c_int,
                ))?;
                if applied != value {
                    return Err(ReadIssue::Unavailable);
                }
            }
            for (category, value) in [
                (sqlite::SQLITE_LIMIT_LENGTH, SQLITE_VALUE_BYTES),
                (sqlite::SQLITE_LIMIT_COLUMN, MAX_COLUMNS as c_int),
                (sqlite::SQLITE_LIMIT_SQL_LENGTH, 128 * 1024),
                (sqlite::SQLITE_LIMIT_VDBE_OP, 30_000),
                (sqlite::SQLITE_LIMIT_EXPR_DEPTH, 100),
                (sqlite::SQLITE_LIMIT_COMPOUND_SELECT, 16),
                (sqlite::SQLITE_LIMIT_ATTACHED, 0),
                (sqlite::SQLITE_LIMIT_WORKER_THREADS, 0),
            ] {
                sqlite::sqlite3_limit(db, category, value);
            }
            self.check_code(sqlite::sqlite3_busy_timeout(db, 250))?;
            sqlite::sqlite3_progress_handler(
                db,
                PROGRESS_STEPS,
                Some(progress_check),
                ptr::from_ref::<ReadControl>(&self.control)
                    .cast_mut()
                    .cast(),
            );
        }
        self.fixed("PRAGMA main.cache_size = -2048")?;
        self.fixed("PRAGMA temp_store = FILE")
    }

    fn check_code(&self, code: c_int) -> Result<(), ReadIssue> {
        if code == sqlite::SQLITE_OK {
            return Ok(());
        }
        self.control.check()?;
        Err(match code & 0xff {
            sqlite::SQLITE_CANTOPEN | sqlite::SQLITE_NOTADB => ReadIssue::InvalidFile,
            sqlite::SQLITE_AUTH | sqlite::SQLITE_READONLY | sqlite::SQLITE_PERM => {
                ReadIssue::Unsupported
            }
            sqlite::SQLITE_INTERRUPT => ReadIssue::Canceled,
            sqlite::SQLITE_BUSY | sqlite::SQLITE_LOCKED => ReadIssue::Locked,
            sqlite::SQLITE_NOMEM | sqlite::SQLITE_TOOBIG => ReadIssue::TooLarge,
            sqlite::SQLITE_ERROR | sqlite::SQLITE_MISMATCH => ReadIssue::InvalidQuery,
            _ => ReadIssue::Unavailable,
        })
    }

    fn prepare(&self, source: &str, flags: u32) -> Result<Statement<'_>, ReadIssue> {
        self.control.check()?;
        let source = CString::new(source).map_err(|_| ReadIssue::InvalidQuery)?;
        let mut prepared = ptr::null_mut();
        let mut tail = ptr::null();
        // SQLite keeps its own copy of the SQL. The tail always refers to the
        // input buffer during this call and is checked before the buffer drops.
        let code = unsafe {
            sqlite::sqlite3_prepare_v3(
                self.raw.as_ptr(),
                source.as_ptr(),
                -1,
                flags,
                &mut prepared,
                &mut tail,
            )
        };
        self.check_code(code)?;
        let statement = Statement {
            raw: NonNull::new(prepared).ok_or(ReadIssue::Unsupported)?,
            connection: self,
        };
        let remains = unsafe { CStr::from_ptr(tail) }.to_bytes();
        if !after_trivia(remains).is_some_and(<[u8]>::is_empty) {
            return Err(ReadIssue::Unsupported);
        }
        Ok(statement)
    }

    fn fixed(&self, sql: &str) -> Result<(), ReadIssue> {
        let mut statement = self.prepare(sql, 0)?;
        while statement.step()? {}
        Ok(())
    }

    fn authorize(&self, protected: bool) -> Result<(), ReadIssue> {
        let callback = protected.then_some(authorize_read as Authorizer);
        // This callback has no application state and only examines SQLite's action.
        let code =
            unsafe { sqlite::sqlite3_set_authorizer(self.raw.as_ptr(), callback, ptr::null_mut()) };
        self.check_code(code)
    }

    fn query(&self, query: &str) -> Result<ReadResults, ReadIssue> {
        let input = after_trivia(query.as_bytes()).ok_or(ReadIssue::InvalidQuery)?;
        let word_end = input
            .iter()
            .position(|byte| !(byte.is_ascii_alphanumeric() || *byte == b'_'))
            .unwrap_or(input.len());
        let word = &input[..word_end];
        if !(word.eq_ignore_ascii_case(b"select") || word.eq_ignore_ascii_case(b"with")) {
            return Err(ReadIssue::Unsupported);
        }
        self.authorize(true)?;
        self.read_rows(query)
    }

    fn details(&self, name: &str) -> Result<Details, ReadIssue> {
        let (columns, _, _) = self.inspect(name, Kind::Table)?;
        let mut details = Details::default();
        let mut key = Vec::new();
        for column in columns {
            let role = if column.primary_key > 0 {
                key.push((column.primary_key, column.name.clone()));
                Role::Primary
            } else if !column.nullable {
                Role::Required
            } else {
                Role::Column
            };
            let mut hint = column.data_type;
            if let Some(value) = column.default_value {
                hint.push_str(" = ");
                hint.push_str(&value);
                details.push(Role::Default, column.name.clone(), value)?;
            }
            details.push(role, column.name, hint)?;
        }
        if !key.is_empty() {
            key.sort();
            details.push(
                Role::Key,
                "Primary key".into(),
                format!(
                    "({})",
                    key.into_iter()
                        .map(|(_, n)| n)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )?;
        }
        for (role, query) in [
            (
                Role::Foreign,
                r#"SELECT 'Foreign key #' || (id+1), '(' || group_concat("from", ', ') || ') → ' || "table" || ' (' || group_concat(coalesce("to",'primary key'), ', ') || ')' FROM (SELECT * FROM pragma_foreign_key_list(?1,'main') ORDER BY id,seq) GROUP BY id LIMIT 513"#,
            ),
            (
                Role::Index,
                r#"SELECT i.name, '(' || coalesce((SELECT group_concat(coalesce(x.name,'expression'), ', ') FROM pragma_index_info(i.name,'main') AS x),'') || ')' || CASE WHEN i."unique" THEN ' UNIQUE' ELSE '' END FROM pragma_index_list(?1,'main') i ORDER BY i.name LIMIT 513"#,
            ),
        ] {
            let mut lookup = self.prepare(query, 0)?;
            lookup.bind_text(1, name)?;
            while lookup.step()? {
                details.push(
                    role,
                    lookup.text(0).ok_or(ReadIssue::Unavailable)?,
                    lookup.text(1).ok_or(ReadIssue::Unavailable)?,
                )?;
            }
        }
        Ok(details)
    }

    fn table(&self, name: &str, kind: Kind) -> Result<TableRead, ReadIssue> {
        let (columns, table_query, ddl) = self.inspect(name, kind)?;
        self.authorize(true)?;
        let data = self.read_rows(&table_query);
        Ok(TableRead { data, columns, ddl })
    }

    fn inspect(
        &self,
        name: &str,
        kind: Kind,
    ) -> Result<(Vec<StructureColumn>, String, Option<String>), ReadIssue> {
        // Both results belong to one snapshot, even if an external writer
        // changes the schema while DataStudio reads. Closing ends the read lease.
        self.fixed("BEGIN")?;
        self.inspect_in_snapshot(name, kind)
    }

    fn inspect_in_snapshot(
        &self,
        name: &str,
        kind: Kind,
    ) -> Result<(Vec<StructureColumn>, String, Option<String>), ReadIssue> {
        let expected = kind.names().0.to_ascii_lowercase();
        let mut identity = self.prepare(
            "SELECT CASE WHEN length(CAST(sql AS BLOB)) <= 65536 THEN sql END FROM main.sqlite_schema WHERE name = ?1 COLLATE BINARY AND type = ?2",
            0,
        )?;
        identity.bind_text(1, name)?;
        identity.bind_text(2, &expected)?;
        if !identity.step()? {
            return Err(ReadIssue::MissingObject);
        }
        let ddl = identity.text(0);
        drop(identity);

        let quoted_name = format!("\"{}\"", name.replace('"', "\"\""));
        let table_query = format!("SELECT * FROM main.{quoted_name}");
        self.authorize(true)?;
        // Prove the object resolves to an ordinary authorized read before the
        // internal metadata PRAGMA. Preparing cannot evaluate any row values.
        self.prepare(&table_query, sqlite::SQLITE_PREPARE_NO_VTAB)?
            .read_width()?;
        self.authorize(false)?;
        Ok((self.structure(name, kind)?, table_query, ddl))
    }

    fn completion_columns(&self) -> Result<Vec<SchemaColumn>, ReadIssue> {
        self.fixed("BEGIN")?;
        // Read the normalized schema without PRAGMA table_list, which prepares
        // each virtual table and view while it computes the column count.
        let sql = format!(
            "SELECT name, coalesce(substr(sql, 1, 14) = 'CREATE VIRTUAL', 0)
             FROM main.sqlite_schema WHERE type IN ('table', 'view')
               AND name NOT GLOB 'sqlite_*' ORDER BY name LIMIT {MAX_OBJECTS}"
        );
        let mut list = self.prepare(&sql, 0)?;
        let mut names = Vec::new();
        let mut virtual_tables = HashSet::new();
        while list.step()? {
            let Some(name) = list.text(0) else { continue };
            if !usable_name(&name) || name.contains('\u{fffd}') {
                continue;
            }
            if list.integer(1) == 0 {
                names.push(name);
            } else {
                virtual_tables.insert(name);
            }
        }
        drop(list);

        self.authorize(true)?;
        let mut columns = ColumnList::default();
        for relation in names {
            if relation.rsplit_once('_').is_some_and(|(owner, suffix)| {
                matches!(
                    suffix,
                    "config" | "content" | "data" | "docsize" | "idx" | "node" | "parent" | "rowid"
                ) && virtual_tables.contains(owner)
            }) {
                continue;
            }
            let quoted = relation.replace('"', "\"\"");
            // Preparation yields result labels without stepping a statement over a user row.
            let statement = match self.prepare(
                &format!("SELECT * FROM main.\"{quoted}\""),
                sqlite::SQLITE_PREPARE_NO_VTAB,
            ) {
                Ok(statement) => statement,
                Err(ReadIssue::InvalidQuery | ReadIssue::Unsupported | ReadIssue::TooLarge) => {
                    continue;
                }
                Err(issue) => return Err(issue),
            };
            for index in 0..statement.read_width()? {
                if let Some(name) = statement.completion_name(index)
                    && !columns.push("main", &relation, name)
                {
                    return Ok(columns.finish());
                }
            }
        }
        let mut columns = columns.finish();
        self.authorize(false)?;
        // Resolve metadata only against the visible names prepared with NO_VTAB above.
        let mut visible = std::collections::HashMap::new();
        for (i, col) in columns.iter().enumerate() {
            visible.insert(
                (
                    col.relation.to_ascii_lowercase(),
                    col.name.to_ascii_lowercase(),
                ),
                i,
            );
        }
        let mut primary = std::collections::BTreeMap::new();
        let mut pk_count = 0;
        let mut pk = self.prepare(
            r#"SELECT s.name,x.name,x.pk FROM main.sqlite_schema s
          JOIN pragma_table_xinfo(s.name,'main') x
          WHERE s.type='table' AND upper(substr(s.sql,1,14)) <> 'CREATE VIRTUAL'
          AND s.name NOT GLOB 'sqlite_*' AND x.pk>0 LIMIT 4097"#,
            0,
        )?;
        while pk.step()? {
            pk_count += 1;
            if let (Some(t), Some(c)) = (pk.text(0), pk.text(1)) {
                let t = t.to_ascii_lowercase();
                if let Some(&i) = visible.get(&(t.clone(), c.to_ascii_lowercase())) {
                    columns[i].primary = true;
                    primary.insert((t, pk.integer(2)), i);
                }
            }
        }
        drop(pk);
        let mut keys = self.prepare(
            r#"SELECT s.name, f."from",f."table",f."to",f.id,f.seq+1,
            count(*) OVER (PARTITION BY s.name,f.id),
            CASE WHEN c."notnull" OR (c.pk=1 AND upper(c.type)='INTEGER' AND NOT EXISTS
              (SELECT 1 FROM pragma_index_list(s.name,'main') WHERE origin='pk')) THEN 0 ELSE 1 END +
            CASE WHEN (c.pk=1 AND upper(c.type)='INTEGER' AND NOT EXISTS
              (SELECT 1 FROM pragma_index_list(s.name,'main') WHERE origin='pk'))
              OR EXISTS (SELECT 1 FROM pragma_index_list(s.name,'main') u
                WHERE u."unique"=1 AND u.partial=0 AND NOT EXISTS (
                  SELECT 1 FROM pragma_index_info(u.name,'main') z WHERE NOT EXISTS (
                    SELECT 1 FROM pragma_foreign_key_list(s.name,'main') v
                    WHERE v.id=f.id AND v."from"=z.name COLLATE NOCASE)))
            THEN 2 ELSE 0 END
            FROM main.sqlite_schema AS s JOIN pragma_foreign_key_list(s.name,'main') AS f
            JOIN pragma_table_xinfo(s.name,'main') c ON c.name=f."from" COLLATE NOCASE
            WHERE s.type='table' AND upper(substr(s.sql,1,14)) <> 'CREATE VIRTUAL'
            AND instr(upper(s.sql),'REFERENCES')>0 ORDER BY s.name,f.id,f.seq LIMIT 513"#,
            0,
        )?;
        let mut links = vec![];
        let mut incomplete = pk_count > 4096;
        let mut implicit = HashSet::new();
        let mut count = 0;
        while keys.step()? {
            count += 1;
            let (Some(t), Some(c), Some(parent)) = (keys.text(0), keys.text(1), keys.text(2))
            else {
                incomplete = true;
                continue;
            };
            let parent = parent.to_ascii_lowercase();
            let pos = keys.integer(5);
            let width = keys.integer(6);
            let explicit = keys.text(3);
            let target = match &explicit {
                Some(k) => visible.get(&(parent, k.to_ascii_lowercase())),
                None if !primary.contains_key(&(parent.clone(), width + 1)) => {
                    primary.get(&(parent, pos))
                }
                None => None,
            };
            if let (Some(&i), Some(&j)) = (
                visible.get(&(t.to_ascii_lowercase(), c.to_ascii_lowercase())),
                target,
            ) {
                if explicit.is_none() {
                    implicit.insert(i);
                }
                links.push((
                    "main".into(),
                    t,
                    columns[i].name.clone(),
                    "main".into(),
                    columns[j].relation.clone(),
                    columns[j].name.clone(),
                    format!("Foreign key #{}", keys.integer(4) + 1),
                    pos as i32,
                    width as i32,
                    keys.integer(7) as i32,
                ));
            } else {
                incomplete = true;
            }
        }
        if (incomplete || count > 512)
            && let Some(first) = columns.first_mut()
        {
            first.incomplete = true;
        }
        let mut columns = attach_links(columns, Some(links));
        // SQLite completion continues to require an explicitly named parent column.
        for i in implicit {
            columns[i].references = None;
        }
        Ok(columns)
    }

    fn structure(&self, name: &str, kind: Kind) -> Result<Vec<StructureColumn>, ReadIssue> {
        // Object names are bound as values for the trusted table-valued PRAGMA.
        // The prior data prepare rejected virtual tables and unsafe view definitions.
        let mut lookup = self.prepare(
            "SELECT name, type, \"notnull\", pk, dflt_value
             FROM pragma_table_xinfo(?1, 'main') WHERE hidden <> 1 ORDER BY cid",
            0,
        )?;
        lookup.bind_text(1, name)?;
        let mut columns = Vec::new();
        let mut used_bytes = 0;
        while lookup.step()? {
            let column = StructureColumn {
                name: lookup.text(0).ok_or(ReadIssue::Unavailable)?,
                data_type: lookup.text(1).ok_or(ReadIssue::Unavailable)?,
                nullable: lookup.integer(2) == 0,
                primary_key: lookup.integer(3),
                default_value: lookup.text(4),
            };
            used_bytes += column.name.len()
                + column.data_type.len()
                + column.default_value.as_ref().map_or(0, String::len);
            if used_bytes > MAX_RESULT_BYTES || columns.len() >= MAX_COLUMNS {
                return Err(ReadIssue::TooLarge);
            }
            columns.push(column);
        }
        if kind == Kind::Table
            && columns
                .iter()
                .filter(|column| column.primary_key != 0)
                .count()
                == 1
        {
            let rowid_candidate = columns.iter_mut().find(|column| {
                column.primary_key == 1 && column.data_type.eq_ignore_ascii_case("INTEGER")
            });
            if let Some(column) = rowid_candidate {
                // A true INTEGER PRIMARY KEY aliases rowid and cannot store
                // NULL. The DESC and other indexed PK forms do not alias rowid.
                let mut index = self.prepare(
                    "SELECT 1 FROM pragma_index_list(?1, 'main') WHERE origin = 'pk' LIMIT 1",
                    0,
                )?;
                index.bind_text(1, name)?;
                if !index.step()? {
                    column.nullable = false;
                }
            }
        }
        Ok(columns)
    }

    fn read_rows(&self, query: &str) -> Result<ReadResults, ReadIssue> {
        let statement = self.prepare(query, sqlite::SQLITE_PREPARE_NO_VTAB)?;
        let count = statement.read_width()?;
        let columns = (0..count)
            .map(|index| statement.column(index))
            .collect::<Result<Vec<_>, _>>()?;
        self.collect_rows(statement, columns)
    }

    fn collect_rows(
        &self,
        mut statement: Statement<'_>,
        mut columns: Vec<ReadColumn>,
    ) -> Result<ReadResults, ReadIssue> {
        let mut rows = Vec::with_capacity(MAX_ROWS);
        let mut limited = false;
        let row_overhead =
            size_of::<Vec<Option<String>>>() + columns.len() * size_of::<Option<String>>();
        let mut used_bytes = columns
            .iter()
            .map(|column| column.name.len())
            .sum::<usize>();
        'rows: while statement.step()? {
            if rows.len() >= MAX_ROWS {
                limited = true;
                break;
            }
            used_bytes += row_overhead;
            if used_bytes > MAX_RESULT_BYTES {
                limited = true;
                break;
            }
            let mut row = Vec::with_capacity(columns.len());
            for (index, column) in columns.iter_mut().enumerate() {
                let index = index as c_int;
                let kind = statement.type_code(index);
                if column.data_type == "Value" {
                    column.data_type = Statement::value_type(kind);
                }
                let remaining = MAX_RESULT_BYTES - used_bytes;
                let value = match kind {
                    sqlite::SQLITE_NULL => {
                        row.push(None);
                        continue;
                    }
                    sqlite::SQLITE_BLOB => statement.blob(index, remaining),
                    _ => statement.read_text(index, remaining)?,
                };
                let Some(value) = value else {
                    limited = true;
                    break 'rows;
                };
                used_bytes += value.len();
                row.push(Some(value));
            }
            rows.push(row);
        }
        Ok(ReadResults {
            columns,
            rows,
            limited,
        })
    }
}

struct Statement<'connection> {
    raw: NonNull<sqlite::sqlite3_stmt>,
    connection: &'connection Connection,
}

impl Drop for Statement<'_> {
    fn drop(&mut self) {
        // The handle is private to this statement and never used after finalizing.
        unsafe { sqlite::sqlite3_finalize(self.raw.as_ptr()) };
    }
}

impl Statement<'_> {
    fn bind_text(&mut self, parameter: c_int, value: &str) -> Result<(), ReadIssue> {
        let bytes = c_int::try_from(value.len()).map_err(|_| ReadIssue::TooLarge)?;
        // SQLITE_TRANSIENT asks SQLite to copy the value before the borrow ends.
        let code = unsafe {
            sqlite::sqlite3_bind_text(
                self.raw.as_ptr(),
                parameter,
                value.as_ptr().cast(),
                bytes,
                sqlite::SQLITE_TRANSIENT(),
            )
        };
        self.connection.check_code(code)
    }

    fn step(&mut self) -> Result<bool, ReadIssue> {
        self.connection.control.check()?;
        // The connection and statement are both owned by this worker thread.
        match unsafe { sqlite::sqlite3_step(self.raw.as_ptr()) } {
            sqlite::SQLITE_ROW => Ok(true),
            sqlite::SQLITE_DONE => Ok(false),
            code => self.connection.check_code(code).map(|_| false),
        }
    }

    fn read_width(&self) -> Result<c_int, ReadIssue> {
        self.checked_width(0)
    }
    fn checked_width(&self, parameters: c_int) -> Result<c_int, ReadIssue> {
        let raw = self.raw.as_ptr();
        // Preparation has finished and the statement reports its result shape.
        unsafe {
            let count = sqlite::sqlite3_column_count(raw);
            if sqlite::sqlite3_stmt_readonly(raw) != 1
                || sqlite::sqlite3_stmt_isexplain(raw) != 0
                || sqlite::sqlite3_bind_parameter_count(raw) != parameters
                || count == 0
            {
                return Err(ReadIssue::Unsupported);
            }
            Ok(count)
        }
    }

    fn column(&self, index: c_int) -> Result<ReadColumn, ReadIssue> {
        // These SQLite-owned strings stay valid until statement finalization.
        let (name, data_type) = unsafe {
            (
                owned_label(sqlite::sqlite3_column_name(self.raw.as_ptr(), index)),
                owned_label(sqlite::sqlite3_column_decltype(self.raw.as_ptr(), index)),
            )
        };
        let name = name.ok_or(ReadIssue::TooLarge)?;
        let data_type = data_type.map_or("Value", |value| type_affinity(&value));
        Ok(ReadColumn { name, data_type })
    }

    fn completion_name(&self, index: c_int) -> Option<&str> {
        // The name comes from a prepared metadata shape. The caller never steps
        // this statement, so the borrowed SQLite label stays valid until drop.
        let name = unsafe { sqlite::sqlite3_column_name(self.raw.as_ptr(), index) };
        if name.is_null() {
            return None;
        }
        unsafe { CStr::from_ptr(name) }.to_str().ok()
    }

    fn type_code(&self, index: c_int) -> c_int {
        // Called only with a known column index while the row is valid.
        unsafe { sqlite::sqlite3_column_type(self.raw.as_ptr(), index) }
    }

    fn value_type(kind: c_int) -> &'static str {
        match kind {
            sqlite::SQLITE_INTEGER => "INTEGER",
            sqlite::SQLITE_FLOAT => "REAL",
            sqlite::SQLITE_TEXT => "TEXT",
            sqlite::SQLITE_BLOB => "BLOB",
            _ => "Value",
        }
    }

    fn integer(&self, index: c_int) -> i64 {
        // Metadata integer columns have been selected in a fixed query.
        unsafe { sqlite::sqlite3_column_int64(self.raw.as_ptr(), index) }
    }

    fn text(&self, index: c_int) -> Option<String> {
        if self.type_code(index) == sqlite::SQLITE_NULL {
            return None;
        }
        self.read_text(index, usize::MAX).ok().flatten()
    }

    // Only for a non-null column. None means it cannot fit on this page.
    fn read_text(&self, index: c_int, budget: usize) -> Result<Option<String>, ReadIssue> {
        let raw = self.raw.as_ptr();
        // Finish copying before stepping the statement or converting another value.
        let bytes = unsafe {
            let text = sqlite::sqlite3_column_text(raw, index);
            if text.is_null() {
                return Err(ReadIssue::Unavailable);
            }
            let len = sqlite::sqlite3_column_bytes(raw, index) as usize;
            if len > budget {
                return Ok(None);
            }
            std::slice::from_raw_parts(text, len)
        };
        if let Ok(valid) = std::str::from_utf8(bytes) {
            return Ok(Some(valid.to_owned()));
        }
        // Replacement characters can take more space than malformed input bytes.
        let mut text = String::with_capacity(bytes.len());
        for chunk in bytes.utf8_chunks() {
            let replace = !chunk.invalid().is_empty();
            if text.len()
                + chunk.valid().len()
                + usize::from(replace) * char::REPLACEMENT_CHARACTER.len_utf8()
                > budget
            {
                return Ok(None);
            }
            text.push_str(chunk.valid());
            if replace {
                text.push(char::REPLACEMENT_CHARACTER);
            }
        }
        Ok(Some(text))
    }

    fn blob(&self, index: c_int, budget: usize) -> Option<String> {
        const HEX: &[u8] = b"0123456789ABCDEF";
        let raw = self.raw.as_ptr();
        // Check the hex display size before allocating or formatting it.
        let length = unsafe { sqlite::sqlite3_column_bytes(raw, index) } as usize;
        let display_len = 3 + length * 2;
        if display_len > budget {
            return None;
        }
        // SQLite may return a null pointer for an empty BLOB. Render that as
        // X'' and keep it distinct from an empty string or a SQL NULL.
        if length == 0 {
            return Some("X''".to_owned());
        }
        let data = unsafe { sqlite::sqlite3_column_blob(raw, index) };
        if data.is_null() {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length) };
        let mut display = vec![b'\''; display_len];
        display[0] = b'X';
        let (pairs, _) = display[2..display_len - 1].as_chunks_mut::<2>();
        for (digits, &byte) in pairs.iter_mut().zip(bytes) {
            digits[0] = HEX[usize::from(byte >> 4)];
            digits[1] = HEX[usize::from(byte & 15)];
        }
        Some(String::from_utf8(display).expect("hex digits and quotes are ASCII"))
    }
}

fn type_affinity(declared: &str) -> &'static str {
    let declared = declared.to_ascii_uppercase();
    if declared.contains("INT") {
        "INTEGER"
    } else if ["CHAR", "CLOB", "TEXT"]
        .iter()
        .any(|name| declared.contains(name))
    {
        "TEXT"
    } else if declared.is_empty() || declared.contains("BLOB") {
        "BLOB"
    } else if ["REAL", "FLOA", "DOUB"]
        .iter()
        .any(|name| declared.contains(name))
    {
        "REAL"
    } else {
        "NUMERIC"
    }
}

unsafe fn owned_label(value: *const c_char) -> Option<String> {
    if value.is_null() {
        None
    } else {
        // The caller obtains this NUL-terminated string from SQLite.
        let bytes = unsafe { CStr::from_ptr(value) }.to_bytes();
        (bytes.len() <= 1024).then(|| String::from_utf8_lossy(bytes).into_owned())
    }
}

fn after_trivia(mut bytes: &[u8]) -> Option<&[u8]> {
    loop {
        let first = bytes
            .iter()
            .position(|byte| !byte.is_ascii_whitespace())
            .unwrap_or(bytes.len());
        bytes = &bytes[first..];
        if let Some(comment) = bytes.strip_prefix(b"--") {
            let end = comment
                .iter()
                .position(|byte| *byte == b'\n')
                .unwrap_or(comment.len());
            bytes = &comment[end..];
        } else if let Some(comment) = bytes.strip_prefix(b"/*") {
            let end = comment.windows(2).position(|pair| pair == b"*/")?;
            bytes = &comment[end + 2..];
        } else {
            return Some(bytes);
        }
    }
}

unsafe extern "C" fn progress_check(context: *mut c_void) -> c_int {
    // This is the boxed context registered on this worker's connection.
    let control = unsafe { &*context.cast::<ReadControl>() };
    control
        .callbacks
        .set(control.callbacks.get().saturating_add(1));
    c_int::from(control.check().is_err())
}

type Authorizer = unsafe extern "C" fn(
    *mut c_void,
    c_int,
    *const c_char,
    *const c_char,
    *const c_char,
    *const c_char,
) -> c_int;

unsafe extern "C" fn authorize_read(
    _: *mut c_void,
    operation: c_int,
    _: *const c_char,
    detail: *const c_char,
    database: *const c_char,
    _: *const c_char,
) -> c_int {
    let permitted = match operation {
        sqlite::SQLITE_SELECT | sqlite::SQLITE_RECURSIVE => true,
        sqlite::SQLITE_READ => {
            !database.is_null() && unsafe { CStr::from_ptr(database) }.to_bytes() == b"main"
        }
        sqlite::SQLITE_FUNCTION => {
            // SQLite supplies the function name as its second string argument.
            // Deny unknown built-ins and extension loaders before stepping.
            !detail.is_null() && safe_function(unsafe { CStr::from_ptr(detail) }.to_bytes())
        }
        _ => false,
    };
    if permitted {
        sqlite::SQLITE_OK
    } else {
        sqlite::SQLITE_DENY
    }
}

fn safe_function(name: &[u8]) -> bool {
    // Only built-ins without access to files/connections are eligible. Expensive
    // generators and formatting functions also stay outside this first slice.
    const SAFE: &[&[u8]] = &[
        b"abs",
        b"avg",
        b"char",
        b"coalesce",
        b"count",
        b"date",
        b"datetime",
        b"glob",
        b"hex",
        b"if",
        b"ifnull",
        b"iif",
        b"instr",
        b"julianday",
        b"length",
        b"like",
        b"likelihood",
        b"likely",
        b"lower",
        b"ltrim",
        b"max",
        b"min",
        b"nullif",
        b"octet_length",
        b"round",
        b"rtrim",
        b"sign",
        b"sqlite_version",
        b"strftime",
        b"substr",
        b"substring",
        b"sum",
        b"time",
        b"total",
        b"trim",
        b"typeof",
        b"unicode",
        b"unixepoch",
        b"unlikely",
        b"upper",
    ];
    SAFE.iter()
        .any(|function| name.eq_ignore_ascii_case(function))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf, sync::atomic::AtomicU64, thread};

    struct Fixture(PathBuf);

    impl Fixture {
        fn create(sql: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let directory = std::env::temp_dir().join(format!(
                "datastudio-live-read-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&directory).unwrap();
            let fixture = Self(directory);
            let filename = CString::new(fixture.filename()).unwrap();
            let sql = CString::new(sql).unwrap();
            let mut raw = ptr::null_mut();
            // This setup creates only the disposable file owned by this test.
            unsafe {
                assert_eq!(
                    sqlite::sqlite3_open_v2(
                        filename.as_ptr(),
                        &mut raw,
                        sqlite::SQLITE_OPEN_READWRITE | sqlite::SQLITE_OPEN_CREATE,
                        ptr::null(),
                    ),
                    sqlite::SQLITE_OK
                );
                let code =
                    sqlite::sqlite3_exec(raw, sql.as_ptr(), None, ptr::null_mut(), ptr::null_mut());
                sqlite::sqlite3_close(raw);
                assert_eq!(code, sqlite::SQLITE_OK);
            }
            fixture
        }

        fn filename(&self) -> String {
            self.0.join("test.sqlite").to_str().unwrap().to_owned()
        }

        fn open(&self, canceled: Arc<AtomicBool>) -> Connection {
            Connection::open(
                &self.filename(),
                self.identity(),
                ReadControl::new(canceled),
            )
            .unwrap()
        }

        fn identity(&self) -> FileIdentity {
            FileIdentity::at_path(Path::new(&self.filename()))
                .unwrap()
                .unwrap()
        }

        fn draft(&self) -> ProfileDraft {
            let mut draft = ProfileDraft::default();
            draft.select_engine(Engine::Sqlite);
            draft.live = true;
            draft.set(Field::File, self.filename());
            draft
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample() -> Fixture {
        Fixture::create(
            "CREATE TABLE \"Records \"\"Raw\"\"\" (
                 id INTEGER PRIMARY KEY,
                 memo TEXT DEFAULT 'ready',
                 data BLOB,
                 total REAL NOT NULL DEFAULT 2.5
             );
             INSERT INTO \"Records \"\"Raw\"\"\" VALUES (1, NULL, X'A082', 1.25), (2, '', X'', 2.5);
             CREATE VIEW sample AS SELECT id, memo FROM \"Records \"\"Raw\"\"\";",
        )
    }

    #[test]
    fn completion_reads_column_names_without_evaluating_rows_or_virtual_shapes() {
        let fixture = Fixture::create(
            "CREATE TABLE \"Work \"\"Items\"\"\" (id INTEGER, \"Line Count\" INTEGER);
             CREATE VIEW item_view AS SELECT id AS \"View ID\" FROM \"Work \"\"Items\"\"\";
             CREATE VIEW step_would_fail AS SELECT abs(-9223372036854775808) AS metadata_only;
             CREATE VIEW broken_view AS SELECT name FROM missing_table;
             CREATE VIRTUAL TABLE search USING fts5(content);
             CREATE VIEW virtual_view AS SELECT content FROM search;",
        );
        let connection = fixture.open(Arc::default());
        let columns = connection.completion_columns().unwrap();
        assert_eq!(
            columns
                .iter()
                .map(|column| (
                    column.namespace.as_str(),
                    column.relation.as_str(),
                    column.name.as_str()
                ))
                .collect::<Vec<_>>(),
            [
                ("main", "Work \"Items\"", "id"),
                ("main", "Work \"Items\"", "Line Count"),
                ("main", "item_view", "View ID"),
                ("main", "step_would_fail", "metadata_only"),
            ]
        );
    }

    #[test]
    fn completions_use_only_single_explicit_foreign_keys() {
        let f = Fixture::create(
            "CREATE TABLE p(id INTEGER PRIMARY KEY,a,b,UNIQUE(a,b));CREATE TABLE c(x REFERENCES p(id),y,z,w REFERENCES p,FOREIGN KEY(y,z) REFERENCES p(a,b));",
        );
        let cols = f.open(Arc::default()).completion_columns().unwrap();
        let refs = cols
            .iter()
            .filter_map(|c| c.references.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(refs, vec![&("p".to_string(), "id".to_string())]);
    }

    #[test]
    fn diagram_distinguishes_nullable_unique_and_partial_indexes() {
        let f = Fixture::create("CREATE TABLE p(id INTEGER PRIMARY KEY);
            CREATE TABLE c(x NOT NULL UNIQUE REFERENCES p(id),y REFERENCES p(id),z REFERENCES p(id));
            CREATE UNIQUE INDEX partial ON c(y) WHERE y>0;
            CREATE TABLE d(id INTEGER PRIMARY KEY REFERENCES p(id));");
        let cols = f.open(Arc::default()).completion_columns().unwrap();
        let flags = |name| {
            let k = &cols
                .iter()
                .find(|c| c.name == name && c.relation != "p")
                .unwrap()
                .keys[0];
            (k.optional, k.unique)
        };
        assert_eq!(flags("x"), (false, true));
        assert_eq!(flags("y"), (true, false));
        assert_eq!(flags("z"), (true, false));
        assert_eq!(flags("id"), (false, true));
    }

    #[test]
    fn diagram_matches_ordered_implicit_and_named_keys_without_inferring_lookalikes() {
        let f = Fixture::create(
            "CREATE TABLE Parent(a,b,PRIMARY KEY(b,a)); CREATE TABLE child(a,b,parent_id, FOREIGN KEY(a,b) REFERENCES parent, FOREIGN KEY(b,a) REFERENCES Parent(a,b)); CREATE TABLE unrelated(parent_id);",
        );
        let cols = f.open(Arc::default()).completion_columns().unwrap();
        let keys = cols.iter().flat_map(|c| &c.keys).collect::<Vec<_>>();
        assert_eq!(keys.len(), 2);
        assert!(keys.iter().all(|key| {
            key.pairs.len() == 2
                && key
                    .pairs
                    .iter()
                    .all(|&(i, j)| cols[i].relation == "child" && cols[j].primary)
        }));
        assert!(
            keys.iter()
                .any(|key| cols[key.pairs[0].0].name == "a" && cols[key.pairs[0].1].name == "b")
        );
    }

    #[test]
    fn sqlite_table_details_preserve_composite_key_order_and_link_targets() {
        let f = Fixture::create(
            "CREATE TABLE parent(a,b,PRIMARY KEY(b,a));CREATE TABLE child(a,b,label TEXT NOT NULL DEFAULT 'new', PRIMARY KEY(b,a), FOREIGN KEY(b,a) REFERENCES parent(b,a));CREATE UNIQUE INDEX by_label ON child(label);",
        );
        let details = f.open(Arc::default()).details("child").unwrap();
        let find = |role| details.items.iter().find(|x| x.role == role).unwrap();
        assert_eq!(find(Role::Key).hint, "(b, a)");
        assert_eq!(find(Role::Foreign).hint, "(b, a) → parent (b, a)");
        assert_eq!(find(Role::Required).hint, "TEXT = 'new'");
        assert_eq!(find(Role::Default).name, "label");
        assert!(
            details
                .items
                .iter()
                .any(|item| item.name == "by_label" && item.hint == "(label) UNIQUE")
        );
        assert!(f.open(Arc::default()).details("child' OR 1=1").is_err());
    }

    #[test]
    fn sqlite_live_read_retrieves_true_values_and_structure() {
        let fixture = sample();
        let db = fixture.open(Arc::default());
        let table = db.table("Records \"Raw\"", Kind::Table).unwrap();
        assert!(table.ddl.as_deref().unwrap().contains("CREATE TABLE"));
        assert_eq!(table.columns[0].name, "id");
        assert_eq!(table.columns[0].primary_key, 1);
        assert!(!table.columns[0].nullable);
        assert!(table.columns[1].nullable);
        assert_eq!(table.columns[1].default_value.as_deref(), Some("'ready'"));
        assert_eq!(table.columns[3].data_type, "REAL");
        assert!(!table.columns[3].nullable);
        let data = table.data.unwrap();
        assert_eq!(
            data.rows,
            vec![
                vec![
                    Some("1".into()),
                    None,
                    Some("X'A082'".into()),
                    Some("1.25".into())
                ],
                vec![
                    Some("2".into()),
                    Some("".into()),
                    Some("X''".into()),
                    Some("2.5".into())
                ],
            ]
        );
        assert!(!data.limited);

        let db = fixture.open(Arc::default());
        let view = db.table("sample", Kind::View).unwrap();
        assert_eq!(view.columns[1].name, "memo");
        let data = view.data.unwrap();
        assert_eq!(data.rows.len(), 2);
        assert_eq!(data.rows[0][1], None);
        assert_eq!(data.rows[1][1], Some(String::new()));

        let db = fixture.open(Arc::default());
        assert_eq!(
            db.table("sample", Kind::Table).unwrap_err(),
            ReadIssue::MissingObject
        );
    }

    #[test]
    fn sqlite_live_read_uses_the_native_single_statement_policy() {
        let fixture = sample();
        let db = fixture.open(Arc::default());
        let value = db
            .query("/* start */ WITH s AS (SELECT id FROM sample) SELECT COUNT(*) AS total FROM s; -- end")
            .unwrap();
        assert_eq!(value.columns[0].name, "total");
        assert_eq!(value.columns[0].data_type, "INTEGER");
        assert_eq!(value.rows, vec![vec![Some("2".into())]]);

        for denied in [
            "SELECT 1; SELECT 2",
            "SELECT 1; CREATE TABLE blocked (id INTEGER)",
            "WITH ids AS (SELECT id FROM sample) DELETE FROM \"Records \"\"Raw\"\"\"",
            "PRAGMA cache_size = -100",
            "ATTACH DATABASE ':memory:' AS other",
            "SELECT load_extension('unavailable-test-library')",
            "SELECT * FROM pragma_table_list",
            "EXPLAIN SELECT * FROM sample",
            "SELECT ?1",
        ] {
            assert!(db.query(denied).is_err(), "{denied}");
        }
        assert_eq!(
            db.query("SELECT id FROM sample ORDER BY id").unwrap().rows,
            vec![vec![Some("1".into())], vec![Some("2".into())]]
        );
    }

    #[test]
    fn sqlite_live_read_limits_rows_and_total_result_bytes() {
        let fixture = Fixture::create(
            "CREATE TABLE payloads (data BLOB);
             INSERT INTO payloads VALUES (zeroblob(600000)), (zeroblob(600000));",
        );
        let db = fixture.open(Arc::default());
        let result = db
            .query(
                "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n < 400)
                 SELECT n FROM seq",
            )
            .unwrap();
        assert_eq!(result.rows.len(), MAX_ROWS);
        assert!(result.limited);

        let result = db.query("SELECT data FROM payloads").unwrap();
        assert_eq!(result.rows.len(), 1);
        assert_eq!(result.rows[0][0].as_ref().unwrap().len(), 1_200_003);
        assert!(result.limited);
    }

    #[test]
    fn sqlite_blob_preview_accepts_exact_budget_and_skips_larger_values() {
        let fixture = sample();
        let db = fixture.open(Arc::default());
        let mut statement = db.prepare("SELECT X'00FF', X''", 0).unwrap();
        assert!(statement.step().unwrap());
        assert_eq!(statement.blob(0, 6), None);
        assert_eq!(statement.blob(0, 7).as_deref(), Some("X'00FF'"));
        assert_eq!(statement.blob(1, 2), None);
        assert_eq!(statement.blob(1, 3).as_deref(), Some("X''"));
    }

    #[test]
    fn sqlite_blob_display_matches_sqlite_hex_for_every_byte() {
        let digits: String = (u8::MIN..=u8::MAX)
            .map(|byte| format!("{byte:02X}"))
            .collect();
        let fixture = Fixture::create(&format!(
            "CREATE TABLE payloads(data BLOB); INSERT INTO payloads VALUES (X'{digits}')"
        ));
        let db = fixture.open(Arc::default());
        let result = db
            .query("SELECT data, hex(data) FROM main.payloads")
            .unwrap();
        let row = &result.rows[0];
        assert_eq!(row[1].as_deref(), Some(digits.as_str()));
        assert_eq!(row[0], Some(format!("X'{digits}'")));
    }

    #[test]
    fn text_budget_includes_utf8_replacement_and_preserves_embedded_nul() {
        let fixture = Fixture::create(
            "CREATE TABLE names(value TEXT); INSERT INTO names VALUES(CAST(X'6100FF' AS TEXT));",
        );
        let db = fixture.open(Arc::default());
        let mut statement = db.prepare("SELECT value FROM names", 0).unwrap();
        assert!(statement.step().unwrap());
        assert_eq!(statement.read_text(0, 4).unwrap(), None);
        assert_eq!(statement.read_text(0, 5).unwrap().as_deref(), Some("a\0�"));
    }

    #[test]
    #[ignore = "manual release timing, synthetic million-row SQLite table"]
    fn time_sqlite_first_page() {
        let fixture = Fixture::create(
            "CREATE TABLE records(id INTEGER PRIMARY KEY, label TEXT);
             WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i < 1000000)
             INSERT INTO records SELECT i, 'sample-' || i FROM seq;
             CREATE TABLE wide(value TEXT);
             INSERT INTO wide SELECT printf('%08192d', id) FROM records LIMIT 300;",
        );
        let db = fixture.open(Arc::default());
        for (label, sql) in [
            ("million-row", "SELECT id,label FROM records ORDER BY id"),
            ("wide-text", "SELECT value FROM wide"),
        ] {
            let mut times = Vec::new();
            for trial in 0..35 {
                let start = std::time::Instant::now();
                let page = db.query(sql).unwrap();
                let elapsed = start.elapsed();
                assert!(page.limited);
                if label == "million-row" {
                    assert_eq!(page.rows.len(), MAX_ROWS);
                } else {
                    assert_eq!(page.rows.len(), 254);
                }
                std::hint::black_box(page);
                if trial >= 5 {
                    times.push(elapsed);
                }
            }
            times.sort_unstable();
            println!(
                "{label}: 30 warm reads, median {:?}, p95 {:?}",
                (times[14] + times[15]) / 2,
                times[28]
            );
        }
    }

    #[test]
    #[ignore = "manual release timing of a bounded SQLite BLOB page"]
    fn time_sqlite_blob_page() {
        let fixture = Fixture::create(
            "CREATE TABLE payloads(data BLOB);
             INSERT INTO payloads VALUES (zeroblob(600000)), (zeroblob(600000));",
        );
        let db = fixture.open(Arc::default());
        let mut times = Vec::new();
        for sample in 0..35 {
            let start = std::time::Instant::now();
            let result = db.query("SELECT data FROM main.payloads").unwrap();
            let elapsed = start.elapsed();
            assert!(result.limited);
            assert_eq!(result.rows.len(), 1);
            assert_eq!(result.rows[0][0].as_ref().unwrap().len(), 1_200_003);
            std::hint::black_box(result);
            if sample >= 5 {
                times.push(elapsed);
            }
        }
        times.sort_unstable();
        println!(
            "SQLite BLOB page, 30 warm reads. Median {:?}, p95 {:?}.",
            (times[14] + times[15]) / 2,
            times[28]
        );
    }

    #[test]
    fn sqlite_live_read_keeps_structure_when_the_data_preview_is_too_large() {
        let fixture = Fixture::create(
            "CREATE TABLE payloads (data BLOB);
             INSERT INTO payloads VALUES (zeroblob(1100000));",
        );
        let db = fixture.open(Arc::default());
        let table = db.table("payloads", Kind::Table).unwrap();
        assert_eq!(table.columns[0].name, "data");
        assert_eq!(table.columns[0].data_type, "BLOB");
        assert_eq!(table.data.unwrap_err(), ReadIssue::TooLarge);
    }

    #[test]
    fn sqlite_live_read_halts_work_and_reports_cancellation() {
        let fixture = sample();
        let db = fixture.open(Arc::default());
        db.control.callbacks.set(MAX_PROGRESS_CALLBACKS - 1);
        let long_query = "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq)
                          SELECT sum(n) FROM seq";
        assert_eq!(db.query(long_query).unwrap_err(), ReadIssue::Timeout);

        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (stopped_tx, stopped_rx) = std::sync::mpsc::channel();
        let job = ReadJob::start(fixture.draft(), fixture.identity(), move |db| {
            started_tx.send(()).unwrap();
            while !db.control.canceled.load(Ordering::Relaxed) {
                thread::yield_now();
            }
            let result = db.query(long_query).unwrap_err();
            stopped_tx.send(result).unwrap();
            Ok(())
        })
        .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        drop(job);
        assert_eq!(
            stopped_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            ReadIssue::Canceled
        );
    }

    #[test]
    fn sqlite_live_read_never_creates_a_missing_file() {
        let fixture = sample();
        let missing = fixture.0.join("missing.sqlite");
        let error = Connection::open(
            missing.to_str().unwrap(),
            fixture.identity(),
            ReadControl::new(Arc::default()),
        )
        .err()
        .unwrap();
        assert_eq!(error, ReadIssue::ChangedFile);
        assert!(!missing.exists());
    }

    #[test]
    fn sqlite_live_read_requires_the_file_opened_by_the_catalog() {
        let fixture = sample();
        let replacement = sample();
        let db = fixture.open(Arc::default());
        let identity = fixture.identity();
        let filename = fixture.filename();
        fs::rename(&filename, fixture.0.join("original.sqlite")).unwrap();
        fs::copy(replacement.filename(), &filename).unwrap();

        assert_eq!(
            db.check_identity(Path::new(&filename), identity),
            Err(ReadIssue::ChangedFile)
        );
        assert_eq!(
            Connection::open(&filename, identity, ReadControl::new(Arc::default()))
                .err()
                .unwrap(),
            ReadIssue::ChangedFile,
        );
    }
}
