use super::read::ReadIssue;
use crate::desktop::profile::Engine;

pub(in crate::desktop) mod mutation;
pub(in crate::desktop) mod preview;

const MAX_SQL_BYTES: usize = 4096;
const MAX_FIELDS: usize = 128;

/// One selected read. Adapters resolve identifiers against the connected
/// catalog, quote them for the engine, and bind the optional literal. No part
/// of the original SQL is sent to the server.
#[derive(Debug, PartialEq, Eq)]
pub struct SelectPlan {
    pub schema: Option<String>,
    pub table: String,
    /// An empty projection means all columns.
    pub fields: Vec<String>,
    /// The second element is true for descending order.
    pub order: Option<(String, bool)>,
    pub limit: Option<usize>,
    pub predicate: Option<Predicate>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Predicate {
    pub column: String,
    pub comparison: Comparison,
    pub value: Literal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

impl Comparison {
    pub fn sql(self) -> &'static str {
        match self {
            Self::Equal => "=",
            Self::NotEqual => "<>",
            Self::Less => "<",
            Self::LessOrEqual => "<=",
            Self::Greater => ">",
            Self::GreaterOrEqual => ">=",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Literal {
    Integer(i64),
    Text(String),
}

impl SelectPlan {
    pub fn parse(engine: Engine, source: &str) -> Result<Self, ReadIssue> {
        if !matches!(engine, Engine::Postgres | Engine::Mysql | Engine::SqlServer) {
            return Err(ReadIssue::Unsupported);
        }
        if source.len() > MAX_SQL_BYTES {
            return Err(ReadIssue::TooLarge);
        }
        let mut parser = Parser {
            engine,
            tokens: tokenize(engine, source)?.into_iter().peekable(),
        };
        parser.require_keyword("SELECT")?;

        let mut limit = None;
        if engine == Engine::SqlServer && parser.keyword("TOP") {
            let parenthesized = parser.symbol('(');
            limit = Some(parser.row_limit()?);
            if parenthesized && !parser.symbol(')') {
                return Err(ReadIssue::Unsupported);
            }
        }

        let fields = parser.fields()?;
        parser.require_keyword("FROM")?;
        let first = parser.identifier()?;
        let (schema, table) = if parser.symbol('.') {
            (Some(first), parser.identifier()?)
        } else {
            (None, first)
        };

        let predicate = parser
            .keyword("WHERE")
            .then(|| parser.predicate())
            .transpose()?;
        let order = if parser.keyword("ORDER") {
            parser.require_keyword("BY")?;
            let field = parser.identifier()?;
            let descending = parser.keyword("DESC");
            if !descending {
                parser.keyword("ASC");
            }
            Some((field, descending))
        } else {
            None
        };

        if engine != Engine::SqlServer && parser.keyword("LIMIT") {
            limit = Some(parser.row_limit()?);
        }
        parser.symbol(';');
        if parser.tokens.next().is_some() {
            return Err(ReadIssue::Unsupported);
        }

        Ok(Self {
            schema,
            table,
            fields,
            order,
            limit,
            predicate,
        })
    }
}

#[derive(Clone)]
enum Token<'a> {
    Word(&'a str),
    Identifier(String),
    Text(String),
    Symbol(char),
    Comparison(Comparison),
}

struct Parser<'a> {
    engine: Engine,
    tokens: std::iter::Peekable<std::vec::IntoIter<Token<'a>>>,
}

impl Parser<'_> {
    fn keyword(&mut self, expected: &str) -> bool {
        self.tokens
            .next_if(
                |token| matches!(token, Token::Word(word) if word.eq_ignore_ascii_case(expected)),
            )
            .is_some()
    }

    fn require_keyword(&mut self, expected: &str) -> Result<(), ReadIssue> {
        self.keyword(expected)
            .then_some(())
            .ok_or(ReadIssue::Unsupported)
    }

    fn symbol(&mut self, expected: char) -> bool {
        self.tokens
            .next_if(|token| matches!(token, Token::Symbol(symbol) if *symbol == expected))
            .is_some()
    }

    fn identifier(&mut self) -> Result<String, ReadIssue> {
        let name = match self.tokens.next() {
            Some(Token::Identifier(name)) => name,
            Some(Token::Word(word)) if plain_identifier(word) => {
                if self.engine == Engine::Postgres {
                    word.to_ascii_lowercase()
                } else {
                    word.to_owned()
                }
            }
            _ => return Err(ReadIssue::Unsupported),
        };
        let length_ok = match self.engine {
            Engine::Postgres => name.len() <= 63,
            Engine::Mysql => name.chars().count() <= 64 && name.chars().all(|c| c.len_utf16() == 1),
            Engine::Sqlite => name.len() <= 256,
            Engine::SqlServer => name.encode_utf16().count() <= 128,
            _ => false,
        };
        if !length_ok || name.is_empty() || name.chars().any(char::is_control) {
            return Err(ReadIssue::Unsupported);
        }
        Ok(name)
    }

    fn fields(&mut self) -> Result<Vec<String>, ReadIssue> {
        if self.symbol('*') {
            return Ok(Vec::new());
        }
        let mut fields = vec![self.identifier()?];
        while self.symbol(',') {
            if fields.len() == MAX_FIELDS {
                return Err(ReadIssue::TooLarge);
            }
            fields.push(self.identifier()?);
        }
        Ok(fields)
    }

    fn unsigned_number(&mut self) -> Result<u64, ReadIssue> {
        match self.tokens.next() {
            Some(Token::Word(word)) if word.bytes().all(|b| b.is_ascii_digit()) => {
                word.parse().map_err(|_| ReadIssue::Unsupported)
            }
            _ => Err(ReadIssue::Unsupported),
        }
    }

    fn row_limit(&mut self) -> Result<usize, ReadIssue> {
        let limit = self.unsigned_number()?;
        let limit = u32::try_from(limit).map_err(|_| ReadIssue::Unsupported)?;
        usize::try_from(limit).map_err(|_| ReadIssue::Unsupported)
    }

    fn predicate(&mut self) -> Result<Predicate, ReadIssue> {
        let column = self.identifier()?;
        let Some(Token::Comparison(comparison)) = self.tokens.next() else {
            return Err(ReadIssue::Unsupported);
        };
        let value = self.literal()?;
        Ok(Predicate {
            column,
            comparison,
            value,
        })
    }

    fn literal(&mut self) -> Result<Literal, ReadIssue> {
        let value = if let Some(Token::Text(text)) =
            self.tokens.next_if(|token| matches!(token, Token::Text(_)))
        {
            Literal::Text(text)
        } else {
            let negative = self.symbol('-');
            let magnitude = i128::from(self.unsigned_number()?);
            let signed = if negative { -magnitude } else { magnitude };
            Literal::Integer(i64::try_from(signed).map_err(|_| ReadIssue::Unsupported)?)
        };
        Ok(value)
    }
}

fn plain_identifier(word: &str) -> bool {
    if !word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return false;
    }
    // Special expressions and query modifiers must not become column names.
    // A real column with one of these names is accepted when explicitly quoted.
    const SQL_WORDS: &[&str] = &[
        "ALL",
        "AND",
        "AS",
        "ASC",
        "BETWEEN",
        "BY",
        "CASE",
        "CAST",
        "COLLATE",
        "CONVERT",
        "CURRENT_CATALOG",
        "CURRENT_DATE",
        "CURRENT_ROLE",
        "CURRENT_SCHEMA",
        "CURRENT_TIME",
        "CURRENT_TIMESTAMP",
        "CURRENT_USER",
        "DEFAULT",
        "DESC",
        "DISTINCT",
        "DISTINCTROW",
        "ELSE",
        "END",
        "EXCEPT",
        "EXISTS",
        "FALSE",
        "FETCH",
        "FOR",
        "FROM",
        "GROUP",
        "HAVING",
        "HIGH_PRIORITY",
        "IN",
        "INTERSECT",
        "INTO",
        "IS",
        "JOIN",
        "LIKE",
        "LIMIT",
        "LOCALTIME",
        "LOCALTIMESTAMP",
        "LOCK",
        "NOT",
        "NULL",
        "OFFSET",
        "OPTION",
        "OR",
        "ORDER",
        "OVER",
        "PERCENT",
        "SELECT",
        "SESSION_USER",
        "SQL_BIG_RESULT",
        "SQL_BUFFER_RESULT",
        "SQL_CACHE",
        "SQL_CALC_FOUND_ROWS",
        "SQL_NO_CACHE",
        "SQL_SMALL_RESULT",
        "STRAIGHT_JOIN",
        "SYSTEM_USER",
        "THEN",
        "TOP",
        "TRUE",
        "UNION",
        "UNKNOWN",
        "USER",
        "VALUES",
        "WHEN",
        "WHERE",
        "WITH",
    ];
    !SQL_WORDS
        .iter()
        .any(|keyword| word.eq_ignore_ascii_case(keyword))
}

fn tokenize(engine: Engine, source: &str) -> Result<Vec<Token<'_>>, ReadIssue> {
    tokenize_at(engine, source, |_| {})
}

