//! Only catalog constraints can make live edges. Coordinates never identify a table.
use super::{EDGES, Enforcement, TableId};
use crate::desktop::live_catalog::{Kind, Object, completion::SchemaColumn, display_identifier};
use gpui_kit::{Point, point};
use std::collections::{BTreeSet, HashMap, VecDeque};

pub(super) const WIDTH: f32 = 220.;
pub(super) const HEAD: f32 = 34.;
pub(super) const ROW: f32 = 25.;
pub(super) type Pos = Point<f32>;

#[derive(Clone)]
pub(super) struct Field {
    pub name: String,
    pub pk: bool,
    pub fk: bool,
    pub target: bool,
}
impl Field {
    pub fn key(&self) -> bool {
        self.pk || self.fk || self.target
    }
}
pub(super) struct Table {
    pub identity: Option<(String, String)>,
    pub used: Option<BTreeSet<usize>>,
    pub name: String,
    pub fields: Vec<Field>,
}
impl Table {
    pub fn visible(&self, keys: bool) -> impl Iterator<Item = (usize, &Field)> {
        self.fields.iter().enumerate().filter(move |(i, f)| {
            !keys
                || self
                    .used
                    .as_ref()
                    .map_or_else(|| f.key(), |used| used.contains(i))
        })
    }
    pub fn height(&self, keys: bool) -> f32 {
        HEAD + ROW * self.visible(keys).count() as f32
    }
    pub(super) fn port(&self, id: usize, keys: bool) -> f32 {
        if id == usize::MAX {
            return HEAD * 0.5;
        }
        HEAD + (self
            .visible(keys)
            .position(|(i, _)| i == id)
            .unwrap_or_default() as f32
            + 0.5)
            * ROW
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Relation {
    Key { optional: bool, unique: bool },
    Compare,
    Flow,
}

pub(super) struct Link {
    pub relation: Relation,
    pub name: String,
    pub child: usize,
    pub parent: usize,
    pub pairs: Vec<(usize, usize)>,
    pub sample: Option<usize>,
}
impl Link {
    pub fn touches(&self, t: usize) -> bool {
        self.child == t || self.parent == t
    }
    pub fn includes(&self, t: usize, c: usize) -> bool {
        self.pairs
            .iter()
            .any(|&(a, b)| self.child == t && a == c || self.parent == t && b == c)
    }
}

#[derive(Default)]
pub(in crate::desktop) struct Graph {
    pub(super) tables: Vec<Table>,
    pub(super) links: Vec<Link>,
    pub(super) limited: bool,
}

impl Graph {
    fn add(&mut self, link: Link) {
        for &(a, b) in &link.pairs {
            self.tables[link.child].fields[a].fk = true;
            self.tables[link.parent].fields[b].target = true;
        }
        self.links.push(link);
    }

    pub(super) fn demo() -> Self {
        let mut g = Self::default();
        for id in TableId::ALL {
            let t = id.table();
            g.tables.push(Table {
                used: None,
                identity: Some((String::new(), t.name.into())),
                name: t.name.into(),
                fields: t
                    .columns
                    .iter()
                    .map(|c| Field {
                        name: c.name.into(),
                        pk: c.primary,
                        fk: false,
                        target: false,
                    })
                    .collect(),
            });
        }
        for (i, e) in EDGES.iter().enumerate() {
            if e.enforcement == Enforcement::Virtual {
                continue;
            }
            g.add(Link {
                relation: Relation::Key {
                    optional: true,
                    unique: false,
                },
                name: e.key.into(),
                child: e.child.table as usize,
                parent: e.parent.table as usize,
                pairs: e
                    .child
                    .columns
                    .iter()
                    .copied()
                    .zip(e.parent.columns.iter().copied())
                    .collect(),
                sample: Some(i),
            });
        }
        g
    }

    pub(in crate::desktop) fn live(
        objects: &[Object],
        columns: &[SchemaColumn],
        limited: bool,
    ) -> Self {
        let mut g = Self {
            limited: limited || columns.iter().any(|c| c.incomplete),
            ..Self::default()
        };
        let mut ids = HashMap::new();
        for o in objects.iter().filter(|o| o.kind == Kind::Table) {
            let id = g.tables.len();
            ids.insert((&o.namespace, &o.name), id);
            g.tables.push(Table {
                used: None,
                identity: Some((o.namespace.clone(), o.name.clone())),
                name: display_identifier(format!("{}.{}", o.namespace, o.name)),
                fields: vec![],
            });
        }
        let mut fields = vec![None; columns.len()];
        for (i, c) in columns.iter().enumerate() {
            if let Some(&id) = ids.get(&(&c.namespace, &c.relation)) {
                let table = &mut g.tables[id];
                fields[i] = Some((id, table.fields.len()));
                table.fields.push(Field {
                    name: c.name.clone(),
                    pk: c.primary,
                    fk: false,
                    target: false,
                });
            }
        }
        g.limited |= g.tables.iter().any(|t| t.fields.is_empty());
        for key in columns.iter().flat_map(|c| &c.keys) {
            let mut ends = None;
            let mut pairs = vec![];
            for &(a, b) in &key.pairs {
                let (Some((child, x)), Some((parent, y))) = (fields[a], fields[b]) else {
                    break;
                };
                if *ends.get_or_insert((child, parent)) != (child, parent) {
                    break;
                }
                pairs.push((x, y));
            }
            if let Some((child, parent)) = ends
                && pairs.len() == key.pairs.len()
            {
                g.add(Link {
                    relation: Relation::Key {
                        optional: key.optional,
                        unique: key.unique,
                    },
                    name: key.name.clone(),
                    child,
                    parent,
                    pairs,
                    sample: None,
                });
            } else {
                g.limited = true;
            }
        }
        g
    }

    pub(super) fn label(&self, i: usize) -> String {
        let e = &self.links[i];
        let a = &self.tables[e.child];
        let b = &self.tables[e.parent];
        let left = e
            .pairs
            .iter()
            .map(|&(x, _)| a.fields.get(x).map_or("rows", |f| f.name.as_str()))
            .collect::<Vec<_>>()
            .join(", ");
        let right = e
            .pairs
            .iter()
            .map(|&(_, y)| b.fields.get(y).map_or("rows", |f| f.name.as_str()))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{} ({left})  →  {} ({right})", a.name, b.name)
    }

    // Keep each SELECT's sources and output near each other, in dependency order.
    pub(super) fn arrange_flow(&self, order: &[usize], keys: bool) -> Vec<Pos> {
        let mut positions = vec![point(0., 0.); self.tables.len()];
        let mut y = 0.;
        for row in order.chunks(2) {
            let height = row
                .iter()
                .map(|&i| self.tables[i].height(keys))
                .fold(0., f32::max);
            for (side, &i) in row.iter().enumerate() {
                positions[i] = point(
                    side as f32 * (WIDTH + 122.),
                    y + (height - self.tables[i].height(keys)) * 0.5,
                );
            }
            y += height + 34.;
        }
        positions
    }

    // Keep neighbours on opposite sides of a shared routing channel.
    pub(super) fn arrange(&self, keys: bool) -> Vec<Pos> {
        let mut neighbors = vec![Vec::new(); self.tables.len()];
        for e in &self.links {
            neighbors[e.child].push(e.parent);
            neighbors[e.parent].push(e.child);
        }
        let mut roots: Vec<_> = (0..self.tables.len()).collect();
        roots.sort_by_key(|&t| std::cmp::Reverse(neighbors[t].len()));
        let mut placed = vec![false; self.tables.len()];
        let mut positions = vec![point(0., 0.); self.tables.len()];
        let mut top = [0., 0.];
        for root in roots {
            if placed[root] {
                continue;
            }
            let side = usize::from(top[0] > top[1]);
            let mut queue = VecDeque::from([(root, side)]);
            let mut group = vec![];
            while let Some((i, side)) = queue.pop_front() {
                if placed[i] {
                    continue;
                }
                placed[i] = true;
                group.push((i, side));
                positions[i] = point(side as f32 * (WIDTH + 144.), top[side]);
                top[side] += self.tables[i].height(keys) + 34.;
                for &j in &neighbors[i] {
                    queue.push_back((j, 1 - side));
                }
            }
            if group.len() > 1 {
                let end = top[0].max(top[1]);
                for (i, side) in group {
                    positions[i].y += (end - top[side]).max(0.) * 0.5;
                }
                top = [end + 14.; 2];
            }
        }
        positions
    }

    pub(super) fn routes(&self, positions: &[Pos], keys: bool) -> Vec<Route> {
        let mut lines = vec![];
        let bottoms: Vec<_> = positions
            .iter()
            .zip(&self.tables)
            .map(|(p, t)| p.y + t.height(keys))
            .collect();
        // Opposing ports at the same height can look directly connected if their
        // horizontal runs overlap. Reserve a bend near each side of that channel.
        let mut left_rows = BTreeSet::new();
        let mut right_rows = BTreeSet::new();
        let mut ports = vec![];
        let mut endpoints = HashMap::<_, Vec<(usize, bool, f32)>>::new();
        for (index, e) in self.links.iter().enumerate() {
            let a = positions[e.child];
            let b = positions[e.parent];
            for &(x, y) in &e.pairs {
                let mut from = point(a.x, a.y + self.tables[e.child].port(x, keys));
                let mut to = point(b.x, b.y + self.tables[e.parent].port(y, keys));
                let across = (a.x - b.x).abs() >= WIDTH + 32.;
                if across {
                    if a.x < b.x {
                        from.x += WIDTH;
                    } else {
                        to.x += WIDTH;
                    }
                } else if a.x.max(b.x) > 0. || e.relation != Relation::Flow {
                    from.x += WIDTH;
                    to.x += WIDTH;
                }
                endpoints
                    .entry((e.child, x, from.x == a.x))
                    .or_default()
                    .push((ports.len(), true, to.y));
                endpoints
                    .entry((e.parent, y, to.x == b.x))
                    .or_default()
                    .push((ports.len(), false, from.y));
                ports.push((index, from, to, across));
            }
        }
        // A projected field can also be a join endpoint. Separate the lines within
        // its row, ordered by the other endpoint to avoid unnecessary crossings.
        for group in endpoints.values_mut().filter(|g| g.len() > 1) {
            group.sort_by(|a, b| a.2.total_cmp(&b.2));
            let step = ROW * 0.5 / (group.len() - 1) as f32;
            for (n, &(i, start, _)) in group.iter().enumerate() {
                let (_, from, to, _) = &mut ports[i];
                let p = if start { from } else { to };
                p.y += n as f32 * step - ROW * 0.25;
            }
        }
        for &(_, a, b, across) in &ports {
            if across {
                let (left, right) = if a.x < b.x { (a, b) } else { (b, a) };
                left_rows.insert(left.y.round() as i32);
                right_rows.insert(right.y.round() as i32);
            }
        }
        for (index, from, to, across) in ports {
            let e = &self.links[index];
            let lane = (lines.len() % 9) as f32;
            let mid = if across {
                // Keep the bend in clear space when a neighbour moves into the gap.
                let (mut left, mut right) = (from.x.min(to.x), from.x.max(to.x));
                for (card, p) in positions.iter().enumerate() {
                    if e.touches(card) || bottoms[card] < from.y.min(to.y) || p.y > from.y.max(to.y)
                    {
                        continue;
                    }
                    if p.x <= left && p.x + WIDTH > left {
                        left = p.x + WIDTH;
                    } else if p.x + WIDTH >= right && p.x < right {
                        right = p.x;
                    }
                }
                if right - left < 28. {
                    (from.x + to.x) * 0.5
                } else {
                    let (l, r) = if from.x < to.x {
                        (from, to)
                    } else {
                        (to, from)
                    };
                    let fraction = match (
                        right_rows.contains(&(l.y.round() as i32)),
                        left_rows.contains(&(r.y.round() as i32)),
                    ) {
                        (true, false) => 0.18 + (lane % 4.) * 0.055,
                        (false, true) => 0.82 - (lane % 4.) * 0.055,
                        _ => 0.25 + lane * 0.0625,
                    };
                    left + (right - left) * fraction
                }
            } else if positions[e.child].x == from.x {
                from.x.min(to.x) - 26. - (lane % 5.) * 6.
            } else {
                from.x.max(to.x) + 26. + (lane % 5.) * 6.
            };
            lines.push(Route {
                index,
                points: [from, point(mid, from.y), point(mid, to.y), to],
            });
        }
        lines
    }
}
#[derive(Clone)]
pub(super) struct Route {
    pub index: usize,
    pub points: [Pos; 4],
}
impl Route {
    pub fn hit(&self, p: Pos, tolerance: f32) -> bool {
        self.points.windows(2).any(|s| {
            p.x >= s[0].x.min(s[1].x) - tolerance
                && p.x <= s[0].x.max(s[1].x) + tolerance
                && p.y >= s[0].y.min(s[1].y) - tolerance
                && p.y <= s[0].y.max(s[1].y) + tolerance
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_join_and_an_output_at_the_same_field_keep_separate_endpoints() {
        let mut g = Graph::demo();
        let order = [0, 1, 2, 3];
        g.links = [Relation::Flow, Relation::Compare]
            .into_iter()
            .enumerate()
            .map(|(i, relation)| Link {
                relation,
                name: String::new(),
                child: i * 2,
                parent: 1,
                pairs: vec![(0, 0)],
                sample: None,
            })
            .collect();
        let at = g.arrange_flow(&order, false);
        let lines = g.routes(&at, false);
        let center = at[1].y + g.tables[1].port(0, false);
        assert_eq!(lines[0].points[3].y, center - ROW * 0.25);
        assert_eq!(lines[1].points[3].y, center + ROW * 0.25);
    }

    #[test]
    fn flow_rows_keep_dependencies_apart_and_route_row_inputs_outside_cards() {
        let mut g = Graph::demo();
        let order: Vec<_> = (0..g.tables.len()).rev().collect();
        g.links.clear();
        for side in 0..2 {
            g.links.push(Link {
                relation: Relation::Flow,
                name: "Output".into(),
                child: order[side],
                parent: order[side + 2],
                pairs: vec![(usize::MAX, usize::MAX)],
                sample: None,
            });
            assert!(g.label(side).ends_with("(rows)"));
        }
        for keys in [true, false] {
            let at = g.arrange_flow(&order, keys);
            for row in order.windows(3) {
                assert!(at[row[0]].y + g.tables[row[0]].height(keys) < at[row[2]].y);
            }
            let lines = g.routes(&at, keys);
            assert_eq!(lines[0].points[0].y, at[order[0]].y + HEAD * 0.5);
            assert!(lines[0].points[1].x < at[order[0]].x);
            assert!(lines[1].points[1].x > at[order[1]].x + WIDTH);
        }
    }

    #[test]
    fn aligned_keys_on_different_links_leave_space_between_bends() {
        let mut g = Graph::demo();
        let mut at = g.arrange(false);
        let orders = TableId::Orders as usize;
        let customers = TableId::Customers as usize;
        let warehouse = TableId::Warehouses as usize;
        at[orders] = point(0., 0.);
        at[customers] = point(WIDTH + 144., 0.);
        at[warehouse] = point(WIDTH + 144., 200.);
        // customers.id and orders.id align, but both point to different rows.
        g.links[1] = Link {
            relation: Relation::Key {
                optional: false,
                unique: false,
            },
            name: "fixture".into(),
            child: warehouse,
            parent: orders,
            pairs: vec![(0, 0)],
            sample: None,
        };
        let lines = g.routes(&at, false);
        assert_eq!(lines[0].points[3].y, lines[1].points[3].y);
        assert!(lines[0].points[2].x > lines[1].points[2].x + 20.);
    }

    #[test]
    fn shifted_table_does_not_route_behind_its_neighbour() {
        let g = Graph::demo();
        let mut at = g.arrange(false);
        let customer = TableId::Customers as usize;
        let warehouse = TableId::Warehouses as usize;
        at[customer] = point(660., 0.);
        at[warehouse] = point(364., 112.);
        at[TableId::Orders as usize] = point(0., 98.);
        let r = &g.routes(&at, false)[0];
        assert!(r.points[1].x < at[warehouse].x);
    }
    #[test]
    fn composite_routes_land_on_the_ordered_rows_after_drag_and_filter() {
        let g = Graph::demo();
        assert_eq!(g.links.len(), 2);
        for keys in [false, true] {
            let mut at = g.arrange(keys);
            let t = TableId::Orders as usize;
            at[t].y += 85.;
            let lines = g.routes(&at, keys);
            assert_eq!(lines.len(), 3);
            assert_eq!(lines[1].index, lines[2].index);
            assert_eq!(lines[2].points[0].y - lines[1].points[0].y, ROW);
            assert!(lines[0].hit(lines[0].points[1], 2.));
            assert!(g.links[1].includes(t, 3));
            assert!(!g.links[1].includes(t, 1));
            assert!(
                !g.links
                    .iter()
                    .any(|e| e.touches(TableId::OrderStatuses as usize))
            );
        }
    }
}
