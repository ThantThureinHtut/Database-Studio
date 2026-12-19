use super::*;
use crate::desktop::assistant::Provider;
mod ai;
use gpui_kit::component::{
    ThemeMode,
    input::{EditorState, Input, InputEvent, InputState},
};

mod backup;
mod grid;
mod navigation;
pub(in crate::desktop::workbench::workspace_controls) mod plugins;
mod preview;
mod quick;
pub(super) use navigation::Page;
use navigation::{Navigation, render};
pub(super) use quick::gear;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    App,
    Sql,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Dark,
    Light,
    Bearded,
}

impl Filter {
    fn matches(self, theme: Option<Appearance>, mode: ThemeMode) -> bool {
        match self {
            Self::All => true,
            Self::Dark => {
                theme.is_some_and(|value| value != Appearance::System && !value.is_light(mode))
            }
            Self::Light => {
                theme.is_some_and(|value| value != Appearance::System && value.is_light(mode))
            }
            Self::Bearded => matches!(theme, Some(Appearance::Bearded(_))),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::Bearded => "Bearded",
        }
    }
}

// The workbench owns only saved preferences. Closing the dialog drops this draft.
struct Settings {
    ai: ai::Draft,
    draft: Entity<Preferences>,
    applied: bool,
    nav: Navigation,
    grid: grid::Fields,
    plugins: plugins::Browser,
    fields: [Entity<InputState>; 3],
    _changes: Vec<Subscription>,
    scope: Scope,
    filter: Filter,
    search: Entity<InputState>,
    theme_scroll: ScrollHandle,
    theme_focus: FocusHandle,
    editor_fields: editor_style::EditorFields,
    preview: Option<Entity<EditorState>>,
    _search: Subscription,
}

fn dialog_size(viewport: Size<Pixels>) -> Size<Pixels> {
    size(
        (viewport.width - px(32.)).clamp(px(0.), px(900.)),
        (viewport.height - px(40.)).clamp(px(0.), px(700.)),
    )
}

#[derive(Debug, PartialEq, Eq)]
enum Pending {
    Invalid,
    Clean,
    Changed(Preferences),
}

