mod matching;
mod placement;

use self::matching::{fold, highlights, rank, terms};
use self::placement::Placement;
use super::super::{NodeKind, explorer::query_file_icon};
use super::{Engine, QueryId, Tab, Workbench, query};
use crate::desktop::{
    chrome::{EngineIcon, ExplorerIcon, hover_hint},
    toast::{ToastMessage, ToastWindowExt},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Selectable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp},
        label::Label,
        list::ListItem,
    },
    prelude::FluentBuilder,
    *,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const ROW_HEIGHT: Pixels = px(28.);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SearchScope {
    #[default]
    All,
    Files,
    Folders,
    Database,
}

impl SearchScope {
    fn includes(self, item: &Item) -> bool {
        match self {
            Self::All => true,
            Self::Files => matches!(item, Item::Console(_) | Item::File(..)),
            Self::Folders => matches!(item, Item::Folder(..)),
            Self::Database => matches!(item, Item::Database(..)),
        }
    }
}

struct PanelDrag(EntityId);

impl Render for PanelDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Item {
    Console(Option<PathBuf>),
    File(QueryId, PathBuf),
    Folder(QueryId, PathBuf),
    Database(NodeKind, String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    profile: usize,
    engine: Engine,
    item: Item,
}

#[derive(PartialEq, Eq)]
struct SearchEntry {
    target: Target,
    name: String,
    kind: &'static str,
    icon: Option<ExplorerIcon>,
    location: String,
    reference: String,
    name_search: String,
    path_search: String,
}

impl SearchEntry {
    fn query(target: Target, name: String, connection: &str, workspace: Option<&Path>) -> Self {
        let (path, kind, icon) = match &target.item {
            Item::File(_, path) => (Some(path.as_path()), "File", query_file_icon(target.engine)),
            Item::Folder(_, path) => (Some(path.as_path()), "Folder", ExplorerIcon::FolderClosed),
            Item::Console(path) => (
                path.as_deref(),
                "Query console",
                query_file_icon(target.engine),
            ),
            Item::Database(..) => unreachable!("Query search target"),
        };
        let location = if let Some(parent) = path.and_then(Path::parent) {
            let folder = workspace
                .and_then(|root| parent.strip_prefix(root).ok())
                .unwrap_or(parent);
            format!("{connection} · {}", folder.display())
        } else {
            format!("{connection} · Query Files")
        };
        let reference = path.map_or_else(
            || format!("{location} · {name}"),
            |path| path.display().to_string(),
        );
        Self::new(target, name, kind, Some(icon), location, reference)
    }

