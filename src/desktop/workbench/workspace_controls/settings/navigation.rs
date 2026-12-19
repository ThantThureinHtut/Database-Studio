use super::*;
use crate::desktop::chrome::flat_button;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::desktop::workbench::workspace_controls) enum Page {
    Queries,
    #[default]
    Grid,
    Themes,
    Workspace,
    Updates,
    Shortcuts,
    Editor,
    Plugins,
    Providers,
    Mcp,
    Backup,
}
const PAGES: [Page; 11] = [
    Page::Queries,
    Page::Grid,
    Page::Themes,
    Page::Workspace,
    Page::Updates,
    Page::Shortcuts,
    Page::Editor,
    Page::Plugins,
    Page::Providers,
    Page::Mcp,
    Page::Backup,
];
impl Page {
    fn info(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Queries => (
                "Database",
                "Query Execution",
                "run output results dock queries",
            ),
            Self::Grid => (
                "Database",
                "Data Editor and Viewer",
                "limit page size grid history pager pagination position alternate row colors column types font",
            ),
            Self::Themes => (
                "Appearance & Behavior",
                "Appearance",
                "themes dark light SQL text colors bearded",
            ),
            Self::Workspace => (
                "Appearance & Behavior",
                "Menus and Toolbars",
                "pin files explorer output shortcuts workspace customize toolbar",
            ),
            Self::Updates => (
                "Appearance & Behavior",
                "Updates",
                "release download check automatic skip reminder",
            ),
            Self::Shortcuts => ("", "Keymap", "shortcuts keyboard actions"),
            Self::Editor => (
                "Editor",
                "Font",
                "sql editor line height numbers spacing wrapping",
            ),
            Self::Plugins => (
                "",
                "Plugins",
                "extensions install marketplace themes jetbrains vs code",
            ),
            Self::Providers => ("AI", "AI providers", "assistant model api key"),
            Self::Mcp => ("AI", "MCP Server", "tools"),
            Self::Backup => ("", "Backup and Restore", "import export settings file"),
        }
    }
    fn matches(self, q: &str) -> bool {
        let (group, label, keys) = self.info();
        let terms = format!("{group} {label} {keys}").to_lowercase();
        q.split_whitespace().all(|word| terms.contains(word))
    }
}
const GROUPS: [&str; 4] = ["Database", "Appearance & Behavior", "Editor", "AI"];
pub(super) struct Navigation {
    page: Page,
    // At most PAGES.len() entries. None means the unfiltered tree.
    matches: Option<Vec<Page>>,
    back: Vec<Page>,
    forward: Vec<Page>,
    closed: [bool; 4],
}
impl Navigation {
    pub(super) fn new(page: Page) -> Self {
        let mut n = Self {
            page,
            matches: None,
            back: vec![],
            forward: vec![],
            closed: [false, true, true, true],
        };
        n.expand();
        n
    }
    fn expand(&mut self) {
        if let Some(i) = GROUPS.iter().position(|g| *g == self.page.info().0) {
            self.closed[i] = false;
        }
    }
    fn visit(&mut self, page: Page) {
        if self.page != page {
            if self.back.len() == 64 {
                self.back.remove(0);
            }
            self.back.push(self.page);
            self.forward.clear();
            self.page = page;
        }
        self.expand();
    }
    fn history(&mut self, next: bool) {
        let (from, to) = if next {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        if let Some(page) = from.pop() {
            to.push(self.page);
            self.page = page;
            self.expand();
        }
    }
    fn pages(&self) -> &[Page] {
        self.matches.as_deref().unwrap_or(&PAGES)
    }
    pub(super) fn search(&mut self, q: &str) {
        self.matches =
            (!q.trim().is_empty()).then(|| PAGES.into_iter().filter(|p| p.matches(q)).collect());
        if !self.pages().contains(&self.page)
            && let Some(&page) = self.pages().first()
        {
            self.visit(page);
        }
    }
}
impl Settings {
    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // set_value doesn't emit InputEvent::Change.
        self.nav.search("");
        self.fields[0].update(cx, |i, cx| i.set_value("", window, cx));
    }

