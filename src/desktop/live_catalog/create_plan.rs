use super::Kind;
use crate::desktop::profile::Engine;
use std::collections::HashSet;

const MAX_SQL_BYTES: usize = 16 * 1024;
const MAX_COLUMNS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum CreatePlanError {
    UnsupportedEngine,
    TooLarge,
    UnsupportedStatement,
    InvalidIdentifier,
    InvalidColumns,
    UnsupportedType,
    InvalidDefinition,
}

impl CreatePlanError {
    pub(in crate::desktop) fn message(self) -> &'static str {
        match self {
            Self::UnsupportedEngine => {
                "Reviewed SQL creation is available for relational databases."
            }
            Self::TooLarge => "Select one CREATE statement up to 16 KiB.",
            Self::UnsupportedStatement => {
                "Select one CREATE TABLE or simple CREATE VIEW statement."
            }
            Self::InvalidIdentifier => "Use a supported object name in the connected database.",
            Self::InvalidColumns => {
                "Use 1 to 64 distinct columns and declare at most one primary key."
            }
            Self::UnsupportedType => "Choose a supported built-in column type and check its size.",
            Self::InvalidDefinition => {
                "Use columns with supported types, optional NULL or NOT NULL, and an optional primary key. Views can project columns from one relation."
            }
        }
    }
}

/// A single, bounded schema change. The only SQL exposed to an adapter is built
/// from this grammar and the selected engine's identifier and type renderers.
#[derive(Clone)]
pub(in crate::desktop) struct CreatePlan {
    engine: Engine,
    target: Name,
    kind: Kind,
    source: Option<Name>,
    sql: String,
}

pub(in crate::desktop) struct ParsedColumn {
    pub name: String,
    pub data_type: String,
    pub required: Option<bool>,
    pub primary: bool,
}

impl CreatePlan {
    pub(in crate::desktop) fn parse(engine: Engine, text: &str) -> Result<Self, CreatePlanError> {
        Self::parse_with_columns(engine, text, |_| {})
    }

    // Reuse the same grammar for the offline designer. Consumers must discard
    // all collected columns if any part of the statement fails validation.
    pub(in crate::desktop) fn parse_with_columns(
        engine: Engine,
        text: &str,
        column: impl FnMut(ParsedColumn),
    ) -> Result<Self, CreatePlanError> {
        if !crate::desktop::demo::relational(engine) {
            return Err(CreatePlanError::UnsupportedEngine);
        }
        let mut parser = Parser::new(engine, text)?;
        if !parser.keyword("CREATE") {
            return Err(CreatePlanError::UnsupportedStatement);
        }
        let kind = if parser.keyword("TABLE") {
            Kind::Table
        } else if parser.keyword("VIEW")
            || (engine == Engine::Mysql
                && parser.keyword("SQL")
                && parser.keyword("SECURITY")
                && parser.keyword("INVOKER")
                && parser.keyword("VIEW"))
        {
            Kind::View
        } else {
            return Err(CreatePlanError::UnsupportedStatement);
        };

        let target = parser.name()?;
        let (sql, source) = match kind {
            Kind::Table => {
                let definition = parser.table_definition(column)?;
                if engine == Engine::Mysql && parser.keyword("ENGINE") {
                    parser.punctuation('=');
                    if !parser.keyword("InnoDB") {
                        return Err(CreatePlanError::InvalidDefinition);
                    }
                }
                (render_table(engine, &target, &definition), None)
            }
            Kind::View => {
                if engine == Engine::Postgres && parser.keyword("WITH") {
                    parser.require_punctuation('(')?;
                    if !parser.keyword("security_invoker")
                        || !parser.punctuation('=')
                        || !parser.keyword("true")
                    {
                        return Err(CreatePlanError::InvalidDefinition);
                    }
                    parser.require_punctuation(')')?;
                }
                let destination = target.quoted(engine);
                let (fields, source) = parser.view_definition()?;
                let prefix = create_prefix(engine, kind);
                let security = if engine == Engine::Postgres {
                    " WITH (security_invoker = true)"
                } else {
                    ""
                };
                (
                    format!(
                        "{prefix}{destination}{security} AS SELECT {fields} FROM {}",
                        source.quoted(engine)
                    ),
                    Some(source),
                )
            }
            _ => unreachable!(),
        };
        parser.punctuation(';');
        if parser.peek().is_some() {
            return Err(CreatePlanError::UnsupportedStatement);
        }

        Ok(Self {
            engine,
            target,
            kind,
            source,
            sql,
        })
    }

