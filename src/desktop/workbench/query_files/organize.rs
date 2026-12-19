mod copy;
mod history;
mod trash;
pub(in crate::desktop::workbench) use history::{SavedTransferHistory, TransferHistory};

use super::{MAX_DEPTH, MAX_SCANNED, QueryId, entry_name, query_extension};
use crate::desktop::{
    profile::Engine,
    storage::ConnectionFolder,
    toast::{ToastMessage, ToastWindowExt},
    workbench::{
        Tab, Workbench,
        query::{DiskQuery, QueryPath, QuerySource},
    },
};
use copy::copy_on_disk;
use gpui_kit::base::async_util::{Receiver, unbounded};
use gpui_kit::*;
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, OnceLock},
};

pub(in crate::desktop::workbench) struct PathChange {
    paths: Vec<PathBuf>,
    _task: Task<()>,
}

#[derive(Clone, Copy)]
struct AffectedQuery {
    source: QuerySource,
    editor: EntityId,
}

const BUSY: &str = "Wait for the query file operation to finish.";
const DIRTY: &str = "Save or close the affected query tabs before moving this item to Trash.";

#[derive(Clone)]
pub(in crate::desktop::workbench) struct QueryItemSource {
    pub entry: Option<QueryId>,
    pub folder: bool,
    pub path: PathBuf,
}

#[derive(Clone)]
pub(in crate::desktop::workbench) struct QueryItems {
    pub profile: usize,
    pub engine: Engine,
    pub sources: Rc<[QueryItemSource]>,
}

type ReviewedItems = HashMap<PathBuf, QueryPath>;

#[derive(Clone)]
pub(in crate::desktop::workbench) struct CutReview {
    ready: Receiver<()>,
    reviewed: Arc<OnceLock<Result<ReviewedItems, io::ErrorKind>>>,
}

impl CutReview {
    pub fn capture(items: &[QueryItemSource], cx: &App) -> Self {
        let paths: Vec<_> = items
            .iter()
            .map(|item| (item.path.clone(), item.folder))
            .collect();
        let (done, ready) = unbounded();
        let reviewed = Arc::new(OnceLock::new());
        let store = reviewed.clone();
        cx.background_executor()
            .spawn(async move {
                let result = paths
                    .into_iter()
                    .map(|(path, folder)| {
                        let source =
                            QueryPath::read(path.clone(), folder).map_err(|error| error.kind())?;
                        Ok((path, source))
                    })
                    .collect();
                let _ = store.set(result);
                let _ = done.try_send(());
            })
            .detach();
        Self { ready, reviewed }
    }

    async fn items(&self) -> io::Result<&ReviewedItems> {
        if self.reviewed.get().is_none() {
            let _ = self.ready.recv().await;
        }
        self.reviewed
            .get()
            .ok_or(io::ErrorKind::Interrupted)?
            .as_ref()
            .map_err(|&kind| kind.into())
    }
}

struct QueryRelocation {
    from: PathBuf,
    to: PathBuf,
    folder: bool,
}

struct MovePlacement {
    profile: usize,
    engine: Engine,
    workspace: ConnectionFolder,
    into: PathBuf,
}

