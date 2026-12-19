//! Horizontal counterpart to GPUI's vertical uniform list.
//! Keep header controls mounted for keyboard navigation. Body cells retain absolute
//! column indexes so selection, edits and copy continue to use the original page.
use super::{Cell, Column, MIN_COLUMN_WIDTH, Page, ResultsView, cell_text, inline};
use gpui_kit::{Pixels, SharedString, Window, px};
use std::{cell::OnceCell, ops::Range};

/// Scroll just enough to show the target. Align an oversized column at its start.
pub(super) fn reveal_column(
    columns: &[Column],
    target: usize,
    gutter: Pixels,
    left: Pixels,
    width: Pixels,
) -> Pixels {
    let start = columns[..target]
        .iter()
        .fold(gutter, |x, col| x + px(col.width.max(MIN_COLUMN_WIDTH)));
    let end = start + px(columns[target].width.max(MIN_COLUMN_WIDTH));
    left.clamp((end - width).min(start), start).max(px(0.))
}

pub(super) struct ColumnWindow {
    pub columns: Range<usize>,
    pub before: Pixels,
}

impl ColumnWindow {
    pub fn for_grid(view: &ResultsView, window: &Window) -> Self {
        let scroll = &view.columns_scroll;
        let width = scroll.bounds().size.width;
        // The first layout has no measured scroll bounds. Never omit cells on that frame.
        let width = if width > px(0.) {
            width
        } else {
            window.viewport_size().width
        };
        Self::visible(
            &view.columns,
            -scroll.offset().x - view.row_number_width(),
            width,
            view.editing.as_ref().map(|e| e.display_column),
        )
    }

    fn visible(columns: &[Column], left: Pixels, width: Pixels, editing: Option<usize>) -> Self {
        // Avoid scanning narrow pages. Retain the actual editor and focus when scrolling.
        if columns.len() <= 6 || editing.is_some() {
            return Self {
                columns: 0..columns.len(),
                before: px(0.),
            };
        }
        let mut before = px(0.);
        let mut x = px(0.);
        let mut first = 0;
        let mut end = columns.len();
        // Overscan by one minimum column on each side to cover fractional scroll positions.
        let margin = px(MIN_COLUMN_WIDTH);
        for (i, col) in columns.iter().enumerate() {
            if x >= left + width + margin {
                end = i;
                break;
            }
            x += px(col.width.max(MIN_COLUMN_WIDTH));
            if x <= left - margin {
                before = x;
                first = i + 1;
            }
        }
        Self {
            columns: first..end,
            before,
        }
    }
}

#[derive(Default)]
pub(super) struct DisplayRow(OnceCell<Box<[OnceCell<SharedString>]>>);
impl DisplayRow {
    pub fn text(&self, row: &[Cell], column: usize) -> SharedString {
        let cells = self
            .0
            .get_or_init(|| (0..row.len()).map(|_| OnceCell::new()).collect());
        cells[column]
            .get_or_init(|| inline(cell_text(&row[column])).into())
            .clone()
    }
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.0.get().is_none()
    }
}
pub(super) fn display_cache(page: &Page) -> Vec<DisplayRow> {
    (0..page.rows.len())
        .map(|_| DisplayRow::default())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn columns() -> Vec<Column> {
        (0..128)
            .map(|i| Column {
                name: format!("col{i}").into(),
                data_type: "TEXT",
                width: if i % 3 == 0 { 75. } else { 180. },
            })
            .collect()
    }
    #[test]
    fn keyboard_navigation_reveals_the_far_edge_and_keeps_visible_cells_still() {
        let cols = columns();
        let last = cols.len() - 1;
        let gutter = px(36.);
        let width = px(740.);
        let left = reveal_column(&cols, last, gutter, px(0.), width);
        let total = cols
            .iter()
            .fold(gutter, |x, col| x + px(col.width.max(MIN_COLUMN_WIDTH)));
        assert_eq!(left + width, total);
        let range = ColumnWindow::visible(&cols, left - gutter, width, None);
        assert!(range.columns.contains(&last));
        assert_eq!(reveal_column(&cols, last - 1, gutter, left, width), left);
        assert_eq!(reveal_column(&cols, 0, gutter, left, px(40.)), gutter);
    }

    #[test]
    fn visible_columns_cover_every_intersection_and_keep_indices() {
        let cols = columns();
        let width = px(850.);
        for left in (-40..21900).step_by(61) {
            let left = px(left as f32);
            let window = ColumnWindow::visible(&cols, left, width, None);
            assert!(window.columns.len() <= 10);
            let mut x = px(0.);
            for (i, col) in cols.iter().enumerate() {
                if i == window.columns.start {
                    assert_eq!(window.before, x);
                }
                let right = x + px(col.width.max(MIN_COLUMN_WIDTH));
                if x < left + width && right > left {
                    assert!(window.columns.contains(&i));
                }
                x = right;
            }
        }
        assert!(
            ColumnWindow::visible(&cols, px(0.), width, Some(127))
                .columns
                .contains(&127)
        );
    }
    #[test]
    fn unseen_cells_are_not_formatted() {
        let row = vec![None, Some("a".into()), Some("b".into())];
        let cache = DisplayRow::default();
        assert_eq!(cache.text(&row, 2).as_ref(), "b");
        let slots = cache.0.get().unwrap();
        assert!(slots[0].get().is_none() && slots[1].get().is_none());
    }
    #[test]
    #[ignore = "manual release timing of grid text and range calculation, excludes painting"]
    fn time_wide_grid() {
        use std::{hint::black_box, time::Instant};
        let cols = columns();
        let rows: Vec<Vec<Cell>> = (0..256)
            .map(|r| {
                (0..128)
                    .map(|c| Some(format!("data {r} / {c}").into()))
                    .collect()
            })
            .collect();
        for clip in [false, true] {
            let mut samples = vec![];
            for trial in 0..35 {
                let cache: Vec<_> = (0..rows.len()).map(|_| DisplayRow::default()).collect();
                let start = Instant::now();
                for first in 0..=238 {
                    let visible = if clip {
                        ColumnWindow::visible(&cols, px(960.), px(850.), None).columns
                    } else {
                        0..128
                    };
                    for index in first..first + 18 {
                        for col in visible.clone() {
                            black_box(cache[index].text(&rows[index], col));
                        }
                    }
                }
                if trial >= 5 {
                    samples.push(start.elapsed());
                }
            }
            samples.sort_unstable();
            println!(
                "128 columns, 239 positions, clipped={clip}, median {:?}, p95 {:?}",
                (samples[14] + samples[15]) / 2,
                samples[28]
            );
        }
    }
}
