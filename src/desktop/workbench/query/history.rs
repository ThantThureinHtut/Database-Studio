use super::{Engine, QueryKey, Workbench, policy::MAX_QUERY_BYTES};
use crate::desktop::{
    chrome::{hover_hint, icon_button},
    dialog::{ReviewButton, review_plan},
    profile::Field,
    toast::{ToastMessage, ToastWindowExt},
    workbench::{Tab, session::engine_named},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, WindowExt,
        dialog::DialogEntrance,
        input::{Input, InputEvent, InputState, MoveDown, MoveUp},
        label::Label,
        list::ListItem,
    },
    prelude::FluentBuilder,
    *,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::{collections::VecDeque, time::SystemTime};

const LIMIT: usize = 40;

#[derive(Clone, Default, Serialize)]
#[serde(transparent)]
pub(in crate::desktop::workbench) struct QueryHistory {
    entries: VecDeque<Entry>,
    #[serde(skip)]
    next_id: u64,
}

#[derive(Clone, Deserialize, Serialize)]
struct Entry {
    // IDs distinguish duplicate runs for open pickers and confirmations.
    #[serde(skip)]
    id: u64,
    engine: String,
    text: String,
    completed: u64,
}

impl QueryHistory {
    pub(in crate::desktop::workbench) fn record(
        &mut self,
        engine: Engine,
        statements: Vec<String>,
    ) {
        let completed = now();
        for statement in statements {
            let text = history_text(engine, &statement);
            self.entries.push_back(Entry {
                id: self.next_id,
                engine: engine.name().to_owned(),
                text,
                completed,
            });
            self.next_id += 1;
            if self.entries.len() > LIMIT {
                self.entries.pop_front();
            }
        }
    }

    pub(in crate::desktop::workbench) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        let entries = value
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .take(LIMIT)
            .filter_map(|value| {
                let mut entry = Entry::deserialize(value).ok()?;
                let engine = engine_named(&entry.engine)?;
                let allowed = if crate::desktop::demo::relational(engine) {
                    crate::desktop::demo::is_demo_select(&entry.text, engine)
                } else {
                    entry.text == engine.editor().2
                };
                if !allowed || entry.text.len() > MAX_QUERY_BYTES {
                    return None;
                }
                entry.text = history_text(engine, &entry.text);
                Some(entry)
            })
            .collect::<Vec<_>>();
        let mut history = Self {
            entries: entries.into_iter().rev().collect(),
            next_id: 0,
        };
        for entry in &mut history.entries {
            entry.id = history.next_id;
            history.next_id += 1;
        }
        Ok(history)
    }

    pub(in crate::desktop::workbench) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(in crate::desktop::workbench) fn trim(&mut self) {
        self.entries.drain(..self.entries.len().div_ceil(2));
    }

    fn for_engine(&self, engine: Engine) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .rev()
            .filter(move |entry| entry.engine == engine.name())
    }

    fn remove(&mut self, id: u64) -> bool {
        self.entries
            .iter()
            .position(|entry| entry.id == id)
            .and_then(|position| self.entries.remove(position))
            .is_some()
    }

    fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.entries.iter().map(|entry| entry.id)
    }

    fn clear_reviewed(&mut self, ids: &[u64]) -> bool {
        if ids.is_empty() || !self.ids().eq(ids.iter().copied()) {
            return false;
        }
        self.entries.clear();
        true
    }
}

fn history_text(engine: Engine, statement: &str) -> String {
    if crate::desktop::demo::relational(engine) {
        // The fixture policy admits simple reads only. The scanner has
        // already replaced comments with whitespace.
        statement
            .split_ascii_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        engine.editor().2.to_owned()
    }
}

fn now() -> u64 {
    SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs()
}

fn age(completed: u64, current: u64) -> String {
    match current.saturating_sub(completed) {
        0..=59 => "Just now".into(),
        seconds @ 60..=3599 => format!("{} min ago", seconds / 60),
        seconds @ 3600..=86399 => format!("{} hr ago", seconds / 3600),
        seconds => format!("{} d ago", seconds / 86400),
    }
}

struct HistoryPicker {
    workbench: WeakEntity<Workbench>,
    profile: usize,
    engine: Engine,
    input: Entity<InputState>,
    entries: Vec<Entry>,
    total: usize,
    visible: Vec<usize>,
    selected: usize,
    scroll: UniformListScrollHandle,
    _input: Subscription,
    _history: Subscription,
}

