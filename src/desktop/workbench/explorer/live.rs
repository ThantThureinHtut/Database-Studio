use super::*;
use crate::desktop::{
    dialog::{ReviewButton, review_plan},
    live_catalog::{
        Catalog, CreateJob, Credentials, Issue, Job, Kind, Object, WriteIssue,
        completion::ColumnJob, create_plan::CreatePlan, display_identifier,
    },
    workbench::{Tool, query::CompletionColumns},
};
use gpui_kit::component::WindowExt;
use std::{collections::BTreeMap, sync::Arc, time::Instant};

mod browse;
mod object;

#[derive(Default)]
pub(super) struct LiveExplorer {
    generation: u64,
    load: Option<Task<()>>,
    credentials: Option<Arc<Credentials>>,
    write: Option<Task<()>>,
    uncertain: bool,
    issue: Option<Issue>,
    ready: bool,
    limited: bool,
    has_server: bool,
    rows: Vec<Row>,
    object_tab: Option<object::ObjectTab>,
    object_request: u64,
    completion_relations: Vec<Object>,
    completion_columns: CompletionColumns,
    completion_load: Option<Task<()>>,
    sqlite_identity: Option<crate::desktop::live_catalog::sqlite_read::FileIdentity>,
}

pub(super) struct Row {
    pub(super) label: String,
    pub(super) depth: usize,
    pub(super) parent: NodeKind,
    pub(super) focus: FocusHandle,
    pub(super) expander_focus: FocusHandle,
    pub(super) count: Option<usize>,
    pub(super) open: bool,
    object_kind: Option<Kind>,
    object_name: Option<String>,
    namespace: String,
    table_destination: bool,
    pub(super) reference: String,
    location: String,
}

struct RowData {
    label: String,
    parent: NodeKind,
    count: Option<usize>,
    open: bool,
    object_kind: Option<Kind>,
    namespace: String,
    table_destination: bool,
    reference: String,
    location: String,
}

impl RowData {
    fn group(label: String, parent: NodeKind, count: usize, open: bool, location: String) -> Self {
        let reference = if location.is_empty() {
            label.clone()
        } else {
            format!("{location}.{label}")
        };
        Self {
            label,
            parent,
            count: Some(count),
            open,
            object_kind: None,
            namespace: String::new(),
            table_destination: false,
            reference,
            location,
        }
    }
}

impl Row {
    pub(super) fn icon(&self, folder_icon: ExplorerIcon) -> ExplorerIcon {
        match self.object_kind {
            Some(Kind::Table | Kind::View | Kind::MaterializedView) => ExplorerIcon::Table,
            Some(Kind::Collection) => ExplorerIcon::Collection,
            Some(Kind::Key) => ExplorerIcon::Keyspace,
            Some(Kind::Role | Kind::Login | Kind::DatabasePrincipal) => ExplorerIcon::Principal,
            Some(Kind::Filegroup | Kind::Tablespace) => ExplorerIcon::Filegroup,
            Some(Kind::LinkedServer) => ExplorerIcon::ServerObjects,
            Some(_) => ExplorerIcon::Ddl,
            None => folder_icon,
        }
    }

    pub(super) fn group(&self) -> bool {
        self.count.is_some()
    }

    pub(super) fn kind_label(&self) -> &'static str {
        self.object_kind
            .map_or("Catalog group", |kind| kind.names().0)
    }
}

