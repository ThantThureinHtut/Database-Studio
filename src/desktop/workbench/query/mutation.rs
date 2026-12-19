//! Both Run and SQL Preview lead here. Reading the preview never claims a write.
use super::{QuerySource, ToastMessage, ToastWindowExt, Workbench};
use crate::desktop::{
    dialog,
    live_catalog::mutation::{Error, Request, Review},
    profile::Field,
};
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
    },
    prelude::FluentBuilder,
    *,
};
use std::ops::Range;

struct Binding {
    source: QuerySource,
    generation: u64,
    edit: (EntityId, u64),
    revision: u64,
    selection: Range<usize>,
    sql: String,
}

impl Binding {
    fn current(&self, w: &Workbench, cx: &App) -> bool {
        let Some(profile) = w.profiles.get(self.source.profile) else {
            return false;
        };
        let Some(q) = w.query_document(self.source) else {
            return false;
        };
        if !profile.can_change_rows()
            || profile.assistant_generation() != self.generation
            || q.edit_stamp() != self.edit
            || q.destination_revision != self.revision
            || q.running()
            || q.waiting_for_linked_file()
            || q.file.busy()
            || q.save_busy()
            || profile.query_target(self.source.key).is_err()
        {
            return false;
        }
        let editor = q.editor.read(cx);
        let range = editor.selected_range();
        range == self.selection
            && if range.is_empty() {
                editor.text().slice(..) == self.sql.as_str()
            } else {
                editor.text().slice(range) == self.sql.as_str()
            }
    }
}
enum Stage {
    Idle,
    Reading { _task: Task<()> },
    Ready(Box<Review>),
    Closed,
    Failed(Error),
}
struct Model {
    owner: WeakEntity<Workbench>,
    binding: Binding,
    request: Option<Request>,
    stage: Stage,
    table: String,
    path: String,
    action: &'static str,
    all: bool,
}
impl Model {
    fn check(&self, cx: &App) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|owner| self.binding.current(owner.read(cx), cx))
    }
    fn read_rows(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.check(cx) {
            self.stage = Stage::Failed(Error::Changed);
            cx.notify();
            return;
        }
        let Some(request) = self.request.take() else {
            return;
        };
        self.stage = match request.start() {
            Ok(job) => Stage::Reading {
                _task: cx.spawn_in(w, async move |model, cx| {
                    let result = job.finish().await;
                    let _ = model.update_in(cx, |model, w, cx| {
                        model.stage = if !model.check(cx) {
                            Stage::Failed(Error::Changed)
                        } else {
                            match result {
                                Ok(review) => Stage::Ready(Box::new(review)),
                                Err(e) => Stage::Failed(e),
                            }
                        };
                        cx.notify();
                        w.refresh();
                    });
                }),
            },
            Err(e) => Stage::Failed(e),
        };
        cx.notify();
    }
    fn apply(&mut self, typed: String, w: &mut Window, cx: &mut Context<Self>) {
        if !self.check(cx) {
            self.stage = Stage::Failed(Error::Changed);
            cx.notify();
            return;
        }
        let Stage::Ready(review) = std::mem::replace(&mut self.stage, Stage::Closed) else {
            return;
        };
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let index = self.binding.source.profile;
        match review.approve(&typed) {
            Ok(job) => {
                w.close_dialog(cx);
                owner.update(cx, |v, cx| {
                    v.track_row_change(index, job, self.path.clone(), w, cx)
                });
            }
            Err(e) => {
                self.stage = Stage::Failed(e);
                cx.notify();
            }
        }
    }
}

