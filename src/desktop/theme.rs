mod bearded;
mod presets;

use gpui_kit::assets::IconName;
use gpui_kit::base::input::{DiagnosticColors, InputEditorStyle};
use gpui_kit::component::{
    ActiveTheme, Theme, ThemeColor, ThemeMode,
    highlighter::{HighlightTheme, LanguageRegistry},
};
use gpui_kit::component::{
    Selectable, Sizable,
    button::{Button, ButtonRounded, ButtonVariants},
};
use gpui_kit::{App, Hsla, IntoElement, Styled, WindowAppearance, px, rgb};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    System,
    Light,
    #[default]
    Dark,
    IslandsLight,
    IslandsDarcula,
    HighContrast,
    ClassicDark,
    LightHeader,
    Darcula,
    Fjord,
    Plum,
    Abyss,
    Paper,
    Mint,
    Amber,
    Imported(ImportedColors),
    TokyoNight,
    OneDarkPro,
    Dracula,
    CatppuccinMocha,
    CatppuccinLatte,
    Bearded(u64),
}

/// A data-only theme, never an executable extension or external resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedColors {
    pub background: u32,
    pub foreground: u32,
    pub accent: u32,
    pub light: bool,
    pub jetbrains: bool,
}

impl Appearance {
    pub const ALL: [Self; 20] = [
        Self::System,
        Self::Light,
        Self::Dark,
        Self::IslandsLight,
        Self::IslandsDarcula,
        Self::HighContrast,
        Self::ClassicDark,
        Self::LightHeader,
        Self::Darcula,
        Self::Fjord,
        Self::Plum,
        Self::Abyss,
        Self::Paper,
        Self::Mint,
        Self::Amber,
        Self::TokyoNight,
        Self::OneDarkPro,
        Self::Dracula,
        Self::CatppuccinMocha,
        Self::CatppuccinLatte,
    ];

    pub fn choices() -> impl Iterator<Item = Self> {
        Self::ALL
            .into_iter()
            .filter(|a| !a.optional())
            .chain(bearded::choices())
    }

    pub fn optional(self) -> bool {
        matches!(
            self,
            Self::Fjord
                | Self::Plum
                | Self::Abyss
                | Self::Paper
                | Self::Mint
                | Self::Amber
                | Self::Imported(_)
        )
    }

    pub fn swatches(self, mode: ThemeMode) -> [Hsla; 4] {
        let fixed = self.fixed(mode);
        let colors = query_colors(fixed, fixed.resolve(WindowAppearance::Dark));
        if let Some(syntax) = presets::palette(fixed)
            .map(|palette| palette.syntax)
            .or((fixed == Self::Dark).then_some(islands::SYNTAX))
        {
            return [
                colors.background,
                rgb(syntax[0]).into(),
                rgb(syntax[2]).into(),
                rgb(syntax[3]).into(),
            ];
        }
        [
            colors.background,
            colors.foreground,
            colors.selection,
            colors.gutter_divider,
        ]
    }

