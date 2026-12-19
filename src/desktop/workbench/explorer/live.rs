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
use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Instant,
};

mod browse;
mod locations;
mod object;
#[cfg(feature = "explorer-sample")]
mod sample;
use crate::desktop::live_catalog::location;

#[derive(Default)]
pub(super) struct LiveExplorer {
    generation: u64,
    session: u64,
    load: Option<Task<()>>,
    credentials: Option<Arc<Credentials>>,
    write: Option<Task<()>>,
    uncertain: bool,
    issue: Option<Issue>,
    ready: bool,
    limited: bool,
    pub(super) has_server: bool,
    rows: Vec<Row>,
    object_tab: Option<object::ObjectTab>,
    object_request: u64,
    designer_database: Option<String>,
    user_sessions: Option<i32>,
    database_colors: BTreeMap<String, crate::desktop::theme::Accent>,
    available: Vec<String>,
    attached: Vec<String>,
    metadata: BTreeMap<String, Metadata>,
    hidden: BTreeMap<String, std::collections::BTreeSet<String>>,
    sqlite_identity: Option<crate::desktop::live_catalog::sqlite_read::FileIdentity>,
}

#[derive(Default)]
struct Metadata {
    schemas: Vec<String>,
    display_only: BTreeSet<String>,
    relations: Vec<Object>,
    columns: CompletionColumns,
    diagram: Option<std::rc::Rc<crate::desktop::tools::Graph>>,
    load: Option<Task<()>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Group {
    Database,
    Schema,
    DatabaseObjects,
    VirtualViews,
    Category,
}

// Order schemas before their database's metadata. A schema can itself be
// named "Database Objects", so never infer the role from a displayed name.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    Namespace(String),
    DatabaseObjects,
}

// A SQL Server principal can be a login or a role. Preserve the object's
// real kind for Quick Open while showing a single folder and count.
type Categories = BTreeMap<Kind, Vec<(String, Kind)>>;

fn sections(
    objects: Vec<Object>,
    schemas: &[String],
    server: Option<Engine>,
) -> BTreeMap<Section, Categories> {
    let mut sections = BTreeMap::<_, BTreeMap<_, Vec<_>>>::new();
    for schema in schemas {
        sections
            .entry(Section::Namespace(schema.clone()))
            .or_default();
    }
    for object in objects {
        let section = match object.kind {
            Kind::Extension | Kind::Assembly | Kind::Filegroup | Kind::DatabasePrincipal => {
                Section::DatabaseObjects
            }
            _ => Section::Namespace(object.namespace),
        };
        let category = match (server, object.kind) {
            (Some(Engine::SqlServer), Kind::Role) => Kind::Login,
            _ => object.kind,
        };
        sections
            .entry(section)
            .or_default()
            .entry(category)
            .or_default()
            .push((object.name, object.kind));
    }
    if server == Some(Engine::SqlServer) {
        for categories in sections.values_mut() {
            if let Some(principals) = categories.get_mut(&Kind::Login) {
                principals.sort_unstable();
            }
        }
    }
    sections
}

pub(super) struct Row {
    pub(super) database: Option<String>,
    pub(super) role: Option<Group>,
    pub(super) label: String,
    pub(super) depth: usize,
    pub(super) parent: NodeKind,
    // Only create handles for visible or keyboard-targeted controls. Box the
    // initialized handles so a collapsed server folder stays small.
    focus: OnceCell<Box<FocusHandle>>,
    expander_focus: OnceCell<Box<FocusHandle>>,
    pub(super) count: Option<usize>,
    pub(super) open: bool,
    object_kind: Option<Kind>,
    object_name: Option<String>,
    namespace: String,
    table_destination: bool,
    distinct_reference: Option<Box<str>>,
    location: String,
}

