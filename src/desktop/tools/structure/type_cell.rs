use super::{cell_focus, inline_input};
use crate::desktop::{demo::object_types, profile::Engine};
use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt;
use gpui_kit::{
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        input::{Enter, Escape, IndentInline, InputEvent, InputState, MoveDown, MoveUp},
        label::Label,
    },
    prelude::FluentBuilder,
    *,
};

use std::{cell::Cell, ops::Range, rc::Rc};

actions!(datastudio_type_cell, [AdvanceTypeCell]);

pub(in crate::desktop::tools) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "tab",
        AdvanceTypeCell,
        Some("DataStudioTypeCell > Input"),
    )]);
}

const ITEM_HEIGHT: Pixels = px(26.);
const VISIBLE_ITEMS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Suggestions {
    Closed,
    All,
    Filtered,
}

pub(super) enum TypeCellEvent {
    Changed,
    Advance,
}

impl EventEmitter<TypeCellEvent> for TypeCell {}

pub(super) struct TypeCell {
    input: Entity<InputState>,
    focus: FocusHandle,
    scope: FocusHandle,
    options: &'static [&'static str],
    original: Option<&'static str>,
    suggestions: Suggestions,
    selected: usize,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    popup_bounds: Rc<Cell<Bounds<Pixels>>>,
    scroll: UniformListScrollHandle,
    _subscriptions: [Subscription; 3],
}

