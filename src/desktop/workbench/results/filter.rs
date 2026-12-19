use super::{Cell, ResultsView, sort};
use crate::desktop::chrome::icon_button;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::ButtonVariants,
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState},
        label::Label,
        popover::Popover,
    },
    *,
};
use std::collections::{HashMap, HashSet};

const VISIBLE_VALUES: usize = 80;

#[derive(Clone)]
pub(super) struct ColumnFilter {
    pub(super) kind: &'static str,
    values: HashSet<Cell>,
}

impl ColumnFilter {
    pub(super) fn matches(&self, cell: &Cell) -> bool {
        self.values.contains(cell)
    }
}

pub(super) struct FilterEditor {
    column: usize,
    values: Vec<(Cell, usize)>,
    selected: HashSet<Cell>,
    search: Entity<InputState>,
    _events: Subscription,
}

fn value_counts(cells: impl Iterator<Item = Cell>, kind: &str) -> Vec<(Cell, usize)> {
    let mut counts = HashMap::new();
    for cell in cells {
        *counts.entry(cell).or_insert(0) += 1;
    }
    let mut values: Vec<_> = counts.into_iter().collect();
    values.sort_unstable_by(|(a, _), (b, _)| a.as_deref().cmp(&b.as_deref()));
    let order = sort::ordered_indices(
        values.iter().map(|(cell, _)| cell.clone()),
        kind,
        sort::Direction::Ascending,
    );
    order
        .into_iter()
        .map(|index| values[index].clone())
        .collect()
}

pub(super) fn value_label(cell: &Cell) -> &str {
    match cell.as_deref() {
        None => "NULL",
        Some("") => "(empty string)",
        Some("NULL") => r#""NULL""#,
        Some(value) => value,
    }
}

impl ResultsView {
    pub(super) fn filter_by_cell(
        &mut self,
        pos: super::Position,
        w: &mut Window,
        c: &mut Context<Self>,
    ) {
        self.filters.insert(
            pos.column,
            ColumnFilter {
                kind: self.columns[pos.column].data_type,
                values: HashSet::from([self.page.rows[pos.row][pos.column].clone()]),
            },
        );
        self.refresh_order(w, c)
    }
    pub(super) fn open_filter(
        &mut self,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_some() || self.pending_sort.is_some() {
            return;
        }
        let Some(metadata) = self.columns.get(column) else {
            return;
        };
        let values = if let Some(table) = self.owner.table() {
            let Some(owner) = self.workbench.upgrade() else {
                return;
            };
            let profile = &owner.read(cx).profiles[table.profile];
            let Some(rows) = profile.rows_for(table.id) else {
                return;
            };
            let (page, ..) = self.workspace_page(rows);
            value_counts(
                page.rows
                    .into_iter()
                    .filter_map(|row| row.get(column).cloned()),
                metadata.data_type,
            )
        } else {
            value_counts(
                (0..self.source.len()).map(|row| self.source.cell(row, column)),
                metadata.data_type,
            )
        };
        let selected = self
            .filters
            .get(&column)
            .map(|filter| filter.values.clone())
            .unwrap_or_default();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a value"));
        let events = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        self.filter_editor = Some(FilterEditor {
            column,
            values,
            selected,
            search: search.clone(),
            _events: events,
        });
        window.defer(cx, move |window, cx| {
            search.read(cx).focus_handle(cx).focus(window, cx)
        });
        cx.notify();
    }

