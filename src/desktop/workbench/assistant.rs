use super::*;
use crate::desktop::{
    assistant::{self, Operation, Plan},
    dialog::{self, action_button},
    live_catalog::{reviewed, runtime},
    profile::Environment,
};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use std::{path::PathBuf, time::Duration};
mod chat;
pub(super) use chat::{Chat, Config};

fn explicit_target(plan: &crate::desktop::live_catalog::create_plan::CreatePlan) -> bool {
    !matches!(plan.engine(), Engine::Postgres | Engine::SqlServer) || plan.namespace().is_some()
}

const CHANGED: &str = "The connection changed. Reopen SQL Assistant.";
fn table_count(tables: &[String]) -> String {
    if tables.len() == 1 {
        "1 table".into()
    } else {
        format!("{} tables", tables.len())
    }
}

struct Assistant {
    owner: WeakEntity<Workbench>,
    index: Option<usize>,
    engine: Engine,
    profile: String,
    generation: Option<u64>,
    values: Entity<InputState>,
    typed: Entity<InputState>,
    plan: Option<Plan>,
    review: Option<reviewed::Review>,
    path: Option<PathBuf>,
    error: Option<&'static str>,

    pending: Option<tokio::task::AbortHandle>,
    preferences: Preferences,
}

impl Drop for Assistant {
    fn drop(&mut self) {
        if let Some(job) = self.pending.take() {
            job.abort()
        }
    }
}

impl Workbench {
    fn review_proposal(&mut self, plan: Plan, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let profile = self.active.and_then(|i| self.profiles.get(i));
        if profile.is_some_and(|p| {
            p.draft.session.environment != Environment::Local || !demo::relational(p.draft.engine)
        }) {
            window.show_toast(
                ToastMessage::warning("Use a Local / Test SQL connection or the welcome screen."),
                cx,
            );
            return;
        }
        let engine = profile.map_or(Engine::Sqlite, |p| p.draft.engine);
        let name = profile
            .map_or("New database", |p| p.draft.value(Field::Name))
            .to_owned();
        let owner = cx.weak_entity();
        let state = cx.new(|cx| Assistant {
            owner,
            index: self.active,
            engine,
            profile: name,
            generation: profile.map(WorkspaceProfile::assistant_generation),
            values: cx.new(|cx| InputState::new(window, cx).validate(|v, _| v.len() <= 8192)),
            typed: cx.new(|cx| InputState::new(window, cx).validate(|v, _| v.len() <= 255)),
            plan: Some(plan),
            review: None,
            path: None,
            error: None,

            pending: None,
            preferences: self.preferences,
        });

        window.defer(cx, move |window, cx| {
            dialog::open(window, cx, move |dialog, window, _| {
                dialog
                    .centered()
                    .entrance(DialogEntrance::None)
                    .title("SQL Assistant")
                    .width(px(555.).min(window.viewport_size().width - px(30.)))
                    .overlay_closable(false)
                    .on_ok(|_, _, _| false)
                    .child(state.clone())
            });
        });
    }
}

