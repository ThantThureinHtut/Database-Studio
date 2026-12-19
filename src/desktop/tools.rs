mod converter;
mod relationships;
mod seed;
mod structure;

pub use converter::Converter;
pub use relationships::Relationships;
pub(super) use relationships::{Graph, trace};
pub use seed::SeedStudio;

use self::structure::StructureEditor;
use super::demo::relational;
use super::demo::{
    Action,
    structure::{ColumnSnapshot, Error, Plan, ReviewStamp, Target},
};
use super::live_catalog::create_plan::CreatePlan;
use super::profile::Engine;
use super::status::{Notice, State as Status, Target as StatusTarget};
use gpui_kit::component::{
    ActiveTheme,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    label::Label,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

actions!(datastudio_definition, [SaveDefinition]);

pub(super) fn init(cx: &mut App) {
    structure::init(cx);
    let key = if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    cx.bind_keys([KeyBinding::new(
        key,
        SaveDefinition,
        Some("DataStudioDefinition"),
    )]);
}

type ApplyDefinition = Rc<dyn Fn(&Plan, &mut Window, &mut App) -> Result<(), &'static str>>;
type ReviewLiveCreate =
    Rc<dyn Fn(CreatePlan, EntityId, &mut Window, &mut App) -> Result<(), &'static str>>;

struct LiveCreate {
    namespace: Option<String>,
    review: ReviewLiveCreate,
}

pub struct Review {
    action: Action,
    target: Target,
    status_target: StatusTarget,
    stamp: ReviewStamp,
    structure: StructureEditor,
    confirmation: Entity<InputState>,
    review_focus: FocusHandle,
    finish_focus: FocusHandle,
    preview: Option<Plan>,
    review_attempted: bool,
    feedback: Option<Notice>,
    status_focus: FocusHandle,
    finished: bool,
    destination: Option<String>,
    apply: Option<ApplyDefinition>,
    live_create: Option<LiveCreate>,
}

impl Review {
    pub fn new(
        action: Action,
        target: Target,
        status_target: StatusTarget,
        stamp: ReviewStamp,
        columns: Option<ColumnSnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let structure = StructureEditor::new(action, target.engine, columns, window, cx);
        Self {
            action,
            target,
            status_target,
            stamp,
            structure,
            confirmation: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Exact name or ID")
                    .validate(|text, _| text.len() <= 1024)
            }),
            review_focus: cx.focus_handle(),
            finish_focus: cx.focus_handle(),
            preview: None,
            review_attempted: false,
            feedback: None,
            status_focus: cx.focus_handle(),
            finished: false,
            destination: None,
            apply: None,
            live_create: None,
        }
    }

    pub fn destination(&self) -> Option<&str> {
        self.destination.as_deref()
    }

    pub fn update_destination(&mut self, path: String, cx: &mut Context<Self>) {
        self.destination = Some(path);
        cx.notify();
    }

    pub fn with_apply(
        mut self,
        destination: Option<String>,
        apply: impl Fn(&Plan, &mut Window, &mut App) -> Result<(), &'static str> + 'static,
    ) -> Self {
        self.destination = destination;
        self.apply = Some(Rc::new(apply));
        self
    }

    pub(in crate::desktop) fn with_live_create(
        mut self,
        namespace: Option<String>,
        review: impl Fn(CreatePlan, EntityId, &mut Window, &mut App) -> Result<(), &'static str>
        + 'static,
    ) -> Self {
        self.live_create = Some(LiveCreate {
            namespace,
            review: Rc::new(review),
        });
        self
    }

    pub fn is_definition(&self) -> bool {
        relational(self.target.engine) && matches!(self.action, Action::Create | Action::AddField)
    }

    pub fn definition_dirty(&self, cx: &App) -> bool {
        self.is_definition()
            && !self.finished
            && self.structure.definition_dirty(self.target.engine, cx)
    }

    pub fn save_definition(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.is_definition() || !self.can_resume() {
            return false;
        }
        if let Some(live) = &self.live_create {
            self.review_attempted = true;
            let request =
                self.structure
                    .live_create_plan(self.target.engine, live.namespace.as_deref(), cx);
            let review = live.review.clone();
            let error = request
                .and_then(|plan| review(plan, cx.entity().entity_id(), window, cx))
                .err();
            self.feedback = error
                .map(|message| Notice::new(Status::NotApplied, self.status_target).detail(message));
            cx.notify();
            return false;
        }
        self.review_attempted = true;
        let plan = match self.structure.prepare(&self.target, cx) {
            Ok(plan) => plan,
            Err(_) => {
                self.feedback = None;
                cx.notify();
                return false;
            }
        };
        let result = plan.finish(&self.stamp, "").and_then(|()| {
            self.apply
                .as_ref()
                .ok_or("The save action is unavailable.")?(&plan, window, cx)
        });
        self.finished = result.is_ok();
        self.feedback = result
            .err()
            .map(|message| Notice::new(Status::NotApplied, self.status_target).detail(message));
        cx.notify();
        self.finished
    }

    pub fn can_resume(&self) -> bool {
        self.stamp.is_current() && !self.finished
    }

    pub fn entry_focus(&self, cx: &App) -> FocusHandle {
        match &self.preview {
            Some(preview) => {
                if preview.exact_confirmation().is_some() {
                    self.confirmation.read(cx).focus_handle(cx)
                } else {
                    self.finish_focus.clone()
                }
            }
            None => self.structure.first_input().map_or_else(
                || self.review_focus.clone(),
                |input| input.read(cx).focus_handle(cx),
            ),
        }
    }

    fn make_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_resume() || self.preview.is_some() {
            return;
        }
        self.review_attempted = true;
        match self.structure.prepare(&self.target, cx) {
            Ok(preview) => {
                self.preview = Some(preview);
                self.feedback = None;
                self.entry_focus(cx).focus(window, cx);
            }
            Err(error) => {
                self.feedback =
                    (!self.is_definition()).then(|| structure_notice(&error, self.status_target));
            }
        }
        cx.notify();
    }

    pub(super) fn quit_plan(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if !self.is_definition() || !self.can_resume() {
            return None;
        }
        self.make_preview(window, cx);
        self.preview.as_ref().map(Plan::text)
    }

    pub(super) fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_resume() {
            return false;
        }
        let confirmation = self.confirmation.read(cx).value();
        let Some(plan) = &self.preview else {
            return false;
        };
        let outcome = plan
            .finish(&self.stamp, confirmation.as_ref())
            .and_then(|()| {
                self.apply
                    .as_ref()
                    .map_or(Ok(()), |apply| apply(plan, window, cx))
            });
        match outcome {
            Ok(()) => {
                self.finished = true;
                self.feedback = None;
            }
            Err(message) => {
                self.feedback =
                    Some(Notice::new(Status::NotApplied, self.status_target).detail(message));
            }
        }
        cx.notify();
        self.finished
    }

    fn review(&self, plan: &Plan, cx: &Context<Self>) -> Div {
        let text = plan.text();
        let identity = plan.exact_confirmation();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(Label::new("Proposed changes").font_weight(FontWeight::SEMIBOLD))
            .child(code_block(&text, cx))
            .when_some(identity, |form, id| {
                form.child(Label::new(format!("Type {id} to confirm this preview.")))
                    .child(Input::new(&self.confirmation).aria_label("Exact name or ID"))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("back-to-draft")
                            .label("Back")
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.preview = None;
                                view.feedback = None;
                                view.confirmation
                                    .update(cx, |input, cx| input.set_value("", window, cx));
                                view.entry_focus(cx).focus(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("finish-demo")
                            .primary()
                            .label(if self.apply.is_some() {
                                if self.action == Action::Create {
                                    "Create demo table"
                                } else {
                                    "Apply columns"
                                }
                            } else {
                                "Finish preview"
                            })
                            .track_focus(&self.finish_focus)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.finish(window, cx);
                            })),
                    ),
            )
    }
}

