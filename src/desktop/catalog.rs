use super::profile::Engine;

pub const MAX_BRANCHES: usize = 2;
pub const PAGE_SIZE: usize = 3;

pub struct CatalogFixture {
    pub singular: &'static str,
    pub plural: &'static str,
    pub branches: &'static [Branch],
}

impl CatalogFixture {
    pub fn default_scope(&self) -> &'static str {
        self.branches[0].leaves[0]
    }
}

pub struct Branch {
    pub name: &'static str,
    leaves: &'static [&'static str],
}

impl Branch {
    pub(super) fn total(&self) -> usize {
        self.leaves.len()
    }

    pub fn contains_name(&self, name: &str, matches: impl Fn(&str, &str) -> bool) -> bool {
        self.leaves.iter().any(|leaf| matches(leaf, name))
    }

    fn matches<'a>(&'a self, filter: &'a str) -> impl Iterator<Item = Leaf> + 'a {
        let show_branch = contains(self.name, filter);
        self.leaves
            .iter()
            .copied()
            .enumerate()
            .filter(move |(_, name)| show_branch || contains(name, filter))
    }

    pub fn has_matches(&self, filter: &str) -> bool {
        self.matches(filter).next().is_some()
    }

    fn mask(&self) -> u16 {
        assert!(self.leaves.len() < u16::BITS as usize);
        (1 << self.leaves.len()) - 1
    }

    pub fn page(&self, filter: &str, offset: usize) -> Page {
        let total = self.matches(filter).count();
        let offset = offset.min(total.saturating_sub(1)) / PAGE_SIZE * PAGE_SIZE;
        Page {
            rows: self.matches(filter).skip(offset).take(PAGE_SIZE).collect(),
            offset,
            total,
        }
    }
}

fn contains(name: &str, filter: &str) -> bool {
    // Fixture names and the user-facing lexical match are ASCII case-insensitive.
    name.as_bytes()
        .windows(filter.len().max(1))
        .any(|part| part.eq_ignore_ascii_case(filter.as_bytes()))
        || filter.is_empty()
}