impl Assistant {
    fn current(&self, view: &Workbench) -> bool {
        view.active == self.index
            && self.index.is_none_or(|i| {
                view.profiles.get(i).is_some_and(|p| {
                    p.draft.session.environment == Environment::Local
                        && Some(p.assistant_generation()) == self.generation
                        && p.draft.engine == self.engine
                        && p.draft.value(Field::Name) == self.profile
                })
            })
    }
    fn target(&self, cx: &App) -> Option<reviewed::Target> {
        let owner = self.owner.upgrade()?;
        let view = owner.read(cx);
        if !self.current(view) {
            return None;
        }
        view.assistant_target(self.index?)
    }
    fn wait<T: Send + 'static>(
        &mut self,
        job: tokio::task::JoinHandle<Result<T, &'static str>>,
        done: impl FnOnce(&mut Self, T) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.pending = Some(job.abort_handle());
        self.error = None;
        cx.notify();
        cx.spawn(async move |state, cx| {
            let result = job.await.unwrap_or(Err("Task interrupted."));
            let _ = state.update(cx, |s, cx| {
                s.pending = None;

                match result {
                    Ok(value) => done(s, value),
                    Err(e) => s.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        self.typed.update(cx, |v, cx| v.set_value("", window, cx));
        if self.review.take().is_none() && self.path.take().is_none() {
            window.close_dialog(cx);
        }
        cx.notify()
    }
    fn review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let Some(runtime) = runtime() else {
            self.error = Some("Service unavailable.");
            cx.notify();
            return;
        };
        match &self.plan {
            Some(Plan::Change(change)) => {
                let Some(target) = self.target(cx) else {
                    self.error = Some(reviewed::Error::Denied.message());
                    cx.notify();
                    return;
                };
                let change = change.clone();
                let values = self.values.read(cx).value().to_string();
                let job = runtime.spawn(async move {
                    tokio::time::timeout(
                        Duration::from_secs(8),
                        reviewed::Review::prepare(target, change, values),
                    )
                    .await
                    .map_err(|_| "Review timed out.")?
                    .map_err(|e| e.message())
                });
                self.wait(job, |s, r| s.review = Some(r), cx);
            }
            Some(Plan::Database { name, .. }) if self.engine == Engine::Sqlite => {
                let Some(dir) = std::env::home_dir() else {
                    self.error = Some("Cannot find your home folder.");
                    cx.notify();
                    return;
                };
                let picker = cx.prompt_for_new_path(&dir, Some(&format!("{name}.sqlite")));
                cx.spawn(async move |state, cx| {
                    if let Ok(Ok(Some(path))) = picker.await {
                        let _ = state.update(cx, |s, cx| {
                            if matches!(s.plan, Some(Plan::Database { .. })) {
                                s.path = Some(path);
                                s.error = None;
                                cx.notify()
                            }
                        });
                    }
                })
                .detach();
            }
            Some(Plan::Table(plan)) if explicit_target(plan) => {
                let Some(i) = self.index else { return };
                let Some(owner) = self.owner.upgrade() else {
                    return;
                };
                if !self.current(owner.read(cx)) || !owner.read(cx).can_create_live(i) {
                    self.error = Some(CHANGED);
                    cx.notify();
                    return;
                }
                let Some(Plan::Table(plan)) = self.plan.take() else {
                    return;
                };
                window.close_dialog(cx);
                window.defer(cx, move |window, cx| {
                    owner.update(cx, |view, cx| {
                        if let Err(e) = view.review_live_creation(
                            i,
                            plan,
                            explorer::CreationSource::Assistant,
                            window,
                            cx,
                        ) {
                            window.show_toast(ToastMessage::error(e), cx);
                        }
                    });
                });
            }
            _ => {}
        }
    }
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.typed.read(cx).value().to_string();
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        if !self.current(owner.read(cx)) {
            self.error = Some(CHANGED);
            cx.notify();
            return;
        }
        if let Some(review) = self.review.as_ref() {
            if typed != review.confirmation() || self.target(cx).as_ref() != Some(review.target()) {
                self.error = Some("Check the confirmation text and connection.");
                cx.notify();
                return;
            }
            if let (Some(i), Some(review)) = (self.index, self.review.take()) {
                window.close_dialog(cx);
                owner.update(cx, |view, cx| {
                    view.apply_assistant(i, review, typed, window, cx)
                });
            }
        } else if let (Some(path), Some(Plan::Database { tables, .. })) = (&self.path, &self.plan) {
            if path.file_name().and_then(|s| s.to_str()) != Some(typed.as_str()) {
                self.error = Some("Type the full filename including the extension.");
                cx.notify();
                return;
            }
            let Some(runtime) = runtime() else { return };
            let path = path.clone();
            let tables = tables.clone();
            self.path = None;
            self.plan = None;
            window.close_dialog(cx);
            let job = runtime.spawn(async move { reviewed::create_file(&path, tables).await });
            owner.update(cx, |_, cx| {
                cx.spawn_in(window, async move |view, cx| {
                    let result = job.await.unwrap_or(Err(reviewed::Error::Unknown));
                    let _ = view.update_in(cx, |_, window, cx| {
                        window.show_toast(
                            match result {
                                Ok(()) => ToastMessage::success(
                                    "Database created. Choose Open a SQLite file to connect.",
                                ),
                                Err(e) => ToastMessage::error(e.message()),
                            },
                            cx,
                        )
                    });
                })
                .detach();
            });
        }
    }
}

impl Render for Assistant {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("assistant-body")
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(UI_TEXT))
            .max_h(window.viewport_size().height * 0.64)
            .overflow_y_scroll()
            .child(div().text_color(cx.theme().muted_foreground).child(
                if self.profile == self.engine.name() {
                    format!("{}   ·   Local / Test", self.profile)
                } else {
                    format!(
                        "{}   ·   {}   ·   Local / Test",
                        self.profile,
                        self.engine.name()
                    )
                },
            ));
        let mut actions = dialog::actions().child(
            action_button("cancel-assistant")
                .label("Cancel")
                .on_click(|_, window, cx| window.close_dialog(cx)),
        );
        if self.pending.is_some() {
            body = body.child("Preparing review…");
        } else if let Some(plan) = &self.plan {
            actions = actions.child(
                action_button("back-assistant")
                    .label("Back")
                    .on_click(cx.listener(|s, _, w, cx| s.back(w, cx))),
            );
            if self.review.is_some() || self.path.is_some() {
                let (path, description, confirmation) = if let Some(r) = &self.review {
                    (&r.target().path, r.description(), r.confirmation())
                } else {
                    let path = self.path.as_ref().unwrap();
                    let Plan::Database { tables, .. } = plan else {
                        unreachable!()
                    };
                    (
                        path,
                        format!(
                            "Create a new SQLite database with {}.\n{}",
                            table_count(tables),
                            tables.join("\n")
                        ),
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    )
                };
                body = body
                    .child("Review the exact target and changes")
                    .child(format!("{path:?}"))
                    .child(
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(cx.theme().muted)
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(description),
                    )
                    .child("After commit there is no automatic undo. Check your backup.")
                    .child(format!("Type {confirmation} to approve"))
                    .child(Input::new(&self.typed).aria_label("Type confirmation"));
                actions = actions.child(
                    action_button("apply-assistant")
                        .danger()
                        .label("Apply")
                        .on_click(cx.listener(|s, _, w, cx| s.apply(w, cx))),
                );
            } else {
                let (sql, can_review) = match plan {
                    Plan::Advice(sql) | Plan::Read(sql) => (sql.clone(), false),
                    Plan::Table(p) => (
                        p.sql().to_owned(),
                        explicit_target(p)
                            && self.owner.upgrade().is_some_and(|o| {
                                self.index.is_some_and(|i| o.read(cx).can_create_live(i))
                            }),
                    ),
                    Plan::Database { name, tables } => {
                        body = body.child(format!(
                            "New SQLite database  ·  {name}.sqlite  ·  {}",
                            table_count(tables)
                        ));
                        (tables.join("\n"), self.engine == Engine::Sqlite)
                    }
                    Plan::Change(change) => (change.sql(self.engine), self.target(cx).is_some()),
                };
                if !sql.is_empty() {
                    let preview = self.preferences.sql_preview(sql.clone(), cx);
                    body = body.child(
                        preview.render(
                            div()
                                .p_2()
                                .rounded_md()
                                .bg(preview.background(cx.theme().muted)),
                            cx,
                        ),
                    );
                }
                if let Plan::Change(change) = plan {
                    if can_review && !matches!(change.op, Operation::AddColumn(_)) {
                        let labels = std::iter::once("id")
                            .chain(change.columns.iter().map(String::as_str))
                            .collect::<Vec<_>>()
                            .join(", ");
                        body = body
                            .child(format!("Local values in order  ·  {labels}"))
                            .child(Input::new(&self.values).aria_label("Local values"))
                            .child("Enter a JSON list such as [7] or [7, \"Sam\"]. Values stay on this device.");
                    } else if !can_review {
                        body = body.child(reviewed::Error::Denied.message());
                    }
                }
                if !matches!(plan, Plan::Change(_)) && !sql.is_empty() {
                    actions =
                        actions.child(action_button("copy-assistant").label("Copy SQL").on_click(
                            move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(sql.clone()))
                            },
                        ));
                }
                if can_review {
                    actions = actions.child(
                        action_button("review-assistant")
                            .primary()
                            .label(if matches!(plan, Plan::Database { .. }) {
                                "Choose file"
                            } else {
                                "Review"
                            })
                            .on_click(cx.listener(|s, _, w, cx| s.review(w, cx))),
                    );
                } else if matches!(plan,Plan::Table(p) if !explicit_target(p)) {
                    body=body.child("Preview only. Specify the schema in CREATE TABLE, such as sales.orders. An @ reference does not select a destination.");
                } else if matches!(plan, Plan::Table(_)) {
                    body =
                        body.child("Preview only. Connect with Reviewed CREATE to apply a table.");
                }
            }
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(body)
            .children(self.error.map(|e| {
                div()
                    .text_size(px(UI_TEXT))
                    .text_color(cx.theme().danger)
                    .child(e)
            }))
            .child(actions)
    }
}
