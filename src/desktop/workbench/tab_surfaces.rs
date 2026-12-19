use super::panes::{
    DEFAULT_SPLIT, Divider, EXPLORER_GAP, INSET, ResizePane, explorer_width, split_fraction,
    with_output,
};
use super::{CloseDataTab, Tab, Workbench, pane, tab_menu, toolbar};
use crate::desktop::chrome::command;
use crate::desktop::toast::{ToastMessage, ToastWindowExt};
use gpui_kit::{
    assets::IconName,
    component::{ActiveTheme, TitleBar, button::ButtonVariants, label::Label},
    prelude::FluentBuilder,
    *,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SplitAxis {
    Right,
    Down,
}

impl SplitAxis {
    pub(super) fn layout_axis(self) -> Axis {
        match self {
            Self::Right => Axis::Horizontal,
            Self::Down => Axis::Vertical,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct TabSplit {
    pub tab: Tab,
    pub axis: SplitAxis,
    pub moved: bool,
    pub(super) fraction: f32,
    edit_in_split: bool,
}

struct DetachedTab {
    workbench: Entity<Workbench>,
    index: usize,
    tab: Tab,
    host_window: AnyWindowHandle,
    _changed: Subscription,
    _activation: Subscription,
}

impl Render for DetachedTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let index = self.index;
        let tab = self.tab;
        let host = self.host_window;
        let viewport = window.viewport_size();
        let (title, file_status, body, footer) = self.workbench.update(cx, |view, cx| {
            view.ensure_tab_data(index, tab, cx);
            let source = view.query_source(index, tab);
            let output = source
                .and_then(|source| view.database_output(source, true, viewport, cx))
                .map(|panel| (Some(index), panel));
            let profile = &view.profiles[index];
            (
                profile.tab_title(tab),
                source
                    .map(|source| profile.query_file_status(source.key, cx))
                    .unwrap_or_default(),
                with_output(
                    view.tab_body(index, tab, false, cx),
                    output,
                    view.preferences.output_dock.for_width(viewport.width),
                    cx,
                ),
                view.workspace_footer(Some(index), tab, Some(host), cx),
            )
        });
        pane()
            .id("detached-tab-window")
            .key_context("DataStudioWorkbench")
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|view, _: &super::OpenPlugins, w, cx| {
                super::workspace_controls::settings::open_plugins(view.workbench.clone(), w, cx);
            }))
            .on_action(
                cx.listener(|view, _: &super::OpenWorkspaceSettings, window, cx| {
                    view.workbench.update(cx, |workbench, cx| {
                        workbench.open_workspace_settings(window, cx)
                    });
                }),
            )
            .on_action(cx.listener(|view, _: &super::QuickOpen, _, cx| {
                view.in_host(cx, Workbench::show_quick_open);
            }))
            .on_action(cx.listener(|view, _: &super::OpenDocumentation, _, cx| {
                view.in_host(cx, |host, window, cx| {
                    host.open_documentation(None, window, cx)
                });
            }))
            .on_action(
                cx.listener(move |view, _: &super::query::OpenQueryFile, _, cx| {
                    view.in_host(cx, move |host, window, cx| {
                        host.open_query_file(index, window, cx)
                    });
                }),
            )
            .on_action(cx.listener(move |view, _: &super::OpenAssistant, _, cx| {
                view.in_host(cx, move |host, window, cx| {
                    if host.active != Some(index) {
                        window.show_toast(
                            ToastMessage::info("Select this connection in the main window first."),
                            cx,
                        );
                    } else if host.chat.is_none() {
                        host.open_assistant(window, cx);
                    }
                });
            }))
            .on_action(cx.listener(move |view, _: &CloseDataTab, window, cx| {
                view.finish(false, window, cx);
            }))
            .on_action(
                cx.listener(move |view, _: &super::query::SaveQuery, window, cx| {
                    view.workbench.update(cx, |workbench, cx| {
                        if let Some(source) = workbench.query_source(index, tab) {
                            workbench.save_query(source, window, cx);
                        }
                    });
                }),
            )
            .on_action(
                cx.listener(move |view, _: &super::query::ReloadQueryFile, window, cx| {
                    view.workbench.update(cx, |workbench, cx| {
                        if let Some(source) = workbench.query_source(index, tab) {
                            workbench.reload_query_file(source, window, cx);
                        }
                    });
                }),
            )
            .on_action(cx.listener(
                move |view, _: &super::query::ToggleDatabaseOutput, window, cx| {
                    view.workbench.update(cx, |workbench, cx| {
                        if let Some(source) = workbench.query_source(index, tab)
                            && workbench
                                .query_document(source)
                                .is_some_and(|draft| draft.has_output())
                        {
                            workbench.toggle_database_output(source, cx);
                        } else {
                            window.show_toast(
                                ToastMessage::info("Run a query in this window to see output."),
                                cx,
                            );
                        }
                    });
                },
            ))
            .on_action(
                cx.listener(move |view, _: &tab_menu::ShowTabPath, window, cx| {
                    view.workbench.update(cx, |workbench, cx| {
                        workbench.show_tab_path(index, tab, window, cx)
                    });
                }),
            )
            .on_action(
                cx.listener(move |view, _: &tab_menu::ToggleTabBookmark, _, cx| {
                    view.workbench.update(cx, |workbench, cx| {
                        workbench.toggle_bookmark(index, tab, cx)
                    });
                }),
            )
            .font_family(cx.theme().font_family.clone())
            .child(
                TitleBar::new().child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(file_status.style_filename(Label::new(title), cx))
                        .children(file_status.problem_badge(cx)),
                ),
            )
            .child(toolbar(cx).border_b_1().child(
                command("dock-detached-tab", IconName::PanelLeft, "Dock Tab").on_click(
                    cx.listener(move |view, _, window, cx| view.finish(true, window, cx)),
                ),
            ))
            .child(body)
            .child(footer)
    }
}

