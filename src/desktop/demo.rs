#[path = "demo/query.rs"]
pub mod query;
#[path = "demo/relationships.rs"]
pub mod relationships;
#[path = "demo/rows.rs"]
pub mod rows;
#[path = "demo/seed.rs"]
pub mod seed;
#[path = "demo/structure.rs"]
pub mod structure;

use super::profile::{Engine, ProfileDraft};

pub const MAX_COLUMNS: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Namespace,
    Create,
    AddField,
    Add,
    Edit(usize),
    Delete(usize),
    ReviewRows,
    Drop,
    Relationships,
    Convert,
    Seed,
}

impl Action {
    pub fn label(self, engine: Engine) -> String {
        match self {
            Self::Namespace => "Create database".into(),
            Self::Create => format!("Create {}", schema_noun(engine)),
            Self::AddField => {
                if engine == Engine::Mongo {
                    "Add field".into()
                } else {
                    "Edit columns".into()
                }
            }
            Self::Add => format!("Add {}", record_noun(engine)),
            Self::Edit(_) => format!("Edit {}", record_noun(engine)),
            Self::Delete(_) => format!("Delete {}", record_noun(engine)),
            Self::ReviewRows => "Review changes".into(),
            Self::Drop => format!("Delete {}", schema_noun(engine)),
            Self::Relationships => "Relationships".into(),
            Self::Convert => "Convert query".into(),
            Self::Seed => "Seed Studio".into(),
        }
    }

    pub fn allowed_for(self, profile: &ProfileDraft) -> bool {
        (!profile.live || self == Self::Relationships)
            && self.allowed(profile.engine, profile.is_read_only())
            && self.in_scope(profile.catalog_scope.includes_default())
    }

    pub fn in_scope(self, default_visible: bool) -> bool {
        default_visible
            || !matches!(
                self,
                Self::Create
                    | Self::AddField
                    | Self::Drop
                    | Self::Add
                    | Self::Edit(_)
                    | Self::Delete(_)
                    | Self::ReviewRows
            )
    }

    pub fn is_row_change(self) -> bool {
        matches!(
            self,
            Self::Add | Self::Edit(_) | Self::Delete(_) | Self::ReviewRows
        )
    }

    pub fn allowed(self, engine: Engine, read_only: bool) -> bool {
        match self {
            Self::Convert => true,
            Self::Relationships => relational(engine),
            Self::Namespace => !read_only && namespace_supported(engine),
            Self::Seed => !read_only && relational(engine),
            Self::AddField | Self::Add => !read_only && engine != Engine::Redis,
            _ => !read_only,
        }
    }
}

pub fn object_types(engine: Engine) -> &'static [&'static str] {
    match engine {
        Engine::Postgres => &["INTEGER", "TEXT", "UUID", "BOOLEAN", "JSONB", "TIMESTAMPTZ"],
        Engine::Mysql => &["INT", "VARCHAR(255)", "BIGINT", "DATETIME", "JSON"],
        Engine::SqlServer => &[
            "INT",
            "NVARCHAR(255)",
            "NVARCHAR(50)",
            "NVARCHAR(200)",
            "VARCHAR(10)",
            "VARCHAR(20)",
            "VARCHAR(50)",
            "DATE",
            "DATETIME",
            "UNIQUEIDENTIFIER",
            "BIT",
            "DATETIME2",
        ],
        Engine::Sqlite => &["INTEGER", "TEXT", "REAL", "BLOB", "NUMERIC"],
        Engine::Mongo => &[
            "String", "ObjectId", "Boolean", "Int32", "Date", "Array", "Object",
        ],
        Engine::Redis => &["String", "Hash", "List", "Set", "Sorted Set", "Stream"],
    }
}

pub fn identifier(value: &str) -> bool {
    let mut bytes = value.bytes();
    value.len() <= 63
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b == b'_')
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

pub fn relational(engine: Engine) -> bool {
    !matches!(engine, Engine::Mongo | Engine::Redis)
}

pub fn namespace_supported(engine: Engine) -> bool {
    !matches!(engine, Engine::Sqlite | Engine::Redis)
}

pub fn schema_noun(engine: Engine) -> &'static str {
    match engine {
        Engine::Mongo => "collection",
        Engine::Redis => "key",
        _ => "table",
    }
}

pub fn record_noun(engine: Engine) -> &'static str {
    match engine {
        Engine::Mongo => "document",
        Engine::Redis => "value",
        _ => "row",
    }
}

pub struct Fixture {
    pub headers: &'static [&'static str],
    pub rows: &'static [&'static [&'static str]],
}

pub const MONGO_ROWS: &[(&str, &str, bool)] =
    &[("demo-1", "Alex Tan", true), ("demo-2", "Sam Lee", false)];

