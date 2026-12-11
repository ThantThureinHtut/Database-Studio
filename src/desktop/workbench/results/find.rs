use super::{FIND_CONTEXT, Layout, Page, Position, ResultsView, cell_text, table_controls};
use crate::desktop::chrome::icon_button;
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable,
    input::{Input, InputEvent, InputState, Search},
    label::Label,
};
use gpui_kit::{assets::IconName, *};

pub(super) struct ResultFind {
    input: Entity<InputState>,
    matches: Vec<Position>,
    active: Option<usize>,
    _events: Subscription,
}

impl ResultFind {
    pub(super) fn matches_cell(&self, position: Position) -> bool {
        self.matches.binary_search(&position).is_ok()
    }

    fn active_cell(&self) -> Option<Position> {
        self.active.map(|index| self.matches[index])
    }
}

impl ResultsView {
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() || (self.find.is_none() && self.page.rows.is_empty()) {
            return;
        }
        let find = self.find.get_or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in this page"));
            let events = cx.subscribe(&input, |view, _, event: &InputEvent, cx| match event {
                InputEvent::Change => view.refresh_find(true, cx),
                InputEvent::PressEnter {
                    shift,
                    secondary: false,
                } => view.step_find(*shift, None, cx),
                _ => {}
            });
            ResultFind {
                input,
                matches: Vec::new(),
                active: None,
                _events: events,
            }
        });
        find.input.read(cx).focus_handle(cx).focus(window, cx);
        find.input
            .update(cx, |input, cx| input.select_all(window, cx));
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn refresh_find(&mut self, jump_to_first: bool, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        let previous = find.active_cell();
        find.matches = find_positions(
            &self.page,
            self.source.layout(),
            find.input.read(cx).value().as_ref(),
        );
        find.active = if jump_to_first {
            (!find.matches.is_empty()).then_some(0)
        } else {
            previous.and_then(|position| find.matches.binary_search(&position).ok())
        };
        if jump_to_first {
            if let Some(position) = find.active_cell() {
                self.select(position, false, cx);
                self.scroll_to(position);
            } else if self.selection.is_some_and(|selection| {
                Some(selection.anchor) == previous && selection.anchor == selection.cursor
            }) {
                self.selection = None;
                self.selection_changed(cx);
            }
        }
        cx.notify();
    }

    fn step_find(&mut self, backwards: bool, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        let Some(last) = find.matches.len().checked_sub(1) else {
            return;
        };
        let index = match (find.active, backwards) {
            (Some(index), true) if index > 0 => index - 1,
            (Some(index), false) if index < last => index + 1,
            (_, true) => last,
            (_, false) => 0,
        };
        find.active = Some(index);
        let position = find.matches[index];
        if let Some(window) = window {
            find.input.read(cx).focus_handle(cx).focus(window, cx);
        }
        self.select(position, false, cx);
        self.scroll_to(position);
    }

    pub(super) fn find_bar(&self, find: &ResultFind, cx: &Context<Self>) -> Stateful<Div> {
        let count = match (
            find.input.read(cx).value().is_empty(),
            find.matches.len(),
            find.active,
        ) {
            (true, _, _) => String::new(),
            (_, 0, _) => "No matches on this page".into(),
            (_, total, Some(index)) => format!("{} of {total}", index + 1),
            (_, 1, _) => "1 match".into(),
            (_, total, _) => format!("{total} matches"),
        };
        table_controls(cx)
            .id("find-result-bar")
            .key_context(FIND_CONTEXT)
            .on_action(cx.listener(|view, _: &Search, window, cx| view.open_find(window, cx)))
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    view.close_find(window, cx);
                    cx.stop_propagation();
                }
            }))
            .gap_1()
            .child(
                Input::new(&find.input)
                    .small()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(320.))
                    .aria_label("Find in this page"),
            )
            .child(
                Label::new(count)
                    .truncate()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(
                icon_button("previous-match", IconName::ChevronUp, "Previous match")
                    .size(px(26.))
                    .disabled(find.matches.is_empty())
                    .on_click(
                        cx.listener(|view, _, window, cx| view.step_find(true, Some(window), cx)),
                    ),
            )
            .child(
                icon_button("next-match", IconName::ChevronDown, "Next match")
                    .size(px(26.))
                    .disabled(find.matches.is_empty())
                    .on_click(
                        cx.listener(|view, _, window, cx| view.step_find(false, Some(window), cx)),
                    ),
            )
            .child(
                icon_button("close-find", IconName::Close, "Close results search")
                    .size(px(26.))
                    .on_click(cx.listener(|view, _, window, cx| view.close_find(window, cx))),
            )
    }
}

fn find_positions(page: &Page, layout: Layout, term: &str) -> Vec<Position> {
    if term.is_empty() {
        return Vec::new();
    }
    let term = term.to_lowercase();
    let mut matches = Vec::new();
    for (row, cells) in page.rows.iter().enumerate() {
        let contains = |cell| cell_text(cell).to_lowercase().contains(&term);
        if layout == Layout::Grid {
            matches.extend(
                cells.iter().enumerate().filter_map(|(column, cell)| {
                    contains(cell).then_some(Position { row, column })
                }),
            );
        } else if cells.iter().any(contains) {
            matches.push(Position { row, column: 0 });
        }
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::{Layout, Page, Position, find_positions};

    #[test]
    fn results_find_searches_this_pages_full_values_in_row_order() {
        let page = Page::from_rows(
            256,
            vec![
                vec![Some("Été".into()), None],
                vec![
                    Some(format!("{}[ÉTÉ]", "x".repeat(500)).into()),
                    Some("été".into()),
                ],
            ],
        );
        assert_eq!(
            find_positions(&page, Layout::Grid, "ÉTÉ"),
            vec![
                Position { row: 0, column: 0 },
                Position { row: 1, column: 0 },
                Position { row: 1, column: 1 },
            ]
        );
        assert_eq!(
            find_positions(&page, Layout::Grid, "null"),
            vec![Position { row: 0, column: 1 }]
        );
        assert_eq!(
            find_positions(&page, Layout::Grid, "[été]"),
            vec![Position { row: 1, column: 0 }]
        );
        assert!(find_positions(&page, Layout::Grid, "").is_empty());
        assert!(find_positions(&page, Layout::Grid, "other page").is_empty());
        assert_eq!(
            find_positions(&page, Layout::Documents, "été"),
            vec![
                Position { row: 0, column: 0 },
                Position { row: 1, column: 0 }
            ]
        );
    }
}
