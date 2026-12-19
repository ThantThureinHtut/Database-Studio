use super::{Workbench, pane};
use gpui_kit::{
    base::{ElementExt, ResizeHandleState},
    component::{ActiveTheme, resizable::resize_handle},
    prelude::FluentBuilder,
    *,
};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, rc::Rc};

pub(super) const CHAT_WIDTH: Pixels = px(384.);
pub(super) fn workspace_width(width: Pixels, chat_open: bool) -> Pixels {
    if chat_open {
        (width - CHAT_WIDTH - INSET).max(px(0.))
    } else {
        width
    }
}
impl Workbench {
    pub(super) fn available_width(&self, window: &Window) -> Pixels {
        workspace_width(window.viewport_size().width, self.chat.is_some())
    }
    pub(super) fn chat_only(&self, window: &Window) -> bool {
        self.chat.is_some() && (self.chat_expanded || window.viewport_size().width < px(740.))
    }
}

pub(super) const INSET: Pixels = px(3.);
pub(super) const EXPLORER_GAP: Pixels = px(3.);
const EDITOR_GAP: Pixels = px(2.);
const OUTPUT_GAP: Pixels = px(3.);
const MIN_OUTPUT_HEIGHT: Pixels = px(104.);
const RESERVED_UPPER_HEIGHT: Pixels = px(238.);
pub(super) const DEFAULT_EXPLORER_WIDTH: Pixels = px(458.);
const MIN_EXPLORER_WIDTH: Pixels = px(184.);
const MIN_WORKSPACE_WIDTH: Pixels = px(280.);
pub(super) const DEFAULT_SPLIT: f32 = 0.5;

pub(super) fn explorer_width(requested: Pixels, viewport: Pixels) -> Pixels {
    let available = viewport - INSET * 2. - EXPLORER_GAP;
    let maximum = (available - MIN_WORKSPACE_WIDTH)
        .min(available * 0.80)
        .max(MIN_EXPLORER_WIDTH);
    requested.clamp(MIN_EXPLORER_WIDTH, maximum)
}

pub(super) fn split_fraction(requested: Pixels, extent: Pixels) -> f32 {
    if extent <= EDITOR_GAP {
        return DEFAULT_SPLIT;
    }
    let free = extent - EDITOR_GAP;
    let minimum = px(132.).min(free / 3.);
    let size = requested.clamp(minimum, free - minimum);
    f32::from(size) / f32::from(extent)
}

