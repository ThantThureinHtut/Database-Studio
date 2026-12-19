use super::tab_surfaces::SplitAxis;
use super::{CloseDataTab, CloseOtherTabs, ReopenClosedTab, Tab, Workbench, WorkspaceProfile};
use crate::desktop::toast::{ToastMessage, ToastWindowExt};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, WindowExt,
        button::ButtonVariants,
        checkbox::Checkbox,
        kbd::Kbd,
        label::Label,
        menu::{PopupMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};

const TAB_CONTEXT: &str = "DataStudioWorkbench";

actions!(
    datastudio_tabs,
    [
        CloseAllTabs,
        SplitRight,
        SplitMoveRight,
        SplitDown,
        SplitMoveDown,
        DetachTab,
        ShowTabPath,
        ToggleTabBookmark
    ]
);

pub(super) fn init(cx: &mut App) {
    let mac = cfg!(target_os = "macos");
    cx.bind_keys([
        KeyBinding::new(
            if mac { "cmd-k cmd-w" } else { "ctrl-k ctrl-w" },
            CloseAllTabs,
            Some(TAB_CONTEXT),
        ),
        KeyBinding::new(
            if mac { "cmd-\\" } else { "ctrl-\\" },
            SplitRight,
            Some(TAB_CONTEXT),
        ),
        KeyBinding::new(
            if mac {
                "ctrl-cmd-right"
            } else {
                "ctrl-alt-right"
            },
            SplitMoveRight,
            Some(TAB_CONTEXT),
        ),
        KeyBinding::new(
            if mac { "cmd-shift-\\" } else { "ctrl-shift-\\" },
            SplitDown,
            Some(TAB_CONTEXT),
        ),
        KeyBinding::new(
            if mac {
                "ctrl-cmd-down"
            } else {
                "ctrl-alt-down"
            },
            SplitMoveDown,
            Some(TAB_CONTEXT),
        ),
        KeyBinding::new(
            if mac { "cmd-k o" } else { "ctrl-k o" },
            DetachTab,
            Some(TAB_CONTEXT),
        ),
        KeyBinding::new(
            if mac { "cmd-alt-f12" } else { "ctrl-alt-f12" },
            ShowTabPath,
            Some(TAB_CONTEXT),
        ),
        KeyBinding::new(
            if mac { "f11" } else { "ctrl-f11" },
            ToggleTabBookmark,
            Some(TAB_CONTEXT),
        ),
    ]);
}

#[derive(Clone, Copy)]
pub(super) enum TabSelection {
    One,
    Others,
    All,
    Left,
    Right,
}

#[derive(Clone, Copy)]
enum TabPreference {
    ShortTitles,
    Icons,
    CloseButtons,
    PinnedFirst,
}

