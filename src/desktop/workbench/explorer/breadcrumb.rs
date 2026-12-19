use super::*;
use crate::desktop::live_catalog::{Kind, display_identifier};
use crate::desktop::theme::breadcrumb_highlights;
use gpui_kit::component::{
    Icon,
    button::{ButtonCustomVariant, ButtonVariants},
};

#[derive(Clone, Copy)]
enum ActionTarget {
    Reveal(NodeKind),
    ShowFilePath,
}

struct Crumb {
    label: String,
    target: Option<ActionTarget>,
    icon: Option<IconName>,
}

impl Crumb {
    fn new(label: impl Into<String>, node: Option<NodeKind>) -> Self {
        Self {
            label: label.into(),
            target: node.map(ActionTarget::Reveal),
            icon: None,
        }
    }
}

fn file_components(path: &Path) -> impl Iterator<Item = &std::ffi::OsStr> + '_ {
    path.components().filter_map(|component| {
        use std::path::Component;
        match component {
            Component::Prefix(_) | Component::Normal(_) | Component::ParentDir => {
                Some(component.as_os_str())
            }
            _ => None,
        }
    })
}

impl Workbench {
    pub(in crate::desktop::workbench) fn workspace_breadcrumb(
        &self,
        index: Option<usize>,
        tab: Tab,
        host: Option<AnyWindowHandle>,
        cx: &Context<Self>,
    ) -> Div {
        let theme = cx.theme();
        let row = div()
            .flex()
            .items_center()
            .gap(px(3.))
            .flex_1()
            .min_w_0()
            .overflow_hidden();
        let Some(index) = index else {
            return row
                .text_color(theme.muted_foreground)
                .child("no connection");
        };
        let mut path = self.breadcrumb_path(index, tab);
        let leaf = path.pop();
        let (hover, pressed) = breadcrumb_highlights(theme.mode);
        let separator = || {
            Icon::new(IconName::ChevronRight)
                .size(px(11.))
                .text_color(theme.muted_foreground)
                .flex_none()
        };
        let render = |position: usize, crumb: Crumb| {
            let color = theme.muted_foreground;
            let background = theme.transparent;
            let content = div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(5.))
                .text_size(px(13.))
                .text_color(color)
                .children(
                    crumb
                        .icon
                        .map(|icon| Icon::new(icon).size(px(14.)).text_color(color)),
                )
                .child(div().min_w_0().truncate().child(crumb.label.clone()));
            let Some(target) = crumb.target else {
                return div()
                    .id(("footer-path-label", position))
                    .flex()
                    .items_center()
                    .min_w_0()
                    .max_w(px(200.))
                    .h(px(22.))
                    .px_1()
                    .rounded(px(4.))
                    .bg(background)
                    .hover(|style| style.bg(hover))
                    .active(|style| style.bg(pressed))
                    .child(content)
                    .into_any_element();
            };
            Button::new(("footer-path", position))
                .compact()
                .h(px(22.))
                .px_1()
                .min_w_0()
                .max_w(px(200.))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .foreground(color)
                        .color(background)
                        .hover(hover)
                        .active(pressed),
                )
                .accessibility_label(crumb.label)
                .child(content)
                .on_click(
                    cx.listener(move |view, _, window, cx| match (target, host) {
                        (ActionTarget::ShowFilePath, _) => {
                            view.show_tab_path(index, tab, window, cx)
                        }
                        (ActionTarget::Reveal(node), None) => {
                            view.reveal_breadcrumb(index, node, window, cx);
                        }
                        (ActionTarget::Reveal(node), Some(host)) => {
                            let workbench = cx.entity();
                            cx.defer(move |cx| {
                                let _ = host.update(cx, |_, window, cx| {
                                    workbench.update(cx, |view, cx| {
                                        view.reveal_breadcrumb(index, node, window, cx);
                                    });
                                    window.activate_window();
                                });
                            });
                        }
                    }),
                )
                .into_any_element()
        };
        let leaf_position = path.len();
        row.children((!path.is_empty()).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(3.))
                .min_w_0()
                .overflow_hidden()
                .children(path.into_iter().enumerate().map(|(position, crumb)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .flex_none()
                        .children((position > 0).then(separator))
                        .child(render(position, crumb))
                }))
        }))
        .children((leaf_position > 0).then(separator))
        .children(leaf.map(|crumb| render(leaf_position, crumb)))
    }

    fn breadcrumb_path(&self, index: usize, tab: Tab) -> Vec<Crumb> {
        let profile = &self.profiles[index];
        let engine = profile.draft.engine;
        let connection = || Crumb::new(profile.draft.value(Field::Name), Some(NodeKind::Profile));
        if tab.is_query() {
            return self.query_breadcrumb(index, tab);
        }
        let mut crumbs = vec![connection()];
        if tab == Tab::Tool {
            crumbs.push(Crumb::new(profile.tab_title(tab).to_lowercase(), None));
        }
        if tab != Tab::Object {
            return crumbs;
        }
        crumbs.insert(0, Crumb::new("Database", Some(NodeKind::Profile)));
        if profile.draft.live {
            if let Some((object, node)) = profile.live_breadcrumb_object() {
                let group = node
                    .and_then(|node| profile.explorer.live.row(node))
                    .map(|row| row.parent);
                if !object.namespace.is_empty() {
                    let namespace = group
                        .and_then(|group| profile.explorer.live.row(group))
                        .map(|row| row.parent);
                    if super::has_database_level(engine)
                        && let Some(db) = namespace
                            .and_then(|schema| profile.explorer.live.row(schema))
                            .map(|row| row.parent)
                        && let Some(row) = profile.explorer.live.row(db)
                    {
                        crumbs.push(Crumb::new(row.label.clone(), Some(db)));
                    }
                    crumbs.push(Crumb::new(
                        display_identifier(object.namespace.clone()),
                        namespace,
                    ));
                }
                crumbs.push(Crumb::new(object.kind.names().1.to_lowercase(), group));
                let mut leaf = Crumb::new(display_identifier(object.name.clone()), node);
                leaf.icon = Some(match object.kind {
                    Kind::Collection => IconName::Braces,
                    Kind::Key => IconName::KeyRound,
                    _ => IconName::Table2,
                });
                crumbs.push(leaf);
            }
        } else if profile.draft.catalog_scope.includes_default() {
            if super::has_database_level(engine) {
                crumbs.push(Crumb::new(
                    profile.search_database_name(),
                    Some(NodeKind::Database),
                ));
            }
            let kind = table_folders::table_node(profile.selected_table);
            crumbs.push(Crumb::new(
                profile.catalog_namespace_name(),
                Some(NodeKind::Namespace),
            ));
            crumbs.push(Crumb::new(
                Category::Data.name(engine).to_lowercase(),
                Some(TABLES_ROOT.node()),
            ));
            let mut folders = Vec::new();
            let mut parent = self.explorer_parent(NodeId::new(index, kind, engine));
            while let Some(NodeKind::TableFolder(id)) = parent {
                let folder = NodeKind::TableFolder(id);
                if let Some(name) = profile.table_folders[engine as usize].name(id) {
                    folders.push(Crumb::new(name, Some(folder)));
                }
                parent = self.explorer_parent(NodeId::new(index, folder, engine));
            }
            crumbs.extend(folders.into_iter().rev());
            let mut leaf = Crumb::new(profile.object_name(), Some(kind));
            leaf.icon = Some(match engine {
                Engine::Mongo => IconName::Braces,
                Engine::Redis => IconName::KeyRound,
                _ => IconName::Table2,
            });
            crumbs.push(leaf);
        }
        crumbs
    }

    fn query_breadcrumb(&self, index: usize, tab: Tab) -> Vec<Crumb> {
        let profile = &self.profiles[index];
        let draft = self
            .query_source(index, tab)
            .and_then(|source| self.query_document(source));
        let file = draft.and_then(|draft| draft.file_path()).or_else(|| {
            if let Tab::QueryFile(id) = tab {
                profile
                    .query_files
                    .entries
                    .get(&id)
                    .map(|entry| entry.path.as_path())
            } else {
                None
            }
        });
        let library_root = profile
            .folder
            .as_ref()
            .map(|folder| folder.path().join("queries"));
        let managed = file
            .zip(library_root.as_ref())
            .and_then(|(file, root)| file.strip_prefix(root).ok());
        let external = file.is_some() && managed.is_none();
        let mut root = if external {
            Crumb::new("files", None)
        } else {
            Crumb::new(profile.draft.value(Field::Name), Some(NodeKind::Profile))
        };
        root.icon = Some(if external {
            IconName::Folder
        } else {
            IconName::Database
        });
        let mut crumbs = vec![root];
        if let Some(parent) = managed.or(file).and_then(Path::parent) {
            let mut path_so_far = library_root.unwrap_or_default();
            crumbs.extend(file_components(parent).map(|name| {
                let node = if external {
                    None
                } else {
                    path_so_far.push(name);
                    profile.query_files.listed().find_map(|(id, entry)| {
                        (entry.folder && entry.path == path_so_far)
                            .then_some(NodeKind::QueryEntry(id))
                    })
                };
                Crumb::new(name.to_string_lossy(), node)
            }));
        }
        let label = file
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| {
                if tab == Tab::HistoryQuery {
                    "query from history".into()
                } else {
                    profile.tab_title(tab)
                }
            });
        let mut leaf = Crumb::new(label, None);
        leaf.icon = Some(IconName::FileCode);
        leaf.target = if external {
            Some(ActionTarget::ShowFilePath)
        } else {
            match tab {
                Tab::Query if profile.query_draft().query_listed() => {
                    let node = file
                        .and_then(|file| {
                            profile.query_files.listed().find_map(|(id, entry)| {
                                (entry.parent.is_some() && entry.path == file)
                                    .then_some(NodeKind::QueryEntry(id))
                            })
                        })
                        .unwrap_or(NodeKind::Query);
                    Some(ActionTarget::Reveal(node))
                }
                Tab::QueryFile(id) => Some(ActionTarget::Reveal(NodeKind::QueryEntry(id))),
                _ => file.map(|_| ActionTarget::ShowFilePath),
            }
        };
        crumbs.push(leaf);
        crumbs
    }

    // Follow the same leaf as the footer, without moving focus out of the editor.
    pub(in crate::desktop::workbench) fn mark_workspace_item(&mut self, index: usize, tab: Tab) {
        if !(tab.is_query() || tab == Tab::Object) {
            return;
        }
        if let Some(ActionTarget::Reveal(kind)) = self
            .breadcrumb_path(index, tab)
            .last()
            .and_then(|leaf| leaf.target)
            && self.sidebar_view.permits(kind)
        {
            self.select_explorer_node(index, kind);
        }
    }

    fn reveal_breadcrumb(
        &mut self,
        index: usize,
        kind: NodeKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.profiles.get(index) else {
            return;
        };
        let engine = profile.draft.engine;
        if !self.sidebar_view.permits(kind) {
            self.sidebar_view = super::super::SidebarView::Explorer;
        }
        self.explorer_open = true;
        let node = if let NodeKind::QueryEntry(id) = kind {
            let node = self.reveal_query_entry_node(index, id);
            self.explorer.selection.select(node);
            node
        } else {
            let node = NodeId::new(index, kind, engine);
            let ancestor_nodes: Vec<_> =
                std::iter::successors(self.explorer_parent(node), |&parent| {
                    self.explorer_parent(NodeId::new(index, parent, engine))
                })
                .collect();
            for parent in ancestor_nodes.into_iter().rev() {
                let parent_node = NodeId::new(index, parent, engine);
                if let Some(folder) = parent.folder() {
                    if !self.profiles[index].explorer.is_open(folder) {
                        self.set_explorer_branch(parent_node, folder, true, window, cx);
                    }
                } else {
                    self.change_live_expansion(parent_node, true, cx);
                }
            }
            self.select_explorer_node(index, kind);
            node
        };
        let rows = self.explorer_nodes();
        if rows.contains(&node) {
            self.focus_explorer_selection(window, cx);
        } else {
            // An offline branch can still be loading. Its completion scrolls to the selection.
            self.focus_explorer_node(
                NodeId::new(index, NodeKind::Profile, engine),
                &rows,
                window,
                cx,
            );
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, file_components};

    #[test]
    fn breadcrumb_keeps_filename_and_folder_case_and_uses_whole_components() {
        let path = Path::new("Monthly Reports/Décembre/Query.SQL");
        assert_eq!(
            file_components(path).collect::<Vec<_>>(),
            ["Monthly Reports", "Décembre", "Query.SQL"]
        );
        assert_eq!(
            file_components(Path::new("queries")).collect::<Vec<_>>(),
            ["queries"]
        );
    }
}
