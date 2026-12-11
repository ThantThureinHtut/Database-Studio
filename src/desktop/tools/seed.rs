use crate::desktop::chrome::command;
use crate::desktop::demo::{
    seed::{DEFAULT_ROWS, Error, MAX_ROWS, MIN_ROWS, Plan, Schema, row_count},
    structure::Target,
};
use crate::desktop::status::{Notice, State as Status, Target as StatusTarget};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::{
    ActiveTheme, Disableable, IndexPath, Sizable,
    button::ButtonVariants,
    input::{Input, InputEvent, InputState},
    label::Label,
    select::{Select, SelectState},
};
use gpui_kit::{prelude::FluentBuilder, *};

enum Step {
    Draft(Option<Result<Plan, Error>>),
    Review(Plan),
    Finished,
}

pub struct SeedStudio {
    target: Target,
    schema: Schema,
    picker: Entity<SelectState<Vec<&'static str>>>,
    count: Entity<InputState>,
    step: Step,
    review_focus: FocusHandle,
    back_focus: FocusHandle,
    status_focus: FocusHandle,
    _subscriptions: [Subscription; 2],
}

impl SeedStudio {
    pub fn new(target: Target, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let schema = Schema::default();
        let picker = cx.new(|cx| {
            SelectState::new(
                Schema::ALL.map(Schema::name).to_vec(),
                Some(IndexPath::default().row(schema as usize)),
                window,
                cx,
            )
        });
        let count = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(DEFAULT_ROWS)
                .validate(|text, _| text.len() <= 16)
        });
        let subscriptions = [
            cx.observe(&picker, |view, picker, cx| {
                let selection = picker.read(cx).selected_value();
                if let Some(schema) = Schema::ALL
                    .into_iter()
                    .find(|schema| selection.is_some_and(|name| *name == schema.name()))
                    && view.schema != schema
                {
                    view.schema = schema;
                    view.reset(cx);
                }
            }),
            cx.subscribe(&count, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.reset(cx);
                }
            }),
        ];
        Self {
            target,
            schema,
            picker,
            count,
            step: Step::Draft(None),
            review_focus: cx.focus_handle(),
            back_focus: cx.focus_handle(),
            status_focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    pub fn can_resume(&self) -> bool {
        !matches!(self.step, Step::Finished)
    }

    pub fn entry_focus(&self, cx: &App) -> FocusHandle {
        match self.step {
            Step::Draft(_) => self.picker.read(cx).focus_handle(cx),
            Step::Review(_) => self.back_focus.clone(),
            Step::Finished => self.status_focus.clone(),
        }
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.step = Step::Draft(None);
        cx.notify();
    }

    fn move_to_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.step, Step::Draft(Some(Ok(_))))
            && let Step::Draft(Some(Ok(plan))) =
                std::mem::replace(&mut self.step, Step::Draft(None))
        {
            self.step = Step::Review(plan);
            if window.last_input_was_keyboard() {
                self.back_focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    fn draft(&self, result: Option<&Result<Plan, Error>>, cx: &Context<Self>) -> Div {
        let invalid_count = row_count(&self.count.read(cx).value()).err();
        let feedback = invalid_count
            .as_ref()
            .or_else(|| result.and_then(|result| result.as_ref().err()));
        let plan = result.and_then(|result| result.as_ref().ok());

        column()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_2()
                    .child(
                        column()
                            .w(px(216.))
                            .max_w_full()
                            .gap_1()
                            .child(Label::new("Fixture schema"))
                            .child(
                                Select::new(&self.picker)
                                    .small()
                                    .accessibility_label("Fixture schema"),
                            ),
                    )
                    .child(
                        column()
                            .w(px(108.))
                            .gap_1()
                            .child(Label::new(format!("Rows ({MIN_ROWS}–{MAX_ROWS})")))
                            .child(
                                Input::new(&self.count)
                                    .small()
                                    .aria_label("Row count, 1 to 12"),
                            ),
                    )
                    .child(
                        command("preview-seed", Glyph::Eye, "Generate preview")
                            .primary()
                            .disabled(invalid_count.is_some())
                            .on_click(cx.listener(|view, _, _, cx| {
                                let count = view.count.read(cx).value();
                                view.step = Step::Draft(Some(Plan::preview(
                                    &view.target,
                                    view.schema,
                                    &count,
                                )));
                                cx.notify();
                            })),
                    ),
            )
            .child(section_heading("Sample preview", cx))
            .child(match plan {
                Some(plan) => table(plan, cx).into_any_element(),
                None => div()
                    .p_3()
                    .border_1()
                    .rounded_md()
                    .border_color(cx.theme().border)
                    .child(
                        Label::new("Generate a preview to see sample rows.")
                            .text_color(cx.theme().muted_foreground),
                    )
                    .into_any_element(),
            })
            .children(feedback.map(|error| {
                Notice::seed_error(self.status_target(), error).render(
                    "seed-validation",
                    Some(&self.status_focus),
                    cx,
                )
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .children(plan.map(|plan| {
                        Label::new(format!("{} validated {}", plan.len(), row_word(plan)))
                    }))
                    .child(
                        command("review-seed", Glyph::ShieldCheck, "Review plan")
                            .outline()
                            .track_focus(&self.review_focus)
                            .disabled(plan.is_none())
                            .on_click(
                                cx.listener(|view, _, window, cx| view.move_to_review(window, cx)),
                            ),
                    ),
            )
    }

    fn status_target(&self) -> StatusTarget {
        StatusTarget::fixture(self.target.engine, self.schema.name())
    }

    fn review(&self, plan: &Plan, cx: &Context<Self>) -> Div {
        column()
            .gap_3()
            .child(section_heading("Review seed plan", cx))
            .child(
                column()
                    .gap_1()
                    .child(Label::new(format!(
                        "Proposed insert · {} {} into {}",
                        plan.len(),
                        row_word(plan),
                        plan.schema().name(),
                    )))
                    .child(
                        Label::new("No foreign-key dependencies. This demo is preview-only.")
                            .text_color(cx.theme().muted_foreground),
                    ),
            )
            .child(table(plan, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        command("back-to-seed-preview", Glyph::ArrowLeft, "Back to preview")
                            .outline()
                            .track_focus(&self.back_focus)
                            .on_click(cx.listener(|view, _, window, cx| {
                                if let Step::Review(plan) =
                                    std::mem::replace(&mut view.step, Step::Draft(None))
                                {
                                    view.step = Step::Draft(Some(Ok(plan)));
                                    if window.last_input_was_keyboard() {
                                        view.review_focus.focus(window, cx);
                                    }
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        command("finish-seed-review", Glyph::Check, "Finish review")
                            .primary()
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.step = Step::Finished;
                                view.status_focus.focus(window, cx);
                                cx.notify();
                            })),
                    ),
            )
    }
}

impl Render for SeedStudio {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        column()
            .id("seed-studio")
            .gap_3()
            .child(
                column()
                    .gap_1()
                    .child(
                        Label::new(format!(
                            "{} · {} · {}",
                            self.target.connection,
                            self.target.engine.name(),
                            self.target.environment,
                        ))
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        Label::new("Source: Local synthetic fixtures")
                            .text_size(px(12.))
                            .text_color(cx.theme().muted_foreground),
                    ),
            )
            .child(match &self.step {
                Step::Draft(result) => self.draft(result.as_ref(), cx).into_any_element(),
                Step::Review(plan) => self.review(plan, cx).into_any_element(),
                Step::Finished => Notice::new(Status::Complete, self.status_target())
                    .detail("Review complete. Sample data is unchanged.")
                    .render("seed-review-complete", Some(&self.status_focus), cx)
                    .into_any_element(),
            })
    }
}

fn row_word(plan: &Plan) -> &'static str {
    if plan.len() == 1 { "row" } else { "rows" }
}

fn column() -> Div {
    div().flex().flex_col().min_w_0()
}

fn section_heading(label: &'static str, cx: &App) -> Div {
    div()
        .pt_2()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(Label::new(label).font_weight(FontWeight::SEMIBOLD))
}

fn table(plan: &Plan, cx: &App) -> impl IntoElement {
    column()
        .id("seed-preview-grid")
        .border_1()
        .border_color(cx.theme().border)
        .rounded_md()
        .overflow_x_scroll()
        .child(
            column()
                .min_w(px(364.))
                .child(table_row(plan.headers(), true, cx))
                .children(plan.rows().map(|row| table_row(row, false, cx))),
        )
}

fn table_row<T: Into<SharedString>>(cells: [T; 3], header: bool, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .min_h(px(28.))
        .px_2()
        .gap_2()
        .text_size(px(12.))
        .when(header, |row| {
            row.bg(cx.theme().muted).font_weight(FontWeight::SEMIBOLD)
        })
        .when(!header, |row| {
            row.border_t_1()
                .border_color(cx.theme().border)
                .font_family(cx.theme().mono_font_family.clone())
        })
        .children(cells.into_iter().enumerate().map(|(index, cell)| {
            div()
                .when(index == 0, |cell| cell.w(px(40.)).flex_none())
                .when(index > 0, |cell| cell.flex_1())
                .child(cell.into())
        }))
}
