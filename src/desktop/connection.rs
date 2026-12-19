mod catalog_view;
mod limits_view;
mod report;
use report::{ConnectionCheck, Failure};

use super::{
    chrome::{CONTROL_HEIGHT, EngineIcon, UI_TEXT, choice_surface, command, surface_button},
    driver_limits,
    live_catalog::{Credentials, Probe},
    storage::{ConnectionFolder, create_default_folder},
};

use super::profile::{
    Engine, Environment, Field, Issue, KeepAliveInterval, ProfileDraft, Section, TransactionMode,
    TransportError,
};
use catalog_view::CatalogView;
use gpui_kit::component::{
    ActiveTheme, Disableable, FocusableExt, Icon, IndexPath, Selectable, Sizable,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    input::{Input, InputContentType, InputEvent, InputState},
    label::Label,
    select::{Select, SelectEvent, SelectState},
    window_paddings,
};
use gpui_kit::*;
use gpui_kit::{assets::IconName, prelude::FluentBuilder};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

const LABEL_WIDTH: f32 = 138.;
const MIN_FIELD_WIDTH: f32 = 180.;
const ENGINE_RAIL_WIDTH: f32 = 224.;
const ENGINE_ROW_HEIGHT: f32 = 36.;
const MAX_DIALOG_SIZE: Size<Pixels> = size(px(896.), px(584.));
const DIALOG_VERTICAL_MARGIN: Pixels = px(26.);
const MIN_RAIL_WIDTH: Pixels = px(680.);
const MIN_RAIL_HEIGHT: Pixels = px(360.);
const FORM_INSET: Pixels = px(18.);

actions!(datastudio_connection, [ActivateChoice]);

const CHOICE_CONTEXT: &str = "DataStudioConnectionChoice";

pub(super) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "enter",
        ActivateChoice,
        Some(CHOICE_CONTEXT),
    )]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileChoice {
    Sqlite,
    SampleCa,
    Workspace,
}

type Engines = SelectState<Vec<Engine>>;

pub struct ConnectionEditor {
    draft: ProfileDraft,
    catalog: CatalogView,
    selected_limit: Option<Field>,
    inputs: Vec<Entity<InputState>>,
    password: Entity<InputState>,
    engines: Entity<Engines>,
    dialog_focus: FocusHandle,
    engine_focus: [FocusHandle; Engine::ALL.len()],
    section_focus: [FocusHandle; Section::ALL.len()],
    section: Section,
    issue: Option<Issue>,
    revision: u64,
    check: Option<ConnectionCheck>,
    check_revision: u64,
    form_scroll: ScrollHandle,
    field_anchors: [ScrollAnchor; Field::ALL.len()],
    file_picker: Option<Task<()>>,
    folder: Option<ConnectionFolder>,
    default_parent: Option<PathBuf>,
    selected_parent: Option<PathBuf>,
    folder_task: Option<Task<()>>,
    folder_issue: Option<&'static str>,
    certificate_issue: Option<&'static str>,
    certificate_focus: FocusHandle,
    transport_fixture: Option<TransportError>,
    check_focus: FocusHandle,
    status_focus: FocusHandle,
    on_finish: Box<Finish>,
    _subscriptions: Vec<Subscription>,
}

pub(super) type SavedConnection = (ProfileDraft, ConnectionFolder, Option<Credentials>);
type Finish = dyn Fn(Option<SavedConnection>, &mut Window, &mut App);