    pub fn is_light(self, mode: ThemeMode) -> bool {
        !self.fixed(mode).resolve(WindowAppearance::Dark).is_dark()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Islands Dark",
            Self::IslandsLight => "Islands Light",
            Self::IslandsDarcula => "Islands Darcula",
            Self::HighContrast => "High Contrast",
            Self::ClassicDark => "Dark",
            Self::LightHeader => "Light with Light Header",
            Self::Darcula => "Darcula",
            Self::Fjord => "Fjord",
            Self::Plum => "Plum Night",
            Self::Abyss => "Ocean Depths",
            Self::Paper => "Paper White",
            Self::Mint => "Mint Tea",
            Self::Amber => "Amber Terminal",
            Self::Imported(c) => {
                if c.jetbrains {
                    "JetBrains import"
                } else {
                    "VS Code import"
                }
            }
            Self::TokyoNight => "Tokyo Night",
            Self::OneDarkPro => "One Dark Pro",
            Self::Dracula => "Dracula",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::CatppuccinLatte => "Catppuccin Latte",
            Self::Bearded(id) => {
                bearded::get(id).map_or("Unavailable Bearded theme", |theme| theme.label.as_str())
            }
        }
    }

    fn resolve(self, system: WindowAppearance) -> ThemeMode {
        match self {
            Self::System => system.into(),
            Self::Imported(c) if c.light => ThemeMode::Light,
            Self::IslandsLight
            | Self::LightHeader
            | Self::Paper
            | Self::Mint
            | Self::Light
            | Self::CatppuccinLatte => ThemeMode::Light,
            Self::Bearded(id) if bearded::get(id).is_some_and(|theme| theme.light) => {
                ThemeMode::Light
            }
            _ => ThemeMode::Dark,
        }
    }

    pub(super) fn configure_window(self, cx: &App) {
        cx.set_window_appearance(match self {
            Self::System => None,
            choice if choice.is_light(ThemeMode::Dark) => Some(WindowAppearance::Light),
            _ => Some(WindowAppearance::Dark),
        });
    }

    pub fn select(self, window: &gpui_kit::Window, cx: &mut App) {
        self.configure_window(cx);
        self.apply(window.appearance(), cx);
    }

    pub fn apply(self, system: WindowAppearance, cx: &mut App) {
        apply_tokens(self, self.resolve(system), cx);
    }
}

const MONO_FONT_FAMILY: &str = "JetBrains Mono";

#[derive(Clone, Copy, PartialEq, Eq)]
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
            Self::Red => (0xff6468, 0xc40019),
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

    let faces: [&'static [u8]; 6] = [
        include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf"),
        include_bytes!("../../assets/fonts/JetBrainsMono-Medium.ttf"),
        include_bytes!("../../assets/fonts/JetBrainsMono-SemiBold.ttf"),
        include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf"),
        include_bytes!("../../assets/fonts/DataStudioMonoWide-Regular.ttf"),
        include_bytes!("../../assets/fonts/DataStudioMonoExtraWide-Regular.ttf"),
    ];
    cx.text_system()
        .add_fonts(faces.into_iter().map(Cow::Borrowed).collect())
        .expect("Could not register the bundled JetBrains Mono fonts");
}

fn apply_tokens(appearance: Appearance, mode: ThemeMode, cx: &mut App) {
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

        appearance.fill_palette(&mut theme.colors, mode);
        theme.highlight_theme = highlight_theme(appearance, mode);
    });
}

fn highlight_theme(appearance: Appearance, mode: ThemeMode) -> Arc<HighlightTheme> {
    static THEMES: [OnceLock<Arc<HighlightTheme>>; Appearance::ALL.len()] =
        [const { OnceLock::new() }; Appearance::ALL.len()];
    let fixed = appearance.fixed(mode);
    if let Appearance::Bearded(id) = fixed
        && let Some(entry) = bearded::get(id)
    {
        return entry
            .highlight
            .get_or_init(|| make_highlight_theme(fixed))
            .clone();
    }
    if let Appearance::Imported(_) = fixed {
        // One app theme and one SQL theme may be active at once.
        thread_local! { static CACHE: std::cell::RefCell<Vec<(Appearance, Arc<HighlightTheme>)>> = const {std::cell::RefCell::new(Vec::new())}; }
        return CACHE.with_borrow_mut(|cache| {
            if let Some((_, theme)) = cache.iter().find(|(a, _)| *a == fixed) {
                return theme.clone();
            }
            let theme = make_highlight_theme(fixed);
            if cache.len() >= 2 {
                cache.remove(0);
            }
            cache.push((fixed, theme.clone()));
            theme
        });
    }
    let index = Appearance::ALL
        .iter()
        .position(|theme| *theme == fixed)
        .unwrap_or(2);
    THEMES[index]
        .get_or_init(|| make_highlight_theme(Appearance::ALL[index]))
        .clone()
}