fn tokenize_at(
    engine: Engine,
    mut source: &str,
    mut start: impl FnMut(usize),
) -> Result<Vec<Token<'_>>, ReadIssue> {
    let length = source.len();
    let mut tokens = Vec::new();
    loop {
        source = source.trim_start_matches([' ', '\t', '\r', '\n']);
        let Some(first) = source.as_bytes().first().copied() else {
            return Ok(tokens);
        };
        if let Some(rest) = skip_comment(source)? {
            source = rest;
            continue;
        }

        start(length - source.len());
        let delimiter = match (engine, first) {
            (_, b'\'') => Some('\''),
            (Engine::Postgres | Engine::Sqlite, b'"') => Some('"'),
            (Engine::Mysql | Engine::Sqlite, b'`') => Some('`'),
            (Engine::SqlServer | Engine::Sqlite, b'[') => Some(']'),
            _ => None,
        };
        if let Some(delimiter) = delimiter {
            let (value, rest) = quoted_token(&source[1..], delimiter)?;
            let token = if first == b'\'' {
                Token::Text(value)
            } else {
                Token::Identifier(value)
            };
            tokens.push(token);
            source = rest;
        } else if let Some((comparison, rest)) = comparison_token(source) {
            tokens.push(Token::Comparison(comparison));
            source = rest;
        } else if b"(),.;*-+/%|".contains(&first) {
            tokens.push(Token::Symbol(char::from(first)));
            source = &source[1..];
        } else {
            let end = source
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count();
            if end == 0 {
                return Err(ReadIssue::Unsupported);
            }
            let (word, rest) = source.split_at(end);
            tokens.push(Token::Word(word));
            source = rest;
        }
    }
}

