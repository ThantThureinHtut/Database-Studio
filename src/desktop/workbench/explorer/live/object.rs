use super::{
    browse::{MongoBrowser, RedisBrowser},
    *,
};
use crate::desktop::{
    chrome::{hover_hint, icon_button},
    workbench::{results::actions::text_panel, select_button},
};
use crate::desktop::{
    live_catalog::read::{MAX_ROWS, ReadIssue, ReadJob, ReadSession, StructureColumn},
    workbench::{ResultsView, pane, results, table_modes},
};
use gpui_kit::component::{Disableable, button::ButtonVariants, label::Label};

pub(super) struct ObjectTab {
    database: Option<String>,
    object: Object,
    label: String,
    panel: ObjectPanel,
}

enum ObjectPanel {
    Table(TablePanel),
    Mongo(Entity<MongoBrowser>),
    Redis(Entity<RedisBrowser>),
}

struct TablePanel {
    refresh: Option<Task<()>>,
    structure: bool,
    state: Snapshot,
}

enum Snapshot {
    Loading(Task<()>),
    Ready {
        grid: Result<Entity<ResultsView>, ReadIssue>,
        columns: Vec<StructureColumn>,
        ddl: Option<String>,
    },
    Failed(ReadIssue),
    Canceled,
}

impl WorkspaceProfile {
    pub(in crate::desktop::workbench) fn can_read_live(&self) -> bool {
        self.live_read_session().is_some()
    }

    pub(in crate::desktop::workbench) fn live_read_session(&self) -> Option<ReadSession> {
        let live = &self.explorer.live;
        if !self.draft.live || !live.ready || self.draft.ssh || self.draft.url_mode {
            return None;
        }
        match self.draft.engine {
            Engine::Sqlite => live.sqlite_identity.map(ReadSession::Sqlite),
            Engine::Postgres | Engine::Mysql | Engine::SqlServer => {
                live.credentials.clone().map(ReadSession::Server)
            }
            _ => None,
        }
    }

    pub(super) fn can_browse_live_object(&self, kind: Kind) -> bool {
        match self.draft.engine {
            Engine::Mongo => {
                matches!(kind, Kind::Collection | Kind::View) && self.can_browse_documents()
            }
            Engine::Redis => kind == Kind::Key && self.can_browse_documents(),
            _ => {
                matches!(kind, Kind::Table | Kind::View | Kind::MaterializedView)
                    && self.can_read_live()
            }
        }
    }

    fn can_browse_documents(&self) -> bool {
        self.draft.live
            && !self.draft.ssh
            && !self.draft.url_mode
            && self.explorer.live.ready
            && self.explorer.live.credentials.is_some()
    }

    pub(in crate::desktop::workbench) fn live_object_name(&self) -> Option<&str> {
        self.explorer
            .live
            .object_tab
            .as_ref()
            .map(|tab| tab.label.as_str())
    }

    pub(in crate::desktop::workbench::explorer) fn live_breadcrumb_object(
        &self,
    ) -> Option<(&Object, Option<NodeKind>)> {
        let live = &self.explorer.live;
        let tab = live.object_tab.as_ref()?;
        let object = &tab.object;
        Some((object, live.object_node(object, tab.database.as_deref())))
    }

    pub(in crate::desktop::workbench) fn live_object_reference(&self) -> Option<String> {
        let tab = self.explorer.live.object_tab.as_ref()?;
        if tab.database.is_some() {
            return Some(tab.label.clone());
        }
        Some(format!(
            "{}.{}",
            display_identifier(tab.object.namespace.clone()),
            tab.label
        ))
    }

    pub(in crate::desktop::workbench) fn close_live_object(&mut self) {
        self.explorer.live.object_tab = None;
    }

    pub(in crate::desktop::workbench) fn mark_sqlite_file_changed(&mut self) {
        let live = &mut self.explorer.live;
        self.explorer.details.clear();
        live.ready = false;
        live.credentials = None;
        live.issue = Some(Issue::FileChanged);
        if let Some(ObjectTab {
            panel: ObjectPanel::Table(table),
            ..
        }) = &mut live.object_tab
        {
            live.object_request = live.object_request.wrapping_add(1);
            table.refresh = None;
            table.state = Snapshot::Failed(ReadIssue::ChangedFile);
        }
        self.invalidate_query_results();
    }
}

