use super::MAX_FILE_BYTES;
use crate::desktop::storage::file::{publish_new, rename_new, stage_file};
use std::{
    fs::{self, File, Metadata, Permissions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

// A file may be open in multiple profiles. Recheck its saved version after taking the lock.
static FILE_MUTATION: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::desktop::workbench) struct TrashIdentity {
    device: u64,
    inode: u64,
    len: u64,
    modified: Option<std::time::SystemTime>,
}

#[cfg(unix)]
impl TrashIdentity {
    fn from_metadata(metadata: &Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            len: metadata.len(),
            modified: metadata.modified().ok(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop::workbench) struct TrashedQuery {
    pub original: PathBuf,
    pub trash: PathBuf,
    pub identity: TrashIdentity,
}

impl TrashedQuery {
    #[cfg(unix)]
    fn matches(&self, metadata: &Metadata) -> bool {
        metadata.is_file() && TrashIdentity::from_metadata(metadata) == self.identity
    }

    #[cfg(unix)]
    pub fn is_back_at_original_path(&self) -> io::Result<bool> {
        match fs::symlink_metadata(&self.original) {
            Ok(metadata) if self.matches(&metadata) => Ok(true),
            Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    #[cfg(unix)]
    pub fn restore(&self) -> io::Result<()> {
        let _lock = FILE_MUTATION
            .lock()
            .map_err(|_| io::Error::other("query file mutation was interrupted"))?;
        if self.is_back_at_original_path()? {
            return Ok(());
        }
        if !self.matches(&fs::symlink_metadata(&self.trash)?) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        rename_new(&self.trash, &self.original)
    }

    #[cfg(not(unix))]
    pub fn restore(&self) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn redo_delete(&self) -> io::Result<Option<Self>> {
        #[cfg(target_os = "macos")]
        return self.redo_delete_with(remove_from_folder);

        #[cfg(not(target_os = "macos"))]
        Err(io::ErrorKind::Unsupported.into())
    }

    #[cfg(any(target_os = "macos", all(test, unix)))]
    fn redo_delete_with<T>(
        &self,
        trash: impl FnOnce(&Path, &Metadata) -> io::Result<T>,
    ) -> io::Result<T> {
        let _lock = FILE_MUTATION
            .lock()
            .map_err(|_| io::Error::other("query file mutation was interrupted"))?;
        let metadata = fs::symlink_metadata(&self.original)?;
        if !self.matches(&metadata) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        trash(&self.original, &metadata)
    }
}

#[derive(Clone)]
pub(in crate::desktop::workbench) struct DiskQuery {
    pub path: PathBuf,
    bytes: Arc<[u8]>,
    metadata: Metadata,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::desktop::workbench) struct QueryPathStamp {
    folder: bool,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    created: Option<std::time::SystemTime>,
    modified: Option<std::time::SystemTime>,
    len: u64,
}

impl QueryPathStamp {
    fn read(metadata: &Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        let timestamp = |time: io::Result<std::time::SystemTime>| {
            time.ok().filter(|time| *time >= std::time::UNIX_EPOCH)
        };
        Self {
            folder: metadata.is_dir(),
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
            created: timestamp(metadata.created()),
            modified: timestamp(metadata.modified()),
            len: metadata.len(),
        }
    }

    fn same_item(self, other: Self) -> bool {
        #[cfg(unix)]
        if self.device != other.device || self.inode != other.inode {
            return false;
        }
        self.folder == other.folder && self.created == other.created
    }

    fn same_version(self, other: Self) -> bool {
        self.len == other.len && self.modified == other.modified
    }
}

#[derive(Clone)]
pub(in crate::desktop::workbench) struct QueryPath {
    path: PathBuf,
    stamp: QueryPathStamp,
    copied_contents: Option<Arc<[Self]>>,
}

impl QueryPath {
    pub fn read(path: PathBuf, folder: bool) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(&path)?;
        if path.canonicalize()? != path
            || (folder && !metadata.is_dir())
            || (!folder && !metadata.is_file())
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self::from_snapshot(
            path,
            QueryPathStamp::read(&metadata),
            None,
        ))
    }

    pub fn from_snapshot(
        path: PathBuf,
        stamp: QueryPathStamp,
        contents: Option<Vec<Self>>,
    ) -> Self {
        Self {
            path,
            stamp,
            copied_contents: contents.map(Arc::from),
        }
    }

    pub fn snapshot(&self) -> (QueryPathStamp, Option<&[Self]>) {
        (self.stamp, self.copied_contents.as_deref())
    }

    pub fn check_identity(&self) -> io::Result<()> {
        self.refresh_identity().map(|_| ())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_folder(&self) -> bool {
        self.stamp.folder
    }

    pub fn relocated(mut self, path: PathBuf) -> Self {
        if let Some(contents) = &mut self.copied_contents {
            for item in Arc::make_mut(contents) {
                let relative = item
                    .path
                    .strip_prefix(&self.path)
                    .expect("copied item is inside its top-level folder");
                item.path = path.join(relative);
            }
        }
        self.path = path;
        self
    }

    pub fn accept_saved_version(&mut self, old: &DiskQuery, saved: &DiskQuery) -> bool {
        if self.matches_save(old) {
            let previous = self.stamp;
            self.stamp = QueryPathStamp::read(&saved.metadata);
            return previous != self.stamp;
        }
        let mut changed = false;
        if let Some(items) = &mut self.copied_contents
            && items.iter().any(|item| item.matches_save(old))
        {
            for item in Arc::make_mut(items) {
                changed |= item.accept_saved_version(old, saved);
            }
        }
        changed
    }

    fn matches_save(&self, old: &DiskQuery) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if old.metadata.nlink() > 1 && self.path != old.path {
                return false;
            }
        }
        !self.is_folder() && self.stamp.same_item(QueryPathStamp::read(&old.metadata))
    }

    pub fn track_copy_contents(mut self, max_entries: usize) -> io::Result<Self> {
        self.copied_contents = Some(self.read_contents(max_entries)?.into());
        Ok(self)
    }

    fn read_contents(&self, limit: usize) -> io::Result<Vec<Self>> {
        let mut items = Vec::new();
        if self.is_folder() {
            Self::read_children(&self.path, limit, &mut items)?;
            items.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        }
        Ok(items)
    }

    fn read_children(path: &Path, limit: usize, items: &mut Vec<Self>) -> io::Result<()> {
        for entry in fs::read_dir(path)? {
            if items.len() >= limit {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let entry = entry?;
            let folder = entry.file_type()?.is_dir();
            let item = Self::read(entry.path(), folder)?;
            let path = item.path.clone();
            items.push(item);
            if folder {
                Self::read_children(&path, limit, items)?;
            }
        }
        Ok(())
    }

    fn check_copied_contents(&self) -> io::Result<()> {
        if let Some(expected) = &self.copied_contents {
            let current = self.read_contents(expected.len())?;
            if expected.len() != current.len()
                || expected.iter().zip(&current).any(|(before, now)| {
                    before.path != now.path
                        || !before.stamp.same_item(now.stamp)
                        || (!before.is_folder() && !before.stamp.same_version(now.stamp))
                })
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        Ok(())
    }

    pub fn refresh_identity(&self) -> io::Result<Self> {
        let mut current = Self::read(self.path.clone(), self.is_folder())?;
        if !self.stamp.same_item(current.stamp)
            || (self.copied_contents.is_some()
                && !self.is_folder()
                && !self.stamp.same_version(current.stamp))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        current.copied_contents = self.copied_contents.clone();
        Ok(current)
    }

    pub fn copy_saved_to(&self, destination: PathBuf) -> io::Result<()> {
        self.check(&[])?;
        let file = DiskQuery::open(&self.path)?;
        if !self.stamp.same_item(QueryPathStamp::read(&file.metadata)) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        file.text().map_err(|_| io::ErrorKind::InvalidData)?;
        file.unchanged()?;
        DiskQuery::publish_new(destination, file.bytes).map(|_| ())
    }

    fn check(&self, open_files: &[DiskQuery]) -> io::Result<Metadata> {
        let metadata = fs::symlink_metadata(&self.path)?;
        let stamp = QueryPathStamp::read(&metadata);
        if (!metadata.is_file() && !metadata.is_dir())
            || self.path.canonicalize()? != self.path
            || !self.stamp.same_item(stamp)
            || !self.stamp.same_version(stamp)
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.check_copied_contents()?;
        for file in open_files {
            file.unchanged()?;
        }
        Ok(metadata)
    }

    #[cfg(all(test, any(target_vendor = "apple", target_os = "linux")))]
    pub fn relocate(self, destination: &Path, open_files: &[DiskQuery]) -> io::Result<()> {
        Self::relocate_batch(&[(self, destination)], open_files).1
    }

    // The completed count is the prefix that was moved. Each rename is atomic, but
    // an external change can still cause a later rename to fail after preflight.
    pub fn relocate_batch(
        moves: &[(Self, &Path)],
        open_files: &[DiskQuery],
    ) -> (usize, io::Result<()>) {
        let mut completed = 0;
        let result = Self::apply_moves(moves, open_files, &mut completed, rename_new);
        (completed, result)
    }

    fn apply_moves(
        moves: &[(Self, &Path)],
        open_files: &[DiskQuery],
        completed: &mut usize,
        mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let _lock = FILE_MUTATION
            .lock()
            .map_err(|_| io::Error::other("query file mutation was interrupted"))?;
        for file in open_files {
            file.unchanged()?;
        }
        let mut parents = Vec::with_capacity(moves.len());
        for (source, destination) in moves {
            source.check(&[])?;
            if *destination == source.path {
                parents.push(None);
                continue;
            }
            let path = destination.parent().ok_or(io::ErrorKind::InvalidInput)?;
            if path.starts_with(&source.path) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let parent = Self::read(path.to_owned(), true)?;
            #[cfg(unix)]
            if parent.stamp.device != source.stamp.device {
                return Err(io::ErrorKind::CrossesDevices.into());
            }
            // Leave case-only renames of a single item to the filesystem.
            if moves.len() > 1 {
                match fs::symlink_metadata(destination) {
                    Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
            parents.push(Some(parent));
        }
        for ((source, destination), parent) in moves.iter().zip(parents) {
            if let Some(parent) = parent {
                if *completed > 0 {
                    for file in open_files
                        .iter()
                        .filter(|file| file.path.starts_with(&source.path))
                    {
                        file.unchanged()?;
                    }
                }
                source.check(&[])?;
                let current = Self::read(parent.path, true)?;
                if !parent.stamp.same_item(current.stamp) {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                rename(&source.path, destination)?;
            }
            *completed += 1;
        }
        Ok(())
    }

    pub fn trash_batch(copies: &[Self], open: &[DiskQuery]) -> (Vec<Option<Self>>, io::Result<()>) {
        #[cfg(target_os = "macos")]
        return Self::trash_batch_with(copies, open, remove_from_folder);

        #[cfg(not(target_os = "macos"))]
        {
            let _ = (copies, open);
            (Vec::new(), Err(io::ErrorKind::Unsupported.into()))
        }
    }

    #[cfg(any(target_os = "macos", all(test, unix)))]
    fn trash_batch_with(
        copies: &[Self],
        open: &[DiskQuery],
        mut trash: impl FnMut(&Path, &Metadata) -> io::Result<Option<TrashedQuery>>,
    ) -> (Vec<Option<Self>>, io::Result<()>) {
        let mut removed = Vec::new();
        let result = (|| {
            let _lock = FILE_MUTATION
                .lock()
                .map_err(|_| io::Error::other("query file mutation was interrupted"))?;
            for file in open {
                file.unchanged()?;
            }
            for source in copies {
                source.check(&[])?;
            }
            for source in copies {
                for file in open
                    .iter()
                    .filter(|file| file.path.starts_with(&source.path))
                {
                    file.unchanged()?;
                }
                let metadata = source.check(&[])?;
                let receipt = trash(&source.path, &metadata)?;
                removed.push(receipt.map(|receipt| source.clone().relocated(receipt.trash)));
            }
            Ok(())
        })();
        (removed, result)
    }
}

impl DiskQuery {
    pub fn open(path: &Path) -> io::Result<Self> {
        if !fs::metadata(path)?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let limit = MAX_FILE_BYTES as u64;
        if metadata.len() > limit {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        file.take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_FILE_BYTES {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        Ok(Self {
            path: path.to_owned(),
            bytes: bytes.into(),
            metadata,
        })
    }

    pub fn name(&self) -> String {
        self.path
            .file_name()
            .expect("query path has a filename")
            .to_string_lossy()
            .into_owned()
    }

    pub fn text(&self) -> Result<&str, &'static str> {
        if self.bytes.contains(&0) {
            return Err("Choose a UTF-8 text query file.");
        }
        let text =
            std::str::from_utf8(&self.bytes).map_err(|_| "Choose a UTF-8 text query file.")?;
        Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
    }

    pub(super) fn unchanged(&self) -> io::Result<Metadata> {
        let named = fs::symlink_metadata(&self.path)?;
        if !named.is_file() || !same_file(&self.metadata, &named) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let current = Self::open(&self.path)?;
        if !same_file(&named, &current.metadata) || current.bytes != self.bytes {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(current.metadata)
    }

    pub fn delete(&self) -> io::Result<Option<TrashedQuery>> {
        self.delete_with(remove_from_folder)
    }

    fn delete_with<T>(
        &self,
        remove: impl FnOnce(&Path, &Metadata) -> io::Result<T>,
    ) -> io::Result<T> {
        let _lock = FILE_MUTATION
            .lock()
            .map_err(|_| io::Error::other("query file mutation was interrupted"))?;
        let metadata = self.unchanged()?;
        remove(&self.path, &metadata)
    }

    pub fn save(mut self, text: String) -> io::Result<Self> {
        let _lock = FILE_MUTATION
            .lock()
            .map_err(|_| io::Error::other("query file lock was interrupted"))?;
        let metadata = self.unchanged()?;
        if metadata.permissions().readonly() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let bytes: Arc<[u8]> = if self.bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
            format!("\u{feff}{text}").into_bytes().into()
        } else {
            text.into_bytes().into()
        };
        if bytes.len() > MAX_FILE_BYTES {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        if bytes == self.bytes {
            return Ok(self);
        }
        self.metadata = publish(
            &self.path,
            &bytes,
            Some(metadata.permissions()),
            |staging| {
                self.unchanged()?;
                fs::rename(staging, &self.path)
            },
        )?;
        self.bytes = bytes;
        Ok(self)
    }

    pub fn save_new(path: PathBuf, text: String) -> io::Result<Self> {
        if text.len() > MAX_FILE_BYTES {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let bytes: Arc<[u8]> = text.into_bytes().into();
        Self::publish_new(path, bytes)
    }

    pub fn save_in_folder(folder: &Path, name: &str, text: String) -> io::Result<Self> {
        if text.len() > MAX_FILE_BYTES {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let bytes: Arc<[u8]> = text.into_bytes().into();
        for name in crate::desktop::storage::numbered_filenames(name)? {
            match Self::publish_new(folder.join(name), bytes.clone()) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                result => return result,
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    fn publish_new(path: PathBuf, bytes: Arc<[u8]>) -> io::Result<Self> {
        let metadata = publish(&path, &bytes, None, |staging| publish_new(staging, &path))?;
        Ok(Self {
            path,
            bytes,
            metadata,
        })
    }
}

fn same_file(before: &Metadata, after: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        before.dev() == after.dev() && before.ino() == after.ino()
    }
    #[cfg(not(unix))]
    {
        before.created().ok() == after.created().ok()
    }
}

pub(in crate::desktop::workbench) fn write_private_file(
    path: &Path,
    bytes: &[u8],
) -> io::Result<()> {
    publish(path, bytes, None, |staging| fs::rename(staging, path)).map(|_| ())
}

pub(in crate::desktop::workbench) fn write_connection_file(
    path: &Path,
    bytes: &[u8],
    replaces: bool,
    check: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    publish(path, bytes, None, |staging| {
        check()?;
        if replaces {
            fs::rename(staging, path)
        } else {
            publish_new(staging, path)
        }
    })
    .map(|_| ())
}

#[cfg(target_os = "macos")]
fn remove_from_folder(path: &Path, metadata: &Metadata) -> io::Result<Option<TrashedQuery>> {
    use objc2_foundation::{NSFileManager, NSURL};

    let url = NSURL::from_file_path(path).ok_or(io::ErrorKind::InvalidInput)?;
    let mut destination = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut destination))
        .map_err(|_| io::Error::other("could not move the query file to Trash"))?;
    Ok(destination
        .and_then(|url| url.to_file_path())
        .map(|trash| TrashedQuery {
            original: path.to_owned(),
            trash,
            identity: TrashIdentity::from_metadata(metadata),
        }))
}

#[cfg(not(target_os = "macos"))]
fn remove_from_folder(path: &Path, _: &Metadata) -> io::Result<Option<TrashedQuery>> {
    fs::remove_file(path)?;
    Ok(None)
}

fn publish(
    path: &Path,
    bytes: &[u8],
    permissions: Option<Permissions>,
    publish_file: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<Metadata> {
    stage_file(
        path,
        permissions,
        |file| file.write_all(bytes),
        publish_file,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn undo_copy_does_not_trash_a_folder_with_new_contents() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("datastudio-copy-contents-{}", std::process::id()));
        let copy = root.join("Reports");
        fs::create_dir_all(&copy).unwrap();
        fs::write(copy.join("daily.sql"), "SELECT 1;").unwrap();
        let snapshot = QueryPath::read(copy.clone(), true)
            .unwrap()
            .track_copy_contents(8)
            .unwrap();
        fs::write(copy.join(".new-data"), "added after the copy").unwrap();
        let (removed, result) = QueryPath::trash_batch_with(&[snapshot], &[], |_, _| {
            panic!("Trash must not be called if the folder contains unrelated files");
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(removed.is_empty());
        assert!(copy.join(".new-data").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn trash_validates_the_entire_review_and_reports_only_successful_moves() {
        let root = crate::desktop::storage::ConnectionFolder::create(
            &std::env::temp_dir(),
            "trash-batch-tests",
        )
        .unwrap();
        let first = root.path().join("first.sql");
        let second = root.path().join("second.sql");
        fs::write(&first, "first").unwrap();
        fs::write(&second, "second").unwrap();
        let mut snapshots = [
            QueryPath::read(first.clone(), false).unwrap(),
            QueryPath::read(second.clone(), false).unwrap(),
        ];
        fs::write(&second, "modified during review").unwrap();
        let (moved, result) = QueryPath::trash_batch_with(&snapshots, &[], |_, _| {
            panic!("Preflight must finish before the first move")
        });
        assert!(moved.is_empty());
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        snapshots[1] = QueryPath::read(second.clone(), false).unwrap();
        let (moved, result) = QueryPath::trash_batch_with(&snapshots, &[], |original, metadata| {
            if original == second {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let trash = root.path().join("receipt");
            fs::rename(original, &trash)?;
            Ok(Some(TrashedQuery {
                original: original.to_owned(),
                trash,
                identity: TrashIdentity::from_metadata(metadata),
            }))
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(moved.len(), 1);
        let receipt = moved[0].as_ref().unwrap();
        assert!(!first.exists());
        assert_eq!(fs::read(receipt.path()).unwrap(), b"first");
        assert_eq!(fs::read(&second).unwrap(), b"modified during review");
        fs::remove_dir_all(root.path()).unwrap();
    }

    #[test]
    fn manages_colliding_query_names_and_updates_the_same_file() {
        let temp =
            std::env::temp_dir().join(format!("datastudio-managed-query-{}", std::process::id()));
        fs::create_dir_all(&temp).unwrap();
        let original = temp.join("query.sql");
        fs::write(&original, "SELECT 1;").unwrap();
        let draft = DiskQuery::save_in_folder(&temp, "query.sql", "SELECT 2;".into()).unwrap();
        let new_path = temp.join("query-2.sql");
        assert_eq!(draft.path, new_path);
        assert_eq!(draft.save("SELECT 3;".into()).unwrap().path, new_path);
        assert_eq!(fs::read_to_string(&new_path).unwrap(), "SELECT 3;");
        assert_eq!(fs::read_to_string(&original).unwrap(), "SELECT 1;");
        assert_eq!(fs::read_dir(&temp).unwrap().count(), 2);
        assert!(DiskQuery::save_in_folder(&temp, "../query.sql", "SELECT 4;".into()).is_err());
        fs::remove_dir_all(&temp).unwrap();
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    #[test]
    fn moving_a_folder_keeps_open_file_identity_and_saves_under_the_new_path() {
        let temp = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("datastudio-folder-rename-{}", std::process::id()));
        let folder = temp.join("Reports");
        fs::create_dir_all(&folder).unwrap();
        let before = folder.join("weekly.sql");
        let mut opened = DiskQuery::save_new(before.clone(), "SELECT 1;".into()).unwrap();
        let moved = temp.join("Archive");
        QueryPath::read(folder.clone(), true)
            .unwrap()
            .relocate(&moved, std::slice::from_ref(&opened))
            .unwrap();
        opened.path = moved.join("weekly.sql");
        let saved = opened.save("SELECT 2;".into()).unwrap();
        assert_eq!(saved.path, temp.join("Archive/weekly.sql"));
        assert_eq!(fs::read_to_string(&saved.path).unwrap(), "SELECT 2;");
        assert!(!folder.exists());
        assert!(!before.exists());
        fs::remove_dir_all(temp).unwrap();
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    #[test]
    fn group_move_stops_at_a_late_collision_and_reports_what_moved() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("datastudio-partial-move-{}", std::process::id()));
        let target = root.join("Archive");
        fs::create_dir_all(&target).unwrap();
        let first = root.join("first.sql");
        let second = root.join("second.sql");
        fs::write(&first, "SELECT 1;").unwrap();
        fs::write(&second, "SELECT 2;").unwrap();
        let first_target = target.join("first.sql");
        let second_target = target.join("second.sql");
        let moves = [
            (
                QueryPath::read(first.clone(), false).unwrap(),
                first_target.as_path(),
            ),
            (
                QueryPath::read(second.clone(), false).unwrap(),
                second_target.as_path(),
            ),
        ];
        let mut completed = 0;
        let error = QueryPath::apply_moves(&moves, &[], &mut completed, |source, destination| {
            rename_new(source, destination)?;
            if source == first {
                fs::write(&second_target, "SELECT 3;")?;
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(completed, 1);
        assert!(!first.exists());
        assert_eq!(fs::read_to_string(first_target).unwrap(), "SELECT 1;");
        assert_eq!(fs::read_to_string(second).unwrap(), "SELECT 2;");
        assert_eq!(fs::read_to_string(second_target).unwrap(), "SELECT 3;");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    #[test]
    fn query_mutation_refuses_a_replacement_at_the_reviewed_path() {
        let root = std::env::temp_dir().canonicalize().unwrap();
        let folder = root.join(format!(
            "datastudio-query-path-review-{}",
            std::process::id()
        ));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("before.sql");
        fs::write(&path, "SELECT 1;").unwrap();
        let captured = QueryPath::read(path.clone(), false).unwrap();
        fs::rename(&path, folder.join("original.sql")).unwrap();
        fs::write(&path, "SELECT 2;").unwrap();
        assert_eq!(
            captured
                .relocate(&folder.join("after.sql"), &[])
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "SELECT 2;");
        assert!(!folder.join("after.sql").exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn restore_checks_identity_and_refuses_to_overwrite_the_destination() {
        let folder =
            std::env::temp_dir().join(format!("datastudio-restore-{}", std::process::id()));
        let trash = folder.join(".Trash");
        fs::create_dir_all(&trash).unwrap();
        let path = trash.join("check.sql");
        let original = folder.join("check.sql");
        fs::write(&path, "SELECT 43;").unwrap();
        let mut receipt = TrashedQuery {
            original: original.clone(),
            trash: path.clone(),
            identity: TrashIdentity::from_metadata(&fs::metadata(&path).unwrap()),
        };

        fs::write(&original, "SELECT 44;").unwrap();
        assert_eq!(
            receipt.restore().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(&original).unwrap(), "SELECT 44;");
        assert_eq!(fs::read_to_string(&path).unwrap(), "SELECT 43;");
        fs::remove_file(&original).unwrap();

        let identity = receipt.identity;
        receipt.identity.len += 1;
        assert_eq!(
            receipt.restore().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(!original.exists());

        receipt.identity = identity;
        receipt.restore().unwrap();
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(&original).unwrap(), "SELECT 43;");
        receipt.restore().unwrap();
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn redo_only_moves_the_restored_version_and_returns_a_fresh_receipt() {
        let folder = std::env::temp_dir().join(format!("datastudio-redo-{}", std::process::id()));
        let trash = folder.join(".Trash");
        fs::create_dir_all(&trash).unwrap();
        let original = folder.join("check.sql");
        let trashed = trash.join("check.sql");
        fs::write(&trashed, "SELECT 43;").unwrap();
        let receipt = TrashedQuery {
            original: original.clone(),
            trash: trashed.clone(),
            identity: TrashIdentity::from_metadata(&fs::metadata(&trashed).unwrap()),
        };
        receipt.restore().unwrap();
        let next_receipt = receipt
            .redo_delete_with(|path, metadata| {
                let next_trash = trash.join("check 2.sql");
                fs::rename(path, &next_trash)?;
                Ok(TrashedQuery {
                    original: path.to_owned(),
                    trash: next_trash,
                    identity: TrashIdentity::from_metadata(metadata),
                })
            })
            .unwrap();
        assert!(!original.exists());
        next_receipt.restore().unwrap();
        assert_eq!(fs::read_to_string(&original).unwrap(), "SELECT 43;");

        let replacement = folder.join("replacement.sql");
        fs::write(&replacement, "SELECT 44;").unwrap();
        fs::rename(replacement, &original).unwrap();
        let error = next_receipt
            .redo_delete_with(|_, _| -> io::Result<()> { panic!("must keep the replacement") })
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&original).unwrap(), "SELECT 44;");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn deletion_leaves_a_changed_file_in_place() {
        let folder = std::env::temp_dir().join(format!("datastudio-delete-{}", std::process::id()));
        let path = folder.join("check.sql");
        fs::create_dir(&folder).unwrap();
        fs::write(&path, "SELECT 42;").unwrap();
        let stale = DiskQuery::open(&path).unwrap();
        fs::write(&path, "SELECT 43;").unwrap();

        let error = stale
            .delete_with(|_, _| -> io::Result<()> { panic!("must not delete a changed file") })
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&path).unwrap(), "SELECT 43;");

        let current = DiskQuery::open(&path).unwrap();
        current
            .delete_with(|path, _| fs::remove_file(path))
            .unwrap();
        assert!(!path.exists());
        fs::remove_dir(&folder).unwrap();
    }
}