impl QueryRelocation {
    fn validate_depth(&self, root: &Path, budget: &mut usize) -> io::Result<()> {
        let new_depth = depth_in(&self.to, root)?;
        if new_depth > MAX_DEPTH {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if self.folder && new_depth > depth_in(&self.from, root)? {
            check_subtree_depth(&self.from, MAX_DEPTH - new_depth, budget)?;
        }
        Ok(())
    }
}

fn depth_in(path: &Path, root: &Path) -> io::Result<usize> {
    path.strip_prefix(root)
        .map(|relative| relative.components().count())
        .map_err(|_| io::ErrorKind::InvalidInput.into())
}

fn relocate_on_disk(
    relocations: &[QueryRelocation],
    placement: Option<&MovePlacement>,
    open: &[DiskQuery],
    reviewed: Option<&ReviewedItems>,
) -> (Vec<QueryPath>, io::Result<()>) {
    let prepared = (|| {
        if let Some(placement) = placement {
            let root = placement.workspace.query_dir()?;
            let mut budget = MAX_SCANNED;
            for relocation in relocations {
                relocation.validate_depth(&root, &mut budget)?;
            }
        }
        relocations
            .iter()
            .map(|item| {
                let source = match reviewed {
                    Some(reviewed) => reviewed
                        .get(&item.from)
                        .ok_or(io::ErrorKind::InvalidData)?
                        .refresh_identity()?,
                    None => QueryPath::read(item.from.clone(), item.folder)?,
                };
                Ok((source, item.to.as_path()))
            })
            .collect::<io::Result<Vec<_>>>()
    })();
    match prepared {
        Ok(moves) => relocate_tracked(moves, open),
        Err(error) => (Vec::new(), Err(error)),
    }
}

fn external_move_parents(
    moves: &[QueryRelocation],
    placement: &MovePlacement,
) -> io::Result<Vec<Option<QueryPath>>> {
    let root = placement.workspace.path().join("queries");
    moves
        .iter()
        .map(|item| {
            if item.from.starts_with(&root) {
                Ok(None)
            } else {
                let parent = item.from.parent().ok_or(io::ErrorKind::InvalidInput)?;
                QueryPath::read(parent.to_owned(), true).map(Some)
            }
        })
        .collect()
}

fn relocate_tracked(
    moves: Vec<(QueryPath, &Path)>,
    open: &[DiskQuery],
) -> (Vec<QueryPath>, io::Result<()>) {
    let (completed, result) = QueryPath::relocate_batch(&moves, open);
    let moved = moves
        .into_iter()
        .take(completed)
        .map(|(source, destination)| source.relocated(destination.to_owned()))
        .collect();
    (moved, result)
}

fn move_destination(root: &Path, source: &QueryItemSource, into: &Path) -> Option<PathBuf> {
    let parent_depth = into.strip_prefix(root).ok()?.components().count();
    if parent_depth >= MAX_DEPTH
        || (source.folder && (!source.path.starts_with(root) || into.starts_with(&source.path)))
    {
        return None;
    }
    Some(into.join(source.path.file_name()?))
}

fn check_subtree_depth(path: &Path, levels: usize, budget: &mut usize) -> io::Result<()> {
    if path.canonicalize()? != path {
        return Err(io::ErrorKind::InvalidData.into());
    }
    for entry in fs::read_dir(path)? {
        *budget = budget.checked_sub(1).ok_or(io::ErrorKind::FileTooLarge)?;
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() || (kind.is_file() && query_extension(&entry.path())) {
            if levels == 0 {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            if kind.is_dir() {
                check_subtree_depth(&entry.path(), levels - 1, budget)?;
            }
        }
    }
    Ok(())
}

impl Workbench {
    pub(in crate::desktop::workbench) fn query_path_locked(&self, path: &Path) -> bool {
        self.query_path_change
            .as_ref()
            .is_some_and(|change| change.paths.iter().any(|source| path.starts_with(source)))
    }

    fn affected_queries(&self, path: &Path) -> Vec<AffectedQuery> {
        self.profiles
            .iter()
            .enumerate()
            .flat_map(|(profile, view)| {
                view.query_drafts().filter_map(move |(key, draft)| {
                    draft.file_path().filter(|file| file.starts_with(path))?;
                    Some(AffectedQuery {
                        source: QuerySource { profile, key },
                        editor: draft.editor.entity_id(),
                    })
                })
            })
            .collect()
    }

    fn query_path_snapshots(&self, affected: &[AffectedQuery]) -> Vec<DiskQuery> {
        affected
            .iter()
            .filter_map(|query| self.query_document(query.source)?.disk_snapshot())
            .collect()
    }

    fn check_query_path_change(
        &self,
        path: &Path,
        deleting: bool,
        cx: &App,
    ) -> Result<Vec<AffectedQuery>, &'static str> {
        if self.query_file_busy() {
            return Err(BUSY);
        }
        let affected = self.affected_queries(path);
        if deleting
            && affected.iter().any(|query| {
                self.query_document(query.source)
                    .is_some_and(|draft| draft.running())
            })
        {
            return Err("Stop the running query before moving its file to Trash.");
        }
        if deleting
            && affected.iter().any(|query| {
                self.query_document(query.source)
                    .is_some_and(|draft| draft.dirty(query.source.key.engine(), cx))
            })
        {
            return Err(DIRTY);
        }
        Ok(affected)
    }

    pub(super) fn rename_query_entry(
        &mut self,
        index: usize,
        id: QueryId,
        value: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let profile = &self.profiles[index];
        let entry = profile
            .query_files
            .entries
            .get(&id)
            .ok_or("This item is no longer available.")?;
        let name = entry_name(
            value,
            entry.folder,
            entry.engine.unwrap_or(profile.draft.engine),
        )
        .ok_or("Enter a valid name for this connection.")?;
        if entry.name() == name {
            return Ok(());
        }
        self.rename_query_path(index, entry.path.clone(), entry.folder, name, window, cx)
    }

    pub(in crate::desktop::workbench) fn rename_query_path(
        &mut self,
        index: usize,
        path: PathBuf,
        folder: bool,
        name: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let to = path.with_file_name(name);
        if path == to {
            return Ok(());
        }
        let placement = self.profiles[index].folder.clone().and_then(|workspace| {
            Some(MovePlacement {
                profile: index,
                engine: self.profiles[index].draft.engine,
                workspace,
                into: path.parent()?.to_owned(),
            })
        });
        self.relocate_query_paths(
            vec![QueryRelocation {
                from: path,
                to,
                folder,
            }],
            placement,
            None,
            window,
            cx,
        )
    }

    fn plan_query_transfer(
        &self,
        items: &QueryItems,
        index: usize,
        parent: Option<QueryId>,
        copying: bool,
    ) -> Result<(Vec<QueryRelocation>, MovePlacement), &'static str> {
        const STALE: &str = "A selected item changed. Select the files and folders again.";
        if self.query_path_change.is_some() {
            return Err(BUSY);
        }
        let profile = self.profiles.get(index).ok_or(STALE)?;
        if index != items.profile || profile.draft.engine != items.engine {
            return Err("Choose a folder under the same connection’s Query Files.");
        }
        let workspace = profile
            .folder
            .clone()
            .ok_or("This connection needs a workspace folder.")?;
        let root = workspace.path().join("queries");
        let into = match parent {
            Some(id) => {
                &profile
                    .query_files
                    .entries
                    .get(&id)
                    .filter(|entry| entry.folder)
                    .ok_or("The destination folder is no longer available.")?
                    .path
            }
            None => &root,
        };
        let mut moves = Vec::new();
        for source in items.sources.iter() {
            let (path, folder) = match source.entry {
                Some(id) => {
                    let entry = profile.query_files.entries.get(&id).ok_or(STALE)?;
                    (entry.path.as_path(), entry.folder)
                }
                None => (profile.query_draft().file_path().ok_or(STALE)?, false),
            };
            if path != source.path || folder != source.folder {
                return Err(STALE);
            }
            let to = move_destination(&root, source, into)
                .ok_or("Choose a destination outside the selected folders and their contents.")?;
            if copying || path != to {
                moves.push(QueryRelocation {
                    from: source.path.clone(),
                    to,
                    folder,
                });
            }
        }
        if moves.is_empty() {
            return Err("The selected items are already in this folder.");
        }
        let into = into.to_owned();
        Ok((
            moves,
            MovePlacement {
                profile: index,
                engine: items.engine,
                workspace,
                into,
            },
        ))
    }