    fn new(
        target: Target,
        name: String,
        kind: &'static str,
        icon: Option<ExplorerIcon>,
        location: String,
        reference: String,
    ) -> Self {
        Self {
            name_search: fold(&name),
            path_search: fold(&format!(
                "{kind} {location} {reference} {}",
                reference.replace(" · ", ".")
            )),
            name,
            kind,
            icon,
            location,
            reference,
            target,
        }
    }
}

struct QuickOpenPicker {
    owner: WeakEntity<Workbench>,
    input: Entity<InputState>,
    entries: Vec<SearchEntry>,
    search: String,
    scope: SearchScope,
    refreshing_files: bool,
    matches: Vec<usize>,
    selected: usize,
    scroll: UniformListScrollHandle,
    drag_grab: Point<Pixels>,
    _input: Subscription,
    _entries: Subscription,
}

impl QuickOpenPicker {
    fn new(owner: &Entity<Workbench>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search files, folders, and database objects")
                .validate(|value, _| value.len() <= 1024)
        });
        let entries = owner.read(cx).quick_open_entries();
        let refreshing_files = owner.read(cx).refreshing_search_files();
        let matches = (0..entries.len()).collect();
        Self {
            owner: owner.downgrade(),
            _input: cx.subscribe_in(&input, window, |picker, _, event, window, cx| match event {
                InputEvent::Change => {
                    picker.search = fold(&picker.input.read(cx).value());
                    picker.filter(None, cx);
                }
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } => {
                    if let Some(&index) = picker.matches.get(picker.selected) {
                        picker.open(picker.entries[index].target.clone(), window, cx);
                    }
                }
                _ => {}
            }),
            _entries: cx.observe(owner, |picker, owner, cx| {
                let view = owner.read(cx);
                let refreshing = view.refreshing_search_files();
                let entries = view.quick_open_entries();
                if picker.refreshing_files != refreshing {
                    picker.refreshing_files = refreshing;
                    cx.notify();
                }
                if entries != picker.entries {
                    let previous = picker
                        .matches
                        .get(picker.selected)
                        .map(|&index| picker.entries[index].target.clone());
                    picker.entries = entries;
                    picker.filter(previous.as_ref(), cx);
                }
            }),
            input,
            entries,
            search: String::new(),
            scope: SearchScope::default(),
            refreshing_files,
            matches,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            drag_grab: Point::default(),
        }
    }

    fn filter(&mut self, previous: Option<&Target>, cx: &mut Context<Self>) {
        let terms: Vec<_> = terms(&self.search).collect();
        let mut ranked: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| self.scope.includes(&entry.target.item))
            .filter_map(|(index, entry)| {
                Some((rank(&entry.name_search, &entry.path_search, &terms)?, index))
            })
            .collect();
        ranked.sort_unstable();
        self.matches = ranked.into_iter().map(|(_, index)| index).collect();
        let preserved = previous.and_then(|target| {
            self.matches
                .iter()
                .position(|&index| &self.entries[index].target == target)
        });
        self.selected = preserved.unwrap_or(0);
        if !self.matches.is_empty() {
            self.scroll.scroll_to_item(
                self.selected,
                if preserved.is_some() {
                    ScrollStrategy::Nearest
                } else {
                    ScrollStrategy::Top
                },
            );
        }
        cx.notify();
    }

    fn open(&self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(target.item, Item::File(..) | Item::Folder(..))
            && self.owner.upgrade().is_some_and(|owner| {
                owner
                    .read(cx)
                    .profiles
                    .get(target.profile)
                    .is_some_and(|profile| profile.query_files.refreshing())
            })
        {
            return;
        }
        let owner = self.owner.clone();
        window.close_dialog(cx);
        window.on_next_frame(move |window, cx| {
            let _ = owner.update(cx, |view, cx| view.open_picker_target(target, window, cx));
        });
    }

    fn move_selection(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        }) {
            return;
        }
        cx.stop_propagation();
        let len = self.matches.len();
        if len > 0 {
            self.selected = if down {
                (self.selected + 1) % len
            } else {
                (self.selected + len - 1) % len
            };
            self.scroll
                .scroll_to_item(self.selected, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn placement(&self, window: &Window, cx: &App) -> Placement {
        let origin = self
            .owner
            .upgrade()
            .and_then(|view| view.read(cx).quick_open_origin);
        Placement::for_window(window, cx, origin)
    }

    fn set_position(
        &self,
        origin: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = self.owner.update(cx, |view, _| {
            let changed = view.quick_open_origin != origin;
            view.quick_open_origin = origin;
            changed
        });
        if matches!(changed, Ok(true)) {
            // The dialog's position is computed outside the picker's render tree.
            window.refresh();
        }
    }

    fn drag_to(&self, pointer: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let placement = Placement::for_window(window, cx, Some(pointer - self.drag_grab));
        self.set_position(Some(placement.bounds.origin), window, cx);
    }

    fn focus_search(&self, window: &mut Window, cx: &mut App) {
        self.input.read(cx).focus_handle(cx).focus(window, cx);
    }

    fn header(&self, cx: &Context<Self>) -> Div {
        let owner = cx.weak_entity();
        div()
            .flex()
            .h(px(38.))
            .px_2()
            .items_center()
            .gap_1()
            .flex_shrink_0()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().title_bar)
            .child(
                div()
                    .id("quick-open-drag-handle")
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .cursor(CursorStyle::OpenHand)
                    .child(
                        Icon::new(IconName::Grip)
                            .size(px(15.))
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Quick Open"),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|picker, event: &MouseDownEvent, window, cx| {
                            picker.drag_grab =
                                event.position - picker.placement(window, cx).bounds.origin;
                        }),
                    )
                    .on_drag(PanelDrag(cx.entity_id()), move |drag, _, window, cx| {
                        let _ = owner.update(cx, |picker, cx| {
                            picker.drag_to(window.mouse_position(), window, cx)
                        });
                        let id = drag.0;
                        cx.new(|_| PanelDrag(id))
                    })
                    .on_drag_move(cx.listener(
                        |picker, event: &DragMoveEvent<PanelDrag>, window, cx| {
                            if event.drag(cx).0 == cx.entity_id() {
                                picker.drag_to(event.event.position, window, cx);
                            }
                        },
                    )),
            )
            .child(
                Button::new("reset-quick-open-position")
                    .ghost()
                    .small()
                    .icon(IconName::LocateFixed)
                    .label("Reset position")
                    .on_click(cx.listener(|picker, _, window, cx| {
                        picker.set_position(None, window, cx);
                        picker.focus_search(window, cx);
                    })),
            )
            .child(
                Button::new("close-quick-open")
                    .ghost()
                    .small()
                    .label("Esc")
                    .accessibility_label("Close Quick Open")
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
    }

    fn scope_controls(&self, cx: &Context<Self>) -> Div {
        div().flex().items_center().gap_1().children(
            [
                (SearchScope::All, "All items"),
                (SearchScope::Files, "Files"),
                (SearchScope::Folders, "Folders"),
                (SearchScope::Database, "Database"),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (scope, label))| {
                let selected = self.scope == scope;
                Button::new(("quick-open-scope", index))
                    .ghost()
                    .small()
                    .label(label)
                    .selected(selected)
                    .toggled(selected)
                    .on_click(cx.listener(move |picker, _, window, cx| {
                        if picker.scope != scope {
                            picker.scope = scope;
                            picker.filter(None, cx);
                        }
                        picker.focus_search(window, cx);
                    }))
            }),
        )
    }

    fn row(&self, row: usize, cx: &Context<Self>) -> ListItem {
        let entry = &self.entries[self.matches[row]];
        let target = entry.target.clone();
        let selected = row == self.selected;
        let icon = entry.icon.map_or_else(
            || EngineIcon(target.engine).into_any_element(),
            |icon| icon.glyph(cx.theme().mode.is_dark(), selected),
        );
        let terms: Vec<_> = terms(&self.search).collect();
        let highlight = HighlightStyle {
            color: Some(cx.theme().info),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        let ranges = highlights(&entry.name, &entry.name_search, &terms);
        let name = StyledText::new(entry.name.clone())
            .with_highlights(ranges.into_iter().map(|range| (range, highlight)));
        hover_hint(
            ListItem::new(("quick-open-match", row))
                .role(Role::ListItem)
                .accessibility_label(format!(
                    "{}, {}, {}",
                    entry.kind, entry.name, entry.location
                ))
                .selected(selected)
                .aria_selected(selected)
                .rounded(px(4.))
                .px_2()
                .py_0()
                .w_full()
                .h(ROW_HEIGHT)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(icon)
                        .child(div().min_w_0().truncate().text_sm().child(name))
                        .child(
                            div()
                                .min_w_0()
                                .max_w(relative(0.56))
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(entry.location.clone()),
                        ),
                )
                .on_click(cx.listener(move |picker, _, window, cx| {
                    picker.open(target.clone(), window, cx);
                })),
            entry.reference.clone(),
            None,
        )
    }
}

