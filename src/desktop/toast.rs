use super::{chrome::icon_button, theme::toast_surface};
use gpui_kit::{
    assets::IconName,
    base::{
        Root, RootPlugin, Toast, ToastManager, ToastMotion, ToastOptions, ToastTransitionStatus,
    },
    component::{ActiveTheme, Icon, Theme, label::Label},
    *,
};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const SLOT_COUNT: usize = 3;
const MAX_PENDING: usize = 7;
const AUTO_HIDE: Duration = Duration::from_secs(5);
const CLOCK_INTERVAL: Duration = Duration::from_millis(40);
const INSET: Pixels = px(12.);
const CARD_HEIGHT: Pixels = px(72.);
const CARD_GAP: Pixels = px(8.);
const MAX_WIDTH: Pixels = px(360.);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Severity {
    Info,
    Success,
    Warning,
    Error,
}

impl Severity {
    fn appearance(self, theme: &Theme) -> (&'static str, IconName, Hsla) {
        match self {
            Self::Info => ("Info", IconName::Info, theme.info),
            Self::Success => ("Success", IconName::CircleCheck, theme.success),
            Self::Warning => ("Warning", IconName::TriangleAlert, theme.warning),
            Self::Error => ("Error", IconName::CircleX, theme.danger),
        }
    }
}

pub(super) struct ToastMessage {
    severity: Severity,
    text: SharedString,
    autohide: bool,
}

impl ToastMessage {
    fn new(severity: Severity, text: impl Into<SharedString>) -> Self {
        Self {
            severity,
            text: text.into(),
            autohide: true,
        }
    }

    pub(super) fn info(text: impl Into<SharedString>) -> Self {
        Self::new(Severity::Info, text)
    }

    pub(super) fn success(text: impl Into<SharedString>) -> Self {
        Self::new(Severity::Success, text)
    }

    pub(super) fn warning(text: impl Into<SharedString>) -> Self {
        Self::new(Severity::Warning, text)
    }

    pub(super) fn error(text: impl Into<SharedString>) -> Self {
        Self::new(Severity::Error, text)
    }

    #[cfg(any(target_os = "macos", test))]
    pub(super) fn persistent(mut self) -> Self {
        self.autohide = false;
        self
    }
}

pub(super) trait ToastWindowExt {
    fn show_toast(&mut self, message: ToastMessage, cx: &mut App);
}

impl ToastWindowExt for Window {
    fn show_toast(&mut self, message: ToastMessage, cx: &mut App) {
        let Some(root) = self.root::<Root>().flatten() else {
            return;
        };
        let Some(toasts) = root.read(cx).plugin::<ToastLayer>() else {
            return;
        };
        toasts.update(cx, |layer, cx| {
            layer.queue.push(message, cx.background_executor().now());
            layer.start_clock(self, cx);
            cx.notify();
        });
    }
}

pub(super) fn init(cx: &mut App) {
    Root::register_plugin(cx, |_, cx| ToastLayer {
        queue: ToastQueue::new(),
        focus: std::array::from_fn(|_| cx.focus_handle()),
        clock_running: false,
    });
}

struct VisibleToast {
    slot: usize,
    message: ToastMessage,
}

struct ToastQueue {
    visible: ToastManager<usize, VisibleToast>,
    pending: VecDeque<ToastMessage>,
    next_id: usize,
}

impl ToastQueue {
    fn new() -> Self {
        Self {
            visible: ToastManager::new(ToastMotion {
                duration: Duration::ZERO,
                exit_duration: Duration::ZERO,
                ..ToastMotion::default()
            }),
            pending: VecDeque::new(),
            next_id: 0,
        }
    }

    fn push(&mut self, message: ToastMessage, now: Instant) {
        if self.pending.len() == MAX_PENDING {
            self.pending.pop_front();
        }
        self.pending.push_back(message);
        self.fill_slots(now);
    }

    fn fill_slots(&mut self, now: Instant) {
        for slot in 0..SLOT_COUNT {
            if self.visible.iter().any(|(_, toast, _)| toast.slot == slot) {
                continue;
            }
            let Some(message) = self.pending.pop_front() else {
                break;
            };
            let options = ToastOptions {
                timeout: message.autohide.then_some(AUTO_HIDE),
            };
            self.next_id += 1;
            self.visible
                .push(self.next_id, VisibleToast { slot, message }, options, now);
        }
    }

    fn dismiss(&mut self, id: usize, now: Instant) -> bool {
        if !self.visible.dismiss(&id, now) {
            return false;
        }
        self.visible.advance(now, true);
        self.fill_slots(now);
        true
    }
}

fn bottom_inset() -> Pixels {
    super::workbench::FOOTER_HEIGHT + INSET
}

fn toast_bounds(viewport: Size<Pixels>, slot: usize) -> Bounds<Pixels> {
    let width = (viewport.width - INSET * 2.).clamp(px(0.), MAX_WIDTH);
    let top = (viewport.height - bottom_inset() - CARD_HEIGHT - (CARD_HEIGHT + CARD_GAP) * slot)
        .max(px(0.));
    Bounds::new(
        point(viewport.width - INSET - width, top),
        size(width, CARD_HEIGHT),
    )
}

struct ToastLayer {
    queue: ToastQueue,
    focus: [FocusHandle; SLOT_COUNT],
    clock_running: bool,
}

impl ToastLayer {
    fn dismiss(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.queue.dismiss(id, cx.background_executor().now()) {
            self.start_clock(window, cx);
            cx.notify();
        }
    }

