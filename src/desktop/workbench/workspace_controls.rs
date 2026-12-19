mod editor_style;
pub(super) mod settings;

use super::*;
use crate::desktop::theme::Appearance;
pub(super) use editor_style::EditorStyle;
use gpui_kit::component::{Selectable, button::ButtonCustomVariant, checkbox::Checkbox};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub appearance: Appearance,
    pub output_dock: OutputDock,
    pub output_in_footer: bool,
    pub open_output_on_run: bool,
    pub editor: EditorStyle,
    pub sql_theme: Option<Appearance>,
    pub grid: results::GridDefaults,
    pub updates: super::updates::Policy,
    packs: settings::plugins::Packs,
    pinned_page: Option<settings::Page>,
    pin_docs: bool,
    pin_assistant: bool,
    pin_files: bool,
    pin_output: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            output_dock: OutputDock::Bottom,
            output_in_footer: true,
            open_output_on_run: true,
            editor: EditorStyle::default(),
            sql_theme: None,
            grid: Default::default(),
            updates: Default::default(),
            packs: Default::default(),
            pinned_page: None,
            pin_docs: true,
            pin_assistant: true,
            pin_files: true,
            pin_output: true,
        }
    }
}

impl Preferences {
    pub(super) fn sql_preview(
        self,
        text: impl Into<SharedString>,
        cx: &App,
    ) -> super::super::dialog::Preview {
        super::super::dialog::Preview::sql(text, self.appearance, self.sql_theme, cx)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SidebarView {
    Explorer,
    Files,
}

impl SidebarView {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Explorer => "Database Explorer",
            Self::Files => "Query Files",
        }
    }

    pub(super) fn permits(self, kind: NodeKind) -> bool {
        self == Self::Explorer
            || matches!(
                kind,
                NodeKind::Profile
                    | NodeKind::QueryFiles
                    | NodeKind::Query
                    | NodeKind::QueryEntry(_)
            )
    }
}

#[derive(Clone, Copy)]
enum WorkspaceTool {
    Explorer,
    Files,
    Output,
}

impl WorkspaceTool {
    fn label(&self) -> &'static str {
        match self {
            Self::Explorer => "Database Explorer",
            Self::Files => "Query Files",
            Self::Output => "Database Output",
        }
    }

    fn icon(&self) -> IconName {
        match self {
            Self::Explorer => IconName::PanelLeft,
            Self::Files => IconName::Folder,
            Self::Output => IconName::PanelBottom,
        }
    }

    fn action(&self) -> Box<dyn gpui_kit::Action> {
        match self {
            Self::Explorer => Box::new(ToggleExplorer),
            Self::Files => Box::new(ToggleQueryFiles),
            Self::Output => Box::new(query::ToggleDatabaseOutput),
        }
    }

    fn open(&self, view: &Workbench) -> bool {
        match self {
            Self::Explorer => view.explorer_open && view.sidebar_view == SidebarView::Explorer,
            Self::Files => view.explorer_open && view.sidebar_view == SidebarView::Files,
            Self::Output => view.main_output_is_open(),
        }
    }

    fn toggle(self, view: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>) {
        match self {
            Self::Explorer => view.toggle_sidebar(SidebarView::Explorer, window, cx),
            Self::Files => view.toggle_sidebar(SidebarView::Files, window, cx),
            Self::Output => view.toggle_main_output(window, cx),
        }
    }
}

const HEADER_CONTROL: Pixels = px(30.);
const HEADER_HEIGHT: Pixels = px(40.);
const HEADER_LABELS_MIN_WIDTH: Pixels = px(980.);
const HEADER_PINNED_MIN_WIDTH: Pixels = px(600.);

fn header_icon(
    id: impl Into<ElementId>,
    icon: IconName,
    label: &'static str,
    open: bool,
    keyboard: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let active = theme.foreground.opacity(0.15);
    crate::desktop::chrome::flat_button(id, label, keyboard, theme)
        .size(HEADER_CONTROL)
        .text_color(theme.muted_foreground)
        .when(open, |button| button.bg(active))
        .when(!open, |button| {
            button
                .hover(|s| {
                    s.bg(theme.foreground.opacity(0.08))
                        .text_color(theme.foreground)
                })
                .active(|s| s.bg(active))
        })
        .child(Icon::from(icon).with_size(gpui_kit::component::Size::Medium))
}

