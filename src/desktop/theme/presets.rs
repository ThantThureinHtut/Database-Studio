use super::{Appearance, EditorColors};
use gpui_kit::component::{ThemeColor, ThemeMode};
use gpui_kit::{Hsla, rgb};

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) background: u32,
    pub(super) sidebar: u32,
    pub(super) chrome: u32,
    pub(super) raised: u32,
    pub(super) border: u32,
    pub(super) foreground: u32,
    pub(super) muted: u32,
    pub(super) accent: u32,
    pub(super) line: u32,
    pub(super) selection: u32,
    // Keyword, function, string, number, comment.
    pub(super) syntax: [u32; 5],
}

fn dark(background: u32, chrome: u32, accent: u32) -> Palette {
    Palette {
        background,
        sidebar: background,
        chrome,
        raised: chrome,
        border: 0x51545b,
        foreground: 0xe0e2e7,
        muted: 0xa6abb5,
        accent,
        line: chrome,
        selection: 0x30496d,
        syntax: [0xf2aa87, 0x87c1ff, 0x99cd87, 0x60ccd6, 0xa0a7b3],
    }
}
fn light(background: u32, chrome: u32, accent: u32) -> Palette {
    Palette {
        background,
        sidebar: background,
        chrome,
        raised: chrome,
        border: 0xc5c9d0,
        foreground: 0x242832,
        muted: 0x565c65,
        accent,
        line: 0xe7ecf4,
        selection: 0xc6dcff,
        syntax: [0x7735a1, 0x1857aa, 0x246629, 0x005c69, 0x555e6c],
    }
}

// Color sources and MIT notices ship in assets/themes/NOTICE.txt.
pub(super) fn palette(appearance: Appearance) -> Option<Palette> {
    Some(match appearance {
        Appearance::IslandsLight => light(0xf7f8fa, 0xe9ecf0, 0x2456ba),
        Appearance::IslandsDarcula => dark(0x252629, 0x313236, 0x83b4ff),
        Appearance::HighContrast => Palette {
            border: 0xfafafa,
            foreground: 0xffffff,
            muted: 0xdcdcdc,
            selection: 0x004b87,
            ..dark(0x000000, 0x101010, 0xffdd50)
        },
        Appearance::ClassicDark => dark(0x1e1f22, 0x2b2d30, 0x79abff),
        Appearance::LightHeader => light(0xffffff, 0xffffff, 0x2356b9),
        Appearance::Darcula => dark(0x2b2b2b, 0x383a3d, 0x88b8ff),
        Appearance::Fjord => dark(0x202837, 0x2a3646, 0x98daf1),
        Appearance::Plum => dark(0x231d31, 0x30253e, 0xe4a7ff),
        Appearance::Abyss => dark(0x0a2130, 0x123141, 0x3ee1d2),
        Appearance::Paper => light(0xfffaef, 0xf4ebd8, 0x88420b),
        Appearance::Mint => light(0xf3fbf8, 0xe0f0eb, 0x006356),
        Appearance::Amber => Palette {
            foreground: 0xffe8b7,
            syntax: [0xffbc55, 0xffda8d, 0xffebac, 0xf5b275, 0xbeac92],
            ..dark(0x211a14, 0x302720, 0xffbc55)
        },
        Appearance::Imported(c) => {
            let bg = c.background & 0xffffff;
            let mut base = if c.light {
                light(bg, 0xe9ecf0, 0x2456ba)
            } else {
                dark(bg, 0x282a31, 0x8ab4ff)
            };
            let readable = |ink: u32, back: u32| {
                let a = Hsla::from(rgb(ink));
                a == super::readable_ink(a, rgb(back).into())
            };
            let fg = c.foreground & 0xffffff;
            if [
                bg,
                base.selection,
                base.chrome,
                base.raised,
                super::selection_rgb(!c.light),
            ]
            .into_iter()
            .all(|b| readable(fg, b))
            {
                base.foreground = fg;
            }
            let accent = c.accent & 0xffffff;
            if readable(accent, bg) && (!c.light || readable(accent, 0xffffff)) {
                base.accent = accent;
            }
            base
        }
        Appearance::TokyoNight => Palette {
            background: 0x1a1b26,
            sidebar: 0x16161e,
            chrome: 0x14141d,
            raised: 0x24283b,
            border: 0x3b4261,
            foreground: 0xc0caf5,
            muted: 0x9aa5ce,
            accent: 0x7aa2f7,
            line: 0x1e202e,
            selection: 0x34416a,
            syntax: [0xbb9af7, 0x7aa2f7, 0x9ece6a, 0xff9e64, 0x8792b8],
        },
        Appearance::OneDarkPro => Palette {
            background: 0x282c34,
            sidebar: 0x21252b,
            chrome: 0x21252b,
            raised: 0x303640,
            border: 0x454c5a,
            foreground: 0xabb2bf,
            muted: 0x9ba4b5,
            accent: 0x61afef,
            line: 0x2c313a,
            selection: 0x364357,
            syntax: [0xc678dd, 0x61afef, 0x98c379, 0xd19a66, 0x929cad],
        },
        Appearance::Dracula => Palette {
            background: 0x282a36,
            sidebar: 0x21222c,
            chrome: 0x191a21,
            raised: 0x343746,
            border: 0x494d67,
            foreground: 0xf8f8f2,
            muted: 0xa8add2,
            accent: 0xbd93f9,
            line: 0x303342,
            selection: 0x44475a,
            syntax: [0xff79c6, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xa0abd7],
        },
        Appearance::CatppuccinMocha => Palette {
            background: 0x1e1e2e,
            sidebar: 0x181825,
            chrome: 0x11111b,
            raised: 0x313244,
            border: 0x45475a,
            foreground: 0xcdd6f4,
            muted: 0xa6adc8,
            accent: 0xcba6f7,
            line: 0x27273b,
            selection: 0x3b3854,
            syntax: [0xcba6f7, 0x89b4fa, 0xa6e3a1, 0xfab387, 0x9399b2],
        },
        Appearance::CatppuccinLatte => Palette {
            background: 0xeff1f5,
            sidebar: 0xe6e9ef,
            chrome: 0xdce0e8,
            raised: 0xf5f6fa,
            border: 0xbcc0cc,
            foreground: 0x3b4058,
            muted: 0x5c5f77,
            accent: 0x7017c7,
            line: 0xe4e6ef,
            selection: 0xd9c9f1,
            syntax: [0x7017c7, 0x194fbb, 0x386320, 0x9b4512, 0x5c5f77],
        },
        Appearance::Bearded(id) => return super::bearded::get(id).map(|theme| theme.palette),
        _ => return None,
    })
}

