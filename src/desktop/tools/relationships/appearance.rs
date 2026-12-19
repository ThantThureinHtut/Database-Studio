//! Paint schema constraints separately from SQL comparisons and projected values.
use super::graph::{Link, Relation};
use super::*;
use crate::desktop::{chrome::hover_hint, theme::readable_ink};

pub(super) fn accent(index: usize, cx: &App) -> Hsla {
    const COLORS: [Accent; 6] = [
        Accent::Amber,
        Accent::Cyan,
        Accent::Purple,
        Accent::Green,
        Accent::Orange,
        Accent::Blue,
    ];
    COLORS[index % COLORS.len()].ink(cx.theme().mode.is_dark())
}

pub(super) fn table_ink(i: usize, cx: &App) -> Hsla {
    const COLORS: [Accent; 5] = [
        Accent::Blue,
        Accent::Purple,
        Accent::Green,
        Accent::Orange,
        Accent::Cyan,
    ];
    COLORS[i % COLORS.len()].ink(cx.theme().mode.is_dark())
}

pub(super) fn edge_choice(picks: &[Pick], k: usize, link: &Link) -> Option<usize> {
    picks.iter().position(|p| *p == Pick::Key(k)).or_else(|| {
        picks.iter().position(|p| match *p {
            Pick::Column(t, c) => link.includes(t, c),
            Pick::Table(t) => link.touches(t),
            _ => false,
        })
    })
}

// Color whole constraints, including every member of a composite key. Choose a
// color unused at either table first. Unrelated tables can reuse the palette.
pub(super) fn colors(g: &Graph, picks: &[Pick]) -> Vec<Option<usize>> {
    let mut result = vec![None; g.links.len()];
    let mut used = vec![[0usize; 6]; g.tables.len()];
    let mut order: Vec<_> = g
        .links
        .iter()
        .enumerate()
        .filter_map(|(k, e)| {
            if picks.is_empty() {
                Some((0, k))
            } else {
                edge_choice(picks, k, e).map(|slot| (slot, k))
            }
        })
        .collect();
    order.sort_unstable_by_key(|&(slot, k)| {
        let e = &g.links[k];
        (slot, e.child, e.pairs.first().map(|pair| pair.0), k)
    });
    // Keep connected paths distinct as long as the palette allows. An isolated
    // group can restart with gold. Prefer different colors at a shared table.
    let mut neighbors = vec![Vec::new(); g.tables.len()];
    for &(_, k) in &order {
        let e = &g.links[k];
        neighbors[e.child].push(e.parent);
        neighbors[e.parent].push(e.child);
    }
    let mut component = vec![usize::MAX; g.tables.len()];
    for &(_, k) in &order {
        let root = g.links[k].child;
        if component[root] != usize::MAX {
            continue;
        }
        let mut pending = vec![root];
        while let Some(i) = pending.pop() {
            if component[i] == usize::MAX {
                component[i] = root;
                pending.extend(neighbors[i].iter().copied());
            }
        }
    }
    let mut palette = vec![[0usize; 6]; g.tables.len()];
    let mut groups = std::collections::HashMap::new();
    for (slot, k) in order {
        let e = &g.links[k];
        let a = e.child;
        let b = e.parent;
        // SQL projections carry several columns between the same stages.
        let group = (a, b, e.relation == Relation::Flow);
        if !matches!(e.relation, Relation::Key { .. })
            && let Some(&color) = groups.get(&group)
        {
            result[k] = Some(color);
            continue;
        }
        let choice = (0..6)
            .map(|n| (slot + n) % 6)
            .min_by_key(|&n| (used[a][n] + used[b][n], palette[component[a]][n]))
            .unwrap();
        palette[component[a]][choice] += 1;
        used[a][choice] += 1;
        used[b][choice] += 1;
        if !matches!(e.relation, Relation::Key { .. }) {
            groups.insert(group, choice);
        }
        result[k] = Some(choice);
    }
    result
}

