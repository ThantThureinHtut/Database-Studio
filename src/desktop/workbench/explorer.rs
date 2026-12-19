mod breadcrumb;
mod catalog_groups;
mod catalog_search;
mod details;
mod file_actions;
mod live;
mod menu;
mod selection;
pub(super) mod table_folders;

use self::catalog_groups::Category;
use self::file_actions::FileClipboard;
use self::selection::{Selection, SelectionGesture};
use super::edit::Edit;
use super::query_files::{QueryItemSource, QueryItems};
use super::tables::{MAX_DEMO_TABLES, TableId};
use super::{
    Action, ActiveTheme, Button, ContextMenuExt, Engine, Field, IconName, PopupMenu, PopupMenuItem,
    QueryId, Sizable, Tab, Workbench, WorkspaceProfile, query,
};
use crate::desktop::{
    catalog,
    chrome::{
        EngineIcon, ExplorerIcon, UI_TEXT, flat_button, icon_button, menu_command, menu_icon,
        surface_button,
    },
    status::{Notice, State as Status, Target as StatusTarget},
    toast::{ToastMessage, ToastWindowExt},
};
use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::{path::Path, rc::Rc, time::Duration};

const RETRY_FIXTURE: &str = "Explorer retry";
const ROW_HEIGHT: Pixels = px(24.);
const ROW_INSET: Pixels = px(12.);
const LEVEL_INDENT: Pixels = px(19.);
const DISCLOSURE_SIZE: Pixels = px(16.);
const DISCLOSURE_SLOT: Pixels = px(20.);
const NODE_ICON_SLOT: Pixels = px(18.);
const NODE_LABEL_GAP: Pixels = px(5.);
use table_folders::{
    MAX_FOLDERS, TABLES_ROOT, TableDrag, TableLocation, expand_table_folder_path, table_id,
};

const QUERY_FILES_CONTEXT: &str = "DataStudioQueryFiles";

pub(super) fn query_file_icon(engine: Engine) -> ExplorerIcon {
    match engine {
        Engine::Mongo => ExplorerIcon::JsonFile,
        Engine::Redis => ExplorerIcon::RedisFile,
        _ => ExplorerIcon::SqlFile,
    }
}

struct ExplorerDragPreview {
    name: SharedString,
    icon: ExplorerIcon,
    cursor_offset: Point<Pixels>,
}

impl Render for ExplorerDragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // GPUI anchors the overlay to where the row was grabbed. Offset the chip to
        // the pointer so grabbing the name and grabbing the indentation look alike.
        div().child(
            div()
                .relative()
                .left(self.cursor_offset.x + px(12.))
                .top(self.cursor_offset.y + px(12.))
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .h(px(20.))
                .max_w(px(208.))
                .rounded_full()
                .border_1()
                .border_color(theme.border)
                .bg(theme.sidebar)
                .text_color(theme.sidebar_foreground)
                .text_size(px(12.))
                .child(self.icon.glyph(theme.mode.is_dark(), false))
                .child(div().min_w_0().truncate().child(self.name.clone())),
        )
    }
}

impl WorkspaceProfile {
    fn nested_console(&self) -> bool {
        self.query_draft().file_path().is_some_and(|path| {
            self.query_files
                .listed()
                .any(|(_, entry)| entry.parent.is_some() && entry.path == path)
        })
    }

    fn is_console_alias(&self, id: QueryId) -> bool {
        self.query_files
            .entries
            .get(&id)
            .is_some_and(|entry| self.query_draft().file_path() == Some(entry.path.as_path()))
    }
}

actions!(
    datastudio_explorer,
    [
        RefreshExplorer,
        OpenExplorerList,
        RenameExplorerItem,
        DeleteExplorerQueryEntry,
        OpenQueryConsole,
        NewExplorerQueryFile,
        OpenExplorerQueryFile,
        UndoDeleteQueryFile,
        RedoDeleteQueryFile
    ]
);

pub(super) fn init(cx: &mut App) {
    let context = Some("DataStudioExplorer");
    if cfg!(target_os = "macos") {
        cx.bind_keys([KeyBinding::new("ctrl-r", RefreshExplorer, context)]);
        cx.bind_keys([KeyBinding::new(
            "cmd-backspace",
            DeleteExplorerQueryEntry,
            context,
        )]);
    }
    cx.bind_keys(query_history_bindings());
    cx.bind_keys([KeyBinding::new(
        if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        },
        SelectAll,
        Some(QUERY_FILES_CONTEXT),
    )]);
    let (refresh, console, new_file, open_file, copy, cut, paste) = if cfg!(target_os = "macos") {
        (
            "cmd-r",
            "cmd-shift-l",
            "cmd-shift-j",
            "cmd-o",
            "cmd-c",
            "cmd-x",
            "cmd-v",
        )
    } else {
        (
            "ctrl-r",
            "ctrl-shift-l",
            "ctrl-shift-j",
            "ctrl-o",
            "ctrl-c",
            "ctrl-x",
            "ctrl-v",
        )
    };
    cx.bind_keys([
        KeyBinding::new(refresh, RefreshExplorer, context),
        KeyBinding::new("f2", RenameExplorerItem, context),
        KeyBinding::new("f4", OpenExplorerList, context),
        KeyBinding::new(console, OpenQueryConsole, context),
        KeyBinding::new(new_file, NewExplorerQueryFile, context),
        KeyBinding::new(open_file, OpenExplorerQueryFile, context),
        KeyBinding::new(copy, Copy, context),
        KeyBinding::new(cut, Cut, context),
        KeyBinding::new(paste, Paste, context),
    ]);
}

fn query_history_bindings() -> [KeyBinding; 2] {
    let context = Some(QUERY_FILES_CONTEXT);
    let (undo, redo) = if cfg!(target_os = "macos") {
        ("cmd-z", "cmd-shift-z")
    } else {
        ("ctrl-z", "ctrl-shift-z")
    };
    [
        KeyBinding::new(undo, Undo, context),
        KeyBinding::new(redo, Redo, context),
    ]
}

#[derive(Clone, Copy)]
pub(super) enum CreationSource {
    Assistant,
    Query(super::query::QuerySource, (EntityId, u64), u64),
    Designer(EntityId),
}

#[derive(Default)]
pub(super) struct Explorer {
    selection: Selection,
    file_clipboard: Option<FileClipboard>,
    next_ticket: u64,
    scroll: UniformListScrollHandle,
}

pub(super) struct ExplorerProfile {
    expanded: [bool; Folder::COUNT],
    branch: Branch,
    live: live::LiveExplorer,
    details: details::Tree,
    focus: [FocusHandle; NodeKind::COUNT],
    expanders: [FocusHandle; Folder::COUNT],
    status_detail_focus: FocusHandle,
}

