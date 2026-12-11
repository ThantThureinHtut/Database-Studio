mod saved;
pub(in crate::desktop::workbench) use saved::SavedTransferHistory;

use super::{
    BUSY, ConnectionFolder, DiskQuery, Engine, MovePlacement, PathChange, QueryPath,
    QueryRelocation, Workbench, relocate_tracked,
};
use crate::desktop::toast::{ToastMessage, ToastWindowExt};
use gpui_kit::*;
use std::{collections::VecDeque, io, path::PathBuf};

const HISTORY_LIMIT: usize = 24;

#[derive(Default)]
pub(in crate::desktop::workbench) struct TransferHistory {
    next: u64,
    undo: VecDeque<TransferStep>,
    redo: VecDeque<TransferStep>,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum TransferAction {
    Move,
    Rename,
    RestoreDeleted,
    DeleteAgain,
    RemoveCopies,
    RestoreCopies,
}

#[derive(Clone)]
pub(super) struct TransferItem {
    pub(super) current: QueryPath,
    // The other end of a move, or the visible location of a copy.
    pub(super) destination: PathBuf,
    pub(super) external_parent: Option<QueryPath>,
    pub(super) restore_console: bool,
}

#[derive(Clone)]
struct TransferStep {
    id: u64,
    action: TransferAction,
    items: Vec<TransferItem>,
    workspace: Option<ConnectionFolder>,
    engine: Engine,
}

impl TransferHistory {
    fn accept_query_save(&mut self, old: &DiskQuery, saved: &DiskQuery) -> bool {
        let mut changed = false;
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            // A later save needs a new Trash review, even when DataStudio made the edit.
            if step.action != TransferAction::DeleteAgain {
                for item in &mut step.items {
                    changed |= item.current.accept_saved_version(old, saved);
                }
            }
        }
        changed
    }

    fn stack(&self, redo: bool) -> &VecDeque<TransferStep> {
        if redo { &self.redo } else { &self.undo }
    }

    fn stack_mut(&mut self, redo: bool) -> &mut VecDeque<TransferStep> {
        if redo { &mut self.redo } else { &mut self.undo }
    }

    fn record(&mut self, mut step: TransferStep) {
        self.redo.clear();
        self.next += 1;
        step.id = self.next;
        self.push(false, step);
    }

    fn push(&mut self, redo: bool, step: TransferStep) {
        let stack = self.stack_mut(redo);
        if stack.len() == HISTORY_LIMIT {
            stack.pop_front();
        }
        stack.push_back(step);
    }

    fn complete(&mut self, redo: bool, completed: usize, mut inverse: TransferStep) {
        let stack = self.stack_mut(redo);
        if let Some(step) = stack.back_mut() {
            step.items.drain(..completed);
            if step.items.is_empty() {
                stack.pop_back();
            }
        }
        if !inverse.items.is_empty() {
            if let Some(previous) = self
                .stack_mut(!redo)
                .back_mut()
                .filter(|step| step.id == inverse.id)
            {
                previous.items.append(&mut inverse.items);
            } else {
                self.push(!redo, inverse);
            }
        }
    }
}

impl TransferAction {
    fn relocates_visible_items(self) -> bool {
        matches!(self, Self::Move | Self::Rename)
    }

    fn sends_to_trash(self) -> bool {
        matches!(self, Self::RemoveCopies | Self::DeleteAgain)
    }
}

