mod organize;
mod picker;
pub(super) use organize::{
    CutReview, PathChange, QueryItemSource, QueryItems, SavedTransferHistory, TransferHistory,
};

use super::{
    Engine, Field, QueryDraft, Tab, Workbench,
    query::{self, QueryKey, QueryReadError},
};
use crate::desktop::storage::{ConnectionFolder, create_default_folder};
use crate::desktop::toast::{ToastMessage, ToastWindowExt};
use gpui_kit::{
    component::{
        ActiveTheme, WindowExt,
        button::ButtonVariants,
        input::{Input, InputState},
    },
    *,
};
use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

pub(super) const MAX_ENTRIES: usize = 256;
const MAX_SCANNED: usize = 4096;
const MAX_DEPTH: usize = 8;
const MAX_OPEN_FILES: usize = 48;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub(super) struct QueryId(pub(super) usize);

#[derive(Clone, Copy)]
enum NameAction {
    Create {
        parent: Option<QueryId>,
        folder: bool,
    },
    Rename(QueryId),
}

pub(super) struct Entry {
    pub path: PathBuf,
    pub parent: Option<QueryId>,
    pub folder: bool,
    pub focus: FocusHandle,
    pub expander_focus: FocusHandle,
    pub expanded: bool,
    pub open: bool,
    pub draft: Option<QueryDraft>,
    pub engine: Option<Engine>,
    external: bool,
}

impl Entry {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}

#[derive(Default)]
pub(super) struct QueryFiles {
    pub entries: BTreeMap<QueryId, Entry>,
    pub(super) history: TransferHistory,
    order: Vec<QueryId>,
    missing: HashSet<PathBuf>,
    next: usize,
    scanned: bool,
    changing: bool,
    opening: bool,
    task: Option<Task<()>>,
}

impl QueryFiles {
    pub(super) fn is_missing(&self, path: &Path) -> bool {
        self.missing.contains(path)
    }

    pub(super) fn mark_missing(&mut self, path: PathBuf) {
        self.missing.insert(path);
    }

    pub(super) fn mark_present(&mut self, path: &Path) {
        self.missing.remove(path);
    }

    pub fn listed(&self) -> impl Iterator<Item = (QueryId, &Entry)> {
        self.order
            .iter()
            .filter_map(|id| Some((*id, self.entries.get(id)?)))
    }

    fn id_for(&self, path: &Path) -> Option<QueryId> {
        self.entries
            .iter()
            .find(|(_, entry)| entry.path == path)
            .map(|(id, _)| *id)
    }

    fn register(
        &mut self,
        path: PathBuf,
        parent: Option<QueryId>,
        folder: bool,
        cx: &mut App,
    ) -> QueryId {
        if let Some(id) = self.id_for(&path) {
            if let Some(entry) = self.entries.get_mut(&id) {
                entry.parent = parent;
                if !entry.open {
                    entry.folder = folder;
                }
            }
            return id;
        }
        let id = QueryId(self.next);
        self.next += 1;
        self.entries.insert(
            id,
            Entry {
                path,
                parent,
                folder,
                focus: cx.focus_handle(),
                expander_focus: cx.focus_handle(),
                expanded: false,
                open: false,
                draft: None,
                engine: None,
                external: false,
            },
        );
        id
    }

    fn replace_listing(&mut self, root: &Path, listing: Vec<(PathBuf, bool)>, cx: &mut App) {
        self.order.clear();
        for (path, folder) in listing {
            let parent = path
                .parent()
                .filter(|parent| *parent != root)
                .and_then(|parent| self.id_for(parent));
            let id = self.register(path, parent, folder, cx);
            self.order.push(id);
        }
        let external: Vec<_> = self
            .entries
            .iter()
            .filter_map(|(id, entry)| (entry.external && !self.order.contains(id)).then_some(*id))
            .collect();
        self.order.extend(external);
        self.entries
            .retain(|id, entry| self.order.contains(id) || entry.open);
        self.scanned = true;
    }