fn diff(review: &Review, w: &Window, cx: &App) -> Div {
    let theme = cx.theme();
    let columns = review.columns();
    let mut rows = div()
        .id("sql-row-diff")
        .flex()
        .flex_col()
        .max_h(w.viewport_size().height * 0.34)
        .overflow_y_scroll()
        .min_h_0();
    for row in 0..review.matched() {
        for (i, (before, after)) in review.display(row).into_iter().enumerate() {
            let changed = before != after;
            let cell = |value: String| div().flex_1().min_w_0().p_1().child(value);
            rows = rows.child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_start()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_size(px(12.))
                    .font_family(theme.mono_font_family.clone())
                    .child(
                        div()
                            .p_1()
                            .w(px(38.))
                            .text_color(theme.muted_foreground)
                            .child(if i == 0 {
                                (row + 1).to_string()
                            } else {
                                String::new()
                            }),
                    )
                    .child(div().p_1().w(px(150.)).child(columns[i].clone()))
                    .child(cell(before).when(changed, |v| v.text_color(theme.muted_foreground)))
                    .child(cell(after).when(changed, |v| {
                        v.bg(theme.secondary).font_weight(FontWeight::MEDIUM)
                    })),
            );
        }
    }
    let heading = div()
        .flex()
        .py_1()
        .text_size(px(12.))
        .bg(theme.muted)
        .child(div().px_1().w(px(38.)).child("#"))
        .child(div().px_1().w(px(150.)).child("Column"))
        .child(div().px_1().flex_1().child("Before"))
        .child(div().px_1().flex_1().child("After"));
    div()
        .flex()
        .flex_col()
        .min_h_0()
        .border_1()
        .border_color(theme.border)
        .rounded_md()
        .overflow_hidden()
        .child(heading)
        .child(rows)
}