    pub(in crate::desktop) fn table(
        engine: Engine,
        namespace: Option<&str>,
        name: &str,
        columns: &[(String, String, bool)],
    ) -> Result<Self, CreatePlanError> {
        if !crate::desktop::demo::relational(engine) {
            return Err(CreatePlanError::UnsupportedEngine);
        }
        if columns.is_empty() || columns.len() > MAX_COLUMNS {
            return Err(CreatePlanError::InvalidColumns);
        }
        let target = Name::validated(engine, namespace.map(str::to_owned), name.to_owned())?;

        let mut names = HashSet::new();
        let mut definitions = Vec::with_capacity(columns.len());
        for (index, (name, data_type, required)) in columns.iter().enumerate() {
            check_identifier(engine, name)?;
            if !names.insert(identifier_key(engine, name)) {
                return Err(CreatePlanError::InvalidColumns);
            }
            let mut types = Parser::new(engine, data_type)?;
            let data_type = types.data_type()?;
            if types.peek().is_some() {
                return Err(CreatePlanError::UnsupportedType);
            }
            let constraints = match (index == 0, required) {
                (true, _) => " NOT NULL PRIMARY KEY",
                (false, true) => " NOT NULL",
                (false, false) => " NULL",
            };
            definitions.push(format!(
                "{} {data_type}{constraints}",
                quoted_identifier(engine, name)
            ));
        }
        let sql = render_table(engine, &target, &definitions.join(", "));
        if sql.len() > MAX_SQL_BYTES {
            return Err(CreatePlanError::TooLarge);
        }

        Ok(Self {
            engine,
            target,
            kind: Kind::Table,
            source: None,
            sql,
        })
    }

    pub(in crate::desktop) fn engine(&self) -> Engine {
        self.engine
    }

    pub(in crate::desktop) fn sql(&self) -> &str {
        &self.sql
    }

    pub(in crate::desktop) fn sql_in_namespace(&self, namespace: &str) -> String {
        let prefix = create_prefix(self.engine, self.kind);
        let reviewed_target = self.target.quoted(self.engine);
        let definition_start = prefix.len() + reviewed_target.len();
        let namespace = quoted_identifier(self.engine, namespace);
        let object = quoted_identifier(self.engine, &self.target.object);
        // The grammar places the destination immediately after this prefix.
        // A server-resolved namespace changes only that canonical span.
        debug_assert_eq!(&self.sql[prefix.len()..definition_start], reviewed_target);
        format!(
            "{prefix}{namespace}.{object}{}",
            &self.sql[definition_start..]
        )
    }

    /// Bind both sides of the validated DDL before presenting it for approval.
    pub(in crate::desktop) fn in_schema(mut self, schema: &str) -> Result<Self, CreatePlanError> {
        if !allowed_namespace(self.engine, schema)
            || self.namespace().is_some_and(|s| s != schema)
            || self.source_namespace().is_some_and(|s| s != schema)
        {
            return Err(CreatePlanError::InvalidIdentifier);
        }
        check_identifier(self.engine, schema)?;
        self.sql = self.sql_in_namespace(schema);
        self.target.namespace = Some(schema.to_owned());
        if let Some(source) = &mut self.source {
            let original = source.quoted(self.engine);
            let prefix = self
                .sql
                .strip_suffix(&original)
                .ok_or(CreatePlanError::InvalidDefinition)?;
            source.namespace = Some(schema.to_owned());
            self.sql = format!("{prefix}{}", source.quoted(self.engine));
        }
        if self.sql.len() > MAX_SQL_BYTES {
            return Err(CreatePlanError::TooLarge);
        }
        Ok(self)
    }

    pub(in crate::desktop) fn kind(&self) -> Kind {
        self.kind
    }

    pub(in crate::desktop) fn name(&self) -> &str {
        &self.target.object
    }

    pub(in crate::desktop) fn namespace(&self) -> Option<&str> {
        self.target.namespace.as_deref()
    }

    pub(in crate::desktop) fn source_namespace(&self) -> Option<&str> {
        self.source.as_ref()?.namespace.as_deref()
    }
}

#[derive(Clone)]
struct Name {
    namespace: Option<String>,
    object: String,
}

impl Name {
    fn validated(
        engine: Engine,
        namespace: Option<String>,
        object: String,
    ) -> Result<Self, CreatePlanError> {
        check_identifier(engine, &object)?;
        if let Some(namespace) = &namespace {
            check_identifier(engine, namespace)?;
            if !allowed_namespace(engine, namespace) {
                return Err(CreatePlanError::InvalidIdentifier);
            }
        }
        if engine == Engine::Sqlite && object.to_ascii_lowercase().starts_with("sqlite_") {
            return Err(CreatePlanError::InvalidIdentifier);
        }
        Ok(Self { namespace, object })
    }

    fn quoted(&self, engine: Engine) -> String {
        let object = quoted_identifier(engine, &self.object);
        self.namespace.as_ref().map_or_else(
            || object.clone(),
            |namespace| format!("{}.{object}", quoted_identifier(engine, namespace)),
        )
    }
}