fn header_button(button: Button, keyboard: bool, cx: &App) -> Button {
    let theme = cx.theme();
    button
        .h(HEADER_CONTROL)
        .flex_shrink_0()
        .focus_ring(keyboard)
        .custom(
            ButtonCustomVariant::new(cx)
                .foreground(theme.muted_foreground)
                .hover_foreground(theme.foreground)
                .hover(theme.foreground.opacity(0.08))
                .active(theme.foreground.opacity(0.15)),
        )
}

#[derive(Clone)]
struct ConnectionChoice {
    name: SharedString,
    detail: SharedString,
}

fn connection_menu_choices(entries: &[(&str, Engine, &str)]) -> Vec<ConnectionChoice> {
    entries
        .iter()
        .map(|&(name, engine, folder)| {
            let detail = if entries.iter().filter(|entry| entry.0 == name).count() > 1 {
                format!("{} · {folder}", engine.name()).into()
            } else {
                engine.name().into()
            };
            ConnectionChoice {
                name: name.to_owned().into(),
                detail,
            }
        })
        .collect()
}

impl ConnectionChoice {
    fn menu_item(self, active: bool) -> PopupMenuItem {
        let label = format!("{}, {}", self.name, self.detail);
        PopupMenuItem::element(move |_, cx| {
            let theme = cx.theme();
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(9.))
                .py(px(5.))
                .pl(px(4.))
                .child(
                    pane()
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(13.))
                                .line_height(px(16.))
                                .font_weight(FontWeight::MEDIUM)
                                .truncate()
                                .child(self.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(14.))
                                .text_color(theme.muted_foreground)
                                .truncate()
                                .child(self.detail.clone()),
                        ),
                )
                .child(
                    div()
                        .size(px(14.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border_1()
                        .border_color(theme.muted_foreground)
                        .children(active.then(|| {
                            div()
                                .size(px(8.))
                                .rounded_full()
                                .bg(theme.popover_foreground)
                        })),
                )
        })
        // Use the leading icon slot so the menu keeps native checked semantics
        // and scrolls to the active connection without adding a second marker.
        .icon(IconName::Database)
        .accessibility_label(label)
        .checked(active)
    }
}

impl Workbench {
    pub(super) fn toggle_sidebar(
        &mut self,
        view: SidebarView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = !self.explorer_open || self.sidebar_view != view;
        self.sidebar_view = view;
        self.set_explorer_visible(open, window, cx);
        self.scroll_to_explorer_selection();
    }

