use super::super::profile::{Engine, ProfileDraft};
use super::{fixture, parse_select, relational};
use std::borrow::Cow;
use std::sync::Arc;

pub const MAX_QUERY_BYTES: usize = 4096;
pub const PAGE_ROWS: usize = 256;
const LARGE_SAMPLE_ROWS: usize = 10_002;
const LARGE_SAMPLE_TABLE: &str = "customers_large";

#[derive(Debug, PartialEq, Eq)]
pub enum Denial {
    Empty,
    TooLarge,
    OutsideScope,
    ReadOnly,
    Unsupported(Engine),
}

impl Denial {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Empty => "Enter or select a query.",
            Self::TooLarge => "Demo queries are limited to 4 KiB.",
            Self::OutsideScope => "The sample object is outside this profile’s catalog scope.",
            Self::ReadOnly => {
                "Denied by read-only policy. Use the supported demo read for this engine."
            }
            Self::Unsupported(Engine::Mongo) => {
                "Use the sample customers JSON document for this demo."
            }
            Self::Unsupported(Engine::Redis) => "Use GET demo:greeting. Other commands are denied.",
            Self::Unsupported(_) => {
                "Use one SELECT from a demo table or view with its available columns and the engine’s row limit syntax."
            }
        }
    }
}

/// The only operation accepted by the fixture runner. It carries no query text.
#[derive(Debug)]
pub struct ReadPlan(Results, Option<usize>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Grid,
    Documents,
    Keys,
}

/// A fixture recipe. It owns column projections and a row count, never a full result set.
#[derive(Debug)]
pub struct Results {
    engine: Engine,
    columns: Vec<usize>,
    len: usize,
    large: bool,
    snapshot: Option<Vec<ResultRow>>,
    snapshot_columns: Option<Vec<Column>>,
}

#[derive(Clone, Debug)]
pub struct Column {
    pub name: Cow<'static, str>,
    pub data_type: &'static str,
    pub width: f32,
}

pub type Cell = Option<Cow<'static, str>>;
pub type ResultRow = Arc<[Cell]>;

pub struct Page {
    pub start: usize,
    pub rows: Vec<ResultRow>,
}

impl Page {
    pub(crate) fn from_rows(start: usize, rows: Vec<Vec<Cell>>) -> Self {
        Self {
            start,
            rows: rows.into_iter().map(ResultRow::from).collect(),
        }
    }
}

impl Results {
    pub(crate) fn snapshot(engine: Engine, columns: Vec<Column>, rows: Vec<Vec<Cell>>) -> Self {
        Self {
            engine,
            columns: (0..columns.len()).collect(),
            len: rows.len(),
            large: false,
            snapshot: Some(rows.into_iter().map(ResultRow::from).collect()),
            snapshot_columns: Some(columns),
        }
    }

    pub fn object(engine: Engine) -> Self {
        let sample = fixture(engine);
        Self {
            engine,
            columns: (0..sample.headers.len()).collect(),
            len: sample.rows.len(),
            large: false,
            snapshot: None,
            snapshot_columns: None,
        }
    }

