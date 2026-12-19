//! Row actions share the Explorer's focus handle and keyboard bindings.
use super::*;
use crate::desktop::live_catalog::location::{self, Scope};
use live::Group;

const MENU_WIDTH: Pixels = px(266.);
const DATABASE_MENU_WIDTH: Pixels = px(274.);
const NEW_WIDTH: Pixels = px(282.);

// PopupMenu uses rems for both text and item height. Scope those units to the
// Explorer so its menus use 13 pt text and 24 pt rows without resizing the editor.
const EXPLORER_REM: Pixels = px(14.85);
pub(super) struct ExplorerList(pub(super) AnyElement);

impl Element for ExplorerList {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (
            window.with_rem_size(Some(EXPLORER_REM), |w| self.0.request_layout(w, cx)),
            (),
        )
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_rem_size(Some(EXPLORER_REM), |w| {
            self.0.prepaint(w, cx);
        });
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_rem_size(Some(EXPLORER_REM), |w| self.0.paint(w, cx));
    }
}

fn location_actions(
    engine: Engine,
    enabled: bool,
    kind: NodeKind,
    group: Option<Group>,
) -> Vec<Scope> {
    if !enabled || !location::network_sql(engine) {
        return Vec::new();
    }
    match (kind, group) {
        (NodeKind::Live(..), Some(Group::Database)) if has_database_level(engine) => {
            vec![Scope::Schema, Scope::Database]
        }
        (NodeKind::Profile, _) | (NodeKind::Live(..), Some(Group::Database)) => {
            vec![Scope::Database]
        }
        _ => Vec::new(),
    }
}

fn copy_item(label: &'static str, text: String) -> PopupMenuItem {
    PopupMenuItem::new(label).on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
    })
}

