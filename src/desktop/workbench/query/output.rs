use super::{QUERY_INDENT, QuerySource, Run, Target, Workbench, pane, toolbar};
use crate::desktop::{
    chrome::{EngineIcon, command, hover_hint, icon_button, menu_command, menu_icon},
    profile::Field,
    workbench::{
        Tab, panel,
        panes::{OutputDock, ResizePane, output_height, output_width},
    },
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon,
        button::{ButtonCustomVariant, ButtonVariants},
        input::{Rope, RopeExt},
        label::Label,
        menu::DropdownMenu,
    },
    prelude::FluentBuilder,
    *,
};

actions!(datastudio_output, [ToggleDatabaseOutput, ToggleOutputWrap]);

pub(super) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-j"
            } else {
                "ctrl-j"
            },
            ToggleDatabaseOutput,
            Some("DataStudioWorkbench"),
        ),
        KeyBinding::new("alt-z", ToggleOutputWrap, Some("DataStudioOutput")),
    ]);
}

fn line_ending(text: &Rope) -> &'static str {
    let end = text.line_start_offset(1);
    if end >= 2 && text.byte(end - 2) == b'\r' && text.byte(end - 1) == b'\n' {
        "CRLF"
    } else {
        "LF"
    }
}

impl Run {
    fn output_message(&self, live: bool) -> Option<SharedString> {
        match self {
            Self::Idle | Self::Results { .. } => None,
            Self::Running { .. } if live => Some("Reading database rows…".into()),
            Self::Running { .. } => Some("Reading sample records…".into()),
            Self::Canceled => Some("Query canceled.".into()),
            Self::Denied(error) => Some(error.message()),
        }
    }
}

