//! A disposable projection of the ER graph for one SQL preview. Each alias has its own card.
//! SQL-only equality lines exist in this projection only and cannot set key flags.
use super::graph::{Field, Graph, Link, Relation, Table};
use crate::desktop::profile::Engine;
use std::collections::{BTreeMap, BTreeSet};

/// UI gestures identify diagram cards only. The preview owns the mapping to
/// the parsed statement and the permission to request a read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Inspect {
    Output(usize),
    Join(usize),
}

#[derive(Default)]
pub(super) struct Actions {
    pub outputs: BTreeSet<usize>,
    pub joins: BTreeMap<usize, Vec<usize>>,
}

impl Actions {
    pub fn edge(&self, a: usize, b: usize) -> Option<Inspect> {
        [(a, b), (b, a)].into_iter().find_map(|(left, right)| {
            self.joins
                .get(&right)?
                .contains(&left)
                .then_some(Inspect::Join(right))
        })
    }
}

#[derive(Default, Debug)]
pub(in crate::desktop) struct Trace {
    pub cross: bool,
    pub blocks: Vec<Block>,
    pub derived: BTreeMap<usize, usize>,
    pub predicates: Vec<(usize, usize, Option<usize>)>,
    // A recursive step feeds its next iteration independently of the
    // acyclic order used to populate the cards.
    pub feedback: Vec<(usize, usize)>,
    pub order: Vec<usize>,
    pub labels: BTreeMap<usize, &'static str>,
    pub sources: Vec<Source>,
    // Unique occurrence IDs distinguish repeated column references.
    pub fields: BTreeMap<usize, Column>,
    pub equalities: Vec<(usize, usize)>,
    pub using: Vec<(usize, String)>,
    pub outputs: Vec<String>,
    pub joins: Vec<usize>,
}
#[derive(Debug, Default)]
pub(in crate::desktop) struct Block {
    pub parent: Option<usize>,
    pub query_id: Option<usize>,
    pub member: bool,
    pub join_inputs: Vec<(usize, usize)>,
    pub union: bool,
    pub rename: Vec<String>,
    pub refs: BTreeSet<usize>,
    pub sources: Vec<usize>,
    pub outputs: Vec<Output>,
    pub aliases: Vec<String>,
}
#[derive(Debug, Default)]
pub(in crate::desktop) struct Output {
    pub name: String,
    pub refs: Vec<usize>,
    pub scalars: Vec<usize>,
}
#[derive(Debug)]
pub(in crate::desktop) struct Source {
    pub schema: Option<String>,
    pub table: String,
    pub alias: Option<String>,
}
#[derive(Debug)]
pub(in crate::desktop) struct Column {
    pub schema: Option<String>,
    pub qualifier: Option<String>,
    pub may_be_output: bool,
    pub name: Option<String>,
}

type Port = (usize, usize);

#[derive(Default)]
pub(super) struct Overlay {
    pub order: Vec<usize>,
    pub aliases: BTreeMap<usize, (String, String)>,
    pub declared: usize,
    pub labels: BTreeMap<usize, &'static str>,
    pub incomplete: bool,
    pub missing_column: Option<String>,
}

fn unique(mut items: impl Iterator<Item = usize>) -> Option<usize> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

fn pair(a: Port, b: Port) -> (Port, Port) {
    (a.min(b), a.max(b))
}

impl Trace {
    pub(super) fn compact(&self, graph: &Graph) -> bool {
        graph.tables.iter().any(|table| table.fields.len() > 10)
            || (!graph.limited && graph.tables.len() >= 8 && self.blocks.iter().any(|b| b.union))
    }