impl Workbench {
    pub(super) fn explorer_menu(
        menu: PopupMenu,
        node: NodeId,
        name: &str,
        view: &WeakEntity<Self>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let Some(workbench) = view.upgrade() else {
            return menu;
        };
        workbench.update(cx, |view, cx| {
            let selection = &mut view.explorer.selection;
            let query_root_keeps_group = node.kind == NodeKind::QueryFiles
                && selection.current() == Some(node)
                && selection.group().is_some();
            if !selection.contains(node) && !query_root_keeps_group {
                selection.select(node);
                cx.notify();
            }
        });
        let menu = menu
            .min_w(MENU_WIDTH)
            .accessibility_label(format!("{name} actions"));
        let owner = workbench.read(cx);
        let index = node.profile;
        let profile = &owner.profiles[index];
        let kind = node.kind;
        if let Some(detail) = profile.explorer.details.item(kind) {
            let mut menu = menu.item(copy_item("Copy Name", name.to_owned()));
            if !detail.hint.is_empty() {
                menu = menu.item(copy_item(
                    "Copy Details",
                    format!("{name}  {}", detail.hint),
                ));
            }
            if detail.count.is_some() {
                menu = menu.separator().item(Self::open_list_item());
            }
            return menu;
        }
        let entry = if let NodeKind::QueryEntry(id) = kind {
            let Some(entry) = profile.query_files.entries.get(&id) else {
                return menu;
            };
            Some(entry)
        } else {
            None
        };
        let file = entry.is_some_and(|e| !e.folder) || kind == NodeKind::Query;
        let path = entry.map(|e| e.path.clone()).or_else(|| {
            (kind == NodeKind::Query)
                .then(|| profile.query_draft().file_path().map(Path::to_owned))
                .flatten()
        });
        let query_parent = owner.query_paste_parent(node);
        let row = profile.explorer.live.row(kind);
        let role = row.and_then(|r| r.role);
        let draft = profile.draft.clone();
        let engine = draft.engine;
        let network = draft.live && location::network_sql(engine);
        let visible = network
            && profile.can_read_live()
            && (kind == NodeKind::Profile
                || (role == Some(Group::Database) && has_database_level(engine)));
        let openable = row.is_some_and(|r| r.can_open(profile)) || table_id(kind).is_some() || file;
        let folder = kind.folder().is_some() || role.is_some() || entry.is_some_and(|e| e.folder);
        let single = owner.has_single_query_target(node);
        let rename = entry.is_some()
            || kind
                .rename_action()
                .is_some_and(|edit| edit.allowed(&draft));
        let reference = match kind {
            NodeKind::Query => profile.query_draft().file_reference(engine),
            NodeKind::QueryEntry(_) => path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            NodeKind::Live(..) => {
                row.map_or_else(|| name.to_owned(), |r| r.qualified_reference(engine))
            }
            NodeKind::Object | NodeKind::DemoTable(_) if engine != Engine::Redis => {
                format!("{}.{}", profile.catalog_namespace_name(), name)
            }
            _ => name.to_owned(),
        };
        let copyable = owner.query_item_source(node).is_some()
            || (kind == NodeKind::QueryFiles
                && profile.folder.is_some()
                && owner
                    .explorer
                    .selection
                    .group_at(node)
                    .is_some_and(|members| !members.is_empty()));
        let can_paste = query_parent.is_some() && owner.explorer_clipboard_matches(cx);
        let new = view.clone();
        let mut menu = menu.submenu_with_icon(
            Some(menu_icon(IconName::Plus)),
            "New",
            window,
            cx,
            move |menu, window, cx| Self::new_menu(menu, node, &new, window, cx),
        );
        let clipboard = view.clone();
        let label = name.to_owned();
        menu = menu
            .submenu("Copy/Paste", window, cx, move |menu, _, _| {
                let mut menu = menu.min_w(px(220.));
                if query_parent.is_some() {
                    menu = Self::query_clipboard_menu(menu, node, &clipboard, copyable, can_paste)
                        .separator();
                }
                menu = menu
                    .item(copy_item("Copy Name", label.clone()))
                    .item(copy_item("Copy Path or Reference", reference.clone()));
                if query_parent.is_none() || kind == NodeKind::Query {
                    let paste = clipboard.clone();
                    menu = menu.separator().item(
                        menu_command(IconName::ClipboardPaste, "Paste into Query").on_click(
                            move |_, window, cx| {
                                let _ =
                                    paste.update(cx, |v, cx| v.paste_into_query(index, window, cx));
                            },
                        ),
                    );
                }
                menu
            })
            .item(menu_command(IconName::RefreshCw, "Refresh").action(Box::new(RefreshExplorer)));
        if rename || folder {
            menu = menu.separator().item(
                PopupMenuItem::new("Rename…")
                    .action(Box::new(RenameExplorerItem))
                    .disabled(!single || !rename),
            );
        }
        if role == Some(Group::Database) {
            let view = view.clone();
            let active = workbench.read(cx).profiles[index]
                .explorer
                .live
                .database_color(kind);
            menu = menu.min_w(DATABASE_MENU_WIDTH).submenu(
                "Set Color",
                window,
                cx,
                move |mut menu, _, _| {
                    use crate::desktop::theme::Accent;
                    for (name, color) in [
                        ("Default", None),
                        ("Blue", Some(Accent::Blue)),
                        ("Green", Some(Accent::Green)),
                        ("Orange", Some(Accent::Orange)),
                        ("Purple", Some(Accent::Purple)),
                        ("Red", Some(Accent::Red)),
                    ] {
                        let view = view.clone();
                        menu =
                            menu.item(PopupMenuItem::new(name).checked(active == color).on_click(
                                move |_, _, cx| {
                                    let _ = view.update(cx, |view, cx| {
                                        view.profiles[index]
                                            .explorer
                                            .live
                                            .set_database_color(kind, color);
                                        cx.notify();
                                    });
                                },
                            ));
                    }
                    menu
                },
            );
        }
        if folder && role != Some(Group::Database) {
            menu = menu.separator().item(Self::open_list_item());
        } else if role == Some(Group::Database) {
            menu = menu.separator();
        } else if openable {
            let open = view.clone();
            menu = menu.separator().item(
                PopupMenuItem::new(if file {
                    "Open Query File"
                } else {
                    "Open Object"
                })
                .on_click(move |_, window, cx| {
                    let _ = open.update(cx, |v, cx| {
                        v.activate_explorer_node(index, kind, window, cx)
                    });
                }),
            );
        }
        if query_parent.is_some() {
            return Self::file_menu(menu, node, view, path, cx);
        }
        if !draft.live
            && crate::desktop::demo::relational(engine)
            && (matches!(kind, NodeKind::TableFolder(_)) || table_id(kind).is_some())
        {
            menu = Self::move_table_menu(menu, view, node, name, window, cx);
        }
        if table_id(kind).is_some() && !crate::desktop::demo::relational(engine) {
            menu = Self::tool_menu(menu, index, &draft, &[Action::Add, Action::AddField], view);
        }
        let docs = view.clone();
        let topic = if role == Some(Group::Database) || kind == NodeKind::Database {
            "Choose a query target"
        } else if openable {
            "Columns and rows"
        } else {
            "Connect a database"
        };
        menu = menu.item(
            PopupMenuItem::new("Quick Documentation").on_click(move |_, w, cx| {
                let _ = docs.update(cx, |v, cx| v.open_documentation(Some(topic), w, cx));
            }),
        );
        if visible || role == Some(Group::Schema) || openable {
            let navigation = view.clone();
            let parent = workbench.read(cx).explorer_parent(node);
            menu = menu.submenu("Navigation", window, cx, move |mut menu, _, _| {
                if folder {
                    menu = menu.item(Self::open_list_item());
                }
                if let Some(parent) = parent {
                    let view = navigation.clone();
                    menu = menu.item(PopupMenuItem::new("Go to Parent").on_click(
                        move |_, window, cx| {
                            let _ = view.update(cx, |v, cx| {
                                let rows = v.explorer_nodes();
                                let Some(&target) =
                                    rows.iter().find(|n| n.profile == index && n.kind == parent)
                                else {
                                    return;
                                };
                                v.explorer.selection.select(target);
                                v.focus_explorer_node(target, &rows, window, cx);
                            });
                        },
                    ));
                }
                if visible && role != Some(Group::Database) {
                    let chooser = navigation.clone();
                    menu = menu.item(PopupMenuItem::new("Visible databases…").on_click(
                        move |_, window, cx| {
                            let _ = chooser
                                .update(cx, |v, cx| v.choose_visible(index, None, window, cx));
                        },
                    ));
                }
                menu
            });
        }
        let scripts = view.clone();
        let scripts_title = if crate::desktop::demo::relational(engine) {
            "SQL Scripts"
        } else {
            "Query Files"
        };
        menu = menu
            .separator()
            .submenu(scripts_title, window, cx, move |menu, _, _| {
                let history = scripts.clone();
                menu.min_w(px(230.))
                    .item(
                        menu_command(IconName::FolderOpen, "Open Query File…")
                            .action(Box::new(OpenExplorerQueryFile)),
                    )
                    .item(menu_command(IconName::Clock, "Query History").on_click(
                        move |_, _, cx| {
                            let _ = history.update(cx, |v, cx| v.show_query_history(index, cx));
                        },
                    ))
            });
        if visible && role == Some(Group::Database) {
            let actions = view.clone();
            let database = workbench.read(cx).profiles[index]
                .explorer
                .live
                .row(kind)
                .and_then(|r| r.database.clone());
            menu = menu.submenu("Object Actions", window, cx, move |menu, _, _| {
                let view = actions.clone();
                let db = database.clone();
                menu.item(
                    PopupMenuItem::new("Visible schemas…").on_click(move |_, w, cx| {
                        let _ = view
                            .update(cx, |view, cx| view.choose_visible(index, db.clone(), w, cx));
                    }),
                )
            });
        }
        let tools = view.clone();
        let tools_draft = draft.clone();
        let root = kind == NodeKind::Profile;
        menu = menu.submenu("Tools", window, cx, move |menu, _, _| {
            let mut menu = Self::tool_menu(
                menu.min_w(px(210.)),
                index,
                &tools_draft,
                &[Action::Convert],
                &tools,
            );
            if table_id(kind).is_some() && Action::Seed.allowed_for(&tools_draft) {
                menu = menu.item(Self::demo_table_item(node, engine, Action::Seed, &tools));
            }
            let settings = tools.clone();
            menu.item(
                menu_command(IconName::Settings, "Connection Settings…").on_click(
                    move |_, window, cx| {
                        let _ = settings
                            .update(cx, |v, cx| v.open_profile_editor(Some(index), window, cx));
                    },
                ),
            )
        });
        if Action::Relationships.allowed_for(&draft) {
            let diagram = view.clone();
            menu = menu.submenu("Diagrams", window, cx, move |menu, _, _| {
                let diagram = diagram.clone();
                menu.min_w(px(200.))
                    .item(menu_command(IconName::Link2, "Relationships").on_click(
                        move |_, window, cx| {
                            let _ = diagram
                                .update(cx, |v, cx| v.open_explorer_diagram(node, window, cx));
                        },
                    ))
            });
        }
        if network {
            let diagnostics = view.clone();
            menu = menu
                .separator()
                .submenu("Diagnostics", window, cx, move |menu, _, _| {
                    let owner = diagnostics.clone();
                    menu.item(PopupMenuItem::new("Connection Status").on_click(
                        move |_, window, cx| {
                            let _ = owner.update(cx, |view, cx| {
                                let profile = &view.profiles[index];
                                let (_, title, _) =
                                    profile.explorer.live.state_label(profile.draft.engine);
                                window.show_toast(ToastMessage::info(title), cx);
                            });
                        },
                    ))
                });
        }
        let profile = &workbench.read(cx).profiles[index];
        if root {
            let settings = view.clone();
            menu = menu.separator().item(
                menu_command(IconName::Settings, "Connection Settings…").on_click(
                    move |_, window, cx| {
                        let _ = settings
                            .update(cx, |v, cx| v.open_profile_editor(Some(index), window, cx));
                    },
                ),
            );
            if profile.draft.live && profile.explorer.live.can_disconnect() {
                let owner = view.clone();
                menu = menu.item(menu_command(IconName::Close, "Disconnect").on_click(
                    move |_, window, cx| {
                        let _ =
                            owner.update(cx, |v, cx| v.disconnect_live_catalog(index, window, cx));
                    },
                ));
            }
        } else if kind == NodeKind::Object && Action::Drop.allowed_for(&profile.draft) {
            menu = menu
                .separator()
                .item(Self::demo_table_item(node, engine, Action::Drop, view).danger());
        }
        menu
    }

