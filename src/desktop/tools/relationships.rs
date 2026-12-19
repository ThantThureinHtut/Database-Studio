use crate::desktop::chrome::command;
use crate::desktop::status::{Notice, State as Status, Target as StatusTarget};
use crate::desktop::{
    catalog,
    demo::relationships::{Direction, EDGES, Edge, Enforcement, Preview, TableId},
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

mod appearance;
mod finder;
mod graph;
pub(in crate::desktop) mod trace;
use crate::desktop::theme::Accent;
use gpui_kit::component::Icon;
pub(in crate::desktop) use graph::Graph;
use graph::{HEAD, Pos, ROW, WIDTH};
use std::cell::Cell;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Table(usize),
    Column(usize, usize),
    Key(usize),
    Virtual(usize),
}

impl EventEmitter<trace::Inspect> for Relationships {}

pub struct Relationships {
    inspection: trace::Actions,
    pending: Option<(trace::Inspect, Pos)>,
    connection: SharedString,
    status_target: StatusTarget,
    scopes: Vec<Scope>,
    scope: usize,
    graph: Rc<Graph>,
    overlay: Option<trace::Overlay>,
    issue: Option<&'static str>,
    live: bool,
    at: Vec<Pos>,
    pan: Pos,
    zoom: f32,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<(Option<usize>, Pos)>,
    keys: bool,
    selected: Option<Pick>,
    picks: Vec<Pick>,
    suggestions: bool,
    cursor: usize,
    search_bounds: Rc<Cell<Bounds<Pixels>>>,
    details: bool,
    filter: Entity<InputState>,
    _filter_changes: Subscription,
    filtered: Vec<Pick>,
    browse_focus: FocusHandle,
    surface_focus: FocusHandle,
    related: Option<Related>,
}
fn pos(p: Point<Pixels>) -> Pos {
    point(p.x.into(), p.y.into())
}
fn pixels(p: Pos) -> Point<Pixels> {
    point(px(p.x), px(p.y))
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
                .placeholder("Find a table, column or key")
                .validate(|value, _| value.len() <= 128)
        });
        let changes =
            cx.subscribe_in(
                &filter,
                window,
                |view, _, event: &InputEvent, w, cx| match event {
                    InputEvent::Change => {
                        view.refilter(cx);
                        view.suggestions = !view.filter.read(cx).value().trim().is_empty();
                    }
                    InputEvent::PressEnter { shift, .. } => {
                        if view.suggestions {
                            view.choose(view.cursor, *shift, w, cx);
                        } else {
                            view.step(!shift);
                            cx.notify();
                        }
                    }
                    _ => {}
                },
            );
        let graph = Rc::new(if profile.live {
            Graph::default()
        } else {
            Graph::demo()
        });
        let mut view = Self {
            connection: profile.value(Field::Name).to_owned().into(),
            status_target,
            scopes: if profile.live {
                vec![]
            } else {
                Scope::visible(profile)
            },
            scope: 0,
            live: profile.live,
            at: graph.arrange(false),
            graph,
            overlay: None,
            inspection: trace::Actions::default(),
            pending: None,
            issue: None,
            pan: point(42., 36.),
            zoom: 1.,
            bounds: Rc::default(),
            drag: None,
            keys: false,
            selected: None,
            picks: vec![],
            suggestions: false,
            cursor: 0,
            search_bounds: Rc::default(),
            details: false,
            filter,
            _filter_changes: changes,
            filtered: vec![],
            browse_focus: cx.focus_handle(),
            surface_focus: cx.focus_handle(),
            related: None,
        };
        view.refilter(cx);
        view
    }

    pub(in crate::desktop) fn enable_inspection(
        &mut self,
        actions: impl Iterator<Item = (trace::Inspect, Vec<usize>)>,
        cx: &mut Context<Self>,
    ) {
        self.inspection = trace::Actions::default();
        for (action, left) in actions {
            match action {
                trace::Inspect::Output(i) => {
                    self.inspection.outputs.insert(i);
                }
                trace::Inspect::Join(i) => {
                    self.inspection.joins.insert(i, left);
                }
            }
        }
        self.pending = None;
        cx.notify();
    }

    fn inspect_at(&self, pick: Pick, header_x: Option<f32>) -> Option<trace::Inspect> {
        match pick {
            Pick::Table(i)
                if self.inspection.joins.contains_key(&i)
                    && (header_x.is_some_and(|x| x >= WIDTH - 47.)
                        || !self.inspection.outputs.contains(&i)) =>
            {
                Some(trace::Inspect::Join(i))
            }
            Pick::Table(i) if self.inspection.outputs.contains(&i) => {
                Some(trace::Inspect::Output(i))
            }
            Pick::Key(k) => {
                let edge = self.graph.links.get(k)?;
                if edge.relation == graph::Relation::Flow {
                    return None;
                }
                self.inspection.edge(edge.child, edge.parent)
            }
            _ => None,
        }
    }

    pub(in crate::desktop) fn preview_ink(index: usize, cx: &App) -> Hsla {
        appearance::table_ink(index, cx)
    }
    pub(in crate::desktop) fn focus_source(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.overlay.is_some() && index < self.graph.tables.len() {
            if self.selected == Some(Pick::Table(index)) {
                self.select(None);
                self.reset();
            } else {
                self.reveal(Pick::Table(index));
            }
            cx.notify();
        }
    }

    pub(in crate::desktop) fn show_trace(
        &mut self,
        trace: &trace::Trace,
        engine: crate::desktop::profile::Engine,
        catalog: Option<&Graph>,
        cx: &mut Context<Self>,
    ) {
        let empty = Graph::default();
        let catalog = if !self.live && self.scopes.iter().any(|s| s.has_fixture) {
            &self.graph
        } else {
            catalog.unwrap_or(&empty)
        };
        let (graph, overlay) = trace.project(catalog, engine);
        self.graph = Rc::new(graph);
        // A large set diagram adds branch cards. Start with the fields
        // involved in the query so the final result stays in view.
        self.keys = trace.compact(&self.graph);
        self.overlay = Some(overlay);
        self.select(None);
        self.filtered.clear();
        self.drag = None;
        self.pending = None;
        self.reset();
        cx.notify();
    }

    pub(in crate::desktop) fn set_live(
        &mut self,
        source: Result<Rc<Graph>, &'static str>,
        cx: &mut Context<Self>,
    ) {
        match source {
            Ok(g) if Rc::ptr_eq(&self.graph, &g) => return,
            Err(reason) if self.issue == Some(reason) => return,
            Ok(g) => {
                self.graph = g;
                self.issue = None;
            }
            Err(reason) => {
                self.graph = Rc::default();
                self.issue = Some(reason);
            }
        }
        self.select(None);
        self.drag = None;
        self.pending = None;
        self.reset();
        self.refilter(cx);
    }

    pub fn entry_focus(&self, _: &App) -> Option<FocusHandle> {
        Some(self.surface_focus.clone())
    }

    fn select_scope(&mut self, index: usize, cx: &mut Context<Self>) {
        self.scope = index;
        self.select(None);
        self.reset();
        cx.notify();
    }
    fn select(&mut self, pick: Option<Pick>) {
        if self.selected != pick {
            self.related = None;
        }
        self.selected = pick;
        self.picks = pick.into_iter().collect();
        self.suggestions = false;
    }
    fn toggle(&mut self, pick: Pick) {
        self.related = None;
        if let Some(i) = self.picks.iter().position(|p| *p == pick) {
            self.picks.remove(i);
        } else {
            self.picks.push(pick);
        }
        self.selected = self.picks.last().copied();
        self.suggestions = false;
    }
    fn sample(&self) -> Option<usize> {
        match self.selected? {
            Pick::Key(i) => self.graph.links[i].sample,
            Pick::Virtual(i) => Some(i),
            _ => None,
        }
    }
    fn reset(&mut self) {
        self.at = match &self.overlay {
            Some(t) if !t.order.is_empty() => self.graph.arrange_flow(&t.order, self.keys),
            _ => self.graph.arrange(self.keys),
        };
        self.fit();
    }
    fn fit(&mut self) {
        self.pan = point(42., 36.);
        self.zoom = 1.;
        let center = self.center();
        if center.x > 0. && !self.at.is_empty() {
            let mut left = self.at.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
            let mut right = self
                .at
                .iter()
                .map(|p| p.x + WIDTH)
                .fold(f32::NEG_INFINITY, f32::max);
            for route in self.graph.routes(&self.at, self.keys) {
                left = left.min(route.points[1].x);
                right = right.max(route.points[1].x);
            }
            let width = right - left;
            let top = self.at.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
            let height = self
                .at
                .iter()
                .zip(&self.graph.tables)
                .map(|(p, t)| p.y + t.height(self.keys))
                .fold(0., f32::max);
            let height = height - top;
            self.zoom = ((center.x * 2. - 32.) / width)
                .min(((center.y * 2. - 36.) / height).max(0.65))
                .clamp(0.45, 1.);
            self.pan = point(
                (center.x - width * self.zoom * 0.5).max(16.) - left * self.zoom,
                (center.y - height * self.zoom * 0.5).max(18.) - top * self.zoom,
            );
        }
    }
    fn zoom_at(&mut self, factor: f32, anchor: Pos) {
        let z = (self.zoom * factor).clamp(0.35, 2.);
        self.pan = anchor - (anchor - self.pan) * (z / self.zoom);
        self.zoom = z;
    }
    fn center(&self) -> Pos {
        let b = self.bounds.get();
        point(f32::from(b.size.width) / 2., f32::from(b.size.height) / 2.)
    }
    fn reveal(&mut self, pick: Pick) {
        self.select(Some(pick));
        let focus = match pick {
            Pick::Table(i) => {
                self.at[i] + point(WIDTH / 2., self.graph.tables[i].height(self.keys) / 2.)
            }
            Pick::Key(i) => {
                let e = &self.graph.links[i];
                let a = self.at[e.child];
                let b = self.at[e.parent];
                (a + b) * 0.5 + point(WIDTH / 2., HEAD + ROW)
            }
            Pick::Column(i, c) => {
                if self.keys && !self.graph.tables[i].fields[c].key() {
                    self.keys = false;
                    self.reset();
                }
                self.at[i] + point(WIDTH / 2., self.graph.tables[i].port(c, self.keys))
            }
            Pick::Virtual(_) => return,
        };
        let current = focus * self.zoom + self.pan;
        let center = self.center();
        if current.x < WIDTH * self.zoom * 0.5
            || current.x > center.x * 2. - WIDTH * self.zoom * 0.5
            || current.y < HEAD
            || current.y > center.y * 2. - HEAD
        {
            self.pan = center - focus * self.zoom;
        }
    }
    fn step(&mut self, forward: bool) {
        if self.filtered.is_empty() {
            return;
        }
        let n = self.filtered.len();
        let i = self.filtered.iter().position(|p| Some(*p) == self.selected);
        let index = if forward {
            i.map_or(0, |i| (i + 1) % n)
        } else {
            i.map_or(n - 1, |i| (i + n - 1) % n)
        };
        self.reveal(self.filtered[index]);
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
        if self.sample().is_some() {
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
        if let (Some(key), Some(related)) = (self.sample(), &mut self.related) {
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
            .when(self.scopes.is_empty(), |row| {
                row.child(Label::new(self.connection.clone()).font_weight(FontWeight::SEMIBOLD))
            })
            .children(self.scopes.get(selected).map(|scope| {
                Button::new("relationship-scope")
                    .small()
                    .outline()
                    .label(format!("{}  /  {}", self.connection, scope.label))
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

impl Relationships {
    fn start_drag(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.surface_focus.focus(window, cx);
        let p = (pos(event.position - self.bounds.get().origin) - self.pan) / self.zoom;
        let mut picked = None;
        let mut drag = None;
        for (i, &a) in self.at.iter().enumerate().rev() {
            let t = &self.graph.tables[i];
            let local = p - a;
            if !(0.0..=WIDTH).contains(&local.x) || !(0.0..=t.height(self.keys)).contains(&local.y)
            {
                continue;
            }
            picked = Some(Pick::Table(i));
            if local.y < HEAD {
                drag = Some(i);
            } else if let Some((c, _)) = t.visible(self.keys).nth(((local.y - HEAD) / ROW) as usize)
            {
                picked = Some(Pick::Column(i, c));
                let mut choices = self
                    .graph
                    .links
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.includes(i, c));
                if let Some((k, _)) = choices.next()
                    && choices.next().is_none()
                {
                    picked = Some(Pick::Key(k));
                }
            }
            break;
        }
        let line = picked.is_none();
        if line {
            picked = self
                .graph
                .routes(&self.at, self.keys)
                .iter()
                .find(|r| r.hit(p, 5. / self.zoom))
                .map(|r| Pick::Key(r.index));
        }
        // Only a plain click on a header or JOIN line requests rows.
        // Selecting a column, dragging and multi-selection stay local.
        self.pending = None;
        if (drag.is_some() || line)
            && !event.modifiers.modified()
            && let Some(action) =
                picked.and_then(|pick| self.inspect_at(pick, drag.map(|i| (p - self.at[i]).x)))
        {
            self.pending = Some((action, pos(event.position)));
        }
        self.suggestions = false;
        if let Some(pick) = picked {
            if event.modifiers.shift || event.modifiers.platform || event.modifiers.control {
                self.toggle(pick);
            } else if !self.picks.contains(&pick) || drag.is_none() {
                self.select(Some(pick));
            }
        } else {
            self.select(None);
        }
        self.drag = Some((drag, pos(event.position)));
        cx.notify();
    }

    fn diagram(&self, cx: &Context<Self>) -> impl IntoElement {
        let z = self.zoom;
        let offset = self.pan;
        let mut paths = self.graph.routes(&self.at, self.keys);
        let colors = appearance::colors(&self.graph, &self.picks);
        let quiet = self.overlay.is_none() && self.picks.is_empty();
        let styles: Vec<_> = self
            .graph
            .links
            .iter()
            .enumerate()
            .map(|(k, e)| (e.relation, colors[k]))
            .collect();
        paths.sort_by_key(|r| styles[r.index].1.is_some());
        let bounds = self.bounds.clone();
        let weak = cx.entity().downgrade();
        let lines = canvas(
            |_, _, _| (),
            move |b, _, window, cx| {
                let previous = bounds.replace(b).size;
                if previous != b.size && b.size.width > px(0.) {
                    window.on_next_frame(move |_, cx| {
                        let _ = weak.update(cx, |v, cx| {
                            v.fit();
                            cx.notify();
                        });
                    });
                }
                for r in &paths {
                    let (relation, slot) = styles[r.index];
                    let points = r.points.map(|p| b.origin + pixels(p * z + offset));
                    if points.iter().all(|p| p.y < b.top())
                        || points.iter().all(|p| p.y > b.bottom())
                        || points.iter().all(|p| p.x < b.left())
                        || points.iter().all(|p| p.x > b.right())
                    {
                        continue;
                    }
                    appearance::stroke(
                        window,
                        cx,
                        points,
                        z,
                        relation,
                        (slot, quiet),
                        paths.len() > 1,
                    );
                }
            },
        );
        let view = self.bounds.get().size;
        let extent = |v: Pixels| {
            if v > px(0.) {
                f32::from(v) + 100.
            } else {
                1600.
            }
        };
        div()
            .id("relationship-diagram")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .cursor(if self.drag.is_some() {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            })
            .bg(cx.theme().muted.alpha(0.38))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::start_drag))
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
                if let Some((table, last)) = v.drag {
                    if !e.dragging() {
                        v.drag = None;
                        v.pending = None;
                    } else {
                        if let Some((_, start)) = v.pending {
                            let motion = pos(e.position) - start;
                            if motion.x.abs().max(motion.y.abs()) < 4. {
                                return;
                            }
                            v.pending = None;
                        }
                        let delta = pos(e.position) - last;
                        if let Some(i) = table {
                            v.at[i] += delta / v.zoom;
                        } else {
                            v.pan += delta;
                        }
                        v.drag = Some((table, pos(e.position)));
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, e: &MouseUpEvent, _, cx| {
                    v.drag = None;
                    if let Some((action, start)) = v.pending.take() {
                        let motion = pos(e.position) - start;
                        if motion.x.abs().max(motion.y.abs()) < 4. && !e.modifiers.modified() {
                            cx.emit(action);
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    v.pending = None;
                    if v.drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_scroll(cx.listener(|v, e: &ScrollEvent, _, cx| {
                let d = pos(e.delta.pixel_delta(px(28.)));
                if e.modifiers.control || e.modifiers.platform {
                    v.zoom_at((d.y * 0.005).exp(), pos(e.position - v.bounds.get().origin));
                } else if e.modifiers.shift && d.x == 0. {
                    v.pan.x += d.y;
                } else {
                    v.pan += d;
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(lines.absolute().top_0().left_0().size_full())
            .children(self.at.iter().enumerate().filter_map(|(i, a)| {
                let p = *a * z + offset;
                (p.x + WIDTH * z >= 0.
                    && p.y + self.graph.tables[i].height(self.keys) * z >= 0.
                    && p.x < extent(view.width)
                    && p.y < extent(view.height))
                .then(|| self.card(i, &colors, cx))
            }))
    }

    fn controls(&self, cx: &Context<Self>) -> Div {
        let zoom = |id, label, name: &'static str, factor| {
            Button::new(id)
                .small()
                .ghost()
                .label(label)
                .accessibility_label(name)
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.zoom_at(factor, v.center());
                    cx.notify();
                }))
        };
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .when(self.overlay.is_some(), |bar| {
                bar.child(
                    Icon::new(Glyph::Table)
                        .size(px(15.))
                        .text_color(cx.theme().warning),
                )
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Data flow"))
                .child(div().flex_1())
                .child(
                    Button::new("join-used")
                        .small()
                        .outline()
                        .label("Used only")
                        .toggled(self.keys)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.keys = !v.keys;
                            v.reset();
                            cx.notify();
                        })),
                )
            })
            .when(self.overlay.is_none(), |bar| {
                bar.child(self.heading(cx).max_w(px(260.)).overflow_hidden())
                    .child(div().flex_1())
                    .child(self.finder(cx))
                    .child(
                        Button::new("er-keys")
                            .small()
                            .outline()
                            .label("Keys only")
                            .toggled(self.keys)
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.keys = !v.keys;
                                v.fit();
                                cx.notify();
                            })),
                    )
            })
            .when(self.overlay.is_none(), |bar| {
                bar.child(
                    Button::new("er-details")
                        .small()
                        .ghost()
                        .label("Details")
                        .toggled(self.details)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.details = !v.details;
                            cx.notify();
                        })),
                )
            })
            .child(div().mx_1().w(px(1.)).h(px(16.)).bg(cx.theme().border))
            .child(zoom("er-minus", "−", "Zoom out", 1. / 1.2))
            .child(
                div()
                    .text_size(px(12.))
                    .child(format!("{:.0}%", self.zoom * 100.)),
            )
            .child(zoom("er-plus", "+", "Zoom in", 1.2))
            .child(
                Button::new("er-arrange")
                    .small()
                    .ghost()
                    .label("Reset layout")
                    .on_click(cx.listener(|v, _, _, cx| {
                        if v.overlay.is_some() {
                            v.select(None);
                        }
                        v.reset();
                        cx.notify();
                    })),
            )
    }
}

