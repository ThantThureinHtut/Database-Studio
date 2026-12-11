use super::{DiskQuery, Engine, Path, Run, Save, TrashedQuery, Workbench};
use crate::desktop::toast::{ToastMessage, ToastWindowExt};
use crate::desktop::workbench::Tab;
use gpui_kit::*;

const BUSY: &str = "Wait for the query or file operation to finish.";
const CHANGED: &str = "The query file changed or moved on disk. Reopen it before deleting.";
const REDO_CHANGED: &str = "The restored file changed or moved. Review it before deleting again.";

enum DeleteTarget {
    Confirmed(DiskQuery),
    Restored(TrashedQuery),
}

impl DeleteTarget {
    fn path(&self) -> &Path {
        match self {
            Self::Confirmed(disk) => &disk.path,
            Self::Restored(restored) => &restored.original,
        }
    }

    fn delete(self) -> std::io::Result<Option<TrashedQuery>> {
        match self {
            Self::Confirmed(disk) => disk.delete(),
            Self::Restored(restored) => restored.redo_delete(),
        }
    }
}

impl Workbench {
    pub(in crate::desktop::workbench) fn confirm_delete_query_file(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &self.profiles[index];
        let engine = profile.draft.engine;
        let draft = profile.query_draft();
        let Some(path) = draft.file_path().filter(|path| is_sql_file(path)) else {
            return;
        };
        let path = path.to_owned();
        let open_disk = draft.file.disk.clone();
        if let Err(message) = self.check_query_delete_target(index, engine, &path, cx) {
            window.show_toast(ToastMessage::error(message), cx);
            return;
        }

        let prepare = cx
            .background_executor()
            .spawn(async move { open_disk.map_or_else(|| DiskQuery::open(&path), Ok) });
        cx.spawn_in(window, async move |view, cx| {
            let result = prepare.await;
            let _ = view.update_in(cx, |view, window, cx| match result {
                Ok(disk) => {
                    if let Err(message) =
                        view.check_query_delete_target(index, engine, &disk.path, cx)
                    {
                        window.show_toast(ToastMessage::error(message), cx);
                        return;
                    }
                    view.show_delete_query_dialog(index, engine, disk, window, cx);
                }
                Err(error) => window.show_toast(ToastMessage::error(delete_error(&error)), cx),
            });
        })
        .detach();
    }

