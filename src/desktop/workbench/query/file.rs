mod delete;
mod disk;
pub(in crate::desktop::workbench) use disk::{DiskQuery, QueryPath, QueryPathStamp};
pub(in crate::desktop::workbench) use disk::{
    TrashIdentity, TrashedQuery, write_connection_file, write_private_file,
};

use super::{MAX_FILE_BYTES, QueryDraft, QuerySource, Run, Save, save_error};
use crate::desktop::{
    chrome::{command, hover_hint, icon_button},
    demo::relational,
    profile::Engine,
    status::{Notice, State, Target},
    toast::{ToastMessage, ToastWindowExt},
    workbench::Workbench,
};
use gpui_kit::component::{
    ActiveTheme, Disableable, WindowExt,
    button::{Button, ButtonVariants},
    label::Label,
};
use gpui_kit::{assets::IconName, *};
use std::{
    io,
    path::{Path, PathBuf},
};

actions!(
    datastudio_query_file,
    [OpenQueryFile, ImportSqlFile, ExportSqlFile, ReloadQueryFile]
);

#[derive(Default)]
pub(super) struct QueryFile {
    name: Option<String>,
    pub(super) disk: Option<DiskQuery>,
    linked_path: Option<PathBuf>,
    revision: u64,
    open: Option<Task<()>>,
    export: Option<Task<()>>,
    delete: Option<Task<()>>,
    restore: Option<Task<()>>,
    last_deleted: Option<TrashedQuery>,
    redo_delete: Option<TrashedQuery>,
    unlisted: bool,
    error: Option<&'static str>,
}

impl QueryFile {
    pub(super) fn is_deleting(&self) -> bool {
        self.delete.is_some()
    }

    pub(super) fn busy(&self) -> bool {
        self.open.is_some() || self.export.is_some() || self.is_deleting() || self.restore.is_some()
    }

    pub(super) fn bind_disk(&mut self, disk: DiskQuery) {
        if self
            .redo_delete
            .as_ref()
            .is_some_and(|restored| restored.original != disk.path)
        {
            self.redo_delete = None;
        }
        self.name = Some(disk.name());
        self.linked_path = None;
        self.disk = Some(disk);
        self.unlisted = false;
    }

    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn edited(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.clear_status();
    }

    pub(super) fn clear_status(&mut self) {
        self.error = None;
    }

    pub(super) fn cancel_open(&mut self) {
        self.open = None;
        self.clear_status();
    }

    pub(super) fn notice(&self, target: Target) -> Option<Notice> {
        if self.restore.is_some() {
            Some(Notice::new(State::Loading, target).detail("Restoring query file…"))
        } else if self.delete.is_some() {
            Some(Notice::new(State::Loading, target).detail("Deleting query file…"))
        } else if self.open.is_some() {
            Some(Notice::new(State::Loading, target).detail("Opening query file…"))
        } else if self.export.is_some() {
            Some(Notice::new(State::Loading, target).detail("Exporting SQL file…"))
        } else {
            self.error
                .map(|error| Notice::new(State::Failed, target).detail(error))
        }
    }
}

impl QueryDraft {
    pub(in crate::desktop::workbench) fn disk_snapshot(&self) -> Option<DiskQuery> {
        self.file.disk.clone()
    }

    pub(in crate::desktop::workbench) fn rebase_file_path(
        &mut self,
        from: &Path,
        to: &Path,
    ) -> bool {
        let rebase = |path: &Path| -> Option<PathBuf> {
            let suffix = path.strip_prefix(from).ok()?;
            Some(if suffix.as_os_str().is_empty() {
                to.to_owned()
            } else {
                to.join(suffix)
            })
        };
        let mut changed = false;
        if let Some(disk) = &mut self.file.disk
            && let Some(path) = rebase(&disk.path)
        {
            disk.path = path;
            self.file.name = Some(disk.name());
            changed = true;
        }
        if let Some(path) = self.file.linked_path.as_deref().and_then(rebase) {
            self.file.name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
            self.file.linked_path = Some(path);
            changed = true;
        }
        for receipt in [&mut self.file.last_deleted, &mut self.file.redo_delete]
            .into_iter()
            .flatten()
        {
            if let Ok(suffix) = receipt.original.strip_prefix(from)
                && !suffix.as_os_str().is_empty()
            {
                receipt.original = to.join(suffix);
                changed = true;
            }
        }
        if self
            .file
            .redo_delete
            .as_ref()
            .is_some_and(|receipt| receipt.original == from)
        {
            self.file.redo_delete = None;
            changed = true;
        }
        if changed {
            self.file.clear_status();
        }
        changed
    }