impl Pending {
    fn compare(saved: Preferences, draft: Preferences, valid: bool) -> Self {
        if !valid {
            Self::Invalid
        } else if saved == draft {
            Self::Clean
        } else {
            Self::Changed(draft)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResetTarget {
    Toolbar,
    Queries,
    AppTheme,
    SqlText,
    Editor,
    Grid,
    Updates,
    Plugins,
    All,
}

impl ResetTarget {
    fn for_page(page: Page, scope: Scope) -> Option<Self> {
        match page {
            Page::Themes => Some(match scope {
                Scope::App => Self::AppTheme,
                Scope::Sql => Self::SqlText,
            }),
            Page::Workspace => Some(Self::Toolbar),
            Page::Queries => Some(Self::Queries),
            Page::Editor => Some(Self::Editor),
            Page::Grid => Some(Self::Grid),
            Page::Updates => Some(Self::Updates),
            Page::Plugins => Some(Self::Plugins),
            Page::Shortcuts | Page::Providers | Page::Mcp | Page::Backup => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::AppTheme => "Reset app theme",
            Self::SqlText => "Reset SQL colors",
            Self::Editor => "Reset editor",
            Self::Toolbar => "Reset toolbar",
            Self::Queries => "Reset queries",
            Self::Grid => "Reset grid",
            Self::Updates => "Reset updates",
            Self::Plugins => "Reset plugins",
            Self::All => "Reset all",
        }
    }

    fn changed(self, saved: Preferences, draft: Preferences) -> bool {
        self.replace_from(draft, saved) != draft
    }

    fn reset(self, draft: Preferences) -> Preferences {
        self.replace_from(draft, Preferences::default())
    }

    fn replace_from(self, draft: Preferences, source: Preferences) -> Preferences {
        match self {
            Self::AppTheme => Preferences {
                appearance: source.appearance,
                ..draft
            },
            Self::SqlText => Preferences {
                sql_theme: source.sql_theme,
                ..draft
            },
            Self::Editor => Preferences {
                editor: source.editor,
                ..draft
            },
            Self::Toolbar => Preferences {
                pin_files: source.pin_files,
                pin_docs: source.pin_docs,
                pin_assistant: source.pin_assistant,
                pin_output: source.pin_output,
                ..draft
            },
            Self::Queries => Preferences {
                output_dock: source.output_dock,
                output_in_footer: source.output_in_footer,
                open_output_on_run: source.open_output_on_run,
                ..draft
            },
            Self::Grid => Preferences {
                grid: source.grid,
                ..draft
            },
            Self::Updates => Preferences {
                updates: source.updates,
                ..draft
            },
            Self::Plugins => plugins::replace(draft, source.packs),
            Self::All => source,
        }
    }

    fn includes_editor(self) -> bool {
        matches!(self, Self::Editor | Self::All)
    }

    fn available(self, draft: Preferences, valid: bool) -> bool {
        self.changed(Preferences::default(), draft) || (self.includes_editor() && !valid)
    }
}

impl Settings {
    // Only Font and Appearance display SQL. Share one read-only editor for
    // those two pages and leave it unallocated in the usual grid dialog.
    fn preview(state: &Entity<Self>, window: &mut Window, cx: &mut App) -> Entity<EditorState> {
        if let Some(preview) = &state.read(cx).preview {
            return preview.clone();
        }
        let preview = cx.new(|cx| preview::editor(window, cx));
        state.update(cx, |settings, _| settings.preview = Some(preview.clone()));
        preview
    }

    fn reset(&mut self, target: ResetTarget, window: &mut Window, cx: &mut Context<Self>) {
        let next = target.reset(*self.draft.read(cx));
        self.draft.update(cx, |draft, cx| {
            *draft = next;
            cx.notify();
        });
        // Numeric inputs can contain unfinished text, even when the draft is already at defaults.
        if matches!(target, ResetTarget::Grid | ResetTarget::All) {
            self.grid.reset(next.grid, window, cx);
        }
        if target.includes_editor() {
            self.editor_fields.set_style(next.editor, window, cx);
        }
        cx.notify();
    }

    fn pending(&self, owner: &Entity<Workbench>, cx: &App) -> Pending {
        if !self.ai.valid(cx) || !self.grid.valid(self.draft.read(cx).grid, cx) {
            return Pending::Invalid;
        }
        if self.ai.changed(owner.read(cx), cx) && self.editor_fields.valid(cx) {
            return Pending::Changed(*self.draft.read(cx));
        }
        Pending::compare(
            owner.read(cx).preferences,
            *self.draft.read(cx),
            self.editor_fields.valid(cx),
        )
    }
}

pub(super) fn open(owner: Entity<Workbench>, page: Page, window: &mut Window, cx: &mut App) {
    open_page(owner, page, window, cx)
}
pub(super) fn ai_settings(owner: Entity<Workbench>, mcp: bool, window: &mut Window, cx: &mut App) {
    open_page(
        owner,
        if mcp { Page::Mcp } else { Page::Providers },
        window,
        cx,
    )
}
pub(in crate::desktop::workbench) fn open_updates(
    owner: Entity<Workbench>,
    w: &mut Window,
    cx: &mut App,
) {
    open_page(owner, Page::Updates, w, cx)
}
pub(in crate::desktop::workbench) fn open_plugins(
    owner: Entity<Workbench>,
    w: &mut Window,
    cx: &mut App,
) {
    open_page(owner, Page::Plugins, w, cx)
}
fn open_page(owner: Entity<Workbench>, page: Page, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| {
        let saved = owner.read(cx).preferences;
        let state = cx.new(|cx: &mut Context<Settings>| {
            let draft = cx.new(|_| saved);
            let search = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Search themes")
                    .validate(|text, _| text.chars().count() <= 100)
            });
            let search_changes = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
            let mut changes = Vec::new();
            let fields =
                ["Search settings", "Search all plugins", "Search shortcuts"].map(|hint| {
                    let input = cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder(hint)
                            .validate(|text, _| text.len() <= 128)
                    });
                    changes.push(cx.subscribe(&input, |s, i, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            let text = i.read(cx).value().to_lowercase();
                            if i == s.fields[0] {
                                s.nav.search(&text);
                            }
                            if i == s.fields[1] {
                                s.plugins.select_match(&text, s.draft.read(cx).packs);
                            }
                            cx.notify();
                        }
                    }));
                    input
                });
            Settings {
                applied: false,
                ai: ai::Draft::new(owner.read(cx).ai.provider, window, cx),
                nav: Navigation::new(page),
                fields,
                _changes: changes,
                grid: grid::Fields::new(&draft, window, cx),
                plugins: Default::default(),
                scope: Scope::App,
                filter: Filter::All,
                search,
                theme_scroll: ScrollHandle::new(),
                theme_focus: cx.focus_handle(),
                editor_fields: editor_style::EditorFields::new(&draft, window, cx),
                draft,
                preview: None,
                _search: search_changes,
            }
        });
        let initial_focus = std::cell::Cell::new(true);
        crate::desktop::dialog::open(window, cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                state.read(cx).search_focus(cx).focus(window, cx);
            }
            let state = state.clone();
            let owner = owner.clone();
            let frame = dialog_size(window.viewport_size());
            let actions = footer(&owner, &state, cx);
            dialog
                .bg(cx.theme().background)
                .rounded(px(13.))
                .w(frame.width)
                .h(frame.height)
                .centered()
                .entrance(DialogEntrance::None)
                .p(px(0.))
                .gap(px(0.))
                .overflow_hidden()
                .overlay_closable(false)
                .on_ok(|_, _, _| false)
                .content(move |content, window, cx| {
                    content
                        .min_h_0()
                        .flex_1()
                        .px(px(0.))
                        .gap_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .h(px(31.))
                                .items_center()
                                .pl(px(18.))
                                .flex_shrink_0()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::BOLD)
                                .child("Settings – DataStudio"),
                        )
                        .child(render(&owner, &state, frame, window, cx))
                })
                .footer(actions)
        });
    });
}