    pub(super) fn search_focus(&self, cx: &App) -> FocusHandle {
        let field = match self.nav.page {
            Page::Themes => &self.search,
            Page::Plugins => &self.fields[1],
            Page::Shortcuts => &self.fields[2],
            _ => &self.fields[0],
        };
        field.read(cx).focus_handle(cx)
    }
}
pub(super) fn search(input: &Entity<InputState>, label: &'static str, cx: &App) -> Input {
    Input::new(input)
        .bg(cx.theme().background)
        .aria_label(label)
        .prefix(Icon::new(IconName::Search).size(px(15.)))
        .cleanable(true)
        .h(px(28.))
        .text_size(px(13.25))
}
fn rail(
    owner: &Entity<Workbench>,
    state: &Entity<Settings>,
    compact: bool,
    window: &Window,
    cx: &App,
) -> Div {
    let settings = state.read(cx);
    let nav = &settings.nav;
    let draft = *settings.draft.read(cx);
    let saved = owner.read(cx).preferences;
    let theme = cx.theme();
    let keyboard = window.last_input_was_keyboard();
    let mut rows = div()
        .id("settings-tree")
        .flex()
        .flex_1()
        .min_h_0()
        .when_else(
            compact,
            |d| d.overflow_x_scroll(),
            |d| d.flex_col().overflow_y_scroll(),
        );
    let mut previous = "";
    for &p in nav.pages() {
        let (group, label, _) = p.info();
        if !compact && let Some(i) = GROUPS.iter().position(|g| *g == group) {
            let closed = nav.closed[i] && nav.matches.is_none();
            if previous != group {
                let toggle = state.clone();
                rows = rows.child(
                    flat_button(("settings-group", i), group, keyboard, theme)
                        .w_full()
                        .h(px(25.))
                        .text_color(theme.secondary_foreground)
                        .hover(|style| {
                            let accent: Background = theme.tokens.accent.into();
                            let fill = if theme.mode.is_dark() {
                                accent.opacity(0.5)
                            } else {
                                accent
                            };
                            style.bg(fill).text_color(theme.accent_foreground)
                        })
                        .active(|style| style.bg(theme.tokens.button_active))
                        .aria_expanded(!closed)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .w_full()
                                .pl(px(13.))
                                .gap(px(5.))
                                .text_size(px(13.25))
                                .font_weight(FontWeight::BOLD)
                                .child(
                                    Icon::new(if closed {
                                        IconName::ChevronRight
                                    } else {
                                        IconName::ChevronDown
                                    })
                                    .size(px(15.))
                                    .text_color(cx.theme().muted_foreground),
                                )
                                .child(group),
                        )
                        .on_click(move |_, w, cx| {
                            toggle.update(cx, |s, cx| {
                                s.nav.closed[i] = !closed;
                                if !s.fields[0].read(cx).value().is_empty() {
                                    s.clear_search(w, cx);
                                }
                                cx.notify();
                            })
                        }),
                );
                previous = group;
            }
            if closed {
                continue;
            }
        }
        let current = nav.page == p;
        let changed = match p {
            Page::Themes => {
                saved.appearance != draft.appearance || saved.sql_theme != draft.sql_theme
            }
            Page::Providers => settings.ai.changed(owner.read(cx), cx),
            Page::Editor if !settings.editor_fields.valid(cx) => true,
            Page::Grid if !settings.grid.valid(draft.grid, cx) => true,
            _ => ResetTarget::for_page(p, settings.scope).is_some_and(|t| t.changed(saved, draft)),
        };
        let pick = state.clone();
        let fill = theme.selection;
        rows = rows.child(
            flat_button(("settings-page", p as usize), label, keyboard, theme)
                .h(px(25.))
                .when(!compact, |b| b.w_full())
                .when(current, |b| b.bg(fill))
                .hover(|style| style.bg(if current { fill } else { theme.list_hover }))
                .active(|style| style.bg(fill))
                .rounded_none()
                .aria_toggled(if current {
                    accesskit::Toggled::True
                } else {
                    accesskit::Toggled::False
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .when(!compact, |d| d.w_full())
                        .pr(px(5.))
                        .pl(px(if compact {
                            8.
                        } else if group.is_empty() {
                            33.
                        } else {
                            49.
                        }))
                        .text_size(px(13.25))
                        .when(group.is_empty(), |d| d.font_weight(FontWeight::BOLD))
                        .child(
                            div()
                                .min_w_0()
                                .when(!compact, |d| d.flex_1())
                                .truncate()
                                .child(label),
                        )
                        .child(change_dot(changed, cx)),
                )
                .on_click(move |_, w, cx| {
                    pick.update(cx, |s, cx| {
                        s.nav.visit(p);
                        if matches!(p, Page::Themes | Page::Plugins | Page::Shortcuts) {
                            s.search_focus(cx).focus(w, cx);
                        }
                        cx.notify();
                    })
                }),
        );
    }
    if nav.pages().is_empty() {
        rows = rows.child(
            div()
                .p_3()
                .text_color(cx.theme().muted_foreground)
                .child("No settings found"),
        );
    }
    pane()
        .flex_shrink_0()
        .when_else(
            compact,
            |d| d.h(px(71.)).border_b_1(),
            |d| d.w(px(225.)).border_r_1(),
        )
        .border_color(cx.theme().border)
        .child(div().px(px(8.)).py(px(8.)).child(search(
            &settings.fields[0],
            "Search settings",
            cx,
        )))
        .child(rows)
}