    pub(in crate::desktop::workbench) fn can_drop_query(
        &self,
        items: &QueryItems,
        index: usize,
        parent: Option<QueryId>,
    ) -> bool {
        self.plan_query_transfer(items, index, parent, false)
            .is_ok()
    }

    pub(in crate::desktop::workbench) fn drop_query(
        &mut self,
        items: &QueryItems,
        index: usize,
        parent: Option<QueryId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok((moves, placement)) = self.plan_query_transfer(items, index, parent, false) else {
            return;
        };
        if let Err(message) = self.relocate_query_paths(moves, Some(placement), None, window, cx) {
            window.show_toast(ToastMessage::error(message), cx);
        }
    }

    pub(in crate::desktop::workbench) fn paste_query_items(
        &mut self,
        items: &QueryItems,
        index: usize,
        parent: Option<QueryId>,
        cut: Option<(String, CutReview)>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let (transfers, placement) =
            self.plan_query_transfer(items, index, parent, cut.is_none())?;
        if cut.is_some() {
            self.relocate_query_paths(transfers, Some(placement), cut, window, cx)
        } else {
            if self.query_file_busy() {
                return Err(BUSY);
            }
            self.copy_query_paths(transfers, placement, window, cx);
            Ok(())
        }
    }

    fn query_item_paths(&self) -> impl Iterator<Item = &Path> {
        self.profiles.iter().flat_map(|profile| {
            profile
                .query_files
                .entries
                .values()
                .map(|entry| entry.path.as_path())
                .chain(
                    profile
                        .query_drafts()
                        .filter_map(|(_, draft)| draft.file_path()),
                )
        })
    }

