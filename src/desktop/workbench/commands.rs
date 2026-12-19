//! Bind once. Menus, Settings and the offline guide read GPUI's actual bindings.
use super::*;
use gpui_kit::component::kbd::Kbd;

const WORKBENCH: &str = "DataStudioWorkbench";
type Shortcut = (&'static str, Box<dyn gpui_kit::Action>, &'static str);

actions!(
    datastudio_workbench,
    [
        NewConnection,
        QuickOpen,
        ToggleExplorer,
        ResetExplorerWidth,
        ToggleQueryFiles,
        OpenWorkspaceSettings,
        OpenPlugins,
        OpenAssistant,
        AddChatContext,
        OpenDocumentation,
        HideExplorer,
        FocusWorkspace,
        CloseDataTab,
        NextWorkspaceTab,
        PreviousWorkspaceTab,
        ReopenClosedTab,
        CloseOtherTabs
    ]
);

fn primary(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}
pub(super) fn bind(cx: &mut App) {
    let keys = Some(WORKBENCH);
    let quick = primary("cmd-p", "ctrl-p");
    cx.bind_keys([
        KeyBinding::new(
            primary("cmd-/", "ctrl-/"),
            AddChatContext,
            Some("DataStudioChat"),
        ),
        KeyBinding::new("f1", OpenDocumentation, keys),
        KeyBinding::new("f1", OpenDocumentation, Some("DataStudioDocs")),
        KeyBinding::new(primary("cmd-n", "ctrl-n"), NewConnection, keys),
        KeyBinding::new(primary("cmd-1", "ctrl-1"), ToggleExplorer, keys),
        KeyBinding::new(
            primary("cmd-shift-1", "ctrl-shift-1"),
            ResetExplorerWidth,
            keys,
        ),
        KeyBinding::new(
            primary("cmd-shift-u", "ctrl-shift-u"),
            ToggleQueryFiles,
            keys,
        ),
        KeyBinding::new(primary("cmd-shift-x", "ctrl-shift-x"), OpenPlugins, keys),
        KeyBinding::new(primary("cmd-,", "ctrl-,"), OpenWorkspaceSettings, keys),
        KeyBinding::new(primary("cmd-shift-i", "ctrl-shift-i"), OpenAssistant, keys),
        KeyBinding::new(quick, QuickOpen, keys),
        KeyBinding::new(quick, QuickOpen, Some("QuickOpenPicker")),
        KeyBinding::new(primary("cmd-w", "ctrl-w"), CloseDataTab, keys),
        KeyBinding::new("ctrl-tab", NextWorkspaceTab, keys),
        KeyBinding::new("ctrl-shift-tab", PreviousWorkspaceTab, keys),
        KeyBinding::new(
            primary("cmd-shift-t", "ctrl-shift-t"),
            ReopenClosedTab,
            keys,
        ),
        KeyBinding::new(primary("cmd-alt-t", "ctrl-alt-t"), CloseOtherTabs, keys),
        KeyBinding::new(primary("cmd-o", "ctrl-o"), query::OpenQueryFile, keys),
        KeyBinding::new("shift-escape", HideExplorer, Some("DataStudioExplorer")),
        KeyBinding::new("escape", FocusWorkspace, Some("DataStudioExplorer")),
    ]);
}

/// Explicit label, icon and key columns keep checkmarks from replacing the icon.
/// The action also handles Return when the menu has keyboard focus.
pub(super) fn workspace_command(
    icon: IconName,
    label: &'static str,
    action: Box<dyn gpui_kit::Action>,
) -> PopupMenuItem {
    let binding = action.boxed_clone();
    PopupMenuItem::element(move |window, cx| {
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .h(px(30.))
            .items_center()
            .gap(px(9.))
            .px(px(4.))
            .child(
                Icon::new(icon)
                    .size(px(16.))
                    .text_color(cx.theme().muted_foreground),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .child(label),
            )
            .children(
                Kbd::binding_for_action(binding.as_ref(), Some(WORKBENCH), window).map(|key| {
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.))
                        .text_color(cx.theme().muted_foreground)
                        .child(key.appearance(false))
                }),
            )
    })
    .action(action)
    .accessibility_label(label)
}

/// A binding can have several strokes, for example Command-K followed by O.
fn shortcut_text(binding: &KeyBinding) -> String {
    binding
        .keystrokes()
        .iter()
        .map(|stroke| {
            Kbd::format(&Keystroke {
                modifiers: *stroke.modifiers(),
                key: stroke.key().into(),
                key_char: None,
            })
        })
        .collect::<Vec<_>>()
        .join("  →  ")
}

fn shortcut_group(title: &'static str, actions: Vec<Shortcut>, window: &Window, cx: &App) -> Div {
    let rows = actions.into_iter().filter_map(|(label, action, context)| {
        let context = KeyContext::parse(context).ok()?;
        let binding =
            window.highest_precedence_binding_for_action_in_context(action.as_ref(), context)?;
        let hint = shortcut_text(&binding);
        Some(
            div()
                .flex()
                .items_center()
                .min_h(px(32.))
                .gap_2()
                .border_b_1()
                .border_color(cx.theme().border)
                .id(label)
                .role(Role::Group)
                .aria_label(format!("{label}, {hint}"))
                .child(div().flex_1().min_w_0().text_size(px(13.)).child(label))
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(7.))
                        .py(px(2.))
                        .rounded(px(5.))
                        .bg(cx.theme().secondary)
                        .text_color(cx.theme().secondary_foreground)
                        .text_size(px(12.))
                        .child(hint),
                ),
        )
    });
    workspace_controls::settings::section(title, cx).child(pane().flex_shrink_0().children(rows))
}