    pub(super) fn project(&self, catalog: &Graph, engine: Engine) -> (Graph, Overlay) {
        let same = |a: &str, b: &str| match engine {
            Engine::Sqlite | Engine::SqlServer => a.eq_ignore_ascii_case(b),
            _ => a == b,
        };
        let (mut graph, origins) = self.cards(catalog, same);
        let flows = self.expand(&mut graph, same);
        let (pairs, resolved) = self.resolve(&mut graph, same);
        let mut order = vec![];
        for id in &self.order {
            order.extend(
                self.blocks[*id]
                    .sources
                    .iter()
                    .copied()
                    .filter(|i| !self.derived.contains_key(i)),
            );
            order.extend(
                self.derived
                    .iter()
                    .filter_map(|(&i, owner)| (owner == id).then_some(i)),
            );
        }
        let mut overlay = Overlay {
            order,
            // Unresolved references are appended after the catalog fields.
            // Only name one when we have a complete catalog for its table.
            missing_column: if catalog.limited {
                None
            } else {
                origins.iter().enumerate().find_map(|(index, origin)| {
                    let known = catalog.tables[(*origin)?].fields.len();
                    let column = graph.tables[index].fields.get(known)?;
                    Some(format!("{}.{}", self.sources[index].table, column.name))
                })
            },
            incomplete: graph.limited
                || self
                    .joins
                    .iter()
                    .any(|right| !pairs.iter().any(|(_, b)| b.0 == *right)),
            aliases: self
                .sources
                .iter()
                .enumerate()
                .filter_map(|(i, s)| s.alias.clone().map(|a| (i, (s.table.clone(), a))))
                .collect(),
            labels: self.labels.clone(),
            declared: connect(&mut graph, catalog, &origins, &pairs),
        };
        self.connect_flows(&mut graph, flows, &resolved);
        overlay.incomplete |= graph.limited;
        (graph, overlay)
    }

    fn cards(
        &self,
        catalog: &Graph,
        same: impl Fn(&str, &str) -> bool,
    ) -> (Graph, Vec<Option<usize>>) {
        let mut graph = Graph {
            limited: catalog.limited,
            ..Graph::default()
        };
        let mut origins = vec![];
        // Bound expansion even if the query aliases a very wide table many times.
        let mut remaining = 1024;
        for (index, source) in self.sources.iter().enumerate() {
            if self.derived.contains_key(&index) {
                origins.push(None);
                let name = match &source.alias {
                    Some(a) => format!("{}  ·  {a}", source.table),
                    None => source.table.clone(),
                };
                graph.tables.push(Table {
                    name,
                    identity: None,
                    used: Some(BTreeSet::new()),
                    fields: vec![],
                });
                continue;
            }
            let origin = unique(catalog.tables.iter().enumerate().filter_map(|(i, t)| {
                let (schema, name) = t.identity.as_ref()?;
                (same(&source.table, name)
                    && source.schema.as_ref().is_none_or(|s| same(s, schema)))
                .then_some(i)
            }))
            .filter(|&i| {
                let len = catalog.tables[i].fields.len();
                len > 0 && len <= remaining
            });
            origins.push(origin);
            let mut table = if let Some(i) = origin {
                let t = &catalog.tables[i];
                remaining -= t.fields.len();
                Table {
                    name: source
                        .schema
                        .as_ref()
                        .map_or_else(|| source.table.clone(), |s| format!("{s}.{}", source.table)),
                    identity: None,
                    used: Some(BTreeSet::new()),
                    fields: t.fields.clone(),
                }
            } else {
                graph.limited = true;
                let name = match &source.schema {
                    Some(s) => format!("{s}.{}", source.table),
                    None => source.table.clone(),
                };
                Table {
                    name,
                    identity: None,
                    used: Some(BTreeSet::new()),
                    fields: vec![],
                }
            };
            if let Some(alias) = &source.alias {
                table.name = format!("{alias}  ·  {}", table.name);
            }
            graph.tables.push(table);
        }

        (graph, origins)
    }