impl LiveExplorer {
    pub(super) fn invalidate(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Self::default()
        };
    }

    pub(super) fn write_busy(&self) -> bool {
        self.write.is_some()
    }

    pub(super) fn can_disconnect(&self) -> bool {
        self.credentials.is_some() || self.load.is_some()
    }

    fn can_create(&self) -> bool {
        self.ready
            && self.credentials.is_some()
            && !self.write_busy()
            && !self.uncertain
            && self.load.is_none()
    }

    pub(super) fn table_destination(&self, node: NodeKind) -> Option<Option<&str>> {
        match node {
            NodeKind::Profile | NodeKind::DatabaseObjects => Some(None),
            NodeKind::Live(..) => {
                let row = self.row(node)?;
                row.table_destination
                    .then(|| (!row.namespace.is_empty()).then_some(row.namespace.as_str()))
            }
            _ => None,
        }
    }

    fn object_node(&self, object: &Object) -> Option<NodeKind> {
        self.searchable().find_map(|(node, row)| {
            (row.object_name.as_deref() == Some(object.name.as_str())
                && row.namespace == object.namespace
                && row.object_kind == Some(object.kind))
            .then_some(node)
        })
    }

    fn key(&self, index: usize) -> NodeKind {
        NodeKind::Live(index, self.generation)
    }

    fn index(&self, kind: NodeKind) -> Option<usize> {
        match kind {
            NodeKind::Live(index, generation)
                if generation == self.generation && index < self.rows.len() =>
            {
                Some(index)
            }
            _ => None,
        }
    }

    pub(super) fn row(&self, kind: NodeKind) -> Option<&Row> {
        self.rows.get(self.index(kind)?)
    }

    pub(super) fn count(&self, parent: NodeKind) -> Option<usize> {
        self.ready
            .then(|| self.rows.iter().filter(|row| row.parent == parent).count())
    }

    fn add(&mut self, row: RowData, cx: &App) -> NodeKind {
        let depth = self.row(row.parent).map_or(2, |parent| parent.depth + 1);
        let key = self.key(self.rows.len());
        let object_name = row.object_kind.map(|_| row.label.clone());
        self.rows.push(Row {
            label: display_identifier(row.label),
            depth,
            parent: row.parent,
            focus: cx.focus_handle(),
            expander_focus: cx.focus_handle(),
            count: row.count,
            open: row.open,
            object_kind: row.object_kind,
            object_name,
            namespace: row.namespace,
            table_destination: row.table_destination,
            reference: row.reference,
            location: row.location,
        });
        key
    }

    fn add_groups(&mut self, objects: Vec<Object>, root: NodeKind, cx: &App) {
        let mut scopes = BTreeMap::<String, BTreeMap<Kind, Vec<String>>>::new();
        for object in objects {
            scopes
                .entry(object.namespace)
                .or_default()
                .entry(object.kind)
                .or_default()
                .push(object.name);
        }
        for (namespace, categories) in scopes {
            let namespace_node = if namespace.is_empty() {
                root
            } else {
                let mut row = RowData::group(
                    namespace.clone(),
                    root,
                    categories.len(),
                    true,
                    String::new(),
                );
                row.namespace = namespace.clone();
                row.table_destination = root == NodeKind::DatabaseObjects;
                self.add(row, cx)
            };
            for (kind, names) in categories {
                let group = kind.names().1;
                let mut row = RowData::group(
                    group.to_owned(),
                    namespace_node,
                    names.len(),
                    root == NodeKind::DatabaseObjects && names.len() <= 30,
                    namespace.clone(),
                );
                row.namespace = namespace.clone();
                row.table_destination = root == NodeKind::DatabaseObjects && kind == Kind::Table;
                let parent = self.add(row, cx);
                let location = if namespace.is_empty() {
                    group.to_owned()
                } else {
                    format!("{} · {group}", display_identifier(namespace.clone()))
                };
                for name in names {
                    let display_name = display_identifier(name.clone());
                    let reference = if namespace.is_empty() {
                        display_name
                    } else {
                        format!("{}.{display_name}", display_identifier(namespace.clone()))
                    };
                    self.add(
                        RowData {
                            label: name,
                            parent,
                            count: None,
                            open: false,
                            object_kind: Some(kind),
                            namespace: namespace.clone(),
                            table_destination: false,
                            reference,
                            location: location.clone(),
                        },
                        cx,
                    );
                }
            }
        }
    }

    fn replace(&mut self, catalog: Catalog, engine: Engine, cx: &App) {
        self.has_server = catalog.has_server_groups;
        self.limited = catalog.limited;
        self.sqlite_identity = catalog.sqlite_identity;
        if crate::desktop::demo::relational(engine) {
            self.completion_relations = catalog
                .database
                .iter()
                .filter(|object| {
                    matches!(
                        object.kind,
                        Kind::Table | Kind::View | Kind::MaterializedView
                    )
                })
                .cloned()
                .collect();
        }
        self.add_groups(catalog.database, NodeKind::DatabaseObjects, cx);
        self.add_groups(catalog.server, NodeKind::ServerObjects, cx);
        if catalog.server_limited {
            self.add(
                RowData {
                    label: "Server metadata unavailable".into(),
                    parent: NodeKind::ServerObjects,
                    count: None,
                    open: false,
                    object_kind: None,
                    namespace: String::new(),
                    table_destination: false,
                    reference: String::new(),
                    location: "Server Objects".into(),
                },
                cx,
            );
        }
        self.ready = true;
    }

    fn visible(&self, row: &Row, state: &ExplorerProfile) -> bool {
        match self.row(row.parent) {
            Some(parent) => parent.open && self.visible(parent, state),
            None if row.parent == NodeKind::ServerObjects => state.is_open(Folder::ServerObjects),
            None => state.is_open(Folder::DatabaseObjects),
        }
    }

    pub(super) fn branch_rows(&self, state: &ExplorerProfile) -> Vec<NodeKind> {
        if !state.is_open(Folder::Profile) {
            return vec![NodeKind::Profile];
        }
        let mut rows = vec![NodeKind::Profile, NodeKind::DatabaseObjects];
        if state.is_open(Folder::DatabaseObjects) {
            if !self.ready
                || self.limited
                || self.uncertain
                || self.count(NodeKind::DatabaseObjects) == Some(0)
            {
                rows.push(NodeKind::Status);
            }
            rows.extend(
                self.rows
                    .iter()
                    .enumerate()
                    .take_while(|(_, row)| row.parent != NodeKind::ServerObjects)
                    .filter(|(_, row)| self.visible(row, state))
                    .map(|(index, _)| self.key(index)),
            );
        }
        if self.has_server {
            rows.push(NodeKind::ServerObjects);
            if state.is_open(Folder::ServerObjects) {
                rows.extend(
                    self.rows
                        .iter()
                        .enumerate()
                        .skip_while(|(_, row)| row.parent != NodeKind::ServerObjects)
                        .filter(|(_, row)| self.visible(row, state))
                        .map(|(index, _)| self.key(index)),
                );
            }
        }
        rows.push(NodeKind::QueryFiles);
        if state.is_open(Folder::QueryFiles) {
            rows.push(NodeKind::Query);
        }
        rows
    }

    pub(super) fn expand_to(&mut self, row: NodeKind) -> Option<Folder> {
        let mut current = self.index(row)?;
        loop {
            let row = &mut self.rows[current];
            if row.group() {
                row.open = true;
            }
            let parent = row.parent;
            if let Some(index) = self.index(parent) {
                current = index;
            } else {
                return parent.folder();
            }
        }
    }

    pub(super) fn searchable(&self) -> impl Iterator<Item = (NodeKind, &Row)> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !row.reference.is_empty())
            .map(|(index, row)| (self.key(index), row))
    }

    pub(super) fn state_label(
        &self,
        engine: Engine,
    ) -> (Status, &'static str, Option<&'static str>) {
        if self.load.is_some() {
            (
                Status::Loading,
                if engine == Engine::Redis {
                    "Connecting to Redis…"
                } else {
                    "Discovering database objects…"
                },
                Some("Cancel"),
            )
        } else if self.uncertain {
            (
                Status::Unknown,
                "Check the catalog and reconnect before reviewing another creation.",
                Some("Reconnect…"),
            )
        } else if self.ready && self.limited {
            (
                Status::Partial,
                "Showing a limited catalog. Large groups may contain more objects.",
                None,
            )
        } else if self.ready && engine == Engine::Redis {
            (
                Status::Complete,
                "Connected. Redis keys are read on request.",
                None,
            )
        } else if self.ready {
            (
                Status::Empty,
                "No objects are visible in this database.",
                None,
            )
        } else if let Some(issue) = self.issue {
            let state = if issue == Issue::Canceled {
                Status::Canceled
            } else {
                Status::Failed
            };
            (state, issue.message(), Some("Connect…"))
        } else {
            (
                Status::Canceled,
                "Connect to load the database catalog.",
                Some("Connect…"),
            )
        }
    }
}

