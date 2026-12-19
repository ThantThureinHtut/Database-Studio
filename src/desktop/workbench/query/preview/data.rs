//! On-demand reads live only as long as the preview dialog.
use super::super::{ResultsView, WorkspaceProfile};
use super::*;
use crate::desktop::{
    catalog,
    demo::relationships::{TableId, Value},
    live_catalog::{
        read::{ReadIssue, ReadJob, ReadResults, Sample},
        server_select::preview::{Plan, select::Stage},
    },
};
use gpui_kit::component::{
    Sizable,
    button::{Button, ButtonVariants},
};

fn sample(profile: &WorkspaceProfile, name: &str) -> Result<Sample, ReadIssue> {
    let engine = profile.draft.engine;
    let primary = profile.default_table_name().eq_ignore_ascii_case(name);
    let data = if primary {
        profile.rows_for(crate::desktop::workbench::TableId::DEFAULT)
    } else {
        profile.tables[engine as usize]
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
            .map(|t| &t.rows)
    };
    if let Some(rows) = data {
        let snapshot = rows.snapshot();
        if snapshot.len() > 256 {
            return Err(ReadIssue::TooLarge);
        }
        return Ok(Sample {
            columns: rows
                .columns()
                .into_iter()
                .map(|c| (c.name.into_owned(), c.data_type))
                .collect(),
            rows: snapshot
                .into_iter()
                .map(|r| r.into_iter().map(|v| v.map(|c| c.into_owned())).collect())
                .collect(),
        });
    }
    if primary {
        let fixture = crate::desktop::demo::fixture(engine);
        return Ok(Sample {
            columns: fixture
                .headers
                .iter()
                .map(|&n| (n.into(), if n == "id" { "INTEGER" } else { "TEXT" }))
                .collect(),
            rows: fixture
                .rows
                .iter()
                .map(|r| r.iter().map(|v| Some(v.to_string())).collect())
                .collect(),
        });
    }
    fixture_sample(name)
}

pub(super) fn fixture_sample(name: &str) -> Result<Sample, ReadIssue> {
    let table = TableId::ALL
        .into_iter()
        .map(|id| id.table())
        .find(|t| t.name.eq_ignore_ascii_case(name))
        .ok_or(ReadIssue::MissingObject)?;
    Ok(Sample {
        columns: table
            .columns
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    c.name.into(),
                    if table.rows.iter().any(|r| matches!(r[i], Value::Integer(_))) {
                        "INTEGER"
                    } else {
                        "TEXT"
                    },
                )
            })
            .collect(),
        rows: table
            .rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|v| (*v != Value::Null).then(|| v.to_string()))
                    .collect()
            })
            .collect(),
    })
}

fn job(
    profile: &WorkspaceProfile,
    key: super::super::QueryKey,
    statement: &Statement,
    stage: Option<Stage>,
) -> Result<ReadJob<ReadResults>, ReadIssue> {
    let sql = statement.sql.as_str();
    let count = statement.count;
    let example = statement.example;
    if profile.draft.live {
        if example {
            return Err(ReadIssue::Unsupported);
        }
        let draft = profile
            .query_target(key)
            .map_err(|_| ReadIssue::WrongTarget)?;
        let session = profile.live_read_session().ok_or(ReadIssue::Unavailable)?;
        if let Some(stage) = stage {
            return ReadJob::preview_step(draft, session, sql, stage);
        }
        return ReadJob::preview(draft, session, sql, count);
    }
    let engine = profile.draft.engine;
    let plan = Plan::parse(engine, sql)?;
    if plan.count != count || (!example && !profile.draft.catalog_scope.includes_default()) {
        return Err(ReadIssue::Unsupported);
    }
    let plan = if let Some(s) = stage {
        plan.at(s)?
    } else {
        plan
    };
    let mut samples = vec![];
    for src in &plan.sources {
        if src
            .schema
            .as_ref()
            .is_some_and(|s| !s.eq_ignore_ascii_case(catalog::fixture(engine).default_scope()))
        {
            return Err(ReadIssue::MissingObject);
        }
        samples.push(if example {
            fixture_sample(&src.name)?
        } else {
            sample(profile, &src.name)?
        });
    }
    ReadJob::sample(plan, samples)
}

