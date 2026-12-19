use super::*;
use gpui_kit::component::{Selectable, scroll::ScrollableElement};

pub(super) enum Navigation {
    Previous,
    Next,
    Accept,
    Dismiss,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Panel {
    Add,
    Models,
    Approval,
    Thinking,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Models,
    Approval,
    Thinking,
    Add,
    Tasks,
    Context,
}

pub(super) struct Picker {
    filter: Entity<InputState>,
    panel: Option<Panel>,
    dismissed: bool,
    index: usize,
    scroll: ScrollHandle,
}
impl Picker {
    pub fn new(w: &mut Window, cx: &mut Context<Chat>) -> (Self, Subscription) {
        let filter = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Search…")
                .validate(|s, _| s.len() <= 160)
        });
        let watch = cx.subscribe(&filter, |chat, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                chat.picker.index = 0;
                chat.picker.scroll.set_offset(Point::default());
                cx.notify()
            }
        });
        (
            Self {
                filter,
                panel: None,
                dismissed: false,
                index: 0,
                scroll: ScrollHandle::new(),
            },
            watch,
        )
    }
    pub fn input_changed(&mut self) {
        self.panel = None;
        self.dismissed = false;
        self.reset_selection();
    }
    pub(super) fn reset_selection(&mut self) {
        self.index = 0;
        self.scroll.set_offset(Point::default());
    }
}

const TASKS: [(&str, &str); 4] = [
    ("/plan", "Plan a project"),
    ("/query", "Write a query"),
    ("/build", "Design a database"),
    ("/help", "Ask about DataStudio"),
];
fn inline(text: &str) -> Option<(Kind, &str)> {
    if text.ends_with(char::is_whitespace) {
        return None;
    }
    let word = text.split_whitespace().next_back()?;
    if let Some(name) = word.strip_prefix('@') {
        Some((Kind::Context, name))
    } else if text.trim_start() == word {
        word.strip_prefix('/').map(|s| (Kind::Tasks, s))
    } else {
        None
    }
}

fn insert(text: &str, token: &str, replace: bool) -> String {
    let mut prefix = text;
    if replace && inline(text).is_some() {
        let last = text.split_whitespace().next_back().unwrap_or_default();
        prefix = &text[..text.len() - last.len()];
    }
    if token.starts_with('/') {
        let body = prefix.trim_start();
        let tail = body
            .split_whitespace()
            .next()
            .filter(|word| word.starts_with('/'))
            .map_or(body, |word| body[word.len()..].trim_start());
        return format!("{token} {tail}");
    }
    format!(
        "{prefix}{}{token} ",
        if prefix.is_empty() || prefix.ends_with(char::is_whitespace) {
            ""
        } else {
            " "
        }
    )
}

// Only consume the partial reference before the caret. Preserve text after it.
fn complete(text: &str, cursor: usize, token: &str, after_chip: bool) -> (String, usize) {
    if token.starts_with('/') {
        let result = insert(text, token, false);
        let caret = result.len();
        return (result, caret);
    }
    let (before, after) = text.split_at(cursor);
    let replace = !after_chip && matches!(inline(before), Some((Kind::Context, _)));
    let mut result = insert(before, token, replace);
    let caret = result.len();
    result.push_str(after.strip_prefix(' ').unwrap_or(after));
    (result, caret)
}

