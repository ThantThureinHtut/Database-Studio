mod caret;
mod create;
mod diagnostics;
mod file;
mod highlighting;
mod history;
mod mutation;
mod output;
mod preview;
mod statement;
pub(super) use diagnostics::{NextProblem, PreviousProblem};
pub(super) use file::{
    DiskQuery, LoadedQuery, QueryPath, QueryPathStamp, QueryReadError, TrashIdentity, TrashedQuery,
    check_extension, read_query_file, reveal_in_finder, write_connection_file, write_private_file,
};
pub(in crate::desktop) use file::{ExportSqlFile, ImportSqlFile, OpenQueryFile, ReloadQueryFile};
pub(super) use history::QueryHistory;
pub(in crate::desktop) use output::ToggleDatabaseOutput;
pub(super) use output::ToggleOutputWrap;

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

#[derive(Default)]
pub(in crate::desktop::workbench) struct CompletionColumns {
    pub names: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    pub joins: Vec<(String, String, String, String, String)>,
}

actions!(datastudio_query, [RunQuery, PreviewQuery, SaveQuery]);

pub(in crate::desktop) fn init(cx: &mut App) {
    output::init(cx);
    diagnostics::init(cx);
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
                "cmd-shift-e"
            } else {
                "ctrl-shift-e"
            },
            PreviewQuery,
            Some("DataStudioQuery"),
        ),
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
    warning: bool,
    problems: usize,
    missing: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum FileIndicator {
    Error,
    Warning,
    Unsaved,
}

impl FileStatus {
    fn indicator(self) -> Option<FileIndicator> {
        if self.error {
            Some(FileIndicator::Error)
        } else if self.warning || self.missing {
            Some(FileIndicator::Warning)
        } else if self.dirty {
            Some(FileIndicator::Unsaved)
        } else {
            None
        }
    }

    pub(super) fn with_missing(mut self, missing: bool) -> Self {
        self.missing = missing;
        self
    }