enum State {
    Idle,
    Loading { _task: Task<()> },
    Grid(Entity<ResultsView>),
    Count(u64),
    Error(&'static str),
}

pub(super) struct Statement {
    pub sql: String,
    pub count: bool,
    pub example: bool,
}

pub(super) struct Data {
    focus: FocusHandle,
    owner: WeakEntity<Workbench>,
    source: QuerySource,
    generation: u64,
    revision: u64,
    editor: EntityId,
    live: bool,
    statement: Statement,
    diagram: Option<Entity<Relationships>>,
    show_grid: bool,
    state: State,
    selected: Option<steps::Target>,
    request: u64,
    has_steps: bool,
    unavailable: Option<&'static str>,
}
const STALE: &str = "Connection or editor changed. Reopen Preview SQL.";
const SHAPE: &str = "Diagram only. This statement uses syntax outside the read-only preview. Try selecting a smaller query block.";

impl Data {
    pub(super) fn open(
        profile: &WorkspaceProfile,
        source: QuerySource,
        statement: Statement,
        flow: (Option<Entity<Relationships>>, &[steps::Target]),
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) -> Entity<Self> {
        let owner = cx.entity();
        let (diagram, targets) = flow;
        let count = statement.count;
        let live = profile.draft.live;
        let engine = profile.draft.engine;
        let editor = profile
            .query_for(source.key)
            .expect("open query")
            .editor
            .entity_id();
        let generation = profile.assistant_generation();
        let unavailable = if live && !profile.can_read_live() {
            Some("Connect to this database and reopen Preview SQL to read data.")
        } else if live && profile.query_target(source.key).is_err() {
            Some("This target is unavailable. Choose a database and schema again.")
        } else if !(live && engine == Engine::Sqlite && !count)
            && Plan::parse(engine, &statement.sql).is_err()
        {
            Some(if count {
                "Count unavailable. Use one table and a simple WHERE filter without a row limit."
            } else {
                SHAPE
            })
        } else {
            None
        };
        cx.new(|cx| {
            if unavailable.is_none()
                && let Some(view) = &diagram
                && !targets.is_empty()
            {
                steps::connect(view, targets, window, cx);
            }
            cx.observe(&owner, |v: &mut Self, owner, cx| {
                if v.unavailable.is_none() && v.profile(owner.read(cx)).is_none() {
                    v.reset();
                    if let Some(view) = &v.diagram {
                        view.update(cx, |view, cx| {
                            view.enable_inspection(std::iter::empty(), cx)
                        });
                    }
                    v.unavailable = Some(STALE);
                    cx.notify();
                }
            })
            .detach();
            Self {
                focus: cx.focus_handle(),
                owner: owner.downgrade(),
                source,
                generation,
                revision: profile
                    .query_for(source.key)
                    .expect("open query")
                    .destination_revision,
                editor,
                live,
                statement,
                diagram,
                state: State::Idle,
                show_grid: false,
                request: 0,
                selected: None,
                has_steps: !targets.is_empty(),
                unavailable,
            }
        })
    }
    fn profile<'a>(&self, workbench: &'a Workbench) -> Option<&'a WorkspaceProfile> {
        let p = workbench.profiles.get(self.source.profile)?;
        (p.draft.live == self.live
            && p.draft.engine == self.source.key.engine()
            && p.assistant_generation() == self.generation
            && p.query_for(self.source.key)?.destination_revision == self.revision
            && p.query_for(self.source.key)?.editor.entity_id() == self.editor
            && (!self.live || p.can_read_live()))
        .then_some(p)
    }
    fn reset(&mut self) {
        self.request += 1;
        self.state = State::Idle;
        self.show_grid = false;
    }

    pub(super) fn inspect(
        &mut self,
        target: &steps::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.unavailable.is_some() || self.statement.count || !self.has_steps {
            return;
        }
        // Keep focus inside the modal when the grid replaces the diagram.
        self.focus.focus(window, cx);
        self.reset();
        self.selected = target.stage.map(|_| target.clone());
        self.load(cx);
    }

    pub(super) fn active(&self, target: &steps::Target) -> bool {
        (self.show_grid || matches!(self.state, State::Loading { .. }))
            && self.selected.as_ref().and_then(|t| t.stage) == target.stage
    }

    pub(super) fn available(&self) -> bool {
        self.unavailable.is_none()
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.unavailable.is_some() || matches!(self.state, State::Loading { .. }) {
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let Some(profile) = self.profile(owner.read(cx)) else {
            self.unavailable = Some(STALE);
            cx.notify();
            return;
        };
        self.request += 1;
        let request = self.request;
        let stage = self.selected.as_ref().and_then(|t| t.stage);
        let task = match job(profile, self.source.key, &self.statement, stage) {
            Ok(job) => cx.spawn(async move |this, cx| {
                let result = job.finish().await;
                let _ = this.update(cx, |view, cx| {
                    if view.request != request {
                        return;
                    }
                    if view
                        .owner
                        .upgrade()
                        .is_none_or(|w| view.profile(w.read(cx)).is_none())
                    {
                        view.unavailable = Some(STALE);
                        view.state = State::Idle;
                    } else {
                        view.state = match result {
                            Ok(r) if view.statement.count => match match_count(&r) {
                                Some(n) => State::Count(n),
                                None => {
                                    State::Error("The database did not return a complete count.")
                                }
                            },
                            Ok(r) => {
                                view.show_grid = true;
                                State::Grid(cx.new(|cx| {
                                    ResultsView::live(
                                        r,
                                        view.source.key.engine(),
                                        view.owner.clone(),
                                        view.owner
                                            .upgrade()
                                            .map(|o| o.read(cx).preferences.grid)
                                            .unwrap_or_default(),
                                        cx,
                                    )
                                }))
                            }
                            Err(issue) => {
                                if issue == ReadIssue::ChangedFile {
                                    let _ = view.owner.update(cx, |w, cx| {
                                        w.profiles[view.source.profile].mark_sqlite_file_changed();
                                        cx.notify();
                                    });
                                }
                                State::Error(message(issue))
                            }
                        };
                    }
                    cx.notify();
                });
            }),
            Err(e) => {
                self.state = State::Error(message(e));
                cx.notify();
                return;
            }
        };
        self.state = State::Loading { _task: task };
        cx.notify();
    }
    pub(super) fn diagram(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, State::Loading { .. }) {
            self.reset();
        }
        self.show_grid = false;
        cx.notify();
    }
}