    fn copy_query_paths(
        &mut self,
        copies: Vec<QueryRelocation>,
        placement: MovePlacement,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let claimed: Vec<_> = self.query_item_paths().map(Path::to_owned).collect();
        let paths = copies.iter().map(|copy| copy.from.clone()).collect();
        let total = copies.len();
        self.invalidate_query_file_listings();
        let task = cx.spawn_in(window, async move |view, cx| {
            let (placement, copied, result) = cx
                .background_executor()
                .spawn(async move {
                    let (copied, result) = copy_on_disk(copies, &placement, &claimed);
                    (placement, copied, result)
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.query_path_change = None;
                let count = copied.len();
                if count > 0 {
                    view.reveal_transferred_queries(
                        placement.profile,
                        placement.engine,
                        &copied,
                        cx,
                    );
                    view.record_query_copy(placement, copied);
                    view.persist_session(window, cx);
                }
                if let Err(error) = result {
                    transfer_error(error, count, total, true, window, cx);
                }
                view.refresh_query_file_listings(window, cx);
                cx.notify();
            });
        });
        self.query_path_change = Some(PathChange { paths, _task: task });
        cx.notify();
    }

    fn relocate_query_paths(
        &mut self,
        moves: Vec<QueryRelocation>,
        placement: Option<MovePlacement>,
        cut: Option<(String, CutReview)>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.query_file_busy() {
            return Err(BUSY);
        }
        let mut destinations = HashSet::new();
        for relocation in &moves {
            if !destinations.insert(&relocation.to) {
                return Err(
                    "Two selected items have the same name. Choose separate folders for them.",
                );
            }
            if self
                .query_item_paths()
                .any(|path| path.starts_with(&relocation.to) && !path.starts_with(&relocation.from))
            {
                return Err("A file or folder already uses that location.");
            }
        }
        let affected: Vec<_> = moves
            .iter()
            .flat_map(|item| self.affected_queries(&item.from))
            .collect();
        let open = self.query_path_snapshots(&affected);
        let paths = moves.iter().map(|item| item.from.clone()).collect();
        let is_rename = moves.len() == 1 && moves[0].from.parent() == moves[0].to.parent();
        self.invalidate_query_file_listings();
        let task = cx.spawn_in(window, async move |view, cx| {
            let (moves, placement, completed, result, cut, parents) = cx
                .background_executor()
                .spawn(async move {
                    let review = match &cut {
                        Some((_, review)) => review.items().await.map(Some),
                        None => Ok(None),
                    };
                    let (completed, result, parents) = match review.and_then(|reviewed| {
                        let parents = placement
                            .as_ref()
                            .map(|p| external_move_parents(&moves, p))
                            .transpose()?
                            .unwrap_or_default();
                        Ok((reviewed, parents))
                    }) {
                        Ok((reviewed, parents)) => {
                            let (completed, result) = relocate_on_disk(
                                &moves,
                                placement.as_ref().filter(|_| !is_rename),
                                &open,
                                reviewed,
                            );
                            (completed, result, parents)
                        }
                        Err(error) => (Vec::new(), Err(error), Vec::new()),
                    };
                    (moves, placement, completed, result, cut, parents)
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.query_path_change = None;
                let count = completed.len();
                let moved = &moves[..count];
                for item in moved {
                    view.rebase_query_paths(&item.from, &item.to);
                }
                if !moved.is_empty() {
                    if let Some((token, _)) = cut {
                        view.finish_explorer_cut(
                            &token,
                            result.is_ok(),
                            moved.iter().map(|item| item.from.as_path()),
                        );
                    }
                    if let Some(placement) = placement {
                        view.reveal_transferred_queries(
                            placement.profile,
                            placement.engine,
                            &completed,
                            cx,
                        );
                        if result.is_ok() && !is_rename {
                            let folder = placement
                                .into
                                .file_name()
                                .and_then(|name| name.to_str())
                                .filter(|_| {
                                    placement.into != placement.workspace.path().join("queries")
                                })
                                .unwrap_or("Query Files");
                            let item = if count == 1 { "item" } else { "items" };
                            window.show_toast(
                                ToastMessage::success(format!("Moved {count} {item} to {folder}.")),
                                cx,
                            );
                        }
                        view.record_query_move(placement, moved, completed, parents);
                    }
                    view.persist_session(window, cx);
                }
                if let Err(error) = result {
                    if !is_rename {
                        transfer_error(error, count, moves.len(), false, window, cx);
                    } else {
                        path_error(error, false, window, cx);
                    }
                }
                view.refresh_query_file_listings(window, cx);
                cx.notify();
            });
        });
        self.query_path_change = Some(PathChange { paths, _task: task });
        cx.notify();
        Ok(())
    }

