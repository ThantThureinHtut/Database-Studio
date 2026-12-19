//! Scoped diagram navigation and the optional relationship inspector.
use super::*;
use gpui_kit::base::ElementExt;

const PAGE: usize = 7;
fn search(g: &Graph, query: &str, demo: bool) -> Vec<Pick> {
    let q = query.trim().to_lowercase();
    let mut items = Vec::new();
    for (i, t) in g.tables.iter().enumerate() {
        if t.name.to_lowercase().contains(&q) {
            items.push(Pick::Table(i));
        }
    }
    if !q.is_empty() {
        for (i, t) in g.tables.iter().enumerate() {
            for (c, f) in t.fields.iter().enumerate() {
                if format!("{}.{}", t.name, f.name).to_lowercase().contains(&q) {
                    items.push(Pick::Column(i, c));
                }
            }
        }
    }
    for (i, e) in g.links.iter().enumerate() {
        if q.is_empty()
            || e.name.to_lowercase().contains(&q)
            || g.label(i).to_lowercase().contains(&q)
            || e.sample.is_some_and(|id| EDGES[id].matches(&q))
        {
            items.push(Pick::Key(i));
        }
    }
    if demo {
        for (i, e) in EDGES.iter().enumerate() {
            if e.enforcement == Enforcement::Virtual && e.matches(&q) {
                items.push(Pick::Virtual(i));
            }
        }
    }
    items
}