    pub fn layout(&self) -> Layout {
        match self.engine {
            Engine::Mongo => Layout::Documents,
            Engine::Redis => Layout::Keys,
            _ => Layout::Grid,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn columns(&self) -> Vec<Column> {
        let sample = fixture(self.engine);
        self.columns
            .iter()
            .map(|&index| {
                if let Some(columns) = &self.snapshot_columns {
                    return columns[index].clone();
                }
                let name = sample.headers[index];
                let (data_type, width) = match (self.engine, name) {
                    (Engine::Mongo, "_id") => ("String", 156.),
                    (Engine::Mongo, _) => ("JSON", 384.),
                    (Engine::Redis, "Value") => ("String", 320.),
                    (Engine::Redis, _) => ("String", 160.),
                    (Engine::Mysql | Engine::SqlServer, "id") => ("INT", 80.),
                    (_, "id") => ("INTEGER", 80.),
                    (Engine::Mysql, _) => ("VARCHAR(255)", 240.),
                    (Engine::SqlServer, _) => ("NVARCHAR(255)", 240.),
                    (_, "name") => ("TEXT", 184.),
                    _ => ("TEXT", 240.),
                };
                Column {
                    name: name.into(),
                    data_type,
                    width,
                }
            })
            .collect()
    }

    pub fn page(&self, index: usize) -> Page {
        self.ordered_page(index, None)
    }

    pub fn ordered_page(&self, index: usize, order: Option<&[usize]>) -> Page {
        self.page_with_size(index, order, PAGE_ROWS)
    }
    pub(crate) fn page_with_size(
        &self,
        index: usize,
        order: Option<&[usize]>,
        size: usize,
    ) -> Page {
        let len = order.map_or(self.len, <[usize]>::len);
        let size = size.clamp(1, 1000);
        let start = index.saturating_mul(size).min(len);
        let end = (start + size).min(len);
        let unprojected = self.snapshot.as_ref().filter(|snapshot| {
            snapshot
                .first()
                .is_some_and(|row| self.columns.iter().copied().eq(0..row.len()))
        });
        let rows = (start..end)
            .map(|row| {
                let row = order.map_or(row, |order| order[row]);
                if let Some(snapshot) = unprojected {
                    return Arc::clone(&snapshot[row]);
                }
                let values: Vec<_> = (0..self.columns.len())
                    .map(|column| self.cell(row, column))
                    .collect();
                ResultRow::from(values)
            })
            .collect();
        Page { start, rows }
    }

    pub fn cell(&self, row: usize, column: usize) -> Cell {
        let column = self.columns[column];
        let sample = fixture(self.engine);
        match (&self.snapshot, sample.rows.get(row)) {
            (Some(snapshot), _) => snapshot[row][column].clone(),
            (None, Some(record)) if self.engine == Engine::Mongo && column == 1 => {
                // Preserve the ID when copying or exporting the document.
                let fields = record[1].trim_start_matches('{');
                Some(Cow::Owned(format!(
                    "{{ \"_id\": \"{}\",{fields}",
                    record[0]
                )))
            }
            (None, Some(record)) => Some(Cow::Borrowed(record[column])),
            (None, None) => large_sample_cell(row, column),
        }
    }
}

fn large_sample_cell(row: usize, column: usize) -> Cell {
    const LONG_VALUE_ROW: usize = 10;
    let id = row + 1;
    let value = match column {
        0 => id.to_string(),
        1 if row == LONG_VALUE_ROW => "長いサンプル ".repeat(256),
        1 => format!("Sample customer {id}"),
        2 if row.is_multiple_of(5) => return None,
        2 => format!("sample{id}@example.test"),
        _ => unreachable!("The sample has three columns"),
    };
    Some(Cow::Owned(value))
}

// The demo accepts only the starter document. Compare whole tokens so formatting
// whitespace is allowed but changes to strings, keys, or numbers are denied.
fn json_tokens(mut source: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        source = source.trim_start_matches([' ', '\t', '\n', '\r']);
        let end = match *source.as_bytes().first()? {
            b'"' => source[1..].find('"').map_or(source.len(), |end| end + 2),
            b'0'..=b'9' => source.bytes().take_while(u8::is_ascii_digit).count(),
            _ => source.chars().next()?.len_utf8(),
        };
        let (token, rest) = source.split_at(end);
        source = rest;
        Some(token)
    })
}

pub fn plan(profile: &ProfileDraft, source: &str) -> Result<ReadPlan, Denial> {
    plan_catalog(profile, source, "customers", None, std::iter::empty())
}

