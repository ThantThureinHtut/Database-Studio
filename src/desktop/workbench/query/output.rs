use super::{QUERY_INDENT, QuerySource, Run, Target, Workbench, pane, toolbar};
use crate::desktop::{
    chrome::{QUERY_STOP_ICON, command, hover_hint, icon_button, menu_command, menu_icon},
    profile::Field,
    theme::OutputColors,
    workbench::{
        Tab, panel,
        panes::{OutputDock, ResizePane},
    },
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        input::{Rope, RopeExt},
        label::Label,
        menu::DropdownMenu,
    },
    prelude::FluentBuilder,
    *,
};

use std::time::{Duration, UNIX_EPOCH};

/// Kept only with the current results. Live reads never supply query text.
pub(super) struct OutputLog {
    statements: Vec<SharedString>,
    completed: Duration,
    visible: bool,
}

impl OutputLog {
    pub(super) fn new(statements: &[String]) -> Self {
        Self {
            statements: statements
                .iter()
                .map(|sql| SharedString::from(sql.trim().to_owned()))
                .collect(),
            completed: UNIX_EPOCH.elapsed().unwrap_or_default(),
            visible: false,
        }
    }

    fn summary(&self, rows: usize, limited: bool, elapsed: Option<Duration>) -> SharedString {
        let time = output_time(self.completed);
        let unit = if rows == 1 { "row" } else { "rows" };
        let limit = if limited {
            " (result limit reached)"
        } else {
            ""
        };
        let duration = elapsed
            .map(|d| format!(" in {} ms", d.as_millis()))
            .unwrap_or_default();
        format!("{time} {rows} {unit} retrieved{duration}{limit}").into()
    }
}

fn output_time(value: Duration) -> String {
    let seconds = value.as_secs() % 86400;
    format!(
        "[{:02}:{:02}:{:02}.{:03} UTC]",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        value.subsec_millis()
    )
}

fn elapsed_label(elapsed: Duration) -> String {
    let ms = elapsed.subsec_millis();
    match (elapsed.as_secs(), ms) {
        (0, _) => format!("{ms} ms"),
        (s, 0) => format!("{s} s"),
        (s, _) => format!("{s} s {ms} ms"),
    }
}

