use super::picker::{Navigation, Panel};
use super::*;
use crate::desktop::chrome::icon_button;
use gpui_kit::component::input::{Enter, Escape, MoveDown, MoveUp};

fn row() -> Div {
    div().flex().items_center().gap_1().flex_shrink_0()
}
fn stack() -> Div {
    div().flex().flex_col().gap_2().min_w_0()
}
fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(12.))
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
fn chip(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Button {
    Button::new(id).small().ghost().label(title.into())
}

impl Chat {
    fn turn(&self, i: usize, turn: &Turn, cx: &Context<Self>) -> Div {
        let mut card = stack()
            .flex_shrink_0()
            .child(
                div()
                    .ml_5()
                    .rounded(px(15.))
                    .px(px(13.))
                    .py(px(9.))
                    .text_size(px(13.))
                    .line_height(px(19.))
                    .bg(cx.theme().muted)
                    .child(turn.prompt.clone()),
            )
            .child(hint(
                format!("{}   ·   {}   ·   Draft", turn.source, turn.mode.title()),
                cx,
            ));
        let text = turn.plan.preview(self.engine);
        let advice = matches!(turn.plan, Plan::Advice(_));
        let can_reuse = text.len() <= 2400;
        card = card.child(
            div()
                .text_size(px(13.))
                .line_height(px(20.))
                .when(!advice, |d| {
                    d.rounded(px(10.))
                        .p_3()
                        .bg(cx.theme().muted)
                        .text_size(px(12.))
                        .font_family(cx.theme().mono_font_family.clone())
                })
                .child(text.clone()),
        );
        let mut actions = row().flex_wrap().child(
            chip(("copy-draft", i), "Copy")
                .icon(IconName::Copy)
                .on_click(move |_, w, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    w.show_toast(ToastMessage::success("Draft copied."), cx)
                }),
        );
        let write = matches!(
            turn.plan,
            Plan::Change(_) | Plan::Table(_) | Plan::Database { .. }
        );
        if write && self.pending.is_none() {
            if let Plan::Database { name, tables } = &turn.plan
                && self.engine != Engine::Sqlite
            {
                card=card.child(hint("Server setup is a script only. Review individual tables on the intended connection.",cx));
                if !self.owner.upgrade().is_some_and(|o| {
                    self.index
                        .and_then(|i| o.read(cx).profiles.get(i))
                        .is_some_and(|p| p.draft.value(Field::Database) == name)
                }) {
                    return card.child(hint("The connected database name does not match this plan. Table actions are locked.",cx)).child(actions);
                }
                for (n, sql) in tables.iter().enumerate() {
                    if let Ok(plan) = assistant::table_plan(self.engine, sql) {
                        actions = actions.child(self.review_button(
                            i * 10 + n,
                            Plan::Table(plan),
                            format!("Table {}", n + 1),
                            cx,
                        ));
                    }
                }
            } else {
                actions = actions.child(self.review_button(
                    i * 10,
                    turn.plan.clone(),
                    "Inspect plan".into(),
                    cx,
                ));
            }
        }
        if !self.mcp && turn.source != "MCP" && can_reuse && i + 1 == self.history.len() {
            actions = actions.child(
                chip(("continue", i), "Use @last")
                    .disabled(self.pending.is_some())
                    .on_click(cx.listener(|s, _, w, cx| s.add_token("@last", w, cx))),
            );
        }
        card.child(actions)
    }
    fn review_button(&self, id: usize, plan: Plan, title: String, cx: &Context<Self>) -> Button {
        Button::new(("inspect", id))
            .small()
            .outline()
            .label(title)
            .on_click(cx.listener(move |s, _, w, cx| {
                if let Some(owner) = s.owner.upgrade()
                    && s.current(owner.read(cx))
                {
                    owner.update(cx, |view, cx| view.review_proposal(plan.clone(), w, cx))
                }
            }))
    }
    fn tabs(&self, expanded: bool, can_expand: bool, cx: &Context<Self>) -> Div {
        let mcp = self.mcp;
        let busy = self.pending.is_some();
        let docs = self.owner.clone();
        let close = self.owner.clone();
        let expand = self.owner.clone();
        let theme = cx.theme();
        let label = if expanded {
            "Restore sidebar"
        } else {
            "Expand assistant"
        };
        let expand_icon = if expanded {
            IconName::Minimize
        } else {
            IconName::Maximize
        };
        row()
            .h(px(33.))
            .pl_2()
            .pr_1()
            .gap_0()
            .border_b_1()
            .border_color(theme.border)
            .children(["Chat", "MCP"].into_iter().enumerate().map(|(i, title)| {
                let active = mcp == (i == 1);
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .border_b_2()
                    .border_color(if active {
                        theme.primary
                    } else {
                        theme.transparent
                    })
                    .child(
                        chip(("ai-tab", i), title)
                            .text_size(px(13.))
                            .h(px(25.))
                            .px_3()
                            .disabled(busy && !active)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.mcp != (i == 1) && s.pending.is_none() {
                                    std::mem::swap(&mut s.request, &mut s.alternate);
                                    s.mcp = i == 1;
                                    s.picker.input_changed();
                                    s.prepared = None;
                                    s.error = None;
                                    s.show_latest(w, cx);
                                }
                                s.request.read(cx).focus_handle(cx).focus(w, cx);
                                cx.notify();
                            })),
                    )
            }))
            .child(div().flex_1())
            .child(hover_hint(
                icon_button("new-chat", IconName::Pencil, "New chat").on_click(cx.listener(
                    |s, _, w, cx| {
                        s.reset(w, cx);
                        s.request.read(cx).focus_handle(cx).focus(w, cx);
                    },
                )),
                "New chat · Clear both tabs",
                None,
            ))
            .child(hover_hint(
                icon_button("chat-docs", IconName::BookOpen, "Documentation").on_click(
                    move |_, w, cx| {
                        let _ = docs.update(cx, |v, cx| {
                            v.open_documentation(
                                Some(if mcp { "MCP clients" } else { "AI chat" }),
                                w,
                                cx,
                            )
                        });
                    },
                ),
                "Documentation",
                Some((&OpenDocumentation, "DataStudioWorkbench")),
            ))
            .child(div().mx_1().h(px(15.)).w(px(1.)).bg(theme.border))
            .children(can_expand.then(|| {
                hover_hint(
                    icon_button("expand-chat", expand_icon, label).on_click(move |_, _, cx| {
                        let _ = expand.update(cx, |v, cx| {
                            v.chat_expanded = !v.chat_expanded;
                            cx.notify()
                        });
                    }),
                    label,
                    None,
                )
            }))
            .child(
                icon_button("close-chat", IconName::X, "Close and clear chat").on_click(
                    move |_, w, cx| {
                        let _ = close.update(cx, |v, cx| v.open_assistant(w, cx));
                    },
                ),
            )
    }

    fn mode_button(&self, cx: &Context<Self>) -> Button {
        hover_hint(
            Button::new("permission-mode")
                .accessibility_label(self.mode.title())
                .small()
                .ghost()
                .child(mode_icon(self.mode).size(px(16.)))
                .child(div().text_size(px(12.)).child(self.mode.title()))
                .rounded_full()
                .h(px(27.))
                .px(px(6.))
                .disabled(self.pending.is_some())
                .on_click(cx.listener(|s, _, w, cx| s.toggle_panel(Panel::Approval, w, cx))),
            self.mode.help(),
            None,
        )
    }

    fn submit(&self, cx: &Context<Self>) -> Button {
        if self.pending.is_some() {
            return icon_button("stop-chat", IconName::Square, "Stop")
                .danger()
                .size(px(26.))
                .rounded_full()
                .on_click(cx.listener(|s, _, _, cx| {
                    s.stop();
                    cx.notify()
                }));
        }
        let value = self.request.read(cx).value();
        let auto = self.mode == Mode::Auto && !value.contains('@');
        let label = if self.mcp {
            "Import"
        } else if self.prepared.is_some() || auto {
            "Send"
        } else {
            "Check prompt"
        };
        let disabled = value.trim().is_empty();
        let button = if self.mcp || self.prepared.is_some() {
            Button::new("send-assistant")
                .small()
                .label(label)
                .h(px(27.))
                .primary()
        } else {
            hover_hint(
                icon_button("send-assistant", IconName::ArrowUp, label)
                    .size(px(26.))
                    .rounded_full()
                    .when_else(
                        !disabled,
                        |b| {
                            b.primary()
                                .bg(cx.theme().foreground)
                                .text_color(cx.theme().background)
                        },
                        |b| b.bg(cx.theme().muted),
                    ),
                if auto {
                    "Send · API charges may apply"
                } else {
                    "Check prompt"
                },
                None,
            )
        };
        button
            .disabled(disabled)
            .on_click(cx.listener(|s, _, w, cx| {
                s.picker.input_changed();
                if let Err(e) = s.send(w, cx) {
                    s.error = Some(e);
                    cx.notify()
                }
            }))
    }

    fn composer(&self, view: &Workbench, cx: &Context<Self>) -> Div {
        let busy = self.pending.is_some();
        let mcp = self.mcp;
        let theme = cx.theme();
        let provider = view.ai.provider;
        let owner = self.owner.clone();
        let mut controls = row().gap(px(2.));
        if !mcp {
            controls = controls.child(hover_hint(
                icon_button(
                    "add-context",
                    Icon::new(IconName::Plus).size(px(16.)),
                    "Add context and commands",
                )
                .rounded_full()
                .size(px(26.))
                .disabled(busy)
                .on_click(cx.listener(|s, _, w, cx| s.toggle_picker(w, cx))),
                "Add context and commands",
                Some((&AddChatContext, "DataStudioChat")),
            ));
        }
        #[cfg(unix)]
        if mcp {
            controls = controls.child(
                chip("receive-assistant", "Receive")
                    .icon(IconName::Cable)
                    .disabled(busy || !self.request.read(cx).value().is_empty())
                    .on_click(cx.listener(|s, _, w, cx| s.receive(w, cx))),
            )
        }
        let catalog = &view.ai.catalog;
        let keyed = !view.ai.keys[provider as usize].is_empty();
        let label = if mcp {
            "MCP setup"
        } else if !keyed {
            "Add API key"
        } else if catalog.loading() {
            "Loading…"
        } else {
            catalog.selected().map_or("Choose model", |m| m.id.as_str())
        };
        let settings = hover_hint(
            Button::new("provider-settings")
                .small()
                .ghost()
                .rounded_full()
                .px(px(5.))
                .h(px(26.))
                .disabled(busy)
                .accessibility_label(label.to_owned())
                .child(
                    div()
                        .min_w_0()
                        .max_w(px(if self.prepared.is_some() { 102. } else { 125. }))
                        .truncate()
                        .text_size(px(12.))
                        .child(label.to_owned()),
                )
                .child(Icon::new(IconName::ChevronDown).size(px(11.)))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if keyed && !mcp {
                        s.toggle_panel(Panel::Models, w, cx);
                    } else {
                        s.hide_picker(cx);
                        let _ = owner.update(cx, |v, cx| v.open_ai_settings(mcp, w, cx));
                    }
                })),
            if mcp {
                "MCP configuration".into()
            } else {
                format!("{} · {label}", provider.name())
            },
            None,
        );
        if !mcp {
            controls = controls.child(self.mode_button(cx));
        }
        controls = controls
            .child(div().flex_1())
            .child(settings)
            .child(self.submit(cx));
        let thinking = !mcp && catalog.selected().is_some_and(|m| m.levels.len() > 1);
        let footer = row()
            .px(px(5.))
            .h(px(20.))
            .text_color(theme.muted_foreground)
            .child(Icon::new(IconName::Database).size(px(12.)))
            .child(hint(self.profile.clone(), cx).min_w_0().truncate())
            .child(hint(format!("·  {}", self.engine.name()), cx).flex_shrink_0())
            .child(div().flex_1())
            .children(thinking.then(|| {
                chip("thinking", format!("Thinking · {}", catalog.effort.label()))
                    .h(px(20.))
                    .rounded_full()
                    .child(Icon::new(IconName::ChevronDown).size(px(11.)))
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, w, cx| s.toggle_panel(Panel::Thinking, w, cx)))
            }))
            .children((!thinking).then(|| {
                hint(
                    if mcp {
                        "Local only"
                    } else if self.mode == Mode::Auto {
                        "API charges may apply"
                    } else {
                        "Local / Test"
                    },
                    cx,
                )
                .flex_shrink_0()
            }));
        let picker = self.picker_view(view, cx);
        stack()
            .when(picker.is_some(), |d| {
                d.on_mouse_down_out(cx.listener(|s, _, _, cx| s.hide_picker(cx)))
            })
            .w_full()
            .max_w(px(690.))
            .flex_shrink_0()
            .gap(px(4.))
            .px(px(13.))
            .pb(px(6.))
            .children(
                self.error
                    .map(|e| div().text_color(theme.danger).py_1().child(e)),
            )
            .children(picker)
            .child(
                stack()
                    .gap(px(5.))
                    .p(px(7.))
                    .border_1()
                    .border_color(theme.border)
                    .rounded(px(18.))
                    .bg(theme.background.blend(theme.foreground.alpha(0.075)))
                    .child(
                        Textarea::new(&self.request)
                            .appearance(false)
                            .bordered(false)
                            .text_size(px(13.))
                            .line_height(px(19.))
                            .xsmall()
                            .px_0()
                            .py(px(3.))
                            .token(tokens::chip)
                            .on_token_click(cx.listener(
                                |s,
                                 e: &gpui_kit::component::input::InlineTokenClickEvent,
                                 w,
                                 cx| {
                                    s.remove_reference(e.range(), e.token().text(), w, cx)
                                },
                            ))
                            .disabled(busy)
                            .aria_label(if mcp {
                                "MCP plan JSON"
                            } else {
                                "AI chat request"
                            }),
                    )
                    .child(controls),
            )
            .child(footer)
    }
}