pub fn plan_catalog<'a>(
    profile: &ProfileDraft,
    source: &str,
    table: &str,
    rows: Option<&super::rows::Rows>,
    additional: impl Iterator<Item = (&'a str, &'a super::rows::Rows)>,
) -> Result<ReadPlan, Denial> {
    let engine = profile.engine;
    if source.len() > MAX_QUERY_BYTES {
        return Err(Denial::TooLarge);
    }
    let source = source.trim();
    if source.is_empty() {
        return Err(Denial::Empty);
    }
    let unsupported = || {
        if profile.is_read_only() {
            Denial::ReadOnly
        } else {
            Denial::Unsupported(engine)
        }
    };
    let mut result = Results::object(engine);
    let mut limit = None;
    if relational(engine) {
        let select = parse_select(source, engine).ok_or_else(unsupported)?;
        result.large = select.table.eq_ignore_ascii_case(LARGE_SAMPLE_TABLE);
        let rows = if result.large || select.table.eq_ignore_ascii_case(table) {
            rows
        } else {
            Some(
                additional
                    .filter(|(name, _)| select.table.eq_ignore_ascii_case(name))
                    .map(|(_, rows)| rows)
                    .next()
                    .ok_or_else(unsupported)?,
            )
        };
        if !result.large
            && let Some(rows) = rows
        {
            let columns = rows.columns();
            let snapshot = rows.snapshot();
            result.columns = (0..columns.len()).collect();
            result.len = snapshot.len();
            result.snapshot_columns = Some(columns);
            result.snapshot = Some(snapshot.into_iter().map(ResultRow::from).collect());
        }
        if let Some(fields) = select.fields {
            let columns = result.columns();
            result.columns = fields
                .iter()
                .map(|field| {
                    columns
                        .iter()
                        .position(|column| column.name.eq_ignore_ascii_case(field))
                        .map(|index| result.columns[index])
                })
                .collect::<Option<Vec<_>>>()
                .ok_or_else(unsupported)?;
        }
        if result.large {
            result.len = LARGE_SAMPLE_ROWS;
        }
        limit = select.limit.map(|value| value as usize);
        if let Some(limit) = limit {
            result.len = result.len.min(limit);
        }
    } else {
        let permitted = match engine {
            Engine::Mongo => json_tokens(source).eq(json_tokens(engine.editor().2)),
            Engine::Redis => {
                let mut words = source.split_ascii_whitespace();
                words
                    .next()
                    .is_some_and(|verb| verb.eq_ignore_ascii_case("GET"))
                    && words.next() == Some("demo:greeting")
                    && words.next().is_none()
            }
            _ => unreachable!("SQL engines use the SELECT parser"),
        };
        if !permitted {
            return Err(unsupported());
        }
    }
    if !profile.catalog_scope.includes_default() {
        return Err(Denial::OutsideScope);
    }
    Ok(ReadPlan(result, limit))
}

impl ReadPlan {
    pub fn with_sample(mut self, sample: Option<&super::rows::Rows>) -> Self {
        if !self.0.large
            && let Some(sample) = sample
        {
            let snapshot = sample.snapshot();
            self.0.len = snapshot.len().min(self.1.unwrap_or(usize::MAX));
            self.0.snapshot = Some(snapshot.into_iter().map(ResultRow::from).collect());
        }
        self
    }