impl ConnectionEditor {
    pub fn new(
        draft: ProfileDraft,
        folder: Option<ConnectionFolder>,
        default_parent: Option<PathBuf>,
        on_finish: impl Fn(Option<SavedConnection>, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Opening a new connection dialog never carries a previous SQL write grant.
        let mut draft = draft;
        draft.reviewed_sql = false;
        let selected = Engine::ALL
            .iter()
            .position(|engine| *engine == draft.engine);
        let engines = cx.new(|cx| {
            SelectState::new(
                Engine::ALL.to_vec(),
                selected.map(|row| IndexPath::default().row(row)),
                window,
                cx,
            )
        });
        let mut subscriptions =
            vec![
                cx.subscribe_in(&engines, window, |editor, _, event, window, cx| {
                    if let SelectEvent::Confirm(Some(engine)) = event {
                        editor.change_engine(*engine, window, cx);
                    }
                }),
            ];

        let inputs = Field::ALL
            .into_iter()
            .map(|field| {
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(if field == Field::User {
                            "User"
                        } else {
                            field.label()
                        })
                        .validate(|text, _| text.len() <= 1024)
                        .default_value(draft.value(field).to_owned())
                });
                subscriptions.push(cx.subscribe_in(
                    &input,
                    window,
                    move |editor, state, event, window, cx| {
                        if matches!(event, InputEvent::Change) {
                            editor.draft.set(field, state.read(cx).value().to_string());
                            editor.invalidate(cx);
                            if matches!(
                                field,
                                Field::Name
                                    | Field::Host
                                    | Field::Port
                                    | Field::Database
                                    | Field::File
                                    | Field::Url
                                    | Field::User
                            ) {
                                editor.refresh_catalog(window, cx);
                            }
                        }
                    },
                ));
                input
            })
            .collect();
        let (catalog, watch) = CatalogView::new(window, cx);
        subscriptions.push(watch);
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .validate(|text, _| text.len() <= 4096)
        });
        subscriptions.push(cx.subscribe(&password, |editor, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                editor.invalidate_check();
                cx.notify();
            }
        }));
        let form_scroll = ScrollHandle::new();
        let field_anchors = std::array::from_fn(|_| ScrollAnchor::for_handle(form_scroll.clone()));
        Self {
            selected_limit: None,
            draft,
            catalog,
            inputs,
            password,
            engines,
            dialog_focus: cx.focus_handle(),
            engine_focus: std::array::from_fn(|_| cx.focus_handle()),
            section_focus: std::array::from_fn(|_| cx.focus_handle()),
            section: Section::Endpoint,
            issue: None,
            revision: 0,
            check: None,
            check_revision: 0,
            form_scroll,
            field_anchors,
            file_picker: None,
            folder,
            default_parent,
            selected_parent: None,
            folder_task: None,
            folder_issue: None,
            certificate_issue: None,
            certificate_focus: cx.focus_handle(),
            transport_fixture: None,
            check_focus: cx.focus_handle(),
            status_focus: cx.focus_handle(),
            on_finish: Box::new(on_finish),
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn entry_focus(&self) -> &FocusHandle {
        &self.dialog_focus
    }

    fn invalidate_check(&mut self) {
        self.check_revision = self.check_revision.wrapping_add(1);
        self.check = None;
    }

    fn invalidate(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        self.invalidate_check();
        self.file_picker = None;
        self.certificate_issue = None;
        self.issue = None;
        cx.notify();
    }

    fn sync_input(&self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.draft.value(field);
        self.inputs[field as usize].update(cx, |input, cx| {
            if input.value().as_ref() != value {
                input.set_value(value.to_owned(), window, cx);
            }
        });
    }

    fn change_engine(&mut self, engine: Engine, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.engine == engine {
            return;
        }
        self.draft.select_engine(engine);
        if self.draft.live && engine == Engine::Sqlite {
            self.draft.set(Field::File, String::new());
        }
        self.password
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.selected_limit = None;
        self.reset_catalog(window, cx);
        self.transport_fixture = None;
        for field in Field::ALL {
            self.sync_input(field, window, cx);
        }
        self.invalidate(cx);
    }

    fn activate_engine(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let engine = Engine::ALL[index];
        self.engine_focus[index].focus(window, cx);
        self.engines.update(cx, |select, cx| {
            select.set_selected_value(&engine, window, cx);
        });
        self.change_engine(engine, window, cx);
        cx.notify();
    }

    fn activate_section(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.section_focus[index].focus(window, cx);
        self.change_section(Section::ALL[index], window, cx);
        cx.notify();
    }

    fn change_section(&mut self, section: Section, window: &Window, cx: &mut Context<Self>) {
        if self.section != section {
            if self.section == Section::Catalog {
                self.catalog.cancel_pending();
            }
            self.section = section;
            self.form_scroll.set_offset(point(px(0.), px(0.)));
            if section == Section::Catalog {
                self.load_expanded_catalog(window, cx);
            }
        }
    }

    fn show_issue(&mut self, issue: Issue, window: &mut Window, cx: &mut Context<Self>) {
        self.change_section(issue.section, window, cx);
        if issue.section == Section::Limits {
            self.selected_limit = Some(issue.field);
        }
        self.issue = Some(issue);
        self.invalidate_check();
        let input = &self.inputs[issue.field as usize];
        let focus = input.read(cx).focus_handle(cx);
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
        if issue.field != Field::Name {
            self.field_anchors[issue.field as usize].scroll_to(window, cx);
        }
        cx.notify();
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.invalidate_check();
        match self.draft.clone().normalized() {
            Ok(profile) => self.finish_storage(profile, window, cx),
            Err(issue) => self.show_issue(issue, window, cx),
        }
    }

    fn check_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_running = self.check_running();
        self.invalidate_check();
        if was_running {
            self.check = Some(ConnectionCheck::Canceled);
            self.check_focus.focus(window, cx);
            cx.notify();
            return;
        }
        let profile = match self.draft.clone().normalized() {
            Ok(profile) => profile,
            Err(issue) => return self.show_issue(issue, window, cx),
        };
        self.issue = None;
        let started = Instant::now();
        let revision = self.check_revision;
        if profile.live {
            let credentials = Credentials::new(
                profile.value(Field::User).to_owned(),
                self.password.read(cx).value().to_string(),
            );
            self.check = Some(match Probe::start(profile, credentials) {
                Ok(probe) => ConnectionCheck::Running {
                    _task: cx.spawn_in(window, async move |editor, cx| {
                        let result = probe.finish().await.map_err(Failure::from);
                        let _ = editor.update_in(cx, |editor, _, cx| {
                            editor.complete_check(revision, result, started, cx);
                        });
                    }),
                },
                Err(issue) => ConnectionCheck::Finished(Err(issue.into()), started.elapsed()),
            });
        } else if self.section == Section::Transport && profile.engine.network_endpoint().is_some()
        {
            let result = self
                .draft
                .transport_fixture(self.transport_fixture)
                .map_err(Failure::from);
            let timer = cx.background_executor().timer(Duration::from_secs(3));
            self.check = Some(ConnectionCheck::Running {
                _task: cx.spawn_in(window, async move |editor, cx| {
                    timer.await;
                    let _ = editor.update_in(cx, |editor, _, cx| {
                        editor.complete_check(revision, result, started, cx);
                    });
                }),
            });
        } else {
            self.check = Some(ConnectionCheck::Finished(Ok(()), started.elapsed()));
        }
        cx.notify();
    }

    fn check_running(&self) -> bool {
        matches!(self.check, Some(ConnectionCheck::Running { .. }))
    }

    fn complete_check(
        &mut self,
        revision: u64,
        result: Result<(), Failure>,
        started: Instant,
        cx: &mut Context<Self>,
    ) {
        if self.check_revision == revision && self.check_running() {
            self.check = Some(ConnectionCheck::Finished(result, started.elapsed()));
            cx.notify();
        }
    }

    fn finish_storage(
        &mut self,
        mut profile: ProfileDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.folder_task.is_some() || self.file_picker.is_some() {
            return;
        }
        let auth = profile.live.then(|| {
            let password = self.password.update(cx, |input, cx| {
                let password = input.value().to_string();
                input.set_value("", window, cx);
                password
            });
            Credentials::new(profile.value(Field::User).to_owned(), password)
        });
        if profile.live {
            profile.set(Field::User, String::new());
        }
        if let Some(folder) = &self.folder {
            (self.on_finish)(Some((profile, folder.clone(), auth)), window, cx);
            return;
        }
        let selected = self.selected_parent.clone();
        let default = self.default_parent.clone();
        let name = profile.value(Field::Name).to_owned();
        self.folder_issue = None;
        self.folder_task = Some(cx.spawn_in(window, async move |editor, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if let Some(parent) = selected {
                        ConnectionFolder::create(&parent, &name)
                    } else if let Some(parent) = default {
                        create_default_folder(&parent, &name)
                    } else {
                        Err(std::io::ErrorKind::NotFound.into())
                    }
                })
                .await;
            let _ = editor.update_in(cx, |editor, window, cx| {
                editor.folder_task = None;
                match result {
                    Ok(folder) => (editor.on_finish)(Some((profile, folder, auth)), window, cx),
                    Err(_) => {
                        editor.folder_issue = Some(
                            "Could not create the workspace folder. Choose a writable location.",
                        );
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn choose_sqlite_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_file(FileChoice::Sqlite, window, cx);
    }

    fn choose_file(&mut self, choice: FileChoice, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_picker.is_some() {
            return;
        }

        let prompt = match choice {
            FileChoice::Sqlite if self.draft.live => "Choose a SQLite database file",
            FileChoice::Sqlite => "Choose a sample SQLite file",
            FileChoice::SampleCa => "Choose a public CA certificate",
            FileChoice::Workspace => "Choose where to store this connection",
        };
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: choice != FileChoice::Workspace,
            directories: choice == FileChoice::Workspace,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        let revision = self.revision;
        self.file_picker = Some(cx.spawn_in(window, async move |editor, cx| {
            let selection = selection.await;
            let _ = editor.update_in(cx, |editor, window, cx| {
                if editor.revision != revision {
                    return;
                }
                editor.file_picker = None;
                match selection {
                    Ok(Ok(Some(mut paths))) if choice == FileChoice::Workspace => {
                        if let Some(path) = paths.pop() {
                            editor.selected_parent = Some(path);
                            editor.folder_issue = None;
                        }
                        cx.notify();
                    }
                    Ok(Ok(Some(paths))) => editor.apply_file_choice(
                        choice,
                        paths.first().and_then(|path| path.to_str()),
                        window,
                        cx,
                    ),
                    Ok(Ok(None)) => cx.notify(),
                    _ => editor.file_choice_issue(
                        choice,
                        "The file picker could not open. Try again.",
                        window,
                        cx,
                    ),
                }
                if choice == FileChoice::SampleCa {
                    editor.certificate_focus.focus(window, cx);
                }
            });
        }));
        cx.notify();
    }

    fn apply_file_choice(
        &mut self,
        choice: FileChoice,
        path: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = match (choice, path) {
            (FileChoice::SampleCa, Some(path)) => self.draft.set_sample_ca(Some(path)),
            (FileChoice::Sqlite, Some(path))
                if path.len() <= 1024 && !path.chars().any(char::is_control) =>
            {
                self.draft.set(Field::File, path.to_owned());
                self.sync_input(Field::File, window, cx);
                Ok(())
            }
            _ => Err("Choose a database file with a shorter path."),
        };
        match result {
            Ok(()) => self.invalidate(cx),
            Err(message) => self.file_choice_issue(choice, message, window, cx),
        }
    }

    fn file_choice_issue(
        &mut self,
        choice: FileChoice,
        message: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match choice {
            FileChoice::Sqlite => self.show_issue(
                Issue {
                    section: Section::Endpoint,
                    field: Field::File,
                    message,
                },
                window,
                cx,
            ),
            FileChoice::SampleCa => {
                self.certificate_issue = Some(message);
                cx.notify();
            }
            FileChoice::Workspace => {
                self.folder_issue = Some(message);
                cx.notify();
            }
        }
    }

    fn storage_location(&self, compact: bool, cx: &Context<Self>) -> Div {
        let path = self
            .folder
            .as_ref()
            .map(ConnectionFolder::path)
            .or(self.selected_parent.as_deref())
            .or(self.default_parent.as_deref());
        let path_label = path.map_or_else(
            || "Choose a folder".to_owned(),
            |path| path.to_string_lossy().into_owned(),
        );
        Self::row(
            "Workspace folder",
            div()
                .flex()
                .flex_col()
                .gap_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .min_w_0()
                        .when(compact, |row| row.flex_col().items_start())
                        .child(super::chrome::hover_hint(
                            div()
                                .id("workspace-folder-path")
                                .min_w_0()
                                .when(compact, |path| path.w_full())
                                .when(!compact, |path| path.flex_1())
                                .overflow_hidden()
                                .child(
                                    Label::new(path_label.clone())
                                        .w_full()
                                        .truncate()
                                        .text_color(cx.theme().muted_foreground),
                                ),
                            path_label,
                            None,
                        ))
                        .when(self.folder.is_none(), |row| {
                            row.child(
                                crate::desktop::dialog::action_button("choose-workspace-folder")
                                    .label("Browse…")
                                    .accessibility_label("Choose folder")
                                    .flex_shrink_0()
                                    .disabled(
                                        self.file_picker.is_some() || self.folder_task.is_some(),
                                    )
                                    .on_click(cx.listener(|editor, _, window, cx| {
                                        editor.choose_file(FileChoice::Workspace, window, cx);
                                    })),
                            )
                        }),
                )
                .when(self.folder.is_none(), |field| {
                    field.child(
                        Label::new("DataStudio creates a folder for this connection here.")
                            .text_size(px(12.))
                            .text_color(cx.theme().muted_foreground),
                    )
                }),
        )
    }

    fn field(&self, field: Field, cx: &Context<Self>) -> impl IntoElement {
        let issue = self.issue.filter(|issue| issue.field == field);
        div()
            .id(field.label())
            .anchor_scroll(Some(self.field_anchors[field as usize].clone()))
            .flex()
            .flex_col()
            .gap_1()
            .min_w_0()
            .child(
                Input::new(&self.inputs[field as usize])
                    .h(px(CONTROL_HEIGHT))
                    .aria_label(if field == Field::User && self.draft.live {
                        "User"
                    } else {
                        field.label()
                    })
                    .bg(cx.theme().secondary)
                    .when_some(
                        driver_limits::specs(self.draft.engine)
                            .iter()
                            .find(|spec| spec.field == field),
                        |input, spec| {
                            input.suffix(
                                Label::new(spec.unit).text_color(cx.theme().muted_foreground),
                            )
                        },
                    )
                    .when(field == Field::KeepAlive, |input| {
                        input
                            .aria_label("Keep-alive interval in seconds")
                            .suffix(Label::new("sec").text_color(cx.theme().muted_foreground))
                    })
                    .when(issue.is_some(), |input| {
                        input.border_color(cx.theme().danger)
                    }),
            )
            .children(issue.map(|issue| {
                Label::new(issue.message)
                    .text_size(px(12.))
                    .text_color(cx.theme().danger)
            }))
    }

    fn row(label: &'static str, value: impl IntoElement) -> Div {
        div()
            .flex()
            .items_start()
            .flex_wrap()
            .gap_x_3()
            .gap_y_1()
            .child(
                div()
                    .w(px(LABEL_WIDTH))
                    .flex_shrink_0()
                    .min_h(px(CONTROL_HEIGHT))
                    .flex()
                    .items_center()
                    .child(label),
            )
            .child(
                div()
                    .flex_grow(1.)
                    .flex_basis(px(MIN_FIELD_WIDTH))
                    .min_w_0()
                    .min_h(px(CONTROL_HEIGHT))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(value),
            )
    }

    fn segments(cx: &App) -> Div {
        div()
            .flex()
            .flex_wrap()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(6.))
            .bg(cx.theme().secondary)
    }

    fn segment(button: Button, label: &'static str, active: bool, cx: &App) -> Button {
        let theme = cx.theme();
        button
            .small()
            .h(px(26.))
            .min_w(px(72.))
            .px(px(10.))
            .rounded(px(4.))
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(if active {
                        theme.button_active
                    } else {
                        theme.transparent
                    })
                    .foreground(if active {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .hover(if active {
                        theme.button_active
                    } else {
                        theme.button_hover
                    })
                    .active(theme.button_active),
            )
            .label(label)
            .selected(active)
            .toggled(active)
    }

    fn toggle(
        id: &'static str,
        labels: [&'static str; 2],
        current: bool,
        set: fn(&mut ProfileDraft, bool),
        cx: &Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_start()
            .child(
                Self::segments(cx).children(labels.into_iter().enumerate().map(
                    |(index, label)| {
                        let active = (index == 1) == current;
                        Self::segment(Button::new((id, index)), label, active, cx).on_click(
                            cx.listener(move |editor, _, _, cx| {
                                if !active {
                                    set(&mut editor.draft, index == 1);
                                    editor.invalidate(cx);
                                }
                            }),
                        )
                    },
                )),
            )
    }

    fn endpoint(&self, compact: bool, cx: &Context<Self>) -> Div {
        let mut fields = div()
            .flex()
            .flex_col()
            .gap(px(if self.draft.live { 8. } else { 10. }));

        fields = fields.child(Self::row(
            "Connection mode",
            div()
                .flex()
                .items_start()
                .child(
                    Self::segments(cx).children([("Demo", false), ("Live", true)].map(
                        |(label, live)| {
                            Self::segment(
                                Button::new(("connection-mode", usize::from(live))),
                                label,
                                live == self.draft.live,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |editor, _, window, cx| {
                                    if editor.draft.live == live {
                                        return;
                                    }
                                    editor.draft.live = live;
                                    editor.draft.live_create = false;
                                    editor.draft.reviewed_sql = false;
                                    editor.draft.reviewed_edits = false;
                                    editor.draft.ssh = false;
                                    editor.draft.url_mode = false;
                                    editor
                                        .password
                                        .update(cx, |input, cx| input.set_value("", window, cx));
                                    editor.inputs[Field::User as usize]
                                        .update(cx, |input, cx| input.set_value("", window, cx));
                                    editor.draft.set(Field::User, String::new());
                                    if live
                                        && editor.draft.engine == Engine::Sqlite
                                        && !std::path::Path::new(editor.draft.value(Field::File))
                                            .is_absolute()
                                    {
                                        editor.draft.set(Field::File, String::new());
                                        editor.sync_input(Field::File, window, cx);
                                    }
                                    editor.section = Section::Endpoint;
                                    editor.invalidate(cx);
                                },
                            ))
                        },
                    )),
                ),
        ));

        if self.draft.live {
            let production = self.draft.session.environment == Environment::Production;
            fields = fields.child(Self::row(
                "Environment",
                Self::toggle(
                    "live-environment",
                    ["Local / Test", "Production"],
                    production,
                    |draft, production| {
                        draft.live_create = false;
                        draft.reviewed_sql = false;
                        draft.reviewed_edits = false;
                        draft.session.environment = if production {
                            Environment::Production
                        } else {
                            Environment::Local
                        };
                    },
                    cx,
                ),
            ));
            if !production && self.draft.supports_live_creation() {
                fields = fields.child(Self::row(
                    "Create objects",
                    Self::toggle(
                        "live-create-access",
                        ["Blocked", "Reviewed CREATE"],
                        self.draft.allows_live_creation(),
                        |draft, allow| {
                            draft.live_create = allow;
                            draft.reviewed_edits = false;
                            draft.session.local_read_only = !(allow || draft.reviewed_sql);
                        },
                        cx,
                    ),
                ));
                fields = fields.child(Self::row(
                    "SQL row changes",
                    Self::toggle(
                        "review-sql-changes",
                        ["Blocked", "Review each"],
                        self.draft.allows_sql_changes(),
                        |draft, allow| {
                            draft.reviewed_sql = allow;
                            draft.session.local_read_only = !(allow || draft.live_create);
                        },
                        cx,
                    ),
                ));
            }
        }

        if self.draft.engine == Engine::Sqlite && self.draft.allows_live_creation() {
            fields = fields.child(Self::row(
                "Assistant edits",
                Self::toggle(
                    "assistant-edits",
                    ["Blocked", "Review each"],
                    self.draft.reviewed_edits,
                    |draft, permit| draft.reviewed_edits = permit,
                    cx,
                ),
            ));
        }

        if let Some(network) = self.draft.engine.network_endpoint() {
            fields = fields.when(!self.draft.live, |fields| {
                fields.child(Self::row(
                    "Address format",
                    Self::toggle(
                        "address",
                        ["Fields", "URL"],
                        self.draft.url_mode,
                        |draft, value| draft.url_mode = value,
                        cx,
                    ),
                ))
            });
            if self.draft.url_mode {
                fields = fields.child(Self::row(
                    "Sample URL",
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(self.field(Field::Url, cx))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(cx.theme().muted_foreground)
                                .child("Enter one host. Leave out credentials and options."),
                        ),
                ));
            } else {
                fields = if compact {
                    fields
                        .child(Self::row("Host", self.field(Field::Host, cx)))
                        .child(Self::row("Port", self.field(Field::Port, cx)))
                } else {
                    fields.child(Self::row(
                        "Host",
                        div()
                            .flex()
                            .items_start()
                            .gap_3()
                            .child(div().flex_1().min_w_0().child(self.field(Field::Host, cx)))
                            .child(
                                div()
                                    .h(px(CONTROL_HEIGHT))
                                    .flex()
                                    .items_center()
                                    .child("Port"),
                            )
                            .child(div().w(px(86.)).child(self.field(Field::Port, cx))),
                    ))
                };
                if let Some(label) = network.database_label {
                    fields = fields.child(Self::row(label, self.field(Field::Database, cx)));
                }
            }
            fields = fields
                .child(Self::row(
                    if self.draft.live {
                        "User"
                    } else {
                        "Sample user"
                    },
                    self.field(Field::User, cx),
                ))
                .when(self.draft.live, |fields| {
                    fields
                        .child(Self::row(
                            "Password",
                            Input::new(&self.password)
                                .h(px(CONTROL_HEIGHT))
                                .bg(cx.theme().secondary)
                                .aria_label("Password")
                                .content_type(InputContentType::Password),
                        ))
                        .child(Self::row("Verified TLS", self.certificate_controls(cx)))
                });
        } else {
            fields = fields.child(Self::row(
                "Database file",
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(div().min_w_0().flex_1().child(self.field(Field::File, cx)))
                    .child(
                        command(
                            "choose-file",
                            gpui_kit::assets::IconName::FolderOpen,
                            "Browse…",
                        )
                        .accessibility_label("Choose SQLite file")
                        .disabled(self.file_picker.is_some())
                        .on_click(cx.listener(|editor, _, window, cx| {
                            editor.choose_file(FileChoice::Sqlite, window, cx);
                        })),
                    ),
            ));
        }

        let target_label = if self.draft.live && self.draft.engine == Engine::Sqlite {
            "Database file path"
        } else if self.draft.engine.network_endpoint().is_none() {
            "Target file name"
        } else {
            "Effective target"
        };
        let target = if let Some(target) = self.draft.endpoint_preview() {
            Label::new(target)
                .text_color(cx.theme().accent_foreground)
                .text_ellipsis()
        } else {
            Label::new("Enter valid endpoint settings to see the target.")
                .text_color(cx.theme().muted_foreground)
        };
        fields.child(self.storage_location(compact, cx)).child(
            div()
                .mt(px(4.))
                .pt(px(8.))
                .border_t_1()
                .border_color(cx.theme().border)
                .text_size(px(12.))
                .text_color(cx.theme().muted_foreground)
                .child(Self::row(target_label, target)),
        )
    }

    fn settings_group(title: &'static str, cx: &Context<Self>) -> Div {
        div().flex().flex_col().gap(px(10.)).child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    Label::new(title)
                        .id(title)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(div().flex_1().h(px(1.)).bg(cx.theme().border)),
        )
    }

    fn annotated(control: impl IntoElement, note: &'static str, cx: &Context<Self>) -> Div {
        div().flex().flex_col().gap_1().child(control).child(
            Label::new(note)
                .id(note)
                .text_size(px(12.))
                .text_color(cx.theme().muted_foreground),
        )
    }

    fn session(&self, cx: &Context<Self>) -> Div {
        let options = self.draft.session;
        let production = options.environment == Environment::Production;
        let access = Self::settings_group("Access", cx)
            .child(Self::row(
                "Environment",
                Self::toggle(
                    "environment",
                    ["Local / Test", "Production"],
                    production,
                    |draft, production| {
                        draft.session.environment = if production {
                            Environment::Production
                        } else {
                            Environment::Local
                        };
                    },
                    cx,
                ),
            ))
            .child(Self::row(
                "Access policy",
                if production {
                    Self::annotated(
                        Label::new("Read only")
                            .text_color(cx.theme().accent_foreground)
                            .font_weight(FontWeight::SEMIBOLD),
                        "Required for production profiles.",
                        cx,
                    )
                } else {
                    Self::annotated(
                        Self::toggle(
                            "local-access",
                            ["Allow write reviews", "Read only"],
                            options.local_read_only,
                            |draft, read_only| draft.session.local_read_only = read_only,
                            cx,
                        ),
                        if self.draft.is_read_only() {
                            "Browsing and read-only tools are available."
                        } else {
                            "Write actions require a separate review."
                        },
                        cx,
                    )
                },
            ));

        let capabilities = self.draft.engine.demo_session_capabilities();
        let transactions = capabilities.transaction_mode.then(|| {
            Self::settings_group("Transaction behavior", cx).child(Self::row(
                "Console default",
                Self::annotated(
                    Self::toggle(
                        "transaction-mode",
                        ["Auto-commit", "Manual"],
                        options.transaction_mode == TransactionMode::Manual,
                        |draft, manual| {
                            draft.session.transaction_mode = if manual {
                                TransactionMode::Manual
                            } else {
                                TransactionMode::AutoCommit
                            };
                        },
                        cx,
                    ),
                    "Preference for dedicated consoles. Write policy applies in both modes.",
                    cx,
                ),
            ))
        });

        let lifecycle = Self::settings_group("Lifecycle", cx);
        let lifecycle = if capabilities.keep_alive {
            let controls = div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap_2()
                .child(Self::toggle(
                    "keep-alive",
                    ["Off", "On"],
                    options.keep_alive,
                    |draft, enabled| draft.session.keep_alive = enabled,
                    cx,
                ))
                .children(options.keep_alive.then(|| {
                    div()
                        .w(px(190.))
                        .max_w_full()
                        .child(self.field(Field::KeepAlive, cx))
                }));
            lifecycle.child(Self::row(
                "Keep-alive",
                Self::annotated(
                    controls,
                    if options.keep_alive {
                        KeepAliveInterval::RANGE_HINT
                    } else {
                        "Optional interval for this offline demo."
                    },
                    cx,
                ),
            ))
        } else {
            lifecycle.child(Self::row("Source", Label::new("Local SQLite file")))
        };

        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(access)
            .children(transactions)
            .child(lifecycle)
    }

    fn certificate_controls(&self, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(Label::new(if self.draft.has_sample_ca() {
                "Custom CA selected"
            } else {
                "Default trusted roots"
            }))
            .child(
                crate::desktop::dialog::action_button("choose-ca")
                    .label("Choose…")
                    .accessibility_label("Choose CA")
                    .track_focus(&self.certificate_focus)
                    .disabled(self.file_picker.is_some())
                    .on_click(cx.listener(|editor, _, window, cx| {
                        editor.choose_file(FileChoice::SampleCa, window, cx)
                    })),
            )
            .children(self.draft.has_sample_ca().then(|| {
                crate::desktop::dialog::action_button("clear-ca")
                    .ghost()
                    .label("Use default")
                    .accessibility_label("Use default trusted roots")
                    .on_click(cx.listener(|editor, _, window, cx| {
                        let _ = editor.draft.set_sample_ca(None);
                        editor.invalidate(cx);
                        editor.certificate_focus.focus(window, cx);
                    }))
            }))
    }

    fn transport(&self, cx: &Context<Self>) -> Div {
        let ssh = Self::settings_group("SSH tunnel", cx);
        let tls = Self::settings_group("TLS verification", cx);
        let groups = div().flex().flex_col().gap(px(18.));
        if self.draft.engine.network_endpoint().is_none() {
            return groups
                .child(ssh.child(Label::new("Unavailable for local SQLite files.")))
                .child(tls.child(Label::new("Unavailable for local SQLite files.")));
        }

        let ssh = ssh
            .child(Self::row(
                "Route",
                Self::toggle(
                    "route",
                    ["Direct", "SSH gateway"],
                    self.draft.ssh,
                    |draft, value| draft.ssh = value,
                    cx,
                ),
            ))
            .child(Self::row(
                "Database hostname",
                Label::new(
                    self.draft
                        .database_hostname()
                        .unwrap_or("Check Endpoint settings.")
                        .to_owned(),
                )
                .text_ellipsis(),
            ))
            .when(self.draft.ssh, |group| {
                group
                    .child(Self::row(
                        "Gateway hostname",
                        self.field(Field::Gateway, cx),
                    ))
                    .child(Self::row(
                        "Tunnel endpoint",
                        Label::new("127.0.0.1 · dynamic port (demo)"),
                    ))
            });
        let ca = self.certificate_controls(cx);
        let tls = tls
            .child(Self::row(
                "Policy",
                Label::new("Verify certificate and database hostname"),
            ))
            .child(Self::row(
                "Trust source",
                Self::annotated(ca, "Public certificate reference for the offline demo.", cx),
            ))
            .children(
                self.certificate_issue
                    .map(|message| Label::new(message).text_color(cx.theme().danger)),
            );
        let fixtures = Self::segments(cx).children(
            std::iter::once(None)
                .chain(TransportError::ALL.into_iter().map(Some))
                .filter(|error| *error != Some(TransportError::SshHostKey) || self.draft.ssh)
                .enumerate()
                .map(|(index, fixture)| {
                    let selected =
                        fixture == self.draft.transport_fixture(self.transport_fixture).err();
                    let button = Self::segment(
                        Button::new(("transport-fixture", index)),
                        fixture.map_or("Pass", TransportError::label),
                        selected,
                        cx,
                    );
                    button.on_click(cx.listener(move |editor, _, _, cx| {
                        if editor.transport_fixture != fixture {
                            editor.transport_fixture = fixture;
                            editor.invalidate(cx);
                        }
                    }))
                }),
        );
        groups.child(ssh).child(tls).child(
            Self::settings_group("Demo test outcome", cx).child(div().flex().child(fixtures)),
        )
    }

    fn section_content(&self, compact: bool, cx: &Context<Self>) -> Div {
        match self.section {
            Section::Endpoint => self.endpoint(compact, cx),
            Section::Session => self.session(cx),
            Section::Transport => self.transport(cx),
            Section::Catalog => self.catalog_content(cx),
            Section::Limits => self.limits_content(compact, cx),
        }
    }
}