impl TransferStep {
    fn label(&self, redo: bool) -> &'static str {
        match (self.action, redo) {
            (TransferAction::Move, false) => "Undo Move",
            (TransferAction::Move, true) => "Redo Move",
            (TransferAction::Rename, false) => "Undo Rename",
            (TransferAction::Rename, true) => "Redo Rename",
            (TransferAction::RestoreDeleted | TransferAction::DeleteAgain, false) => "Undo Delete",
            (TransferAction::RestoreDeleted | TransferAction::DeleteAgain, true) => "Redo Delete",
            (_, false) => "Undo Copy",
            (_, true) => "Redo Copy",
        }
    }

    fn replay(&self, open: &[DiskQuery]) -> (Vec<Option<QueryPath>>, io::Result<()>) {
        if let Some(workspace) = &self.workspace
            && let Err(error) = workspace.query_dir()
        {
            return (Vec::new(), Err(error));
        }
        if self.action.sends_to_trash() {
            let copies = self
                .items
                .iter()
                .map(|item| item.current.refresh_identity())
                .collect::<io::Result<Vec<_>>>();
            let copies = match copies {
                Ok(copies) => copies,
                Err(error) => return (Vec::new(), Err(error)),
            };
            if let Err(error) = self
                .items
                .iter()
                .filter_map(|item| item.external_parent.as_ref())
                .try_for_each(QueryPath::check_identity)
            {
                return (Vec::new(), Err(error));
            }
            return QueryPath::trash_batch(&copies, open);
        }
        let checked = self
            .items
            .iter()
            .map(|item| {
                if let Some(parent) = &item.external_parent {
                    parent.check_identity()?;
                }
                Ok((item.current.refresh_identity()?, item.destination.as_path()))
            })
            .collect::<io::Result<Vec<_>>>();
        match checked {
            Ok(paths) => {
                let (completed, result) = relocate_tracked(paths, open);
                (completed.into_iter().map(Some).collect(), result)
            }
            Err(error) => (Vec::new(), Err(error)),
        }
    }

    fn inverse(&self, completed: Vec<Option<QueryPath>>) -> Self {
        let action = match self.action {
            TransferAction::Move | TransferAction::Rename => self.action,
            TransferAction::RestoreDeleted => TransferAction::DeleteAgain,
            TransferAction::DeleteAgain => TransferAction::RestoreDeleted,
            TransferAction::RemoveCopies => TransferAction::RestoreCopies,
            TransferAction::RestoreCopies => TransferAction::RemoveCopies,
        };
        let redo_safe = action != TransferAction::DeleteAgain
            || self
                .items
                .iter()
                .all(|item| item.current.snapshot().1.is_some());
        let items = completed
            .into_iter()
            .filter(|_| redo_safe)
            .zip(&self.items)
            .filter_map(|(current, item)| {
                let current = current?;
                let destination = if self.action.relocates_visible_items() {
                    item.current.path().to_owned()
                } else {
                    item.destination.clone()
                };
                Some(TransferItem {
                    current,
                    destination,
                    external_parent: item.external_parent.clone(),
                    restore_console: item.restore_console,
                })
            })
            .collect();
        Self {
            id: self.id,
            action,
            items,
            workspace: self.workspace.clone(),
            engine: self.engine,
        }
    }
}

impl Workbench {
    pub(super) fn record_query_move(
        &mut self,
        placement: MovePlacement,
        previous: &[QueryRelocation],
        moved: Vec<QueryPath>,
        parents: Vec<Option<QueryPath>>,
    ) {
        let items = moved
            .into_iter()
            .zip(previous)
            .zip(parents)
            .map(|((current, old), external_parent)| TransferItem {
                current,
                destination: old.from.clone(),
                external_parent,
                restore_console: false,
            })
            .collect();
        let action = if previous.len() == 1 && previous[0].from.parent() == previous[0].to.parent()
        {
            TransferAction::Rename
        } else {
            TransferAction::Move
        };
        self.record_query_transfer(placement, action, items);
    }

    pub(super) fn record_query_copy(&mut self, placement: MovePlacement, copies: Vec<QueryPath>) {
        if cfg!(target_os = "macos") {
            let items = copies
                .into_iter()
                .map(|current| TransferItem {
                    destination: current.path().to_owned(),
                    current,
                    external_parent: None,
                    restore_console: false,
                })
                .collect();
            self.record_query_transfer(placement, TransferAction::RemoveCopies, items);
        }
    }

    pub(super) fn record_query_delete(
        &mut self,
        profile: usize,
        engine: Engine,
        workspace: Option<ConnectionFolder>,
        mut items: Vec<TransferItem>,
    ) {
        // Keep an untracked folder in the remaining step until the whole group is restored.
        items.sort_by_key(|item| item.current.snapshot().1.is_none());
        self.profiles[profile]
            .query_files
            .history
            .record(TransferStep {
                id: 0,
                action: TransferAction::RestoreDeleted,
                items,
                workspace,
                engine,
            });
    }

    fn record_query_transfer(
        &mut self,
        placement: MovePlacement,
        action: TransferAction,
        items: Vec<TransferItem>,
    ) {
        let profile = &mut self.profiles[placement.profile];
        profile.query_files.history.record(TransferStep {
            id: 0,
            action,
            items,
            workspace: Some(placement.workspace),
            engine: placement.engine,
        });
    }