fn comparison_token(source: &str) -> Option<(Comparison, &str)> {
    [
        ("<=", Comparison::LessOrEqual),
        (">=", Comparison::GreaterOrEqual),
        ("<>", Comparison::NotEqual),
        ("!=", Comparison::NotEqual),
        ("=", Comparison::Equal),
        ("<", Comparison::Less),
        (">", Comparison::Greater),
    ]
    .into_iter()
    .find_map(|(symbol, comparison)| source.strip_prefix(symbol).map(|rest| (comparison, rest)))
}

fn skip_comment(source: &str) -> Result<Option<&str>, ReadIssue> {
    if let Some(body) = source.strip_prefix("--") {
        // A space is required by MySQL. Accept only syntax common to all
        // three engines and avoid ambiguity around a bare carriage return.
        if !body.is_empty() && !body.starts_with([' ', '\t', '\n', '\r']) {
            return Err(ReadIssue::Unsupported);
        }
        let (line, rest) = body.split_once('\n').unwrap_or((body, ""));
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.contains(['\r', '\0']) {
            return Err(ReadIssue::Unsupported);
        }
        return Ok(Some(rest));
    }
    let Some(body) = source.strip_prefix("/*") else {
        return Ok(None);
    };
    if body.starts_with(['!', '+']) || body.starts_with("M!") || body.starts_with("m!") {
        return Err(ReadIssue::Unsupported);
    }
    let (comment, rest) = body.split_once("*/").ok_or(ReadIssue::Unsupported)?;
    if comment.contains("/*") || comment.contains('\0') {
        return Err(ReadIssue::Unsupported);
    }
    Ok(Some(rest))
}

