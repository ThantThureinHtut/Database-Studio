use crate::desktop::chrome::command;
use crate::desktop::{
    demo::{ConversionError, conversion_route, query::MAX_QUERY_BYTES, translate},
    profile::Engine,
};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::{
    ActiveTheme, Disableable, IndexPath, Sizable,
    button::ButtonVariants,
    checkbox::Checkbox,
    input::{Editor, EditorState, InputEvent},
    label::Label,
    select::{Select, SelectState},
};
use gpui_kit::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Route {
    from: Engine,
    to: Engine,
}

impl Route {
    fn problem(self) -> Option<&'static str> {
        if self.from == Engine::Redis || self.to == Engine::Redis {
            return Some("Redis conversion routes are unsupported.");
        }
        conversion_route(self.from, self.to)
            .err()
            .map(|error| error.message())
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Request {
    route: Route,
    source: SharedString,
}

struct Preview {
    request: Request,
    result: Result<String, ConversionError>,
}

#[derive(Default)]
struct PreviewState {
    mapping: Option<Request>,
    preview: Option<Preview>,
    copied: bool,
}

impl PreviewState {
    fn confirmed(&self, request: &Request) -> bool {
        self.mapping.as_ref() == Some(request)
    }

    fn confirm(&mut self, request: Option<Request>) {
        self.mapping = request;
        self.preview = None;
        self.copied = false;
    }

    fn translate(&mut self, request: Request) {
        let result = translate(
            request.source.as_ref(),
            request.route.from,
            request.route.to,
            self.confirmed(&request),
        );
        self.preview = Some(Preview { request, result });
        self.copied = false;
    }

    fn result(&self, request: &Request) -> Option<&Result<String, ConversionError>> {
        self.preview
            .as_ref()
            .filter(|preview| preview.request == *request)
            .map(|preview| &preview.result)
    }