impl Relationships {
    pub(super) fn card(&self, i: usize, colors: &[Option<usize>], cx: &App) -> Div {
        let t = &self.graph.tables[i];
        let preview = self.overlay.is_some();
        let theme = cx.theme();
        let z = self.zoom;
        let a = self.at[i] * z + self.pan;
        let chosen = self.picks.iter().position(|p| *p == Pick::Table(i));
        let edges: Vec<_> = self
            .graph
            .links
            .iter()
            .enumerate()
            .filter(|(_, l)| l.touches(i))
            .filter(|_| preview || !self.picks.is_empty())
            .filter_map(|(k, l)| colors[k].map(|slot| (slot, l)))
            .collect();
        let edge = edges.iter().map(|(slot, _)| *slot).min();
        let focused = chosen.or(edge).filter(|_| !self.picks.is_empty());
        let highlight = focused.map(|n| accent(n, cx));
        let ink = if preview {
            table_ink(i, cx)
        } else {
            highlight.unwrap_or(theme.foreground)
        };
        let surface = if preview {
            theme.background.blend(ink.alpha(0.033))
        } else {
            theme.background
        };
        let header = if preview || highlight.is_some() {
            surface.blend(ink.alpha(0.105))
        } else {
            theme.muted
        };
        let border = highlight.map(|c| c.alpha(0.8)).unwrap_or_else(|| {
            if preview {
                ink.alpha(0.35)
            } else {
                theme.border
            }
        });
        let label = self
            .overlay
            .as_ref()
            .and_then(|o| o.labels.get(&i))
            .copied();
        let alias = self.overlay.as_ref().and_then(|o| o.aliases.get(&i));
        let (name, tag) = alias.map_or((t.name.as_str(), label), |(table, alias)| {
            (table.as_str(), Some(alias.as_str()))
        });
        let join = self.inspection.joins.contains_key(&i);
        let output = self.inspection.outputs.contains(&i);
        let header_text = readable_ink(ink, header);
        let radius = px(6. * z);
        let mut rows = t.visible(self.keys).peekable();
        let mut card = column()
            .absolute()
            .left(px(a.x))
            .top(px(a.y))
            .w(px(WIDTH * z))
            .bg(surface)
            .rounded(radius)
            .shadow(vec![BoxShadow {
                color: black().opacity(if theme.mode.is_dark() { 0.34 } else { 0.13 }),
                offset: point(px(0.), px(if focused.is_some() { 5. } else { 3. })),
                blur_radius: px(if focused.is_some() { 14. } else { 9. }),
                spread_radius: px(0.),
                inset: false,
            }])
            .border_1()
            .border_color(border)
            .font_family(theme.mono_font_family.clone())
            .text_size(px(12. * z))
            .child(hover_hint(
                div()
                    .id(("er-head", i))
                    .when(join || output, |r| {
                        r.cursor_pointer()
                            .hover(|r| r.bg(header.blend(ink.alpha(0.10))))
                    })
                    .flex()
                    .items_center()
                    .h(px(HEAD * z - 1.))
                    .px(px(9. * z))
                    .gap(px(7. * z))
                    .bg(header)
                    .rounded_t(radius)
                    .border_b_1()
                    .border_color(border.alpha(0.38))
                    .when(rows.peek().is_none(), |r| r.rounded_b(radius))
                    .child(
                        Icon::new(if label.is_some() {
                            Glyph::Table2
                        } else {
                            Glyph::Table
                        })
                        .size(px(14. * z))
                        .text_color(if preview || focused.is_some() {
                            header_text
                        } else {
                            theme.muted_foreground
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(header_text)
                            .child(name.to_owned()),
                    )
                    .children(tag.filter(|t| *t != name).map(|tag| {
                        div()
                            .max_w(px(64. * z))
                            .truncate()
                            .text_size(px(11. * z))
                            .text_color(header_text)
                            .child(tag.to_owned())
                    }))
                    .when(join, |r| {
                        r.child(
                            div()
                                .flex_none()
                                .w(px(33. * z))
                                .text_center()
                                .rounded(px(3. * z))
                                .bg(ink.alpha(0.12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(header_text)
                                .text_size(px(10. * z))
                                .child("JOIN"),
                        )
                    }),
                match (output, join) {
                    (true, true) => format!(
                        "{} · Click the name for its rows or JOIN for the combined rows",
                        t.name
                    ),
                    (true, false) => format!("{} · Click to read rows", t.name),
                    (false, true) => format!("{} · Click to read joined rows", t.name),
                    _ => t.name.clone(),
                },
                None,
            ));
        while let Some((c, f)) = rows.next() {
            let direct = self.picks.iter().position(|p| *p == Pick::Column(i, c));
            let active = edges
                .iter()
                .filter_map(|(slot, e)| e.includes(i, c).then_some(*slot))
                .min()
                .or(direct)
                .or_else(|| chosen.filter(|_| f.pk));
            let used = t.used.as_ref().is_some_and(|u| u.contains(&c));
            let marker = active
                .map(|n| accent(n, cx))
                .or_else(|| used.then_some(ink));
            let badge = |text: &'static str, tone: Accent| {
                let color = tone.ink(theme.mode.is_dark());
                div()
                    .text_size(px(10. * z))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(readable_ink(color, surface.blend(color.alpha(0.13))))
                    .rounded(px(3. * z))
                    .bg(color.alpha(0.12))
                    .px(px(4. * z))
                    .child(text)
            };
            let row = div()
                .flex()
                .items_center()
                .gap(px(4. * z))
                .pr(px(8. * z))
                .h(px(ROW * z))
                .when(rows.peek().is_none(), |r| r.rounded_b(radius))
                .when_some(marker, |r, color| {
                    r.bg(color.alpha(if active.is_some() {
                        if preview && self.picks.is_empty() {
                            0.105
                        } else {
                            0.17
                        }
                    } else {
                        0.055
                    }))
                })
                .child(
                    div()
                        .w(px(3. * z))
                        .h(px(if active.is_some() { 18. } else { 13. } * z))
                        .rounded_sm()
                        .bg(marker.unwrap_or_else(transparent_black)),
                )
                .child(
                    div()
                        .flex_1()
                        .ml(px(4. * z))
                        .min_w_0()
                        .truncate()
                        .text_color(if let Some(slot) = active {
                            let tone = accent(slot, cx);
                            readable_ink(tone, surface.blend(tone.alpha(0.17)))
                        } else if preview && !used {
                            theme.muted_foreground
                        } else {
                            theme.foreground
                        })
                        .when(active.is_some(), |r| r.font_weight(FontWeight::SEMIBOLD))
                        .child(f.name.clone()),
                )
                .when(f.pk, |r| r.child(badge("PK", Accent::Amber)))
                .when(f.fk, |r| r.child(badge("FK", Accent::Blue)))
                .when(f.target && !f.pk, |r| r.child(badge("REF", Accent::Purple)));
            let row = row
                .id(("er-column", i * 8192 + c))
                .cursor_pointer()
                .hover(|r| {
                    r.bg(marker
                        .unwrap_or(theme.foreground)
                        .alpha(if active.is_some() { 0.22 } else { 0.065 }))
                });
            let badges = usize::from(f.pk) + usize::from(f.fk) + usize::from(f.target && !f.pk);
            // Only truncated identifiers need a tooltip. Short key names must stay unobscured.
            if f.name.chars().count() + badges * 4 > 25 {
                card = card.child(hover_hint(row, format!("{} · {}", t.name, f.name), None));
            } else {
                card = card.child(row);
            }
        }
        card
    }
}

fn connector(path: &mut PathBuilder, p: [Point<Pixels>; 4], z: f32) {
    let [a, b, c, d] = p;
    let radius = (5. * z)
        .min(f32::from((b.y - c.y).abs()) * 0.5)
        .min(f32::from((b.x - a.x).abs()) * 0.4)
        .min(f32::from((d.x - c.x).abs()) * 0.4);
    let dx = |a, b| px(if a < b { radius } else { -radius });
    path.move_to(a);
    if radius > 0.25 {
        path.line_to(b + point(dx(b.x, a.x), px(0.)));
        path.curve_to(b + point(px(0.), dx(b.y, c.y)), b);
        path.line_to(c + point(px(0.), dx(c.y, b.y)));
        path.curve_to(c + point(dx(c.x, d.x), px(0.)), c);
    }
    path.line_to(d);
}

pub(super) fn stroke(
    window: &mut Window,
    cx: &App,
    points: [Point<Pixels>; 4],
    z: f32,
    relation: Relation,
    style: (Option<usize>, bool),
    gap: bool,
) {
    let theme = cx.theme();
    let (slot, quiet) = style;
    let bg = theme.background.blend(theme.muted.alpha(0.38));
    let color = slot
        .map(|n| accent(n, cx).alpha(if quiet { 0.7 } else { 1. }))
        .unwrap_or_else(|| theme.muted_foreground.alpha(0.54));
    if gap {
        let mut under = PathBuilder::stroke(px(5.4));
        connector(&mut under, points, z);
        if let Ok(p) = under.build() {
            window.paint_path(p, bg);
        }
    }
    let mut line = PathBuilder::stroke(px(if slot.is_some() && !quiet { 1.9 } else { 1.35 }));
    if relation == Relation::Compare {
        line = line.dash_array(&[px(5.), px(4.)]);
    }
    connector(&mut line, points, z);
    if let Ok(p) = line.build() {
        window.paint_path(p, color);
    }
    let [from, b, c, to] = points;
    let mut marks = PathBuilder::stroke(px(if slot.is_some() && !quiet { 1.8 } else { 1.4 }));
    for (a, b, child) in [(from, b, true), (to, c, false)] {
        let scale = z.clamp(0.55, 1.35).min(f32::from((b.x - a.x).abs()) / 22.);
        let sign = if b.x > a.x { 1. } else { -1. };
        let p = |x: f32, y: f32| a + point(px(x * scale * sign), px(y * scale));
        let mut segment = |x, y, x2, y2| {
            marks.move_to(p(x, y));
            marks.line_to(p(x2, y2));
        };
        match relation {
            Relation::Key { optional, unique } => {
                if child && !unique {
                    segment(0., -6., 10., 0.);
                    segment(0., 6., 10., 0.);
                } else {
                    segment(6., -5., 6., 5.);
                }
                if child || optional {
                    let radius = px(3.9 * scale);
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                p(16., 0.) - point(radius, radius),
                                size(radius * 2., radius * 2.),
                            ),
                            bg,
                        )
                        .corner_radii(radius),
                    );
                    marks.move_to(p(12., 0.));
                    for step in 1..=20 {
                        let theta = step as f32 * std::f32::consts::TAU / 20.;
                        marks.line_to(p(16. - 4. * theta.cos(), 4. * theta.sin()));
                    }
                } else {
                    segment(12., -5., 12., 5.);
                }
            }
            Relation::Flow if !child => {
                segment(8., -4., 1., 0.);
                segment(8., 4., 1., 0.);
            }
            _ => {}
        }
    }
    if relation != Relation::Compare
        && let Ok(p) = marks.build()
    {
        window.paint_path(p, color);
    }
}