    fn needs_discard_confirmation(&self, engine: Engine, incoming: &str, cx: &App) -> bool {
        if self.waiting_for_linked_file() {
            return false;
        }
        self.dirty(engine, cx) && self.editor.read(cx).text().slice(..) != incoming
    }

    pub(in crate::desktop::workbench) fn remember_deleted_query(
        &mut self,
        file: Option<TrashedQuery>,
    ) {
        self.file.last_deleted = file;
    }

    pub(in crate::desktop::workbench) fn last_deleted_query(&self) -> Option<&TrashedQuery> {
        self.file.last_deleted.as_ref()
    }

    pub(in crate::desktop::workbench) fn can_undo_delete(&self) -> bool {
        cfg!(target_os = "macos")
            && self.last_deleted_query().is_some()
            && !self.query_listed()
            && !self.file.busy()
    }

    pub(in crate::desktop::workbench) fn can_redo_delete(&self) -> bool {
        cfg!(target_os = "macos") && !self.file.busy() && self.restored_query_for_redo().is_some()
    }

    pub(in crate::desktop::workbench) fn restored_query_for_redo(&self) -> Option<&TrashedQuery> {
        self.file.redo_delete.as_ref().filter(|restored| {
            self.query_listed() && self.file_path() == Some(restored.original.as_path())
        })
    }

    pub(in crate::desktop::workbench) fn remember_restored_query(&mut self, file: TrashedQuery) {
        self.file.redo_delete = Some(file);
    }

    pub(in crate::desktop::workbench) fn query_restore_in_progress(&self) -> bool {
        self.file.restore.is_some()
    }

    pub(in crate::desktop::workbench) fn can_delete_query_file(&self) -> bool {
        self.file_path().is_some_and(delete::is_sql_file)
    }

    pub(in crate::desktop::workbench) fn query_listed(&self) -> bool {
        !self.file.unlisted
    }

    pub(in crate::desktop::workbench) fn hide_query_entry(&mut self) {
        self.file.unlisted = true;
    }

    pub(in crate::desktop::workbench) fn show_query_entry(&mut self) -> bool {
        std::mem::take(&mut self.file.unlisted)
    }

    pub(in crate::desktop::workbench) fn restore_file_link(&mut self, path: PathBuf) {
        self.file.name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        self.file.linked_path = Some(path);
        self.file.unlisted = false;
    }

    pub(super) fn waiting_for_linked_file(&self) -> bool {
        self.file.linked_path.is_some()
    }

    pub(in crate::desktop::workbench) fn file_label(&self, engine: Engine) -> &str {
        self.file.name.as_deref().unwrap_or_else(|| {
            if self.history_text.is_none() {
                engine.editor().0
            } else {
                match engine {
                    Engine::Mongo => "history-query.json",
                    Engine::Redis => "history-query.redis",
                    _ => "history-query.sql",
                }
            }
        })
    }

    pub(in crate::desktop::workbench) fn has_file_on_disk(&self) -> bool {
        self.file_path().is_some()
    }

    pub(in crate::desktop::workbench) fn file_path(&self) -> Option<&Path> {
        self.file
            .disk
            .as_ref()
            .map(|disk| disk.path.as_path())
            .or(self.file.linked_path.as_deref())
    }

    pub(in crate::desktop::workbench) fn file_reference(&self, engine: Engine) -> String {
        self.file_path().map_or_else(
            || self.file_label(engine).to_owned(),
            |path| path.display().to_string(),
        )
    }
}

pub(super) fn open_button(
    index: usize,
    sql: bool,
    unavailable: bool,
    cx: &Context<Workbench>,
) -> Button {
    let label = if sql {
        "Import SQL file"
    } else {
        "Open query file"
    };
    hover_hint(
        icon_button("open-query-file", IconName::FolderOpen, label),
        label,
        Some((&OpenQueryFile, "DataStudioWorkbench")),
    )
    .size(px(26.))
    .disabled(unavailable)
    .on_click(cx.listener(move |view, _, window, cx| view.open_query_file(index, window, cx)))
}