impl HistoryPicker {
    fn new(
        owner: &Entity<Workbench>,
        profile: usize,
        engine: Engine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search queries")
                .validate(|value, _| value.len() <= 1024)
        });
        let history = &owner.read(cx).profiles[profile].query_history;
        let total = history.entries.len();
        let entries: Vec<_> = history.for_engine(engine).cloned().collect();
        Self {
            workbench: owner.downgrade(),
            profile,
            engine,
            _input: cx.subscribe_in(&input, window, |picker, _, event, window, cx| match event {
                InputEvent::Change => {
                    picker.filter(cx);
                    picker.selected = 0;
                    picker.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } => {
                    picker.open(picker.selected, window, cx);
                }
                _ => {}
            }),
            _history: cx.observe(owner, |picker, owner, cx| {
                if picker.refresh(&owner.read(cx).profiles[picker.profile].query_history, cx) {
                    cx.notify();
                }
            }),
            input,
            total,
            visible: (0..entries.len()).collect(),
            entries,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
        }
    }

    fn filter(&mut self, cx: &App) {
        let search = self.input.read(cx).value().trim().to_lowercase();
        self.visible = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| entry.text.to_lowercase().contains(&search).then_some(i))
            .collect();
    }

    fn refresh(&mut self, history: &QueryHistory, cx: &App) -> bool {
        let current = history.for_engine(self.engine);
        if self.total == history.entries.len()
            && current
                .map(|entry| entry.id)
                .eq(self.entries.iter().map(|entry| entry.id))
        {
            return false;
        }
        let selected = self.visible.get(self.selected).map(|&i| self.entries[i].id);
        self.total = history.entries.len();
        self.entries = history.for_engine(self.engine).cloned().collect();
        self.filter(cx);
        self.selected = selected
            .and_then(|id| self.visible.iter().position(|&i| self.entries[i].id == id))
            .unwrap_or_else(|| self.selected.min(self.visible.len().saturating_sub(1)));
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        true
    }

    fn delete_entry(&self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.workbench.update(cx, |view, cx| {
            if view.profiles[self.profile].query_history.remove(id) {
                view.persist_history_change(window, cx);
            }
        });
        self.focus_search(window, cx);
    }

    fn confirm_clear(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.workbench.upgrade() else {
            return;
        };
        let profile = &owner.read(cx).profiles[self.profile];
        let ids: Vec<_> = profile.query_history.ids().collect();
        if ids.is_empty() {
            return;
        }
        let count = ids.len();
        let noun = if count == 1 { "entry" } else { "entries" };
        let name = profile.draft.value(Field::Name);
        let approval = review_plan(
            "Clear query history?",
            format!(
                "Permanently remove all {count} query history {noun} for {name} across all engines?"
            ),
            None,
            ReviewButton::Danger("Clear"),
            window,
            cx,
        );
        let index = self.profile;
        cx.spawn_in(window, async move |picker, cx| {
            if approval.recv().await != Ok(true) {
                return;
            }
            let _ = picker.update_in(cx, |picker, window, cx| {
                owner.update(cx, |view, cx| {
                    if view.profiles[index].query_history.clear_reviewed(&ids) {
                        view.persist_history_change(window, cx);
                    } else {
                        window.show_toast(
                            ToastMessage::warning(
                                "Query history changed. Review it again before clearing.",
                            ),
                            cx,
                        );
                    }
                });
                picker.focus_search(window, cx);
            });
        })
        .detach();
    }

    fn focus_search(&self, window: &mut Window, cx: &App) {
        let focus = self.input.read(cx).focus_handle(cx);
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
    }

    fn move_selection(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible.is_empty()
            || !self.input.read(cx).focus_handle(cx).is_focused(window)
            || self.input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
        {
            return;
        }
        cx.stop_propagation();
        self.selected = if down {
            (self.selected + 1).min(self.visible.len() - 1)
        } else {
            self.selected.saturating_sub(1)
        };
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn open(&self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&index) = self.visible.get(row) else {
            return;
        };
        self.open_entry(&self.entries[index], window, cx);
    }

    fn open_entry(&self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        let (profile, engine, text) = (self.profile, self.engine, entry.text.clone());
        let workbench = self.workbench.clone();
        window.close_dialog(cx);
        window.on_next_frame(move |window, cx| {
            let _ = workbench.update(cx, |view, cx| {
                view.reopen_history_query(profile, engine, text, window, cx);
            });
        });
    }

    fn row(&self, row: usize, current: u64, cx: &Context<Self>) -> Div {
        let entry = &self.entries[self.visible[row]];
        let id = entry.id;
        let time = age(entry.completed, current);
        let text = entry.text.split('\n').next().unwrap_or_default();
        let preview = if let Some(owner) = self.workbench.upgrade()
            && crate::desktop::demo::relational(self.engine)
        {
            owner.read(cx).preferences.sql_preview(text.to_owned(), cx)
        } else {
            crate::desktop::dialog::Preview::text(text.to_owned())
        };
        div()
            .flex()
            .items_center()
            .gap_1()
            .w_full()
            .child(
                ListItem::new(("historical-query", id))
                    .role(Role::ListItem)
                    .accessibility_label(format!("{}, {time}", entry.text))
                    .selected(row == self.selected)
                    .aria_selected(row == self.selected)
                    .min_w_0()
                    .flex_1()
                    .h(px(44.))
                    .rounded_md()
                    .child(preview.render(div().flex_1().min_w_0().truncate(), cx))
                    .child(
                        Label::new(time)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .on_click(cx.listener(move |picker, _, window, cx| {
                        if let Some(entry) = picker.entries.iter().find(|entry| entry.id == id) {
                            picker.open_entry(entry, window, cx);
                        }
                    })),
            )
            .child(
                icon_button(
                    ("copy-history-entry", id),
                    IconName::Copy,
                    format!("Copy query for {}", entry.text),
                )
                .size(px(28.))
                .flex_shrink_0()
                .tab_stop(true)
                .on_click(cx.listener(move |picker, _, _, cx| {
                    if let Some(entry) = picker.entries.iter().find(|entry| entry.id == id) {
                        cx.write_to_clipboard(ClipboardItem::new_string(entry.text.clone()));
                    }
                })),
            )
            .child(hover_hint(
                icon_button(
                    ("delete-history-entry", id),
                    IconName::Trash,
                    format!("Delete history entry for {}", entry.text),
                )
                .size(px(28.))
                .flex_shrink_0()
                .tab_stop(true)
                .text_color(cx.theme().danger)
                .on_click(
                    cx.listener(move |picker, _, window, cx| picker.delete_entry(id, window, cx)),
                ),
                "Delete history entry",
                None,
            ))
    }
}

