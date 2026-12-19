//! Read-only relationship metadata and related rows for the default relational sample scope.

use std::fmt;

const PREVIEW_LIMIT: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableId {
    Customers,
    Warehouses,
    OrderStatuses,
    Orders,
}

impl TableId {
    pub const ALL: [Self; 4] = [
        Self::Customers,
        Self::Warehouses,
        Self::OrderStatuses,
        Self::Orders,
    ];

    pub fn table(self) -> &'static Table {
        &TABLES[self as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Integer(u32),
    Text(&'static str),
    Null,
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Integer(value) => write!(f, "{value}"),
            Self::Text(value) => f.write_str(value),
            Self::Null => f.write_str("NULL"),
        }
    }
}

pub struct Column {
    pub name: &'static str,
    pub primary: bool,
}

impl Column {
    const fn primary(name: &'static str) -> Self {
        Self {
            name,
            primary: true,
        }
    }

    const fn value(name: &'static str) -> Self {
        Self {
            name,
            primary: false,
        }
    }
}

pub type Row = &'static [Value];

pub struct Table {
    pub name: &'static str,
    pub columns: &'static [Column],
    pub rows: &'static [Row],
    pub identity: &'static [usize],
}

impl Table {
    pub fn row_label(&self, row: Row) -> String {
        if self.name == "customers" {
            return format!("{} · {}", row[0], row[1]);
        }
        self.identity
            .iter()
            .map(|&index| row[index].to_string())
            .collect::<Vec<_>>()
            .join(" / ")
    }
}

use Value::{Integer as I, Null as N, Text as T};