pub(super) fn export_button(
    source: QuerySource,
    unavailable: bool,
    cx: &Context<Workbench>,
) -> Button {
    hover_hint(
        icon_button("export-sql-file", IconName::FileDown, "Export SQL file"),
        "Export SQL file",
        Some((&ExportSqlFile, "DataStudioQuery")),
    )
    .size(px(26.))
    .disabled(unavailable)
    .on_click(cx.listener(move |view, _, window, cx| view.export_sql_file(source, window, cx)))
}

pub(in crate::desktop::workbench) struct LoadedQuery {
    pub disk: DiskQuery,
    pub text: String,
}

pub(in crate::desktop::workbench) fn check_extension(
    path: &Path,
    engine: Engine,
) -> Result<(), &'static str> {
    let extension = path.extension().and_then(|suffix| suffix.to_str());
    let accepts =
        |candidate: &str| extension.is_some_and(|suffix| suffix.eq_ignore_ascii_case(candidate));
    match engine {
        Engine::Mongo if !accepts("json") => return Err("Choose a MongoDB .json query file."),
        Engine::Redis if !accepts("txt") && !accepts("redis") => {
            return Err("Choose a Redis .txt or .redis query file.");
        }
        Engine::Postgres | Engine::Mysql | Engine::SqlServer | Engine::Sqlite
            if !accepts("sql") =>
        {
            return Err("Choose a .sql query file.");
        }
        _ => {}
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::desktop::workbench) enum QueryReadError {
    Missing,
    Other(&'static str),
}

impl QueryReadError {
    pub(in crate::desktop::workbench) fn message(self) -> &'static str {
        match self {
            Self::Missing => "The query file is missing from its saved location.",
            Self::Other(message) => message,
        }
    }
}

impl From<&'static str> for QueryReadError {
    fn from(message: &'static str) -> Self {
        Self::Other(message)
    }
}

pub(in crate::desktop::workbench) fn read_query_file(
    path: &Path,
    engine: Engine,
) -> Result<LoadedQuery, QueryReadError> {
    check_extension(path, engine)?;
    let disk = DiskQuery::open(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => QueryReadError::Missing,
        io::ErrorKind::PermissionDenied => "Permission to read this query file was denied.".into(),
        io::ErrorKind::InvalidInput => "Choose a regular query file.".into(),
        io::ErrorKind::FileTooLarge => "Query files are limited to 1 MiB.".into(),
        _ => "Could not read the query file.".into(),
    })?;
    let text = disk.text()?.to_owned();
    Ok(LoadedQuery { disk, text })
}

fn read_reload_file(path: &Path, engine: Engine) -> Result<LoadedQuery, QueryReadError> {
    let resolved = path.canonicalize().map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => QueryReadError::Missing,
        io::ErrorKind::PermissionDenied => "Permission to read this query file was denied.".into(),
        _ => "Could not read the query file.".into(),
    })?;
    if resolved != path {
        return Err(
            "The saved path now points to a different location. Open that file separately.".into(),
        );
    }
    let loaded = read_query_file(path, engine)?;
    loaded
        .disk
        .unchanged()
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => QueryReadError::Missing,
            _ => "The file changed while it was being read. Try reloading again.".into(),
        })?;
    Ok(loaded)
}

pub(in crate::desktop::workbench) fn reveal_in_finder(
    path: PathBuf,
    window: &mut Window,
    cx: &mut App,
) {
    if !cfg!(target_os = "macos") {
        return;
    }
    window
        .spawn(cx, async move |cx| {
            let shown = cx
                .background_executor()
                .spawn(async move {
                    std::process::Command::new("/usr/bin/open")
                        .arg("-R")
                        .arg(path)
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .is_ok_and(|status| status.success())
                })
                .await;
            if !shown {
                let _ = cx.update(|window, cx| {
                    window.show_toast(
                        ToastMessage::error(
                            "Could not show this item in Finder. Check whether it still exists.",
                        ),
                        cx,
                    );
                });
            }
        })
        .detach();
}