fn output_header(colors: OutputColors, compact: bool, cx: &App) -> Div {
    toolbar(cx)
        .bg(colors.surface)
        .border_b_1()
        .border_color(colors.divider)
        .flex_nowrap()
        .h(px(40.))
        .gap(px(4.))
        .px(px(10.))
        .py_0()
        .when(!compact, |bar| {
            bar.child(
                Label::new("Database Output")
                    .text_size(px(13.))
                    .text_color(colors.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_shrink_0()
                    .mr(px(12.)),
            )
        })
}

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

fn hide_output_button() -> gpui_kit::component::button::Button {
    hover_hint(
        icon_button("hide-query-output", IconName::Minus, "Hide database output"),
        "Hide database output",
        None,
    )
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

// A detached run owns its own output. It must not change the main window's selection.
fn main_selection_after_run(
    current: Option<QuerySource>,
    source: QuerySource,
    detached: bool,
) -> Option<QuerySource> {
    if detached { current } else { Some(source) }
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
                        && draft.has_output())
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

    pub(in crate::desktop::workbench) fn main_output_is_open(&self) -> bool {
        self.main_output_source()
            .and_then(|source| self.query_document(source))
            .map_or(self.empty_output_open, |draft| draft.output_is_visible())
    }

    fn detached_output(&self, source: QuerySource) -> bool {
        self.profiles[source.profile]
            .detached_tabs
            .contains_key(&source.key.tab())
    }

    pub(super) fn select_output_for_run(&mut self, source: QuerySource) {
        self.output_source =
            main_selection_after_run(self.output_source, source, self.detached_output(source));
    }

    pub(super) fn output_hidden_on_run(&self, source: QuerySource) -> bool {
        if self.preferences.open_output_on_run {
            return false;
        }
        if self.detached_output(source) {
            !self
                .query_document(source)
                .is_some_and(|draft| draft.output_is_visible())
        } else {
            !self.main_output_is_open()
        }
    }

    pub(in crate::desktop::workbench) fn toggle_main_output(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(source) = self.main_output_source() {
            let restore_focus = self.query_document(source).is_some_and(|draft| {
                draft.output_is_visible() && draft.output_focus.contains_focused(window, cx)
            });
            self.toggle_database_output(source, cx);
            if restore_focus {
                self.focus_workspace(window, cx);
            }
        } else {
            self.empty_output_open = !self.empty_output_open;
            cx.notify();
        }
    }

    pub(in crate::desktop::workbench) fn toggle_database_output(
        &mut self,
        source: QuerySource,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.query_document(source) {
            self.set_database_output_visible(source, draft.output_hidden, cx);
        }
    }

    fn set_database_output_visible(
        &mut self,
        source: QuerySource,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        let main = self.main_output_source() == Some(source);
        if let Some(draft) = self.query_document_mut(source)
            && !matches!(draft.run, Run::Idle)
        {
            draft.output_hidden = !visible;
            if main {
                self.empty_output_open = visible;
            }
            cx.notify();
        }
    }

    pub(in crate::desktop::workbench) fn main_database_output(
        &self,
        viewport: Size<Pixels>,
        cx: &Context<Self>,
    ) -> Option<(Option<usize>, Div)> {
        if let Some(source) = self.main_output_source() {
            return self
                .database_output(source, false, viewport, cx)
                .map(|panel| (Some(source.profile), panel));
        }
        self.empty_output_open.then(|| {
            let dock = self.preferences.output_dock.for_width(viewport.width);
            let colors = self.preferences.appearance.output_colors(cx.theme());
            let content = pane()
                .id("empty-database-output")
                .role(Role::Group)
                .aria_label("Database Output")
                .flex_1()
                .child(
                    output_header(colors, false, cx)
                        .child(div().flex_1())
                        .child(hide_output_button().on_click(cx.listener(
                            |workbench, _, window, cx| {
                                workbench.toggle_main_output(window, cx);
                                workbench.focus_workspace(window, cx);
                            },
                        ))),
                )
                .child(
                    pane()
                        .flex_1()
                        .justify_center()
                        .items_center()
                        .px_3()
                        .gap_1()
                        .child(Label::new("No query output yet"))
                        .child(
                            Label::new("Run a query to see its results here.")
                                .text_size(px(12.))
                                .text_color(cx.theme().muted_foreground),
                        ),
                );
            let pane = panel(colors.surface, content, cx)
                .border_color(colors.divider)
                .flex_shrink_0();
            (
                self.active,
                self.output_size(self.active).fit(pane, dock, viewport),
            )
        })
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
        let theme = cx.theme();
        let colors = self.preferences.appearance.output_colors(theme);
        let dock = self.preferences.output_dock.for_width(viewport.width);
        let compact = dock != OutputDock::Bottom || viewport.width < px(620.);
        let failed = matches!(draft.run, Run::Denied(_));
        let status = match &draft.run {
            Run::Idle => return None,
            Run::Running { .. } => Some("Running"),
            Run::Canceled => Some("Canceled"),
            Run::Denied(_) => Some("Failed"),
            Run::Results { items, active, .. } if items[*active].read(cx).is_empty() => {
                Some("No rows")
            }
            Run::Results { .. } => None,
        };
        let mut message = draft.run.output_message(profile.draft.live);
        let mut sql = None;
        let results = if let Run::Results { items, active, log } = &draft.run {
            if log.visible {
                let (rows, limited) = items[*active].read(cx).retrieved_rows();
                message = Some(log.summary(rows, limited, draft.run_elapsed));
                sql = log.statements.get(*active).cloned().map(|text| {
                    let start = log
                        .completed
                        .saturating_sub(draft.run_elapsed.unwrap_or_default());
                    (output_time(start), text)
                });
            }
            Some((items, *active, log.visible))
        } else {
            None
        };
        let console = results.is_none_or(|(_, _, shown)| shown);
        let tab = |show_log: bool, icon, title: &'static str| {
            let selected = console == show_log;
            let button = Button::new(title)
                .h(px(28.))
                .px(px(7.))
                .flex_shrink_0()
                .accessibility_label(title)
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(if selected {
                            colors.tab
                        } else {
                            theme.transparent
                        })
                        .foreground(if selected {
                            colors.text
                        } else {
                            colors.secondary
                        })
                        .hover(theme.button_hover)
                        .active(theme.button_active),
                )
                .border_1()
                .border_color(if selected {
                    colors.outline
                } else {
                    theme.transparent
                })
                .rounded(px(5.))
                .icon(icon)
                .when(!compact, |button| button.label(title))
                .toggled(selected)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if let Some(draft) = view.query_document_mut(source)
                        && let Run::Results { log, .. } = &mut draft.run
                        && log.visible != show_log
                    {
                        log.visible = show_log;
                        draft.output_focus.focus(window, cx);
                        cx.notify();
                    }
                }));
            hover_hint(button, title, None)
        };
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
                output_header(colors, compact, cx)
                    .child(tab(true, IconName::Terminal, "Output"))
                    .children(results.map(|_| tab(false, IconName::Table, "Results")))
                    .children(status.map(|text| {
                        Label::new(text).flex_shrink_0().text_color(if failed {
                            theme.danger
                        } else {
                            colors.secondary
                        })
                    }))
                    .child(div().flex_1())
                    .child(self.output_source_control(source, detached, compact, cx))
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
                    .child(hide_output_button().on_click(cx.listener(
                        move |workbench, _, window, cx| {
                            workbench.set_database_output_visible(source, false, cx);
                            if detached {
                                workbench.focus_query_editor(source, window, cx);
                            } else {
                                workbench.focus_workspace(window, cx);
                            }
                        },
                    ))),
            )
            .when_some(results, |content, (items, active, _)| {
                content.when(items.len() > 1, |content| {
                    content.child(self.statement_results(source, active, items.len(), cx))
                })
            })
            .children(
                message.map(|message| self.output_message_view(source, message, sql, failed, cx)),
            )
            .children(
                results
                    .filter(|_| !console)
                    .map(|(items, active, _)| pane().flex_1().child(items[active].clone())),
            );
        let panel = panel(colors.surface, content, cx)
            .border_color(colors.divider)
            .flex_shrink_0();
        Some(
            self.output_size(Some(source.profile))
                .fit(panel, dock, viewport),
        )
    }

    fn statement_results(
        &self,
        source: QuerySource,
        active: usize,
        count: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let weak = cx.weak_entity();
        let colors = self.preferences.appearance.output_colors(cx.theme());
        toolbar(cx)
            .bg(colors.surface)
            .border_color(colors.divider)
            .border_b_1()
            .px_2()
            .py_1()
            .child(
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
                                            && let Run::Results { items, active, .. } =
                                                &mut draft.run
                                            && i < items.len()
                                        {
                                            *active = i;
                                            draft.output_scroll.set_offset(point(px(0.), px(0.)));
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
        sql: Option<(String, SharedString)>,
        failed: bool,
        cx: &Context<Self>,
    ) -> Div {
        let draft = self.query_document(source).expect("Query output document");
        let scroll = draft.output_scroll.clone();
        let colors = self.preferences.appearance.output_colors(cx.theme());
        let transcript = match &sql {
            Some((time, statement)) => SharedString::from(format!("{time} {statement}\n{message}")),
            None => message.clone(),
        };
        let theme = cx.theme();
        let running = draft.running();
        let separator = || div().w(px(1.)).h(px(18.)).bg(colors.divider);
        let copy = transcript.clone();
        let tools = toolbar(cx)
            .flex_nowrap()
            .bg(colors.surface)
            .border_b_1()
            .border_color(colors.divider)
            .h(px(34.))
            .px_2()
            .py_0()
            .gap(px(5.))
            .child(
                Label::new(source.key.engine().name())
                    .text_size(px(12.))
                    .text_color(colors.secondary),
            )
            .child(separator())
            .child(
                hover_hint(
                    icon_button(
                        "stop-output-query",
                        Icon::default().path(QUERY_STOP_ICON),
                        "Stop query",
                    ),
                    "Stop query",
                    None,
                )
                .disabled(!running)
                .size(px(26.))
                .on_click(cx.listener(move |view, _, _, cx| {
                    if let Some(draft) = view.query_document_mut(source)
                        && draft.running()
                    {
                        draft.cancel();
                        cx.notify();
                    }
                })),
            )
            .child(separator())
            .child(
                hover_hint(
                    icon_button("copy-output", IconName::Copy, "Copy output"),
                    "Copy output",
                    None,
                )
                .size(px(26.))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                }),
            );
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                div()
                    .id("query-output-message")
                    .role(if failed { Role::Alert } else { Role::Status })
                    .aria_label(transcript.clone())
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .when(!draft.output_wrap, |view| {
                        view.flex()
                            .flex_col()
                            .overflow_x_scroll()
                            .whitespace_nowrap()
                    })
                    .px(px(6.))
                    .py(px(4.))
                    .font_family(theme.mono_font_family.clone())
                    .text_size(px(13.))
                    .line_height(px(22.))
                    .text_color(colors.console)
                    .children(sql.map(|(time, statement)| {
                        let preview = self.preferences.sql_preview(statement, cx);
                        div()
                            .flex()
                            .items_start()
                            .gap_x(px(8.))
                            .flex_none()
                            .when(draft.output_wrap, |row| row.flex_wrap())
                            .child(div().flex_none().child(time))
                            .child(
                                preview.render(
                                    div()
                                        .min_w_0()
                                        .when(!draft.output_wrap, |sql| sql.flex_none()),
                                    cx,
                                ),
                            )
                    }))
                    .child(
                        Label::new(message.clone())
                            .when(!draft.output_wrap, |label| label.flex_none())
                            .text_color(if failed { theme.danger } else { colors.console }),
                    ),
            )
            .child(
                pane()
                    .id("output-actions")
                    .border_l_1()
                    .border_color(colors.divider)
                    .flex_shrink_0()
                    .w(px(39.))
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
                    .children(print_output_button(transcript))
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
            );
        pane().flex_1().child(tools).child(body)
    }

    fn clear_query_output(
        &mut self,
        source: QuerySource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let main = self.main_output_source() == Some(source);
        let Some(draft) = self.query_document_mut(source) else {
            return;
        };
        let was_open = draft.output_is_visible();
        draft.run = Run::Idle;
        draft.run_started = None;
        draft.run_elapsed = None;
        draft.output_scroll.set_offset(point(px(0.), px(0.)));
        if main {
            self.empty_output_open = was_open;
        }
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
        compact: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let profile = &self.profiles[source.profile];
        let draft = profile
            .query_for(source.key)
            .expect("Query output document");
        let colors = self.preferences.appearance.output_colors(cx.theme());
        let file = draft.file_label(source.key.engine());
        let name = if compact {
            file.to_owned()
        } else {
            format!("{file} [{}]", profile.draft.value(Field::Name))
        };
        let label = div()
            .flex()
            .gap(px(6.))
            .items_center()
            .min_w_0()
            .text_size(px(13.))
            .text_color(colors.text)
            .when(!compact, |row| {
                row.child(Icon::new(IconName::FileCode).size(px(14.)).flex_none())
            })
            .child(Label::new(name).min_w_0().truncate())
            .children(draft.run_elapsed.filter(|_| !compact).map(|time| {
                Label::new(elapsed_label(time))
                    .text_color(colors.secondary)
                    .flex_shrink_0()
            }));
        if detached {
            return label.max_w(px(320.)).into_any_element();
        }
        let weak = cx.weak_entity();
        Button::new("output-source")
            .ghost()
            .accessibility_label("Select output source")
            .h(px(26.))
            .w_auto()
            .min_w_0()
            .max_w(px(360.))
            .px_1()
            .child(label)
            .dropdown_caret(true)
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
        let in_footer = self.preferences.output_in_footer;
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
            let width = if detached {
                window.viewport_size().width
            } else {
                weak.upgrade()
                    .map_or(px(0.), |v| v.read(cx).available_width(window))
            };
            let can_dock_side = OutputDock::Left.for_width(width) == OutputDock::Left;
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
                                    .on_click(move |_, window, cx| {
                                        let _ = weak.update(cx, |view, cx| {
                                            view.preferences.output_dock = side;
                                            view.persist_session(window, cx);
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
                                            profile: Some(source.profile),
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
                        .on_click(move |_, window, cx| {
                            let _ = footer_view.update(cx, |view, cx| {
                                view.preferences.output_in_footer =
                                    !view.preferences.output_in_footer;
                                view.persist_session(window, cx);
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
        active_tab: Tab,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let profile = &self.profiles[source.profile];
        let draft = profile.query_for(source.key)?;
        let has_editor = detached
            || (self.active == Some(source.profile)
                && active_tab == source.key.tab()
                && !profile.detached_tabs.contains_key(&active_tab));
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
                .text_size(px(13.))
                .text_color(cx.theme().muted_foreground)
                .flex_shrink_0()
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(14.))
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
                        .gap(px(16.))
                        .min_w_0()
                        .overflow_hidden()
                        .child(indicator(location))
                        .child(indicator(ending.into()))
                        .child(indicator("UTF-8".into()))
                        .child(indicator(format!("{QUERY_INDENT} spaces")))
                }))
                .children(
                    (detached || self.preferences.output_in_footer)
                        .then_some(output)
                        .flatten()
                        .map(|source| {
                            let visible = self
                                .query_document(source)
                                .is_some_and(|draft| !draft.output_hidden);
                            hover_hint(
                                icon_button("toggle-query-output", IconName::PanelBottom, "Output"),
                                "Toggle Database Output",
                                Some((&ToggleDatabaseOutput, "DataStudioWorkbench")),
                            )
                            .size(px(24.))
                            .custom(
                                ButtonCustomVariant::new(cx)
                                    .foreground(cx.theme().muted_foreground)
                                    .hover(cx.theme().button_hover)
                                    .active(cx.theme().button_active),
                            )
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
                        workbench.select_output_for_run(source);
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
    use super::{
        super::RunError, Duration, OutputLog, Rope, Run, elapsed_label, line_ending, output_time,
    };
    use crate::desktop::demo::query::Denial;

    #[test]
    fn detached_runs_preserve_the_main_output_even_when_it_is_empty() {
        use super::{
            super::{Engine, QueryKey},
            QuerySource, main_selection_after_run,
        };
        let source = QuerySource {
            profile: 0,
            key: QueryKey::Console(Engine::Sqlite),
        };
        let other = QuerySource {
            profile: 1,
            ..source
        };
        assert_eq!(main_selection_after_run(None, source, true), None);
        assert_eq!(
            main_selection_after_run(Some(other), source, true),
            Some(other)
        );
        assert_eq!(
            main_selection_after_run(Some(other), source, false),
            Some(source)
        );
    }

    #[test]
    fn output_reports_actual_counts_and_elapsed_time_without_requiring_sql() {
        let mut log = OutputLog::new(&[]);
        assert!(log.statements.is_empty());
        log.completed = Duration::from_millis(86_400_003);
        assert_eq!(output_time(log.completed), "[00:00:00.003 UTC]");
        assert_eq!(
            log.summary(1, false, None).as_ref(),
            "[00:00:00.003 UTC] 1 row retrieved"
        );
        let duration = Duration::from_millis(1730);
        assert_eq!(
            log.summary(12, true, Some(duration)).as_ref(),
            "[00:00:00.003 UTC] 12 rows retrieved in 1730 ms (result limit reached)"
        );
        assert_eq!(elapsed_label(duration), "1 s 730 ms");
        assert_eq!(elapsed_label(Duration::from_millis(85)), "85 ms");
        assert_eq!(elapsed_label(Duration::from_secs(3)), "3 s");
    }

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