static TABLES: [Table; 4] = [
    Table {
        name: "customers",
        columns: &[
            Column::primary("id"),
            Column::value("name"),
            Column::value("email"),
        ],
        identity: &[0],
        rows: &[
            &[I(1), T("Alex Tan"), T("alex@example.test")],
            &[I(2), T("Sam Lee"), T("sam@example.test")],
            &[I(3), T("Mira Wong"), T("mira@example.test")],
        ],
    },
    Table {
        name: "warehouses",
        columns: &[
            Column::primary("tenant_id"),
            Column::primary("code"),
            Column::value("name"),
        ],
        identity: &[0, 1],
        rows: &[
            &[I(1), T("NORTH"), T("North · Tenant 1")],
            &[I(2), T("NORTH"), T("North · Tenant 2")],
            &[I(1), T("SOUTH"), T("South · Tenant 1")],
        ],
    },
    Table {
        name: "order_statuses",
        columns: &[Column::primary("code"), Column::value("label")],
        identity: &[0],
        rows: &[
            &[T("open"), T("Open")],
            &[T("shipped"), T("Shipped")],
            &[T("closed"), T("Closed")],
        ],
    },
    Table {
        name: "orders",
        columns: &[
            Column::primary("id"),
            Column::value("customer_id"),
            Column::value("tenant_id"),
            Column::value("warehouse_code"),
            Column::value("status_code"),
        ],
        identity: &[0],
        rows: &[
            &[I(101), I(1), I(1), T("NORTH"), T("open")],
            &[I(102), I(1), I(1), T("NORTH"), T("shipped")],
            &[I(103), I(2), I(2), T("NORTH"), T("open")],
            &[I(104), N, I(1), N, T("pending")],
        ],
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enforcement {
    Enforced,
    Virtual,
}

impl Enforcement {
    pub fn label(self) -> &'static str {
        match self {
            Self::Enforced => "Enforced",
            Self::Virtual => "Virtual",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Endpoint {
    pub table: TableId,
    pub columns: &'static [usize],
}

impl Endpoint {
    pub fn label(self) -> String {
        let table = self.table.table();
        let columns = self
            .columns
            .iter()
            .map(|&index| table.columns[index].name)
            .collect::<Vec<_>>()
            .join(", ");
        if self.columns.len() == 1 {
            format!("{}.{columns}", table.name)
        } else {
            format!("{} ({columns})", table.name)
        }
    }

    fn matches(self, query: &str) -> bool {
        let table = self.table.table();
        table.name.contains(query)
            || self
                .columns
                .iter()
                .any(|&index| table.columns[index].name.contains(query))
    }
}

pub struct Edge {
    pub key: &'static str,
    pub child: Endpoint,
    pub parent: Endpoint,
    pub enforcement: Enforcement,
}

pub static EDGES: [Edge; 3] = [
    Edge {
        key: "fk_orders_customer",
        child: Endpoint {
            table: TableId::Orders,
            columns: &[1],
        },
        parent: Endpoint {
            table: TableId::Customers,
            columns: &[0],
        },
        enforcement: Enforcement::Enforced,
    },
    Edge {
        key: "fk_orders_warehouse",
        child: Endpoint {
            table: TableId::Orders,
            columns: &[2, 3],
        },
        parent: Endpoint {
            table: TableId::Warehouses,
            columns: &[0, 1],
        },
        enforcement: Enforcement::Enforced,
    },
    Edge {
        key: "orders_status",
        child: Endpoint {
            table: TableId::Orders,
            columns: &[4],
        },
        parent: Endpoint {
            table: TableId::OrderStatuses,
            columns: &[0],
        },
        enforcement: Enforcement::Virtual,
    },
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Referenced,
    Referencing,
}

pub struct Preview {
    pub table: &'static Table,
    pub rows: Vec<Row>,
    pub limited: bool,
    pub null_key: bool,
}

impl Edge {
    pub fn matches(&self, filter: &str) -> bool {
        filter
            .split(|ch: char| ch.is_ascii_whitespace() || ch == '.')
            .filter(|part| !part.is_empty())
            .all(|part| {
                self.key.contains(part)
                    || self.child.matches(part)
                    || self.parent.matches(part)
                    || match self.enforcement {
                        Enforcement::Enforced => "enforced".contains(part),
                        Enforcement::Virtual => "virtual".contains(part),
                    }
            })
    }

    #[cfg(test)]
    pub fn endpoint_selected(&self, table: TableId, column: usize) -> bool {
        [self.child, self.parent]
            .iter()
            .any(|endpoint| endpoint.table == table && endpoint.columns.contains(&column))
    }

    fn endpoints(&self, direction: Direction) -> (Endpoint, Endpoint) {
        match direction {
            Direction::Referenced => (self.child, self.parent),
            Direction::Referencing => (self.parent, self.child),
        }
    }

    pub fn source(&self, direction: Direction) -> &'static Table {
        self.endpoints(direction).0.table.table()
    }

    pub fn related(&self, direction: Direction, row: usize) -> Option<Preview> {
        let (source, target) = self.endpoints(direction);
        let row = source.table.table().rows.get(row)?;
        let table = target.table.table();
        let null_key = source
            .columns
            .iter()
            .any(|&column| row[column] == Value::Null);
        let mut matches = table.rows.iter().copied().filter(|candidate| {
            !null_key
                && source
                    .columns
                    .iter()
                    .zip(target.columns)
                    .all(|(&from, &to)| row[from] == candidate[to])
        });
        let rows = matches.by_ref().take(PREVIEW_LIMIT).collect();
        Some(Preview {
            table,
            rows,
            null_key,
            limited: matches.next().is_some(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_keys_browse_in_both_directions_without_crossing_customers() {
        let key = &EDGES[0];
        assert_eq!(
            key.related(Direction::Referenced, 0).unwrap().rows[0][0],
            I(1)
        );
        let children = key.related(Direction::Referencing, 0).unwrap();
        assert_eq!(
            children.rows.iter().map(|row| row[0]).collect::<Vec<_>>(),
            [I(101), I(102)]
        );
        assert!(
            key.related(Direction::Referencing, 2)
                .unwrap()
                .rows
                .is_empty()
        );
        assert!(key.related(Direction::Referenced, 3).unwrap().null_key);
        assert!(key.related(Direction::Referenced, 99).is_none());
    }

    #[test]
    fn composite_keys_compare_every_component_and_keep_the_order() {
        let key = &EDGES[1];
        assert_eq!(key.child.label(), "orders (tenant_id, warehouse_code)");
        assert_eq!(key.parent.label(), "warehouses (tenant_id, code)");
        assert_eq!(
            key.related(Direction::Referenced, 2).unwrap().rows[0][0],
            I(2)
        );
        let children = key.related(Direction::Referencing, 1).unwrap();
        assert_eq!(
            children.rows.iter().map(|row| row[0]).collect::<Vec<_>>(),
            [I(103)]
        );
        let null = key.related(Direction::Referenced, 3).unwrap();
        assert!(null.null_key && null.rows.is_empty());
    }

    #[test]
    fn key_search_and_endpoint_highlighting_are_scoped_to_each_edge() {
        let key = &EDGES[1];
        assert!(key.matches("tenant_id warehouse"));
        assert!(key.matches("orders.warehouse_code"));
        assert!(!key.matches("virtual"));
        assert!(key.endpoint_selected(TableId::Orders, 2));
        assert!(key.endpoint_selected(TableId::Orders, 3));
        assert!(!key.endpoint_selected(TableId::Orders, 1));
        assert!(!key.endpoint_selected(TableId::Customers, 0));
        assert!(key.endpoint_selected(TableId::Warehouses, 0));
        assert!(key.endpoint_selected(TableId::Warehouses, 1));
        assert!(EDGES[2].matches("virtual status"));
        assert!(EDGES[2].matches("virt"));
        let preview = EDGES[2].related(Direction::Referenced, 3).unwrap();
        assert!(!preview.null_key && preview.rows.is_empty());
    }
}
