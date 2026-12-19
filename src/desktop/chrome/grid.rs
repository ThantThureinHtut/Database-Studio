// Grid artwork is drawn on a 16 point grid. GPUI tints SVG masks, so a
// coloured badge has its own mask and shares the outline's origin.
use super::*;
use gpui_kit::component::Disableable;

// The masks have explicit ink colours, so changing the inherited foreground
// alone would leave disabled tools looking enabled.
pub(in crate::desktop) trait GridButton {
    fn unavailable(self, disabled: bool) -> Self;
    fn pressed(self, active: bool, cx: &App) -> Self;
    fn grid_tab(self, active: bool, cx: &App) -> Self;
}
impl GridButton for Button {
    fn unavailable(self, disabled: bool) -> Self {
        self.disabled(disabled).when(disabled, |x| x.opacity(0.38))
    }
    fn pressed(self, active: bool, cx: &App) -> Self {
        self.toggled(active).rounded(px(4.)).when(active, |b| {
            b.bg(if cx.theme().mode.is_dark() {
                rgb(0x393b3e).into()
            } else {
                cx.theme().accent
            })
        })
    }
    fn grid_tab(self, active: bool, cx: &App) -> Self {
        self.ghost()
            .toggled(active)
            .text_size(px(13.))
            .text_color(cx.theme().sidebar_foreground)
            .rounded(px(6.))
            .when(active, |b| {
                let dark = cx.theme().mode.is_dark();
                b.border_1()
                    .border_color(if dark {
                        rgb(0x355389).into()
                    } else {
                        cx.theme().ring
                    })
                    .bg(if dark {
                        rgb(0x25324d).into()
                    } else {
                        cx.theme().accent
                    })
            })
    }
}

macro_rules! drawings {
    ($($name:ident => $body:literal),+ $(,)?) => {
        #[derive(Clone,Copy)]
        pub(in crate::desktop) enum Glyph { $($name),+ }
        impl Glyph {
            pub(in crate::desktop) fn path(self) -> &'static str {
                match self { $(Self::$name => concat!("grid/",stringify!($name),".svg")),+ }
            }
        }
        pub(super) const ART: &[(&str,&[u8])] = &[$((
            concat!("grid/",stringify!($name),".svg"),
            concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1">"#,$body,"</svg>").as_bytes()
        )),+];
    }
}