impl Workbench {
    pub(super) fn open_live_object(
        &mut self,
        index: usize,
        database: Option<String>,
        object: Object,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.profiles[index].draft.engine == Engine::Redis {
            self.open_redis_browser(index, Some(object.name), window, cx);
            return;
        }
        let profile = &mut self.profiles[index];
        let live = &mut profile.explorer.live;
        if live
            .object_tab
            .as_ref()
            .is_some_and(|tab| tab.object == object && tab.database == database)
        {
            profile.object_open = true;
            return;
        }
        let label = display_identifier(object.name.clone());
        if profile.draft.engine == Engine::Mongo {
            let Some(auth) = live.credentials.clone() else {
                return;
            };
            let draft = profile.draft.clone();
            let collection = object.clone();
            let viewer = cx.new(|cx| MongoBrowser::new(draft, auth, collection, window, cx));
            live.object_tab = Some(ObjectTab {
                database: None,
                label,
                object,
                panel: ObjectPanel::Mongo(viewer),
            });
            profile.object_open = true;
            return;
        }
        profile.object_open = true;
        live.object_tab = Some(ObjectTab {
            label: database.as_ref().map_or_else(
                || label.clone(),
                |db| {
                    format!(
                        "{} · {}.{}",
                        display_identifier(db.clone()),
                        display_identifier(object.namespace.clone()),
                        label
                    )
                },
            ),
            database,
            panel: ObjectPanel::Table(TablePanel {
                refresh: None,
                structure: object.kind != Kind::Table && profile.draft.engine != Engine::Sqlite,
                state: Snapshot::Canceled,
            }),
            object,
        });
        self.read_live_object(index, window, cx);
    }

    pub(super) fn open_redis_browser(
        &mut self,
        index: usize,
        key: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[index];
        if profile.draft.engine != Engine::Redis || !profile.can_browse_documents() {
            return;
        }
        let live = &mut profile.explorer.live;
        let Some(auth) = live.credentials.clone() else {
            return;
        };
        if let Some(ObjectTab {
            panel: ObjectPanel::Redis(viewer),
            ..
        }) = &live.object_tab
        {
            if let Some(key) = key {
                viewer.update(cx, |viewer, cx| viewer.select(key, window, cx));
            }
        } else {
            let draft = profile.draft.clone();
            let viewer = cx.new(|cx| RedisBrowser::new(draft, auth, key, window, cx));
            live.object_tab = Some(ObjectTab {
                database: None,
                label: "Keys".to_owned(),
                object: Object {
                    namespace: "DB 0".to_owned(),
                    name: String::new(),
                    kind: Kind::Key,
                },
                panel: ObjectPanel::Redis(viewer),
            });
        }
        profile.object_open = true;
    }