fn commands(filter: &str) -> Vec<(String, String)> {
    TASKS
        .iter()
        .filter(|(k, v)| {
            k[1..].starts_with(filter)
                || (*k == "/query" && "sql".starts_with(filter))
                || v.to_ascii_lowercase().contains(filter)
        })
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

impl Chat {
    pub(super) fn add_token(&mut self, token: &str, w: &mut Window, cx: &mut Context<Self>) {
        let state = self.request.read(cx);
        let value = state.value();
        let cursor = state.cursor();
        // A completed chip immediately before the caret is a separate attachment.
        let after_chip = state.tokens().iter().any(|t| t.range().end == cursor);
        let (text, caret) = complete(&value, cursor, token, after_chip);
        if text
            .split_whitespace()
            .filter(|s| s.starts_with('@'))
            .count()
            > 4
        {
            self.error = Some("Use up to four references.");
            self.dismiss_picker(w, cx);
            return;
        }
        self.edit_request(text, caret, Some(token), w, cx);
    }
    pub(super) fn toggle_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.toggle_panel(Panel::Add, w, cx)
    }
    pub(super) fn toggle_panel(&mut self, panel: Panel, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.mcp {
            return;
        }
        if self.picker.panel == Some(panel) {
            self.dismiss_picker(w, cx);
            return;
        }
        self.picker.input_changed();
        self.picker.panel = Some(panel);
        if matches!(panel, Panel::Approval | Panel::Thinking) {
            self.picker.index = if panel == Panel::Approval {
                usize::from(self.mode == Mode::Auto)
            } else {
                self.owner
                    .upgrade()
                    .and_then(|o| {
                        let catalog = &o.read(cx).ai.catalog;
                        catalog
                            .selected()?
                            .levels
                            .iter()
                            .position(|level| *level == catalog.effort)
                    })
                    .unwrap_or_default()
            };
            self.request.read(cx).focus_handle(cx).focus(w, cx);
            cx.notify();
            return;
        }
        self.picker
            .filter
            .update(cx, |v, cx| v.set_value("", w, cx));
        self.picker.filter.read(cx).focus_handle(cx).focus(w, cx);
        cx.notify()
    }
    pub(super) fn hide_picker(&mut self, cx: &mut Context<Self>) {
        self.picker.panel = None;
        self.picker.dismissed = true;
        cx.notify()
    }
    fn dismiss_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.hide_picker(cx);
        self.request.read(cx).focus_handle(cx).focus(w, cx);
    }
    fn choices(&self, view: &Workbench, cx: &App) -> Option<(Kind, Vec<(String, String)>)> {
        if self.mcp || self.picker.dismissed || self.pending.is_some() {
            return None;
        }
        let catalog = &view.ai.catalog;
        match self.picker.panel {
            Some(Panel::Approval) => {
                return Some((
                    Kind::Approval,
                    [Mode::Ask, Mode::Auto]
                        .map(|m| (m.title().into(), m.help().into()))
                        .into(),
                ));
            }
            Some(Panel::Models) => {
                let filter = self
                    .picker
                    .filter
                    .read(cx)
                    .value()
                    .trim()
                    .to_ascii_lowercase();
                let selected = catalog.selected();
                return Some((
                    Kind::Models,
                    catalog
                        .entries
                        .iter()
                        .filter(|m| m.id.to_ascii_lowercase().contains(&filter))
                        .map(|m| {
                            (
                                m.id.clone(),
                                if selected.is_some_and(|v| v.id == m.id) {
                                    "Selected".into()
                                } else {
                                    String::new()
                                },
                            )
                        })
                        .collect(),
                ));
            }
            Some(Panel::Thinking) => {
                return Some((
                    Kind::Thinking,
                    catalog
                        .selected()?
                        .levels
                        .iter()
                        .map(|level| {
                            (
                                level.label().into(),
                                if *level == catalog.effort {
                                    "Selected".into()
                                } else {
                                    String::new()
                                },
                            )
                        })
                        .collect(),
                ));
            }
            _ => {}
        }
        let state = self.request.read(cx);
        let text = state.value();
        let (kind, filter) = if self.picker.panel == Some(Panel::Add) {
            let q = self.picker.filter.read(cx).value().trim().to_lowercase();
            match q.chars().next() {
                Some('@') => (Kind::Context, q[1..].to_string()),
                Some('/') => (Kind::Tasks, q[1..].to_string()),
                _ => (Kind::Add, q),
            }
        } else {
            if state
                .tokens()
                .iter()
                .any(|t| t.range().end == state.cursor())
            {
                return None;
            }
            let (kind, q) = inline(&text[..state.cursor()])?;
            (kind, q.to_lowercase())
        };
        let mut items = if kind == Kind::Context {
            vec![]
        } else {
            commands(&filter)
        };
        if kind != Kind::Tasks {
            items.extend(
                self.references(view, &filter, false)
                    .into_iter()
                    .map(|(k, v)| {
                        let detail = if k == "@last" {
                            "Previous chat draft".into()
                        } else {
                            v
                        };
                        (k, detail)
                    }),
            );
        }
        Some((kind, items))
    }
    fn accept(&mut self, kind: Kind, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        match kind {
            Kind::Approval => {
                self.mode = if name == Mode::Auto.title() {
                    Mode::Auto
                } else {
                    Mode::Ask
                }
            }
            Kind::Models | Kind::Thinking => {
                let _ = self.owner.update(cx, |view, cx| {
                    let catalog = &mut view.ai.catalog;
                    if kind == Kind::Models {
                        catalog.choose(name);
                    } else if let Some(level) = catalog
                        .selected()
                        .and_then(|m| m.levels.iter().find(|l| l.label() == name))
                    {
                        catalog.effort = *level;
                    }
                    cx.notify();
                });
            }
            _ => return self.add_token(name, w, cx),
        }
        self.error = None;
        self.prepared = None;
        self.dismiss_picker(w, cx);
    }
    pub(super) fn navigate(&mut self, action: Navigation, w: &mut Window, cx: &mut Context<Self>) {
        if !self.request.read(cx).focus_handle(cx).is_focused(w)
            && !self.picker.filter.read(cx).focus_handle(cx).is_focused(w)
        {
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let Some((kind, choices)) = self.choices(owner.read(cx), cx) else {
            return;
        };
        match action {
            Navigation::Dismiss => self.dismiss_picker(w, cx),
            Navigation::Accept => {
                if let Some((name, _)) = choices.get(self.picker.index) {
                    self.accept(kind, name, w, cx)
                }
            }
            _ if !choices.is_empty() => {
                let index = if matches!(action, Navigation::Previous) {
                    self.picker.index.saturating_sub(1)
                } else {
                    self.picker.index + 1
                };
                self.picker.index = index.min(choices.len() - 1);
                self.picker.scroll.scroll_to_item(self.picker.index);
                cx.notify()
            }
            _ => {}
        }
        w.prevent_default();
        cx.stop_propagation()
    }
    fn approval(&self, cx: &Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let mut menu = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(340.))
            .p(px(5.))
            .flex_shrink_0()
            .bg(cx.theme().popover)
            .rounded(px(15.))
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .child(
                div()
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .h(px(24.))
                    .text_color(muted)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .child("How should AI actions be approved?"),
                    )
                    .child(
                        Button::new("approval-help")
                            .accessibility_label("Learn more about approvals")
                            .ghost()
                            .small()
                            .px(px(4.))
                            .h(px(22.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .underline()
                                    .text_color(muted)
                                    .child("Learn more"),
                            )
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.hide_picker(cx);
                                let _ = s.owner.update(cx, |v, cx| {
                                    v.open_documentation(Some("Review AI changes"), w, cx)
                                });
                            })),
                    ),
            );
        for (i, mode) in [Mode::Ask, Mode::Auto].into_iter().enumerate() {
            menu = menu.child(
                Button::new(("approval", i))
                    .ghost()
                    .w_full()
                    .h(px(39.))
                    .rounded(px(11.))
                    .px(px(7.))
                    .accessibility_label(format!("{} · {}", mode.title(), mode.help()))
                    .selected(i == self.picker.index)
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .items_center()
                            .gap(px(7.))
                            .child(
                                view::mode_icon(mode)
                                    .size(px(17.))
                                    .text_color(cx.theme().foreground),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .line_height(px(16.))
                                            .font_weight(FontWeight::NORMAL)
                                            .child(mode.title()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .line_height(px(15.))
                                            .font_weight(FontWeight::NORMAL)
                                            .truncate()
                                            .text_color(muted)
                                            .child(mode.help()),
                                    ),
                            )
                            .children(
                                (mode == self.mode)
                                    .then(|| Icon::new(IconName::Check).size(px(15.))),
                            ),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.accept(Kind::Approval, mode.title(), w, cx)
                    })),
            );
        }
        menu
    }

    pub(super) fn picker_view(&self, view: &Workbench, cx: &Context<Self>) -> Option<Div> {
        let (kind, items) = self.choices(view, cx)?;
        if kind == Kind::Approval {
            return Some(self.approval(cx));
        }
        let models = kind == Kind::Models;
        let settings = matches!(kind, Kind::Models | Kind::Thinking);
        let scrollable = items.len() > if settings { 8 } else { 9 };
        let mut list = div()
            .id("context-options")
            .max_h(px(218.))
            .overflow_y_scroll()
            .track_scroll(&self.picker.scroll);
        if items.is_empty() {
            let msg = match kind {
                Kind::Models if view.ai.catalog.loading() => "Loading models…",
                Kind::Models => view.ai.catalog.error.unwrap_or("No matching models"),
                Kind::Tasks => "No matching commands",
                Kind::Context => "No matching references in this workspace",
                _ => "No matching commands or references",
            };
            list = list.child(
                div()
                    .p_2()
                    .text_size(px(12.))
                    .text_color(cx.theme().muted_foreground)
                    .child(msg),
            );
        }
        for (i, (name, value)) in items.into_iter().enumerate() {
            let (title, mut detail, icon, color) =
                tokens::presentation(&name, &value, &self.profile, cx);
            if let Some(parent) = self.query_parent(view, &name) {
                detail = parent;
            }
            let task = name.starts_with('/');
            let checked = !detail.is_empty();
            list = list.child(
                Button::new(("choice", i))
                    .ghost()
                    .w_full()
                    .h(px(if settings { 26. } else { 22. }))
                    .rounded(px(5.))
                    .px(px(5.))
                    .selected(i == self.picker.index)
                    .accessibility_label(format!("{title} {detail}"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .w_full()
                            .when(!settings && (!task || self.picker.panel.is_some()), |d| {
                                d.child(Icon::new(icon).size(px(14.)).text_color(color))
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .when_else(
                                        settings,
                                        |d| d.flex_1(),
                                        |d| d.max_w(relative(0.58)),
                                    )
                                    .text_size(px(13.))
                                    .truncate()
                                    .when(task, |d| {
                                        d.text_color(color).font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .child(title),
                            )
                            .when_else(
                                settings,
                                |d| {
                                    d.children(
                                        checked.then(|| Icon::new(IconName::Check).size(px(14.))),
                                    )
                                },
                                |d| {
                                    d.child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_right()
                                            .truncate()
                                            .text_size(px(11.5))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(detail),
                                    )
                                },
                            ),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| s.accept(kind, &name, w, cx))),
            );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .p(px(3.))
                .rounded(px(10.))
                .shadow_md()
                .bg(cx.theme().popover)
                .border_1()
                .border_color(cx.theme().border)
                .children(
                    matches!(self.picker.panel, Some(Panel::Add | Panel::Models)).then(|| {
                        Input::new(&self.picker.filter)
                            .small()
                            .aria_label(if models {
                                "Search models"
                            } else {
                                "Search context and commands"
                            })
                            .appearance(false)
                            .bordered(false)
                            .prefix(Icon::new(IconName::Search).small())
                    }),
                )
                .child(list.when(scrollable, |list| {
                    list.vertical_scrollbar(&self.picker.scroll)
                }))
                .children(models.then(|| {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .pt_1()
                        .child(
                            Button::new("change-key")
                                .ghost()
                                .small()
                                .label(format!("{} · AI providers", view.ai.provider.name()))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.hide_picker(cx);
                                    let _ = s
                                        .owner
                                        .update(cx, |v, cx| v.open_ai_settings(false, w, cx));
                                })),
                        )
                        .child(
                            Button::new("refresh-models")
                                .ghost()
                                .small()
                                .icon(IconName::RefreshCw)
                                .label("Refresh")
                                .disabled(view.ai.catalog.loading())
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.prepared = None;
                                    s.error = None;
                                    s.picker.filter.update(cx, |v, cx| v.set_value("", w, cx));
                                    let _ = s.owner.update(cx, |v, cx| v.refresh_models(w, cx));
                                    cx.notify();
                                })),
                        )
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{commands, complete, inline, insert};
    #[test]
    fn command_and_context_completion_keeps_draft() {
        let (text, cursor) = complete("查 @fi please", "查 @fi".len(), "@file", false);
        assert_eq!(text, "查 @file please");
        assert_eq!(&text[..cursor], "查 @file ");
        assert_eq!(complete("/qu", 3, "/query", false), ("/query ".into(), 7));
        assert_eq!(
            complete("@file here", 5, "@database", true).0,
            "@file @database here"
        );
        assert_eq!(commands("sql")[0].0, "/query");
        assert_eq!(commands("design")[0].0, "/build");
    }

    #[test]
    fn accepting_a_choice_preserves_unrelated_text() {
        assert_eq!(insert("describe @fi", "@file", true), "describe @file ");
        assert_eq!(
            insert("describe @file", "@database", false),
            "describe @file @database "
        );
        assert_eq!(insert("/plan accounts", "/build", false), "/build accounts");
        assert_eq!(insert("/que", "/query", true), "/query ");
        assert!(inline("docs /a").is_none());
        assert!(inline("docs @a ").is_none());
    }
}