#[derive(Debug)]
enum Token<'a> {
    Word(&'a str),
    Identifier(String),
    Symbol(char),
}

struct Parser<'a> {
    engine: Engine,
    tokens: std::iter::Peekable<std::vec::IntoIter<Token<'a>>>,
}

impl<'a> Parser<'a> {
    fn new(engine: Engine, text: &'a str) -> Result<Self, CreatePlanError> {
        if text.len() > MAX_SQL_BYTES {
            return Err(CreatePlanError::TooLarge);
        }
        Ok(Self {
            engine,
            tokens: tokenize(engine, text)?.into_iter().peekable(),
        })
    }

    fn peek(&mut self) -> Option<&Token<'a>> {
        self.tokens.peek()
    }

    fn keyword(&mut self, value: &str) -> bool {
        if matches!(self.peek(), Some(Token::Word(word)) if word.eq_ignore_ascii_case(value)) {
            self.tokens.next();
            true
        } else {
            false
        }
    }

    fn punctuation(&mut self, value: char) -> bool {
        if matches!(self.peek(), Some(Token::Symbol(symbol)) if *symbol == value) {
            self.tokens.next();
            true
        } else {
            false
        }
    }

    fn require_punctuation(&mut self, value: char) -> Result<(), CreatePlanError> {
        if self.punctuation(value) {
            Ok(())
        } else {
            Err(CreatePlanError::InvalidDefinition)
        }
    }

    fn identifier(&mut self) -> Result<String, CreatePlanError> {
        let identifier = match self.tokens.next() {
            Some(Token::Identifier(value)) => value,
            Some(Token::Word(value))
                if value.starts_with(|character: char| {
                    character.is_ascii_alphabetic() || character == '_'
                }) =>
            {
                if self.engine == Engine::Postgres {
                    value.to_ascii_lowercase()
                } else {
                    value.to_owned()
                }
            }
            _ => return Err(CreatePlanError::InvalidIdentifier),
        };
        check_identifier(self.engine, &identifier)?;
        Ok(identifier)
    }

    fn name(&mut self) -> Result<Name, CreatePlanError> {
        let first = self.identifier()?;
        let (namespace, object) = if self.punctuation('.') {
            (Some(first), self.identifier()?)
        } else {
            (None, first)
        };
        Name::validated(self.engine, namespace, object)
    }

    fn table_definition(
        &mut self,
        mut collect: impl FnMut(ParsedColumn),
    ) -> Result<String, CreatePlanError> {
        self.require_punctuation('(')?;
        let mut columns = Vec::new();
        let mut names = HashSet::new();
        let mut inline_key = false;
        let mut table_key = None;
        loop {
            if self.keyword("PRIMARY") {
                if columns.is_empty() || inline_key || !self.keyword("KEY") {
                    return Err(CreatePlanError::InvalidColumns);
                }
                table_key = Some(self.primary_key(&names)?);
                self.require_punctuation(')')?;
                break;
            }
            if columns.len() == MAX_COLUMNS {
                return Err(CreatePlanError::InvalidColumns);
            }
            let name = self.identifier()?;
            if !names.insert(identifier_key(self.engine, &name)) {
                return Err(CreatePlanError::InvalidColumns);
            }
            let data_type = self.data_type()?;
            let mut column = format!("{} {data_type}", quoted_identifier(self.engine, &name));
            let mut required = None;
            let mut primary = false;
            loop {
                if self.keyword("NOT") {
                    if required.is_some() || !self.keyword("NULL") {
                        return Err(CreatePlanError::InvalidDefinition);
                    }
                    column.push_str(" NOT NULL");
                    required = Some(true);
                } else if self.keyword("NULL") {
                    if required.is_some() {
                        return Err(CreatePlanError::InvalidDefinition);
                    }
                    column.push_str(" NULL");
                    required = Some(false);
                } else if self.keyword("PRIMARY") {
                    if inline_key || !self.keyword("KEY") {
                        return Err(CreatePlanError::InvalidColumns);
                    }
                    column.push_str(" PRIMARY KEY");
                    inline_key = true;
                    primary = true;
                } else {
                    break;
                }
            }
            collect(ParsedColumn {
                name,
                data_type,
                required,
                primary,
            });
            columns.push(column);
            if !self.punctuation(',') {
                self.require_punctuation(')')?;
                break;
            }
        }
        columns.extend(table_key);
        Ok(columns.join(", "))
    }

    fn primary_key(&mut self, names: &HashSet<String>) -> Result<String, CreatePlanError> {
        self.require_punctuation('(')?;
        let mut parts = Vec::new();
        let mut keys = HashSet::new();
        loop {
            let name = self.identifier()?;
            let lookup = identifier_key(self.engine, &name);
            if !names.contains(&lookup) || !keys.insert(lookup) {
                return Err(CreatePlanError::InvalidColumns);
            }
            parts.push(quoted_identifier(self.engine, &name));
            if !self.punctuation(',') {
                break;
            }
        }
        self.require_punctuation(')')?;
        Ok(format!("PRIMARY KEY ({})", parts.join(", ")))
    }

    fn view_definition(&mut self) -> Result<(String, Name), CreatePlanError> {
        if !self.keyword("AS") || !self.keyword("SELECT") {
            return Err(CreatePlanError::InvalidDefinition);
        }
        let mut fields = Vec::new();
        if self.punctuation('*') {
            fields.push("*".to_owned());
        } else {
            loop {
                if fields.len() == MAX_COLUMNS {
                    return Err(CreatePlanError::InvalidColumns);
                }
                let name = self.identifier()?;
                // SQLite can interpret an unresolved double-quoted column
                // as a string. Backticks require it to resolve as a column.
                let mut field = if self.engine == Engine::Sqlite {
                    quoted_identifier(Engine::Mysql, &name)
                } else {
                    quoted_identifier(self.engine, &name)
                };
                if self.keyword("AS") {
                    let alias = self.identifier()?;
                    field.push_str(" AS ");
                    field.push_str(&quoted_identifier(self.engine, &alias));
                }
                fields.push(field);
                if !self.punctuation(',') {
                    break;
                }
            }
        }
        if !self.keyword("FROM") {
            return Err(CreatePlanError::InvalidDefinition);
        }
        Ok((fields.join(", "), self.name()?))
    }

    fn data_type(&mut self) -> Result<String, CreatePlanError> {
        if self.engine == Engine::Postgres && self.keyword("pg_catalog") {
            self.require_punctuation('.')?;
        }
        let Some(Token::Word(word)) = self.tokens.next() else {
            return Err(CreatePlanError::UnsupportedType);
        };
        let spelling = word.to_ascii_uppercase();
        let (name, arguments) =
            builtin_type(self.engine, &spelling).ok_or(CreatePlanError::UnsupportedType)?;
        let mut data_type = name.to_owned();
        if !self.punctuation('(') {
            return if matches!(arguments, Arguments::Length { required: true, .. }) {
                Err(CreatePlanError::UnsupportedType)
            } else {
                Ok(data_type)
            };
        }
        let parameters = match arguments {
            Arguments::None => return Err(CreatePlanError::UnsupportedType),
            Arguments::Length { max, allow_max, .. } => {
                if allow_max && self.keyword("MAX") {
                    "MAX".to_owned()
                } else {
                    self.number(1, max)?.to_string()
                }
            }
            Arguments::Precision { max } => {
                let precision = self.number(1, max)?;
                if self.punctuation(',') {
                    let scale = self.number(0, precision)?;
                    format!("{precision}, {scale}")
                } else {
                    precision.to_string()
                }
            }
            Arguments::Fraction { max } => self.number(0, max)?.to_string(),
        };
        self.require_punctuation(')')?;
        data_type.push('(');
        data_type.push_str(&parameters);
        data_type.push(')');
        Ok(data_type)
    }

    fn number(&mut self, minimum: u16, maximum: u16) -> Result<u16, CreatePlanError> {
        let Some(Token::Word(number)) = self.tokens.next() else {
            return Err(CreatePlanError::UnsupportedType);
        };
        number
            .parse::<u16>()
            .ok()
            .filter(|value| (minimum..=maximum).contains(value))
            .ok_or(CreatePlanError::UnsupportedType)
    }
}