    fn toggle_refresh(&mut self, index: usize, window: &Window, cx: &mut Context<Self>) {
        let Some(ObjectTab {
            panel: ObjectPanel::Table(table),
            ..
        }) = &mut self.profiles[index].explorer.live.object_tab
        else {
            return;
        };
        if table.refresh.take().is_none() {
            table.refresh = Some(cx.spawn_in(window, async move |view, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(30))
                        .await;
                    if view
                        .update_in(cx, |view, window, cx| {
                            if !window.is_window_active()
                                || window.has_active_dialog(cx)
                                || view.active != Some(index)
                                || view.tab != Tab::Object
                            {
                                return;
                            }
                            let Some(ObjectTab {
                                panel: ObjectPanel::Table(table),
                                ..
                            }) = &view.profiles[index].explorer.live.object_tab
                            else {
                                return;
                            };
                            if !table.structure
                                && let Snapshot::Ready { grid: Ok(grid), .. } = &table.state
                                && grid.read(cx).can_auto_refresh(window, cx)
                            {
                                view.read_live_object(index, window, cx);
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
        cx.notify();
    }

    fn read_live_object(&mut self, index: usize, window: &Window, cx: &mut Context<Self>) {
        let profile = &mut self.profiles[index];
        let Some(session) = profile.live_read_session() else {
            return;
        };
        let live = &mut profile.explorer.live;
        let Some(ObjectTab {
            database,
            object,
            panel: ObjectPanel::Table(table),
            ..
        }) = &mut live.object_tab
        else {
            return;
        };
        let mut draft = profile.draft.clone();
        if let Some(name) = database {
            draft.set(Field::Database, name.clone());
        }
        let job = ReadJob::table(draft, session, object.clone());
        live.object_request = live.object_request.wrapping_add(1);
        let request = live.object_request;
        let generation = live.generation;
        let previous = match &table.state {
            Snapshot::Ready { grid: Ok(grid), .. } => Some(grid.clone()),
            _ => None,
        };
        if job.is_err() {
            table.refresh = None;
        }
        table.state = match job {
            Err(issue) => Snapshot::Failed(issue),
            Ok(job) => Snapshot::Loading(cx.spawn_in(window, async move |view, cx| {
                let result = job.finish().await;
                let _ = view.update_in(cx, |view, window, cx| {
                    let profile = &mut view.profiles[index];
                    let engine = profile.draft.engine;
                    let live = &mut profile.explorer.live;
                    if live.generation != generation || live.object_request != request {
                        return;
                    }
                    let Some(ObjectTab {
                        panel: ObjectPanel::Table(table),
                        ..
                    }) = &mut live.object_tab
                    else {
                        return;
                    };
                    table.state = match result {
                        Ok(snapshot) => {
                            let workbench = cx.entity().downgrade();
                            Snapshot::Ready {
                                grid: snapshot.data.map(|data| {
                                    let next = cx.new(|cx| {
                                        let mut grid = ResultsView::live(
                                            data,
                                            engine,
                                            workbench,
                                            view.preferences.grid,
                                            cx,
                                        );
                                        grid.set_structure_icons(&snapshot.columns);
                                        grid
                                    });
                                    if let Some(old) = previous {
                                        old.update(cx, |old, cx| {
                                            next.update(cx, |grid, cx| {
                                                grid.restore_view(old, window, cx)
                                            })
                                        });
                                    }
                                    next
                                }),
                                columns: snapshot.columns,
                                ddl: snapshot.ddl,
                            }
                        }
                        Err(issue) => Snapshot::Failed(issue),
                    };
                    if !matches!(table.state, Snapshot::Ready { grid: Ok(_), .. }) {
                        table.refresh = None;
                    }
                    if matches!(table.state, Snapshot::Failed(ReadIssue::ChangedFile)) {
                        profile.mark_sqlite_file_changed();
                    }
                    cx.notify();
                });
            })),
        };
        cx.notify();
    }

    fn stop_live_object(&mut self, index: usize, cx: &mut Context<Self>) {
        let live = &mut self.profiles[index].explorer.live;
        if let Some(ObjectTab {
            panel: ObjectPanel::Table(table),
            ..
        }) = &mut live.object_tab
            && matches!(table.state, Snapshot::Loading(_))
        {
            live.object_request = live.object_request.wrapping_add(1);
            table.refresh = None;
            table.state = Snapshot::Canceled;
            cx.notify();
        }
    }

    pub(in crate::desktop::workbench) fn live_object(
        &self,
        index: usize,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let profile = &self.profiles[index];
        let tab = profile.explorer.live.object_tab.as_ref()?;
        let panel = &tab.panel;
        let table = match panel {
            ObjectPanel::Table(table) => table,
            ObjectPanel::Mongo(viewer) => return Some(pane().flex_1().child(viewer.clone())),
            ObjectPanel::Redis(viewer) => return Some(pane().flex_1().child(viewer.clone())),
        };
        let loading = matches!(table.state, Snapshot::Loading(_));
        let theme = cx.theme();
        let status = if table.structure {
            "Read only".to_owned()
        } else {
            format!("Read only · Up to {MAX_ROWS} rows")
        };
        let sql = Some(select_button(
            profile.draft.engine,
            &tab.object.namespace,
            &tab.object.name,
            self.preferences,
        ));
        let preferences = self.preferences;
        let leading =
            results::tool_group()
                .child(table_modes(
                    table.structure,
                    cx,
                    |profile, structure| {
                        if let Some(ObjectTab {
                            panel: ObjectPanel::Table(table),
                            ..
                        }) = &mut profile.explorer.live.object_tab
                        {
                            table.structure = structure;
                        }
                    },
                    index,
                ))
                .child(results::actions::divider(cx))
                .when_some(
                    match &table.state {
                        Snapshot::Ready { ddl: Some(ddl), .. } => Some(ddl.clone()),
                        _ => None,
                    },
                    |bar, ddl| {
                        bar.child(
                            hover_hint(
                                Button::new("sqlite-ddl").small().ghost().label("DDL"),
                                "Show stored definition",
                                None,
                            )
                            .on_click(move |_, w, c| {
                                text_panel(
                                    "SQLite definition".into(),
                                    preferences.sql_preview(ddl.clone(), c),
                                    w,
                                    c,
                                )
                            }),
                        )
                    },
                )
                .child(
                    hover_hint(
                        icon_button(
                            "auto-refresh",
                            IconName::Clock,
                            "Auto refresh every 30 seconds",
                        ),
                        if table.refresh.is_some() {
                            "Turn off auto refresh"
                        } else {
                            "Refresh every 30 seconds while idle"
                        },
                        None,
                    )
                    .size(px(22.))
                    .toggled(table.refresh.is_some())
                    .disabled(
                        table.refresh.is_none()
                            && !matches!(table.state, Snapshot::Ready { grid: Ok(_), .. }),
                    )
                    .on_click(cx.listener(move |view, _, w, c| view.toggle_refresh(index, w, c))),
                )
                .child(Label::new(status).text_color(theme.muted_foreground))
                .child(if loading {
                    hover_hint(
                        icon_button("cancel-live-preview", IconName::Square, "Stop"),
                        "Stop",
                        None,
                    )
                    .size(px(22.))
                    .on_click(cx.listener(move |view, _, _, cx| view.stop_live_object(index, cx)))
                } else {
                    hover_hint(
                        icon_button("reload-live-preview", IconName::RefreshCw, "Refresh"),
                        "Refresh",
                        None,
                    )
                    .size(px(22.))
                    .disabled(!profile.can_read_live())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.read_live_object(index, window, cx)
                    }))
                });
        let tools = results::TableTools { leading, sql };
        let content = match &table.state {
            Snapshot::Loading(_task) => pane().p_3().child(Label::new("Reading table data…")),
            Snapshot::Canceled => pane()
                .p_3()
                .child(Label::new("Read canceled. Click Refresh to try again.")),
            Snapshot::Ready { columns, .. } if table.structure => {
                pane().flex_1().child(structure_view(columns, cx))
            }
            Snapshot::Ready { grid: Ok(grid), .. } => {
                return Some(pane().flex_1().child(tools.with_grid(grid.clone())));
            }
            Snapshot::Failed(issue)
            | Snapshot::Ready {
                grid: Err(issue), ..
            } => {
                let message = issue.message();
                let detail = format!(
                    "{} · {}\n\n{message}\n\nCheck the connection and table permissions, then click Refresh to try again.",
                    profile.draft.engine.name(),
                    tab.label
                );
                pane().p_2().child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded_md()
                        .p_2()
                        .bg(theme.danger.opacity(0.10))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Label::new(message).text_color(theme.danger)),
                        )
                        .child(
                            Button::new("read-error-details")
                                .ghost()
                                .small()
                                .label("Details")
                                .on_click(move |_, w, c| {
                                    text_panel(
                                        "Table read failed".into(),
                                        crate::desktop::dialog::Preview::text(detail.clone()),
                                        w,
                                        c,
                                    )
                                }),
                        ),
                )
            }
        };
        Some(pane().flex_1().child(tools.standalone(cx)).child(content))
    }
}

