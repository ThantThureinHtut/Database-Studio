mod explorer_icon;
pub(super) mod grid;

pub(super) use explorer_icon::ExplorerIcon;

use super::{demo::Action, profile::Engine, theme::Accent};
use gpui_kit::{
    assets::{Assets, IconName, icon_assets},
    component::{
        ActiveTheme, Icon,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        menu::PopupMenuItem,
        searchable_list::SearchableListItem,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};
use std::borrow::Cow;
use std::time::Duration;

pub const CONTROL_HEIGHT: f32 = 30.;
pub const UI_TEXT: f32 = 13.;
const MENU_ICON_SIZE: Pixels = px(14.);
pub(super) const HOVER_HINT_DELAY: Duration = Duration::from_millis(850);
pub(super) const QUERY_RUN_ICON: &str = "query-toolbar/run.svg";
pub(super) const QUERY_STOP_ICON: &str = "query-toolbar/stop.svg";
pub(super) const ASK_ICON: &str = "assistant/hand.svg";
pub(super) const AUTO_ICON: &str = "assistant/terminal.svg";
const TOOLBAR_ICONS: &[(&str, &[u8])] = &[
    (ASK_ICON, include_bytes!("../../assets/assistant/hand.svg")),
    (
        AUTO_ICON,
        include_bytes!("../../assets/assistant/terminal.svg"),
    ),
    (
        QUERY_RUN_ICON,
        include_bytes!("../../assets/query-toolbar/run.svg"),
    ),
    (
        QUERY_STOP_ICON,
        include_bytes!("../../assets/query-toolbar/stop.svg"),
    ),
];

icon_assets!(
    WorkbenchIcons,
    [
        ArrowDown,
        CircleArrowDown,
        ArrowRight,
        ArrowUp,
        ArrowUpFromLine,
        ChartLine,
        Sparkles,
        BookOpen,
        ArrowLeft,
        Maximize,
        Minimize,
        Paperclip,
        Slash,
        Keyboard,
        Cable,
        ClipboardCopy,
        ListFilter,
        Minus,
        PaintBucket,
        RefreshCw,
        ScanEye,
        Table2,
        TableProperties,
        X,
        ArrowLeftRight,
        ArrowUpDown,
        ClipboardPaste,
        Clock,
        Columns2,
        Crosshair,
        Database,
        FileCode,
        FileDown,
        Funnel,
        Grip,
        KeyRound,
        Layers,
        Link2,
        ListEnd,
        LocateFixed,
        LockKeyhole,
        Monitor,
        Moon,
        Pin,
        Printer,
        PanelRight,
        Redo2,
        RotateCw,
        Rows2,
        Sun,
        Pencil,
        Save,
        Server,
        ShieldCheck,
        Table,
        Terminal,
        TextWrap,
        TriangleAlert,
        Trash,
        Undo2,
        Wrench,
    ]
);

pub struct DesktopAssets;

const SQL_SERVER_GLYPH: &str = "database-logos/sql-server.svg";
const SQLITE_LOGO: &str = "database-logos/sqlite.svg";
const MONGODB_DARK_LOGO: &str = "database-logos/mongodb-dark.svg";
const MONGODB_LIGHT_LOGO: &str = "database-logos/mongodb-light.svg";
const REDIS_LOGO: &str = "database-logos/redis.png";
const ENGINE_LOGOS: &[(&str, &[u8])] = &[
    (
        SQL_SERVER_GLYPH,
        include_bytes!("../../assets/database-logos/sql-server.svg"),
    ),
    (
        SQLITE_LOGO,
        include_bytes!("../../assets/database-logos/sqlite.svg"),
    ),
    (
        MONGODB_DARK_LOGO,
        include_bytes!("../../assets/database-logos/mongodb-dark.svg"),
    ),
    (
        MONGODB_LIGHT_LOGO,
        include_bytes!("../../assets/database-logos/mongodb-light.svg"),
    ),
    (
        REDIS_LOGO,
        include_bytes!("../../assets/database-logos/redis.png"),
    ),
];

impl AssetSource for DesktopAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = artwork().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        match WorkbenchIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut entries = Assets.list(path)?;
        entries.extend(WorkbenchIcons.list(path)?);
        entries.extend(
            artwork()
                .map(|(name, _)| name)
                .filter(|name| name.starts_with(path))
                .map(SharedString::from),
        );
        Ok(entries)
    }
}