    pub(in crate::desktop::workbench) fn track_query_save(
        &mut self,
        old: &DiskQuery,
        saved: &DiskQuery,
    ) -> bool {
        let mut changed = false;
        for profile in &mut self.profiles {
            changed |= profile.query_files.history.accept_query_save(old, saved);
        }
        changed
    }

    pub(in crate::desktop::workbench) fn query_transfer_label(
        &self,
        profile: usize,
        redo: bool,
    ) -> Option<&'static str> {
        self.query_transfer_step(profile, redo)
            .map(|step| step.label(redo))
    }

    fn query_transfer_step(&self, index: usize, redo: bool) -> Option<&TransferStep> {
        let profile = &self.profiles[index];
        profile
            .query_files
            .history
            .stack(redo)
            .back()
            .filter(|step| profile.folder == step.workspace && profile.draft.engine == step.engine)
    }

    pub(in crate::desktop::workbench) fn replay_query_transfer(
        &mut self,
        index: usize,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(step) = self.query_transfer_step(index, redo).cloned() else {
            return false;
        };
        if let Err(message) = self.start_query_transfer_replay(index, redo, step, window, cx) {
            window.show_toast(ToastMessage::error(message), cx);
        }
        true
    }

    fn start_query_transfer_replay(
        &mut self,
        index: usize,
        redo: bool,
        step: TransferStep,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.query_file_busy() {
            return Err(BUSY);
        }
        if step.action.relocates_visible_items() || step.action == TransferAction::DeleteAgain {
            let root = step
                .workspace
                .as_ref()
                .map(|folder| folder.path().join("queries"));
            let profile = &self.profiles[index];
            if step.items.iter().any(|item| {
                let path = item.current.path();
                !root.as_ref().is_some_and(|root| path.starts_with(root))
                    && !profile
                        .query_files
                        .external_paths()
                        .any(|(engine, linked)| engine == step.engine && linked == path)
                    && !profile.query_drafts().any(|(key, draft)| {
                        key.engine() == step.engine && draft.file_path() == Some(path)
                    })
            }) {
                return Err("The original query file is no longer linked to this connection.");
            }
        }
        let affected: Vec<_> = step
            .items
            .iter()
            .map(|item| self.affected_queries(item.current.path()))
            .collect();
        if step.action.sends_to_trash() {
            if affected.iter().flatten().any(|item| {
                self.query_document(item.source)
                    .is_some_and(|draft| draft.running())
            }) {
                return Err("Stop the running query before moving its file to Trash.");
            }
            if affected.iter().flatten().any(|item| {
                self.query_document(item.source)
                    .is_some_and(|draft| draft.dirty(item.source.key.engine(), cx))
            }) {
                return Err(if step.action == TransferAction::DeleteAgain {
                    "Save changes in the affected query tabs before deleting again."
                } else {
                    "Save changes in the copied query tabs before undoing this copy."
                });
            }
        } else if step.action != TransferAction::RestoreDeleted
            && step.items.iter().any(|item| {
                self.query_item_paths()
                    .any(|path| path.starts_with(&item.destination))
            })
        {
            return Err(
                "A file or folder already uses the destination. Move it first, then try again.",
            );
        }
        let open: Vec<_> = affected
            .iter()
            .flat_map(|group| self.query_path_snapshots(group))
            .collect();
        let paths = step
            .items
            .iter()
            .map(|item| item.current.path().to_owned())
            .collect();
        self.invalidate_query_file_listings();
        let task = cx.spawn_in(window, async move |view, cx| {
            let (step, completed, result) = cx
                .background_executor()
                .spawn(async move {
                    let (completed, result) = step.replay(&open);
                    (step, completed, result)
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.query_path_change = None;
                let count = completed.len();
                if count > 0 {
                    if step.action.sends_to_trash() {
                        for (item, group) in step.items.iter().zip(&affected).take(count) {
                            view.remove_trashed_query_paths(
                                index,
                                item.current.path(),
                                group,
                                window,
                                cx,
                            );
                        }
                    } else {
                        let moved: Vec<_> = completed
                            .iter()
                            .zip(&step.items)
                            .filter_map(|(current, item)| {
                                let current = current.as_ref()?;
                                if step.action.relocates_visible_items() {
                                    view.rebase_query_paths(item.current.path(), current.path());
                                } else if step.action == TransferAction::RestoreDeleted && item.restore_console {
                                    let profile = &mut view.profiles[index];
                                    if profile.draft.engine == step.engine && !profile.query_open {
                                        let draft = profile.query_draft_mut();
                                        if !draft.has_file_on_disk() && !draft.dirty(step.engine, cx) {
                                            draft.restore_file_link(current.path().to_owned());
                                        }
                                    }
                                }
                                Some(current.clone())
                            })
                            .collect();
                        view.reveal_transferred_queries(index, step.engine, &moved, cx);
                    }
                    let incomplete_receipt = completed.iter().any(Option::is_none);
                    let inverse = step.inverse(completed);
                    let restored_without_redo = step.action == TransferAction::RestoreDeleted && inverse.items.is_empty();
                    let history = &mut view.profiles[index].query_files.history;
                    history.complete(redo, count, inverse);
                    view.persist_session(window, cx);
                    if restored_without_redo {
                        window.show_toast(ToastMessage::info("Restored from Trash. Review these items again in Explorer to move them back to Trash."), cx);
                    }
                    if incomplete_receipt {
                        window.show_toast(
                            ToastMessage::warning(
                                "Some items can only be restored from Finder Trash.",
                            ),
                            cx,
                        );
                    }
                }
                if let Err(error) = result {
                    history_error(step.label(redo), error, count, step.items.len(), window, cx);
                }
                view.refresh_query_file_listings(window, cx);
                cx.notify();
            });
        });
        self.query_path_change = Some(PathChange { paths, _task: task });
        cx.notify();
        Ok(())
    }
}