    fn expand(&self, g: &mut Graph, same: impl Fn(&str, &str) -> bool) -> Vec<(Input, Port)> {
        let mut flows = vec![];
        let mut budget = 512usize;
        for &id in &self.order {
            let b = &self.blocks[id];
            for (&i, _) in self.derived.iter().filter(|(_, owner)| **owner == id) {
                if b.union {
                    // UNION aligns by position, including expanded wildcards.
                    let first = b.sources[0];
                    let width = g.tables[first].fields.len();
                    if b.sources.iter().any(|&j| g.tables[j].fields.len() != width) {
                        g.limited = true;
                        continue;
                    }
                    for k in 0..width {
                        if budget == 0 {
                            g.limited = true;
                            break;
                        }
                        let name = g.tables[first].fields[k].name.clone();
                        let dest = add_output(g, i, name);
                        for &j in &b.sources {
                            flows.push((Input::Port((j, k)), dest));
                        }
                        budget -= 1;
                    }
                }
                for output in &b.outputs {
                    if budget == 0 {
                        g.limited = true;
                        break;
                    }
                    if output.name == "*" {
                        let q = output
                            .refs
                            .first()
                            .and_then(|r| self.fields.get(r))
                            .and_then(|f| f.qualifier.as_ref());
                        for &j in &b.sources {
                            let src = &self.sources[j];
                            if q.is_some_and(|q| !same(q, src.alias.as_ref().unwrap_or(&src.table)))
                            {
                                continue;
                            }
                            for k in 0..g.tables[j].fields.len() {
                                if budget == 0 {
                                    g.limited = true;
                                    break;
                                }
                                let name = g.tables[j].fields[k].name.clone();
                                let dest = add_output(g, i, name);
                                flows.push((Input::Port((j, k)), dest));
                                budget -= 1;
                            }
                        }
                        continue;
                    }
                    let dest = add_output(g, i, output.name.clone());
                    budget -= 1;
                    for &r in &output.refs {
                        flows.push((Input::Field(r), dest));
                    }
                    for &j in &output.scalars {
                        if g.tables[j].fields.len() == 1 {
                            flows.push((Input::Port((j, 0)), dest));
                        } else {
                            g.limited = true;
                        }
                    }
                    if output.refs.is_empty() && output.scalars.is_empty() && dest.1 == 0 {
                        for &j in &b.sources {
                            flows.push((Input::Port((j, usize::MAX)), (i, usize::MAX)));
                        }
                    }
                }
                if !b.rename.is_empty() {
                    if b.rename.len() == g.tables[i].fields.len() {
                        for (field, name) in g.tables[i].fields.iter_mut().zip(&b.rename) {
                            field.name.clone_from(name);
                        }
                    } else {
                        g.limited = true;
                    }
                }
            }
        }
        for &(step, seed) in &self.feedback {
            if g.tables[step].fields.len() == g.tables[seed].fields.len() {
                for k in 0..g.tables[seed].fields.len() {
                    flows.push((Input::Port((step, k)), (seed, k)));
                }
            } else {
                g.limited = true;
            }
        }
        flows
    }

    fn connect_flows(
        &self,
        g: &mut Graph,
        flows: Vec<(Input, Port)>,
        resolved: &BTreeMap<usize, Port>,
    ) {
        let mut edges = BTreeSet::new();
        for (src, to) in flows {
            let from = match src {
                Input::Port(p) => Some(p),
                Input::Field(r) => resolved.get(&r).copied(),
            };
            if let Some(from) = from {
                edges.insert((from, to));
            }
        }
        for &(i, outer, compare) in &self.predicates {
            if let Some(&to) = compare.and_then(|r| resolved.get(&r))
                && g.tables[i].fields.len() == 1
            {
                edges.insert(((i, 0), to));
            } else {
                for (&j, &owner) in &self.derived {
                    if owner == outer {
                        edges.insert(((i, usize::MAX), (j, usize::MAX)));
                    }
                }
            }
        }
        for (n, ((child, x), (parent, y))) in edges.into_iter().enumerate() {
            if n >= 256 {
                g.limited = true;
                break;
            }
            g.links.push(Link {
                relation: Relation::Flow,
                name: "Output".into(),
                child,
                parent,
                pairs: vec![(x, y)],
                sample: None,
            });
        }
    }

