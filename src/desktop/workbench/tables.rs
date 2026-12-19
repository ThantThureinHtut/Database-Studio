use super::Tool;
use super::explorer::table_folders::TableLocation;
use super::{Tab, Workbench, WorkspaceProfile, pane, table_controls};
use crate::desktop::{
    demo::{
        self, Action,
        rows::Rows,
        structure::{Plan, Target},
    },
    profile::Engine,
    toast::{ToastMessage, ToastWindowExt},
};
use gpui_kit::{
    assets::IconName,
    component::{ActiveTheme, label::Label, menu::DropdownMenu},
    prelude::FluentBuilder,
    *,
};

pub(super) const MAX_DEMO_TABLES: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct TableId(pub usize);

impl TableId {
    pub(super) const DEFAULT: Self = Self(0);
}

#[derive(Clone, Copy, Debug)]
pub(super) struct TableRef {
    pub(super) profile: usize,
    pub(super) engine: Engine,
    pub(super) id: TableId,
}

pub(super) struct DemoTable {
    pub(super) name: String,
    pub(super) rows: Rows,
}

impl WorkspaceProfile {
    pub(super) fn table_name(&self, id: TableId) -> &str {
        if id == TableId::DEFAULT {
            self.default_table_name()
        } else {
            &self.tables[self.draft.engine as usize][id.0 - 1].name
        }
    }

    pub(super) fn has_table(&self, table: TableRef) -> bool {
        table.engine == self.draft.engine && table.id.0 <= self.tables[table.engine as usize].len()
    }

    pub(super) fn table_ref(&self, profile: usize) -> TableRef {
        TableRef {
            profile,
            engine: self.draft.engine,
            id: self.selected_table,
        }
    }

    pub(super) fn rows_for(&self, id: TableId) -> Option<&Rows> {
        let engine = self.draft.engine as usize;
        if id == TableId::DEFAULT {
            self.rows[engine].as_ref()
        } else {
            self.tables[engine].get(id.0 - 1).map(|table| &table.rows)
        }
    }

    pub(super) fn rows_for_mut(&mut self, id: TableId) -> &mut Rows {
        let engine = self.draft.engine;
        if id == TableId::DEFAULT {
            self.rows[engine as usize].get_or_insert_with(|| Rows::new(engine))
        } else {
            &mut self.tables[engine as usize][id.0 - 1].rows
        }
    }

    pub(super) fn target_for(&self, id: TableId) -> Target {
        let target = Target::from_profile(&self.draft);
        if demo::relational(self.draft.engine) {
            target.with_object(self.table_name(id))
        } else {
            target
        }
    }

    pub(super) fn name_in_use(&self, name: &str, except: Option<TableId>) -> bool {
        (except != Some(TableId::DEFAULT) && name.eq_ignore_ascii_case(self.default_table_name()))
            || name.eq_ignore_ascii_case("customers_large")
            || self.tables[self.draft.engine as usize]
                .iter()
                .enumerate()
                .any(|(i, table)| {
                    except != Some(TableId(i + 1)) && name.eq_ignore_ascii_case(&table.name)
                })
    }
}