fn reset_button(state: &Entity<Settings>, target: ResetTarget, cx: &App) -> Button {
    let settings = state.read(cx);
    let available = target.available(*settings.draft.read(cx), settings.editor_fields.valid(cx))
        || (matches!(target, ResetTarget::Grid | ResetTarget::All)
            && !settings.grid.valid(settings.draft.read(cx).grid, cx));
    let state = state.clone();
    let button = if target == ResetTarget::All {
        crate::desktop::dialog::action_button("reset-workspace-settings").outline()
    } else {
        // Inline links have room for the exact scope, even on a narrow page.
        Button::new(("reset-page", target as usize))
            .h(px(26.))
            .px(px(8.))
            .icon(Icon::new(IconName::RotateCw).size(px(14.)))
            .custom(
                ButtonCustomVariant::new(cx)
                    .foreground(cx.theme().link)
                    .hover(cx.theme().link.opacity(0.10))
                    .active(cx.theme().link.opacity(0.16)),
            )
    };
    button
        .label(target.label())
        .accessibility_label(target.label())
        .disabled(!available)
        .on_click(move |_, window, cx| {
            state.update(cx, |settings, cx| settings.reset(target, window, cx));
        })
}

fn apply(
    owner: &Entity<Workbench>,
    state: &Entity<Settings>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let next = match state.read(cx).pending(owner, cx) {
        Pending::Invalid => return false,
        Pending::Clean => return true,
        Pending::Changed(next) => next,
    };
    owner.update(cx, |view, cx| {
        if state.update(cx, |s, cx| s.ai.save(view, window, cx)) {
            view.refresh_models(window, cx);
        }
        if view.preferences != next {
            if view.preferences.appearance != next.appearance {
                next.appearance.select(window, cx);
            }
            view.preferences = next;
            view.persist_session(window, cx);
        }
        cx.notify();
    });
    state.update(cx, |s, cx| {
        s.applied = true;
        cx.notify();
    });
    true
}