impl TabPreference {
    const ALL: [Self; 4] = [
        Self::ShortTitles,
        Self::Icons,
        Self::CloseButtons,
        Self::PinnedFirst,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::ShortTitles => "Shorten tab titles",
            Self::Icons => "Show tab icons",
            Self::CloseButtons => "Show close buttons",
            Self::PinnedFirst => "Show pinned tabs first",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct TabSettings {
    pub shorten_titles: bool,
    pub show_icons: bool,
    pub show_close: bool,
    pub pinned_first: bool,
}

impl Default for TabSettings {
    fn default() -> Self {
        Self {
            shorten_titles: false,
            show_icons: true,
            show_close: true,
            pinned_first: true,
        }
    }
}

impl TabSettings {
    fn preference(&mut self, preference: TabPreference) -> &mut bool {
        match preference {
            TabPreference::ShortTitles => &mut self.shorten_titles,
            TabPreference::Icons => &mut self.show_icons,
            TabPreference::CloseButtons => &mut self.show_close,
            TabPreference::PinnedFirst => &mut self.pinned_first,
        }
    }
}

pub(super) fn short_title(title: &str) -> SharedString {
    if title.chars().count() <= 24 {
        return title.to_owned().into();
    }
    let start: String = title.chars().take(16).collect();
    let end: String = title.chars().skip(title.chars().count() - 7).collect();
    format!("{start}…{end}").into()
}

impl WorkspaceProfile {
    pub(super) fn tab_is_open(&self, tab: Tab) -> bool {
        match tab {
            Tab::Object => {
                self.object_open && (!self.draft.live || self.live_object_name().is_some())
            }
            Tab::Query => self.query_open,
            Tab::HistoryQuery => self.history_queries[self.draft.engine as usize].is_some(),
            Tab::QueryFile(id) => self
                .query_files
                .entries
                .get(&id)
                .is_some_and(|entry| entry.open && entry.engine == Some(self.draft.engine)),
            Tab::Tool => self.tool.is_some(),
            Tab::Overview => self.draft.live,
        }
    }

    pub(super) fn tab_is_in_main(&self, tab: Tab) -> bool {
        self.tab_is_open(tab)
            && !self.detached_tabs.contains_key(&tab)
            && self
                .split
                .is_none_or(|split| !split.moved || split.tab != tab)
    }

    pub(super) fn tab_can_move(&self, tab: Tab) -> bool {
        tab.is_query() || (tab == Tab::Object && !self.draft.live)
    }

    pub(super) fn ordered_main_tabs(&self, pinned_first: bool) -> Vec<Tab> {
        let mut tabs: Vec<_> = self
            .tab_order()
            .filter(|&tab| self.tab_is_in_main(tab))
            .collect();
        if pinned_first {
            tabs.sort_by_key(|&tab| !self.pinned_tabs.contains(&tab));
        }
        tabs
    }

    pub(super) fn tabs_to_close(
        &self,
        anchor: Tab,
        selection: TabSelection,
        pinned_first: bool,
    ) -> Vec<Tab> {
        if matches!(selection, TabSelection::One) {
            return self
                .tab_is_open(anchor)
                .then_some(anchor)
                .into_iter()
                .collect();
        }
        let tabs = self.ordered_main_tabs(pinned_first);
        let position = tabs.iter().position(|&tab| tab == anchor);
        tabs.into_iter()
            .enumerate()
            .filter_map(|(index, tab)| {
                let included = match selection {
                    TabSelection::One => false,
                    TabSelection::Others => tab != anchor,
                    TabSelection::All => true,
                    TabSelection::Left => position.is_some_and(|position| index < position),
                    TabSelection::Right => position.is_some_and(|position| index > position),
                };
                (included && !self.pinned_tabs.contains(&tab)).then_some(tab)
            })
            .collect()
    }

    pub(super) fn tab_title(&self, tab: Tab) -> String {
        match tab {
            Tab::Object if self.draft.live => {
                self.live_object_name().unwrap_or("Catalog").to_owned()
            }
            Tab::Object if self.draft.catalog_scope.includes_default() => {
                self.object_name().to_owned()
            }
            Tab::Object => "Catalog".to_owned(),
            Tab::Query => self.query_draft().file_label(self.draft.engine).to_owned(),
            Tab::HistoryQuery => self.history_queries[self.draft.engine as usize]
                .as_ref()
                .filter(|draft| draft.has_file_on_disk())
                .map_or_else(
                    || "Query from History".into(),
                    |draft| draft.file_label(self.draft.engine).to_owned(),
                ),
            Tab::QueryFile(id) => self.query_files.entries.get(&id).map_or_else(
                || "Query file".into(),
                |entry| {
                    let name = entry.name();
                    let duplicate = self.query_files.entries.iter().any(|(other_id, other)| {
                        *other_id != id && other.open && other.name() == name
                    }) || (self.query_open
                        && self.query_draft().file_label(self.draft.engine) == name);
                    if !duplicate {
                        return name;
                    }
                    if let Some(folder) = &self.folder
                        && let Ok(relative) = entry.path.strip_prefix(folder.path().join("queries"))
                    {
                        format!("queries/{}", relative.display())
                    } else {
                        entry.path.display().to_string()
                    }
                },
            ),
            Tab::Tool => self
                .tool
                .as_ref()
                .map(|tool| tool.label(self.draft.engine))
                .unwrap_or_else(|| "Workflow".to_owned()),
            Tab::Overview => "Workspace".to_owned(),
        }
    }

    fn tab_reference(&self, tab: Tab) -> String {
        match tab {
            Tab::Query => self.query_draft().file_reference(self.draft.engine),
            Tab::HistoryQuery => self.history_queries[self.draft.engine as usize]
                .as_ref()
                .map_or_else(
                    || self.tab_title(tab),
                    |draft| draft.file_reference(self.draft.engine),
                ),
            Tab::QueryFile(id) => self.query_files.entries.get(&id).map_or_else(
                || self.tab_title(tab),
                |entry| entry.path.display().to_string(),
            ),
            Tab::Object if self.draft.live => self
                .live_object_reference()
                .unwrap_or_else(|| self.tab_title(tab)),
            Tab::Object if self.draft.catalog_scope.includes_default() => format!(
                "{}.{}",
                crate::desktop::catalog::fixture(self.draft.engine).default_scope(),
                self.object_name()
            ),
            _ => self.tab_title(tab),
        }
    }

    fn open_saved_tab(&mut self, tab: Tab) -> bool {
        match tab {
            Tab::Object if self.draft.live => return false,
            Tab::Object => self.object_open = true,
            Tab::Query => self.query_open = true,
            Tab::QueryFile(id) => {
                let Some(entry) = self.query_files.entries.get_mut(&id) else {
                    return false;
                };
                if entry.draft.is_none() || entry.engine != Some(self.draft.engine) {
                    return false;
                }
                entry.open = true;
            }
            Tab::Tool | Tab::Overview | Tab::HistoryQuery => return false,
        }
        true
    }

    fn tab_order(&self) -> impl Iterator<Item = Tab> + '_ {
        [Tab::Object, Tab::Query, Tab::HistoryQuery]
            .into_iter()
            .chain(
                self.query_files
                    .entries
                    .iter()
                    .filter(|(_, entry)| entry.engine == Some(self.draft.engine))
                    .map(|(id, _)| Tab::QueryFile(*id)),
            )
            .chain([Tab::Tool])
    }
}

fn next_tab_index(tabs: &[Tab], current: Tab, forward: bool) -> Option<usize> {
    let last = tabs.len().checked_sub(1)?;
    let index = tabs.iter().position(|tab| *tab == current);
    Some(match (index, forward) {
        (Some(index), true) if index < last => index + 1,
        (Some(index), false) if index > 0 => index - 1,
        (_, true) => 0,
        (_, false) => last,
    })
}

fn tab_item(
    item: PopupMenuItem,
    view: &WeakEntity<Workbench>,
    apply: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
) -> PopupMenuItem {
    let view = view.clone();
    item.on_click(move |_, window, cx| {
        let _ = view.update(cx, |view, cx| apply(view, window, cx));
    })
}

fn chord_item(label: &'static str, action: impl gpui_kit::Action) -> PopupMenuItem {
    PopupMenuItem::element(move |window, cx| {
        let shortcut = window
            .highest_precedence_binding_for_action_in_context(
                &action,
                KeyContext::parse(TAB_CONTEXT).expect("workbench key context"),
            )
            .map(|binding| {
                binding
                    .keystrokes()
                    .iter()
                    .map(|key| {
                        Kbd::format(&Keystroke {
                            key: key.key().into(),
                            key_char: None,
                            modifiers: *key.modifiers(),
                        })
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            });
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .gap_3()
            .justify_between()
            .items_center()
            .child(div().min_w_0().truncate().child(label))
            .children(shortcut.map(|text| {
                div()
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .text_color(cx.theme().muted_foreground)
                    .child(text)
            }))
    })
    .accessibility_label(label)
}

fn copy_item(label: &str, value: String) -> PopupMenuItem {
    PopupMenuItem::new(label.to_owned()).on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
    })
}

impl Workbench {
    pub(super) fn tab_menu(
        mut menu: PopupMenu,
        index: usize,
        tab: Tab,
        view: &WeakEntity<Self>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let Some(workbench) = view.upgrade() else {
            return menu;
        };
        let workbench = workbench.read(cx);
        let settings = workbench.tab_settings;
        let profile = &workbench.profiles[index];
        let can_move = profile.tab_can_move(tab);
        let pinned = profile.pinned_tabs.contains(&tab);
        let bookmarked = profile.bookmarks.contains(&tab);
        let reference = profile.tab_reference(tab);
        let title = profile.tab_title(tab);
        let file_path = profile
            .query_key(tab)
            .and_then(|key| profile.query_for(key))
            .and_then(|draft| draft.file_path())
            .map(std::path::Path::to_path_buf);
        let file_backed = file_path.is_some();
        let bookmarks: Vec<_> = profile
            .tab_order()
            .filter(|&tab| profile.bookmarks.contains(&tab))
            .map(|tab| (tab, profile.tab_title(tab)))
            .collect();

        menu = menu.accessibility_label("Tab actions").min_w(px(258.));
        for (label, selection, shortcut) in [
            (
                "Close",
                TabSelection::One,
                Some(Box::new(CloseDataTab) as Box<dyn gpui_kit::Action>),
            ),
            (
                "Close Other Tabs",
                TabSelection::Others,
                Some(Box::new(CloseOtherTabs)),
            ),
            ("Close All Tabs", TabSelection::All, None),
            ("Close Tabs to the Left", TabSelection::Left, None),
            ("Close Tabs to the Right", TabSelection::Right, None),
        ] {
            let item = if matches!(selection, TabSelection::All) {
                chord_item(label, CloseAllTabs)
            } else {
                PopupMenuItem::new(label)
            };
            let mut item = item.disabled(
                profile
                    .tabs_to_close(tab, selection, settings.pinned_first)
                    .is_empty(),
            );
            if let Some(shortcut) = shortcut {
                item = item.action(shortcut);
            }
            menu = menu.item(tab_item(item, view, move |view, window, cx| {
                view.close_matching_tabs(index, tab, selection, window, cx);
            }));
        }
        let can_reopen = profile
            .closed_tabs
            .iter()
            .any(|tab| !profile.tab_is_open(*tab));

        menu = menu
            .separator()
            .submenu("Copy Path or Reference", window, cx, move |menu, _, _| {
                menu.item(copy_item(
                    if file_backed {
                        "Absolute Path"
                    } else {
                        "Reference"
                    },
                    reference.clone(),
                ))
                .item(copy_item("Name", title.clone()))
            })
            .separator();
        for (label, axis, moved, icon, shortcut) in [
            (
                "Split Right",
                SplitAxis::Right,
                false,
                Some(IconName::Columns2),
                Box::new(SplitRight) as Box<dyn gpui_kit::Action>,
            ),
            (
                "Split and Move Right",
                SplitAxis::Right,
                true,
                None,
                Box::new(SplitMoveRight),
            ),
            (
                "Split Down",
                SplitAxis::Down,
                false,
                Some(IconName::Rows2),
                Box::new(SplitDown),
            ),
            (
                "Split and Move Down",
                SplitAxis::Down,
                true,
                None,
                Box::new(SplitMoveDown),
            ),
        ] {
            let mut item = PopupMenuItem::new(label)
                .action(shortcut)
                .disabled(!can_move);
            if let Some(icon) = icon {
                item = item.icon(icon);
            }
            menu = menu.item(tab_item(item, view, move |view, window, cx| {
                view.split_tab(index, tab, axis, moved, window, cx);
            }));
        }
        let open_in = view.clone();
        let bookmark_view = view.clone();
        menu.separator()
            .item(tab_item(
                PopupMenuItem::new(if pinned { "Unpin Tab" } else { "Pin Tab" })
                    .icon(IconName::Pin),
                view,
                move |view, _, cx| {
                    let tabs = &mut view.profiles[index].pinned_tabs;
                    if !tabs.remove(&tab) {
                        tabs.insert(tab);
                    }
                    cx.notify();
                },
            ))
            .item(tab_item(
                chord_item("Open Tab in New Window", DetachTab).disabled(!can_move),
                view,
                move |view, window, cx| {
                    view.detach_tab(index, tab, window, cx);
                },
            ))
            .item(tab_item(
                PopupMenuItem::new("Configure Editor Tabs…"),
                view,
                |view, window, cx| {
                    view.configure_tabs(window, cx);
                },
            ))
            .separator()
            .item(tab_item(
                PopupMenuItem::new("Reopen Closed Tab")
                    .action(Box::new(ReopenClosedTab))
                    .disabled(!can_reopen),
                view,
                move |view, window, cx| {
                    view.reopen_closed_tab(index, window, cx);
                },
            ))
            .when(file_backed, |menu| {
                menu.item(tab_item(
                    PopupMenuItem::new("Locate in Explorer"),
                    view,
                    move |view, window, cx| {
                        view.locate_query_in_explorer(index, tab, window, cx);
                    },
                ))
                .item(tab_item(
                    PopupMenuItem::new("Reload from Disk…"),
                    view,
                    move |view, window, cx| {
                        if let Some(source) = view.query_source(index, tab) {
                            view.reload_query_file(source, window, cx);
                        }
                    },
                ))
            })
            .separator()
            .item(tab_item(
                PopupMenuItem::new("Shorten Tab Titles").checked(settings.shorten_titles),
                view,
                |view, _, cx| {
                    view.tab_settings.shorten_titles = !view.tab_settings.shorten_titles;
                    cx.notify();
                },
            ))
            .submenu("Bookmarks", window, cx, move |mut menu, _, _| {
                menu = menu.item(tab_item(
                    PopupMenuItem::new(if bookmarked {
                        "Remove Bookmark"
                    } else {
                        "Add Bookmark"
                    })
                    .action(Box::new(ToggleTabBookmark))
                    .disabled(tab == Tab::Tool),
                    &bookmark_view,
                    move |view, _, cx| view.toggle_bookmark(index, tab, cx),
                ));
                if !bookmarks.is_empty() {
                    menu = menu.separator();
                }
                for (target, title) in &bookmarks {
                    let target = *target;
                    menu = menu.item(tab_item(
                        PopupMenuItem::new(title.clone()),
                        &bookmark_view,
                        move |view, window, cx| {
                            view.reveal_tab(index, target, window, cx);
                        },
                    ));
                }
                menu
            })
            .separator()
            .submenu("Open In", window, cx, move |menu, _, _| {
                menu.item(tab_item(
                    PopupMenuItem::new("Path Popup").action(Box::new(ShowTabPath)),
                    &open_in,
                    move |view, window, cx| {
                        view.show_tab_path(index, tab, window, cx);
                    },
                ))
                .item(tab_item(
                    PopupMenuItem::new("Open in Terminal")
                        .icon(IconName::Terminal)
                        .disabled(!file_backed || !cfg!(target_os = "macos")),
                    &open_in,
                    move |view, window, cx| {
                        view.open_tab_terminal(index, tab, window, cx);
                    },
                ))
                .when_some(
                    file_path.clone().filter(|_| cfg!(target_os = "macos")),
                    |menu, path| {
                        menu.item(
                            PopupMenuItem::new("Show in Finder")
                                .icon(IconName::FolderOpen)
                                .on_click(move |_, window, cx| {
                                    super::query::reveal_in_finder(path.clone(), window, cx);
                                }),
                        )
                    },
                )
            })
    }