#[cfg(test)]
mod tests {
    use super::{Graph, Pick, colors, edge_choice};
    #[test]
    fn one_table_highlights_independent_constraints_and_keeps_composites_together() {
        let g = Graph::demo();
        assert_eq!(g.links[1].pairs.len(), 2);
        let selected = colors(&g, &[Pick::Table(g.links[0].child)]);
        assert_eq!(selected, [Some(0), Some(1)]);
        let lines = g.routes(&g.arrange(false), false);
        assert_eq!(
            lines.iter().map(|r| selected[r.index]).collect::<Vec<_>>(),
            [Some(0), Some(1), Some(1)]
        );
        assert_eq!(
            colors(&g, &[Pick::Key(1), Pick::Key(0)]),
            [Some(1), Some(0)]
        );
        assert_eq!(colors(&g, &[Pick::Key(1)]), [None, Some(0)]);
    }
    #[test]
    fn paths_reuse_colors_only_after_splitting_into_separate_groups() {
        let mut g = Graph::demo();
        g.links[0].child = 0;
        g.links[0].parent = 1;
        g.links[1].child = 2;
        g.links[1].parent = 3;
        assert_eq!(colors(&g, &[]), [Some(0), Some(0)]);
        g.links.push(super::Link {
            child: 1,
            parent: 2,
            pairs: vec![(0, 0)],
            relation: super::Relation::Compare,
            name: String::new(),
            sample: None,
        });
        assert_eq!(colors(&g, &[]), [Some(0), Some(2), Some(1)]);
    }
    #[test]
    fn selected_links_keep_independent_colors() {
        let g = Graph::demo();
        let picks = [Pick::Key(1), Pick::Key(0)];
        assert_eq!(edge_choice(&picks, 0, &g.links[0]), Some(1));
        assert_eq!(edge_choice(&picks, 1, &g.links[1]), Some(0));
        assert_eq!(
            edge_choice(&[Pick::Column(g.links[0].child, 1)], 1, &g.links[1]),
            None
        );
    }
}