// Shared Islands Dark layers and editor inks. The stored appearance remains "dark".
mod islands {
    pub const SURFACE: u32 = 0x191a1c;
    pub const INSET: u32 = 0x212326;
    pub const CHROME: u32 = 0x26282c;
    pub const RAISED: u32 = 0x33353b;
    pub const OUTLINE: u32 = 0x40434a;
    pub const TEXT: u32 = 0xd1d3d9;
    pub const MUTED: u32 = 0x9fa2a8;
    pub const CODE: u32 = 0xbcbec4;
    pub const KEYWORD: u32 = 0xcf8e6d;
    pub const FUNCTION: u32 = 0x56a8f5;
    pub const STRING: u32 = 0x6aab73;
    pub const NUMBER: u32 = 0x2aacb8;
    pub const SYNTAX: [u32; 5] = [KEYWORD, FUNCTION, STRING, NUMBER, 0x7a7e85];
}

pub(in crate::desktop) const SQL_NUMBER_PATTERN: &str =
    "^[-+]?([0-9]+([.][0-9]*)?|[.][0-9]+)([eE][-+]?[0-9]+)?$";

/// GPUI keeps the first capture for a range. The bundled SQL grammar captures
/// every literal as a string before testing for numbers, including decimals.
/// Give unquoted numbers priority without changing parsing or execution.
pub(super) fn register_sql_highlights() {
    static REGISTER: std::sync::Once = std::sync::Once::new();
    REGISTER.call_once(|| {
        let registry = LanguageRegistry::singleton();
        let Some(mut sql) = registry.language("sql") else {
            return;
        };
        sql.highlights = format!(
            "((literal) @number (#match? @number \"{SQL_NUMBER_PATTERN}\"))\n{}",
            sql.highlights
        )
        .into();
        registry.register("sql", &sql);
    });
}

fn make_highlight_theme(appearance: Appearance) -> Arc<HighlightTheme> {
    let mode = appearance.resolve(WindowAppearance::Dark);
    let mut theme = if mode.is_dark() {
        HighlightTheme::default_dark()
    } else {
        HighlightTheme::default_light()
    };
    let colors = query_colors(appearance, mode);
    let theme_data = Arc::make_mut(&mut theme);
    theme_data.name = appearance.label().into();
    let editor = &mut theme_data.style;
    editor.editor_background = Some(colors.background);
    editor.editor_foreground = Some(colors.foreground);
    editor.editor_gutter_background = Some(colors.background);
    editor.editor_line_number = Some(colors.line_number);
    editor.editor_active_line_number = Some(colors.active_line_number);
    editor.editor_active_line = Some(colors.active_line);
    let tone = |accent: Accent| accent.ink(mode.is_dark());
    let red = tone(Accent::Red);
    editor.status = serde_json::from_value(json!({
        "error": red,
        "error.background": colors.background.blend(red.alpha(0.07)),
        "warning": tone(Accent::Amber),
        "info": tone(Accent::Blue),
        "success": tone(Accent::Green),
        "deleted": red,
        "created": tone(Accent::Green),
        "modified": tone(Accent::Amber),
        "hint": tone(Accent::Purple),
    }))
    .expect("DataStudio editor status colors are valid");

    let syntax = &mut editor.syntax;
    let [keyword, function, string, number, comment] = presets::palette(appearance)
        .map(|preset| preset.syntax)
        .unwrap_or(if mode.is_dark() {
            islands::SYNTAX
        } else {
            [0x784128, 0x28547d, 0x2d6038, 0x1b575c, 0x525a65]
        })
        .map(|hex| {
            let ink: Hsla = rgb(hex).into();
            // Keep the original Islands inks, including the deliberately dim comment gray.
            let ink = if appearance == Appearance::Dark {
                ink
            } else {
                readable_ink(ink, colors.background)
            };
            serde_json::from_value(json!({"color": ink}))
                .expect("DataStudio syntax colors are valid")
        });
    syntax.comment = comment;
    syntax.comment_doc = comment;
    syntax.keyword = keyword;
    syntax.attribute = function;
    syntax.tag = function;
    syntax.function = function;
    syntax.constructor = function;
    syntax.type_ = function;
    syntax.number = number;
    syntax.boolean = number;
    syntax.constant = number;
    syntax.string = string;
    syntax.string_escape = string;
    syntax.string_regex = string;
    syntax.string_special = string;
    syntax.string_special_symbol = string;
    syntax.variable_special = function;
    theme
}