impl Render for HistoryPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let height = (window.viewport_size().height * 0.5).min(px(352.));
        let current = now();
        div()
            .id("query-history-picker")
            .flex()
            .flex_col()
            .gap_2()
            // The input binds arrow keys before raw key-down handlers run.
            .capture_action(cx.listener(|picker, _: &MoveUp, window, cx| {
                picker.move_selection(false, window, cx);
            }))
            .capture_action(cx.listener(|picker, _: &MoveDown, window, cx| {
                picker.move_selection(true, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.input)
                                .aria_label("Search query history")
                                .prefix(
                                    Icon::new(IconName::Search)
                                        .text_color(cx.theme().muted_foreground),
                                ),
                        ),
                    )
                    .child(
                        crate::desktop::dialog::action_button("clear-query-history")
                            .icon(IconName::Trash)
                            .label("Clear")
                            .accessibility_label("Clear History")
                            .when(self.total > 0, |button| {
                                button.text_color(cx.theme().danger)
                            })
                            .flex_shrink_0()
                            .tab_stop(true)
                            .disabled(self.total == 0)
                            .on_click(cx.listener(|picker, _, window, cx| {
                                picker.confirm_clear(window, cx)
                            })),
                    ),
            )
            .when_else(
                self.visible.is_empty(),
                |view| {
                    view.child(
                        Label::new(if self.total == 0 {
                            "No completed queries for this connection."
                        } else if self.entries.is_empty() {
                            "No completed queries for this engine."
                        } else {
                            "No matching queries."
                        })
                        .text_color(cx.theme().muted_foreground)
                        .py(px(6.)),
                    )
                },
                |view| {
                    view.child(
                        div()
                            .id("query-history-list")
                            .role(Role::List)
                            .aria_label("Recent queries")
                            .child(
                                uniform_list(
                                    "recent-queries",
                                    self.visible.len(),
                                    cx.processor(
                                        move |picker, range: std::ops::Range<usize>, _, cx| {
                                            range.map(|row| picker.row(row, current, cx)).collect()
                                        },
                                    ),
                                )
                                .w_full()
                                .h((px(44.) * self.visible.len()).min(height))
                                .track_scroll(&self.scroll),
                            ),
                    )
                },
            )
    }
}

impl Workbench {
    pub(super) fn persist_history_change(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.session_store.is_some() {
            self.persist_session(window, cx);
        }
        cx.notify();
    }

    pub(in crate::desktop::workbench) fn show_query_history(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let profile = &self.profiles[index];
        let engine = profile.draft.engine;
        let title = format!("Query History · {}", profile.draft.value(Field::Name));
        let owner = cx.entity();
        let host = self.main_window;
        cx.defer(move |cx| {
            let _ = host.update(cx, |_, window, cx| {
                window.activate_window();
                if window.has_active_dialog(cx) {
                    return;
                }
                let picker = cx.new(|cx| HistoryPicker::new(&owner, index, engine, window, cx));
                let focus = picker.read(cx).input.read(cx).focus_handle(cx);
                crate::desktop::dialog::open(window, cx, move |dialog, _, _| {
                    dialog
                        .title(title.clone())
                        .width(px(500.))
                        .margin_top(px(48.))
                        .entrance(DialogEntrance::None)
                        .on_ok(|_, _, _| false)
                        .child(picker.clone())
                });
                window.on_next_frame(move |window, cx| focus.focus(window, cx));
            });
        });
    }

