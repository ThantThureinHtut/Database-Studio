mod caret;
mod file;
mod history;
mod output;
mod statement;
pub(super) use file::{
    DiskQuery, LoadedQuery, QueryPath, QueryPathStamp, QueryReadError, TrashIdentity, TrashedQuery,
    check_extension, read_query_file, reveal_in_finder, write_connection_file, write_private_file,
};
pub(in crate::desktop) use file::{ExportSqlFile, ImportSqlFile, OpenQueryFile, ReloadQueryFile};
pub(super) use history::QueryHistory;
pub(super) use output::ToggleDatabaseOutput;

use super::results::{Owner, ResultsView};
use super::{Action, Engine, QueryId, Tab, Workbench, WorkspaceProfile, pane, toolbar};
use crate::desktop::{
    catalog,
    chrome::{QUERY_RUN_ICON, QUERY_STOP_ICON, hover_hint, icon_button},
    demo::query as policy,
    live_catalog::read::{ReadIssue, ReadJob},
    status::{Notice, State, Target},
    storage::create_default_folder,
    theme::query_action_inks,
    toast::{ToastMessage, ToastWindowExt},
};
use gpui_kit::base::async_util::{Receiver, unbounded};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Sizable,
    button::ButtonVariants,
    highlighter::SyntaxHighlighter,
    input::{EditorState, InputEvent, Rope, ShowCompletions, TabSize, Undo},
};
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use std::{
    collections::BTreeMap,
    io,
    ops::Range,
    time::{Duration, Instant},
};

mod assist;

pub(in crate::desktop::workbench) type CompletionColumns =
    BTreeMap<String, BTreeMap<String, Vec<String>>>;

actions!(datastudio_query, [RunQuery, SaveQuery]);

pub(in crate::desktop) fn init(cx: &mut App) {
    output::init(cx);
    let run = if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };
    let save = if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    cx.bind_keys([
        KeyBinding::new(run, RunQuery, Some("DataStudioQuery")),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-s"
            } else {
                "ctrl-shift-s"
            },
            ExportSqlFile,
            Some("DataStudioQuery"),
        ),
        KeyBinding::new(
            "ctrl-z",
            Undo,
            Some("DataStudioQuery > (Input && mode == editor)"),
        ),
        KeyBinding::new(save, SaveQuery, Some("DataStudioQuery")),
        KeyBinding::new(save, SaveQuery, Some("DataStudioWorkbench")),
        KeyBinding::new(
            "ctrl-space",
            ShowCompletions,
            Some("DataStudioQuery > (Input && mode == editor)"),
        ),
    ]);
}

const MAX_FILE_BYTES: usize = 1024 * 1024;
const DEMO_LATENCY: Duration = Duration::from_millis(1700);
const QUERY_INDENT: usize = 4;
const MAX_SYNTAX_BYTES: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum QueryKey {
    Console(Engine),
    History(Engine),
    File(QueryId, Engine),
}

impl QueryKey {
    pub fn engine(self) -> Engine {
        match self {
            Self::Console(engine) | Self::History(engine) | Self::File(_, engine) => engine,
        }
    }