fn footer(owner: &Entity<Workbench>, state: &Entity<Settings>, cx: &App) -> Div {
    let settings = state.read(cx);
    let pending = settings.pending(owner, cx);
    let status = match pending {
        Pending::Invalid if !settings.ai.valid(cx) => "Check the key in AI providers.",
        Pending::Invalid if !settings.grid.valid(settings.draft.read(cx).grid, cx) => {
            "Check the grid values."
        }
        Pending::Invalid => "Check the values in Font.",
        Pending::Clean if settings.applied => "Changes applied",
        _ => "",
    };
    let save = |id: &'static str, label: &'static str, close: bool| {
        let owner = owner.clone();
        let state = state.clone();
        crate::desktop::dialog::action_button(id)
            .h(px(28.))
            .w(px(72.))
            .text_size(px(13.25))
            .label(label)
            .when_else(
                close,
                |b| {
                    b.custom(
                        ButtonCustomVariant::new(cx)
                            .color(rgb(0x386fdc).into())
                            .foreground(rgb(0xffffff).into())
                            .hover(rgb(0x3265cb).into())
                            .active(rgb(0x2858ba).into()),
                    )
                    .when(pending != Pending::Invalid, |b| b.bg(rgb(0x386fdc)))
                },
                |b| b.outline(),
            )
            .disabled(pending == Pending::Invalid || (!close && pending == Pending::Clean))
            .on_click(move |_, w, cx| {
                if apply(&owner, &state, w, cx) && close {
                    w.close_dialog(cx);
                }
            })
    };
    div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .h(px(50.))
        .px(px(14.))
        .gap(px(12.))
        .border_t_1()
        .border_color(cx.theme().border)
        .child(reset_button(state, ResetTarget::All, cx))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(px(12.))
                .text_color(if pending == Pending::Invalid {
                    cx.theme().danger
                } else {
                    cx.theme().muted_foreground
                })
                .child(status),
        )
        .child(
            crate::desktop::dialog::action_button("cancel-workspace-settings")
                .w(px(72.))
                .h(px(28.))
                .outline()
                .text_size(px(13.25))
                .label("Cancel")
                .on_click(|_, w, cx| w.close_dialog(cx)),
        )
        .child(save("apply-settings", "Apply", false))
        .child(save("ok-settings", "OK", true))
}

pub(in crate::desktop::workbench) fn section(title: &'static str, cx: &App) -> Div {
    pane().gap(px(10.)).flex_shrink_0().child(
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(Label::new(title).font_weight(FontWeight::SEMIBOLD))
            .child(div().flex_1().h(px(1.)).bg(cx.theme().border)),
    )
}

fn tab_style(selected: bool, cx: &App) -> ButtonCustomVariant {
    let theme = cx.theme();
    if selected {
        ButtonCustomVariant::new(cx)
            .color(theme.accent)
            .foreground(theme.accent_foreground)
            .hover(theme.accent)
            .active(theme.accent)
    } else {
        ButtonCustomVariant::new(cx)
            .foreground(theme.muted_foreground)
            .hover_foreground(theme.foreground)
            .hover(theme.button_hover)
            .active(theme.button_active)
    }
}

fn change_dot(changed: bool, cx: &App) -> Div {
    div()
        .size(px(6.))
        .flex_shrink_0()
        .rounded_full()
        .when(changed, |dot| dot.bg(cx.theme().primary))
}