impl ConnectionEditor {
    fn engine_rail(&self, window: &Window, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        div()
            .w(px(ENGINE_RAIL_WIDTH))
            .flex_shrink_0()
            .bg(theme.sidebar.blend(theme.foreground.alpha(0.028)))
            .border_r_1()
            .border_color(theme.border)
            .px(px(10.))
            .py(px(18.))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Label::new("Database engine")
                    .px_2()
                    .pb_2()
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .children(Engine::ALL.into_iter().enumerate().map(|(index, engine)| {
                let selected = engine == self.draft.engine;
                let focus = &self.engine_focus[index];
                let keyboard_focused = window.last_input_was_keyboard() && focus.is_focused(window);
                choice_surface(selected, keyboard_focused, cx)
                    .rounded(px(6.))
                    .when(selected, |row| row.bg(theme.sidebar_accent))
                    .id(("connection-engine-surface", index))
                    .key_context(CHOICE_CONTEXT)
                    .on_action(cx.listener(move |editor, _: &ActivateChoice, window, cx| {
                        editor.activate_engine(index, window, cx);
                    }))
                    .h(px(ENGINE_ROW_HEIGHT))
                    .on_key_down(
                        cx.listener(move |editor, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.modifiers.modified() {
                                return;
                            }
                            let last = Engine::ALL.len() - 1;
                            let next = match event.keystroke.key.as_str() {
                                "up" => index.saturating_sub(1),
                                "down" => (index + 1).min(last),
                                "home" => 0,
                                "end" => last,
                                _ => return,
                            };
                            cx.stop_propagation();
                            editor.engine_focus[next].focus(window, cx);
                            cx.notify();
                        }),
                    )
                    .child(
                        surface_button(Button::new(("connection-engine", index)), cx)
                            .small()
                            .focus_ring(false)
                            .h_full()
                            .w_full()
                            .px(px(8.))
                            .track_focus(focus)
                            .selected(selected)
                            .toggled(selected)
                            .accessibility_label(engine.name())
                            .child(
                                div()
                                    .flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2()
                                    .child(EngineIcon(engine))
                                    .child(
                                        Label::new(engine.name())
                                            .text_size(px(UI_TEXT))
                                            .when(selected, |label| {
                                                label.font_weight(FontWeight::SEMIBOLD)
                                            })
                                            .truncate(),
                                    ),
                            )
                            .on_click(cx.listener(move |editor, _, window, cx| {
                                editor.activate_engine(index, window, cx);
                            })),
                    )
            }))
    }

    fn header(&self, width: Pixels, show_picker: bool, window: &Window, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let environment = self.draft.environment_label();
        let narrow = width < px(454.);
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .px(FORM_INSET)
                    .py(px(12.))
                    .when(narrow, |row| row.flex_col().gap_1())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(narrow, |item| item.w_full())
                            .child(Self::row("Profile name", self.field(Field::Name, cx))),
                    )
                    .child(
                        div()
                            .h(px(if narrow { 20. } else { CONTROL_HEIGHT }))
                            .px_2()
                            .rounded(px(6.))
                            .bg(theme.secondary)
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_color(theme.muted_foreground)
                            .text_size(px(12.))
                            .children(self.draft.is_read_only().then(|| {
                                Icon::new(IconName::LockKeyhole)
                                    .size(px(12.))
                                    .text_color(theme.muted_foreground)
                            }))
                            .child(environment),
                    ),
            )
            .children(show_picker.then(|| {
                div().px(FORM_INSET).pb_3().child(Self::row(
                    "Engine",
                    Select::new(&self.engines)
                        .h(px(CONTROL_HEIGHT))
                        .w_full()
                        .bg(theme.secondary)
                        .accessibility_label("Database engine"),
                ))
            }))
            .children((!self.draft.live).then(|| {
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(4.))
                    .px(FORM_INSET)
                    .children(
                        Section::ALL
                            .into_iter()
                            .enumerate()
                            .map(|(index, section)| {
                                let selected = section == self.section;
                                let focus = &self.section_focus[index];
                                let keyboard_focused =
                                    window.last_input_was_keyboard() && focus.is_focused(window);
                                choice_surface(selected, keyboard_focused, cx)
                                    .bg(theme.transparent)
                                    .when(selected && !keyboard_focused, |tab| {
                                        tab.rounded(px(0.))
                                            .border_b_2()
                                            .border_color(theme.primary)
                                            .border_t_0()
                                            .border_x_0()
                                    })
                                    .id(("connection-section-surface", index))
                                    .key_context(CHOICE_CONTEXT)
                                    .on_action(cx.listener(
                                        move |editor, _: &ActivateChoice, window, cx| {
                                            editor.activate_section(index, window, cx);
                                        },
                                    ))
                                    .child(
                                        Button::new(("section", index))
                                            .custom(
                                                ButtonCustomVariant::new(cx)
                                                    .foreground(if selected {
                                                        theme.foreground
                                                    } else {
                                                        theme.muted_foreground
                                                    })
                                                    .hover(theme.button_hover)
                                                    .active(theme.button_active),
                                            )
                                            .small()
                                            .px(px(10.))
                                            .text_size(px(13.))
                                            .h(px(32.))
                                            .focus_ring(false)
                                            .track_focus(focus)
                                            .selected(selected)
                                            .toggled(selected)
                                            .label(section.label())
                                            .on_click(cx.listener(move |editor, _, window, cx| {
                                                editor.activate_section(index, window, cx);
                                            })),
                                    )
                            }),
                    )
            }))
    }

    fn footer(&self, width: Pixels, cx: &Context<Self>) -> Div {
        let compact = width < px(430.);
        let action_button = |id: &'static str| {
            crate::desktop::dialog::action_button(id)
                .w(px(if compact { 96. } else { 122. }))
                .h(px(30.))
                .rounded(px(5.))
                .flex_shrink_0()
        };
        let transport =
            self.section == Section::Transport && self.draft.engine.network_endpoint().is_some();
        let running = self.check_running();
        let live = self.draft.live;
        let check_label = match (live, running, transport) {
            (true, true, _) => "Cancel test",
            (true, false, _) => "Test Connection",
            (false, true, _) => "Cancel demo test",
            (false, false, true) => "Run demo transport test",
            (false, false, false) => "Check demo settings",
        };
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(FORM_INSET)
            .py(px(12.))
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(self.report(cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        action_button("test-connection")
                            .mr_auto()
                            .label(match (compact, running) {
                                (true, true) => "Stop",
                                (true, false) => "Test",
                                (false, true) => "Cancel test",
                                (false, false) => "Test connection",
                            })
                            .accessibility_label(check_label)
                            .outline()
                            .track_focus(&self.check_focus)
                            .disabled(self.folder_task.is_some() || self.file_picker.is_some())
                            .on_click(cx.listener(|editor, _, window, cx| {
                                editor.check_connection(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .min_w_0()
                            .max_w_full()
                            .justify_end()
                            .ml_auto()
                            .gap_2()
                            .child(
                                action_button("cancel-setup")
                                    .outline()
                                    .label("Cancel")
                                    .disabled(self.folder_task.is_some())
                                    .on_click(cx.listener(|editor, _, window, cx| {
                                        editor.invalidate_check();
                                        (editor.on_finish)(None, window, cx);
                                    })),
                            )
                            .child(
                                action_button("open-demo")
                                    .label(if live { "Connect" } else { "Open demo" })
                                    .accessibility_label(if live {
                                        "Connect"
                                    } else {
                                        "Open demo workspace"
                                    })
                                    .disabled(
                                        self.folder_task.is_some()
                                            || self.file_picker.is_some()
                                            || running,
                                    )
                                    .primary()
                                    .border_1()
                                    .border_color(cx.theme().button_primary_hover)
                                    .on_click(cx.listener(|editor, _, window, cx| {
                                        editor.connect(window, cx);
                                    })),
                            ),
                    ),
            )
    }
}

fn reveal_focused_field(scroll: &ScrollHandle, window: &mut Window) {
    // GPUI Kit inputs request a reveal only when focus or the visible viewport changes.
    let Some(target) = window.take_autoscroll() else {
        return;
    };
    let viewport = scroll.bounds();
    let delta = if target.top() < viewport.top() {
        viewport.top() - target.top()
    } else {
        (viewport.bottom() - target.bottom()).min(px(0.))
    };
    if delta != px(0.) {
        let scroll = scroll.clone();
        window.on_next_frame(move |window, _| {
            let mut offset = scroll.offset();
            offset.y += delta;
            scroll.set_offset(offset);
            window.refresh();
        });
    }
}

impl Render for ConnectionEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dialog_size = connection_dialog_size(window, cx);
        let show_rail = show_engine_rail(dialog_size);
        let content_width = form_width(dialog_size);
        let scroll = self.form_scroll.clone();
        // In short windows keep the actions fixed and let the header scroll
        // with the form so the picker and inputs stay reachable.
        let scroll_header = scroll_header_with_form(dialog_size);
        let header = || self.header(content_width, !show_rail, window, cx);
        div()
            .id("connection-editor")
            .track_focus(&self.dialog_focus)
            .tab_stop(false)
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .overflow_hidden()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(cx.theme().font_family.clone())
            .text_size(px(UI_TEXT))
            .children(show_rail.then(|| self.engine_rail(window, cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .min_h_0()
                    .flex_1()
                    .children((!scroll_header).then(header))
                    .child(
                        div()
                            .on_children_prepainted(move |_, window, _| {
                                reveal_focused_field(&scroll, window);
                            })
                            .id("connection-form")
                            .flex_1()
                            .min_h_0()
                            .track_scroll(&self.form_scroll)
                            .overflow_y_scroll()
                            .children(scroll_header.then(header))
                            .child(
                                div()
                                    .px(FORM_INSET)
                                    .py(px(16.))
                                    .child(self.section_content(content_width < px(540.), cx)),
                            ),
                    )
                    .child(self.footer(content_width, cx)),
            )
    }
}

pub(super) fn connection_dialog_size(window: &Window, cx: &App) -> Size<Pixels> {
    let viewport = window.viewport_size();
    let insets = window_paddings(window);
    let margin = cx.theme().spacing_tokens().lg;
    let frame = size(
        viewport.width - insets.left - insets.right,
        viewport.height - insets.top - insets.bottom,
    );
    capped_dialog_size(frame, margin)
}

fn capped_dialog_size(frame: Size<Pixels>, margin: Pixels) -> Size<Pixels> {
    size(
        (frame.width - margin * 2.).clamp(px(0.), MAX_DIALOG_SIZE.width),
        (frame.height - margin.max(DIALOG_VERTICAL_MARGIN) * 2.)
            .clamp(px(0.), MAX_DIALOG_SIZE.height),
    )
}

fn scroll_header_with_form(dialog: Size<Pixels>) -> bool {
    dialog.height < px(430.) || form_width(dialog) < px(454.)
}

fn show_engine_rail(dialog_size: Size<Pixels>) -> bool {
    dialog_size.width >= MIN_RAIL_WIDTH && dialog_size.height >= MIN_RAIL_HEIGHT
}

fn form_width(dialog: Size<Pixels>) -> Pixels {
    let rail = if show_engine_rail(dialog) {
        px(ENGINE_RAIL_WIDTH)
    } else {
        px(0.)
    };
    (dialog.width - rail - px(2.)).max(px(0.))
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_DIALOG_SIZE, MIN_RAIL_HEIGHT, MIN_RAIL_WIDTH, capped_dialog_size, form_width,
        show_engine_rail,
    };
    use gpui_kit::{px, size};

    #[test]
    fn folder_controls_use_the_width_left_after_the_engine_rail() {
        assert_eq!(form_width(MAX_DIALOG_SIZE), px(670.));
        assert_eq!(form_width(size(px(680.), px(504.))), px(454.));
        assert_eq!(form_width(size(px(480.), px(504.))), px(478.));
        assert_eq!(form_width(size(px(680.), px(300.))), px(678.));
    }

    #[test]
    fn header_scrolls_when_fixed_controls_would_crowd_out_the_form() {
        assert!(super::scroll_header_with_form(size(px(700.), px(380.))));
        assert!(super::scroll_header_with_form(size(px(400.), px(510.))));
        assert!(!super::scroll_header_with_form(MAX_DIALOG_SIZE));
    }

    #[test]
    fn short_and_narrow_dialogs_use_the_engine_picker() {
        assert!(show_engine_rail(size(MIN_RAIL_WIDTH, MIN_RAIL_HEIGHT)));
        assert!(!show_engine_rail(size(
            MIN_RAIL_WIDTH - px(1.),
            MIN_RAIL_HEIGHT
        )));
        assert!(!show_engine_rail(size(
            MIN_RAIL_WIDTH,
            MIN_RAIL_HEIGHT - px(1.)
        )));
    }

    #[test]
    fn connection_dialog_uses_its_compact_cap_and_shrinks_to_fit() {
        let margin = px(16.);
        assert_eq!(
            capped_dialog_size(size(px(1440.), px(900.)), margin),
            size(px(896.), px(584.))
        );
        assert_eq!(
            capped_dialog_size(size(px(600.), px(430.)), margin),
            size(px(568.), px(378.))
        );
    }
}
