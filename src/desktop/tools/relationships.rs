use crate::desktop::chrome::command;
use crate::desktop::status::{Notice, State as Status, Target as StatusTarget};
use crate::desktop::{
    catalog,
    demo::relationships::{Direction, EDGES, Edge, Endpoint, Enforcement, Preview, TableId},
    profile::{Field, ProfileDraft},
};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    label::Label,
    menu::{DropdownMenu, PopupMenuItem},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

const DIAGRAM_WIDTH: f32 = 510.;
const DIAGRAM_HEIGHT: f32 = 322.;
const CARD_WIDTH: f32 = 154.;
const HEADER_HEIGHT: f32 = 28.;
const FIELD_HEIGHT: f32 = 22.;

struct Scope {
    label: SharedString,
    has_fixture: bool,
}

impl Scope {
    fn visible(profile: &ProfileDraft) -> Vec<Self> {
        let catalog = catalog::fixture(profile.engine);
        profile
            .catalog_scope
            .selected(&catalog)
            .map(|(branch, (leaf, name))| Self {
                label: if catalog.branches.len() > 1 {
                    format!("{} · {name}", catalog.branches[branch].name).into()
                } else {
                    name.into()
                },
                has_fixture: branch == 0 && leaf == 0,
            })
            .collect()
    }
}

struct Related {
    direction: Direction,
    source: Option<usize>,
    preview: Option<Preview>,
    focus: FocusHandle,
}

/// Positions and segments are computed once for the bounded sample graph.
struct Diagram {
    cards: [Point<Pixels>; 4],
    connections: [Vec<Bounds<Pixels>>; EDGES.len()],
}

impl Diagram {
    fn new() -> Self {
        let cards = [
            point(px(16.), px(12.)),
            point(px(16.), px(113.)),
            point(px(16.), px(235.)),
            point(px(338.), px(106.)),
        ];
        let lanes = [px(288.), px(238.), px(266.)];
        let center = |endpoint: Endpoint| {
            let sum: usize = endpoint.columns.iter().sum();
            let average = sum as f32 / endpoint.columns.len() as f32;
            cards[endpoint.table as usize].y + px(HEADER_HEIGHT + FIELD_HEIGHT * (average + 0.5))
        };
        let connections = std::array::from_fn(|index| {
            let edge = &EDGES[index];
            let parent = cards[edge.parent.table as usize].x + px(CARD_WIDTH);
            let child = cards[edge.child.table as usize].x;
            let start = center(edge.parent);
            let end = center(edge.child);
            let lane = lanes[index];
            let segments = [
                Bounds::new(point(parent, start), size(lane - parent, px(1.))),
                Bounds::new(
                    point(lane, start.min(end)),
                    size(px(1.), (start - end).abs()),
                ),
                Bounds::new(point(lane, end), size(child - lane, px(1.))),
            ];
            if edge.enforcement == Enforcement::Enforced {
                return segments.to_vec();
            }
            segments
                .into_iter()
                .flat_map(|segment| {
                    let horizontal = segment.size.height <= px(1.);
                    let length = if horizontal {
                        segment.size.width
                    } else {
                        segment.size.height
                    };
                    (0..f32::from(length) as usize)
                        .step_by(8)
                        .map(move |offset| {
                            let offset = px(offset as f32);
                            let dash = (length - offset).min(px(5.));
                            if horizontal {
                                Bounds::new(
                                    segment.origin + point(offset, px(0.)),
                                    size(dash, px(1.)),
                                )
                            } else {
                                Bounds::new(
                                    segment.origin + point(px(0.), offset),
                                    size(px(1.), dash),
                                )
                            }
                        })
                })
                .collect()
        });
        Self { cards, connections }
    }
}

pub struct Relationships {
    connection: SharedString,
    status_target: StatusTarget,
    scopes: Vec<Scope>,
    scope: usize,
    diagram: Rc<Diagram>,
    diagram_scroll: ScrollHandle,
    filter: Entity<InputState>,
    _filter_changes: Subscription,
    filtered: Vec<usize>,
    key_focus: [FocusHandle; EDGES.len()],
    browse_focus: FocusHandle,
    surface_focus: FocusHandle,
    selected: Option<usize>,
    related: Option<Related>,
}