pub fn fixture(engine: Engine) -> Fixture {
    match engine {
        Engine::Mongo => Fixture {
            headers: &["_id", "Document"],
            rows: &[
                &["demo-1", r#"{ "name": "Alex Tan", "active": true }"#],
                &["demo-2", r#"{ "name": "Sam Lee", "active": false }"#],
            ],
        },
        Engine::Redis => Fixture {
            headers: &["Key", "Type", "Value"],
            rows: &[&["demo:greeting", "String", "Hello from Redis"]],
        },
        _ => Fixture {
            headers: &["id", "name", "email"],
            rows: &[
                &["1", "Alex Tan", "alex@example.test"],
                &["2", "Sam Lee", "sam@example.test"],
                &["3", "Mira Wong", "mira@example.test"],
            ],
        },
    }
}

pub fn confirmation_matches(expected: &str, entered: &str) -> bool {
    !expected.is_empty() && expected == entered
}

#[derive(Debug, PartialEq, Eq)]
pub enum ConversionError {
    SameEngine,
    UnsupportedRoute,
    UnsupportedQuery,
    ConfirmMapping,
    UnsupportedProjection,
}

impl ConversionError {
    pub fn message(&self) -> &'static str {
        match self {
            Self::SameEngine => "Choose a different target dialect.",
            Self::UnsupportedRoute => "Choose a SQL source and a SQL or MongoDB target.",
            Self::UnsupportedQuery => {
                "Use one SELECT with simple lowercase names and an optional TOP or LIMIT."
            }
            Self::ConfirmMapping => "Confirm the target collection and field names match.",
            Self::UnsupportedProjection => {
                "MongoDB needs distinct named fields and a positive limit when supplied."
            }
        }
    }
}

struct Select<'a> {
    table: &'a str,
    fields: Option<Vec<&'a str>>,
    limit: Option<u32>,
}

pub(super) fn quote_pair(engine: Engine) -> (char, char) {
    match engine {
        Engine::SqlServer => ('[', ']'),
        Engine::Mysql => ('`', '`'),
        _ => ('"', '"'),
    }
}

fn parse_select(source: &str, engine: Engine) -> Option<Select<'_>> {
    if source.len() > query::MAX_QUERY_BYTES {
        return None;
    }
    let source = source.trim();
    let source = source.strip_suffix(';').unwrap_or(source);
    if source.contains(';') {
        return None;
    }
    let mut pieces = source.split_ascii_whitespace();
    let keyword = |value: &str, expected: &str| value.eq_ignore_ascii_case(expected);
    if !keyword(pieces.next()?, "SELECT") {
        return None;
    }
    let mut projection = Vec::new();
    let mut limit = None;
    let mut token = pieces.next()?;
    if keyword(token, "TOP") {
        if engine != Engine::SqlServer {
            return None;
        }
        let bound = pieces.next()?;
        let bound = bound
            .strip_prefix('(')
            .and_then(|b| b.strip_suffix(')'))
            .unwrap_or(bound);
        limit = Some(parse_limit(bound)?);
        token = pieces.next()?;
    }
    while !keyword(token, "FROM") {
        projection.push(token);
        token = pieces.next()?;
    }
    let table = unquote(pieces.next()?, engine)?;
    if let Some(tail) = pieces.next() {
        if engine == Engine::SqlServer || !keyword(tail, "LIMIT") {
            return None;
        }
        limit = Some(parse_limit(pieces.next()?)?);
    }
    if pieces.next().is_some() {
        return None;
    }
    let fields = if projection == ["*"] {
        None
    } else {
        if projection.is_empty() {
            return None;
        }
        // Borrow the original slices by splitting each chunk at the commas. An
        // adjacent identifier still needs a comma even across whitespace.
        let mut fields = Vec::new();
        let mut expect_field = true;
        for chunk in projection {
            for part in chunk.split_inclusive(',') {
                let comma = part.ends_with(',');
                let word = part.strip_suffix(',').unwrap_or(part);
                if !word.is_empty() {
                    if !expect_field {
                        return None;
                    }
                    fields.push(unquote(word, engine)?);
                    expect_field = false;
                }
                if comma {
                    if expect_field {
                        return None;
                    }
                    expect_field = true;
                }
            }
        }
        if expect_field || fields.len() > 64 {
            return None;
        }
        Some(fields)
    };
    Some(Select {
        table,
        fields,
        limit,
    })
}

pub(super) fn is_demo_select(source: &str, engine: Engine) -> bool {
    parse_select(source, engine).is_some()
}

fn parse_limit(s: &str) -> Option<u32> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().filter(|&n| n <= 100_000)
}

fn unquote(name: &str, engine: Engine) -> Option<&str> {
    let (open, close) = quote_pair(engine);
    let quoted = name
        .strip_prefix(open)
        .and_then(|inner| inner.strip_suffix(close));
    let name = quoted.unwrap_or(name);
    let reserved = matches!(
        name,
        "all" | "as" | "distinct" | "from" | "limit" | "null" | "select" | "top" | "where"
    );
    (identifier(name) && (quoted.is_some() || !reserved)).then_some(name)
}

pub fn conversion_route(from: Engine, to: Engine) -> Result<(), ConversionError> {
    if from == to {
        Err(ConversionError::SameEngine)
    } else if !relational(from) || to == Engine::Redis {
        Err(ConversionError::UnsupportedRoute)
    } else {
        Ok(())
    }
}