impl WorkspaceProfile {
    pub(in crate::desktop::workbench) fn live_completion_schema(
        &self,
    ) -> Option<(&[Object], &CompletionColumns)> {
        let live = &self.explorer.live;
        live.ready
            .then_some((&live.completion_relations[..], &live.completion_columns))
    }
}

impl Workbench {
    pub(in crate::desktop::workbench) fn connect_live_catalog(
        &mut self,
        index: usize,
        credentials: Credentials,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.load_live_catalog(index, Arc::new(credentials), true, None, window, cx);
    }

    pub(super) fn disconnect_live_catalog(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.live_creation_pending(Some(index)) {
            window.show_toast(
                ToastMessage::info("Wait for the database to confirm the creation."),
                cx,
            );
            return;
        }
        let profile = &mut self.profiles[index];
        profile.dismiss_query_completions(cx);
        profile.draft.live_create = false;
        profile.explorer.live.invalidate();
        profile.invalidate_query_results();
        if self.active == Some(index) {
            self.select_explorer_node(index, NodeKind::DatabaseObjects);
        }
        cx.notify();
    }

    pub(super) fn refresh_live_catalog(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let live = &self.profiles[index].explorer.live;
        if live.write_busy() {
            window.show_toast(
                ToastMessage::info("Wait for the database to confirm the creation."),
                cx,
            );
        } else if let Some(auth) = live.credentials.clone() {
            self.load_live_catalog(index, auth, false, None, window, cx);
        } else if self.profiles[index].draft.engine == Engine::Sqlite
            && !live.uncertain
            && live.issue != Some(Issue::FileChanged)
        {
            self.connect_live_catalog(
                index,
                Credentials::new(String::new(), String::new()),
                window,
                cx,
            );
        } else {
            self.open_profile_editor(Some(index), window, cx);
        }
    }