fn structure_view(columns: &[StructureColumn], cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let row = |index, values: [String; 5], header| {
        div()
            .id(("structure-row", index))
            .role(Role::Row)
            .flex()
            .w_full()
            .min_w(px(560.))
            .items_start()
            .border_b_1()
            .border_color(theme.border)
            .px_2()
            .py_2()
            .when(header, |line| {
                line.bg(theme.table_head).font_weight(FontWeight::SEMIBOLD)
            })
            .children(
                values
                    .into_iter()
                    .zip([1.3, 1., 0.65, 0.85, 1.25])
                    .enumerate()
                    .map(|(column, (value, grow))| {
                        div()
                            .id(("structure-cell", column))
                            .role(if header {
                                Role::ColumnHeader
                            } else {
                                Role::GridCell
                            })
                            .aria_label(value.clone())
                            .flex_basis(px(0.))
                            .flex_grow(grow)
                            .min_w_0()
                            .px_2()
                            .when(!header, |cell| {
                                cell.font_family(theme.mono_font_family.clone())
                            })
                            .child(Label::new(value))
                    }),
            )
    };
    div()
        .id("live-structure")
        .role(Role::Table)
        .aria_label("Live table structure")
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_x_scroll()
        .overflow_y_scroll()
        .child(row(
            0,
            ["Column", "Type", "Allows NULL", "Primary key", "Default"].map(str::to_owned),
            true,
        ))
        .children(columns.iter().enumerate().map(|(index, column)| {
            row(
                index + 1,
                [
                    display_identifier(column.name.clone()),
                    if column.data_type.is_empty() {
                        "—".into()
                    } else {
                        display_identifier(column.data_type.clone())
                    },
                    if column.nullable {
                        "Yes".into()
                    } else {
                        "No".into()
                    },
                    if column.primary_key == 0 {
                        "—".into()
                    } else {
                        column.primary_key.to_string()
                    },
                    column
                        .default_value
                        .clone()
                        .map_or_else(|| "—".into(), display_identifier),
                ],
                false,
            )
        }))
}
