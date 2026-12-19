mod assistant;
mod close_tabs;
mod commands;
mod documentation;
mod edit;
mod explorer;
mod panes;
pub(super) mod query;
mod query_files;
mod quit;
mod results;
mod rows;
mod session;
mod tab_menu;
mod tab_surfaces;
mod tables;
#[cfg(all(feature = "ui-bench", target_os = "macos"))]
pub(super) mod ui_bench;
mod updates;
mod workspace_controls;

use self::explorer::{Explorer, ExplorerProfile, NodeKind};
use self::panes::{
    DEFAULT_EXPLORER_WIDTH, Divider, INSET, OutputDock, OutputSize, ResizePane, explorer_width,
    panel, with_output,
};
use self::query::QueryDraft;
use self::query_files::{PathChange, QueryFiles, QueryId};
use self::results::{Owner, ResultsView};
use self::rows::{RowContext, RowTool};
use self::tables::{DemoTable, TableId, TableRef};
use self::workspace_controls::{Preferences, SidebarView};
use super::chrome::{
    UI_TEXT, action_icon, command, hover_hint, icon_button, menu_command, object_icon,
    surface_button,
};
use super::connection::{ConnectionEditor, connection_dialog_size};
use super::demo::{
    self, Action,
    rows::Rows,
    structure::{ReviewRevision, Target},
};
use super::profile::{Engine, Field, ProfileDraft};
use super::status::{Notice, State as Status, Target as StatusTarget};
use super::storage::ConnectionFolder;
use super::toast::{ToastMessage, ToastWindowExt};
use super::tools::{Converter, Relationships, Review, SeedStudio};
use gpui_kit::component::{
    ActiveTheme, Disableable, FocusableExt, Icon, Sizable, TitleBar, WindowExt,
    button::{Button, ButtonVariants},
    dialog::DialogEntrance,
    input::EditorState,
    label::Label,
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem, ShowContextMenu},
};
use gpui_kit::*;
use gpui_kit::{assets::IconName, prelude::FluentBuilder};
use std::collections::{HashMap, HashSet};

const MAX_DEMO_PROFILES: usize = 32;
const TAB_HEIGHT: f32 = 30.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnectionEntry {
    Engine(Engine),
    Server,
    Sqlite,
    Sample,
}

const WELCOME_CHOICES: [(ConnectionEntry, &str, IconName, &str, &str); 3] = [
    (
        ConnectionEntry::Server,
        "connect-server",
        IconName::Server,
        "Connect to a database",
        "Use a database server you already have.",
    ),
    (
        ConnectionEntry::Sqlite,
        "open-sqlite",
        IconName::FolderOpen,
        "Open a SQLite file",
        "Browse a database file on this computer.",
    ),
    (
        ConnectionEntry::Sample,
        "try-sample",
        IconName::Database,
        "Try sample data",
        "Explore DataStudio without a database server.",
    ),
];

impl ConnectionEntry {
    fn draft(self) -> ProfileDraft {
        let mut draft = ProfileDraft::default();
        draft.live = self != Self::Sample;
        if let Self::Engine(engine) = self {
            draft.select_engine(engine);
            draft.set(Field::Name, engine.name().into());
        }
        if self == Self::Sqlite {
            draft.select_engine(Engine::Sqlite);
            draft.set(Field::File, String::new());
            draft.set(Field::Name, "SQLite".into());
        }
        draft
    }
}

type RestoredSession = (session::Store, Vec<session::RestoredProfile>);

pub(super) struct SessionStartup(std::io::Result<Option<RestoredSession>>);

impl SessionStartup {
    pub fn load() -> Self {
        Self(
            session::Store::default_path()
                .map(session::Store::open)
                .transpose(),
        )
    }
}

pub(super) use commands::*;

pub(super) fn init(cx: &mut App) {
    explorer::init(cx);
    results::init(cx);
    tab_menu::init(cx);
    commands::bind(cx);
}

pub struct Workbench {
    ai: assistant::Config,
    chat: Option<Entity<assistant::Chat>>,
    chat_expanded: bool,
    documentation: Option<Entity<documentation::Reader>>,
    main_window: AnyWindowHandle,
    profiles: Vec<WorkspaceProfile>,
    active: Option<usize>,
    tab: Tab,
    preferences: Preferences,
    sidebar_view: SidebarView,
    explorer_width: Pixels,
    output_source: Option<query::QuerySource>,
    empty_output_open: bool,
    unconnected_output_size: OutputSize,
    resize_grab: Pixels,
    explorer_open: bool,
    quick_open_origin: Option<Point<Pixels>>,
    shell_focus: FocusHandle,
    workspace_surface_focus: FocusHandle,
    explorer_toggle_focus: FocusHandle,
    workspace_start_focus: FocusHandle,
    tool_content_focus: FocusHandle,
    explorer: Explorer,
    query_area_focus: FocusHandle,
    results_focus: FocusHandle,
    tab_focus: [FocusHandle; Tab::FIXED_COUNT],
    tab_scroll: ScrollHandle,
    split_focus: FocusHandle,
    split_title_focus: FocusHandle,
    tab_settings: tab_menu::TabSettings,
    session_store: Option<session::Store>,
    session_revision: u64,
    quit_in_progress: bool,
    updates: updates::Updates,
    query_path_change: Option<PathChange>,
    row_dialogs: Vec<(AnyWindowHandle, WeakEntity<RowTool>)>,
    _appearance_subscription: Subscription,
    _bounds_subscription: Subscription,
    _split_focus_subscriptions: [Subscription; 2],
    _session_quit_subscription: Subscription,
}

const EXPLORER_HEADER_HEIGHT: Pixels = px(40.);

fn narrow_shell(width: Pixels) -> bool {
    width < px(720.)
}

fn pane() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}

fn select_button(engine: Engine, namespace: &str, name: &str, preferences: Preferences) -> Button {
    let (left, right) = demo::quote_pair(engine);
    let quote = |n: &str| {
        format!(
            "{left}{}{right}",
            n.replace(right, &format!("{right}{right}"))
        )
    };
    let object = format!("{}.{}", quote(namespace), quote(name));
    let sql = if engine == Engine::SqlServer {
        format!("SELECT TOP (100) * FROM {object};")
    } else {
        format!("SELECT * FROM {object} LIMIT 100;")
    };
    hover_hint(
        Button::new("table-select").small().ghost().label("SQL"),
        "Show sample SELECT",
        None,
    )
    .on_click(move |_, w, c| {
        results::actions::text_panel(
            "Sample SELECT".into(),
            preferences.sql_preview(sql.clone(), c),
            w,
            c,
        )
    })
}

fn toolbar(cx: &App) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .px_3()
        .py_1()
        .bg(cx.theme().title_bar)
        .border_color(cx.theme().border)
        .flex_shrink_0()
}

pub(super) const FOOTER_HEIGHT: Pixels = px(34.);

impl Workbench {
    fn workspace_footer(
        &self,
        index: Option<usize>,
        tab: Tab,
        host: Option<AnyWindowHandle>,
        cx: &Context<Self>,
    ) -> Div {
        toolbar(cx)
            .border_t_1()
            .flex_nowrap()
            .px(px(12.))
            .py_0()
            // Balance the top divider and the pane gutter above the main footer.
            .pb(px(1.) + if host.is_none() { INSET } else { px(0.) })
            .h(FOOTER_HEIGHT)
            .line_height(px(18.))
            .text_size(px(13.))
            .child(self.workspace_breadcrumb(index, tab, host, cx))
            .children(index.and_then(|index| {
                let draft = &self.profiles[index].draft;
                (draft.live || draft.is_read_only()).then(|| {
                    div()
                        .flex_none()
                        .text_color(cx.theme().muted_foreground)
                        .child(draft.environment_label().to_lowercase())
                })
            }))
            .children(index.and_then(|index| {
                let detached = host.is_some();
                let source = self.query_source(index, tab).or_else(|| {
                    if detached {
                        None
                    } else {
                        self.main_output_source()
                            .or_else(|| self.query_source(index, Tab::Query))
                    }
                })?;
                self.query_output_footer(source, detached, tab, cx)
            }))
    }
}

fn table_modes(
    structure: bool,
    cx: &Context<Workbench>,
    switch: fn(&mut WorkspaceProfile, bool),
    index: usize,
) -> Div {
    use crate::desktop::chrome::grid::GridButton;
    results::tool_group()
        .gap(px(2.))
        .children([(false, "Data"), (true, "Structure")].map(|(mode, name)| {
            Button::new(("table-mode", mode as usize))
                .small()
                .h(px(26.))
                .label(name)
                .grid_tab(structure == mode, cx)
                .on_click(cx.listener(move |work, _, _, cx| {
                    switch(&mut work.profiles[index], mode);
                    cx.notify();
                }))
        }))
}

fn table_controls(cx: &App) -> Div {
    toolbar(cx)
        .py_0()
        .text_size(px(12.))
        .min_h(px(30.))
        .border_b_1()
}