impl Palette {
    pub(super) fn editor_colors(&self) -> EditorColors {
        let ink = |hex| rgb(hex).into();
        EditorColors {
            background: ink(self.background),
            foreground: ink(self.foreground),
            caret: ink(self.foreground),
            active_line: ink(self.line),
            selection: ink(self.selection),
            line_number: ink(self.muted),
            active_line_number: ink(self.foreground),
            gutter_divider: ink(self.border),
        }
    }

    pub(super) fn apply(&self, colors: &mut ThemeColor, mode: ThemeMode) {
        let ink = |hex| -> Hsla { rgb(hex).into() };
        let background = ink(self.background);
        let foreground = ink(self.foreground);
        let sidebar = ink(self.sidebar);
        let chrome = ink(self.chrome);
        let raised = ink(self.raised);
        let border = ink(self.border);
        let muted = ink(self.muted);
        let accent = ink(self.accent);
        let selection = ink(self.selection);
        let line = ink(self.line);

        colors.background = background;
        colors.foreground = foreground;
        colors.sidebar = sidebar;
        colors.sidebar_foreground = foreground;
        colors.sidebar_border = border;
        colors.sidebar_accent = selection;
        colors.sidebar_accent_foreground = foreground;
        colors.border = border;
        colors.input = muted;
        colors.muted = raised;
        colors.muted_foreground = muted;
        colors.accent = selection;
        colors.accent_foreground = foreground;
        colors.primary = accent;
        colors.primary_foreground = if mode.is_dark() {
            background
        } else {
            ink(0xffffff)
        };
        colors.button_primary = accent;
        colors.button_primary_foreground = colors.primary_foreground;
        colors.button_primary_hover = accent.blend(foreground.alpha(0.07));
        colors.button_primary_active = accent.blend(background.alpha(0.12));
        colors.button = raised;
        colors.button_foreground = foreground;
        colors.button_hover = raised.blend(accent.alpha(0.13));
        colors.button_active = selection;
        colors.secondary = raised;
        colors.secondary_foreground = foreground;
        colors.secondary_hover = colors.button_hover;
        colors.secondary_active = selection;
        colors.popover = raised;
        colors.popover_foreground = foreground;
        colors.title_bar = chrome;
        colors.title_bar_border = border;
        colors.tab_bar = sidebar;
        colors.tab = sidebar;
        colors.tab_foreground = muted;
        colors.tab_active = selection;
        colors.tab_active_foreground = foreground;
        // Preserve the shared blue input and grid selection from apply_palette.
        colors.caret = foreground;
        colors.list = background;
        colors.list_active = selection;
        colors.list_hover = colors.button_hover;
        colors.table = background;
        colors.table_head = raised;
        colors.table_head_foreground = foreground;
        colors.table_row_border = border;
        colors.table_hover = colors.button_hover;
        colors.table_even = line;
        colors.ring = accent;
        colors.scrollbar_thumb = muted.opacity(0.65);
        colors.scrollbar_thumb_hover = muted;
        colors.link = accent;
        colors.link_hover = accent;
        colors.link_active = accent;
    }
}