    fn reveal_transferred_queries(
        &mut self,
        index: usize,
        engine: Engine,
        moved: &[QueryPath],
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[index];
        let root = profile
            .folder
            .as_ref()
            .map(|folder| folder.path().join("queries"));
        let files = &mut profile.query_files;
        let ids = moved
            .iter()
            .map(|item| {
                if !item.is_folder()
                    && root
                        .as_ref()
                        .is_none_or(|root| !item.path().starts_with(root))
                {
                    return files.restore_external(engine, item.path().to_owned(), cx);
                }
                let parent = item.path().parent().and_then(|path| files.id_for(path));
                let id = files.register(item.path().to_owned(), parent, item.is_folder(), cx);
                files.place_in_folder(id, parent);
                id
            })
            .collect::<Vec<_>>();
        self.reveal_query_entries(index, &ids);
    }

    fn invalidate_query_file_listings(&mut self) {
        for profile in &mut self.profiles {
            profile.query_files.invalidate_listing();
        }
    }

    fn refresh_query_file_listings(&mut self, window: &Window, cx: &mut Context<Self>) {
        for index in 0..self.profiles.len() {
            self.refresh_query_files(index, false, window, cx);
        }
    }

    fn rebase_query_paths(&mut self, old: &Path, new: &Path) {
        for profile in &mut self.profiles {
            let moved_id = profile.query_files.id_for(old);
            let root = profile
                .folder
                .as_ref()
                .map(|folder| folder.path().join("queries"));
            for draft in profile.queries.iter_mut().flatten() {
                draft.rebase_file_path(old, new);
            }
            for entry in profile.query_files.entries.values_mut() {
                if let Ok(suffix) = entry.path.strip_prefix(old) {
                    let was_managed = root
                        .as_ref()
                        .is_some_and(|root| entry.path.starts_with(root));
                    entry.path = if suffix.as_os_str().is_empty() {
                        new.to_owned()
                    } else {
                        new.join(suffix)
                    };
                    if root
                        .as_ref()
                        .is_some_and(|root| entry.path.starts_with(root))
                    {
                        entry.external = false;
                    } else if was_managed && !entry.folder {
                        entry.external = true;
                        entry.engine.get_or_insert(profile.draft.engine);
                    }
                }
                if let Some(draft) = &mut entry.draft {
                    draft.rebase_file_path(old, new);
                }
            }
            if let Some(id) = moved_id {
                let parent_id = new
                    .parent()
                    .and_then(|parent| profile.query_files.id_for(parent));
                profile.query_files.place_in_folder(id, parent_id);
            }
        }
    }