    pub(super) fn title_controls(&self, window: &Window, cx: &Context<Self>) -> TitleBar {
        let width = window.viewport_size().width;
        let labeled = width >= HEADER_LABELS_MIN_WIDTH;
        let show_pinned = width >= HEADER_PINNED_MIN_WIDTH;
        let keyboard = window.last_input_was_keyboard();
        let preferences = self.preferences;
        let mac_inset = if cfg!(target_os = "macos") && !window.is_fullscreen() {
            px(87.)
        } else {
            px(0.)
        };
        let center_inset = if window.is_fullscreen() {
            px(12.)
        } else if cfg!(target_os = "macos") {
            mac_inset
        } else {
            px(12.)
        };
        let new_connection = if labeled {
            command("new-profile", IconName::Plus, "New connection")
        } else {
            hover_hint(
                icon_button("new-profile", IconName::Plus, "New connection").w(HEADER_CONTROL),
                "New connection",
                Some((&NewConnection, "DataStudioWorkbench")),
            )
        };
        let owner = cx.weak_entity();
        let connections = div()
            .flex()
            .items_center()
            .min_w_0()
            .flex_1()
            .gap(px(8.))
            .child(
                header_button(new_connection, keyboard, cx)
                    .disabled(self.profile_limit_reached())
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.open_profile_editor(None, window, cx);
                    })),
            )
            .when(!self.profiles.is_empty(), |bar| {
                bar.child(self.connection_switcher(labeled, keyboard, cx))
            });
        let tools = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(4.))
            .p(px(2.))
            .rounded(px(8.))
            .border_1()
            .border_color(cx.theme().title_bar_border)
            .bg(cx.theme().background.opacity(0.55))
            .child(self.workspace_tool(WorkspaceTool::Explorer, keyboard, cx))
            .children(
                (show_pinned && preferences.pin_files)
                    .then(|| self.workspace_tool(WorkspaceTool::Files, keyboard, cx)),
            )
            .children(
                (show_pinned && preferences.pin_output)
                    .then(|| self.workspace_tool(WorkspaceTool::Output, keyboard, cx)),
            )
            .child(self.tools_menu(keyboard, cx));
        let mut actions = div().flex().items_center().gap(px(8.)).pr_3();
        actions = actions
            .when(preferences.pin_docs && width >= px(780.), |actions| {
                actions.child(hover_hint(
                    header_icon(
                        "open-documentation",
                        IconName::BookOpen,
                        "Documentation",
                        false,
                        keyboard,
                        cx,
                    )
                    .on_click(cx.listener(|view, _, w, cx| view.open_documentation(None, w, cx))),
                    "Documentation",
                    Some((&OpenDocumentation, "DataStudioWorkbench")),
                ))
            })
            .when(preferences.pin_assistant, |d| {
                d.child(hover_hint(
                    header_icon(
                        "workspace-assistant",
                        IconName::Sparkles,
                        "SQL Assistant",
                        false,
                        keyboard,
                        cx,
                    )
                    .on_click(cx.listener(|view, _, window, cx| view.open_assistant(window, cx))),
                    "SQL Assistant",
                    Some((&OpenAssistant, "DataStudioWorkbench")),
                ))
            })
            .child(hover_hint(
                header_icon(
                    "workspace-search",
                    IconName::Search,
                    "Quick Open",
                    false,
                    keyboard,
                    cx,
                )
                .on_click(cx.listener(|view, _, window, cx| view.show_quick_open(window, cx))),
                "Quick Open",
                Some((&QuickOpen, "DataStudioWorkbench")),
            ))
            .child(settings::gear(keyboard, cx));
        if crate::desktop::updates::Target::current().is_some()
            && (!narrow_shell(width) || self.show_update_control())
        {
            actions =
                actions.child(self.update_button(width < px(1080.), keyboard, cx.weak_entity()));
        }
        TitleBar::new()
            .on_close_window(move |_, window, cx| {
                let _ = owner.update(cx, |view, cx| view.request_quit(window, cx));
            })
            .bg(cx.theme().title_bar)
            .h(HEADER_HEIGHT)
            .pl(center_inset)
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .flex_1()
                    .gap(px(if labeled { 16. } else { 10. }))
                    .child(connections)
                    .child(tools)
                    // Balance the native inset without pushing the actions away from the edge.
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .ml(center_inset)
                            .justify_end()
                            .child(actions),
                    ),
            )
    }

    fn connection_switcher(
        &self,
        labeled: bool,
        keyboard: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let entries: Vec<_> = self
            .profiles
            .iter()
            .map(|profile| {
                let folder = profile
                    .folder
                    .as_ref()
                    .and_then(|folder| folder.path().file_name())
                    .and_then(|name| name.to_str())
                    .unwrap_or("Unsaved workspace");
                (
                    profile.draft.value(Field::Name),
                    profile.draft.engine,
                    folder,
                )
            })
            .collect();
        let active = self.active;
        let choices = connection_menu_choices(&entries);
        let current = active.map_or("Connections", |index| entries[index].0);
        let button = if labeled {
            command("switch-connection", IconName::Database, current.to_owned())
                .max_w(px(166.))
                .dropdown_caret(true)
        } else {
            icon_button("switch-connection", IconName::Database, "Switch connection")
                .w(HEADER_CONTROL)
        };
        let owner = cx.weak_entity();
        header_button(button, keyboard, cx)
            .accessibility_label(format!("Switch connection, {current}"))
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu
                    .accessibility_label("Connections")
                    .min_w(px(244.))
                    .max_w(px(280.))
                    .scrollable(true);
                for (index, choice) in choices.iter().cloned().enumerate() {
                    let owner = owner.clone();
                    menu = menu.item(choice.menu_item(active == Some(index)).on_click(
                        move |_, window, cx| {
                            let _ = owner.update(cx, |view, cx| {
                                view.shell_focus.focus(window, cx);
                                view.activate_explorer_node(index, NodeKind::Profile, window, cx);
                            });
                        },
                    ));
                }
                menu
            })
    }

    fn workspace_tool(
        &self,
        tool: WorkspaceTool,
        keyboard: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let label = tool.label();
        let open = tool.open(self);
        let action = tool.action();
        hover_hint(
            header_icon(
                ("workspace-tool", tool as usize),
                tool.icon(),
                label,
                open,
                keyboard,
                cx,
            )
            .aria_expanded(open)
            .when(matches!(tool, WorkspaceTool::Explorer), |button| {
                button.track_focus(
                    &self
                        .explorer_toggle_focus
                        .clone()
                        .tab_index(0)
                        .tab_stop(true),
                )
            }),
            label,
            Some((action.as_ref(), "DataStudioWorkbench")),
        )
        .on_click(cx.listener(move |view, _, window, cx| tool.toggle(view, window, cx)))
    }

    fn tools_menu(&self, keyboard: bool, cx: &Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        header_button(
            icon_button("workspace-tools", IconName::Ellipsis, "Workspace tools").w(HEADER_CONTROL),
            keyboard,
            cx,
        )
        .dropdown_menu(move |mut menu, _, cx| {
            let Some(owner) = owner.upgrade() else {
                return menu;
            };
            let view = owner.read(cx);
            menu = menu
                .accessibility_label("Workspace tools")
                .action_context(view.shell_focus.clone())
                .min_w(px(286.));
            for tool in [
                WorkspaceTool::Explorer,
                WorkspaceTool::Files,
                WorkspaceTool::Output,
            ] {
                menu = menu.item(
                    workspace_command(tool.icon(), tool.label(), tool.action())
                        .checked(tool.open(view)),
                );
            }
            menu.separator()
                .item(workspace_command(
                    IconName::BookOpen,
                    "Documentation",
                    Box::new(OpenDocumentation),
                ))
                .item(workspace_command(
                    IconName::Sparkles,
                    "SQL Assistant…",
                    Box::new(OpenAssistant),
                ))
                .item(workspace_command(
                    IconName::FolderOpen,
                    "Open query file…",
                    Box::new(query::OpenQueryFile),
                ))
                .item(workspace_command(
                    IconName::Settings,
                    "Workspace settings…",
                    Box::new(OpenWorkspaceSettings),
                ))
        })
    }

    pub(super) fn open_query_file_for_active_profile(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.active {
            self.open_query_file(index, window, cx);
        } else {
            window.show_toast(
                ToastMessage::info("Select a connection in Explorer before opening a query file."),
                cx,
            );
        }
    }

    pub(super) fn open_ai_settings(&self, mcp: bool, window: &mut Window, cx: &mut Context<Self>) {
        settings::ai_settings(cx.entity(), mcp, window, cx);
    }
    pub(super) fn open_workspace_settings(&self, window: &mut Window, cx: &mut Context<Self>) {
        settings::open(
            cx.entity(),
            self.preferences.pinned_page.unwrap_or_default(),
            window,
            cx,
        );
    }
}