struct RowData {
    role: Option<Group>,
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
    fn group(
        role: Group,
        label: String,
        parent: NodeKind,
        count: usize,
        open: bool,
        location: String,
    ) -> Self {
        let reference = if location.is_empty() {
            label.clone()
        } else {
            format!("{location}.{label}")
        };
        Self {
            role: Some(role),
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
    pub(super) fn focus(&self, cx: &App) -> &FocusHandle {
        self.focus.get_or_init(|| Box::new(cx.focus_handle()))
    }

    pub(super) fn expander_focus(&self, cx: &App) -> &FocusHandle {
        self.expander_focus
            .get_or_init(|| Box::new(cx.focus_handle()))
    }

    fn reference(&self) -> &str {
        self.distinct_reference.as_deref().unwrap_or(&self.label)
    }

    pub(super) fn qualified_reference(&self, engine: Engine) -> String {
        match &self.database {
            Some(db) if self.role != Some(Group::Database) && engine != Engine::Mysql => {
                format!("{}.{}", display_identifier(db.clone()), self.reference())
            }
            _ => self.reference().to_owned(),
        }
    }

    pub(super) fn can_open(&self, profile: &WorkspaceProfile) -> bool {
        self.object_kind == Some(Kind::Sessions)
            || self
                .object_kind
                .is_some_and(|kind| profile.can_browse_live_object(kind))
    }

    pub(super) fn category(&self) -> bool {
        matches!(self.role, Some(Group::Category | Group::VirtualViews))
    }

    pub(super) fn icon(&self, folder_icon: ExplorerIcon) -> ExplorerIcon {
        match self.object_kind {
            Some(Kind::Table | Kind::View | Kind::MaterializedView) => ExplorerIcon::Table,
            Some(Kind::Sessions) => ExplorerIcon::Sessions,
            None if self.role == Some(Group::VirtualViews) => ExplorerIcon::VirtualViews,
            Some(Kind::Collection) => ExplorerIcon::Collection,
            Some(Kind::Key) => ExplorerIcon::Keyspace,
            Some(Kind::Role | Kind::Login | Kind::DatabasePrincipal) => ExplorerIcon::Principal,
            Some(Kind::Filegroup | Kind::Tablespace) => ExplorerIcon::Filegroup,
            Some(Kind::Collation) => ExplorerIcon::Collation,
            Some(Kind::LinkedServer) => ExplorerIcon::ServerObjects,
            Some(_) => ExplorerIcon::Ddl,
            None if self.role == Some(Group::Database) => ExplorerIcon::Database,
            None if self.role == Some(Group::DatabaseObjects) => ExplorerIcon::DatabaseObjects,
            None if self.role == Some(Group::Schema) => ExplorerIcon::Schema,
            None => folder_icon,
        }
    }

    pub(super) fn group(&self) -> bool {
        self.role.is_some()
    }

    pub(super) fn kind_label(&self) -> &'static str {
        match self.role {
            Some(Group::Database) => "Database",
            Some(Group::Schema) => "Schema",
            _ => self
                .object_kind
                .map_or("Catalog group", |kind| kind.names().0),
        }
    }
}

// Prefer the schema matching the database. Otherwise keep normal user
// schemas accessible alongside dbo. The chooser can reveal system schemas.
fn default_hidden(database: &str, schemas: &[String], display_only: &[String]) -> BTreeSet<String> {
    let mut hidden: BTreeSet<_> = display_only.iter().cloned().collect();
    if schemas.iter().any(|s| s == "guest") {
        hidden.insert("guest".to_owned());
    }
    if schemas.iter().any(|s| s == database) {
        hidden.extend(schemas.iter().filter(|s| s.as_str() != database).cloned());
    }
    hidden
}

impl LiveExplorer {
    pub(super) fn invalidate(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Self::default()
        };
    }

    pub(super) fn database_color(&self, node: NodeKind) -> Option<crate::desktop::theme::Accent> {
        let row = self.row(node)?;
        if row.role != Some(Group::Database) {
            return None;
        }
        self.database_colors.get(row.database.as_ref()?).copied()
    }