    fn load_live_catalog(
        &mut self,
        index: usize,
        credentials: Arc<Credentials>,
        reconnect: bool,
        created: Option<Object>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[index];
        if !profile.draft.live || profile.explorer.live.write_busy() {
            return;
        }
        profile.dismiss_query_completions(cx);
        if reconnect {
            profile.invalidate_query_results();
        }
        let job = match Job::start(profile.draft.clone(), credentials.clone()) {
            Ok(job) => job,
            Err(issue) => {
                let live = &mut profile.explorer.live;
                if reconnect {
                    live.invalidate();
                }
                live.issue = Some(issue);
                cx.notify();
                return;
            }
        };
        let explorer = &mut profile.explorer;
        let old_auth = if reconnect {
            None
        } else {
            explorer.live.credentials.clone()
        };
        let uncertain = !reconnect && explorer.live.uncertain;
        let prior_identity = (!reconnect)
            .then_some(explorer.live.sqlite_identity)
            .flatten();
        explorer.live.invalidate();
        explorer.live.credentials = old_auth;
        explorer.live.uncertain = uncertain;
        explorer.live.sqlite_identity = prior_identity;
        explorer.expanded[Folder::Profile.index()] = true;
        explorer.expanded[Folder::DatabaseObjects.index()] = true;
        let generation = explorer.live.generation;
        explorer.live.load = Some(cx.spawn_in(window, async move |view, cx| {
            let result = job.finish().await;
            let _ = view.update_in(cx, |view, window, cx| {
                let profile = &mut view.profiles[index];
                let live = &mut profile.explorer.live;
                if !profile.draft.live || live.generation != generation {
                    return;
                }
                live.load = None;
                match result {
                    Ok(catalog)
                        if prior_identity.is_some()
                            && catalog.sqlite_identity != prior_identity =>
                    {
                        live.issue = Some(Issue::FileChanged);
                        live.credentials = None;
                        profile.invalidate_query_results();
                    }
                    Ok(catalog) => {
                        live.credentials = Some(credentials.clone());
                        live.replace(catalog, profile.draft.engine, cx);
                        view.load_live_completion_columns(index, credentials, window, cx);
                        if let Some(object) = created
                            && view.active == Some(index)
                        {
                            view.reveal_created_object(index, &object, window, cx);
                        }
                    }
                    Err(issue) => {
                        live.issue = Some(issue);
                        if issue == Issue::FileChanged {
                            live.credentials = None;
                            profile.invalidate_query_results();
                        }
                        if created.is_some() {
                            window.show_toast(
                                ToastMessage::warning(
                                    "The object was created. Refresh Explorer to load it.",
                                ),
                                cx,
                            );
                        }
                    }
                }
                cx.notify();
            });
        }));
        if self.active == Some(index) {
            self.select_explorer_node(index, NodeKind::DatabaseObjects);
        }
        cx.notify();
    }