fn tokenize(engine: Engine, mut remainder: &str) -> Result<Vec<Token<'_>>, CreatePlanError> {
    let mut tokens = Vec::new();
    loop {
        remainder = remainder.trim_start_matches(|character: char| character.is_ascii_whitespace());
        let Some(first) = remainder.chars().next() else {
            return Ok(tokens);
        };
        if let Some(rest) = skip_comment(engine, remainder)? {
            remainder = rest;
            continue;
        }
        if "(),;.*=".contains(first) {
            tokens.push(Token::Symbol(first));
            remainder = &remainder[1..];
            continue;
        }
        if let Some(close) = quote_end(engine, first) {
            let (name, rest) = take_identifier(
                remainder,
                close,
                first != '[' || engine == Engine::SqlServer,
            )?;
            tokens.push(Token::Identifier(name));
            remainder = rest;
            continue;
        }
        let word_len = remainder
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count();
        if word_len == 0 {
            return Err(CreatePlanError::InvalidDefinition);
        }
        tokens.push(Token::Word(&remainder[..word_len]));
        remainder = &remainder[word_len..];
    }
}

fn skip_comment(engine: Engine, input: &str) -> Result<Option<&str>, CreatePlanError> {
    if (input.starts_with("--")
        && (engine != Engine::Mysql || input.as_bytes().get(2).is_none_or(|byte| *byte <= b' ')))
        || (engine == Engine::Mysql && input.starts_with('#'))
    {
        let ends_on_cr = matches!(engine, Engine::SqlServer | Engine::Postgres);
        let len = input
            .find(|character| character == '\n' || (ends_on_cr && character == '\r'))
            .unwrap_or(input.len());
        return Ok(Some(&input[len..]));
    }
    if !input.starts_with("/*") {
        return Ok(None);
    }
    if ["/*!", "/*M!", "/*m!", "/*+"]
        .iter()
        .any(|prefix| input.starts_with(prefix))
    {
        return Err(CreatePlanError::UnsupportedStatement);
    }
    let nested = matches!(engine, Engine::SqlServer | Engine::Postgres);
    let mut remaining = &input[2..];
    let mut depth = 1;
    while let Some(index) = remaining.find(['/', '*']) {
        let boundary = &remaining[index..];
        if let Some(rest) = boundary.strip_prefix("*/") {
            depth -= 1;
            if depth == 0 {
                return Ok(Some(rest));
            }
            remaining = rest;
        } else if nested && let Some(rest) = boundary.strip_prefix("/*") {
            depth += 1;
            remaining = rest;
        } else {
            remaining = &boundary[1..];
        }
    }
    Err(CreatePlanError::InvalidDefinition)
}