pub(super) fn history_error(
    label: &str,
    error: io::Error,
    completed: usize,
    total: usize,
    window: &mut Window,
    cx: &mut App,
) {
    let detail = match error.kind() {
        io::ErrorKind::AlreadyExists => "A file or folder already uses the destination.",
        io::ErrorKind::PermissionDenied if label == "Undo Delete" => {
            "macOS denied access. Try the app that moved these items, or choose Put Back in Finder Trash."
        }
        io::ErrorKind::NotFound | io::ErrorKind::InvalidData => "A file or folder changed on disk.",
        _ => "Check the folder and its permissions, then try again.",
    };
    let outcome = if completed > 0 {
        format!("finished for {completed} of {total} items.")
    } else {
        "could not finish.".to_owned()
    };
    window.show_toast(
        ToastMessage::error(format!("{label} {outcome} {detail}")),
        cx,
    );
}

#[cfg(all(test, any(target_vendor = "apple", target_os = "linux")))]
mod tests {
    use super::{
        ConnectionFolder, DiskQuery, Engine, QueryPath, TransferAction, TransferHistory,
        TransferItem, TransferStep,
    };
    use std::{fs, io};

    #[test]
    fn one_undo_moves_a_file_and_folder_back_and_redo_follows_a_save() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-transfer-history").unwrap();
        let root = workspace.query_dir().unwrap();
        let inbox = root.join("Inbox");
        let archive = root.join("Archive");
        let reports = archive.join("Reports");
        fs::create_dir(&inbox).unwrap();
        fs::create_dir_all(&reports).unwrap();
        let original = inbox.join("alpha.sql");
        let mut file = DiskQuery::save_new(archive.join("alpha.sql"), "SELECT 1;".into()).unwrap();
        let mut nested =
            DiskQuery::save_new(reports.join("daily.sql"), "SELECT 2;".into()).unwrap();
        let undo = TransferStep {
            id: 0,
            action: TransferAction::Move,
            engine: Engine::Postgres,
            workspace: Some(workspace.clone()),
            items: vec![
                TransferItem {
                    current: QueryPath::read(file.path.clone(), false).unwrap(),
                    destination: original.clone(),
                    external_parent: None,
                    restore_console: false,
                },
                TransferItem {
                    current: QueryPath::read(reports.clone(), true).unwrap(),
                    destination: root.join("Reports"),
                    external_parent: None,
                    restore_console: false,
                },
            ],
        };
        let (moved, result) = undo.replay(&[file.clone(), nested.clone()]);
        result.unwrap();
        assert_eq!(moved.len(), 2);
        let mut history = TransferHistory::default();
        history.record(undo.clone());
        history.complete(false, moved.len(), undo.inverse(moved));
        assert!(history.undo.is_empty());
        let redo = history.redo.back_mut().unwrap();
        file.path = original;
        nested.path = root.join("Reports/daily.sql");
        let saved = file.clone().save("SELECT 3;".into()).unwrap();
        redo.items[0].current.accept_saved_version(&file, &saved);
        let (restored, result) = redo.replay(&[saved, nested]);
        result.unwrap();
        assert_eq!(restored.len(), 2);
        assert_eq!(
            fs::read_to_string(archive.join("alpha.sql")).unwrap(),
            "SELECT 3;"
        );
        assert_eq!(
            fs::read_to_string(reports.join("daily.sql")).unwrap(),
            "SELECT 2;"
        );
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[test]
    fn redo_trash_stops_the_whole_group_after_an_editor_save() {
        let workspace = ConnectionFolder::create(&std::env::temp_dir(), "redo-after-save").unwrap();
        let root = workspace.query_dir().unwrap();
        let folder = root.join("reports");
        fs::create_dir(&folder).unwrap();
        let original = DiskQuery::save_new(folder.join("nested.sql"), "SELECT 1".into()).unwrap();
        let other = root.join("other.sql");
        fs::write(&other, "keep me").unwrap();
        let mut history = TransferHistory::default();
        history.push(
            true,
            TransferStep {
                id: 1,
                action: TransferAction::DeleteAgain,
                engine: Engine::Postgres,
                workspace: Some(workspace.clone()),
                items: [(other.clone(), false), (folder, true)]
                    .into_iter()
                    .map(|(path, folder)| TransferItem {
                        current: QueryPath::read(path.clone(), folder)
                            .unwrap()
                            .track_copy_contents(8)
                            .unwrap(),
                        destination: path,
                        external_parent: None,
                        restore_console: false,
                    })
                    .collect(),
            },
        );
        let saved = original.clone().save("SELECT 2".into()).unwrap();
        assert!(!history.accept_query_save(&original, &saved));
        let (done, result) = history.redo.back().unwrap().replay(&[]);
        assert!(result.is_err());
        assert!(done.is_empty());
        assert_eq!(fs::read(saved.path).unwrap(), b"SELECT 2");
        assert_eq!(fs::read(other).unwrap(), b"keep me");
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[test]
    fn finishing_a_partial_undo_keeps_redo_as_one_group() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-transfer-partial").unwrap();
        let root = workspace.query_dir().unwrap();
        let items = ["a.sql", "b.sql"]
            .into_iter()
            .map(|name| {
                let path = root.join(name);
                fs::write(&path, "SELECT 1;").unwrap();
                TransferItem {
                    current: QueryPath::read(path, false).unwrap(),
                    destination: root.join("Reports").join(name),
                    external_parent: None,
                    restore_console: false,
                }
            })
            .collect();
        let mut history = TransferHistory::default();
        history.record(TransferStep {
            id: 0,
            action: TransferAction::Move,
            workspace: Some(workspace.clone()),
            engine: Engine::Postgres,
            items,
        });
        for remaining in [1, 0] {
            let step = history.undo.back().unwrap();
            let item = &step.items[0];
            let inverse = step.inverse(vec![Some(
                item.current.clone().relocated(item.destination.clone()),
            )]);
            history.complete(false, 1, inverse);
            assert_eq!(
                history.undo.back().map_or(0, |step| step.items.len()),
                remaining
            );
            assert_eq!(history.redo.len(), 1);
            assert_eq!(history.redo.back().unwrap().items.len(), 2 - remaining);
        }
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[test]
    fn undo_leaves_the_group_in_place_when_an_original_name_is_taken() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-transfer-collision")
                .unwrap();
        let root = workspace.query_dir().unwrap();
        let archive = root.join("Archive");
        fs::create_dir(&archive).unwrap();
        let items = ["a.sql", "b.sql"]
            .into_iter()
            .map(|name| {
                let path = archive.join(name);
                fs::write(&path, "SELECT 1;").unwrap();
                TransferItem {
                    current: QueryPath::read(path, false).unwrap(),
                    destination: root.join(name),
                    external_parent: None,
                    restore_console: false,
                }
            })
            .collect();
        fs::write(root.join("b.sql"), "SELECT 2;").unwrap();
        let undo = TransferStep {
            id: 0,
            action: TransferAction::Move,
            workspace: Some(workspace.clone()),
            engine: Engine::Postgres,
            items,
        };
        let (moved, result) = undo.replay(&[]);
        assert!(moved.is_empty());
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert!(archive.join("a.sql").is_file());
        assert!(archive.join("b.sql").is_file());
        assert_eq!(fs::read_to_string(root.join("b.sql")).unwrap(), "SELECT 2;");
        fs::remove_dir_all(workspace.path()).unwrap();
    }
}
