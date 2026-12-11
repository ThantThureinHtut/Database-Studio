use super::{TableRef, Workbench, pane};
use crate::desktop::{
    chrome::CONTROL_HEIGHT,
    demo::{
        Action, relational,
        rows::{Issue, Outcome, Plan, Record, Rows, Scenario, VALUE_BYTES},
        structure::{ReviewStamp, Target},
    },
    profile::Engine,
    status::{Notice, State as Status, Target as StatusTarget},
    toast::{ToastMessage, ToastWindowExt},
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Icon, IndexPath, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    dialog::DialogEntrance,
    input::{Input, InputEvent, InputState},
    label::Label,
    select::{Select, SelectState},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const ROW_EDITOR_WIDTH: Pixels = px(584.);
const FIELD_HEIGHT: Pixels = px(30.);

struct Draft {
    original: Option<Record>,
    inputs: Vec<Option<Entity<InputState>>>,
    initial: Vec<String>,
    stage_focus: FocusHandle,
    _changes: Vec<Subscription>,
}

impl Draft {
    fn values(&self, cx: &App) -> Vec<String> {
        self.initial
            .iter()
            .zip(&self.inputs)
            .map(|(original, input)| {
                input.as_ref().map_or_else(
                    || original.clone(),
                    |input| input.read(cx).value().to_string(),
                )
            })
            .collect()
    }
}

struct Batch {
    plan: Plan,
    scenario: Entity<SelectState<Vec<&'static str>>>,
    confirmation: Option<Entity<InputState>>,
    outcome: Option<Outcome>,
}

enum State {
    Draft(Draft),
    Batch(Batch),
    Unavailable(Issue),
}

pub(super) struct RowTool {
    context: RowContext,
    action: Action,
    labels: Vec<String>,
    state: State,
    feedback: Option<Notice>,
    status_focus: FocusHandle,
}

pub(super) struct RowContext {
    pub table: TableRef,
    pub target: Target,
    pub stamp: ReviewStamp,
    pub workbench: WeakEntity<Workbench>,
}

impl RowContext {
    fn focus_grid(&self, window: &mut Window, cx: &App) {
        let Some(view) = self.workbench.upgrade() else {
            return;
        };
        let profile = &view.read(cx).profiles[self.table.profile];
        if let Some(results) = &profile.object_results {
            let focus = results.read(cx).entry_focus();
            window.on_next_frame(move |window, cx| focus.focus(window, cx));
        }
    }

    fn commit(
        &self,
        action: Action,
        original: Option<&Record>,
        values: Vec<String>,
        window: &Window,
        cx: &mut App,
    ) -> Result<(), Issue> {
        self.workbench
            .update(cx, |view, cx| {
                let index = self.table.profile;
                let profile = &mut view.profiles[index];
                if !self.stamp.is_current()
                    || view.active != Some(index)
                    || !profile.has_table(self.table)
                    || profile.target_for(self.table.id) != self.target
                {
                    return Err(Issue::Stale);
                }
                profile.rows_for_mut(self.table.id).commit_row(
                    &self.target,
                    action,
                    original,
                    values,
                )?;
                view.refresh_inline_grids(index, cx);
                view.persist_session(window, cx);
                Ok(())
            })
            .unwrap_or(Err(Issue::Missing))
    }
}

impl Workbench {
    pub(super) fn confirm_remove_saved_drafts(
        &mut self,
        table: TableRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &self.profiles[table.profile];
        if !profile.has_table(table) {
            return;
        }
        let stamp = profile.review_revision.capture();
        let target = profile.target_for(table.id);
        let response = crate::desktop::dialog::confirm(
            "Remove saved row drafts?",
            target.object().to_owned(),
            "This removes only row drafts saved by the previous workflow.".into(),
            Some("Saved draft edits will be removed."),
            "Remove drafts",
            window,
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            if response.recv().await != Ok(true) {
                return;
            }
            let _ = view.update_in(cx, |view, window, cx| {
                let profile = &mut view.profiles[table.profile];
                if stamp.is_current()
                    && profile.has_table(table)
                    && profile.target_for(table.id) == target
                {
                    profile.rows_for_mut(table.id).discard();
                    profile.invalidate_review(cx);
                    view.refresh_inline_grids(table.profile, cx);
                    view.persist_session(window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn open_direct_row_action(
        &mut self,
        table: TableRef,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[table.profile];
        let context = RowContext {
            table,
            target: profile.target_for(table.id),
            stamp: profile.review_revision.capture(),
            workbench: cx.weak_entity(),
        };
        let rows = profile.rows_for_mut(table.id);
        if let Action::Edit(slot) | Action::Delete(slot) = action {
            let row = match rows.editable_committed_row(slot) {
                Ok(row) => row.clone(),
                Err(issue) => {
                    show_row_error(issue, window, cx);
                    return;
                }
            };
            if matches!(action, Action::Delete(_)) {
                let target = format!(
                    "{}.{} · Row ID {}",
                    context.target.namespace,
                    context.target.object(),
                    row.id()
                );
                let response = crate::desktop::dialog::confirm(
                    "Delete row?",
                    target,
                    "You can restore the row with Undo in this table.".into(),
                    Some("This row will be removed from the table."),
                    "Delete",
                    window,
                    cx,
                );
                cx.spawn_in(window, async move |_, cx| {
                    if response.recv().await == Ok(true) {
                        let _ = cx.update(|window, cx| {
                            match context.commit(action, Some(&row), Vec::new(), window, cx) {
                                Ok(()) => context.focus_grid(window, cx),
                                Err(issue) => show_row_error(issue, window, cx),
                            }
                        });
                    }
                })
                .detach();
                return;
            }
        }

        let editor = cx.new(|cx| RowTool::new(context, action, rows, window, cx));
        self.row_dialogs
            .retain(|(_, editor)| editor.upgrade().is_some());
        self.row_dialogs
            .push((window.window_handle(), editor.downgrade()));
        let focus = editor.read(cx).entry_focus(cx);
        let title = action.label(table.engine);
        window.open_dialog(cx, move |dialog, window, _| {
            dialog
                .centered()
                .entrance(DialogEntrance::None)
                .overlay_closable(false)
                .w((window.viewport_size().width - px(48.)).clamp(px(220.), px(600.)))
                .title(title.clone())
                .child(
                    pane()
                        .id("direct-row-editor")
                        .max_h(window.viewport_size().height * 0.7)
                        .overflow_y_scroll()
                        .child(editor.clone()),
                )
        });
        window.on_next_frame(move |window, cx| {
            if let Some(focus) = focus {
                focus.focus(window, cx);
            }
        });
    }
}

fn show_row_error(issue: Issue, window: &mut Window, cx: &mut App) {
    window.show_toast(ToastMessage::error(issue.message()), cx);
}

impl RowTool {
    pub(super) fn new(
        context: RowContext,
        action: Action,
        rows: &Rows,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state =
            Self::prepare(&context, action, rows, window, cx).unwrap_or_else(State::Unavailable);
        Self {
            context,
            action,
            labels: rows.labels().into_iter().map(str::to_owned).collect(),
            state,
            feedback: None,
            status_focus: cx.focus_handle(),
        }
    }

    fn prepare(
        context: &RowContext,
        action: Action,
        rows: &Rows,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<State, Issue> {
        let state = if action == Action::ReviewRows {
            let plan = rows.plan(context.target.clone())?;
            let scenario = cx.new(|cx| {
                SelectState::new(
                    Scenario::ALL
                        .iter()
                        .map(|scenario| scenario.label())
                        .collect::<Vec<_>>(),
                    Some(IndexPath::default().row(0)),
                    window,
                    cx,
                )
            });
            let confirmation = plan.contains_delete().then(|| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("Exact object name")
                        .validate(|value, _| value.len() <= VALUE_BYTES)
                })
            });
            State::Batch(Batch {
                plan,
                scenario,
                confirmation,
                outcome: None,
            })
        } else {
            let (original, initial) = match action {
                Action::Add => (None, vec![String::new(); rows.labels().len()]),
                Action::Edit(slot) if relational(context.target.engine) => {
                    let row = rows.editable_committed_row(slot)?;
                    (Some(row.clone()), row.values.clone())
                }
                Action::Edit(slot) | Action::Delete(slot) => {
                    let (original, visible) = rows.draft(slot).ok_or(Issue::Missing)?;
                    (Some(original.clone()), visible.values.clone())
                }
                _ => return Err(Issue::Denied),
            };
            let inputs: Vec<_> = initial
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    let editable = match action {
                        Action::Add => true,
                        Action::Edit(_) => {
                            index
                                >= if context.target.engine == Engine::Redis {
                                    2
                                } else {
                                    1
                                }
                        }
                        _ => false,
                    };
                    editable.then(|| {
                        cx.new(|cx| {
                            InputState::new(window, cx)
                                .validate(|value, _| value.len() <= VALUE_BYTES)
                                .default_value(value.clone())
                        })
                    })
                })
                .collect();
            let changes = if action == Action::Add && relational(context.target.engine) {
                inputs
                    .iter()
                    .flatten()
                    .map(|input| {
                        cx.subscribe(input, |view, _, event: &InputEvent, cx| {
                            if matches!(event, InputEvent::Change) {
                                view.validate_add_row_draft(cx);
                            }
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            State::Draft(Draft {
                original,
                initial,
                inputs,
                stage_focus: cx.focus_handle(),
                _changes: changes,
            })
        };
        Ok(state)
    }

    pub(super) fn entry_focus(&self, cx: &App) -> Option<FocusHandle> {
        match &self.state {
            State::Draft(draft) => Some(draft.inputs.iter().flatten().next().map_or_else(
                || draft.stage_focus.clone(),
                |input| input.read(cx).focus_handle(cx),
            )),
            State::Batch(batch) => Some(batch.confirmation.as_ref().map_or_else(
                || batch.scenario.read(cx).focus_handle(cx),
                |input| input.read(cx).focus_handle(cx),
            )),
            State::Unavailable(_) => Some(self.status_focus.clone()),
        }
    }

    fn validate_add_row_draft(&mut self, cx: &mut Context<Self>) {
        let State::Draft(draft) = &self.state else {
            return;
        };
        self.feedback = self.context.workbench.upgrade().and_then(|workbench| {
            let profile = &workbench.read(cx).profiles[self.context.table.profile];
            if !profile.has_table(self.context.table) {
                return None;
            }
            profile
                .rows_for(self.context.table.id)?
                .validate_insert(&draft.values(cx), true)
                .err()
                .map(|issue| self.issue_notice(&issue))
        });
        cx.notify();
    }

    fn direct(&self) -> bool {
        relational(self.context.target.engine)
            && matches!(self.action, Action::Add | Action::Edit(_))
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        let State::Draft(draft) = &self.state else {
            return false;
        };
        draft
            .inputs
            .iter()
            .zip(&draft.initial)
            .any(|(input, initial)| {
                input
                    .as_ref()
                    .is_some_and(|input| input.read(cx).value().as_ref() != initial)
            })
    }

    pub(super) fn stage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let State::Draft(draft) = &self.state else {
            return false;
        };
        let values = draft.values(cx);
        if self.direct() {
            match self
                .context
                .commit(self.action, draft.original.as_ref(), values, window, cx)
            {
                Ok(()) => {
                    window.close_dialog(cx);
                    self.context.focus_grid(window, cx);
                    self.state = State::Unavailable(Issue::Stale);
                    cx.notify();
                    return true;
                }
                Err(issue) => self.feedback = Some(self.issue_notice(&issue)),
            }
            cx.notify();
            return false;
        }

        let (index, action, current) = (
            self.context.table.profile,
            self.action,
            self.context.stamp.is_current(),
        );
        let result = self.context.workbench.update(cx, |view, cx| {
            if !current || view.active != Some(index) {
                return Err(Issue::Stale);
            }
            let profile = &mut view.profiles[index];
            if !profile.has_table(self.context.table) {
                return Err(Issue::Stale);
            }
            let target = profile.target_for(self.context.table.id);
            if target != self.context.target {
                return Err(Issue::Stale);
            }
            profile.rows_for_mut(self.context.table.id).stage(
                &target,
                action,
                draft.original.clone(),
                values,
            )?;
            view.refresh_rows(index, cx);
            view.persist_session(window, cx);
            view.close_tool(index, cx);
            let profile = &view.profiles[index];
            if let Some(results) = &profile.object_results {
                let focus = results.read(cx).entry_focus();
                focus.focus(window, cx);
            }
            Ok(())
        });
        let saved = matches!(result, Ok(Ok(())));
        self.feedback = result
            .ok()
            .and_then(Result::err)
            .map(|issue| self.issue_notice(&issue));
        cx.notify();
        saved
    }

    fn run(&mut self, window: &Window, cx: &mut Context<Self>) {
        let State::Batch(batch) = &mut self.state else {
            return;
        };
        if batch.outcome.is_some() {
            return;
        }
        let confirmation = batch
            .confirmation
            .as_ref()
            .map(|input| input.read(cx).value())
            .unwrap_or_default();
        let scenario = batch
            .scenario
            .read(cx)
            .selected_value()
            .and_then(|label| {
                Scenario::ALL
                    .into_iter()
                    .find(|scenario| scenario.label() == *label)
            })
            .unwrap_or(Scenario::Normal);
        let (index, current) = (self.context.table.profile, self.context.stamp.is_current());
        let outcome = self
            .context
            .workbench
            .update(cx, |view, cx| {
                let active = view.active == Some(index);
                let profile = &mut view.profiles[index];
                if !profile.has_table(self.context.table) {
                    return Outcome::Stale;
                }
                let target = profile.target_for(self.context.table.id);
                let outcome = profile.rows_for_mut(self.context.table.id).simulate(
                    &mut batch.plan,
                    &target,
                    current && active,
                    confirmation.as_ref(),
                    scenario,
                );
                view.refresh_rows(index, cx);
                view.persist_session(window, cx);
                outcome
            })
            .unwrap_or(Outcome::Stale);
        if outcome == Outcome::Confirmation {
            self.feedback = Some(
                Notice::new(Status::NotApplied, self.status_target())
                    .detail("Enter the exact object name shown above."),
            );
        } else {
            self.feedback = None;
            batch.outcome = Some(outcome);
        }
        cx.notify();
    }

    fn status_target(&self) -> StatusTarget {
        StatusTarget::profile(
            self.context.table.profile,
            self.context.target.engine,
            "Rows",
        )
    }

    fn issue_notice(&self, issue: &Issue) -> Notice {
        let state = match issue {
            Issue::Denied => Status::Denied,
            Issue::Stale => Status::Stale,
            Issue::Duplicate => Status::Conflict,
            Issue::Empty => Status::Empty,
            Issue::Unreconciled => Status::Unknown,
            Issue::Missing
            | Issue::Invalid
            | Issue::ColumnValues
            | Issue::Required
            | Issue::SavedDraft
            | Issue::Limit => Status::NotApplied,
        };
        Notice::new(state, self.status_target()).detail(issue.message())
    }

    fn target_header(&self, cx: &App) -> Div {
        let object = if self.context.target.engine == Engine::Redis {
            format!(
                "{} · {}",
                self.context.target.namespace,
                self.context.target.object()
            )
        } else {
            format!(
                "{}.{}",
                self.context.target.namespace,
                self.context.target.object()
            )
        };
        pane()
            .gap_1()
            .child(
                div()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(object),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_x_2()
                    .text_size(px(12.))
                    .text_color(cx.theme().muted_foreground)
                    .child(self.context.target.connection.clone())
                    .child("·")
                    .child(self.context.target.engine.name())
                    .child("·")
                    .child(self.context.target.environment),
            )
            .child(
                Label::new(self.context.target.endpoint.clone())
                    .text_size(px(12.))
                    .text_color(cx.theme().muted_foreground),
            )
    }

    fn cancel_form(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.direct() {
            window.close_dialog(cx);
            return;
        }
        let _ = self.context.workbench.update(cx, |view, cx| {
            if view.active == Some(self.context.table.profile) {
                view.close_tool(self.context.table.profile, cx);
                view.focus_workspace(window, cx);
            }
        });
    }

    fn draft_field(
        index: usize,
        name: &str,
        input: Option<&Entity<InputState>>,
        value: &str,
        cx: &App,
    ) -> Div {
        let theme = cx.theme();
        let control = match input {
            Some(input) => Input::new(input)
                .min_h(FIELD_HEIGHT)
                .px_2()
                .text_size(px(13.))
                .aria_label(name.to_owned())
                .accessibility_id(format!("row-field-{index}"))
                .into_any_element(),
            None => div()
                .min_h(FIELD_HEIGHT)
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .bg(theme.secondary)
                .child(div().flex_1().min_w_0().child(if value.is_empty() {
                    "Empty string".to_owned()
                } else {
                    value.to_owned()
                }))
                .child(
                    Icon::new(IconName::LockKeyhole)
                        .size(px(14.))
                        .flex_shrink_0()
                        .text_color(theme.muted_foreground),
                )
                .into_any_element(),
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_4()
            .gap_y_1()
            .child(
                div()
                    .w(px(112.))
                    .max_w_full()
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground)
                    .child(name.to_owned()),
            )
            .child(
                div()
                    .flex_1()
                    .flex_basis(px(168.))
                    .min_w_0()
                    .max_w_full()
                    .child(control),
            )
    }

    fn draft_form(&self, draft: &Draft, cx: &Context<Self>) -> Stateful<Div> {
        let deleting = matches!(self.action, Action::Delete(_));
        let theme = cx.theme();
        pane()
            .id("row-editor-card")
            .w_full()
            .max_w(ROW_EDITOR_WIDTH)
            .overflow_hidden()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(
                self.target_header(cx)
                    .px_4()
                    .py_3()
                    .rounded_tl(theme.radius_lg - px(1.))
                    .rounded_tr(theme.radius_lg - px(1.))
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(theme.title_bar),
            )
            .child(
                pane()
                    .id("row-editor-fields")
                    .gap_3()
                    .p_4()
                    .when(deleting, |body| {
                        body.child(
                            Label::new(
                                "The row stays visible until you review and apply the deletion.",
                            )
                            .text_color(theme.muted_foreground),
                        )
                    })
                    .children(
                        self.labels
                            .iter()
                            .zip(&draft.inputs)
                            .zip(&draft.initial)
                            .enumerate()
                            .map(|(index, ((name, input), value))| {
                                Self::draft_field(index, name, input.as_ref(), value, cx)
                            }),
                    )
                    .children(self.feedback.as_ref().map(|notice| {
                        notice
                            .clone()
                            .render("row-feedback", Some(&self.status_focus), cx)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .bg(theme.secondary)
                    .rounded_bl(theme.radius_lg - px(1.))
                    .rounded_br(theme.radius_lg - px(1.))
                    .border_t_1()
                    .border_color(theme.border)
                    .children((!self.direct()).then(|| {
                        div()
                            .flex_1()
                            .flex_basis(px(175.))
                            .min_w_0()
                            .text_size(px(12.))
                            .text_color(theme.muted_foreground)
                            .child("Review pending changes in Data before applying.")
                    }))
                    .child(
                        Button::new("cancel-record").label("Cancel").on_click(
                            cx.listener(|view, _, window, cx| view.cancel_form(window, cx)),
                        ),
                    )
                    .child(
                        Button::new("stage-record")
                            .h(px(CONTROL_HEIGHT))
                            .primary()
                            .track_focus(&draft.stage_focus)
                            .label(match self.action {
                                Action::Add if self.direct() => "Add row",
                                Action::Edit(_) if self.direct() => "Save changes",
                                _ if deleting => "Stage deletion",
                                _ => "Stage changes",
                            })
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.stage(window, cx);
                            })),
                    ),
            )
    }

    fn values(&self, label: &'static str, record: Option<&Record>, cx: &App) -> Div {
        pane()
            .flex_1()
            .min_w(px(125.))
            .gap_1()
            .child(Label::new(label).font_weight(FontWeight::SEMIBOLD))
            .when(record.is_none(), |body| {
                body.child(Label::new("No record").text_color(cx.theme().muted_foreground))
            })
            .children(
                record
                    .into_iter()
                    .flat_map(|record| self.labels.iter().zip(&record.values))
                    .map(|(name, value)| {
                        pane()
                            .child(
                                Label::new(name.clone())
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(Label::new(if value.is_empty() {
                                "Empty string".into()
                            } else {
                                value.clone()
                            }))
                    }),
            )
    }

    fn batch(&self, batch: &Batch, cx: &Context<Self>) -> Div {
        let outcome = batch.outcome.as_ref();
        let destructive = batch.plan.contains_delete();
        let identity = if self.context.target.engine == Engine::Redis {
            "Key"
        } else {
            "ID"
        };
        pane().gap_3()
            .child(Label::new(format!("{} staged {}", batch.plan.changes().len(), crate::desktop::demo::record_noun(self.context.target.engine).to_owned() + if batch.plan.changes().len() == 1 { "" } else { "s" })))
            .children(destructive.then(|| {
                Label::new("Destructive change. A delete removes the listed records. Check the target and IDs.")
                    .text_color(cx.theme().danger)
            }))
            .children(batch.plan.changes().iter().map(|change| {
                pane().gap_2().border_1().border_color(cx.theme().border).rounded_md().p_2()
                    .child(Label::new(format!("{} · {identity} {}", change.kind().label(), change.id())).font_weight(FontWeight::SEMIBOLD))
                    .child(div().flex().flex_wrap().gap_3()
                        .child(self.values("Before", change.before.as_ref(), cx))
                        .child(self.values("After", change.after.as_ref(), cx))
                        .children(match outcome {
                            Some(Outcome::Conflict { id, current }) if id == change.id() => Some(self.values("Current sample", current.as_ref(), cx)),
                            _ => None,
                        }))
            }))
            .child(if let Some(outcome) = outcome {
                div().child(
                    outcome_notice(outcome, self.status_target())
                        .render("row-outcome", Some(&self.status_focus), cx)
                        .children(matches!(outcome, Outcome::Unknown).then(|| {
                            Button::new("inspect-unknown-rows").small().outline().label("Go to Data")
                                .on_click(cx.listener(|review, _, window, cx| {
                                    let index = review.context.table.profile;
                                    let _ = review.context.workbench.update(cx, |workbench, cx| {
                                        if workbench.active == Some(index) {
                                            workbench.close_tool(index, cx);
                                            workbench.profiles[index].object_status_focus.focus(window, cx);
                                        }
                                    });
                                }))
                        }))
                )
            } else {
                pane().gap_2()
                    .when_some(batch.confirmation.as_ref(), |form, input| {
                        form.child(Label::new(format!("Type {} to confirm deletion.", self.context.target.object())))
                            .child(Input::new(input).small().aria_label("Exact object name"))
                    })
                    .child(div().flex().items_center().flex_wrap().gap_2()
                        .child(Label::new("Demo outcome"))
                        .child(div().w(px(170.)).child(Select::new(&batch.scenario).small().accessibility_label("Demo outcome")))
                        .child(Button::new("simulate-row-apply").small().primary().label("Simulate apply")
                            .on_click(cx.listener(|view, _, window, cx| view.run(window, cx))))
                    )
            })
    }
}

impl Render for RowTool {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.context.stamp.is_current();
        let body = match (&self.state, current) {
            (_, false) => div().child(
                Notice::new(Status::Stale, self.status_target())
                    .detail("Open a new review from Data.")
                    .render("stale-row-review", Some(&self.status_focus), cx),
            ),
            (State::Draft(draft), true) => return pane().child(self.draft_form(draft, cx)),
            (State::Batch(batch), true) => self.batch(batch, cx),
            (State::Unavailable(issue), true) => div().child(self.issue_notice(issue).render(
                "row-issue",
                Some(&self.status_focus),
                cx,
            )),
        };
        pane()
            .gap_3()
            .child(self.target_header(cx))
            .child(body)
            .children(
                current
                    .then_some(self.feedback.as_ref())
                    .flatten()
                    .map(|notice| {
                        notice
                            .clone()
                            .render("row-feedback", Some(&self.status_focus), cx)
                    }),
            )
    }
}

fn outcome_notice(outcome: &Outcome, target: StatusTarget) -> Notice {
    let (state, detail) = match outcome {
        Outcome::Applied(_) => (Status::Committed, "Changes applied to the sample records."),
        Outcome::Unknown => (Status::Unknown, "Open Data to check the sample rows."),
        Outcome::Conflict { .. } => (
            Status::Conflict,
            "A sample record changed. Discard the staged changes and start from the current rows.",
        ),
        Outcome::Denied => (Status::Denied, Issue::Denied.message()),
        Outcome::Stale => (Status::Stale, Issue::Stale.message()),
        Outcome::Confirmation | Outcome::Used => {
            (Status::NotApplied, "This review cannot be applied.")
        }
    };
    Notice::new(state, target).detail(detail)
}
