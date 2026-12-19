use super::{
    FIND_CONTEXT, Layout, Page, Position, ResultsView, cell_text, display_cache, table_controls,
};
use crate::desktop::chrome::grid::{Glyph, GridButton};
use gpui_kit::component::{
    ActiveTheme, Sizable,
    checkbox::Checkbox,
    input::{Enter, Escape, InputEvent, Search, Textarea, TextareaState},
    menu::{DropdownMenu, PopupMenuItem},
};
use gpui_kit::{prelude::FluentBuilder, *};
use regex::RegexBuilder;

#[derive(Default, Copy, Clone)]
struct Options {
    case: bool,
    regex: bool,
    words: bool,
    filter: bool,
}

// Positions in the grid are relative to the visible rows. The page and its
// stable row markers stay in their original order behind the search filter.
struct FilteredPage {
    original: Page,
    indices: Vec<usize>,
}

impl FilteredPage {
    fn apply(page: &mut Page, matches: &mut [Position]) -> Self {
        let mut indices = Vec::new();
        for position in matches {
            if indices.last() != Some(&position.row) {
                indices.push(position.row);
            }
            position.row = indices.len() - 1;
        }
        let rows = indices.iter().map(|&i| page.rows[i].clone()).collect();
        let original = std::mem::replace(
            page,
            Page {
                start: page.start,
                rows,
            },
        );
        Self { original, indices }
    }
}

pub(super) struct ResultFind {
    input: Entity<TextareaState>,
    options: Options,
    matches: Vec<Position>,
    active: Option<usize>,
    filtered: Option<FilteredPage>,
    invalid: bool,
    _events: Subscription,
}

impl ResultFind {
    pub(super) fn matches_cell(&self, position: Position) -> bool {
        self.matches.binary_search(&position).is_ok()
    }
}