impl Workbench {
    fn main_output_sources(&self) -> impl Iterator<Item = QuerySource> + '_ {
        self.profiles
            .iter()
            .enumerate()
            .flat_map(|(index, profile)| {
                profile.query_drafts().filter_map(move |(key, draft)| {
                    (profile.draft.engine == key.engine()
                        && !profile.detached_tabs.contains_key(&key.tab())
                        && !matches!(draft.run, Run::Idle))
                    .then_some(QuerySource {
                        profile: index,
                        key,
                    })
                })
            })
    }

    pub(in crate::desktop::workbench) fn main_output_source(&self) -> Option<QuerySource> {
        self.output_source
            .filter(|&current| self.main_output_sources().any(|source| source == current))
            .or_else(|| self.main_output_sources().next())
    }

    pub(in crate::desktop::workbench) fn toggle_database_output(
        &mut self,
        source: QuerySource,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.query_document_mut(source) else {
            return;
        };
        if !matches!(draft.run, Run::Idle) {
            draft.output_hidden = !draft.output_hidden;
            cx.notify();
        }
    }

    pub(in crate::desktop::workbench) fn database_output(
        &self,
        source: QuerySource,
        detached: bool,
        viewport: Size<Pixels>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let profile = &self.profiles[source.profile];
        let draft = profile.query_for(source.key)?;
        if draft.output_hidden || detached != profile.detached_tabs.contains_key(&source.key.tab())
        {
            return None;
        }
        let label = match &draft.run {
            Run::Idle => return None,
            Run::Running { .. } => "Running",
            Run::Canceled => "Canceled",
            Run::Denied(_) => "Failed",
            Run::Results { items, active } if items[*active].read(cx).is_empty() => "No rows",
            Run::Results { .. } => "Results",
        };
        let message = draft.run.output_message(profile.draft.live);
        let failed = matches!(draft.run, Run::Denied(_));
        let theme = cx.theme();
        let error = theme.danger;
        let dock = self.output_dock.for_width(viewport.width);
        let content = pane()
            .id("database-output")
            .key_context("DataStudioOutput")
            .role(Role::Group)
            .aria_label("Database Output")
            .track_focus(&draft.output_focus)
            .tab_stop(true)
            .flex_1()
            .on_action(cx.listener(move |workbench, _: &ToggleOutputWrap, _, cx| {
                workbench.toggle_output_wrap(source, cx);
            }))
            .child(
                toolbar(cx)
                    .border_b_1()
                    .flex_nowrap()
                    .h(px(34.))
                    .px_2()
                    .py_0()
                    .child(Icon::new(IconName::Terminal).size(px(15.)))
                    .child(
                        Label::new("Database Output")
                            .font_weight(FontWeight::SEMIBOLD)
                            .min_w_0()
                            .truncate(),
                    )
                    .child(Label::new(label).text_size(px(12.)).text_color(if failed {
                        error
                    } else {
                        theme.muted_foreground
                    }))
                    .child(div().flex_1())
                    .child(self.output_source_control(source, detached, cx))
                    .children(message.clone().filter(|_| failed).map(|message| {
                        icon_button("copy-query-error", IconName::Copy, "Copy query error")
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    message.to_string(),
                                ));
                            })
                    }))
                    .child(
                        hover_hint(
                            icon_button("focus-output-source", IconName::Crosshair, "Go to query"),
                            "Go to query",
                            None,
                        )
                        .size(px(24.))
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                if detached {
                                    view.focus_query_editor(source, window, cx);
                                } else {
                                    view.reveal_tab(source.profile, source.key.tab(), window, cx);
                                }
                            },
                        )),
                    )
                    .child(self.output_menu(source, detached, dock, cx))
                    .child(
                        hover_hint(
                            icon_button(
                                "hide-query-output",
                                IconName::Minus,
                                "Hide database output",
                            ),
                            "Hide database output",
                            None,
                        )
                        .on_click(cx.listener(
                            move |workbench, _, window, cx| {
                                if let Some(draft) = workbench.query_document_mut(source) {
                                    draft.output_hidden = true;
                                }
                                if detached {
                                    workbench.focus_query_editor(source, window, cx);
                                } else {
                                    workbench.focus_workspace(window, cx);
                                }
                                cx.notify();
                            },
                        )),
                    ),
            )
            .children(message.map(|message| self.output_message_view(source, message, failed, cx)))
            .when_some(
                match &draft.run {
                    Run::Results { items, active } => Some((items, *active)),
                    _ => None,
                },
                |content, (items, active)| {
                    content
                        .when(items.len() > 1, |content| {
                            content.child(self.statement_results(source, active, items.len(), cx))
                        })
                        .child(pane().flex_1().child(items[active].clone()))
                },
            );
        let panel = panel(theme.background, content, cx).flex_shrink_0();
        Some(match dock {
            OutputDock::Bottom => panel.h(output_height(profile.output_height, viewport.height)),
            OutputDock::Left | OutputDock::Right => panel
                .h_full()
                .w(output_width(profile.output_width, viewport.width)),
        })
    }

    fn statement_results(
        &self,
        source: QuerySource,
        active: usize,
        count: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let weak = cx.weak_entity();
        toolbar(cx).border_b_1().px_2().py_1().child(
            command(
                "statement-results",
                IconName::ChevronDown,
                format!("Statement {} of {count}", active + 1),
            )
            .h(px(26.))
            .dropdown_menu(move |menu, _, _| {
                (0..count).fold(menu.accessibility_label("Statement results"), |menu, i| {
                    let weak = weak.clone();
                    menu.item(
                        menu_command(IconName::Table, format!("Statement {}", i + 1))
                            .checked(i == active)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |view, cx| {
                                    if let Some(draft) = view.query_document_mut(source)
                                        && let Run::Results { items, active } = &mut draft.run
                                        && i < items.len()
                                    {
                                        *active = i;
                                        cx.notify();
                                    }
                                });
                            }),
                    )
                })
            }),
        )
    }

    fn toggle_output_wrap(&mut self, source: QuerySource, cx: &mut Context<Self>) {
        let Some(draft) = self.query_document_mut(source) else {
            return;
        };
        draft.output_wrap = !draft.output_wrap;
        draft.output_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn output_message_view(
        &self,
        source: QuerySource,
        message: SharedString,
        failed: bool,
        cx: &Context<Self>,
    ) -> Div {
        let draft = self.query_document(source).expect("Query output document");
        let scroll = draft.output_scroll.clone();
        let theme = cx.theme();
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                div()
                    .id("query-output-message")
                    .role(if failed { Role::Alert } else { Role::Status })
                    .aria_label(message.clone())
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .when(!draft.output_wrap, |view| {
                        view.flex().overflow_x_scroll().whitespace_nowrap()
                    })
                    .px_3()
                    .py_2()
                    .font_family(theme.mono_font_family.clone())
                    .child(
                        Label::new(message.clone())
                            .when(!draft.output_wrap, |label| label.flex_none())
                            .text_color(if failed {
                                theme.danger
                            } else {
                                theme.muted_foreground
                            }),
                    ),
            )
            .child(
                pane()
                    .id("output-actions")
                    .border_l_1()
                    .border_color(theme.border)
                    .flex_shrink_0()
                    .w(px(35.))
                    .min_h_0()
                    .overflow_y_scroll()
                    .items_center()
                    .py_1()
                    .child(
                        hover_hint(
                            icon_button("wrap-output", IconName::TextWrap, "Soft wrap"),
                            "Soft wrap",
                            Some((&ToggleOutputWrap, "DataStudioOutput")),
                        )
                        .toggled(draft.output_wrap)
                        .size(px(28.))
                        .on_click(
                            cx.listener(move |view, _, _, cx| view.toggle_output_wrap(source, cx)),
                        ),
                    )
                    .child(
                        hover_hint(
                            icon_button("end-of-output", IconName::ListEnd, "Scroll to end"),
                            "Scroll to end",
                            None,
                        )
                        .size(px(28.))
                        .on_click(move |_, window, _| {
                            let max = scroll.max_offset();
                            scroll.set_offset(point(-max.x, -max.y));
                            window.refresh();
                        }),
                    )
                    .children(print_output_button(message))
                    .child(
                        hover_hint(
                            icon_button("clear-output", IconName::Trash, "Clear output"),
                            "Clear output",
                            None,
                        )
                        .size(px(28.))
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.clear_query_output(source, window, cx);
                            },
                        )),
                    ),
            )
    }

    fn clear_query_output(
        &mut self,
        source: QuerySource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.query_document_mut(source) else {
            return;
        };
        draft.run = Run::Idle;
        draft.run_started = None;
        draft.run_elapsed = None;
        draft.output_scroll.set_offset(point(px(0.), px(0.)));
        if self.profiles[source.profile]
            .detached_tabs
            .contains_key(&source.key.tab())
        {
            self.focus_query_editor(source, window, cx);
        } else {
            self.focus_workspace(window, cx);
        }
        cx.notify();
    }

    fn output_source_control(
        &self,
        source: QuerySource,
        detached: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let profile = &self.profiles[source.profile];
        let draft = profile
            .query_for(source.key)
            .expect("Query output document");
        let name = draft.file_label(source.key.engine()).to_owned();
        let elapsed = draft.run_elapsed.map(|elapsed| {
            let ms = elapsed.as_millis();
            if ms >= 1000 {
                format!("{:.2} s", elapsed.as_secs_f64())
            } else {
                format!("{ms} ms")
            }
        });
        let label = div()
            .flex()
            .gap_2()
            .items_center()
            .min_w_0()
            .child(Label::new(name).min_w_0().truncate())
            .children(elapsed.map(|time| {
                Label::new(time)
                    .text_color(cx.theme().muted_foreground)
                    .flex_shrink_0()
            }));
        if detached {
            return label.max_w(px(190.)).into_any_element();
        }
        let weak = cx.weak_entity();
        icon_button(
            "output-source",
            IconName::ChevronDown,
            "Select output source",
        )
        .h(px(26.))
        .w_auto()
        .min_w_0()
        .max_w(px(240.))
        .px_1()
        .child(label)
        .dropdown_menu(move |menu, _, cx| {
            let Some(view) = weak.upgrade() else {
                return menu;
            };
            let view = view.read(cx);
            view.main_output_sources().fold(
                menu.accessibility_label("Output sources"),
                |menu, candidate| {
                    let connection = &view.profiles[candidate.profile];
                    let name = format!(
                        "{} · {}",
                        connection.draft.value(Field::Name),
                        connection.tab_title(candidate.key.tab())
                    );
                    let weak = weak.clone();
                    menu.item(
                        menu_command(IconName::Terminal, name)
                            .checked(candidate == source)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |view, cx| {
                                    view.output_source = Some(candidate);
                                    if let Some(draft) = view.query_document_mut(candidate) {
                                        draft.output_hidden = false;
                                    }
                                    cx.notify();
                                });
                            }),
                    )
                },
            )
        })
        .into_any_element()
    }

    fn output_menu(
        &self,
        source: QuerySource,
        detached: bool,
        dock: OutputDock,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let weak = cx.weak_entity();
        let in_footer = self.output_in_footer;
        let wrap = self
            .query_document(source)
            .is_some_and(|draft| draft.output_wrap);
        icon_button(
            "output-options",
            IconName::Ellipsis,
            "Database Output options",
        )
        .size(px(24.))
        .dropdown_menu(move |menu, window, cx| {
            let view = weak.clone();
            let move_view = weak.clone();
            let resize_view = weak.clone();
            let clear_view = weak.clone();
            let hide_view = weak.clone();
            let footer_view = weak.clone();
            let window_view = weak.clone();
            let can_dock_side =
                OutputDock::Left.for_width(window.viewport_size().width) == OutputDock::Left;
            menu.accessibility_label("Database Output options")
                .submenu_with_icon(
                    Some(menu_icon(IconName::PanelBottom)),
                    "View",
                    window,
                    cx,
                    move |menu, _, _| {
                        let wrap_view = view.clone();
                        let window_view = window_view.clone();
                        let menu = menu.item(
                            menu_command(IconName::TextWrap, "Soft wrap")
                                .checked(wrap)
                                .on_click(move |_, _, cx| {
                                    let _ = wrap_view
                                        .update(cx, |view, cx| view.toggle_output_wrap(source, cx));
                                }),
                        );
                        if detached {
                            menu
                        } else {
                            menu.item(
                                menu_command(
                                    IconName::PanelRight,
                                    "Open query and output in a new window",
                                )
                                .on_click(move |_, window, cx| {
                                    let _ = window_view.update(cx, |view, cx| {
                                        view.detach_tab(
                                            source.profile,
                                            source.key.tab(),
                                            window,
                                            cx,
                                        )
                                    });
                                }),
                            )
                        }
                    },
                )
                .submenu_with_icon(
                    Some(menu_icon(IconName::PanelRight)),
                    "Dock to",
                    window,
                    cx,
                    move |menu, _, _| {
                        [
                            (OutputDock::Bottom, IconName::PanelBottom, "Bottom"),
                            (OutputDock::Left, IconName::PanelLeft, "Left"),
                            (OutputDock::Right, IconName::PanelRight, "Right"),
                        ]
                        .into_iter()
                        .fold(menu, |menu, (side, icon, text)| {
                            let weak = move_view.clone();
                            menu.item(
                                menu_command(icon, text)
                                    .checked(side == dock)
                                    .disabled(!can_dock_side && side != OutputDock::Bottom)
                                    .on_click(move |_, _, cx| {
                                        let _ = weak.update(cx, |view, cx| {
                                            view.output_dock = side;
                                            cx.notify();
                                        });
                                    }),
                            )
                        })
                    },
                )
                .submenu_with_icon(
                    Some(menu_icon(IconName::ArrowLeftRight)),
                    "Resize",
                    window,
                    cx,
                    move |menu, _, _| {
                        let weak = resize_view.clone();
                        menu.item(menu_command(IconName::RotateCw, "Reset size").on_click(
                            move |_, _, cx| {
                                let _ = weak.update(cx, |view, cx| {
                                    view.reset_pane_size(
                                        ResizePane::Output {
                                            profile: source.profile,
                                            dock,
                                        },
                                        cx,
                                    )
                                });
                            },
                        ))
                    },
                )
                .separator()
                .item(
                    menu_command(IconName::PanelBottom, "Show Output in footer")
                        .checked(in_footer)
                        .on_click(move |_, _, cx| {
                            let _ = footer_view.update(cx, |view, cx| {
                                view.output_in_footer = !view.output_in_footer;
                                cx.notify();
                            });
                        }),
                )
                .item(menu_command(IconName::Trash, "Clear output").on_click(
                    move |_, window, cx| {
                        let _ = clear_view
                            .update(cx, |view, cx| view.clear_query_output(source, window, cx));
                    },
                ))
                .item(menu_command(IconName::Minus, "Hide output").on_click(
                    move |_, window, cx| {
                        let _ = hide_view.update(cx, |view, cx| {
                            view.toggle_database_output(source, cx);
                            if detached {
                                view.focus_query_editor(source, window, cx);
                            } else {
                                view.focus_workspace(window, cx);
                            }
                        });
                    },
                ))
        })
    }

    pub(in crate::desktop::workbench) fn query_output_footer(
        &self,
        source: QuerySource,
        detached: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let profile = &self.profiles[source.profile];
        let draft = profile.query_for(source.key)?;
        let has_editor = if detached {
            true
        } else {
            !profile.detached_tabs.contains_key(&source.key.tab())
                && (self.tab == source.key.tab()
                    || profile
                        .split
                        .is_some_and(|split| split.tab == source.key.tab()))
        };
        let target = Target::profile(source.profile, source.key.engine(), "Query file");
        let file_status = (detached || !profile.detached_tabs.contains_key(&source.key.tab()))
            .then(|| {
                draft
                    .save
                    .notice(target)
                    .or_else(|| draft.file.notice(target))
            })
            .flatten();
        let output = if detached {
            (!matches!(draft.run, Run::Idle)).then_some(source)
        } else {
            self.main_output_source()
        };
        if !has_editor && output.is_none() && file_status.is_none() {
            return None;
        }
        let indicator = |text: String| {
            Label::new(text)
                .text_size(px(12.))
                .text_color(cx.theme().muted_foreground)
                .flex_shrink_0()
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .children(file_status.map(|notice| {
                    notice
                        .inline("query-file-status", &draft.save_status_focus, cx)
                        .w_auto()
                        .max_w(px(320.))
                        .max_h(px(20.))
                        .overflow_hidden()
                }))
                .children(has_editor.then(|| {
                    let editor = draft.editor.read(cx);
                    let cursor = editor.cursor_position();
                    let selection = editor.selected_text().len_chars();
                    let ending = line_ending(editor.text());
                    let mut location = format!("{}:{}", cursor.line + 1, cursor.character + 1);
                    if selection > 0 {
                        location.push_str(&format!("  ({selection} selected)"));
                    }
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .min_w_0()
                        .overflow_hidden()
                        .child(indicator(location))
                        .child(indicator(ending.into()))
                        .child(indicator("UTF-8".into()))
                        .child(indicator(format!("{QUERY_INDENT} spaces")))
                }))
                .children(
                    (detached || self.output_in_footer)
                        .then_some(output)
                        .flatten()
                        .map(|source| {
                            let visible = self
                                .query_document(source)
                                .is_some_and(|draft| !draft.output_hidden);
                            hover_hint(
                                command("toggle-query-output", IconName::PanelBottom, "Output"),
                                "Toggle Database Output",
                                Some((&ToggleDatabaseOutput, "DataStudioWorkbench")),
                            )
                            .h(px(22.))
                            .toggled(visible)
                            .aria_expanded(visible)
                            .on_click(cx.listener(
                                move |workbench, _, _, cx| {
                                    workbench.toggle_database_output(source, cx);
                                },
                            ))
                        }),
                ),
        )
    }

    pub(in crate::desktop::workbench) fn workspace_breadcrumb(
        &self,
        index: Option<usize>,
        tab: Tab,
        cx: &App,
    ) -> Div {
        let muted = cx.theme().muted_foreground;
        let row = div().flex().items_center().gap_2().min_w_0().flex_1();
        let Some(index) = index else {
            return row.child(Label::new("No connection").text_color(muted));
        };
        let profile = &self.profiles[index];
        row.child(EngineIcon(profile.draft.engine))
            .child(
                Label::new(profile.draft.value(Field::Name).to_owned())
                    .min_w_0()
                    .max_w(px(220.))
                    .truncate()
                    .text_color(muted),
            )
            .children((tab != Tab::Overview).then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .size(px(12.))
                            .text_color(muted),
                    )
                    .child(
                        Label::new(profile.tab_title(tab))
                            .min_w_0()
                            .truncate()
                            .text_color(muted),
                    )
            }))
    }

    pub(super) fn query_error_banner(
        &self,
        source: QuerySource,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let draft = self.query_document(source)?;
        if draft.error_dismissed || !matches!(draft.run, Run::Denied(_)) {
            return None;
        }
        let Run::Denied(error) = &draft.run else {
            return None;
        };
        let message = error.message();
        let theme = cx.theme();
        let red = theme.button_danger;
        let white = theme.button_danger_foreground;
        let button = ButtonCustomVariant::new(cx)
            .foreground(white)
            .hover(theme.button_danger_hover)
            .active(theme.button_danger_active);
        Some(
            div()
                .id("query-error-banner")
                .role(Role::Status)
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .px_2()
                .h(px(32.))
                .border_t_1()
                .border_color(theme.danger)
                .bg(red)
                .child(Icon::new(IconName::CircleX).size(px(15.)).text_color(white))
                .child(
                    Label::new("Query failed")
                        .text_color(white)
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex_shrink_0(),
                )
                .child(
                    Label::new(message)
                        .text_color(white)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(
                    command(
                        "show-query-error-output",
                        IconName::Terminal,
                        "Show details",
                    )
                    .custom(button)
                    .flex_shrink_0()
                    .h(px(24.))
                    .on_click(cx.listener(move |workbench, _, window, cx| {
                        workbench.output_source = Some(source);
                        let Some(draft) = workbench.query_document_mut(source) else {
                            return;
                        };
                        draft.output_hidden = false;
                        let focus = draft.output_focus.clone();
                        window.on_next_frame(move |window, cx| focus.focus(window, cx));
                        cx.notify();
                    })),
                )
                .child(
                    icon_button(
                        "dismiss-query-error-banner",
                        IconName::Close,
                        "Dismiss query error banner",
                    )
                    .on_click(cx.listener(move |workbench, _, window, cx| {
                        if let Some(draft) = workbench.query_document_mut(source) {
                            draft.error_dismissed = true;
                        }
                        workbench.focus_query_editor(source, window, cx);
                        cx.notify();
                    }))
                    .custom(button)
                    .flex_shrink_0(),
                ),
        )
    }

    fn focus_query_editor(&self, source: QuerySource, window: &mut Window, cx: &App) {
        let Some(draft) = self.query_document(source) else {
            return;
        };
        let focus = draft.editor.read(cx).focus_handle(cx);
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
    }
}

