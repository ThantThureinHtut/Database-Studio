//! Explorer visibility and the destination of a query are independent choices.
use super::*;
use crate::desktop::{
    dialog,
    profile::ProfileDraft,
    workbench::query::{Destination, QueryKey, QuerySource},
};
use gpui_kit::component::{
    Disableable,
    button::ButtonVariants,
    checkbox::Checkbox,
    input::{Input, InputState},
};
use location::{Plan, Scope};
use std::collections::BTreeSet;

const STALE: &str = "The connection or target changed. Choose the location again.";

fn count_label(shown: usize, total: usize) -> String {
    if shown == total {
        shown.to_string()
    } else {
        format!("{shown} of {total}")
    }
}

impl LiveExplorer {
    pub(in crate::desktop::workbench::explorer) fn badge(&self, node: NodeKind) -> Option<String> {
        if self.ready && self.sqlite_identity.is_some() && node == NodeKind::Profile {
            return Some("1".into());
        }
        if !self.ready || self.available.is_empty() {
            return None;
        }
        if node == NodeKind::Profile {
            return Some(count_label(self.metadata.len(), self.available.len()));
        }
        let row = self.row(node)?;
        if row.role != Some(Group::Database) || !row.namespace.is_empty() {
            return None;
        }
        let name = row.database.as_ref()?;
        let schemas = &self.metadata.get(name)?.schemas;
        let visible = self.hidden.get(name).map_or(schemas.len(), |hidden| {
            schemas.iter().filter(|s| !hidden.contains(*s)).count()
        });
        Some(count_label(visible, schemas.len()))
    }
    pub(super) fn includes(&self, db: &str, schema: &str) -> bool {
        self.metadata.get(db).is_some_and(|m| {
            !m.display_only.contains(schema)
                && m.schemas
                    .binary_search_by(|s| s.as_str().cmp(schema))
                    .is_ok()
        }) && !self
            .hidden
            .get(db)
            .is_some_and(|names| names.contains(schema))
    }
}

impl WorkspaceProfile {
    pub(in crate::desktop::workbench) fn set_designer_database(&mut self, db: Option<String>) {
        self.explorer.live.designer_database = db;
    }

    pub(in crate::desktop::workbench) fn query_database(&self, key: QueryKey) -> &str {
        self.query_for(key)
            .and_then(|q| q.destination.as_ref())
            .map_or_else(
                || self.draft.value(Field::Database),
                |d| d.database.as_str(),
            )
    }

    pub(in crate::desktop::workbench) fn query_target(
        &self,
        key: QueryKey,
    ) -> Result<ProfileDraft, &'static str> {
        let query = self.query_for(key).ok_or(STALE)?;
        let mut draft = self.draft.clone();
        if key.engine() != draft.engine {
            return Err(STALE);
        }
        if let Some(pin) = &query.destination {
            let live = &self.explorer.live;
            if !live.ready
                || live.session != pin.session
                || !live.includes(&pin.database, &pin.schema)
            {
                return Err(STALE);
            }
            draft.set(Field::Database, pin.database.clone());
            draft.query_schema = Some(pin.schema.clone());
        }
        Ok(draft)
    }

    pub(in crate::desktop::workbench) fn destination_label(&self, key: QueryKey) -> String {
        let Ok(draft) = self.query_target(key) else {
            return "Reselect target".into();
        };
        let db = display_identifier(draft.value(Field::Database).to_owned());
        if draft.engine == Engine::Mysql {
            return if draft.query_schema.is_some() {
                db
            } else {
                format!("{db} · Default")
            };
        }
        format!(
            "{}  /  {}",
            db,
            draft.query_schema.as_deref().unwrap_or("Default schema")
        )
    }
}