fn scope_switch(state: &Entity<Settings>, saved: Preferences, cx: &App) -> Div {
    let settings = state.read(cx);
    let draft = *settings.draft.read(cx);
    let tabs = [
        (
            Scope::App,
            "Whole app",
            IconName::PanelLeft,
            ResetTarget::AppTheme,
        ),
        (
            Scope::Sql,
            "SQL text only",
            IconName::FileCode,
            ResetTarget::SqlText,
        ),
    ];
    div()
        .flex()
        .items_center()
        .gap_1()
        .p(px(3.))
        .rounded(px(7.))
        .bg(cx.theme().secondary)
        .children(tabs.map(|(scope, label, icon, target)| {
            let state = state.clone();
            let selected = settings.scope == scope;
            Button::new(("theme-scope", scope as usize))
                .accessibility_label(label)
                .custom(tab_style(selected, cx))
                .when(selected, |b| b.bg(cx.theme().selection))
                .toggled(selected)
                .h(px(30.))
                .px(px(9.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(selected, |b| b.font_weight(FontWeight::SEMIBOLD))
                        .child(Icon::new(icon).size(px(15.)))
                        .child(label)
                        .child(change_dot(target.changed(saved, draft), cx)),
                )
                .border_1()
                .border_color(if selected {
                    cx.theme().primary
                } else {
                    cx.theme().transparent
                })
                .on_click(move |_, w, cx| {
                    state.update(cx, |settings, cx| {
                        settings.theme_focus.focus(w, cx);
                        settings.scope = scope;
                        cx.notify();
                    })
                })
        }))
}

fn adjacent(current: Option<usize>, len: usize, up: bool) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match (current, up) {
        (Some(i), true) => i.saturating_sub(1),
        (Some(i), false) => (i + 1).min(last),
        (None, true) => last,
        (None, false) => 0,
    })
}

fn set_theme(draft: &Entity<Preferences>, scope: Scope, choice: Option<Appearance>, cx: &mut App) {
    draft.update(cx, |prefs, cx| {
        if scope == Scope::Sql {
            prefs.sql_theme = choice;
        } else if let Some(choice) = choice {
            prefs.appearance = choice;
        }
        cx.notify();
    })
}

fn theme_choices(settings: &Settings, cx: &App) -> (Option<Appearance>, Vec<Option<Appearance>>) {
    let preferences = *settings.draft.read(cx);
    let sql = settings.scope == Scope::Sql;
    let selected = if sql {
        preferences.sql_theme
    } else {
        Some(preferences.appearance)
    };
    let search = settings.search.read(cx).value().to_lowercase();
    let mode = cx.theme().mode;
    let candidates = Appearance::choices()
        .chain(preferences.packs.choices())
        .filter(|choice| !sql || *choice != Appearance::System)
        .map(Some);
    let choices: Vec<_> = sql
        .then_some(None)
        .into_iter()
        .chain(candidates)
        .filter(|&choice| settings.filter.matches(choice, mode))
        .filter(|&choice| {
            choice
                .map_or("Follow app theme", Appearance::label)
                .to_lowercase()
                .contains(search.trim())
        })
        .collect();
    (selected, choices)
}

fn move_theme(state: &Entity<Settings>, up: bool, w: &Window, cx: &mut App) {
    let s = state.read(cx);
    if !s.search.read(cx).focus_handle(cx).is_focused(w) && !s.theme_focus.is_focused(w) {
        return;
    }
    let (selected, choices) = theme_choices(s, cx);
    let current = choices.iter().position(|&c| c == selected);
    if let Some(index) = adjacent(current, choices.len(), up) {
        s.theme_scroll.scroll_to_item(index);
        let (draft, scope) = (s.draft.clone(), s.scope);
        set_theme(&draft, scope, choices[index], cx);
    }
    cx.stop_propagation();
}

