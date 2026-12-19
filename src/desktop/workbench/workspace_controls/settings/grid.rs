use super::*;
use results::{Dock, GridDefaults};
const FIELDS: [(&str, u16, u16); 4] = [
    ("Page size", 1, 1000),
    ("Find history size", 0, 50),
    ("Size", 10, 22),
    ("Line height", 12, 36),
];
fn number(i: usize, text: &str) -> Option<u16> {
    let (_, lo, hi) = FIELDS[i];
    text.trim()
        .parse::<u16>()
        .ok()
        .filter(|v| (lo..=hi).contains(v))
}
fn values(d: GridDefaults) -> [u16; 4] {
    [d.page_size, d.history, d.font_size, d.line_height]
}
fn enabled(i: usize, d: GridDefaults) -> bool {
    match i {
        0 => d.limit,
        1 => true,
        _ => d.custom_font,
    }
}
pub(super) struct Fields([(Entity<InputState>, Subscription); 4]);
impl Fields {
    pub(super) fn new(
        draft: &Entity<Preferences>,
        w: &mut Window,
        cx: &mut Context<Settings>,
    ) -> Self {
        let initial = values(draft.read(cx).grid);
        Self(std::array::from_fn(|i| {
            let field = cx.new(|cx| {
                InputState::new(w, cx)
                    .default_value(initial[i].to_string())
                    .validate(|s, _| s.len() <= 6)
            });
            let draft = draft.clone();
            let sub = cx.subscribe(&field, move |_, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(n) = number(i, &input.read(cx).value()) {
                        draft.update(cx, |p, cx| {
                            let g = &mut p.grid;
                            match i {
                                0 => g.page_size = n,
                                1 => g.history = n,
                                2 => g.font_size = n,
                                _ => g.line_height = n,
                            }
                            cx.notify();
                        });
                    }
                    cx.notify();
                }
            });
            (field, sub)
        }))
    }
    pub(super) fn reset(&self, g: GridDefaults, w: &mut Window, cx: &mut App) {
        for ((input, _), n) in self.0.iter().zip(values(g)) {
            input.update(cx, |it, cx| it.set_value(n.to_string(), w, cx));
        }
    }
    pub(super) fn valid(&self, g: GridDefaults, cx: &App) -> bool {
        self.0
            .iter()
            .enumerate()
            .all(|(i, (input, _))| !enabled(i, g) || number(i, &input.read(cx).value()).is_some())
            && (!g.custom_font || g.line_height >= g.font_size.saturating_add(2))
    }
}
fn heading(name: &'static str, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(7.))
        .h(px(22.))
        .child(name)
        .child(div().flex_1().h(px(1.)).bg(cx.theme().border))
}
fn position(d: Dock) -> &'static str {
    match d {
        Dock::Center => "Grid bottom (floating)",
        Dock::Left => "Grid bottom left (floating)",
        Dock::Right => "Grid bottom right (floating)",
        Dock::Toolbar => "Data editor toolbar",
    }
}
pub(super) fn page(state: &Entity<Settings>, cx: &App) -> Div {
    let s = state.read(cx);
    let draft = &s.draft;
    let g = draft.read(cx).grid;
    let input = |i: usize| {
        let field = &s.grid.0[i].0;
        let (name, lo, hi) = FIELDS[i];
        let bad = enabled(i, g) && number(i, &field.read(cx).value()).is_none();
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                Input::new(field)
                    .bg(cx.theme().background)
                    .aria_label(name)
                    .text_size(px(13.25))
                    .w(px(66.))
                    .h(px(28.))
                    .disabled(!enabled(i, g)),
            )
            .when(bad, |d| {
                d.child(
                    div()
                        .text_color(cx.theme().danger)
                        .child(format!("{lo}–{hi}")),
                )
            })
    };
    let target = draft.clone();
    let dock = Button::new("settings-dock")
        .outline()
        .h(px(28.))
        .w(px(212.))
        .dropdown_caret(true)
        .accessibility_label("Position of the grid pagination control")
        .child(div().flex_1().child(position(g.dock)))
        .dropdown_menu(move |mut menu, _, _| {
            for d in [Dock::Center, Dock::Left, Dock::Right, Dock::Toolbar] {
                let target = target.clone();
                menu = menu.item(
                    PopupMenuItem::new(position(d))
                        .checked(d == g.dock)
                        .on_click(move |_, _, cx| {
                            target.update(cx, |p, cx| {
                                p.grid.dock = d;
                                cx.notify();
                            })
                        }),
                );
            }
            menu
        });
    let row = || {
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(7.))
            .min_h(px(24.))
    };
    let block = || pane().gap(px(10.)).pl(px(24.)).flex_shrink_0();
    pane().gap(px(12.)).flex_shrink_0().pb_4()
        .child(heading("Limitations",cx))
        .child(block()
            .child(row().child(div().w(px(271.)).child(preference_checkbox("Limit page size to:",draft,|p|&mut p.grid.limit,cx))).child(input(0)))
            .child(row().child(div().w(px(271.)).child("Find history size:")).child(input(1)))
            .child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground).child("New grids show up to 1,000 loaded rows per page. Database read limits still apply.")))
        .child(div().h(px(4.)))
        .child(heading("Controls Customization",cx))
        .child(block().child(row().child("Position of the grid pagination control:").child(dock))
            .child(preference_checkbox("Show column types",draft,|p|&mut p.grid.show_types,cx))
            .child(preference_checkbox("Highlight matching values",draft,|p|&mut p.grid.color_values,cx)))
        .child(div().h(px(4.)))
        .child(heading("Data Presentation",cx))
        .child(block()
            .child(preference_checkbox("Use custom font:",draft,|p|&mut p.grid.custom_font,cx))
            .child(row().pl(px(24.)).text_color(if g.custom_font{cx.theme().foreground}else{cx.theme().muted_foreground})
                .child(div().w(px(176.)).font_family(cx.theme().mono_font_family.clone()).child("JetBrains Mono"))
                .child("Size:").child(input(2)).child("Line height:").child(input(3)))
            .when(g.custom_font&&g.line_height<g.font_size.saturating_add(2),|d|d.child(div().text_color(cx.theme().danger).child("Line height must be at least 2 points above the font size.")))
            .child(preference_checkbox("Alternate row colors",draft,|p|&mut p.grid.stripes,cx)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn grid_bounds_and_disabled_fields() {
        for (i, (_, lo, hi)) in FIELDS.into_iter().enumerate() {
            assert_eq!(number(i, &lo.to_string()), Some(lo));
            assert_eq!(number(i, &hi.to_string()), Some(hi));
            assert!(number(i, "").is_none());
            assert!(number(i, &(hi + 1).to_string()).is_none());
        }
        let mut g = GridDefaults {
            page_size: 0,
            ..Default::default()
        };
        assert_eq!(g.size(), 1);
        g.limit = false;
        assert!(!enabled(0, g));
        assert_eq!(g.size(), 1000);
        assert!(!enabled(2, g));
    }
}