impl Render for Review {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if !self.stamp.is_current() {
            div().child(
                Notice::new(Status::Stale, self.status_target)
                    .detail("Open this action again to start a new review.")
                    .render("structure-stale", Some(&self.status_focus), cx),
            )
        } else if self.finished {
            div().child(
                Notice::new(Status::Complete, self.status_target)
                    .detail("Preview finished. The sample data is unchanged.")
                    .render("structure-complete", None, cx),
            )
        } else if let Some(preview) = &self.preview {
            self.review(preview, cx)
        } else {
            self.structure.render(self, window, cx)
        };

        let context = if let Some(destination) = &self.destination {
            format!("Create in  {destination}")
        } else if let Some(live) = &self.live_create {
            format!(
                "Create in  {} / Tables",
                live.namespace
                    .as_deref()
                    .unwrap_or(match self.target.engine {
                        Engine::Sqlite => "main",
                        Engine::Mysql => "Current database",
                        _ => "Default schema",
                    })
            )
        } else if self.is_definition() {
            format!("Namespace {}", self.target.namespace)
        } else if self.action == Action::Namespace {
            format!("{} · Server scope", self.target.endpoint)
        } else {
            format!(
                "{} · Namespace {}",
                self.target.endpoint, self.target.namespace
            )
        };
        div()
            .id("structure-editor")
            .when(self.is_definition(), |view| {
                view.key_context("DataStudioDefinition")
                    .on_action(cx.listener(|view, _: &SaveDefinition, window, cx| {
                        view.save_definition(window, cx);
                    }))
            })
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(px(12.))
                    .when(!self.is_definition(), |details| {
                        details.child(Label::new(format!(
                            "{} · {} · {}",
                            self.target.connection,
                            self.target.engine.name(),
                            self.target.environment
                        )))
                    })
                    .child(Label::new(context).text_color(cx.theme().muted_foreground)),
            )
            .child(body)
            .children(
                (self.stamp.is_current() && (self.preview.is_some() || self.is_definition()))
                    .then_some(self.feedback.as_ref())
                    .flatten()
                    .map(|notice| {
                        notice
                            .clone()
                            .render("structure-feedback", Some(&self.status_focus), cx)
                    }),
            )
    }
}

fn code_block(code: &str, cx: &App) -> Div {
    div()
        .w_full()
        .p_3()
        .rounded_md()
        .bg(cx.theme().muted)
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(px(13.))
        .child(Label::new(code.to_owned()))
}

fn structure_notice(error: &Error, target: StatusTarget) -> Notice {
    let state = if *error == Error::Denied {
        Status::Denied
    } else {
        Status::NotApplied
    };
    Notice::new(state, target).detail(error.message())
}