impl DetachedTab {
    /// Defer until GPUI releases this window before updating the main window.
    fn in_host(
        &self,
        cx: &mut Context<Self>,
        action: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        let host = self.host_window;
        let workbench = self.workbench.clone();
        cx.defer(move |cx| {
            let _ = host.update(cx, |_, window, cx| {
                window.activate_window();
                workbench.update(cx, |view, cx| action(view, window, cx));
            });
        });
    }

    fn finish(&mut self, dock: bool, window: &mut Window, cx: &mut Context<Self>) {
        let host_window = self.host_window;
        let workbench = self.workbench.clone();
        let index = self.index;
        let tab = self.tab;
        if !dock {
            cx.defer_in(window, move |_, window, cx| {
                workbench.update(cx, |view, cx| view.close_data_tab(index, tab, window, cx));
            });
            return;
        }
        cx.defer(move |cx| {
            let _ = host_window.update(cx, |_, window, cx| {
                workbench.update(cx, |view, cx| {
                    view.dock_tab(index, tab, cx);
                    view.reveal_tab(index, tab, window, cx);
                });
                window.activate_window();
            });
        });
        window.remove_window();
    }
}

impl Workbench {
    pub(super) fn split_tab(
        &mut self,
        index: usize,
        tab: Tab,
        axis: SplitAxis,
        moved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[index];
        if !profile.tab_can_move(tab)
            || !profile.tab_is_open(tab)
            || profile.detached_tabs.contains_key(&tab)
        {
            return;
        }
        profile.split = Some(TabSplit {
            tab,
            axis,
            moved,
            fraction: DEFAULT_SPLIT,
            edit_in_split: moved,
        });
        self.tab = if moved && self.tab == tab {
            profile.first_open_tab()
        } else {
            self.tab
        };
        if !moved {
            self.tab = tab;
        }
        self.ensure_tab_data(index, tab, cx);
        self.show_workspace(window);
        if moved {
            self.focus_split(index, tab, window, cx);
        } else {
            self.focus_workspace(window, cx);
        }
        cx.notify();
    }

    fn focus_split(&self, index: usize, tab: Tab, window: &mut Window, cx: &App) {
        let focus = match tab {
            Tab::Query | Tab::HistoryQuery | Tab::QueryFile(_) => self
                .query_source(index, tab)
                .and_then(|source| self.query_document(source))
                .map_or_else(
                    || self.split_focus.clone(),
                    |draft| draft.editor.read(cx).focus_handle(cx),
                ),
            Tab::Object => self.profiles[index]
                .object_results
                .as_ref()
                .map(|view| view.read(cx).entry_focus())
                .unwrap_or_else(|| self.split_focus.clone()),
            _ => self.split_focus.clone(),
        };
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
    }

    pub(super) fn focused_workspace_tab(&self, index: usize, window: &Window, cx: &App) -> Tab {
        let profile = &self.profiles[index];
        if let Some(split) = profile.split
            && profile.tab_is_open(split.tab)
            && self.split_focus.contains_focused(window, cx)
        {
            return split.tab;
        }
        if profile.tab_is_in_main(self.tab) {
            self.tab
        } else {
            profile.first_open_tab()
        }
    }

    pub(super) fn active_workspace_tab(&self, window: &Window, cx: &App) -> Option<(usize, Tab)> {
        let index = self.active?;
        let tab = self.focused_workspace_tab(index, window, cx);
        (tab != Tab::Overview).then_some((index, tab))
    }

    pub(super) fn split_focused_tab(
        &mut self,
        axis: SplitAxis,
        moved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((index, tab)) = self.active_workspace_tab(window, cx) {
            self.split_tab(index, tab, axis, moved, window, cx);
        }
    }