fn print_output_button(message: SharedString) -> Option<gpui_kit::component::button::Button> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = message;
        None
    }
    #[cfg(target_os = "macos")]
    Some(
        hover_hint(
            icon_button("print-output", IconName::Printer, "Print output…"),
            "Print output…",
            None,
        )
        .size(px(28.))
        .on_click(move |_, _, cx| {
            let message = message.clone();
            cx.defer(move |_| {
                use objc2::{MainThreadMarker, MainThreadOnly};
                use objc2_app_kit::{NSPrintInfo, NSPrintOperation, NSTextView};
                use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

                if let Some(mtm) = MainThreadMarker::new() {
                    let settings = NSPrintInfo::sharedPrintInfo();
                    let paper = settings.paperSize();
                    let size = NSSize::new(
                        (paper.width - settings.leftMargin() - settings.rightMargin()).floor(),
                        (paper.height - settings.topMargin() - settings.bottomMargin()).floor(),
                    );
                    let bounds = NSRect::new(NSPoint::new(0., 0.), size);
                    let page = NSTextView::initWithFrame(NSTextView::alloc(mtm), bounds);
                    page.setString(&NSString::from_str(message.as_str()));
                    NSPrintOperation::printOperationWithView_printInfo(&page, &settings)
                        .runOperation();
                }
            })
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::{super::RunError, Rope, Run, line_ending};
    use crate::desktop::demo::query::Denial;

    #[test]
    fn output_shows_the_policy_message_without_query_text() {
        let denial = Denial::OutsideScope;
        let expected = denial.message();
        let error = RunError::Policy {
            statement: None,
            denial,
        };
        assert_eq!(
            Run::Denied(error).output_message(false),
            Some(expected.into())
        );
        assert_eq!(
            Run::Canceled.output_message(false),
            Some("Query canceled.".into())
        );
        assert_eq!(Run::Idle.output_message(false), None);
    }

    #[test]
    fn footer_reports_the_first_line_ending_with_unicode_text() {
        assert_eq!(line_ending(&Rope::from("π\r\nSELECT 1;")), "CRLF");
        assert_eq!(line_ending(&Rope::from("π\nSELECT 1;")), "LF");
        assert_eq!(line_ending(&Rope::from("π")), "LF");
    }
}