    fn load_live_completion_columns(
        &mut self,
        index: usize,
        credentials: Arc<Credentials>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[index];
        let live = &mut profile.explorer.live;
        if live.completion_relations.is_empty() {
            return;
        }
        let Ok(job) = ColumnJob::start(profile.draft.clone(), credentials, live.sqlite_identity)
        else {
            return;
        };
        let generation = live.generation;
        live.completion_load = Some(cx.spawn_in(window, async move |view, cx| {
            let result = job.finish().await;
            let _ = view.update_in(cx, |view, _, cx| {
                let profile = &mut view.profiles[index];
                let live = &mut profile.explorer.live;
                if live.generation != generation || !live.ready {
                    return;
                }
                live.completion_load = None;
                match result {
                    Ok(columns) => {
                        for column in columns {
                            live.completion_columns
                                .entry(column.namespace)
                                .or_default()
                                .entry(column.relation)
                                .or_default()
                                .push(column.name);
                        }
                    }
                    Err(Issue::FileChanged) => {
                        profile.dismiss_query_completions(cx);
                        profile.mark_sqlite_file_changed();
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        }));
    }

    fn reveal_created_object(
        &mut self,
        index: usize,
        object: &Object,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let explorer = &mut self.profiles[index].explorer;
        let Some(node) = explorer.live.object_node(object) else {
            window.show_toast(
                ToastMessage::warning(
                    "The database confirmed creation. The object is outside the visible catalog.",
                ),
                cx,
            );
            return;
        };
        let Some(folder) = explorer.live.expand_to(node) else {
            return;
        };
        explorer.expanded[Folder::Profile.index()] = true;
        explorer.expanded[folder.index()] = true;
        self.explorer_open = true;
        self.select_explorer_node(index, node);
        self.scroll_to_explorer_selection();
        cx.notify();
    }

    pub(in crate::desktop::workbench) fn live_creation_pending(
        &self,
        index: Option<usize>,
    ) -> bool {
        match index {
            Some(index) => self
                .profiles
                .get(index)
                .is_some_and(|profile| profile.explorer.live.write_busy()),
            None => self
                .profiles
                .iter()
                .any(|profile| profile.explorer.live.write_busy()),
        }
    }

    pub(in crate::desktop::workbench) fn can_create_live(&self, index: usize) -> bool {
        self.profiles.get(index).is_some_and(|profile| {
            let live = &profile.explorer.live;
            profile.draft.allows_live_creation()
                && live.can_create()
                && (profile.draft.engine != Engine::Sqlite || live.sqlite_identity.is_some())
        })
    }

    pub(in crate::desktop::workbench) fn review_live_creation(
        &mut self,
        index: usize,
        plan: CreatePlan,
        source: CreationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.can_create_live(index) || window.has_active_dialog(cx) {
            return Err(
                "Connect with Reviewed CREATE enabled in Local / Test to review this change.",
            );
        }
        let profile = &self.profiles[index];
        let generation = profile.explorer.live.generation;
        let reviewed_at = Instant::now();
        let scope = if plan.namespace().is_none()
            && matches!(profile.draft.engine, Engine::Postgres | Engine::SqlServer)
        {
            "The database connection’s default schema will be resolved before creation."
        } else {
            "The database will check the object name and your permissions."
        };
        let description = format!(
            "{} · {} · {}\n{scope}",
            profile.draft.value(Field::Name),
            profile.draft.endpoint_preview().unwrap_or_default(),
            plan.kind().names().0,
        );
        let response = review_plan(
            "Review database creation",
            description,
            Some(plan.sql().to_owned()),
            ReviewButton::Primary("Create"),
            window,
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            if response.recv().await != Ok(true) {
                return;
            }
            let _ = view.update_in(cx, |view, window, cx| {
                let current = match source {
                    CreationSource::Query(source, stamp) => view.query_document(source)
                        .is_some_and(|draft| draft.edit_stamp() == stamp),
                    CreationSource::Designer(id) => matches!(
                        &view.profiles[index].tool, Some(Tool::Review(Action::Create, editor)) if editor.entity_id() == id
                    ),
                };
                if reviewed_at.elapsed() > Duration::from_secs(120)
                    || !view.can_create_live(index)
                    || view.profiles[index].explorer.live.generation != generation
                    || !current
                {
                    window.show_toast(
                        ToastMessage::warning(
                            "The connection or script changed. Review the creation again.",
                        ),
                        cx,
                    );
                    return;
                }
                view.apply_live_creation(index, plan, source, window, cx);
            });
        })
        .detach();
        Ok(())
    }

    fn apply_live_creation(
        &mut self,
        index: usize,
        plan: CreatePlan,
        source: CreationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[index];
        let live = &mut profile.explorer.live;
        let Some(auth) = live.credentials.clone() else {
            return;
        };
        let job = match CreateJob::start(
            profile.draft.clone(),
            auth.clone(),
            plan,
            live.sqlite_identity,
        ) {
            Ok(job) => job,
            Err(issue) => {
                window.show_toast(ToastMessage::error(issue.message()), cx);
                return;
            }
        };
        window.show_toast(ToastMessage::info("Creating the database object…"), cx);
        let main = self.main_window;
        live.write = Some(cx.spawn(async move |view, cx| {
            let result = job.finish().await;
            let _ = main.update(cx, |_, window, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.profiles[index].explorer.live.write = None;
                    match result {
                        Ok(object) => {
                            if let CreationSource::Designer(id) = source
                                && matches!(&view.profiles[index].tool,
                                    Some(Tool::Review(Action::Create, editor)) if editor.entity_id() == id)
                            {
                                view.profiles[index].tool = None;
                                if view.active == Some(index) && view.tab == Tab::Tool {
                                    view.tab = Tab::Overview;
                                }
                            }
                            window.show_toast(ToastMessage::success(format!("Created {}.", object.name)), cx);
                            view.load_live_catalog(index, auth, false, Some(object), window, cx);
                        }
                        Err(issue) => {
                            window.show_toast(ToastMessage::error(issue.message()), cx);
                            if matches!(issue, WriteIssue::ChangedFile) {
                                view.disconnect_live_catalog(index, window, cx);
                                view.profiles[index].explorer.live.issue = Some(Issue::FileChanged);
                            } else if matches!(issue, WriteIssue::Unknown) {
                                view.profiles[index].explorer.live.uncertain = true;
                                view.load_live_catalog(index, auth, false, None, window, cx);
                            }
                        }
                    }
                    cx.notify();
                });
            });
        }));
        cx.notify();
    }

