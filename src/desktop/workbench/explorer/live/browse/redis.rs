use super::*;
use crate::desktop::{
    live_catalog::{
        Credentials,
        read::{KeyPage, KeyPreview, KeyTtl},
    },
    profile::ProfileDraft,
    workbench::toolbar,
};
use gpui_kit::component::{Selectable, input::InputEvent};
use gpui_kit::prelude::FluentBuilder;
use std::sync::Arc;

pub(in crate::desktop::workbench::explorer::live) struct RedisBrowser {
    draft: ProfileDraft,
    auth: Arc<Credentials>,
    input: Entity<InputState>,
    prefix: String,
    batch: usize,
    scan: Request<KeyPage>,
    key: Option<String>,
    preview: Request<KeyPreview>,
    list_scroll: ScrollHandle,
    value_scroll: ScrollHandle,
    _input_events: Subscription,
}

impl RedisBrowser {
    pub(in crate::desktop::workbench::explorer::live) fn new(
        draft: ProfileDraft,
        auth: Arc<Credentials>,
        key: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = if draft.allows_redis_key_scan() {
            "Filter by key prefix"
        } else {
            "Enter the exact key name"
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .validate(|value, _| value.len() <= 1024)
        });
        let _input_events = cx.subscribe_in(&input, window, |browser, _, event, window, cx| {
            if matches!(
                event,
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                }
            ) {
                browser.search(window, cx);
            }
        });
        let mut browser = Self {
            draft,
            auth,
            input,
            prefix: String::new(),
            batch: 1,
            scan: Request::default(),
            key: None,
            preview: Request::default(),
            list_scroll: ScrollHandle::new(),
            value_scroll: ScrollHandle::new(),
            _input_events,
        };
        if let Some(key) = key {
            browser.select(key, window, cx);
        }
        browser
    }

    fn search(&mut self, window: &Window, cx: &mut Context<Self>) {
        let input = self.input.read(cx).value().to_string();
        if !self.draft.allows_redis_key_scan() {
            if input.is_empty() {
                self.key = None;
                self.preview.replace(State::Idle);
                cx.notify();
            } else {
                self.select(input, window, cx);
            }
            return;
        }
        self.prefix = input;
        if self
            .key
            .as_ref()
            .is_some_and(|key| !key.starts_with(&self.prefix))
        {
            self.key = None;
            self.preview.replace(State::Idle);
        }
        self.scan_keys(0, 1, window, cx);
    }

    fn scan_keys(&mut self, cursor: u64, batch: usize, window: &Window, cx: &mut Context<Self>) {
        self.batch = batch;
        self.list_scroll.set_offset(point(px(0.), px(0.)));
        let job = ReadJob::keys(
            self.draft.clone(),
            self.auth.clone(),
            self.prefix.clone(),
            cursor,
        );
        self.scan
            .start(job, |browser| &mut browser.scan, window, cx);
    }

    pub(in crate::desktop::workbench::explorer::live) fn select(
        &mut self,
        key: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.value_scroll.set_offset(point(px(0.), px(0.)));
        let job = ReadJob::key(self.draft.clone(), self.auth.clone(), key.clone());
        self.key = Some(key);
        self.preview
            .start(job, |browser| &mut browser.preview, window, cx);
    }

    fn key_list(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let page = self.scan.ready();
        let cursor = page.and_then(|page| page.next_cursor);
        let mut caption = format!("Batch {}", self.batch);
        if let Some(page) = page {
            let count = page.keys.len();
            let unit = if count == 1 { "key" } else { "keys" };
            caption.push_str(&format!(" · {count} {unit}"));
        }
        pane()
            .flex_basis(px(290.))
            .flex_grow(0.8)
            .flex_shrink(1.)
            .min_w(px(112.))
            .max_w(px(420.))
            .border_r_1()
            .border_color(theme.border)
            .child(
                toolbar(cx)
                    .border_b_1()
                    .child(Label::new(caption))
                    .child(div().flex_1())
                    .when(self.scan.loading(), |bar| {
                        bar.child(
                            control("redis-stop-scan", "Stop scan").on_click(cx.listener(
                                |browser, _, _, cx| {
                                    browser.scan.replace(State::Canceled);
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .when_some(cursor, |bar, cursor| {
                        bar.child(
                            control("redis-scan-more", "Scan more").on_click(cx.listener(
                                move |browser, _, window, cx| {
                                    browser.scan_keys(cursor, browser.batch + 1, window, cx);
                                },
                            )),
                        )
                    }),
            )
            .child(match &self.scan.state {
                State::Idle => message(
                    "Search for a prefix to list keys. An empty prefix lists all keys.",
                    cx,
                )
                .into_any_element(),
                State::Loading { .. } => message("Scanning keys…", cx).into_any_element(),
                State::Failed(issue) => error(*issue, cx).into_any_element(),
                State::Canceled => {
                    message("Scan canceled. Click Search keys to try again.", cx).into_any_element()
                }
                State::Ready(page) => pane()
                    .id("redis-key-list")
                    .role(Role::List)
                    .aria_label("Redis keys")
                    .flex_1()
                    .track_scroll(&self.list_scroll)
                    .overflow_y_scroll()
                    .p_2()
                    .gap_1()
                    .when(page.keys.is_empty(), |list| {
                        list.child(message(
                            if cursor.is_some() {
                                "No matching keys in this batch. Click Scan more."
                            } else {
                                "No matching keys."
                            },
                            cx,
                        ))
                    })
                    .when(page.limited, |list| {
                        list.child(message("Some keys could not be displayed.", cx))
                    })
                    .children(page.keys.iter().enumerate().map(|(index, key)| {
                        let selected = self.key.as_ref() == Some(key);
                        let target = key.clone();
                        Button::new(("redis-key", index))
                            .small()
                            .outline()
                            .w_full()
                            .min_w_0()
                            .flex_shrink_0()
                            .selected(selected)
                            .toggled(selected)
                            .when(selected, |button| button.primary())
                            .accessibility_label(key.clone())
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .font_family(theme.mono_font_family.clone())
                                    .child(key.clone()),
                            )
                            .on_click(cx.listener(move |browser, _, window, cx| {
                                browser.select(target.clone(), window, cx);
                            }))
                    }))
                    .into_any_element(),
            })
    }

    fn value(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let Some(key) = self.key.as_ref() else {
            let hint = if self.draft.allows_redis_key_scan() {
                "Select a key to see its value."
            } else {
                "Enter a key name and press Return to read its value."
            };
            return pane().flex_1().child(message(hint, cx));
        };
        let name = key.clone();
        let refresh = if self.preview.loading() {
            control("redis-stop-value", "Stop").on_click(cx.listener(|browser, _, _, cx| {
                browser.preview.replace(State::Canceled);
                cx.notify();
            }))
        } else {
            control("redis-refresh-key", "Refresh key").on_click(
                cx.listener(move |browser, _, window, cx| browser.select(name.clone(), window, cx)),
            )
        };
        pane()
            .flex_1()
            .child(
                toolbar(cx)
                    .border_b_1()
                    .child(
                        Label::new(key.clone())
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_family(theme.mono_font_family.clone()),
                    )
                    .child(refresh),
            )
            .child(match &self.preview.state {
                State::Idle | State::Loading { .. } => {
                    message("Reading key…", cx).into_any_element()
                }
                State::Canceled => {
                    message("Read canceled. Click Refresh key to try again.", cx).into_any_element()
                }
                State::Failed(issue) => error(*issue, cx).into_any_element(),
                State::Ready(preview) => pane()
                    .id("redis-value")
                    .flex_1()
                    .track_scroll(&self.value_scroll)
                    .overflow_y_scroll()
                    .p_3()
                    .gap_2()
                    .child(detail("Type", preview.kind.clone(), cx))
                    .child(detail("Expires in", expiration(&preview.ttl), cx))
                    .child(
                        Label::new("Value preview")
                            .mt_2()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(match &preview.value {
                        Err(issue) => error(*issue, cx).into_any_element(),
                        Ok(value) => pane()
                            .p_2()
                            .gap_2()
                            .bg(theme.sidebar)
                            .rounded_md()
                            .border_1()
                            .border_color(theme.border)
                            .child(code_preview(&value.text, cx))
                            .when(value.limited, |view| {
                                view.child(
                                    Label::new("Showing a sample of this value.")
                                        .text_color(theme.muted_foreground),
                                )
                            })
                            .into_any_element(),
                    })
                    .into_any_element(),
            })
    }
}

impl Render for RedisBrowser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can_list = self.draft.allows_redis_key_scan();
        let (field, action) = if can_list {
            ("Key prefix", "Search keys")
        } else {
            ("Exact key name", "Open key")
        };
        pane()
            .flex_1()
            .child(
                toolbar(cx)
                    .border_b_1()
                    .min_h(px(40.))
                    .child(Label::new(field))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(search_field(&self.input, field)),
                    )
                    .child(control("redis-search", action).on_click(
                        cx.listener(|browser, _, window, cx| browser.search(window, cx)),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .when(can_list, |row| row.child(self.key_list(cx)))
                    .child(self.value(cx)),
            )
    }
}

fn detail(label: &'static str, value: String, cx: &App) -> impl IntoElement {
    div()
        .id(label)
        .flex()
        .flex_wrap()
        .items_start()
        .gap_2()
        .child(
            Label::new(label)
                .w(px(82.))
                .text_color(cx.theme().muted_foreground),
        )
        .child(Label::new(value))
}

fn expiration(ttl: &KeyTtl) -> String {
    let seconds = match ttl {
        KeyTtl::Persistent => return "No expiration".to_owned(),
        KeyTtl::Milliseconds(ms) if *ms < 1000 => return "Less than 1 second".to_owned(),
        KeyTtl::Milliseconds(ms) => ms / 1000,
    };
    if seconds >= 3600 {
        format!("{}h {}m", seconds / 3600, (seconds / 60) % 60)
    } else if seconds >= 60 {
        format!("{}m {}s", seconds / 60, seconds % 60)
    } else if seconds == 1 {
        "1 second".to_owned()
    } else {
        format!("{seconds} seconds")
    }
}

#[cfg(test)]
mod tests {
    use super::{KeyTtl, expiration};

    #[test]
    fn redis_expiration_keeps_persistent_and_short_lifetimes_distinct() {
        assert_eq!(expiration(&KeyTtl::Persistent), "No expiration");
        assert_eq!(expiration(&KeyTtl::Milliseconds(500)), "Less than 1 second");
        assert_eq!(expiration(&KeyTtl::Milliseconds(61_000)), "1m 1s");
        assert_eq!(expiration(&KeyTtl::Milliseconds(3_720_000)), "1h 2m");
    }
}