    fn check_query_delete_target(
        &self,
        index: usize,
        engine: Engine,
        path: &Path,
        cx: &App,
    ) -> Result<(), &'static str> {
        if self.query_path_change.is_some()
            || self
                .profiles
                .iter()
                .any(|profile| profile.query_files.changing())
        {
            return Err(BUSY);
        }
        let profile = &self.profiles[index];
        if profile.draft.engine != engine || profile.query_draft().file_path() != Some(path) {
            return Err("The connection or query file changed. Open Delete again.");
        }
        for (key, draft) in self
            .profiles
            .iter()
            .flat_map(|profile| profile.query_drafts())
        {
            if draft.file_path() == Some(path)
                && (draft.file.busy()
                    || matches!(draft.save, Save::Saving { .. })
                    || matches!(draft.run, Run::Running { .. }))
            {
                return Err(BUSY);
            }
            if draft.file_path() == Some(path)
                && key.tab() != Tab::Query
                && draft.dirty(key.engine(), cx)
            {
                return Err("Save or close the linked query tab before deleting this file.");
            }
        }
        Ok(())
    }

    fn show_delete_query_dialog(
        &mut self,
        index: usize,
        engine: Engine,
        disk: DiskQuery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revisions = self.linked_query_revisions(&disk.path);
        let dirty = self
            .profiles
            .iter()
            .flat_map(|profile| profile.queries.iter().flatten())
            .any(|draft| {
                draft.file_path() == Some(disk.path.as_path())
                    && !draft.waiting_for_linked_file()
                    && draft.editor.read(cx).text().slice(..) != disk.text().unwrap_or_default()
            });
        let (title, detail, action) = if cfg!(target_os = "macos") {
            (
                "Move query file to Trash?",
                "You can restore this file from Trash.",
                "Move to Trash",
            )
        } else {
            (
                "Permanently delete query file?",
                "This removes the file from disk.",
                "Delete File",
            )
        };
        let confirmation = crate::desktop::dialog::confirm(
            title,
            disk.name(),
            format!("{detail}\n{}", disk.path.display()),
            dirty.then_some("Unsaved edits to this file will be lost."),
            action,
            window,
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            if confirmation.recv().await != Ok(true) {
                return;
            }
            let _ = view.update_in(cx, |view, window, cx| {
                let result = if view.linked_query_revisions(&disk.path) == revisions {
                    view.delete_query_file(index, engine, DeleteTarget::Confirmed(disk), window, cx)
                } else {
                    Err("The query changed. Review it again before deleting.")
                };
                if let Err(message) = result {
                    window.show_toast(ToastMessage::error(message), cx);
                }
            });
        })
        .detach();
    }

    fn linked_query_revisions(&self, path: &Path) -> Vec<(usize, usize, u64)> {
        self.profiles
            .iter()
            .enumerate()
            .flat_map(|(profile, view)| {
                view.queries
                    .iter()
                    .enumerate()
                    .filter_map(move |(engine, draft)| {
                        let draft = draft.as_ref()?;
                        (draft.file_path() == Some(path)).then_some((
                            profile,
                            engine,
                            draft.file.revision,
                        ))
                    })
            })
            .collect()
    }

    fn delete_query_file(
        &mut self,
        index: usize,
        engine: Engine,
        target: DeleteTarget,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        self.check_query_delete_target(index, engine, target.path(), cx)?;
        let path = target.path().to_owned();
        let redo = matches!(target, DeleteTarget::Restored(_));
        let delete = cx
            .background_executor()
            .spawn(async move { target.delete() });
        let task = cx.spawn_in(window, async move |view, cx| {
            let result = delete.await;
            let _ = view.update_in(cx, |view, window, cx| {
                let stale_redo = redo && result.as_ref().is_err_and(target_changed);
                if let Some(draft) = view.profiles[index].queries[engine as usize].as_mut() {
                    draft.file.delete = None;
                    if stale_redo {
                        draft.file.redo_delete = None;
                    }
                }
                match result {
                    Ok(trashed) => view.finish_query_delete(&path, trashed, window, cx),
                    Err(error) => {
                        let message = if stale_redo {
                            view.persist_session(window, cx);
                            REDO_CHANGED
                        } else {
                            delete_error(&error)
                        };
                        window.show_toast(ToastMessage::error(message), cx);
                    }
                }
                cx.notify();
            });
        });
        self.profiles[index].query_draft_mut().file.delete = Some(task);
        cx.notify();
        Ok(())
    }

    pub(in crate::desktop::workbench) fn redo_delete_query_file(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &self.profiles[index];
        let engine = profile.draft.engine;
        let draft = profile.query_draft();
        let Some(restored) = draft
            .restored_query_for_redo()
            .cloned()
            .filter(|_| draft.can_redo_delete())
        else {
            return;
        };
        // The original confirmation covered the restored version. Keep any later draft edits.
        if self
            .profiles
            .iter()
            .flat_map(|profile| profile.queries.iter().flatten())
            .any(|draft| {
                draft.file.disk.as_ref().is_some_and(|disk| {
                    disk.path == restored.original
                        && disk.text().ok() != Some(draft.editor.read(cx).value().as_ref())
                })
            })
        {
            window.show_toast(
                ToastMessage::error(
                    "This SQL file has unsaved edits. Review them before deleting again.",
                ),
                cx,
            );
            return;
        }
        if let Err(message) =
            self.delete_query_file(index, engine, DeleteTarget::Restored(restored), window, cx)
        {
            window.show_toast(ToastMessage::error(message), cx);
        }
    }

    fn finish_query_delete(
        &mut self,
        path: &Path,
        trashed: Option<TrashedQuery>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for index in 0..self.profiles.len() {
            for engine in Engine::ALL {
                if self.profiles[index].queries[engine as usize]
                    .as_ref()
                    .and_then(|draft| draft.file_path())
                    != Some(path)
                {
                    continue;
                }
                if engine == self.profiles[index].draft.engine {
                    let detached = self.profiles[index].detached_tabs.remove(&Tab::Query);
                    if let Some(detached) = detached {
                        let _ = detached.update(cx, |_, window, _| window.remove_window());
                    }
                    if self.active == Some(index) {
                        self.close_tab_set_now(index, &[Tab::Query], window, cx);
                    }
                    let profile = &mut self.profiles[index];
                    profile.query_open = false;
                    if profile.split.is_some_and(|split| split.tab == Tab::Query) {
                        profile.split = None;
                    }
                    profile.closed_tabs.retain(|tab| *tab != Tab::Query);
                    profile.pinned_tabs.remove(&Tab::Query);
                    profile.bookmarks.remove(&Tab::Query);
                    self.query_file_removed(index, window, cx);
                    self.refresh_query_files(index, true, window, cx);
                }
                let mut draft =
                    Self::new_query(index, engine, self.profiles[index].draft.live, window, cx);
                draft.hide_query_entry();
                draft.remember_deleted_query(trashed.clone());
                self.profiles[index].queries[engine as usize] = Some(draft);
            }
        }
        self.remove_legacy_trashed_aliases(path, window, cx);
        self.persist_session(window, cx);
    }

    pub(in crate::desktop::workbench) fn undo_delete_query_file(
        &mut self,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.query_path_change.is_some() {
            return;
        }
        let profile = &self.profiles[index];
        let engine = profile.draft.engine;
        let draft = profile.query_draft();
        let Some(trashed) = draft
            .last_deleted_query()
            .cloned()
            .filter(|_| draft.can_undo_delete())
        else {
            return;
        };
        if self
            .profiles
            .iter()
            .flat_map(|profile| profile.queries.iter().flatten())
            .any(|draft| {
                draft.last_deleted_query() == Some(&trashed) && draft.query_restore_in_progress()
            })
        {
            return;
        }
        let task = cx.spawn_in(window, async move |view, cx| {
            let pending = trashed.clone();
            let result = cx
                .background_executor()
                .spawn(async move { pending.restore() })
                .await;
            #[cfg(target_os = "macos")]
            let result = if result
                .as_ref()
                .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied)
            {
                restore_with_finder(&trashed, cx).await
            } else {
                result
            };
            let _ = view.update_in(cx, |view, window, cx| {
                if let Some(draft) = view.profiles[index].queries[engine as usize].as_mut() {
                    draft.file.restore = None;
                }
                match result {
                    Ok(()) => {
                        for draft in view
                            .profiles
                            .iter_mut()
                            .flat_map(|profile| profile.queries.iter_mut().flatten())
                        {
                            if draft.last_deleted_query() == Some(&trashed) {
                                draft.remember_deleted_query(None);
                                if !draft.query_listed() {
                                    draft.restore_file_link(trashed.original.clone());
                                    draft.remember_restored_query(trashed.clone());
                                    draft.editor.update(cx, |editor, cx| {
                                        editor.set_value("", window, cx);
                                    });
                                }
                            }
                        }
                        view.persist_session(window, cx);
                    }
                    Err(error) => {
                        window.show_toast(ToastMessage::error(restore_error(&error)), cx);
                    }
                }
                cx.notify();
            });
        });
        self.profiles[index].query_draft_mut().file.restore = Some(task);
        cx.notify();
    }
}

