use super::*;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    menu::DropdownMenu,
};

const FLOATING_HEIGHT: Pixels = px(30.);
const FLOATING_INSET: Pixels = px(8.);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::desktop::workbench) enum Dock {
    Left,
    #[default]
    Center,
    Right,
    Toolbar,
}

impl Dock {
    // A scrollable tail lets the last row clear the pager, even on a short page.
    pub(super) fn scroll_tail(self, row_height: Pixels) -> usize {
        if self == Self::Toolbar {
            return 0;
        }
        (f32::from(FLOATING_HEIGHT + FLOATING_INSET) / f32::from(row_height)).ceil() as usize
    }

    pub(super) fn overlay(self, pager: impl FnOnce() -> Div) -> Option<Div> {
        let layer = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(FLOATING_INSET)
            .px(FLOATING_INSET)
            .flex();
        let layer = match self {
            Self::Left => layer.justify_start(),
            Self::Center => layer.justify_center(),
            Self::Right => layer.justify_end(),
            Self::Toolbar => return None,
        };
        Some(layer.child(pager()))
    }
}

impl ResultsView {
    pub(super) fn pager(&self, cx: &Context<Self>) -> Div {
        let size = self.total();
        let end = self.page.start + self.full_page().rows.len();
        let noun = match self.source.layout() {
            Layout::Grid => "rows",
            Layout::Documents => "documents",
            Layout::Keys => "keys",
        };
        let count = if size > self.page_size {
            format!("{}–{} of {size} {noun}", self.page.start + 1, end)
        } else if size == 1 {
            format!("1 {}", noun.trim_end_matches('s'))
        } else {
            format!("{size} {noun}")
        };

        let busy = self.editing.is_some() || self.pending_sort.is_some();
        let current = self.page_size;
        let default_size = self.defaults.size();
        let dock = self.dock;
        let weak = cx.weak_entity();
        let placement = weak.clone();
        let floating = dock != Dock::Toolbar;
        let menu_anchor = if floating {
            Anchor::BottomRight
        } else {
            Anchor::TopLeft
        };
        let theme = cx.theme();
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .rounded(px(7.))
            .border_1()
            .border_color(theme.border.blend(theme.foreground.alpha(0.12)))
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .h(if floating { FLOATING_HEIGHT } else { px(28.) })
            .px_1()
            .text_size(px(12.))
            .when(floating, |pager| {
                pager.block_mouse_except_scroll().shadow(vec![BoxShadow {
                    color: black().opacity(if theme.mode.is_dark() { 0.28 } else { 0.14 }),
                    offset: point(px(0.), px(2.)),
                    blur_radius: px(6.),
                    spread_radius: px(0.),
                    inset: false,
                }])
            })
            .children((size > self.page_size).then(|| {
                icon_button("previous-page", IconName::ChevronLeft, "Previous page")
                    .size(px(22.))
                    .disabled(busy || self.page.start == 0)
                    .on_click(cx.listener(|view, _, window, cx| view.change_page(-1, window, cx)))
            }))
            .children((size > self.page_size).then(|| {
                icon_button("next-page", IconName::ChevronRight, "Next page")
                    .size(px(22.))
                    .disabled(busy || end == size)
                    .on_click(cx.listener(|view, _, window, cx| view.change_page(1, window, cx)))
            }))
            .child(
                Button::new("page-size")
                    .ghost()
                    .small()
                    .label(count)
                    .text_color(theme.popover_foreground)
                    .child(
                        gpui_kit::component::Icon::new(IconName::ChevronDown)
                            .size(px(12.))
                            .text_color(theme.muted_foreground),
                    )
                    .disabled(busy)
                    .dropdown_menu_with_anchor(menu_anchor, move |menu, _, _| {
                        let mut menu = menu.accessibility_label("Page size").label("Page Size");
                        let mut sizes =
                            vec![10, 100, 250, PAGE_ROWS, 500, 1000, default_size, current];
                        sizes.sort_unstable();
                        sizes.dedup();
                        for n in sizes {
                            let view = weak.clone();
                            let name = if n == default_size {
                                format!("{n} Default")
                            } else {
                                n.to_string()
                            };
                            menu =
                                menu.item(PopupMenuItem::new(name).checked(n == current).on_click(
                                    move |_, _, c| {
                                        let _ = view.update(c, |v, c| {
                                            if v.editing.is_none()
                                                && v.pending_sort.is_none()
                                                && n != v.page_size
                                            {
                                                v.page_size = n;
                                                v.show_query_page(0, c);
                                            }
                                        });
                                    },
                                ));
                        }
                        menu
                    }),
            )
            .child(actions::divider(cx).h(px(16.)))
            .child(
                Glyph::More
                    .button("move-paging", "Move paging controls", cx)
                    .dropdown_menu_with_anchor(menu_anchor, move |menu, _, _| {
                        let mut menu = menu.accessibility_label("Paging position");
                        for (side, label) in [
                            (Dock::Left, "Float Left"),
                            (Dock::Center, "Float Center"),
                            (Dock::Right, "Float Right"),
                            (Dock::Toolbar, "Show in Toolbar"),
                        ] {
                            let v = placement.clone();
                            menu = menu.item(
                                PopupMenuItem::new(label).checked(side == dock).on_click(
                                    move |_, _, c| {
                                        let _ = v.update(c, |view, c| {
                                            view.dock = side;
                                            c.notify()
                                        });
                                    },
                                ),
                            );
                        }
                        menu
                    }),
            )
    }
}

// Both slices use the same offsets in the sorted, filtered table. A row index
// from the second page must never resolve to an editable slot on the first.
pub(super) fn slice(data: &Page, index: usize, size: usize) -> Page {
    let start = index.saturating_mul(size).min(data.rows.len());
    Page {
        start,
        rows: data.rows[start..start.saturating_add(size).min(data.rows.len())].to_vec(),
    }
}
pub(super) fn markers<'a>(page: &Page, rows: &'a [RowMarker]) -> Option<&'a [RowMarker]> {
    rows.get(page.start..page.start.checked_add(page.rows.len())?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn floating_paging_uses_no_layout_space_and_last_rows_can_scroll_clear() {
        for dock in [Dock::Left, Dock::Center, Dock::Right] {
            let mut overlay = dock.overlay(div).unwrap();
            assert_eq!(overlay.style().position, Some(gpui_kit::Position::Absolute));
            for row_height in [GRID_ROW, RECORD_ROW] {
                let tail = dock.scroll_tail(row_height);
                assert!(row_height * tail >= FLOATING_HEIGHT + FLOATING_INSET);
                assert!(row_height * (tail - 1) < FLOATING_HEIGHT + FLOATING_INSET);
            }
        }
        assert!(Dock::Toolbar.overlay(div).is_none());
        assert_eq!(Dock::Toolbar.scroll_tail(GRID_ROW), 0);
    }

    #[core::prelude::v1::test]
    fn short_last_page_keeps_the_sorted_slots_and_excludes_other_rows() {
        let slots: Vec<_> = (0..13).rev().map(|slot| (slot, None)).collect();
        let data = Page::from_rows(
            0,
            slots
                .iter()
                .map(|(i, _)| vec![Some(i.to_string().into())])
                .collect(),
        );
        let page = slice(&data, 1, 10);
        assert_eq!(page.rows[0][0].as_deref(), Some("2"));
        assert_eq!(
            markers(&page, &slots).unwrap(),
            &[(2, None), (1, None), (0, None)]
        );
        assert!(markers(&page, &slots[..10]).is_none());
        assert!(slice(&data, 2, 10).rows.is_empty());
    }
}