struct WorkspaceProfile {
    draft: ProfileDraft,
    folder: Option<ConnectionFolder>,
    table_names: [Option<String>; Engine::ALL.len()],
    explorer: ExplorerProfile,
    queries: [Option<QueryDraft>; Engine::ALL.len()],
    history_queries: [Option<QueryDraft>; Engine::ALL.len()],
    query_history: query::QueryHistory,
    query_files: QueryFiles,
    converter: Option<Entity<Converter>>,
    object_open: bool,
    query_open: bool,
    closed_tabs: Vec<Tab>,
    pinned_tabs: HashSet<Tab>,
    bookmarks: HashSet<Tab>,
    split: Option<tab_surfaces::TabSplit>,
    output_size: OutputSize,
    detached_tabs: HashMap<Tab, AnyWindowHandle>,
    object_results: Option<Entity<ResultsView>>,
    object_status_focus: FocusHandle,
    review_revision: ReviewRevision,
    definition_revision: ReviewRevision,
    rows: [Option<Rows>; Engine::ALL.len()],
    tables: [Vec<DemoTable>; Engine::ALL.len()],
    table_folders: [explorer::table_folders::TableFolders; Engine::ALL.len()],
    selected_table: TableId,
    show_structure: bool,
    tool: Option<Tool>,
}

impl WorkspaceProfile {
    fn new(
        draft: ProfileDraft,
        folder: Option<ConnectionFolder>,
        queries: [Option<QueryDraft>; Engine::ALL.len()],
        cx: &mut App,
    ) -> Self {
        let object_open = !draft.live;
        Self {
            draft,
            folder,
            table_names: std::array::from_fn(|_| None),
            explorer: ExplorerProfile::new(cx),
            queries,
            history_queries: std::array::from_fn(|_| None),
            query_history: query::QueryHistory::default(),
            query_files: QueryFiles::default(),
            converter: None,
            object_open,
            query_open: true,
            closed_tabs: Vec::new(),
            pinned_tabs: HashSet::new(),
            bookmarks: HashSet::new(),
            split: None,
            output_size: OutputSize::default(),
            detached_tabs: HashMap::new(),
            object_results: None,
            object_status_focus: cx.focus_handle(),
            review_revision: ReviewRevision::default(),
            definition_revision: ReviewRevision::default(),
            rows: std::array::from_fn(|_| None),
            tables: std::array::from_fn(|_| Vec::new()),
            table_folders: Default::default(),
            selected_table: TableId::DEFAULT,
            show_structure: false,
            tool: None,
        }
    }

    fn object_name(&self) -> &str {
        self.table_name(self.selected_table)
    }

    fn default_table_name(&self) -> &str {
        self.table_names[self.draft.engine as usize]
            .as_deref()
            .unwrap_or(self.draft.engine.object())
    }

    fn object_target(&self) -> Target {
        self.target_for(self.selected_table)
    }

    fn first_open_tab(&self) -> Tab {
        self.ordered_main_tabs(false)
            .into_iter()
            .next()
            .unwrap_or(Tab::Overview)
    }

    fn invalidate_review(&mut self, cx: &mut App) {
        self.review_revision.invalidate();
        match &self.tool {
            Some(Tool::Review(_, review)) => review.update(cx, |_, cx| cx.notify()),
            Some(Tool::Rows(_, review)) => review.update(cx, |_, cx| cx.notify()),
            Some(Tool::Seed(_)) => self.tool = None,
            _ => {}
        }
    }

    fn rows(&self) -> Option<&Rows> {
        self.rows_for(self.selected_table)
    }

    fn rows_mut(&mut self) -> &mut Rows {
        self.rows_for_mut(self.selected_table)
    }

    fn query(&self) -> &Entity<EditorState> {
        &self.query_draft().editor
    }

    fn query_draft(&self) -> &QueryDraft {
        self.queries[self.draft.engine as usize]
            .as_ref()
            .expect("The active engine has a draft")
    }

    fn query_draft_mut(&mut self) -> &mut QueryDraft {
        self.queries[self.draft.engine as usize]
            .as_mut()
            .expect("The active engine has a draft")
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash)]
enum Tab {
    Object,
    Query,
    HistoryQuery,
    Tool,
    #[default]
    Overview,
    QueryFile(QueryId),
}

impl Tab {
    const FIXED_COUNT: usize = 4;

    fn ui_key(self) -> usize {
        match self {
            Self::Object => 0,
            Self::Query => 1,
            Self::Tool => 2,
            Self::HistoryQuery => 3,
            Self::Overview => 4,
            Self::QueryFile(id) => 5 + id.0,
        }
    }

    fn is_query(self) -> bool {
        matches!(self, Self::Query | Self::HistoryQuery | Self::QueryFile(_))
    }
}

enum ToolSource {
    Query(Option<query::QueryKey>),
    TableFolder(Option<explorer::table_folders::TableLocation>),
    Database(String),
}

enum Tool {
    Review(Action, Entity<Review>),
    Rows(Action, Entity<RowTool>),
    Convert(Entity<Converter>),
    Relationships(Entity<Relationships>),
    Seed(Entity<SeedStudio>),
}

impl Tool {
    fn action(&self) -> Action {
        match self {
            Self::Review(action, _) | Self::Rows(action, _) => *action,
            Self::Convert(_) => Action::Convert,
            Self::Relationships(_) => Action::Relationships,
            Self::Seed(_) => Action::Seed,
        }
    }

    fn label(&self, engine: Engine) -> String {
        if matches!(self, Self::Rows(Action::ReviewRows, _)) && demo::relational(engine) {
            "Saved row changes".into()
        } else {
            self.action().label(engine)
        }
    }

    fn render(&self) -> AnyElement {
        match self {
            Self::Review(_, view) => view.clone().into_any_element(),
            Self::Rows(_, view) => view.clone().into_any_element(),
            Self::Convert(view) => view.clone().into_any_element(),
            Self::Relationships(view) => view.clone().into_any_element(),
            Self::Seed(view) => view.clone().into_any_element(),
        }
    }
}

