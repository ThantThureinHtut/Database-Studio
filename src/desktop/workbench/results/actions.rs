use super::*;
use crate::desktop::chrome::menu_command;
use crate::desktop::dialog::{self, Preview};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenu},
};

fn tool(cx: &App, id: &'static str, icon: Glyph, label: &'static str) -> Button {
    icon.button(id, label, cx)
}
pub(in crate::desktop::workbench) fn divider(cx: &App) -> Div {
    div()
        .w(px(1.))
        .h(px(20.))
        .mx(px(3.))
        .flex_shrink_0()
        .bg(cx.theme().border)
}

pub(in crate::desktop::workbench) fn text_panel(
    title: String,
    body: Preview,
    window: &mut Window,
    cx: &mut App,
) {
    let width = dialog::preview_width(&body.text);
    let body_focus = cx.focus_handle();
    let initial_focus = body_focus.clone();
    dialog::open(window, cx, move |dialog, window, cx| {
        let text = body.text.clone();
        dialog
            .centered()
            .title(title.clone())
            .width(width)
            .child(
                div()
                    .id("grid-text")
                    .track_focus(&body_focus)
                    .overflow_y_scroll()
                    .max_h(window.viewport_size().height * 0.55)
                    .child(
                        body.render(div().p(px(6.)).bg(body.background(cx.theme().sidebar)), cx),
                    ),
            )
            .footer(
                dialog::actions()
                    .child(
                        dialog::action_button("copy-grid-text")
                            .icon(IconName::Copy)
                            .label("Copy")
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()))
                            }),
                    )
                    .child(
                        dialog::action_button("close-grid-text")
                            .primary()
                            .label("Done")
                            .on_click(|_, w, c| w.close_dialog(c)),
                    ),
            )
    });
    window.on_next_frame(move |window, cx| initial_focus.focus(window, cx));
}

pub(super) fn chart_values<'a>(cells: impl Iterator<Item = &'a Cell>) -> Vec<(usize, f64)> {
    cells
        .enumerate()
        .filter_map(|(i, v)| {
            let value = v.as_deref()?.parse::<f64>().ok()?;
            value.is_finite().then_some((i, value))
        })
        .collect()
}

impl ResultsView {
    pub(super) fn grid_shortcut_target(&self, window: &Window) -> Option<Position> {
        if self.focus.is_focused(window) && self.editing.is_none() && self.pending_sort.is_none() {
            self.selection.map(|selection| selection.cursor)
        } else {
            None
        }
    }

