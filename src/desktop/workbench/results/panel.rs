use super::*;
use gpui_kit::component::button::{Button, ButtonVariants};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Panel {
    Record,
    Value,
    Aggregates,
}

impl Panel {
    pub(super) fn toggle(self, active: Option<Self>) -> Option<Self> {
        (active != Some(self)).then_some(self)
    }
}

fn summary<'a>(cells: impl Iterator<Item = &'a Cell>) -> Vec<(&'static str, String)> {
    let (mut count, mut nulls, mut numbers) = (0, 0, 0);
    let (mut min, mut max, mut sum) = (f64::INFINITY, f64::NEG_INFINITY, 0.);
    for cell in cells {
        count += 1;
        let Some(value) = cell else {
            nulls += 1;
            continue;
        };
        if let Ok(n) = value.parse::<f64>()
            && n.is_finite()
        {
            min = min.min(n);
            max = max.max(n);
            sum += n;
            numbers += 1;
        }
    }
    let mut fields = vec![
        ("Cells", count.to_string()),
        ("NULL", nulls.to_string()),
        ("Numbers", numbers.to_string()),
    ];
    if numbers > 0 {
        fields.extend([("Minimum", min.to_string()), ("Maximum", max.to_string())]);
        if sum.is_finite() {
            fields.extend([
                ("Sum", sum.to_string()),
                ("Mean", (sum / f64::from(numbers)).to_string()),
            ])
        }
    }
    fields
}