    fn copy_text(&self, request: &Request) -> Option<&str> {
        self.result(request)?.as_ref().ok().map(String::as_str)
    }
}

type DialectMenu = Entity<SelectState<Vec<Engine>>>;

pub struct Converter {
    source: Entity<EditorState>,
    output: Entity<EditorState>,
    from: DialectMenu,
    to: DialectMenu,
    route: Route,
    state: PreviewState,
    _subscriptions: [Subscription; 3],
}

impl Converter {
    pub fn new(engine: Engine, text: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let route = Route {
            from: engine,
            to: if engine == Engine::Mysql {
                Engine::SqlServer
            } else {
                Engine::Mysql
            },
        };
        let source = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(true)
                .default_value(text)
        });
        let output = cx.new(|cx| EditorState::new(window, cx).line_number(true));
        let from = Self::menu(route.from, window, cx);
        let to = Self::menu(route.to, window, cx);
        let subscriptions = [
            cx.subscribe_in(
                &source,
                window,
                |view, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        view.reset(window, cx);
                    }
                },
            ),
            cx.observe_in(&from, window, |view, _, window, cx| {
                view.route_changed(window, cx)
            }),
            cx.observe_in(&to, window, |view, _, window, cx| {
                view.route_changed(window, cx)
            }),
        ];
        Self {
            source,
            output,
            from,
            to,
            route,
            state: PreviewState::default(),
            _subscriptions: subscriptions,
        }
    }

    fn menu(engine: Engine, window: &mut Window, cx: &mut Context<Self>) -> DialectMenu {
        cx.new(|cx| {
            SelectState::new(
                Engine::ALL.to_vec(),
                Some(IndexPath::default().row(engine as usize)),
                window,
                cx,
            )
        })
    }

    pub fn entry_focus(&self, cx: &App) -> FocusHandle {
        self.source.read(cx).focus_handle(cx)
    }

    fn selected(menu: &DialectMenu, cx: &App) -> Option<Engine> {
        menu.read(cx).selected_value().copied()
    }

    fn read_route(&self, cx: &App) -> Route {
        Route {
            from: Self::selected(&self.from, cx).unwrap_or(self.route.from),
            to: Self::selected(&self.to, cx).unwrap_or(self.route.to),
        }
    }

    fn route_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let route = self.read_route(cx);
        if self.route != route {
            self.route = route;
            self.reset(window, cx);
        }
    }

    fn request(&self, cx: &App) -> Option<Request> {
        let source = self.source.read(cx);
        (source.text().len() <= MAX_QUERY_BYTES).then(|| Request {
            route: self.read_route(cx),
            source: source.value(),
        })
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state = PreviewState::default();
        self.clear_output(window, cx);
    }

    fn clear_output(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.output
            .update(cx, |editor, cx| editor.set_value("", window, cx));
        cx.notify();
    }

    fn mapping(&mut self, checked: bool, window: &mut Window, cx: &mut Context<Self>) {
        let confirmation = self.request(cx).filter(|request| {
            checked && request.route.to == Engine::Mongo && request.route.problem().is_none()
        });
        self.state.confirm(confirmation);
        self.clear_output(window, cx);
    }

    fn preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.request(cx) else {
            return;
        };
        if request.route.problem().is_some() || request.source.trim().is_empty() {
            return;
        }
        self.state.translate(request.clone());
        let output = self.state.copy_text(&request).unwrap_or_default();
        self.output
            .update(cx, |editor, cx| editor.set_value(output, window, cx));
        cx.notify();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.request(cx) else {
            return;
        };
        let Some(output) = self.state.copy_text(&request) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(output.to_owned()));
        self.state.copied = true;
        cx.notify();
    }

    fn dialect(label: &'static str, menu: &DialectMenu) -> Div {
        column()
            .flex_1()
            .flex_basis(px(170.))
            .gap_1()
            .child(Label::new(label))
            .child(Select::new(menu).small().accessibility_label(label))
    }

    fn source_pane(&self, route: Route, height: Pixels) -> Div {
        column()
            .flex_grow(1.)
            .flex_basis(px(300.))
            .gap_2()
            .child(
                div()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .child(Label::new("Source query").font_weight(FontWeight::SEMIBOLD)),
            )
            .child(
                div().h(height).overflow_hidden().child(
                    Editor::new(&self.source)
                        .size_full()
                        .aria_label(format!("{} source query", route.from.name())),
                ),
            )
    }

    fn output_pane(
        &self,
        route: Route,
        result: Option<&Result<String, ConversionError>>,
        height: Pixels,
        cx: &Context<Self>,
    ) -> Div {
        let has_output = result.is_some_and(Result::is_ok);
        let language = if route.to == Engine::Mongo {
            "mongosh"
        } else {
            route.to.name()
        };
        let output = if has_output {
            div().h(height).overflow_hidden().child(
                Editor::new(&self.output)
                    .size_full()
                    .readonly(true)
                    .aria_label(format!(
                        "{} translation preview, read only",
                        route.to.name()
                    )),
            )
        } else {
            let message = match result {
                Some(Err(error)) => error.message(),
                _ => "Preview output appears here.",
            };
            div()
                .h(height)
                .p_3()
                .border_1()
                .border_color(cx.theme().border)
                .rounded_md()
                .bg(cx.theme().muted)
                .child(Label::new(message).text_color(if result.is_some() {
                    cx.theme().danger
                } else {
                    cx.theme().muted_foreground
                }))
        };
        column()
            .flex_grow(1.)
            .flex_basis(px(300.))
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .min_h(px(28.))
                    .child(
                        Label::new(format!("Preview · {language}"))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children(
                                (has_output && self.state.copied)
                                    .then(|| Label::new("Copied").text_size(px(11.))),
                            )
                            .child(
                                command("copy-translation", Glyph::Copy, "Copy output")
                                    .outline()
                                    .disabled(!has_output)
                                    .on_click(cx.listener(|view, _, _, cx| view.copy(cx))),
                            ),
                    ),
            )
            .child(output)
    }
}

impl Render for Converter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let route = self.read_route(cx);
        let request = self.request(cx);
        let result = request
            .as_ref()
            .and_then(|request| self.state.result(request));
        let problem = route.problem().or_else(|| {
            request
                .is_none()
                .then_some("The preview limit is 4 KiB of source text.")
        });
        let can_preview = problem.is_none()
            && request
                .as_ref()
                .is_some_and(|request| !request.source.trim().is_empty());
        let confirmed = request
            .as_ref()
            .is_some_and(|request| self.state.confirmed(request));
        let height = (window.viewport_size().height * 0.32).clamp(px(132.), px(260.));

        column().gap_3()
            .child(div().flex().flex_wrap().items_end().gap_2()
                .child(Self::dialect("Source dialect", &self.from))
                .child(Self::dialect("Target dialect", &self.to))
                .child(command("preview-translation", Glyph::ArrowLeftRight, "Preview translation").primary()
                    .disabled(!can_preview).on_click(cx.listener(|view, _, window, cx| view.preview(window, cx)))))
            .children(problem.map(|message| Label::new(message).text_color(cx.theme().danger)))
            .children((route.to == Engine::Mongo && route.problem().is_none()).then(|| {
                Checkbox::new("confirm-mapping").small()
                    .label("Confirm the collection and field names match")
                    .checked(confirmed)
                    .on_change(cx.listener(|view, checked: &bool, window, cx| view.mapping(*checked, window, cx)))
            }))
            .child(div().flex().flex_wrap().gap_3()
                .child(self.source_pane(route, height))
                .child(self.output_pane(route, result, height, cx)))
            .child(column().gap_1().text_size(px(12.)).text_color(cx.theme().muted_foreground)
                .child(Label::new("Supports one SELECT from one table with a column list or *, and an optional TOP or LIMIT. MongoDB needs named fields."))
                .child(Label::new("Unsupported shapes include joins, filters, aliases, sorting, aggregates, offsets, scripts, and writes."))
                .children(result.is_some_and(Result::is_ok).then(|| {
                    Label::new("A limit without ordering can return different rows on the target.")
                })))
    }
}