impl Workbench {
    pub(super) fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        session: SessionStartup,
    ) -> Self {
        let subscription = cx.observe_window_appearance(window, |view, window, cx| {
            if view.preferences.appearance == super::theme::Appearance::System {
                view.preferences.appearance.apply(window.appearance(), cx);
            }
        });
        let shell_focus = cx.focus_handle();
        shell_focus.focus(window, cx);
        let split_focus = cx.focus_handle();
        let split_focus_subscriptions = [
            cx.on_focus_in(&split_focus, window, |_, _, cx| cx.notify()),
            cx.on_focus_out(&split_focus, window, |_, _, _, cx| cx.notify()),
        ];
        let bounds_subscription = cx.observe_window_bounds(window, |view, window, cx| {
            if view.explorer_open
                && narrow_shell(view.available_width(window))
                && view.workspace_surface_focus.contains_focused(window, cx)
            {
                view.shell_focus.focus(window, cx);
            }
        });
        let (session_store, restored_profiles) = match session.0 {
            Ok(Some((store, profiles))) => {
                if store.unavailable_count() > 0 {
                    cx.defer_in(window, |_, window, cx| {
                        window.show_toast(ToastMessage::warning(
                            "Some connection folders are unavailable. Reconnect the disk and restart DataStudio.",
                        ), cx);
                    });
                }
                (Some(store), profiles)
            }
            Err(_) => {
                cx.defer_in(window, |_, window, cx| {
                    window.show_toast(
                        ToastMessage::error("Could not restore the saved DataStudio workspace."),
                        cx,
                    );
                });
                (None, Vec::new())
            }
            Ok(None) => (None, Vec::new()),
        };
        let preferences = session_store
            .as_ref()
            .map_or_else(Preferences::default, |store| store.preferences());
        preferences.appearance.select(window, cx);
        let profiles = restored_profiles
            .into_iter()
            .enumerate()
            .map(|(index, saved)| {
                let mut queries = std::array::from_fn(|_| None);
                for (engine, path) in saved.query_files {
                    let mut query = Self::new_query(index, engine, saved.draft.live, window, cx);
                    query.restore_file_link(path);
                    query
                        .editor
                        .update(cx, |editor, cx| editor.replace_all("", window, cx));
                    queries[engine as usize] = Some(query);
                }
                for engine in saved.unlisted_queries {
                    let query = queries[engine as usize].get_or_insert_with(|| {
                        Self::new_query(index, engine, saved.draft.live, window, cx)
                    });
                    if !query.has_file_on_disk() {
                        query.hide_query_entry();
                    }
                }
                for (engine, file) in saved.deleted_queries {
                    let query = queries[engine as usize].get_or_insert_with(|| {
                        Self::new_query(index, engine, saved.draft.live, window, cx)
                    });
                    query.remember_deleted_query(Some(file));
                }
                for (engine, file) in saved.redo_queries {
                    if let Some(query) = queries[engine as usize].as_mut() {
                        query.remember_restored_query(file);
                    }
                }
                let engine = saved.draft.engine;
                queries[engine as usize].get_or_insert_with(|| {
                    Self::new_query(index, engine, saved.draft.live, window, cx)
                });
                let mut profile = WorkspaceProfile::new(saved.draft, saved.folder, queries, cx);
                profile.query_files.history = saved.query_transfer_history;
                profile.query_history = saved.query_history;
                for (engine, path) in saved.named_query_files {
                    profile.query_files.restore_external(engine, path, cx);
                }
                for demo in saved.demo {
                    let engine = demo.engine as usize;
                    profile.rows[engine] = demo.default_rows;
                    profile.table_folders[engine] = demo.folders;
                    profile.table_names[engine] = demo.default_name;
                    profile.tables[engine] = demo.tables;
                }
                profile.query_open = false;
                profile
            })
            .collect();
        let session_quit_subscription = cx.on_app_quit(|view, cx| {
            let save = view.session_snapshot().map(|(store, revision, snapshot)| {
                cx.background_executor()
                    .spawn(async move { store.save(revision, snapshot) })
            });
            async move {
                if let Some(save) = save {
                    let _ = save.await;
                }
            }
        });
        cx.defer_in(window, |view, window, cx| {
            for index in 0..view.profiles.len() {
                view.load_open_explorer_branch(index, window, cx);
                view.refresh_query_files(index, false, window, cx);
            }
            #[cfg(feature = "explorer-sample")]
            view.connect_explorer_sample(window, cx);
        });
        Self {
            main_window: window.window_handle(),
            profiles,
            active: None,
            ai: Default::default(),
            chat: None,
            chat_expanded: false,
            documentation: None,
            tab: Tab::default(),
            preferences,
            sidebar_view: SidebarView::Explorer,
            explorer_width: DEFAULT_EXPLORER_WIDTH,
            output_source: None,
            empty_output_open: false,
            unconnected_output_size: OutputSize::default(),
            resize_grab: px(0.),
            explorer_open: !narrow_shell(window.viewport_size().width),
            shell_focus,
            workspace_surface_focus: cx.focus_handle(),
            explorer_toggle_focus: cx.focus_handle(),
            workspace_start_focus: cx.focus_handle(),
            tool_content_focus: cx.focus_handle(),
            explorer: Explorer::default(),
            quick_open_origin: None,
            query_area_focus: cx.focus_handle(),
            results_focus: cx.focus_handle(),
            tab_focus: std::array::from_fn(|_| cx.focus_handle()),
            tab_scroll: ScrollHandle::new(),
            split_focus,
            split_title_focus: cx.focus_handle(),
            tab_settings: tab_menu::TabSettings::default(),
            session_store,
            session_revision: 0,
            quit_in_progress: false,
            updates: updates::Updates::default(),
            query_path_change: None,
            row_dialogs: Vec::new(),
            _appearance_subscription: subscription,
            _bounds_subscription: bounds_subscription,
            _split_focus_subscriptions: split_focus_subscriptions,
            _session_quit_subscription: session_quit_subscription,
        }
    }

    fn session_snapshot(&self) -> Option<(session::Store, u64, session::Snapshot)> {
        let store = self.session_store.clone()?;
        (self.session_revision > 0).then(|| {
            (
                store,
                self.session_revision,
                session::Snapshot::capture(&self.profiles, self.preferences),
            )
        })
    }

    fn persist_session(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.session_revision += 1;
        let Some((store, revision, snapshot)) = self.session_snapshot() else {
            return;
        };
        let save = cx
            .background_executor()
            .spawn(async move { store.save(revision, snapshot) });
        cx.spawn_in(window, async move |view, cx| {
            if let Err(error) = save.await {
                let _ = view.update_in(cx, |view, window, cx| {
                    if revision == view.session_revision {
                        let message = if error.kind() == std::io::ErrorKind::AlreadyExists {
                            "The workspace changed in another window. Restart DataStudio to reload it."
                        } else {
                            "Could not save the DataStudio workspace."
                        };
                        window.show_toast(ToastMessage::error(message), cx);
                    }
                });
            }
        }).detach();
    }

    fn set_explorer_visible(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.explorer_open = open;
        if !window.last_input_was_keyboard() {
            if self.tab == Tab::Query && (!open || !narrow_shell(self.available_width(window))) {
                let focus = self.query_area_focus.clone();
                window.on_next_frame(move |window, cx| focus.focus(window, cx));
            } else {
                self.shell_focus.focus(window, cx);
            }
        } else if open {
            if !self.focus_explorer_selection(window, cx) {
                self.explorer_toggle_focus.focus(window, cx);
            }
        } else {
            self.focus_workspace(window, cx);
        }
        cx.notify();
    }

    fn focus_workspace(&self, window: &mut Window, cx: &App) {
        let focus = match (self.active, self.tab) {
            (Some(index), tab) if tab.is_query() => self
                .query_source(index, tab)
                .and_then(|source| self.query_document(source))
                .map_or_else(
                    || self.query_area_focus.clone(),
                    |draft| draft.editor.read(cx).focus_handle(cx),
                ),
            (None, _) | (Some(_), Tab::Overview) => self.workspace_start_focus.clone(),
            (Some(index), tab) => self.workspace_tab_focus(index, tab).clone(),
        };
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
    }

    fn workspace_tab_focus(&self, index: usize, tab: Tab) -> &FocusHandle {
        if let Some(draft) = self
            .query_source(index, tab)
            .and_then(|source| self.query_document(source))
        {
            &draft.tab_focus
        } else {
            self.tab_focus
                .get(tab.ui_key())
                .unwrap_or(&self.query_area_focus)
        }
    }

    fn show_workspace(&mut self, window: &Window) {
        if narrow_shell(self.available_width(window)) {
            self.explorer_open = false;
        }
    }

    fn open_profile_editor(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_profile_editor(index, ConnectionEntry::Sample, window, cx);
    }

    fn show_profile_editor(
        &mut self,
        index: Option<usize>,
        entry: ConnectionEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index.is_none() && self.profile_limit_reached() {
            return;
        }
        if index.is_some_and(|index| self.live_creation_pending(Some(index))) {
            window.show_toast(
                ToastMessage::info("Wait for the database to confirm the creation."),
                cx,
            );
            return;
        }
        let draft = index
            .map(|index| self.profiles[index].draft.clone())
            .unwrap_or_else(|| entry.draft());
        let folder = index.and_then(|index| self.profiles[index].folder.clone());
        let default_parent = self
            .session_store
            .as_ref()
            .and_then(session::Store::connection_parent);
        let view = cx.entity().downgrade();
        let editor = cx.new(|cx| {
            ConnectionEditor::new(
                draft,
                folder,
                default_parent,
                move |saved, window, cx| {
                    window.close_dialog(cx);
                    if let Some((draft, folder, auth)) = saved {
                        let _ = view.update(cx, |view, cx| {
                            let saved_index =
                                view.save_profile(index, draft, Some(folder), window, cx);
                            if let (Some(auth), Some(index)) = (auth, saved_index) {
                                view.connect_live_catalog(index, auth, window, cx);
                            }
                        });
                    }
                },
                window,
                cx,
            )
        });
        let entry_focus = editor.read(cx).entry_focus().clone();
        let file_picker = (entry == ConnectionEntry::Sqlite).then(|| editor.downgrade());
        crate::desktop::dialog::open(window, cx, move |dialog, window, cx| {
            let size = connection_dialog_size(window, cx);
            let editor = editor.clone();
            dialog
                .centered()
                .entrance(DialogEntrance::None)
                .w(size.width)
                .h(size.height)
                .pt(px(12.))
                .gap(px(10.))
                .pb_0()
                .overflow_hidden()
                .title(if index.is_some() {
                    "Connection settings"
                } else {
                    match entry {
                        ConnectionEntry::Server | ConnectionEntry::Engine(_) => {
                            "Connect to a database"
                        }
                        ConnectionEntry::Sqlite => "Open a SQLite file",
                        ConnectionEntry::Sample => "New connection",
                    }
                })
                .overlay_closable(false)
                // Profile settings close through the explicit footer actions.
                .on_ok(|_, _, _| false)
                .content(move |content, _, _| {
                    content
                        .px_0()
                        .min_h_0()
                        .overflow_hidden()
                        .child(editor.clone())
                })
        });
        entry_focus.focus(window, cx);
        if let Some(editor) = file_picker {
            window.on_next_frame(move |window, cx| {
                let _ = editor.update(cx, |editor, cx| editor.choose_sqlite_file(window, cx));
            });
        }
    }

    fn profile_limit_reached(&self) -> bool {
        self.profiles.len()
            + self
                .session_store
                .as_ref()
                .map_or(0, session::Store::unavailable_count)
            >= MAX_DEMO_PROFILES
    }

    fn save_profile(
        &mut self,
        index: Option<usize>,
        draft: ProfileDraft,
        folder: Option<ConnectionFolder>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        if index.is_none() && self.profile_limit_reached() {
            return None;
        }
        if index.is_some_and(|index| self.live_creation_pending(Some(index))) {
            return None;
        }
        self.show_workspace(window);
        let engine = draft.engine;
        let target = index.unwrap_or(self.profiles.len());
        let needs_editor = self
            .profiles
            .get(target)
            .is_none_or(|profile| profile.queries[engine as usize].is_none());
        let mut new_query =
            needs_editor.then(|| Self::new_query(target, engine, draft.live, window, cx));
        if let Some(index) = index {
            self.profiles[index].dismiss_query_completions(cx);
            if draft.engine != self.profiles[index].draft.engine
                || draft.live != self.profiles[index].draft.live
            {
                self.reset_tab_placements(index, cx);
            }
            self.profiles[index].explorer.invalidate();
            let profile = &mut self.profiles[index];
            if let Some(folder) = folder {
                profile.folder.get_or_insert(folder);
            }
            profile.definition_revision.invalidate();
            profile.invalidate_review(cx);
            if profile.draft.catalog_scope != draft.catalog_scope
                || profile.draft.is_read_only() != draft.is_read_only()
                || !draft.matches_workspace_settings(&profile.draft)
            {
                profile.invalidate_query_results();
                if let Some(rows) = &mut profile.rows[profile.draft.engine as usize] {
                    rows.invalidate_drafts();
                }
                for table in &mut profile.tables[profile.draft.engine as usize] {
                    table.rows.invalidate_drafts();
                }
                profile.object_results = None;
            }
            if draft.engine != profile.draft.engine || draft.live != profile.draft.live {
                profile.selected_table = TableId::DEFAULT;
                profile.show_structure = false;
                profile.closed_tabs.clear();
            }
            if self.active == Some(index) && draft.matches_workspace_settings(&profile.draft) {
                profile.draft = draft;
                if profile.tool.as_ref().is_none_or(|tool| {
                    matches!(tool, Tool::Relationships(_))
                        || !tool.action().allowed_for(&profile.draft)
                }) {
                    profile.tool = None;
                    if self.tab == Tab::Tool {
                        self.tab = profile.first_open_tab();
                    }
                }
                self.reconcile_explorer_scope(index);
                self.load_open_explorer_branch(index, window, cx);
                self.focus_workspace(window, cx);
                self.persist_session(window, cx);
                return Some(index);
            }
            if let Some(query) = new_query.take() {
                profile.queries[engine as usize] = Some(query);
            }
            profile.draft = draft;
            profile.tool = None;
            self.activate_profile(index, window, cx);
        } else {
            let mut queries = std::array::from_fn(|_| None);
            queries[engine as usize] = new_query;
            let index = self.profiles.len();
            self.profiles
                .push(WorkspaceProfile::new(draft, folder, queries, cx));
            self.activate_profile(index, window, cx);
        }
        if let Some(index) = self.active {
            self.select_explorer_node(index, NodeKind::Profile);
            let profile = &mut self.profiles[index];
            profile.object_open = !profile.draft.live;
            self.tab = if profile.draft.live {
                Tab::Overview
            } else {
                Tab::Object
            };
        }
        self.focus_workspace(window, cx);
        self.persist_session(window, cx);
        Some(target)
    }

    fn open_live_table_designer(
        &mut self,
        index: usize,
        database: Option<String>,
        namespace: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_create_live(index) {
            window.show_toast(
                ToastMessage::warning("Connect with Reviewed CREATE enabled to create a table."),
                cx,
            );
            return;
        }
        self.show_workspace(window);
        self.activate_profile(index, window, cx);
        let profile = &mut self.profiles[index];
        profile.definition_revision.invalidate();
        let stamp = profile.definition_revision.capture();
        let mut draft = profile.draft.clone();
        if let Some(db) = &database {
            draft.set(Field::Database, db.clone());
        }
        profile.set_designer_database(Some(draft.value(Field::Database).to_owned()));
        draft.catalog_scope = crate::desktop::catalog::CatalogScope::default();
        let target = Target::from_profile(&draft);
        let status = StatusTarget::profile(index, target.engine, "Create table");
        let weak = cx.weak_entity();
        let designer = cx.new(|cx| {
            Review::new(Action::Create, target, status, stamp, None, window, cx).with_live_create(
                namespace.filter(|_| draft.engine != Engine::Mysql),
                move |plan, editor, window, cx| {
                    weak.update(cx, |view, cx| {
                        view.review_live_creation(
                            index,
                            plan,
                            explorer::CreationSource::Designer(editor),
                            window,
                            cx,
                        )
                    })
                    .map_err(|_| "The database workspace closed.")?
                },
            )
        });
        let focus = designer.read(cx).entry_focus(cx);
        profile.tool = Some(Tool::Review(Action::Create, designer));
        self.tab = Tab::Tool;
        self.focus_tool(Some(focus), window);
        cx.notify();
    }

    fn open_tool(
        &mut self,
        index: usize,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = self
            .query_source(index, self.focused_workspace_tab(index, window, cx))
            .map(|source| source.key);
        self.open_tool_for_query(index, action, key, window, cx);
    }

    fn open_tool_for_query(
        &mut self,
        index: usize,
        action: Action,
        key: Option<query::QueryKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tool_at(index, action, ToolSource::Query(key), window, cx);
    }

    fn open_tool_at(
        &mut self,
        index: usize,
        action: Action,
        source: ToolSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.is_row_change() {
            self.open_row_tool(index, action, window, cx);
            return;
        }
        let profile = &mut self.profiles[index];
        let engine = profile.draft.engine;
        if !action.allowed_for(&profile.draft) {
            return;
        }
        let (key, folder, database) = match source {
            ToolSource::Query(key) => (key, None, None),
            ToolSource::TableFolder(folder) => (None, folder, None),
            ToolSource::Database(database) => (None, None, Some(database)),
        };
        let destination = (action == Action::Create && demo::relational(engine))
            .then(|| profile.table_destination_path(folder));
        let different_destination = matches!(&profile.tool, Some(Tool::Review(Action::Create,review))
            if review.read(cx).destination() != destination.as_deref());
        if matches!(&profile.tool, Some(Tool::Review(current, review))
            if review.read(cx).definition_dirty(cx) && (*current != action || !review.read(cx).can_resume() || different_destination))
        {
            self.tab = Tab::Tool;
            window.show_toast(
                ToastMessage::error("Save or close the current table design first."),
                cx,
            );
            cx.notify();
            return;
        }
        if (action == Action::Relationships && profile.draft.live)
            || different_destination
            || !profile.tool.as_ref().is_some_and(|tool| {
                tool.action() == action
                    && match tool {
                        Tool::Review(_, review) => review.read(cx).can_resume(),
                        Tool::Seed(view) => view.read(cx).can_resume(),
                        _ => true,
                    }
            })
        {
            profile.review_revision.invalidate();
            profile.tool = Some(match action {
                Action::Convert => {
                    let converter = match &profile.converter {
                        Some(converter) => converter.clone(),
                        None => {
                            let source = key
                                .and_then(|key| profile.query_for(key))
                                .unwrap_or_else(|| profile.query_draft())
                                .editor
                                .read(cx)
                                .value()
                                .to_string();
                            let converter = cx.new(|cx| Converter::new(engine, source, window, cx));
                            profile.converter = Some(converter.clone());
                            converter
                        }
                    };
                    Tool::Convert(converter)
                }
                Action::Relationships => {
                    let status_target = StatusTarget::profile(index, engine, "Relationships");
                    let owner = cx.entity();
                    Tool::Relationships(cx.new(|cx| {
                        let mut view =
                            Relationships::new(&profile.draft, status_target, window, cx);
                        if profile.draft.live {
                            let database = database.unwrap_or_else(|| {
                                key.map_or_else(
                                    || profile.draft.value(Field::Database),
                                    |k| profile.query_database(k),
                                )
                                .to_owned()
                            });
                            view.set_live(profile.live_graph_in(&database), cx);
                            cx.observe(&owner, move |view, owner, cx| {
                                let source = owner
                                    .read(cx)
                                    .profiles
                                    .get(index)
                                    .ok_or("Connection closed.")
                                    .and_then(|p| p.live_graph_in(&database));
                                view.set_live(source, cx);
                            })
                            .detach();
                        }
                        view
                    }))
                }
                Action::Seed => {
                    let target = profile.object_target();
                    Tool::Seed(cx.new(|cx| SeedStudio::new(target, window, cx)))
                }
                _ => {
                    let target = profile.object_target();
                    let table = profile.table_ref(index);
                    let columns = (action == Action::AddField && demo::relational(engine))
                        .then(|| profile.rows_for_mut(table.id).column_snapshot());
                    let stamp = if demo::relational(engine)
                        && matches!(action, Action::Create | Action::AddField)
                    {
                        profile.definition_revision.capture()
                    } else {
                        profile.review_revision.capture()
                    };
                    let scope = if action == Action::Namespace {
                        "Server scope"
                    } else {
                        target.namespace
                    };
                    let status_target = StatusTarget::profile(index, engine, scope);
                    let workspace = cx.weak_entity();
                    Tool::Review(
                        action,
                        cx.new(|cx| {
                            let review = Review::new(
                                action,
                                target,
                                status_target,
                                stamp,
                                columns,
                                window,
                                cx,
                            );
                            if demo::relational(engine)
                                && matches!(action, Action::Create | Action::AddField)
                            {
                                review.with_apply(destination, move |plan, window, cx| {
                                    workspace
                                        .update(cx, |view, cx| {
                                            view.apply_table_definition(
                                                table, plan, folder, window, cx,
                                            )
                                        })
                                        .unwrap_or(Err("The workspace is no longer available."))
                                })
                            } else {
                                review
                            }
                        }),
                    )
                }
            });
        }
        self.show_workspace(window);
        self.activate_profile(index, window, cx);
        self.tab = Tab::Tool;
        let focus = match &self.profiles[index].tool {
            Some(Tool::Review(_, review)) => Some(review.read(cx).entry_focus(cx)),
            Some(Tool::Relationships(view)) => view.read(cx).entry_focus(cx),
            Some(Tool::Convert(view)) => Some(view.read(cx).entry_focus(cx)),
            Some(Tool::Seed(view)) => Some(view.read(cx).entry_focus(cx)),
            _ => None,
        };
        self.focus_tool(focus, window);
        cx.notify();
    }

    fn open_row_tool(
        &mut self,
        index: usize,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let table = self.profiles[index].table_ref(index);
        self.open_row_tool_for(table, action, window, cx);
    }

    fn open_row_tool_for(
        &mut self,
        table: TableRef,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = table.profile;
        if !self.profiles[index].has_table(table)
            || !action.allowed_for(&self.profiles[index].draft)
        {
            return;
        }
        if demo::relational(table.engine) && action != Action::ReviewRows {
            self.open_direct_row_action(table, action, window, cx);
            return;
        }
        self.show_workspace(window);
        self.activate_profile(index, window, cx);
        let profile = &mut self.profiles[index];
        profile.review_revision.invalidate();
        let context = RowContext {
            table,
            target: profile.target_for(table.id),
            stamp: profile.review_revision.capture(),
            workbench: cx.entity().downgrade(),
        };
        let rows = profile.rows_for_mut(table.id);
        let tool = cx.new(|cx| RowTool::new(context, action, rows, window, cx));
        let focus = tool.read(cx).entry_focus(cx);
        profile.tool = Some(Tool::Rows(action, tool));
        self.tab = Tab::Tool;
        self.focus_tool(focus, window);
        cx.notify();
    }

    fn focus_tool(&self, entry_focus: Option<FocusHandle>, window: &mut Window) {
        let focus = entry_focus
            .filter(|_| window.last_input_was_keyboard())
            .unwrap_or_else(|| self.tool_content_focus.clone());
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
    }

    fn refresh_rows(&mut self, index: usize, cx: &mut Context<Self>) {
        self.refresh_rows_for(index, None, cx);
    }

    fn refresh_rows_for(&mut self, index: usize, only: Option<TableId>, cx: &mut Context<Self>) {
        let profile = &mut self.profiles[index];
        let table = profile.selected_table;
        profile.refresh_details(only.unwrap_or(table), cx);
        if only.is_none_or(|id| id == table)
            && let (Some(results), Some(rows)) = (&profile.object_results, profile.rows_for(table))
        {
            results.update(cx, |results, cx| results.set_workspace_rows(rows, cx));
        }
        cx.notify();
    }

    fn refresh_inline_grids(&mut self, index: usize, cx: &mut Context<Self>) {
        let profile = &mut self.profiles[index];
        profile.review_revision.invalidate();
        profile.invalidate_query_results();
        profile.refresh_details(profile.selected_table, cx);
        if let (Some(results), Some(rows)) = (&profile.object_results, profile.rows()) {
            results.update(cx, |results, cx| results.refresh_inline_rows(rows, cx));
        }
        cx.notify();
    }

    fn tool_menu(
        mut menu: PopupMenu,
        index: usize,
        profile: &ProfileDraft,
        actions: &[Action],
        view: &WeakEntity<Self>,
    ) -> PopupMenu {
        for &action in actions {
            if action.allowed_for(profile) {
                let view = view.clone();
                menu = menu.item(
                    menu_command(action_icon(action), action.label(profile.engine)).on_click(
                        move |_, window, cx| {
                            let _ = view.update(cx, |workbench, cx| {
                                workbench.open_tool(index, action, window, cx);
                            });
                        },
                    ),
                );
            }
        }
        menu
    }

    fn sidebar(&self, narrow: bool, width: Pixels, cx: &Context<Self>) -> impl IntoElement {
        pane()
            .id("database-explorer")
            .key_context("DataStudioExplorer")
            .on_action(cx.listener(|view, _: &HideExplorer, window, cx| {
                view.set_explorer_visible(false, window, cx);
            }))
            .on_action(cx.listener(|view, _: &FocusWorkspace, window, cx| {
                if narrow_shell(view.available_width(window)) {
                    view.set_explorer_visible(false, window, cx);
                } else {
                    view.focus_workspace(window, cx);
                }
            }))
            .size_full()
            .flex_shrink_0()
            .bg(cx.theme().sidebar)
            .child(
                toolbar(cx)
                    .flex_nowrap()
                    .gap_1()
                    .border_b_1()
                    .min_h(EXPLORER_HEADER_HEIGHT)
                    .px_3()
                    .py_0()
                    .bg(cx.theme().sidebar)
                    .justify_between()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(
                                if self.sidebar_view == SidebarView::Explorer && width < px(222.) {
                                    "Explorer"
                                } else {
                                    self.sidebar_view.label()
                                },
                            ),
                    )
                    .child(div().flex_1())
                    .children((!narrow).then(|| {
                        let focus = self.shell_focus.clone();
                        icon_button("explorer-layout", IconName::Ellipsis, "Explorer layout")
                            .size(px(26.))
                            .dropdown_menu(move |menu, _, _| {
                                menu.accessibility_label("Explorer layout")
                                    .action_context(focus.clone())
                                    .min_w(px(230.))
                                    .item(workspace_command(
                                        IconName::RotateCw,
                                        "Reset width",
                                        Box::new(ResetExplorerWidth),
                                    ))
                            })
                    }))
                    .child(
                        icon_button("hide-explorer", IconName::Minus, "Hide Explorer")
                            .size(px(28.))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.set_explorer_visible(false, window, cx);
                            })),
                    ),
            )
            .when(self.profiles.is_empty(), |sidebar| {
                sidebar.child(
                    div()
                        .px_3()
                        .py_2()
                        .text_size(px(12.))
                        .text_color(cx.theme().muted_foreground)
                        .child(Label::new("No connections yet")),
                )
            })
            .when(!self.profiles.is_empty(), |sidebar| {
                sidebar
                    .when(self.sidebar_view == SidebarView::Explorer, |sidebar| {
                        sidebar.child(self.explorer_toolbar(cx))
                    })
                    .child(self.explorer_list(width, cx))
            })
    }

    fn empty(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        pane()
            .size_full()
            .p_4()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(416.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        Label::new("Open a workspace")
                            .text_size(px(21.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .mb_2(),
                    )
                    .children(WELCOME_CHOICES.into_iter().map(
                        |(entry, id, icon, title, description)| {
                            super::chrome::flat_button(id, title, true, theme)
                                .aria_description(description)
                                .w_full()
                                .min_h(px(58.))
                                .p_3()
                                .border_1()
                                .border_color(theme.input)
                                .bg(theme.sidebar)
                                .hover(|style| style.bg(theme.button_hover))
                                .active(|style| style.bg(theme.button_active))
                                .when(entry == ConnectionEntry::Server, |button| {
                                    button.track_focus(
                                        &self
                                            .workspace_start_focus
                                            .clone()
                                            .tab_index(0)
                                            .tab_stop(true),
                                    )
                                })
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.show_profile_editor(None, entry, window, cx);
                                }))
                                .gap_3()
                                .child(Icon::from(icon).size(px(18.)).text_color(theme.primary))
                                .child(
                                    pane()
                                        .flex_1()
                                        .min_w_0()
                                        .items_start()
                                        .gap_1()
                                        .line_height(rems(1.25))
                                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(theme.muted_foreground)
                                                .child(description),
                                        ),
                                )
                                .child(
                                    Icon::from(IconName::ChevronRight)
                                        .size(px(14.))
                                        .text_color(theme.muted_foreground),
                                )
                        },
                    )),
            )
    }

    fn workspace_tab(
        &self,
        index: usize,
        tab: Tab,
        in_split: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let profile = &self.profiles[index];
        let engine = profile.draft.engine;
        let icon = match tab {
            Tab::Object => object_icon(engine),
            Tab::Query | Tab::HistoryQuery | Tab::QueryFile(_) => IconName::FileText,
            Tab::Tool => profile
                .tool
                .as_ref()
                .map_or(IconName::Settings, |tool| action_icon(tool.action())),
            Tab::Overview => unreachable!("Overview is not a tab"),
        };
        let selected = in_split || self.tab == tab;
        let split_has_focus = self.split_focus.contains_focused(window, cx);
        let painted_active = selected && in_split == split_has_focus;
        let settings = self.tab_settings;
        let label: SharedString = profile.tab_title(tab).into();
        let file_status = self
            .query_source(index, tab)
            .map(|source| profile.query_file_status(source.key, cx))
            .unwrap_or_default();
        let connection = tab
            .is_query()
            .then(|| self.profiles[index].draft.value(Field::Name));
        let accessible_name = file_status.label(match connection {
            Some(name) => format!("{label}, connection {name}"),
            None => label.to_string(),
        });
        let label = if settings.shorten_titles {
            tab_menu::short_title(&label)
        } else {
            label
        };
        let pinned = self.profiles[index].pinned_tabs.contains(&tab);
        let focus = if in_split {
            &self.split_title_focus
        } else {
            self.workspace_tab_focus(index, tab)
        };
        let keyboard_focused = window.last_input_was_keyboard() && focus.is_focused(window);
        let theme = cx.theme();
        let color = if painted_active {
            theme.tab_active_foreground
        } else {
            theme.tab_foreground
        };
        let primary = surface_button(Button::new(("workspace-tab", tab.ui_key())), cx)
            .compact()
            .h(px(TAB_HEIGHT - 2.))
            .px_2()
            .min_w_0()
            .text_size(px(UI_TEXT))
            .focus_ring(false)
            .track_focus(focus)
            .toggled(painted_active)
            .accessibility_label(accessible_name)
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap_1p5()
                    .text_color(color)
                    .children(
                        settings
                            .show_icons
                            .then(|| Icon::from(icon).size(px(14.)).text_color(color)),
                    )
                    .children(
                        pinned.then(|| Icon::from(IconName::Pin).size(px(12.)).text_color(color)),
                    )
                    .child(file_status.style_filename(
                        div().min_w_0().max_w(px(160.)).truncate().child(label),
                        cx,
                    ))
                    .children(file_status.problem_badge(cx))
                    .children(connection.filter(|_| !settings.shorten_titles).map(|name| {
                        div()
                            .flex()
                            .min_w_0()
                            .max_w(px(120.))
                            .text_color(theme.muted_foreground)
                            .child("[")
                            .child(div().min_w_0().truncate().child(name.to_owned()))
                            .child("]")
                    })),
            )
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                if in_split {
                    view.split_title_focus.focus(window, cx);
                } else {
                    view.tab = tab;
                    view.workspace_tab_focus(index, tab).focus(window, cx);
                }
                view.mark_workspace_item(index, tab);
                cx.notify();
                if event.click_count() == 2 {
                    window.dispatch_action(Box::new(ShowContextMenu), cx);
                }
            }));

        let close_label = if in_split {
            Some("Join split panes")
        } else if settings.show_close
            || (tab == Tab::Tool
                && matches!(&profile.tool, Some(Tool::Review(_, review)) if review.read(cx).is_definition()))
        {
            Some(match tab {
                Tab::Object => "Close object data",
                Tab::Query | Tab::HistoryQuery | Tab::QueryFile(_) => "Close query tab",
                Tab::Tool => "Close workflow tab",
                Tab::Overview => unreachable!("Overview is not a tab"),
            })
        } else {
            None
        };
        let menu_view = cx.entity().downgrade();
        let menu_focus = focus.clone();
        div()
            .id(("workspace-tab-container", tab.ui_key()))
            .flex()
            .items_center()
            .when(in_split, |tab| tab.min_w_0().max_w_full())
            .when(!in_split, |tab| tab.flex_shrink_0())
            .h(px(TAB_HEIGHT))
            .rounded(px(6.))
            .border_1()
            .border_color(if keyboard_focused {
                theme.ring
            } else if painted_active {
                theme.tab_active_foreground.opacity(0.22)
            } else {
                theme.transparent
            })
            .when(selected, |tab| {
                tab.bg(if painted_active {
                    theme.tab_active
                } else {
                    theme.secondary
                })
            })
            .when(!selected, |tab| tab.hover(|tab| tab.bg(theme.button_hover)))
            .child(primary)
            .children(close_label.map(|label| {
                icon_button(
                    ("close-workspace-tab", tab.ui_key()),
                    IconName::Close,
                    label,
                )
                .size(px(24.))
                .flex_shrink_0()
                .text_color(theme.muted_foreground)
                .mr_1()
                .on_click(cx.listener(move |view, _, window, cx| {
                    if in_split {
                        view.profiles[index].split = None;
                        view.tab = tab;
                        view.focus_workspace(window, cx);
                        cx.notify();
                    } else {
                        view.close_data_tab(index, tab, window, cx);
                    }
                }))
            }))
            .context_menu(move |menu, window, cx| {
                Self::tab_menu(
                    menu.action_context(menu_focus.clone()),
                    index,
                    tab,
                    &menu_view,
                    window,
                    cx,
                )
            })
    }

    fn close_data_tab(
        &mut self,
        index: usize,
        tab: Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_tab_set(index, &[tab], window, cx);
    }

    fn close_tab_set_now(
        &mut self,
        index: usize,
        tabs: &[Tab],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[index];
        let mut closes_window = false;
        for &tab in tabs {
            if !profile.tab_is_open(tab) {
                continue;
            }
            if let Some(handle) = profile.detached_tabs.remove(&tab) {
                if handle.window_id() == window.window_handle().window_id() {
                    closes_window = true;
                } else {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
            }
            if profile.split.is_some_and(|split| split.tab == tab) {
                profile.split = None;
            }
            if !matches!(tab, Tab::Tool | Tab::HistoryQuery)
                && !(tab == Tab::Object && profile.draft.live)
            {
                profile.closed_tabs.retain(|closed| *closed != tab);
                profile.closed_tabs.push(tab);
            }
            match tab {
                Tab::Object => {
                    if matches!(profile.tool, Some(Tool::Rows(..))) {
                        profile.invalidate_review(cx);
                    }
                    profile.object_open = false;
                    profile.object_results = None;
                    profile.close_live_object();
                }
                Tab::Query => {
                    profile.query_open = false;
                    profile.query_draft_mut().close_tab();
                }
                Tab::HistoryQuery => {
                    profile.history_queries[profile.draft.engine as usize] = None;
                    profile.pinned_tabs.remove(&tab);
                    profile.bookmarks.remove(&tab);
                }
                Tab::QueryFile(id) => {
                    if let Some(entry) = profile.query_files.entries.get_mut(&id) {
                        entry.open = false;
                        entry.draft = None;
                    }
                }
                Tab::Tool => {
                    profile.review_revision.invalidate();
                    profile.tool = None;
                }
                Tab::Overview => continue,
            }
        }
        if !profile.tab_is_in_main(self.tab) {
            self.tab = profile.first_open_tab();
        }
        if closes_window {
            window.remove_window();
        } else {
            self.focus_workspace(window, cx);
        }
        cx.notify();
    }

    fn tab_strip(id: &'static str, cx: &App) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .min_w_0()
            .flex_shrink_0()
            .h(px(TAB_HEIGHT + 7.))
            .items_center()
            .gap_1()
            .px_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().tab_bar)
    }

    fn main_tab_strip(&self, index: usize, window: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let profile = &self.profiles[index];
        Self::tab_strip("main-tab-strip", cx).child(
            div()
                .id("workspace-tabs")
                .flex()
                .gap_1()
                .min_w_0()
                .flex_1()
                .items_center()
                .overflow_x_scroll()
                .track_scroll(&self.tab_scroll)
                .children(
                    profile
                        .ordered_main_tabs(self.tab_settings.pinned_first)
                        .into_iter()
                        .map(|tab| self.workspace_tab(index, tab, false, window, cx)),
                ),
        )
    }

    fn tab_body(&self, index: usize, tab: Tab, in_split: bool, cx: &Context<Self>) -> Div {
        let profile = &self.profiles[index];
        match tab {
            Tab::Object => self.object(index, profile, cx),
            Tab::Query | Tab::HistoryQuery | Tab::QueryFile(_) => self
                .query_source(index, tab)
                .map_or_else(pane, |source| self.query(source, profile, in_split, cx)),
            Tab::Tool => self.tool(index, profile, cx),
            Tab::Overview => self.profile_overview(index, cx),
        }
    }

    fn profile_overview(&self, index: usize, cx: &Context<Self>) -> Div {
        if self.profiles[index].draft.live {
            return self.live_catalog_overview(index, cx);
        }
        pane()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .child(Label::new("No tabs open").text_color(cx.theme().muted_foreground))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        command("reopen-object", IconName::Table, "Open data")
                            .outline()
                            .track_focus(&self.workspace_start_focus)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.reveal_tab(index, Tab::Object, window, cx);
                            })),
                    )
                    .child(
                        command("reopen-query", IconName::FileText, "Open query")
                            .outline()
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.reveal_tab(index, Tab::Query, window, cx);
                            })),
                    ),
            )
    }

    fn object(&self, index: usize, profile: &WorkspaceProfile, cx: &Context<Self>) -> Div {
        if profile.draft.live {
            return self
                .live_object(index, cx)
                .unwrap_or_else(|| self.live_catalog_overview(index, cx));
        }
        if !profile.draft.catalog_scope.includes_default() {
            return div().p_4().flex().flex_col().gap_2().child(
                Notice::new(
                    Status::Denied,
                    StatusTarget::profile(index, profile.draft.engine, "Data"),
                )
                .detail("Select the default item in Connection settings → Catalog.")
                .render(
                    "object-outside-scope",
                    Some(&profile.object_status_focus),
                    cx,
                ),
            );
        }

        let engine = profile.draft.engine;
        let structure = demo::relational(engine) && profile.show_structure;
        let tools = self.record_toolbar(index, profile, cx);
        let body = pane().flex_1();
        if structure {
            return body
                .child(tools.standalone(cx))
                .child(self.structure_view(index, profile, cx));
        }
        let Some(grid) = profile.object_results.clone() else {
            return body.child(tools.standalone(cx));
        };
        let empty = grid.read(cx).is_empty();
        body.child(tools.with_grid(grid))
            .when(empty, |body| {
                body.child(
                    Notice::new(Status::Empty, StatusTarget::profile(index, engine, "Data"))
                        .detail("This table has no rows yet.")
                        .render("object-empty", None, cx),
                )
            })
            .children(self.staged_toolbar(index, profile, cx))
    }

    fn record_toolbar(
        &self,
        index: usize,
        profile: &WorkspaceProfile,
        cx: &Context<Self>,
    ) -> results::TableTools {
        let engine = profile.draft.engine;
        let table = profile.table_ref(index);
        let rows = profile.rows_for(table.id);
        let structure = profile.show_structure;
        let can_edit_columns = Action::AddField.allowed_for(&profile.draft)
            && rows.is_some_and(|rows| rows.can_stage() && rows.count() == 0);
        let can_write = Action::Add.allowed_for(&profile.draft) && rows.is_none_or(Rows::can_stage);
        let saved_drafts = demo::relational(engine)
            && rows.is_some_and(|rows| rows.count() > 0 && !rows.is_uncertain());
        let can_restore = can_write && rows.is_some_and(Rows::has_starting_point);
        let relational = demo::relational(engine);
        let leading = results::tool_group()
            .when(relational, |bar| {
                let target = profile.target_for(table.id);
                bar.child(table_modes(
                    structure,
                    cx,
                    |p, mode| p.show_structure = mode,
                    index,
                ))
                .child(results::actions::divider(cx))
                .child(
                    hover_hint(
                        Button::new("table-ddl").small().ghost().label("DDL"),
                        "Show table definition",
                        None,
                    )
                    .disabled(rows.is_none())
                    .on_click(cx.listener(move |view, _, w, c| {
                        let profile = &view.profiles[index];
                        if let Some(rows) = profile.rows_for(table.id) {
                            results::actions::text_panel(
                                "Table definition".into(),
                                view.preferences
                                    .sql_preview(target.ddl(rows.column_snapshot().fields), c),
                                w,
                                c,
                            );
                        }
                    })),
                )
            })
            .when(
                !structure && can_write && (!demo::relational(engine) || rows.is_none()),
                |bar| {
                    bar.child(
                        command("add-data-row", IconName::Plus, Action::Add.label(engine))
                            .outline()
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.open_row_tool_for(table, Action::Add, window, cx);
                            })),
                    )
                },
            )
            .when(structure && demo::relational(engine), |bar| {
                bar.child(
                    command(
                        "edit-structure-columns",
                        IconName::Columns2,
                        Action::AddField.label(engine),
                    )
                    .outline()
                    .disabled(!can_edit_columns)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_tool(index, Action::AddField, window, cx);
                    })),
                )
            })
            .when(can_restore || saved_drafts, |bar| {
                bar.child(
                    hover_hint(
                        icon_button("table-history-actions", IconName::Clock, "Table history"),
                        "Table history",
                        None,
                    )
                    .size(px(22.))
                    .dropdown_menu({
                        let weak = cx.weak_entity();
                        move |mut menu, _, _| {
                            menu = menu.accessibility_label("Table history");
                            if can_restore {
                                let weak = weak.clone();
                                menu = menu.item(
                                    menu_command(IconName::Undo2, "Restore starting point…")
                                        .on_click(move |_, window, cx| {
                                            let _ = weak.update(cx, |view, cx| {
                                                view.confirm_restore_start(table, window, cx)
                                            });
                                        }),
                                );
                            }
                            if saved_drafts && can_write {
                                let weak = weak.clone();
                                menu = menu.item(
                                    menu_command(IconName::ShieldCheck, "Saved row changes…")
                                        .on_click(move |_, window, cx| {
                                            let _ = weak.update(cx, |view, cx| {
                                                view.open_row_tool_for(
                                                    table,
                                                    Action::ReviewRows,
                                                    window,
                                                    cx,
                                                )
                                            });
                                        }),
                                );
                            }
                            if saved_drafts {
                                let weak = weak.clone();
                                menu = menu.item(
                                    menu_command(IconName::Trash, "Remove saved drafts…").on_click(
                                        move |_, window, cx| {
                                            let _ = weak.update(cx, |view, cx| {
                                                view.confirm_remove_saved_drafts(table, window, cx)
                                            });
                                        },
                                    ),
                                );
                            }
                            menu
                        }
                    }),
                )
            });
        let sql = relational.then(|| {
            let target = profile.target_for(table.id);
            select_button(engine, target.namespace, target.object(), self.preferences)
        });
        results::TableTools { leading, sql }
    }

    fn staged_toolbar(
        &self,
        index: usize,
        profile: &WorkspaceProfile,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let read_only = profile.draft.is_read_only();
        let table = profile.table_ref(index);
        let rows = profile.rows_for(table.id)?;
        let staged = rows.count();
        let uncertain = rows.is_uncertain();
        let can_reconcile = uncertain && rows.can_reconcile(&profile.target_for(table.id));
        let target = StatusTarget::profile(index, profile.draft.engine, "Data");
        if uncertain || rows.is_reconciled() {
            let detail = if can_reconcile {
                "Reload sample rows to check the current data."
            } else if uncertain {
                "Restore this profile’s original target to reload its rows."
            } else {
                "Sample rows reloaded. The original outcome is still unconfirmed."
            };
            return Some(
                pane().child(
                    Notice::new(Status::Unknown, target)
                        .detail(detail)
                        .render(
                            "unknown-row-outcome",
                            Some(&profile.object_status_focus),
                            cx,
                        )
                        .children(can_reconcile.then(|| self.reload_rows_button(table, cx))),
                ),
            );
        }
        let notice = if rows.is_stale() {
            Some(
                Notice::new(Status::Stale, target).detail(if demo::relational(table.engine) {
                    "Use Table history to remove stale saved drafts."
                } else {
                    "Discard the staged changes and start from the current rows."
                }),
            )
        } else if read_only {
            Some(
                Notice::new(Status::Denied, target)
                    .detail("This profile is read-only. Row changes are disabled."),
            )
        } else {
            None
        };
        if demo::relational(table.engine) {
            return notice.map(|notice| {
                pane().child(notice.render(
                    "object-edit-status",
                    Some(&profile.object_status_focus),
                    cx,
                ))
            });
        }
        if notice.is_none() && staged == 0 {
            return None;
        }
        Some(
            pane()
                .children(notice.map(|notice| {
                    notice.render("object-edit-status", Some(&profile.object_status_focus), cx)
                }))
                .children((staged > 0).then(|| {
                    toolbar(cx)
                        .border_t_1()
                        .py_1()
                        .text_size(px(12.))
                        .child(Label::new(if staged == 1 {
                            "1 pending change".into()
                        } else {
                            format!("{staged} pending changes")
                        }))
                        .child(div().flex_1())
                        .child({
                            Button::new("discard-row-changes")
                                .small()
                                .ghost()
                                .label("Discard changes")
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    let profile = &mut view.profiles[index];
                                    if !profile.has_table(table) {
                                        return;
                                    }
                                    profile.rows_for_mut(table.id).discard();
                                    if matches!(profile.tool, Some(Tool::Rows(..))) {
                                        profile.invalidate_review(cx);
                                    }
                                    view.refresh_rows(index, cx);
                                    view.persist_session(window, cx);
                                }))
                        })
                        .children((rows.can_stage() && !read_only).then(|| {
                            command(
                                "review-row-changes",
                                IconName::ShieldCheck,
                                "Review changes",
                            )
                            .primary()
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    view.open_row_tool_for(table, Action::ReviewRows, window, cx);
                                },
                            ))
                        }))
                })),
        )
    }

    fn reload_rows_button(&self, table: TableRef, cx: &Context<Self>) -> Button {
        command("reconcile-rows", IconName::RefreshCw, "Reload sample rows")
            .outline()
            .on_click(cx.listener(move |view, _, window, cx| {
                let index = table.profile;
                let profile = &mut view.profiles[index];
                if !profile.has_table(table) {
                    return;
                }
                let target = profile.target_for(table.id);
                profile.rows_for_mut(table.id).reconcile(&target);
                if matches!(profile.tool, Some(Tool::Rows(..))) {
                    profile.invalidate_review(cx);
                }
                profile.object_status_focus.focus(window, cx);
                view.refresh_rows(index, cx);
                view.persist_session(window, cx);
            }))
    }

    fn close_tool(&mut self, index: usize, cx: &mut Context<Self>) {
        let profile = &mut self.profiles[index];
        profile.review_revision.invalidate();
        profile.tool = None;
        profile.object_open = true;
        self.tab = Tab::Object;
        cx.notify();
    }

    fn tool(&self, index: usize, profile: &WorkspaceProfile, cx: &Context<Self>) -> Div {
        let Some(tool) = &profile.tool else {
            return div();
        };
        if matches!(tool, Tool::Relationships(_)) {
            return pane().size_full().child(
                div()
                    .id("relationship-content")
                    .track_focus(&self.tool_content_focus)
                    .tab_stop(false)
                    .size_full()
                    .child(tool.render()),
            );
        }
        let is_definition =
            matches!(tool, Tool::Review(_, review) if review.read(cx).is_definition());
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .when(!is_definition, |pane| {
                pane.child(
                    toolbar(cx)
                        .border_b_1()
                        .justify_between()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tool.label(profile.draft.engine)),
                        )
                        .child(
                            Button::new("close-workflow")
                                .small()
                                .ghost()
                                .label(match tool {
                                    Tool::Review(_, review) if review.read(cx).can_resume() => {
                                        "Cancel"
                                    }
                                    Tool::Seed(view) if view.read(cx).can_resume() => "Cancel",
                                    _ => "Close",
                                })
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.close_data_tab(index, Tab::Tool, window, cx)
                                })),
                        ),
                )
            })
            .child(
                div()
                    .id("workflow-content")
                    .track_focus(&self.tool_content_focus)
                    .tab_stop(false)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_4()
                    .py_3()
                    .child(
                        div()
                            .w_full()
                            .when(!is_definition, |content| content.max_w(px(780.)))
                            .child(tool.render()),
                    ),
            )
    }
}