impl Workbench {
    pub(super) fn review_sql_change(
        &self,
        source: QuerySource,
        sql: String,
        run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(q) = self.query_document(source) else {
            return;
        };
        let p = &self.profiles[source.profile];
        let prepare = || {
            if !p.can_change_rows() {
                return Err(Error::Denied);
            }
            let draft = p.query_target(source.key).map_err(|_| Error::Target)?;
            let req = Request::new(
                draft.clone(),
                p.live_read_session().ok_or(Error::Denied)?,
                &sql,
            )?;
            let server = format!(
                "{}   ·   {}   ·   Local / Test",
                draft.value(Field::Name),
                draft.endpoint_preview().unwrap_or_default()
            );
            Ok((req, server))
        };
        let (req, server) = match prepare() {
            Ok(v) => v,
            Err(e) => {
                window.show_toast(ToastMessage::warning(e.message()), cx);
                return;
            }
        };
        let database = if p.draft.engine == crate::desktop::profile::Engine::Sqlite {
            std::path::Path::new(req.database_label())
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(req.database_label())
                .to_owned()
        } else {
            req.database_label().to_owned()
        };
        let schema = req.schema().to_owned();
        let table = req.table().to_owned();
        let action = req.action();
        let sources = req.sources();
        let path = format!("{} / {schema} / {table}", req.database_label());
        let code = self.preferences.sql_preview(sql.clone(), cx);
        let binding = Binding {
            source,
            generation: p.assistant_generation(),
            edit: q.edit_stamp(),
            revision: q.destination_revision,
            selection: q.editor.read(cx).selected_range(),
            sql,
        };
        let owner = cx.weak_entity();
        let model = cx.new(|_| Model {
            owner,
            binding,
            all: req.unfiltered(),
            request: Some(req),
            stage: Stage::Idle,
            table: table.clone(),
            path,
            action,
        });
        let confirmation = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Table name")
                .validate(|s, _| s.len() <= 512)
        });
        // Editing the field can repaint just the input. The dialog owns the Confirm button.
        window
            .subscribe(&confirmation, cx, |_, event: &InputEvent, window, _| {
                if matches!(event, InputEvent::Change) {
                    window.refresh();
                }
            })
            .detach();
        if run {
            // The Run action still holds the workbench. Validate the binding after it returns.
            let dialog = model.clone();
            window.defer(cx, move |window, cx| {
                dialog.update(cx, |m, cx| m.read_rows(window, cx));
            });
        }
        dialog::open(window, cx, move |d, w, cx| {
            let m = model.read(cx);
            let theme = cx.theme();
            let location = |label: &'static str, value: &str| {
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(label),
                    )
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .font_weight(FontWeight::MEDIUM)
                            .child(value.to_string()),
                    )
            };
            let suffix = match (sources.is_some(), m.action) {
                (true, "INSERT") => " INTO … SELECT",
                (true, _) => " with JOIN",
                _ => "",
            };
            let title = format!("SQL Preview  ·  {}{suffix}", m.action);
            let mut d = d
                .centered()
                .width(px(730.))
                .title(title)
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .text_size(px(12.))
                        .child(server.clone()),
                )
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .p_2()
                        .border_1()
                        .border_color(theme.border)
                        .rounded_md()
                        .child(location("Database", &database))
                        .child(location("Schema", &schema))
                        .child(location(
                            if sources.is_some() {
                                "Target table"
                            } else {
                                "Table"
                            },
                            &table,
                        )),
                )
                .when_some(sources.clone(), |d, tables| {
                    d.child(
                        div()
                            .id("change-sources")
                            .max_h(px(44.))
                            .overflow_y_scroll()
                            .text_size(px(12.))
                            .child(div().text_color(theme.muted_foreground).child("Read from"))
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .child(tables),
                            ),
                    )
                })
                .child(
                    div()
                        .id("change-statement")
                        .max_h(w.viewport_size().height * 0.13)
                        .overflow_y_scroll()
                        .child(code.render(
                            div().rounded_md().p_2().bg(code.background(theme.muted)),
                            cx,
                        )),
                );
            let mut footer = dialog::actions().child(
                dialog::action_button("dismiss-change")
                    .label("Cancel")
                    .on_click(|_, w, cx| w.close_dialog(cx)),
            );
            if m.all {
                d = d.child(
                    div()
                        .text_color(theme.danger)
                        .child("No WHERE filter. This statement targets the entire table."),
                );
            }
            match &m.stage {
                Stage::Idle => {
                    d = d.child(
                        "Check affected rows before confirming. This check reads data only.",
                    );
                    let model = model.clone();
                    footer = footer.child(
                        Button::new("check-changes")
                            .primary()
                            .label("Check affected rows")
                            .on_click(move |_, w, cx| model.update(cx, |m, cx| m.read_rows(w, cx))),
                    );
                }
                Stage::Reading { .. } => d = d.child("Checking affected rows…"),
                Stage::Closed => {}
                Stage::Failed(e) => d = d.child(div().text_color(theme.danger).child(e.message())),
                Stage::Ready(review) => {
                    let n = review.affected();
                    let matched = review.matched();
                    let count = if n == matched {
                        format!("Affected rows   {n}")
                    } else {
                        format!(
                            "Affected rows   {n}    ·    {matched} matched    ·    {} unchanged",
                            matched - n
                        )
                    };
                    d = d.child(div().font_weight(FontWeight::MEDIUM).child(count));
                    if matched > 0 {
                        d = d.child(diff(review, w, cx));
                    }
                    if n == 0 {
                        d = d.child("Nothing to apply.");
                    } else {
                        let typed = review.typed();
                        d=d.child(div().text_size(px(12.)).text_color(theme.muted_foreground)
                            .child("Rows are checked again before commit. Changes cannot be undone here. Verify your backup first."));
                        if typed {
                            d = d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(format!("Type {} to confirm", m.table))
                                    .child(div().flex_1().child(
                                        Input::new(&confirmation).aria_label("Confirm table name"),
                                    )),
                            );
                        }
                        let model = model.clone();
                        let input = confirmation.clone();
                        let disabled = typed && input.read(cx).value().as_ref() != m.table;
                        let label = match action {
                            "INSERT" => "Confirm insert",
                            "UPDATE" => "Confirm update",
                            _ => "Confirm delete",
                        };
                        footer = footer.child(
                            Button::new("confirm-sql-change")
                                .label(label)
                                .when_else(review.destructive(), |b| b.danger(), |b| b.primary())
                                .disabled(disabled)
                                .on_click(move |_, w, cx| {
                                    let typed = input.read(cx).value().to_string();
                                    model.update(cx, |m, cx| m.apply(typed, w, cx));
                                }),
                        );
                    }
                }
            }
            d.on_ok(|_, _, _| false).footer(footer)
        });
    }
}
