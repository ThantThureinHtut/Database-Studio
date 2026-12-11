use super::{
    MAX_DEPTH, MAX_SCANNED, MovePlacement, QueryPath, QueryRelocation, depth_in, query_extension,
    relocate_tracked,
};
use crate::desktop::{storage::numbered_filenames, workbench::query_files::MAX_ENTRIES};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub(super) fn copy_on_disk(
    mut copies: Vec<QueryRelocation>,
    placement: &MovePlacement,
    claimed: &[PathBuf],
) -> (Vec<QueryPath>, io::Result<()>) {
    let mut copied = Vec::new();
    let result = (|| {
        let root = placement.workspace.query_dir()?;
        let into = &placement.into;
        let parent = QueryPath::read(into.clone(), true)?;
        let mut planned = HashSet::new();
        for copy in &mut copies {
            if copy.from == copy.to {
                let name = copy
                    .from
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or(io::ErrorKind::InvalidData)?;
                copy.to = numbered_copy(into, name, claimed, &planned)?;
            }
            if !available(&copy.to, claimed, &planned)? {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            planned.insert(copy.to.clone());
        }

        let stage = CopyStage::create(into)?;
        let mut budget = CopyBudget {
            scanned: MAX_SCANNED,
            entries: MAX_ENTRIES,
        };
        let mut publish = Vec::new();
        for (index, copy) in copies.iter().enumerate() {
            let staged = stage.path.join(index.to_string());
            let remaining_depth = MAX_DEPTH
                .checked_sub(depth_in(&copy.to, &root)?)
                .ok_or(io::ErrorKind::InvalidInput)?;
            budget.copy_entry(&copy.from, &staged, copy.folder, remaining_depth)?;
            publish.push((
                QueryPath::read(staged, copy.folder)?.track_copy_contents(MAX_ENTRIES)?,
                copy.to.as_path(),
            ));
        }
        parent.check_identity()?;
        let (completed, result) = relocate_tracked(publish, &[]);
        copied = completed;
        result
    })();
    (copied, result)
}

fn available(path: &Path, claimed: &[PathBuf], planned: &HashSet<PathBuf>) -> io::Result<bool> {
    if planned.contains(path) || claimed.iter().any(|entry| entry.starts_with(path)) {
        return Ok(false);
    }
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

fn numbered_copy(
    into: &Path,
    name: &str,
    claimed: &[PathBuf],
    planned: &HashSet<PathBuf>,
) -> io::Result<PathBuf> {
    for name in numbered_filenames(name)?.skip(1) {
        let path = into.join(name);
        if available(&path, claimed, planned)? {
            return Ok(path);
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

struct CopyBudget {
    scanned: usize,
    entries: usize,
}

impl CopyBudget {
    fn copy_entry(
        &mut self,
        from: &Path,
        to: &Path,
        folder: bool,
        levels: usize,
    ) -> io::Result<()> {
        self.entries = self
            .entries
            .checked_sub(1)
            .ok_or(io::ErrorKind::FileTooLarge)?;
        let source = QueryPath::read(from.to_owned(), folder)?;
        if !folder {
            return source.copy_saved_to(to.to_owned());
        }
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            self.scanned = self
                .scanned
                .checked_sub(1)
                .ok_or(io::ErrorKind::FileTooLarge)?;
            let entry = entry?;
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() || (kind.is_file() && query_extension(&path)) {
                let levels = levels.checked_sub(1).ok_or(io::ErrorKind::InvalidInput)?;
                self.copy_entry(&path, &to.join(name), kind.is_dir(), levels)?;
            }
        }
        source.check_identity()
    }
}

struct CopyStage {
    path: PathBuf,
    identity: QueryPath,
}

impl CopyStage {
    fn create(parent: &Path) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        for _ in 0..32 {
            let path = parent.join(format!(
                ".datastudio-copy-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match builder.create(&path) {
                Ok(()) => {
                    return Ok(Self {
                        identity: QueryPath::read(path.clone(), true)?,
                        path,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
}

impl Drop for CopyStage {
    fn drop(&mut self) {
        if self.identity.check_identity().is_ok() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(all(test, any(target_vendor = "apple", target_os = "linux")))]
mod tests {
    use super::*;
    use crate::desktop::{profile::Engine, storage::ConnectionFolder};

    #[test]
    fn copies_a_group_of_saved_queries_and_numbers_duplicates_in_place() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-copy-group").unwrap();
        let root = workspace.query_dir().unwrap();
        let reports = root.join("Reports");
        let query = root.join("alpha.sql");
        fs::create_dir(&reports).unwrap();
        fs::write(&query, "SELECT 1;").unwrap();
        fs::write(reports.join("daily.sql"), "\u{feff}SELECT 2;\r\n").unwrap();
        fs::write(reports.join(".hidden.sql"), "not in Explorer").unwrap();
        fs::write(reports.join("notes.md"), "not a query file").unwrap();
        std::os::unix::fs::symlink(&query, reports.join("linked.sql")).unwrap();
        fs::write(root.join("alpha-2.sql"), "SELECT 3;").unwrap();
        let placement = MovePlacement {
            profile: 0,
            engine: Engine::Postgres,
            workspace: workspace.clone(),
            into: root.clone(),
        };
        let copies = vec![
            QueryRelocation {
                from: query.clone(),
                to: query.clone(),
                folder: false,
            },
            QueryRelocation {
                from: reports.clone(),
                to: reports.clone(),
                folder: true,
            },
        ];
        let (copies, result) = copy_on_disk(copies, &placement, &[]);
        result.unwrap();
        assert_eq!(copies[0].path(), root.join("alpha-3.sql"));
        assert_eq!(copies[1].path(), root.join("Reports-2"));
        assert_eq!(fs::read_to_string(&query).unwrap(), "SELECT 1;");
        assert_eq!(fs::read_to_string(copies[0].path()).unwrap(), "SELECT 1;");
        assert_eq!(
            fs::read_to_string(copies[1].path().join("daily.sql")).unwrap(),
            "\u{feff}SELECT 2;\r\n"
        );
        assert_eq!(fs::read_dir(copies[1].path()).unwrap().count(), 1);
        assert!(reports.join("daily.sql").is_file());
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[test]
    fn copy_leaves_no_partial_files_when_a_source_fails_or_a_name_is_taken() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-copy-collision").unwrap();
        let root = workspace.query_dir().unwrap();
        let into = root.join("Archive");
        fs::create_dir(&into).unwrap();
        let first = root.join("alpha.sql");
        let second = root.join("beta.sql");
        fs::write(&first, "SELECT 1;").unwrap();
        fs::write(&second, [255]).unwrap();
        let placement = MovePlacement {
            profile: 0,
            engine: Engine::Postgres,
            workspace: workspace.clone(),
            into: into.clone(),
        };
        let entries = || {
            [first.clone(), second.clone()]
                .map(|from| QueryRelocation {
                    to: into.join(from.file_name().unwrap()),
                    from,
                    folder: false,
                })
                .into()
        };
        let (copies, result) = copy_on_disk(entries(), &placement, &[]);
        assert!(copies.is_empty());
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_dir(&into).unwrap().count(), 0);
        fs::write(&second, "SELECT 2;").unwrap();
        fs::write(into.join("beta.sql"), "SELECT 3;").unwrap();
        let (copies, result) = copy_on_disk(entries(), &placement, &[]);
        assert!(copies.is_empty());
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_dir(&into).unwrap().count(), 1);
        assert_eq!(
            fs::read_to_string(into.join("beta.sql")).unwrap(),
            "SELECT 3;"
        );
        fs::remove_dir_all(workspace.path()).unwrap();
    }
}
