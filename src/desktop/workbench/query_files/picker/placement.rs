use gpui_kit::{
    App, Bounds, Pixels, Point, Window,
    component::{ActiveTheme, window_paddings},
    point, px, size,
};

const PREFERRED_WIDTH: Pixels = px(664.);
const PREFERRED_HEIGHT: Pixels = px(442.);
const TITLE_CLEARANCE: Pixels = px(42.);
const START_TOP: Pixels = px(54.);

pub(super) struct Placement {
    pub bounds: Bounds<Pixels>,
    pub top: Pixels,
    pub horizontal_shift: Pixels,
}

impl Placement {
    pub fn for_window(window: &Window, cx: &App, origin: Option<Point<Pixels>>) -> Self {
        let frame = window_paddings(window);
        let area = Bounds::new(
            point(frame.left, frame.top),
            window.viewport_size() - size(frame.left + frame.right, frame.top + frame.bottom),
        );
        Self::within(area, cx.theme().spacing_tokens().lg, origin)
    }

    fn within(area: Bounds<Pixels>, margin: Pixels, origin: Option<Point<Pixels>>) -> Self {
        let first_x = area.left() + margin;
        let first_y = area.top() + TITLE_CLEARANCE.max(margin);
        let right = area.right() - margin;
        let bottom = area.bottom() - margin;
        let width = (right - first_x).clamp(px(0.), PREFERRED_WIDTH);
        let height = (bottom - first_y).clamp(px(0.), PREFERRED_HEIGHT);
        let centered_x = area.left() + (area.size.width - width) / 2.;
        let origin = origin.unwrap_or_else(|| point(centered_x, area.top() + START_TOP));
        let origin = point(
            origin.x.clamp(first_x, (right - width).max(first_x)),
            origin.y.clamp(first_y, (bottom - height).max(first_y)),
        );
        Self {
            bounds: Bounds::new(origin, size(width, height)),
            top: origin.y - area.top(),
            horizontal_shift: origin.x - centered_x,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_position_centers_the_panel_below_the_title_bar() {
        let area = Bounds::new(point(px(10.), px(10.)), size(px(1100.), px(680.)));
        let placement = Placement::within(area, px(12.), None);
        assert_eq!(placement.bounds.size, size(px(664.), px(442.)));
        assert_eq!(placement.bounds.center().x, area.center().x);
        assert_eq!(placement.bounds.top(), px(64.));
        assert_eq!(placement.horizontal_shift, px(0.));
    }

    #[test]
    fn dragging_stops_at_all_workbench_edges() {
        let area = Bounds::new(point(px(10.), px(10.)), size(px(1100.), px(680.)));
        let top_left = Placement::within(area, px(12.), Some(point(px(-300.), px(-300.))));
        assert_eq!(top_left.bounds.origin, point(px(22.), px(52.)));
        let bottom_right = Placement::within(area, px(12.), Some(point(px(1400.), px(900.))));
        assert_eq!(
            bottom_right.bounds.bottom_right(),
            point(px(1098.), px(678.))
        );
    }

    #[test]
    fn smaller_windows_fit_the_whole_panel_even_with_an_old_position() {
        let area = Bounds::new(point(px(0.), px(0.)), size(px(490.), px(250.)));
        let far = Some(point(px(600.), px(510.)));
        let placement = Placement::within(area, px(12.), far);
        assert_eq!(placement.bounds.origin, point(px(12.), px(42.)));
        assert_eq!(placement.bounds.bottom_right(), point(px(478.), px(238.)));
    }
}