    fn remove_trashed_query_paths(
        &mut self,
        index: usize,
        path: &Path,
        affected: &[AffectedQuery],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut kept = false;
        for query in affected
            .iter()
            .filter(|query| query.source.profile == index)
        {
            let Some(draft) = self.query_document(query.source) else {
                continue;
            };
            let same = draft.editor.entity_id() == query.editor
                && draft.file_path().is_some_and(|file| file.starts_with(path));
            if !same || draft.dirty(query.source.key.engine(), cx) {
                kept = true;
                continue;
            }
            if let super::QueryKey::Console(engine) = query.source.key {
                let mut draft =
                    Self::new_query(index, engine, self.profiles[index].draft.live, window, cx);
                draft.hide_query_entry();
                self.profiles[index].queries[engine as usize] = Some(draft);
                if engine == self.profiles[index].draft.engine {
                    self.profiles[index].query_open = false;
                    self.remove_query_tab_placement(index, Tab::Query, cx);
                }
            }
        }
        kept |= self.remove_trashed_named_entries(index, path, affected, cx);
        kept |= self.remove_trashed_history_queries(index, path, affected, cx);
        if let Some(index) = self.active
            && !self.profiles[index].tab_is_in_main(self.tab)
        {
            self.tab = self.profiles[index].first_open_tab();
        }
        self.focus_query_tree_after_delete(window, cx);
        if kept {
            window.show_toast(
                ToastMessage::warning(
                    "An open query changed during the move. Its edits are still open.",
                ),
                cx,
            );
        }
    }

    pub(in crate::desktop::workbench) fn remove_legacy_trashed_aliases(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let affected = self.affected_queries(path);
        for index in 0..self.profiles.len() {
            self.remove_trashed_named_entries(index, path, &affected, cx);
            self.remove_trashed_history_queries(index, path, &affected, cx);
        }
        if let Some(index) = self.active
            && !self.profiles[index].tab_is_in_main(self.tab)
        {
            self.tab = self.profiles[index].first_open_tab();
        }
        self.focus_query_tree_after_delete(window, cx);
    }

    fn remove_trashed_named_entries(
        &mut self,
        index: usize,
        path: &Path,
        affected: &[AffectedQuery],
        cx: &mut Context<Self>,
    ) -> bool {
        let mut kept = false;
        let removed: Vec<_> = self.profiles[index]
            .query_files
            .entries
            .iter()
            .filter_map(|(id, entry)| {
                if !entry.path.starts_with(path) {
                    return None;
                }
                if let Some(draft) = &entry.draft {
                    let engine = entry.engine?;
                    let source = QuerySource {
                        profile: index,
                        key: super::QueryKey::File(*id, engine),
                    };
                    if draft.dirty(engine, cx)
                        || !affected.iter().any(|query| {
                            query.source == source && query.editor == draft.editor.entity_id()
                        })
                    {
                        kept = true;
                        return None;
                    }
                }
                Some(*id)
            })
            .collect();
        for id in removed {
            let files = &mut self.profiles[index].query_files;
            files.entries.remove(&id);
            files.order.retain(|entry| *entry != id);
            self.remove_query_tab_placement(index, Tab::QueryFile(id), cx);
        }
        let files = &mut self.profiles[index].query_files;
        let without_parent: Vec<_> = files
            .entries
            .iter()
            .filter_map(|(id, entry)| {
                entry
                    .parent
                    .filter(|parent| !files.entries.contains_key(parent))?;
                Some(*id)
            })
            .collect();
        for id in without_parent {
            files
                .entries
                .get_mut(&id)
                .expect("Registered query entry")
                .parent = None;
        }
        kept
    }

