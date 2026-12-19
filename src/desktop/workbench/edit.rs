use super::{Action, Engine, Field, ProfileDraft, Workbench, menu_command, pane};
use crate::desktop::demo::{
    self,
    rows::{ColumnEdit, Issue},
};
use crate::desktop::toast::{ToastMessage, ToastWindowExt};
use gpui_kit::component::{
    ActiveTheme, WindowExt,
    button::ButtonVariants,
    input::{Input, InputState},
    label::Label,
    menu::PopupMenuItem,
};
use gpui_kit::{assets::IconName, *};
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(super) enum Edit {
    Database,
    Table,
    Query,
    Column(ColumnEdit),
}

impl Edit {
    pub(super) fn allowed(self, profile: &ProfileDraft) -> bool {
        matches!(self, Self::Query)
            || (!profile.live
                && demo::relational(profile.engine)
                && Action::AddField.allowed_for(profile)
                && (!matches!(self, Self::Database) || profile.engine.network_endpoint().is_some()))
    }

    fn title(self) -> &'static str {
        match self {
            Self::Database => "Rename database",
            Self::Table => "Rename table",
            Self::Query => "Rename query",
            Self::Column(ColumnEdit::Rename(_)) => "Rename column",
            Self::Column(ColumnEdit::Delete(_)) => "Delete column",
        }
    }

    fn deletes(self) -> bool {
        matches!(self, Self::Column(ColumnEdit::Delete(_)))
    }
}

impl Workbench {
    pub(super) fn workspace_edit_item(
        index: usize,
        edit: Edit,
        view: &WeakEntity<Self>,
    ) -> PopupMenuItem {
        let view = view.clone();
        menu_command(
            if edit.deletes() {
                IconName::Trash
            } else {
                IconName::Pencil
            },
            edit.title(),
        )
        .on_click(move |_, window, cx| {
            let _ = view.update(cx, |view, cx| {
                view.open_workspace_edit(index, edit, window, cx)
            });
        })
    }