    pub(super) fn style_filename<T: Styled>(self, mut label: T, cx: &App) -> T {
        let color = self.color(cx);
        if self.missing || color.is_some() {
            let style = label.text_style();
            style.color = color;
            if self.missing {
                style.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.),
                    color,
                });
            }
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
        if self.warning {
            name.push_str(", query warning");
        }
        name
    }

    fn color(self, cx: &App) -> Option<Hsla> {
        let theme = cx.theme();
        Some(match self.indicator()? {
            FileIndicator::Error => theme.danger,
            FileIndicator::Warning => theme.warning,
            FileIndicator::Unsaved => theme.success,
        })
    }

    pub(super) fn problem_badge(self, cx: &App) -> Option<Div> {
        if self.problems == 0 {
            return None;
        }
        Some(
            div()
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(self.color(cx)?)
                .child(self.problems.to_string()),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Destination {
    pub database: String,
    pub schema: String,
    pub session: u64,
}

pub(super) struct QueryDraft {
    pub(super) destination: Option<Destination>,
    pub(super) destination_revision: u64,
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
    problem: Option<diagnostics::Severity>,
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
        log: output::OutputLog,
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
    pub(super) fn has_output(&self) -> bool {
        !matches!(self.run, Run::Idle)
    }

    pub(super) fn output_is_visible(&self) -> bool {
        !self.output_hidden && self.has_output()
    }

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
            error: self.problem == Some(diagnostics::Severity::Error)
                || matches!(self.run, Run::Denied(_)),
            warning: self.problem == Some(diagnostics::Severity::Warning),
            problems: self
                .editor
                .read(cx)
                .diagnostics()
                .map_or(0, |set| set.len()),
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
        let blank_sql = language == "sql" && text.is_empty();
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .tab_size(TabSize {
                    tab_size: QUERY_INDENT,
                    hard_tabs: false,
                })
                .default_value(text);
            if blank_sql {
                highlighting::install(&mut editor);
            }
            diagnostics::decorate_editor(&mut editor, cx);
            assist::configure(key, index, owner, &mut editor, cx);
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
                query.problem = None;
                editor.update(cx, |editor, cx| {
                    editor.clear_diagnostic_popover(cx);
                    if editor.text().len() == 0
                        && let Some(diagnostics) = editor.diagnostics_mut()
                    {
                        diagnostics.clear();
                    }
                });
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
        let file = file::QueryFile::default();
        let syntax_check = schedule_syntax_check(
            index,
            key,
            (editor.entity_id(), file.revision()),
            editor.read(cx).text(),
            cx,
        );
        QueryDraft {
            destination: None,
            destination_revision: 0,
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
            problem: None,
            syntax_check,
            output_focus: cx.focus_handle(),
            save_status_focus: cx.focus_handle(),
            next_run: 0,
            save: Save::Idle,
            file,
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
        let revision = draft.destination_revision;
        let generation = profile.assistant_generation();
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
                if view.query_document(source).is_none_or(|draft| {
                    draft.edit_stamp() != stamp || draft.destination_revision != revision
                }) || view.profiles[source.profile].assistant_generation() != generation
                {
                    return;
                }
                if let Err(message) = view.review_live_creation(
                    source.profile,
                    plan,
                    super::explorer::CreationSource::Query(source, stamp, revision),
                    window,
                    cx,
                ) {
                    window.show_toast(ToastMessage::error(message), cx);
                }
            });
        });
    }

    fn run_query(&mut self, source: QuerySource, window: &mut Window, cx: &mut Context<Self>) {
        let output_hidden = self.output_hidden_on_run(source);
        let profile = &self.profiles[source.profile];
        let engine = profile.draft.engine;
        let Some(draft) = self.query_document(source) else {
            return;
        };
        if source.key.engine() != engine
            || draft.waiting_for_linked_file()
            || draft.running()
            || draft.save_busy()
            || draft
                .file_path()
                .is_some_and(|path| self.query_file_locked(path))
        {
            return;
        }
        if crate::desktop::demo::relational(engine) {
            let editor = draft.editor.read(cx);
            let selection = editor.selected_range();
            if selection.is_empty() {
                window.show_toast(ToastMessage::info("Select SQL to run."), cx);
                return;
            }
            // The live and demo paths already reject oversized selections.
            if selection.len() <= policy::MAX_QUERY_BYTES
                && let Err(error) = diagnostics::check_before_run(
                    engine,
                    editor.text(),
                    selection,
                    editor.diagnostics(),
                )
            {
                window.show_toast(ToastMessage::error(error.message()), cx);
                return;
            }
        }
        if !profile.draft.live && crate::desktop::demo::relational(engine) {
            let selection = draft.editor.read(cx).selected_text();
            if selection.len() <= policy::MAX_QUERY_BYTES {
                let sql = selection.to_string();
                if starts_with_create(engine, &sql) {
                    if let Err(message) = self.review_demo_table(source, &sql, window, cx) {
                        window.show_toast(ToastMessage::error(message), cx);
                    }
                    return;
                }
            }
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
        draft.output_hidden = output_hidden;
        draft.error_dismissed = false;
        draft.output_scroll.set_offset(point(px(0.), px(0.)));
        match plan {
            Ok((plans, statements)) => {
                draft.next_run += 1;
                let ticket = draft.next_run;
                let task = cx.background_spawn(async move {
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
        self.select_output_for_run(source);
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
        if crate::desktop::live_catalog::server_select::mutation::candidate(&sql) {
            self.review_sql_change(source, sql, true, window, cx);
            return;
        }
        if profile.draft.allows_live_creation() && starts_with_create(engine, &sql) {
            self.review_selected_create(source, window, cx);
            return;
        }

        let Some(session) = profile.live_read_session() else {
            return;
        };
        let Ok(target) = profile.query_target(source.key) else {
            window.show_toast(
                ToastMessage::warning("Choose an available database and schema for this tab."),
                cx,
            );
            return;
        };
        let job = ReadJob::query(target, session, sql);
        let output_hidden = self.output_hidden_on_run(source);
        let draft = self.query_document_mut(source).expect("Opened query");
        draft.run_started = Some(Instant::now());
        draft.run_elapsed = None;
        draft.output_hidden = output_hidden;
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
                                            ResultsView::live(
                                                result,
                                                engine,
                                                workbench,
                                                view.preferences.grid,
                                                cx,
                                            )
                                        })],
                                        active: 0,
                                        log: output::OutputLog::new(&[]),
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
        self.select_output_for_run(source);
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
                cx.new(|cx| {
                    ResultsView::new(
                        result,
                        Owner::Query,
                        workbench.clone(),
                        self.preferences.grid,
                        cx,
                    )
                })
            })
            .collect();
        let draft = self.query_document_mut(source).expect("Running query");
        let Run::Running { statements, .. } = &mut draft.run else {
            return;
        };
        let statements = std::mem::take(statements);
        let log = if crate::desktop::demo::relational(source.key.engine()) {
            output::OutputLog::new(&statements)
        } else {
            output::OutputLog::new(&[])
        };
        draft.run = Run::Results {
            items,
            active: 0,
            log,
        };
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
        let editor = draft.editor.read(cx);
        let selection = editor.selected_range();
        let syntax_blocked = sql
            && editor
                .diagnostics()
                .and_then(|set| diagnostics::selected_error(set, selection.clone()))
                .is_some();
        let can_run =
            (!profile.draft.live || profile.can_read_live() || self.can_create_live(index))
                && !(running || saving || opening || waiting_for_file)
                && (!sql || !selection.is_empty())
                && !syntax_blocked;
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
                } else if live_relational && profile.draft.allows_sql_changes() {
                    "Review SQL changes"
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
                    pane.on_action(cx.listener(move |view, _: &PreviewQuery, window,cx| view.preview_query(source,window,cx))).on_action(cx.listener(move |view, _: &ExportSqlFile, window, cx| {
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
                            icon_button(
                                "run-query",
                                run_icon,
                                if syntax_blocked {
                                    "Run unavailable. Fix the highlighted SQL error."
                                } else {
                                    "Run"
                                },
                            )
                            .with_size(px(26.))
                            .when(can_run || syntax_blocked, |button| {
                                hover_hint(
                                    button,
                                    if syntax_blocked {
                                        "Fix the highlighted SQL error before running"
                                    } else if live_relational {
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
                            .on_click(cx.listener(
                                move |view, _, window, cx| view.run_query(source, window, cx),
                            )),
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
                        .when(sql,|toolbar|toolbar.child(
                            hover_hint(crate::desktop::chrome::command("preview-sql",IconName::ScanEye,"Preview SQL").ghost().h(px(26.)),
                            "Explain the selection or the whole editor without running it",Some((&PreviewQuery,"DataStudioQuery")))
                            .disabled(waiting_for_file || draft.file.busy()).on_click(cx.listener(move |v,_,w,cx|v.preview_query(source,w,cx))))
                            .child(hover_hint(icon_button("query-diagram",IconName::Link2,"ER diagram"),"Open the relationship diagram",None)
                                .size(px(26.)).on_click(cx.listener(move|v,_,w,cx|v.open_tool_for_query(index,Action::Relationships,Some(source.key),w,cx)))))
                        .when(sql && !profile.draft.live,|bar|bar.child(preview::examples_button(source,cx)))
                        .child(file::open_button(
                            index,
                            sql,
                            running || saving || opening,
                            cx,
                        ))
                        .child(
                            icon_button("save-query", IconName::Save, "Save query file")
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
                        .when_else(live_relational && crate::desktop::live_catalog::location::network_sql(engine) && profile.can_read_live(),
                        |bar|bar.child(crate::desktop::chrome::command("query-destination",IconName::Database,profile.destination_label(source.key))
                            .ghost().h(px(26.)).max_w(px(330.)).min_w_0().disabled(running||self.live_creation_pending(Some(index)))
                            .child(Icon::new(IconName::ChevronDown).size(px(12.)))
                            .on_click(cx.listener(move|v,_,w,cx|v.choose_destination(source,w,cx)))),
                        |bar|bar.child(
                            scope_label
                                .max_w(px(180.))
                                .min_w_0()
                                .text_size(px(12.))
                                .text_color(cx.theme().muted_foreground),
                        )),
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
                                    if sql {
                                        self.preferences.editor
                                    } else {
                                        Default::default()
                                    },
                                    self.preferences.appearance,
                                    self.preferences.sql_theme.filter(|_| sql),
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

fn needs_syntax_check(engine: Engine, text: &Rope) -> bool {
    engine != Engine::Redis && (1..=MAX_SYNTAX_BYTES).contains(&text.len())
}

fn schedule_syntax_check(
    index: usize,
    key: QueryKey,
    stamp: (EntityId, u64),
    text: &Rope,
    cx: &Context<Workbench>,
) -> Option<Task<()>> {
    let engine = key.engine();
    if !needs_syntax_check(engine, text) {
        return None;
    }
    let text = text.clone();
    Some(cx.spawn(async move |view, cx| {
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
        let problems = cx
            .background_executor()
            .spawn(async move { diagnostics::check(engine, &text) })
            .await;
        let _ = view.update(cx, |view, cx| {
            if let Some(query) = view
                .profiles
                .get_mut(index)
                .and_then(|profile| profile.query_for_mut(key))
                .filter(|query| query.edit_stamp() == stamp)
            {
                if problems.is_empty()
                    && query.problem.is_none()
                    && query
                        .editor
                        .read(cx)
                        .diagnostics()
                        .is_none_or(|set| set.is_empty())
                {
                    return;
                }
                query.problem = problems.iter().map(|problem| problem.severity).max();
                query.editor.update(cx, |editor, cx| {
                    if let Some(diagnostics) = editor.diagnostics_mut() {
                        diagnostics.clear();
                        diagnostics.extend(problems.into_iter().map(|problem| problem.diagnostic));
                    }
                    cx.notify();
                });
                cx.notify();
            }
        });
    }))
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
        Engine, FileIndicator, FileStatus, Rope, Run, RunError, file::DiskQuery, policy,
        prepare_plans, selected_sql_statements, starts_with_create,
    };
    use crate::desktop::profile::{Environment, ProfileDraft};
    use gpui_kit::Task;
    use std::{fs, io, time::SystemTime};

    #[test]
    fn blank_console_skips_background_parse_until_the_first_edit() {
        let check = super::needs_syntax_check;
        assert!(!check(Engine::SqlServer, &Rope::from("")));
        assert!(check(Engine::SqlServer, &Rope::from("S")));
        assert!(check(Engine::Mongo, &Rope::from("{")));
        assert!(!check(Engine::Redis, &Rope::from("GET key")));
    }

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
    fn a_valid_delete_is_still_rejected_by_the_run_policy() {
        let profile = ProfileDraft::default();
        let text = Rope::from("SELECT id FROM customers; DELETE FROM customers;");
        let selection = 0..text.len();
        assert!(
            super::diagnostics::check_before_run(profile.engine, &text, selection.clone(), None)
                .is_ok()
        );
        let statements = selected_sql_statements(profile.engine, &text, selection).unwrap();
        assert!(matches!(
            prepare_plans(&statements, |sql| policy::plan(&profile, sql)),
            Err(RunError::Policy {
                statement: Some(2),
                ..
            })
        ));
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
    fn query_status_shows_only_the_highest_priority() {
        let mut status = FileStatus::default();
        assert_eq!(status.indicator(), None);
        status.dirty = true;
        assert_eq!(status.indicator(), Some(FileIndicator::Unsaved));
        assert_eq!(
            status.with_missing(true).indicator(),
            Some(FileIndicator::Warning)
        );
        status.warning = true;
        assert_eq!(status.indicator(), Some(FileIndicator::Warning));
        status.error = true;
        assert_eq!(status.indicator(), Some(FileIndicator::Error));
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
                    warning: false,
                    problems: 0,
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