fn gallery(
    state: &Entity<Settings>,
    preview: &Entity<EditorState>,
    frame: Size<Pixels>,
    cx: &App,
) -> Div {
    use gpui_kit::component::input::{MoveDown, MoveUp};
    let settings = state.read(cx);
    let preferences = *settings.draft.read(cx);
    let (selected, choices) = theme_choices(settings, cx);
    let up = state.clone();
    let down = state.clone();
    let keys = state.clone();
    let stacked = frame.width < px(600.)
        || frame.height < px(500.)
        || (frame.width < px(785.) && frame.height < px(550.));
    let filters = [Filter::All, Filter::Dark, Filter::Light, Filter::Bearded].map(|filter| {
        let state = state.clone();
        Button::new(("theme-filter", filter as usize))
            .label(filter.label())
            .small()
            .ghost()
            .h(px(25.))
            .px(px(8.))
            .when(settings.filter == filter, |b| b.bg(cx.theme().selection))
            .toggled(settings.filter == filter)
            .on_click(move |_, w, cx| {
                state.update(cx, |settings, cx| {
                    settings.theme_focus.focus(w, cx);
                    settings.filter = filter;
                    cx.notify();
                })
            })
    });
    let count = match choices.len() {
        1 => "1 theme".to_string(),
        n => format!("{n} themes"),
    };
    let results = pane()
        .id((
            "theme-results",
            settings.filter as usize * 2 + settings.scope as usize,
        ))
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&settings.theme_scroll)
        .track_focus(&settings.theme_focus)
        .tab_stop(true)
        .gap(px(3.))
        .when(choices.is_empty(), |list| {
            let missing_pack = settings.filter == Filter::Bearded
                && !Appearance::choices().any(|theme| matches!(theme, Appearance::Bearded(_)));
            let message = if missing_pack {
                "The Bearded theme pack is missing. Reinstall DataStudio to restore it."
            } else {
                "No themes match your search."
            };
            list.child(Label::new(message).text_color(cx.theme().muted_foreground))
        })
        .children(
            choices
                .into_iter()
                .map(|choice| theme_row(settings, choice, choice == selected, cx)),
        );
    let list = pane()
        .gap_2()
        .flex_shrink_0()
        .when_else(stacked, |p| p.w_full().h(px(246.)), |p| p.w(px(264.)))
        .child(
            Input::new(&settings.search)
                .aria_label("Search themes")
                .h(px(30.))
                .prefix(Icon::new(IconName::Search).small()),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(3.))
                .items_center()
                .children(filters),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(cx.theme().muted_foreground)
                .child(count),
        )
        .child(results);
    div().size_full().child(
        div()
            .id("theme-panel")
            .capture_action(move |_: &MoveUp, w, cx| move_theme(&up, true, w, cx))
            .capture_action(move |_: &MoveDown, w, cx| move_theme(&down, false, w, cx))
            .capture_key_down(move |event: &KeyDownEvent, w, cx| {
                if event.keystroke.modifiers == Modifiers::default() {
                    match event.keystroke.key.as_str() {
                        "up" => move_theme(&keys, true, w, cx),
                        "down" => move_theme(&keys, false, w, cx),
                        _ => {}
                    }
                }
            })
            .size_full()
            .flex()
            .gap(px(18.))
            .min_h_0()
            .when(stacked, |panel| panel.flex_col().overflow_y_scroll())
            .child(list)
            .child(theme_preview(settings, preferences, preview, cx)),
    )
}

fn theme_row(settings: &Settings, choice: Option<Appearance>, active: bool, cx: &App) -> Button {
    let scope = settings.scope;
    let focus = settings.theme_focus.clone();
    let preferences = settings.draft.read(cx);
    let draft = settings.draft.clone();
    let label = choice.map_or("Follow app theme", Appearance::label);

    let palette = choice
        .unwrap_or(preferences.appearance)
        .swatches(cx.theme().mode);
    Button::new(SharedString::from(format!("theme-card-{label}")))
        .ghost()
        .w_full()
        .h(px(34.))
        .px(px(8.))
        .flex_shrink_0()
        .accessibility_label(label)
        .toggled(active)
        .tab_stop(false)
        .focus_ring(false)
        .when(active, |b| b.bg(cx.theme().selection))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(9.))
                .w_full()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .w(px(44.))
                        .h(px(12.))
                        .rounded(px(3.))
                        .overflow_hidden()
                        .flex_shrink_0()
                        .children(palette.map(|ink| div().flex_1().h_full().bg(ink))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(label.strip_prefix("Bearded Theme ").unwrap_or(label)),
                )
                .children(active.then(|| Icon::new(IconName::Check).size(px(14.)))),
        )
        .on_click(move |_, w, cx| {
            focus.focus(w, cx);
            set_theme(&draft, scope, choice, cx);
        })
}