pub type Leaf = (usize, &'static str);

pub struct Page {
    pub rows: Vec<Leaf>,
    pub offset: usize,
    pub total: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatalogScope([u16; MAX_BRANCHES]);

impl Default for CatalogScope {
    fn default() -> Self {
        Self([1, 0])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupSelection {
    None,
    Partial,
    All,
}

impl CatalogScope {
    pub fn includes_default(self) -> bool {
        self.includes(0, 0)
    }

    pub fn includes(self, branch: usize, leaf: usize) -> bool {
        self.0[branch] & (1 << leaf) != 0
    }

    pub fn group(self, branch: usize, fixture: &Branch) -> GroupSelection {
        let mask = fixture.mask();
        match self.0[branch] & mask {
            0 => GroupSelection::None,
            selected if selected == mask => GroupSelection::All,
            _ => GroupSelection::Partial,
        }
    }

    pub fn set_group(&mut self, branch: usize, fixture: &Branch, checked: bool) {
        self.0[branch] = if checked { fixture.mask() } else { 0 };
    }

    pub fn set_leaf(&mut self, branch: usize, fixture: &Branch, leaf: usize, checked: bool) {
        if leaf < fixture.leaves.len() {
            if checked {
                self.0[branch] |= 1 << leaf;
            } else {
                self.0[branch] &= !(1 << leaf);
            }
        }
    }

    pub fn selected(self, fixture: &CatalogFixture) -> impl Iterator<Item = (usize, Leaf)> + '_ {
        fixture
            .branches
            .iter()
            .enumerate()
            .flat_map(move |(branch, group)| {
                group
                    .leaves
                    .iter()
                    .copied()
                    .enumerate()
                    .filter(move |&(leaf, _)| self.includes(branch, leaf))
                    .map(move |leaf| (branch, leaf))
            })
    }

    pub fn summary(self, fixture: &CatalogFixture) -> String {
        let count: u32 = fixture
            .branches
            .iter()
            .enumerate()
            .map(|(branch, group)| (self.0[branch] & group.mask()).count_ones())
            .sum();
        match count {
            0 => format!("No {} selected.", fixture.plural),
            1 if self.includes_default() => format!(
                "Showing the default {} ({}).",
                fixture.singular, fixture.branches[0].leaves[0]
            ),
            1 => format!("Showing 1 {}.", fixture.singular),
            count => format!("Showing {count} {}.", fixture.plural),
        }
    }
}

pub fn fixture(engine: Engine) -> CatalogFixture {
    match engine {
        Engine::Postgres => CatalogFixture {
            singular: "schema",
            plural: "schemas",
            branches: &[
                Branch {
                    name: "Sample database",
                    leaves: &[
                        "public",
                        "analytics",
                        "billing",
                        "reporting",
                        "sales",
                        "staging",
                        "support",
                    ],
                },
                Branch {
                    name: "Archive database",
                    leaves: &["audit", "history"],
                },
            ],
        },
        Engine::Mysql => CatalogFixture {
            singular: "database",
            plural: "databases",
            branches: &[Branch {
                name: "MySQL server",
                leaves: &["shop", "analytics", "billing", "reporting", "staging"],
            }],
        },
        Engine::SqlServer => CatalogFixture {
            singular: "schema",
            plural: "schemas",
            branches: &[
                Branch {
                    name: "Sample database",
                    leaves: &["dbo", "analytics", "billing", "reporting", "sales"],
                },
                Branch {
                    name: "Archive database",
                    leaves: &["audit", "history"],
                },
            ],
        },
        Engine::Sqlite => CatalogFixture {
            singular: "namespace",
            plural: "namespaces",
            branches: &[Branch {
                name: "SQLite file",
                leaves: &["main", "temp", "fixtures"],
            }],
        },
        Engine::Mongo => CatalogFixture {
            singular: "collection",
            plural: "collections",
            branches: &[
                Branch {
                    name: "Shop database",
                    leaves: &["customers", "orders", "products", "returns", "sessions"],
                },
                Branch {
                    name: "Sandbox database",
                    leaves: &["events", "imports"],
                },
            ],
        },
        Engine::Redis => CatalogFixture {
            singular: "keyspace view",
            plural: "keyspace views",
            branches: &[Branch {
                name: "Redis DB 0",
                leaves: &["demo:*", "cache:*", "session:*", "queue:*"],
            }],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_groups_include_unloaded_children() {
        for engine in Engine::ALL {
            let catalog = fixture(engine);
            assert!(catalog.branches.len() <= MAX_BRANCHES);
            assert!(
                catalog
                    .branches
                    .iter()
                    .all(|branch| !branch.leaves.is_empty())
            );
            let group = &catalog.branches[0];
            assert_eq!(group.total(), group.page("", 0).total);
            let mut scope = CatalogScope::default();
            assert!(scope.includes_default());
            assert_eq!(scope.group(0, group), GroupSelection::Partial);
            assert!(scope.summary(&catalog).contains(group.leaves[0]));

            scope.set_group(0, group, true);
            assert_eq!(scope.group(0, group), GroupSelection::All);
            assert!(scope.includes(0, group.leaves.len() - 1));
            scope.set_group(0, group, false);
            assert!(!scope.includes_default());
            assert_eq!(
                scope.summary(&catalog),
                format!("No {} selected.", catalog.plural)
            );
        }
    }

    #[test]
    fn pages_keep_stable_leaf_ids_and_search_matches_unloaded_rows() {
        let catalog = fixture(Engine::Postgres);
        let branch = &catalog.branches[0];
        let first = branch.page("", 0);
        let second = branch.page("", PAGE_SIZE);
        let last = branch.page("", usize::MAX);
        assert_eq!(first.rows.len(), PAGE_SIZE);
        assert_eq!(second.rows[0], (3, "reporting"));
        assert_eq!(last.rows, [(6, "support")]);
        assert_eq!(last.total, 7);
        assert_eq!(branch.page("SuPpOrT", 0).rows, last.rows);
        assert_eq!(branch.page("sample DATA", 0).rows, first.rows);
        assert!(!branch.has_matches("missing"));
    }
}