impl Relationships {
    pub(super) fn refilter(&mut self, cx: &mut Context<Self>) {
        self.filtered = search(&self.graph, &self.filter.read(cx).value(), !self.live);
        self.cursor = 0;
        cx.notify();
    }
    fn description(&self, p: Pick) -> (&'static str, String) {
        let g = &self.graph;
        match p {
            Pick::Table(t) => ("Table", g.tables[t].name.clone()),
            Pick::Column(t, c) => (
                "Column",
                format!("{}.{}", g.tables[t].name, g.tables[t].fields[c].name),
            ),
            Pick::Key(k) => ("Key", g.label(k)),
            Pick::Virtual(k) => ("Sample", EDGES[k].key.into()),
        }
    }
    pub(super) fn choose(&mut self, i: usize, add: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(&pick) = self.filtered.get(i) {
            let previous = self.picks.clone();
            self.reveal(pick);
            if add {
                self.picks = previous;
                self.toggle(pick);
            }
            if matches!(pick, Pick::Virtual(_)) {
                self.details = true;
            }
            self.surface_focus.focus(w, cx);
            cx.notify();
        }
    }
    pub(super) fn search_keys(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if !self.filter.read(cx).focus_handle(cx).is_focused(w) {
            return;
        }
        let len = self.filtered.len().max(1);
        match e.keystroke.key.as_str() {
            "escape" => {
                self.suggestions = false;
                self.surface_focus.focus(w, cx);
            }
            "down" | "up" => {
                let down = e.keystroke.key == "down";
                if self.suggestions {
                    self.cursor = (self.cursor + if down { 1 } else { len - 1 }) % len;
                }
                self.suggestions = true;
            }
            _ => return,
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
    pub(super) fn finder(&self, cx: &Context<Self>) -> impl IntoElement {
        let bounds = self.search_bounds.clone();
        div()
            .id("er-search")
            .w(px(228.))
            .flex()
            .items_center()
            .px_2()
            .gap_1()
            .h(px(28.))
            .rounded(px(6.))
            .border_1()
            .border_color(cx.theme().border.blend(cx.theme().foreground.alpha(0.08)))
            .bg(cx.theme().muted.alpha(0.48))
            .hover(|r| r.border_color(cx.theme().muted_foreground.alpha(0.6)))
            .child(
                Icon::new(Glyph::Search)
                    .small()
                    .text_color(cx.theme().muted_foreground),
            )
            .on_prepaint(move |b, _, _| bounds.set(b))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    v.suggestions = true;
                    cx.notify();
                }),
            )
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.filter)
                        .appearance(false)
                        .bordered(false)
                        .small()
                        .w_full()
                        .cleanable(true)
                        .aria_label("Find tables, columns or keys"),
                ),
            )
    }
    pub(super) fn matches(&self, cx: &Context<Self>) -> impl IntoElement {
        let first = self.cursor / PAGE * PAGE;
        let theme = cx.theme();
        let results = column()
            .id("er-suggestions")
            .role(Role::ListBox)
            .aria_label("Diagram matches")
            .occlude()
            .w(px(420.))
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_size(px(12.))
            .shadow_md()
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_color(theme.muted_foreground)
                    .child(if self.filtered.is_empty() {
                        "No matches".to_string()
                    } else {
                        format!(
                            "{} of {}   ·   ↑ ↓   Navigate    ↵   Show",
                            self.cursor + 1,
                            self.filtered.len()
                        )
                    }),
            )
            .children(
                self.filtered
                    .iter()
                    .copied()
                    .enumerate()
                    .skip(first)
                    .take(PAGE)
                    .map(|(n, p)| {
                        let (kind, name) = self.description(p);
                        div()
                            .id(("er-suggestion", n))
                            .role(Role::ListBoxOption)
                            .aria_label(format!("{kind} {name}"))
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(29.))
                            .px_2()
                            .rounded_sm()
                            .cursor_pointer()
                            .when(n == self.cursor, |r| r.bg(theme.primary.alpha(0.12)))
                            .hover(|r| r.bg(theme.muted))
                            .child(
                                div()
                                    .w(px(50.))
                                    .text_color(theme.muted_foreground)
                                    .child(kind),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(name))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |v, e: &MouseDownEvent, w, cx| {
                                    w.prevent_default();
                                    cx.stop_propagation();
                                    v.choose(
                                        n,
                                        e.modifiers.shift
                                            || e.modifiers.platform
                                            || e.modifiers.control,
                                        w,
                                        cx,
                                    );
                                }),
                            )
                    }),
            );
        deferred(
            anchored()
                .attach(self.search_bounds.get(), Anchor::BottomLeft)
                .offset(point(px(0.), px(3.)))
                .child(results),
        )
        .with_priority(2)
    }

    pub(super) fn status_line(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let g = &self.graph;
        let mut row = div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_1()
            .border_t_1()
            .border_color(theme.border)
            .text_color(theme.muted_foreground)
            .text_size(px(12.));
        if self.picks.is_empty() {
            row = row
                .child(format!(
                    "{} tables   ·   {} foreign keys",
                    g.tables.len(),
                    g.links.len()
                ))
                .child(div().flex_1())
                .child("Shift-click to select multiple");
        } else {
            row = row
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .children(
                            self.picks
                                .iter()
                                .copied()
                                .enumerate()
                                .take(4)
                                .map(|(i, p)| {
                                    let (_, label) = self.description(p);
                                    div()
                                        .truncate()
                                        .text_color(appearance::accent(i, cx))
                                        .child(label)
                                }),
                        ),
                )
                .child(
                    Button::new("clear-relationships")
                        .small()
                        .ghost()
                        .label(format!("Clear ({})", self.picks.len()))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.select(None);
                            cx.notify();
                        })),
                );
        }
        row
    }

    pub(super) fn inspector(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let g = &self.graph;
        let colors = appearance::colors(g, &self.picks);
        let count = g
            .links
            .iter()
            .enumerate()
            .filter(|(k, _)| self.picks.is_empty() || colors[*k].is_some())
            .count();
        let mut panel = column()
            .gap_2()
            .p_3()
            .text_size(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Relationships ({count})")),
                    )
                    .child(
                        Button::new("close-er-inspector")
                            .small()
                            .ghost()
                            .icon(Glyph::X)
                            .accessibility_label("Close details")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.details = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child("PK  Primary key     FK  Foreign key"),
            )
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child("Circle  Optional    Bar  One    Fork  Many"),
            );
        if let Some(Pick::Virtual(k)) = self.selected {
            let e = &EDGES[k];
            panel = panel.child(format!(
                "{} · {} → {}",
                e.enforcement.label(),
                e.child.label(),
                e.parent.label()
            ));
        }
        if self.sample().is_some() && self.related.is_none() {
            panel = panel.child(
                command("browse-related", Glyph::Link2, "Browse related rows")
                    .track_focus(&self.browse_focus)
                    .on_click(cx.listener(|v, _, w, cx| v.open_related(w, cx))),
            );
        }
        if let (Some(i), Some(related)) = (self.sample(), &self.related) {
            panel = panel.child(self.related(&EDGES[i], related, cx));
        }
        panel.children(
            g.links
                .iter()
                .enumerate()
                .filter(|(k, _)| self.picks.is_empty() || colors[*k].is_some())
                .map(|(k, e)| {
                    let graph::Relation::Key { optional, unique } = e.relation else {
                        unreachable!("schema diagram contains keys only")
                    };
                    let color =
                        colors[k].map_or(theme.muted_foreground, |n| appearance::accent(n, cx));
                    column()
                        .id(("inspect-key", k))
                        .gap_1()
                        .py_2()
                        .border_t_1()
                        .border_color(theme.border)
                        .cursor_pointer()
                        .hover(|r| r.bg(theme.muted))
                        .child(div().text_color(color).child(format!(
                            "{}  ·  {}",
                            if unique { "One to one" } else { "Many to one" },
                            if optional { "Optional" } else { "Required" }
                        )))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(g.label(k)))
                        .child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(e.name.clone()),
                        )
                        .on_click(cx.listener(move |v, e: &ClickEvent, _, cx| {
                            if e.modifiers().shift {
                                v.toggle(Pick::Key(k));
                            } else {
                                v.reveal(Pick::Key(k));
                            }
                            cx.notify();
                        }))
                }),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::{Graph, Pick, search};
    #[test]
    fn suggests_named_columns_keys_and_tables() {
        let g = Graph::demo();
        assert!(matches!(
            search(&g, "CUSTOMER_ID", true)[..],
            [Pick::Column(..), Pick::Key(_)]
        ));
        assert!(matches!(search(&g, "orders", true)[0], Pick::Table(_)));
        assert!(search(&g, "zzzz", true).is_empty());
    }
}
