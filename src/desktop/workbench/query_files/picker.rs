mod matching;
mod placement;

use self::matching::{Rank, Term, fold, highlights, path_key, rank, terms};
use self::placement::Placement;
use super::super::{NodeKind, QuickOpen, explorer::query_file_icon};
use super::{Engine, QueryId, Tab, Workbench, query};
use crate::desktop::{
    chrome::{EngineIcon, ExplorerIcon, hover_hint},
    toast::{ToastMessage, ToastWindowExt},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Sizable, WindowExt,
        button::ButtonVariants,
        dialog::DialogEntrance,
        input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp},
        label::Label,
    },
    prelude::FluentBuilder,
    *,
};
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

const ROW_HEIGHT: Pixels = px(34.);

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
    Database(NodeKind, SharedString),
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
    name: SharedString,
    kind: &'static str,
    icon: Option<ExplorerIcon>,
    location: String,
    reference: String,
    name_search: String,
    name_mask: u32,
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
        Self::new(target, name.into(), kind, Some(icon), location, reference)
    }

    fn rank(&self, terms: &[Term<'_>]) -> Option<Rank> {
        rank(&self.name_search, &self.path_search, self.name_mask, terms)
    }

    fn short_location(&self) -> String {
        // Keep the connection and innermost schema visible. The tooltip,
        // status line and search index keep the complete original reference.
        if matches!(self.target.item, Item::Database(..))
            && let Some((connection, rest)) = self.location.split_once(" · ")
            && let Some((engine, path)) = rest.split_once(" · ")
            && engine == self.target.engine.name()
        {
            let path = path.strip_suffix(" · Tables").unwrap_or(path);
            return format!("{connection} › {}", path.replace(" · ", " › "));
        }
        self.location.replace(" · ", " › ")
    }

    fn new(
        target: Target,
        name: SharedString,
        kind: &'static str,
        icon: Option<ExplorerIcon>,
        location: String,
        reference: String,
    ) -> Self {
        let name_search = fold(&name);
        Self {
            name_mask: matching::letter_mask(&name_search),
            name_search,
            path_search: path_key(kind, &location, &reference),
            name,
            kind,
            icon,
            location,
            reference,
            target,
        }
    }
}