fn preference_checkbox(
    label: &'static str,
    draft: &Entity<Preferences>,
    field: fn(&mut Preferences) -> &mut bool,
    cx: &App,
) -> Checkbox {
    let draft = draft.clone();
    let mut preferences = *draft.read(cx);
    Checkbox::new(label)
        .large()
        .text_size(px(13.25))
        .label(label)
        .checked(*field(&mut preferences))
        .on_change(move |value: &bool, _, cx| {
            draft.update(cx, |preferences, cx| {
                *field(preferences) = *value;
                cx.notify();
            });
        })
}

fn workspace_settings(draft: &Entity<Preferences>, cx: &App) -> Div {
    let preferences = draft.read(cx);
    pane()
        .gap(px(20.))
        .child(
            settings::section("Toolbar shortcuts", cx)
                .child(preference_checkbox(
                    "Pin Documentation",
                    draft,
                    |p| &mut p.pin_docs,
                    cx,
                ))
                .child(preference_checkbox(
                    "Pin SQL Assistant",
                    draft,
                    |p| &mut p.pin_assistant,
                    cx,
                ))
                .child(
                    Label::new("Choose which tools appear in the workspace header.")
                        .text_color(cx.theme().muted_foreground),
                )
                .child(preference_checkbox(
                    "Pin Query Files",
                    draft,
                    |p| &mut p.pin_files,
                    cx,
                ))
                .child(preference_checkbox(
                    "Pin Database Output",
                    draft,
                    |p| &mut p.pin_output,
                    cx,
                )),
        )
        .child(
            settings::section("Toolbar preview", cx)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(16.))
                        .h(px(46.))
                        .rounded(px(6.))
                        .bg(cx.theme().title_bar)
                        .text_color(cx.theme().muted_foreground)
                        .child(Icon::new(IconName::PanelLeft).size(px(16.)))
                        .children(
                            [WorkspaceTool::Files, WorkspaceTool::Output]
                                .into_iter()
                                .zip([preferences.pin_files, preferences.pin_output])
                                .filter(|(_, pin)| *pin)
                                .map(|(tool, _)| Icon::new(tool.icon()).size(px(16.))),
                        )
                        .child(Icon::new(IconName::Ellipsis).size(px(16.))),
                )
                .child(
                    Label::new("Unpinned tools stay available in Workspace tools.")
                        .text_color(cx.theme().muted_foreground),
                ),
        )
}