fn artwork() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    ENGINE_LOGOS
        .iter()
        .chain(TOOLBAR_ICONS)
        .copied()
        .chain(grid::ART.iter().copied())
        .chain(ExplorerIcon::assets())
}

pub fn command(id: impl Into<ElementId>, icon: IconName, label: impl Into<SharedString>) -> Button {
    Button::new(id)
        .h(px(CONTROL_HEIGHT))
        .text_size(px(UI_TEXT))
        .shadow(Vec::new())
        .icon(icon)
        .label(label)
}

pub fn icon_button(
    id: impl Into<ElementId>,
    icon: impl Into<Icon>,
    description: impl Into<SharedString>,
) -> Button {
    Button::new(id)
        .size(px(CONTROL_HEIGHT))
        .ghost()
        .shadow(Vec::new())
        .icon(icon.into())
        .accessibility_label(description)
}

/// A single GPUI node for enabled controls whose caller already paints the
/// content and state. Keep menu, disabled and loading actions on Button.
pub(super) fn flat_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    keyboard_ring: bool,
    theme: &component::Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .cursor_default()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .line_height(relative(1.25))
        .whitespace_nowrap()
        .rounded(theme.radius)
        .text_color(theme.foreground)
        .when(keyboard_ring, |button| {
            button.focus(|style| style.border_1().border_color(theme.ring))
        })
        .on_any_mouse_down(|event, window, cx| {
            // Keep focus in the editor until the action chooses a new target.
            window.prevent_default();
            if event.button == MouseButton::Left {
                component::GlobalState::suppress_text_selection(cx);
            }
        })
}