    fn demo_table_item(
        node: NodeId,
        engine: Engine,
        action: Action,
        owner: &WeakEntity<Self>,
    ) -> PopupMenuItem {
        let owner = owner.clone();
        menu_command(
            crate::desktop::chrome::action_icon(action),
            action.label(engine),
        )
        .on_click(move |_, window, cx| {
            let _ = owner.update(cx, |view, cx| {
                let Some(profile) = view.profiles.get(node.profile) else {
                    return;
                };
                let Some(table) = table_id(node.kind) else {
                    return;
                };
                let target = super::super::tables::TableRef {
                    profile: node.profile,
                    engine,
                    id: table,
                };
                if !profile.has_table(target) || !action.allowed_for(&profile.draft) {
                    return;
                }
                if view.choose_explorer_table(node.profile, table, window, cx) {
                    view.open_tool(node.profile, action, window, cx);
                }
            });
        })
    }

    fn open_list_item() -> PopupMenuItem {
        PopupMenuItem::new("Open the List").action(Box::new(OpenExplorerList))
    }

    fn new_menu(
        menu: PopupMenu,
        node: NodeId,
        view: &WeakEntity<Self>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let Some(workbench) = view.upgrade() else {
            return menu;
        };
        let owner = workbench.read(cx);
        let index = node.profile;
        let kind = node.kind;
        let profile = &owner.profiles[index];
        let draft = &profile.draft;
        let engine = draft.engine;
        let query_parent = owner.query_paste_parent(node);
        let dark = cx.theme().mode.is_dark();
        let mut menu = menu
            .min_w(NEW_WIDTH)
            .item(
                PopupMenuItem::new("Query Console")
                    .icon(ExplorerIcon::Console.menu_glyph(dark))
                    .action(Box::new(OpenQueryConsole)),
            )
            .item(
                PopupMenuItem::new("Query File…")
                    .icon(ExplorerIcon::QueryMenu.menu_glyph(dark))
                    .action(Box::new(NewExplorerQueryFile)),
            );
        if let Some(parent) = query_parent {
            let folder = view.clone();
            return menu.item(
                PopupMenuItem::new("Folder…")
                    .icon(ExplorerIcon::FolderClosed.menu_glyph(cx.theme().mode.is_dark()))
                    .on_click(move |_, window, cx| {
                        let _ = folder.update(cx, |v, cx| {
                            v.query_name_dialog(index, parent, true, window, cx)
                        });
                    }),
            );
        }
        let live = &profile.explorer.live;
        let row = live.row(kind);
        let database = row.and_then(|r| r.database.clone());
        let can_create = owner.can_create_live(index);
        let scopes = location_actions(engine, draft.live, kind, row.and_then(|r| r.role));
        if !scopes.is_empty()
            || !draft.live
            || live
                .table_destination(kind)
                .is_some_and(|target| target.is_some() || !location::network_sql(engine))
        {
            menu = menu.separator();
        }
        for scope in scopes {
            let owner = view.clone();
            let target = database
                .clone()
                .unwrap_or_else(|| draft.value(Field::Database).to_owned());
            let icon = if scope == Scope::Database {
                ExplorerIcon::Database
            } else {
                ExplorerIcon::Schema
            };
            menu = menu.item(
                PopupMenuItem::new(scope.label())
                    .disabled(!can_create)
                    .icon(icon.menu_glyph(cx.theme().mode.is_dark()))
                    .on_click(move |_, window, cx| {
                        let _ = owner.update(cx, |v, cx| {
                            v.new_location(index, target.clone(), scope, window, cx)
                        });
                    }),
            );
        }
        if draft.live
            && let Some(namespace) = live.table_destination(kind)
            && (!location::network_sql(engine) || namespace.is_some() || engine == Engine::Mysql)
        {
            let owner = view.clone();
            let namespace = namespace.map(str::to_owned);
            menu = menu.item(
                menu_command(IconName::Table, "Create table…")
                    .disabled(!can_create)
                    .on_click(move |_, window, cx| {
                        let _ = owner.update(cx, |v, cx| {
                            v.open_live_table_designer(
                                index,
                                database.clone(),
                                namespace.clone(),
                                window,
                                cx,
                            )
                        });
                    }),
            );
        }
        if !draft.live {
            if kind.table_destination(engine).is_some() {
                menu = Self::table_folder_menu(menu, view, node, engine, cx);
            }
            let actions: &[Action] = match kind {
                NodeKind::Profile | NodeKind::Database => &[Action::Namespace, Action::Create],
                NodeKind::Namespace | NodeKind::CatalogFolder(Category::Data)
                    if !crate::desktop::demo::relational(engine) =>
                {
                    &[Action::Create]
                }
                _ => &[],
            };
            menu = Self::tool_menu(menu, index, draft, actions, view);
        }
        let new_source = view.clone();
        menu.separator()
            .submenu("Data Source", window, cx, move |mut menu, _, _| {
                for engine in Engine::ALL {
                    let view = new_source.clone();
                    menu = menu.item(PopupMenuItem::new(engine.name()).on_click(
                        move |_, window, cx| {
                            let entry = if engine == Engine::Sqlite {
                                super::super::ConnectionEntry::Sqlite
                            } else {
                                super::super::ConnectionEntry::Engine(engine)
                            };
                            let _ = view
                                .update(cx, |v, cx| v.show_profile_editor(None, entry, window, cx));
                        },
                    ));
                }
                menu
            })
    }