impl TypeCell {
    pub(super) fn new(
        engine: Engine,
        initial: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let options = object_types(engine);
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Select type")
                .default_value(initial.unwrap_or_default())
                .validate(|text, _| text.len() <= 63)
        });
        let focus = input.read(cx).focus_handle(cx);
        let scope = cx.focus_handle();
        let changes = cx.subscribe(&input, |cell, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cell.suggestions = Suggestions::Filtered;
                cell.selected = 0;
                cell.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.emit(TypeCellEvent::Changed);
                cx.notify();
            }
        });
        let focused = cx.on_focus(&focus, window, |cell, window, cx| {
            cell.input
                .update(cx, |input, cx| input.select_all(window, cx));
            cx.notify();
        });
        let blurred = cx.on_focus_out(&scope, window, |cell, _, _, cx| cell.close(cx));
        Self {
            input,
            focus,
            scope,
            options,
            original: initial,
            suggestions: Suggestions::Closed,
            selected: 0,
            bounds: Rc::default(),
            popup_bounds: Rc::default(),
            scroll: UniformListScrollHandle::new(),
            _subscriptions: [changes, focused, blurred],
        }
    }

    pub(super) fn value(&self, cx: &App) -> Option<&'static str> {
        let value = self.text(cx);
        self.options
            .iter()
            .copied()
            .chain(self.original)
            .find(|kind| kind.eq_ignore_ascii_case(value.trim()))
    }

    pub(super) fn text(&self, cx: &App) -> SharedString {
        self.input.read(cx).value()
    }

    pub(super) fn is_partial(&self, cx: &App) -> bool {
        !matching(self.options, self.text(cx).trim()).is_empty()
    }

    pub(super) fn set_entry_default(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_value(self.options[1], window, cx));
    }

    fn matches(&self, cx: &App) -> Vec<&'static str> {
        match self.suggestions {
            Suggestions::Closed => Vec::new(),
            Suggestions::All => self.options.to_vec(),
            Suggestions::Filtered => matching(self.options, self.text(cx).trim()),
        }
    }

    fn open_all(&mut self, cx: &mut Context<Self>) {
        self.suggestions = Suggestions::All;
        self.selected = current_index(self.options, &self.text(cx));
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    pub(super) fn focus_and_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.open_all(cx);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.suggestions = Suggestions::Closed;
        self.popup_bounds.set(Bounds::default());
        cx.notify();
    }

    fn choose(&mut self, kind: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_value(kind, window, cx));
        self.focus.focus(window, cx);
        self.close(cx);
        cx.emit(TypeCellEvent::Changed);
    }

    fn move_selection(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        if self.suggestions == Suggestions::Closed {
            self.open_all(cx);
        } else {
            let count = self.matches(cx).len();
            self.selected = if down {
                (self.selected + 1).min(count.saturating_sub(1))
            } else {
                self.selected.saturating_sub(1)
            };
            if count > 0 {
                self.scroll
                    .scroll_to_item(self.selected, ScrollStrategy::Nearest);
            }
            cx.notify();
        }
        cx.stop_propagation();
    }

    fn accept_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_focused(window)
            && let Some(&kind) = self.matches(cx).get(self.selected)
        {
            self.choose(kind, window, cx);
            cx.emit(TypeCellEvent::Advance);
            cx.stop_propagation();
        }
    }

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        if let Some(&kind) = self.matches(cx).get(self.selected) {
            self.choose(kind, window, cx);
        }
        if self.value(cx).is_some() {
            cx.emit(TypeCellEvent::Advance);
        } else {
            window.focus_next(cx);
        }
        cx.stop_propagation();
    }

    fn popup(&self, matches: Vec<&'static str>, cx: &mut Context<Self>) -> impl IntoElement {
        let value = self.value(cx);
        let selected = self.selected;
        let count = matches.len();
        let list = uniform_list(
            "type-matches",
            count,
            cx.processor(move |_, range: Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let kind = matches[index];
                        div()
                            .id(("type-match", index))
                            .role(Role::ListBoxOption)
                            .aria_label(kind)
                            .aria_selected(value == Some(kind))
                            .w_full()
                            .h(ITEM_HEIGHT)
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .cursor_pointer()
                            .when(index == selected, |row| {
                                row.bg(cx.theme().tab_active)
                                    .text_color(cx.theme().tab_active_foreground)
                            })
                            .child(kind)
                            .when(value == Some(kind), |row| {
                                row.child(Icon::new(IconName::Check).size(px(13.)))
                            })
                            .on_mouse_move(cx.listener(move |cell, _, _, cx| {
                                if cell.selected != index {
                                    cell.selected = index;
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.prevent_default();
                            })
                            .on_click(cx.listener(move |cell, _, window, cx| {
                                cell.choose(kind, window, cx);
                            }))
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .h(ITEM_HEIGHT * count.min(VISIBLE_ITEMS) as f32);
        let bounds = self.bounds.get();
        let track = self.popup_bounds.clone();
        deferred(
            anchored()
                .attach(bounds, Anchor::BottomLeft)
                .offset(point(px(0.), px(2.)))
                .child(
                    div()
                        .id("type-menu")
                        .role(Role::ListBox)
                        .aria_label("Supported data types")
                        .on_prepaint(move |bounds, _, _| track.set(bounds))
                        .w(bounds.size.width.max(px(152.)))
                        .occlude()
                        .p_1()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().popover)
                        .shadow_md()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(px(12.))
                        .when(count > 0, |menu| menu.child(list))
                        .when(count == 0, |menu| {
                            menu.child(
                                div()
                                    .h(ITEM_HEIGHT)
                                    .px_2()
                                    .flex()
                                    .items_center()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(Label::new("No matching types")),
                            )
                        }),
                ),
        )
        .with_priority(2)
    }
}

impl Render for TypeCell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.suggestions != Suggestions::Closed;
        let matches = self.matches(cx);
        let track = self.bounds.clone();
        let focused = self.scope.contains_focused(window, cx);
        div()
            .id("type-cell")
            .key_context("DataStudioTypeCell")
            .track_focus(&self.scope)
            .tab_stop(false)
            .size_full()
            .relative()
            .flex()
            .items_center()
            .pl_2()
            .pr_1()
            .on_prepaint(move |bounds, _, _| track.set(bounds))
            .when(focused, |cell| {
                cell.bg(cx.theme().tab_active).child(cell_focus(cx))
            })
            .when(open, |cell| {
                cell.on_mouse_down_out(cx.listener(|cell, event: &MouseDownEvent, _, cx| {
                    if !cell.popup_bounds.get().contains(&event.position) {
                        cell.close(cx);
                    }
                }))
            })
            .capture_action(
                cx.listener(|cell, _: &MoveDown, window, cx| cell.move_selection(true, window, cx)),
            )
            .capture_action(
                cx.listener(|cell, _: &MoveUp, window, cx| cell.move_selection(false, window, cx)),
            )
            .capture_action(
                cx.listener(|cell, _: &AdvanceTypeCell, window, cx| cell.advance(window, cx)),
            )
            .capture_action(
                cx.listener(|cell, _: &IndentInline, window, cx| cell.advance(window, cx)),
            )
            .capture_action(
                cx.listener(|cell, _: &Enter, window, cx| cell.accept_selection(window, cx)),
            )
            .capture_action(cx.listener(|cell, _: &Escape, _, cx| {
                if cell.suggestions != Suggestions::Closed {
                    cell.close(cx);
                    cx.stop_propagation();
                }
            }))
            .child(div().min_w_0().h_full().flex_1().child(inline_input(
                &self.input,
                "Data type",
                cx,
            )))
            .child(
                Button::new("open-types")
                    .xsmall()
                    .ghost()
                    .tab_stop(false)
                    .icon(if open {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .aria_expanded(open)
                    .accessibility_label(if open {
                        "Hide data types"
                    } else {
                        "Show data types"
                    })
                    .on_click(cx.listener(|cell, _, window, cx| {
                        cell.focus.focus(window, cx);
                        if cell.suggestions == Suggestions::Closed {
                            cell.open_all(cx);
                        } else {
                            cell.close(cx);
                        }
                    })),
            )
            .when(open && focused, |cell| cell.child(self.popup(matches, cx)))
    }
}

fn current_index(options: &[&str], value: &str) -> usize {
    options
        .iter()
        .position(|kind| kind.eq_ignore_ascii_case(value.trim()))
        .unwrap_or(0)
}

fn matching(options: &[&'static str], prefix: &str) -> Vec<&'static str> {
    options
        .iter()
        .copied()
        .filter(|kind| {
            kind.get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Engine, current_index, matching, object_types};

    #[test]
    fn type_suggestions_use_the_selected_dialect_and_match_prefixes() {
        assert_eq!(
            matching(object_types(Engine::SqlServer), "nva").first(),
            Some(&"NVARCHAR(255)")
        );
        assert!(matching(object_types(Engine::Postgres), "nva").is_empty());
        assert!(matching(object_types(Engine::SqlServer), "🧪").is_empty());
    }

    #[test]
    fn full_menu_starts_on_the_current_type_even_when_it_is_below_the_fold() {
        let options = object_types(Engine::SqlServer);
        assert_eq!(current_index(options, " bit "), 10);
        assert_eq!(current_index(options, ""), 0);
        assert_eq!(current_index(options, "nvar"), 0);
    }
}