fn theme_preview(
    settings: &Settings,
    preferences: Preferences,
    preview: &Entity<EditorState>,
    cx: &App,
) -> Div {
    let colors = preferences.appearance.preview_palette(cx);
    let app = preferences.appearance.label();
    let sql = preferences
        .sql_theme
        .map_or("Follow app theme", Appearance::label);
    let line = |label: &'static str, value: &'static str| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .text_size(px(12.))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            )
            .child(div().min_w_0().truncate().child(value))
    };
    if settings.scope == Scope::Sql {
        return pane()
            .flex_1()
            .min_h(px(320.))
            .gap(px(10.))
            .child(Label::new("SQL text preview").font_weight(FontWeight::SEMIBOLD))
            .child(editor_style::editor_preview(
                preferences,
                preview,
                px(206.),
                cx,
            ))
            .child(line("SQL text", sql))
            .child(
                Label::new("Only the SQL colors change. The app theme sets the background.")
                    .text_color(cx.theme().muted_foreground),
            );
    }
    let column = |name: &'static str, value: &'static str| {
        pane()
            .flex_1()
            .child(div().bg(colors.table_head).px_2().py_1().child(name))
            .child(div().px_2().py_1().child(value))
    };
    pane()
        .flex_1()
        .min_h(px(350.))
        .gap(px(10.))
        .child(Label::new("App preview").font_weight(FontWeight::SEMIBOLD))
        .child(
            pane()
                .overflow_hidden()
                .rounded(px(7.))
                .border_1()
                .border_color(colors.border)
                .bg(colors.background)
                .text_color(colors.foreground)
                .flex_shrink_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(32.))
                        .px_3()
                        .gap_2()
                        .bg(colors.title_bar)
                        .child(Icon::new(IconName::FileText).size(px(14.)))
                        .child("orders.sql"),
                )
                .child(editor_style::editor_preview(
                    preferences,
                    preview,
                    px(158.),
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .border_t_1()
                        .border_color(colors.border)
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(px(12.))
                        .child(column("id", "1024"))
                        .child(column("total", "125.00")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .bg(colors.title_bar)
                        .h(px(26.))
                        .px_3()
                        .text_size(px(12.))
                        .text_color(colors.muted_foreground)
                        .child("1 row")
                        .child("SQL"),
                ),
        )
        .child(line("Whole app", app))
        .child(line("SQL text", sql))
}

#[cfg(test)]
mod tests {
    use super::{
        Appearance, OutputDock, Page, Pending, Preferences, ResetTarget, Scope, dialog_size,
    };
    use gpui_kit::{px, size};

    #[test]
    fn filtered_theme_navigation_handles_empty_missing_and_end_rows() {
        assert_eq!(super::adjacent(None, 0, false), None);
        assert_eq!(super::adjacent(None, 4, false), Some(0));
        assert_eq!(super::adjacent(None, 4, true), Some(3));
        assert_eq!(super::adjacent(Some(1), 4, true), Some(0));
        assert_eq!(super::adjacent(Some(1), 4, false), Some(2));
        assert_eq!(super::adjacent(Some(0), 4, true), Some(0));
        assert_eq!(super::adjacent(Some(3), 4, false), Some(3));
    }