fn column() -> Div {
    div().flex().flex_col().min_w_0()
}

#[cfg(test)]
mod tests {
    use super::{ConversionError, Engine, PreviewState, Request, Route};

    fn request(from: Engine, to: Engine, source: &str) -> Request {
        Request {
            route: Route { from, to },
            source: source.to_owned().into(),
        }
    }

    #[test]
    fn previews_requested_sql_routes_without_replacing_source() {
        let postgres = request(
            Engine::Postgres,
            Engine::SqlServer,
            "SELECT name FROM customers LIMIT 5;",
        );
        let sql_server = request(
            Engine::SqlServer,
            Engine::Mysql,
            "SELECT TOP (5) [name] FROM [customers];",
        );
        let mut state = PreviewState::default();
        state.translate(postgres.clone());
        assert_eq!(
            state.copy_text(&postgres),
            Some("SELECT TOP (5) [name] FROM [customers];")
        );
        assert_eq!(state.copy_text(&sql_server), None);
        state.translate(sql_server.clone());
        assert_eq!(
            state.copy_text(&sql_server),
            Some("SELECT `name` FROM `customers` LIMIT 5;")
        );
        assert_eq!(
            sql_server.source.as_ref(),
            "SELECT TOP (5) [name] FROM [customers];"
        );
        assert_eq!(state.copy_text(&postgres), None);
    }

    #[test]
    fn mongo_mapping_and_output_only_apply_to_the_reviewed_source_and_route() {
        let original = request(
            Engine::Postgres,
            Engine::Mongo,
            "SELECT name FROM customers LIMIT 4;",
        );
        let edited = request(
            Engine::Postgres,
            Engine::Mongo,
            "SELECT email FROM customers LIMIT 4;",
        );
        let another_source = request(Engine::Mysql, Engine::Mongo, original.source.as_ref());
        let mut state = PreviewState::default();
        state.translate(original.clone());
        assert_eq!(
            state.result(&original),
            Some(&Err(ConversionError::ConfirmMapping))
        );
        assert_eq!(state.copy_text(&original), None);
        state.confirm(Some(original.clone()));
        state.translate(original.clone());
        assert_eq!(
            state.copy_text(&original),
            Some(r#"db.getCollection("customers").find({}, {"name": 1, "_id": 0}).limit(4);"#)
        );
        for changed in [&edited, &another_source] {
            assert!(!state.confirmed(changed));
            assert_eq!(state.copy_text(changed), None);
        }
        state.confirm(None);
        assert!(!state.confirmed(&original));
        assert_eq!(state.copy_text(&original), None);
    }

    #[test]
    fn redis_routes_and_unsupported_queries_have_no_copyable_output() {
        let mut state = PreviewState::default();
        for denied in [
            request(Engine::Redis, Engine::Postgres, "GET demo:greeting"),
            request(Engine::Postgres, Engine::Redis, "SELECT id FROM customers"),
        ] {
            assert_eq!(
                denied.route.problem(),
                Some("Redis conversion routes are unsupported.")
            );
            state.translate(denied.clone());
            assert_eq!(
                state.result(&denied),
                Some(&Err(ConversionError::UnsupportedRoute))
            );
            assert_eq!(state.copy_text(&denied), None);
        }
        let join = request(
            Engine::Postgres,
            Engine::SqlServer,
            "SELECT id FROM customers JOIN orders ON id = customer_id",
        );
        state.translate(join.clone());
        assert_eq!(
            state.result(&join),
            Some(&Err(ConversionError::UnsupportedQuery))
        );
        assert_eq!(state.copy_text(&join), None);
    }
}