#[cfg(target_os = "macos")]
async fn restore_with_finder(
    trashed: &TrashedQuery,
    cx: &mut AsyncWindowContext,
) -> std::io::Result<()> {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSArray, NSURL};
    use std::{io::ErrorKind, time::Duration};

    cx.update(|window, cx| {
        let url = NSURL::from_file_path(&trashed.trash).ok_or(ErrorKind::InvalidInput)?;
        window.show_toast(
            ToastMessage::info("Choose Put Back in Finder to restore the SQL file.").persistent(),
            cx,
        );
        NSWorkspace::sharedWorkspace()
            .activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
        Ok::<_, std::io::Error>(())
    })
    .map_err(|_| ErrorKind::Interrupted)??;

    let pending = trashed.clone();
    let executor = cx.background_executor().clone();
    let timer = executor.clone();
    executor
        .spawn(async move {
            for _ in 0..180 {
                timer.timer(Duration::from_millis(500)).await;
                if pending.is_back_at_original_path()? {
                    return Ok(());
                }
            }
            Err(ErrorKind::TimedOut.into())
        })
        .await
}

pub(in crate::desktop::workbench) fn is_sql_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case("sql"))
}

fn target_changed(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::InvalidData | std::io::ErrorKind::NotFound
    )
}

fn delete_error(error: &std::io::Error) -> &'static str {
    match error.kind() {
        _ if target_changed(error) => CHANGED,
        _ if cfg!(target_os = "macos") => "Could not move the SQL file to Trash.",
        _ => "Could not delete the SQL file. Check the folder and file permissions.",
    }
}

fn restore_error(error: &std::io::Error) -> &'static str {
    match error.kind() {
        std::io::ErrorKind::AlreadyExists => {
            "A file already uses the original name. Move it before undoing the deletion."
        }
        std::io::ErrorKind::InvalidData => {
            "The file in Trash has changed. Check it in Finder before restoring it."
        }
        std::io::ErrorKind::NotFound => {
            "The file is missing from Trash or its original folder is unavailable."
        }
        std::io::ErrorKind::TimedOut => {
            "After putting the file back in Finder, choose Undo Delete again to relink it."
        }
        _ => "Could not restore the file from Trash. Check the folder permissions.",
    }
}