pub(super) fn output_height(requested: Option<Pixels>, viewport: Pixels) -> Pixels {
    let default = (viewport * 0.36).round().clamp(MIN_OUTPUT_HEIGHT, px(320.));
    let maximum = (viewport - RESERVED_UPPER_HEIGHT).max((viewport * 0.30).round());
    requested
        .unwrap_or(default)
        .clamp(MIN_OUTPUT_HEIGHT.min(maximum), maximum)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum OutputDock {
    #[default]
    Bottom,
    Left,
    Right,
}

impl OutputDock {
    fn axis(self) -> Axis {
        match self {
            Self::Bottom => Axis::Vertical,
            Self::Left | Self::Right => Axis::Horizontal,
        }
    }

    pub(super) fn for_width(self, width: Pixels) -> Self {
        if width < px(880.) { Self::Bottom } else { self }
    }
}

pub(super) fn output_width(requested: Option<Pixels>, viewport: Pixels) -> Pixels {
    let maximum = (viewport - px(550.)).max(px(300.));
    requested
        .unwrap_or((viewport * 0.36).round())
        .clamp(px(300.), maximum)
}

#[derive(Default)]
pub(super) struct OutputSize {
    height: Option<Pixels>,
    width: Option<Pixels>,
}

impl OutputSize {
    pub(super) fn width(&self, viewport_width: Pixels) -> Pixels {
        output_width(self.width, viewport_width)
    }

    pub(super) fn fit(&self, pane: Div, dock: OutputDock, viewport: Size<Pixels>) -> Div {
        match dock {
            OutputDock::Bottom => pane.h(output_height(self.height, viewport.height)),
            OutputDock::Left | OutputDock::Right => pane.h_full().w(self.width(viewport.width)),
        }
    }
}

pub(super) fn with_output(
    upper: impl IntoElement,
    output: Option<(Option<usize>, Div)>,
    dock: OutputDock,
    cx: &Context<Workbench>,
) -> Stateful<Div> {
    let stack = pane().id("output-layout").flex_1();
    let Some((profile, output)) = output else {
        return stack.child(upper);
    };
    let divider = Divider::new(ResizePane::Output { profile, dock });
    let output = pane().flex_shrink_0().child(output);
    let stack = stack.bg(cx.theme().muted);
    let layout = match dock {
        OutputDock::Bottom => stack
            .child(upper)
            .child(divider.gutter(cx))
            .child(output.px(INSET).pb(INSET)),
        OutputDock::Left => stack
            .flex_row()
            .child(output.pl(INSET).py(INSET))
            .child(divider.gutter(cx))
            .child(upper),
        OutputDock::Right => stack
            .flex_row()
            .child(upper)
            .child(divider.gutter(cx))
            .child(output.pr(INSET).py(INSET)),
    };
    divider.track(layout, cx)
}

pub(super) fn panel(color: Hsla, content: impl IntoElement, cx: &App) -> Div {
    let radius = px(10.);
    let surround = cx.theme().muted;
    pane()
        .relative()
        .rounded(radius)
        .border_1()
        .border_color(cx.theme().sidebar_border)
        .bg(color)
        .overflow_hidden()
        .child(content)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    // GPUI clips children to a rectangle. Cover the parts outside the round border.
                    let inner = (radius - px(1.))
                        .min(bounds.size.width / 2.)
                        .min(bounds.size.height / 2.);
                    for (corner, mirror_x, mirror_y) in [
                        (bounds.origin, 1., 1.),
                        (bounds.top_right(), -1., 1.),
                        (bounds.bottom_right(), -1., -1.),
                        (bounds.bottom_left(), 1., -1.),
                    ] {
                        let at = |x: f32, y: f32| {
                            corner + point(inner * (x * mirror_x), inner * (y * mirror_y))
                        };
                        // A cubic approximation of a quarter circle.
                        let control = 0.44771525_f32;
                        let mut path = PathBuilder::fill();
                        path.move_to(corner);
                        path.line_to(at(1., 0.));
                        path.cubic_bezier_to(at(0., 1.), at(control, 0.), at(0., control));
                        path.close();
                        if let Ok(path) = path.build() {
                            window.paint_path(path, surround);
                        }
                    }
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ResizePane {
    Explorer,
    Editors {
        profile: usize,
        axis: Axis,
    },
    Output {
        profile: Option<usize>,
        dock: OutputDock,
    },
}

impl ResizePane {
    fn axis(self) -> Axis {
        match self {
            Self::Explorer => Axis::Horizontal,
            Self::Editors { axis, .. } => axis,
            Self::Output { dock, .. } => dock.axis(),
        }
    }

    fn gap(self) -> Pixels {
        match self {
            Self::Explorer => EXPLORER_GAP,
            Self::Editors { .. } => EDITOR_GAP,
            Self::Output { .. } => OUTPUT_GAP,
        }
    }

    fn coordinate(self, point: Point<Pixels>) -> Pixels {
        match self.axis() {
            Axis::Horizontal => point.x,
            Axis::Vertical => point.y,
        }
    }
}

impl Render for ResizePane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub(super) struct Divider {
    target: ResizePane,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Divider {
    pub(super) fn new(target: ResizePane) -> Self {
        Self {
            target,
            bounds: Rc::default(),
        }
    }

    pub(super) fn track(&self, layout: Stateful<Div>, cx: &Context<Workbench>) -> Stateful<Div> {
        let target = self.target;
        let bounds = self.bounds.clone();
        layout
            .on_prepaint(move |frame, _, _| bounds.set(frame))
            .on_drag_move(cx.listener(
                move |view, event: &DragMoveEvent<ResizePane>, window, cx| {
                    if *event.drag(cx) == target {
                        view.resize_pane(target, event.bounds, event.event.position, window, cx);
                    }
                },
            ))
    }

    pub(super) fn gutter(&self, cx: &Context<Workbench>) -> impl IntoElement {
        let target = self.target;
        let axis = target.axis();
        let gap = target.gap();
        let editor = matches!(target, ResizePane::Editors { .. });
        let show_grip = !matches!(target, ResizePane::Explorer);
        let id = match target {
            ResizePane::Explorer => "explorer-divider",
            ResizePane::Editors { .. } => "editor-divider",
            ResizePane::Output { .. } => "output-divider",
        };
        let workbench = cx.weak_entity();
        let parent_bounds = self.bounds.clone();
        let gutter_bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let hit_bounds = gutter_bounds.clone();
        div()
            .id(match target {
                ResizePane::Explorer => "explorer-gap",
                ResizePane::Editors { .. } => "editor-gap",
                ResizePane::Output { .. } => "output-gap",
            })
            .on_prepaint(move |bounds, _, _| gutter_bounds.set(bounds))
            .relative()
            .flex_shrink_0()
            .when(editor, |gutter| gutter.bg(cx.theme().border))
            .map(|gutter| match axis {
                Axis::Horizontal => gutter.w(gap).h_full(),
                Axis::Vertical => gutter.h(gap).w_full(),
            })
            .child(
                div()
                    .absolute()
                    .map(|anchor| match axis {
                        Axis::Horizontal => anchor.top_0().left(gap / 2.).h_full().w_0(),
                        Axis::Vertical => anchor.left_0().top(gap / 2.).w_full().h_0(),
                    })
                    .child(
                        resize_handle(id, axis)
                            .with_appearance(Rc::new(move |handle, _, cx| {
                                if !show_grip || handle.state() == ResizeHandleState::Idle {
                                    return Some(div().into_any_element());
                                }
                                let grip = div()
                                    .flex_none()
                                    .rounded(px(2.))
                                    .bg(cx.theme().primary)
                                    .map(|grip| match handle.axis() {
                                        Axis::Horizontal => grip.w(px(2.)).h(px(38.)),
                                        Axis::Vertical => grip.h(px(2.)).w(px(38.)),
                                    });
                                Some(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size_full()
                                        .child(grip)
                                        .into_any_element(),
                                )
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |view, event: &MouseDownEvent, _, _| {
                                    let center = target.coordinate(hit_bounds.get().center());
                                    view.resize_grab = target.coordinate(event.position) - center;
                                }),
                            )
                            .on_click(cx.listener(move |view, event: &ClickEvent, _, cx| {
                                if event.click_count() == 2 {
                                    view.reset_pane_size(target, cx);
                                }
                            }))
                            .on_drag(target, move |target, _, window, cx| {
                                // Apply the threshold-crossing move too, even if it is the only move.
                                let _ = workbench.update(cx, |view, cx| {
                                    view.resize_pane(
                                        *target,
                                        parent_bounds.get(),
                                        window.mouse_position(),
                                        window,
                                        cx,
                                    );
                                });
                                cx.new(|_| *target)
                            }),
                    ),
            )
    }
}

impl Workbench {
    pub(super) fn output_size(&self, profile: Option<usize>) -> &OutputSize {
        profile.map_or(&self.unconnected_output_size, |index| {
            &self.profiles[index].output_size
        })
    }

    fn output_size_mut(&mut self, profile: Option<usize>) -> &mut OutputSize {
        match profile {
            Some(index) => &mut self.profiles[index].output_size,
            None => &mut self.unconnected_output_size,
        }
    }

    fn resize_pane(
        &mut self,
        target: ResizePane,
        bounds: Bounds<Pixels>,
        pointer: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let requested = target.coordinate(pointer)
            - target.coordinate(bounds.origin)
            - self.resize_grab
            - target.gap() / 2.;
        match target {
            ResizePane::Explorer => {
                self.explorer_width = explorer_width(
                    requested - INSET,
                    workspace_width(bounds.size.width, self.chat.is_some()),
                );
            }
            ResizePane::Editors { profile, axis } => {
                let Some(split) = self.profiles[profile]
                    .split
                    .as_mut()
                    .filter(|split| split.axis.layout_axis() == axis)
                else {
                    return;
                };
                let extent = match axis {
                    Axis::Horizontal => bounds.size.width,
                    Axis::Vertical => bounds.size.height,
                };
                split.fraction = split_fraction(requested, extent);
            }
            ResizePane::Output { profile, dock } => {
                let viewport = window.viewport_size();
                let detached = profile.is_some_and(|i| {
                    self.profiles[i]
                        .detached_tabs
                        .values()
                        .any(|h| h.window_id() == window.window_handle().window_id())
                });
                let output_viewport =
                    workspace_width(viewport.width, self.chat.is_some() && !detached);
                let size = self.output_size_mut(profile);
                match dock {
                    OutputDock::Bottom => {
                        let height = bounds.size.height - requested - target.gap() - INSET;
                        size.height = Some(output_height(Some(height), viewport.height));
                    }
                    OutputDock::Left | OutputDock::Right => {
                        let width = if dock == OutputDock::Left {
                            requested
                        } else {
                            bounds.size.width - requested - target.gap()
                        } - INSET;
                        size.width = Some(output_width(Some(width), output_viewport));
                    }
                }
            }
        }
        cx.notify();
    }

    pub(super) fn reset_pane_size(&mut self, target: ResizePane, cx: &mut Context<Self>) {
        match target {
            ResizePane::Explorer => self.explorer_width = DEFAULT_EXPLORER_WIDTH,
            ResizePane::Editors { profile, .. } => {
                if let Some(split) = &mut self.profiles[profile].split {
                    split.fraction = DEFAULT_SPLIT;
                }
            }
            ResizePane::Output { profile, dock } => {
                let size = self.output_size_mut(profile);
                match dock {
                    OutputDock::Bottom => size.height = None,
                    OutputDock::Left | OutputDock::Right => size.width = None,
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_EXPLORER_WIDTH, DEFAULT_SPLIT, EDITOR_GAP, OutputDock, explorer_width,
        output_height, output_width, split_fraction,
    };
    use gpui_kit::px;

    #[test]
    fn chat_reserves_its_gutter_before_sizing_sibling_panes() {
        let width = super::workspace_width;
        assert_eq!(width(px(1120.), false), px(1120.));
        assert!(super::super::narrow_shell(width(px(1000.), true)));
        let remaining = width(px(1120.), true);
        assert!(!super::super::narrow_shell(remaining));
        assert!(OutputDock::Right.for_width(remaining) == OutputDock::Bottom);
        assert!(OutputDock::Left.for_width(width(px(1400.), true)) == OutputDock::Left);
        assert!(remaining - explorer_width(px(750.), remaining) >= px(280.));
    }

    #[test]
    fn explorer_resizes_past_its_old_cap_and_keeps_a_workspace() {
        assert_eq!(explorer_width(px(90.), px(1120.)), px(184.));
        assert_eq!(explorer_width(px(650.), px(1120.)), px(650.));
        assert_eq!(explorer_width(px(1800.), px(1120.)), px(831.));
        assert_eq!(explorer_width(px(1800.), px(720.)), px(431.));
        assert_eq!(explorer_width(DEFAULT_EXPLORER_WIDTH, px(1400.)), px(458.));
    }

    #[test]
    fn editor_split_reserves_room_for_both_panes_and_the_gutter() {
        assert_eq!(split_fraction(px(-100.), px(500.)), 132. / 500.);
        assert_eq!(split_fraction(px(900.), px(500.)), 366. / 500.);
        assert_eq!(split_fraction(px(200.), px(500.)), 0.4);
        assert_eq!(split_fraction(px(100.), EDITOR_GAP), DEFAULT_SPLIT);
    }

    #[test]
    fn output_preserves_the_requested_height_when_the_window_has_room() {
        assert_eq!(output_height(None, px(440.)), px(158.));
        assert_eq!(output_height(None, px(720.)), px(259.));
        assert_eq!(output_height(None, px(1200.)), px(320.));
        assert_eq!(output_height(Some(px(380.)), px(720.)), px(380.));
        assert_eq!(output_height(Some(px(380.)), px(440.)), px(202.));
        assert_eq!(output_height(Some(px(20.)), px(720.)), px(104.));
        assert_eq!(output_height(Some(px(500.)), px(200.)), px(60.));
    }

    #[test]
    fn side_output_preserves_room_for_the_workbench() {
        assert!(OutputDock::Right.for_width(px(850.)) == OutputDock::Bottom);
        assert!(OutputDock::Left.for_width(px(1120.)) == OutputDock::Left);
        assert_eq!(output_width(Some(px(700.)), px(1120.)), px(570.));
        assert_eq!(output_width(Some(px(150.)), px(1120.)), px(300.));
    }
}
