use super::*;
use crate::desktop::{
    live_catalog::{
        Credentials, Object,
        read::{DOCUMENT_PAGE_SIZE, DocumentPage, MAX_DOCUMENT_PAGE},
    },
    profile::ProfileDraft,
    workbench::toolbar,
};
use gpui_kit::component::input::InputEvent;
use gpui_kit::prelude::FluentBuilder;
use std::sync::Arc;

pub(in crate::desktop::workbench::explorer::live) struct MongoBrowser {
    draft: ProfileDraft,
    auth: Arc<Credentials>,
    collection: Object,
    input: Entity<InputState>,
    applied_filter: String,
    page: u32,
    request: Request<DocumentPage>,
    scroll: ScrollHandle,
    _input_events: Subscription,
}

impl MongoBrowser {
    pub(in crate::desktop::workbench::explorer::live) fn new(
        draft: ProfileDraft,
        auth: Arc<Credentials>,
        collection: Object,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(r#"{"status":"ready"}"#)
                .validate(|text, _| text.len() <= 4096)
        });
        let _input_events = cx.subscribe_in(&input, window, |browser, _, event, window, cx| {
            if matches!(
                event,
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                }
            ) {
                browser.apply_filter(window, cx);
            }
        });
        let mut browser = Self {
            draft,
            auth,
            collection,
            input,
            applied_filter: String::new(),
            page: 0,
            request: Request::default(),
            scroll: ScrollHandle::new(),
            _input_events,
        };
        browser.load_page(0, window, cx);
        browser
    }

    fn apply_filter(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.applied_filter = self.input.read(cx).value().to_string();
        self.load_page(0, window, cx);
    }

    fn load_page(&mut self, page: u32, window: &Window, cx: &mut Context<Self>) {
        self.page = page;
        self.scroll.set_offset(point(px(0.), px(0.)));
        let job = ReadJob::documents(
            self.draft.clone(),
            self.auth.clone(),
            self.collection.clone(),
            &self.applied_filter,
            page,
        );
        self.request
            .start(job, |browser| &mut browser.request, window, cx);
    }

    fn documents(&self, cx: &Context<Self>) -> AnyElement {
        let page = match &self.request.state {
            State::Idle | State::Loading { .. } => {
                return message("Reading documents…", cx).into_any_element();
            }
            State::Canceled => {
                return message("Read canceled. Click Refresh to try again.", cx)
                    .into_any_element();
            }
            State::Failed(issue) => return error(*issue, cx).into_any_element(),
            State::Ready(page) if page.documents.is_empty() => {
                let caption = if self.applied_filter.trim().is_empty() {
                    "No documents on this page."
                } else {
                    "No documents match this filter on this page."
                };
                return message(caption, cx).into_any_element();
            }
            State::Ready(page) => page,
        };
        let theme = cx.theme();
        pane()
            .id("mongo-documents")
            .role(Role::List)
            .aria_label("Documents on this page")
            .flex_1()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .px_3()
            .py_2()
            .gap_2()
            .children(page.documents.iter().enumerate().map(|(offset, document)| {
                let number = self.page as usize * DOCUMENT_PAGE_SIZE + offset + 1;
                pane()
                    .id(("mongo-document", offset))
                    .role(Role::ListItem)
                    .border_1()
                    .border_color(theme.border)
                    .rounded_md()
                    .bg(theme.sidebar)
                    .flex_shrink_0()
                    .p_2()
                    .gap_1()
                    .child(
                        Label::new(format!("Document {number}"))
                            .text_size(px(12.))
                            .text_color(theme.muted_foreground),
                    )
                    .child(code_preview(document, cx))
            }))
            .into_any_element()
    }
}

impl Render for MongoBrowser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.page;
        let loading = self.request.loading();
        let result = self.request.ready();
        let has_more = result.is_some_and(|result| result.has_more);
        let mut caption = format!("Page {}", page + 1);
        if let Some(result) = result {
            let count = result.documents.len();
            let unit = if count == 1 { "document" } else { "documents" };
            caption.push_str(&format!(" · {count} {unit}"));
        }
        let theme = cx.theme();
        pane()
            .flex_1()
            .child(
                toolbar(cx)
                    .border_b_1()
                    .min_h(px(40.))
                    .child(Label::new("Filter (JSON)"))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(140.))
                            .child(search_field(&self.input, "Filter documents")),
                    )
                    .child(control("mongo-apply-filter", "Apply filter").on_click(
                        cx.listener(|browser, _, window, cx| browser.apply_filter(window, cx)),
                    ))
                    .child(if loading {
                        control("mongo-stop", "Stop").on_click(cx.listener(|browser, _, _, cx| {
                            browser.request.replace(State::Canceled);
                            cx.notify();
                        }))
                    } else {
                        control("mongo-refresh", "Refresh").on_click(cx.listener(
                            move |browser, _, window, cx| browser.load_page(page, window, cx),
                        ))
                    }),
            )
            .child(self.documents(cx))
            .child(
                toolbar(cx)
                    .border_t_1()
                    .child(Label::new(caption))
                    .child(div().flex_1())
                    .when(page == MAX_DOCUMENT_PAGE && has_more, |row| {
                        row.child(
                            Label::new("Page limit reached. Narrow your filter.")
                                .text_color(theme.muted_foreground),
                        )
                    })
                    .child(
                        control("mongo-previous", "Previous")
                            .disabled(page == 0 || loading)
                            .on_click(cx.listener(move |browser, _, window, cx| {
                                browser.load_page(page.saturating_sub(1), window, cx)
                            })),
                    )
                    .child(
                        control("mongo-next", "Next")
                            .disabled(!has_more || page == MAX_DOCUMENT_PAGE)
                            .on_click(cx.listener(move |browser, _, window, cx| {
                                browser.load_page(page + 1, window, cx)
                            })),
                    ),
            )
    }
}