fn quote_end(engine: Engine, open: char) -> Option<char> {
    match open {
        '"' if engine != Engine::Mysql => Some('"'),
        '`' if matches!(engine, Engine::Mysql | Engine::Sqlite) => Some('`'),
        '[' if matches!(engine, Engine::SqlServer | Engine::Sqlite) => Some(']'),
        _ => None,
    }
}

fn take_identifier(
    input: &str,
    close: char,
    doubled: bool,
) -> Result<(String, &str), CreatePlanError> {
    let mut name = String::new();
    let mut remaining = &input[1..];
    while let Some(end) = remaining.find(close) {
        name.push_str(&remaining[..end]);
        remaining = &remaining[end + 1..];
        if let Some(rest) = remaining.strip_prefix(close)
            && doubled
        {
            name.push(close);
            remaining = rest;
        } else {
            return Ok((name, remaining));
        }
    }
    Err(CreatePlanError::InvalidIdentifier)
}

pub(super) fn check_identifier(engine: Engine, name: &str) -> Result<(), CreatePlanError> {
    let length_ok = match engine {
        Engine::Postgres => name.len() <= 63,
        Engine::Mysql => name.encode_utf16().count() <= 64,
        Engine::SqlServer => name.encode_utf16().count() <= 128,
        _ => name.len() <= 128,
    };
    if name.is_empty()
        || name.trim() != name
        || !length_ok
        || !name.chars().all(|character| {
            character.is_alphanumeric()
                || matches!(character, '_' | '-' | ' ' | '.' | '"' | '`' | ']')
        })
    {
        return Err(CreatePlanError::InvalidIdentifier);
    }
    Ok(())
}

fn allowed_namespace(engine: Engine, namespace: &str) -> bool {
    let name = namespace.to_ascii_lowercase();
    match engine {
        Engine::Postgres => name != "information_schema" && !name.starts_with("pg_"),
        Engine::SqlServer => !matches!(name.as_str(), "sys" | "information_schema"),
        Engine::Sqlite => name == "main",
        // MySQL qualifies with a database name. The selected connection is the
        // authority for that database, and the reviewed SQL stays inside it.
        _ => false,
    }
}

fn identifier_key(engine: Engine, identifier: &str) -> String {
    if engine == Engine::Postgres {
        identifier.to_owned()
    } else {
        identifier.to_lowercase()
    }
}