    fn remove_trashed_history_queries(
        &mut self,
        index: usize,
        path: &Path,
        affected: &[AffectedQuery],
        cx: &mut Context<Self>,
    ) -> bool {
        let mut kept = false;
        for query in affected
            .iter()
            .filter(|query| query.source.profile == index)
        {
            let super::QueryKey::History(engine) = query.source.key else {
                continue;
            };
            let Some(draft) = self.query_document(query.source) else {
                continue;
            };
            if draft.editor.entity_id() != query.editor
                || draft.dirty(engine, cx)
                || draft.file_path().is_none_or(|file| !file.starts_with(path))
            {
                kept = true;
                continue;
            }
            let profile = &mut self.profiles[index];
            profile.history_queries[engine as usize] = None;
            if engine == profile.draft.engine {
                self.remove_query_tab_placement(index, Tab::HistoryQuery, cx);
            }
        }
        kept
    }

    fn remove_query_tab_placement(&mut self, index: usize, tab: Tab, cx: &mut Context<Self>) {
        let profile = &mut self.profiles[index];
        if let Some(handle) = profile.detached_tabs.remove(&tab) {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        if profile.split.is_some_and(|split| split.tab == tab) {
            profile.split = None;
        }
        profile.closed_tabs.retain(|closed| *closed != tab);
        profile.pinned_tabs.remove(&tab);
        profile.bookmarks.remove(&tab);
    }
}

fn path_error(error: io::Error, deleting: bool, window: &mut Window, cx: &mut App) {
    let message = match error.kind() {
        io::ErrorKind::AlreadyExists => "That name is already used in this folder.",
        io::ErrorKind::InvalidData | io::ErrorKind::NotFound => {
            "The file or folder changed on disk. Refresh Explorer and try again."
        }
        _ if deleting => "Could not move this item to Trash. Check its location and permissions.",
        _ => "Could not rename this item. Check its location and permissions.",
    };
    window.show_toast(ToastMessage::error(message), cx);
}

fn transfer_error(
    error: io::Error,
    completed: usize,
    total: usize,
    copying: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let message = match error.kind() {
        io::ErrorKind::AlreadyExists => "That name is already used in the destination folder.",
        io::ErrorKind::InvalidInput => "The items would be too deep in Query Files.",
        io::ErrorKind::FileTooLarge => {
            "The selected files or folders exceed the Query Files size limits."
        }
        io::ErrorKind::CrossesDevices => {
            "The item and destination are on different drives. Move it on the same drive."
        }
        io::ErrorKind::InvalidData | io::ErrorKind::NotFound => {
            "The file or folder changed on disk. Refresh Explorer and try again."
        }
        _ => "Check the destination and folder permissions.",
    };
    let message = if completed > 0 {
        let verb = if copying { "Copied" } else { "Moved" };
        format!("{verb} {completed} of {total} items. {message}")
    } else {
        let action = if copying { "copy" } else { "move" };
        format!("Could not {action} the selected items. {message}")
    };
    window.show_toast(ToastMessage::error(message), cx);
}

#[cfg(test)]
mod tests {
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    use super::{
        ConnectionFolder, DiskQuery, Engine, MovePlacement, QueryRelocation, relocate_on_disk,
    };
    use super::{QueryItemSource, move_destination};
    use std::path::Path;
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    use std::{fs, io};

    #[test]
    fn dropping_only_accepts_folders_inside_the_connection_outside_the_moved_subtree() {
        let root = Path::new("/test/queries");
        let folder = root.join("Reports");
        let child = folder.join("January");
        let source = QueryItemSource {
            entry: None,
            folder: true,
            path: folder.clone(),
        };
        assert_eq!(move_destination(root, &source, root), Some(folder.clone()));
        assert!(move_destination(root, &source, &folder).is_none());
        assert!(move_destination(root, &source, &child).is_none());
        assert!(move_destination(root, &source, Path::new("/test/other")).is_none());
        let file = QueryItemSource {
            entry: None,
            folder: false,
            path: root.join("sample.sql"),
        };
        assert_eq!(
            move_destination(root, &file, &folder),
            Some(folder.join("sample.sql"))
        );
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    #[test]
    fn moving_a_group_preserves_every_draft_and_preflights_all_destinations() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-query-drop-test").unwrap();
        let root = workspace.query_dir().unwrap();
        let from = root.join("Reports");
        let into = root.join("Archive");
        let target = into.join("Reports");
        fs::create_dir(&from).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("existing.sql"), "SELECT 0;").unwrap();
        let mut open = [
            DiskQuery::save_new(root.join("summary.sql"), "SELECT 1;".into()).unwrap(),
            DiskQuery::save_new(from.join("daily.sql"), "SELECT 2;".into()).unwrap(),
        ];
        let moves = [
            QueryRelocation {
                from: open[0].path.clone(),
                to: into.join("summary.sql"),
                folder: false,
            },
            QueryRelocation {
                from: from.clone(),
                to: target.clone(),
                folder: true,
            },
        ];
        let placement = MovePlacement {
            profile: 0,
            engine: Engine::Postgres,
            workspace: workspace.clone(),
            into: into.clone(),
        };
        let (completed, result) = relocate_on_disk(&moves, Some(&placement), &open, None);
        assert!(completed.is_empty());
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert!(!into.join("summary.sql").exists());
        assert_eq!(
            fs::read_to_string(target.join("existing.sql")).unwrap(),
            "SELECT 0;"
        );
        assert!(open.iter().all(|file| file.path.exists()));
        fs::rename(&into, root.join("OtherArchive")).unwrap();
        fs::create_dir(&into).unwrap();