impl Render for QuickOpenPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input_focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        let selected_path = self
            .matches
            .get(self.selected)
            .map(|&index| self.entries[index].reference.clone());
        let refreshing = self.refreshing_files && self.scope != SearchScope::Database;
        let show_keys =
            !refreshing && selected_path.is_some() && window.viewport_size().width >= px(480.);
        div()
            .id("quick-open-picker")
            .role(Role::Group)
            .aria_label("Quick Open")
            .aria_description("Drag the header to move Quick Open inside this window.")
            // The input's own actions normally handle these keys first.
            .capture_action(cx.listener(|picker, _: &MoveUp, window, cx| {
                picker.move_selection(false, window, cx);
            }))
            .capture_action(cx.listener(|picker, _: &MoveDown, window, cx| {
                picker.move_selection(true, window, cx);
            }))
            .capture_action(cx.listener(|_, _: &Escape, window, cx| {
                cx.stop_propagation();
                window.close_dialog(cx);
            }))
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .rounded(cx.theme().radius_lg)
            .child(self.header(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .px_2()
                    .py_2()
                    .gap_2()
                    .child(
                        Input::new(&self.input)
                            .aria_label("Search workspace")
                            .focus_bordered(false)
                            .border_color(if input_focused {
                                cx.theme().primary
                            } else {
                                cx.theme().border
                            })
                            .prefix(
                                Icon::new(IconName::Search).text_color(cx.theme().muted_foreground),
                            ),
                    )
                    .child(self.scope_controls(cx)),
            )
            .when(self.matches.is_empty(), |view| {
                view.child(
                    div().flex_1().min_h_0().px_4().py_2().child(
                        Label::new(if refreshing {
                            "Looking for workspace files…"
                        } else {
                            "No items match this search"
                        })
                        .text_color(cx.theme().muted_foreground),
                    ),
                )
            })
            .when(!self.matches.is_empty(), |view| {
                view.child(
                    div()
                        .id("quick-open-list")
                        .role(Role::List)
                        .flex_1()
                        .min_h_0()
                        .px_2()
                        .aria_label("Search results")
                        .child(
                            uniform_list(
                                "quick-open-matches",
                                self.matches.len(),
                                cx.processor(|picker, range: std::ops::Range<usize>, _, cx| {
                                    range.map(|row| picker.row(row, cx)).collect()
                                }),
                            )
                            .size_full()
                            .track_scroll(&self.scroll),
                        ),
                )
            })
            .child(
                div()
                    .h(px(29.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .when_some(
                        if refreshing {
                            Some("Refreshing workspace files…".into())
                        } else {
                            selected_path
                        },
                        |footer, path| {
                            footer.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_ellipsis_middle()
                                    .child(path),
                            )
                        },
                    )
                    .when(show_keys, |footer| {
                        footer.child(div().flex_shrink_0().child("↑ ↓ Select    ↵ Open"))
                    }),
            )
    }
}