    fn resolve(
        &self,
        graph: &mut Graph,
        same: impl Fn(&str, &str) -> bool,
    ) -> (BTreeSet<(Port, Port)>, BTreeMap<usize, Port>) {
        let known = !graph.limited;
        let mut resolved = BTreeMap::new();
        let mut pairs = BTreeSet::new();
        let mut stars = BTreeSet::new();
        let mark = |i: usize, name: &str, graph: &mut Graph| {
            let fields = &mut graph.tables[i].fields;
            let index = fields
                .iter()
                .position(|f| same(&f.name, name))
                .unwrap_or_else(|| {
                    graph.limited = true;
                    fields.push(Field {
                        name: name.to_owned(),
                        pk: false,
                        fk: false,
                        target: false,
                    });
                    fields.len() - 1
                });
            graph.tables[i].used.get_or_insert_default().insert(index);
            (i, index)
        };
        for (&offset, column) in &self.fields {
            let mut scope = self.blocks.iter().position(|b| b.refs.contains(&offset));
            let mut local = Vec::new();
            loop {
                if let Some(b) = scope {
                    local.clone_from(&self.blocks[b].sources);
                    if let Some(parent) = self.blocks[b].parent
                        && column.qualifier.as_ref().is_some_and(|q| {
                            !local.iter().any(|&i| {
                                let s = &self.sources[i];
                                same(q, s.alias.as_ref().unwrap_or(&s.table))
                            })
                        })
                    {
                        scope = Some(parent);
                        continue;
                    }
                } else {
                    local.extend(0..self.sources.len());
                }
                break;
            }
            let matches = local.iter().copied().filter(|&i| {
                let source = &self.sources[i];
                if let Some(q) = &column.qualifier {
                    if !same(q, source.alias.as_ref().unwrap_or(&source.table)) {
                        return false;
                    }
                    if let Some(schema) = &column.schema
                        && (source.alias.is_some()
                            || !source.schema.as_ref().is_some_and(|s| same(s, schema)))
                    {
                        return false;
                    }
                } else if let Some(name) = &column.name
                    && local.len() > 1
                    && (!known || !graph.tables[i].fields.iter().any(|f| same(name, &f.name)))
                {
                    return false;
                }
                true
            });
            if let Some(name) = &column.name {
                if column.may_be_output
                    && column.qualifier.is_none()
                    && scope
                        .map_or(&self.outputs, |id| &self.blocks[id].aliases)
                        .iter()
                        .any(|o| same(o, name))
                {
                    continue;
                }
                if let Some(i) = unique(matches) {
                    if graph.tables[i]
                        .fields
                        .iter()
                        .filter(|f| same(&f.name, name))
                        .count()
                        > 1
                    {
                        graph.limited = true;
                        continue;
                    }
                    resolved.insert(offset, mark(i, name, graph));
                } else if !self.using.iter().any(|(_, n)| same(n, name)) {
                    graph.limited = true;
                }
            } else {
                let indices = if column.qualifier.is_some() {
                    unique(matches).into_iter().collect::<Vec<_>>()
                } else {
                    matches.collect()
                };
                if indices.is_empty() {
                    graph.limited = true;
                }
                stars.extend(indices);
            }
        }
        for &(a, b) in &self.equalities {
            if let (Some(&a), Some(&b)) = (resolved.get(&a), resolved.get(&b))
                && a.0 != b.0
            {
                pairs.insert(pair(a, b));
            }
        }
        for (right, name) in &self.using {
            let candidates = self
                .blocks
                .iter()
                .find(|b| b.sources.contains(right))
                .map(|b| {
                    b.sources
                        .iter()
                        .copied()
                        .take_while(|i| i != right)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_else(|| (0..*right).collect());
            let left = if candidates.len() == 1 {
                candidates.first().copied()
            } else {
                unique(candidates.into_iter().filter(|&i| {
                    known && graph.tables[i].fields.iter().any(|f| same(name, &f.name))
                }))
            };
            let b = mark(*right, name, graph);
            if let Some(i) = left {
                pairs.insert(pair(mark(i, name, graph), b));
            } else {
                graph.limited = true;
            }
        }

        for i in stars {
            graph.tables[i].used = Some((0..graph.tables[i].fields.len()).collect());
        }
        (pairs, resolved)
    }
}

enum Input {
    Field(usize),
    Port(Port),
}
fn add_output(graph: &mut Graph, i: usize, name: String) -> Port {
    let table = &mut graph.tables[i];
    let k = table.fields.len();
    table.fields.push(Field {
        name,
        pk: false,
        fk: false,
        target: false,
    });
    table.used.get_or_insert_default().insert(k);
    (i, k)
}

// Match a whole constraint in either SQL operand order, within one pair of aliases.
fn connect(
    graph: &mut Graph,
    catalog: &Graph,
    origins: &[Option<usize>],
    pairs: &BTreeSet<(Port, Port)>,
) -> usize {
    let mut matched = BTreeSet::new();
    let connections: BTreeSet<_> = pairs.iter().map(|&(a, b)| (a.0, b.0)).collect();
    for (a, b) in connections {
        for (child, parent) in [(a, b), (b, a)] {
            for key in &catalog.links {
                if origins[child] != Some(key.child) || origins[parent] != Some(key.parent) {
                    continue;
                }
                let endpoints = key
                    .pairs
                    .iter()
                    .map(|&(x, y)| pair((child, x), (parent, y)));
                if endpoints.clone().all(|p| pairs.contains(&p)) {
                    matched.extend(endpoints);
                    graph.links.push(Link {
                        relation: key.relation,
                        name: key.name.clone(),
                        child,
                        parent,
                        pairs: key.pairs.clone(),
                        sample: None,
                    });
                }
            }
        }
    }
    let declared = graph.links.len();
    for &((child, x), (parent, y)) in pairs.difference(&matched) {
        graph.links.push(Link {
            relation: Relation::Compare,
            name: String::new(),
            child,
            parent,
            pairs: vec![(x, y)],
            sample: None,
        });
    }
    declared
}

#[cfg(test)]
impl Trace {
    pub(in crate::desktop) fn routes_for_test(&self) -> Vec<String> {
        let (g, _) = self.project(&Graph::demo(), Engine::Postgres);
        g.links
            .iter()
            .enumerate()
            .map(|(i, e)| {
                if e.pairs
                    .iter()
                    .any(|&(a, b)| a == usize::MAX || b == usize::MAX)
                {
                    return "row dependency".into();
                }
                g.label(i)
            })
            .collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_union_diagrams_default_to_used_fields_only_with_complete_metadata() {
        let mut graph = Graph::demo();
        graph.tables.extend(Graph::demo().tables);
        graph.tables.extend(Graph::demo().tables);
        let mut t = Trace::default();
        assert!(!t.compact(&graph));
        t.blocks.push(Block {
            union: true,
            ..Default::default()
        });
        assert!(t.compact(&graph));
        graph.limited = true;
        assert!(!t.compact(&graph));
    }

    fn used(graph: &Graph) -> BTreeSet<Port> {
        graph
            .tables
            .iter()
            .enumerate()
            .flat_map(|(i, t)| t.visible(true).map(move |(j, _)| (i, j)))
            .collect()
    }

    fn example(tables: &[&str], columns: &[(&str, &str)], equalities: &[(usize, usize)]) -> Trace {
        Trace {
            sources: tables
                .iter()
                .enumerate()
                .map(|(i, name)| Source {
                    schema: None,
                    table: name.to_string(),
                    alias: Some(["a", "b", "c"][i].into()),
                })
                .collect(),
            fields: columns
                .iter()
                .enumerate()
                .map(|(i, &(q, name))| {
                    (
                        i,
                        Column {
                            schema: None,
                            may_be_output: false,
                            qualifier: (!q.is_empty()).then(|| q.to_string()),
                            name: (name != "*").then(|| name.to_string()),
                        },
                    )
                })
                .collect(),
            joins: (1..tables.len()).collect(),
            equalities: equalities.to_vec(),
            ..Trace::default()
        }
    }

    #[test]
    fn highlights_only_used_columns_and_complete_declared_keys() {
        let catalog = Graph::demo();
        let mut t = example(
            &["customers", "orders", "warehouses"],
            &[
                ("a", "name"),
                ("b", "customer_id"),
                ("a", "id"),
                ("b", "status_code"),
                ("b", "tenant_id"),
                ("c", "tenant_id"),
                ("b", "warehouse_code"),
                ("c", "code"),
            ],
            &[(2, 1), (5, 4), (6, 7)],
        );
        let (graph, overlay) = t.project(&catalog, Engine::Postgres);
        assert_eq!((overlay.declared, graph.links.len()), (2, 2));
        assert_eq!((graph.links[0].child, graph.links[0].parent), (1, 0));
        assert_eq!(graph.links[1].pairs.len(), 2);
        assert_eq!(used(&graph).len(), 8);
        assert!(!used(&graph).contains(&(1, 0)));
        let routes = |compact| graph.routes(&graph.arrange(compact), compact);
        assert_eq!(routes(true).len(), 3);
        // Compare the row relative to the card. The whole card can move
        // when a neighbor gets shorter in compact mode.
        let port = |compact| routes(compact)[0].points[0].y - graph.arrange(compact)[1].y;
        assert_eq!(port(false) - port(true), super::super::graph::ROW);
        assert!(!overlay.incomplete);
        t.equalities.pop();
        let (graph, overlay) = t.project(&catalog, Engine::Postgres);
        assert_eq!((overlay.declared, graph.links.len()), (1, 2));
        assert_eq!(graph.links[1].pairs.len(), 1);
        assert_eq!(catalog.links[1].pairs.len(), 2);
    }

    #[test]
    fn reports_unknown_column_only_when_catalog_can_confirm_it() {
        let t = example(&["customers"], &[("", "emai")], &[]);
        let (_, overlay) = t.project(&Graph::demo(), Engine::SqlServer);
        assert_eq!(overlay.missing_column.as_deref(), Some("customers.emai"));
        assert!(overlay.incomplete);
        let (_, overlay) = t.project(&Graph::default(), Engine::SqlServer);
        assert!(overlay.missing_column.is_none());
    }

    #[test]
    fn separates_self_join_aliases_and_never_invents_keys() {
        let t = example(
            &["customers", "customers"],
            &[("a", "name"), ("b", "name"), ("b", "id")],
            &[(0, 1)],
        );
        for catalog in [Graph::default(), Graph::demo()] {
            let (graph, overlay) = t.project(&catalog, Engine::Sqlite);
            assert_ne!(graph.tables[0].name, graph.tables[1].name);
            assert_eq!((overlay.declared, graph.links.len()), (0, 1));
            assert_eq!(used(&graph).len(), 3);
            assert!(!graph.tables[0].fields.iter().any(|f| f.fk));
            assert_eq!(overlay.incomplete, catalog.tables.is_empty());
        }
    }

    #[test]
    fn wildcard_using_and_ambiguous_columns_respect_scope() {
        let mut catalog = Graph::demo();
        let mut t = example(
            &["customers", "orders"],
            &[("a", "*"), ("", "id"), ("", "status_code")],
            &[],
        );
        let (graph, overlay) = t.project(&catalog, Engine::Postgres);
        assert_eq!(
            used(&graph),
            BTreeSet::from([(0, 0), (0, 1), (0, 2), (1, 4)])
        );
        assert!(overlay.incomplete);
        t.using.push((1, "id".into()));
        let (graph, overlay) = t.project(&catalog, Engine::Postgres);
        assert!(!overlay.incomplete);
        assert_eq!(graph.links[0].pairs, [(0, 0)]);
        assert_eq!(overlay.declared, 0);

        let mut other = Graph::demo().tables.remove(0);
        other.identity = Some(("other".into(), "customers".into()));
        catalog.tables.push(other);
        let mut t = example(
            &["customers", "orders"],
            &[("a", "id"), ("b", "customer_id")],
            &[(0, 1)],
        );
        let (_, overlay) = t.project(&catalog, Engine::Postgres);
        assert!(overlay.incomplete);
        assert_eq!(overlay.declared, 0);
        t.sources[0].schema = Some("other".into());
        let (_, overlay) = t.project(&catalog, Engine::Postgres);
        assert!(!overlay.incomplete);
        assert_eq!(overlay.declared, 0);
    }
}
