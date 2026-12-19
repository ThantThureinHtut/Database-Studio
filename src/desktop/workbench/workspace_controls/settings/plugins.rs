//! Only data packs are installed. No code, URLs or file references in a theme run.
use super::*;
use crate::desktop::theme::ImportedColors;
use serde_json::Value;
const LOCAL: [Appearance; 6] = [
    Appearance::Fjord,
    Appearance::Plum,
    Appearance::Abyss,
    Appearance::Paper,
    Appearance::Mint,
    Appearance::Amber,
];

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::desktop::workbench::workspace_controls) struct Packs {
    installed: u8,
    disabled: u8,
    imports: [Option<ImportedColors>; 2],
}
impl Packs {
    fn all(self) -> impl Iterator<Item = (usize, Appearance)> {
        LOCAL
            .into_iter()
            .map(Some)
            .chain(self.imports.map(|c| c.map(Appearance::Imported)))
            .enumerate()
            .filter_map(|(i, a)| a.map(|a| (i, a)))
    }
    fn present(self, i: usize) -> bool {
        self.installed & (1 << i) != 0
    }
    fn active(self, i: usize) -> bool {
        self.present(i) && self.disabled & (1 << i) == 0
    }
    pub(super) fn choices(self) -> impl Iterator<Item = Appearance> {
        self.all()
            .filter(move |(i, _)| self.active(*i))
            .map(|(_, a)| a)
    }
}
pub(super) fn replace(mut p: Preferences, packs: Packs) -> Preferences {
    let removed = |a: Appearance| a.optional() && !packs.choices().any(|entry| entry == a);
    if removed(p.appearance) {
        p.appearance = Appearance::default();
    }
    if p.sql_theme.is_some_and(removed) {
        p.sql_theme = None;
    }
    p.packs = packs;
    p
}
#[derive(Clone, Copy)]
enum Operation {
    Install,
    Remove,
    Disable,
    Enable,
    Use,
}
impl Operation {
    fn label(self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Remove => "Uninstall",
            Self::Disable => "Disable",
            Self::Enable => "Enable",
            Self::Use => "Use theme",
        }
    }
    fn apply(self, p: &mut Preferences, i: usize) {
        let Some((_, choice)) = p.packs.all().find(|(n, _)| *n == i) else {
            return;
        };
        let mut packs = p.packs;
        let bit = 1 << i;
        match self {
            Self::Install | Self::Enable => {
                packs.installed |= bit;
                packs.disabled &= !bit;
            }
            Self::Disable => packs.disabled |= bit,
            Self::Remove => {
                packs.installed &= !bit;
                packs.disabled &= !bit;
                if i >= LOCAL.len() {
                    packs.imports[i - LOCAL.len()] = None;
                }
            }
            Self::Use if packs.active(i) => p.appearance = choice,
            Self::Use => return,
        }
        *p = replace(*p, packs);
    }
}
fn hex(value: &str) -> Option<u32> {
    let hex = value.strip_prefix('#')?;
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}
pub(super) fn parse(bytes: &[u8]) -> Result<ImportedColors, &'static str> {
    let problem =
        "Use a VS Code color theme or JetBrains .theme.json with solid editor or panel colors.";
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| problem)?;
    let jb = doc["ui"].is_object();
    let color = |vs: &str, group: &str, key: &str| {
        let value = if jb {
            let ui = &doc["ui"];
            ui[group][key]
                .as_str()
                .or_else(|| ui[format!("{group}.{key}")].as_str())
                .or_else(|| ui["*"][key].as_str())?
        } else {
            doc["colors"][vs].as_str()?
        };
        hex(value).or_else(|| hex(doc["colors"][value].as_str()?))
    };
    let background = color("editor.background", "Panel", "background").ok_or(problem)?;
    let brightness = (((background >> 16) & 255) * 299
        + ((background >> 8) & 255) * 587
        + (background & 255) * 114)
        / 1000;
    if (73..195).contains(&brightness) {
        return Err("Choose a darker or lighter background for readable text.");
    }
    let light = brightness >= 195;
    let foreground = color("editor.foreground", "Label", "foreground").unwrap_or(if light {
        0x242832
    } else {
        0xf0f0f0
    });
    let accent = color("focusBorder", "Component", "focusColor").unwrap_or(if light {
        0x2152a5
    } else {
        0x91c4ff
    });
    Ok(ImportedColors {
        background,
        foreground,
        accent,
        light,
        jetbrains: jb,
    })
}
#[derive(Default)]
pub(super) struct Browser {
    selected: usize,
    installed_only: bool,
    scroll: ScrollHandle,
}
impl Browser {
    fn matches(&self, search: &str, packs: Packs) -> Vec<(usize, Appearance)> {
        packs
            .all()
            .filter(|(i, a)| {
                (!self.installed_only || packs.present(*i))
                    && format!("{} theme {}", a.label(), source(*a))
                        .to_lowercase()
                        .contains(search.trim())
            })
            .collect()
    }
    pub(super) fn select_match(&mut self, q: &str, packs: Packs) {
        let list = self.matches(q, packs);
        let index = list
            .iter()
            .position(|(i, _)| *i == self.selected)
            .unwrap_or(0);
        self.select(&list, index);
    }
    fn select(&mut self, list: &[(usize, Appearance)], index: usize) {
        if let Some((id, _)) = list.get(index) {
            self.selected = *id;
            self.scroll.scroll_to_item(index);
        }
    }
    fn step(&mut self, q: &str, packs: Packs, up: bool) {
        let list = self.matches(q, packs);
        let current = list.iter().position(|(i, _)| *i == self.selected);
        if let Some(index) = adjacent(current, list.len(), up) {
            self.select(&list, index);
        }
    }
    pub(super) fn import(
        &mut self,
        style: ImportedColors,
        draft: &Entity<Preferences>,
        cx: &mut App,
    ) {
        let slot = usize::from(style.jetbrains);
        self.selected = LOCAL.len() + slot;
        draft.update(cx, |p, cx| {
            p.packs.imports[slot] = Some(style);
            Operation::Install.apply(p, self.selected);
            Operation::Use.apply(p, self.selected);
            cx.notify();
        });
    }
}
pub(super) fn search_box(state: &Entity<Settings>, cx: &App) -> impl IntoElement {
    use gpui_kit::component::input::{MoveDown, MoveUp};
    let input = navigation::search(&state.read(cx).fields[1], "Search all plugins", cx);
    let state = state.clone();
    let step = move |up, cx: &mut App| {
        state.update(cx, |s, cx| {
            let q = s.fields[1].read(cx).value().to_lowercase();
            s.plugins.step(&q, s.draft.read(cx).packs, up);
            cx.notify();
        });
        cx.stop_propagation();
    };
    let previous = step.clone();
    div()
        .id("plugin-search")
        .flex_1()
        .min_w_0()
        .ml_2()
        .capture_action(move |_: &MoveUp, _, cx| previous(true, cx))
        .capture_action(move |_: &MoveDown, _, cx| step(false, cx))
        .child(input)
}