pub(super) fn linked_query_placeholder(
    index: usize,
    draft: &QueryDraft,
    path_locked: bool,
    cx: &Context<Workbench>,
) -> impl IntoElement {
    let opening = draft.file.open.is_some();
    let busy = draft.file.busy() || path_locked;
    let theme = cx.theme();
    let heading = if opening {
        "Opening query file…"
    } else if draft.file.error.is_some() {
        "Query file unavailable"
    } else {
        "Open the linked query file"
    };
    let color = if draft.file.error.is_some() {
        theme.danger
    } else {
        theme.foreground
    };
    div()
        .id("linked-query-status")
        .track_focus(&draft.editor.read(cx).focus_handle(cx))
        .tab_stop(false)
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .px_4()
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .max_w(px(440.))
                .items_center()
                .text_center()
                .gap_2()
                .child(
                    Label::new(heading)
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color),
                )
                .children(
                    draft
                        .file
                        .error
                        .map(|error| Label::new(error).text_color(theme.foreground)),
                )
                .children(draft.file.linked_path.as_ref().map(|path| {
                    Label::new(path.to_string_lossy().into_owned())
                        .max_w_full()
                        .truncate()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                }))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap_2()
                        .child(
                            command("retry-linked-query", IconName::RotateCw, "Retry")
                                .disabled(busy)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.load_linked_query(index, window, cx)
                                })),
                        )
                        .child(
                            command(
                                "choose-another-query",
                                IconName::FolderOpen,
                                "Open Another File…",
                            )
                            .primary()
                            .disabled(busy)
                            .on_click(cx.listener(
                                move |view, _, window, cx| view.open_query_file(index, window, cx),
                            )),
                        ),
                ),
        )
}

fn write_sql_copy(mut path: PathBuf, text: String) -> Result<(), &'static str> {
    if path.extension().is_none() {
        path.set_extension("sql");
    }
    check_extension(&path, Engine::Sqlite)?;
    DiskQuery::save_new(path, text)
        .map(|_| ())
        .map_err(save_error)
}

impl Workbench {
    pub(in crate::desktop::workbench) fn import_sql_file(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.active
            && relational(self.profiles[index].draft.engine)
        {
            self.open_query_file(index, window, cx);
        } else {
            window.show_toast(
                ToastMessage::info("Open a SQL connection before importing a SQL file."),
                cx,
            );
        }
    }