pub(super) fn render(
    owner: &Entity<Workbench>,
    state: &Entity<Settings>,
    frame: Size<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let s = state.read(cx);
    let page = s.nav.page;
    let (group, label, _) = page.info();
    let draft = &s.draft;
    let pref = *draft.read(cx);
    let compact = frame.width < px(764.);
    let history = |next: bool| {
        let btn = state.clone();
        let (name, icon, disabled) = if next {
            ("Forward", IconName::ArrowRight, s.nav.forward.is_empty())
        } else {
            ("Back", IconName::ArrowLeft, s.nav.back.is_empty())
        };
        hover_hint(
            icon_button(name, icon, name)
                .w(px(24.))
                .h(px(24.))
                .ghost()
                .disabled(disabled),
            name,
            None,
        )
        .on_click(move |_, w, cx| {
            btn.update(cx, |s, cx| {
                s.clear_search(w, cx);
                s.nav.history(next);
                s.search_focus(cx).focus(w, cx);
                cx.notify();
            })
        })
    };
    let pin = draft.clone();
    let pinned = pref.pinned_page == Some(page);
    let mut title = div()
        .flex()
        .items_center()
        .gap(px(5.))
        .min_h(px(34.))
        .flex_shrink_0()
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::BOLD)
                .child(if group.is_empty() {
                    label.to_string()
                } else {
                    format!("{group}    ›   {label}")
                }),
        );
    if page == Page::Plugins {
        title = title.child(plugins::search_box(state, cx));
    } else {
        title = title.child(div().flex_1());
    }
    title = title
        .children(ResetTarget::for_page(page, s.scope).map(|t| reset_button(state, t, cx)))
        .child(history(false))
        .child(history(true))
        .child(
            hover_hint(
                icon_button("settings-pin", IconName::Pin, "Pin as startup page")
                    .w(px(24.))
                    .h(px(24.))
                    .ghost()
                    .selected(pinned)
                    .toggled(pinned),
                "Pin as startup page",
                None,
            )
            .on_click(move |_, _, cx| {
                pin.update(cx, |pref, cx| {
                    pref.pinned_page = (!pinned).then_some(page);
                    cx.notify();
                })
            }),
        );
    let body = match page {
        Page::Grid => grid::page(state, cx),
        Page::Themes => {
            let preview = Settings::preview(state, window, cx);
            pane()
                .size_full()
                .gap_2()
                .child(scope_switch(state, owner.read(cx).preferences, cx))
                .child(gallery(state, &preview, frame, cx))
        }
        Page::Workspace => workspace_settings(draft, cx),
        Page::Editor => {
            let preview = Settings::preview(state, window, cx);
            let s = state.read(cx);
            editor_style::editor_settings(&s.draft, pref, &s.editor_fields, &preview, cx)
        }
        Page::Queries => query_settings(draft, cx),
        Page::Shortcuts => pane()
            .gap_3()
            .child(search(&s.fields[2], "Search shortcuts", cx))
            .child(commands::keymap(
                window,
                cx,
                &s.fields[2].read(cx).value().to_lowercase(),
            )),
        Page::Providers => ai::providers(owner, state, cx),
        Page::Mcp => ai::mcp(cx),
        Page::Backup => backup::page(owner, state, cx),
        Page::Plugins => plugins::page(state, frame, cx),
        Page::Updates => {
            let clear = draft.clone();
            section("Application updates",cx)
                .child(preference_checkbox("Check for DataStudio updates automatically",draft,|p|&mut p.updates.automatic,cx))
                .child(div().flex().items_center().gap_2().child(owner.read(cx).update_status())
                    .flex_wrap().child(owner.read(cx).check_update_button(owner.downgrade()))
                    .child(Button::new("open-releases").outline().h(px(28.)).label("Releases…")
                        .on_click(|_,_,cx|cx.open_url("https://github.com/ThantThureinHtut/Database-Studio/releases"))))
                .child(Button::new("clear-update-policy").outline().label("Restore hidden update notices")
                    .disabled(pref.updates.skipped.is_none()&&pref.updates.later==0)
                    .on_click(move|_,_,cx|clear.update(cx,|p,cx|{p.updates.skipped=None;p.updates.later=0;cx.notify();})))
                .child(div().text_color(cx.theme().muted_foreground).child("Automatic checks run every six hours. Downloading a release always requires your choice."))
        }
    };
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .text_size(px(13.25))
        .line_height(px(19.))
        .when(compact, |d| d.flex_col())
        .child(rail(owner, state, compact, window, cx))
        .child(
            pane()
                .flex_1()
                .child(div().px(px(15.)).pb(px(6.)).child(title))
                .child(
                    div()
                        .id(("settings-content", page as usize))
                        .flex_1()
                        .min_h_0()
                        .when(page != Page::Plugins, |d| d.px(px(16.)).py(px(6.)))
                        .when_else(
                            matches!(page, Page::Themes | Page::Plugins),
                            |d| d.overflow_hidden(),
                            |d| d.overflow_y_scroll(),
                        )
                        .child(body),
                ),
        )
}
#[cfg(test)]
mod tests {
    use super::{Navigation, PAGES, Page};