    pub(super) fn focus_tab_placement(
        &self,
        index: usize,
        tab: Tab,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if self.focus_detached(index, tab, cx) {
            return true;
        }
        if self.profiles[index]
            .split
            .is_some_and(|split| split.tab == tab && (split.moved || split.edit_in_split))
        {
            self.focus_split(index, tab, window, cx);
            return true;
        }
        false
    }

    pub(super) fn reset_tab_placements(&mut self, index: usize, cx: &mut Context<Self>) {
        let profile = &mut self.profiles[index];
        profile.split = None;
        profile.pinned_tabs.clear();
        profile.bookmarks.clear();
        for handle in std::mem::take(&mut profile.detached_tabs).into_values() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    pub(super) fn workspace_surfaces(
        &self,
        index: usize,
        width: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let profile = &self.profiles[index];
        let main = if profile.tab_is_in_main(self.tab) {
            self.tab
        } else {
            profile.first_open_tab()
        };
        let select_pane = |tab, secondary| {
            cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                if event.button == MouseButton::Left {
                    // Blank space in a split preview has no focusable child.
                    if secondary != view.split_focus.contains_focused(window, cx) {
                        if secondary {
                            view.split_focus.focus(window, cx);
                        } else {
                            view.workspace_surface_focus.focus(window, cx);
                        }
                    }
                    view.mark_workspace_item(index, tab);
                    cx.notify();
                }
            })
        };
        let main_tabs = self.main_tab_strip(index, window, cx);
        let Some(split) = profile.split.filter(|split| profile.tab_is_open(split.tab)) else {
            return pane().flex_1().child(main_tabs).child(
                self.tab_body(index, main, false, cx)
                    .capture_any_mouse_down(select_pane(main, false)),
            );
        };
        let duplicate = main == split.tab;
        let main_is_preview = duplicate && split.edit_in_split;
        let split_is_preview = duplicate && !split.edit_in_split;
        let axis = split.axis.layout_axis();
        let divider = Divider::new(ResizePane::Editors {
            profile: index,
            axis,
        });
        let fraction = if axis == Axis::Horizontal {
            let sidebar = if self.explorer_open && !super::narrow_shell(width) {
                explorer_width(self.explorer_width, width) + EXPLORER_GAP
            } else {
                px(0.)
            };
            let extent = width - INSET * 2. - sidebar - px(2.);
            split_fraction(extent * split.fraction, extent)
        } else {
            split.fraction
        };
        let left = if main_is_preview {
            self.split_preview(index, split, false, cx)
        } else {
            self.tab_body(index, main, true, cx)
        };
        let right = if split_is_preview {
            self.split_preview(index, split, true, cx)
        } else {
            self.tab_body(index, split.tab, true, cx)
        };
        let layout = div()
            .id("editor-panes")
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .when(axis == Axis::Vertical, |body| body.flex_col())
            .child(
                pane()
                    .id("main-editor-pane")
                    .capture_any_mouse_down(select_pane(main, false))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .map(|pane| match axis {
                        Axis::Horizontal => pane.w(relative(fraction)),
                        Axis::Vertical => pane.h(relative(fraction)),
                    })
                    .child(main_tabs)
                    .child(left),
            )
            .child(divider.gutter(cx))
            .child(
                pane()
                    .id("secondary-editor-pane")
                    .capture_any_mouse_down(select_pane(split.tab, true))
                    .track_focus(&self.split_focus)
                    .tab_stop(false)
                    .flex_1()
                    .overflow_hidden()
                    .child(
                        Self::tab_strip("split-tab-strip", cx)
                            .child(self.workspace_tab(index, split.tab, true, window, cx)),
                    )
                    .child(right),
            );
        pane().flex_1().child(divider.track(layout, cx))
    }

    fn split_preview(
        &self,
        index: usize,
        split: TabSplit,
        secondary: bool,
        cx: &Context<Self>,
    ) -> Div {
        let profile = &self.profiles[index];
        let mut contents = div()
            .id(("split-preview", secondary as usize))
            .overflow_y_scroll()
            .flex_1()
            .when(split.tab.is_query(), |preview| preview.p_3())
            .font_family(cx.theme().mono_font_family.clone());
        match split.tab {
            Tab::Query | Tab::HistoryQuery | Tab::QueryFile(_) => {
                if let Some(draft) = self
                    .query_source(index, split.tab)
                    .and_then(|source| self.query_document(source))
                {
                    contents = contents.child(draft.editor.read(cx).value().to_string());
                }
            }
            Tab::Object => {
                let table = profile.table_ref(index);
                if let Some(rows) = profile
                    .rows_for(table.id)
                    .filter(|_| profile.draft.catalog_scope.includes_default())
                {
                    let heading = rows
                        .columns()
                        .into_iter()
                        .map(|column| column.name.into_owned())
                        .collect::<Vec<_>>();
                    let line = |values: Vec<String>| {
                        div()
                            .flex()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .children(values.into_iter().map(|value| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .px_2()
                                    .py_1()
                                    .child(value)
                            }))
                    };
                    contents = contents
                        .child(line(heading).bg(cx.theme().table_head))
                        .children(rows.snapshot().into_iter().map(|row| {
                            line(
                                row.into_iter()
                                    .map(|cell| {
                                        cell.map_or_else(
                                            || "NULL".into(),
                                            |value| value.into_owned(),
                                        )
                                    })
                                    .collect(),
                            )
                        }));
                }
            }
            _ => contents = contents.child(Label::new(profile.tab_title(split.tab))),
        }
        pane()
            .flex_1()
            .child(
                toolbar(cx).border_b_1().child(
                    command(
                        ("activate-split-editor", secondary as usize),
                        IconName::Pencil,
                        "Edit Here",
                    )
                    .ghost()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(split) = &mut view.profiles[index].split {
                            split.edit_in_split = secondary;
                        }
                        if secondary {
                            view.focus_split(index, split.tab, window, cx);
                        } else {
                            view.focus_workspace(window, cx);
                        }
                        cx.notify();
                    })),
                ),
            )
            .child(contents)
    }

    pub(super) fn detach_tab(
        &mut self,
        index: usize,
        tab: Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focus_detached(index, tab, cx) {
            return;
        }
        if !self.profiles[index].tab_can_move(tab) || !self.profiles[index].tab_is_open(tab) {
            return;
        }
        self.ensure_tab_data(index, tab, cx);
        let entity = cx.entity();
        let title = self.profiles[index].tab_title(tab);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                window.display(cx).map(|display| display.id()),
                size(px(840.), px(560.)),
                cx,
            ))),
            ..TitleBar::window_options()
        };
        let host_window = window.window_handle();
        let engine = self.profiles[index].draft.engine;
        // Opening a window draws it immediately. Release the workbench entity first.
        window.defer(cx, move |window, cx| {
            let profile = &entity.read(cx).profiles[index];
            if profile.draft.engine != engine
                || !profile.tab_is_open(tab)
                || profile.detached_tabs.contains_key(&tab)
            {
                return;
            }
            let result = gpui_kit::open_window(options, cx, |window, cx| {
                window.set_window_title(&title);
                let host = entity.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    let _ = host.update(cx, |view, cx| view.dock_tab(index, tab, cx));
                    true
                });
                cx.new(|cx: &mut Context<DetachedTab>| DetachedTab {
                    _changed: cx.observe(&entity, |_, _, cx| cx.notify()),
                    _activation: cx.observe_window_activation(
                        window,
                        move |detached, window, cx| {
                            if window.is_window_active() {
                                detached.workbench.update(cx, |view, cx| {
                                    if view.active != Some(index) {
                                        view.activate_profile(index, window, cx);
                                        view.tab = view.profiles[index].first_open_tab();
                                        cx.notify();
                                    }
                                });
                            }
                        },
                    ),
                    workbench: entity.clone(),
                    host_window,
                    index,
                    tab,
                })
            });
            match result {
                Ok((handle, _)) => {
                    entity.update(cx, |view, cx| {
                        let profile = &mut view.profiles[index];
                        profile.detached_tabs.insert(tab, handle);
                        if profile.split.is_some_and(|split| split.tab == tab) {
                            profile.split = None;
                        }
                        if view.active == Some(index) && view.tab == tab {
                            view.tab = profile.first_open_tab();
                        }
                        // The old editor's focus handle now belongs to the detached window.
                        // Leave a mounted target for workspace shortcuts and help to return to.
                        view.shell_focus.focus(window, cx);
                        cx.notify();
                    });
                    let _ = handle.update(cx, |_, window, cx| {
                        window.activate_window();
                        entity.read(cx).focus_split(index, tab, window, cx);
                    });
                }
                Err(_) => {
                    window.show_toast(ToastMessage::error("Could not open a new tab window."), cx)
                }
            }
        });
    }

    pub(super) fn focus_detached(&self, index: usize, tab: Tab, cx: &mut App) -> bool {
        if tab == Tab::Overview {
            return false;
        }
        self.profiles[index]
            .detached_tabs
            .get(&tab)
            .is_some_and(|handle| {
                handle
                    .update(cx, |_, window, _| window.activate_window())
                    .is_ok()
            })
    }

    fn dock_tab(&mut self, index: usize, tab: Tab, cx: &mut Context<Self>) {
        self.profiles[index].detached_tabs.remove(&tab);
        if self.active == Some(index) {
            self.tab = tab;
        }
        cx.notify();
    }
}