        let (completed, result) = relocate_on_disk(&moves, Some(&placement), &open, None);
        assert_eq!(completed.len(), 2);
        result.unwrap();
        assert!(!from.exists());
        assert!(!open[0].path.exists());
        open[0].path = into.join("summary.sql");
        open[1].path = target.join("daily.sql");
        for (draft, edited) in open.into_iter().zip(["SELECT 3;", "SELECT 4;"]) {
            let saved = draft.save(edited.into()).unwrap();
            assert_eq!(fs::read_to_string(saved.path).unwrap(), edited);
        }
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    #[test]
    fn pasting_a_cut_rejects_a_replacement_before_moving_any_item() {
        use super::{QueryPath, ReviewedItems};
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-cut-identity").unwrap();
        let root = workspace.query_dir().unwrap();
        let into = root.join("Archive");
        fs::create_dir(&into).unwrap();
        let moves = ["a.sql", "b.sql"].map(|name| QueryRelocation {
            from: root.join(name),
            to: into.join(name),
            folder: false,
        });
        for item in &moves {
            fs::write(&item.from, "SELECT 1;").unwrap();
        }
        let reviewed: ReviewedItems = moves
            .iter()
            .map(|item| {
                (
                    item.from.clone(),
                    QueryPath::read(item.from.clone(), false).unwrap(),
                )
            })
            .collect();
        fs::rename(&moves[1].from, root.join("original.sql")).unwrap();
        fs::write(&moves[1].from, "SELECT 2;").unwrap();
        let placement = MovePlacement {
            profile: 0,
            engine: Engine::Postgres,
            workspace: workspace.clone(),
            into,
        };
        let (completed, result) = relocate_on_disk(&moves, Some(&placement), &[], Some(&reviewed));
        assert!(completed.is_empty());
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(moves[0].from.is_file());
        assert_eq!(fs::read_to_string(&moves[1].from).unwrap(), "SELECT 2;");
        assert!(!moves[0].to.exists());
        assert!(!moves[1].to.exists());
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    #[test]
    fn moving_a_folder_refuses_to_hide_a_query_beyond_the_tree_depth_limit() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-query-drop-depth-test")
                .unwrap();
        let root = workspace.query_dir().unwrap();
        let from = root.join("Reports");
        let into = root.join("a/b/c/d/e/f/g");
        fs::create_dir(&from).unwrap();
        fs::create_dir_all(&into).unwrap();
        fs::write(from.join("daily.sql"), "SELECT 1;").unwrap();
        let moves = [QueryRelocation {
            from: from.clone(),
            to: into.join("Reports"),
            folder: true,
        }];
        let placement = MovePlacement {
            profile: 0,
            engine: Engine::Postgres,
            workspace: workspace.clone(),
            into: into.clone(),
        };
        let (completed, result) = relocate_on_disk(&moves, Some(&placement), &[], None);
        assert!(completed.is_empty());
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert!(from.join("daily.sql").is_file());
        assert!(!moves[0].to.exists());
        fs::remove_dir_all(workspace.path()).unwrap();
    }
}