impl ResultsView {
    pub(super) fn inspector(&self, active: Panel, cx: &Context<Self>) -> Div {
        let tabs = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(3.))
            .p(px(5.))
            .border_b_1()
            .border_color(cx.theme().border)
            .children(
                [
                    (Panel::Record, "Record"),
                    (Panel::Value, "Value"),
                    (Panel::Aggregates, "Aggregates"),
                ]
                .map(|(tab, name)| {
                    Button::new(name)
                        .ghost()
                        .small()
                        .label(name)
                        .h(px(26.))
                        .grid_tab(tab == active, cx)
                        .on_click(cx.listener(move |v, _, _, c| {
                            v.panel = Some(tab);
                            c.notify()
                        }))
                }),
            )
            .child(div().flex_1())
            .child(
                Glyph::X
                    .button("close-inspector", "Close inspector", cx)
                    .on_click(cx.listener(|v, _, _, c| {
                        v.panel = None;
                        c.notify()
                    })),
            );
        let mut content = pane()
            .flex_1()
            .id("inspection")
            .overflow_y_scroll()
            .p(px(11.))
            .gap(px(10.));
        if let Some(selection) = self.selection {
            let pos = selection.cursor;
            let row = &self.page.rows[pos.row];
            if active == Panel::Aggregates {
                let cells = self.page.rows[selection.rows()]
                    .iter()
                    .flat_map(|r| r[selection.columns()].iter());
                content = content.children(
                    summary(cells)
                        .into_iter()
                        .map(|(key, val)| div().flex().justify_between().child(key).child(val)),
                );
            } else {
                content = content.children(
                    self.columns
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| active == Panel::Record || *i == pos.column)
                        .map(|(i, col)| {
                            let target = Position {
                                row: pos.row,
                                column: i,
                            };
                            let value = filter::value_label(&row[i]);
                            let (part, cut) = prefix(
                                value,
                                if active == Panel::Value {
                                    PREVIEW_BYTES
                                } else {
                                    512
                                },
                            );
                            let text = if cut {
                                format!("{part}…")
                            } else {
                                part.to_owned()
                            };
                            pane()
                                .flex_shrink_0()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            self.column_icon(i)
                                                .glyph(cx.theme().mode.is_dark(), false),
                                        )
                                        .child(
                                            div().truncate().child(col.name.clone().into_owned()),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(("record-field", i))
                                        .role(Role::Button)
                                        .aria_label(format!("Inspect {}", col.name))
                                        .cursor_pointer()
                                        .px_2()
                                        .py_1()
                                        .min_h(px(28.))
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .rounded(px(4.))
                                        .when(i == pos.column, |x| x.border_color(cx.theme().info))
                                        .when(active == Panel::Record, |x| x.truncate())
                                        .child(text)
                                        .on_click(cx.listener(move |v, e: &ClickEvent, w, c| {
                                            if v.editing.is_some() {
                                                return;
                                            }
                                            v.select(target, false, c);
                                            v.scroll_to(target);
                                            v.focus.focus(w, c);
                                            if e.click_count() == 2 && !v.begin_inline(target, w, c)
                                            {
                                                v.preview(w, c)
                                            }
                                        })),
                                )
                        }),
                );
            }
        } else {
            content = content.child("Select a cell to inspect it.")
        }
        pane()
            .w(px(312.))
            .max_w(relative(0.48))
            .flex_shrink_0()
            .border_l_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().table)
            .text_color(cx.theme().sidebar_foreground)
            .text_size(px(13.))
            .child(tabs)
            .child(content)
    }

    pub(super) fn line_chart(&self, col: usize, cx: &Context<Self>) -> Div {
        let points = actions::chart_values(self.page.rows.iter().map(|r| &r[col]));
        let top = points.iter().map(|(_, y)| *y).fold(0., f64::max);
        let bottom = points.iter().map(|(_, y)| *y).fold(0., f64::min);
        let spread = (top - bottom).max(f64::MIN_POSITIVE);
        let last = self.page.rows.len().saturating_sub(1).max(1) as f32;
        let grid = cx.theme().muted_foreground.opacity(0.32);
        let curve = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let width = bounds.size.width;
                let height = bounds.size.height;
                for i in 0..=4 {
                    let f = i as f32 / 4.;
                    window.paint_quad(fill(
                        Bounds::new(
                            bounds.origin + point(px(0.), height * f),
                            size(width, px(1.)),
                        ),
                        grid,
                    ));
                    window.paint_quad(fill(
                        Bounds::new(
                            bounds.origin + point(width * f, px(0.)),
                            size(px(1.), height),
                        ),
                        grid,
                    ));
                }
                if !spread.is_finite() {
                    return;
                }
                let mut path = PathBuilder::stroke(px(1.5));
                let mut prev = None;
                for (i, y) in points {
                    let p = bounds.origin
                        + point(
                            width * (i as f32 / last),
                            height * ((top - y) / spread) as f32,
                        );
                    if prev == Some(i) {
                        path.line_to(p)
                    } else {
                        path.move_to(p)
                    }
                    window.paint_quad(fill(
                        Bounds::new(p - point(px(1.), px(1.)), size(px(2.), px(2.))),
                        rgb(0xad4343),
                    ));
                    prev = Some(i + 1);
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(0xad4343));
                }
            },
        )
        .flex_1()
        .h_full();
        pane()
            .h(px(190.))
            .max_h(relative(0.37))
            .bg(cx.theme().table)
            .border_t_1()
            .border_color(cx.theme().border)
            .p_2()
            .gap_1()
            .text_size(px(12.))
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(format!(
                        "{} · Rows {}–{}",
                        self.columns[col].name,
                        self.page.start + 1,
                        self.page.start + self.page.rows.len()
                    ))
                    .child(Glyph::X.button("close-chart", "Close chart", cx).on_click(
                        cx.listener(|v, _, _, c| {
                            v.chart_column = None;
                            c.notify()
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .pb_2()
                    .pr_3()
                    .gap_2()
                    .child(
                        pane()
                            .justify_between()
                            .child(top.to_string())
                            .child(bottom.to_string()),
                    )
                    .child(curve),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn inspector_toggles_only_close_the_current_panel() {
        for tab in [Panel::Record, Panel::Value, Panel::Aggregates] {
            assert_eq!(tab.toggle(None), Some(tab));
            assert_eq!(tab.toggle(Some(tab)), None);
        }
        assert_eq!(
            Panel::Record.toggle(Some(Panel::Value)),
            Some(Panel::Record)
        );
        assert_eq!(
            Panel::Value.toggle(Some(Panel::Aggregates)),
            Some(Panel::Value)
        );
    }

    #[core::prelude::v1::test]
    fn selection_stats_keep_null_text_and_numbers_distinct() {
        let values = [
            Some("2".into()),
            None,
            Some("-4".into()),
            Some("NaN".into()),
            Some("name".into()),
        ];
        assert_eq!(
            summary(values.iter())
                .iter()
                .map(|(_, v)| v.as_str())
                .collect::<Vec<_>>(),
            ["5", "1", "2", "-4", "2", "-2", "-1"]
        );
    }
}