fn filter_entries(
    entries: &[SearchEntry],
    scope: SearchScope,
    terms: &[Term<'_>],
    matches: &mut Vec<(Rank, usize)>,
) {
    matches.clear();
    for (index, entry) in entries.iter().enumerate() {
        if scope.includes(&entry.target.item)
            && let Some(score) = entry.rank(terms)
        {
            matches.push((score, index));
        }
    }
    // Entries are already in browse order, including the active connection.
    if !terms.is_empty() {
        matches.sort_unstable();
    }
}

struct QuickOpenPicker {
    owner: WeakEntity<Workbench>,
    input: Entity<InputState>,
    entries: Vec<SearchEntry>,
    search: String,
    scope: SearchScope,
    refreshing_files: bool,
    source_stamp: u64,
    matches: Vec<(Rank, usize)>,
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
                .placeholder("Search by name, initials, or path")
                .validate(|value, _| value.len() <= 1024)
        });
        let entries = owner.read(cx).quick_open_entries();
        let refreshing_files = owner.read(cx).refreshing_search_files();
        let matches = (0..entries.len()).map(|i| (Rank::default(), i)).collect();
        let source_stamp = owner.read(cx).quick_open_stamp();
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
                    if let Some(&(_, index)) = picker.matches.get(picker.selected) {
                        picker.open(picker.entries[index].target.clone(), window, cx);
                    }
                }
                _ => {}
            }),
            _entries: cx.observe(owner, |picker, owner, cx| {
                let view = owner.read(cx);
                let refreshing = view.refreshing_search_files();
                let busy_changed = picker.refreshing_files != refreshing;
                picker.refreshing_files = refreshing;
                let stamp = view.quick_open_stamp();
                if stamp != picker.source_stamp {
                    picker.source_stamp = stamp;
                    let previous = picker
                        .matches
                        .get(picker.selected)
                        .map(|&(_, index)| picker.entries[index].target.clone());
                    picker.entries = view.quick_open_entries();
                    picker.filter(previous.as_ref(), cx);
                } else if busy_changed {
                    cx.notify();
                }
            }),
            input,
            entries,
            search: String::new(),
            scope: SearchScope::default(),
            refreshing_files,
            matches,
            source_stamp,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            drag_grab: Point::default(),
        }
    }

    fn filter(&mut self, previous: Option<&Target>, cx: &mut Context<Self>) {
        let terms: Vec<_> = terms(&self.search).collect();
        filter_entries(&self.entries, self.scope, &terms, &mut self.matches);
        let preserved = previous.and_then(|target| {
            self.matches
                .iter()
                .position(|&(_, index)| &self.entries[index].target == target)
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
            .h(px(41.))
            .px(px(12.))
            .items_center()
            .gap_1()
            .flex_shrink_0()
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
                            .text_size(px(14.))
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
                crate::desktop::dialog::action_button("reset-quick-open-position")
                    .ghost()
                    .w(px(72.))
                    .icon(IconName::LocateFixed)
                    .label("Reset")
                    .accessibility_label("Reset position")
                    .on_click(cx.listener(|picker, _, window, cx| {
                        picker.set_position(None, window, cx);
                        picker.focus_search(window, cx);
                    })),
            )
            .child(
                crate::desktop::dialog::action_button("close-quick-open")
                    .ghost()
                    .outline()
                    .w(px(40.))
                    .h(px(23.))
                    .text_size(px(12.))
                    .label("Esc")
                    .accessibility_label("Close Quick Open")
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
    }

    fn scope_controls(&self, compact: bool, cx: &Context<Self>) -> Div {
        let count = self.matches.len();
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .children(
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
                    crate::desktop::chrome::flat_button(
                        ("quick-open-scope", index),
                        label,
                        true,
                        cx.theme(),
                    )
                    .h(px(26.))
                    .px(px(if compact { 5. } else { 10. }))
                    .text_size(px(13.))
                    .child(label)
                    .aria_toggled(if selected {
                        accesskit::Toggled::True
                    } else {
                        accesskit::Toggled::False
                    })
                    .when(!selected, |b| {
                        b.hover(|style| style.bg(cx.theme().button_hover))
                            .active(|style| style.bg(cx.theme().button_active))
                    })
                    .when(selected, |b| {
                        b.bg(cx.theme().selection).text_color(cx.theme().foreground)
                    })
                    .on_click(cx.listener(move |picker, _, window, cx| {
                        if picker.scope != scope {
                            picker.scope = scope;
                            picker.filter(None, cx);
                        }
                        picker.focus_search(window, cx);
                    }))
                }),
            )
            .child(div().flex_1())
            .when(!compact, |bar| {
                bar.child(
                    div()
                        .text_size(px(12.))
                        .text_color(cx.theme().muted_foreground)
                        .child(if count == 1 {
                            "1 result".into()
                        } else {
                            format!("{count} results")
                        }),
                )
            })
    }

    fn row(
        &self,
        row: usize,
        terms: &[Term<'_>],
        compact: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let entry = &self.entries[self.matches[row].1];
        let target = entry.target.clone();
        let selected = row == self.selected;
        let icon = entry.icon.map_or_else(
            || EngineIcon(target.engine).into_any_element(),
            |icon| icon.glyph(cx.theme().mode.is_dark(), selected),
        );
        let secondary = if selected {
            cx.theme().foreground
        } else {
            cx.theme().muted_foreground
        };
        let highlight = HighlightStyle {
            color: Some(if selected {
                cx.theme().foreground
            } else {
                cx.theme().info
            }),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let ranges = highlights(&entry.name, &entry.name_search, &entry.path_search, terms);
        let name = StyledText::new(entry.name.clone())
            .with_highlights(ranges.into_iter().map(|range| (range, highlight)));
        hover_hint(
            div()
                .id(("quick-open-match", row))
                .role(Role::ListItem)
                .aria_label(format!(
                    "{}, {}, {}",
                    entry.kind, entry.name, entry.location
                ))
                .aria_selected(selected)
                .rounded(px(5.))
                .px(px(10.))
                .w_full()
                .h(ROW_HEIGHT)
                .flex()
                .items_center()
                .gap(px(9.))
                .cursor_pointer()
                .when_else(
                    selected,
                    |d| d.bg(cx.theme().selection),
                    |d| d.hover(|h| h.bg(cx.theme().list_hover)),
                )
                .child(
                    div()
                        .w(px(17.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon),
                )
                .child(
                    div()
                        .min_w_0()
                        .when_else(compact, |n| n.flex_1(), |n| n.w(relative(0.34)))
                        .truncate()
                        .text_ellipsis_middle()
                        .text_size(px(13.5))
                        .child(name),
                )
                .when(!compact, |d| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_size(px(12.))
                            .text_color(secondary)
                            .child(entry.short_location()),
                    )
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.75))
                        .text_color(secondary)
                        .max_w(px(105.))
                        .truncate()
                        .child(match entry.kind {
                            "Catalog group" => "Group",
                            "Query console" => "Console",
                            kind => kind,
                        }),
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
        let compact = self.placement(window, cx).bounds.size.width < px(465.);
        let input_focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        let selected_path = self
            .matches
            .get(self.selected)
            .map(|&(_, index)| self.entries[index].reference.clone());
        let refreshing = self.refreshing_files && self.scope != SearchScope::Database;
        let show_keys =
            !refreshing && selected_path.is_some() && window.viewport_size().width >= px(480.);
        div()
            .id("quick-open-picker")
            .key_context("QuickOpenPicker")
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
            .capture_action(cx.listener(|_, _: &QuickOpen, window, cx| {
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
                    .px(px(13.))
                    .pt(px(4.))
                    .pb(px(10.))
                    .gap(px(9.))
                    .child(
                        Input::new(&self.input)
                            .aria_label("Search workspace")
                            .large()
                            .text_size(px(14.))
                            .bg(cx.theme().background)
                            .cleanable(true)
                            .focus_bordered(false)
                            .border_color(if input_focused {
                                cx.theme().primary
                            } else {
                                cx.theme().border
                            })
                            .prefix(
                                Icon::new(IconName::Search)
                                    .size(px(17.))
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    )
                    .child(self.scope_controls(compact, cx)),
            )
            .when(self.matches.is_empty(), |view| {
                view.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .px_3()
                        .overflow_hidden()
                        .child(
                            Icon::new(IconName::Search)
                                .size(px(22.))
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(
                            Label::new(if refreshing {
                                "Looking for workspace files…"
                            } else if self.entries.is_empty() {
                                "No workspace items yet"
                            } else {
                                "No matching items"
                            })
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD),
                        )
                        .when(!refreshing, |panel| {
                            panel.child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if self.entries.is_empty() {
                                        "Open a connection or try sample data."
                                    } else if self.scope != SearchScope::All {
                                        "Try All items or a shorter name."
                                    } else {
                                        "Try part of a name, its initials, or a schema."
                                    }),
                            )
                        }),
                )
            })
            .when(!self.matches.is_empty(), |view| {
                view.child(
                    div()
                        .id("quick-open-list")
                        .pb(px(6.))
                        .role(Role::List)
                        .flex_1()
                        .min_h_0()
                        .px_2()
                        .aria_label("Search results")
                        .child(
                            uniform_list(
                                "quick-open-matches",
                                self.matches.len(),
                                cx.processor(
                                    move |picker, range: std::ops::Range<usize>, _, cx| {
                                        let words: Vec<_> = terms(&picker.search).collect();
                                        range
                                            .map(|row| picker.row(row, &words, compact, cx))
                                            .collect()
                                    },
                                ),
                            )
                            .size_full()
                            .track_scroll(&self.scroll),
                        ),
                )
            })
            .child(
                div()
                    .h(px(36.))
                    .px(px(13.))
                    .flex()
                    .items_center()
                    .gap_3()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_size(px(12.))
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
                        footer.child(div().flex_shrink_0().child("↑ ↓  Select     ↵  Open"))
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
                let opening = std::cell::Cell::new(true);
                crate::desktop::dialog::open(window, cx, move |dialog, window, cx| {
                    if opening.replace(false) {
                        focus.focus(window, cx);
                    }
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
            });
        });
    }

    fn refreshing_search_files(&self) -> bool {
        self.profiles
            .iter()
            .any(|profile| profile.query_files.refreshing())
    }

    // A hint for invalidating the open dialog only. Opening always checks
    // the original identity against the current visible catalog or file list.
    fn quick_open_stamp(&self) -> u64 {
        let mut state = DefaultHasher::new();
        self.active.hash(&mut state);
        self.profiles.len().hash(&mut state);
        for profile in &self.profiles {
            let engine = profile.draft.engine;
            (
                engine as usize,
                profile.draft.value(super::Field::Name),
                profile.folder.as_ref().map(|folder| folder.path()),
            )
                .hash(&mut state);
            profile.hash_search_catalog(&mut state);
            let draft = profile.query_draft();
            let files = &profile.query_files;
            (
                draft.query_listed(),
                draft.file_label(engine),
                draft.file_path(),
                draft.file_path().is_some_and(|path| files.is_missing(path)),
            )
                .hash(&mut state);
            for (id, entry) in files.listed() {
                (
                    id,
                    &entry.path,
                    entry.folder,
                    entry.engine.map(|e| e as usize),
                    files.is_missing(&entry.path),
                )
                    .hash(&mut state);
            }
        }
        state.finish()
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
                let label: SharedString = item.name.to_owned().into();
                SearchEntry::new(
                    target(Item::Database(item.node, label.clone())),
                    label,
                    item.kind,
                    item.icon,
                    item.location,
                    item.reference,
                )
            }));
        }
        let active = self.active;
        // Keep work people can open above metadata on an empty search.
        let priority = |entry: &SearchEntry| match entry.target.item {
            Item::Console(..) | Item::File(..) => 0,
            Item::Folder(..) => 2,
            Item::Database(..) => match entry.kind {
                "Table" | "View" | "Collection" | "Keyspace" => 1,
                "Connection" | "Database" | "Schema" => 3,
                _ => 4,
            },
        };
        matches.sort_by(|a, b| {
            (
                Some(a.target.profile) != active,
                priority(a),
                &a.name_search,
                &a.path_search,
                a.target.profile,
            )
                .cmp(&(
                    Some(b.target.profile) != active,
                    priority(b),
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
            if profile.matches_search_target(node, name) {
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
        Engine, Item, NodeKind, Path, QueryId, SearchEntry, SearchScope, Target, Term, terms,
    };

    #[test]
    fn ranking_keeps_duplicate_targets_and_reuses_storage() {
        let entries = ["customers_archive", "customers", "customers"].map(|name| {
            SearchEntry::new(
                Target {
                    profile: 0,
                    engine: Engine::SqlServer,
                    item: Item::Database(NodeKind::Object, name.into()),
                },
                name.into(),
                "Table",
                None,
                "Dev · Microsoft SQL Server · Store · dbo · Tables".into(),
                format!("Store.dbo.{name}"),
            )
        });
        assert_eq!(entries[1].short_location(), "Dev › Store › dbo");
        let mut matches = Vec::new();
        super::filter_entries(
            &entries,
            SearchScope::All,
            &[Term::new("customers")],
            &mut matches,
        );
        assert_eq!(matches.iter().map(|m| m.1).collect::<Vec<_>>(), [1, 2, 0]);
        let capacity = matches.capacity();
        super::filter_entries(&entries, SearchScope::Files, &[], &mut matches);
        assert!(matches.is_empty());
        assert_eq!(matches.capacity(), capacity);
        super::filter_entries(&entries, SearchScope::Database, &[], &mut matches);
        assert_eq!(matches.iter().map(|m| m.1).collect::<Vec<_>>(), [0, 1, 2]);
    }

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
            assert!(entry.rank(&terms).is_some());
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
        assert!(folder.rank(&[Term::new("yearly")]) < yearly.rank(&[Term::new("yearly")]));
        let path_terms: Vec<_> = terms(" /yearly// port ").collect();
        assert_eq!(path_terms.len(), 2);
        assert!(yearly.rank(&path_terms).is_some());
        assert!(
            yearly
                .rank(&[Term::new("yearly"), Term::new("port")])
                .is_some()
        );
        assert!(
            monthly
                .rank(&[Term::new("yearly"), Term::new("port")])
                .is_none()
        );
    }
}
