use super::{
    Branch, Folder, LoadResult, NodeId, NodeKind, TableId, Workbench, WorkspaceProfile,
    branch_rows, catalog,
};
use crate::desktop::{
    chrome::ExplorerIcon,
    profile::{Engine, Field},
};
use gpui_kit::{Context, Window};
use std::path::Path;

pub(in crate::desktop::workbench) struct CatalogItem<'a> {
    pub node: NodeKind,
    pub name: &'a str,
    pub kind: &'static str,
    pub location: String,
    pub reference: String,
    pub icon: Option<ExplorerIcon>,
}

impl WorkspaceProfile {
    pub(super) fn catalog_node_display(
        &self,
        node: NodeKind,
        folder_icon: ExplorerIcon,
    ) -> Option<(&str, Option<ExplorerIcon>)> {
        let engine = self.draft.engine;
        Some(match node {
            NodeKind::Profile => (self.draft.value(Field::Name), None),
            NodeKind::DatabaseObjects => ("Database Objects", Some(ExplorerIcon::DatabaseObjects)),
            NodeKind::ServerObjects => ("Server Objects", Some(ExplorerIcon::ServerObjects)),
            NodeKind::CatalogFolder(category) => (category.name(engine), Some(folder_icon)),
            NodeKind::CatalogItem(category, index) => {
                (*category.items().get(index)?, category.item_icon())
            }
            NodeKind::Namespace => (
                self.catalog_namespace_name(),
                Some(if Self::database_is_namespace(engine) {
                    ExplorerIcon::DatabaseObjects
                } else {
                    ExplorerIcon::Schema
                }),
            ),
            NodeKind::Object => (
                self.default_table_name(),
                Some(match engine {
                    Engine::Mongo => ExplorerIcon::Collection,
                    Engine::Redis => ExplorerIcon::Keyspace,
                    _ => ExplorerIcon::Table,
                }),
            ),
            NodeKind::DemoTable(id) => (
                &self.tables[engine as usize].get(id.0.checked_sub(1)?)?.name,
                Some(ExplorerIcon::Table),
            ),
            _ => return None,
        })
    }

    fn database_is_namespace(engine: Engine) -> bool {
        matches!(engine, Engine::Mysql | Engine::Mongo | Engine::Redis)
    }

    pub(super) fn catalog_namespace_name(&self) -> &str {
        let engine = self.draft.engine;
        if Self::database_is_namespace(engine) {
            self.search_database_name()
        } else {
            catalog::fixture(engine).default_scope()
        }
    }

    fn search_database_name(&self) -> &str {
        let configured = if self.draft.engine == Engine::Sqlite {
            Path::new(self.draft.value(Field::File))
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
        } else {
            self.draft.value(Field::Database)
        };
        if !configured.is_empty() {
            return configured;
        }
        let fixture = catalog::fixture(self.draft.engine);
        if self.draft.engine == Engine::Mysql {
            fixture.default_scope()
        } else {
            fixture.branches[0].name
        }
    }