fn quoted_token(mut source: &str, delimiter: char) -> Result<(String, &str), ReadIssue> {
    let mut value = String::new();
    while let Some((part, rest)) = source.split_once(delimiter) {
        // Backslash escaping varies with server settings. Leave those source
        // forms out of the subset even though values are sent as bindings.
        if part.contains('\\') || part.chars().any(char::is_control) {
            return Err(ReadIssue::Unsupported);
        }
        value.push_str(part);
        if let Some(rest) = rest.strip_prefix(delimiter) {
            value.push(delimiter);
            source = rest;
        } else {
            return Ok((value, rest));
        }
    }
    Err(ReadIssue::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binds_literal_values_and_preserves_dialect_identifiers() {
        let query = "-- Selected customer\nSELECT Id, \"Display Name\" FROM Public.\"Customers\" WHERE \"Display Name\" = 'Taylor''s Shop' ORDER BY Id DESC LIMIT 10;";
        let plan = SelectPlan::parse(Engine::Postgres, query).unwrap();
        assert_eq!(
            plan,
            SelectPlan {
                schema: Some("public".into()),
                table: "Customers".into(),
                fields: vec!["id".into(), "Display Name".into()],
                order: Some(("id".into(), true)),
                limit: Some(10),
                predicate: Some(Predicate {
                    column: "Display Name".into(),
                    comparison: Comparison::Equal,
                    value: Literal::Text("Taylor's Shop".into()),
                }),
            }
        );
        let plan = SelectPlan::parse(Engine::Mysql,
            "SELECT `display``name` FROM `Workspace`.`Customer List` WHERE id >= -42 ORDER BY id ASC LIMIT 0").unwrap();
        assert_eq!(plan.schema.as_deref(), Some("Workspace"));
        assert_eq!(plan.table, "Customer List");
        assert_eq!(plan.fields, ["display`name"]);
        assert_eq!(plan.limit, Some(0));
        assert_eq!(plan.order, Some(("id".into(), false)));
        assert_eq!(plan.predicate.unwrap().value, Literal::Integer(-42));

        let plan = SelectPlan::parse(
            Engine::SqlServer,
            "SELECT TOP (8) * FROM [Sales].[Customer]]List] WHERE [ID] <> -9223372036854775808",
        )
        .unwrap();
        assert_eq!(plan.schema.as_deref(), Some("Sales"));
        assert_eq!(plan.table, "Customer]List");
        assert!(plan.fields.is_empty());
        assert_eq!(plan.limit, Some(8));
        assert_eq!(plan.predicate.unwrap().value, Literal::Integer(i64::MIN));
    }

    #[test]
    fn rejects_statements_outside_the_read_shape() {
        for engine in [Engine::Postgres, Engine::Mysql, Engine::SqlServer] {
            for sql in [
                "SELECT id FROM customers; SELECT name FROM customers",
                "SELECT id FROM customers;;",
                "SELECT id AS customer_id FROM customers",
                "SELECT NULL FROM customers",
                "SELECT CURRENT_USER FROM customers",
                "SELECT COUNT(id) FROM customers",
                "SELECT id + 1 FROM customers",
                "SELECT DISTINCT id FROM customers",
                "SELECT id FROM customers JOIN orders ON customers.id = orders.id",
                "SELECT id INTO results FROM customers",
                "SELECT id FROM otherdb.public.customers",
                "SELECT id FROM customers FOR UPDATE",
                "SELECT id FROM customers WHERE id = 1 AND active = 1",
                "SELECT id FROM customers WHERE id = 9223372036854775808",
                "SELECT id FROM customers WHERE id = -9223372036854775809",
                "SELECT id FROM customers WHERE id = 1.0",
                "SELECT id FROM customers WHERE name = 'Line\\nBreak'",
                "SELECT id FROM customers WHERE name = 'unclosed",
                "SELECT id FROM customers ORDER BY id, name",
                "SELECT id FROM customers ORDER BY 1",
                "WITH customers AS (SELECT id FROM entries) SELECT id FROM customers",
            ] {
                assert_eq!(
                    SelectPlan::parse(engine, sql),
                    Err(ReadIssue::Unsupported),
                    "{engine:?} {sql}"
                );
            }
        }
        assert_eq!(
            SelectPlan::parse(Engine::Sqlite, "SELECT id FROM customers"),
            Err(ReadIssue::Unsupported)
        );
    }

    #[test]
    fn accepts_only_unambiguous_comments_and_bounds_selection() {
        for engine in [Engine::Postgres, Engine::Mysql, Engine::SqlServer] {
            let sql = "/* Orders */ SELECT id FROM /* marketing */ customers; -- End\r\n";
            assert!(SelectPlan::parse(engine, sql).is_ok());
            for sql in [
                "SELECT id FROM customers /* incomplete",
                "SELECT id FROM customers /* nested /* comment */ */",
                "SELECT id FROM customers /*! optimizer note */",
                "SELECT id FROM customers /*+ optimizer note */",
                "SELECT id FROM customers --no whitespace",
                "SELECT id FROM customers -- Line one\rLine two",
            ] {
                assert_eq!(
                    SelectPlan::parse(engine, sql),
                    Err(ReadIssue::Unsupported),
                    "{sql}"
                );
            }
            let values = " ".repeat(MAX_SQL_BYTES + 1);
            assert_eq!(SelectPlan::parse(engine, &values), Err(ReadIssue::TooLarge));
            let fields = vec!["id"; MAX_FIELDS + 1].join(", ");
            assert_eq!(
                SelectPlan::parse(engine, &format!("SELECT {fields} FROM customers")),
                Err(ReadIssue::TooLarge)
            );
        }
        assert!(SelectPlan::parse(Engine::SqlServer, "SELECT TOP 3 id FROM customers").is_ok());
        assert_eq!(
            SelectPlan::parse(Engine::Mysql, "SELECT TOP (3) id FROM customers"),
            Err(ReadIssue::Unsupported)
        );
        assert_eq!(
            SelectPlan::parse(Engine::SqlServer, "SELECT id FROM customers LIMIT 3"),
            Err(ReadIssue::Unsupported)
        );
    }
}