impl Workbench {
    pub(in crate::desktop::workbench) fn choose_destination(
        &self,
        source: QuerySource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &self.profiles[source.profile];
        let live = &profile.explorer.live;
        let Some(query) = profile.query_for(source.key) else {
            return;
        };
        if !live.ready || query.running() || live.write_busy() {
            return;
        }
        let generation = live.generation;
        let stamp = query.edit_stamp();
        let current = query.destination.clone();
        let mut entries = Vec::new();
        for (db, meta) in &live.metadata {
            for schema in &meta.schemas {
                if !live.includes(db, schema)
                    || schema
                        .chars()
                        .any(crate::desktop::live_catalog::unsafe_control)
                {
                    continue;
                }
                let label = if profile.draft.engine == Engine::Mysql {
                    db.clone()
                } else {
                    format!("{db}  /  {schema}")
                };
                entries.push((
                    label,
                    Destination {
                        database: db.clone(),
                        schema: schema.clone(),
                        session: live.session,
                    },
                ));
            }
        }
        let owner = cx.weak_entity();
        let header = format!(
            "{}   ·   This query tab   ·   {}",
            profile.draft.value(Field::Name),
            profile.destination_label(source.key)
        );
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter databases and schemas"));
        let focus = search.read(cx).focus_handle(cx);
        dialog::open(window, cx, move |d, w, cx| {
            let filter = search.read(cx).value().to_lowercase();
            let mut list = div()
                .id("targets")
                .flex()
                .flex_col()
                .gap_1()
                .max_h(w.viewport_size().height * 0.45)
                .overflow_y_scroll();
            let mut shown = 0;
            for (i, (label, pin)) in entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.0.to_lowercase().contains(&filter))
                .take(101)
            {
                if shown == 100 {
                    list = list.child("Refine the filter to see more.");
                    break;
                }
                shown += 1;
                let checked = Some(pin) == current.as_ref();
                let owner = owner.clone();
                let pin = pin.clone();
                list = list.child(
                    Button::new(("choose-schema", i))
                        .ghost()
                        .small()
                        .w_full()
                        .justify_start()
                        .flex_shrink_0()
                        .toggled(checked)
                        .icon(if checked {
                            IconName::Check
                        } else {
                            IconName::Database
                        })
                        .label(label.clone())
                        .on_click(move |_, w, cx| {
                            let _ = owner.update(cx, |view, cx| {
                                if view.profiles[source.profile].assistant_generation()
                                    != generation
                                    || view
                                        .query_document(source)
                                        .is_none_or(|q| q.edit_stamp() != stamp || q.running())
                                {
                                    w.show_toast(ToastMessage::warning(STALE), cx);
                                    return;
                                }
                                view.profiles[source.profile].dismiss_query_completions(cx);
                                let q = view.query_document_mut(source).expect("checked query");
                                q.invalidate();
                                q.destination = Some(pin.clone());
                                q.destination_revision = q.destination_revision.wrapping_add(1);
                                w.close_dialog(cx);
                                q.editor.read(cx).focus_handle(cx).focus(w, cx);
                                cx.notify();
                            });
                        }),
                );
            }
            if shown == 0 {
                list = list.child("No visible targets. Check the filter or show more databases.");
            }
            let owner = owner.clone();
            d.centered()
                .width(px(440.))
                .title("Query target")
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(header.clone()),
                )
                .child(Input::new(&search).aria_label("Filter query targets"))
                .child(list)
                .footer(
                    dialog::actions()
                        .child(
                            Button::new("manage-dbs")
                                .small()
                                .ghost()
                                .label("Visible databases…")
                                .on_click(move |_, w, cx| {
                                    w.close_dialog(cx);
                                    let _ = owner.update(cx, |v, cx| {
                                        v.choose_visible(source.profile, None, w, cx)
                                    });
                                }),
                        )
                        .child(
                            dialog::action_button("cancel-target")
                                .label("Cancel")
                                .on_click(|_, w, cx| w.close_dialog(cx)),
                        ),
                )
        });
        window.on_next_frame(move |w, cx| focus.focus(w, cx));
    }

    pub(in crate::desktop::workbench::explorer) fn choose_visible(
        &self,
        index: usize,
        db: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &self.profiles[index];
        let live = &profile.explorer.live;
        if !live.ready || live.write_busy() || live.available.is_empty() {
            return;
        }
        let generation = live.generation;
        let default = profile.draft.value(Field::Database).to_owned();
        let owner = cx.weak_entity();
        let (title, names, checked) = if let Some(db) = &db {
            let Some(meta) = live.metadata.get(db) else {
                return;
            };
            (
                format!("Schemas in {db}"),
                meta.schemas.clone(),
                meta.schemas
                    .iter()
                    .filter(|n| !live.hidden.get(db).is_some_and(|set| set.contains(*n)))
                    .cloned()
                    .collect::<BTreeSet<_>>(),
            )
        } else {
            (
                "Visible databases".to_owned(),
                live.available.clone(),
                live.metadata.keys().cloned().collect(),
            )
        };
        let choices = cx.new(|_| checked);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter by name"));
        let focus = search.read(cx).focus_handle(cx);
        dialog::open(window, cx, move |d, w, cx| {
            let filter = search.read(cx).value().to_lowercase();
            let selected = choices.read(cx);
            let mut list = div()
                .id("visible-targets")
                .flex()
                .flex_col()
                .gap_2()
                .py_1()
                .max_h(w.viewport_size().height * 0.46)
                .overflow_y_scroll();
            let mut count = 0;
            for (i, n) in names
                .iter()
                .enumerate()
                .filter(|(_, n)| n.to_lowercase().contains(&filter))
                .take(101)
            {
                if count == 100 {
                    list = list.child("Filter by name to see more.");
                    break;
                }
                count += 1;
                let locked = db.is_none() && n == &default;
                let checked = selected.contains(n);
                let name = n.clone();
                let choices = choices.clone();
                list = list.child(
                    Checkbox::new(("show-location", i))
                        .small()
                        .checked(checked)
                        .disabled(
                            locked
                                || (db.is_none()
                                    && !checked
                                    && selected.len() >= location::MAX_VISIBLE),
                        )
                        .label(if locked {
                            format!("{n}   ·   Connection default")
                        } else {
                            display_identifier(n.clone())
                        })
                        .on_change(move |yes: &bool, _, cx| {
                            choices.update(cx, |v, cx| {
                                if *yes {
                                    v.insert(name.clone());
                                } else {
                                    v.remove(&name);
                                }
                                cx.notify();
                            })
                        }),
                );
            }
            if count == 0 {
                list = list.child("No matching names.");
            }
            let owner = owner.clone();
            let db = db.clone();
            let choices = choices.clone();
            let names = names.clone();
            let default = default.clone();
            d.centered()
                .width(px(420.))
                .title(title.clone())
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(if db.is_none() {
                            "Up to six databases per connection. Query targets stay fixed."
                        } else {
                            "Hidden schemas cannot be selected as query targets."
                        }),
                )
                .child(Input::new(&search).aria_label("Filter visible locations"))
                .child(list)
                .footer(
                    dialog::actions()
                        .child(
                            dialog::action_button("cancel-visibility")
                                .label("Cancel")
                                .on_click(|_, w, cx| w.close_dialog(cx)),
                        )
                        .child(
                            dialog::action_button("apply-visibility")
                                .label("Apply")
                                .primary()
                                .on_click(move |_, w, cx| {
                                    let selected = choices.read(cx).clone();
                                    w.close_dialog(cx);
                                    let _ = owner.update(cx, |view, cx| {
                                        let profile = &mut view.profiles[index];
                                        let live = &mut profile.explorer.live;
                                        if live.generation != generation || live.write_busy() {
                                            w.show_toast(ToastMessage::warning(STALE), cx);
                                            return;
                                        }
                                        if let Some(db) = &db {
                                            live.hidden.insert(
                                                db.clone(),
                                                names
                                                    .iter()
                                                    .filter(|n| !selected.contains(*n))
                                                    .cloned()
                                                    .collect(),
                                            );
                                        } else {
                                            live.attached = selected
                                                .into_iter()
                                                .filter(|n| *n != default)
                                                .collect();
                                        }
                                        profile.invalidate_query_results();
                                        view.refresh_live_catalog(index, w, cx);
                                    });
                                }),
                        ),
                )
        });
        window.on_next_frame(move |w, cx| focus.focus(w, cx));
    }

    pub(in crate::desktop::workbench::explorer) fn new_location(
        &self,
        index: usize,
        database: String,
        scope: Scope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &self.profiles[index];
        if !self.can_create_live(index) || !profile.explorer.live.metadata.contains_key(&database) {
            window.show_toast(
                ToastMessage::warning("Connect in Local / Test with Reviewed CREATE enabled."),
                cx,
            );
            return;
        }
        let generation = profile.assistant_generation();
        let mut target = profile.draft.clone();
        target.set(Field::Database, database);
        let header = format!(
            "{}   ·   {}",
            target.value(Field::Name),
            target.endpoint_preview().unwrap_or_default()
        );
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(format!("{} name", scope.label()))
                .validate(|v, _| v.len() <= 128)
        });
        let focus = field.read(cx).focus_handle(cx);
        let owner = cx.weak_entity();
        dialog::open(window, cx, move |d, _, cx| {
            let value = field.read(cx).value().to_string();
            let plan = Plan::new(target.clone(), scope, value.clone());
            let mut d = d
                .centered()
                .width(px(410.))
                .title(format!("New {}", scope.label()))
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(header.clone()),
                )
                .child(Input::new(&field).aria_label(format!("{} name", scope.label())));
            if !value.is_empty()
                && let Err(message) = &plan
            {
                d = d.child(div().text_color(cx.theme().danger).child(*message));
            }
            let owner = owner.clone();
            let target = target.clone();
            let field = field.clone();
            let review = move |w: &mut Window, cx: &mut App| {
                let Ok(plan) = Plan::new(target.clone(), scope, field.read(cx).value().to_string())
                else {
                    return;
                };
                w.close_dialog(cx);
                let _ = owner.update(cx, |v, cx| {
                    v.review_location(index, generation, plan, w, cx)
                });
            };
            let enter = review.clone();
            d.on_ok(move |_, w, cx| {
                enter(w, cx);
                false
            })
            .footer(
                dialog::actions()
                    .child(
                        dialog::action_button("cancel-new-location")
                            .label("Cancel")
                            .on_click(|_, w, cx| w.close_dialog(cx)),
                    )
                    .child(
                        dialog::action_button("review-location")
                            .label("Review")
                            .primary()
                            .disabled(plan.is_err())
                            .on_click(move |_, w, cx| review(w, cx)),
                    ),
            )
        });
        window.on_next_frame(move |w, cx| focus.focus(w, cx));
    }

    fn review_location(
        &self,
        index: usize,
        generation: u64,
        plan: Plan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &self.profiles[index];
        let live = &profile.explorer.live;
        if live.generation != generation || !self.can_create_live(index) {
            window.show_toast(ToastMessage::warning(STALE), cx);
            return;
        }
        let database = plan.database();
        let already_exists = match plan.scope() {
            Scope::Database => live.available.iter().any(|n| n == plan.name()),
            Scope::Schema => live
                .metadata
                .get(database)
                .is_none_or(|m| m.schemas.iter().any(|s| s == plan.name())),
        };
        if already_exists {
            window.show_toast(
                ToastMessage::warning("That name already exists. Choose a different name."),
                cx,
            );
            return;
        }
        let mut target = profile.draft.clone();
        target.set(Field::Database, database.to_owned());
        let path = format!(
            "{}  ·  {}  ·  Local / Test\nConnected database   {}\nNew {}   {}\nThis change takes effect immediately after approval.",
            profile.draft.value(Field::Name),
            target.endpoint_preview().unwrap_or_default(),
            database,
            plan.scope().label(),
            plan.name()
        );
        let response = review_plan(
            "Review creation",
            path,
            Some(self.preferences.sql_preview(plan.sql().to_owned(), cx)),
            ReviewButton::Primary("Create"),
            window,
            cx,
        );
        let at = Instant::now();
        cx.spawn_in(window, async move |view, cx| {
            if response.recv().await != Ok(true) {
                return;
            }
            let _ = view.update_in(cx, |v, w, cx| {
                if at.elapsed() > Duration::from_secs(120)
                    || v.profiles[index].assistant_generation() != generation
                    || !v.can_create_live(index)
                {
                    w.show_toast(ToastMessage::warning(STALE), cx);
                    return;
                }
                let main = v.main_window;
                let live = &mut v.profiles[index].explorer.live;
                let Some(auth) = live.credentials.clone() else {
                    return;
                };
                let name = plan.name().to_owned();
                let db = plan.scope() == Scope::Database;
                let job = match plan.start(auth) {
                    Ok(job) => job,
                    Err(e) => {
                        w.show_toast(ToastMessage::error(e.message()), cx);
                        return;
                    }
                };
                live.write = Some(cx.spawn(async move |view, cx| {
                    let result = job.finish().await;
                    let _ = main.update(cx, |_, w, cx| {
                        let _ = view.update(cx, |v, cx| {
                            let live = &mut v.profiles[index].explorer.live;
                            live.write = None;
                            match result {
                                Ok(()) => {
                                    if db && live.metadata.len() < location::MAX_VISIBLE {
                                        live.attached.push(name.clone());
                                    }
                                    w.show_toast(
                                        ToastMessage::success(format!(
                                            "Created {name}. Query targets are unchanged."
                                        )),
                                        cx,
                                    );
                                    v.refresh_live_catalog(index, w, cx);
                                }
                                Err(e) => {
                                    live.uncertain |= e == WriteIssue::Unknown;
                                    w.show_toast(ToastMessage::error(e.message()), cx);
                                }
                            }
                            cx.notify();
                        });
                    });
                }));
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn showing_a_system_schema_does_not_make_it_a_query_target() {
        let mut live = LiveExplorer::default();
        live.metadata.insert(
            "master".into(),
            Metadata {
                schemas: vec!["dbo".into(), "sys".into()],
                display_only: BTreeSet::from(["sys".into()]),
                ..Metadata::default()
            },
        );
        assert!(live.includes("master", "dbo"));
        assert!(!live.includes("master", "sys"));
    }

    #[core::prelude::v1::test]
    fn only_visible_schema_in_correct_database_can_be_pinned() {
        let mut live = LiveExplorer::default();
        for db in ["store", "test"] {
            live.metadata.insert(
                db.into(),
                Metadata {
                    schemas: vec!["empty".into(), "orders".into()],
                    ..Metadata::default()
                },
            );
        }
        live.hidden
            .entry("store".into())
            .or_default()
            .insert("orders".into());
        assert!(live.includes("store", "empty"));
        assert!(!live.includes("store", "orders"));
        assert!(live.includes("test", "orders"));
        assert!(!live.includes("other", "orders"));
        assert_eq!(count_label(2, 6), "2 of 6");
        assert_eq!(count_label(1, 1), "1");
    }
}