    fn place_in_folder(&mut self, id: QueryId, parent: Option<QueryId>) {
        let Some(entry) = self.entries.get_mut(&id) else {
            return;
        };
        if entry.parent == parent && self.order.contains(&id) {
            return;
        }
        entry.parent = parent;
        let path = entry.path.clone();
        let (subtree, mut remaining): (Vec<_>, Vec<_>) = self.order.drain(..).partition(|id| {
            self.entries
                .get(id)
                .is_some_and(|entry| entry.path.starts_with(&path))
        });
        let position = parent
            .and_then(|parent| remaining.iter().position(|id| *id == parent))
            .map_or(0, |position| position + 1);
        if subtree.is_empty() {
            remaining.insert(position, id);
        } else {
            remaining.splice(position..position, subtree);
        }
        self.order = remaining;
    }

    pub fn busy(&self) -> bool {
        self.task.is_some()
    }

    fn refreshing(&self) -> bool {
        self.busy() && !self.changing()
    }

    fn invalidate_listing(&mut self) {
        self.task = None;
        self.scanned = false;
    }

    pub fn changing(&self) -> bool {
        self.changing || self.opening
    }

    pub fn external_paths(&self) -> impl Iterator<Item = (Engine, &Path)> {
        self.entries.values().filter_map(|entry| {
            entry
                .external
                .then_some((entry.engine?, entry.path.as_path()))
        })
    }

    pub fn restore_external(&mut self, engine: Engine, path: PathBuf, cx: &mut App) -> QueryId {
        let id = self.register(path, None, false, cx);
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.external = true;
            entry.engine = Some(engine);
        }
        if !self.order.contains(&id) {
            self.order.push(id);
        }
        id
    }
}

fn missing_query_paths(paths: HashSet<PathBuf>) -> HashSet<PathBuf> {
    paths
        .into_iter()
        .filter(|path| {
            fs::metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        })
        .collect()
}

fn query_extension(path: &Path) -> bool {
    path.extension().and_then(OsStr::to_str).is_some_and(|ext| {
        ["sql", "json", "txt", "redis"]
            .iter()
            .any(|kind| ext.eq_ignore_ascii_case(kind))
    })
}

fn read_children(
    path: &Path,
    depth: usize,
    scanned: &mut usize,
    out: &mut Vec<(PathBuf, bool)>,
) -> io::Result<()> {
    let mut children = Vec::new();
    for entry in fs::read_dir(path)? {
        if *scanned == MAX_SCANNED {
            break;
        }
        *scanned += 1;
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if kind.is_dir() || (kind.is_file() && query_extension(&path)) {
            children.push((path, kind.is_dir()));
        }
    }
    children.sort_by(|(a, a_folder), (b, b_folder)| b_folder.cmp(a_folder).then_with(|| a.cmp(b)));
    for (path, folder) in children {
        if out.len() == MAX_ENTRIES {
            break;
        }
        out.push((path.clone(), folder));
        if folder && depth < MAX_DEPTH {
            let _ = read_children(&path, depth + 1, scanned, out);
        }
    }
    Ok(())
}

fn read_tree(folder: &ConnectionFolder) -> io::Result<(PathBuf, Vec<(PathBuf, bool)>)> {
    let root = folder.query_dir()?;
    let mut entries = Vec::new();
    read_children(&root, 1, &mut 0, &mut entries)?;
    Ok((root, entries))
}

fn entry_name(value: &str, folder: bool, engine: Engine) -> Option<String> {
    let name = value.trim();
    if name.is_empty()
        || name.starts_with('.')
        || name.len() > 128
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
        || Path::new(name).file_name() != Some(OsStr::new(name))
    {
        return None;
    }
    let name = if folder || Path::new(name).extension().is_some() {
        name.to_owned()
    } else {
        let ext = Path::new(engine.editor().0).extension()?.to_str()?;
        format!("{name}.{ext}")
    };
    (folder || query::check_extension(Path::new(&name), engine).is_ok()).then_some(name)
}

