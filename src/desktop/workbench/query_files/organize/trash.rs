use super::{
    ConnectionFolder, Engine, PathChange, QueryItemSource, QueryPath, Workbench,
    history::TransferItem, path_error,
};
use crate::desktop::{
    dialog::{ReviewButton, review_plan},
    toast::{ToastMessage, ToastWindowExt},
    workbench::{query::DiskQuery, query_files::MAX_ENTRIES},
};
use gpui_kit::*;
use std::{io, path::Path};

struct TrashTarget {
    source: QueryItemSource,
    snapshot: QueryPath,
    external_parent: Option<QueryPath>,
}

fn prepare_targets(
    sources: Vec<QueryItemSource>,
    root: Option<&Path>,
) -> io::Result<Vec<TrashTarget>> {
    let mut remaining = MAX_ENTRIES;
    sources
        .into_iter()
        .map(|source| {
            let snapshot = QueryPath::read(source.path.clone(), source.folder)?;
            let external_parent = if root.is_some_and(|root| source.path.starts_with(root)) {
                None
            } else {
                if source.folder {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                let parent = source.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
                Some(QueryPath::read(parent.to_owned(), true)?)
            };
            // Undo needs the item's identity. Redo also needs a bounded snapshot of its contents.
            let snapshot = match snapshot.clone().track_copy_contents(remaining) {
                Ok(tracked) => {
                    remaining -= tracked.snapshot().1.unwrap_or_default().len();
                    tracked
                }
                Err(_) => snapshot,
            };
            Ok(TrashTarget {
                source,
                snapshot,
                external_parent,
            })
        })
        .collect()
}

fn move_to_trash(
    targets: &[TrashTarget],
    open: &[DiskQuery],
) -> (Vec<Option<QueryPath>>, io::Result<()>) {
    for parent in targets
        .iter()
        .filter_map(|target| target.external_parent.as_ref())
    {
        if let Err(error) = parent.check_identity() {
            return (Vec::new(), Err(error));
        }
    }
    let paths = targets
        .iter()
        .map(|target| target.snapshot.clone())
        .collect::<Vec<_>>();
    QueryPath::trash_batch(&paths, open)
}

fn review_text(targets: &[TrashTarget], root: Option<&Path>) -> (String, String) {
    let count = targets.len();
    let noun = if count == 1 { "item" } else { "items" };
    let mut detail = format!("{count} {noun} will move to Finder Trash.");
    if targets.iter().any(|item| item.source.folder) {
        detail.push_str(" Folders include all their contents.");
    }
    let paths = targets
        .iter()
        .map(|target| {
            let path = &target.source.path;
            let label = root
                .and_then(|root| path.strip_prefix(root).ok())
                .unwrap_or(path);
            let mut name = match label.to_str() {
                Some(text) if !text.chars().any(char::is_control) => text.to_owned(),
                _ => format!("{label:?}"),
            };
            if target.source.folder {
                name.push('/');
            }
            name
        })
        .collect::<Vec<_>>()
        .join("\n");
    (detail, paths)
}

impl Workbench {
    pub(in crate::desktop::workbench) fn confirm_query_trash(
        &mut self,
        index: usize,
        sources: Vec<QueryItemSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if sources.is_empty() || !cfg!(target_os = "macos") {
            return;
        }
        for source in &sources {
            if let Err(message) = self.check_query_path_change(&source.path, true, cx) {
                window.show_toast(ToastMessage::error(message), cx);
                return;
            }
        }
        let workspace = self.profiles[index].folder.clone();
        let engine = self.profiles[index].draft.engine;
        let root = workspace
            .as_ref()
            .map(|folder| folder.path().join("queries"));
        cx.spawn_in(window, async move |view, cx| {
            let prepared = cx
                .background_executor()
                .spawn(async move {
                    let targets = prepare_targets(sources, root.as_deref())?;
                    let (detail, paths) = review_text(&targets, root.as_deref());
                    Ok::<_, io::Error>((targets, detail, paths))
                })
                .await;
            let review = view.update_in(cx, |view, window, cx| {
                let (targets, detail, paths) = match prepared {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        path_error(error, true, window, cx);
                        return None;
                    }
                };
                if !view.trash_targets_current(index, engine, workspace.as_ref(), &targets) {
                    window.show_toast(
                        ToastMessage::error("The selection changed. Review the files again."),
                        cx,
                    );
                    return None;
                }
                let receipt = review_plan(
                    "Move to Trash?",
                    detail,
                    Some(crate::desktop::dialog::Preview::text(paths)),
                    ReviewButton::Danger("Trash"),
                    window,
                    cx,
                );
                Some((targets, receipt))
            });
            let Ok(Some((targets, receipt))) = review else {
                return;
            };
            if receipt.recv().await != Ok(true) {
                return;
            }
            let _ = view.update_in(cx, |view, window, cx| {
                if !view.trash_targets_current(index, engine, workspace.as_ref(), &targets) {
                    window.show_toast(
                        ToastMessage::error("The selection changed. Review the files again."),
                        cx,
                    );
                    return;
                }
                if let Err(message) = view.trash_reviewed_targets(index, targets, window, cx) {
                    window.show_toast(ToastMessage::error(message), cx);
                }
            });
        })
        .detach();
    }

    fn trash_targets_current(
        &self,
        index: usize,
        engine: Engine,
        workspace: Option<&ConnectionFolder>,
        targets: &[TrashTarget],
    ) -> bool {
        self.profiles.get(index).is_some_and(|profile| {
            profile.draft.engine == engine
                && profile.folder.as_ref() == workspace
                && targets.iter().all(|target| {
                    let source = &target.source;
                    match source.entry {
                        Some(id) => profile.query_files.entries.get(&id).is_some_and(|entry| {
                            entry.path == source.path && entry.folder == source.folder
                        }),
                        None => profile.query_draft().file_path() == Some(source.path.as_path()),
                    }
                })
        })
    }

    fn trash_reviewed_targets(
        &mut self,
        index: usize,
        targets: Vec<TrashTarget>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let paths: Vec<_> = targets.iter().map(|t| t.source.path.clone()).collect();
        let affected = paths
            .iter()
            .map(|path| self.check_query_path_change(path, true, cx))
            .collect::<Result<Vec<_>, _>>()?;
        let open = affected
            .iter()
            .flat_map(|group| self.query_path_snapshots(group))
            .collect::<Vec<_>>();
        let profile = &self.profiles[index];
        let engine = profile.draft.engine;
        let workspace = profile.folder.clone();
        let console = profile.query_draft().file_path().map(Path::to_owned);
        self.invalidate_query_file_listings();
        let task = cx.spawn_in(window, async move |view, cx| {
            let (targets, receipts, result) = cx.background_executor().spawn(async move {
                let (receipts, result) = move_to_trash(&targets, &open);
                (targets, receipts, result)
            }).await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.query_path_change = None;
                let count = receipts.len();
                let total = targets.len();
                let mut undo = Vec::new();
                for ((target, affected), receipt) in targets.into_iter().zip(affected).zip(receipts) {
                    let path = target.source.path;
                    view.remove_trashed_query_paths(index, &path, &affected, window, cx);
                    if let Some(current) = receipt {
                        undo.push(TransferItem {
                            current,
                            restore_console: console.as_ref() == Some(&path),
                            destination: path,
                            external_parent: target.external_parent,
                        });
                    }
                }
                let tracked = undo.len();
                if tracked > 0 {
                    view.record_query_delete(index, engine, workspace, undo);
                }
                if count > 0 {
                    view.persist_session(window, cx);
                }
                if let Err(error) = result {
                    super::history::history_error("Move to Trash", error, count, total, window, cx);
                } else if count == tracked {
                    let noun = if count == 1 { "item" } else { "items" };
                    window.show_toast(ToastMessage::success(format!("Moved {count} {noun} to Trash. Press ⌘Z in Query Files to undo.")), cx);
                }
                if tracked < count {
                    window.show_toast(ToastMessage::warning("Finder did not return every Trash location. Use Put Back in Finder for those items."), cx);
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

#[cfg(test)]
mod tests {
    use super::{ConnectionFolder, QueryItemSource, prepare_targets, review_text};
    use std::fs;

    #[test]
    fn review_distinguishes_external_paths_and_folders_and_escapes_control_characters() {
        let workspace = ConnectionFolder::create(&std::env::temp_dir(), "trash-review").unwrap();
        let root = workspace.query_dir().unwrap();
        let folder = root.join("Reports");
        let file = workspace.path().join("outside.sql");
        // U+0085 is a control character permitted in filenames on Windows and Unix.
        let unusual = root.join("one\u{85}two.sql");
        fs::create_dir(&folder).unwrap();
        fs::write(&file, "SELECT 1").unwrap();
        fs::write(&unusual, "").unwrap();
        let sources =
            [(folder, true), (file.clone(), false), (unusual, false)].map(|(path, folder)| {
                QueryItemSource {
                    entry: None,
                    path,
                    folder,
                }
            });
        let targets = prepare_targets(sources.into(), Some(&root)).unwrap();
        let (detail, list) = review_text(&targets, Some(&root));
        assert_eq!(
            detail,
            "3 items will move to Finder Trash. Folders include all their contents."
        );
        assert_eq!(
            list.lines().collect::<Vec<_>>(),
            ["Reports/", file.to_str().unwrap(), r#""one\u{85}two.sql""#]
        );
        assert!(targets[0].external_parent.is_none());
        assert!(targets[1].external_parent.is_some());
        fs::remove_dir_all(workspace.path()).unwrap();
    }
}