impl Relationships {
    pub fn new(
        profile: &ProfileDraft,
        status_target: StatusTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Filter keys")
                .validate(|value, _| value.len() <= 128)
        });
        let changes = cx.subscribe(&filter, |view, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.refilter(cx);
            }
        });
        let mut view = Self {
            connection: profile.value(Field::Name).to_owned().into(),
            status_target,
            scopes: Scope::visible(profile),
            scope: 0,
            diagram: Rc::new(Diagram::new()),
            diagram_scroll: ScrollHandle::new(),
            filter,
            _filter_changes: changes,
            filtered: Vec::new(),
            key_focus: std::array::from_fn(|_| cx.focus_handle()),
            browse_focus: cx.focus_handle(),
            surface_focus: cx.focus_handle(),
            selected: None,
            related: None,
        };
        view.refilter(cx);
        view
    }

    pub fn entry_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.has_fixture()
            .then(|| self.filter.read(cx).focus_handle(cx))
    }

    fn has_fixture(&self) -> bool {
        self.scopes
            .get(self.scope)
            .is_some_and(|scope| scope.has_fixture)
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let filter = self.filter.read(cx).value().to_ascii_lowercase();
        self.filtered = if self.has_fixture() {
            EDGES
                .iter()
                .enumerate()
                .filter_map(|(index, edge)| edge.matches(&filter).then_some(index))
                .collect()
        } else {
            Vec::new()
        };
        if self
            .selected
            .is_some_and(|index| !self.filtered.contains(&index))
        {
            self.selected = None;
            self.related = None;
        }
        cx.notify();
    }

    fn select_scope(&mut self, index: usize, cx: &mut Context<Self>) {
        if index != self.scope && index < self.scopes.len() {
            self.scope = index;
            self.selected = None;
            self.related = None;
            self.diagram_scroll.set_offset(point(px(0.), px(0.)));
            self.refilter(cx);
        }
    }

    fn select_key(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.filtered.contains(&index) {
            if self.selected != Some(index) {
                self.selected = Some(index);
                self.related = None;
            }
            self.key_focus[index].focus(window, cx);
            cx.notify();
        }
    }

    fn navigate_keys(
        &mut self,
        index: usize,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let Some(current) = self.filtered.iter().position(|&key| key == index) else {
            return;
        };
        let last = self.filtered.len() - 1;
        let next = match event.keystroke.key.as_str() {
            "up" => current.saturating_sub(1),
            "down" => (current + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        self.select_key(self.filtered[next], window, cx);
        cx.stop_propagation();
    }

    fn close_related(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.related = None;
        let focus = if window.last_input_was_keyboard() {
            &self.browse_focus
        } else {
            &self.surface_focus
        };
        focus.focus(window, cx);
        cx.notify();
    }

    fn open_related(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_some() {
            let focus = cx.focus_handle();
            if window.last_input_was_keyboard() {
                focus.focus(window, cx);
            } else {
                self.surface_focus.focus(window, cx);
            }
            self.related = Some(Related {
                direction: Direction::Referenced,
                source: None,
                preview: None,
                focus,
            });
            cx.notify();
        }
    }

    fn direction(&mut self, direction: Direction, cx: &mut Context<Self>) {
        if let Some(related) = &mut self.related
            && direction != related.direction
        {
            related.direction = direction;
            related.source = None;
            related.preview = None;
            cx.notify();
        }
    }

    fn choose_source(&mut self, row: usize, cx: &mut Context<Self>) {
        if let (Some(key), Some(related)) = (self.selected, &mut self.related) {
            related.preview = EDGES[key].related(related.direction, row);
            related.source = related.preview.as_ref().map(|_| row);
            cx.notify();
        }
    }

    fn heading(&self, cx: &Context<Self>) -> Div {
        let weak = cx.entity().downgrade();
        let scopes = self
            .scopes
            .iter()
            .map(|scope| scope.label.clone())
            .collect::<Vec<_>>();
        let selected = self.scope;
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(Label::new(self.connection.clone()).font_weight(FontWeight::SEMIBOLD))
            .children(self.scopes.get(selected).map(|scope| {
                Button::new("relationship-scope")
                    .small()
                    .outline()
                    .label(scope.label.clone())
                    .accessibility_label(format!("Relationship namespace, {}", scope.label))
                    .dropdown_menu(move |menu, _, _| {
                        scopes
                            .iter()
                            .enumerate()
                            .fold(menu, |menu, (index, label)| {
                                let weak = weak.clone();
                                menu.item(
                                    PopupMenuItem::new(label.clone())
                                        .checked(index == selected)
                                        .on_click(move |_, _, cx| {
                                            let _ = weak.update(cx, |view, cx| {
                                                view.select_scope(index, cx)
                                            });
                                        }),
                                )
                            })
                    })
            }))
    }

    fn key_list(&self, cx: &Context<Self>) -> Div {
        column()
            .flex_grow(1.)
            .flex_basis(px(188.))
            .gap_2()
            .child(
                Input::new(&self.filter)
                    .small()
                    .aria_label("Filter foreign keys"),
            )
            .children(self.filtered.is_empty().then(|| {
                Notice::new(Status::Empty, self.status_target)
                    .detail("No keys match the filter.")
                    .render("relationship-no-keys", None, cx)
            }))
            .children(self.filtered.iter().map(|&index| {
                let edge = &EDGES[index];
                div()
                    .id(("relationship-key-row", index))
                    .on_key_down(cx.listener(move |view, event, window, cx| {
                        view.navigate_keys(index, event, window, cx)
                    }))
                    .child(
                        Button::new(("relationship-key", index))
                            .small()
                            .ghost()
                            .w_full()
                            .track_focus(&self.key_focus[index])
                            .accessibility_label(format!(
                                "{} · {}",
                                edge.key,
                                edge.enforcement.label()
                            ))
                            .toggled(self.selected == Some(index))
                            .child(
                                column()
                                    .items_start()
                                    .gap_0p5()
                                    .w_full()
                                    .child(div().text_size(px(12.)).truncate().child(edge.key))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(if edge.enforcement == Enforcement::Virtual {
                                                "Virtual relationship"
                                            } else {
                                                "Enforced foreign key"
                                            }),
                                    ),
                            )
                            .h(px(42.))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.select_key(index, window, cx)
                            })),
                    )
            }))
    }

    fn diagram(&self, cx: &Context<Self>) -> impl IntoElement {
        let selected = self.selected;
        let layout = Rc::clone(&self.diagram);
        let stroke = cx.theme().input;
        let (accent, _) = diagram_highlight(cx);
        let lines = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let paint = |window: &mut Window, index: usize, color, expand| {
                    for segment in &layout.connections[index] {
                        let mut line = *segment;
                        line.origin += bounds.origin;
                        if expand {
                            line = line.dilate(px(1.));
                        }
                        window.paint_quad(fill(line, color));
                    }
                };
                for index in 0..layout.connections.len() {
                    if selected != Some(index) {
                        paint(window, index, stroke, false);
                    }
                }
                if let Some(index) = selected {
                    paint(window, index, accent, true);
                }
            },
        );
        div()
            .id("relationship-diagram")
            .min_w_0()
            .flex_grow(2.)
            .flex_basis(px(510.))
            .h(px(DIAGRAM_HEIGHT))
            .border_1()
            .border_color(cx.theme().border)
            .rounded_md()
            .bg(cx.theme().muted)
            .overflow_x_scroll()
            .track_scroll(&self.diagram_scroll)
            .child(
                div()
                    .relative()
                    .w(px(DIAGRAM_WIDTH))
                    .h(px(DIAGRAM_HEIGHT))
                    .flex_shrink_0()
                    .child(lines.absolute().top_0().left_0().size_full())
                    .children(TableId::ALL.into_iter().map(|id| self.card(id, cx))),
            )
    }

    fn card(&self, id: TableId, cx: &Context<Self>) -> Div {
        let at = self.diagram.cards[id as usize];
        let table = id.table();
        let (highlight, fill) = diagram_highlight(cx);
        let active = |column| {
            self.selected
                .is_some_and(|index| EDGES[index].endpoint_selected(id, column))
        };
        column()
            .absolute()
            .top(at.y)
            .left(at.x)
            .w(px(CARD_WIDTH))
            .border_l_1()
            .border_r_1()
            .border_color(cx.theme().border)
            .rounded_sm()
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(
                div()
                    .h(px(HEADER_HEIGHT))
                    .flex()
                    .items_center()
                    .px_2()
                    .bg(cx.theme().sidebar)
                    .font_family(cx.theme().mono_font_family.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(table.name),
            )
            .children(table.columns.iter().enumerate().map(|(index, field)| {
                let role = if field.primary {
                    Some("PK")
                } else {
                    EDGES
                        .iter()
                        .find(|edge| edge.child.table == id && edge.child.columns.contains(&index))
                        .map(|edge| match edge.enforcement {
                            Enforcement::Enforced => "FK",
                            Enforcement::Virtual => "Virtual",
                        })
                };
                div()
                    .h(px(FIELD_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(11.))
                    .when(active(index), |row| {
                        row.bg(fill).border_color(highlight).text_color(highlight)
                    })
                    .child(field.name)
                    .children(role.map(|role| {
                        div()
                            .text_size(px(10.))
                            .text_color(cx.theme().muted_foreground)
                            .child(role)
                    }))
            }))
    }

    fn key_summary(&self, edge: &Edge, cx: &Context<Self>) -> Div {
        column()
            .gap_2()
            .child(
                Label::new(format!(
                    "{} · {} → {}",
                    edge.key,
                    edge.child.label(),
                    edge.parent.label()
                ))
                .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                Label::new(match edge.enforcement {
                    Enforcement::Enforced => {
                        "Enforced foreign key · One parent can have many referencing rows."
                    }
                    Enforcement::Virtual => {
                        "Virtual relationship · The database does not enforce this link."
                    }
                })
                .text_color(cx.theme().muted_foreground),
            )
            .child(div().flex().children(self.related.is_none().then(|| {
                command("browse-related", Glyph::Link2, "Browse related rows")
                    .primary()
                    .track_focus(&self.browse_focus)
                    .on_click(cx.listener(|view, _, window, cx| view.open_related(window, cx)))
            })))
    }

    fn related(&self, edge: &Edge, related: &Related, cx: &Context<Self>) -> Div {
        let source = edge.source(related.direction);
        column()
            .p_2()
            .gap_2()
            .border_1()
            .border_color(cx.theme().border)
            .rounded_md()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(Label::new("Related rows · Read only").font_weight(FontWeight::SEMIBOLD))
                    .child(
                        Button::new("close-related")
                            .small()
                            .ghost()
                            .label("Close")
                            .on_click(
                                cx.listener(|view, _, window, cx| view.close_related(window, cx)),
                            ),
                    ),
            )
            .child(
                div().flex().flex_wrap().gap_1().children(
                    [
                        (Direction::Referenced, "Referenced row"),
                        (Direction::Referencing, "Referencing rows"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (direction, label))| {
                        Button::new(("related-direction", index))
                            .small()
                            .outline()
                            .label(label)
                            .when(index == 0, |button| button.track_focus(&related.focus))
                            .toggled(related.direction == direction)
                            .on_click(
                                cx.listener(move |view, _, _, cx| view.direction(direction, cx)),
                            )
                    }),
                ),
            )
            .child(Label::new(format!("Choose a row from {}", source.name)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(source.rows.iter().enumerate().map(|(index, &row)| {
                        Button::new(("related-source", index))
                            .small()
                            .outline()
                            .label(source.row_label(row))
                            .toggled(related.source == Some(index))
                            .on_click(
                                cx.listener(move |view, _, _, cx| view.choose_source(index, cx)),
                            )
                    })),
            )
            .children(
                related
                    .preview
                    .as_ref()
                    .map(|preview| self.preview(preview, cx)),
            )
    }

    fn preview(&self, preview: &Preview, cx: &App) -> Div {
        let mut content = column().gap_1().child(
            Label::new(preview.table.name)
                .font_family(cx.theme().mono_font_family.clone())
                .font_weight(FontWeight::SEMIBOLD),
        );
        if preview.rows.is_empty() {
            let reason = if preview.null_key {
                "The selected key contains NULL."
            } else {
                "No matching sample rows."
            };
            return content.child(
                Notice::new(Status::Empty, self.status_target)
                    .detail(reason)
                    .render("related-empty", None, cx),
            );
        }
        let row = |values: Vec<String>, header: bool| {
            div()
                .flex()
                .border_b_1()
                .border_color(cx.theme().border)
                .when(header, |row| {
                    row.bg(cx.theme().muted).font_weight(FontWeight::SEMIBOLD)
                })
                .children(values.into_iter().map(|value| {
                    div()
                        .w(px(132.))
                        .flex_shrink_0()
                        .px_2()
                        .py_1()
                        .truncate()
                        .child(value)
                }))
        };
        content = content.child(
            div()
                .id("related-preview-scroll")
                .overflow_x_scroll()
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(px(12.))
                .child(
                    column()
                        .flex_shrink_0()
                        .w(px(132. * preview.table.columns.len() as f32))
                        .child(row(
                            preview
                                .table
                                .columns
                                .iter()
                                .map(|column| column.name.to_owned())
                                .collect(),
                            true,
                        ))
                        .children(preview.rows.iter().map(|values| {
                            row(values.iter().map(ToString::to_string).collect(), false)
                        })),
                ),
        );
        content.children(
            preview
                .limited
                .then(|| Label::new("Showing the first five matching rows.")),
        )
    }
}

impl Render for Relationships {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = column()
            .id("relationships-workspace")
            .track_focus(&self.surface_focus)
            .tab_stop(false)
            .gap_3()
            .child(self.heading(cx))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    if view.related.is_some() {
                        view.close_related(window, cx);
                    } else if view.selected.take().is_some() {
                        cx.notify();
                    } else {
                        return;
                    }
                    cx.stop_propagation();
                }
            }));
        if !self.has_fixture() {
            let detail = if self.scopes.is_empty() {
                "Add a schema in Connection settings → Catalog."
            } else {
                "No foreign keys in this sample schema."
            };
            return root.child(
                Notice::new(Status::Empty, self.status_target)
                    .detail(detail)
                    .render("relationship-empty-scope", None, cx),
            );
        }
        let edge = self.selected.map(|index| &EDGES[index]);
        root.child(
            div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap_3()
                .child(self.key_list(cx))
                .child(self.diagram(cx)),
        )
        .when_some(edge, |root, edge| {
            root.child(self.key_summary(edge, cx)).children(
                self.related
                    .as_ref()
                    .map(|related| self.related(edge, related, cx)),
            )
        })
    }
}