impl Appearance {
    fn fill_palette(self, colors: &mut ThemeColor, mode: ThemeMode) {
        apply_palette(colors, mode);
        if let Some(preset) = presets::palette(self) {
            preset.apply(colors, mode);
        }
    }

    pub(super) fn preview_palette(self, cx: &App) -> ThemeColor {
        let mut colors = cx.theme().colors;
        self.fill_palette(&mut colors, self.resolve(cx.window_appearance()));
        colors
    }

    fn fixed(self, mode: ThemeMode) -> Self {
        match self {
            Self::System if mode.is_dark() => Self::Dark,
            Self::System => Self::Light,
            _ => self,
        }
    }

    pub(super) fn sql_editor_style(
        self,
        syntax: Option<Appearance>,
        cx: &App,
    ) -> (EditorColors, InputEditorStyle) {
        let (mut colors, mut style) = self.editor_style(cx);
        let app = self.fixed(cx.theme().mode);
        if let Some(choice) = syntax.filter(|choice| *choice != Self::System && *choice != app) {
            let syntax_colors = query_colors(choice, choice.resolve(WindowAppearance::Dark));
            colors.foreground = readable_ink(syntax_colors.foreground, colors.background);
            style.foreground = colors.foreground;
            style.highlight_styles = Arc::new(SqlSyntax {
                theme: highlight_theme(choice, cx.theme().mode),
                background: colors.background,
            });
        }
        (colors, style)
    }