    pub fn tab(self) -> Tab {
        match self {
            Self::Console(_) => Tab::Query,
            Self::History(_) => Tab::HistoryQuery,
            Self::File(id, _) => Tab::QueryFile(id),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct QuerySource {
    pub profile: usize,
    pub key: QueryKey,
}

impl WorkspaceProfile {
    pub(super) fn query_file_status(&self, key: QueryKey, cx: &App) -> FileStatus {
        let Some(draft) = self.query_for(key) else {
            return FileStatus::default();
        };
        let missing = draft
            .file_path()
            .is_some_and(|path| self.query_files.is_missing(path));
        draft.file_status(key.engine(), cx).with_missing(missing)
    }

    pub fn query_key(&self, tab: Tab) -> Option<QueryKey> {
        match tab {
            Tab::Query => Some(QueryKey::Console(self.draft.engine)),
            Tab::HistoryQuery => Some(QueryKey::History(self.draft.engine)),
            Tab::QueryFile(id) => Some(QueryKey::File(
                id,
                self.query_files.entries.get(&id)?.engine?,
            )),
            _ => None,
        }
    }

    pub fn query_for(&self, key: QueryKey) -> Option<&QueryDraft> {
        match key {
            QueryKey::Console(engine) => self.queries[engine as usize].as_ref(),
            QueryKey::History(engine) => self.history_queries[engine as usize].as_ref(),
            QueryKey::File(id, engine) => {
                let entry = self.query_files.entries.get(&id)?;
                (entry.engine == Some(engine))
                    .then_some(entry.draft.as_ref())
                    .flatten()
            }
        }
    }

    pub fn query_for_mut(&mut self, key: QueryKey) -> Option<&mut QueryDraft> {
        match key {
            QueryKey::Console(engine) => self.queries[engine as usize].as_mut(),
            QueryKey::History(engine) => self.history_queries[engine as usize].as_mut(),
            QueryKey::File(id, engine) => {
                let entry = self.query_files.entries.get_mut(&id)?;
                (entry.engine == Some(engine))
                    .then_some(entry.draft.as_mut())
                    .flatten()
            }
        }
    }

    pub fn query_drafts(&self) -> impl Iterator<Item = (QueryKey, &QueryDraft)> {
        Engine::ALL
            .into_iter()
            .filter_map(|engine| {
                Some((
                    QueryKey::Console(engine),
                    self.queries[engine as usize].as_ref()?,
                ))
            })
            .chain(Engine::ALL.into_iter().filter_map(|engine| {
                Some((
                    QueryKey::History(engine),
                    self.history_queries[engine as usize].as_ref()?,
                ))
            }))
            .chain(self.query_files.entries.iter().filter_map(|(id, entry)| {
                Some((QueryKey::File(*id, entry.engine?), entry.draft.as_ref()?))
            }))
    }

    pub fn invalidate_query_results(&mut self) {
        let engine = self.draft.engine;
        self.query_draft_mut().invalidate();
        if let Some(draft) = &mut self.history_queries[engine as usize] {
            draft.invalidate();
        }
        for entry in self.query_files.entries.values_mut() {
            if entry.engine == Some(engine)
                && let Some(draft) = &mut entry.draft
            {
                draft.invalidate();
            }
        }
    }

    pub(super) fn dismiss_query_completions(&self, cx: &mut App) {
        for (_, draft) in self.query_drafts() {
            draft
                .editor
                .update(cx, |editor, cx| editor.dismiss_completion_overlay(cx));
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct FileStatus {
    dirty: bool,
    error: bool,
    missing: bool,
}

impl FileStatus {
    pub(super) fn with_missing(mut self, missing: bool) -> Self {
        self.missing = missing;
        self
    }

    pub(super) fn style_filename<T: Styled>(self, mut label: T, cx: &App) -> T {
        if self.missing {
            let ink = cx.theme().muted_foreground;
            let style = label.text_style();
            style.color = Some(ink);
            style.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                color: Some(ink),
            });
        }
        label
    }

    pub(super) fn label(self, mut name: String) -> String {
        if self.missing {
            name.push_str(", missing file");
        }
        if self.dirty {
            name.push_str(", unsaved");
        }
        if self.error {
            name.push_str(", query error");
        }
        name
    }

    pub(super) fn dots(self, cx: &App) -> impl Iterator<Item = Div> {
        let theme = cx.theme();
        let (_, error, _) = query_action_inks(theme.mode);
        [
            self.dirty.then_some(theme.primary),
            self.error.then_some(error),
        ]
        .into_iter()
        .flatten()
        .map(|color| div().size(px(6.)).flex_shrink_0().rounded_full().bg(color))
    }
}

pub(super) struct QueryDraft {
    pub(super) editor: Entity<EditorState>,
    pub(super) tab_focus: FocusHandle,
    _edits: Subscription,
    _position: Subscription,
    history_text: Option<String>,
    blank_console: bool,
    run: Run,
    run_started: Option<Instant>,
    run_elapsed: Option<Duration>,
    output_hidden: bool,
    output_wrap: bool,
    output_scroll: ScrollHandle,
    error_dismissed: bool,
    syntax_error: bool,
    syntax_check: Option<Task<()>>,
    output_focus: FocusHandle,
    save_status_focus: FocusHandle,
    next_run: u64,
    save: Save,
    file: file::QueryFile,
}

#[derive(Default)]
enum Run {
    #[default]
    Idle,
    Running {
        ticket: u64,
        statements: Vec<String>,
        _task: Task<()>,
    },
    Canceled,
    Denied(RunError),
    Results {
        items: Vec<Entity<ResultsView>>,
        active: usize,
    },
}

#[derive(Debug)]
enum RunError {
    Sql(statement::Error),
    LiveRead(ReadIssue),
    Policy {
        statement: Option<usize>,
        denial: policy::Denial,
    },
}

impl RunError {
    fn message(&self) -> SharedString {
        match self {
            Self::Sql(error) => error.message().into(),
            Self::LiveRead(error) => error.message().into(),
            Self::Policy { statement, denial } => match statement {
                Some(number) => format!("Statement {number}. {}", denial.message()).into(),
                None => denial.message().into(),
            },
        }
    }
}

fn prepare_plans(
    statements: &[String],
    mut authorize: impl FnMut(&str) -> Result<policy::ReadPlan, policy::Denial>,
) -> Result<Vec<policy::ReadPlan>, RunError> {
    let report_number = statements.len() > 1;
    statements
        .iter()
        .enumerate()
        .map(|(index, text)| {
            authorize(text).map_err(|denial| RunError::Policy {
                statement: report_number.then_some(index + 1),
                denial,
            })
        })
        .collect()
}

impl Run {
    fn accepts(&self, ticket: u64) -> bool {
        matches!(self, Self::Running { ticket: current, .. } if *current == ticket)
    }

    fn cancel(&mut self) {
        if matches!(self, Self::Running { .. }) {
            *self = Self::Canceled;
        }
    }
}

#[derive(Default)]
enum Save {
    #[default]
    Idle,
    Saving {
        _task: Task<()>,
    },
    Saved,
    Failed(&'static str),
}

impl Save {
    fn notice(&self, target: Target) -> Option<Notice> {
        let (state, detail) = match self {
            Self::Idle => return None,
            Self::Saving { .. } => (State::Loading, "Saving query draft…"),
            Self::Saved => (State::Complete, "Query draft saved."),
            Self::Failed(message) => (State::Failed, *message),
        };
        Some(Notice::new(state, target).detail(detail))
    }
}

impl QueryDraft {
    pub(super) fn cancel(&mut self) {
        let was_running = matches!(self.run, Run::Running { .. });
        self.run.cancel();
        if was_running {
            self.finish_timing();
        }
    }

    fn finish_timing(&mut self) {
        self.run_elapsed = self.run_started.take().map(|started| started.elapsed());
    }

    fn saved_text(&self, engine: Engine) -> &str {
        self.file
            .disk
            .as_ref()
            .and_then(|disk| disk.text().ok())
            .or(self.history_text.as_deref())
            .unwrap_or_else(|| {
                if self.blank_console {
                    ""
                } else {
                    engine.editor().2
                }
            })
    }

    pub(super) fn dirty(&self, engine: Engine, cx: &App) -> bool {
        !self.waiting_for_linked_file()
            && self.editor.read(cx).text().slice(..) != self.saved_text(engine)
    }

    pub(super) fn edit_stamp(&self) -> (EntityId, u64) {
        (self.editor.entity_id(), self.file.revision())
    }

    pub(super) fn running(&self) -> bool {
        matches!(self.run, Run::Running { .. })
    }

    pub(super) fn save_busy(&self) -> bool {
        self.file.busy() || matches!(self.save, Save::Saving { .. })
    }

    pub(super) fn file_status(&self, engine: Engine, cx: &App) -> FileStatus {
        FileStatus {
            dirty: self.dirty(engine, cx),
            error: self.syntax_error || matches!(self.run, Run::Denied(_)),
            missing: false,
        }
    }

    pub(super) fn discard_edits(&mut self, engine: Engine, window: &mut Window, cx: &mut App) {
        let text = self.saved_text(engine).to_owned();
        self.editor
            .update(cx, |editor, cx| editor.set_value(text, window, cx));
        self.file.edited();
        self.save = Save::Idle;
    }

    pub(super) fn close_tab(&mut self) {
        self.run = Run::Idle;
        self.file.cancel_open();
    }

    pub(super) fn invalidate(&mut self) {
        if matches!(self.run, Run::Running { .. }) {
            self.cancel();
        } else {
            self.run = Run::Idle;
        }
    }
}

impl Workbench {
    pub(super) fn query_source(&self, profile: usize, tab: Tab) -> Option<QuerySource> {
        Some(QuerySource {
            profile,
            key: self.profiles[profile].query_key(tab)?,
        })
    }

    pub(super) fn query_document(&self, source: QuerySource) -> Option<&QueryDraft> {
        self.profiles.get(source.profile)?.query_for(source.key)
    }

    pub(super) fn query_document_mut(&mut self, source: QuerySource) -> Option<&mut QueryDraft> {
        self.profiles
            .get_mut(source.profile)?
            .query_for_mut(source.key)
    }

    pub(super) fn query_file_locked(&self, path: &std::path::Path) -> bool {
        self.query_path_locked(path)
            || self
                .profiles
                .iter()
                .flat_map(WorkspaceProfile::query_drafts)
                .any(|(_, draft)| draft.file.is_deleting() && draft.file_path() == Some(path))
    }

    pub(super) fn new_query(
        index: usize,
        engine: Engine,
        live: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> QueryDraft {
        let mut draft = Self::build_query(
            index,
            QueryKey::Console(engine),
            if live {
                String::new()
            } else {
                engine.editor().2.into()
            },
            window,
            cx,
        );
        draft.blank_console = live;
        draft
    }

    pub(super) fn open_query_draft(
        index: usize,
        key: QueryKey,
        disk: DiskQuery,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> QueryDraft {
        let mut draft = Self::build_query(index, key, text, window, cx);
        draft.file.bind_disk(disk);
        let text = draft.editor.read(cx).text().clone();
        draft.syntax_check = schedule_syntax_check(index, key, draft.edit_stamp(), &text, cx);
        draft
    }

    fn build_query(
        index: usize,
        key: QueryKey,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> QueryDraft {
        let engine = key.engine();
        let (_, language, _) = engine.editor();
        let owner = cx.entity().downgrade();
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .tab_size(TabSize {
                    tab_size: QUERY_INDENT,
                    hard_tabs: false,
                })
                .default_value(text);
            assist::configure(engine, index, owner, &mut editor, cx);
            editor
        });
        let edits = cx.subscribe(&editor, move |view, editor, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(query) = view
                    .profiles
                    .get_mut(index)
                    .and_then(|profile| profile.query_for_mut(key))
                    .filter(|query| query.editor.entity_id() == editor.entity_id())
            {
                query.cancel();
                if matches!(query.run, Run::Denied(_)) {
                    query.run = Run::Idle;
                }
                query.error_dismissed = true;
                query.file.edited();
                query.syntax_error = false;
                let text = editor.read(cx).text();
                query.syntax_check =
                    schedule_syntax_check(index, key, query.edit_stamp(), text, cx);
                if !matches!(query.save, Save::Saving { .. }) {
                    query.save = Save::Idle;
                }
                cx.notify();
            }
        });
        let mut last_position = None;
        let position = cx.observe(&editor, move |_, editor, cx| {
            let editor = editor.read(cx);
            let current = (editor.cursor(), editor.selected_range());
            if last_position.as_ref() != Some(&current) {
                last_position = Some(current);
                cx.notify();
            }
        });
        QueryDraft {
            editor,
            tab_focus: cx.focus_handle(),
            _edits: edits,
            _position: position,
            history_text: None,
            blank_console: false,
            run: Run::Idle,
            run_started: None,
            run_elapsed: None,
            output_hidden: false,
            output_wrap: true,
            output_scroll: ScrollHandle::new(),
            error_dismissed: false,
            syntax_error: false,
            syntax_check: None,
            output_focus: cx.focus_handle(),
            save_status_focus: cx.focus_handle(),
            next_run: 0,
            save: Save::Idle,
            file: file::QueryFile::default(),
        }
    }

    fn review_selected_create(
        &mut self,
        source: QuerySource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &self.profiles[source.profile];
        let Some(draft) = self.query_document(source) else {
            return;
        };
        if !self.can_create_live(source.profile)
            || source.key.engine() != profile.draft.engine
            || draft.waiting_for_linked_file()
            || draft.file.busy()
            || matches!(draft.save, Save::Saving { .. })
        {
            return;
        }
        let editor = draft.editor.read(cx);
        let selection = editor.selected_text();
        if selection.len() == 0 {
            return;
        }
        if selection.len() > policy::MAX_QUERY_BYTES {
            window.show_toast(
                ToastMessage::error("Select one supported CREATE statement."),
                cx,
            );
            return;
        }
        let stamp = draft.edit_stamp();
        let plan = match crate::desktop::live_catalog::create_plan::CreatePlan::parse(
            profile.draft.engine,
            &selection.to_string(),
        ) {
            Ok(plan) => plan,
            Err(error) => {
                window.show_toast(ToastMessage::error(error.message()), cx);
                return;
            }
        };
        let view = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let _ = view.update(cx, |view, cx| {
                if view
                    .query_document(source)
                    .is_none_or(|draft| draft.edit_stamp() != stamp)
                {
                    return;
                }
                if let Err(message) = view.review_live_creation(
                    source.profile,
                    plan,
                    super::explorer::CreationSource::Query(source, stamp),
                    window,
                    cx,
                ) {
                    window.show_toast(ToastMessage::error(message), cx);
                }
            });
        });
    }

    fn run_query(&mut self, source: QuerySource, window: &mut Window, cx: &mut Context<Self>) {
        let profile = &self.profiles[source.profile];
        if self
            .query_document(source)
            .and_then(QueryDraft::file_path)
            .is_some_and(|path| self.query_file_locked(path))
        {
            return;
        }
        if profile.draft.live {
            if crate::desktop::demo::relational(profile.draft.engine) {
                self.run_live_read_or_create(source, window, cx);
            }
            return;
        }
        let profile = &mut self.profiles[source.profile];
        let Some(draft) = profile.query_for(source.key) else {
            return;
        };
        if profile.draft.live
            || profile.draft.engine != source.key.engine()
            || draft.waiting_for_linked_file()
            || draft.running()
            || matches!(draft.save, Save::Saving { .. })
            || draft.file.busy()
        {
            return;
        }
        let engine = profile.draft.engine;
        let sql = crate::desktop::demo::relational(engine);
        let editor = draft.editor.read(cx);
        let statements = if sql {
            selected_sql_statements(engine, editor.text(), editor.selected_range())
                .map_err(RunError::Sql)
        } else {
            let selection = editor.selected_text();
            let text = if selection.len() == 0 {
                editor.text().slice(..)
            } else {
                selection
            };
            if text.len() > policy::MAX_QUERY_BYTES {
                Err(RunError::Policy {
                    statement: None,
                    denial: policy::Denial::TooLarge,
                })
            } else {
                Ok(vec![text.to_string()])
            }
        };
        if matches!(&statements, Ok(statements) if statements.is_empty()) {
            return;
        }
        let started = Instant::now();
        let plan = statements.and_then(|statements| {
            let plans = prepare_plans(&statements, |text| {
                if sql {
                    policy::plan_catalog(
                        &profile.draft,
                        text,
                        profile.default_table_name(),
                        profile.rows_for(super::TableId::DEFAULT),
                        profile.tables[engine as usize]
                            .iter()
                            .map(|table| (table.name.as_str(), &table.rows)),
                    )
                } else {
                    policy::plan(&profile.draft, text).map(|plan| plan.with_sample(profile.rows()))
                }
            })?;
            Ok((plans, statements))
        });
        let draft = profile.query_for_mut(source.key).expect("Opened query");
        let editor = draft.editor.entity_id();
        draft.run_started = Some(started);
        draft.run_elapsed = None;
        draft.output_hidden = false;
        draft.error_dismissed = false;
        draft.output_scroll.set_offset(point(px(0.), px(0.)));
        match plan {
            Ok((plans, statements)) => {
                draft.next_run += 1;
                let ticket = draft.next_run;
                let timer = cx.background_executor().timer(DEMO_LATENCY);
                let task = cx.background_spawn(async move {
                    timer.await;
                    plans.into_iter().map(policy::ReadPlan::run).collect()
                });
                draft.run = Run::Running {
                    ticket,
                    statements,
                    _task: cx.spawn_in(window, async move |view, cx| {
                        let results = task.await;
                        let _ = view.update_in(cx, |view, window, cx| {
                            view.complete_query(source, editor, ticket, results, window, cx);
                        });
                    }),
                };
            }
            Err(error) => {
                draft.run = Run::Denied(error);
                draft.finish_timing();
            }
        }
        self.output_source = Some(source);
        cx.notify();
    }

    fn run_live_read_or_create(
        &mut self,
        source: QuerySource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = source.profile;
        let profile = &self.profiles[index];
        let engine = profile.draft.engine;
        let Some(draft) = self.query_document(source) else {
            return;
        };
        if source.key.engine() != engine
            || draft.waiting_for_linked_file()
            || draft.running()
            || draft.save_busy()
        {
            return;
        }
        let selected = draft.editor.read(cx).selected_text();
        if selected.len() == 0 {
            return;
        }
        if selected.len() > policy::MAX_QUERY_BYTES {
            window.show_toast(ToastMessage::error("Select up to 4 KiB of SQL."), cx);
            return;
        }
        let sql = selected.to_string();
        if profile.draft.allows_live_creation() && starts_with_create(engine, &sql) {
            self.review_selected_create(source, window, cx);
            return;
        }

        let Some(session) = profile.live_read_session() else {
            return;
        };
        let job = ReadJob::query(profile.draft.clone(), session, sql);
        let draft = self.query_document_mut(source).expect("Opened query");
        draft.run_started = Some(Instant::now());
        draft.run_elapsed = None;
        draft.output_hidden = false;
        draft.error_dismissed = false;
        draft.output_scroll.set_offset(point(px(0.), px(0.)));
        match job {
            Ok(job) => {
                draft.next_run += 1;
                let ticket = draft.next_run;
                let editor = draft.editor.entity_id();
                draft.run = Run::Running {
                    ticket,
                    statements: Vec::new(),
                    _task: cx.spawn_in(window, async move |view, cx| {
                        let result = job.finish().await;
                        let _ = view.update_in(cx, |view, _, cx| {
                            if !view.query_document(source).is_some_and(|draft| {
                                draft.editor.entity_id() == editor && draft.run.accepts(ticket)
                            }) {
                                return;
                            }
                            let run = match result {
                                Ok(result) => {
                                    let workbench = cx.entity().downgrade();
                                    Run::Results {
                                        items: vec![cx.new(|cx| {
                                            ResultsView::live(result, engine, workbench, cx)
                                        })],
                                        active: 0,
                                    }
                                }
                                Err(issue) => {
                                    if issue == ReadIssue::ChangedFile {
                                        view.profiles[index].mark_sqlite_file_changed();
                                    }
                                    Run::Denied(RunError::LiveRead(issue))
                                }
                            };
                            let draft = view.query_document_mut(source).expect("Running query");
                            draft.run = run;
                            draft.finish_timing();
                            cx.notify();
                        });
                    }),
                };
            }
            Err(issue) => {
                draft.run = Run::Denied(RunError::LiveRead(issue));
                draft.finish_timing();
            }
        }
        self.output_source = Some(source);
        cx.notify();
    }

    fn complete_query(
        &mut self,
        source: QuerySource,
        editor: EntityId,
        ticket: u64,
        results: Vec<policy::Results>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .query_document(source)
            .is_some_and(|draft| draft.editor.entity_id() == editor && draft.run.accepts(ticket))
        {
            return;
        }
        let workbench = cx.entity().downgrade();
        let items = results
            .into_iter()
            .map(|result| {
                cx.new(|cx| ResultsView::new(result, Owner::Query, workbench.clone(), cx))
            })
            .collect();
        let draft = self.query_document_mut(source).expect("Running query");
        let Run::Running { statements, .. } = &mut draft.run else {
            return;
        };
        let statements = std::mem::take(statements);
        draft.run = Run::Results { items, active: 0 };
        draft.finish_timing();
        self.profiles[source.profile]
            .query_history
            .record(source.key.engine(), statements);
        self.persist_history_change(window, cx);
    }

    pub(super) fn save_query(
        &mut self,
        source: QuerySource,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.save_query_impl(source, None, false, window, cx);
    }

    pub(super) fn save_query_on_close(
        &mut self,
        source: QuerySource,
        tabs: Vec<Tab>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.query_document_mut(source) {
            draft.cancel();
            self.save_query_impl(source, Some(tabs), false, window, cx);
        }
    }

    pub(super) fn save_query_for_quit(
        &mut self,
        source: QuerySource,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Receiver<bool>> {
        self.query_document_mut(source)?.cancel();
        self.save_query_impl(source, None, true, window, cx)
    }

    fn save_query_impl(
        &mut self,
        source: QuerySource,
        close_tabs: Option<Vec<Tab>>,
        quitting: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Receiver<bool>> {
        if self
            .query_document(source)?
            .file_path()
            .map_or(self.query_path_change.is_some(), |path| {
                self.query_file_locked(path)
            })
        {
            return None;
        }
        let index = source.profile;
        let engine = source.key.engine();
        let default_parent = self
            .session_store
            .as_ref()
            .and_then(super::session::Store::connection_parent);
        let profile = &mut self.profiles[index];
        let folder = profile.folder.clone();
        let provisioning = folder.is_none()
            && (profile.query_files.busy()
                || profile.query_drafts().any(|(_, draft)| draft.save_busy()));
        let profile_name = profile.draft.value(super::Field::Name).to_owned();
        let draft = profile.query_for_mut(source.key)?;
        if draft.waiting_for_linked_file()
            || draft.running()
            || matches!(draft.save, Save::Saving { .. })
            || draft.file.busy()
        {
            return None;
        }
        let editor_id = draft.editor.entity_id();
        let text = draft.editor.read(cx).text();
        if text.len() > MAX_FILE_BYTES {
            draft.save = Save::Failed("Query files are limited to 1 MiB.");
            cx.notify();
            return None;
        }
        let snapshot = text.to_string();
        let disk = draft.file.disk.clone();
        let previous = disk.clone();
        let suggested_name = draft.file_label(engine).to_owned();
        if disk.is_none() && provisioning {
            return None;
        }
        draft.file.clear_status();
        let (send, receive) = unbounded();
        draft.save = Save::Saving {
            _task: cx.spawn_in(window, async move |view, cx| {
                let (outcome, provisioned) = cx.background_executor().spawn(async move {
                    if let Some(disk) = disk {
                        return (disk.save(snapshot).map_err(save_error), None);
                    }
                    let unavailable = "Could not open the connection’s query folder. Check the disk and folder permissions.";
                    let Some(folder) = folder.map(Ok).or_else(|| {
                        default_parent.map(|parent| create_default_folder(&parent, &profile_name))
                    }).and_then(Result::ok) else {
                        return (Err(unavailable), None);
                    };
                    let result = folder.query_dir().map_err(|_| unavailable).and_then(|dir| {
                        file::DiskQuery::save_in_folder(&dir, &suggested_name, snapshot).map_err(save_error)
                    });
                    (result, Some(folder))
                }).await;
                let _ = view.update_in(cx, |view, window, cx| {
                    let history_changed = if let (Some(previous), Ok(saved)) = (&previous, &outcome) {
                        view.track_query_save(previous, saved)
                    } else {
                        false
                    };
                    let profile = &mut view.profiles[index];
                    let mut path_changed = profile.folder.is_none() && provisioned.is_some();
                    let mut saved = false;
                    if let Some(draft) = profile.query_for_mut(source.key)
                        .filter(|draft| draft.editor.entity_id() == editor_id)
                    {
                        draft.save = match outcome {
                            Ok(disk) => {
                                saved = true;
                                path_changed |= draft.file_path() != Some(disk.path.as_path());
                                draft.file.bind_disk(disk);
                                Save::Saved
                            }
                            Err(message) => {
                                if quitting {
                                    window.show_toast(ToastMessage::error(message), cx);
                                }
                                Save::Failed(message)
                            }
                        };
                        cx.notify();
                    }
                    if let Some(folder) = provisioned {
                        profile.folder.get_or_insert(folder);
                    }
                    if path_changed || history_changed {
                        view.persist_session(window, cx);
                    }
                    if path_changed {
                        view.refresh_query_files(index, true, window, cx);
                    }
                    if saved
                        && view.profiles[index].draft.engine == engine
                        && let Some(tabs) = close_tabs
                    {
                        view.close_tab_set(index, &tabs, window, cx);
                    }
                    let _ = send.try_send(saved);
                });
            }),
        };
        cx.notify();
        Some(receive)
    }

    pub(super) fn query(
        &self,
        source: QuerySource,
        profile: &WorkspaceProfile,
        in_split: bool,
        cx: &Context<Self>,
    ) -> Div {
        let Some(draft) = profile.query_for(source.key) else {
            return pane();
        };
        let index = source.profile;
        let engine = source.key.engine();
        let sql = crate::desktop::demo::relational(engine);
        let running = draft.running();
        let saving = matches!(draft.save, Save::Saving { .. });
        let path_locked = draft
            .file_path()
            .is_some_and(|path| self.query_file_locked(path));
        let opening = draft.file.busy() || path_locked;
        let waiting_for_file = draft.waiting_for_linked_file();
        let live_relational = profile.draft.live && sql;
        let can_run =
            (!profile.draft.live || profile.can_read_live() || self.can_create_live(index))
                && !(running || saving || opening || waiting_for_file)
                && (!sql || !draft.editor.read(cx).selected_range().is_empty());
        let (run_ink, stop_ink, disabled_ink) = query_action_inks(cx.theme().mode);
        let run_icon = Icon::default().path(QUERY_RUN_ICON).text_color(if can_run {
            run_ink
        } else {
            disabled_ink
        });
        let stop_icon = Icon::default()
            .path(QUERY_STOP_ICON)
            .text_color(if running { stop_ink } else { disabled_ink });
        let fixture = catalog::fixture(engine);
        let scope = profile.draft.catalog_scope;
        let scope_label = if profile.draft.live {
            div()
                .truncate()
                .child(if live_relational && !profile.can_read_live() {
                    "Connect to run SQL"
                } else if live_relational && draft.editor.read(cx).selected_range().is_empty() {
                    "Select SQL to run"
                } else if live_relational && profile.draft.allows_live_creation() {
                    "Select a read-only query or reviewed CREATE"
                } else if live_relational {
                    "Read-only query"
                } else if profile.draft.allows_live_creation() {
                    "Review a selected CREATE"
                } else {
                    "Local script · browse in Explorer"
                })
        } else if scope.includes_default() {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(format!("{}:", fixture.singular))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(fixture.default_scope()),
                )
        } else {
            div().truncate().child(scope.summary(&fixture))
        };
        pane().flex_1().child(
            pane()
                .id("query-workspace")
                .track_focus(&self.query_area_focus)
                .tab_stop(false)
                .key_context("DataStudioQuery")
                .on_action(cx.listener(move |view, _: &RunQuery, window, cx| {
                    view.run_query(source, window, cx);
                }))
                .on_action(cx.listener(move |view, _: &SaveQuery, window, cx| {
                    view.save_query(source, window, cx);
                }))
                .when(sql, |pane| {
                    pane.on_action(cx.listener(move |view, _: &ExportSqlFile, window, cx| {
                        view.export_sql_file(source, window, cx);
                    }))
                })
                .flex_1()
                .child(
                    toolbar(cx)
                        .border_b_1()
                        .min_h(px(34.))
                        .px_2()
                        .py_0()
                        .gap_1()
                        .child(
                            icon_button("run-query", run_icon, "Run")
                                .with_size(px(26.))
                                .when(can_run, |button| {
                                    hover_hint(
                                        button,
                                        if live_relational {
                                            "Run the highlighted SQL"
                                        } else if profile.draft.live {
                                            "Review one selected CREATE"
                                        } else if sql {
                                            "Run the highlighted SQL"
                                        } else {
                                            "Run selected text or the whole demo query"
                                        },
                                        Some((&RunQuery, "DataStudioQuery")),
                                    )
                                })
                                .track_focus(&self.results_focus)
                                .disabled(!can_run)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.run_query(source, window, cx)
                                })),
                        )
                        .child(
                            icon_button("cancel-query", stop_icon, "Stop")
                                .with_size(px(26.))
                                .when(running, |button| hover_hint(button, "Stop query", None))
                                .disabled(!running)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if let Some(draft) = view.query_document_mut(source) {
                                        draft.cancel();
                                    }
                                    view.focus_after_results_action(window, cx);
                                    cx.notify();
                                })),
                        )
                        .child(div().h(px(16.)).w(px(1.)).mx_1().bg(cx.theme().border))
                        .child(file::open_button(
                            index,
                            sql,
                            running || saving || opening,
                            cx,
                        ))
                        .child(
                            icon_button("save-query", IconName::Save, "Save query file")
                                .primary()
                                .size(px(26.))
                                .disabled(running || saving || opening || waiting_for_file)
                                .when(!(running || saving), |button| {
                                    hover_hint(
                                        button,
                                        "Save query file",
                                        Some((&SaveQuery, "DataStudioQuery")),
                                    )
                                })
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.save_query(source, window, cx)
                                })),
                        )
                        .when(sql, |toolbar| {
                            toolbar.child(file::export_button(
                                source,
                                saving || opening || waiting_for_file,
                                cx,
                            ))
                        })
                        .child(
                            icon_button("copy-query", IconName::Copy, "Copy query")
                                .size(px(26.))
                                .disabled(waiting_for_file)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    if let Some(draft) = view.query_document(source) {
                                        let text = draft.editor.read(cx).value().to_string();
                                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                                    }
                                })),
                        )
                        .child(
                            hover_hint(
                                icon_button("query-history", IconName::Clock, "Query History"),
                                "Query History for this connection",
                                None,
                            )
                            .size(px(26.))
                            .on_click(
                                cx.listener(move |view, _, _, cx| {
                                    view.show_query_history(index, cx)
                                }),
                            ),
                        )
                        .when(!profile.draft.live, |toolbar| {
                            toolbar.child(
                                hover_hint(
                                    icon_button(
                                        "query-converter",
                                        IconName::ArrowLeftRight,
                                        "Convert query",
                                    ),
                                    "Convert query",
                                    None,
                                )
                                .size(px(26.))
                                .disabled(waiting_for_file)
                                .on_click(cx.listener(
                                    move |view, _, window, cx| {
                                        view.open_tool_for_query(
                                            index,
                                            Action::Convert,
                                            Some(source.key),
                                            window,
                                            cx,
                                        )
                                    },
                                )),
                            )
                        })
                        .child(div().flex_1())
                        .child(
                            scope_label
                                .max_w(px(180.))
                                .min_w_0()
                                .text_size(px(12.))
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .child(
                    div()
                        .min_h(px(64.))
                        .min_w_0()
                        .flex_1()
                        .bg(cx.theme().background)
                        .overflow_hidden()
                        .when_else(
                            waiting_for_file,
                            |pane| {
                                pane.child(file::linked_query_placeholder(
                                    index,
                                    draft,
                                    path_locked,
                                    cx,
                                ))
                            },
                            |pane| {
                                pane.child(caret::query_editor(
                                    &draft.editor,
                                    in_split,
                                    path_locked,
                                ))
                            },
                        ),
                )
                .children(self.query_error_banner(source, cx)),
        )
    }

    fn focus_after_results_action(&self, window: &mut Window, cx: &mut App) {
        if window.last_input_was_keyboard() {
            self.results_focus.focus(window, cx);
        } else {
            self.query_area_focus.focus(window, cx);
        }
    }
}