/// Opt in where a label or shortcut needs more context than the control shows.
pub fn hover_hint<E: InteractiveElement>(
    mut control: E,
    text: impl Into<SharedString>,
    shortcut: Option<(&dyn gpui_kit::Action, &'static str)>,
) -> E {
    let text = text.into();
    let shortcut = shortcut.map(|(action, context)| (action.boxed_clone(), context));
    let trigger = control.interactivity();
    trigger.tooltip_show_delay(HOVER_HINT_DELAY);
    trigger.tooltip(move |window, cx| {
        Tooltip::new(text.clone())
            .text_size(px(12.))
            .text_color(cx.theme().muted_foreground)
            .shadow(Vec::new())
            .when_some(shortcut.as_ref(), |tooltip, (action, context)| {
                tooltip.action(action.as_ref(), Some(*context))
            })
            .build(window, cx)
    });
    control
}

/// Inner actions keep native focus and key handling. The surrounding row or tab paints the surface.
pub fn surface_button(button: Button, cx: &App) -> Button {
    button.custom(ButtonCustomVariant::new(cx))
}

/// Paint the selection and keyboard focus on the same control surface.
pub fn choice_surface(selected: bool, keyboard_focused: bool, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_color(if keyboard_focused {
            theme.ring
        } else {
            theme.transparent
        })
        .bg(if selected {
            theme.tab_active
        } else {
            theme.transparent
        })
        .hover(|surface| {
            if selected {
                surface
            } else {
                surface.bg(theme.button_hover)
            }
        })
}

pub fn menu_icon(icon: IconName) -> Icon {
    Icon::from(icon).size(MENU_ICON_SIZE)
}

pub fn menu_command(icon: IconName, label: impl Into<SharedString>) -> PopupMenuItem {
    PopupMenuItem::new(label).icon(menu_icon(icon))
}

pub fn object_icon(engine: Engine) -> IconName {
    match engine {
        Engine::Mongo => IconName::FileCode,
        Engine::Redis => IconName::KeyRound,
        _ => IconName::Table,
    }
}

pub fn action_icon(action: Action) -> IconName {
    match action {
        Action::Namespace => IconName::Database,
        Action::Create | Action::AddField | Action::Add => IconName::Plus,
        Action::Edit(_) => IconName::Pencil,
        Action::Delete(_) | Action::Drop => IconName::Trash,
        Action::ReviewRows => IconName::ShieldCheck,
        Action::Relationships => IconName::Link2,
        Action::Convert => IconName::ArrowLeftRight,
        Action::Seed => IconName::Layers,
    }
}

enum EngineMark {
    Artwork(&'static str),
    Glyph(IconName, Hsla),
}

fn engine_mark(engine: Engine, dark: bool) -> EngineMark {
    match engine {
        Engine::Postgres => EngineMark::Glyph(IconName::Database, Accent::Blue.ink(dark)),
        Engine::Mysql => EngineMark::Glyph(IconName::Table, Accent::Amber.ink(dark)),
        Engine::SqlServer => EngineMark::Artwork(SQL_SERVER_GLYPH),
        Engine::Sqlite => EngineMark::Artwork(SQLITE_LOGO),
        Engine::Mongo => EngineMark::Artwork(if dark {
            MONGODB_DARK_LOGO
        } else {
            MONGODB_LIGHT_LOGO
        }),
        Engine::Redis => EngineMark::Artwork(REDIS_LOGO),
    }
}

/// Database identity marks and fallback glyphs share the same alignment slot.
#[derive(IntoElement)]
pub struct EngineIcon(pub Engine);

impl RenderOnce for EngineIcon {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mark = match engine_mark(self.0, cx.theme().mode.is_dark()) {
            EngineMark::Artwork(path) => img(path).size(px(18.)).into_any_element(),
            EngineMark::Glyph(icon, ink) => Icon::from(icon)
                .size(px(16.))
                .text_color(ink)
                .into_any_element(),
        };
        div()
            .size(px(18.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(mark)
    }
}

fn engine_entry(engine: Engine) -> Div {
    div()
        .flex()
        .items_center()
        .min_w_0()
        .gap_2()
        .child(EngineIcon(engine))
        .child(div().min_w_0().truncate().child(engine.name()))
}

impl SearchableListItem for Engine {
    type Value = Self;

    fn title(&self) -> SharedString {
        self.name().into()
    }

    fn value(&self) -> &Self {
        self
    }

    fn display_title(&self) -> Option<AnyElement> {
        Some(engine_entry(*self).into_any_element())
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        engine_entry(*self)
    }
}

#[cfg(test)]
mod tests {
    use super::{AssetSource, DesktopAssets, Engine, EngineMark, SearchableListItem, engine_mark};

    #[test]
    fn flat_controls_keep_button_identity_and_accessible_state() {
        use gpui_kit::{Element, Role, StatefulInteractiveElement, accesskit, component::Theme};
        let theme = Theme::default();
        for keyboard in [false, true] {
            let button = super::flat_button("sample-toggle", "Tables", keyboard, &theme)
                .aria_toggled(accesskit::Toggled::True)
                .aria_expanded(false);
            assert_eq!(Element::id(&button), Some("sample-toggle".into()));
            assert_eq!(button.a11y_role(), Some(Role::Button));
            let mut node = accesskit::Node::new(Role::Button);
            button.write_a11y_info(&mut node);
            assert_eq!(node.label(), Some("Tables"));
            assert_eq!(node.toggled(), Some(accesskit::Toggled::True));
            assert_eq!(node.is_expanded(), Some(false));
            assert!(std::mem::size_of_val(&button) < size_of::<super::Button>());
        }
    }

    #[test]
    fn toolbar_and_object_glyphs_render_from_the_desktop_bundle() {
        use super::{Action, IconName, action_icon, object_icon};
        use gpui_kit::{DevicePixels, SvgRenderer, SvgSize, size};
        use std::sync::Arc;

        let renderer = SvgRenderer::new(Arc::new(DesktopAssets));
        let dimensions = size(DevicePixels(24), DevicePixels(24));
        let commands = [
            IconName::ArrowDown,
            IconName::CircleArrowDown,
            IconName::FileCode,
            IconName::Layers,
            IconName::Folder,
            IconName::FileText,
            IconName::ArrowRight,
            IconName::ArrowUp,
            IconName::ArrowUpFromLine,
            IconName::ChartLine,
            IconName::ClipboardCopy,
            IconName::ListFilter,
            IconName::Minus,
            IconName::PaintBucket,
            IconName::RefreshCw,
            IconName::ScanEye,
            IconName::Table2,
            IconName::TableProperties,
            IconName::X,
            IconName::Funnel,
            IconName::Plus,
            IconName::Check,
            IconName::ChevronDown,
            IconName::ChevronLeft,
            IconName::ChevronRight,
            IconName::ChevronUp,
            IconName::ClipboardPaste,
            IconName::Clock,
            IconName::Columns2,
            IconName::Ellipsis,
            IconName::Eye,
            IconName::Pin,
            IconName::Rows2,
            IconName::Terminal,
            IconName::Wrench,
            IconName::Undo2,
            IconName::Redo2,
            IconName::Crosshair,
            IconName::ListEnd,
            IconName::Printer,
            IconName::PanelRight,
            IconName::TextWrap,
            IconName::Square,
            IconName::Save,
            IconName::FileDown,
            IconName::Copy,
            IconName::ArrowLeftRight,
            IconName::ArrowUpDown,
            IconName::Settings,
            IconName::Sparkles,
            IconName::BookOpen,
            IconName::ArrowLeft,
            IconName::Maximize,
            IconName::Minimize,
            IconName::Paperclip,
            IconName::Slash,
            IconName::Keyboard,
            IconName::Cable,
            IconName::Search,
            IconName::Close,
            IconName::FolderOpen,
            IconName::Monitor,
            IconName::Sun,
            IconName::Moon,
            IconName::RotateCw,
            IconName::PanelBottom,
            IconName::PanelLeft,
            IconName::Grip,
            IconName::LocateFixed,
        ];
        let actions = [
            Action::Namespace,
            Action::Create,
            Action::AddField,
            Action::Add,
            Action::Edit(0),
            Action::Delete(0),
            Action::ReviewRows,
            Action::Drop,
            Action::Relationships,
            Action::Convert,
            Action::Seed,
        ];
        for icon in commands
            .into_iter()
            .chain(actions.into_iter().map(action_icon))
            .chain(Engine::ALL.into_iter().map(object_icon))
        {
            let bytes = DesktopAssets
                .load(&icon.path())
                .unwrap_or_else(|error| panic!("Could not load {icon:?}: {error}"))
                .unwrap_or_else(|| panic!("Missing toolbar icon {icon:?}"));
            let glyph = renderer.parse_svg(&bytes).unwrap();
            let rendered = renderer
                .render_parsed(&glyph, SvgSize::ExactSize(dimensions))
                .unwrap();
            let (pixels, _) = rendered.as_bytes(0).unwrap().as_chunks::<4>();
            assert!(
                pixels.iter().any(|pixel| pixel[3] > 0),
                "Blank toolbar icon {icon:?}"
            );
        }
    }

    #[test]
    fn query_toolbar_artwork_has_an_outlined_run_and_solid_stop() {
        use super::{QUERY_RUN_ICON, QUERY_STOP_ICON};
        use gpui_kit::{DevicePixels, SvgRenderer, SvgSize, size};
        use std::sync::Arc;

        let renderer = SvgRenderer::new(Arc::new(DesktopAssets));
        for scale in [1_usize, 2] {
            let width = 20 * scale;
            let dimension = DevicePixels(width as i32);
            let render = |path| {
                let bytes = DesktopAssets.load(path).unwrap().unwrap();
                let parsed = renderer.parse_svg(bytes.as_ref()).unwrap();
                renderer
                    .render_parsed(&parsed, SvgSize::ExactSize(size(dimension, dimension)))
                    .unwrap()
            };
            let alpha = |bytes: &[u8], x, y| {
                let pixel = (y * scale * width + x * scale) * 4;
                bytes[pixel + 3]
            };
            for path in [super::ASK_ICON, super::AUTO_ICON] {
                let image = render(path);
                assert!(
                    image
                        .as_bytes(0)
                        .unwrap()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .filter(|px| px[3] > 64)
                        .count()
                        > 30 * scale
                );
            }
            let run = render(QUERY_RUN_ICON);
            let run = run.as_bytes(0).unwrap();
            assert_eq!(alpha(run, 0, 0), 0);
            let outline = alpha(run, 5, 10);
            let fill = alpha(run, 8, 10);
            assert!(outline > 150, "outline alpha at {scale}× was {outline}");
            assert!(
                (20..60).contains(&fill),
                "fill alpha at {scale}× was {fill}"
            );
            let stop = render(QUERY_STOP_ICON);
            let stop = stop.as_bytes(0).unwrap();
            assert_eq!(alpha(stop, 0, 0), 0);
            assert_eq!(alpha(stop, 10, 10), 255);
        }
    }

    #[test]
    fn engine_choices_have_distinct_embedded_icons_and_text_names() {
        let logos = DesktopAssets.list("database-logos/").unwrap();
        assert_eq!(logos.len(), 5);
        for dark in [false, true] {
            let mut paths = std::collections::HashSet::new();
            for engine in Engine::ALL {
                let path = match engine_mark(engine, dark) {
                    EngineMark::Artwork(path) => path.into(),
                    EngineMark::Glyph(icon, _) => icon.path(),
                };
                assert!(paths.insert(path.clone()));
                assert!(DesktopAssets.load(&path).unwrap().is_some());
                assert_eq!(engine.title().as_ref(), engine.name());
            }
        }
    }

    #[test]
    fn explorer_roles_load_distinct_svg_artwork_from_the_desktop_bundle() {
        use super::ExplorerIcon;
        use gpui_kit::{DevicePixels, SvgRenderer, SvgSize, size};
        use std::sync::Arc;

        let mut paths = DesktopAssets.list("explorer/").unwrap();
        paths.extend(DesktopAssets.list("grid/").unwrap());
        let renderer = SvgRenderer::new(Arc::new(DesktopAssets));
        let display_size = f32::from(ExplorerIcon::SIZE) as i32;
        assert_eq!(
            paths.len(),
            ExplorerIcon::assets().count() + super::grid::ART.len()
        );
        for (path, _) in ExplorerIcon::assets().chain(super::grid::ART.iter().copied()) {
            assert_eq!(
                paths.iter().filter(|asset| asset.as_ref() == path).count(),
                1
            );
            let bytes = DesktopAssets.load(path).unwrap().unwrap();
            let svg = std::str::from_utf8(bytes.as_ref()).unwrap();
            assert!(svg.starts_with("<svg") && svg.contains("viewBox=\"0 0 16 16\""));
            let parsed = renderer.parse_svg(bytes.as_ref()).unwrap();
            for scale in [1, 2] {
                let minimum_coverage = if scale == 1 { 204 } else { 216 };
                let dimension = DevicePixels(display_size * scale);
                let size = size(dimension, dimension);
                let image = renderer
                    .render_parsed(&parsed, SvgSize::ExactSize(size))
                    .unwrap();
                assert_eq!(image.size(0), size, "{path}");
                let (pixels, _) = image.as_bytes(0).unwrap().as_chunks::<4>();
                assert_eq!(pixels[0][3], 0, "{path} should have a transparent corner");
                assert!(
                    pixels.iter().any(|pixel| pixel[3] >= minimum_coverage),
                    "{path} has no well-covered detail at {dimension:?}"
                );
            }
        }
    }
}