    fn reopen_history_query(
        &mut self,
        index: usize,
        engine: Engine,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &self.profiles[index];
        if profile.draft.engine != engine {
            return;
        }
        if profile.history_queries[engine as usize]
            .as_ref()
            .is_some_and(|draft| draft.dirty(engine, cx) || draft.save_busy() || draft.running())
        {
            self.reveal_tab(index, Tab::HistoryQuery, window, cx);
            window.show_toast(
                ToastMessage::warning(
                    "Finish or close the current history query before opening another.",
                ),
                cx,
            );
            return;
        }
        let mut draft =
            Self::build_query(index, QueryKey::History(engine), text.clone(), window, cx);
        draft.history_text = Some(text);
        self.profiles[index].history_queries[engine as usize] = Some(draft);
        self.reveal_tab(index, Tab::HistoryQuery, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Engine, LIMIT, QueryHistory};

    #[test]
    fn history_keeps_the_latest_reads_in_order_and_filters_by_engine() {
        let mut history = QueryHistory::default();
        for limit in 1..=LIMIT + 1 {
            history.record(
                Engine::Postgres,
                vec![format!("SELECT id FROM customers LIMIT {limit};")],
            );
        }
        history.record(Engine::Redis, vec!["get    demo:greeting".into()]);
        let postgres: Vec<_> = history
            .for_engine(Engine::Postgres)
            .map(|entry| entry.text.as_str())
            .collect();
        assert_eq!(history.entries.len(), LIMIT);
        assert_eq!(
            postgres.first().copied(),
            Some("SELECT id FROM customers LIMIT 41;")
        );
        assert_eq!(
            postgres.last().copied(),
            Some("SELECT id FROM customers LIMIT 3;")
        );
        assert_eq!(
            history.for_engine(Engine::Redis).next().unwrap().text,
            Engine::Redis.editor().2
        );
        history.trim();
        assert_eq!(history.entries.len(), LIMIT / 2);
    }

    #[test]
    fn history_ignores_invalid_optional_records_and_normalizes_valid_reads() {
        let entries = serde_json::json!([
            {"engine": "PostgreSQL", "text": "SELECT  id\nFROM customers;", "completed": 1},
            {"engine": "PostgreSQL", "text": "SELECT 'private synthetic literal';", "completed": 2},
            {"engine": "Redis", "text": "SET demo:greeting other", "completed": 3},
            {"engine": "unknown", "text": "SELECT id FROM customers;", "completed": 4},
            "unsupported record"
        ]);
        let history = QueryHistory::deserialize(entries).unwrap();
        assert_eq!(history.entries.len(), 1);
        assert_eq!(history.entries[0].text, "SELECT id FROM customers;");
        assert!(
            QueryHistory::deserialize(serde_json::json!({"old": true}))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn deleting_a_restored_duplicate_removes_only_that_entry() {
        let entries = serde_json::json!([
            {"engine": "PostgreSQL", "text": "SELECT id FROM customers;", "completed": 1},
            {"engine": "PostgreSQL", "text": "SELECT id FROM customers;", "completed": 1},
            {"engine": "Redis", "text": "GET demo:greeting", "completed": 2},
        ]);
        let mut history = QueryHistory::deserialize(entries).unwrap();
        let ids: Vec<_> = history.ids().collect();
        assert!(history.remove(ids[1]));
        assert!(!history.remove(ids[1]));
        assert_eq!(history.ids().collect::<Vec<_>>(), [ids[0], ids[2]]);
        let persisted = serde_json::to_value(&history).unwrap();
        assert!(persisted[0].get("id").is_none());
    }

    #[test]
    fn clear_requires_the_reviewed_history_and_includes_all_engines() {
        let mut history = QueryHistory::default();
        history.record(Engine::Postgres, vec!["SELECT id FROM customers;".into()]);
        history.record(Engine::Redis, vec!["GET demo:greeting".into()]);
        let before: Vec<_> = history.ids().collect();
        assert!(!history.clear_reviewed(&before[..1]));
        history.record(Engine::Postgres, vec!["SELECT name FROM customers;".into()]);
        assert!(!history.clear_reviewed(&before));
        let all: Vec<_> = history.ids().collect();
        assert_eq!(all.len(), 3);
        assert!(history.clear_reviewed(&all));
        assert!(history.is_empty());
        history.record(Engine::Redis, vec!["GET demo:greeting".into()]);
        assert!(history.ids().next().unwrap() > all[2]);
    }
}