pub(in crate::desktop) fn quoted_identifier(engine: Engine, name: &str) -> String {
    match engine {
        Engine::Mysql => format!("`{}`", name.replace('`', "``")),
        Engine::SqlServer => format!("[{}]", name.replace(']', "]]")),
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

fn render_table(engine: Engine, name: &Name, definition: &str) -> String {
    let table = name.quoted(engine);
    let storage = if engine == Engine::Mysql {
        " ENGINE=InnoDB"
    } else {
        ""
    };
    format!(
        "{}{table} ({definition}){storage}",
        create_prefix(engine, Kind::Table)
    )
}

fn create_prefix(engine: Engine, kind: Kind) -> &'static str {
    match kind {
        Kind::Table => "CREATE TABLE ",
        Kind::View if engine == Engine::Mysql => "CREATE SQL SECURITY INVOKER VIEW ",
        Kind::View => "CREATE VIEW ",
        _ => unreachable!("only tables and views have a create plan"),
    }
}

enum Arguments {
    None,
    Length {
        max: u16,
        required: bool,
        allow_max: bool,
    },
    Precision {
        max: u16,
    },
    Fraction {
        max: u16,
    },
}

fn builtin_type(engine: Engine, name: &str) -> Option<(&'static str, Arguments)> {
    use Arguments::{Fraction, Length, None as NoArguments, Precision};

    let length = |max, required, allow_max| Length {
        max,
        required,
        allow_max,
    };
    let precision = Precision { max: 38 };
    // PostgreSQL allows search_path to put pg_catalog after a user schema.
    // Qualify built-in types so a same-named user-defined type cannot replace them.
    Some(match (engine, name) {
        (Engine::Postgres, "INT" | "INTEGER" | "INT4") => ("pg_catalog.int4", NoArguments),
        (Engine::Postgres, "BIGINT" | "INT8") => ("pg_catalog.int8", NoArguments),
        (Engine::Postgres, "SMALLINT" | "INT2") => ("pg_catalog.int2", NoArguments),
        (Engine::Postgres, "BOOLEAN" | "BOOL") => ("pg_catalog.bool", NoArguments),
        (Engine::Postgres, "TEXT") => ("pg_catalog.text", NoArguments),
        (Engine::Postgres, "DATE") => ("pg_catalog.date", NoArguments),
        (Engine::Postgres, "TIMESTAMP") => ("pg_catalog.timestamp", Fraction { max: 6 }),
        (Engine::Postgres, "TIMESTAMPTZ") => ("pg_catalog.timestamptz", Fraction { max: 6 }),
        (Engine::Postgres, "UUID") => ("pg_catalog.uuid", NoArguments),
        (Engine::Postgres, "BYTEA") => ("pg_catalog.bytea", NoArguments),
        (Engine::Postgres, "JSON") => ("pg_catalog.json", NoArguments),
        (Engine::Postgres, "JSONB") => ("pg_catalog.jsonb", NoArguments),
        (Engine::Postgres, "REAL" | "FLOAT4") => ("pg_catalog.float4", NoArguments),
        (Engine::Postgres, "FLOAT8") => ("pg_catalog.float8", NoArguments),
        (Engine::Postgres, "DECIMAL" | "NUMERIC") => ("pg_catalog.numeric", precision),
        (Engine::Postgres, "VARCHAR") => ("pg_catalog.varchar", length(8_000, false, false)),
        (Engine::Postgres, "CHAR" | "BPCHAR") => ("pg_catalog.bpchar", length(8_000, true, false)),
        (Engine::Mysql | Engine::SqlServer, "INT" | "INTEGER") => ("INT", NoArguments),
        (Engine::Mysql | Engine::SqlServer, "BIGINT") => ("BIGINT", NoArguments),
        (Engine::Mysql | Engine::SqlServer, "SMALLINT") => ("SMALLINT", NoArguments),
        (Engine::Mysql | Engine::SqlServer, "TINYINT") => ("TINYINT", NoArguments),
        (Engine::Mysql | Engine::SqlServer, "DATE") => ("DATE", NoArguments),
        (Engine::Mysql | Engine::SqlServer, "DECIMAL" | "NUMERIC") => ("DECIMAL", precision),
        (Engine::Mysql, "VARCHAR") => ("VARCHAR", length(8_000, true, false)),
        (Engine::Mysql, "CHAR") => ("CHAR", length(255, true, false)),
        (Engine::Mysql, "VARBINARY") => ("VARBINARY", length(8_000, true, false)),
        (Engine::Mysql, "TEXT") => ("TEXT", NoArguments),
        (Engine::Mysql, "JSON") => ("JSON", NoArguments),
        (Engine::Mysql, "BLOB") => ("BLOB", NoArguments),
        (Engine::Mysql, "BOOLEAN" | "BOOL") => ("BOOLEAN", NoArguments),
        (Engine::Mysql, "DATETIME") => ("DATETIME", Fraction { max: 6 }),
        (Engine::Mysql, "TIMESTAMP") => ("TIMESTAMP", Fraction { max: 6 }),
        (Engine::SqlServer, "VARCHAR") => ("VARCHAR", length(8_000, true, true)),
        (Engine::SqlServer, "NVARCHAR") => ("NVARCHAR", length(4_000, true, true)),
        (Engine::SqlServer, "CHAR") => ("CHAR", length(8_000, true, false)),
        (Engine::SqlServer, "NCHAR") => ("NCHAR", length(4_000, true, false)),
        (Engine::SqlServer, "VARBINARY") => ("VARBINARY", length(8_000, true, true)),
        (Engine::SqlServer, "BIT") => ("BIT", NoArguments),
        (Engine::SqlServer, "UNIQUEIDENTIFIER") => ("UNIQUEIDENTIFIER", NoArguments),
        (Engine::SqlServer, "DATETIME") => ("DATETIME", NoArguments),
        (Engine::SqlServer, "DATETIME2") => ("DATETIME2", Fraction { max: 7 }),
        (Engine::SqlServer, "TIME") => ("TIME", Fraction { max: 7 }),
        (Engine::SqlServer, "REAL") => ("REAL", NoArguments),
        (Engine::SqlServer, "FLOAT") => ("FLOAT", Precision { max: 53 }),
        (Engine::Sqlite, "INTEGER") => ("INTEGER", NoArguments),
        (Engine::Sqlite, "INT") => ("INT", NoArguments),
        (Engine::Sqlite, "TEXT") => ("TEXT", NoArguments),
        (Engine::Sqlite, "REAL") => ("REAL", NoArguments),
        (Engine::Sqlite, "BLOB") => ("BLOB", NoArguments),
        (Engine::Sqlite, "NUMERIC" | "DECIMAL") => ("NUMERIC", precision),
        (Engine::Sqlite, "VARCHAR") => ("VARCHAR", length(8_000, false, false)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_same_table_type_for_script_and_designer() {
        let columns = [
            ("id".to_owned(), "INTEGER".to_owned(), true),
            ("name".to_owned(), "VARCHAR(50)".to_owned(), true),
        ];
        for (engine, schema, table, expected) in [
            (
                Engine::SqlServer,
                Some("sales"),
                "sales.orders",
                "CREATE TABLE [sales].[orders] ([id] INT NOT NULL PRIMARY KEY, [name] VARCHAR(50) NOT NULL)",
            ),
            (
                Engine::Postgres,
                Some("sales"),
                "sales.orders",
                r#"CREATE TABLE "sales"."orders" ("id" pg_catalog.int4 NOT NULL PRIMARY KEY, "name" pg_catalog.varchar(50) NOT NULL)"#,
            ),
            (
                Engine::Mysql,
                None,
                "orders",
                "CREATE TABLE `orders` (`id` INT NOT NULL PRIMARY KEY, `name` VARCHAR(50) NOT NULL) ENGINE=InnoDB",
            ),
            (
                Engine::Sqlite,
                Some("main"),
                "main.orders",
                r#"CREATE TABLE "main"."orders" ("id" INTEGER NOT NULL PRIMARY KEY, "name" VARCHAR(50) NOT NULL)"#,
            ),
        ] {
            let sql = format!(
                "CREATE TABLE {table} (id INTEGER NOT NULL PRIMARY KEY, name VARCHAR(50) NOT NULL);"
            );
            let manual = CreatePlan::parse(engine, &sql).unwrap();
            let form = CreatePlan::table(engine, schema, "orders", &columns).unwrap();
            assert_eq!(manual.engine(), engine);
            assert_eq!(manual.kind(), Kind::Table);
            assert_eq!(manual.namespace(), schema);
            assert_eq!(manual.name(), "orders");
            assert_eq!(manual.sql(), expected);
            assert_eq!(form.sql(), expected);
            assert_eq!(CreatePlan::parse(engine, expected).unwrap().sql(), expected);
        }
    }

    #[test]
    fn retains_quoted_names_and_applies_invoker_security_to_views() {
        let postgres = CreatePlan::parse(
            Engine::Postgres,
            r#"CREATE VIEW "Sales"."Daily Totals" AS SELECT id AS "Order Number" FROM Sales."Orders""#,
        ).unwrap();
        assert_eq!(postgres.kind(), Kind::View);
        assert_eq!(postgres.namespace(), Some("Sales"));
        assert_eq!(postgres.name(), "Daily Totals");
        assert_eq!(postgres.source_namespace(), Some("sales"));
        assert_eq!(
            postgres.sql(),
            r#"CREATE VIEW "Sales"."Daily Totals" WITH (security_invoker = true) AS SELECT "id" AS "Order Number" FROM "sales"."Orders""#
        );
        let mysql =
            CreatePlan::parse(Engine::Mysql, "CREATE VIEW totals AS SELECT * FROM orders").unwrap();
        assert_eq!(
            mysql.sql(),
            "CREATE SQL SECURITY INVOKER VIEW `totals` AS SELECT * FROM `orders`"
        );
        assert_eq!(
            CreatePlan::parse(Engine::Mysql, mysql.sql()).unwrap().sql(),
            mysql.sql()
        );
        let sql_server = CreatePlan::parse(
            Engine::SqlServer,
            "CREATE VIEW [Sales].[Daily Totals] AS SELECT id FROM [Sales].[Order ]] 2024]",
        )
        .unwrap();
        assert_eq!(
            sql_server.sql(),
            "CREATE VIEW [Sales].[Daily Totals] AS SELECT [id] FROM [Sales].[Order ]] 2024]"
        );
    }

    #[test]
    fn rejects_batches_altering_intent_and_unsupported_table_features() {
        for sql in [
            "CREATE TABLE t (id INT); DROP TABLE t",
            "CREATE TABLE t (id INT)\nGO",
            "CREATE TABLE t AS SELECT id FROM t2",
            "CREATE TABLE t (id INT DEFAULT faker())",
            "CREATE TABLE t (id INT, id INT)",
            "CREATE TABLE t (age INT PRIMARY KEY, id INT PRIMARY KEY)",
            "CREATE TABLE t (id INT, PRIMARY KEY (missing))",
            "CREATE TABLE t (id INT);;",
            "CREATE TABLE #t (id INT)",
            "CREATE TABLE [db].[dbo].[t] (id INT)",
            "CREATE TABLE [sys].[t] (id INT)",
            "CREATE TABLE t (id dbo.custom)",
            "CREATE OR ALTER VIEW dbo.report AS SELECT id FROM dbo.orders",
            "CREATE VIEW report AS SELECT getdate() FROM orders",
            "CREATE VIEW report AS SELECT id FROM orders JOIN staff ON orders.id = staff.order_id",
            "CREATE VIEW report AS SELECT id FROM orders; EXEC some_proc",
            "ALTER TABLE t ADD id INT",
            "BEGIN TRAN; CREATE TABLE t (id INT)",
        ] {
            assert!(CreatePlan::parse(Engine::SqlServer, sql).is_err(), "{sql}");
        }
    }

    #[test]
    fn rejects_untrusted_names_and_cross_database_features() {
        for (engine, sql) in [
            (Engine::Postgres, "CREATE TABLE pg_catalog.bad (id INTEGER)"),
            (Engine::Postgres, "CREATE TABLE t (x public.text)"),
            (
                Engine::Postgres,
                "CREATE VIEW v WITH (security_invoker = false) AS SELECT id FROM t",
            ),
            (Engine::Postgres, "CREATE TABLE t (v VARCHAR(0))"),
            (Engine::Mysql, "CREATE TABLE other.orders (id INT)"),
            (
                Engine::Mysql,
                "CREATE VIEW v AS SELECT id FROM other.orders",
            ),
            (Engine::Mysql, "CREATE TABLE t (id INT) ENGINE=MyISAM"),
            (
                Engine::Mysql,
                "CREATE DEFAULT VIEW v AS SELECT * FROM orders",
            ),
            (
                Engine::Mysql,
                "CREATE SQL SECURITY DEFINER VIEW v AS SELECT * FROM orders",
            ),
            (Engine::Mysql, "/*! CREATE TABLE t (id INT) */"),
            (Engine::Sqlite, "CREATE TABLE temp.t (id INT)"),
            (Engine::Sqlite, "CREATE TABLE sqlite_reserved (id INT)"),
            (Engine::Sqlite, "CREATE VIRTUAL TABLE t USING fts5(name)"),
            (Engine::Redis, "CREATE TABLE t (id INT)"),
        ] {
            assert!(CreatePlan::parse(engine, sql).is_err(), "{sql}");
        }
        let malicious = [(
            "id\"; DROP TABLE orders; --".to_owned(),
            "INTEGER".to_owned(),
            true,
        )];
        assert!(CreatePlan::table(Engine::Postgres, Some("public"), "orders", &malicious).is_err());
    }

    #[test]
    fn admits_only_a_well_formed_and_bounded_selection() {
        let valid = "/* Comments preserve boundaries */ CREATE TABLE dbo.t (id INT, sub INT NOT NULL, PRIMARY KEY (id, sub)); -- trailing";
        let plan = CreatePlan::parse(Engine::SqlServer, valid).unwrap();
        assert_eq!(
            plan.sql(),
            "CREATE TABLE [dbo].[t] ([id] INT, [sub] INT NOT NULL, PRIMARY KEY ([id], [sub]))"
        );
        assert_eq!(
            CreatePlan::parse(Engine::SqlServer, &" ".repeat(MAX_SQL_BYTES + 1)).err(),
            Some(CreatePlanError::TooLarge)
        );
        assert_eq!(
            CreatePlan::parse(Engine::SqlServer, "CREATE TABLE t (x NVARCHAR(4001))").err(),
            Some(CreatePlanError::UnsupportedType)
        );
    }
}

#[test]
fn scoped_ddl_binds_the_destination_and_view_source_before_review() {
    for engine in [Engine::Postgres, Engine::SqlServer] {
        let pin = |sql: &str| CreatePlan::parse(engine, sql).unwrap().in_schema("sales");
        let view = pin("CREATE VIEW current_orders AS SELECT id FROM orders").unwrap();
        assert_eq!(view.namespace(), Some("sales"));
        assert_eq!(view.source_namespace(), Some("sales"));
        assert_eq!(
            view.sql()
                .matches(&quoted_identifier(engine, "sales"))
                .count(),
            2
        );
        assert_eq!(view.sql(), view.sql_in_namespace("sales"));
        assert!(pin("CREATE TABLE other.orders (id INT)").is_err());
        assert!(pin("CREATE VIEW current_orders AS SELECT id FROM other.orders").is_err());
    }
}