    pub(super) fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() || self.pending_sort.is_some() || self.filters.is_empty() {
            return;
        }
        self.filter_editor = None;
        self.filters.clear();
        self.refresh_order(window, cx);
    }

    pub(super) fn filter_trigger(&self, column: usize, cx: &Context<Self>) -> Popover {
        let name = &self.columns[column].name;
        let selected = self.filters.contains_key(&column);
        let open = self
            .filter_editor
            .as_ref()
            .is_some_and(|editor| editor.column == column);
        let owner = cx.weak_entity();
        let content_owner = owner.clone();
        Popover::new(("result-value-filter", column))
            .anchor(Anchor::TopRight)
            .offset(px(2.))
            .trigger(
                icon_button(
                    ("filter-column", column),
                    gpui_kit::component::Icon::default().path(super::Glyph::Funnel.path()),
                    format!("Filter {}{}", name, if selected { ", active" } else { "" }),
                )
                .size(px(22.))
                .text_color(if selected {
                    cx.theme().success
                } else {
                    cx.theme().table_head_foreground
                })
                .disabled(self.editing.is_some() || self.pending_sort.is_some()),
            )
            .open(open)
            .on_open_change(move |open, window, cx| {
                let _ = owner.update(cx, |view, cx| {
                    if *open {
                        view.open_filter(column, window, cx);
                    } else if view
                        .filter_editor
                        .as_ref()
                        .is_some_and(|editor| editor.column == column)
                    {
                        view.filter_editor = None;
                        cx.notify();
                    }
                });
            })
            .content(move |_, _, cx| {
                let Some(owner) = content_owner.upgrade() else {
                    return div().into_any_element();
                };
                owner.read(cx).filter_content(column, &owner, cx)
            })
    }

    fn filter_content(&self, column: usize, owner: &Entity<Self>, cx: &App) -> AnyElement {
        let Some(editor) = self
            .filter_editor
            .as_ref()
            .filter(|editor| editor.column == column)
        else {
            return div().into_any_element();
        };
        let name = self.columns[column].name.clone();
        let needle = editor.search.read(cx).value().to_lowercase();
        let mut matches = editor.values.iter().enumerate().filter(|(_, (cell, _))| {
            needle.is_empty() || value_label(cell).to_lowercase().contains(&needle)
        });
        let values: Vec<_> = matches.by_ref().take(VISIBLE_VALUES).collect();
        let has_more = matches.next().is_some();
        let active = self.filters.contains_key(&column);
        let apply_owner = owner.downgrade();
        let clear_owner = owner.downgrade();
        div()
            .flex()
            .flex_col()
            .w(px(220.))
            .font_family(cx.theme().font_family.clone())
            .gap(px(6.))
            .text_size(px(13.))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Filter {}", name)),
            )
            .child(
                Input::new(&editor.search)
                    .small()
                    .aria_label("Find a filter value"),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .px_1()
                    .text_color(cx.theme().muted_foreground)
                    .child("Values")
                    .child("Rows"),
            )
            .child(
                div()
                    .id("filter-values")
                    .flex()
                    .flex_col()
                    .max_h(px(156.))
                    .overflow_y_scroll()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .children(values.iter().map(|&(index, (cell, count))| {
                        let value = cell.clone();
                        let item_owner = owner.downgrade();
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_1()
                            .h(px(26.))
                            .flex_shrink_0()
                            .child(
                                Checkbox::new(("filter-value", index))
                                    .small()
                                    .checked(editor.selected.contains(cell))
                                    .accessibility_label(match cell {
                                        None => "SQL NULL".to_owned(),
                                        Some(value) if value.as_ref() == "NULL" => {
                                            "Text value NULL".to_owned()
                                        }
                                        _ => value_label(cell).to_owned(),
                                    })
                                    .child(
                                        div()
                                            .max_w(px(144.))
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .truncate()
                                            .child(value_label(cell).to_owned()),
                                    )
                                    .on_change(move |checked, _, cx| {
                                        let _ = item_owner.update(cx, |view, cx| {
                                            if let Some(editor) = view
                                                .filter_editor
                                                .as_mut()
                                                .filter(|editor| editor.column == column)
                                            {
                                                if *checked {
                                                    editor.selected.insert(value.clone());
                                                } else {
                                                    editor.selected.remove(&value);
                                                }
                                                cx.notify();
                                            }
                                        });
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_right()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(count.to_string()),
                            )
                    }))
                    .children(values.is_empty().then(|| {
                        Label::new("No matching values").text_color(cx.theme().muted_foreground)
                    })),
            )
            .children(has_more.then(|| {
                Label::new("Search to find more values").text_color(cx.theme().muted_foreground)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        crate::desktop::dialog::action_button("clear-column-filter")
                            .icon(IconName::X)
                            .label("Clear")
                            .disabled(!active)
                            .on_click(move |_, window, cx| {
                                let _ = clear_owner.update(cx, |view, cx| {
                                    view.commit_filter(column, true, window, cx)
                                });
                            }),
                    )
                    .child(
                        crate::desktop::dialog::action_button("apply-column-filter")
                            .icon(IconName::Check)
                            .label("Apply")
                            .primary()
                            .disabled(editor.selected.is_empty())
                            .on_click(move |_, window, cx| {
                                let _ = apply_owner.update(cx, |view, cx| {
                                    view.commit_filter(column, false, window, cx)
                                });
                            }),
                    ),
            )
            .into_any_element()
    }

    fn commit_filter(
        &mut self,
        column: usize,
        clear: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_some() || self.pending_sort.is_some() {
            return;
        }
        let Some(editor) = self.filter_editor.take_if(|editor| editor.column == column) else {
            return;
        };
        if clear {
            self.filters.remove(&column);
        } else if !editor.selected.is_empty() {
            self.filters.insert(
                column,
                ColumnFilter {
                    kind: self.columns[column].data_type,
                    values: editor.selected,
                },
            );
        }
        self.refresh_order(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{ColumnFilter, value_counts};

    #[test]
    fn distinct_values_count_duplicates_and_distinguish_null_and_empty_text() {
        let counts = value_counts(
            [
                None,
                Some("".into()),
                Some("NULL".into()),
                Some("NULL".into()),
            ]
            .into_iter(),
            "TEXT",
        );
        assert_eq!(
            counts,
            [(Some("".into()), 1), (Some("NULL".into()), 2), (None, 1)]
        );
        let filter = ColumnFilter {
            kind: "TEXT",
            values: [None, Some("".into())].into(),
        };
        assert!(filter.matches(&None));
        assert!(filter.matches(&Some("".into())));
        assert!(!filter.matches(&Some("NULL".into())));
    }

    #[test]
    fn numeric_choices_follow_numeric_sort() {
        let counts = value_counts(
            [Some("12".into()), Some("2".into()), Some("12".into())].into_iter(),
            "INT",
        );
        assert_eq!(counts, [(Some("2".into()), 1), (Some("12".into()), 2)]);
    }
}
