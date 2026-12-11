mod mongo;
mod redis;

pub(super) use mongo::MongoBrowser;
pub(super) use redis::RedisBrowser;

use crate::desktop::{
    chrome::{CONTROL_HEIGHT, UI_TEXT},
    live_catalog::read::{ReadIssue, ReadJob},
    workbench::pane,
};
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    label::Label,
};
use gpui_kit::*;

enum State<T> {
    Idle,
    Loading { _task: Task<()> },
    Ready(T),
    Failed(ReadIssue),
    Canceled,
}

struct Request<T> {
    ticket: u64,
    state: State<T>,
}

impl<T> Default for Request<T> {
    fn default() -> Self {
        Self {
            ticket: 0,
            state: State::Idle,
        }
    }
}

impl<T: Send + 'static> Request<T> {
    fn start<V: 'static>(
        &mut self,
        job: Result<ReadJob<T>, ReadIssue>,
        field: fn(&mut V) -> &mut Self,
        window: &Window,
        cx: &mut Context<V>,
    ) {
        self.ticket = self.ticket.wrapping_add(1);
        let ticket = self.ticket;
        self.state = match job {
            Err(issue) => State::Failed(issue),
            Ok(job) => State::Loading {
                _task: cx.spawn_in(window, async move |view, cx| {
                    let result = job.finish().await;
                    let _ = view.update_in(cx, |view, _, cx| {
                        let request = field(view);
                        if request.ticket == ticket {
                            request.state = result.map_or_else(State::Failed, State::Ready);
                            cx.notify();
                        }
                    });
                }),
            },
        };
        cx.notify();
    }

    fn replace(&mut self, state: State<T>) {
        self.ticket = self.ticket.wrapping_add(1);
        self.state = state;
    }

    fn loading(&self) -> bool {
        matches!(self.state, State::Loading { .. })
    }

    fn ready(&self) -> Option<&T> {
        if let State::Ready(value) = &self.state {
            Some(value)
        } else {
            None
        }
    }
}

fn control(id: &'static str, label: &'static str) -> Button {
    Button::new(id)
        .small()
        .outline()
        .h(px(CONTROL_HEIGHT))
        .label(label)
}

fn search_field(input: &Entity<InputState>, label: &'static str) -> Input {
    Input::new(input).h(px(CONTROL_HEIGHT)).aria_label(label)
}

fn message(text: &'static str, cx: &App) -> Div {
    pane()
        .px_3()
        .py_2()
        .child(Label::new(text).text_color(cx.theme().muted_foreground))
}

fn error(issue: ReadIssue, cx: &App) -> Stateful<Div> {
    pane()
        .id("browse-error")
        .role(Role::Alert)
        .px_3()
        .py_2()
        .child(Label::new(issue.message()).text_color(cx.theme().danger))
}

fn code_preview(value: &str, cx: &App) -> Div {
    div()
        .min_w_0()
        .text_size(px(UI_TEXT))
        .font_family(cx.theme().mono_font_family.clone())
        .child(Label::new(value.to_owned()))
}
