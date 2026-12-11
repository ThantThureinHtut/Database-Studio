use gpui_kit::component::{Theme, ThemeColor, ThemeMode};
use gpui_kit::{App, Hsla, WindowAppearance, px, rgb};
use serde_json::json;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    System,
    Light,
    #[default]
    Dark,
}

impl Appearance {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    fn resolve(self, system: WindowAppearance) -> ThemeMode {
        match self {
            Self::System => system.into(),
            Self::Light => ThemeMode::Light,
            Self::Dark => ThemeMode::Dark,
        }
    }

    pub(super) fn configure_window(self, cx: &App) {
        cx.set_window_appearance(match self {
            Self::System => None,
            Self::Light => Some(WindowAppearance::Light),
            Self::Dark => Some(WindowAppearance::Dark),
        });
    }

    pub fn select(self, window: &gpui_kit::Window, cx: &mut App) {
        self.configure_window(cx);
        self.apply(window.appearance(), cx);
    }

    pub fn apply(self, system: WindowAppearance, cx: &mut App) {
        apply_tokens(self.resolve(system), cx);
    }
}

const MONO_FONT_FAMILY: &str = "JetBrains Mono";

#[derive(Clone, Copy)]
pub(super) enum Accent {
    Blue,
    Purple,
    Red,
    Green,
    Amber,
    Cyan,
    Orange,
}

impl Accent {
    pub(super) fn ink(self, dark: bool) -> Hsla {
        let (on_dark, on_light) = match self {
            Self::Blue => (0x5ba9ff, 0x0052c7),
            Self::Purple => (0xb88aff, 0x6c27c9),
            Self::Red => (0xff5357, 0xc40019),
            Self::Green => (0x45e187, 0x006e38),
            Self::Amber => (0xffbf3d, 0x854800),
            Self::Cyan => (0x45daf3, 0x006989),
            Self::Orange => (0xff9d47, 0x9d3600),
        };
        rgb(if dark { on_dark } else { on_light }).into()
    }
}

pub(super) fn toast_surface(popover: Hsla, accent: Hsla, dark: bool) -> Hsla {
    popover.blend(accent.alpha(if dark { 0.075 } else { 0.035 }))
}

pub(super) fn register_fonts(cx: &mut App) {
    use std::borrow::Cow;

    let faces: [&'static [u8]; 4] = [
        include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf"),
        include_bytes!("../../assets/fonts/JetBrainsMono-Medium.ttf"),
        include_bytes!("../../assets/fonts/JetBrainsMono-SemiBold.ttf"),
        include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf"),
    ];
    cx.text_system()
        .add_fonts(faces.into_iter().map(Cow::Borrowed).collect())
        .expect("Could not register the bundled JetBrains Mono fonts");
}

fn apply_tokens(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        theme.mono_font_family = MONO_FONT_FAMILY.into();
        theme.font_size = px(13.);
        theme.mono_font_size = px(13.);
        theme.radius = px(4.);
        theme.radius_lg = px(9.);
        theme.shadow = false;
        theme.cursor_blink = gpui_kit::base::input::CursorBlink::steady();
        theme.motion.duration_fast = Duration::ZERO;
        theme.motion.duration_normal = Duration::ZERO;
        theme.motion.duration_slow = Duration::ZERO;

        apply_palette(&mut theme.colors, mode);

        let editor = &mut std::sync::Arc::make_mut(&mut theme.highlight_theme).style;
        editor.editor_background = Some(theme.colors.background);
        editor.editor_foreground = Some(theme.colors.foreground);
        editor.editor_gutter_background = Some(theme.colors.table_even);
        editor.editor_line_number = Some(theme.colors.muted_foreground);
        editor.editor_active_line_number = Some(theme.colors.primary);
        editor.editor_active_line = Some(if mode.is_dark() {
            rgb(0x141921).into()
        } else {
            theme.colors.table_even
        });
        editor.status = serde_json::from_value(json!({
            "error": theme.colors.red,
            "error.background": theme.colors.background.blend(theme.colors.red.alpha(0.07)),
            "warning": theme.colors.yellow,
            "info": theme.colors.blue,
            "success": theme.colors.green,
            "deleted": theme.colors.red,
            "created": theme.colors.green,
            "modified": theme.colors.yellow,
            "hint": theme.colors.magenta,
        }))
        .expect("DataStudio editor status colors are valid");

        let syntax = &mut editor.syntax;
        let syntax_ink = |ink: Hsla| {
            serde_json::from_value(json!({"color": ink}))
                .expect("DataStudio syntax colors are valid")
        };
        let blue = syntax_ink(theme.colors.blue);
        let green = syntax_ink(theme.colors.green);
        let purple = syntax_ink(theme.colors.magenta);
        let amber = syntax_ink(theme.colors.yellow);
        let red = syntax_ink(theme.colors.red);
        syntax.keyword = blue;
        syntax.attribute = blue;
        syntax.tag = blue;
        syntax.function = purple;
        syntax.constructor = purple;
        syntax.type_ = purple;
        syntax.number = amber;
        syntax.boolean = amber;
        syntax.constant = amber;
        syntax.string = green;
        syntax.string_escape = green;
        syntax.string_regex = green;
        syntax.string_special = green;
        syntax.string_special_symbol = green;
        syntax.variable_special = red;
    });
}