    pub(super) fn close_matching_tabs(
        &mut self,
        index: usize,
        tab: Tab,
        selection: TabSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs =
            self.profiles[index].tabs_to_close(tab, selection, self.tab_settings.pinned_first);
        if !tabs.is_empty() {
            self.close_tab_set(index, &tabs, window, cx);
        }
    }

    pub(super) fn reveal_tab(
        &mut self,
        index: usize,
        tab: Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Tab::QueryFile(id) = tab
            && self.profiles[index]
                .query_files
                .entries
                .get(&id)
                .is_some_and(|entry| entry.draft.is_none())
        {
            self.open_managed_query(index, id, window, cx);
            return;
        }
        let profile = &mut self.profiles[index];
        if !profile.tab_is_open(tab) && !profile.open_saved_tab(tab) {
            return;
        }
        self.ensure_tab_data(index, tab, cx);
        self.activate_profile(index, window, cx);
        if tab == Tab::Query {
            self.load_linked_query(index, window, cx);
        }
        self.show_workspace(window);
        if !self.focus_tab_placement(index, tab, window, cx) {
            self.tab = tab;
            self.focus_workspace(window, cx);
        }
        cx.notify();
    }

    pub(super) fn cycle_workspace_tab(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.active else { return };
        let profile = &self.profiles[index];
        let mut tabs = profile.ordered_main_tabs(self.tab_settings.pinned_first);
        let main_count = tabs.len();
        if let Some(split) = profile
            .split
            .filter(|split| split.moved && profile.tab_is_open(split.tab))
        {
            tabs.push(split.tab);
        }
        if tabs.len() < 2 {
            return;
        }
        let current = self.focused_workspace_tab(index, window, cx);
        let Some(position) = next_tab_index(&tabs, current, forward) else {
            return;
        };
        let tab = tabs[position];
        if position < main_count {
            self.tab_scroll.scroll_to_item(position);
            if let Tab::QueryFile(id) = tab {
                self.select_explorer_node(index, super::NodeKind::QueryEntry(id));
            }
        }
        self.reveal_tab(index, tab, window, cx);
    }