pub(super) fn mode_icon(mode: Mode) -> Icon {
    use crate::desktop::chrome::{ASK_ICON, AUTO_ICON};
    Icon::default().path(match mode {
        Mode::Ask => ASK_ICON,
        Mode::Auto => AUTO_ICON,
    })
}
impl Render for Chat {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div();
        };
        let view = owner.read(cx);
        let mut body = stack()
            .w_full()
            .max_w(px(690.))
            .p(px(14.))
            .gap(px(20.))
            .children(
                self.history
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| (t.source == "MCP") == self.mcp)
                    .map(|(i, turn)| self.turn(i, turn, cx)),
            );
        if let Some(code) = self.code.clone() {
            body = body
                .child("Waiting for a draft · 2 minutes")
                .child(hint("Use this one-time code with request_review.", cx))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(code.clone()),
                )
                .child(
                    Button::new("copy-code")
                        .small()
                        .label("Copy code")
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(code.clone()))
                        }),
                );
        } else if self.pending.is_some() {
            body = body.child(hint("Preparing a draft…", cx));
        }
        if let Some(prepared) = &self.prepared {
            body = body.child(
                stack()
                    .p_3()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_lg()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Send to {}?", view.ai.provider.name())),
                    )
                    .child(hint(
                        format!(
                            "{} · {} · {} · Includes app rules. API charges may apply.",
                            view.ai.catalog.status(),
                            view.ai.catalog.effort.label(),
                            self.engine.name()
                        ),
                        cx,
                    ))
                    .child(
                        div()
                            .bg(cx.theme().muted)
                            .rounded_md()
                            .p_2()
                            .child(prepared.clone()),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .text_size(px(UI_TEXT))
            .when(!self.mcp, |d| {
                d.key_context("DataStudioChat")
                    .on_action(cx.listener(|s, _: &AddChatContext, w, cx| s.toggle_picker(w, cx)))
            })
            .capture_action(
                cx.listener(|s, _: &MoveDown, w, cx| s.navigate(Navigation::Next, w, cx)),
            )
            .capture_action(
                cx.listener(|s, _: &MoveUp, w, cx| s.navigate(Navigation::Previous, w, cx)),
            )
            .capture_action(
                cx.listener(|s, _: &Enter, w, cx| s.navigate(Navigation::Accept, w, cx)),
            )
            .capture_action(
                cx.listener(|s, _: &Escape, w, cx| s.navigate(Navigation::Dismiss, w, cx)),
            )
            .child(self.tabs(view.chat_expanded, w.viewport_size().width >= px(740.), cx))
            .child(
                div()
                    .id("chat-turns")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(div().flex().justify_center().child(body)),
            )
            .child(
                div()
                    .flex()
                    .justify_center()
                    .flex_shrink_0()
                    .child(self.composer(view, cx)),
            )
    }
}