pub(super) fn shortcuts(window: &Window, cx: &App) -> Div {
    keymap(window, cx, "")
}
pub(super) fn keymap(window: &Window, cx: &App, query: &str) -> Div {
    const TREE: &str = "DataStudioExplorer";
    const SQL: &str = "DataStudioQuery";
    const GRID: &str = "DataStudioResults";
    let workspace: Vec<Shortcut> = vec![
        ("New connection", Box::new(NewConnection), WORKBENCH),
        ("Quick Open", Box::new(QuickOpen), WORKBENCH),
        ("Open query file", Box::new(query::OpenQueryFile), WORKBENCH),
        ("Database Explorer", Box::new(ToggleExplorer), WORKBENCH),
        (
            "Reset Explorer width",
            Box::new(ResetExplorerWidth),
            WORKBENCH,
        ),
        ("Query Files", Box::new(ToggleQueryFiles), WORKBENCH),
        (
            "Database Output",
            Box::new(query::ToggleDatabaseOutput),
            WORKBENCH,
        ),
        ("SQL Assistant", Box::new(OpenAssistant), WORKBENCH),
        (
            "Add chat context",
            Box::new(AddChatContext),
            "DataStudioChat",
        ),
        ("Documentation", Box::new(OpenDocumentation), WORKBENCH),
        ("Settings", Box::new(OpenWorkspaceSettings), WORKBENCH),
        ("Plugins", Box::new(OpenPlugins), WORKBENCH),
    ];
    let tabs: Vec<Shortcut> = vec![
        ("Previous tab", Box::new(PreviousWorkspaceTab), WORKBENCH),
        ("Next tab", Box::new(NextWorkspaceTab), WORKBENCH),
        ("Split right", Box::new(tab_menu::SplitRight), WORKBENCH),
        ("Split down", Box::new(tab_menu::SplitDown), WORKBENCH),
        (
            "Open in new window",
            Box::new(tab_menu::DetachTab),
            WORKBENCH,
        ),
        (
            "Bookmark tab",
            Box::new(tab_menu::ToggleTabBookmark),
            WORKBENCH,
        ),
        ("Close tab", Box::new(CloseDataTab), WORKBENCH),
        ("Close other tabs", Box::new(CloseOtherTabs), WORKBENCH),
        (
            "Close unpinned tabs",
            Box::new(tab_menu::CloseAllTabs),
            WORKBENCH,
        ),
        ("Reopen closed tab", Box::new(ReopenClosedTab), WORKBENCH),
    ];
    let explorer: Vec<Shortcut> = vec![
        ("Refresh", Box::new(explorer::RefreshExplorer), TREE),
        ("Rename", Box::new(explorer::RenameExplorerItem), TREE),
        (
            "Open query console",
            Box::new(explorer::OpenQueryConsole),
            TREE,
        ),
        ("Focus workspace", Box::new(FocusWorkspace), TREE),
        ("Hide Explorer", Box::new(HideExplorer), TREE),
    ];
    let editor: Vec<Shortcut> = vec![
        ("Run selected SQL", Box::new(query::RunQuery), SQL),
        ("Preview SQL", Box::new(query::PreviewQuery), SQL),
        ("Save query", Box::new(query::SaveQuery), SQL),
        ("Export SQL file", Box::new(query::ExportSqlFile), SQL),
        ("Next problem", Box::new(query::NextProblem), SQL),
        ("Previous problem", Box::new(query::PreviousProblem), SQL),
    ];
    let results: Vec<Shortcut> = vec![
        (
            "Find on current page",
            Box::new(gpui_kit::component::input::Search),
            GRID,
        ),
        (
            "Edit or preview cell",
            Box::new(results::EditGridCell),
            GRID,
        ),
        ("View value", Box::new(results::ShowGridValue), GRID),
        ("View record", Box::new(results::ShowGridRecord), GRID),
        (
            "Add row in editable table",
            Box::new(results::AddGridRow),
            "DataStudioTableGrid",
        ),
        (
            "Wrap output",
            Box::new(query::ToggleOutputWrap),
            "DataStudioOutput",
        ),
    ];
    pane().flex_shrink_0().gap(px(18.)).children(
        [
            ("Workspace", workspace),
            ("Tabs", tabs),
            ("Explorer", explorer),
            ("SQL editor", editor),
            ("Results and output", results),
        ]
        .into_iter()
        .filter_map(|(title, mut actions)| {
            actions.retain(|(name, _, _)| {
                format!("{title} {name}")
                    .to_lowercase()
                    .contains(query.trim())
            });
            (!actions.is_empty()).then(|| shortcut_group(title, actions, window, cx))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::{IconName, PopupMenuItem, ResetExplorerWidth, workspace_command};
    #[test]
    fn shows_both_parts_of_the_detach_shortcut() {
        let binding = super::KeyBinding::new(
            "ctrl-k o",
            super::tab_menu::DetachTab,
            Some(super::WORKBENCH),
        );
        let text = super::shortcut_text(&binding);
        let (first, last) = text.split_once('→').unwrap();
        assert!(first.trim().ends_with('K'));
        assert_eq!(last.trim(), "O");
    }

    #[test]
    fn menu_dispatches_the_bound_action_without_a_second_handler() {
        let row = workspace_command(
            IconName::RotateCw,
            "Reset width",
            Box::new(ResetExplorerWidth),
        );
        let PopupMenuItem::ElementItem {
            action: Some(action),
            handler: None,
            accessibility_label: Some(label),
            ..
        } = row
        else {
            panic!("missing accessible action")
        };
        assert_eq!(label.as_ref(), "Reset width");
        assert!(action.as_any().is::<ResetExplorerWidth>());
    }
}