fn source(a: Appearance) -> &'static str {
    match a {
        Appearance::Imported(c) if c.jetbrains => "JetBrains JSON",
        Appearance::Imported(_) => "VS Code JSON",
        _ => "DataStudio",
    }
}
fn store_url(jb: bool, q: &str) -> String {
    let mut url = reqwest::Url::parse(if jb {
        "https://plugins.jetbrains.com/search"
    } else {
        "https://marketplace.visualstudio.com/search"
    })
    .unwrap();
    if jb {
        url.query_pairs_mut().append_pair("search", q);
    } else {
        url.query_pairs_mut()
            .append_pair("term", q)
            .append_pair("target", "VSCode");
    }
    url.into()
}
fn action(state: &Entity<Settings>, i: usize, op: Operation, detail: bool) -> Button {
    let state = state.clone();
    Button::new(("pack-action", i * 16 + op as usize * 2 + detail as usize))
        .outline()
        .h(px(28.))
        .px_2()
        .min_w(px(72.))
        .label(op.label())
        .on_click(move |_, _, cx| {
            state.update(cx, |s, cx| {
                s.plugins.selected = i;
                s.draft.update(cx, |d, cx| {
                    op.apply(d, i);
                    cx.notify();
                });
                cx.notify();
            })
        })
}
pub(super) fn page(state: &Entity<Settings>, frame: Size<Pixels>, cx: &App) -> Div {
    let settings = state.read(cx);
    let browser = &settings.plugins;
    let prefs = *settings.draft.read(cx);
    let packs = prefs.packs;
    let text = settings.fields[1].read(cx).value();
    let list = browser.matches(&text.to_lowercase(), packs);
    let chosen = list
        .iter()
        .find(|(i, _)| *i == browser.selected)
        .or_else(|| list.first())
        .copied();
    let filter = |only: bool, name: &'static str| {
        let state = state.clone();
        Button::new(name)
            .label(if browser.installed_only == only {
                format!("{name}  {}", list.len())
            } else {
                name.to_string()
            })
            .accessibility_label(name)
            .ghost()
            .small()
            .when(browser.installed_only == only, |b| {
                b.bg(cx.theme().selection)
            })
            .toggled(browser.installed_only == only)
            .on_click(move |_, w, cx| {
                state.update(cx, |s, cx| {
                    s.search_focus(cx).focus(w, cx);
                    s.plugins.installed_only = only;
                    s.plugins.select_match(
                        &s.fields[1].read(cx).value().to_lowercase(),
                        s.draft.read(cx).packs,
                    );
                    cx.notify();
                })
            })
    };
    let importing = state.clone();
    let left = pane()
        .flex_1()
        .border_r_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .px_2()
                .py_1()
                .gap_1()
                .child(filter(false, "Suggested"))
                .child(filter(true, "Installed")),
        )
        .child(
            div()
                .id("available-plugins")
                .track_scroll(&browser.scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .when(list.is_empty(), |d| {
                    d.child(div().p_3().child("No matching themes."))
                })
                .children(list.into_iter().map(|(i, theme)| {
                    let select = state.clone();
                    let focused = chosen == Some((i, theme));
                    let op = if !packs.present(i) {
                        Operation::Install
                    } else if packs.active(i) {
                        Operation::Disable
                    } else {
                        Operation::Enable
                    };
                    let swatches = theme.swatches(cx.theme().mode);
                    div()
                        .h(px(56.))
                        .flex()
                        .items_center()
                        .pl_2()
                        .pr_3()
                        .gap(px(6.))
                        .when(focused, |d| d.bg(cx.theme().selection))
                        .child(
                            Button::new(("theme-pack", i))
                                .ghost()
                                .focus_ring(false)
                                .h(px(50.))
                                .min_w_0()
                                .px(px(5.))
                                .flex_1()
                                .accessibility_label(theme.label())
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .w_full()
                                        .gap(px(12.))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_shrink_0()
                                                .size(px(31.))
                                                .rounded(px(9.))
                                                .border_1()
                                                .border_color(swatches[1])
                                                .bg(swatches[0])
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    Icon::new(match theme {
                                                        Appearance::Fjord => IconName::Layers,
                                                        Appearance::Plum => IconName::Moon,
                                                        Appearance::Abyss => IconName::Sparkles,
                                                        Appearance::Paper => IconName::BookOpen,
                                                        Appearance::Mint => IconName::PaintBucket,
                                                        Appearance::Amber => IconName::Sun,
                                                        _ => IconName::FileCode,
                                                    })
                                                    .text_color(swatches[2])
                                                    .size(px(19.)),
                                                ),
                                        )
                                        .child(
                                            pane()
                                                .gap(px(3.))
                                                .flex_1()
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(px(13.25))
                                                        .font_weight(FontWeight::BOLD)
                                                        .child(theme.label()),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(px(12.))
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(source(theme)),
                                                ),
                                        ),
                                )
                                .on_click(move |_, w, cx| {
                                    select.update(cx, |s, cx| {
                                        s.search_focus(cx).focus(w, cx);
                                        s.plugins.selected = i;
                                        cx.notify();
                                    })
                                }),
                        )
                        .child(action(state, i, op, false))
                })),
        );
    let mut detail = pane().gap(px(12.)).flex_1().p(px(15.));
    if let Some((i, a)) = chosen {
        detail = detail
            .child(
                div()
                    .text_size(px(19.))
                    .font_weight(FontWeight::BOLD)
                    .child(a.label()),
            )
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{} · Color theme", source(a))),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .children(a.swatches(cx.theme().mode).map(|c| {
                        div()
                            .size(px(30.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(c)
                    })),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        action(
                            state,
                            i,
                            if !packs.present(i) {
                                Operation::Install
                            } else if !packs.active(i) {
                                Operation::Enable
                            } else {
                                Operation::Use
                            },
                            true,
                        )
                        .disabled(prefs.appearance == a),
                    )
                    .when(packs.present(i), |d| {
                        d.child(action(state, i, Operation::Remove, true))
                    }),
            )
            .child(
                div()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .pb_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Overview"),
            )
            .child(
                "Install to add this palette to Appearance. Select Use theme, then Apply or OK.",
            );
    }
    detail=detail.child(Button::new("import-theme").outline().label("Import Theme JSON…").on_click(move|_,w,cx|backup::load(&importing,true,w,cx)))
        .child(div().text_color(cx.theme().muted_foreground).text_size(px(12.)).child("Import replaces the previous theme from that editor. Only solid background, text and accent colors are read."))
        .child(div().font_weight(FontWeight::SEMIBOLD).child("Search other marketplaces"))
        .child(div().flex().flex_wrap().gap_2().children([(false,"VS Code ↗"),(true,"JetBrains ↗")].map(|(jb,label)|{
            let url=store_url(jb,text.trim());
            Button::new(label).label(label).outline().on_click(move|_,_,cx|cx.open_url(&url))
        })))
        .child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground).child("Opens your search in a browser. Executable plugins require their original editor."));
    pane()
        .size_full()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .when(frame.width < px(540.), |d| d.flex_col())
                .child(left)
                .child(
                    div()
                        .id("plugin-information")
                        .flex_1()
                        .min_w_0()
                        .overflow_y_scroll()
                        .child(detail),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn keyboard_browsing_uses_visible_packs_without_installing() {
        let mut b = Browser::default();
        let mut p = Preferences::default();
        b.step("", p.packs, false);
        assert_eq!(b.selected, 1);
        assert_eq!(p.packs.choices().count(), 0);
        Operation::Install.apply(&mut p, 2);
        Operation::Install.apply(&mut p, 5);
        b.installed_only = true;
        b.select_match("", p.packs);
        assert_eq!(b.selected, 2);
        b.step("", p.packs, false);
        assert_eq!(b.selected, 5);
        b.step("no matches", p.packs, true);
        assert_eq!(b.selected, 5);
        b.step("", p.packs, true);
        assert_eq!(b.selected, 2);
    }
    #[core::prelude::v1::test]
    fn local_packs_install_persist_disable_and_remove() {
        let mut p = Preferences::default();
        assert_eq!(p.packs.choices().count(), 0);
        Operation::Install.apply(&mut p, 0);
        Operation::Use.apply(&mut p, 0);
        assert_eq!(p.appearance, Appearance::Fjord);
        p.sql_theme = Some(p.appearance);
        let mut p: Preferences = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert!(p.packs.active(0));
        Operation::Disable.apply(&mut p, 0);
        assert!(p.packs.present(0));
        assert_eq!(p.appearance, Appearance::default());
        assert_eq!(p.sql_theme, None);
        Operation::Enable.apply(&mut p, 0);
        assert!(p.packs.active(0));
        Operation::Remove.apply(&mut p, 0);
        assert_eq!(p, Preferences::default());
    }
    #[core::prelude::v1::test]
    fn imports_only_explicit_color_values() {
        let vs=parse(br##"{"colors":{"editor.background":"#1a1830","editor.foreground":"#ebeaff","focusBorder":"#c5caff"},"main":"run.js"}"##).unwrap();
        assert_eq!(vs.background, 0x1a1830);
        assert_eq!(vs.accent, 0xc5caff);
        assert!(!vs.light && !vs.jetbrains);
        let jb=parse(br##"{"colors":{"paper":"#F5F6FA"},"ui":{"Panel.background":"paper","Label":{"foreground":"#202044"}}}"##).unwrap();
        assert!(jb.jetbrains && jb.light);
        assert_eq!(jb.foreground, 0x202044);
        for bad in [
            r#"{"main":"untrusted.js"}"#,
            r##"{"colors":{"editor.background":"#zzzzzz"}}"##,
            r#"{"include":"file://example"}"#,
            r#"{"ui":{"Panel":{"background":"https://example.test"}}}"#,
        ] {
            assert!(parse(bad.as_bytes()).is_err());
        }
    }
    #[core::prelude::v1::test]
    fn marketplace_search_never_changes_the_destination() {
        for jb in [false, true] {
            let text = "color &target=bad #?/界";
            let url = reqwest::Url::parse(&store_url(jb, text)).unwrap();
            assert_eq!(url.scheme(), "https");
            assert_eq!(
                url.host_str(),
                Some(if jb {
                    "plugins.jetbrains.com"
                } else {
                    "marketplace.visualstudio.com"
                })
            );
            assert_eq!(url.query_pairs().next().unwrap().1, text);
        }
    }
}