    fn file_menu(
        mut menu: PopupMenu,
        node: NodeId,
        view: &WeakEntity<Self>,
        path: Option<std::path::PathBuf>,
        cx: &App,
    ) -> PopupMenu {
        let Some(workbench) = view.upgrade() else {
            return menu;
        };
        let owner = workbench.read(cx);
        let index = node.profile;
        let draft = owner.profiles[index].query_draft();
        if node.kind == NodeKind::QueryFiles {
            menu = menu.item(
                menu_command(
                    IconName::FolderOpen,
                    if node.engine.is_some_and(crate::desktop::demo::relational) {
                        "Import SQL File…"
                    } else {
                        "Open Query File…"
                    },
                )
                .action(Box::new(OpenExplorerQueryFile)),
            );
        }
        if cfg!(target_os = "macos")
            && let Some(path) = path
        {
            menu = menu.item(
                menu_command(IconName::FolderOpen, "Show in Finder").on_click(
                    move |_, window, cx| {
                        query::reveal_in_finder(path.clone(), window, cx);
                    },
                ),
            );
        }
        if let Some(label) = owner.query_transfer_label(index, false) {
            menu = menu.item(menu_command(IconName::Undo2, label).action(Box::new(Undo)));
        }
        if let Some(label) = owner.query_transfer_label(index, true) {
            menu = menu.item(menu_command(IconName::Redo2, label).action(Box::new(Redo)));
        }
        if cfg!(target_os = "macos") {
            if node.kind == NodeKind::QueryFiles {
                if draft.last_deleted_query().is_some()
                    && owner.query_transfer_label(index, false) != Some("Undo Delete")
                {
                    menu = menu.item(
                        menu_command(IconName::Undo2, "Undo Delete")
                            .disabled(!draft.can_undo_delete())
                            .action(Box::new(UndoDeleteQueryFile)),
                    );
                }
                if draft.can_redo_delete()
                    && owner.query_transfer_label(index, true) != Some("Redo Delete")
                {
                    menu = menu.item(
                        menu_command(IconName::Redo2, "Redo Delete")
                            .action(Box::new(RedoDeleteQueryFile)),
                    );
                }
            }
            let targets = owner.explorer_trash_targets(node);
            if !targets.is_empty() {
                let label = match targets.as_slice() {
                    [item] if item.folder => "Delete Folder…".to_owned(),
                    [_] => "Delete Query File…".to_owned(),
                    _ => format!("Move {} Items to Trash…", targets.len()),
                };
                menu = menu.separator().item(
                    menu_command(IconName::Trash, label)
                        .danger()
                        .action(Box::new(DeleteExplorerQueryEntry)),
                );
            }
        } else if node.kind == NodeKind::Query && draft.can_delete_query_file() {
            let delete = view.clone();
            menu = menu.separator().item(
                menu_command(IconName::Trash, "Delete Query File…")
                    .danger()
                    .disabled(!owner.has_single_query_target(node))
                    .on_click(move |_, window, cx| {
                        let _ = delete
                            .update(cx, |v, cx| v.confirm_delete_query_file(index, window, cx));
                    }),
            );
        }
        menu
    }
}