    pub(super) fn open_workspace_edit(
        &mut self,
        index: usize,
        edit: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[index];
        if !edit.allowed(&profile.draft) {
            return;
        }
        let engine = profile.draft.engine;
        let on_disk = matches!(edit, Edit::Query) && profile.query_draft().has_file_on_disk();
        let initial = match edit {
            Edit::Database => profile.draft.value(Field::Database).to_owned(),
            Edit::Table => profile.object_name().to_owned(),
            Edit::Query => profile.query_draft().file_label(engine).to_owned(),
            Edit::Column(ColumnEdit::Rename(position) | ColumnEdit::Delete(position)) => {
                let Some(name) = profile
                    .rows_mut()
                    .labels()
                    .get(position)
                    .map(|name| (*name).to_owned())
                else {
                    return;
                };
                name
            }
        };
        if edit.deletes() {
            let stamp = profile.review_revision.capture();
            let field = format!("{}.{}", profile.object_name(), initial);
            let loss = profile
                .rows()
                .filter(|rows| !rows.grid().0.rows.is_empty())
                .map(|_| "Values in this column will be removed.");
            let confirmation = crate::desktop::dialog::confirm(
                "Delete column?",
                field,
                "This changes the structure of the offline demo table.".into(),
                loss,
                "Delete",
                window,
                cx,
            );
            cx.spawn_in(window, async move |view, cx| {
                if confirmation.recv().await != Ok(true) {
                    return;
                }
                let _ = view.update_in(cx, |view, window, cx| {
                    let result = if stamp.is_current() {
                        view.apply_workspace_edit(index, engine, edit, &initial, window, cx)
                    } else {
                        Err("The table changed. Review it again before deleting the column.")
                    };
                    if let Err(message) = result {
                        window.show_toast(ToastMessage::error(message), cx);
                    }
                });
            })
            .detach();
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial.clone())
                .validate(|value, _| value.len() <= 128)
        });
        let error: Entity<Option<&'static str>> = cx.new(|_| None);
        let stamp = Rc::new(profile.review_revision.capture());
        let workbench = cx.weak_entity();
        let focus = input.read(cx).focus_handle(cx);
        crate::desktop::dialog::open(window, cx, move |dialog, _, _| {
            let input = input.clone();
            let input_for_form = input.clone();
            let status = error.clone();
            let error = error.clone();
            let workbench = workbench.clone();
            let stamp = stamp.clone();
            dialog
                .width(px(360.))
                .centered()
                .entrance(gpui_kit::component::dialog::DialogEntrance::None)
                .title(edit.title())
                .overlay_closable(false)
                .content(move |content, _, cx| {
                    let description = match edit {
                        Edit::Query if on_disk => "Renames the file in its current folder. Save to write any edits to the renamed file.",
                        Edit::Query => "Names the draft. Save it to create a file on disk.",
                        Edit::Column(_) => "This changes the demo table and its view.",
                        _ => "This changes the demo workspace name.",
                    };
                    content.child(
                        pane()
                            .gap_2()
                            .child(Label::new(description).text_color(cx.theme().muted_foreground))
                            .child(Input::new(&input_for_form).aria_label(edit.title()))
                            .children(
                                status.read(cx).map(|message| {
                                    Label::new(message).text_color(cx.theme().danger)
                                }),
                            ),
                    )
                })
                .footer(
                    crate::desktop::dialog::actions()
                        .child(
                            crate::desktop::dialog::action_button("cancel-workspace-edit")
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            crate::desktop::dialog::action_button("apply-workspace-edit")
                                .primary()
                                .label("Apply")
                                .on_click(move |_, window, cx| {
                                    let value = input.read(cx).value().trim().to_owned();
                                    let result = if stamp.is_current() {
                                        workbench
                                            .update(cx, |view, cx| {
                                                view.apply_workspace_edit(
                                                    index, engine, edit, &value, window, cx,
                                                )
                                            })
                                            .unwrap_or(Err("The workspace is no longer available."))
                                    } else {
                                        Err("The workspace changed. Open this action again.")
                                    };
                                    match result {
                                        Ok(()) => window.close_dialog(cx),
                                        Err(message) => error.update(cx, |error, cx| {
                                            *error = Some(message);
                                            cx.notify();
                                            cx.refresh_windows();
                                        }),
                                    }
                                }),
                        ),
                )
        });
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
    }

    fn apply_workspace_edit(
        &mut self,
        index: usize,
        engine: Engine,
        edit: Edit,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let profile = &mut self.profiles[index];
        if engine != profile.draft.engine {
            return Err("The connection engine changed.");
        }
        if matches!(edit, Edit::Query) {
            return self.rename_query_file(index, engine, name, window, cx);
        }
        if !edit.allowed(&profile.draft) {
            return Err("This demo object is read-only or outside the selected catalog scope.");
        }
        if !edit.deletes() && !demo::identifier(name) {
            return Err(
                "Use lowercase letters, numbers, and underscores. Start with a letter or underscore.",
            );
        }
        if profile
            .rows()
            .is_some_and(|rows| rows.count() != 0 || !rows.can_stage())
        {
            return Err("Finish or discard the staged row changes first.");
        }
        match edit {
            Edit::Database => {
                let mut draft = profile
                    .draft
                    .clone()
                    .normalized()
                    .map_err(|_| "The connection settings are invalid.")?;
                draft.set(Field::Database, name.to_owned());
                let draft = draft
                    .normalized()
                    .map_err(|_| "Enter a valid database name.")?;
                self.save_profile(Some(index), draft, None, window, cx);
                return Ok(());
            }
            Edit::Table if profile.name_in_use(name, Some(profile.selected_table)) => {
                return Err("That name is already in use.");
            }
            Edit::Table => {
                if profile.selected_table == super::TableId::DEFAULT {
                    profile.table_names[engine as usize] = Some(name.to_owned());
                } else {
                    profile.tables[engine as usize][profile.selected_table.0 - 1].name =
                        name.to_owned();
                }
            }
            Edit::Column(column) => {
                let target = profile.object_target();
                profile
                    .rows_mut()
                    .edit_column(&target, column, name)
                    .map_err(|error| match error {
                        Issue::Duplicate => "That column name is already in use.",
                        Issue::Denied if edit.deletes() => "The identity column cannot be deleted.",
                        Issue::Limit => "The demo column limit has been reached.",
                        _ => error.message(),
                    })?;
            }
            Edit::Query => unreachable!(),
        }
        profile.invalidate_review(cx);
        profile.invalidate_query_results();
        self.refresh_rows(index, cx);
        self.persist_session(window, cx);
        Ok(())
    }
}