impl Workbench {
    fn ensure_tab_data(&mut self, index: usize, tab: Tab, cx: &mut Context<Self>) {
        if tab == Tab::Object && !self.profiles[index].draft.live {
            let profile = &mut self.profiles[index];
            if profile.draft.catalog_scope.includes_default() && profile.object_results.is_none() {
                let workbench = cx.entity().downgrade();
                let source = demo::query::Results::object(profile.draft.engine);
                let table = profile.table_ref(index);
                let rows = profile.rows_for_mut(table.id);
                profile.object_results = Some(cx.new(|cx| {
                    let mut view = ResultsView::new(
                        source,
                        Owner::Object(table),
                        workbench,
                        self.preferences.grid,
                        cx,
                    );
                    view.set_workspace_rows(rows, cx);
                    view
                }));
            }
        }
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(docs) = self.documentation.clone() {
            return docs.into_any_element();
        }
        let viewport = window.viewport_size();
        if self
            .chat
            .as_ref()
            .is_some_and(|state| !state.read(cx).current(self))
        {
            self.chat = None;
            self.chat_expanded = false;
        }
        let chat_only = self.chat_only(window);
        let viewport = size(self.available_width(window), viewport.height);
        let narrow = narrow_shell(viewport.width);
        let explorer_covers_workspace = narrow && self.explorer_open;
        let divider = Divider::new(ResizePane::Explorer);
        if let Some(index) = self.active {
            let profile = &self.profiles[index];
            let main = if profile.tab_is_in_main(self.tab) {
                self.tab
            } else {
                profile.first_open_tab()
            };
            let split = profile.split;
            self.ensure_tab_data(index, main, cx);
            if let Some(split) = split.filter(|split| self.profiles[index].tab_is_open(split.tab)) {
                self.ensure_tab_data(index, split.tab, cx);
            }
        }
        let output_dock = self.preferences.output_dock.for_width(viewport.width);
        let output = if chat_only {
            None
        } else {
            self.main_database_output(viewport, cx)
        };
        let workbench_width = if let Some((profile, _)) = &output
            && output_dock != OutputDock::Bottom
        {
            viewport.width - self.output_size(*profile).width(viewport.width) - INSET * 2.
        } else {
            viewport.width
        };
        pane()
            .id("datastudio-workbench")
            .track_focus(&self.shell_focus)
            .tab_stop(false)
            .key_context("DataStudioWorkbench")
            .on_action(cx.listener(|view, _: &OpenDocumentation, w, cx| {
                view.open_documentation(None, w, cx)
            }))
            .on_action(
                cx.listener(|view, _: &query::ToggleDatabaseOutput, window, cx| {
                    view.toggle_main_output(window, cx);
                }),
            )
            .on_action(cx.listener(|view, _: &query::SaveQuery, window, cx| {
                if let Some((index, tab)) = view.active_workspace_tab(window, cx)
                    && let Some(source) = view.query_source(index, tab)
                {
                    view.save_query(source, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &query::ReloadQueryFile, window, cx| {
                if let Some((index, tab)) = view.active_workspace_tab(window, cx)
                    && let Some(source) = view.query_source(index, tab)
                {
                    view.reload_query_file(source, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &NewConnection, window, cx| {
                view.open_profile_editor(None, window, cx);
            }))
            .on_action(cx.listener(|view, _: &QuickOpen, window, cx| {
                view.show_quick_open(window, cx);
            }))
            .on_action(cx.listener(|view, _: &query::OpenQueryFile, window, cx| {
                view.open_query_file_for_active_profile(window, cx);
            }))
            .on_action(cx.listener(|view, _: &query::ImportSqlFile, window, cx| {
                view.import_sql_file(window, cx);
            }))
            .on_action(cx.listener(|view, _: &ToggleExplorer, window, cx| {
                view.toggle_sidebar(SidebarView::Explorer, window, cx);
            }))
            .on_action(cx.listener(|view, _: &ResetExplorerWidth, _, cx| {
                view.reset_pane_size(ResizePane::Explorer, cx);
            }))
            .on_action(cx.listener(|view, _: &ToggleQueryFiles, window, cx| {
                view.toggle_sidebar(SidebarView::Files, window, cx);
            }))
            .on_action(
                cx.listener(|view, _: &OpenAssistant, window, cx| view.open_assistant(window, cx)),
            )
            .on_action(cx.listener(|_, _: &OpenPlugins, w, cx| {
                workspace_controls::settings::open_plugins(cx.entity(), w, cx);
            }))
            .on_action(cx.listener(|view, _: &OpenWorkspaceSettings, window, cx| {
                view.open_workspace_settings(window, cx);
            }))
            .on_action(cx.listener(|view, _: &CloseDataTab, window, cx| {
                if let Some(index) = view.active
                    && !view.chat_only(window)
                    && !(view.explorer_open && narrow_shell(view.available_width(window)))
                {
                    let tab = view.focused_workspace_tab(index, window, cx);
                    view.close_data_tab(index, tab, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &NextWorkspaceTab, window, cx| {
                view.cycle_workspace_tab(true, window, cx);
            }))
            .on_action(cx.listener(|view, _: &PreviousWorkspaceTab, window, cx| {
                view.cycle_workspace_tab(false, window, cx);
            }))
            .on_action(cx.listener(|view, _: &CloseOtherTabs, window, cx| {
                if let Some((index, tab)) = view.active_workspace_tab(window, cx) {
                    view.close_matching_tabs(
                        index,
                        tab,
                        tab_menu::TabSelection::Others,
                        window,
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|view, _: &tab_menu::CloseAllTabs, window, cx| {
                if let Some((index, tab)) = view.active_workspace_tab(window, cx) {
                    view.close_matching_tabs(index, tab, tab_menu::TabSelection::All, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &tab_menu::SplitRight, window, cx| {
                view.split_focused_tab(tab_surfaces::SplitAxis::Right, false, window, cx);
            }))
            .on_action(
                cx.listener(|view, _: &tab_menu::SplitMoveRight, window, cx| {
                    view.split_focused_tab(tab_surfaces::SplitAxis::Right, true, window, cx);
                }),
            )
            .on_action(cx.listener(|view, _: &tab_menu::SplitDown, window, cx| {
                view.split_focused_tab(tab_surfaces::SplitAxis::Down, false, window, cx);
            }))
            .on_action(
                cx.listener(|view, _: &tab_menu::SplitMoveDown, window, cx| {
                    view.split_focused_tab(tab_surfaces::SplitAxis::Down, true, window, cx);
                }),
            )
            .on_action(cx.listener(|view, _: &tab_menu::DetachTab, window, cx| {
                if let Some((index, tab)) = view.active_workspace_tab(window, cx) {
                    view.detach_tab(index, tab, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &tab_menu::ShowTabPath, window, cx| {
                if let Some((index, tab)) = view.active_workspace_tab(window, cx) {
                    view.show_tab_path(index, tab, window, cx);
                }
            }))
            .on_action(
                cx.listener(|view, _: &tab_menu::ToggleTabBookmark, window, cx| {
                    if let Some((index, tab)) = view.active_workspace_tab(window, cx) {
                        view.toggle_bookmark(index, tab, cx);
                    }
                }),
            )
            .on_action(cx.listener(|view, _: &ReopenClosedTab, window, cx| {
                if let Some(index) = view.active {
                    view.reopen_closed_tab(index, window, cx);
                }
            }))
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(cx.theme().font_family.clone())
            .text_size(px(UI_TEXT))
            .child(self.title_controls(window, cx))
            .child(with_output(
                divider.track(
                    div()
                        .id("workbench-panes")
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .p(INSET)
                        .when(output.is_some(), |panes| match output_dock {
                            OutputDock::Bottom => panes.pb_0(),
                            OutputDock::Left => panes.pl_0(),
                            OutputDock::Right => panes.pr_0(),
                        })
                        .bg(cx.theme().muted)
                        .children((!chat_only && self.explorer_open).then(|| {
                            let width = if explorer_covers_workspace {
                                viewport.width - INSET * 2.
                            } else {
                                explorer_width(self.explorer_width, workbench_width)
                            };
                            panel(cx.theme().sidebar, self.sidebar(narrow, width, cx), cx)
                                .id("explorer-panel")
                                .flex_shrink_0()
                                .w(width)
                        }))
                        .children(
                            (!chat_only && self.explorer_open && !narrow)
                                .then(|| divider.gutter(cx)),
                        )
                        .children((!chat_only && !explorer_covers_workspace).then(|| {
                            let contents = if let Some(index) = self.active {
                                pane().size_full().child(self.workspace_surfaces(
                                    index,
                                    workbench_width,
                                    window,
                                    cx,
                                ))
                            } else {
                                self.empty(cx)
                            };
                            panel(cx.theme().background, contents, cx)
                                .id("workspace-content")
                                .track_focus(&self.workspace_surface_focus)
                                .tab_stop(false)
                                .flex_1()
                        }))
                        .children(self.chat.clone().map(|chat| {
                            div()
                                .flex()
                                .flex_col()
                                .min_h_0()
                                .overflow_hidden()
                                .rounded(px(8.))
                                .bg(cx.theme().background)
                                .when_else(
                                    chat_only,
                                    |d| d.flex_1(),
                                    |d| d.ml(INSET).flex_shrink_0().w(panes::CHAT_WIDTH),
                                )
                                .child(chat)
                        })),
                    cx,
                ),
                output,
                output_dock,
                cx,
            ))
            .child(self.workspace_footer(
                self.active,
                self.active.map_or(Tab::Overview, |index| {
                    self.focused_workspace_tab(index, window, cx)
                }),
                None,
                cx,
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Engine, Field, narrow_shell};
    use gpui_kit::px;

    #[test]
    fn narrow_mode_can_show_one_pane_without_squeezing_the_other() {
        assert!(narrow_shell(px(500.)));
        assert!(!narrow_shell(px(720.)));
    }

    #[test]
    fn welcome_routes_start_with_the_right_mode_and_no_live_sample_path() {
        let [server, sqlite, sample] = super::WELCOME_CHOICES.map(|(entry, _, _, title, help)| {
            assert!(!title.is_empty() && !help.is_empty());
            entry.draft()
        });
        assert_eq!(server.engine, Engine::Postgres);
        assert!(server.live && server.is_read_only());

        assert_eq!(sqlite.engine, Engine::Sqlite);
        assert!(sqlite.live && sqlite.is_read_only());
        assert!(sqlite.value(Field::File).is_empty());
        assert!(!sample.live);
    }
}
