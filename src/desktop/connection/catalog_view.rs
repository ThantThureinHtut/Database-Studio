use super::{ConnectionEditor, Section};
use crate::desktop::catalog::{self, GroupSelection, MAX_BRANCHES, PAGE_SIZE, Page};
use gpui_kit::base::actions::Confirm;
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    label::Label,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Duration;

#[derive(Default)]
struct BranchView {
    page: Option<Page>,
    pending: Option<(u64, Task<()>)>,
}

pub(super) struct CatalogView {
    search: Entity<InputState>,
    filter: String,
    expanded: [bool; MAX_BRANCHES],
    browse_expanded: [bool; MAX_BRANCHES],
    branches: [BranchView; MAX_BRANCHES],
    next_ticket: u64,
}

impl CatalogView {
    pub(super) fn new(
        window: &mut Window,
        cx: &mut Context<ConnectionEditor>,
    ) -> (Self, Subscription) {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Filter catalog")
                .validate(|value, _| value.len() <= 128)
        });
        let watch = cx.subscribe_in(&search, window, |editor, input, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                editor.set_catalog_filter(input.read(cx).value().trim().to_owned(), window, cx);
                cx.notify();
            }
        });
        (
            Self {
                search,
                filter: String::new(),
                expanded: [true, false],
                browse_expanded: [true, false],
                branches: Default::default(),
                next_ticket: 0,
            },
            watch,
        )
    }

    pub(super) fn cancel_pending(&mut self) {
        for branch in &mut self.branches {
            branch.pending = None;
        }
    }
}