    pub(super) fn reopen_closed_tab(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[index];
        while let Some(tab) = profile.closed_tabs.pop() {
            if !profile.tab_is_open(tab) {
                self.reveal_tab(index, tab, window, cx);
                return;
            }
        }
    }

    pub(super) fn toggle_bookmark(&mut self, index: usize, tab: Tab, cx: &mut Context<Self>) {
        if !tab.is_query() && tab != Tab::Object {
            return;
        }
        let bookmarks = &mut self.profiles[index].bookmarks;
        if !bookmarks.remove(&tab) {
            bookmarks.insert(tab);
        }
        cx.notify();
    }

    fn configure_tabs(&self, window: &mut Window, cx: &mut Context<Self>) {
        let workbench = cx.entity();
        // Let the popup restore tab focus before the dialog records where to return.
        window.defer(cx, move |window, cx| {
            crate::desktop::dialog::open(window, cx, move |dialog, _, _| {
                let workbench = workbench.clone();
                dialog
                    .width(px(330.))
                    .centered()
                    .entrance(gpui_kit::component::dialog::DialogEntrance::None)
                    .title("Editor Tabs")
                    .content(move |content, _, cx| {
                        let mut settings = workbench.read(cx).tab_settings;
                        content.child(super::pane().gap_2().children(
                            TabPreference::ALL.into_iter().enumerate().map(
                                |(index, preference)| {
                                    let view = workbench.clone();
                                    Checkbox::new(("editor-tab-setting", index))
                                        .label(preference.label())
                                        .checked(*settings.preference(preference))
                                        .on_change(move |checked: &bool, _, cx| {
                                            view.update(cx, |view, cx| {
                                                *view.tab_settings.preference(preference) =
                                                    *checked;
                                                cx.notify();
                                            });
                                        })
                                },
                            ),
                        ))
                    })
                    .footer(
                        crate::desktop::dialog::action_button("finish-tab-settings")
                            .label("Done")
                            .primary()
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
            })
        });
    }

    pub(super) fn show_tab_path(&self, index: usize, tab: Tab, window: &mut Window, cx: &mut App) {
        if tab == Tab::Overview {
            return;
        }
        let profile = &self.profiles[index];
        let reference = profile.tab_reference(tab);
        let on_disk = profile
            .query_key(tab)
            .and_then(|key| profile.query_for(key))
            .is_some_and(|draft| draft.has_file_on_disk());
        window.defer(cx, move |window, cx| {
            crate::desktop::dialog::open(window, cx, move |dialog, _, _| {
                let reference = reference.clone();
                dialog
                    .width(px(430.))
                    .centered()
                    .entrance(gpui_kit::component::dialog::DialogEntrance::None)
                    .title(if on_disk {
                        "File Path"
                    } else {
                        "Tab Reference"
                    })
                    .content({
                        let reference = reference.clone();
                        move |content, _, cx| {
                            content.child(
                                super::pane()
                                    .p(px(6.))
                                    .rounded(px(6.))
                                    .bg(cx.theme().muted)
                                    .child(Label::new(reference.clone())),
                            )
                        }
                    })
                    .footer(
                        crate::desktop::dialog::action_button("copy-tab-path")
                            .primary()
                            .label("Copy")
                            .on_click(move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(reference.clone()));
                                window.close_dialog(cx);
                            }),
                    )
            })
        });
    }