    pub fn run(self) -> Results {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{catalog, profile::Environment};
    use super::{Cell, Column, Denial, Engine, Layout, PAGE_ROWS, ProfileDraft, Results, plan};
    use std::sync::Arc;

    #[test]
    fn filtered_result_pages_use_the_length_of_the_visible_row_index() {
        let results = Results::object(Engine::Postgres);
        let filtered = results.ordered_page(0, Some(&[1]));
        assert_eq!(filtered.start, 0);
        assert_eq!(filtered.rows.len(), 1);
        assert_eq!(filtered.rows[0], results.page(0).rows[1]);
        assert!(results.ordered_page(1, Some(&[1])).rows.is_empty());
        assert!(results.ordered_page(0, Some(&[])).rows.is_empty());
    }

    #[test]
    fn snapshot_pages_share_rows_when_reordered() {
        let source = Results::snapshot(
            Engine::Sqlite,
            vec![Column {
                name: "value".into(),
                data_type: "TEXT",
                width: 180.,
            }],
            vec![vec![Some("résumé".to_owned().into())], vec![None]],
        );
        let natural = source.page(0);
        let sorted = source.ordered_page(0, Some(&[1, 0]));
        assert!(Arc::ptr_eq(&natural.rows[0], &sorted.rows[1]));
        assert!(Arc::ptr_eq(&natural.rows[1], &sorted.rows[0]));
        assert_eq!(sorted.rows[1][0].as_deref(), Some("résumé"));
        assert!(sorted.rows[0][0].is_none());
    }

    #[test]
    #[ignore = "manual release timing of page construction after fetching"]
    fn time_snapshot_page_construction() {
        use std::{hint::black_box, time::Instant};
        const COLUMNS: usize = 4;
        const CELL_BYTES: usize = 1024;
        const ITERATIONS: u32 = 300;
        let source = Results::snapshot(
            Engine::Postgres,
            (0..COLUMNS)
                .map(|column| Column {
                    name: format!("column_{column}").into(),
                    data_type: "TEXT",
                    width: 180.,
                })
                .collect(),
            (0..PAGE_ROWS)
                .map(|_| {
                    (0..COLUMNS)
                        .map(|_| Some("x".repeat(CELL_BYTES).into()))
                        .collect()
                })
                .collect(),
        );
        let mut copy = Vec::new();
        let mut shared = Vec::new();
        let run = |share| {
            let start = Instant::now();
            for _ in 0..ITERATIONS {
                if share {
                    black_box(source.page(0));
                } else {
                    let rows: Vec<Vec<Cell>> = (0..PAGE_ROWS)
                        .map(|row| {
                            (0..COLUMNS)
                                .map(|column| source.cell(row, column))
                                .collect()
                        })
                        .collect();
                    black_box(rows);
                }
            }
            start.elapsed() / ITERATIONS
        };
        for round in 0..30 {
            if round % 2 == 0 {
                copy.push(run(false));
                shared.push(run(true));
            } else {
                shared.push(run(true));
                copy.push(run(false));
            }
        }
        copy.sort_unstable();
        shared.sort_unstable();
        println!(
            "{PAGE_ROWS} rows × {COLUMNS} columns × {CELL_BYTES} bytes, 30 paired batches of {ITERATIONS}. Copy median {:?}, p95 {:?}. Share median {:?}, p95 {:?}.",
            copy[15], copy[28], shared[15], shared[28],
        );
    }

    #[test]
    fn workspace_reads_follow_demo_table_and_column_renames() {
        use super::super::{
            rows::{ColumnEdit, Rows},
            structure::Target,
        };
        let mut profile = ProfileDraft::default();
        profile.select_engine(Engine::SqlServer);
        let mut rows = Rows::new(profile.engine);
        let target = Target::from_profile(&profile);
        rows.edit_column(&target, ColumnEdit::Rename(1), "display_name")
            .unwrap();
        let read = |source| {
            super::plan_catalog(
                &profile,
                source,
                "accounts",
                Some(&rows),
                std::iter::empty(),
            )
        };
        let result = read("SELECT display_name, id FROM accounts").unwrap().run();
        assert_eq!(result.page(0).rows[0][0].as_deref(), Some("Alex Tan"));
        assert_eq!(
            read("SELECT * FROM accounts")
                .unwrap()
                .run()
                .columns()
                .len(),
            3
        );
        assert!(read("SELECT * FROM customer_summary").is_err());
        assert!(read("SELECT * FROM customers").is_err());
        assert!(read("DELETE FROM accounts").is_err());
    }

    #[test]
    fn all_starters_produce_fixture_reads_and_sql_projects_in_order() {
        let mut profile = ProfileDraft::default();
        for engine in Engine::ALL {
            profile.select_engine(engine);
            assert!(
                !plan(&profile, engine.editor().2)
                    .unwrap()
                    .run()
                    .page(0)
                    .rows
                    .is_empty()
            );
        }
        profile.select_engine(Engine::Postgres);
        let result = plan(&profile, "SELECT email, id FROM customers LIMIT 1;")
            .unwrap()
            .run();
        assert_eq!(
            result
                .columns()
                .into_iter()
                .map(|c| c.name)
                .collect::<Vec<_>>(),
            ["email", "id"]
        );
        assert_eq!(
            *result.page(0).rows[0],
            [Some("alex@example.test".into()), Some("1".into())]
        );
        assert!(
            plan(&profile, "SELECT * FROM customers LIMIT 0")
                .unwrap()
                .run()
                .page(0)
                .rows
                .is_empty()
        );
    }

    #[test]
    fn large_query_keeps_pages_bounded_and_preserves_projection_and_nulls() {
        let mut profile = ProfileDraft::default();
        profile.select_engine(Engine::Postgres);
        let result = plan(&profile, "SELECT email, id, name FROM customers_large")
            .unwrap()
            .run();
        assert_eq!(result.len(), 10_002);
        assert_eq!(result.columns()[1].data_type, "INTEGER");
        let first = result.page(0);
        assert_eq!(first.rows.len(), PAGE_ROWS);
        assert_eq!(first.rows[10][0], None);
        assert!(first.rows[10][2].as_ref().unwrap().len() > 4096);
        let second = result.page(1);
        assert_eq!(second.start, PAGE_ROWS);
        assert_eq!(second.rows[0][1].as_deref(), Some("257"));
        let last = result.page(39);
        assert_eq!(last.rows.len(), 18);
        assert_eq!(last.rows[17][1].as_deref(), Some("10002"));
        assert!(result.page(usize::MAX).rows.is_empty());
    }

    #[test]
    fn non_relational_objects_and_queries_use_record_layouts() {
        let mut profile = ProfileDraft::default();
        for (engine, layout) in [
            (Engine::Mongo, Layout::Documents),
            (Engine::Redis, Layout::Keys),
        ] {
            profile.select_engine(engine);
            let object = Results::object(engine);
            let query = plan(&profile, engine.editor().2).unwrap().run();
            assert_eq!(object.layout(), layout);
            assert_eq!(object.page(0).rows, query.page(0).rows);
        }
    }

    #[test]
    fn policy_denies_unknown_writes_and_wrong_scope() {
        let mut profile = ProfileDraft::default();
        profile.session.environment = Environment::Production;
        for command in [
            "DELETE FROM customers",
            "SELECT nextval('test') FROM customers",
            "SELECT * FROM customers; DELETE FROM customers",
            "SELECT * FROM private",
        ] {
            assert_eq!(plan(&profile, command).unwrap_err(), Denial::ReadOnly);
        }
        let catalog = catalog::fixture(Engine::Postgres);
        profile
            .catalog_scope
            .set_leaf(0, &catalog.branches[0], 0, false);
        assert_eq!(
            plan(&profile, "SELECT * FROM customers").unwrap_err(),
            Denial::OutsideScope
        );
        profile
            .catalog_scope
            .set_leaf(0, &catalog.branches[0], 0, true);
        profile.select_engine(Engine::Redis);
        assert_eq!(
            plan(&profile, "GET demo:greeting\nSET x y").unwrap_err(),
            Denial::ReadOnly
        );
        profile.select_engine(Engine::Mongo);
        assert_eq!(
            plan(&profile, r#"{"collection":"customers","delete":{}}"#).unwrap_err(),
            Denial::ReadOnly
        );
    }
}