impl Workbench {
    pub(in crate::desktop::workbench) fn show_quick_open(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let owner = cx.entity();
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                if window.has_active_dialog(cx) {
                    return;
                }
                owner.update(cx, |view, cx| {
                    for index in 0..view.profiles.len() {
                        view.refresh_query_files(index, true, window, cx);
                    }
                });
                let picker = cx.new(|cx| QuickOpenPicker::new(&owner, window, cx));
                let focus = picker.read(cx).input.read(cx).focus_handle(cx);
                window.open_dialog(cx, move |dialog, window, cx| {
                    let placement = picker.read(cx).placement(window, cx);
                    dialog
                        .width(placement.bounds.size.width)
                        .h(placement.bounds.size.height)
                        .min_h_0()
                        .margin_top(placement.top)
                        // Dialog supplies vertical placement and centers its own surface.
                        .relative()
                        .left(placement.horizontal_shift)
                        .p_0()
                        .bg(cx.theme().popover)
                        .shadow_lg()
                        .close_button(false)
                        .entrance(DialogEntrance::None)
                        .on_ok(|_, _, _| false)
                        .child(picker.clone())
                });
                window.on_next_frame(move |window, cx| focus.focus(window, cx));
            });
        });
    }

    fn refreshing_search_files(&self) -> bool {
        self.profiles
            .iter()
            .any(|profile| profile.query_files.refreshing())
    }

    fn quick_open_entries(&self) -> Vec<SearchEntry> {
        let mut names = HashSet::new();
        let duplicates: HashSet<_> = self
            .profiles
            .iter()
            .map(|profile| profile.draft.value(super::Field::Name))
            .filter(|name| !names.insert(*name))
            .collect();
        let mut matches = Vec::new();
        for (index, profile) in self.profiles.iter().enumerate() {
            let engine = profile.draft.engine;
            let name = profile.draft.value(super::Field::Name);
            let duplicate = duplicates.contains(name);
            let connection = if duplicate {
                format!("{name} · {}", engine.name())
            } else {
                name.to_owned()
            };
            let workspace = profile
                .folder
                .as_ref()
                .filter(|_| !duplicate)
                .map(|folder| folder.path());
            let target = |item| Target {
                profile: index,
                engine,
                item,
            };
            let console = profile.query_draft();
            let console_path = console.file_path().filter(|_| console.query_listed());
            for (id, entry) in profile.query_files.listed() {
                let path = entry.path.as_path();
                let item = if entry.folder {
                    Item::Folder(id, path.to_owned())
                } else if console_path != Some(path)
                    && entry.engine.is_none_or(|owner| owner == engine)
                    && query::check_extension(path, engine).is_ok()
                    && !profile.query_files.is_missing(path)
                {
                    Item::File(id, path.to_owned())
                } else {
                    continue;
                };
                matches.push(SearchEntry::query(
                    target(item),
                    entry.name(),
                    &connection,
                    workspace,
                ));
            }
            if console.query_listed()
                && console_path.is_none_or(|path| {
                    query::check_extension(path, engine).is_ok()
                        && !profile.query_files.is_missing(path)
                })
            {
                matches.push(SearchEntry::query(
                    target(Item::Console(console_path.map(Path::to_owned))),
                    console.file_label(engine).to_owned(),
                    &connection,
                    workspace,
                ));
            }
            matches.extend(profile.searchable_catalog().map(|item| {
                SearchEntry::new(
                    target(Item::Database(item.node, item.name.to_owned())),
                    item.name.to_owned(),
                    item.kind,
                    item.icon,
                    item.location,
                    item.reference,
                )
            }));
        }
        let active = self.active;
        matches.sort_by(|a, b| {
            (
                Some(a.target.profile) != active,
                &a.name_search,
                &a.path_search,
                a.target.profile,
            )
                .cmp(&(
                    Some(b.target.profile) != active,
                    &b.name_search,
                    &b.path_search,
                    b.target.profile,
                ))
        });
        matches
    }

    fn open_picker_target(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self
            .profiles
            .get(target.profile)
            .filter(|profile| profile.draft.engine == target.engine)
        else {
            window.show_toast(
                ToastMessage::error("The connection is no longer available."),
                cx,
            );
            return;
        };

        if let Item::Database(node, ref name) = target.item {
            if profile
                .searchable_catalog()
                .any(|item| item.node == node && item.name == name)
            {
                self.open_search_catalog_item(target.profile, node, window, cx);
            } else {
                window.show_toast(
                    ToastMessage::error("The database object is no longer available."),
                    cx,
                );
            }
            return;
        }

        if self.query_path_change.is_some() {
            window.show_toast(
                ToastMessage::info("Wait for the query file operation to finish."),
                cx,
            );
            return;
        }
        let current = match &target.item {
            Item::Console(path) => {
                let draft = profile.query_draft();
                draft.query_listed()
                    && draft.file_path() == path.as_deref()
                    && path
                        .as_deref()
                        .is_none_or(|path| !profile.query_files.is_missing(path))
            }
            Item::File(id, path) | Item::Folder(id, path) => {
                profile.query_files.listed().any(|(key, entry)| {
                    key == *id
                        && entry.path == *path
                        && entry.folder == matches!(target.item, Item::Folder(..))
                        && entry.engine.is_none_or(|engine| engine == target.engine)
                        && !profile.query_files.is_missing(path)
                })
            }
            Item::Database(..) => unreachable!("Query search target"),
        };
        if !current {
            window.show_toast(
                ToastMessage::error("The selected item moved or is no longer available."),
                cx,
            );
            return;
        }
        let (tab, path) = match target.item {
            Item::Folder(id, _) => {
                self.open_explorer_query_folder(target.profile, id, window, cx);
                return;
            }
            Item::File(id, path) => (Tab::QueryFile(id), path),
            Item::Console(Some(path)) => (Tab::Query, path),
            Item::Console(None) => {
                self.activate_explorer_node(target.profile, NodeKind::Query, window, cx);
                self.scroll_to_explorer_selection();
                return;
            }
            Item::Database(..) => unreachable!("Query search target"),
        };
        self.select_query_path(target.profile, tab, &path);
        self.scroll_to_explorer_selection();
        self.reveal_tab(target.profile, tab, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Engine, Item, NodeKind, Path, QueryId, SearchEntry, SearchScope, Target, rank, terms,
    };

    #[test]
    fn search_scopes_include_only_the_requested_kinds() {
        let file = Item::File(QueryId(1), "/workspace/report.sql".into());
        let folder = Item::Folder(QueryId(2), "/workspace/reports".into());
        let console = Item::Console(None);
        let table = Item::Database(NodeKind::Object, "customers".into());
        for (item, scope) in [
            (file, SearchScope::Files),
            (console, SearchScope::Files),
            (folder, SearchScope::Folders),
            (table, SearchScope::Database),
        ] {
            assert!(SearchScope::All.includes(&item));
            for filter in [
                SearchScope::Files,
                SearchScope::Folders,
                SearchScope::Database,
            ] {
                assert_eq!(filter.includes(&item), filter == scope);
            }
        }
    }

    #[test]
    fn qualified_object_names_and_types_are_searchable() {
        let entry = SearchEntry::new(
            Target {
                profile: 0,
                engine: Engine::Postgres,
                item: Item::Database(NodeKind::Object, "customers".into()),
            },
            "customers".into(),
            "Table",
            None,
            "Local · PostgreSQL · test · public · Tables".into(),
            "test.public.customers".into(),
        );
        for needle in [
            "public.customers",
            "test.public.customers",
            "table customers",
        ] {
            let terms: Vec<_> = terms(needle).collect();
            assert!(rank(&entry.name_search, &entry.path_search, &terms).is_some());
        }
    }

    #[test]
    fn duplicate_names_keep_distinct_paths_and_can_be_filtered_by_folder() {
        let entry = |id, path: &str, folder: bool| {
            let item = if folder {
                Item::Folder(QueryId(id), path.into())
            } else {
                Item::File(QueryId(id), path.into())
            };
            SearchEntry::query(
                Target {
                    profile: 0,
                    engine: Engine::Postgres,
                    item,
                },
                Path::new(path)
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .into(),
                "Local",
                Some(Path::new("/workspace")),
            )
        };
        let monthly = entry(1, "/workspace/queries/Monthly/Report.sql", false);
        let yearly = entry(2, "/workspace/queries/Yearly/Report.sql", false);
        let folder = entry(3, "/workspace/queries/Yearly", true);
        assert_eq!(monthly.name, yearly.name);
        assert_ne!(monthly.target, yearly.target);
        assert_eq!(monthly.location, "Local · queries/Monthly");
        assert_eq!(yearly.location, "Local · queries/Yearly");
        assert_eq!(folder.location, "Local · queries");
        assert!(
            rank(&folder.name_search, &folder.path_search, &["yearly"])
                < rank(&yearly.name_search, &yearly.path_search, &["yearly"])
        );
        let path_terms: Vec<_> = terms(" /yearly// port ").collect();
        assert_eq!(path_terms, ["yearly", "port"]);
        assert!(rank(&yearly.name_search, &yearly.path_search, &path_terms).is_some());
        assert!(
            rank(
                &yearly.name_search,
                &yearly.path_search,
                &["yearly", "port"]
            )
            .is_some()
        );
        assert!(
            rank(
                &monthly.name_search,
                &monthly.path_search,
                &["yearly", "port"]
            )
            .is_none()
        );
    }
}
