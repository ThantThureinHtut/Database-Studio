//! Renders outcomes reported by the originating view. This component does not run operations.

use super::{chrome::hover_hint, demo::seed, profile::Engine};
use gpui_kit::{
    component::{ActiveTheme, Icon, IconName, Sizable, label::Label},
    prelude::FluentBuilder,
    *,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Loading,
    Empty,
    Canceled,
    Denied,
    Stale,
    Conflict,
    NotApplied,
    #[allow(
        dead_code,
        reason = "The in-memory fixtures have no engine rollback response"
    )]
    RolledBack,
    Committed,
    #[allow(dead_code, reason = "The in-memory batch applies atomically")]
    Partial,
    Unknown,
    Failed,
    Complete,
}

#[derive(Debug, PartialEq, Eq)]
enum Tone {
    Info,
    Success,
    Warning,
    Error,
}

impl Tone {
    fn icon_and_color(&self, cx: &App) -> (IconName, Hsla) {
        let theme = cx.theme();
        match self {
            Self::Info => (IconName::Info, theme.info),
            Self::Success => (IconName::CircleCheck, theme.success),
            Self::Warning => (IconName::TriangleAlert, theme.warning),
            Self::Error => (IconName::CircleX, theme.danger),
        }
    }

    fn role(&self) -> Role {
        match self {
            Self::Warning | Self::Error => Role::Alert,
            Self::Info | Self::Success => Role::Status,
        }
    }
}

impl State {
    fn presentation(self) -> (&'static str, Tone) {
        use Tone::*;
        match self {
            Self::Loading => ("Loading", Info),
            Self::Empty => ("No results", Info),
            Self::Canceled => ("Canceled", Info),
            Self::Denied => ("Denied", Error),
            Self::Stale => ("Stale", Warning),
            Self::Conflict => ("Conflict", Warning),
            Self::NotApplied => ("Not applied", Warning),
            Self::RolledBack => ("Rolled back", Warning),
            Self::Committed => ("Committed", Success),
            Self::Partial => ("Partially applied", Warning),
            Self::Unknown => ("Outcome unknown", Warning),
            Self::Failed => ("Failed", Error),
            Self::Complete => ("Complete", Success),
        }
    }
}

/// Use an app-owned profile number and a known operation or fixture label.
/// Connection names, addresses, SQL, file paths and response payloads stay out of diagnostics.
#[derive(Clone, Copy)]
pub struct Target {
    profile: Option<usize>,
    engine: Engine,
    scope: &'static str,
}

impl Target {
    pub fn profile(index: usize, engine: Engine, scope: &'static str) -> Self {
        Self {
            profile: Some(index + 1),
            engine,
            scope,
        }
    }

    pub fn fixture(engine: Engine, scope: &'static str) -> Self {
        Self {
            profile: None,
            engine,
            scope,
        }
    }

    fn label(self) -> String {
        match self.profile {
            Some(number) => format!("Profile {number} · {} · {}", self.engine.name(), self.scope),
            None => format!("{} · {}", self.engine.name(), self.scope),
        }
    }
}

#[derive(Clone)]
pub struct Notice {
    state: State,
    target: Target,
    detail: Option<SharedString>,
}

impl Notice {
    pub fn new(state: State, target: Target) -> Self {
        Self {
            state,
            target,
            detail: None,
        }
    }

    pub fn detail(mut self, detail: &'static str) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn seed_error(target: Target, error: &seed::Error) -> Self {
        let state = if *error == seed::Error::Target {
            State::Denied
        } else {
            State::NotApplied
        };
        // Seed errors carry only fixture field names and bounded row numbers.
        Self {
            state,
            target,
            detail: Some(error.message().into()),
        }
    }

    pub fn render(
        self,
        id: impl Into<ElementId>,
        focus: Option<&FocusHandle>,
        cx: &App,
    ) -> Stateful<Div> {
        self.layout(id, focus, false, cx)
    }

    pub fn compact(self, id: impl Into<ElementId>, focus: &FocusHandle, cx: &App) -> Stateful<Div> {
        self.layout(id, Some(focus), true, cx)
    }

    pub fn inline(self, id: impl Into<ElementId>, focus: &FocusHandle, cx: &App) -> Stateful<Div> {
        let (title, tone) = self.state.presentation();
        let (icon, color) = tone.icon_and_color(cx);
        let detail = self.detail.unwrap_or_else(|| title.into());
        div()
            .id(id)
            .role(tone.role())
            .aria_label(format!("{}. {detail}", self.target.label()))
            .track_focus(focus)
            .tab_stop(true)
            .min_w_0()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .text_color(color)
            .focus_visible(|row| row.underline())
            .child(Icon::new(icon).size(px(14.)).flex_shrink_0())
            .child(Label::new(detail).text_size(px(12.)))
    }

    fn layout(
        self,
        id: impl Into<ElementId>,
        focus: Option<&FocusHandle>,
        compact: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let (title, tone) = self.state.presentation();
        let (icon, color) = tone.icon_and_color(cx);
        let target = self.target.label();
        let accessible = match &self.detail {
            Some(detail) => format!("{title}. {target}. {detail}"),
            None => format!("{title}. {target}"),
        };
        let row = div()
            .id(id)
            .role(tone.role())
            .aria_label(accessible.clone())
            .min_w_0()
            .flex()
            .gap_2()
            .text_size(px(12.))
            .text_color(theme.foreground)
            .border_1()
            .border_color(theme.sidebar)
            .when(!compact, |row| {
                row.w_full().items_start().bg(theme.sidebar).px_2().py_1()
            })
            .when(compact, |row| {
                row.flex_1()
                    .items_center()
                    .border_color(theme.sidebar)
                    .gap_1()
                    .px_1()
            })
            .when(compact && self.detail.is_some(), |row| {
                hover_hint(row, accessible, None)
            })
            .child(Icon::new(icon).small().flex_shrink_0().text_color(color))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .flex_wrap()
                            .gap_x_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(color)
                                    .when(compact, |label| label.truncate())
                                    .child(title),
                            )
                            .children(
                                (!compact)
                                    .then(|| Label::new(target).text_color(theme.muted_foreground)),
                            ),
                    )
                    .children(self.detail.filter(|_| !compact).map(Label::new)),
            );
        match focus {
            Some(focus) => row
                .track_focus(focus)
                .tab_stop(true)
                .focus_visible(|row| row.border_color(theme.ring)),
            None => row,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Engine, State, Target, Tone};

    #[test]
    fn terminal_outcomes_have_distinct_labels_and_tones() {
        assert_eq!(
            State::NotApplied.presentation(),
            ("Not applied", Tone::Warning)
        );
        assert_eq!(
            State::RolledBack.presentation(),
            ("Rolled back", Tone::Warning)
        );
        assert_eq!(
            State::Committed.presentation(),
            ("Committed", Tone::Success)
        );
        assert_eq!(
            State::Partial.presentation(),
            ("Partially applied", Tone::Warning)
        );
        assert_eq!(
            State::Unknown.presentation(),
            ("Outcome unknown", Tone::Warning)
        );
        assert_eq!(State::Denied.presentation().1, Tone::Error);
        assert_eq!(State::Conflict.presentation().1, Tone::Warning);
    }

    #[test]
    fn target_is_scoped_by_profile_without_connection_text() {
        let first = Target::profile(0, Engine::Postgres, "Query");
        let second = Target::profile(1, Engine::Postgres, "Query");
        assert_eq!(first.label(), "Profile 1 · PostgreSQL · Query");
        assert_eq!(second.label(), "Profile 2 · PostgreSQL · Query");
    }
}