pub(super) fn query_action_inks(
    mode: ThemeMode,
) -> (gpui_kit::Hsla, gpui_kit::Hsla, gpui_kit::Hsla) {
    let dark = mode.is_dark();
    (
        Accent::Green.ink(dark),
        Accent::Red.ink(dark),
        rgb(if dark { 0x777777 } else { 0x858585 }).into(),
    )
}

fn apply_palette(palette: &mut ThemeColor, mode: ThemeMode) {
    let dark = mode.is_dark();
    let color = |dark_value, light_value| rgb(if dark { dark_value } else { light_value }).into();

    palette.background = color(0x141414, 0xffffff);
    palette.foreground = color(0xffffff, 0x142034);
    palette.sidebar = color(0x1a1a1a, 0xf0f4fa);
    palette.sidebar_foreground = palette.foreground;
    palette.sidebar_accent = color(0x103564, 0xdceaff);
    palette.sidebar_accent_foreground = color(0xffffff, 0x0048b6);
    palette.sidebar_border = color(0x3c485a, 0xc4d0e2);
    palette.border = palette.sidebar_border;
    palette.input = color(0x7a8ca8, 0x607798);
    palette.muted = color(0x2a2a2a, 0xe7edf6);
    palette.muted_foreground = color(0xc4d0df, 0x435570);
    palette.accent = palette.sidebar_accent;
    palette.accent_foreground = palette.sidebar_accent_foreground;
    palette.primary = Accent::Blue.ink(dark);
    palette.primary_foreground = color(0x06172f, 0xffffff);
    palette.button_primary = rgb(0x105bdd).into();
    palette.button_primary_hover = rgb(0x1b63e7).into();
    palette.button_primary_active = rgb(0x004fc8).into();
    palette.button_primary_foreground = rgb(0xffffff).into();
    palette.button_danger = rgb(0xd40820).into();
    palette.button_danger_hover = rgb(0xe30921).into();
    palette.button_danger_active = rgb(0xb80016).into();
    palette.button_danger_foreground = palette.button_primary_foreground;
    palette.button = color(0x172f53, 0xe7efff);
    palette.button_foreground = palette.foreground;
    palette.button_hover = color(0x1c3863, 0xe2edff);
    palette.button_active = color(0x20477f, 0xd2e5ff);
    palette.secondary = color(0x242424, 0xf2f6fc);
    palette.secondary_foreground = palette.foreground;
    palette.secondary_hover = palette.button_hover;
    palette.secondary_active = palette.button_active;
    palette.popover = color(0x232323, 0xffffff);
    palette.popover_foreground = palette.foreground;
    palette.title_bar = color(0x202020, 0xe7edf6);
    palette.title_bar_border = palette.border;
    palette.tab_bar = palette.sidebar;
    palette.tab = palette.sidebar;
    palette.tab_active = palette.accent;
    palette.tab_active_foreground = palette.foreground;
    palette.tab_foreground = palette.muted_foreground;
    palette.selection = palette.accent;
    palette.caret = palette.foreground;
    palette.list = palette.background;
    palette.list_active = palette.accent;
    palette.list_hover = palette.button_hover;
    palette.table = palette.background;
    palette.table_head = palette.title_bar;
    palette.table_head_foreground = palette.foreground;
    palette.table_row_border = palette.border;
    palette.table_hover = palette.button_hover;
    palette.table_even = color(0x191919, 0xf4f7fc);
    palette.table_active = palette.accent;
    palette.ring = color(0x77bcff, 0x0053c9);
    palette.table_active_border = palette.ring;
    palette.scrollbar_thumb = color(0x607089, 0x7388a5);
    palette.scrollbar_thumb_hover = palette.input;
    palette.blue = palette.primary;
    palette.red = Accent::Red.ink(dark);
    palette.green = Accent::Green.ink(dark);
    palette.yellow = Accent::Amber.ink(dark);
    palette.magenta = Accent::Purple.ink(dark);
    palette.cyan = Accent::Cyan.ink(dark);
    palette.info = palette.blue;
    palette.success = palette.green;
    palette.warning = palette.yellow;
    palette.danger = palette.red;
    palette.link = palette.blue;
    palette.link_hover = palette.ring;
    palette.link_active = palette.blue;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::chrome::ExplorerIcon;

    #[test]
    fn system_follows_window_and_manual_choices_override_it() {
        assert_eq!(Appearance::default(), Appearance::Dark);
        for system in [WindowAppearance::Light, WindowAppearance::VibrantLight] {
            assert!(!Appearance::System.resolve(system).is_dark());
            assert!(Appearance::Dark.resolve(system).is_dark());
        }
        for system in [WindowAppearance::Dark, WindowAppearance::VibrantDark] {
            assert!(Appearance::System.resolve(system).is_dark());
            assert!(!Appearance::Light.resolve(system).is_dark());
        }
    }

    #[test]
    fn dark_workbench_surfaces_use_distinct_neutral_grays() {
        let mut palette = Theme::default().colors;
        apply_palette(&mut palette, ThemeMode::Dark);

        for (name, surface) in [
            ("workbench and editor", palette.background),
            ("Explorer", palette.sidebar),
            ("title bar", palette.title_bar),
            ("tabs", palette.tab_bar),
            ("menu", palette.popover),
            ("form field", palette.secondary),
            ("tool panel", palette.muted),
            ("data grid", palette.table),
            ("striped grid row and editor gutter", palette.table_even),
        ] {
            assert!(surface.s.abs() < f32::EPSILON, "{name} has a color tint");
            assert!(surface.l < 0.25, "{name} is too light for Dark mode");
        }
        assert!(palette.background.l < palette.sidebar.l);
        assert!(palette.sidebar.l < palette.title_bar.l);
        assert!(palette.table.l < palette.table_even.l);
    }

    #[test]
    fn dark_interaction_fills_share_a_saturated_blue_selection() {
        let mut palette = Theme::default().colors;
        apply_palette(&mut palette, ThemeMode::Dark);

        for (name, fill) in [
            ("Explorer selection", palette.sidebar_accent),
            ("selected tab", palette.tab_active),
            ("menu highlight", palette.accent),
            ("text selection", palette.selection),
            ("selected list item", palette.list_active),
            ("selected grid cell", palette.table_active),
        ] {
            assert_eq!(fill, palette.sidebar_accent, "{name}");
            assert!(fill.s >= 0.7, "{name} should use a saturated blue");
        }
        assert!(palette.button.l < palette.button_hover.l);
        assert!(palette.button_hover.l < palette.button_active.l);
    }

    #[test]
    fn toast_accents_and_messages_are_readable_on_tinted_cards() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut palette = Theme::default().colors;
            apply_palette(&mut palette, mode);

            for accent in [
                palette.info,
                palette.success,
                palette.warning,
                palette.danger,
            ] {
                let background = toast_surface(palette.popover, accent, mode.is_dark());
                assert!(accent.s >= 0.7, "{mode:?} toast color should be saturated");
                assert_contrast("toast label", mode, accent, background, 4.5);
                assert_contrast("toast message", mode, palette.foreground, background, 4.5);
            }
        }
    }

    #[test]
    fn query_toolbar_glyphs_keep_their_colors_and_contrast() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut palette = Theme::default().colors;
            apply_palette(&mut palette, mode);

            let (run, stop, disabled) = query_action_inks(mode);
            let gpui_kit::Rgba { r, g, b, .. } = run.into();
            assert!(g > r && g > b, "Run should be green");
            let gpui_kit::Rgba { r, g, b, .. } = stop.into();
            assert!(r > g && r > b, "Stop should be red");
            assert!(
                disabled.s.abs() < f32::EPSILON,
                "disabled icons should be gray"
            );
            for background in [palette.title_bar, palette.accent] {
                assert_contrast("Run icon", mode, run, background, 3.);
                assert_contrast("Stop icon", mode, stop, background, 3.);
            }
        }
    }

    #[test]
    fn compact_palette_keeps_text_selection_and_focus_readable() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut palette = Theme::default().colors;
            apply_palette(&mut palette, mode);

            for (name, foreground, background) in [
                ("editor text", palette.foreground, palette.background),
                ("secondary text", palette.muted_foreground, palette.sidebar),
                ("tooltip text", palette.muted_foreground, palette.popover),
                (
                    "field label and value",
                    palette.foreground,
                    palette.secondary,
                ),
                (
                    "field placeholder",
                    palette.muted_foreground,
                    palette.secondary,
                ),
                ("inactive tab text", palette.tab_foreground, palette.tab_bar),
                (
                    "selected tab text",
                    palette.tab_active_foreground,
                    palette.tab_active,
                ),
                (
                    "tab connection text",
                    palette.muted_foreground,
                    palette.tab_active,
                ),
                ("grid text", palette.foreground, palette.table_even),
                ("selection text", palette.accent_foreground, palette.accent),
                ("hovered text", palette.foreground, palette.button_hover),
                ("empty and status text", palette.info, palette.background),
                ("success text", palette.success, palette.sidebar),
                ("warning text", palette.warning, palette.background),
                ("form error text", palette.danger, palette.background),
                (
                    "danger button",
                    palette.button_danger_foreground,
                    palette.button_danger,
                ),
                (
                    "hovered danger button",
                    palette.button_danger_foreground,
                    palette.button_danger_hover,
                ),
                (
                    "pressed danger button",
                    palette.button_danger_foreground,
                    palette.button_danger_active,
                ),
                (
                    "checked control label",
                    palette.primary_foreground,
                    palette.primary,
                ),
                (
                    "button label",
                    palette.button_primary_foreground,
                    palette.button_primary,
                ),
                (
                    "hovered button label",
                    palette.button_primary_foreground,
                    palette.button_primary_hover,
                ),
                (
                    "pressed button label",
                    palette.button_primary_foreground,
                    palette.button_primary_active,
                ),
            ] {
                assert_contrast(name, mode, foreground, background, 4.5);
            }
            for (name, foreground, background) in [
                (
                    "selected row edge",
                    palette.accent_foreground,
                    palette.sidebar,
                ),
                (
                    "selected cell edge",
                    palette.accent_foreground,
                    palette.table_even,
                ),
                ("focus on selection", palette.ring, palette.accent),
                ("focus on field", palette.ring, palette.background),
                ("input outline", palette.input, palette.title_bar),
                ("field outline", palette.input, palette.secondary),
                ("engaged resize grip", palette.primary, palette.muted),
                ("selected tab outline", palette.primary, palette.tab_bar),
                ("focused tab outline", palette.ring, palette.tab_active),
            ] {
                assert_contrast(name, mode, foreground, background, 3.);
            }
        }
    }

    #[test]
    fn explorer_outlines_have_strong_contrast_in_both_appearances() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut palette = Theme::default().colors;
            apply_palette(&mut palette, mode);
            let dark = mode.is_dark();
            for (selected, background) in [(false, palette.sidebar), (true, palette.sidebar_accent)]
            {
                assert_contrast(
                    "folder behind badge",
                    mode,
                    ExplorerIcon::group_folder_ink(dark),
                    background,
                    4.,
                );
                for icon in ExplorerIcon::ALL {
                    assert_contrast("tree icon", mode, icon.ink(dark, selected), background, 4.);
                }
            }
        }
    }

    fn assert_contrast(
        name: &str,
        mode: ThemeMode,
        first: gpui_kit::Hsla,
        second: gpui_kit::Hsla,
        minimum: f32,
    ) {
        let luminance = |color| {
            let gpui_kit::Rgba { r, g, b, .. } = color;
            let linear = |channel: f32| {
                if channel <= 0.04045 {
                    channel / 12.92
                } else {
                    ((channel + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        };
        let first = luminance(first.into());
        let second = luminance(second.into());
        let ratio = (first.max(second) + 0.05) / (first.min(second) + 0.05);
        assert!(ratio >= minimum, "{mode:?} {name}: {ratio:.2} < {minimum}");
    }
}