    #[test]
    fn search_keeps_a_matching_page_and_clears_the_filter_without_navigating() {
        let mut nav = Navigation::new(Page::Editor);
        assert_eq!(nav.pages(), &PAGES);
        nav.search("font");
        assert_eq!(nav.pages(), &[Page::Grid, Page::Editor]);
        assert_eq!(nav.page, Page::Editor);
        assert!(nav.back.is_empty());
        nav.search("font grid");
        assert_eq!(nav.pages(), &[Page::Grid]);
        assert_eq!(nav.page, Page::Grid);
        nav.search("unmatched");
        assert!(nav.pages().is_empty());
        assert_eq!(nav.page, Page::Grid);
        for empty in ["  ", ""] {
            nav.search("grid");
            nav.search(empty);
            assert!(nav.matches.is_none());
            assert_eq!(nav.pages(), &PAGES);
        }
        nav.history(false);
        assert_eq!(nav.page, Page::Editor);
        assert_eq!(nav.pages(), &PAGES);
    }
    #[test]
    fn search_expands_the_matching_branch_and_preserves_history() {
        let mut n = Navigation::new(Page::Grid);
        n.search("automatic updates");
        assert_eq!(n.page, Page::Updates);
        assert!(!n.closed[1]);
        n.history(false);
        assert_eq!(n.page, Page::Grid);
        n.history(true);
        assert_eq!(n.page, Page::Updates);
        n.history(false);
        n.visit(Page::Plugins);
        assert!(n.forward.is_empty());
        n.search("no such page");
        assert_eq!(n.page, Page::Plugins);
    }
}
