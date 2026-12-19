use super::*;
const THEMES: [Appearance; 8] = [
    Appearance::Dark,
    Appearance::IslandsLight,
    Appearance::IslandsDarcula,
    Appearance::HighContrast,
    Appearance::ClassicDark,
    Appearance::Light,
    Appearance::LightHeader,
    Appearance::Darcula,
];

fn choose(owner: &Entity<Workbench>, index: usize, w: &mut Window, cx: &mut App) {
    w.close_dialog(cx);
    if let Some(choice) = THEMES.get(index).copied() {
        owner.update(cx, |view, cx| {
            if view.preferences.appearance != choice {
                view.preferences.appearance = choice;
                choice.select(w, cx);
                view.persist_session(w, cx);
                cx.notify();
            }
        });
    } else {
        open_page(owner.clone(), Page::Themes, w, cx);
    }
}
const CHOICES: usize = THEMES.len() + 1;

fn start_index(appearance: Appearance, mode: ThemeMode) -> usize {
    let current = match appearance {
        Appearance::System if mode.is_dark() => Appearance::Dark,
        Appearance::System => Appearance::Light,
        other => other,
    };
    THEMES
        .iter()
        .position(|theme| *theme == current)
        .unwrap_or(THEMES.len())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickerKey {
    Move(usize),
    Choose(usize),
}

fn picker_key(current: usize, key: &str) -> Option<PickerKey> {
    let next = match key {
        "up" => (current + CHOICES - 1) % CHOICES,
        "down" => (current + 1) % CHOICES,
        "home" => 0,
        "end" => CHOICES - 1,
        "enter" | "space" => return Some(PickerKey::Choose(current)),
        _ => {
            let n = key.parse::<usize>().ok()?;
            return (1..=CHOICES).contains(&n).then(|| PickerKey::Choose(n - 1));
        }
    };
    Some(PickerKey::Move(next))
}

// One title, then two dividers before choices five and nine.
fn scroll_index(index: usize) -> usize {
    1 + index + index / 4
}

fn picker(owner: Entity<Workbench>, w: &mut Window, cx: &mut App) {
    w.defer(cx, move |w, cx| {
        let start = start_index(owner.read(cx).preferences.appearance, cx.theme().mode);
        let cursor = cx.new(|_| start);
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(scroll_index(start));
        let buttons: [FocusHandle; CHOICES] = std::array::from_fn(|_| cx.focus_handle());
        let initial_focus = std::cell::Cell::new(true);
        crate::desktop::dialog::open(w, cx, move |d, w, cx| {
            if initial_focus.replace(false) {
                buttons[start].focus(w, cx);
            }
            let targets = buttons.clone();
            let key = owner.clone();
            let confirm = owner.clone();
            let selected = *cursor.read(cx);
            let position = cursor.clone();
            let reveal = scroll.clone();
            let mut list = pane()
                .id("quick-themes")
                .track_scroll(&scroll)
                .overflow_y_scroll()
                .capture_key_down(move |event: &KeyDownEvent, w, cx| {
                    if event.keystroke.modifiers != Modifiers::default() {
                        return;
                    }
                    let Some(action) = picker_key(*position.read(cx), &event.keystroke.key) else {
                        return;
                    };
                    cx.stop_propagation();
                    match action {
                        PickerKey::Move(index) => {
                            targets[index].focus(w, cx);
                            position.update(cx, |current, cx| {
                                *current = index;
                                reveal.scroll_to_item(scroll_index(index));
                                cx.notify();
                            });
                        }
                        PickerKey::Choose(index) => choose(&key, index, w, cx),
                    }
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .h(px(25.))
                        .mb(px(6.))
                        .text_size(px(13.25))
                        .font_weight(FontWeight::BOLD)
                        .child("Theme…"),
                );
            for (i, button) in buttons.iter().enumerate() {
                if i == 4 || i == 8 {
                    list = list.child(
                        div()
                            .my(px(4.))
                            .flex_shrink_0()
                            .h(px(1.))
                            .bg(cx.theme().border),
                    );
                }
                let action = owner.clone();
                let active = i == selected;
                let name = THEMES
                    .get(i)
                    .copied()
                    .map_or("Get More Themes…", Appearance::label);
                list = list.child(
                    Button::new(("quick-theme", i))
                        .ghost()
                        .track_focus(button)
                        .tab_stop(active)
                        .focus_ring(false)
                        .toggled(active)
                        .w_full()
                        .flex_shrink_0()
                        .h(px(24.))
                        .px(px(6.))
                        .when(active, |b| b.bg(cx.theme().selection))
                        .accessibility_label(name)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .w_full()
                                .gap(px(8.))
                                .text_size(px(13.25))
                                .text_color(cx.theme().foreground)
                                .child(
                                    div()
                                        .w(px(18.))
                                        .text_right()
                                        .when(!active, |n| {
                                            n.text_color(cx.theme().muted_foreground)
                                        })
                                        .child((i + 1).to_string()),
                                )
                                .child(name),
                        )
                        .on_click(move |_, w, cx| choose(&action, i, w, cx)),
                );
            }
            d.w(px(202.))
                .p(px(7.))
                .gap_0()
                .centered()
                .close_button(false)
                .entrance(DialogEntrance::None)
                .bg(cx.theme().title_bar)
                .on_ok(move |_, w, cx| {
                    choose(&confirm, selected, w, cx);
                    false // choose closes this dialog, including when opening Appearance.
                })
                .child(list)
        });
    });
}
pub(in crate::desktop::workbench::workspace_controls) fn gear(
    keyboard: bool,
    cx: &Context<Workbench>,
) -> impl IntoElement {
    let weak = cx.weak_entity();
    hover_hint(
        header_button(
            icon_button("workspace-settings", IconName::Settings, "Settings").w(HEADER_CONTROL),
            keyboard,
            cx,
        ),
        "Settings",
        Some((&OpenWorkspaceSettings, "DataStudioWorkbench")),
    )
    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, w, cx| {
        let Some(owner) = weak.upgrade() else {
            return menu;
        };
        let view = owner.read(cx);
        let prefs = view.preferences;
        let page = |name: &'static str, page| {
            let owner = owner.clone();
            PopupMenuItem::new(name).on_click(move |_, w, cx| open_page(owner.clone(), page, w, cx))
        };
        let theme = owner.clone();
        let mode = owner.clone();
        let toolbar = owner.clone();
        let updates = crate::desktop::updates::Target::current().is_some();
        let menu = menu
            .accessibility_label("IDE and Project Settings")
            .min_w(px(234.))
            .max_w(px(246.))
            .action_context(view.shell_focus.clone());
        let menu = if updates {
            menu.item(
                PopupMenuItem::new("Updates…")
                    .icon(
                        Icon::new(IconName::CircleArrowDown)
                            .size(px(16.))
                            .text_color(cx.theme().link),
                    )
                    .on_click({
                        let owner = owner.clone();
                        move |_, w, cx| open_updates(owner.clone(), w, cx)
                    }),
            )
            .separator()
        } else {
            menu
        };
        menu.item(
            PopupMenuItem::new("Settings…")
                .icon(Icon::new(IconName::Settings).size(px(15.)))
                .action(Box::new(OpenWorkspaceSettings)),
        )
        .item(PopupMenuItem::new("Plugins…").action(Box::new(OpenPlugins)))
        .separator()
        .item(
            page("Backup and Restore…", Page::Backup)
                .icon(Icon::new(IconName::RotateCw).size(px(15.))),
        )
        .separator()
        .item(PopupMenuItem::new("Theme…").on_click(move |_, w, cx| picker(theme.clone(), w, cx)))
        .item(page("Keymap…", Page::Shortcuts))
        .submenu("View Mode", w, cx, move |menu, w, cx| {
            let view = mode.read(cx);
            let explorer = mode.clone();
            let output = mode.clone();
            menu.item(
                PopupMenuItem::new("Full Screen")
                    .checked(w.is_fullscreen())
                    .on_click(|_, w, _| w.toggle_fullscreen()),
            )
            .item(
                PopupMenuItem::new("Database Explorer")
                    .checked(view.explorer_open)
                    .on_click(move |_, w, cx| {
                        explorer.update(cx, |v, cx| v.set_explorer_visible(!v.explorer_open, w, cx))
                    }),
            )
            .item(
                PopupMenuItem::new("Database Output")
                    .checked(view.main_output_is_open())
                    .on_click(move |_, w, cx| {
                        output.update(cx, |v, cx| v.toggle_main_output(w, cx))
                    }),
            )
        })
        .separator()
        .submenu("Customize Main Toolbar", w, cx, move |mut menu, _, _| {
            let open = toolbar.clone();
            menu = menu
                .min_w(px(207.))
                .item(
                    PopupMenuItem::new("Customize Toolbar…")
                        .icon(Icon::new(IconName::Settings).size(px(15.)))
                        .on_click(move |_, w, cx| open_page(open.clone(), Page::Workspace, w, cx)),
                )
                .separator()
                .label("Show on Main Toolbar");
            for (i, (name, on, icon)) in [
                ("Query Files", prefs.pin_files, IconName::Folder),
                ("Database Output", prefs.pin_output, IconName::PanelBottom),
                ("Documentation", prefs.pin_docs, IconName::BookOpen),
                ("SQL Assistant", prefs.pin_assistant, IconName::Sparkles),
            ]
            .into_iter()
            .enumerate()
            {
                let owner = toolbar.clone();
                menu = menu.item(PopupMenuItem::new(name).icon(icon).checked(on).on_click(
                    move |_, w, cx| {
                        owner.update(cx, |v, cx| {
                            let p = &mut v.preferences;
                            let flag = match i {
                                0 => &mut p.pin_files,
                                1 => &mut p.pin_output,
                                2 => &mut p.pin_docs,
                                _ => &mut p.pin_assistant,
                            };
                            *flag = !*flag;
                            v.persist_session(w, cx);
                            cx.notify();
                        })
                    },
                ));
            }
            menu
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn quick_picker_begins_on_current_theme_and_wraps_past_dividers() {
        for (i, theme) in THEMES.into_iter().enumerate() {
            assert_eq!(start_index(theme, ThemeMode::Dark), i);
        }
        assert_eq!(start_index(Appearance::System, ThemeMode::Light), 5);
        assert_eq!(start_index(Appearance::System, ThemeMode::Dark), 0);
        assert_eq!(start_index(Appearance::Fjord, ThemeMode::Dark), 8);
        assert_eq!(
            (0..CHOICES).map(scroll_index).collect::<Vec<_>>(),
            [1, 2, 3, 4, 6, 7, 8, 9, 11]
        );
        for i in 0..CHOICES {
            let n = (i + 1) % CHOICES;
            assert_eq!(picker_key(i, "down"), Some(PickerKey::Move(n)));
            assert_eq!(picker_key(n, "up"), Some(PickerKey::Move(i)));
            assert_eq!(picker_key(i, "enter"), Some(PickerKey::Choose(i)));
            assert_eq!(picker_key(i, "space"), Some(PickerKey::Choose(i)));
            assert_eq!(
                picker_key(0, &(i + 1).to_string()),
                Some(PickerKey::Choose(i))
            );
        }
        assert_eq!(picker_key(2, "home"), Some(PickerKey::Move(0)));
        assert_eq!(picker_key(3, "end"), Some(PickerKey::Move(8)));
        for other in ["escape", "0", "10", "left", "x"] {
            assert_eq!(picker_key(3, other), None);
        }
    }
}
