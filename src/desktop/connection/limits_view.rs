use super::ConnectionEditor;
use crate::desktop::driver_limits::{self, LimitSpec};
use crate::desktop::profile::Field;
use gpui_kit::base::actions::Confirm;
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    label::Label,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl ConnectionEditor {
    pub(super) fn limits_content(&self, compact: bool, cx: &Context<Self>) -> Div {
        let specs = driver_limits::specs(self.draft.engine);
        Self::settings_group("Driver limits", cx)
            .child(
                Label::new("Limits for this offline demo profile.")
                    .text_size(px(12.))
                    .text_color(cx.theme().muted_foreground),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(6.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(cx.theme().border)
                    .when(!compact, |table| {
                        table.child(
                            columns(
                                ["Limit", "Effective", "Unit", "Source", "Range"]
                                    .map(str::to_owned),
                            )
                            .bg(cx.theme().table_head)
                            .text_size(px(12.))
                            .text_color(cx.theme().muted_foreground),
                        )
                    })
                    .children(specs.iter().enumerate().map(|(index, spec)| {
                        self.limit_row(spec, compact, !compact || index != 0, cx)
                    })),
            )
    }

    fn limit_row(
        &self,
        spec: &LimitSpec,
        compact: bool,
        separated: bool,
        cx: &Context<Self>,
    ) -> Div {
        let field = spec.field;
        let name = field.label();
        let raw = self.draft.value(field);
        let expanded = self.selected_limit == Some(field);
        let (effective, source) = if raw.is_empty() {
            (spec.default.to_string(), "Demo adapter")
        } else {
            (
                spec.parse(raw)
                    .map_or_else(|| "Invalid".into(), |value| value.to_string()),
                "Profile override",
            )
        };
        let range = format!("{}–{}", spec.min, spec.max);
        let accessibility = format!("{name}, {effective} {}, {source}, range {range}", spec.unit);
        let content = if compact {
            div()
                .flex()
                .flex_col()
                .w_full()
                .px_2()
                .py_1()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .flex_wrap()
                        .gap_x_2()
                        .child(name)
                        .child(format!("{effective} {}", spec.unit)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x_2()
                        .text_size(px(12.))
                        .text_color(cx.theme().muted_foreground)
                        .child(source)
                        .child(format!("Range {range}")),
                )
        } else {
            columns([
                name.into(),
                effective,
                spec.unit.into(),
                source.into(),
                range,
            ])
        };
        let button = Button::new(("limit-row", field as usize))
            .small()
            .ghost()
            .w_full()
            .h_auto()
            .min_h(px(28.))
            .px_0()
            .aria_expanded(expanded)
            .accessibility_label(accessibility)
            .child(content)
            .on_click(cx.listener(move |editor, _, _, cx| {
                editor.toggle_limit(field);
                cx.notify();
            }))
            .on_action(cx.listener(move |editor, _: &Confirm, _, cx| {
                cx.stop_propagation();
                editor.toggle_limit(field);
                cx.notify();
            }));
        div()
            .flex()
            .flex_col()
            .when(separated, |row| {
                row.border_t_1().border_color(cx.theme().border)
            })
            .child(button)
            .children(expanded.then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_2()
                    .py_2()
                    .child(Label::new(spec.description))
                    .child(
                        Label::new(format!(
                            "Demo adapter default is {} {}.",
                            spec.default, spec.unit
                        ))
                        .text_size(px(12.))
                        .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .items_start()
                            .child(div().w(px(240.)).max_w_full().child(self.field(field, cx)))
                            .child(
                                crate::desktop::dialog::action_button("reset-limit")
                                    .label("Reset")
                                    .accessibility_label("Reset to default")
                                    .disabled(raw.is_empty())
                                    .on_click(cx.listener(move |editor, _, window, cx| {
                                        editor.draft.set(field, String::new());
                                        editor.sync_input(field, window, cx);
                                        editor.invalidate(cx);
                                        editor.inputs[field as usize]
                                            .read(cx)
                                            .focus_handle(cx)
                                            .focus(window, cx);
                                    })),
                            ),
                    )
            }))
    }

    fn toggle_limit(&mut self, field: Field) {
        self.selected_limit = (self.selected_limit != Some(field)).then_some(field);
    }
}

fn columns(values: [String; 5]) -> Div {
    div().flex().items_center().w_full().px_3().py_1().children(
        values
            .into_iter()
            .zip([0.33, 0.17, 0.13, 0.22, 0.15])
            .map(|(value, width)| div().w(relative(width)).min_w_0().pr_1().child(value)),
    )
}