impl ConnectionEditor {
    pub(super) fn reset_catalog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.catalog.search.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.catalog.filter.clear();
        self.catalog.expanded = [true, false];
        self.catalog.browse_expanded = self.catalog.expanded;
        self.refresh_catalog(window, cx);
    }

    pub(super) fn refresh_catalog(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.catalog.branches = Default::default();
        if self.section == Section::Catalog {
            self.load_expanded_catalog(window, cx);
        }
    }

    fn set_catalog_filter(&mut self, filter: String, window: &Window, cx: &mut Context<Self>) {
        if self.catalog.filter == filter {
            return;
        }
        self.catalog.filter = filter;
        if self.catalog.filter.is_empty() {
            self.catalog.expanded = self.catalog.browse_expanded;
        } else {
            let fixture = catalog::fixture(self.draft.engine);
            self.catalog.expanded = std::array::from_fn(|index| {
                fixture
                    .branches
                    .get(index)
                    .is_some_and(|branch| branch.has_matches(&self.catalog.filter))
            });
        }
        self.refresh_catalog(window, cx);
    }

    pub(super) fn load_expanded_catalog(&mut self, window: &Window, cx: &mut Context<Self>) {
        let fixture = catalog::fixture(self.draft.engine);
        for index in 0..fixture.branches.len() {
            let view = &self.catalog.branches[index];
            if self.catalog.expanded[index] && view.page.is_none() && view.pending.is_none() {
                self.load_catalog_page(index, 0, window, cx);
            }
        }
    }

    fn load_catalog_page(
        &mut self,
        index: usize,
        offset: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.catalog.branches[index].pending.is_some() {
            return;
        }
        let engine = self.draft.engine;
        let branch = &catalog::fixture(engine).branches[index];
        let filter = self.catalog.filter.clone();
        self.catalog.next_ticket += 1;
        let ticket = self.catalog.next_ticket;
        let timer = cx.background_executor().timer(Duration::from_millis(650));
        let task = cx.spawn_in(window, async move |editor, cx| {
            timer.await;
            let _ = editor.update_in(cx, |editor, _, cx| {
                let state = &mut editor.catalog.branches[index];
                if editor.draft.engine != engine
                    || state.pending.as_ref().map(|(id, _)| *id) != Some(ticket)
                {
                    return;
                }
                state.page = Some(branch.page(&filter, offset));
                state.pending = None;
                cx.notify();
            });
        });
        self.catalog.branches[index].pending = Some((ticket, task));
        cx.notify();
    }

    pub(super) fn catalog_content(&self, cx: &Context<Self>) -> Div {
        let fixture = catalog::fixture(self.draft.engine);
        let scope = self.draft.catalog_scope;
        let searching = !self.catalog.search.read(cx).value().is_empty();
        let matching: Vec<_> = fixture
            .branches
            .iter()
            .enumerate()
            .filter(|(_, branch)| branch.has_matches(&self.catalog.filter))
            .collect();

        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.catalog.search)
                                .h(px(super::CONTROL_HEIGHT))
                                .aria_label("Filter catalog")
                                .bg(cx.theme().secondary),
                        ),
                    )
                    .child(catalog_button(
                        crate::desktop::dialog::action_button("clear-catalog-filter")
                            .outline()
                            .label("Clear")
                            .accessibility_label("Clear catalog filter"),
                        searching,
                        cx,
                        |editor, window, cx| {
                            editor
                                .catalog
                                .search
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            editor.set_catalog_filter(String::new(), window, cx);
                            editor
                                .catalog
                                .search
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                            cx.notify();
                        },
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pb_1()
                    .child(Label::new(scope.summary(&fixture)).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        Label::new(
                            "Scope controls explorer visibility. Database permissions still apply.",
                        )
                        .text_size(px(12.))
                        .text_color(cx.theme().muted_foreground),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(6.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(cx.theme().border)
                    .children(matching.is_empty().then(|| {
                        div().p_3().child(Label::new(
                            "No catalog items match. Clear the filter to see all groups.",
                        ))
                    }))
                    .children(
                        matching
                            .into_iter()
                            .map(|(index, branch)| self.catalog_branch(index, branch, cx)),
                    ),
            )
    }

    fn catalog_branch(
        &self,
        index: usize,
        branch: &'static catalog::Branch,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let expanded = self.catalog.expanded[index];
        let scope = self.draft.catalog_scope;
        let selected = scope.group(index, branch);
        let state = &self.catalog.branches[index];
        div()
            .id(("catalog-branch", index))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .bg(cx.theme().table_head)
                    .child(catalog_button(
                        Button::new("expand")
                            .small()
                            .ghost()
                            .w(px(27.))
                            .label(if expanded { "▾" } else { "▸" })
                            .accessibility_label(format!(
                                "{} {}",
                                if expanded { "Collapse" } else { "Expand" },
                                branch.name
                            ))
                            .aria_expanded(expanded),
                        true,
                        cx,
                        move |editor, window, cx| {
                            editor.catalog.expanded[index] = !expanded;
                            if editor.catalog.filter.is_empty() {
                                editor.catalog.browse_expanded[index] = !expanded;
                            }
                            if expanded {
                                editor.catalog.branches[index].pending = None;
                            } else {
                                editor.load_expanded_catalog(window, cx);
                            }
                            cx.notify();
                        },
                    ))
                    .child(crate::desktop::chrome::hover_hint(
                        div().id("select-group-hint").child(
                            Checkbox::new("select-group")
                                .small()
                                .label(branch.name)
                                .accessibility_label(match selected {
                                    GroupSelection::Partial => {
                                        format!(
                                            "All items in {} across all pages, partly selected",
                                            branch.name
                                        )
                                    }
                                    _ => format!("All items in {} across all pages", branch.name),
                                })
                                .checked(selected == GroupSelection::All)
                                .indeterminate(selected == GroupSelection::Partial)
                                .on_change(cx.listener(move |editor, checked: &bool, _, cx| {
                                    editor
                                        .draft
                                        .catalog_scope
                                        .set_group(index, branch, *checked);
                                    editor.invalidate(cx);
                                })),
                        ),
                        "Select the whole group across all pages",
                        None,
                    )),
            )
            .when(expanded, |group| {
                group
                    .children(
                        state
                            .page
                            .iter()
                            .flat_map(|page| &page.rows)
                            .map(|&(leaf, name)| {
                                div().pl(px(38.)).pr_2().py_1().child(
                                    Checkbox::new(("catalog-leaf", leaf))
                                        .small()
                                        .child(
                                            Label::new(name)
                                                .font_family(cx.theme().mono_font_family.clone()),
                                        )
                                        .accessibility_label(format!("{name} in {}", branch.name))
                                        .checked(scope.includes(index, leaf))
                                        .on_change(cx.listener(
                                            move |editor, checked: &bool, _, cx| {
                                                editor
                                                    .draft
                                                    .catalog_scope
                                                    .set_leaf(index, branch, leaf, *checked);
                                                editor.invalidate(cx);
                                            },
                                        )),
                                )
                            }),
                    )
                    .children(
                        state
                            .page
                            .iter()
                            .filter(|page| page.total > PAGE_SIZE)
                            .map(|page| self.catalog_pager(index, branch.name, page, cx)),
                    )
                    .children(state.pending.is_some().then(|| {
                        div().pl(px(38.)).py_1().child(
                            Label::new(format!("Loading {}…", branch.name))
                                .text_size(px(12.))
                                .text_color(cx.theme().muted_foreground),
                        )
                    }))
            })
    }

    fn catalog_pager(
        &self,
        index: usize,
        name: &'static str,
        page: &Page,
        cx: &Context<Self>,
    ) -> Div {
        let previous = page.offset.saturating_sub(PAGE_SIZE);
        let next = page.offset + PAGE_SIZE;
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .pl(px(38.))
            .pr_2()
            .py_1()
            .child(
                Label::new(format!(
                    "{}–{} of {}",
                    page.offset + 1,
                    page.offset + page.rows.len(),
                    page.total
                ))
                .text_size(px(12.))
                .text_color(cx.theme().muted_foreground),
            )
            .child(catalog_button(
                Button::new("previous-page")
                    .small()
                    .ghost()
                    .label("Previous")
                    .accessibility_label(format!("Previous page in {name}")),
                page.offset > 0,
                cx,
                move |editor, window, cx| editor.load_catalog_page(index, previous, window, cx),
            ))
            .child(catalog_button(
                Button::new("next-page")
                    .small()
                    .ghost()
                    .label("Next")
                    .accessibility_label(format!("Next page in {name}")),
                next < page.total,
                cx,
                move |editor, window, cx| editor.load_catalog_page(index, next, window, cx),
            ))
    }
}

fn catalog_button(
    button: Button,
    enabled: bool,
    cx: &Context<ConnectionEditor>,
    run: impl Fn(&mut ConnectionEditor, &mut Window, &mut Context<ConnectionEditor>) + Clone + 'static,
) -> Button {
    if !enabled {
        return button.disabled(true);
    }
    let confirm = run.clone();
    // The dialog binds Return to Confirm before a button sees a raw key event.
    button
        .on_click(cx.listener(move |editor, _, window, cx| run(editor, window, cx)))
        .on_action(cx.listener(move |editor, _: &Confirm, window, cx| {
            cx.stop_propagation();
            confirm(editor, window, cx);
        }))
}