impl Workbench {
    pub(super) fn choose_table(&mut self, index: usize, id: TableId, cx: &mut Context<Self>) {
        let profile = &mut self.profiles[index];
        if id == profile.selected_table {
            return;
        }
        profile.review_revision.invalidate();
        if matches!(&profile.tool, Some(Tool::Review(Action::AddField, review)) if review.read(cx).is_definition())
        {
            profile.definition_revision.invalidate();
        }
        if !matches!(&profile.tool, Some(Tool::Review(_, review)) if review.read(cx).is_definition())
        {
            profile.tool = None;
        }
        profile.selected_table = id;
        profile.show_structure = false;
        profile.object_results = None;
        if profile.split.is_some_and(|split| split.tab == Tab::Object) {
            profile.split = None;
        }
        if let Some(handle) = profile.detached_tabs.remove(&Tab::Object) {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    pub(super) fn apply_table_definition(
        &mut self,
        table: TableRef,
        plan: &Plan,
        folder: Option<TableLocation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let profile = &mut self.profiles[table.profile];
        if self.active != Some(table.profile) || !profile.has_table(table) {
            return Err("Reopen the review for this table.");
        }
        let target = profile.target_for(table.id);
        if !plan.matches_target(&target) {
            return Err("The target changed. Open a fresh review.");
        }
        if let Some((name, fields)) = plan.table_definition() {
            if folder.is_some_and(|location| {
                !profile.table_folders[table.engine as usize].has_location(location, table.engine)
            }) {
                return Err("The destination folder is no longer available.");
            }
            if profile
                .object_results
                .as_ref()
                .is_some_and(|view| view.read(cx).unsaved_edit(cx).is_some())
            {
                return Err("Finish the unsaved cell edit before creating a table.");
            }
            if !target.permits(Action::Create) {
                return Err("This demo schema is read-only or outside the current scope.");
            }
            if profile.name_in_use(name, None) {
                return Err("That table name is already used in this demo schema.");
            }
            let tables = &mut profile.tables[table.engine as usize];
            if tables.len() >= MAX_DEMO_TABLES {
                return Err("This connection has reached the demo table limit.");
            }
            tables.push(DemoTable {
                name: name.into(),
                rows: Rows::empty_table(table.engine, fields),
            });
            let id = TableId(tables.len());
            profile.table_folders[table.engine as usize].place(id, folder);
            profile.tool = None;
            profile.definition_revision.invalidate();
            self.open_demo_table(table.profile, id, window, cx);
        } else if plan.column_edits().is_some() {
            let unsaved = |results: &Option<Entity<super::results::ResultsView>>| {
                results
                    .as_ref()
                    .is_some_and(|view| view.read(cx).unsaved_edit(cx).is_some())
            };
            if profile.selected_table == table.id && unsaved(&profile.object_results) {
                return Err("Finish the unsaved cell edit before changing columns.");
            }
            profile
                .rows_for_mut(table.id)
                .apply_column_edits(&target, plan)
                .map_err(|issue| {
                    if issue == demo::rows::Issue::Stale {
                        "The table changed. Reopen the column editor and review your changes again."
                    } else {
                        issue.message()
                    }
                })?;
            profile.review_revision.invalidate();
            profile.definition_revision.invalidate();
            profile.invalidate_query_results();
            self.close_tool(table.profile, cx);
            self.refresh_rows_for(table.profile, Some(table.id), cx);
        } else if let Some(fields) = plan.added_fields() {
            profile
                .rows_for_mut(table.id)
                .add_columns(&target, fields)
                .map_err(|issue| issue.message())?;
            self.close_tool(table.profile, cx);
            self.refresh_rows(table.profile, cx);
        }
        self.persist_session(window, cx);
        Ok(())
    }

    pub(super) fn structure_view(
        &self,
        index: usize,
        profile: &WorkspaceProfile,
        cx: &Context<Self>,
    ) -> Div {
        let Some(rows) = profile.rows() else {
            return pane();
        };
        let columns = rows.columns();
        let writable = Action::AddField.allowed_for(&profile.draft);
        let available = writable && rows.can_stage() && rows.count() == 0;
        let weak = cx.entity().downgrade();
        let count = columns.len();
        let theme = cx.theme();
        let row = || {
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .border_b_1()
                .border_color(theme.border)
        };
        let text_cell = || div().flex_1().min_w_0().px_3().truncate();
        let constraint_cell = || div().w(px(100.)).flex_shrink_0().px_3();
        let action_cell = || div().w(px(36.)).flex_shrink_0().flex().justify_center();
        pane()
            .flex_1()
            .child(
                table_controls(cx).child(
                    Label::new(if count == 1 {
                        "1 column".to_owned()
                    } else {
                        format!("{count} columns")
                    })
                    .text_color(theme.muted_foreground),
                ),
            )
            .child(
                row()
                    .h(px(33.))
                    .bg(theme.table_head)
                    .text_color(theme.table_head_foreground)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .child(text_cell().child(Label::new("Column name")))
                    .child(text_cell().child(Label::new("Data type")))
                    .child(constraint_cell().child(Label::new("Constraint")))
                    .child(action_cell()),
            )
            .child(
                pane()
                    .id("demo-structure-columns")
                    .overflow_y_scroll()
                    .flex_1()
                    .children(columns.into_iter().enumerate().map(|(position, column)| {
                        let name = column.name.into_owned();
                        let actions = weak.clone();
                        row()
                            .id(("structure-column", position))
                            .h(px(26.))
                            .text_size(px(12.))
                            .when(position % 2 == 1, |row| row.bg(theme.table_even))
                            .child(
                                text_cell()
                                    .font_family(theme.mono_font_family.clone())
                                    .child(Label::new(name).truncate()),
                            )
                            .child(
                                text_cell()
                                    .font_family(theme.mono_font_family.clone())
                                    .child(
                                        Label::new(column.data_type)
                                            .truncate()
                                            .text_color(theme.muted_foreground),
                                    ),
                            )
                            .child(constraint_cell().child(Label::new(if position == 0 {
                                "Row ID"
                            } else if rows.required(position) {
                                "Required"
                            } else {
                                "Optional"
                            })))
                            .child(action_cell().when(available, |cell| {
                                cell.child(
                                    crate::desktop::chrome::icon_button(
                                        ("column-actions", position),
                                        IconName::Ellipsis,
                                        "Column actions",
                                    )
                                    .size(px(24.))
                                    .dropdown_menu(
                                        move |menu, _, _| {
                                            use super::edit::Edit;
                                            use crate::desktop::demo::rows::ColumnEdit;
                                            menu.accessibility_label("Column actions")
                                                .item(Self::workspace_edit_item(
                                                    index,
                                                    Edit::Column(ColumnEdit::Rename(position)),
                                                    &actions,
                                                ))
                                                .when(position != 0, |menu| {
                                                    menu.item(Self::workspace_edit_item(
                                                        index,
                                                        Edit::Column(ColumnEdit::Delete(position)),
                                                        &actions,
                                                    ))
                                                })
                                        },
                                    ),
                                )
                            }))
                    })),
            )
    }

    pub(super) fn confirm_restore_start(
        &mut self,
        table: TableRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &self.profiles[table.profile];
        let Some(rows) = profile.rows_for(table.id) else {
            return;
        };
        let name = profile.table_name(table.id).to_owned();
        let stamp = profile.review_revision.capture();
        let confirmation = crate::desktop::dialog::confirm(
            "Restore the starting point?",
            name,
            "The demo table will return to its original rows and columns.".into(),
            (rows.count() > 0).then_some("Pending changes will be removed."),
            "Restore",
            window,
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            if confirmation.recv().await != Ok(true) {
                return;
            }
            let _ = view.update_in(cx, |view, window, cx| {
                let profile = &mut view.profiles[table.profile];
                if !stamp.is_current() || !profile.has_table(table) {
                    window.show_toast(
                        ToastMessage::error("The table changed. Review the restore again."),
                        cx,
                    );
                    return;
                }
                let target = profile.target_for(table.id);
                match profile
                    .rows_for_mut(table.id)
                    .restore_starting_point(&target)
                {
                    Ok(()) => {
                        view.refresh_inline_grids(table.profile, cx);
                        view.persist_session(window, cx);
                    }
                    Err(issue) => window.show_toast(ToastMessage::error(issue.message()), cx),
                }
            });
        })
        .detach();
    }
}