    fn start_clock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clock_running {
            return;
        }
        self.clock_running = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(CLOCK_INTERVAL).await;
                let running = this.update_in(cx, |layer, window, cx| layer.advance(window, cx));
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let paused = window.is_window_active()
            && self.queue.visible.iter().any(|(_, toast, phase)| {
                phase != ToastTransitionStatus::Ending
                    && (self.focus[toast.slot].contains_focused(window, cx)
                        || toast_bounds(window.viewport_size(), toast.slot)
                            .contains(&window.mouse_position()))
            });
        let now = cx.background_executor().now();
        let update = self.queue.visible.advance(now, paused);
        if !update.removed.is_empty() {
            self.queue.fill_slots(now);
        }
        if update.changed {
            cx.notify();
        }
        self.clock_running = self.queue.visible.iter().any(|(_, toast, phase)| {
            phase != ToastTransitionStatus::Present || toast.message.autohide
        });
        self.clock_running
    }
}

impl RootPlugin for ToastLayer {
    fn has_open_layers(&self, _: &App) -> bool {
        !self.queue.visible.is_empty()
    }
}

impl Render for ToastLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let viewport = window.viewport_size();
        div().children(self.queue.visible.iter().map(|(&id, toast, _)| {
            let (label, icon, accent) = toast.message.severity.appearance(theme);
            let bounds = toast_bounds(viewport, toast.slot);
            let surface = toast_surface(theme.popover, accent, theme.mode.is_dark());
            Toast::new(("toast", id))
                .transition_status(ToastTransitionStatus::Present)
                .aria_label(label)
                .track_focus(&self.focus[toast.slot])
                .tab_stop(false)
                .occlude()
                .absolute()
                .top(bounds.origin.y)
                .left(bounds.origin.x)
                .w(bounds.size.width)
                .h(bounds.size.height)
                .rounded(px(9.))
                .border_1()
                .border_color(theme.border.blend(accent.alpha(0.22)))
                .shadow_md()
                .bg(surface)
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .font_family(theme.font_family.clone())
                .child(
                    div()
                        .size(px(28.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .bg(accent.alpha(0.12))
                        .child(Icon::new(icon).size(px(16.)).text_color(accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(13.))
                                .line_height(px(16.))
                                .text_color(accent)
                                .child(label),
                        )
                        .child(
                            div()
                                .id(("toast-message", id))
                                .mt(px(2.))
                                .max_h(px(34.))
                                .overflow_y_scroll()
                                .child(
                                    Label::new(toast.message.text.clone())
                                        .text_size(px(13.))
                                        .line_height(px(17.))
                                        .text_color(theme.foreground),
                                ),
                        ),
                )
                .child(
                    icon_button("dismiss-toast", IconName::Close, "Dismiss notification")
                        .size(px(24.))
                        .flex_shrink_0()
                        .on_click(
                            cx.listener(move |layer, _, window, cx| layer.dismiss(id, window, cx)),
                        ),
                )
                .on_aux_click(cx.listener(move |layer, event: &ClickEvent, window, cx| {
                    if event.is_middle_click() {
                        layer.dismiss(id, window, cx);
                    }
                }))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{AUTO_HIDE, ToastMessage, ToastQueue, toast_bounds};
    use gpui_kit::{px, size};
    use std::time::Instant;

    #[test]
    fn notifications_stack_above_the_footer_and_fit_narrow_windows() {
        for width in [300., 1280.] {
            let viewport = size(px(width), px(640.));
            let mut bottom = viewport.height - super::bottom_inset();
            for slot in 0..super::SLOT_COUNT {
                let card = toast_bounds(viewport, slot);
                assert_eq!(card.bottom(), bottom);
                assert_eq!(card.right(), viewport.width - super::INSET);
                assert!(card.left() >= super::INSET);
                bottom = card.top() - super::CARD_GAP;
            }
        }
    }

    #[test]
    fn dismissing_a_toast_frees_its_slot_immediately_and_keeps_other_cards_in_place() {
        let start = Instant::now();
        let mut queue = ToastQueue::new();
        for text in ["First", "Second", "Third", "Queued"] {
            queue.push(ToastMessage::info(text), start);
        }
        assert_eq!(queue.pending.len(), 1);
        let viewport = size(px(850.), px(600.));
        let second_position = toast_bounds(viewport, queue.visible.get(&2).unwrap().slot);
        assert!(queue.dismiss(1, start));
        assert!(queue.visible.get(&1).is_none());

        assert_eq!(
            toast_bounds(viewport, queue.visible.get(&2).unwrap().slot),
            second_position
        );
        assert_eq!(queue.visible.get(&4).unwrap().slot, 0);
    }

    #[test]
    fn auto_hide_pauses_while_reading_and_preserves_persistent_messages() {
        let start = Instant::now();
        let mut queue = ToastQueue::new();
        queue.push(ToastMessage::error("Automatic"), start);
        queue.push(ToastMessage::info("Persistent").persistent(), start);
        assert_eq!(queue.visible.advance(start, false).presented, vec![1, 2]);
        let after_pause = start + AUTO_HIDE;
        assert!(queue.visible.advance(after_pause, true).ending.is_empty());
        let end = after_pause + AUTO_HIDE;
        let update = queue.visible.advance(end, false);
        assert_eq!(update.ending, vec![1]);
        assert_eq!(update.removed[0].0, 1);
        assert!(queue.visible.get(&2).is_some());
        assert_eq!(queue.visible.len(), 1);
    }
}