fn match_count(result: &ReadResults) -> Option<u64> {
    let [row] = result.rows.as_slice() else {
        return None;
    };
    let [Some(n)] = row.as_slice() else {
        return None;
    };
    if result.limited {
        return None;
    }
    n.parse().ok()
}
fn message(issue: ReadIssue) -> &'static str {
    match issue {
        ReadIssue::Unsupported => {
            "This preview cannot read that expression. Check the query and supported types."
        }
        ReadIssue::InvalidQuery => {
            "Check the table, column names and aliases. No data was changed."
        }
        ReadIssue::MissingObject => {
            "Table unavailable. Check the connection, schema and table name."
        }
        _ => issue.message(),
    }
}
impl Render for Data {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let loading = matches!(self.state, State::Loading { .. });
        let mut bar = div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_2()
            .border_b_1()
            .border_color(theme.border);
        let mut label = if self.statement.count {
            "Matching rows".to_string()
        } else {
            "Up to 256 rows".to_string()
        };
        if let State::Grid(grid) = &self.state {
            let (n, limited) = grid.read(cx).retrieved_rows();
            label = format!(
                "{n} row{}{}",
                if n == 1 { "" } else { "s" },
                if limited { " · Limited preview" } else { "" }
            );
            if self.diagram.is_some() {
                bar = bar
                    .child(
                        Button::new("show-preview-flow")
                            .small()
                            .ghost()
                            .label("Diagram")
                            .toggled(!self.show_grid)
                            .on_click(cx.listener(|v, _, _, cx| v.diagram(cx))),
                    )
                    .child(
                        Button::new("show-preview-rows")
                            .small()
                            .ghost()
                            .label("Rows")
                            .toggled(self.show_grid)
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.show_grid = true;
                                cx.notify();
                            })),
                    );
            }
        }
        if loading {
            label = "Reading…".into();
        }
        if let Some(target) = &self.selected {
            label = format!("{:02}  {}   ·   {label}", target.step + 1, target.label);
        } else if self.has_steps {
            label = if matches!(self.state, State::Idle) {
                "Click a step header or JOIN to read its rows".into()
            } else {
                format!("Final result   ·   {label}")
            };
        }
        if self.unavailable.is_none() {
            bar = bar.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.muted_foreground)
                    .child(label),
            );
            if loading {
                bar = bar.child(
                    Button::new("cancel-preview")
                        .small()
                        .outline()
                        .label("Cancel")
                        .on_click(cx.listener(|v, _, w, cx| {
                            v.focus.focus(w, cx);
                            v.reset();
                            v.selected = None;
                            cx.notify();
                        })),
                );
            } else {
                if self.selected.is_some() {
                    bar = bar.child(
                        Button::new("read-final")
                            .small()
                            .outline()
                            .label("Final result")
                            .on_click(cx.listener(|v, _, w, cx| {
                                v.focus.focus(w, cx);
                                v.reset();
                                v.selected = None;
                                v.load(cx);
                            })),
                    );
                }
                let action = match self.state {
                    State::Grid(_) | State::Count(_) => "Refresh",
                    _ if self.selected.is_some() => "Retry step",
                    _ if self.statement.count => "Count matches",
                    _ if self.live => "Load rows",
                    _ => "Load sample rows",
                };
                bar = bar.child(
                    Button::new("read-preview")
                        .small()
                        .primary()
                        .label(action)
                        .on_click(cx.listener(|v, _, w, cx| {
                            v.focus.focus(w, cx);
                            v.load(cx)
                        })),
                );
            }
        }
        let info = self.unavailable.or(match self.state {
            State::Error(msg) => Some(msg),
            _ => None,
        });
        let mut root = div()
            .id("preview-read-surface")
            .track_focus(&self.focus)
            .tab_stop(false)
            .flex()
            .flex_col()
            .size_full()
            .text_size(px(12.))
            .when(self.unavailable.is_none(), |d| d.child(bar))
            .when_some(info, |d, text| {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .text_color(if matches!(self.state, State::Error(_)) {
                            theme.warning
                        } else {
                            theme.muted_foreground
                        })
                        .child(text),
                )
            });
        if self.statement.count {
            let (count, line) = match self.state {
                State::Count(n) => (
                    format!(
                        "{n} row{} match{}",
                        if n == 1 { "" } else { "s" },
                        if n == 1 { "es" } else { "" }
                    ),
                    "Actual changes may differ. Excludes triggers and cascades.",
                ),
                State::Loading { .. } => (
                    "Counting rows…".into(),
                    "Reading the filter on the selected table.",
                ),
                _ if info.is_some() => return root,
                _ => (
                    "Check the filter".into(),
                    "Count rows using a read-only SELECT. The original statement is never sent.",
                ),
            };
            root = root.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(count),
                    )
                    .child(
                        div()
                            .text_center()
                            .text_color(theme.muted_foreground)
                            .child(line),
                    ),
            );
        } else if self.show_grid
            && let State::Grid(grid) = &self.state
        {
            if let Some(target) = &self.selected {
                let note = match target.stage {
                    Some(Stage::Join(_)) => {
                        "Joined rows before WHERE and grouping · Only referenced columns"
                    }
                    _ => "Step rows before the outer query · Each read uses current data",
                };
                root = root.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_color(theme.muted_foreground)
                        .border_b_1()
                        .border_color(theme.border)
                        .child(note),
                );
            }
            root = root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(grid.clone()),
            );
        } else if let Some(view) = &self.diagram {
            root = root.child(div().flex_1().min_h_0().child(view.clone()));
        } else if info.is_none() {
            root = root.child(
                div()
                    .p_3()
                    .child("Load the result to inspect the returned columns and values."),
            );
        }
        root
    }
}