    pub(super) fn show_cell_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.panel = Some(panel);
        cx.notify();
    }

    fn row_actions_table(&self, action: Action, cx: &App) -> Option<TableRef> {
        let table = self.owner.table()?;
        let work = self.workbench.upgrade()?;
        let profile = &work.read(cx).profiles[table.profile];
        (profile.has_table(table)
            && profile.rows_for(table.id).is_some_and(Rows::can_stage)
            && action.allowed_for(&profile.draft))
        .then_some(table)
    }

    pub(super) fn add_grid_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.grid()
            && self.editing.is_none()
            && self.pending_sort.is_none()
            && let Some(table) = self.row_actions_table(Action::Add, cx)
        {
            let _ = self.workbench.update(cx, |work, cx| {
                work.open_row_tool_for(table, Action::Add, window, cx)
            });
        }
    }

    pub(super) fn cell_menu(
        &self,
        pos: Position,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static + use<>
    {
        let weak = cx.weak_entity();
        let slot = self.row_slot(pos.row);
        move |mut menu, window, cx| {
            let Some(entity) = weak.upgrade() else {
                return menu;
            };
            let view = entity.read(cx);
            if view.editing.is_some() || view.pending_sort.is_some() {
                return menu;
            }
            let item =
                |name: &'static str,
                 icon: IconName,
                 run: fn(&mut Self, Position, &mut Window, &mut Context<Self>)| {
                    let weak = weak.clone();
                    menu_command(icon, name).on_click(move |_, w, c| {
                        let _ = weak.update(c, |v, c| {
                            if v.editing.is_some()
                                || v.pending_sort.is_some()
                                || v.row_slot(pos.row) != slot
                                || pos.column >= v.columns.len()
                                || pos.row >= v.page.rows.len()
                            {
                                return;
                            }
                            if !v.selection.is_some_and(|s| s.contains(pos)) {
                                v.select(pos, false, c);
                            }
                            run(v, pos, w, c);
                        });
                    })
                };
            menu = menu
                .accessibility_label("Cell actions")
                .action_context(view.focus.clone())
                .min_w(px(246.))
                .max_h((window.viewport_size().height - px(16.)).min(px(460.)))
                .scrollable(true);
            let can_edit = view.edit_target(pos, cx).is_ok();
            if can_edit {
                menu = menu
                    .item(
                        item("Edit Cell", IconName::Pencil, |v, p, w, c| {
                            v.begin_inline(p, w, c);
                        })
                        .action(Box::new(EditGridCell)),
                    )
                    .separator();
            }
            menu = menu
                .item(
                    item("Show Record View", IconName::PanelRight, |v, _, _, c| {
                        v.show_cell_panel(Panel::Record, c)
                    })
                    .action(Box::new(ShowGridRecord)),
                )
                .item(
                    item("Open in Value Editor", IconName::FileText, |v, p, _, c| {
                        v.select(p, false, c);
                        v.show_cell_panel(Panel::Value, c);
                    })
                    .action(Box::new(ShowGridValue)),
                )
                .item(item(
                    "Show Aggregate View",
                    IconName::ChartLine,
                    |v, _, _, c| v.show_cell_panel(Panel::Aggregates, c),
                ))
                .separator()
                .item(
                    item("Copy", IconName::Copy, |v, _, _, c| v.copy(false, c))
                        .action(Box::new(Copy)),
                )
                .item(item(
                    "Copy with Headers",
                    IconName::ClipboardCopy,
                    |v, _, _, c| v.copy(true, c),
                ));
            if can_edit {
                menu = menu.item(
                    item("Paste", IconName::ClipboardPaste, |v, _, w, c| {
                        v.paste_cell(w, c)
                    })
                    .action(Box::new(Paste)),
                );
            }
            if let Some(row) = slot
                && let Some(table) = view.row_actions_table(Action::Edit(row), cx)
            {
                menu = menu.separator().item(
                    item("Add Row…", IconName::Plus, |v, _, w, c| {
                        v.add_grid_row(w, c)
                    })
                    .action(Box::new(AddGridRow)),
                );
                for (label, icon, action) in [
                    ("Edit Row…", IconName::TableProperties, Action::Edit(row)),
                    ("Delete Row…", IconName::Minus, Action::Delete(row)),
                ] {
                    let weak = weak.clone();
                    menu = menu.item(menu_command(icon, label).on_click(move |_, w, c| {
                        if let Some(entity) = weak.upgrade() {
                            let v = entity.read(c);
                            if v.editing.is_none()
                                && v.row_slot(pos.row) == Some(row)
                                && v.owner.table().is_some_and(|t| {
                                    t.id == table.id
                                        && t.profile == table.profile
                                        && t.engine == table.engine
                                })
                            {
                                let owner = v.workbench.clone();
                                let _ = owner.update(c, |work, c| {
                                    work.open_row_tool_for(table, action, w, c)
                                });
                            }
                        }
                    }));
                }
            }
            menu.separator()
                .item(
                    item("Find on Current Page…", IconName::Search, |v, _, w, c| {
                        v.open_find(w, c)
                    })
                    .action(Box::new(Search)),
                )
                .item(item(
                    "Filter by Cell Value",
                    IconName::Funnel,
                    Self::filter_by_cell,
                ))
                .item(item(
                    "Set Column Filter…",
                    IconName::ListFilter,
                    |v, p, w, c| v.open_filter(p.column, w, c),
                ))
        }
    }
    pub(super) fn editing_tools(&self, table: TableRef, cx: &Context<Self>) -> Div {
        let mut group = div().flex().items_center().gap(px(4.)).flex_shrink_0();
        let Some(owner) = self.workbench.upgrade() else {
            return group;
        };
        let profile = &owner.read(cx).profiles[table.profile];
        if !profile.has_table(table) || !Action::Add.allowed_for(&profile.draft) {
            return group;
        }
        let Some(rows) = profile.rows_for(table.id) else {
            return group;
        };
        let busy = self.editing.is_some() || !rows.can_stage();
        let slot = self
            .selection
            .filter(|s| s.rows().len() == 1)
            .and_then(|s| self.row_slot(s.cursor.row));
        group = group
            .child(
                tool(cx, "reload-demo", Glyph::RefreshCw, "Reload table")
                    .unavailable(busy)
                    .on_click(cx.listener(|v, _, w, c| v.refresh_order(w, c))),
            )
            .child(divider(cx));
        for (id, icon, title, action) in [
            ("grid-add", Glyph::Plus, "Add row", Some(Action::Add)),
            (
                "grid-delete",
                Glyph::Minus,
                "Delete selected row…",
                slot.map(Action::Delete),
            ),
        ] {
            group = group.child(
                tool(cx, id, icon, title)
                    .unavailable(busy || action.is_none())
                    .on_click(cx.listener(move |v, _, w, c| {
                        if let Some(action) = action
                            && v.editing.is_none()
                        {
                            let _ = v
                                .workbench
                                .update(c, |work, c| work.open_row_tool_for(table, action, w, c));
                        }
                    })),
            );
        }
        for (redo, icon, label) in [
            (false, Glyph::Undo2, "Undo table change"),
            (true, Glyph::Redo2, "Redo table change"),
        ] {
            group = group.child(
                tool(
                    cx,
                    if redo { "grid-redo" } else { "grid-undo" },
                    icon,
                    label,
                )
                .unavailable(busy || !rows.can_step(redo))
                .on_click(cx.listener(move |v, _, w, c| {
                    v.focus.focus(w, c);
                    v.step_history(redo, w, c)
                })),
            );
        }
        group
            .child(
                tool(cx, "preview-edit", Glyph::ScanEye, "Preview pending edit")
                    .unavailable(self.editing.is_none())
                    .on_click(cx.listener(|v, _, w, c| {
                        if let Some(edit) = &v.editing {
                            text_panel(
                                "Pending cell change".into(),
                                Preview::text(format!(
                                    "{} · Row {}\n\nBefore   {}\nAfter    {}",
                                    v.columns[edit.column].name,
                                    edit.original.id(),
                                    edit.original.values[edit.column],
                                    edit.input.read(c).value()
                                )),
                                w,
                                c,
                            );
                        }
                    })),
            )
            .child(
                tool(
                    cx,
                    "submit-edit",
                    Glyph::ArrowUpFromLine,
                    "Save cell edit (Enter)",
                )
                .unavailable(self.editing.is_none())
                .on_click(cx.listener(|v, _, w, c| {
                    if let Some(edit) = &v.editing {
                        v.finish_inline(edit.input.read(c).value().to_string(), w, c);
                    }
                })),
            )
            .when(self.editing.is_some(), |g| {
                g.child(
                    tool(cx, "cancel-edit", Glyph::X, "Cancel cell edit (Esc)")
                        .on_click(cx.listener(|v, _, w, c| v.cancel_inline(w, c))),
                )
            })
            .child(divider(cx))
    }
    pub(super) fn view_tools(&self, cx: &Context<Self>) -> Div {
        let marked = self.color_values;
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .flex_shrink_0()
            .child(
                tool(
                    cx,
                    "grid-options",
                    Glyph::Table2,
                    "Show or hide filter and sort fields",
                )
                .toggled(self.find.is_none() && !self.bar.hidden)
                .on_click(cx.listener(|v, _, w, c| {
                    if v.find.is_some() {
                        v.close_find(w, c);
                        v.bar.hidden = false;
                    } else {
                        v.bar.hidden = !v.bar.hidden;
                    }
                    c.notify()
                })),
            )
            .child(
                tool(cx, "grid-record", Glyph::PanelRight, "View selected record")
                    .pressed(self.panel == Some(Panel::Record), cx)
                    .on_click(cx.listener(|v, _, _, c| {
                        v.panel = Panel::Record.toggle(v.panel);
                        c.notify()
                    })),
            )
            .child(
                tool(
                    cx,
                    "color-values",
                    Glyph::PaintBucket,
                    "Highlight matching values",
                )
                .unavailable(self.selection.is_none() && !marked)
                .pressed(marked, cx)
                .on_click(cx.listener(|v, _, _, c| {
                    v.color_values = !v.color_values;
                    c.notify()
                })),
            )
            .child(
                tool(
                    cx,
                    "grid-chart",
                    Glyph::ChartLine,
                    "Chart selected column on this page",
                )
                .unavailable(self.page.rows.is_empty())
                .pressed(self.chart_column.is_some(), cx)
                .on_click(cx.listener(|v, _, _, c| v.chart(c))),
            )
    }
    pub(super) fn settings_tools(&self, cx: &Context<Self>) -> Div {
        let busy = self.pending_sort.is_some() || self.editing.is_some();
        let other = self.selection.is_some_and(|s| s.rows().len() == 2);
        let weak = cx.weak_entity();
        let active = self.panel;
        let types = self.show_types;
        let stripes = self.stripes;
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .flex_shrink_0()
            .child(divider(cx))
            .child(
                tool(
                    cx,
                    "compare-records",
                    Glyph::ArrowLeftRight,
                    "Compare two selected rows",
                )
                .unavailable(!other)
                .on_click(cx.listener(|v, _, w, c| v.compare_rows(w, c))),
            )
            .child(
                tool(cx, "grid-settings", Glyph::Settings, "Grid options")
                    .unavailable(busy)
                    .dropdown_menu(move |menu, _, _| {
                        let a = weak.clone();
                        let b = weak.clone();
                        let d = weak.clone();
                        let mut menu = menu.accessibility_label("Grid options");
                        for (tab, name) in [
                            (Panel::Record, "Show Record View"),
                            (Panel::Value, "Show Value Editor"),
                            (Panel::Aggregates, "Show Aggregate View"),
                        ] {
                            let v = weak.clone();
                            menu = menu.item(
                                PopupMenuItem::new(name)
                                    .checked(active == Some(tab))
                                    .on_click(move |_, _, c| {
                                        let _ = v.update(c, |v, c| {
                                            v.panel = tab.toggle(v.panel);
                                            c.notify()
                                        });
                                    }),
                            );
                        }
                        menu.separator()
                            .item(
                                menu_command(
                                    IconName::Columns2,
                                    if types {
                                        "Hide column types"
                                    } else {
                                        "Show column types"
                                    },
                                )
                                .on_click(move |_, _, c| {
                                    let _ = a.update(c, |v, c| {
                                        v.show_types = !types;
                                        c.notify()
                                    });
                                }),
                            )
                            .item(
                                menu_command(
                                    IconName::Rows2,
                                    if stripes {
                                        "Hide row stripes"
                                    } else {
                                        "Show row stripes"
                                    },
                                )
                                .on_click(move |_, _, c| {
                                    let _ = b.update(c, |v, c| {
                                        v.stripes = !stripes;
                                        c.notify()
                                    });
                                }),
                            )
                            .item(
                                menu_command(
                                    IconName::TableProperties,
                                    "Fit columns to page values",
                                )
                                .on_click(move |_, _, c| {
                                    let _ = d.update(c, |v, c| {
                                        v.fit_columns();
                                        c.notify()
                                    });
                                }),
                            )
                    }),
            )
    }
    fn fit_columns(&mut self) {
        for (i, col) in self.columns.iter_mut().enumerate() {
            let len = self
                .page
                .rows
                .iter()
                .map(|row| cell_text(&row[i]).chars().take(48).count())
                .max()
                .unwrap_or(0);
            let title = col.name.chars().count().max(if self.show_types {
                col.data_type.len()
            } else {
                0
            });
            col.width = ((len as f32 * 8. + 18.).max(title as f32 * 8. + 92.))
                .clamp(MIN_COLUMN_WIDTH, 420.);
        }
    }
    fn compare_rows(&self, w: &mut Window, c: &mut Context<Self>) {
        let Some(sel) = self.selection else { return };
        let mut text = String::new();
        let rows = sel.rows();
        if rows.len() != 2 {
            return;
        }
        let title = format!(
            "Compare rows {} and {}",
            self.page.start + self.page_row(rows.start) + 1,
            self.page.start + self.page_row(rows.end - 1) + 1
        );
        for (i, col) in self.columns.iter().enumerate() {
            let _ = write!(text, "{}   ", col.name);
            for row in rows.clone() {
                if row != rows.start {
                    text.push_str("   →   ")
                }
                let cell = &self.page.rows[row][i];
                let value = filter::value_label(cell);
                let (part, cut) = prefix(value, 512);
                text.push_str(part);
                if cut {
                    text.push('…')
                }
            }
            text.push('\n');
        }
        text_panel(title, Preview::text(text), w, c);
    }
    fn chart(&mut self, c: &mut Context<Self>) {
        if self.chart_column.take().is_none() {
            self.chart_column = self
                .selection
                .map(|s| s.cursor.column)
                .into_iter()
                .chain(
                    (0..self.columns.len())
                        .rev()
                        .filter(|i| sort::numeric(self.columns[*i].data_type)),
                )
                .find(|i| !chart_values(self.page.rows.iter().map(|r| &r[*i])).is_empty());
            if self.chart_column.is_none() {
                self.copy_status = Some("Select a numeric column to chart.");
            }
        }
        c.notify()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn charts_preserve_row_numbers_and_ignore_missing_or_infinite_values() {
        let cells = [
            None,
            Some("-4".into()),
            Some("NaN".into()),
            Some("0".into()),
        ];
        assert_eq!(chart_values(cells.iter()), [(1, -4.), (3, 0.)]);
    }
}