    #[core::prelude::v1::test]
    fn reset_scopes_keep_unrelated_edits() {
        let defaults = Preferences::default();
        let draft = Preferences {
            appearance: Appearance::TokyoNight,
            sql_theme: Some(Appearance::Dracula),
            editor: serde_json::from_value(
                serde_json::json!({"font_size": 18, "line_numbers": false}),
            )
            .unwrap(),
            pin_files: false,
            pin_output: false,
            output_in_footer: false,
            open_output_on_run: false,
            output_dock: OutputDock::Right,
            ..Preferences::default()
        };
        assert_eq!(
            ResetTarget::AppTheme.reset(draft),
            Preferences {
                appearance: Appearance::Dark,
                ..draft
            }
        );
        assert_eq!(
            ResetTarget::SqlText.reset(draft),
            Preferences {
                sql_theme: None,
                ..draft
            }
        );
        assert_eq!(
            ResetTarget::Editor.reset(draft),
            Preferences {
                editor: defaults.editor,
                ..draft
            }
        );
        assert_eq!(
            ResetTarget::Toolbar.reset(draft),
            Preferences {
                pin_files: true,
                pin_output: true,
                ..draft
            }
        );
        assert_eq!(
            ResetTarget::Queries.reset(draft),
            Preferences {
                output_dock: OutputDock::Bottom,
                output_in_footer: true,
                open_output_on_run: true,
                ..draft
            }
        );
        assert_eq!(ResetTarget::All.reset(draft), defaults);
    }

    #[test]
    fn reset_actions_follow_the_active_page_and_theme_tab() {
        assert_eq!(
            ResetTarget::for_page(Page::Themes, Scope::App),
            Some(ResetTarget::AppTheme)
        );
        assert_eq!(
            ResetTarget::for_page(Page::Themes, Scope::Sql),
            Some(ResetTarget::SqlText)
        );
        for scope in [Scope::App, Scope::Sql] {
            assert_eq!(
                ResetTarget::for_page(Page::Workspace, scope),
                Some(ResetTarget::Toolbar)
            );
            assert_eq!(
                ResetTarget::for_page(Page::Editor, scope),
                Some(ResetTarget::Editor)
            );
            assert_eq!(
                ResetTarget::for_page(Page::Queries, scope),
                Some(ResetTarget::Queries)
            );
            assert_eq!(ResetTarget::for_page(Page::Shortcuts, scope), None);
        }
    }

    #[test]
    fn pending_markers_compare_against_last_save_not_defaults() {
        let saved = Preferences {
            appearance: Appearance::TokyoNight,
            ..Preferences::default()
        };
        let mut draft = saved;
        draft.sql_theme = Some(Appearance::Dracula);
        assert!(!ResetTarget::AppTheme.changed(saved, draft));
        assert!(ResetTarget::SqlText.changed(saved, draft));
        let saved = draft;
        assert!(!ResetTarget::SqlText.changed(saved, draft));
        draft = ResetTarget::AppTheme.reset(draft);
        assert!(ResetTarget::AppTheme.changed(saved, draft));
        assert!(!ResetTarget::SqlText.changed(saved, draft));
    }

    #[test]
    fn invalid_numeric_text_can_be_reset_even_at_defaults() {
        let defaults = Preferences::default();
        for target in [ResetTarget::All, ResetTarget::Editor] {
            assert!(!target.available(defaults, true));
            assert!(target.available(defaults, false));
        }
        for target in [ResetTarget::AppTheme, ResetTarget::SqlText] {
            assert!(!target.available(defaults, false));
        }
    }

    #[test]
    fn settings_frame_depends_only_on_window_size() {
        assert_eq!(
            dialog_size(size(px(1120.), px(720.))),
            size(px(900.), px(680.))
        );
        assert_eq!(
            dialog_size(size(px(560.), px(412.))),
            size(px(528.), px(372.))
        );
    }

    #[test]
    fn only_valid_edits_can_be_saved_together() {
        let saved = Preferences::default();
        let mut draft = saved;
        assert_eq!(Pending::compare(saved, draft, true), Pending::Clean);
        draft.sql_theme = Some(Appearance::TokyoNight);
        draft.appearance = Appearance::Light;
        draft.pin_files = false;
        draft.output_in_footer = false;
        assert_eq!(Pending::compare(saved, draft, false), Pending::Invalid);
        assert_eq!(
            Pending::compare(saved, draft, true),
            Pending::Changed(draft)
        );
        assert_eq!(saved, Preferences::default());
        assert_eq!(draft.sql_theme, Some(Appearance::TokyoNight));
    }
}