    pub(super) fn editor_style(self, cx: &App) -> (EditorColors, InputEditorStyle) {
        let theme = cx.theme();
        let fixed = self.fixed(theme.mode);
        let mode = fixed.resolve(WindowAppearance::Dark);
        let colors = query_colors(fixed, mode);
        let highlight = highlight_theme(fixed, mode);
        let style = InputEditorStyle {
            foreground: colors.foreground,
            muted_foreground: colors.line_number,
            background: colors.background,
            border: colors.gutter_divider,
            selection: colors.selection,
            caret: colors.caret,
            diagnostics: DiagnosticColors {
                error: highlight.style.status.error(cx),
                warning: highlight.style.status.warning(cx),
                info: highlight.style.status.info(cx),
                hint: highlight.style.status.hint(cx),
            },
            editor_invisible: highlight.style.editor_invisible,
            editor_active_line: highlight.style.editor_active_line,
            editor_gutter_background: highlight.style.editor_gutter_background,
            highlight_styles: highlight,
            fold_icon_renderer: Some(std::rc::Rc::new(|row, folded| {
                Button::new(("fold-icon", row))
                    .ghost()
                    .icon(if folded {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .xsmall()
                    .rounded(ButtonRounded::Small)
                    .size(px(14.))
                    .selected(folded)
                    .into_any_element()
            })),
        };
        (colors, style)
    }
}

struct SqlSyntax {
    theme: Arc<HighlightTheme>,
    background: Hsla,
}

impl gpui_kit::base::input::HighlightStyleResolver for SqlSyntax {
    fn style(&self, name: &str) -> Option<gpui_kit::HighlightStyle> {
        let mut style = gpui_kit::base::input::HighlightStyleResolver::style(&*self.theme, name)?;
        style.color = style
            .color
            .map(|color| readable_ink(color, self.background));
        style.background_color = None;
        Some(style)
    }
}

pub(super) fn readable_ink(color: Hsla, background: Hsla) -> Hsla {
    let luminance = |color: Hsla| {
        let gpui_kit::Rgba { r, g, b, .. } = color.into();
        let linear = |x: f32| {
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    };
    let background_luminance = luminance(background);
    let contrast = |color| {
        let value = luminance(color);
        (value.max(background_luminance) + 0.05) / (value.min(background_luminance) + 0.05)
    };
    if contrast(color) >= 4.5 {
        return color;
    }
    let target: Hsla = rgb(if background_luminance >= 0.179 {
        0
    } else {
        0xffffff
    })
    .into();
    let (mut lower, mut upper) = (0., 1.);
    for _ in 0..8 {
        let amount = (lower + upper) / 2.;
        if contrast(color.blend(target.alpha(amount))) < 4.5 {
            lower = amount;
        } else {
            upper = amount;
        }
    }
    color.blend(target.alpha(upper))
}

#[derive(Clone, Copy)]
pub(super) struct EditorColors {
    pub background: Hsla,
    pub caret: Hsla,
    pub foreground: Hsla,
    pub active_line: Hsla,
    pub selection: Hsla,
    pub line_number: Hsla,
    pub active_line_number: Hsla,
    pub gutter_divider: Hsla,
}

fn query_colors(appearance: Appearance, mode: ThemeMode) -> EditorColors {
    if let Some(preset) = presets::palette(appearance) {
        return preset.editor_colors();
    }
    editor_colors(mode)
}

fn editor_colors(mode: ThemeMode) -> EditorColors {
    let color = |dark, light| rgb(if mode.is_dark() { dark } else { light }).into();
    EditorColors {
        background: color(islands::SURFACE, 0xffffff),
        caret: color(0xced0d6, 0x142034),
        foreground: color(islands::CODE, 0x28313c),
        active_line: color(0x1f2024, 0xf0f0f0),
        selection: color(islands::RAISED, 0xd9dadd),
        line_number: color(0x8b8e94, 0x656d78),
        active_line_number: color(0xa1a3ab, 0x35404c),
        gutter_divider: color(0x323438, 0xc4c7cc),
    }
}

/// The output header, controls and viewport form a single tool window.
#[derive(Clone, Copy)]
pub(super) struct OutputColors {
    pub console: Hsla,
    pub surface: Hsla,
    pub divider: Hsla,
    pub tab: Hsla,
    pub outline: Hsla,
    pub text: Hsla,
    pub secondary: Hsla,
}

impl Appearance {
    pub(super) fn output_colors(self, theme: &Theme) -> OutputColors {
        OutputColors {
            surface: theme.table,
            console: theme.table_head_foreground,
            divider: theme.sidebar_border,
            tab: theme.secondary,
            outline: if self.fixed(theme.mode) == Self::Dark {
                rgb(islands::OUTLINE).into()
            } else {
                theme.input
            },
            text: theme.foreground,
            secondary: theme.muted_foreground,
        }
    }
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

// Active choices and grid text share a blue fill. Inactive explorer rows and
// syntax-specific editor selections remain part of each theme's own palette.
fn selection_rgb(dark: bool) -> u32 {
    if dark { 0x2b4370 } else { 0xc6dcff }
}

fn selection_fill(mode: ThemeMode) -> Hsla {
    rgb(selection_rgb(mode.is_dark())).into()
}

// Explorer focus follows the active row. Menus and the editor leave a neutral selection behind.
pub(super) fn explorer_selection(theme: &Theme, focused: bool) -> Hsla {
    if focused && theme.mode.is_dark() && theme.sidebar == rgb(islands::SURFACE).into() {
        selection_fill(theme.mode)
    } else {
        theme.sidebar_accent
    }
}

pub(super) fn explorer_metadata(mode: ThemeMode) -> Hsla {
    rgb(if mode.is_dark() { 0x8b8e94 } else { 0x5d6b80 }).into()
}

pub(super) fn breadcrumb_highlights(mode: ThemeMode) -> (Hsla, Hsla) {
    let (hover, pressed) = if mode.is_dark() {
        (0x313131, 0x393939)
    } else {
        (0xdddddd, 0xd1d1d1)
    };
    (rgb(hover).into(), rgb(pressed).into())
}

fn apply_palette(palette: &mut ThemeColor, mode: ThemeMode) {
    let dark = mode.is_dark();
    let color = |dark_value, light_value| rgb(if dark { dark_value } else { light_value }).into();

    palette.background = color(islands::SURFACE, 0xffffff);
    palette.foreground = color(islands::TEXT, 0x142034);
    palette.sidebar = color(islands::SURFACE, 0xf0f4fa);
    palette.sidebar_foreground = color(islands::TEXT, 0x142034);
    palette.sidebar_accent = color(islands::RAISED, 0xdceaff);
    palette.sidebar_accent_foreground = color(islands::TEXT, 0x0048b6);
    palette.sidebar_border = color(islands::CHROME, 0xc4d0e2);
    palette.border = color(0x323438, 0xc4d0e2);
    palette.input = color(0x73767c, 0x607798);
    palette.muted = color(islands::CHROME, 0xe7edf6);
    palette.muted_foreground = color(islands::MUTED, 0x435570);
    palette.accent = color(0x24385b, 0xdceaff);
    palette.accent_foreground = palette.sidebar_accent_foreground;
    palette.primary = Accent::Blue.ink(dark);
    palette.primary_foreground = color(islands::SURFACE, 0xffffff);
    palette.button_primary = color(islands::OUTLINE, 0x105bdd);
    palette.button_primary_hover = color(0x4c4f56, 0x1b63e7);
    palette.button_primary_active = color(islands::RAISED, 0x004fc8);
    palette.button_primary_foreground = color(0xdddfe4, 0xffffff);
    palette.button_danger = color(0xa72d39, 0xd40820);
    palette.button_danger_hover = color(0xb0313e, 0xe30921);
    palette.button_danger_active = color(0x962433, 0xb80016);
    palette.button_danger_foreground = palette.button_primary_foreground;
    palette.button = color(0x2b2d30, 0xe7efff);
    palette.button_foreground = palette.foreground;
    palette.button_hover = color(islands::RAISED, 0xe2edff);
    palette.button_active = color(islands::OUTLINE, 0xd2e5ff);
    palette.secondary = color(islands::CHROME, 0xf2f6fc);
    palette.secondary_foreground = palette.foreground;
    palette.secondary_hover = palette.button_hover;
    palette.secondary_active = palette.button_active;
    palette.popover = color(islands::CHROME, 0xffffff);
    palette.popover_foreground = palette.sidebar_foreground;
    palette.title_bar = color(islands::CHROME, 0xe7edf6);
    palette.title_bar_border = palette.sidebar_border;
    palette.tab_bar = palette.sidebar;
    palette.tab = palette.sidebar;
    palette.tab_active = color(islands::CHROME, 0xdceaff);
    palette.tab_active_foreground = palette.foreground;
    palette.tab_foreground = palette.muted_foreground;
    palette.selection = selection_fill(mode);
    palette.caret = palette.foreground;
    palette.list = palette.background;
    palette.list_active = palette.sidebar_accent;
    palette.list_hover = palette.button_hover;
    palette.table = palette.background;
    palette.table_head = color(0x292b2e, 0xe7edf6);
    palette.table_head_foreground = color(islands::CODE, 0x142034);
    palette.table_row_border = color(0x323438, 0xc4d0e2);
    palette.table_hover = color(islands::CHROME, 0xe2edff);
    palette.table_even = color(islands::INSET, 0xf4f7fc);
    palette.table_active = palette.selection;
    palette.ring = color(islands::MUTED, 0x0053c9);
    palette.table_active_border = color(0x70a5ff, 0x245ec4);
    palette.scrollbar_thumb = color(0x5f6269, 0x7388a5);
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
    fn syntax_cache_reuses_only_the_resolved_appearance() {
        let dark = highlight_theme(Appearance::Dark, ThemeMode::Dark);
        let light = highlight_theme(Appearance::System, ThemeMode::Light);
        assert!(!Arc::ptr_eq(&dark, &light));
        assert!(Arc::ptr_eq(
            &dark,
            &highlight_theme(Appearance::System, ThemeMode::Dark)
        ));
        assert!(Arc::ptr_eq(
            &light,
            &highlight_theme(Appearance::Light, ThemeMode::Dark)
        ));
    }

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
    fn named_themes_keep_sql_syntax_and_workbench_text_readable() {
        for appearance in Appearance::ALL {
            let Some(preset) = presets::palette(appearance) else {
                continue;
            };
            let mode = appearance.resolve(WindowAppearance::Dark);
            let mut colors = Theme::default().colors;
            preset.apply(&mut colors, mode);
            let editor = preset.editor_colors();
            let highlight = highlight_theme(appearance, mode);
            assert_eq!(highlight.name, appearance.label());
            assert_eq!(highlight.style.editor_background, Some(editor.background));
            for (foreground, background) in [
                (colors.foreground, colors.background),
                (colors.sidebar_foreground, colors.sidebar),
                (colors.popover_foreground, colors.popover),
                (colors.table_head_foreground, colors.table_head),
                (colors.button_primary_foreground, colors.button_primary),
                (editor.foreground, editor.selection),
                (editor.line_number, editor.background),
            ] {
                assert_contrast(appearance.label(), mode, foreground, background, 4.5);
            }
            for token in preset.syntax {
                assert_contrast(
                    appearance.label(),
                    mode,
                    rgb(token).into(),
                    editor.background,
                    4.5,
                );
            }
        }
    }

    #[test]
    fn sql_grammar_distinguishes_quoted_numbers_and_preserves_islands_inks() {
        use gpui_kit::component::{Rope, highlighter::SyntaxHighlighter};

        register_sql_highlights();
        let sql = "-- 123\nSELECT '501', 42, 12.50, 'မြန်မာ' /* 1 */ FROM customers LIMIT 3;";
        let mut parser = SyntaxHighlighter::new("sql");
        assert!(parser.update(None, &Rope::from(sql), None));
        for choice in [Appearance::Dark, Appearance::System, Appearance::TokyoNight] {
            let theme = highlight_theme(choice, ThemeMode::Dark);
            let styles = parser.styles(&(0..sql.len()), &*theme);
            let [keyword, string, number, comment] = if choice == Appearance::TokyoNight {
                [0xbb9af7, 0x9ece6a, 0xff9e64, 0x8792b8]
            } else {
                [0xcf8e6d, 0x6aab73, 0x2aacb8, 0x7a7e85]
            };
            for (token, hex) in [
                ("-- 123", comment),
                ("SELECT", keyword),
                ("'501'", string),
                ("42", number),
                ("12.50", number),
                ("'မြန်မာ'", string),
                ("/* 1 */", comment),
                ("FROM", keyword),
                ("LIMIT", keyword),
                ("3;", number),
            ] {
                let offset = sql.find(token).unwrap();
                let ink = styles
                    .iter()
                    .find(|(range, _)| range.contains(&offset))
                    .and_then(|(_, style)| style.color);
                assert_eq!(ink, Some(rgb(hex).into()), "{choice:?} {token}");
            }
        }
    }

    #[test]
    fn output_uses_the_shared_workbench_palette() {
        let mut theme = Theme::default();
        theme.mode = ThemeMode::Dark;
        apply_palette(&mut theme.colors, theme.mode);
        let colors = Appearance::Dark.output_colors(&theme);
        assert_eq!(colors.surface, rgb(0x191a1c).into());
        assert_eq!(
            Appearance::System.output_colors(&theme).surface,
            colors.surface
        );
        assert_eq!(colors.divider, rgb(0x26282c).into());
        assert_ne!(colors.outline, colors.tab);
        for ink in [colors.text, colors.secondary, colors.console] {
            for surface in [colors.surface, colors.tab] {
                assert_contrast("output header", theme.mode, ink, surface, 4.5);
            }
        }
        for choice in [Appearance::TokyoNight, Appearance::Light] {
            assert_eq!(choice.output_colors(&theme).surface, theme.table);
        }
    }

    #[test]
    fn dark_workbench_surfaces_use_the_editor_palette() {
        let mut palette = Theme::default().colors;
        apply_palette(&mut palette, ThemeMode::Dark);

        let editor = editor_colors(ThemeMode::Dark);
        assert_eq!(editor.background, palette.background);
        for (name, surface, expected) in [
            ("workbench", palette.background, 0x191a1c),
            ("Explorer", palette.sidebar, 0x191a1c),
            ("tab strip", palette.tab_bar, 0x191a1c),
            ("header and footer", palette.title_bar, 0x26282c),
            ("menu", palette.popover, 0x26282c),
            ("divider", palette.border, 0x323438),
            ("data grid", palette.table, 0x191a1c),
            ("UI text", palette.foreground, 0xd1d3d9),
            ("muted labels", palette.muted_foreground, 0x9fa2a8),
            ("SQL text", editor.foreground, 0xbcbec4),
            ("current line", editor.active_line, 0x1f2024),
            ("gutter divider", editor.gutter_divider, 0x323438),
        ] {
            assert_eq!(surface, rgb(expected).into(), "{name}");
        }
        assert_eq!(
            serde_json::to_string(&Appearance::Dark).unwrap(),
            r#""dark""#
        );
        assert_eq!(Appearance::Dark.label(), "Islands Dark");
        assert_eq!(
            Appearance::System.swatches(ThemeMode::Dark),
            Appearance::Dark.swatches(ThemeMode::Dark)
        );
        assert_eq!(palette.sidebar, palette.background);
        assert!(palette.sidebar.l < palette.title_bar.l);
        assert!(palette.table.l < palette.table_even.l);
    }

    #[test]
    fn dark_interaction_fills_distinguish_cell_and_menu_selection() {
        let mut palette = Theme::default().colors;
        apply_palette(&mut palette, ThemeMode::Dark);

        for (name, fill) in [
            ("Explorer selection", palette.sidebar_accent),
            ("selected list item", palette.list_active),
        ] {
            assert_eq!(fill, palette.sidebar_accent, "{name}");
            assert_eq!(fill, rgb(0x33353b).into());
        }
        assert_eq!(palette.accent, rgb(0x24385b).into());
        assert_eq!(palette.tab_active, rgb(0x26282c).into());
        assert_eq!(palette.table_active, rgb(0x2b4370).into());
        assert_contrast(
            "selected cell",
            ThemeMode::Dark,
            palette.table_head_foreground,
            palette.table_active,
            4.5,
        );
        assert!(palette.button.l < palette.button_hover.l);
        assert!(palette.button_hover.l < palette.button_active.l);
    }

    #[test]
    fn grid_and_inline_selection_use_the_same_blue_in_every_appearance() {
        for app in Appearance::choices().chain(Appearance::ALL) {
            for system in [WindowAppearance::Dark, WindowAppearance::Light] {
                let mode = app.resolve(system);
                let mut palette = Theme::default().colors;
                app.fill_palette(&mut palette, mode);
                let blue = if mode.is_dark() { 0x2b4370 } else { 0xc6dcff };
                assert_eq!(palette.table_active, rgb(blue).into(), "{}", app.label());
                assert_eq!(palette.selection, palette.table_active);
                assert_contrast(
                    "grid edge",
                    mode,
                    palette.table_active_border,
                    palette.table_active,
                    3.,
                );
                assert_contrast(
                    "cell text",
                    mode,
                    palette.table_head_foreground,
                    palette.table_active,
                    4.5,
                );
                assert_contrast(
                    "selected text",
                    mode,
                    palette.foreground,
                    palette.selection,
                    4.5,
                );
            }
        }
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
                (
                    "explorer metadata",
                    explorer_metadata(mode),
                    palette.sidebar,
                ),
                (
                    "connection details",
                    palette.muted_foreground,
                    palette.accent,
                ),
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
    fn code_editor_rows_and_selection_keep_text_readable() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut palette = Theme::default().colors;
            apply_palette(&mut palette, mode);
            let editor = editor_colors(mode);
            assert_ne!(editor.active_line, palette.background);
            assert_ne!(editor.active_line, editor.selection);
            assert_contrast(
                "line number",
                mode,
                editor.line_number,
                palette.background,
                4.5,
            );
            assert_contrast(
                "current line number",
                mode,
                editor.active_line_number,
                editor.active_line,
                4.5,
            );
            for background in [palette.background, editor.active_line, editor.selection] {
                assert_contrast("query text", mode, editor.foreground, background, 4.5);
            }
        }
    }

    #[test]
    fn breadcrumb_highlights_are_neutral_and_keep_text_readable() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut palette = Theme::default().colors;
            apply_palette(&mut palette, mode);
            let (hover, pressed) = breadcrumb_highlights(mode);
            assert_ne!(hover, pressed);
            for background in [hover, pressed] {
                assert!(background.s.abs() < f32::EPSILON);
                assert_ne!(background, palette.title_bar);
                assert_contrast(
                    "breadcrumb label",
                    mode,
                    palette.muted_foreground,
                    background,
                    4.5,
                );
                assert_contrast(
                    "current breadcrumb",
                    mode,
                    palette.sidebar_foreground,
                    background,
                    4.5,
                );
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