    pub(super) fn export_sql_file(
        &mut self,
        source: QuerySource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.query_path_change.is_some() {
            return;
        }
        let engine = source.key.engine();
        let Some(draft) = self.query_document_mut(source) else {
            return;
        };
        if !relational(engine)
            || draft.waiting_for_linked_file()
            || draft.file.busy()
            || matches!(draft.save, Save::Saving { .. })
        {
            return;
        }
        let editor = draft.editor.read(cx);
        if editor.text().len() > MAX_FILE_BYTES {
            window.show_toast(ToastMessage::error("Query files are limited to 1 MiB."), cx);
            return;
        }
        let text = editor.text().to_string();
        let name = Path::new(draft.file_label(engine))
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("query");
        let name = format!("{name}-copy.sql");
        let directory = draft
            .file_path()
            .and_then(Path::parent)
            .map(Path::to_owned)
            .or_else(std::env::home_dir)
            .unwrap_or_else(|| ".".into());
        let picker = cx.prompt_for_new_path(&directory, Some(&name));
        draft.file.clear_status();
        draft.file.export = Some(cx.spawn_in(window, async move |view, cx| {
            let outcome = match picker.await {
                Ok(Ok(Some(path))) => {
                    cx.background_executor()
                        .spawn(async move { write_sql_copy(path, text).map(Some) })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err("Could not open the export dialog."),
            };
            let _ = view.update_in(cx, |view, window, cx| {
                if let Some(draft) = view.query_document_mut(source) {
                    draft.file.export = None;
                    match outcome {
                        Ok(Some(())) => {
                            window.show_toast(ToastMessage::success("SQL file exported."), cx);
                        }
                        Ok(None) => {}
                        Err(message) => {
                            draft.file.error = Some(message);
                            window.show_toast(ToastMessage::error(message), cx);
                        }
                    }
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(in crate::desktop::workbench) fn rename_query_file(
        &mut self,
        index: usize,
        engine: Engine,
        name: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let draft = self.profiles[index].query_draft_mut();
        if draft.file.busy() || matches!(draft.save, Save::Saving { .. }) {
            return Err("Wait for the file operation to finish.");
        }
        if draft.waiting_for_linked_file() {
            return Err("Open the linked query file before renaming it.");
        }
        if name.starts_with('.')
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
        {
            return Err("Enter a filename without a folder path.");
        }
        check_extension(Path::new(name), engine)?;
        draft.file.clear_status();
        draft.save = Save::Idle;
        let Some(path) = draft.file.disk.as_ref().map(|disk| disk.path.clone()) else {
            draft.file.name = Some(name.to_owned());
            cx.notify();
            return Ok(());
        };
        self.rename_query_path(index, path, false, name.to_owned(), window, cx)
    }

    pub(in crate::desktop::workbench) fn open_query_file(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_query_picker(index, window, cx);
    }

    pub(in crate::desktop::workbench) fn load_linked_query(
        &mut self,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.query_path_change.is_some() {
            return;
        }
        let engine = self.profiles[index].draft.engine;
        let source = QuerySource {
            profile: index,
            key: super::QueryKey::Console(engine),
        };
        if self.profiles[index].query_draft().waiting_for_linked_file() {
            self.load_query_file(source, false, window, cx);
        }
    }

    pub(in crate::desktop::workbench) fn reload_query_file(
        &mut self,
        source: QuerySource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self
            .query_document(source)
            .filter(|draft| draft.has_file_on_disk())
        else {
            window.show_toast(
                ToastMessage::info("Save this query to a file before reloading it."),
                cx,
            );
            return;
        };
        if draft.save_busy() || matches!(draft.run, Run::Running { .. }) {
            window.show_toast(
                ToastMessage::info("Wait for the query’s current operation to finish."),
                cx,
            );
            return;
        }
        self.load_query_file(source, true, window, cx);
    }

    fn load_query_file(
        &mut self,
        source: QuerySource,
        reload: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let index = source.profile;
        let engine = source.key.engine();
        let Some(path) = self
            .query_document(source)
            .and_then(|draft| draft.file_path())
            .map(Path::to_owned)
        else {
            return;
        };
        if self.query_file_locked(&path) || self.quit_in_progress {
            return;
        }
        let draft = self
            .query_document_mut(source)
            .expect("Linked query still exists");
        if draft.save_busy() || matches!(draft.run, Run::Running { .. }) {
            return;
        }
        draft.file.clear_status();
        let stamp = draft.edit_stamp();
        draft.file.open = Some(cx.spawn_in(window, async move |view, cx| {
            let source_path = path.clone();
            let mut outcome = cx
                .background_executor()
                .spawn(async move {
                    let read = if reload { read_reload_file } else { read_query_file };
                    read(&source_path, engine).map(Some)
                })
                .await;
            if let Ok(Some(loaded)) = &outcome {
                let confirmation = view.update_in(cx, |view, window, cx| {
                    let needs_review = reload
                        && !view.quit_in_progress
                        && view.query_document(source).is_some_and(|draft| {
                            draft.file_path() == Some(path.as_path())
                                && draft.edit_stamp() == stamp
                                && draft.needs_discard_confirmation(engine, &loaded.text, cx)
                        });
                    if !needs_review {
                        return Ok(None);
                    }
                    if window.has_active_dialog(cx) {
                        return Err("Finish the open dialog before reloading the query file.".into());
                    }
                    Ok(Some(crate::desktop::dialog::confirm(
                        "Discard unsaved query edits?",
                        loaded.disk.name(),
                        "Reloading replaces the editor text with the version on disk.".into(),
                        Some("Unsaved edits to this query will be lost."),
                        "Discard",
                        window,
                        cx,
                    )))
                });
                if let Ok(Err(error)) = confirmation {
                    outcome = Err(error);
                } else if let Ok(Ok(Some(confirmation))) = confirmation {
                    if confirmation.recv().await == Ok(true) {
                        let reviewed = loaded.disk.clone();
                        let current = cx.background_executor().spawn(async move { reviewed.unchanged() }).await;
                        if let Err(error) = current {
                            outcome = Err(if error.kind() == io::ErrorKind::NotFound {
                                QueryReadError::Missing
                            } else {
                                "The file changed during the confirmation. Reload again to read the latest version.".into()
                            });
                        }
                    } else {
                        outcome = Ok(None);
                    }
                }
            }
            let applied = view.update_in(cx, |view, window, cx| {
                let profile = &mut view.profiles[index];
                let same_engine = profile.draft.engine == engine;
                let Some(draft) = profile.query_for_mut(source.key) else {
                    return;
                };
                draft.file.open = None;
                cx.notify();
                if draft.file_path() != Some(path.as_path()) || view.quit_in_progress
                    || (!reload && (view.active != Some(index) || !same_engine)) {
                    return;
                }
                let loaded = match outcome {
                    Ok(Some(_)) if draft.edit_stamp() != stamp => {
                        Err("The draft changed while the file was being read. Your edits were kept.".into())
                    }
                    Ok(Some(loaded)) => Ok(loaded),
                    Ok(None) => return,
                    Err(error) => Err(error),
                };
                let loaded = match loaded {
                    Ok(loaded) => loaded,
                    Err(error) => {
                        let missing = error == QueryReadError::Missing;
                        let message = error.message();
                        draft.file.error = Some(message);
                        if missing {
                            profile.query_files.mark_missing(path.clone());
                        }
                        window.show_toast(ToastMessage::error(message), cx);
                        return;
                    }
                };
                let changed = draft.waiting_for_linked_file() || draft.editor.read(cx).text().slice(..) != loaded.text;
                draft.save = Save::Idle;
                let path = loaded.disk.path.clone();
                draft.file.bind_disk(loaded.disk);
                if changed {
                    draft.invalidate();
                    draft.problem = None;
                    draft.file.edited();
                    draft.editor.update(cx, |editor, cx| {
                        editor.clear_diagnostic_popover(cx);
                        editor.set_value(loaded.text, window, cx);
                        let focus = editor.focus_handle(cx);
                        if focus.contains_focused(window, cx) {
                            focus.focus(window, cx);
                        }
                    });
                    let text = draft.editor.read(cx).text();
                    draft.syntax_check = super::schedule_syntax_check(index, source.key, draft.edit_stamp(), text, cx);
                }
                profile.query_files.mark_present(&path);
                if reload {
                    window.show_toast(ToastMessage::info("Query file reloaded from disk."), cx);
                }
            });
            if applied.is_err() {
                // A detached tab may dock while its original window is reading the file.
                let _ = view.update(cx, |view, cx| {
                    if let Some(draft) = view.query_document_mut(source)
                        && draft.file_path() == Some(path.as_path())
                    {
                        draft.file.open = None;
                        cx.notify();
                    }
                });
            }
        }));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    use super::QueryPath;
    use super::{
        Engine, MAX_FILE_BYTES, QueryReadError, read_query_file, read_reload_file, write_sql_copy,
    };
    use std::{
        fs, io,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
        time::SystemTime,
    };

    fn sample_folder() -> PathBuf {
        static NEXT_FOLDER: AtomicUsize = AtomicUsize::new(0);
        let id = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = NEXT_FOLDER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "datastudio-open-{}-{id}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn loads_only_bounded_text_for_the_active_editor() {
        let dir = sample_folder();
        let sql = dir.join("example.SQL");
        fs::write(&sql, "\u{feff}SELECT '文';\n").unwrap();
        let loaded = read_query_file(&sql, Engine::Postgres).unwrap();
        assert_eq!(loaded.disk.name(), "example.SQL");
        assert_eq!(loaded.text, "SELECT '文';\n");
        assert!(read_query_file(&sql, Engine::Redis).is_err());
        fs::write(&sql, [0xff]).unwrap();
        assert!(read_query_file(&sql, Engine::Postgres).is_err());
        fs::write(&sql, vec![b' '; MAX_FILE_BYTES + 1]).unwrap();
        assert!(read_query_file(&sql, Engine::Postgres).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_link_reports_its_location_and_can_be_reopened() {
        let dir = sample_folder();
        let sql = dir.join("linked.sql");
        assert_eq!(
            read_query_file(&sql, Engine::Postgres).err(),
            Some(QueryReadError::Missing),
        );
        fs::write(&sql, "SELECT 1;\n").unwrap();
        assert_eq!(
            read_query_file(&sql, Engine::Postgres).unwrap().text,
            "SELECT 1;\n"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reload_reads_a_replacement_and_rejects_a_stale_review() {
        let dir = sample_folder().canonicalize().unwrap();
        let path = dir.join("query.sql");
        let replacement = dir.join("replacement.sql");
        fs::write(&path, "SELECT 1;\n").unwrap();
        let reviewed = read_reload_file(&path, Engine::Postgres).unwrap().disk;
        fs::write(&replacement, "SELECT 2;\n").unwrap();
        fs::rename(replacement, &path).unwrap();
        assert!(reviewed.unchanged().is_err());
        assert_eq!(
            read_reload_file(&path, Engine::Postgres).unwrap().text,
            "SELECT 2;\n"
        );
        fs::remove_file(&path).unwrap();
        assert_eq!(
            read_reload_file(&path, Engine::Postgres).err(),
            Some(QueryReadError::Missing)
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn reload_does_not_follow_a_redirected_file_path() {
        let dir = sample_folder().canonicalize().unwrap();
        let actual = dir.join("other.sql");
        let link = dir.join("query.sql");
        fs::write(&actual, "SELECT 1;\n").unwrap();
        std::os::unix::fs::symlink(actual, &link).unwrap();
        assert!(read_reload_file(&link, Engine::Postgres).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exports_current_text_as_a_separate_sql_file() {
        let dir = sample_folder();
        let source = dir.join("source.sql");
        fs::write(&source, "SELECT 1;\n").unwrap();
        let destination = dir.join("source-copy");
        let edited = "SELECT '文';\r\n";
        write_sql_copy(destination.clone(), edited.into()).unwrap();
        assert_eq!(fs::read_to_string(&source).unwrap(), "SELECT 1;\n");
        assert_eq!(
            fs::read_to_string(destination.with_extension("sql")).unwrap(),
            edited
        );
        assert_eq!(
            write_sql_copy(destination, "SELECT 2;".into()),
            Err("That file already exists. Choose a new name.")
        );
        assert_eq!(
            fs::read_to_string(dir.join("source-copy.sql")).unwrap(),
            edited
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_export_with_the_wrong_extension_or_over_the_size_limit() {
        let dir = sample_folder();
        let wrong_extension = dir.join("query.txt");
        let oversized = dir.join("oversized.SQL");
        assert_eq!(
            write_sql_copy(wrong_extension, "SELECT 1;".into()),
            Err("Choose a .sql query file.")
        );
        assert_eq!(
            write_sql_copy(oversized, " ".repeat(MAX_FILE_BYTES + 1)),
            Err("Query files are limited to 1 MiB.")
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    #[test]
    fn renames_reopens_and_saves_the_same_query_file() {
        let dir = sample_folder();
        let old_path = dir.join("before.sql");
        let new_path = dir.join("renamed.sql");
        fs::write(&old_path, "\u{feff}SELECT '文';\n").unwrap();
        let source = read_query_file(&old_path, Engine::Postgres).unwrap().disk;
        let renamed = dir.canonicalize().unwrap().join("renamed.sql");
        QueryPath::read(old_path.canonicalize().unwrap(), false)
            .unwrap()
            .relocate(&renamed, &[source])
            .unwrap();
        assert_eq!(renamed.file_name().unwrap(), "renamed.sql");
        assert!(!old_path.exists());
        assert_eq!(
            fs::read_to_string(&new_path).unwrap(),
            "\u{feff}SELECT '文';\n"
        );
        let reopened = read_query_file(&new_path, Engine::Postgres).unwrap();
        assert_eq!(reopened.text, "SELECT '文';\n");
        let saved = reopened.disk.save("SELECT 42;\n".into()).unwrap();
        saved.save("SELECT 43;\n".into()).unwrap();
        assert_eq!(
            read_query_file(&new_path, Engine::Postgres).unwrap().text,
            "SELECT 43;\n"
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    #[test]
    fn rename_keeps_both_files_if_the_destination_exists() {
        let dir = sample_folder();
        let old_path = dir.join("source.sql");
        let existing = dir.join("existing.sql");
        fs::write(&old_path, "SELECT 1").unwrap();
        fs::write(&existing, "SELECT 2").unwrap();
        let source = read_query_file(&old_path, Engine::Postgres).unwrap().disk;
        assert_eq!(
            QueryPath::read(old_path.canonicalize().unwrap(), false)
                .unwrap()
                .relocate(&existing.canonicalize().unwrap(), &[source])
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(old_path).unwrap(), "SELECT 1");
        assert_eq!(fs::read_to_string(existing).unwrap(), "SELECT 2");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_refuses_an_external_change_to_the_open_file() {
        let dir = sample_folder();
        let path = dir.join("query.sql");
        fs::write(&path, "SELECT 1").unwrap();
        let source = read_query_file(&path, Engine::Postgres).unwrap().disk;
        fs::write(&path, "SELECT 2").unwrap();
        assert_eq!(
            source.save("SELECT 3".into()).err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(fs::read_to_string(path).unwrap(), "SELECT 2");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
