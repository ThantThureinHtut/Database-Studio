use super::{
    ConnectionFolder, Engine, HISTORY_LIMIT, QueryPath, TransferAction, TransferHistory,
    TransferItem, TransferStep,
};
use crate::desktop::workbench::{
    query::{QueryPathStamp, check_extension},
    query_files::{MAX_DEPTH, MAX_ENTRIES},
    session::{LocalPath, engine_named},
};
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    collections::VecDeque,
    path::{Component, Path, PathBuf},
};

const VERSION: u8 = 1;
const MAX_STACK_BYTES: usize = 384 * 1024;
const MAX_PATH_BYTES: usize = 4096;

#[derive(Serialize, Deserialize)]
pub(in crate::desktop::workbench) struct SavedTransferHistory {
    version: u8,
    undo: Vec<SavedStep>,
    redo: Vec<SavedStep>,
}

#[derive(Serialize, Deserialize)]
struct SavedStep {
    id: u64,
    engine: String,
    action: TransferAction,
    items: Vec<SavedItem>,
}

#[derive(Serialize, Deserialize)]
struct SavedItem {
    current: Location,
    destination: Location,
    stamp: QueryPathStamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    external_parent: Option<QueryPathStamp>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    restore_console: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    contents: Option<Vec<(PathText, QueryPathStamp)>>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Location {
    Queries(PathText),
    Absolute(PathText),
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum PathText {
    Text(String),
    Native(LocalPath),
}

impl PathText {
    fn capture(path: &Path) -> Self {
        path.to_str().map_or_else(
            || Self::Native(LocalPath::from_path(path)),
            |text| Self::Text(text.to_owned()),
        )
    }

    fn path(self, absolute: bool) -> Option<PathBuf> {
        let path = match self {
            Self::Text(text) => PathBuf::from(text),
            Self::Native(path) => path.into_path(),
        };
        let bytes = path.as_os_str().as_encoded_bytes();
        (path.is_absolute() == absolute
            && path.file_name().is_some()
            && bytes.len() <= MAX_PATH_BYTES
            && !bytes.contains(&0)
            && path.components().all(|part| match part {
                Component::Normal(_) => true,
                Component::RootDir | Component::Prefix(_) => absolute,
                _ => false,
            }))
        .then_some(path)
    }
}

impl Location {
    fn capture(path: &Path, root: Option<&Path>) -> Self {
        match root.and_then(|root| path.strip_prefix(root).ok()) {
            Some(relative) => Self::Queries(PathText::capture(relative)),
            None => Self::Absolute(PathText::capture(path)),
        }
    }

    fn path(self, root: Option<&Path>) -> Option<PathBuf> {
        match self {
            Self::Queries(relative) => Some(root?.join(relative.path(false)?)),
            Self::Absolute(path) => path.path(true).filter(|path| !in_root(path, root)),
        }
    }
}

impl SavedTransferHistory {
    pub fn deserialize_optional<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Self>, D::Error> {
        let value = Option::<serde_json::Value>::deserialize(deserializer)?;
        Ok(value.and_then(|value| serde_json::from_value(value).ok()))
    }

    pub fn restore(self, workspace: Option<&ConnectionFolder>) -> TransferHistory {
        self.restore_at(workspace, std::env::home_dir().as_deref())
    }

    pub fn trim(&mut self) -> bool {
        for stack in [&mut self.undo, &mut self.redo] {
            stack.drain(..stack.len().div_ceil(2));
        }
        self.undo.is_empty() && self.redo.is_empty()
    }

    fn restore_at(
        self,
        workspace: Option<&ConnectionFolder>,
        home: Option<&Path>,
    ) -> TransferHistory {
        if self.version != VERSION {
            return TransferHistory::default();
        }
        let root = workspace.map(|folder| folder.path().join("queries"));
        let undo = Self::restore_stack(self.undo, workspace, root.as_deref(), false, home);
        let redo = Self::restore_stack(self.redo, workspace, root.as_deref(), true, home);
        let next = undo
            .iter()
            .chain(&redo)
            .map(|step| step.id)
            .max()
            .unwrap_or_default();
        TransferHistory { next, undo, redo }
    }

    fn restore_stack(
        steps: Vec<SavedStep>,
        workspace: Option<&ConnectionFolder>,
        root: Option<&Path>,
        redo: bool,
        home: Option<&Path>,
    ) -> VecDeque<TransferStep> {
        let mut restored = VecDeque::new();
        let mut budget = MAX_STACK_BYTES;
        for saved in steps.into_iter().rev().take(HISTORY_LIMIT) {
            let Some(step) = saved.restore(workspace, root, redo, home) else {
                break;
            };
            let Some(left) = budget.checked_sub(step_size(&step, root)) else {
                break;
            };
            if restored.front().is_some_and(|previous: &TransferStep| {
                if redo {
                    previous.id >= step.id
                } else {
                    previous.id <= step.id
                }
            }) {
                break;
            }
            budget = left;
            restored.push_front(step);
        }
        restored
    }
}

impl TransferHistory {
    pub fn capture(&self, workspace: Option<&ConnectionFolder>) -> Option<SavedTransferHistory> {
        let root = workspace.map(|folder| folder.path().join("queries"));
        let undo = Self::capture_stack(&self.undo, workspace, root.as_deref());
        let redo = Self::capture_stack(&self.redo, workspace, root.as_deref());
        if undo.is_empty() && redo.is_empty() {
            return None;
        }
        Some(SavedTransferHistory {
            version: VERSION,
            undo,
            redo,
        })
    }

    fn capture_stack(
        steps: &VecDeque<TransferStep>,
        workspace: Option<&ConnectionFolder>,
        root: Option<&Path>,
    ) -> Vec<SavedStep> {
        let mut result = Vec::new();
        let mut budget = MAX_STACK_BYTES;
        for step in steps
            .iter()
            .rev()
            .filter(|step| step.workspace.as_ref() == workspace)
        {
            let Some(left) = budget.checked_sub(step_size(step, root)) else {
                break;
            };
            budget = left;
            result.push(SavedStep::capture(step, root));
        }
        result.reverse();
        result
    }
}

// Bound each stack before building its JSON. Common UTF-8 paths are stored as strings.
fn step_size(step: &TransferStep, root: Option<&Path>) -> usize {
    128 + step
        .items
        .iter()
        .map(|item| {
            let path = item.current.path();
            let contents = item.current.snapshot().1.unwrap_or_default();
            416 + path_size(
                root.and_then(|root| path.strip_prefix(root).ok())
                    .unwrap_or(path),
            ) + path_size(
                root.and_then(|root| item.destination.strip_prefix(root).ok())
                    .unwrap_or(&item.destination),
            ) + contents
                .iter()
                .map(|entry| {
                    192 + path_size(entry.path().strip_prefix(path).unwrap_or(entry.path()))
                })
                .sum::<usize>()
        })
        .sum::<usize>()
}

fn path_size(path: &Path) -> usize {
    // A native path serializes each code unit as a number. A text path can contain escaped characters.
    path.as_os_str().as_encoded_bytes().len() * if path.to_str().is_some() { 2 } else { 4 }
}

impl SavedStep {
    fn capture(step: &TransferStep, root: Option<&Path>) -> Self {
        Self {
            id: step.id,
            engine: step.engine.name().to_owned(),
            action: step.action,
            items: step
                .items
                .iter()
                .map(|item| {
                    let path = item.current.path();
                    let (stamp, contents) = item.current.snapshot();
                    SavedItem {
                        current: Location::capture(path, root),
                        destination: Location::capture(&item.destination, root),
                        stamp,
                        external_parent: item
                            .external_parent
                            .as_ref()
                            .map(|parent| parent.snapshot().0),
                        restore_console: item.restore_console,
                        contents: contents.map(|contents| {
                            contents
                                .iter()
                                .map(|child| {
                                    let relative = child
                                        .path()
                                        .strip_prefix(path)
                                        .expect("tracked child inside copied folder");
                                    (PathText::capture(relative), child.snapshot().0)
                                })
                                .collect()
                        }),
                    }
                })
                .collect(),
        }
    }

    fn restore(
        self,
        workspace: Option<&ConnectionFolder>,
        root: Option<&Path>,
        redo: bool,
        home: Option<&Path>,
    ) -> Option<TransferStep> {
        let engine = engine_named(&self.engine)?;
        let action = self.action;
        if self.id == 0
            || self.id > i64::MAX as u64
            || self.items.is_empty()
            || self.items.len() > MAX_ENTRIES
            || (action == TransferAction::Rename && self.items.len() != 1)
            || (workspace.is_none()
                && !matches!(
                    action,
                    TransferAction::RestoreDeleted | TransferAction::DeleteAgain
                ))
            || matches!(
                (redo, action),
                (
                    false,
                    TransferAction::RestoreCopies | TransferAction::DeleteAgain
                ) | (
                    true,
                    TransferAction::RemoveCopies | TransferAction::RestoreDeleted
                )
            )
        {
            return None;
        }
        let mut descendants = MAX_ENTRIES;
        let items: Vec<_> = self
            .items
            .into_iter()
            .map(|item| item.restore(root, engine, action, &mut descendants, home))
            .collect::<Option<_>>()?;
        for (index, item) in items.iter().enumerate() {
            if items[..index].iter().any(|other| {
                overlaps(item.current.path(), other.current.path())
                    || overlaps(&item.destination, &other.destination)
            }) || (action.relocates_visible_items()
                && items
                    .iter()
                    .any(|other| overlaps(item.current.path(), &other.destination)))
            {
                return None;
            }
        }
        Some(TransferStep {
            id: self.id,
            action,
            items,
            workspace: workspace.cloned(),
            engine,
        })
    }
}

impl SavedItem {
    fn restore(
        self,
        root: Option<&Path>,
        engine: Engine,
        action: TransferAction,
        descendants: &mut usize,
        home: Option<&Path>,
    ) -> Option<TransferItem> {
        let path = self.current.path(root)?;
        let destination = self.destination.path(root)?;
        let contents = match self.contents {
            Some(contents) => {
                *descendants = descendants.checked_sub(contents.len())?;
                let mut contents = contents
                    .into_iter()
                    .map(|(name, stamp)| {
                        let relative = name.path(false)?;
                        (matches!(
                            action,
                            TransferAction::RestoreDeleted | TransferAction::DeleteAgain
                        ) || relative.components().count() < MAX_DEPTH)
                            .then(|| QueryPath::from_snapshot(path.join(relative), stamp, None))
                    })
                    .collect::<Option<Vec<_>>>()?;
                contents.sort_unstable_by(|a, b| a.path().cmp(b.path()));
                if contents
                    .windows(2)
                    .any(|pair| pair[0].path() == pair[1].path())
                {
                    return None;
                }
                Some(contents)
            }
            None => None,
        };
        let tracks_contents = contents.is_some();
        let current = QueryPath::from_snapshot(path, self.stamp, contents);
        let visible = |path: &Path| {
            managed_path(root, path)
                && (current.is_folder() || check_extension(path, engine).is_ok())
        };
        let (external, extra) = {
            let mut paths = [current.path(), destination.as_path()]
                .into_iter()
                .filter(|path| !in_root(path, root));
            (paths.next(), paths.next())
        };
        let destination_is_external = !in_root(&destination, root);
        let external_target = match action {
            TransferAction::Move if extra.is_none() => external,
            TransferAction::Rename if destination_is_external => Some(destination.as_path()),
            TransferAction::RestoreDeleted | TransferAction::DeleteAgain
                if destination_is_external =>
            {
                Some(destination.as_path())
            }
            _ => None,
        };
        let external_parent = match (external_target, self.external_parent) {
            (Some(path), Some(stamp)) => {
                let parent = QueryPath::from_snapshot(path.parent()?.to_owned(), stamp, None);
                if !parent.is_folder() {
                    return None;
                }
                Some(parent)
            }
            (None, None) => None,
            _ => return None,
        };
        let allowed_destination = visible(&destination)
            || (external_parent.is_some()
                && !current.is_folder()
                && check_extension(&destination, engine).is_ok());
        let valid = match action {
            TransferAction::Move => {
                !tracks_contents
                    && current.path() != destination
                    && if external_parent.is_some() {
                        !current.is_folder()
                            && current.path().file_name() == destination.file_name()
                            && (visible(current.path()) || visible(&destination))
                    } else {
                        visible(current.path()) && visible(&destination)
                    }
            }
            TransferAction::Rename => {
                !tracks_contents
                    && current.path() != destination
                    && current.path().parent() == destination.parent()
                    && allowed_destination
                    && (visible(current.path())
                        || (external_parent.is_some()
                            && check_extension(current.path(), engine).is_ok()))
            }
            TransferAction::RemoveCopies => {
                tracks_contents && current.path() == destination && visible(&destination)
            }
            TransferAction::RestoreCopies | TransferAction::RestoreDeleted => {
                (action == TransferAction::RestoreDeleted || tracks_contents)
                    && allowed_destination
                    && !in_root(current.path(), root)
                    && trash_location(current.path(), home)
            }
            TransferAction::DeleteAgain => {
                tracks_contents && current.path() == destination && allowed_destination
            }
        };
        (valid
            && (!self.restore_console
                || (!current.is_folder()
                    && matches!(
                        action,
                        TransferAction::RestoreDeleted | TransferAction::DeleteAgain
                    )))
            && (current.is_folder()
                || current
                    .snapshot()
                    .1
                    .is_none_or(|contents| contents.is_empty())))
        .then_some(TransferItem {
            current,
            destination,
            external_parent,
            restore_console: self.restore_console,
        })
    }
}

fn trash_location(path: &Path, home: Option<&Path>) -> bool {
    path.parent().is_some_and(|parent| {
        if home.is_some_and(|home| parent == home.join(".Trash")) {
            return true;
        }
        let Ok(relative) = parent.strip_prefix("/Volumes") else {
            return false;
        };
        let mut parts = relative.components();
        matches!(parts.next(), Some(Component::Normal(_)))
            && parts
                .next()
                .is_some_and(|part| part.as_os_str() == ".Trashes")
            && parts.next().is_some_and(|part| {
                part.as_os_str()
                    .as_encoded_bytes()
                    .iter()
                    .all(u8::is_ascii_digit)
            })
            && parts.next().is_none()
    })
}

fn overlaps(first: &Path, second: &Path) -> bool {
    first.starts_with(second) || second.starts_with(first)
}

fn in_root(path: &Path, root: Option<&Path>) -> bool {
    root.is_some_and(|root| path.starts_with(root))
}

fn managed_path(root: Option<&Path>, path: &Path) -> bool {
    root.and_then(|root| path.strip_prefix(root).ok())
        .is_some_and(|relative| {
            (1..=MAX_DEPTH).contains(&relative.components().count())
                && relative
                    .components()
                    .all(|part| !part.as_os_str().as_encoded_bytes().starts_with(b"."))
        })
}

#[cfg(all(test, any(target_vendor = "apple", target_os = "linux")))]
mod tests {
    use super::{
        ConnectionFolder, Engine, Location, PathText, QueryPath, SavedItem, SavedTransferHistory,
        TransferAction, TransferHistory, TransferItem, TransferStep,
    };
    use std::{fs, path::Path};

    fn serialized_history(
        history: &TransferHistory,
        workspace: &ConnectionFolder,
    ) -> SavedTransferHistory {
        let bytes = serde_json::to_vec(&history.capture(Some(workspace)).unwrap()).unwrap();
        serde_json::from_slice::<SavedTransferHistory>(&bytes).unwrap()
    }

    #[test]
    fn both_stacks_keep_their_order_and_missing_historical_paths_after_reopen() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-reopen-history").unwrap();
        let root = workspace.query_dir().unwrap();
        for dir in ["Reports", "Archive", "Current"] {
            fs::create_dir(root.join(dir)).unwrap();
        }
        let reports = root.join("Reports/query.sql");
        let archive = root.join("Archive/query.sql");
        let current = root.join("Current/query.sql");
        fs::write(&current, "SELECT 1;").unwrap();
        let captured = QueryPath::read(current.clone(), false).unwrap();
        let mut history = TransferHistory::default();
        for (path, destination) in [(&archive, &reports), (&current, &archive)] {
            history.record(TransferStep {
                id: 0,
                workspace: Some(workspace.clone()),
                engine: Engine::Postgres,
                action: TransferAction::Move,
                items: vec![TransferItem {
                    current: captured.clone().relocated(path.clone()),
                    destination: destination.clone(),
                    external_parent: None,
                    restore_console: false,
                }],
            });
        }
        assert!(!archive.exists());
        let mut history = serialized_history(&history, &workspace).restore(Some(&workspace));
        assert_eq!(history.undo.len(), 2);
        let step = history.undo.back().unwrap();
        let (moved, outcome) = step.replay(&[]);
        outcome.unwrap();
        history.complete(false, 1, step.inverse(moved));
        let history = serialized_history(&history, &workspace).restore(Some(&workspace));
        assert_eq!(history.undo.len(), 1);
        assert_eq!(history.redo.len(), 1);
        assert_eq!(history.undo.back().unwrap().items[0].destination, reports);
        let (moved, outcome) = history.redo.back().unwrap().replay(&[]);
        outcome.unwrap();
        assert_eq!(moved.len(), 1);
        assert_eq!(fs::read_to_string(current).unwrap(), "SELECT 1;");
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[test]
    fn restored_copy_receipt_keeps_its_manifest_and_rejects_added_files() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-reopen-copy").unwrap();
        let root = workspace.query_dir().unwrap();
        let trash = workspace.path().join(".Trash");
        let target = root.join("Reports");
        let removed = trash.join("Reports 2");
        fs::create_dir(&trash).unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(target.join("daily.sql"), "SELECT 1;").unwrap();
        let tracked = QueryPath::read(target.clone(), true)
            .unwrap()
            .track_copy_contents(8)
            .unwrap();
        fs::rename(&target, &removed).unwrap();
        let mut history = TransferHistory::default();
        history.push(
            true,
            TransferStep {
                id: 1,
                workspace: Some(workspace.clone()),
                engine: Engine::Postgres,
                action: TransferAction::RestoreCopies,
                items: vec![TransferItem {
                    current: tracked.relocated(removed.clone()),
                    destination: target.clone(),
                    external_parent: None,
                    restore_console: false,
                }],
            },
        );
        let history = serialized_history(&history, &workspace)
            .restore_at(Some(&workspace), Some(workspace.path()));
        let redo = history.redo.back().unwrap();
        fs::write(removed.join("unexpected.sql"), "SELECT 2;").unwrap();
        let (files, outcome) = redo.replay(&[]);
        assert!(files.is_empty());
        assert_eq!(outcome.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        assert!(!target.exists());
        fs::remove_file(removed.join("unexpected.sql")).unwrap();
        let (files, outcome) = redo.replay(&[]);
        outcome.unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(
            fs::read_to_string(target.join("daily.sql")).unwrap(),
            "SELECT 1;"
        );
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[test]
    fn deletion_and_rename_share_the_same_history_after_reopen() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-delete-reopen").unwrap();
        let root = workspace.query_dir().unwrap();
        let original = root.join("Reports");
        let renamed = root.join("Saved Reports");
        let trash = workspace.path().join(".Trash");
        let trashed = trash.join("Saved Reports");
        fs::create_dir(&trash).unwrap();
        fs::create_dir(&renamed).unwrap();
        fs::write(renamed.join("daily.sql"), "SELECT 1;").unwrap();
        fs::write(renamed.join(".notes"), "keep with the folder").unwrap();
        let current = QueryPath::read(renamed.clone(), true).unwrap();
        let deleted = current.clone().track_copy_contents(16).unwrap();
        fs::rename(&renamed, &trashed).unwrap();
        let mut history = TransferHistory::default();
        for (action, current, destination) in [
            (TransferAction::Rename, current, original.clone()),
            (
                TransferAction::RestoreDeleted,
                deleted.relocated(trashed),
                renamed.clone(),
            ),
        ] {
            history.record(TransferStep {
                id: 0,
                workspace: Some(workspace.clone()),
                engine: Engine::Postgres,
                action,
                items: vec![TransferItem {
                    current,
                    destination,
                    external_parent: None,
                    restore_console: false,
                }],
            });
        }
        let mut history = serialized_history(&history, &workspace)
            .restore_at(Some(&workspace), Some(workspace.path()));
        for label in ["Undo Delete", "Undo Rename"] {
            let step = history.undo.back().unwrap();
            assert_eq!(step.label(false), label);
            let (paths, result) = step.replay(&[]);
            result.unwrap();
            history.complete(false, 1, step.inverse(paths));
        }
        assert!(original.join(".notes").is_file());
        let mut history = serialized_history(&history, &workspace).restore(Some(&workspace));
        let step = history.redo.back().unwrap();
        assert_eq!(step.label(true), "Redo Rename");
        let (paths, result) = step.replay(&[]);
        result.unwrap();
        history.complete(true, 1, step.inverse(paths));
        let step = history.redo.back().unwrap();
        assert_eq!(step.label(true), "Redo Delete");
        fs::write(renamed.join("later.sql"), "SELECT 2;").unwrap();
        let (removed, result) = step.replay(&[]);
        assert!(removed.is_empty());
        #[cfg(target_os = "macos")]
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        #[cfg(not(target_os = "macos"))]
        assert!(result.is_err());
        assert!(renamed.join("later.sql").is_file());
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[test]
    fn group_trash_survives_restart_conflict_and_undo_for_imported_or_managed_files() {
        let fixture =
            ConnectionFolder::create(&std::env::temp_dir(), "group-trash-history").unwrap();
        let trash = fixture.path().join(".Trash");
        fs::create_dir(&trash).unwrap();
        for workspace in [Some(&fixture), None] {
            let parent =
                workspace.map_or_else(|| fixture.path().to_owned(), |w| w.query_dir().unwrap());
            let mut items = Vec::new();
            for name in ["first.sql", "second.sql"] {
                let original = parent.join(name);
                let removed = trash.join(name);
                fs::write(&original, name).unwrap();
                let snapshot = QueryPath::read(original.clone(), false)
                    .unwrap()
                    .track_copy_contents(0)
                    .unwrap();
                fs::rename(&original, &removed).unwrap();
                items.push(TransferItem {
                    current: snapshot.relocated(removed),
                    destination: original,
                    external_parent: workspace
                        .is_none()
                        .then(|| QueryPath::read(parent.clone(), true).unwrap()),
                    restore_console: false,
                });
            }
            let mut history = TransferHistory::default();
            history.record(TransferStep {
                id: 0,
                action: TransferAction::RestoreDeleted,
                workspace: workspace.cloned(),
                engine: Engine::Postgres,
                items,
            });
            let saved = serde_json::to_vec(&history.capture(workspace).unwrap()).unwrap();
            let mut restored = serde_json::from_slice::<SavedTransferHistory>(&saved)
                .unwrap()
                .restore_at(workspace, Some(fixture.path()));
            let step = restored.undo.back().unwrap();
            let conflict = parent.join("second.sql");
            fs::write(&conflict, "keep this file").unwrap();
            let (done, result) = step.replay(&[]);
            assert_eq!(
                result.unwrap_err().kind(),
                std::io::ErrorKind::AlreadyExists
            );
            assert!(done.is_empty());
            assert!(!parent.join("first.sql").exists());
            assert_eq!(fs::read(&conflict).unwrap(), b"keep this file");
            fs::remove_file(conflict).unwrap();
            let (done, result) = step.replay(&[]);
            result.unwrap();
            assert_eq!(done.len(), 2);
            restored.complete(false, done.len(), step.inverse(done));
            assert!(restored.undo.is_empty());
            let redo = restored
                .capture(workspace)
                .unwrap()
                .restore_at(workspace, Some(fixture.path()));
            assert_eq!(redo.redo.back().unwrap().items.len(), 2);
            assert_eq!(fs::read(parent.join("first.sql")).unwrap(), b"first.sql");
            assert_eq!(fs::read(parent.join("second.sql")).unwrap(), b"second.sql");
        }
        fs::remove_dir_all(fixture.path()).unwrap();
    }

    #[test]
    fn a_reopened_move_cannot_return_a_link_to_a_replaced_external_folder() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-history-external").unwrap();
        let root = workspace.query_dir().unwrap();
        let external = workspace.path().join("original-folder");
        fs::create_dir(&external).unwrap();
        let path = root.join("query.sql");
        fs::write(&path, "SELECT 1;").unwrap();
        let mut history = TransferHistory::default();
        history.record(TransferStep {
            id: 0,
            workspace: Some(workspace.clone()),
            engine: Engine::Postgres,
            action: TransferAction::Move,
            items: vec![TransferItem {
                current: QueryPath::read(path.clone(), false).unwrap(),
                destination: external.join("query.sql"),
                external_parent: Some(QueryPath::read(external.clone(), true).unwrap()),
                restore_console: false,
            }],
        });
        fs::rename(&external, workspace.path().join("old-folder")).unwrap();
        fs::create_dir(&external).unwrap();
        let history = serialized_history(&history, &workspace).restore(Some(&workspace));
        let (paths, result) = history.undo.back().unwrap().replay(&[]);
        assert!(paths.is_empty());
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        assert!(path.is_file());
        assert!(!external.join("query.sql").exists());
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[test]
    fn restored_receipts_cannot_move_unrelated_absolute_paths_or_traverse_the_root() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-history-invalid-path")
                .unwrap();
        let root = workspace.query_dir().unwrap();
        let path = root.join("query.sql");
        fs::write(&path, "SELECT 1;").unwrap();
        let stamp = QueryPath::read(path, false).unwrap().snapshot().0;
        let record = SavedItem {
            current: Location::Queries(PathText::capture(Path::new("../query.sql"))),
            destination: Location::Queries(PathText::capture(Path::new("query.sql"))),
            stamp,
            external_parent: None,
            restore_console: false,
            contents: None,
        };
        assert!(
            record
                .restore(
                    Some(&root),
                    Engine::Postgres,
                    TransferAction::Move,
                    &mut 0,
                    None
                )
                .is_none()
        );
        let record = SavedItem {
            current: Location::Absolute(PathText::capture(
                &workspace.path().join("outside/query.sql"),
            )),
            destination: Location::Absolute(PathText::capture(
                &workspace.path().join("other/query.sql"),
            )),
            stamp,
            external_parent: None,
            restore_console: false,
            contents: None,
        };
        assert!(
            record
                .restore(
                    Some(&root),
                    Engine::Postgres,
                    TransferAction::Move,
                    &mut 0,
                    None
                )
                .is_none()
        );
        let record = SavedItem {
            current: Location::Absolute(PathText::capture(
                &workspace.path().join("outside/query.sql"),
            )),
            destination: Location::Queries(PathText::capture(Path::new("query.sql"))),
            stamp,
            external_parent: None,
            restore_console: false,
            contents: Some(Vec::new()),
        };
        assert!(
            record
                .restore(
                    Some(&root),
                    Engine::Postgres,
                    TransferAction::RestoreCopies,
                    &mut 0,
                    None
                )
                .is_none()
        );
        fs::remove_dir_all(workspace.path()).unwrap();
    }
}