fn selected_sql_statements(
    engine: Engine,
    text: &Rope,
    selection: Range<usize>,
) -> Result<Vec<String>, statement::Error> {
    if selection.len() > policy::MAX_QUERY_BYTES {
        return Err(statement::Error::SelectionTooLarge);
    }
    statement::split(engine, &text.slice(selection).to_string())
}

fn starts_with_create(engine: Engine, source: &str) -> bool {
    statement::split(engine, source).is_ok_and(|statements| {
        statements
            .first()
            .and_then(|sql| sql.split_ascii_whitespace().next())
            .is_some_and(|word| word.eq_ignore_ascii_case("CREATE"))
    })
}

fn schedule_syntax_check(
    index: usize,
    key: QueryKey,
    stamp: (EntityId, u64),
    text: &Rope,
    cx: &Context<Workbench>,
) -> Option<Task<()>> {
    let engine = key.engine();
    if engine == Engine::Redis || text.len() > MAX_SYNTAX_BYTES {
        return None;
    }
    let text = text.clone();
    Some(cx.spawn(async move |view, cx| {
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
        let error = cx
            .background_executor()
            .spawn(async move { syntax_error(engine, &text) })
            .await;
        let _ = view.update(cx, |view, cx| {
            if let Some(query) = view.profiles[index]
                .query_for_mut(key)
                .filter(|query| query.edit_stamp() == stamp)
            {
                query.syntax_error = error;
                cx.notify();
            }
        });
    }))
}