    pub(super) fn set_database_color(
        &mut self,
        node: NodeKind,
        color: Option<crate::desktop::theme::Accent>,
    ) {
        let Some(row) = self.row(node).filter(|r| r.role == Some(Group::Database)) else {
            return;
        };
        let Some(name) = row.database.clone() else {
            return;
        };
        if let Some(color) = color {
            self.database_colors.insert(name, color);
        } else {
            self.database_colors.remove(&name);
        }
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
            NodeKind::Profile => Some(None),
            NodeKind::Live(..) => {
                let row = self.row(node)?;
                if !row.namespace.is_empty()
                    && let Some(database) = &row.database
                    && self
                        .metadata
                        .get(database)?
                        .display_only
                        .contains(&row.namespace)
                {
                    return None;
                }
                row.table_destination
                    .then(|| (!row.namespace.is_empty()).then_some(row.namespace.as_str()))
            }
            _ => None,
        }
    }

    fn object_node(&self, object: &Object, database: Option<&str>) -> Option<NodeKind> {
        self.searchable().find_map(|(node, row)| {
            (row.database.as_deref() == database
                && row.object_name.as_deref() == Some(object.name.as_str())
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

    pub(super) fn table(&self, kind: NodeKind) -> Option<Object> {
        let row = self.row(kind)?;
        if row.object_kind != Some(Kind::Table) {
            return None;
        }
        Some(Object {
            kind: Kind::Table,
            namespace: row.namespace.clone(),
            name: row.object_name.clone()?,
        })
    }
    pub(super) fn row(&self, kind: NodeKind) -> Option<&Row> {
        self.rows.get(self.index(kind)?)
    }

    fn add(&mut self, row: RowData) -> NodeKind {
        let parent = self.row(row.parent);
        let depth = parent.map_or_else(
            || {
                if row.parent == NodeKind::Profile {
                    1
                } else {
                    2
                }
            },
            |p| p.depth + 1,
        );
        let key = self.key(self.rows.len());
        let object_name = row.object_kind.map(|_| row.label.clone());
        let database = if row.role == Some(Group::Database) {
            Some(row.label.clone())
        } else {
            parent.and_then(|p| p.database.clone())
        };
        let label = display_identifier(row.label);
        let distinct_reference = (row.reference != label).then(|| row.reference.into_boxed_str());
        self.rows.push(Row {
            database,
            role: row.role,
            label,
            depth,
            parent: row.parent,
            focus: OnceCell::new(),
            expander_focus: OnceCell::new(),
            count: row.count,
            open: row.open,
            object_kind: row.object_kind,
            object_name,
            namespace: row.namespace,
            table_destination: row.table_destination,
            distinct_reference,
            location: row.location,
        });
        key
    }

    fn add_groups(
        &mut self,
        objects: Vec<Object>,
        root: NodeKind,
        engine: Engine,
        schemas: &[String],
    ) {
        let mysql = self
            .row(root)
            .is_some_and(|r| r.role == Some(Group::Database) && !r.namespace.is_empty());
        let server = root == NodeKind::ServerObjects;
        for (section, categories) in sections(
            objects,
            if mysql { &[] } else { schemas },
            server.then_some(engine),
        ) {
            let (namespace, namespace_node) = match section {
                Section::DatabaseObjects => {
                    let folder = RowData::group(
                        Group::DatabaseObjects,
                        "Database Objects".into(),
                        root,
                        categories.len(),
                        false,
                        String::new(),
                    );
                    (String::new(), self.add(folder))
                }
                Section::Namespace(namespace) if namespace.is_empty() || mysql => (namespace, root),
                Section::Namespace(namespace) => {
                    let mut row = RowData::group(
                        Group::Schema,
                        namespace.clone(),
                        root,
                        categories.len(),
                        engine != Engine::SqlServer,
                        String::new(),
                    );
                    row.namespace = namespace.clone();
                    row.table_destination = !server;
                    (namespace, self.add(row))
                }
            };
            let metadata = self
                .row(namespace_node)
                .is_some_and(|r| r.role == Some(Group::DatabaseObjects));
            for (kind, names) in categories {
                let group = if server && engine == Engine::SqlServer && kind == Kind::Login {
                    "Server Principals"
                } else {
                    kind.names().1
                };
                let mut row = RowData::group(
                    Group::Category,
                    group.to_owned(),
                    namespace_node,
                    names.len(),
                    engine != Engine::SqlServer && !server && !metadata && names.len() <= 30,
                    namespace.clone(),
                );
                row.namespace = namespace.clone();
                row.table_destination = root != NodeKind::ServerObjects && kind == Kind::Table;
                let parent = self.add(row);
                let location = if namespace.is_empty() {
                    group.to_owned()
                } else {
                    format!("{} · {group}", display_identifier(namespace.clone()))
                };
                for (name, kind) in names {
                    let display_name = display_identifier(name.clone());
                    let reference = if namespace.is_empty() {
                        display_name
                    } else {
                        format!("{}.{display_name}", display_identifier(namespace.clone()))
                    };
                    self.add(RowData {
                        role: None,
                        label: name,
                        parent,
                        count: None,
                        open: false,
                        object_kind: Some(kind),
                        namespace: namespace.clone(),
                        table_destination: false,
                        reference,
                        location: location.clone(),
                    });
                }
            }
        }
    }

    fn add_database(
        &mut self,
        engine: Engine,
        name: String,
        objects: Vec<Object>,
        mut schemas: Vec<String>,
        display_only: Vec<String>,
    ) {
        if engine == Engine::SqlServer {
            self.hidden
                .entry(name.clone())
                .or_insert_with(|| default_hidden(&name, &schemas, &display_only));
            schemas.extend(display_only.iter().cloned());
            schemas.sort();
            schemas.dedup();
        }
        let root = if location::network_sql(engine) {
            let mut row = RowData::group(
                Group::Database,
                name.clone(),
                NodeKind::Profile,
                schemas.len(),
                true,
                String::new(),
            );
            if engine == Engine::Mysql {
                row.namespace = name.clone();
            }
            row.table_destination = true;
            self.add(row)
        } else {
            NodeKind::Profile
        };
        let relations = objects
            .iter()
            .filter(|o| matches!(o.kind, Kind::Table | Kind::View | Kind::MaterializedView))
            .cloned()
            .collect();
        self.add_groups(objects, root, engine, &schemas);
        self.metadata.insert(
            name,
            Metadata {
                schemas,
                display_only: display_only.into_iter().collect(),
                relations,
                ..Metadata::default()
            },
        );
    }

    fn replace(&mut self, mut catalog: Catalog, draft: &crate::desktop::profile::ProfileDraft) {
        catalog
            .server
            .extend(catalog.collations.into_iter().map(|name| Object {
                namespace: String::new(),
                kind: Kind::Collation,
                name,
            }));
        self.has_server =
            catalog.has_server_groups && (!catalog.server.is_empty() || catalog.server_limited);
        self.limited = catalog.limited;
        self.sqlite_identity = catalog.sqlite_identity;
        self.available = catalog.databases;
        let engine = draft.engine;
        self.add_database(
            engine,
            draft.value(Field::Database).to_owned(),
            catalog.database,
            catalog.schemas,
            catalog.display_only_schemas,
        );
        for (name, other) in catalog.attached {
            self.limited |= other.limited;
            self.attached.push(name.clone());
            self.add_database(
                engine,
                name,
                other.database,
                other.schemas,
                other.display_only_schemas,
            );
        }
        // A SQL Server can expose thousands of collations. Allow one
        // header per server category and the virtual views at the end.
        self.rows.reserve_exact(catalog.server.len() + 8);
        self.add_groups(catalog.server, NodeKind::ServerObjects, engine, &[]);
        if catalog.server_limited {
            self.add(RowData {
                role: None,
                label: "Server metadata unavailable".into(),
                parent: NodeKind::ServerObjects,
                count: None,
                open: false,
                object_kind: None,
                namespace: String::new(),
                table_destination: false,
                reference: String::new(),
                location: "Server Objects".into(),
            });
        }
        if let Some(count) = catalog.user_sessions {
            self.user_sessions = Some(count);
            let parent = self.add(RowData::group(
                Group::VirtualViews,
                "virtual views".into(),
                NodeKind::Profile,
                1,
                true,
                String::new(),
            ));
            self.add(RowData {
                role: None,
                label: "sessions".into(),
                parent,
                count: None,
                open: false,
                object_kind: Some(Kind::Sessions),
                namespace: String::new(),
                table_destination: false,
                reference: "sessions".into(),
                location: "virtual views".into(),
            });
        }
        self.ready = true;
    }

    fn visible(&self, row: &Row, state: &ExplorerProfile) -> bool {
        if row.role == Some(Group::Schema) && self.schema_hidden(row) {
            return false;
        }
        match self.row(row.parent) {
            Some(parent) => parent.open && self.visible(parent, state),
            None if row.parent == NodeKind::ServerObjects => state.is_open(Folder::ServerObjects),
            None => state.is_open(Folder::Profile),
        }
    }

    pub(super) fn branch_rows(&self, state: &ExplorerProfile) -> Vec<NodeKind> {
        if !state.is_open(Folder::Profile) {
            return vec![NodeKind::Profile];
        }
        let mut rows = vec![NodeKind::Profile];
        if !self.ready
            || self.limited
            || self.uncertain
            || !self.rows.iter().any(|r| r.parent == NodeKind::Profile)
        {
            rows.push(NodeKind::Status);
        }
        let mut server = false;
        let mut items = self.rows.iter().enumerate();
        let add_queries = |rows: &mut Vec<NodeKind>| {
            rows.push(NodeKind::QueryFiles);
            if state.is_open(Folder::QueryFiles) {
                rows.push(NodeKind::Query);
            }
        };
        let mut added_queries = false;
        while let Some((index, row)) = items.next() {
            if row.role == Some(Group::VirtualViews) {
                add_queries(&mut rows);
                added_queries = true;
            }
            if self.has_server && !server && row.parent == NodeKind::ServerObjects {
                rows.push(NodeKind::ServerObjects);
                server = true;
            }
            let visible = self.visible(row, state);
            if visible {
                rows.push(self.key(index));
            }
            // add_groups inserts a contiguous block of leaves with this
            // exact parent. Resolve visibility once for the whole block.
            if row.role == Some(Group::Category)
                && let Some(count) = row.count.filter(|&n| n > 0)
            {
                self.append_leaves(&mut rows, index + 1, count, visible && row.open);
                items.nth(count - 1);
            }
        }
        if !added_queries {
            add_queries(&mut rows);
        }
        rows
    }

    fn append_leaves(&self, rows: &mut Vec<NodeKind>, start: usize, count: usize, show: bool) {
        if show {
            rows.extend((start..start + count).map(|i| self.key(i)));
        }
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

    fn schema_hidden(&self, row: &Row) -> bool {
        row.database
            .as_ref()
            .and_then(|db| self.hidden.get(db))
            .is_some_and(|set| set.contains(&row.namespace))
    }

    // Rows are appended within a generation and replaced on invalidate.
    // Disclosure and focus changes do not change what can be searched.
    pub(super) fn hash_search_rows(&self, state: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        (
            self.generation,
            self.rows.len(),
            self.has_server,
            &self.hidden,
        )
            .hash(state);
    }

    fn searchable_row(&self, row: &Row) -> bool {
        !row.reference().is_empty() && !self.schema_hidden(row)
    }

    pub(super) fn matches_search_target(&self, node: NodeKind, name: &str) -> bool {
        self.row(node)
            .is_some_and(|row| self.searchable_row(row) && row.label == name)
    }

    pub(super) fn searchable(&self) -> impl Iterator<Item = (NodeKind, &Row)> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| self.searchable_row(row))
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
                "Reconnect and inspect the target before reviewing another change.",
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
        } else if self.ready && !self.rows.is_empty() {
            (
                Status::Complete,
                "Connected. Database catalog loaded.",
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
    pub(in crate::desktop::workbench) fn assistant_collections(
        &self,
    ) -> impl Iterator<Item = &str> {
        self.explorer
            .live
            .rows
            .iter()
            .filter(|row| row.object_kind == Some(Kind::Collection))
            .filter_map(|row| row.object_name.as_deref())
    }

    pub(in crate::desktop::workbench) fn can_change_rows(&self) -> bool {
        self.draft.allows_sql_changes() && self.explorer.live.can_create() && self.can_read_live()
    }

    pub(in crate::desktop::workbench) fn assistant_generation(&self) -> u64 {
        self.explorer.live.generation
    }

    pub(in crate::desktop::workbench) fn live_graph_in(
        &self,
        database: &str,
    ) -> Result<std::rc::Rc<crate::desktop::tools::Graph>, &'static str> {
        let live = &self.explorer.live;
        if live.load.is_some() {
            return Err("Loading table and key metadata…");
        }
        let meta = live
            .metadata
            .get(database)
            .ok_or("Connect to this database to load the diagram.")?;
        if meta.load.is_some() {
            return Err("Loading table and key metadata…");
        }
        if meta.relations.is_empty() {
            return Err("No visible tables in this catalog.");
        }
        meta.diagram
            .clone()
            .ok_or("Column metadata unavailable. Refresh the connection to try again.")
    }

    pub(in crate::desktop::workbench) fn live_completion_schema(
        &self,
    ) -> Option<(&[Object], &CompletionColumns)> {
        self.completion_in(self.draft.value(Field::Database))
    }
    pub(in crate::desktop::workbench) fn completion_in(
        &self,
        database: &str,
    ) -> Option<(&[Object], &CompletionColumns)> {
        let live = &self.explorer.live;
        let meta = live.metadata.get(database)?;
        live.ready.then_some((&meta.relations[..], &meta.columns))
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
                ToastMessage::info("Wait for the database to confirm the change."),
                cx,
            );
            return;
        }
        let profile = &mut self.profiles[index];
        profile.dismiss_query_completions(cx);
        profile.draft.live_create = false;
        profile.draft.reviewed_sql = false;
        profile.draft.reviewed_edits = false;
        profile.explorer.details.clear();
        profile.explorer.live.invalidate();
        profile.invalidate_query_results();
        if self.active == Some(index) {
            self.select_explorer_node(index, NodeKind::Profile);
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
                ToastMessage::info("Wait for the database to confirm the change."),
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
        created: Option<(Object, Option<String>)>,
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
        profile.explorer.details.clear();
        let others = if reconnect {
            Vec::new()
        } else {
            profile.explorer.live.attached.clone()
        };
        let job = match if others.is_empty() {
            Job::start(profile.draft.clone(), credentials.clone())
        } else {
            Job::start_visible(profile.draft.clone(), credentials.clone(), others)
        } {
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
        let session = explorer.live.session;
        let hidden = std::mem::take(&mut explorer.live.hidden);
        let colors = std::mem::take(&mut explorer.live.database_colors);
        if reconnect && profile.draft.engine == Engine::SqlServer {
            explorer.expanded[Folder::ServerObjects.index()] = true;
        }
        explorer.live.invalidate();
        if !reconnect {
            explorer.live.hidden = hidden;
            explorer.live.database_colors = colors;
            explorer.live.session = session;
        } else {
            explorer.live.session = explorer.live.generation;
        }
        explorer.live.credentials = old_auth;
        explorer.live.uncertain = uncertain;
        explorer.live.sqlite_identity = prior_identity;
        explorer.expanded[Folder::Profile.index()] = true;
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
                        live.replace(catalog, &profile.draft);
                        let names = live.metadata.keys().cloned().collect::<Vec<_>>();
                        for name in names {
                            view.load_live_completion_columns(
                                index,
                                name,
                                credentials.clone(),
                                window,
                                cx,
                            );
                        }
                        if let Some((object, db)) = created
                            && view.active == Some(index)
                        {
                            view.reveal_created_object(index, &object, db.as_deref(), window, cx);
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
            self.select_explorer_node(index, NodeKind::Profile);
        }
        cx.notify();
    }

    fn load_live_completion_columns(
        &mut self,
        index: usize,
        database: String,
        credentials: Arc<Credentials>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[index];
        let live = &mut profile.explorer.live;
        let Some(meta) = live.metadata.get_mut(&database) else {
            return;
        };
        if meta.relations.is_empty() {
            return;
        }
        let mut draft = profile.draft.clone();
        draft.set(Field::Database, database.clone());
        let Ok(job) = ColumnJob::start(draft, credentials, live.sqlite_identity) else {
            return;
        };
        let generation = live.generation;
        meta.load = Some(cx.spawn_in(window, async move |view, cx| {
            let result = job.finish().await;
            let _ = view.update_in(cx, |view, _, cx| {
                let profile = &mut view.profiles[index];
                let live = &mut profile.explorer.live;
                if live.generation != generation || !live.ready {
                    return;
                }
                let Some(meta) = live.metadata.get_mut(&database) else {
                    return;
                };
                meta.load = None;
                match result {
                    Ok(columns) => {
                        meta.diagram = Some(std::rc::Rc::new(crate::desktop::tools::Graph::live(
                            &meta.relations,
                            &columns,
                            live.limited,
                        )));
                        for column in columns {
                            if let Some((parent, key)) = column.references {
                                meta.columns.joins.push((
                                    column.namespace.clone(),
                                    column.relation.clone(),
                                    column.name.clone(),
                                    parent,
                                    key,
                                ));
                            }
                            meta.columns
                                .names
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
        database: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let explorer = &mut self.profiles[index].explorer;
        let Some(node) = explorer.live.object_node(object, database) else {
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

    pub(in crate::desktop::workbench) fn assistant_target(
        &self,
        index: usize,
    ) -> Option<crate::desktop::live_catalog::reviewed::Target> {
        let profile = self.profiles.get(index)?;
        let live = &profile.explorer.live;
        if !live.can_create() || self.active != Some(index) {
            return None;
        }
        crate::desktop::live_catalog::reviewed::Target::new(
            &profile.draft,
            live.sqlite_identity?,
            live.generation,
        )
    }

    pub(in crate::desktop::workbench) fn apply_assistant(
        &mut self,
        index: usize,
        review: crate::desktop::live_catalog::reviewed::Review,
        typed: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::desktop::live_catalog::{reviewed::Error, runtime};
        let (Some(target), Some(runtime)) = (self.assistant_target(index), runtime()) else {
            window.show_toast(ToastMessage::error(Error::Denied.message()), cx);
            return;
        };
        let job = runtime.spawn(async move {
            tokio::time::timeout(Duration::from_secs(15), review.apply(target, typed))
                .await
                .unwrap_or(Err(Error::Unknown))
        });
        let live = &mut self.profiles[index].explorer.live;
        live.write = Some(cx.spawn_in(window, async move |view, cx| {
            let result = job.await.unwrap_or(Err(Error::Unknown));
            let _ = view.update_in(cx, |view, window, cx| {
                let live = &mut view.profiles[index].explorer.live;
                live.write = None;
                match result {
                    Ok(()) => {
                        window.show_toast(
                            ToastMessage::success(
                                "SQLite confirmed the change. Reopen any affected grids.",
                            ),
                            cx,
                        );
                        view.refresh_live_catalog(index, window, cx);
                    }
                    Err(e) => {
                        if e == Error::Unknown {
                            live.uncertain = true;
                        }
                        window.show_toast(ToastMessage::error(e.message()), cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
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
        let mut target = profile.draft.clone();
        let mut plan = plan;
        if location::network_sql(target.engine) {
            match source {
                CreationSource::Query(q, _, _) => {
                    target = profile.query_target(q.key)?;
                    if target.query_schema.is_none() {
                        return Err(
                            "Choose the database and schema in the query toolbar before creating an object.",
                        );
                    }
                }
                CreationSource::Designer(_) => {
                    if profile.explorer.live.designer_database.is_none() {
                        return Err("Reopen the designer in a database schema.");
                    }
                    if let Some(db) = &profile.explorer.live.designer_database {
                        if !profile.explorer.live.metadata.contains_key(db) {
                            return Err("Reopen the designer for this database.");
                        }
                        target.set(Field::Database, db.clone());
                    }
                }
                CreationSource::Assistant => {}
            }
            if target.engine != Engine::Mysql {
                let schema = target
                    .query_schema
                    .as_deref()
                    .or_else(|| plan.namespace())
                    .ok_or("Choose a schema in Explorer or the query toolbar first.")?
                    .to_owned();
                if !profile
                    .explorer
                    .live
                    .includes(target.value(Field::Database), &schema)
                {
                    return Err("Select a visible schema before creating an object.");
                }
                plan=plan.in_schema(&schema).map_err(|_|"The SQL and the selected schema do not match. Check both the destination and the view source.")?;
            }
        }
        let reviewed_at = Instant::now();
        let description = format!(
            "{} · {}\n{}",
            profile.draft.value(Field::Name),
            target.endpoint_preview().unwrap_or_default(),
            creation_path(&plan),
        );
        let response = review_plan(
            "Review database creation",
            description,
            Some(self.preferences.sql_preview(plan.sql().to_owned(), cx)),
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
                    CreationSource::Assistant=>view.active==Some(index),
                    CreationSource::Query(source, stamp,revision) => view.query_document(source)
                        .is_some_and(|draft| draft.edit_stamp() == stamp && draft.destination_revision==revision),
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
                view.apply_live_creation(index, target,plan, source, window, cx);
            });
        })
        .detach();
        Ok(())
    }

    pub(in crate::desktop::workbench) fn track_row_change(
        &mut self,
        index: usize,
        job: crate::desktop::live_catalog::mutation::Apply,
        table: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let main = self.main_window;
        let live = &mut self.profiles[index].explorer.live;
        window.show_toast(
            ToastMessage::info("Checking and applying the reviewed rows…"),
            cx,
        );
        live.write = Some(cx.spawn(async move |view, cx| {
            let result = job.finish().await;
            let _ = main.update(cx, |_, w, cx| {
                let _ = view.update(cx, |view, cx| {
                    let p = &mut view.profiles[index];
                    p.explorer.live.write = None;
                    match result {
                        Ok(n) => {
                            p.invalidate_query_results();
                            let noun = if n == 1 { "row" } else { "rows" };
                            w.show_toast(
                                ToastMessage::success(format!("Committed {n} {noun} in {table}.")),
                                cx,
                            );
                            view.refresh_live_catalog(index, w, cx);
                        }
                        Err(e) => {
                            if e == crate::desktop::live_catalog::mutation::Error::Unknown {
                                p.explorer.live.uncertain = true;
                                p.invalidate_query_results();
                            }
                            w.show_toast(ToastMessage::error(e.message()), cx);
                        }
                    }
                    cx.notify();
                });
            });
        }));
        cx.notify();
    }

    fn apply_live_creation(
        &mut self,
        index: usize,
        target: crate::desktop::profile::ProfileDraft,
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
        let database =
            location::network_sql(target.engine).then(|| target.value(Field::Database).to_owned());
        let job = match CreateJob::start(target, auth.clone(), plan, live.sqlite_identity) {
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
                            view.load_live_catalog(index, auth, false, Some((object,database)), window, cx);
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
            .filter(|row| !row.reference().is_empty())
            .map(|row| format!("{} · {}", row.kind_label(), row.reference()));
        let sessions = row.is_some_and(|r| r.object_kind == Some(Kind::Sessions));
        let snapshot;
        let detail = if sessions && let Some(count) = live.user_sessions {
            snapshot = format!(
                "User sessions visible at last refresh: {count}. Refresh the connection to update this count."
            );
            snapshot.as_str()
        } else if live.write_busy() {
            "Waiting for the database to confirm the change."
        } else if live.uncertain {
            "The last change has an unknown outcome. Reconnect and inspect the target before making another change."
        } else if profile.can_change_rows() {
            "Select a query to read data or review an INSERT, UPDATE or DELETE before applying it."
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
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(detail.to_owned()),
            )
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
            .when(
                self.can_create_live(index) && !location::network_sql(profile.draft.engine),
                |pane| {
                    pane.child(
                        Button::new("live-create-table")
                            .label("Create table…")
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.open_live_table_designer(index, None, None, window, cx)
                            })),
                    )
                },
            )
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
        let database = row.database.clone();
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
                self.open_live_object(index, database, object, window, cx);
                self.tab = Tab::Object;
            } else {
                self.tab = Tab::Overview;
            }
            self.show_workspace(window);
            cx.notify();
        }
    }
}

pub(super) fn live_search_location(connection: &str, engine: Engine, row: &Row) -> String {
    let mut parts = vec![connection];
    if let Some(db) = &row.database
        && row.role != Some(Group::Database)
        && engine != Engine::Mysql
    {
        parts.push(db);
    }
    if !row.location.is_empty() {
        parts.push(&row.location);
    }
    parts.join(" · ")
}

pub(super) fn live_search_icon(row: &Row) -> ExplorerIcon {
    row.icon(ExplorerIcon::FolderClosed)
}

fn creation_path(plan: &CreatePlan) -> String {
    let namespace = plan.namespace().unwrap_or(match plan.engine() {
        Engine::Sqlite => "main",
        Engine::Mysql => "Current database",
        _ => "Default schema",
    });
    format!(
        "{} / {} / {}",
        display_identifier(namespace.to_owned()),
        plan.kind().names().1,
        display_identifier(plan.name().to_owned())
    )
}

#[cfg(test)]
mod placement_tests {
    use super::{CreatePlan, Engine, creation_path};
    #[test]
    fn catalog_blocks_keep_live_identity_and_closed_groups_skip_every_leaf() {
        let mut live = super::LiveExplorer::default();
        let mut visible = vec![];
        live.append_leaves(&mut visible, 15, 5508, false);
        assert!(visible.is_empty());
        live.append_leaves(&mut visible, 15, 5508, true);
        assert_eq!(visible.len(), 5508);
        assert!(
            visible
                .iter()
                .enumerate()
                .all(|(i, node)| *node == live.key(i + 15))
        );
        live.invalidate();
        assert_ne!(visible[0], live.key(15));
        assert!(!live.matches_search_target(visible[0], "missing"));
    }

    #[test]
    fn search_stamp_tracks_visibility_and_generation_but_ignores_display_state() {
        use std::hash::{DefaultHasher, Hasher};
        let stamp = |live: &super::LiveExplorer| {
            let mut hasher = DefaultHasher::new();
            live.hash_search_rows(&mut hasher);
            hasher.finish()
        };
        let mut live = super::LiveExplorer::default();
        let before = stamp(&live);
        live.user_sessions = Some(3);
        assert_eq!(stamp(&live), before);
        live.hidden
            .entry("store".into())
            .or_default()
            .insert("private".into());
        assert_ne!(stamp(&live), before);
        live.invalidate();
        assert_ne!(stamp(&live), before);
    }

    #[test]
    fn review_shows_the_object_group_and_never_guesses_the_login_schema() {
        for (engine, sql, path) in [
            (
                Engine::SqlServer,
                "CREATE TABLE sales.orders (id INT)",
                "sales / Tables / orders",
            ),
            (
                Engine::SqlServer,
                "CREATE TABLE orders (id INT)",
                "Default schema / Tables / orders",
            ),
            (
                Engine::Postgres,
                "CREATE TABLE orders (id INT)",
                "Default schema / Tables / orders",
            ),
            (
                Engine::Mysql,
                "CREATE TABLE orders (id INT)",
                "Current database / Tables / orders",
            ),
            (
                Engine::Sqlite,
                "CREATE VIEW v AS SELECT id FROM orders",
                "main / Views / v",
            ),
        ] {
            assert_eq!(
                creation_path(&CreatePlan::parse(engine, sql).unwrap()),
                path
            );
        }
    }
}

#[cfg(test)]
mod tree_tests {
    use super::{Engine, Kind, Object, Section, sections};

    #[test]
    fn sql_server_prefers_the_matching_schema_and_keeps_system_names_in_the_chooser() {
        let normal = vec!["dbo".to_owned(), "guest".to_owned(), "retail".to_owned()];
        let system = vec!["sys".to_owned(), "db_owner".to_owned()];
        let hidden = super::default_hidden("retail", &normal, &system);
        assert_eq!(hidden.len(), 4);
        assert!(!hidden.contains("retail"));
        assert!(hidden.contains("dbo"));
        let hidden = super::default_hidden("master", &normal[..2], &system);
        assert_eq!(hidden.len(), 3);
        assert!(hidden.contains("guest"));
        assert!(!hidden.contains("dbo"));
    }

    fn example(namespace: &str, kind: Kind, name: &str) -> Object {
        Object {
            namespace: namespace.into(),
            kind,
            name: name.into(),
        }
    }

    #[test]
    fn hidden_catalog_rows_need_no_focus_slots_or_duplicate_references() {
        let mut live = super::LiveExplorer::default();
        let mut draft = crate::desktop::profile::ProfileDraft::default();
        draft.select_engine(Engine::SqlServer);
        let catalog = super::Catalog {
            has_server_groups: true,
            collations: (0..5508).map(|i| format!("collation_{i}")).collect(),
            database: vec![example("dbo", super::Kind::Table, "inventory")],
            ..Default::default()
        };
        live.replace(catalog, &draft);
        let rows: Vec<_> = live.searchable().map(|(_, row)| row).collect();
        assert!(
            rows.iter()
                .all(|row| row.focus.get().is_none() && row.expander_focus.get().is_none())
        );
        let collation = rows
            .iter()
            .find(|row| row.label == "collation_121")
            .unwrap();
        assert!(collation.distinct_reference.is_none());
        assert_eq!(
            collation.qualified_reference(Engine::SqlServer),
            "collation_121"
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.label == "inventory")
                .unwrap()
                .reference(),
            "dbo.inventory"
        );
    }

    #[test]
    fn metadata_follows_schemas_and_stays_local_to_each_database() {
        let first = sections(
            vec![
                example("", Kind::Assembly, "Demo.Types"),
                example("dbo", Kind::Table, "Items"),
                example("", Kind::DatabasePrincipal, "public"),
                example("", Kind::Filegroup, "PRIMARY"),
            ],
            &["dbo".into(), "Database Objects".into()],
            None,
        );
        let second = sections(
            vec![example("", Kind::Extension, "plpgsql")],
            &["public".into()],
            None,
        );
        assert_eq!(
            first.keys().collect::<Vec<_>>(),
            [
                &Section::Namespace("Database Objects".into()),
                &Section::Namespace("dbo".into()),
                &Section::DatabaseObjects
            ]
        );
        assert_eq!(
            first[&Section::Namespace("dbo".into())][&Kind::Table],
            [("Items".to_owned(), Kind::Table)]
        );
        assert_eq!(
            first[&Section::DatabaseObjects]
                .keys()
                .copied()
                .collect::<Vec<_>>(),
            [Kind::Assembly, Kind::Filegroup, Kind::DatabasePrincipal]
        );
        assert_eq!(second[&Section::DatabaseObjects].len(), 1);
        assert_eq!(
            second[&Section::DatabaseObjects][&Kind::Extension],
            [("plpgsql".to_owned(), Kind::Extension)]
        );
    }

    #[test]
    fn server_principals_keep_their_kind_and_stay_separate_from_database_principals() {
        let objects = vec![
            example("", Kind::Role, "readers"),
            example("", Kind::Login, "analyst"),
        ];
        let grouped = sections(objects.clone(), &[], Some(Engine::SqlServer));
        let server = &grouped[&Section::Namespace(String::new())];
        assert_eq!(server.len(), 1);
        assert_eq!(
            server[&Kind::Login],
            [
                ("analyst".into(), Kind::Login),
                ("readers".into(), Kind::Role)
            ]
        );
        let other = sections(objects, &[], Some(Engine::Postgres));
        assert_eq!(other[&Section::Namespace(String::new())].len(), 2);
    }

    #[test]
    fn ordinary_namespaces_and_server_categories_do_not_create_a_metadata_folder() {
        for (namespace, kind) in [
            ("main", Kind::Table),
            ("shop", Kind::View),
            ("", Kind::Login),
            ("", Kind::LinkedServer),
            ("app", Kind::Collection),
        ] {
            let groups = sections(vec![example(namespace, kind, "item")], &[], None);
            assert_eq!(groups.len(), 1);
            assert_eq!(
                groups[&Section::Namespace(namespace.into())][&kind],
                [("item".to_owned(), kind)]
            );
        }
    }
}