pub fn translate(
    source: &str,
    from: Engine,
    to: Engine,
    mapping: bool,
) -> Result<String, ConversionError> {
    use ConversionError::*;
    conversion_route(from, to)?;
    let query = parse_select(source, from).ok_or(UnsupportedQuery)?;
    if to == Engine::Mongo {
        if !mapping {
            return Err(ConfirmMapping);
        }
        let fields = query.fields.ok_or(UnsupportedProjection)?;
        if query.limit == Some(0)
            || fields
                .iter()
                .enumerate()
                .any(|(i, field)| fields[..i].contains(field))
        {
            return Err(UnsupportedProjection);
        }
        let mut projection: Vec<_> = fields
            .iter()
            .map(|field| format!(r#""{field}": 1"#))
            .collect();
        if !fields.contains(&"_id") {
            projection.push(r#""_id": 0"#.to_owned());
        }
        let limit = query
            .limit
            .map_or_else(String::new, |n| format!(".limit({n})"));
        return Ok(format!(
            r#"db.getCollection("{}").find({{}}, {{{}}}){limit};"#,
            query.table,
            projection.join(", ")
        ));
    }
    let (open, close) = quote_pair(to);
    let quote = |name: &str| format!("{open}{name}{close}");
    let fields = query.fields.map_or_else(
        || "*".to_owned(),
        |fields| fields.into_iter().map(quote).collect::<Vec<_>>().join(", "),
    );
    let table = quote(query.table);
    Ok(match (query.limit, to) {
        (None, _) => format!("SELECT {fields} FROM {table};"),
        (Some(n), Engine::SqlServer) => format!("SELECT TOP ({n}) {fields} FROM {table};"),
        (Some(n), _) => format!("SELECT {fields} FROM {table} LIMIT {n};"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_engine_has_matching_ui_capabilities() {
        for engine in Engine::ALL {
            assert!(!object_types(engine).is_empty());
            let data = fixture(engine);
            assert!(data.rows.iter().all(|row| row.len() == data.headers.len()));
        }
        assert!(!namespace_supported(Engine::Sqlite));
        assert!(!namespace_supported(Engine::Redis));
        assert!(!relational(Engine::Mongo));
        assert_eq!(schema_noun(Engine::Redis), "key");
        assert!(!Action::AddField.allowed(Engine::Redis, false));
        assert!(Action::AddField.allowed(Engine::Mongo, false));
        assert!(!Action::Create.allowed(Engine::Sqlite, true));
        assert!(!Action::Delete(0).allowed(Engine::Postgres, true));
        assert!(Action::Convert.allowed(Engine::Postgres, true));
    }

    #[test]
    fn review_requires_an_exact_identity() {
        assert!(confirmation_matches("demo:greeting", "demo:greeting"));
        assert!(!confirmation_matches("customers", "customers "));
        assert!(!confirmation_matches("customers", "Customers"));
        assert!(!confirmation_matches("", ""));
    }

    #[test]
    fn preview_changes_limit_syntax_and_quotes_identifiers() {
        assert_eq!(
            translate(
                "SELECT TOP (5) [name], [email]\nFROM [customers];",
                Engine::SqlServer,
                Engine::Mysql,
                false
            )
            .unwrap(),
            "SELECT `name`, `email` FROM `customers` LIMIT 5;"
        );
        assert_eq!(
            translate(
                "SELECT * FROM customers LIMIT 0",
                Engine::Sqlite,
                Engine::SqlServer,
                false
            )
            .unwrap(),
            "SELECT TOP (0) * FROM [customers];"
        );
    }

    #[test]
    fn preview_fails_closed_for_unsupported_syntax() {
        for query in [
            "SELECT name FROM customers WHERE active",
            "SELECT email name FROM customers",
            "SELECT distinct FROM customers",
            "SELECT name,,id FROM customers",
            "SELECT name FROM customers; DELETE FROM customers;",
            "SELECT * FROM public.customers",
            "SELECT * FROM customers LIMIT +1",
            "SELECT * FROM customers LIMIT 100001",
            "SELECT * FROM customers;;",
        ] {
            assert_eq!(
                translate(query, Engine::Postgres, Engine::Sqlite, false),
                Err(ConversionError::UnsupportedQuery),
                "{query}"
            );
        }
    }

    #[test]
    fn mongo_requires_mapping_and_named_fields() {
        let source = "SELECT name FROM customers LIMIT 4;";
        assert_eq!(
            translate(source, Engine::Postgres, Engine::Mongo, false),
            Err(ConversionError::ConfirmMapping)
        );
        assert_eq!(
            translate(source, Engine::Postgres, Engine::Mongo, true).unwrap(),
            r#"db.getCollection("customers").find({}, {"name": 1, "_id": 0}).limit(4);"#
        );
        assert_eq!(
            translate(
                "SELECT * FROM customers",
                Engine::Postgres,
                Engine::Mongo,
                true
            ),
            Err(ConversionError::UnsupportedProjection)
        );
        assert_eq!(
            translate(source, Engine::Postgres, Engine::Redis, true),
            Err(ConversionError::UnsupportedRoute)
        );
    }
}