fn column() -> Div {
    div().flex().flex_col().min_w_0()
}

fn diagram_highlight(cx: &App) -> (Hsla, Hsla) {
    (cx.theme().ring, cx.theme().accent)
}

#[cfg(test)]
mod tests {
    use super::{CARD_WIDTH, DIAGRAM_HEIGHT, DIAGRAM_WIDTH, Diagram, Scope, TableId, px};
    use crate::desktop::{
        catalog,
        demo::Action,
        profile::{Engine, ProfileDraft},
    };

    #[test]
    fn scopes_include_only_enabled_namespaces_and_demo_rows_stay_in_the_default() {
        let mut profile = ProfileDraft::default();
        let catalog = catalog::fixture(profile.engine);
        let branch = &catalog.branches[0];
        assert!(Scope::visible(&profile)[0].has_fixture);
        profile.catalog_scope.set_leaf(0, branch, 0, false);
        assert!(Scope::visible(&profile).is_empty());
        profile.catalog_scope.set_leaf(0, branch, 1, true);
        let empty = Scope::visible(&profile);
        assert_eq!(empty.len(), 1);
        assert!(!empty[0].has_fixture);
        assert!(Action::Relationships.allowed_for(&profile));
        for engine in [Engine::Mongo, Engine::Redis] {
            profile.select_engine(engine);
            assert!(!Action::Relationships.allowed_for(&profile));
        }
    }

    #[test]
    fn diagrams_fit_the_fixed_canvas_and_virtual_links_use_dashes() {
        let diagram = Diagram::new();
        for id in TableId::ALL {
            let card = diagram.cards[id as usize];
            assert!(card.x + px(CARD_WIDTH) <= px(DIAGRAM_WIDTH));
            let height =
                super::HEADER_HEIGHT + super::FIELD_HEIGHT * id.table().columns.len() as f32;
            assert!(card.y + px(height) <= px(DIAGRAM_HEIGHT));
        }
        for route in &diagram.connections {
            for segment in route {
                assert!(segment.right() <= px(DIAGRAM_WIDTH));
                assert!(segment.bottom() <= px(DIAGRAM_HEIGHT));
            }
        }
        assert_eq!(diagram.connections[0].len(), 3);
        assert_eq!(diagram.connections[1].len(), 3);
        assert!(diagram.connections[2].len() > 3);
    }
}