drawings! {
 RefreshCw => r#"<path d="M2.5 9A5.6 5.6 0 0 1 11.8 4M.5 6.5 2.5 9l2.7-2.5M13.5 7A5.6 5.6 0 0 1 4 12m6.8-2.5L13.5 7 16 9.5"/>"#,
 Plus=> r#"<path d="M1.5 8.5h13M8.5 1.5v13"/>"#,
 Minus=> r#"<path d="M1.5 8.5h13"/>"#,
 Undo2=>r#"<path d="M5 2 1.5 5.5 5 9M2 5.5h8a4 4 0 0 1 0 8H6"/>"#,
 Redo2=>r#"<path d="M11 2 14.5 5.5 11 9M14 5.5H6a4 4 0 0 0 0 8h4"/>"#,
 ScanEye=>r#"<path d="M7 12.5C4 12 2 10 1 8 4 1 12 1 15 8l-1 1M9 10a2.6 2.6 0 1 1 1.5-2M9 13l3-3 3 3m-3-3v5"/>"#,
 ArrowUpFromLine=>r#"<path d="M8 1.5 2 7.5h4v6h4v-6h4Z"/>"#,
 Search=>r#"<circle cx="6.5" cy="6.5" r="4.5"/><path d="m10 10 4 4"/>"#,
 SearchHistory=>r#"<circle cx="5.5" cy="7" r="4.5"/><path d="m9 10.5 3.5 3.5"/><path stroke="none" fill="currentColor" d="M11 7.5h5l-2.5 2.5Z"/>"#,
 NewLine=>r#"<path d="M2 2.5h12M2 5.5h9a3 3 0 0 1 0 6H3m3-3-3 3 3 3"/>"#,
 MatchCase=>r#"<path d="M8.2 5.8a4.25 4.25 0 1 0 0 4.5M15.4 8.3a2.85 2.85 0 1 0 0 3"/>"#,
 Regex=>r#"<path d="M11 2v7m-3.4-4.6L14.4 7m0-2.6L7.6 7"/><path stroke="none" fill="currentColor" d="M2 12h2v2H2z"/>"#,
 Words=>r#"<path stroke-width="1.3" d="m2 3.5 3 9h.5L8 4h.3l2.6 8.5h.4l3-9"/>"#,
 Previous=>r#"<path d="M8.5 14V2.5M4 7 8.5 2.5 13 7"/>"#,
 Next=>r#"<path d="M8.5 2v11.5M4 9 8.5 13.5 13 9"/>"#,
 Copy=>r#"<rect x="2.5" y="4.5" width="9" height="10" rx="1.5"/><path d="M5 2.5h7.5q2 0 2 2V11M5 7.5h4m-4 2h4m-4 2h4"/>"#,
 ClipboardCopy=>r#"<rect x="2.5" y="3.5" width="11" height="11" rx="1.5"/><path d="M5 6.5h6m-6 3h6m-6 2h4M5 1.5h6"/>"#,
 Funnel=>r#"<path stroke-linejoin="round" d="M2.5 2.5h11l-4.2 5v5L6.5 14V7.5Z"/>"#,
 Where=>r#"<path d="M1 2.5h10L7 7.5v5l-2.5 1.4V7.5Z"/><path stroke="none" fill="currentColor" d="M11 7h5l-2.5 2.5Z"/>"#,
 Order=>r#"<path d="M1 3.5h10M1 8h8M1 12.5h6"/><path stroke="none" fill="currentColor" d="M11 7h5l-2.5 2.5Z"/>"#,
 Table2=>r#"<path d="M8 13.5H3a1.5 1.5 0 0 1-1.5-1.5V4A1.5 1.5 0 0 1 3 2.5h10A1.5 1.5 0 0 1 14.5 4v3M5.5 3v10"/>"#,
 FilterBadge=>r#"<path d="M7.5 8.5H15l-3 3V15h-2v-3.5Z"/>"#,
 PanelRight=>r#"<path d="M7 13.5H3A1.5 1.5 0 0 1 1.5 12V4A1.5 1.5 0 0 1 3 2.5h10A1.5 1.5 0 0 1 14.5 4v5M8 13q3.5-5.5 7 0-3.5 5-7 0Z"/><circle cx="11.5" cy="13" r=".6"/>"#,
 RecordBadge=>r#"<path d="M2 5.5h12M2 9.5h8"/><path stroke="none" fill="currentColor" opacity=".24" d="M2 6h12v3H2z"/>"#,
 PaintBucket=>r#"<path d="M1.5 8.5 10 0M8.5 2 15 8.5l-5 5q-1 1-2 0L2.5 8"/>"#,
 PaintBadge=>r#"<path d="M2.5 10Q0 13 1.8 14.3q1 .7 2-.4Q4.6 13 2.5 10ZM4 8.5h10"/><path fill="currentColor" stroke="none" opacity=".25" d="M4 9h10l-5 5z"/>"#,
 ChartLine=>r#"<path d="M1.5 1v12.5H15M2 9l3-3m1-.5 3 3m2 0 2-3"/><circle cx="5" cy="5" r="1"/><circle cx="10" cy="9" r="1"/><circle cx="14" cy="4" r="1"/>"#,
 ArrowLeftRight=>r#"<path d="M15 4.5H6M9 1 5.5 4.5 9 8M1 11.5h9M7 8l3.5 3.5L7 15"/>"#,
 FileDown=>r#"<path d="M8 2v8m-3-3 3 3 3-3M2.5 10v3.5h11V10"/>"#,
 Eye=>r#"<path d="M.5 8C4 1.5 12 1.5 15.5 8 12 14.5 4 14.5 .5 8Z"/><circle cx="8" cy="8" r="2.5"/>"#,
 Settings=>r#"<circle cx="8" cy="8" r="2.4"/><path stroke-linejoin="round" d="M6.5 1.5h3l.7 1.9 1.2.7 2-.2 1.4 2.5-1.3 1.5v1l1.1 1.6-1.5 2.3-1.9-.4-1 .5-.8 1.8H6.6L5.8 13l-1-.6-2 .3-1.4-2.4 1.2-1.5V7.3L1.3 5.9l1.5-2.4 2 .4L6 3.3Z"/>"#,
 X=>r#"<path d="m3 3 10 10M3 13 13 3"/>"#,
 More=>r#"<path stroke-width="2" stroke-linecap="round" d="M8 3v.1M8 8v.1M8 13v.1"/>"#,
}

impl Glyph {
    pub(in crate::desktop) fn button(
        self,
        id: &'static str,
        label: &'static str,
        cx: &App,
    ) -> Button {
        let badge = match self {
            Self::Table2 => Some(Self::FilterBadge),
            Self::PanelRight => Some(Self::RecordBadge),
            Self::PaintBucket => Some(Self::PaintBadge),
            _ => None,
        };
        let dark = cx.theme().mode.is_dark();
        let ink = if dark {
            rgb(0xc3c5cb).into()
        } else {
            cx.theme().foreground
        };
        let blue = if dark {
            rgb(0x538af6).into()
        } else {
            cx.theme().info
        };
        let art = div()
            .relative()
            .size(px(16.))
            .flex_shrink_0()
            .child(svg().path(self.path()).size_full().text_color(ink))
            .children(badge.map(|b| {
                svg()
                    .path(b.path())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .text_color(blue)
            }));
        hover_hint(
            Button::new(id)
                .ghost()
                .accessibility_label(label)
                .size(px(22.))
                .p_0()
                .child(art),
            label,
            None,
        )
    }
}