impl ExplorerProfile {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            expanded: default_expansion(),
            branch: Branch::default(),
            live: live::LiveExplorer::default(),
            details: Default::default(),
            focus: std::array::from_fn(|_| cx.focus_handle()),
            expanders: std::array::from_fn(|_| cx.focus_handle()),
            status_detail_focus: cx.focus_handle(),
        }
    }

    fn is_open(&self, folder: Folder) -> bool {
        self.expanded[folder.index()]
    }

    pub(super) fn invalidate(&mut self) {
        self.branch = Branch::default();
        self.details.clear();
        self.live.invalidate();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Folder {
    Profile,
    Database,
    DatabaseObjects,
    Namespace,
    ServerObjects,
    QueryFiles,
    Catalog(Category),
    Demo(usize),
}

impl Folder {
    const COUNT: usize = 6 + Category::COUNT + MAX_FOLDERS;

    const fn index(self) -> usize {
        match self {
            Self::Profile => 0,
            Self::DatabaseObjects => 1,
            Self::Namespace => 2,
            Self::ServerObjects => 3,
            Self::QueryFiles => 4,
            Self::Database => 5,
            Self::Catalog(category) => 6 + category as usize,
            Self::Demo(id) => 6 + Category::COUNT + id,
        }
    }
}

fn default_expansion() -> [bool; Folder::COUNT] {
    let mut expanded = [false; Folder::COUNT];
    for folder in [
        Folder::Profile,
        Folder::Database,
        Folder::Namespace,
        Folder::Catalog(Category::Data),
        Folder::QueryFiles,
    ] {
        expanded[folder.index()] = true;
    }
    expanded
}

#[derive(Default)]
struct Branch {
    pending: Option<(u64, Task<()>)>,
    result: Option<LoadResult>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoadResult {
    Ready,
    TimedOut,
}

impl Branch {
    fn complete(&mut self, ticket: u64, result: LoadResult) -> bool {
        if self.pending.as_ref().map(|(id, _)| *id) != Some(ticket) {
            return false;
        }
        self.pending = None;
        self.result = Some(result);
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NodeKind {
    Profile,
    Query,
    QueryEntry(QueryId),
    Object,
    DemoTable(TableId),
    TableFolder(usize),
    Namespace,
    Status,
    Database,
    DatabaseObjects,
    ServerObjects,
    QueryFiles,
    CatalogFolder(Category),
    CatalogItem(Category, usize),
    Live(usize, u64),
    Detail(usize, usize),
}

impl NodeKind {
    const COUNT: usize =
        9 + Category::COUNT * (Category::MAX_ITEMS + 1) + MAX_DEMO_TABLES + MAX_FOLDERS;

    fn index(self) -> usize {
        match self {
            Self::Profile => 0,
            Self::Query => 1,
            Self::QueryEntry(id) => Self::COUNT + 3 * id.0,
            Self::Live(index, _) => Self::COUNT + 3 * index + 1,
            Self::Detail(branch, row) => Self::COUNT + 3 * (branch * 1024 + row) + 2,
            Self::Object => 2,
            Self::DemoTable(id) => 9 + Category::COUNT * (Category::MAX_ITEMS + 1) + id.0 - 1,
            Self::TableFolder(id) => Self::COUNT - MAX_FOLDERS + id,
            Self::Namespace => 3,
            Self::Status => 4,
            Self::DatabaseObjects => 5,
            Self::ServerObjects => 6,
            Self::QueryFiles => 7,
            Self::Database => 8,
            Self::CatalogFolder(category) => 9 + category as usize * (Category::MAX_ITEMS + 1),
            Self::CatalogItem(category, position) => {
                Self::CatalogFolder(category).index() + 1 + position
            }
        }
    }

    fn query_drop_target(self, query_is_folder: bool) -> Option<Option<QueryId>> {
        match self {
            Self::QueryFiles => Some(None),
            Self::QueryEntry(id) if query_is_folder => Some(Some(id)),
            _ => None,
        }
    }

    fn folder(self) -> Option<Folder> {
        match self {
            Self::Profile => Some(Folder::Profile),
            Self::Database => Some(Folder::Database),
            Self::DatabaseObjects => Some(Folder::DatabaseObjects),
            Self::Namespace => Some(Folder::Namespace),
            Self::ServerObjects => Some(Folder::ServerObjects),
            Self::QueryFiles => Some(Folder::QueryFiles),
            Self::TableFolder(id) => Some(Folder::Demo(id)),
            Self::CatalogFolder(category)
                if category == Category::Data || !category.items().is_empty() =>
            {
                Some(Folder::Catalog(category))
            }
            _ => None,
        }
    }

    fn rename_action(self) -> Option<Edit> {
        match self {
            Self::Profile | Self::Database => Some(Edit::Database),
            Self::Object | Self::DemoTable(_) => Some(Edit::Table),
            Self::Query => Some(Edit::Query),
            _ => None,
        }
    }

    #[cfg(test)]
    fn depth(self, engine: Engine) -> usize {
        self.parent(engine)
            .map_or(0, |parent| parent.depth(engine) + 1)
    }

    fn parent(self, engine: Engine) -> Option<Self> {
        match self {
            Self::Profile | Self::Live(..) | Self::Detail(..) => None,
            Self::Object | Self::DemoTable(_) => Some(Self::CatalogFolder(Category::Data)),
            Self::Namespace | Self::Status if has_database_level(engine) => Some(Self::Database),
            Self::Namespace | Self::Status | Self::Database => Some(Self::Profile),
            Self::DatabaseObjects => Some(Self::Database),
            Self::TableFolder(_) => Some(Self::CatalogFolder(Category::Data)),
            Self::Query | Self::QueryEntry(_) => Some(Self::QueryFiles),
            Self::CatalogFolder(category) if category.is_server() => Some(Self::ServerObjects),
            Self::CatalogFolder(category) if category.is_database() => Some(Self::DatabaseObjects),
            Self::CatalogFolder(_) => Some(Self::Namespace),
            Self::CatalogItem(category, _) => Some(Self::CatalogFolder(category)),
            Self::ServerObjects | Self::QueryFiles => Some(Self::Profile),
        }
    }

    fn item_count(self, table_count: usize) -> Option<usize> {
        match self {
            Self::CatalogFolder(Category::Data) => Some(table_count),
            Self::CatalogFolder(category) => Some(category.items().len()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NodeId {
    profile: usize,
    kind: NodeKind,
    // The root survives an engine change. Its descendants belong to that engine.
    engine: Option<Engine>,
}

impl NodeId {
    fn new(profile: usize, kind: NodeKind, engine: Engine) -> Self {
        Self {
            profile,
            kind,
            engine: (kind != NodeKind::Profile).then_some(engine),
        }
    }

    fn key(self) -> usize {
        let profile =
            self.profile * (Engine::ALL.len() + 1) + self.engine.map_or(0, |e| e as usize + 1);
        self.kind.index() * (super::MAX_DEMO_PROFILES * (Engine::ALL.len() + 1)) + profile
    }
}

fn same_query_tree(left: NodeId, right: NodeId) -> bool {
    left.profile == right.profile && left.engine == right.engine
}

// Leave room for the disclosure, icon, label and count at the minimum pane width.
fn tree_indent(depth: usize, width: Pixels) -> Pixels {
    let budget = (width - px(139.)).max(px(0.));
    let step = LEVEL_INDENT.min(budget / 7.);
    (step * depth as f32).min(budget)
}

fn query_path_hint(path: &Path, library: Option<&Path>) -> Option<String> {
    if let Some(relative) = library.and_then(|root| path.strip_prefix(root).ok()) {
        return Some(format!("../{}", relative.to_string_lossy()));
    }
    // Keep an external file recognizable without showing its absolute path.
    Some(format!("…/{}", path.file_name()?.to_string_lossy()))
}

fn has_database_level(engine: Engine) -> bool {
    matches!(engine, Engine::SqlServer | Engine::Postgres)
}

fn branch_rows(
    expanded: [bool; Folder::COUNT],
    engine: Engine,
    has_scope: bool,
    branch: &Branch,
) -> impl Iterator<Item = NodeKind> + use<> {
    use NodeKind::{
        CatalogFolder, CatalogItem, Database, DatabaseObjects, Namespace, Object, Profile, Query,
        QueryFiles, ServerObjects, Status,
    };
    let is_open = move |folder: Folder| expanded[folder.index()];
    let profile_open = is_open(Folder::Profile);
    let database_open = profile_open && (!has_database_level(engine) || is_open(Folder::Database));
    let database_groups = Category::database(engine);
    let database_ready = has_scope && branch.result == Some(LoadResult::Ready);
    let namespace_open = database_open && database_ready && is_open(Folder::Namespace);
    let server = Category::server(engine);
    let has_server = profile_open && server.iter().any(|category| !category.items().is_empty());
    let catalog_rows = move |categories: &'static [Category], visible: bool| {
        categories
            .iter()
            .copied()
            .filter(move |category| {
                visible
                    && (!crate::desktop::demo::relational(engine)
                        || *category == Category::Data
                        || !category.items().is_empty())
            })
            .flat_map(move |category| {
                let open = is_open(Folder::Catalog(category));
                let count = if open { category.items().len() } else { 0 };
                std::iter::once(CatalogFolder(category))
                    .chain((open && category == Category::Data).then_some(Object))
                    .chain((0..count).map(move |index| CatalogItem(category, index)))
            })
    };
    let has_objects =
        database_open && database_ready && database_groups.iter().any(|c| !c.items().is_empty());
    [
        Some(Profile),
        (profile_open && has_database_level(engine)).then_some(Database),
        (database_open && !database_ready).then_some(Status),
        (database_open && database_ready).then_some(Namespace),
    ]
    .into_iter()
    .flatten()
    .chain(catalog_rows(Category::namespace(engine), namespace_open))
    .chain(has_objects.then_some(DatabaseObjects))
    .chain(catalog_rows(
        database_groups,
        has_objects && is_open(Folder::DatabaseObjects),
    ))
    .chain(has_server.then_some(ServerObjects))
    .chain(catalog_rows(
        server,
        has_server && is_open(Folder::ServerObjects),
    ))
    .chain(profile_open.then_some(QueryFiles))
    .chain((profile_open && is_open(Folder::QueryFiles)).then_some(Query))
}

impl Workbench {
    pub(super) fn open_demo_table(
        &mut self,
        index: usize,
        id: TableId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_explorer_node(index, NodeKind::DemoTable(id), window, cx);
        self.scroll_to_explorer_selection();
    }

    pub(super) fn activate_profile(
        &mut self,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(index) {
            if let Some(previous) = self.active {
                let profile = &mut self.profiles[previous];
                profile.query_draft_mut().cancel();
                profile.invalidate_review(cx);
            }
            self.active = Some(index);
        }
        if self.profiles[index].explorer.branch.result.is_none() {
            self.load_open_explorer_branch(index, window, cx);
        }
    }

    pub(super) fn select_explorer_node(&mut self, index: usize, kind: NodeKind) {
        self.explorer
            .selection
            .select(NodeId::new(index, kind, self.profiles[index].draft.engine));
    }

    pub(super) fn reveal_query_entry(&mut self, index: usize, id: QueryId) {
        let node = self.reveal_query_entry_node(index, id);
        self.explorer.selection.select(node);
    }

    pub(super) fn locate_query_in_explorer(
        &mut self,
        index: usize,
        tab: Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.query_source(index, tab) else {
            return;
        };
        let Some(draft) = self.query_document(source) else {
            return;
        };
        let Some(path) = draft.file_path() else {
            return;
        };
        let path = path.to_owned();
        if !self.select_query_path(index, tab, &path) {
            return;
        }
        self.explorer_open = true;
        self.focus_explorer_selection(window, cx);
        cx.notify();
    }

    pub(super) fn select_query_path(&mut self, index: usize, tab: Tab, path: &Path) -> bool {
        let profile = &self.profiles[index];
        let entry = profile
            .query_files
            .listed()
            .find_map(|(id, entry)| (entry.path == path).then_some(id));
        if let Some(id) = entry {
            self.reveal_query_entry(index, id);
        } else if tab == Tab::Query && profile.query_draft().query_listed() {
            let explorer = &mut self.profiles[index].explorer;
            explorer.expanded[Folder::Profile.index()] = true;
            explorer.expanded[Folder::QueryFiles.index()] = true;
            self.select_explorer_node(index, NodeKind::Query);
        } else {
            return false;
        }
        true
    }

    pub(super) fn scroll_to_explorer_selection(&self) {
        if self.explorer_open
            && let Some(node) = self.explorer.selection.current()
            && let Some(index) = self.explorer_nodes().iter().position(|&row| row == node)
        {
            self.explorer
                .scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    pub(super) fn open_explorer_query_folder(
        &mut self,
        index: usize,
        id: QueryId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.profiles[index]
            .query_files
            .entries
            .get_mut(&id)
            .filter(|entry| entry.folder)
        else {
            return;
        };
        entry.expanded = true;
        self.reveal_query_entry(index, id);
        self.explorer_open = true;
        self.focus_explorer_selection(window, cx);
        cx.notify();
    }

    pub(super) fn reveal_query_entries(&mut self, index: usize, ids: &[QueryId]) {
        let nodes: Vec<_> = ids
            .iter()
            .map(|&id| self.reveal_query_entry_node(index, id))
            .collect();
        if let Some(&anchor) = nodes.first() {
            self.explorer.selection.select_all(anchor, nodes);
        }
    }

    fn reveal_query_entry_node(&mut self, index: usize, id: QueryId) -> NodeId {
        let profile = &mut self.profiles[index];
        profile.explorer.expanded[Folder::Profile.index()] = true;
        profile.explorer.expanded[Folder::QueryFiles.index()] = true;
        let mut parent = profile
            .query_files
            .entries
            .get(&id)
            .and_then(|entry| entry.parent);
        while let Some(id) = parent {
            let Some(entry) = profile.query_files.entries.get_mut(&id) else {
                break;
            };
            entry.expanded = true;
            parent = entry.parent;
        }
        let at_root = profile
            .query_files
            .entries
            .get(&id)
            .is_some_and(|entry| entry.parent.is_none());
        let node = if at_root && profile.is_console_alias(id) {
            NodeKind::Query
        } else {
            NodeKind::QueryEntry(id)
        };
        NodeId::new(index, node, profile.draft.engine)
    }

    pub(super) fn focus_query_tree_after_delete(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(node) = self.explorer.selection.current()
            && matches!(node.kind, NodeKind::Query | NodeKind::QueryEntry(_))
            && !self.explorer_nodes().contains(&node)
        {
            self.select_explorer_node(node.profile, NodeKind::QueryFiles);
            self.focus_explorer_selection(window, cx);
        }
    }

    pub(super) fn reconcile_explorer_scope(&mut self, index: usize) {
        if !self.profiles[index].draft.catalog_scope.includes_default()
            && self.explorer.selection.current().is_some_and(|node| {
                node.profile == index
                    && match node.kind {
                        NodeKind::Namespace
                        | NodeKind::DatabaseObjects
                        | NodeKind::Object
                        | NodeKind::DemoTable(_)
                        | NodeKind::TableFolder(_) => true,
                        NodeKind::CatalogFolder(category) | NodeKind::CatalogItem(category, _) => {
                            !category.is_server()
                        }
                        _ => false,
                    }
            })
        {
            self.select_explorer_node(index, NodeKind::Profile);
        }
    }

    pub(super) fn load_open_explorer_branch(
        &mut self,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[index];
        let explorer = &mut profile.explorer;
        if profile.draft.live
            || !explorer.is_open(Folder::Profile)
            || (has_database_level(profile.draft.engine) && !explorer.is_open(Folder::Database))
            || explorer.branch.pending.is_some()
            || explorer.branch.result == Some(LoadResult::Ready)
            || !profile.draft.catalog_scope.includes_default()
        {
            return;
        }
        self.explorer.next_ticket += 1;
        let ticket = self.explorer.next_ticket;
        let result = if profile.draft.value(Field::Name) == RETRY_FIXTURE
            && explorer.branch.result.is_none()
        {
            LoadResult::TimedOut
        } else {
            LoadResult::Ready
        };
        let timer = cx.background_executor().timer(Duration::from_millis(450));
        let task = cx.spawn_in(window, async move |view, cx| {
            timer.await;
            let _ = view.update_in(cx, |view, window, cx| {
                if view.profiles[index]
                    .explorer
                    .branch
                    .complete(ticket, result)
                {
                    if result == LoadResult::Ready {
                        view.reveal_loaded_catalog_selection(index, window, cx);
                    }
                    cx.notify();
                }
            });
        });
        explorer.branch.pending = Some((ticket, task));
        cx.notify();
    }

    fn toggle_explorer_branch(
        &mut self,
        node: NodeId,
        folder: Folder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let expand = !self.profiles[node.profile].explorer.is_open(folder);
        self.set_explorer_branch(node, folder, expand, window, cx);
    }

    fn set_explorer_branch(
        &mut self,
        node: NodeId,
        folder: Folder,
        expanded: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.profiles[node.profile].explorer.expanded[folder.index()] = expanded;
        if matches!(folder, Folder::Profile | Folder::QueryFiles) && expanded {
            self.refresh_query_files(node.profile, false, window, cx);
        }
        if matches!(folder, Folder::Profile | Folder::Database) {
            if expanded {
                self.load_open_explorer_branch(node.profile, window, cx);
            } else {
                self.profiles[node.profile].explorer.branch.pending = None;
            }
        }
        if !expanded {
            self.retain_explorer_selection(node);
        }
        cx.notify();
    }

    fn retain_explorer_selection(&mut self, parent: NodeId) {
        let visible = self.explorer_nodes();
        self.explorer.selection.retain_visible(&visible, parent);
    }

    fn set_query_folder_expanded(
        &mut self,
        node: NodeId,
        id: QueryId,
        expanded: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(entry) = self.profiles[node.profile].query_files.entries.get_mut(&id) {
            entry.expanded = expanded;
            if !expanded {
                self.retain_explorer_selection(node);
            }
            cx.notify();
        }
    }

    pub(super) fn activate_explorer_node(
        &mut self,
        index: usize,
        kind: NodeKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(kind, NodeKind::Live(..)) {
            self.activate_live_node(index, kind, window, cx);
            return;
        }
        if let NodeKind::QueryEntry(id) = kind {
            self.select_explorer_node(index, kind);
            if let Some(entry) = self.profiles[index].query_files.entries.get(&id)
                && entry.folder
            {
                let node = NodeId::new(index, kind, self.profiles[index].draft.engine);
                self.set_query_folder_expanded(node, id, !entry.expanded, cx);
            } else {
                self.open_managed_query(index, id, window, cx);
            }
            return;
        }
        if kind == NodeKind::Query
            && self.profiles[index]
                .query_draft()
                .query_restore_in_progress()
        {
            return;
        }
        if matches!(
            kind,
            NodeKind::Query | NodeKind::Object | NodeKind::DemoTable(_)
        ) {
            let profile = &mut self.profiles[index];
            if let Some(id) = table_id(kind) {
                let location = profile.table_folders[profile.draft.engine as usize].location(id);
                expand_table_folder_path(profile, location);
            } else {
                for folder in [Folder::Profile, Folder::QueryFiles] {
                    profile.explorer.expanded[folder.index()] = true;
                }
            }
        }
        self.select_explorer_node(index, kind);
        let compact = super::narrow_shell(self.available_width(window));
        let keep_explorer = compact && kind == NodeKind::Profile;
        let tab = match kind {
            NodeKind::Profile if self.active != Some(index) => {
                Some(if self.profiles[index].draft.live {
                    Tab::Overview
                } else {
                    Tab::Object
                })
            }
            NodeKind::Object | NodeKind::DemoTable(_)
                if !self.profiles[index].draft.live
                    && self.profiles[index].draft.catalog_scope.includes_default() =>
            {
                let id = if let NodeKind::DemoTable(id) = kind {
                    id
                } else {
                    TableId::DEFAULT
                };
                if !self.choose_explorer_table(index, id, window, cx) {
                    return;
                }
                Some(Tab::Object)
            }
            NodeKind::Query => Some(Tab::Query),
            _ => None,
        };
        if let Some(tab) = tab {
            if tab == Tab::Object {
                self.profiles[index].object_open = true;
            }
            if tab == Tab::Query {
                self.profiles[index].query_open = true;
                if self.profiles[index].query_draft_mut().show_query_entry() {
                    self.persist_session(window, cx);
                }
            }
            self.activate_profile(index, window, cx);
            if tab == Tab::Query {
                self.load_linked_query(index, window, cx);
            }
            if !keep_explorer {
                self.show_workspace(window);
                if self.focus_tab_placement(index, tab, window, cx) {
                    cx.notify();
                    return;
                }
            }
            self.tab = tab;
        }
        if !keep_explorer && (tab.is_some() || kind == NodeKind::Profile) {
            self.show_workspace(window);
            if compact || matches!(tab, Some(Tab::Query)) {
                self.focus_workspace(window, cx);
            }
        }
        cx.notify();
    }

    fn refresh_explorer(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.profiles[index].draft.live {
            self.refresh_query_files(index, true, window, cx);
            self.refresh_live_catalog(index, window, cx);
            return;
        }
        self.profiles[index].explorer.invalidate();
        self.load_open_explorer_branch(index, window, cx);
        self.refresh_query_files(index, true, window, cx);
        self.refresh_rows(index, cx);
    }

    fn query_row_selectable(&self, node: NodeId) -> bool {
        let profile = &self.profiles[node.profile];
        match node.kind {
            NodeKind::QueryEntry(id) => profile.query_files.entries.contains_key(&id),
            NodeKind::Query => profile.query_draft().file_path().is_some(),
            _ => false,
        }
    }

    fn select_all_query_rows(&mut self, node: NodeId, cx: &mut Context<Self>) {
        let rows = self.selectable_query_rows(node, &self.explorer_nodes());
        if !rows.is_empty() {
            self.explorer.selection.select_all(node, rows);
            cx.notify();
        }
    }

    fn selectable_query_rows(&self, node: NodeId, rows: &[NodeId]) -> Vec<NodeId> {
        rows.iter()
            .copied()
            .filter(|&row| same_query_tree(row, node) && self.query_row_selectable(row))
            .collect()
    }

    fn has_single_query_target(&self, node: NodeId) -> bool {
        if !self.query_row_selectable(node) {
            return true;
        }
        if !self.explorer.selection.contains(node) {
            return false;
        }
        self.explorer.selection.group_at(node).is_none_or(|group| {
            let visible = self.explorer_nodes();
            let mut targets = group
                .iter()
                .copied()
                .filter(|target| visible.contains(target));
            targets.next() == Some(node) && targets.next().is_none()
        })
    }

    fn choose_explorer_table(
        &mut self,
        index: usize,
        id: TableId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let profile = &self.profiles[index];
        if profile.selected_table == id {
            return true;
        }
        if profile
            .object_results
            .as_ref()
            .is_some_and(|results| results.read(cx).unsaved_edit(cx).is_some())
            || matches!(&profile.tool, Some(super::Tool::Review(_, review)) if review.read(cx).definition_dirty(cx))
            || profile.detached_tabs.contains_key(&Tab::Object)
        {
            window.show_toast(
                ToastMessage::info(
                    "Finish the edit or close the detached table before switching tables.",
                ),
                cx,
            );
            return false;
        }
        self.choose_table(index, id, cx);
        true
    }

    fn open_explorer_diagram(
        &mut self,
        mut node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.profiles.get(node.profile) else {
            return;
        };
        while let NodeKind::Detail(..) = node.kind {
            let Some(detail) = profile.explorer.details.item(node.kind) else {
                return;
            };
            node.kind = detail.parent;
        }
        // A live tree row may belong to an attached database, even if the editor
        // still targets the connection default. Resolve only the clicked generation.
        if matches!(node.kind, NodeKind::Live(..)) {
            let Some(row) = profile.explorer.live.row(node.kind) else {
                return;
            };
            if let Some(database) = &row.database {
                self.open_tool_at(
                    node.profile,
                    Action::Relationships,
                    super::ToolSource::Database(database.clone()),
                    window,
                    cx,
                );
                return;
            }
        }
        self.open_tool(node.profile, Action::Relationships, window, cx);
    }

    pub(super) fn explorer_toolbar(&self, cx: &Context<Self>) -> Div {
        use crate::desktop::chrome::hover_hint;
        use gpui_kit::component::Disableable;
        let target = self
            .explorer
            .selection
            .current()
            .map(|node| node.profile)
            .or(self.active)
            .filter(|&index| index < self.profiles.len());
        let button = |id: &'static str, icon, label: &'static str| {
            hover_hint(
                icon_button(id, menu_icon(icon), label).size(px(26.)),
                label,
                None,
            )
        };
        let divider = || div().h(px(18.)).w(px(1.)).mx(px(4.)).bg(cx.theme().border);
        div()
            .flex()
            .items_center()
            .h(px(39.))
            .flex_shrink_0()
            .px(px(7.))
            .overflow_hidden()
            .child(
                button("explorer-new", IconName::Plus, "New connection")
                    .on_click(cx.listener(|v, _, w, cx| v.open_profile_editor(None, w, cx))),
            )
            .child(
                button(
                    "explorer-settings",
                    IconName::Database,
                    "Connection settings",
                )
                .disabled(target.is_none())
                .on_click(cx.listener(move |v, _, w, cx| v.open_profile_editor(target, w, cx))),
            )
            .child(divider())
            .child(
                button("explorer-refresh", IconName::RefreshCw, "Refresh")
                    .disabled(target.is_none())
                    .on_click(cx.listener(move |v, _, w, cx| {
                        if let Some(index) = target {
                            v.refresh_explorer(index, w, cx);
                        }
                    })),
            )
            .child(
                button("explorer-disconnect", IconName::Cable, "Disconnect")
                    .disabled(!target.is_some_and(|index| {
                        self.profiles[index].explorer.live.can_disconnect()
                            && !self.live_creation_pending(Some(index))
                    }))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(index) = target {
                            view.disconnect_live_catalog(index, window, cx);
                        }
                    })),
            )
            .child(divider())
            .child(
                hover_hint(
                    icon_button(
                        "explorer-console",
                        ExplorerIcon::Console.menu_glyph(cx.theme().mode.is_dark()),
                        "Query console",
                    )
                    .size(px(26.)),
                    "Query console",
                    None,
                )
                .disabled(target.is_none())
                .on_click(cx.listener(move |v, _, w, cx| {
                    if let Some(index) = target {
                        v.activate_explorer_node(index, NodeKind::Query, w, cx);
                    }
                })),
            )
            .child(
                button("explorer-diagram", IconName::Table2, "Relationships")
                    .disabled(!target.is_some_and(|i| {
                        Action::Relationships.allowed_for(&self.profiles[i].draft)
                    }))
                    .on_click(cx.listener(move |v, _, w, cx| {
                        if let Some(index) = target {
                            let selected = v
                                .explorer
                                .selection
                                .current()
                                .filter(|n| n.profile == index)
                                .unwrap_or_else(|| {
                                    NodeId::new(
                                        index,
                                        NodeKind::Profile,
                                        v.profiles[index].draft.engine,
                                    )
                                });
                            v.open_explorer_diagram(selected, w, cx);
                        }
                    })),
            )
            .child(divider())
            .child(
                button("explorer-visible", IconName::ScanEye, "Visible databases")
                    .disabled(!target.is_some_and(|i| {
                        self.profiles[i].can_read_live()
                            && crate::desktop::live_catalog::location::network_sql(
                                self.profiles[i].draft.engine,
                            )
                    }))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(index) = target {
                            view.choose_visible(index, None, window, cx);
                        }
                    })),
            )
    }

    pub(super) fn explorer_list(&self, width: Pixels, cx: &Context<Self>) -> impl IntoElement {
        let rows = self.explorer_nodes();
        let group: Rc<[QueryItemSource]> = if self.explorer.selection.group().is_some() {
            self.selected_query_sources(&rows).into()
        } else {
            Rc::from([])
        };
        menu::ExplorerList(
            uniform_list(
                "explorer-nodes",
                rows.len(),
                cx.processor(move |view, range: std::ops::Range<usize>, window, cx| {
                    rows[range]
                        .iter()
                        .map(|&node| view.explorer_row(node, width, &group, window, cx))
                        .collect()
                }),
            )
            .track_scroll(&self.explorer.scroll)
            .flex_1()
            .min_h_0()
            .w_full()
            .into_any_element(),
        )
    }

    fn explorer_nodes(&self) -> Vec<NodeId> {
        self.profiles
            .iter()
            .enumerate()
            .flat_map(|(index, profile)| {
                let state = &profile.explorer;
                let nested_console = profile.nested_console();
                let visible = if profile.draft.live {
                    state.live.branch_rows(state)
                } else {
                    branch_rows(
                        state.expanded,
                        profile.draft.engine,
                        profile.draft.catalog_scope.includes_default(),
                        &state.branch,
                    )
                    .collect()
                };
                visible
                    .into_iter()
                    .filter(move |kind| {
                        self.sidebar_view.permits(*kind)
                            && (*kind != NodeKind::Query
                                || (profile.query_draft().query_listed() && !nested_console))
                    })
                    .flat_map(move |kind| {
                        let engine = profile.draft.engine;
                        let layout = &profile.table_folders[engine as usize];
                        let count = profile.tables[engine as usize].len();
                        let show_tables = kind == NodeKind::CatalogFolder(Category::Data)
                            && state.is_open(Folder::Catalog(Category::Data));
                        let folders = if show_tables {
                            layout.visible_nodes(
                                Some(TABLES_ROOT),
                                |id| state.is_open(Folder::Demo(id)),
                                count,
                            )
                        } else {
                            Vec::new()
                        };
                        (kind != NodeKind::Object)
                            .then_some(kind)
                            .into_iter()
                            .chain(folders)
                            .chain(
                                show_tables
                                    .then(|| layout.tables_at(None, count))
                                    .into_iter()
                                    .flatten(),
                            )
                            .chain(
                                (kind == NodeKind::QueryFiles && state.is_open(Folder::QueryFiles))
                                    .then(|| {
                                        profile.query_files.listed().filter_map(|(id, entry)| {
                                            if !entry.folder
                                                && (query::check_extension(
                                                    &entry.path,
                                                    profile.draft.engine,
                                                )
                                                .is_err()
                                                    || (entry.parent.is_none()
                                                        && profile.query_draft().file_path()
                                                            == Some(entry.path.as_path())))
                                            {
                                                return None;
                                            }
                                            let mut parent = entry.parent;
                                            while let Some(id) = parent {
                                                let entry = profile.query_files.entries.get(&id)?;
                                                if !entry.expanded {
                                                    return None;
                                                }
                                                parent = entry.parent;
                                            }
                                            Some(NodeKind::QueryEntry(id))
                                        })
                                    })
                                    .into_iter()
                                    .flatten(),
                            )
                    })
                    .flat_map(move |kind| std::iter::once(kind).chain(state.details.visible(kind)))
                    .map(move |kind| NodeId::new(index, kind, profile.draft.engine))
            })
            .collect()
    }

    pub(super) fn query_file_removed(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .explorer
            .selection
            .current()
            .is_some_and(|node| node.profile == index && node.kind == NodeKind::Query)
        {
            self.select_explorer_node(index, NodeKind::QueryFiles);
            self.focus_explorer_selection(window, cx);
        }
    }

    pub(super) fn focus_explorer_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let rows = self.explorer_nodes();
        let Some(target) = self
            .explorer
            .selection
            .current()
            .filter(|node| rows.contains(node))
            .or_else(|| rows.first().copied())
        else {
            return false;
        };
        self.focus_explorer_node(target, &rows, window, cx);
        true
    }

    fn focus_explorer_node(
        &mut self,
        target: NodeId,
        rows: &[NodeId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = rows.iter().position(|&row| row == target) else {
            return;
        };
        self.explorer
            .scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
        let profile = &self.profiles[target.profile];
        if let NodeKind::QueryEntry(id) = target.kind {
            if let Some(entry) = profile.query_files.entries.get(&id) {
                entry.focus.focus(window, cx);
            }
        } else if let Some(row) = profile.explorer.live.row(target.kind) {
            row.focus(cx).focus(window, cx);
        } else if let Some(item) = profile.explorer.details.item(target.kind) {
            item.focus.focus(window, cx);
        } else if !matches!(target.kind, NodeKind::Live(..) | NodeKind::Detail(..)) {
            profile.explorer.focus[target.kind.index()].focus(window, cx);
        }
        cx.notify();
    }

    fn navigate_explorer(
        &mut self,
        node: NodeId,
        key: &str,
        extend_selection: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.explorer_nodes();
        let Some(index) = rows.iter().position(|&row| row == node) else {
            return;
        };
        if let NodeKind::QueryEntry(id) = node.kind
            && let Some(entry) = self.profiles[node.profile].query_files.entries.get(&id)
            && entry.folder
            && matches!(key, "left" | "right")
            && entry.expanded != (key == "right")
        {
            self.set_query_folder_expanded(node, id, key == "right", cx);
            return;
        }
        if matches!(key, "left" | "right")
            && self.profiles[node.profile].detail_expansion(node.kind) == Some(key == "left")
        {
            self.toggle_details(node, window, cx);
            return;
        }
        if matches!(node.kind, NodeKind::Live(..))
            && matches!(key, "left" | "right")
            && self.change_live_expansion(node, key == "right", cx)
        {
            return;
        }
        if let Some(folder) = node.kind.folder()
            && matches!(key, "left" | "right")
        {
            let expand = key == "right";
            if self.profiles[node.profile].explorer.is_open(folder) != expand {
                self.set_explorer_branch(node, folder, expand, window, cx);
                return;
            }
        }
        let focusable = |row: &&NodeId| {
            !extend_selection || (same_query_tree(**row, node) && self.query_row_selectable(**row))
        };
        let target = match key {
            "up" => rows[..index].iter().rev().find(focusable),
            "down" => rows[index + 1..].iter().find(focusable),
            "home" => rows.iter().find(focusable),
            "end" => rows.iter().rev().find(focusable),
            "right" => rows.get(index + 1).filter(|next| {
                focusable(next)
                    && next.profile == node.profile
                    && self.explorer_parent(**next) == Some(node.kind)
            }),
            "left" => rows.iter().find(|row| {
                row.profile == node.profile && self.explorer_parent(node) == Some(row.kind)
            }),
            _ => None,
        };
        if let Some(&target) = target {
            if extend_selection {
                let visible = self.selectable_query_rows(target, &rows);
                self.explorer
                    .selection
                    .apply(&visible, target, SelectionGesture::Range);
            } else {
                self.explorer.selection.select(target);
            }
            self.focus_explorer_node(target, &rows, window, cx);
        }
    }

    fn explorer_parent(&self, node: NodeId) -> Option<NodeKind> {
        if node.kind == NodeKind::Status && self.profiles[node.profile].draft.live {
            return Some(NodeKind::Profile);
        }
        if let Some(item) = self.profiles[node.profile].explorer.details.item(node.kind) {
            return Some(item.parent);
        }
        if let NodeKind::QueryEntry(id) = node.kind {
            self.profiles[node.profile]
                .query_files
                .entries
                .get(&id)?
                .parent
                .map_or(Some(NodeKind::QueryFiles), |parent| {
                    Some(NodeKind::QueryEntry(parent))
                })
        } else if let NodeKind::TableFolder(id) = node.kind {
            let profile = &self.profiles[node.profile];
            Some(
                profile.table_folders[profile.draft.engine as usize]
                    .parent(id)
                    .unwrap_or(TABLES_ROOT)
                    .node(),
            )
        } else if let Some(id) = table_id(node.kind) {
            let profile = &self.profiles[node.profile];
            profile.table_folders[profile.draft.engine as usize]
                .location(id)
                .map(TableLocation::node)
                .or_else(|| node.kind.parent(self.profiles[node.profile].draft.engine))
        } else if let Some(row) = self.profiles[node.profile].explorer.live.row(node.kind) {
            Some(row.parent)
        } else {
            node.kind.parent(self.profiles[node.profile].draft.engine)
        }
    }

    fn explorer_row(
        &self,
        node: NodeId,
        width: Pixels,
        group: &Rc<[QueryItemSource]>,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let profile = &self.profiles[node.profile];
        let explorer = &profile.explorer;
        let live = explorer.live.row(node.kind);
        let detail = explorer.details.item(node.kind);
        if matches!(node.kind, NodeKind::Detail(..)) && detail.is_none() {
            return div().into_any_element();
        }
        if matches!(node.kind, NodeKind::Live(..)) && live.is_none() {
            return div().into_any_element();
        }
        let engine = profile.draft.engine;
        let key = node.key();
        let entry = if let NodeKind::QueryEntry(id) = node.kind {
            profile.query_files.entries.get(&id)
        } else {
            None
        };
        let mut depth = if let Some(row) = live {
            row.depth
        } else if entry.is_some() {
            2
        } else {
            let mut depth = 0;
            let mut ancestor = self.explorer_parent(node);
            while let Some(kind) = ancestor {
                depth += 1;
                ancestor = self.explorer_parent(NodeId::new(node.profile, kind, engine));
            }
            depth
        };
        let mut parent = entry.and_then(|entry| entry.parent);
        while let Some(id) = parent {
            depth += 1;
            parent = profile
                .query_files
                .entries
                .get(&id)
                .and_then(|entry| entry.parent);
        }
        let focus = if let Some(d) = detail {
            &d.focus
        } else if let Some(row) = live {
            row.focus(cx)
        } else {
            entry.map_or_else(|| &explorer.focus[node.kind.index()], |entry| &entry.focus)
        };
        let theme = cx.theme();
        let keyboard_input = window.last_input_was_keyboard();
        let folder = node.kind.folder();
        let expanded = folder.map(|folder| explorer.is_open(folder)).or_else(|| {
            entry
                .filter(|entry| entry.folder)
                .map(|entry| entry.expanded)
        });
        let expanded = expanded.or_else(|| live.filter(|row| row.group()).map(|row| row.open));
        let detail_expansion = profile.detail_expansion(node.kind);
        let expanded = expanded.or(detail_expansion);
        let folder_icon = ExplorerIcon::FolderClosed;
        let query_row = self.query_row_selectable(node);
        let row = div()
            .id(("explorer-node", key))
            .flex()
            .items_center()
            .w_full()
            .pl(ROW_INSET + tree_indent(depth, width))
            .pr(ROW_INSET)
            .h(ROW_HEIGHT)
            .text_size(px(UI_TEXT))
            .relative()
            .when(query_row, |row| {
                let modifier_focus = focus.clone();
                let row_focus = focus.clone();
                row.capture_any_mouse_down(cx.listener(
                    move |view, event: &MouseDownEvent, window, cx| {
                        if event.button == MouseButton::Left
                            && let Some(gesture) = SelectionGesture::from_modifiers(event.modifiers)
                        {
                            let rows = view.selectable_query_rows(node, &view.explorer_nodes());
                            view.explorer.selection.apply(&rows, node, gesture);
                            modifier_focus.focus(window, cx);
                            cx.notify();
                            cx.stop_propagation();
                        }
                    },
                ))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.explorer.selection.select(node);
                    row_focus.focus(window, cx);
                    cx.notify();
                }))
            })
            .when(self.query_paste_parent(node).is_some(), |row| {
                row.key_context(QUERY_FILES_CONTEXT)
                    .on_action(cx.listener(move |view, _: &SelectAll, _, cx| {
                        view.select_all_query_rows(node, cx);
                    }))
                    .on_action(cx.listener(move |view, _: &Copy, window, cx| {
                        view.put_explorer_files(node, false, window, cx);
                    }))
                    .on_action(cx.listener(move |view, _: &Cut, window, cx| {
                        view.put_explorer_files(node, true, window, cx);
                    }))
                    .on_action(cx.listener(move |view, _: &Undo, window, cx| {
                        if !view.replay_query_transfer(node.profile, false, window, cx)
                            && node.kind == NodeKind::QueryFiles
                        {
                            view.undo_delete_query_file(node.profile, window, cx);
                        }
                    }))
                    .on_action(cx.listener(move |view, _: &Redo, window, cx| {
                        if !view.replay_query_transfer(node.profile, true, window, cx)
                            && node.kind == NodeKind::QueryFiles
                        {
                            view.redo_delete_query_file(node.profile, window, cx);
                        }
                    }))
            })
            .when(node.kind == NodeKind::QueryFiles, |row| {
                row.on_action(
                    cx.listener(move |view, _: &UndoDeleteQueryFile, window, cx| {
                        view.undo_delete_query_file(node.profile, window, cx);
                    }),
                )
                .on_action(cx.listener(
                    move |view, _: &RedoDeleteQueryFile, window, cx| {
                        view.redo_delete_query_file(node.profile, window, cx);
                    },
                ))
            })
            .when(expanded.is_some(), |row| {
                row.on_action(cx.listener(move |view, _: &OpenExplorerList, window, cx| {
                    view.navigate_explorer(node, "right", false, window, cx);
                }))
            })
            .on_action(cx.listener(move |view, _: &RefreshExplorer, window, cx| {
                view.refresh_explorer(node.profile, window, cx);
            }))
            .on_action(
                cx.listener(move |view, _: &RenameExplorerItem, window, cx| {
                    if !view.has_single_query_target(node) {
                        window.show_toast(
                            ToastMessage::info("Select one query file or folder to rename it."),
                            cx,
                        );
                        return;
                    }
                    if let NodeKind::QueryEntry(id) = node.kind {
                        view.rename_query_dialog(node.profile, id, window, cx);
                    } else if let Some(edit) = node.kind.rename_action() {
                        if let Some(id) = table_id(node.kind)
                            && !view.choose_explorer_table(node.profile, id, window, cx)
                        {
                            return;
                        }
                        view.open_workspace_edit(node.profile, edit, window, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(move |view, _: &DeleteExplorerQueryEntry, window, cx| {
                    view.review_explorer_trash(node, window, cx);
                }),
            )
            .on_action(cx.listener(move |view, _: &OpenQueryConsole, window, cx| {
                view.activate_explorer_node(node.profile, NodeKind::Query, window, cx);
            }))
            .on_action(
                cx.listener(move |view, _: &NewExplorerQueryFile, window, cx| {
                    let parent = view.query_paste_parent(node).flatten();
                    view.query_name_dialog(node.profile, parent, false, window, cx);
                }),
            )
            .on_action(
                cx.listener(move |view, _: &OpenExplorerQueryFile, window, cx| {
                    view.activate_profile(node.profile, window, cx);
                    view.open_query_file(node.profile, window, cx);
                }),
            )
            .on_action(cx.listener(move |view, _: &Paste, window, cx| {
                if !view.paste_explorer_files(node, window, cx) {
                    view.paste_into_query(node.profile, window, cx);
                }
            }))
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let modifiers = event.keystroke.modifiers;
                let key = event.keystroke.key.as_str();
                if modifiers == Modifiers::shift() && matches!(key, "up" | "down") {
                    if view.query_row_selectable(node) {
                        cx.stop_propagation();
                        view.navigate_explorer(node, key, true, window, cx);
                    }
                } else if !modifiers.modified()
                    && matches!(key, "up" | "down" | "left" | "right" | "home" | "end")
                {
                    cx.stop_propagation();
                    view.navigate_explorer(node, key, false, window, cx);
                }
            }));
        if node.kind == NodeKind::Status {
            let status = if profile.draft.live {
                self.live_catalog_status(node, focus, cx)
            } else {
                self.explorer_status(node, focus, cx)
            };
            return row.child(status).into_any_element();
        }
        let entry_name = entry.map(|entry| entry.name());
        let (name, icon) = match node.kind {
            NodeKind::QueryFiles => ("Query Files", Some(ExplorerIcon::QueryFiles)),
            NodeKind::TableFolder(id) => (
                profile.table_folders[engine as usize]
                    .name(id)
                    .unwrap_or("Table Folder"),
                Some(folder_icon),
            ),
            NodeKind::Query => (
                profile.query_draft().file_label(engine),
                Some(query_file_icon(engine)),
            ),
            NodeKind::QueryEntry(_) => (
                entry_name.as_deref().unwrap_or("Query"),
                Some(if entry.is_some_and(|entry| entry.folder) {
                    folder_icon
                } else {
                    query_file_icon(engine)
                }),
            ),
            NodeKind::Status => unreachable!(),
            NodeKind::Detail(..) => {
                let item = detail.unwrap();
                (item.label.as_str(), Some(item.icon.unwrap_or(folder_icon)))
            }
            NodeKind::Live(..) => {
                let row = live.expect("Validated live catalog node");
                (row.label.as_str(), Some(row.icon(folder_icon)))
            }
            kind => profile
                .catalog_node_display(kind, folder_icon)
                .expect("Catalog row"),
        };
        let badge = if profile.draft.live {
            explorer.live.badge(node.kind)
        } else if node.kind == NodeKind::Profile {
            Some(usize::from(profile.draft.catalog_scope.includes_default()).to_string())
        } else if node.kind == NodeKind::Database {
            let fixture = catalog::fixture(engine);
            let total = fixture.branches[0].total();
            let visible = usize::from(profile.draft.catalog_scope.includes_default());
            Some(format!("{visible} of {total}"))
        } else {
            None
        };
        let count = if badge.is_some() {
            None
        } else if let Some(item) = detail {
            item.count
        } else if let NodeKind::TableFolder(id) = node.kind {
            let layout = &profile.table_folders[engine as usize];
            Some(
                layout.children(Some(TableLocation::Folder(id))).count()
                    + layout
                        .tables_at(
                            Some(TableLocation::Folder(id)),
                            profile.tables[engine as usize].len(),
                        )
                        .count(),
            )
        } else if node.kind == NodeKind::QueryFiles {
            Some(
                usize::from(profile.query_draft().query_listed() && !profile.nested_console())
                    + profile
                        .query_files
                        .listed()
                        .filter(|(_, entry)| {
                            entry.parent.is_none()
                                && (entry.folder
                                    || (query::check_extension(&entry.path, engine).is_ok()
                                        && profile.query_draft().file_path()
                                            != Some(entry.path.as_path())))
                        })
                        .count(),
            )
        } else if let Some(row) = live {
            row.count.filter(|_| row.category())
        } else {
            node.kind
                .item_count(1 + profile.tables[engine as usize].len())
        };
        let file_status = if let Some(draft) = entry.and_then(|entry| entry.draft.as_ref()) {
            draft.file_status(engine, cx)
        } else if node.kind == NodeKind::Query
            || entry.is_some_and(|entry| {
                profile.query_draft().file_path() == Some(entry.path.as_path())
            })
        {
            profile.query_draft().file_status(engine, cx)
        } else {
            super::query::FileStatus::default()
        };
        let path = entry
            .map(|entry| entry.path.as_path())
            .or_else(|| match node.kind {
                NodeKind::Query => profile.query_draft().file_path(),
                _ => None,
            });
        let file_status =
            file_status.with_missing(path.is_some_and(|path| profile.query_files.is_missing(path)));
        let lowercase_category = matches!(node.kind, NodeKind::CatalogFolder(_))
            || live.is_some_and(|row| row.category());
        let category_name = lowercase_category.then(|| name.to_lowercase());
        let name = category_name.as_deref().unwrap_or(name);
        let file_hint = path
            .filter(|_| !entry.is_some_and(|e| e.folder))
            .and_then(|path| {
                let root = profile
                    .folder
                    .as_ref()
                    .map(|folder| folder.path().join("queries"));
                query_path_hint(path, root.as_deref())
            });
        let hint = detail
            .map(|d| d.hint.as_str())
            .filter(|s| !s.is_empty())
            .or(file_hint.as_deref());
        let selected = self.explorer.selection.contains(node);
        let glyph = match icon {
            Some(ExplorerIcon::Database)
                if let Some(color) = explorer.live.database_color(node.kind) =>
            {
                ExplorerIcon::Database
                    .menu_glyph(theme.mode.is_dark())
                    .text_color(color.ink(theme.mode.is_dark()))
                    .into_any_element()
            }
            Some(icon) => icon.glyph(theme.mode.is_dark(), selected),
            None => EngineIcon(engine).into_any_element(),
        };
        let keyboard_focus = keyboard_input && focus.is_focused(window);
        let label_color = if selected {
            theme.sidebar_accent_foreground
        } else {
            theme.sidebar_foreground
        };
        let metadata_color = if selected {
            theme.muted_foreground
        } else {
            crate::desktop::theme::explorer_metadata(theme.mode)
        };
        let label = file_status.label(if let Some(text) = &badge {
            format!(
                "{name}, {text} {}",
                match (node.kind == NodeKind::Profile, text.as_str()) {
                    (true, "1") => "database",
                    (false, "1") => "schema",
                    (true, _) => "databases",
                    (false, _) => "schemas",
                }
            )
        } else {
            match count {
                Some(1) => format!("{name}, 1 item"),
                Some(count) => format!("{name}, {count} items"),
                None => hint.map_or_else(|| name.to_owned(), |h| format!("{name} {h}")),
            }
        });
        let main = flat_button(("explorer-open", key), label, false, theme)
            .w_full()
            .min_w_0()
            .h(ROW_HEIGHT)
            .overflow_hidden()
            .track_focus(&focus.clone().tab_index(0).tab_stop(true))
            .aria_toggled(if selected {
                accesskit::Toggled::True
            } else {
                accesskit::Toggled::False
            })
            .when_some(expanded, |button, open| button.aria_expanded(open))
            .child(
                div()
                    .flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(NODE_LABEL_GAP)
                    .font_weight(FontWeight::NORMAL)
                    .child(
                        div()
                            .w(NODE_ICON_SLOT)
                            .h(NODE_ICON_SLOT)
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(glyph),
                    )
                    .child(
                        file_status.style_filename(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.25))
                                .text_color(label_color)
                                .child(name.to_owned()),
                            cx,
                        ),
                    )
                    .children(hint.filter(|_| width >= px(250.)).map(|text| {
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(11.25))
                            .text_color(metadata_color)
                            .child(text.to_owned())
                    }))
                    .children(badge.map(|text| {
                        let db = live.and_then(|r| r.database.clone());
                        div()
                            .id(("catalog-visibility", key))
                            .flex_shrink_0()
                            .px(px(2.))
                            .h(px(21.))
                            .flex()
                            .items_center()
                            .border_1()
                            .rounded(px(3.))
                            .border_color(theme.muted_foreground.opacity(0.18))
                            .text_size(px(11.25))
                            .text_color(metadata_color)
                            .child(text)
                            .when(
                                profile.draft.live
                                    && crate::desktop::live_catalog::location::network_sql(engine)
                                    && profile.can_read_live()
                                    && (db.is_none() || engine != Engine::Mysql),
                                |b| {
                                    b.cursor_pointer()
                                        .hover(|s| s.bg(theme.secondary))
                                        .on_click(cx.listener(move |v, _, w, cx| {
                                            cx.stop_propagation();
                                            v.choose_visible(node.profile, db.clone(), w, cx);
                                        }))
                                },
                            )
                    }))
                    .children(count.map(|count| {
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.25))
                            .text_color(metadata_color)
                            .child(count.to_string())
                    })),
            )
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                let profile = &view.profiles[node.profile];
                if let NodeKind::QueryEntry(id) = node.kind {
                    if let Some(entry) = profile.query_files.entries.get(&id) {
                        entry.focus.focus(window, cx);
                    }
                } else if let Some(row) = profile.explorer.live.row(node.kind) {
                    row.focus(cx).focus(window, cx);
                } else if let Some(item) = profile.explorer.details.item(node.kind) {
                    item.focus.focus(window, cx);
                } else if matches!(node.kind, NodeKind::Live(..) | NodeKind::Detail(..)) {
                    return;
                } else {
                    profile.explorer.focus[node.kind.index()].focus(window, cx);
                }
                if query_row {
                    cx.stop_propagation();
                }
                let activate = event.is_keyboard() || event.click_count() == 2;
                view.select_explorer_node(node.profile, node.kind);
                if matches!(node.kind, NodeKind::Detail(..)) && activate {
                    if detail_expansion.is_some() {
                        view.toggle_details(node, window, cx);
                    } else if let Some(d) =
                        view.profiles[node.profile].explorer.details.item(node.kind)
                    {
                        let body = format!("{}  {}", d.label, d.hint);
                        window.show_toast(ToastMessage::info(body), cx);
                    }
                } else if let Some(folder) = folder.filter(|_| activate) {
                    view.toggle_explorer_branch(node, folder, window, cx);
                } else if activate || node.kind == NodeKind::Profile {
                    view.activate_explorer_node(node.profile, node.kind, window, cx);
                } else {
                    cx.notify();
                }
            }));
        let drag = self.query_item_source(node).map(|source| {
            if selected && !group.is_empty() {
                group.clone()
            } else {
                Rc::from([source])
            }
        });
        let target = node
            .kind
            .query_drop_target(entry.is_some_and(|entry| entry.folder));

        let row = row
            .when_some(drag.zip(icon), |row, (sources, icon)| {
                let name = if sources.len() == 1 {
                    SharedString::from(
                        sources[0]
                            .path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    )
                } else {
                    SharedString::from(format!("{} items", sources.len()))
                };
                row.on_drag(
                    QueryItems {
                        profile: node.profile,
                        engine,
                        sources,
                    },
                    move |_, cursor_offset, _, cx| {
                        cx.new(|_| ExplorerDragPreview {
                            name: name.clone(),
                            icon,
                            cursor_offset,
                        })
                    },
                )
            })
            .when_some(
                icon.filter(|_| {
                    !profile.draft.live
                        && crate::desktop::demo::relational(engine)
                        && (table_id(node.kind).is_some()
                            || matches!(node.kind, NodeKind::TableFolder(_)))
                }),
                |row, icon| {
                    let name: SharedString = name.to_owned().into();
                    row.on_drag(
                        TableDrag {
                            source: node,
                            name: name.clone(),
                        },
                        move |_, cursor_offset, _, cx| {
                            cx.new(|_| ExplorerDragPreview {
                                name: name.clone(),
                                icon,
                                cursor_offset,
                            })
                        },
                    )
                },
            )
            .when(
                !profile.draft.live && node.kind.table_destination(engine).is_some(),
                |row| {
                    let view = cx.weak_entity();
                    row.can_drop(move |drag, _, cx| {
                        drag.downcast_ref::<TableDrag>().is_some_and(|drag| {
                            view.upgrade()
                                .is_some_and(|view| view.read(cx).can_drop_table(drag, node))
                        })
                    })
                    .drag_over::<TableDrag>(|style, _, _, cx| {
                        style
                            .border_1()
                            .bg(cx.theme().ring.opacity(0.16))
                            .border_color(cx.theme().ring)
                    })
                    .on_drop(cx.listener(
                        move |view, drag: &TableDrag, window, cx| {
                            view.drop_table(drag, node, window, cx)
                        },
                    ))
                },
            )
            .when_some(
                target.filter(|_| profile.folder.is_some()),
                |row, parent| {
                    let view = cx.weak_entity();
                    row.can_drop(move |drag, _, cx| {
                        drag.downcast_ref::<QueryItems>().is_some_and(|drag| {
                            view.upgrade().is_some_and(|view| {
                                view.read(cx).can_drop_query(drag, node.profile, parent)
                            })
                        })
                    })
                    .drag_over::<QueryItems>(|style, _, _, cx| {
                        style
                            .border_1()
                            .bg(cx.theme().ring.opacity(0.16))
                            .border_color(cx.theme().ring)
                    })
                    .on_drop(cx.listener(
                        move |view, drag: &QueryItems, window, cx| {
                            view.drop_query(drag, node.profile, parent, window, cx);
                        },
                    ))
                },
            )
            .children((selected || keyboard_focus).then(|| {
                div()
                    .absolute()
                    .left(ROW_INSET)
                    .right(ROW_INSET)
                    .top_0()
                    .bottom_0()
                    .rounded(px(4.))
                    .when(selected, |band| {
                        band.bg(crate::desktop::theme::explorer_selection(
                            theme,
                            focus.is_focused(window),
                        ))
                    })
                    .when(keyboard_focus, |band| {
                        band.border_1().border_color(theme.ring)
                    })
            }))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .w(DISCLOSURE_SLOT)
                    .children(expanded.map(|expanded| {
                        let expander_focus = folder
                            .map(|folder| &explorer.expanders[folder.index()])
                            .or_else(|| entry.map(|entry| &entry.expander_focus))
                            .or_else(|| detail.map(|row| &row.expander))
                            .or_else(|| live.map(|row| row.expander_focus(cx)))
                            .unwrap_or(focus);
                        let pointer_focus = expander_focus.clone();
                        flat_button(
                            ("explorer-expander", key),
                            format!("{} {name}", if expanded { "Collapse" } else { "Expand" }),
                            keyboard_input,
                            theme,
                        )
                        .size(DISCLOSURE_SIZE)
                        .opacity(0.84)
                        .aria_expanded(expanded)
                        .track_focus(&expander_focus.clone().tab_index(0).tab_stop(true))
                        .child(ExplorerIcon::disclosure(expanded, theme.mode.is_dark()))
                        .on_click(cx.listener(
                            move |view, event: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                if event.is_keyboard() || event.click_count() <= 1 {
                                    pointer_focus.focus(window, cx);
                                    if detail_expansion.is_some() {
                                        view.toggle_details(node, window, cx);
                                    } else if let Some(folder) = folder {
                                        view.toggle_explorer_branch(node, folder, window, cx);
                                    } else if let NodeKind::QueryEntry(id) = node.kind {
                                        view.set_query_folder_expanded(node, id, !expanded, cx);
                                    } else {
                                        view.change_live_expansion(node, !expanded, cx);
                                    }
                                }
                            },
                        ))
                    })),
            )
            .child(div().flex_1().min_w_0().child(main));
        let row = row.when_some(detail, |row, d| {
            crate::desktop::chrome::hover_hint(row, format!("{}  {}", d.label, d.hint), None)
        });
        let context_view = cx.entity().downgrade();
        let focus = focus.clone();
        let name = name.to_owned();
        let menu_target = focus.clone();
        row.on_mouse_down(MouseButton::Right, move |_, window, cx| {
            focus.focus(window, cx)
        })
        .context_menu(move |menu, window, cx| {
            Self::explorer_menu(
                menu.action_context(menu_target.clone()),
                node,
                &name,
                &context_view,
                window,
                cx,
            )
        })
        .into_any_element()
    }

    fn explorer_status(&self, node: NodeId, focus: &FocusHandle, cx: &Context<Self>) -> AnyElement {
        let profile = &self.profiles[node.profile];
        let branch = &profile.explorer.branch;
        let (state, detail, action) = if !profile.draft.catalog_scope.includes_default() {
            (Status::Empty, "No sample objects are in scope.", None)
        } else if branch.pending.is_some() {
            (Status::Loading, "Reading sample objects…", None)
        } else if branch.result == Some(LoadResult::TimedOut) {
            (Status::Failed, "Catalog load timed out.", Some("Retry"))
        } else {
            (Status::Canceled, "Catalog load paused.", Some("Load"))
        };
        let target = StatusTarget::profile(node.profile, profile.draft.engine, "Catalog");
        let diagnostic_focus = if action.is_some() {
            &profile.explorer.status_detail_focus
        } else {
            focus
        };
        let status = Notice::new(state, target).detail(detail).compact(
            ("explorer-status", node.key()),
            diagnostic_focus,
            cx,
        );
        if let Some(action) = action {
            status
                .child(
                    surface_button(Button::new(("explorer-retry", node.key())), cx)
                        .small()
                        .compact()
                        .label(action)
                        .accessibility_label(format!(
                            "{action} sample objects for {}",
                            profile.draft.value(Field::Name)
                        ))
                        .track_focus(focus)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.profiles[node.profile].explorer.focus[NodeKind::Profile.index()]
                                .focus(window, cx);
                            view.load_open_explorer_branch(node.profile, window, cx);
                        })),
                )
                .into_any_element()
        } else {
            status.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Branch, Category, Folder, LoadResult, NodeId, NodeKind, QUERY_FILES_CONTEXT, branch_rows,
        default_expansion, query_history_bindings,
    };
    use crate::desktop::profile::Engine;
    use gpui_kit::{KeyContext, Keystroke, Task};

    #[test]
    fn narrow_panes_keep_deep_labels_visible() {
        use super::{px, tree_indent};
        assert_eq!(tree_indent(5, px(356.)), px(95.));
        assert!(tree_indent(6, px(184.)) > tree_indent(5, px(184.)));
        assert!(tree_indent(16, px(184.)) <= px(45.));
    }

    #[test]
    fn database_and_server_tree_nodes_cannot_accept_query_file_drops() {
        use super::QueryId;
        for node in [
            NodeKind::Profile,
            NodeKind::DatabaseObjects,
            NodeKind::Namespace,
            NodeKind::CatalogFolder(Category::Data),
            NodeKind::Object,
            NodeKind::ServerObjects,
            NodeKind::CatalogFolder(Category::ServerPrincipals),
            NodeKind::Live(0, 1),
            NodeKind::Live(1, 1),
        ] {
            assert_eq!(node.query_drop_target(true), None);
        }
        assert_eq!(NodeKind::QueryFiles.query_drop_target(false), Some(None));
        assert_eq!(
            NodeKind::QueryEntry(QueryId(1)).query_drop_target(true),
            Some(Some(QueryId(1)))
        );
        assert_eq!(
            NodeKind::QueryEntry(QueryId(1)).query_drop_target(false),
            None
        );
    }

    #[test]
    fn query_selection_is_scoped_to_the_connection_and_engine() {
        use super::{QueryId, same_query_tree};
        let file = NodeId::new(0, NodeKind::QueryEntry(QueryId(1)), Engine::Postgres);
        let folder = NodeId::new(0, NodeKind::QueryEntry(QueryId(2)), Engine::Postgres);
        assert!(same_query_tree(file, folder));
        assert!(!same_query_tree(
            file,
            NodeId::new(1, folder.kind, Engine::Postgres)
        ));
        assert!(!same_query_tree(
            file,
            NodeId::new(0, folder.kind, Engine::Mysql)
        ));
    }

    #[test]
    fn history_shortcuts_only_match_query_files_context() {
        let keys = if cfg!(target_os = "macos") {
            ["cmd-z", "cmd-shift-z"]
        } else {
            ["ctrl-z", "ctrl-shift-z"]
        };
        for (binding, key) in query_history_bindings().into_iter().zip(keys) {
            assert_eq!(
                binding.match_keystrokes(&[Keystroke::parse(key).unwrap()]),
                Some(false),
            );
            let predicate = binding.predicate().unwrap();
            let explorer = KeyContext::parse("DataStudioExplorer").unwrap();
            assert!(!predicate.eval(std::slice::from_ref(&explorer)));
            assert!(predicate.eval(&[explorer, KeyContext::parse(QUERY_FILES_CONTEXT).unwrap()]));
            assert!(!predicate.eval(&[KeyContext::parse("DataStudioQuery Input").unwrap()]));
        }
    }

    #[test]
    fn node_ids_survive_expansion_and_keep_profiles_and_engines_separate() {
        use NodeKind::{Profile, Status};
        let branch = Branch {
            result: Some(LoadResult::Ready),
            ..Branch::default()
        };
        let mut keys = std::collections::HashSet::new();
        for profile in 0..super::super::MAX_DEMO_PROFILES {
            let root = NodeId::new(profile, Profile, Engine::Postgres);
            assert!(keys.insert(root.key()));
            for engine in Engine::ALL {
                assert_eq!(root, NodeId::new(profile, Profile, engine));
                let state = [true; Folder::COUNT];
                for kind in branch_rows(state, engine, true, &branch)
                    .skip(1)
                    .chain([Status])
                {
                    assert!(kind.index() < NodeKind::COUNT);
                    assert_eq!(
                        kind.depth(engine),
                        kind.parent(engine).unwrap().depth(engine) + 1
                    );
                    assert!(keys.insert(NodeId::new(profile, kind, engine).key()));
                }
            }
        }
    }

    #[test]
    fn connections_get_the_groups_that_match_their_engine() {
        use NodeKind::{
            CatalogFolder, DatabaseObjects, Namespace, Object, Profile, QueryFiles, ServerObjects,
            Status,
        };
        let ready = Branch {
            result: Some(LoadResult::Ready),
            ..Branch::default()
        };
        for (engine, expected, has_server) in [
            (Engine::Postgres, &["Tables"][..], false),
            (Engine::Mysql, &["Tables"], false),
            (Engine::SqlServer, &["Tables"], true),
            (Engine::Sqlite, &["Tables"], true),
            (Engine::Mongo, &["Collections", "Views"], false),
            (Engine::Redis, &["Keys"], false),
        ] {
            let rows = branch_rows(default_expansion(), engine, true, &ready).collect::<Vec<_>>();
            assert_eq!(rows.first(), Some(&Profile));
            let nested = matches!(engine, Engine::SqlServer | Engine::Postgres);
            assert_eq!(rows.contains(&NodeKind::Database), nested);
            assert_eq!(rows.contains(&DatabaseObjects), nested);
            assert_eq!(
                Namespace.parent(engine),
                Some(if nested { NodeKind::Database } else { Profile })
            );
            if nested {
                assert_eq!(rows[1], NodeKind::Database);
                assert_eq!(rows[2], Namespace);
                assert_eq!(DatabaseObjects.parent(engine), Some(NodeKind::Database));
                assert!(
                    rows.iter().position(|n| *n == DatabaseObjects)
                        > rows.iter().position(|n| *n == Object)
                );
            }
            assert!(rows.contains(&QueryFiles));
            assert_eq!(rows.contains(&ServerObjects), has_server);
            let names = rows
                .iter()
                .filter_map(|row| match row {
                    CatalogFolder(category) if row.parent(engine) == Some(Namespace) => {
                        Some(category.name(engine))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(names, expected, "{}", engine.name());
            assert!(rows.contains(&Object));
            assert_eq!(Object.parent(engine), Some(CatalogFolder(Category::Data)));

            let unloaded = Branch::default();
            let loading =
                branch_rows(default_expansion(), engine, true, &unloaded).collect::<Vec<_>>();
            assert!(loading.contains(&Status));
            assert!(loading.contains(&QueryFiles));
            assert!(!loading.contains(&Object));
            assert_eq!(loading.contains(&ServerObjects), has_server);
            assert!(!loading.contains(&DatabaseObjects));
        }
    }

    #[test]
    fn collapsing_groups_keeps_counts_and_scope() {
        use NodeKind::{
            CatalogFolder, DatabaseObjects, Namespace, Object, Profile, Query, ServerObjects,
            Status,
        };
        let ready = Branch {
            result: Some(LoadResult::Ready),
            ..Branch::default()
        };
        let engine = Engine::Postgres;
        let mut expansion = default_expansion();
        expansion[Folder::Catalog(Category::Data).index()] = false;
        expansion[Folder::QueryFiles.index()] = false;
        expansion[Folder::ServerObjects.index()] = true;
        let rows =
            |expansion, scope| branch_rows(expansion, engine, scope, &ready).collect::<Vec<_>>();
        let scoped = rows(expansion, true);
        assert!(scoped.contains(&Namespace));
        assert!(scoped.contains(&CatalogFolder(Category::Data)));
        assert!(!scoped.contains(&CatalogFolder(Category::UsersAndRoles)));
        assert!(!scoped.contains(&Object));
        assert!(!scoped.contains(&Query));
        let outside = rows(expansion, false);
        assert!(!outside.contains(&Namespace));
        assert!(outside.contains(&Status));
        assert!(!outside.contains(&CatalogFolder(Category::UsersAndRoles)));
        expansion[Folder::DatabaseObjects.index()] = true;
        assert!(rows(expansion, true).contains(&CatalogFolder(Category::Extensions)));
        expansion[Folder::DatabaseObjects.index()] = false;
        assert!(rows(expansion, true).contains(&Namespace));
        assert!(!rows(expansion, true).contains(&CatalogFolder(Category::Extensions)));
        expansion[Folder::Database.index()] = false;
        assert!(!rows(expansion, true).contains(&Namespace));
        assert!(!rows(expansion, true).contains(&DatabaseObjects));
        assert!(!rows(expansion, true).contains(&ServerObjects));
        expansion[Folder::Profile.index()] = false;
        assert_eq!(rows(expansion, true), [Profile]);

        assert_eq!(DatabaseObjects.item_count(3), None);
        assert_eq!(ServerObjects.item_count(3), None);
        assert_eq!(CatalogFolder(Category::Data).item_count(3), Some(3));
        assert_eq!(CatalogFolder(Category::Views).item_count(3), Some(0));
    }

    #[test]
    fn file_hints_show_the_relative_path_and_hide_external_directories() {
        use std::path::Path;
        let root = Path::new("workspace/queries");
        assert_eq!(
            super::query_path_hint(&root.join("reports/Query.SQL"), Some(root)).as_deref(),
            Some("../reports/Query.SQL")
        );
        assert_eq!(
            super::query_path_hint(Path::new("private/Query.SQL"), Some(root)).as_deref(),
            Some("…/Query.SQL")
        );
    }

    #[test]
    fn sqlite_engine_objects_belong_to_the_connection() {
        let mut expansion = default_expansion();
        expansion[Folder::ServerObjects.index()] = true;
        let rows =
            branch_rows(expansion, Engine::Sqlite, true, &Branch::default()).collect::<Vec<_>>();
        let server = rows
            .iter()
            .position(|r| *r == NodeKind::ServerObjects)
            .unwrap();
        let children = rows[server + 1..]
            .iter()
            .take_while(|node| node.parent(Engine::Sqlite) == Some(NodeKind::ServerObjects))
            .map(|node| match node {
                NodeKind::CatalogFolder(c) => c.name(Engine::Sqlite),
                _ => unreachable!(),
            })
            .collect::<Vec<_>>();
        assert_eq!(children, ["Collations", "Modules", "Routines"]);
    }

    #[test]
    fn sql_server_sample_objects_stay_in_their_own_scopes() {
        use NodeKind::{CatalogFolder, CatalogItem, DatabaseObjects, ServerObjects};
        let ready = Branch {
            result: Some(LoadResult::Ready),
            ..Branch::default()
        };
        let engine = Engine::SqlServer;
        let mut expansion = default_expansion();
        expansion[Folder::ServerObjects.index()] = true;
        let list =
            |expanded, scope| branch_rows(expanded, engine, scope, &ready).collect::<Vec<_>>();
        assert!(list(expansion, true).contains(&DatabaseObjects));
        assert!(!list(expansion, true).contains(&CatalogFolder(Category::Assemblies)));
        expansion[Folder::DatabaseObjects.index()] = true;
        let default_rows = list(expansion, true);
        assert_eq!(ServerObjects.parent(engine), Some(NodeKind::Profile));
        assert_eq!(NodeKind::QueryFiles.parent(engine), Some(NodeKind::Profile));
        let mut closed = expansion;
        closed[Folder::Database.index()] = false;
        assert_eq!(
            list(closed, true),
            [
                NodeKind::Profile,
                NodeKind::Database,
                ServerObjects,
                CatalogFolder(Category::Collations),
                CatalogFolder(Category::LinkedServers),
                CatalogFolder(Category::ServerPrincipals),
                NodeKind::QueryFiles,
                NodeKind::Query
            ]
        );
        for &category in Category::database(engine)
            .iter()
            .chain(Category::server(engine))
        {
            let folder = CatalogFolder(category);
            let count = category.items().len();
            assert!(count > 0 && count <= Category::MAX_ITEMS);
            assert!(default_rows.contains(&folder));
            assert!(!default_rows.contains(&CatalogItem(category, 0)));
            assert_eq!(folder.item_count(1), Some(count));
            assert_eq!(
                folder.parent(engine),
                Some(if category.is_server() {
                    ServerObjects
                } else {
                    DatabaseObjects
                })
            );
            expansion[Folder::Catalog(category).index()] = true;
            let expanded = list(expansion, true);
            let start = expanded.iter().position(|kind| *kind == folder).unwrap() + 1;
            for (index, kind) in expanded[start..start + count].iter().enumerate() {
                assert_eq!(*kind, CatalogItem(category, index));
            }
            assert_eq!(
                list(expansion, false).contains(&folder),
                category.is_server()
            );
            expansion[Folder::Catalog(category).index()] = false;
            assert_eq!(list(expansion, true), default_rows);
        }
    }

    #[test]
    fn canceled_or_replaced_loads_cannot_publish_and_failed_loads_can_retry() {
        let mut branch = Branch {
            pending: Some((1, Task::ready(()))),
            result: None,
        };
        branch.pending = None;
        assert!(!branch.complete(1, LoadResult::TimedOut));
        branch.pending = Some((2, Task::ready(())));
        assert!(!branch.complete(1, LoadResult::Ready));
        assert!(branch.result.is_none());
        assert!(branch.complete(2, LoadResult::TimedOut));
        assert_eq!(branch.result, Some(LoadResult::TimedOut));
        branch.pending = Some((3, Task::ready(())));
        assert!(branch.complete(3, LoadResult::Ready));
        assert_eq!(branch.result, Some(LoadResult::Ready));
        assert!(branch.pending.is_none());
    }
}