    pub(in crate::desktop::workbench) fn searchable_catalog(
        &self,
    ) -> impl Iterator<Item = CatalogItem<'_>> {
        let engine = self.draft.engine;
        let has_scope = self.draft.catalog_scope.includes_default();
        // The offline catalog is already in memory. Explorer's loading and
        // disclosure state only controls when its rows are drawn.
        let available = Branch {
            result: Some(LoadResult::Ready),
            ..Branch::default()
        };
        let rows = if self.draft.live {
            vec![NodeKind::Profile, NodeKind::DatabaseObjects]
        } else {
            branch_rows([true; Folder::COUNT], engine, has_scope, &available).collect()
        };
        rows.into_iter()
            .flat_map(move |node| {
                let tables = if node == NodeKind::Object {
                    self.tables[engine as usize].len()
                } else {
                    0
                };
                std::iter::once(node).chain((1..=tables).map(|id| NodeKind::DemoTable(TableId(id))))
            })
            .filter_map(move |node| self.catalog_match(node))
            .chain(self.explorer.live.searchable().map(move |(node, row)| {
                let connection = format!(
                    "{} · {} · {}",
                    self.draft.value(Field::Name),
                    engine.name(),
                    self.search_database_name()
                );
                CatalogItem {
                    node,
                    name: &row.label,
                    kind: row.kind_label(),
                    location: super::live::live_search_location(&connection, row),
                    reference: format!("{}.{}", self.search_database_name(), row.reference),
                    icon: Some(super::live::live_search_icon(row)),
                }
            }))
    }

    fn catalog_match(&self, node: NodeKind) -> Option<CatalogItem<'_>> {
        let engine = self.draft.engine;
        let (mut name, icon) = self.catalog_node_display(node, ExplorerIcon::FolderClosed)?;
        let kind = match node {
            NodeKind::Profile => "Connection",
            NodeKind::DatabaseObjects
                if !Self::database_is_namespace(engine)
                    || !self.draft.catalog_scope.includes_default() =>
            {
                name = self.search_database_name();
                "Database"
            }
            NodeKind::Namespace if Self::database_is_namespace(engine) => "Database",
            NodeKind::Namespace => "Schema",
            NodeKind::Object => match engine {
                Engine::Mongo => "Collection",
                Engine::Redis => "Keyspace",
                _ => "Table",
            },
            NodeKind::DemoTable(_) => "Table",
            NodeKind::CatalogItem(category, _) => category.name(engine),
            _ => "Catalog group",
        };
        let profile = self.draft.value(Field::Name);
        let mut path = vec![profile, engine.name()];
        for parent in node.ancestors().collect::<Vec<_>>().into_iter().rev() {
            if parent == NodeKind::Profile
                || (parent == NodeKind::DatabaseObjects && Self::database_is_namespace(engine))
            {
                continue;
            }
            if parent == NodeKind::DatabaseObjects {
                path.push(self.search_database_name());
            } else if let Some((label, _)) =
                self.catalog_node_display(parent, ExplorerIcon::FolderClosed)
            {
                path.push(label);
            }
        }
        let location = path.join(" · ");
        let reference = if matches!(node, NodeKind::Object | NodeKind::DemoTable(_)) {
            let namespace = self.catalog_namespace_name();
            if Self::database_is_namespace(engine) {
                format!("{namespace}.{name}")
            } else {
                format!("{}.{namespace}.{name}", self.search_database_name())
            }
        } else {
            format!("{location} · {name}")
        };
        Some(CatalogItem {
            node,
            name,
            kind,
            location,
            reference,
            icon,
        })
    }
}

impl NodeKind {
    fn ancestors(self) -> impl Iterator<Item = Self> {
        std::iter::successors(self.parent(), |kind| kind.parent())
    }
}

impl Workbench {
    pub(in crate::desktop::workbench) fn open_search_catalog_item(
        &mut self,
        index: usize,
        node: NodeKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(node, NodeKind::Live(..)) {
            let profile = &mut self.profiles[index];
            let Some(folder) = profile.explorer.live.expand_to(node) else {
                return;
            };
            let leaf = profile
                .explorer
                .live
                .row(node)
                .is_some_and(|row| !row.group());
            profile.explorer.expanded[Folder::Profile.index()] = true;
            profile.explorer.expanded[folder.index()] = true;
            if leaf {
                self.activate_live_node(index, node, window, cx);
            } else {
                self.activate_profile(index, window, cx);
                self.select_explorer_node(index, node);
            }
            self.explorer_open = true;
            self.focus_explorer_selection(window, cx);
            return;
        }
        let profile = &mut self.profiles[index];
        for kind in std::iter::once(node).chain(node.ancestors()) {
            if let Some(folder) = kind.folder() {
                profile.explorer.expanded[folder.index()] = true;
            }
        }
        if matches!(node, NodeKind::Object | NodeKind::DemoTable(_)) {
            self.activate_explorer_node(index, node, window, cx);
            self.scroll_to_explorer_selection();
            return;
        }
        if self.active != Some(index) {
            self.activate_profile(index, window, cx);
            self.tab = self.profiles[index].first_open_tab();
        }
        self.load_open_explorer_branch(index, window, cx);
        self.explorer_open = true;
        self.select_explorer_node(index, node);

        let rows = self.explorer_nodes();
        let engine = self.profiles[index].draft.engine;
        if let Some(visible) = std::iter::once(node)
            .chain(node.ancestors())
            .map(|kind| NodeId::new(index, kind, engine))
            .find(|target| rows.contains(target))
        {
            self.focus_explorer_node(visible, &rows, window, cx);
        }
        cx.notify();
    }

    pub(super) fn reveal_loaded_catalog_selection(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.explorer.selection.current().filter(|node| {
            node.profile == index
                && node
                    .kind
                    .ancestors()
                    .any(|kind| kind == NodeKind::DatabaseObjects)
        }) else {
            return;
        };
        if !self.explorer_open {
            return;
        }
        if target
            .kind
            .ancestors()
            .any(|kind| self.profiles[index].explorer.focus[kind.index()].is_focused(window))
        {
            self.focus_explorer_node(target, &self.explorer_nodes(), window, cx);
        } else {
            self.scroll_to_explorer_selection();
        }
    }
}
