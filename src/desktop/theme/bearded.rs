use super::presets::Palette;
use super::{Appearance, HighlightTheme};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, OnceLock};

pub(super) struct BundledTheme {
    pub(super) id: u64,
    pub(super) label: String,
    pub(super) light: bool,
    pub(super) palette: Palette,
    pub(super) highlight: OnceLock<Arc<HighlightTheme>>,
}

#[derive(Deserialize)]
struct Catalog {
    themes: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    label: String,
    file: String,
    #[serde(rename = "uiTheme")]
    ui_theme: String,
    #[serde(flatten)]
    theme: ThemeFile,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Scopes {
    List(Vec<String>),
    Text(String),
}

impl Scopes {
    fn contains(&self, scope: &str) -> bool {
        match self {
            Self::List(items) => items.iter().any(|item| item == scope),
            Self::Text(text) => text.split(',').any(|item| item.trim() == scope),
        }
    }
}

#[derive(Deserialize)]
struct Rule {
    scope: Option<Scopes>,
    settings: RuleStyle,
}

#[derive(Deserialize)]
struct RuleStyle {
    foreground: Option<String>,
}

#[derive(Deserialize)]
struct ThemeFile {
    colors: HashMap<String, String>,
    #[serde(rename = "tokenColors")]
    tokens: Vec<Rule>,
}

const CATALOG: &str = "themes/bearded/catalog.json";

static THEMES: LazyLock<Vec<BundledTheme>> = LazyLock::new(|| {
    let packaged = std::env::current_exe()
        .ok()
        .and_then(|executable| runtime_catalog(&executable))
        .and_then(|catalog| load(&catalog));
    #[cfg(debug_assertions)]
    let packaged = packaged.or_else(|| {
        load(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("assets")
                .join(CATALOG),
        )
    });
    packaged.unwrap_or_default()
});

fn runtime_catalog(executable: &Path) -> Option<PathBuf> {
    let directory = executable.parent()?;
    let assets = if cfg!(target_os = "macos") && directory.ends_with("Contents/MacOS") {
        directory.parent()?.join("Resources")
    } else if cfg!(target_os = "linux") && directory.ends_with("bin") {
        directory.parent()?.join("share/datastudio")
    } else {
        directory.to_path_buf()
    };
    Some(assets.join(CATALOG))
}

pub(super) fn choices() -> impl Iterator<Item = Appearance> {
    THEMES.iter().map(|entry| Appearance::Bearded(entry.id))
}

pub(super) fn get(id: u64) -> Option<&'static BundledTheme> {
    THEMES.iter().find(|entry| entry.id == id)
}

fn bounded_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    const LIMIT: u64 = 512 * 1024;
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= LIMIT).then_some(())?;
    serde_json::from_slice(&bytes).ok()
}

fn stable_id(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    })
}

fn load(path: &Path) -> Option<Vec<BundledTheme>> {
    let catalog: Catalog = bounded_json(path)?;
    let mut themes = Vec::<BundledTheme>::new();
    for entry in catalog.themes.into_iter().take(256) {
        let id = stable_id(&entry.file);
        if entry.label.is_empty()
            || entry.label.len() > 100
            || themes.iter().any(|theme| theme.id == id)
        {
            continue;
        }
        let file = entry.theme;
        let Some(background) = file
            .colors
            .get("editor.background")
            .and_then(|value| hex(value, 0))
        else {
            continue;
        };
        // Older Bearded releases declare some light high-contrast themes as hc-black.
        let background_color: gpui_kit::Hsla = gpui_kit::rgb(background).into();
        let light =
            matches!(entry.ui_theme.as_str(), "vs" | "hc-light") || background_color.l >= 0.65;
        let palette = file.palette(background, light);
        themes.push(BundledTheme {
            id,
            label: entry.label,
            light,
            palette,
            highlight: OnceLock::new(),
        });
    }
    (!themes.is_empty()).then_some(themes)
}

fn hex(text: &str, background: u32) -> Option<u32> {
    let digits = text.strip_prefix('#')?;
    let value = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some(value),
        8 => {
            let opacity = value & 255;
            let color = value >> 8;
            let mut opaque = 0;
            for bits in [16, 8, 0] {
                let channel = ((color >> bits & 255) * opacity
                    + (background >> bits & 255) * (255 - opacity)
                    + 127)
                    / 255;
                opaque |= channel << bits;
            }
            Some(opaque)
        }
        _ => None,
    }
}

impl ThemeFile {
    fn palette(&self, background: u32, light: bool) -> Palette {
        let color = |key: &str, fallback| {
            self.colors
                .get(key)
                .and_then(|value| hex(value, background))
                .unwrap_or(fallback)
        };
        let ink = if light { 0x24262c } else { 0xf0f2f6 };
        let surface = if light { 0xe5e8ee } else { 0x303847 };
        let foreground = color("editor.foreground", ink);
        let accent = color(
            "textLink.foreground",
            if light { 0x2457a7 } else { 0x87adff },
        );
        let token = |scopes: &[&str], fallback| {
            scopes
                .iter()
                .find_map(|scope| {
                    self.tokens.iter().rev().find_map(|rule| {
                        rule.scope
                            .as_ref()
                            .filter(|scopes| scopes.contains(scope))?;
                        hex(rule.settings.foreground.as_deref()?, background)
                    })
                })
                .unwrap_or(fallback)
        };
        Palette {
            background,
            sidebar: color("sideBar.background", background),
            chrome: color("titleBar.activeBackground", background),
            raised: color("editorWidget.background", surface),
            foreground,
            muted: color("descriptionForeground", foreground),
            border: color("panel.border", surface),
            accent,
            line: color("editor.lineHighlightBackground", surface),
            selection: color("editor.selectionBackground", surface),
            syntax: [
                token(&["keyword.control", "keyword", "storage.type"], accent),
                token(&["entity.name.function", "support.function"], accent),
                token(
                    &["string", "string.quoted.single"],
                    if light { 0x28632a } else { 0x9bdc91 },
                ),
                token(
                    &["constant.numeric", "constant.language"],
                    if light { 0x983b24 } else { 0xffb479 },
                ),
                token(
                    &["comment", "comment.line"],
                    color("descriptionForeground", foreground),
                ),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CATALOG, hex, load, stable_id};
    use std::path::Path;

    #[test]
    fn translucent_colors_resolve_against_the_editor() {
        assert_eq!(hex("#ffffff80", 0), Some(0x808080));
        assert_eq!(hex("#aabbcc00", 0x123456), Some(0x123456));
        assert_eq!(hex("#abcdef", 0), Some(0xabcdef));
        assert_eq!(hex("#bogus", 0), None);
    }

    #[test]
    fn bundled_catalog_loads_all_variants_with_the_existing_theme_ids() {
        let catalog = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join(CATALOG);
        let themes = load(&catalog).unwrap();
        assert_eq!(themes.len(), 64);
        assert!(themes.iter().any(|theme| {
            theme.id == stable_id("bearded-theme-arc-blueberry.json")
                && theme.label == "Bearded Theme Arc Blueberry"
                && !theme.light
        }));
        assert!(themes.iter().any(|theme| {
            theme.id == stable_id("bearded-theme-solarized-light.json") && theme.light
        }));
        assert!(themes.iter().any(|theme| theme.label.contains("OLED")));
    }
}