fn dock_choice(
    draft: &Entity<Preferences>,
    dock: OutputDock,
    label: &'static str,
    cx: &App,
) -> Button {
    let draft = draft.clone();
    let active = draft.read(cx).output_dock == dock;
    let ink = if active {
        cx.theme().primary
    } else {
        cx.theme().muted_foreground
    };
    Button::new(("workspace-output-dock", dock as usize))
        .ghost()
        .border_1()
        .rounded(px(6.))
        .border_color(if active { ink } else { cx.theme().border })
        .w(px(96.))
        .h(px(74.))
        .accessibility_label(label)
        .toggled(active)
        .child(
            pane()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .w(px(46.))
                        .h(px(30.))
                        .rounded(px(3.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(ink)
                        .when(dock == OutputDock::Bottom, |p| p.flex_col().justify_end())
                        .when(dock == OutputDock::Right, |p| p.justify_end())
                        .child(div().bg(ink.alpha(0.65)).when_else(
                            dock == OutputDock::Bottom,
                            |p| p.h(px(10.)).w_full(),
                            |p| p.w(px(15.)).h_full(),
                        )),
                )
                .child(label),
        )
        .on_click(move |_, _, cx| {
            draft.update(cx, |preferences, cx| {
                preferences.output_dock = dock;
                cx.notify();
            })
        })
}

fn query_settings(draft: &Entity<Preferences>, cx: &App) -> Div {
    let choices = [
        (OutputDock::Bottom, "Bottom"),
        (OutputDock::Left, "Left"),
        (OutputDock::Right, "Right"),
    ]
    .map(|(dock, label)| dock_choice(draft, dock, label, cx));
    let execution = settings::section("Query execution", cx)
        .child(preference_checkbox("Open Database Output on Run", draft, |p| &mut p.open_output_on_run,cx))
        .child(Label::new("DataStudio checks selected SQL against the connection’s permissions before running it.")
            .text_color(cx.theme().muted_foreground));
    let layout = settings::section("Results layout", cx)
        .child(preference_checkbox(
            "Show Output in the workspace footer",
            draft,
            |p| &mut p.output_in_footer,
            cx,
        ))
        .child(Label::new("Output dock").text_color(cx.theme().muted_foreground))
        .child(div().flex().flex_wrap().gap_2().children(choices));
    pane().gap(px(20.)).child(execution).child(layout)
}

pub(super) use super::commands::shortcuts;

#[cfg(test)]
mod tests {
    use super::{Engine, NodeKind, QueryId, SidebarView, connection_menu_choices};

    #[test]
    fn connection_picker_distinguishes_saved_connections_with_the_same_name() {
        let choices = connection_menu_choices(&[
            ("Development", Engine::Postgres, "Development"),
            ("Development", Engine::Postgres, "Development-2"),
            ("Local", Engine::Sqlite, "Local"),
        ]);
        assert_eq!(
            choices
                .iter()
                .map(|choice| (choice.name.as_ref(), choice.detail.as_ref()))
                .collect::<Vec<_>>(),
            [
                ("Development", "PostgreSQL · Development"),
                ("Development", "PostgreSQL · Development-2"),
                ("Local", "SQLite"),
            ],
        );
    }

    #[test]
    fn connection_marker_preserves_the_checked_item_and_leading_icon() {
        let choices = connection_menu_choices(&[
            ("Development", Engine::Postgres, "Development"),
            ("Development", Engine::Postgres, "Development-2"),
        ]);
        for (index, choice) in choices.into_iter().enumerate() {
            let super::PopupMenuItem::ElementItem { checked, icon, .. } =
                choice.menu_item(index == 1)
            else {
                panic!("expected a connection row");
            };
            assert_eq!(checked, index == 1);
            assert!(icon.is_some());
        }
    }

    #[test]
    fn files_view_keeps_connection_and_query_rows() {
        for kind in [
            NodeKind::Profile,
            NodeKind::Query,
            NodeKind::QueryFiles,
            NodeKind::QueryEntry(QueryId(0)),
        ] {
            assert!(SidebarView::Files.permits(kind));
        }
        for kind in [
            NodeKind::DatabaseObjects,
            NodeKind::Namespace,
            NodeKind::Live(0, 0),
            NodeKind::Detail(0, 0),
        ] {
            assert!(!SidebarView::Files.permits(kind));
            assert!(SidebarView::Explorer.permits(kind));
        }
    }
}