fn find_positions(
    page: &Page,
    layout: Layout,
    term: &str,
    options: Options,
) -> Result<Vec<Position>, ()> {
    if term.is_empty() {
        return Ok(Vec::new());
    }
    if term.len() > 4096 {
        return Err(());
    }
    let mut pattern = if options.regex {
        term.to_owned()
    } else {
        regex::escape(term)
    };
    if options.words {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    let re = RegexBuilder::new(&pattern)
        .case_insensitive(!options.case)
        .size_limit(2 * 1024 * 1024)
        .dfa_size_limit(1024 * 1024)
        .build()
        .map_err(|_| ())?;
    let mut matches = Vec::new();
    for (row, cells) in page.rows.iter().enumerate() {
        for (column, cell) in cells.iter().enumerate() {
            if re.is_match(cell_text(cell)) {
                if layout != Layout::Grid {
                    matches.push(Position { row, column: 0 });
                    break;
                }
                matches.push(Position { row, column });
            }
        }
    }
    Ok(matches)
}

impl ResultsView {
    pub(super) fn full_page(&self) -> &Page {
        self.find
            .as_ref()
            .and_then(|f| f.filtered.as_ref())
            .map_or(&self.page, |f| &f.original)
    }
    pub(super) fn search_indices(&self) -> Option<&[usize]> {
        Some(&self.find.as_ref()?.filtered.as_ref()?.indices)
    }
    pub(super) fn page_row(&self, row: usize) -> usize {
        self.search_indices().map_or(row, |indices| indices[row])
    }
    pub(super) fn display_row(&self, row: usize) -> Option<usize> {
        self.search_indices()
            .map_or(Some(row), |indices| indices.binary_search(&row).ok())
    }

    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return;
        }
        if self.find.is_none() {
            let term = self.last_find.clone();
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(1, 3)
                    .soft_wrap(false)
                    .default_value(term)
            });
            let events = cx.subscribe(&input, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.search_changed(cx);
                }
            });
            self.find = Some(ResultFind {
                input,
                options: Options::default(),
                matches: Vec::new(),
                active: None,
                filtered: None,
                invalid: false,
                _events: events,
            });
            self.refresh_find(true, cx);
        }
        if let Some(find) = &self.find {
            find.input.read(cx).focus_handle(cx).focus(window, cx);
            find.input
                .update(cx, |input, cx| input.select_all(window, cx));
        }
        cx.notify();
    }

    fn remember_find(&mut self, cx: &App) {
        let Some(find) = &self.find else { return };
        let term = find.input.read(cx).value();
        if find.invalid {
            return;
        }
        self.last_find = term.clone();
        if term.is_empty() {
            return;
        }
        self.find_history.retain(|item| item != &term);
        self.find_history.insert(0, term);
        self.find_history
            .truncate(self.defaults.history.clamp(0, 50) as usize);
    }

    pub(super) fn dismiss_find(&mut self, cx: &mut Context<Self>) {
        self.remember_find(cx);
        if let Some(filtered) = self.find.take().and_then(|f| f.filtered) {
            self.page = filtered.original;
            self.display_rows = display_cache(&self.page);
            // Never extend a selection over rows that were hidden.
            if let Some(selection) = self.selection {
                let cursor = Position {
                    row: filtered.indices[selection.cursor.row],
                    ..selection.cursor
                };
                self.select(cursor, false, cx);
                self.scroll_to(cursor);
            }
        }
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_find(cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn search_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(filtered) = self.find.as_mut().and_then(|f| f.filtered.take()) {
            self.page = filtered.original;
            self.display_rows = display_cache(&self.page);
            self.selection = None;
        }
        self.refresh_find(true, cx);
    }

    // Called on a fresh page, after paging/sorting or restoring a filtered page.
    pub(super) fn refresh_find(&mut self, jump: bool, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        let term = find.input.read(cx).value();
        let result = find_positions(&self.page, self.source.layout(), &term, find.options);
        find.invalid = result.is_err();
        let had_active = find.active.is_some();
        find.matches = result.unwrap_or_default();
        find.filtered = None;
        if find.options.filter && !term.is_empty() && !find.invalid {
            find.filtered = Some(FilteredPage::apply(&mut self.page, &mut find.matches));
            self.display_rows = display_cache(&self.page);
            self.selection = None;
            self.rows_scroll
                .scroll_to_item_strict(0, ScrollStrategy::Top);
        }
        find.active = None;
        if jump {
            if let Some(&position) = find.matches.first() {
                find.active = Some(0);
                self.select(position, false, cx);
                self.scroll_to(position);
            } else if had_active {
                self.selection = None;
            }
        }
        cx.notify();
    }

    fn step_find(&mut self, backwards: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_find(cx);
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
        find.input.read(cx).focus_handle(cx).focus(window, cx);
        self.select(position, false, cx);
        self.scroll_to(position);
    }

    fn change_option(
        &mut self,
        change: fn(&mut Options),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(find) = &mut self.find else { return };
        change(&mut find.options);
        find.input.read(cx).focus_handle(cx).focus(window, cx);
        self.search_changed(cx);
    }

    fn change_text(
        &mut self,
        text: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(find) = &self.find else { return };
        find.input.update(cx, |input, cx| {
            input.focus_handle(cx).focus(window, cx);
            if let Some(text) = text {
                input.set_value(text, window, cx);
            } else {
                input.replace("\n", window, cx);
            }
        });
        self.search_changed(cx);
    }

    pub(super) fn find_bar(&self, find: &ResultFind, cx: &Context<Self>) -> Stateful<Div> {
        let term = find.input.read(cx).value();
        let empty = find.matches.is_empty();
        let dark = cx.theme().mode.is_dark();
        let ink = if !term.is_empty() && empty {
            if dark {
                rgb(0xff777c).into()
            } else {
                cx.theme().danger
            }
        } else if dark {
            rgb(0xd1d3da).into()
        } else {
            cx.theme().foreground
        };
        let options = find.options;
        let toggle = |id, icon: Glyph, label, active, change: fn(&mut Options)| {
            icon.button(id, label, cx)
                .pressed(active, cx)
                .on_click(cx.listener(move |view, _, w, c| view.change_option(change, w, c)))
        };
        let history = self.find_history.clone();
        let owner = cx.weak_entity();
        let field = div()
            .flex()
            .items_center()
            .min_h(px(35.))
            .gap(px(3.))
            .w(relative(0.30))
            .min_w(px(210.))
            .max_w(px(300.))
            .pr(px(10.))
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                Glyph::SearchHistory
                    .button("find-history", "Search history", cx)
                    .dropdown_menu(move |mut menu, _, _| {
                        menu = menu.accessibility_label("Search history");
                        if history.is_empty() {
                            return menu.label("No recent searches");
                        }
                        for term in &history {
                            let text = term.clone();
                            let view = owner.clone();
                            menu = menu.item(
                                PopupMenuItem::new(
                                    term.replace('\n', " ↵ ")
                                        .chars()
                                        .take(55)
                                        .collect::<String>(),
                                )
                                .on_click(move |_, w, c| {
                                    let _ = view
                                        .update(c, |v, c| v.change_text(Some(text.clone()), w, c));
                                }),
                            );
                        }
                        menu
                    }),
            )
            .child(
                div().flex_1().min_w_0().child(
                    Textarea::new(&find.input)
                        .appearance(false)
                        .bordered(false)
                        .small()
                        .w_full()
                        .text_size(px(14.))
                        .text_color(ink)
                        .aria_label(if find.invalid {
                            "Search, invalid pattern"
                        } else if empty && !term.is_empty() {
                            "Search, no matches"
                        } else {
                            "Search"
                        }),
                ),
            )
            .children((!term.is_empty()).then(|| {
                Glyph::X
                    .button("clear-find", "Clear search", cx)
                    .opacity(0.6)
                    .size(px(16.))
                    .on_click(
                        cx.listener(|v, _, w, c| {
                            v.change_text(Some(SharedString::default()), w, c)
                        }),
                    )
            }))
            .child(
                Glyph::NewLine
                    .button("find-newline", "New line", cx)
                    .on_click(cx.listener(|v, _, w, c| v.change_text(None, w, c))),
            )
            .child(toggle(
                "find-case",
                Glyph::MatchCase,
                "Match case",
                options.case,
                |o| o.case = !o.case,
            ))
            .child(toggle(
                "find-regex",
                Glyph::Regex,
                "Regular expression",
                options.regex,
                |o| o.regex = !o.regex,
            ))
            .child(toggle(
                "find-words",
                Glyph::Words,
                "Whole words",
                options.words,
                |o| o.words = !o.words,
            ));
        let navigation = div()
            .flex()
            .items_center()
            .min_h(px(32.))
            .gap(px(3.))
            .flex_shrink_0()
            .child(
                Glyph::Previous
                    .button("previous-match", "Previous match", cx)
                    .unavailable(empty)
                    .on_click(cx.listener(|v, _, w, c| v.step_find(true, w, c))),
            )
            .child(
                Glyph::Next
                    .button("next-match", "Next match", cx)
                    .unavailable(empty)
                    .on_click(cx.listener(|v, _, w, c| v.step_find(false, w, c))),
            )
            .child(
                Checkbox::new("find-filter")
                    .text_size(px(12.))
                    .when(dark, |x| x.text_color(rgb(0xd1d3da)))
                    .label("Filter rows")
                    .checked(options.filter)
                    .on_change(
                        cx.listener(|v, _, w, c| v.change_option(|o| o.filter = !o.filter, w, c)),
                    ),
            );
        table_controls(cx)
            .id("find-result-bar")
            .flex_nowrap()
            .min_h(px(36.))
            .gap_1()
            .bg(if dark {
                rgb(0x212326).into()
            } else {
                cx.theme().sidebar
            })
            .key_context(FIND_CONTEXT)
            .on_action(cx.listener(|view, _: &Search, window, cx| view.open_find(window, cx)))
            .capture_action(cx.listener(|view, action: &Enter, window, cx| {
                if view
                    .find
                    .as_ref()
                    .is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(window))
                {
                    view.step_find(action.shift, window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &Escape, window, cx| {
                view.close_find(window, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .gap_x(px(12.))
                    .child(field)
                    .child(navigation),
            )
            .child(
                Glyph::X
                    .button("close-find", "Close results search", cx)
                    .on_click(cx.listener(|v, _, w, c| v.close_find(w, c))),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::{FilteredPage, Layout, Options, Page, Position};
    fn find_positions(page: &Page, layout: Layout, term: &str) -> Vec<Position> {
        super::find_positions(page, layout, term, Options::default()).unwrap()
    }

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

    fn colors() -> Page {
        Page::from_rows(
            10,
            vec![
                vec![Some("Red".into()), Some("red".into())],
                vec![Some("Green".into()), Some("mint".into())],
                vec![Some("Blue".into()), Some("reddish".into())],
            ],
        )
    }
    #[test]
    fn search_modes_on_the_three_sample_rows() {
        let page = colors();
        let count = |term, opts| {
            super::find_positions(&page, Layout::Grid, term, opts)
                .unwrap()
                .len()
        };
        let mut opts = Options::default();
        assert_eq!(count("red", opts), 3);
        opts.words = true;
        assert_eq!(count("red", opts), 2);
        opts.case = true;
        assert_eq!(count("red", opts), 1);
        opts.regex = true;
        assert_eq!(count("^(Red|mint)$", opts), 2);
        assert!(super::find_positions(&page, Layout::Grid, "[", opts).is_err());
        assert!(super::find_positions(&page, Layout::Grid, &"a".repeat(4097), opts).is_err());
        assert_eq!(count("ddd", opts), 0);
    }
    #[test]
    fn row_filter_keeps_original_slots_and_reindexes_cell_matches() {
        let mut page = colors();
        let mut matches = find_positions(&page, Layout::Grid, "red");
        let filtered = FilteredPage::apply(&mut page, &mut matches);
        assert_eq!(filtered.indices, vec![0, 2]);
        assert_eq!(page.rows.len(), 2);
        assert_eq!(page.start, 10);
        assert_eq!(matches[2], Position { row: 1, column: 1 });
        assert_eq!(page.rows[1], filtered.original.rows[2]);
        assert_eq!(filtered.original.rows.len(), 3);
        let mut page = filtered.original;
        let empty = FilteredPage::apply(&mut page, &mut []);
        assert!(page.rows.is_empty());
        assert_eq!(empty.original.rows, colors().rows);
    }
    #[test]
    fn newline_is_literal_and_one_cell_is_one_stop() {
        let page = Page::from_rows(0, vec![vec![Some("a\nb a\nb".into())]]);
        assert_eq!(
            find_positions(&page, Layout::Grid, "a\nb"),
            vec![Position { row: 0, column: 0 }]
        );
    }
}
