use super::{Category, Engine, Folder, MAX_DEMO_TABLES, NodeId, NodeKind, TableId, Workbench};
use crate::desktop::{
    chrome::{menu_command, menu_icon},
    demo::{Action, relational},
    toast::{ToastMessage, ToastWindowExt},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, WindowExt,
        button::ButtonVariants,
        input::{Input, InputState},
        menu::{PopupMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use serde::{Deserialize, Serialize};

pub(super) const MAX_FOLDERS: usize = 8;
pub(super) const TABLES_ROOT: TableLocation = TableLocation::Catalog {
    category: Category::Data,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub(in crate::desktop::workbench) enum TableLocation {
    Folder(usize),
    // Tables is a folder parent. Other catalog values can occur in older saves.
    Catalog { category: Category },
}

impl TableLocation {
    pub(super) fn node(self) -> NodeKind {
        match self {
            Self::Folder(id) => NodeKind::TableFolder(id),
            Self::Catalog { category } => NodeKind::CatalogFolder(category),
        }
    }
}

impl NodeKind {
    pub(super) fn table_destination(self, engine: Engine) -> Option<Option<TableLocation>> {
        if !relational(engine) {
            return None;
        }
        match self {
            Self::TableFolder(id) => Some(Some(TableLocation::Folder(id))),
            Self::Database | Self::Namespace | Self::CatalogFolder(Category::Data) => Some(None),
            _ => None,
        }
    }

    fn folder_destination(self, engine: Engine) -> Option<Option<TableLocation>> {
        self.table_destination(engine)
            .map(|location| Some(location.unwrap_or(TABLES_ROOT)))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(in crate::desktop::workbench) struct TableFolders {
    folders: Vec<TableFolder>,
    placement: [Option<TableLocation>; MAX_DEMO_TABLES + 1],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TableFolder {
    name: String,
    parent: Option<TableLocation>,
}

impl TableFolders {
    pub(in crate::desktop::workbench) fn names(&self) -> impl Iterator<Item = &str> {
        self.folders.iter().map(|folder| folder.name.as_str())
    }

    pub(super) fn parent(&self, id: usize) -> Option<TableLocation> {
        self.folders.get(id).and_then(|folder| folder.parent)
    }

    pub(super) fn name(&self, id: usize) -> Option<&str> {
        self.folders.get(id).map(|folder| folder.name.as_str())
    }

    pub(super) fn location(&self, table: TableId) -> Option<TableLocation> {
        self.placement.get(table.0).copied().flatten()
    }

    pub(super) fn tables_at(
        &self,
        location: Option<TableLocation>,
        tables: usize,
    ) -> impl Iterator<Item = NodeKind> + '_ {
        (0..=tables)
            .map(TableId)
            .filter(move |&table| self.location(table) == location)
            .map(table_node)
    }

    pub(super) fn children(
        &self,
        parent: Option<TableLocation>,
    ) -> impl Iterator<Item = usize> + '_ {
        self.folders
            .iter()
            .enumerate()
            .filter_map(move |(id, folder)| (folder.parent == parent).then_some(id))
    }

    pub(super) fn ancestors(
        &self,
        mut location: Option<TableLocation>,
    ) -> impl Iterator<Item = TableLocation> + '_ {
        std::iter::from_fn(move || {
            let current = location?;
            location = match current {
                TableLocation::Folder(id) => self.parent(id),
                TableLocation::Catalog { .. } => None,
            };
            Some(current)
        })
        .take(self.folders.len() + 1)
    }

    fn has_folder_parent(&self, parent: TableLocation) -> bool {
        match parent {
            TableLocation::Folder(id) => self.name(id).is_some(),
            TableLocation::Catalog { .. } => parent == TABLES_ROOT,
        }
    }

    fn can_move_folder(&self, id: usize, parent: Option<TableLocation>) -> bool {
        let Some(folder) = self.folders.get(id) else {
            return false;
        };
        parent != folder.parent
            && parent.is_some_and(|parent| self.has_folder_parent(parent))
            && !self
                .ancestors(parent)
                .any(|ancestor| ancestor == TableLocation::Folder(id))
            && !self.children(parent).any(|sibling| {
                self.folders[sibling]
                    .name
                    .eq_ignore_ascii_case(&folder.name)
            })
    }

    fn add(&mut self, parent: Option<TableLocation>, name: &str) -> Result<usize, &'static str> {
        let parent = parent.or(Some(TABLES_ROOT));
        let name = name.trim();
        if name.is_empty()
            || name.len() > 64
            || name
                .chars()
                .any(|c| c.is_control() || matches!(c, '/' | '\\'))
        {
            return Err("Enter a folder name of up to 64 bytes without slashes.");
        }
        if parent.is_some_and(|location| !self.has_folder_parent(location)) {
            return Err("That folder is no longer available.");
        }
        if self.folders.len() >= MAX_FOLDERS {
            return Err("This demo has reached its folder limit.");
        }
        if self
            .children(parent)
            .any(|id| self.folders[id].name.eq_ignore_ascii_case(name))
        {
            return Err("A folder with that name already exists here.");
        }
        let id = self.folders.len();
        self.folders.push(TableFolder {
            name: name.into(),
            parent,
        });
        Ok(id)
    }

    pub(in crate::desktop::workbench) fn has_location(
        &self,
        location: TableLocation,
        engine: Engine,
    ) -> bool {
        relational(engine)
            && matches!(location, TableLocation::Folder(id) if self.name(id).is_some())
    }

    pub(in crate::desktop::workbench) fn place(
        &mut self,
        table: TableId,
        location: Option<TableLocation>,
    ) {
        self.placement[table.0] = location;
    }

    pub(in crate::desktop::workbench) fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.placement.iter().all(Option::is_none)
    }

    pub(in crate::desktop::workbench) fn validated(
        mut self,
        engine: Engine,
        tables: usize,
    ) -> Self {
        if self.folders.len() > MAX_FOLDERS
            || self.folders.iter().enumerate().any(|(id, folder)| {
                folder
                    .parent
                    .is_some_and(|parent| !self.has_folder_parent(parent))
                    || self
                        .ancestors(folder.parent)
                        .any(|ancestor| ancestor == TableLocation::Folder(id))
                    || folder.name.trim().is_empty()
                    || folder.name.len() > 64
                    || folder.name.chars().any(char::is_control)
            })
        {
            return Self::default();
        }
        // Old workspaces allowed folders beside Tables as well as inside it.
        // Preserve folder IDs, descendants and table assignments when merging roots.
        for id in 0..self.folders.len() {
            if self.folders[id].parent.is_some() {
                continue;
            }
            let name = self.folders[id].name.clone();
            let mut candidate = name.clone();
            let mut suffix = 2;
            while self
                .children(Some(TABLES_ROOT))
                .any(|other| self.folders[other].name.eq_ignore_ascii_case(&candidate))
            {
                let tail = format!(" {suffix}");
                let limit = name.floor_char_boundary(64 - tail.len());
                candidate = format!("{}{tail}", &name[..limit]);
                suffix += 1;
            }
            self.folders[id].name = candidate;
            self.folders[id].parent = Some(TABLES_ROOT);
        }
        for (table, location) in self.placement.into_iter().enumerate() {
            if location
                .is_some_and(|location| table > tables || !self.has_location(location, engine))
            {
                self.placement[table] = None;
            }
        }
        self
    }

    pub(super) fn visible_nodes(
        &self,
        root: Option<TableLocation>,
        open: impl Fn(usize) -> bool + Copy,
        tables: usize,
    ) -> Vec<NodeKind> {
        fn append(
            layout: &TableFolders,
            parent: Option<TableLocation>,
            open: impl Fn(usize) -> bool + Copy,
            tables: usize,
            nodes: &mut Vec<NodeKind>,
        ) {
            for id in layout.children(parent) {
                nodes.push(NodeKind::TableFolder(id));
                if open(id) {
                    let folder = Some(TableLocation::Folder(id));
                    append(layout, folder, open, tables, nodes);
                    nodes.extend(layout.tables_at(folder, tables));
                }
            }
        }
        let mut nodes = Vec::new();
        append(self, root, open, tables, &mut nodes);
        nodes
    }

    fn folder_path(&self, id: usize, namespace: &str, engine: Engine) -> String {
        let mut parts = self
            .ancestors(Some(TableLocation::Folder(id)))
            .filter_map(|location| match location {
                TableLocation::Folder(id) => self.name(id),
                TableLocation::Catalog { category } => Some(category.name(engine)),
            })
            .collect::<Vec<_>>();
        parts.push(namespace);
        parts.reverse();
        parts.join(" / ")
    }
}

pub(super) fn table_node(id: TableId) -> NodeKind {
    if id == TableId::DEFAULT {
        NodeKind::Object
    } else {
        NodeKind::DemoTable(id)
    }
}

pub(super) fn table_id(kind: NodeKind) -> Option<TableId> {
    match kind {
        NodeKind::Object => Some(TableId::DEFAULT),
        NodeKind::DemoTable(id) => Some(id),
        _ => None,
    }
}

#[derive(Clone)]
pub(super) struct TableDrag {
    pub(super) source: NodeId,
    pub(super) name: SharedString,
}

impl super::WorkspaceProfile {
    pub(in crate::desktop::workbench) fn table_destination_path(
        &self,
        location: Option<TableLocation>,
    ) -> String {
        let namespace = self.catalog_namespace_name();
        let engine = self.draft.engine;
        match location {
            Some(TableLocation::Folder(id)) => {
                self.table_folders[engine as usize].folder_path(id, namespace, engine)
            }
            _ => format!("{namespace} / Tables"),
        }
    }
}

impl Workbench {
    pub(super) fn table_folder_menu(
        mut menu: PopupMenu,
        view: &WeakEntity<Self>,
        node: NodeId,
        engine: Engine,
        cx: &App,
    ) -> PopupMenu {
        let location = node.kind.table_destination(engine).flatten();
        let parent = node.kind.folder_destination(engine).flatten();
        let workbench = view.clone();
        menu = menu.item(
            PopupMenuItem::new("New Table Folder…")
                .icon(super::ExplorerIcon::FolderClosed.menu_glyph(cx.theme().mode.is_dark()))
                .on_click(move |_, window, cx| {
                    let _ = workbench.update(cx, |view, cx| {
                        view.table_folder_dialog(node.profile, engine, parent, window, cx)
                    });
                }),
        );
        if matches!(
            node.kind,
            NodeKind::Namespace
                | NodeKind::CatalogFolder(Category::Data)
                | NodeKind::TableFolder(_)
        ) && view.upgrade().is_some_and(|owner| {
            Action::Create.allowed_for(&owner.read(cx).profiles[node.profile].draft)
        }) {
            let workbench = view.clone();
            menu = menu.item(
                menu_command(
                    IconName::Table,
                    if location.is_some() {
                        "Create table here…"
                    } else {
                        "Create table…"
                    },
                )
                .on_click(move |_, window, cx| {
                    let _ = workbench.update(cx, |view, cx| {
                        if view.profiles.get(node.profile).is_some_and(|profile| {
                            profile.draft.engine == engine
                                && !profile.draft.live
                                && location.is_none_or(|location| {
                                    profile.table_folders[engine as usize]
                                        .has_location(location, engine)
                                })
                        }) {
                            view.open_tool_at(
                                node.profile,
                                Action::Create,
                                super::super::ToolSource::TableFolder(location),
                                window,
                                cx,
                            );
                        }
                    });
                }),
            );
        }
        menu
    }

    fn table_folder_dialog(
        &mut self,
        index: usize,
        engine: Engine,
        parent: Option<TableLocation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = self.profiles[index].table_destination_path(parent);
        let owner = cx.weak_entity();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Folder name")
                .validate(|name, _| name.len() <= 64)
        });
        let focus = input.read(cx).focus_handle(cx);
        let error = cx.new(|_| None::<&'static str>);
        crate::desktop::dialog::open(window, cx, move |dialog, _, cx| {
            let field = input.clone();
            let input = input.clone();
            let owner = owner.clone();
            let error = error.clone();
            let status = error.clone();
            let apply = move |window: &mut Window, cx: &mut App| {
                let name = input.read(cx).value().to_string();
                let result = owner.update(cx, |view, cx| {
                    let profile = view
                        .profiles
                        .get_mut(index)
                        .filter(|profile| {
                            !profile.draft.live
                                && profile.draft.engine == engine
                                && relational(engine)
                        })
                        .ok_or("The demo connection changed.")?;
                    let id = profile.table_folders[engine as usize].add(parent, &name)?;
                    expand_table_folder_path(profile, parent);
                    view.select_explorer_node(index, NodeKind::TableFolder(id));
                    view.persist_session(window, cx);
                    cx.notify();
                    Ok(())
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
                .title("New Table Folder")
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(path.clone()),
                )
                .child(Input::new(&field).aria_label("Folder name"))
                .children(
                    status
                        .read(cx)
                        .iter()
                        .map(|message| div().text_color(cx.theme().danger).child(*message)),
                )
                .on_ok(move |_, window, cx| {
                    apply(window, cx);
                    false
                })
                .footer(
                    crate::desktop::dialog::actions()
                        .child(
                            crate::desktop::dialog::action_button("cancel-table-folder")
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            crate::desktop::dialog::action_button("create-table-folder")
                                .primary()
                                .label("Create")
                                .accessibility_label("Create Folder")
                                .on_click(move |_, window, cx| click(window, cx)),
                        ),
                )
        });
        focus.focus(window, cx);
    }

    pub(super) fn can_drop_table(&self, drag: &TableDrag, target: NodeId) -> bool {
        if (drag.source.profile, drag.source.engine) != (target.profile, target.engine) {
            return false;
        }
        self.profiles.get(target.profile).is_some_and(|profile| {
            let engine = profile.draft.engine;
            let layout = &profile.table_folders[engine as usize];
            let Some(destination) = target.kind.table_destination(engine) else {
                return false;
            };
            if profile.draft.live
                || target.engine != Some(engine)
                || !profile.draft.catalog_scope.includes_default()
                || destination.is_some_and(|location| !layout.has_location(location, engine))
            {
                return false;
            }
            if let NodeKind::TableFolder(id) = drag.source.kind {
                let parent = target.kind.folder_destination(engine).flatten();
                layout.name(id) == Some(drag.name.as_str()) && layout.can_move_folder(id, parent)
            } else {
                table_id(drag.source.kind).is_some_and(|table| {
                    table.0 <= profile.tables[engine as usize].len()
                        && profile.table_name(table) == drag.name.as_str()
                        && layout.location(table) != destination
                })
            }
        })
    }

    pub(super) fn move_table_menu(
        menu: PopupMenu,
        view: &WeakEntity<Self>,
        source: NodeId,
        name: &str,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let drag = TableDrag {
            source,
            name: name.to_owned().into(),
        };
        let Some(owner) = view.upgrade() else {
            return menu;
        };
        let choices = owner.read(cx).table_move_choices(&drag);
        let workbench = view.clone();
        menu.when(!choices.is_empty(), |menu| {
            menu.submenu_with_icon(
                Some(menu_icon(IconName::FolderOpen)),
                "Move to Folder",
                window,
                cx,
                move |mut menu, _, _| {
                    for (target, label) in &choices {
                        let target = *target;
                        let workbench = workbench.clone();
                        let drag = drag.clone();
                        menu = menu.item(PopupMenuItem::new(label.clone()).on_click(
                            move |_, window, cx| {
                                let _ = workbench.update(cx, |view, cx| {
                                    view.drop_table(&drag, target, window, cx)
                                });
                            },
                        ));
                    }
                    menu
                },
            )
        })
    }

    fn table_move_choices(&self, drag: &TableDrag) -> Vec<(NodeId, String)> {
        let source = drag.source;
        let profile = &self.profiles[source.profile];
        let engine = profile.draft.engine;
        let namespace = profile.catalog_namespace_name();
        let layout = &profile.table_folders[engine as usize];
        std::iter::once((
            NodeKind::CatalogFolder(Category::Data),
            format!("{namespace} / Tables"),
        ))
        .chain((0..layout.folders.len()).map(|id| {
            (
                NodeKind::TableFolder(id),
                layout.folder_path(id, namespace, engine),
            )
        }))
        .map(|(kind, label)| (NodeId::new(source.profile, kind, engine), label))
        .filter(|(target, _)| self.can_drop_table(drag, *target))
        .collect()
    }

    pub(super) fn drop_table(
        &mut self,
        drag: &TableDrag,
        target: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_drop_table(drag, target) {
            return;
        }
        let profile = &mut self.profiles[target.profile];
        let engine = profile.draft.engine;
        let location = target.kind.table_destination(engine).flatten();
        let parent = target.kind.folder_destination(engine).flatten();
        let layout = &profile.table_folders[engine as usize];
        let label = match location {
            Some(TableLocation::Folder(id)) => layout.name(id).unwrap_or("Table Folder"),
            Some(TableLocation::Catalog { category }) => category.name(engine),
            None => Category::Data.name(engine),
        }
        .to_owned();
        let layout = &mut profile.table_folders[engine as usize];
        let reveal = match drag.source.kind {
            NodeKind::TableFolder(id) => {
                // A designer already open in this subtree follows the folder ID.
                let namespace = profile.catalog_namespace_name().to_owned();
                let layout = &mut profile.table_folders[engine as usize];
                let design = if let Some(super::super::Tool::Review(Action::Create, review)) =
                    &profile.tool
                    && let Some(path) = review.read(cx).destination()
                {
                    (0..layout.folders.len())
                        .find(|&folder| layout.folder_path(folder, &namespace, engine) == path)
                        .map(|folder| (review, folder))
                } else {
                    None
                };
                layout.folders[id].parent = parent;
                if let Some((review, folder)) = design {
                    let path = layout.folder_path(folder, &namespace, engine);
                    review.update(cx, |view, cx| view.update_destination(path, cx));
                }
                parent
            }
            node => {
                if let Some(table) = table_id(node) {
                    layout.place(table, location);
                }
                location
            }
        };
        expand_table_folder_path(profile, reveal);
        self.select_explorer_node(target.profile, drag.source.kind);
        self.focus_explorer_selection(window, cx);
        self.persist_session(window, cx);
        window.show_toast(
            ToastMessage::success(format!("Moved {} to {label}.", drag.name)),
            cx,
        );
        cx.notify();
    }
}

pub(super) fn expand_table_folder_path(
    profile: &mut super::super::WorkspaceProfile,
    location: Option<TableLocation>,
) {
    for folder in [Folder::Profile, Folder::Database, Folder::Namespace] {
        profile.explorer.expanded[folder.index()] = true;
    }
    if location.is_none() {
        profile.explorer.expanded[Folder::Catalog(Category::Data).index()] = true;
    }
    for location in profile.table_folders[profile.draft.engine as usize].ancestors(location) {
        let folder = match location {
            TableLocation::Folder(id) => Folder::Demo(id),
            TableLocation::Catalog { category } => Folder::Catalog(category),
        };
        profile.explorer.expanded[folder.index()] = true;
    }
}

#[cfg(test)]
mod tests {
    use super::{Category, Engine, NodeKind, TABLES_ROOT, TableFolders, TableId, TableLocation};

    #[test]
    fn folders_keep_tables_in_their_visible_target_and_validate_restored_edges() {
        let mut layout = TableFolders::default();
        let orders = layout.add(None, "Orders").unwrap();
        let reports = layout
            .add(Some(TableLocation::Folder(orders)), "Reports")
            .unwrap();
        assert!(layout.add(None, "orders").is_err());
        layout.place(TableId(1), Some(TableLocation::Folder(reports)));
        assert_eq!(
            layout.visible_nodes(Some(TABLES_ROOT), |_| true, 1),
            [
                NodeKind::TableFolder(orders),
                NodeKind::TableFolder(reports),
                NodeKind::DemoTable(TableId(1))
            ]
        );
        assert_eq!(
            layout.visible_nodes(Some(TABLES_ROOT), |_| false, 1),
            [NodeKind::TableFolder(orders)]
        );
        assert_eq!(
            layout
                .clone()
                .validated(Engine::SqlServer, 1)
                .location(TableId(1)),
            Some(TableLocation::Folder(reports))
        );
        let restored = layout.validated(Engine::SqlServer, 0);
        assert_eq!(restored.location(TableId(1)), None);
        assert_eq!(restored.name(reports), Some("Reports"));
    }

    #[test]
    fn allowed_table_drops_follow_each_engines_namespace() {
        for engine in Engine::ALL {
            let enabled = matches!(
                engine,
                Engine::SqlServer | Engine::Postgres | Engine::Mysql | Engine::Sqlite
            );
            for node in [
                NodeKind::Database,
                NodeKind::Namespace,
                NodeKind::CatalogFolder(Category::Data),
                NodeKind::TableFolder(0),
            ] {
                assert_eq!(node.table_destination(engine).is_some(), enabled);
            }
            for node in [
                NodeKind::CatalogFolder(Category::Routines),
                NodeKind::CatalogFolder(Category::Views),
                NodeKind::CatalogFolder(Category::Filegroups),
                NodeKind::DatabaseObjects,
                NodeKind::ServerObjects,
                NodeKind::QueryFiles,
                NodeKind::Object,
            ] {
                assert_eq!(node.table_destination(engine), None);
            }
        }
    }

    #[test]
    fn legacy_catalog_placements_return_to_tables_without_losing_folders() {
        let mut layout = TableFolders::default();
        let folder = layout.add(None, "Practice").unwrap();
        layout.place(
            TableId::DEFAULT,
            Some(TableLocation::Catalog {
                category: Category::Routines,
            }),
        );
        layout.place(TableId(1), Some(TableLocation::Folder(folder)));
        let restored = layout.validated(Engine::SqlServer, 1);
        assert_eq!(restored.tables_at(None, 1).next(), Some(NodeKind::Object));
        assert_eq!(
            restored.location(TableId(1)),
            Some(TableLocation::Folder(folder))
        );
    }

    #[test]
    fn moving_folders_preserves_children_and_rejects_cycles_and_duplicate_names() {
        let mut layout = TableFolders::default();
        let source = layout.add(None, "Source").unwrap();
        let child = layout
            .add(Some(TableLocation::Folder(source)), "Reports")
            .unwrap();
        let target = layout.add(None, "Archive").unwrap();
        let duplicate = layout
            .add(Some(TableLocation::Folder(target)), "Reports")
            .unwrap();
        assert!(!layout.can_move_folder(source, Some(TableLocation::Folder(source))));
        assert!(!layout.can_move_folder(source, Some(TableLocation::Folder(child))));
        assert!(!layout.can_move_folder(child, Some(TableLocation::Folder(target))));
        assert!(layout.can_move_folder(source, Some(TableLocation::Folder(target))));
        layout.folders[source].parent = Some(TableLocation::Folder(target));
        layout.place(TableId::DEFAULT, Some(TableLocation::Folder(child)));
        let saved = serde_json::to_value(&layout).unwrap();
        let restored: TableFolders = serde_json::from_value(saved).unwrap();
        let restored = restored.validated(Engine::Postgres, 0);
        assert_eq!(restored.parent(source), Some(TableLocation::Folder(target)));
        assert_eq!(restored.parent(child), Some(TableLocation::Folder(source)));
        assert_eq!(
            restored.parent(duplicate),
            Some(TableLocation::Folder(target))
        );
        assert_eq!(
            restored.location(TableId::DEFAULT),
            Some(TableLocation::Folder(child))
        );
    }

    #[test]
    fn old_roots_merge_under_tables_without_losing_duplicate_names_or_children() {
        let engine = Engine::SqlServer;
        for target in [
            NodeKind::Namespace,
            NodeKind::Database,
            NodeKind::CatalogFolder(Category::Data),
        ] {
            assert_eq!(target.folder_destination(engine), Some(Some(TABLES_ROOT)));
            assert_eq!(target.table_destination(engine), Some(None));
        }
        let mut layout = TableFolders::default();
        let root = layout.add(None, "Practice").unwrap();
        layout.folders[root].parent = None;
        let other = layout.add(Some(TABLES_ROOT), "Practice").unwrap();
        let nested = layout
            .add(Some(TableLocation::Folder(root)), "Reporting")
            .unwrap();
        layout.place(TableId::DEFAULT, Some(TableLocation::Folder(nested)));
        let restored = layout.validated(engine, 0);
        assert_eq!(restored.name(other), Some("Practice"));
        assert_eq!(
            restored.folder_path(nested, "dbo", engine),
            "dbo / Tables / Practice 2 / Reporting"
        );
        assert_eq!(
            restored.visible_nodes(Some(TABLES_ROOT), |_| true, 0),
            [
                NodeKind::TableFolder(root),
                NodeKind::TableFolder(nested),
                NodeKind::Object,
                NodeKind::TableFolder(other)
            ]
        );
        assert!(!restored.can_move_folder(root, None));
        assert!(restored.can_move_folder(nested, Some(TABLES_ROOT)));
    }

    #[test]
    fn existing_numeric_custom_folder_placements_still_load() {
        let saved = serde_json::json!({
            "folders": [{"name": "Practice", "parent": null}],
            "placement": [0, null, null, null, null, null, null, null, null]
        });
        let layout: TableFolders = serde_json::from_value(saved).unwrap();
        let layout = layout.validated(Engine::SqlServer, 0);
        assert_eq!(
            layout.location(TableId::DEFAULT),
            Some(TableLocation::Folder(0))
        );
    }
}