fn syntax_error(engine: Engine, text: &Rope) -> bool {
    if engine == Engine::Redis || text.len() > MAX_SYNTAX_BYTES || text == engine.editor().2 {
        return false;
    }
    let mut grammar = SyntaxHighlighter::new(engine.editor().1);
    let grammar_error = grammar.update(None, text, Some(Duration::from_millis(20)))
        && grammar
            .tree()
            .is_some_and(|tree| tree.root_node().has_error());
    if !grammar_error || engine != Engine::SqlServer {
        return grammar_error;
    }
    let sql = text.to_string();
    if crate::desktop::demo::is_demo_select(&sql, engine) {
        return false;
    }

    // The highlighter's grammar can reject valid T-SQL declarations. Validate
    // each supported CREATE independently for the file's syntax indicator.
    !statement::split(engine, &sql).is_ok_and(|statements| {
        !statements.is_empty()
            && statements.iter().all(|sql| {
                crate::desktop::live_catalog::create_plan::CreatePlan::parse(engine, sql).is_ok()
            })
    })
}

fn save_error(error: io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::AlreadyExists => "That file already exists. Choose a new name.",
        io::ErrorKind::InvalidData | io::ErrorKind::NotFound => {
            "The file changed or moved on disk. Reopen it before saving."
        }
        io::ErrorKind::FileTooLarge => "Query files are limited to 1 MiB.",
        _ => "Could not save the query file. Check the folder and file permissions.",
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Engine, FileStatus, Rope, Run, RunError, file::DiskQuery, policy, prepare_plans,
        selected_sql_statements, starts_with_create, syntax_error,
    };
    use crate::desktop::profile::{Environment, ProfileDraft};
    use gpui_kit::Task;
    use std::{fs, io, time::SystemTime};

    #[test]
    fn sqlite_create_routes_only_a_leading_create_after_comments() {
        assert!(starts_with_create(
            Engine::Sqlite,
            "-- reviewed\nCREATE/* object */ TABLE t (id INT);"
        ));
        assert!(!starts_with_create(
            Engine::Sqlite,
            "-- CREATE TABLE\nSELECT 'CREATE';"
        ));
        assert!(!starts_with_create(
            Engine::Sqlite,
            "WITH x AS (SELECT 1) SELECT * FROM x;"
        ));
    }

    #[test]
    fn run_executes_selected_reads_and_select_all_executes_every_statement() {
        let first = "SELECT id FROM customers LIMIT 1;";
        let text = format!("{first}\nSELECT name FROM customers LIMIT 2;");
        let rope = Rope::from(text.as_str());
        let profile = ProfileDraft::default();
        let run = |selection| {
            let statements = selected_sql_statements(profile.engine, &rope, selection).unwrap();
            prepare_plans(&statements, |text| policy::plan(&profile, text))
                .unwrap()
                .into_iter()
                .map(|plan| {
                    let result = plan.run();
                    (result.columns()[0].name.to_string(), result.len())
                })
                .collect::<Vec<_>>()
        };
        assert!(run(2..2).is_empty());
        assert_eq!(run(0..first.len()), [("id".to_owned(), 1)]);
        assert_eq!(
            run(0..rope.len()),
            [("id".to_owned(), 1), ("name".to_owned(), 2)],
        );
    }

    #[test]
    fn an_unsupported_batch_never_returns_partial_read_plans() {
        let mut profile = ProfileDraft::default();
        profile.session.environment = Environment::Production;
        let text = "SELECT id FROM customers;\nUPDATE customers SET name = 'synthetic';\nSELECT name FROM customers;";
        let rope = Rope::from(text);
        let all = selected_sql_statements(profile.engine, &rope, 0..rope.len()).unwrap();
        let error = prepare_plans(&all, |sql| policy::plan(&profile, sql)).unwrap_err();
        assert!(matches!(
            error,
            RunError::Policy {
                statement: Some(2),
                denial: policy::Denial::ReadOnly
            },
        ));
        let last = text.rfind("SELECT").unwrap();
        let current = selected_sql_statements(profile.engine, &rope, last..rope.len()).unwrap();
        assert_eq!(current, ["SELECT name FROM customers;"]);
        assert!(prepare_plans(&current, |sql| policy::plan(&profile, sql)).is_ok());
    }

    #[test]
    fn run_selection_accepts_only_the_active_utf8_slice() {
        use super::statement::Error;

        let prefix = format!("-- Résumé 月\n{}\n", " ".repeat(policy::MAX_QUERY_BYTES));
        let selected = "SELECT id FROM customers;\nSELECT name FROM customers LIMIT 2";
        let text = format!("{prefix}{selected};\nSELECT email FROM customers;");
        let rope = Rope::from(text.as_str());
        let run = |selection| selected_sql_statements(Engine::Postgres, &rope, selection);
        assert_eq!(
            run(prefix.len()..prefix.len() + selected.len()).unwrap(),
            [
                "SELECT id FROM customers;",
                "SELECT name FROM customers LIMIT 2"
            ]
        );
        assert!(run(prefix.len()..prefix.len()).unwrap().is_empty());
        assert!(run(0..prefix.find('\n').unwrap()).unwrap().is_empty());
        assert_eq!(run(0..rope.len()), Err(Error::SelectionTooLarge));
    }

    #[test]
    fn run_selection_does_not_expand_fragments_or_publish_partially_denied_batches() {
        let text = "SELECT id FROM customers;\nSELECT unavailable_column FROM customers;\nSELECT name FROM customers;";
        let rope = Rope::from(text);
        let profile = ProfileDraft::default();
        let run = |selection| {
            let statements = selected_sql_statements(profile.engine, &rope, selection).unwrap();
            prepare_plans(&statements, |sql| policy::plan(&profile, sql))
        };
        assert!(matches!(
            run(0.."SELECT id".len()),
            Err(RunError::Policy {
                statement: None,
                ..
            })
        ));
        assert!(matches!(
            run(0..text.rfind("SELECT").unwrap()),
            Err(RunError::Policy {
                statement: Some(2),
                ..
            })
        ));
    }

    #[test]
    fn bundled_grammars_match_the_demo_editors() {
        use gpui_kit::component::highlighter::LanguageRegistry;

        let registry = LanguageRegistry::singleton();
        for engine in Engine::ALL {
            let (_, language, _) = engine.editor();
            let highlighted = registry
                .language(language)
                .is_some_and(|grammar| grammar.has_grammar());
            assert_eq!(highlighted, engine != Engine::Redis, "{}", engine.name());
        }
    }

    #[test]
    fn query_status_detects_syntax_without_running_the_query() {
        for engine in [
            Engine::Postgres,
            Engine::SqlServer,
            Engine::Mysql,
            Engine::Sqlite,
        ] {
            assert!(syntax_error(
                engine,
                &Rope::from("SELECT ( FROM customers;")
            ));
            assert!(!syntax_error(
                engine,
                &Rope::from("SELECT name FROM customers;")
            ));
        }
        assert!(!syntax_error(
            Engine::SqlServer,
            &Rope::from("SELECT TOP (3) [email] FROM [customers];")
        ));
        assert!(syntax_error(Engine::Mongo, &Rope::from(r#"{"limit": }"#)));
        assert!(!syntax_error(Engine::Mongo, &Rope::from(r#"{"limit": 1}"#)));
        assert!(!syntax_error(
            Engine::Redis,
            &Rope::from("GET demo:greeting")
        ));
    }

    #[test]
    fn sql_server_reviewable_create_file_has_no_false_syntax_error() {
        let table = "CREATE TABLE [dbo].[kiri_ui_orders] (\n    [id] INT NOT NULL PRIMARY KEY,\n    [customer_name] NVARCHAR(80) NULL\n);";
        let view = "CREATE VIEW [dbo].[kiri_ui_order_summary] AS\nSELECT [id], [customer_name] FROM [dbo].[kiri_ui_orders];";
        let file = Rope::from(format!("{table}\n\n{view}\n").as_str());
        assert!(!syntax_error(Engine::SqlServer, &file));
        let broken = Rope::from(format!("{table}\n\n{view}\nSELECT ( FROM orders;").as_str());
        assert!(syntax_error(Engine::SqlServer, &broken));
    }

    #[test]
    fn query_status_labels_include_both_unsaved_and_error_states() {
        for (dirty, error, label) in [
            (false, false, "query.sql"),
            (true, false, "query.sql, unsaved"),
            (false, true, "query.sql, query error"),
            (true, true, "query.sql, unsaved, query error"),
        ] {
            assert_eq!(
                FileStatus {
                    dirty,
                    error,
                    missing: false
                }
                .label("query.sql".into()),
                label
            );
        }
        assert_eq!(
            FileStatus::default()
                .with_missing(true)
                .label("query.sql".into()),
            "query.sql, missing file"
        );
    }

    #[test]
    fn canceled_and_replaced_runs_discard_late_results() {
        let mut run = Run::Running {
            ticket: 1,
            statements: Vec::new(),
            _task: Task::ready(()),
        };
        assert!(run.accepts(1));
        run.cancel();
        assert!(matches!(run, Run::Canceled));
        assert!(!run.accepts(1));
        run = Run::Running {
            ticket: 2,
            statements: Vec::new(),
            _task: Task::ready(()),
        };
        assert!(!run.accepts(1));
        assert!(run.accepts(2));
    }

    #[test]
    fn file_save_is_exact_and_does_not_replace_an_existing_file() {
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder =
            std::env::temp_dir().join(format!("datastudio-query-{}-{stamp}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let path = folder.join("sample.sql");
        DiskQuery::save_new(path.clone(), "SELECT '文';\n".into()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "SELECT '文';\n");
        let error = DiskQuery::save_new(path.clone(), "DELETE".into())
            .err()
            .unwrap();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&path).unwrap(), "SELECT '文';\n");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
    }
}
