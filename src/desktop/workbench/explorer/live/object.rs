use super::{
    browse::{MongoBrowser, RedisBrowser},
    *,
};
use crate::desktop::{
    live_catalog::read::{MAX_ROWS, ReadIssue, ReadJob, ReadSession, StructureColumn},
    workbench::{ResultsView, pane, toolbar},
};
use gpui_kit::component::{Disableable, Selectable, button::ButtonVariants, label::Label};

pub(super) struct ObjectTab {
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
    structure: bool,
    state: Snapshot,
}

enum Snapshot {
    Loading(Task<()>),
    Ready {
        grid: Result<Entity<ResultsView>, ReadIssue>,
        columns: Vec<StructureColumn>,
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

    pub(in crate::desktop::workbench) fn live_object_reference(&self) -> Option<String> {
        let tab = self.explorer.live.object_tab.as_ref()?;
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
        live.ready = false;
        live.credentials = None;
        live.issue = Some(Issue::FileChanged);
        if let Some(ObjectTab {
            panel: ObjectPanel::Table(table),
            ..
        }) = &mut live.object_tab
        {
            live.object_request = live.object_request.wrapping_add(1);
            table.state = Snapshot::Failed(ReadIssue::ChangedFile);
        }
        self.invalidate_query_results();
    }
}

impl Workbench {
    pub(super) fn open_live_object(
        &mut self,
        index: usize,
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
            .is_some_and(|tab| tab.object == object)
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
                label,
                object,
                panel: ObjectPanel::Mongo(viewer),
            });
            profile.object_open = true;
            return;
        }
        profile.object_open = true;
        live.object_tab = Some(ObjectTab {
            label,
            panel: ObjectPanel::Table(TablePanel {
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

    fn read_live_object(&mut self, index: usize, window: &Window, cx: &mut Context<Self>) {
        let profile = &mut self.profiles[index];
        let Some(session) = profile.live_read_session() else {
            return;
        };
        let live = &mut profile.explorer.live;
        let Some(ObjectTab {
            object,
            panel: ObjectPanel::Table(table),
            ..
        }) = &mut live.object_tab
        else {
            return;
        };
        let job = ReadJob::table(profile.draft.clone(), session, object.clone());
        live.object_request = live.object_request.wrapping_add(1);
        let request = live.object_request;
        let generation = live.generation;
        table.state = match job {
            Err(issue) => Snapshot::Failed(issue),
            Ok(job) => Snapshot::Loading(cx.spawn_in(window, async move |view, cx| {
                let result = job.finish().await;
                let _ = view.update_in(cx, |view, _, cx| {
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
                                    cx.new(|cx| ResultsView::live(data, engine, workbench, cx))
                                }),
                                columns: snapshot.columns,
                            }
                        }
                        Err(issue) => Snapshot::Failed(issue),
                    };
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
        let panel = &profile.explorer.live.object_tab.as_ref()?.panel;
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
        let controls = toolbar(cx)
            .border_b_1()
            .min_h(px(40.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .children(
                        [(false, "Data"), (true, "Structure")].map(|(structure, name)| {
                            Button::new(("live-table-mode", structure as usize))
                                .small()
                                .w(px(78.))
                                .h(px(26.))
                                .label(name)
                                .selected(structure == table.structure)
                                .when(structure == table.structure, |button| button.primary())
                                .when(structure != table.structure, |button| button.ghost())
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    if let Some(ObjectTab {
                                        panel: ObjectPanel::Table(table),
                                        ..
                                    }) = &mut view.profiles[index].explorer.live.object_tab
                                    {
                                        table.structure = structure;
                                        cx.notify();
                                    }
                                }))
                        }),
                    ),
            )
            .child(div().flex_1())
            .child(Label::new(status).text_color(theme.muted_foreground))
            .child(if loading {
                Button::new("cancel-live-preview")
                    .small()
                    .outline()
                    .label("Stop")
                    .on_click(cx.listener(move |view, _, _, cx| view.stop_live_object(index, cx)))
            } else {
                Button::new("reload-live-preview")
                    .small()
                    .outline()
                    .label("Refresh")
                    .disabled(!profile.can_read_live())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.read_live_object(index, window, cx)
                    }))
            });
        let content = match &table.state {
            Snapshot::Loading(_task) => pane().p_3().child(Label::new("Reading table data…")),
            Snapshot::Canceled => pane()
                .p_3()
                .child(Label::new("Read canceled. Click Refresh to try again.")),
            Snapshot::Ready { columns, .. } if table.structure => {
                pane().flex_1().child(structure_view(columns, cx))
            }
            Snapshot::Ready { grid: Ok(grid), .. } => pane().flex_1().child(grid.clone()),
            Snapshot::Failed(issue)
            | Snapshot::Ready {
                grid: Err(issue), ..
            } => pane()
                .p_3()
                .child(Label::new(issue.message()).text_color(theme.danger)),
        };
        Some(pane().flex_1().child(controls).child(content))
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