fn create_entry(
    workspace: &ConnectionFolder,
    parent: Option<PathBuf>,
    name: String,
    folder: bool,
) -> io::Result<(PathBuf, Option<query::DiskQuery>)> {
    let root = workspace.query_dir()?;
    let parent = parent.as_deref().unwrap_or(&root);
    let relative = parent
        .strip_prefix(&root)
        .map_err(|_| io::ErrorKind::InvalidInput)?;
    if relative.components().count() >= MAX_DEPTH || parent.canonicalize()? != parent {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = parent.join(name);
    let disk = if folder {
        fs::create_dir(&path)?;
        None
    } else {
        Some(query::DiskQuery::save_new(path.clone(), String::new())?)
    };
    Ok((path, disk))
}

impl Workbench {
    fn query_tab_limit(&self) -> bool {
        self.profiles
            .iter()
            .map(|profile| {
                profile
                    .query_files
                    .entries
                    .values()
                    .filter(|entry| entry.draft.is_some())
                    .count()
                    + usize::from(profile.query_files.opening)
            })
            .sum::<usize>()
            >= MAX_OPEN_FILES
    }

    fn already_linked_query(&self, index: usize, path: &Path) -> Option<QueryKey> {
        self.profiles[index]
            .query_drafts()
            .find_map(|(key, draft)| (draft.file_path() == Some(path)).then_some(key))
    }

    fn reveal_linked_query(
        &mut self,
        index: usize,
        key: QueryKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if key.engine() == self.profiles[index].draft.engine {
            self.reveal_tab(index, key.tab(), window, cx);
        } else {
            window.show_toast(
                ToastMessage::error("Switch back to this file’s connection engine to open it."),
                cx,
            );
        }
    }

    pub(super) fn open_query_picker(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.query_path_change.is_some() || self.profiles[index].query_files.busy() {
            return;
        }
        if self.query_tab_limit() {
            window.show_toast(
                ToastMessage::error("Close a query tab before opening another file."),
                cx,
            );
            return;
        }
        let engine = self.profiles[index].draft.engine;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open a query file".into()),
        });
        self.profiles[index].query_files.opening = true;
        self.profiles[index].query_files.task = Some(cx.spawn_in(window, async move |view, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(path) => {
                        cx.background_executor()
                            .spawn(async move {
                                let path = path
                                    .canonicalize()
                                    .map_err(|_| "The selected file is unavailable.")?;
                                query::read_query_file(&path, engine)
                                    .map(Some)
                                    .map_err(QueryReadError::message)
                            })
                            .await
                    }
                    None => Ok(None),
                },
                Ok(Ok(None)) => Ok(None),
                _ => Err("Could not open the file picker."),
            };
            let _ = view.update_in(cx, |view, window, cx| {
                let files = &mut view.profiles[index].query_files;
                files.opening = false;
                files.task = None;
                match result {
                    Ok(Some(loaded)) if view.profiles[index].draft.engine == engine => {
                        view.open_selected_query(index, engine, loaded, window, cx);
                    }
                    Err(message) => window.show_toast(ToastMessage::error(message), cx),
                    _ => {}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open_selected_query(
        &mut self,
        index: usize,
        engine: Engine,
        loaded: query::LoadedQuery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = loaded.disk.path.clone();
        self.profiles[index].query_files.mark_present(&path);
        if let Some(key) = self.already_linked_query(index, &path) {
            self.reveal_linked_query(index, key, window, cx);
            return;
        }
        let profile = &mut self.profiles[index];
        let id = if let Some(id) = profile.query_files.id_for(&path) {
            if profile.query_files.entries[&id]
                .engine
                .is_some_and(|owner| owner != engine)
            {
                window.show_toast(
                    ToastMessage::error("Switch back to this file’s connection engine to open it."),
                    cx,
                );
                return;
            }
            id
        } else {
            if profile.query_files.entries.len() >= MAX_ENTRIES {
                window.show_toast(
                    ToastMessage::error(
                        "The connection has reached its query file and folder limit.",
                    ),
                    cx,
                );
                return;
            }
            let managed = profile
                .folder
                .as_ref()
                .is_some_and(|folder| path.starts_with(folder.path().join("queries")));
            if managed {
                let parent = path
                    .parent()
                    .and_then(|parent| profile.query_files.id_for(parent));
                profile.query_files.register(path, parent, false, cx)
            } else {
                profile.query_files.restore_external(engine, path, cx)
            }
        };
        let external = profile.query_files.entries[&id].external;
        self.install_query_file(index, id, engine, loaded, window, cx);
        if external {
            self.persist_session(window, cx);
        } else {
            self.refresh_query_files(index, true, window, cx);
        }
    }

    pub(super) fn refresh_query_files(
        &mut self,
        index: usize,
        force: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.query_path_change.is_some() {
            return;
        }
        let profile = &mut self.profiles[index];
        if profile.query_files.busy() || (!force && profile.query_files.scanned) {
            return;
        }
        let paths = profile
            .query_drafts()
            .filter_map(|(_, draft)| draft.file_path())
            .chain(profile.query_files.external_paths().map(|(_, path)| path))
            .map(Path::to_path_buf)
            .collect::<HashSet<_>>();
        let folder = profile.folder.clone();
        if folder.is_none() && paths.is_empty() {
            return;
        }
        profile.query_files.task = Some(cx.spawn_in(window, async move |view, cx| {
            let (missing, listing) = cx
                .background_executor()
                .spawn(async move { (missing_query_paths(paths), folder.as_ref().map(read_tree)) })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                let files = &mut view.profiles[index].query_files;
                files.task = None;
                files.missing = missing;
                if let Some(Ok((root, listing))) = listing {
                    files.replace_listing(&root, listing, cx);
                } else if listing.is_none() {
                    files.scanned = true;
                } else if force {
                    window.show_toast(
                        ToastMessage::error("Could not read the connection’s query folder."),
                        cx,
                    );
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn query_name_dialog(
        &self,
        index: usize,
        parent: Option<QueryId>,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.query_entry_name_dialog(index, NameAction::Create { parent, folder }, window, cx);
    }

    pub(super) fn rename_query_dialog(
        &self,
        index: usize,
        id: QueryId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.query_entry_name_dialog(index, NameAction::Rename(id), window, cx);
    }

    fn query_entry_name_dialog(
        &self,
        index: usize,
        action: NameAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, folder, initial, button) = match action {
            NameAction::Create { folder, .. } => (
                if folder {
                    "New folder"
                } else {
                    "New query file"
                },
                folder,
                String::new(),
                "Create",
            ),
            NameAction::Rename(id) => {
                let Some(entry) = self.profiles[index].query_files.entries.get(&id) else {
                    return;
                };
                (
                    if entry.folder {
                        "Rename folder"
                    } else {
                        "Rename query file"
                    },
                    entry.folder,
                    entry.name(),
                    "Rename",
                )
            }
        };
        let label = if folder { "Folder name" } else { "File name" };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(label)
                .default_value(initial)
                .validate(|value, _| value.len() <= 128)
        });
        let focus = input.read(cx).focus_handle(cx);
        let owner = cx.weak_entity();
        let error = cx.new(|_| None::<&'static str>);
        let field_focus = input.clone();
        crate::desktop::dialog::open(window, cx, move |dialog, _, cx| {
            let input = input.clone();
            let field = input.clone();
            let error = error.clone();
            let status = error.clone();
            let owner = owner.clone();
            let apply = move |window: &mut Window, cx: &mut App| {
                let value = input.read(cx).value().to_string();
                let result = owner.update(cx, |view, cx| match action {
                    NameAction::Create { parent, folder } => {
                        view.create_query_entry(index, parent, folder, &value, window, cx)
                    }
                    NameAction::Rename(id) => {
                        view.rename_query_entry(index, id, &value, window, cx)
                    }
                });
                match result {
                    Ok(Ok(())) => window.close_dialog(cx),
                    Ok(Err(message)) => error.update(cx, |error, cx| {
                        *error = Some(message);
                        cx.notify();
                    }),
                    Err(_) => {}
                }
            };
            let click = apply.clone();
            dialog
                .centered()
                .width(px(320.))
                .title(title)
                .child(Input::new(&field).aria_label(label))
                .child(
                    div()
                        .text_color(cx.theme().danger)
                        .children(status.read(cx).iter().map(|message| div().child(*message))),
                )
                .on_ok(move |_, window, cx| {
                    apply(window, cx);
                    false
                })
                .footer(
                    crate::desktop::dialog::actions()
                        .child(
                            crate::desktop::dialog::action_button("cancel-query-create")
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            crate::desktop::dialog::action_button("create-query-entry")
                                .label(button)
                                .primary()
                                .on_click(move |_, window, cx| click(window, cx)),
                        ),
                )
        });
        window.on_next_frame(move |window, cx| {
            focus.focus(window, cx);
            field_focus.update(cx, |input, cx| input.select_all(window, cx));
        });
    }

    fn create_query_entry(
        &mut self,
        index: usize,
        parent: Option<QueryId>,
        folder: bool,
        value: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.query_path_change.is_some() {
            return Err("Wait for the query file operation to finish.");
        }
        if !folder && self.query_tab_limit() {
            return Err("Close a query tab before creating another file.");
        }
        let profile = &mut self.profiles[index];
        let engine = profile.draft.engine;
        let name =
            entry_name(value, folder, engine).ok_or("Enter a valid name for this connection.")?;
        if profile.query_files.busy()
            || (profile.folder.is_none()
                && profile.query_drafts().any(|(_, draft)| draft.save_busy()))
        {
            return Err("Wait for the query folder to finish loading.");
        }
        if profile.query_files.entries.len() >= MAX_ENTRIES {
            return Err("The connection has reached its query file and folder limit.");
        }
        let parent_path = parent
            .map(|id| {
                profile
                    .query_files
                    .entries
                    .get(&id)
                    .filter(|entry| entry.folder)
                    .map(|entry| entry.path.clone())
                    .ok_or("This folder is no longer available.")
            })
            .transpose()?;
        let workspace = profile.folder.clone();
        let default = self
            .session_store
            .as_ref()
            .and_then(super::session::Store::connection_parent);
        let label = profile.draft.value(Field::Name).to_owned();
        profile.query_files.changing = true;
        profile.query_files.opening = !folder;
        profile.query_files.task = Some(cx.spawn_in(window, async move |view, cx| {
            let result = cx.background_executor().spawn(async move {
                let workspace = match workspace {
                    Some(workspace) => workspace,
                    None => create_default_folder(&default.ok_or(io::ErrorKind::NotFound)?, &label)?,
                };
                let (path, disk) = create_entry(&workspace, parent_path, name, folder)?;
                Ok::<_, io::Error>((workspace, path, disk))
            }).await;
            let _ = view.update_in(cx, |view, window, cx| {
                let profile = &mut view.profiles[index];
                profile.query_files.changing = false;
                profile.query_files.opening = false;
                profile.query_files.task = None;
                match result {
                    Ok((workspace, path, disk)) => {
                        let provisioned = profile.folder.is_none();
                        profile.folder.get_or_insert(workspace);
                        let id = profile.query_files.register(path, parent, folder, cx);
                        // The directory scan runs later. Insert the new row now so
                        // keyboard focus resolves to it instead of the first profile.
                        profile.query_files.place_in_folder(id, parent);
                        if let Some(parent) = parent.and_then(|id| profile.query_files.entries.get_mut(&id)) {
                            parent.expanded = true;
                        }
                        if let Some(disk) = disk {
                            view.install_query_file(index, id, engine, query::LoadedQuery { disk, text: String::new() }, window, cx);
                        }
                        view.reveal_query_entry(index, id);
                        if folder && view.explorer_open {
                            view.focus_explorer_selection(window, cx);
                        }
                        if provisioned {
                            view.persist_session(window, cx);
                        }
                        view.refresh_query_files(index, true, window, cx);
                    }
                    Err(error) => {
                        let message = if error.kind() == io::ErrorKind::AlreadyExists {
                            "That name is already used in this folder."
                        } else {
                            "Could not create the query file or folder. Check its location and permissions."
                        };
                        window.show_toast(ToastMessage::error(message), cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
        Ok(())
    }

    pub(super) fn open_managed_query(
        &mut self,
        index: usize,
        id: QueryId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.query_path_change.is_some() {
            return;
        }
        let profile = &self.profiles[index];
        let Some(entry) = profile
            .query_files
            .entries
            .get(&id)
            .filter(|entry| !entry.folder)
        else {
            return;
        };
        if let Some(engine) = entry.engine
            && engine != profile.draft.engine
        {
            window.show_toast(
                ToastMessage::error("Switch back to this file’s connection engine to open it."),
                cx,
            );
            return;
        }
        if entry.draft.is_some() {
            self.reveal_tab(index, Tab::QueryFile(id), window, cx);
            return;
        }
        if let Some(key) = self.already_linked_query(index, &entry.path) {
            self.reveal_linked_query(index, key, window, cx);
            return;
        }
        let engine = profile.draft.engine;
        let path = entry.path.clone();
        let folder = profile.folder.clone();
        let external = entry.external;
        if profile.query_files.busy() {
            return;
        }
        if self.query_tab_limit() {
            window.show_toast(
                ToastMessage::error("Close a query tab before opening another file."),
                cx,
            );
            return;
        }
        let source_path = path.clone();
        self.profiles[index].query_files.opening = true;
        self.profiles[index].query_files.task = Some(cx.spawn_in(window, async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if !external {
                        let root = folder
                            .ok_or("The query folder is unavailable.")?
                            .query_dir()
                            .map_err(|_| "The query folder is unavailable.")?;
                        let unavailable = "The query file moved or is no longer available.";
                        if !path.starts_with(root) {
                            return Err(unavailable.into());
                        }
                        let resolved = path.canonicalize().map_err(|error| {
                            if error.kind() == io::ErrorKind::NotFound {
                                QueryReadError::Missing
                            } else {
                                unavailable.into()
                            }
                        })?;
                        if resolved != path {
                            return Err(unavailable.into());
                        }
                    }
                    query::read_query_file(&path, engine)
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                let files = &mut view.profiles[index].query_files;
                files.opening = false;
                files.task = None;
                match result {
                    Ok(loaded) => view.install_query_file(index, id, engine, loaded, window, cx),
                    Err(error) => {
                        if error == QueryReadError::Missing {
                            files.mark_missing(source_path);
                        }
                        window.show_toast(ToastMessage::error(error.message()), cx);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn install_query_file(
        &mut self,
        index: usize,
        id: QueryId,
        engine: Engine,
        loaded: query::LoadedQuery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.profiles[index]
            .query_files
            .entries
            .get(&id)
            .filter(|entry| entry.path == loaded.disk.path)
        else {
            return;
        };
        let create_draft = entry.draft.is_none();
        self.profiles[index]
            .query_files
            .mark_present(&loaded.disk.path);
        if create_draft {
            let draft = Self::open_query_draft(
                index,
                QueryKey::File(id, engine),
                loaded.disk,
                loaded.text,
                window,
                cx,
            );
            let entry = self.profiles[index]
                .query_files
                .entries
                .get_mut(&id)
                .expect("Registered query entry");
            entry.draft = Some(draft);
            entry.engine = Some(engine);
        }
        if let Some(entry) = self.profiles[index].query_files.entries.get_mut(&id) {
            entry.open = true;
        }
        if self.profiles[index].draft.engine == engine {
            self.reveal_tab(index, Tab::QueryFile(id), window, cx);
            self.reveal_query_entry(index, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ConnectionFolder, Engine, create_entry, entry_name, missing_query_paths, read_tree,
    };
    use std::{fs, io};

    #[test]
    fn missing_file_scan_clears_a_restored_link() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "datastudio-missing-query-test")
                .unwrap();
        let folder = workspace.query_dir().unwrap();
        let existing = folder.join("existing.sql");
        let removed = folder.join("removed.sql");
        fs::write(&existing, b"").unwrap();
        let paths = [existing, removed.clone()].into_iter().collect();
        assert_eq!(
            missing_query_paths(paths),
            [removed.clone()].into_iter().collect()
        );
        fs::write(&removed, b"").unwrap();
        assert!(missing_query_paths([removed].into_iter().collect()).is_empty());
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[test]
    fn creates_nested_named_queries_and_keeps_their_files_independent() {
        let parent = std::env::temp_dir();
        let workspace =
            ConnectionFolder::create(&parent, "datastudio-multiple-query-test").unwrap();
        let (folder, _) = create_entry(&workspace, None, "Reports".into(), true).unwrap();
        let (root_file, root) = create_entry(&workspace, None, "report.sql".into(), false).unwrap();
        let (child_file, child) =
            create_entry(&workspace, Some(folder.clone()), "report.sql".into(), false).unwrap();
        let root = root
            .unwrap()
            .save("SELECT id FROM customers;".into())
            .unwrap();
        let child = child
            .unwrap()
            .save("SELECT email FROM customers;".into())
            .unwrap();
        assert_eq!(root.path, root_file);
        assert_eq!(child.path, child_file);
        assert_eq!(
            fs::read_to_string(&root_file).unwrap(),
            "SELECT id FROM customers;"
        );
        assert_eq!(
            fs::read_to_string(&child_file).unwrap(),
            "SELECT email FROM customers;"
        );
        assert_eq!(
            create_entry(&workspace, Some(folder.clone()), "report.sql".into(), false)
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            fs::read_to_string(&child_file).unwrap(),
            "SELECT email FROM customers;"
        );
        let (_, entries) = read_tree(&workspace).unwrap();
        assert_eq!(
            entries,
            [(folder, true), (child_file, false), (root_file, false)]
        );
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[test]
    fn names_cannot_escape_the_selected_folder_and_follow_the_engine_format() {
        assert_eq!(
            entry_name("Report", false, Engine::Postgres).as_deref(),
            Some("Report.sql")
        );
        assert_eq!(
            entry_name("lookup", false, Engine::Mongo).as_deref(),
            Some("lookup.json")
        );
        assert_eq!(
            entry_name("Notes", true, Engine::Mongo).as_deref(),
            Some("Notes")
        );
        for name in [
            "",
            ".",
            "..",
            "../out",
            "/outside",
            "other\\name",
            ".hidden",
            "test.json",
        ] {
            assert_eq!(entry_name(name, false, Engine::Sqlite), None, "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn explorer_skips_linked_directories_and_creation_cannot_write_through_them() {
        use std::os::unix::fs::symlink;
        let temp = std::env::temp_dir();
        let workspace = ConnectionFolder::create(&temp, "datastudio-query-symlink-test").unwrap();
        let directory = workspace.query_dir().unwrap();
        let link = directory.join("unsafe");
        symlink(workspace.path(), &link).unwrap();
        assert!(read_tree(&workspace).unwrap().1.is_empty());
        assert_eq!(
            create_entry(&workspace, Some(link), "outside.sql".into(), false)
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(!workspace.path().join("outside.sql").exists());
        fs::remove_dir_all(workspace.path()).unwrap();
    }
}