#[cfg(test)]
mod tests {
    use super::{Engine, Group, NodeKind, Scope, location_actions};

    #[test]
    fn creation_scopes_only_appear_on_supported_live_roots() {
        let row = NodeKind::Live(1, 2);
        for engine in [Engine::Postgres, Engine::SqlServer, Engine::Mysql] {
            let actions = |allowed, group| location_actions(engine, allowed, row, Some(group));
            assert!(actions(false, Group::Database).is_empty());
            assert!(actions(true, Group::DatabaseObjects).is_empty());
            assert!(actions(true, Group::Category).is_empty());
            assert!(actions(true, Group::Schema).is_empty());
            assert!(actions(true, Group::VirtualViews).is_empty());
            assert!(location_actions(engine, true, row, None).is_empty());
            assert_eq!(
                location_actions(engine, true, NodeKind::Profile, None),
                [Scope::Database]
            );
            assert_eq!(
                actions(true, Group::Database),
                if engine == Engine::Mysql {
                    vec![Scope::Database]
                } else {
                    vec![Scope::Schema, Scope::Database]
                }
            );
        }
        for engine in [Engine::Sqlite, Engine::Redis, Engine::Mongo] {
            assert!(location_actions(engine, true, NodeKind::Profile, None).is_empty());
        }
    }
}