    fn open_tab_terminal(&self, index: usize, tab: Tab, window: &mut Window, cx: &mut App) {
        if !tab.is_query() || !cfg!(target_os = "macos") {
            return;
        }
        let Some(directory) = self
            .query_source(index, tab)
            .and_then(|source| self.query_document(source))
            .and_then(|query| query.file_path())
            .and_then(|path| path.parent())
        else {
            return;
        };
        let directory = directory.to_owned();
        window
            .spawn(cx, async move |cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        std::process::Command::new("/usr/bin/open")
                            .args(["-a", "Terminal"])
                            .arg(directory)
                            .status()
                    })
                    .await;
                if !result.is_ok_and(|status| status.success()) {
                    let _ = cx.update(|window, cx| {
                        window.show_toast(ToastMessage::error("Could not open Terminal."), cx)
                    });
                }
            })
            .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Tab, next_tab_index, short_title};

    #[test]
    fn tab_navigation_follows_the_visible_order_and_wraps() {
        let tabs = [Tab::Query, Tab::HistoryQuery, Tab::Object];
        assert_eq!(next_tab_index(&tabs, Tab::HistoryQuery, true), Some(2));
        assert_eq!(next_tab_index(&tabs, Tab::HistoryQuery, false), Some(0));
        assert_eq!(next_tab_index(&tabs, Tab::Query, false), Some(2));
        assert_eq!(next_tab_index(&tabs, Tab::Object, true), Some(0));
        assert_eq!(next_tab_index(&tabs, Tab::Overview, false), Some(2));
        assert_eq!(next_tab_index(&[], Tab::Overview, true), None);
    }

    #[test]
    fn shortened_titles_keep_the_extension_and_whole_characters() {
        assert_eq!(short_title("query.sql").as_ref(), "query.sql");
        assert_eq!(
            short_title("ééééééééééééééééfoobar-archive.sql").as_ref(),
            "éééééééééééééééé…ive.sql"
        );
    }
}