impl Render for Relationships {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = column()
            .id("relationships-workspace")
            .size_full()
            .track_focus(&self.surface_focus)
            .tab_stop(false)
            .capture_key_down(cx.listener(Self::search_keys))
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, window, cx| {
                if e.keystroke.modifiers.modified() {
                    return;
                }
                match e.keystroke.key.as_str() {
                    "escape" if v.overlay.is_some() && v.picks.is_empty() => return,
                    "escape" if v.related.is_some() => v.close_related(window, cx),
                    "escape" => {
                        v.select(None);
                        v.surface_focus.focus(window, cx);
                    }
                    _ if !v.surface_focus.is_focused(window) || v.graph.tables.is_empty() => return,
                    "enter" if v.overlay.is_some() => {
                        if let Some(action) = v.selected.and_then(|pick| v.inspect_at(pick, None)) {
                            cx.emit(action);
                        } else {
                            return;
                        }
                    }
                    "down" => v.step(true),
                    "up" => v.step(false),
                    "home" => v.reset(),
                    "-" => v.zoom_at(1. / 1.2, v.center()),
                    "=" | "+" => v.zoom_at(1.2, v.center()),
                    _ => return,
                }
                cx.notify();
                cx.stop_propagation();
            }));
        if let Some(trace) = &self.overlay {
            let legend = div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_3()
                .px_2()
                .py_1()
                .border_t_1()
                .border_color(cx.theme().border)
                .text_color(cx.theme().muted_foreground)
                .text_size(px(11.))
                .when(
                    trace.declared > 0
                        || self
                            .graph
                            .tables
                            .iter()
                            .any(|t| t.fields.iter().any(|f| f.key())),
                    |r| r.child("PK  Primary key").child("FK  Foreign key"),
                )
                .when(!trace.labels.is_empty(), |r| r.child("→  Output"))
                .when(
                    self.graph
                        .links
                        .iter()
                        .any(|e| e.relation == graph::Relation::Compare),
                    |r| r.child("– –  SQL comparison"),
                )
                .when(trace.incomplete, |r| {
                    let warning = trace.missing_column.as_ref().map_or_else(
                        || "Partial mapping · Check SQL".to_owned(),
                        |name| format!("Column missing from catalog · {name}"),
                    );
                    r.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(cx.theme().warning)
                            .child(warning),
                    )
                });
            return root
                .child(self.controls(cx))
                .child(self.diagram(cx))
                .child(legend);
        }
        if self.issue.is_some()
            || self.graph.tables.is_empty()
            || !self.live && !self.scopes.get(self.scope).is_some_and(|s| s.has_fixture)
        {
            return root.child(self.heading(cx).p_2()).child(
                Notice::new(Status::Empty, self.status_target)
                    .detail(self.issue.unwrap_or(
                        "No tables in this scope. Check the connection and catalog selection.",
                    ))
                    .render("relationship-empty-scope", None, cx),
            );
        }
        root.child(self.controls(cx))
            .when(self.graph.limited, |root| {
                root.child(
                    div()
                        .px_3()
                        .text_size(px(12.))
                        .text_color(cx.theme().warning)
                        .child("Partial catalog · Some columns or connections are unavailable."),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(column().flex_1().min_h_0().child(self.diagram(cx)))
                    .when(self.details, |row| {
                        row.child(
                            div()
                                .id("er-inspector")
                                .w(px(262.))
                                .border_l_1()
                                .border_color(cx.theme().border)
                                .overflow_y_scroll()
                                .child(self.inspector(cx)),
                        )
                    }),
            )
            .child(self.status_line(cx))
            .when(
                self.suggestions && self.filter.read(cx).focus_handle(cx).is_focused(window),
                |root| root.child(self.matches(cx)),
            )
    }
}
fn column() -> Div {
    div().flex().flex_col().min_w_0()
}
#[cfg(test)]
mod tests {
    use super::Scope;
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
}