    pub(super) fn change_live_expansion(
        &mut self,
        node: NodeId,
        open: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let live = &mut self.profiles[node.profile].explorer.live;
        let Some(index) = live.index(node.kind) else {
            return false;
        };
        let row = &mut live.rows[index];
        if !row.group() || row.open == open {
            return false;
        }
        row.open = open;
        if !open {
            self.retain_explorer_selection(node);
        }
        cx.notify();
        true
    }

    pub(in crate::desktop::workbench) fn live_catalog_overview(
        &self,
        index: usize,
        cx: &Context<Self>,
    ) -> Div {
        let profile = &self.profiles[index];
        let live = &profile.explorer.live;
        let row = self
            .explorer
            .selection
            .current()
            .filter(|node| node.profile == index)
            .and_then(|node| live.row(node.kind));
        let title = row
            .map_or("Database catalog", |row| row.label.as_str())
            .to_owned();
        let subtitle = row
            .filter(|row| !row.reference.is_empty())
            .map(|row| format!("{} · {}", row.kind_label(), row.reference));
        let detail = if live.write_busy() {
            "Waiting for the database to confirm creation."
        } else if live.uncertain {
            "The last creation outcome is unknown. Inspect the catalog and reconnect before creating another object."
        } else if profile.can_read_live() && profile.draft.allows_live_creation() {
            "Open a table to view its data and structure. Select SQL in a query file to read data or review a CREATE."
        } else if profile.can_read_live() {
            "Open a table to view its data and structure, or select a read-only query in the editor."
        } else if live.ready && profile.draft.allows_live_creation() {
            "Create a table from Structure or review one selected CREATE in a query file."
        } else if live.ready && profile.draft.engine == Engine::Mongo {
            "Open a collection or view in Explorer to browse documents."
        } else if live.ready && profile.draft.engine == Engine::Redis {
            if profile.draft.allows_redis_key_scan() {
                "Open the key browser to search by prefix."
            } else {
                "Open a known key by its exact name."
            }
        } else if live.ready {
            "Read-only catalog. Open Query Files to edit local scripts."
        } else {
            live.state_label(profile.draft.engine).1
        };
        crate::desktop::workbench::pane()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .p_4()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .children(
                subtitle.map(|text| div().text_color(cx.theme().muted_foreground).child(text)),
            )
            .child(div().text_color(cx.theme().muted_foreground).child(detail))
            .when(profile.can_browse_live_object(Kind::Key), |pane| {
                pane.child(
                    Button::new("browse-redis-keys")
                        .label(if profile.draft.allows_redis_key_scan() {
                            "Browse keys"
                        } else {
                            "Open key…"
                        })
                        .track_focus(&self.workspace_start_focus)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.open_redis_browser(index, None, window, cx);
                            view.tab = Tab::Object;
                            view.show_workspace(window);
                            cx.notify();
                        })),
                )
            })
            .when(self.can_create_live(index), |pane| {
                pane.child(
                    Button::new("live-create-table")
                        .label("Create table…")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.open_live_table_designer(index, None, window, cx)
                        })),
                )
            })
            .when(!live.ready && live.load.is_none(), |pane| {
                pane.child(
                    Button::new("live-catalog-connect")
                        .label("Connect…")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.open_profile_editor(Some(index), window, cx)
                        })),
                )
            })
    }

    pub(super) fn live_catalog_status(
        &self,
        node: NodeId,
        focus: &FocusHandle,
        cx: &Context<Self>,
    ) -> AnyElement {
        let profile = &self.profiles[node.profile];
        let (state, detail, action) = profile.explorer.live.state_label(profile.draft.engine);
        let target = StatusTarget::profile(node.profile, profile.draft.engine, "Live catalog");
        Notice::new(state, target)
            .detail(detail)
            .compact(
                ("live-status", node.key()),
                &profile.explorer.status_detail_focus,
                cx,
            )
            .children(action.map(|action| {
                surface_button(Button::new(("live-connect", node.key())), cx)
                    .small()
                    .compact()
                    .label(action)
                    .track_focus(focus)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let live = &mut view.profiles[node.profile].explorer.live;
                        if live.load.is_some() {
                            live.invalidate();
                            live.issue = Some(Issue::Canceled);
                            cx.notify();
                        } else {
                            view.open_profile_editor(Some(node.profile), window, cx);
                        }
                    }))
            }))
            .into_any_element()
    }

    pub(super) fn activate_live_node(
        &mut self,
        index: usize,
        kind: NodeKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let live = &self.profiles[index].explorer.live;
        let Some(row) = live.row(kind) else { return };
        let open = row.open;
        let group = row.group();
        let profile = &self.profiles[index];
        let object = match (&row.object_name, row.object_kind) {
            (Some(name), Some(kind)) if profile.can_browse_live_object(kind) => Some(Object {
                name: name.clone(),
                namespace: row.namespace.clone(),
                kind,
            }),
            _ => None,
        };
        self.select_explorer_node(index, kind);
        if group {
            let node = NodeId::new(index, kind, self.profiles[index].draft.engine);
            self.change_live_expansion(node, !open, cx);
        } else {
            self.activate_profile(index, window, cx);
            if let Some(object) = object {
                self.open_live_object(index, object, window, cx);
                self.tab = Tab::Object;
            } else {
                self.tab = Tab::Overview;
            }
            self.show_workspace(window);
            cx.notify();
        }
    }
}

pub(super) fn live_search_location(connection: &str, row: &Row) -> String {
    if row.location.is_empty() {
        connection.to_owned()
    } else {
        format!("{connection} · {}", row.location)
    }
}

pub(super) fn live_search_icon(row: &Row) -> ExplorerIcon {
    row.icon(ExplorerIcon::FolderClosed)
}
