use super::super::{
    Credentials, Kind, Object,
    relational::{connect_mysql, connect_postgres},
    server_select::{Literal, SelectPlan, preview},
};
use super::{
    MAX_COLUMNS, MAX_RESULT_BYTES, MAX_ROWS, ReadColumn, ReadIssue, ReadResults, StructureColumn,
    TableRead,
};
use crate::desktop::profile::{Engine, Field, ProfileDraft};
use futures_util::TryStreamExt;
use sqlx::{
    AssertSqlSafe, Connection, MySqlConnection, PgConnection, Row, mysql::MySqlDatabaseError,
};

const TEXT_CHARS: usize = 2_048;
const BINARY_BYTES: usize = 1_024;

enum Request {
    Query(SelectPlan),
    Preview(preview::Plan),
    Table(Object),
}

impl Request {
    fn target(&self) -> Result<(Option<&str>, &str), ReadIssue> {
        match self {
            // Preview has its own multi-source path, including literal-only seeds.
            Self::Preview(_) => Err(ReadIssue::InvalidQuery),
            Self::Query(plan) => Ok((plan.schema.as_deref(), &plan.table)),
            Self::Table(object) => Ok((Some(&object.namespace), &object.name)),
        }
    }

    fn plan(&self) -> Option<&SelectPlan> {
        match self {
            Self::Query(plan) => Some(plan),
            Self::Preview(_) | Self::Table(_) => None,
        }
    }

    fn check_kind(&self, kind: Kind) -> Result<(), ReadIssue> {
        match self {
            Self::Table(object) if object.kind != kind => Err(ReadIssue::MissingObject),
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueKind {
    Integer,
    Number,
    Text,
    Scalar(&'static str),
    Binary,
    Unsupported,
}

impl ValueKind {
    fn label(self) -> &'static str {
        match self {
            Self::Integer => "INTEGER",
            Self::Number => "NUMBER",
            Self::Text => "TEXT",
            Self::Scalar(label) => label,
            Self::Binary => "BINARY",
            Self::Unsupported => "Unsupported",
        }
    }

    fn supports(self, literal: &Literal) -> bool {
        matches!(
            (self, literal),
            (Self::Integer | Self::Number, Literal::Integer(_)) | (Self::Text, Literal::Text(_))
        )
    }

    fn orderable(self) -> bool {
        !matches!(
            self,
            Self::Binary | Self::Unsupported | Self::Scalar("JSON" | "XML")
        )
    }
}

struct Column {
    structure: StructureColumn,
    kind: ValueKind,
    virtual_generated: bool,
    invisible: bool,
}

struct Relation {
    schema: String,
    name: String,
    kind: Kind,
    readable: bool,
}

impl Relation {
    fn qualified(&self, engine: Engine) -> String {
        format!(
            "{}.{}",
            quote(engine, &self.schema),
            quote(engine, &self.name)
        )
    }
}

pub(super) async fn query(
    draft: &ProfileDraft,
    auth: &Credentials,
    plan: SelectPlan,
) -> Result<ReadResults, ReadIssue> {
    inspect(draft, auth, Request::Query(plan)).await?.data
}

pub(super) async fn preview(
    draft: &ProfileDraft,
    auth: &Credentials,
    plan: preview::Plan,
) -> Result<ReadResults, ReadIssue> {
    inspect(draft, auth, Request::Preview(plan)).await?.data
}

pub(super) async fn table(
    draft: &ProfileDraft,
    auth: &Credentials,
    object: Object,
) -> Result<TableRead, ReadIssue> {
    inspect(draft, auth, Request::Table(object)).await
}

async fn inspect(
    draft: &ProfileDraft,
    auth: &Credentials,
    request: Request,
) -> Result<TableRead, ReadIssue> {
    match draft.engine {
        Engine::Postgres => postgres(draft, auth, &request).await,
        Engine::Mysql => mysql(draft, auth, &request).await,
        _ => Err(ReadIssue::Unsupported),
    }
}

fn quote(engine: Engine, identifier: &str) -> String {
    let quote = if engine == Engine::Mysql { '`' } else { '"' };
    let doubled = format!("{quote}{quote}");
    format!("{quote}{}{quote}", identifier.replace(quote, &doubled))
}

fn clean_name(identifier: &str) -> bool {
    !identifier.is_empty() && identifier.len() <= 256 && !identifier.chars().any(char::is_control)
}

fn kind(value: &str) -> Result<Kind, ReadIssue> {
    match value {
        "r" | "p" | "BASE TABLE" => Ok(Kind::Table),
        "v" | "VIEW" => Ok(Kind::View),
        "m" => Ok(Kind::MaterializedView),
        _ => Err(ReadIssue::UnsupportedObject),
    }
}

fn clipped(text: &mut String, max_chars: usize) -> bool {
    if let Some((offset, _)) = text.char_indices().nth(max_chars) {
        text.truncate(offset);
        text.push('…');
        true
    } else {
        false
    }
}

fn db_issue(error: sqlx::Error) -> ReadIssue {
    if let sqlx::Error::Database(error) = &error {
        if let Some(error) = error.try_downcast_ref::<MySqlDatabaseError>() {
            return match error.number() {
                3024 => ReadIssue::Timeout,
                1205 | 1213 => ReadIssue::Locked,
                1146 => ReadIssue::MissingObject,
                1054 | 1142 | 1143 => ReadIssue::InvalidQuery,
                _ => ReadIssue::Unavailable,
            };
        }
        match error.code().as_deref() {
            Some("57014") => return ReadIssue::Timeout,
            Some("55P03" | "40P01") => return ReadIssue::Locked,
            Some("42P01") => return ReadIssue::MissingObject,
            Some("42501" | "42703") => return ReadIssue::InvalidQuery,
            _ => {}
        }
    }
    ReadIssue::Unavailable
}

fn postgres_kind(namespace: &str, data_type: &str) -> ValueKind {
    if namespace != "pg_catalog" {
        return ValueKind::Unsupported;
    }
    match data_type {
        "int2" | "int4" | "int8" => ValueKind::Integer,
        "numeric" | "float4" | "float8" => ValueKind::Number,
        "text" | "varchar" | "bpchar" => ValueKind::Text,
        "bool" => ValueKind::Scalar("BOOLEAN"),
        "date" | "time" | "timetz" | "timestamp" | "timestamptz" | "interval" => {
            ValueKind::Scalar("DATE / TIME")
        }
        "json" | "jsonb" => ValueKind::Scalar("JSON"),
        "xml" => ValueKind::Scalar("XML"),
        "uuid" | "inet" | "cidr" | "macaddr" | "macaddr8" => ValueKind::Scalar("VALUE"),
        "bytea" => ValueKind::Binary,
        _ => ValueKind::Unsupported,
    }
}

async fn pg_checked(
    read: &mut PgConnection,
    search_path: &[String],
    schema: Option<&str>,
    name: &str,
    require_read: bool,
) -> Result<(Relation, Vec<Column>), ReadIssue> {
    let path = schema.map_or_else(|| search_path.to_vec(), |scope| vec![scope.to_owned()]);
    let (oid, relation) = pg_relation(read, &path, name).await?;

    if require_read && !relation.readable {
        return Err(ReadIssue::UnsupportedObject);
    }

    if relation.readable {
        // Acquire a read lock before revalidating the relation. ONLY keeps
        // inherited and foreign children outside the admitted table.
        let lock = format!(
            "LOCK TABLE ONLY {} IN ACCESS SHARE MODE",
            relation.qualified(Engine::Postgres)
        );
        match sqlx::query(AssertSqlSafe(lock)).execute(&mut *read).await {
            Ok(_) => {
                let (locked_oid, locked) =
                    pg_relation(read, std::slice::from_ref(&relation.schema), &relation.name)
                        .await?;
                if locked_oid != oid || !locked.readable {
                    return Err(ReadIssue::MissingObject);
                }
            }
            Err(error) => return Err(db_issue(error)),
        }
    }

    let mut columns = pg_columns(read, oid).await?;
    check_columns(&mut columns)?;

    Ok((relation, columns))
}

async fn postgres(
    draft: &ProfileDraft,
    auth: &Credentials,
    request: &Request,
) -> Result<TableRead, ReadIssue> {
    let mut connection = connect_postgres(draft, auth)
        .await
        .map_err(|_| ReadIssue::Unavailable)?;
    let mut read = connection.begin().await.map_err(db_issue)?;
    sqlx::query("SET TRANSACTION READ ONLY")
        .execute(&mut *read)
        .await
        .map_err(db_issue)?;
    let (database, search_path): (String, Vec<String>) = sqlx::query_as(
        "SELECT pg_catalog.current_database()::pg_catalog.text,
                pg_catalog.current_schemas(true)::pg_catalog.text[]",
    )
    .fetch_one(&mut *read)
    .await
    .map_err(db_issue)?;
    if database != draft.value(Field::Database) {
        return Err(ReadIssue::Unavailable);
    }
    for setting in [
        "SET LOCAL search_path = pg_catalog",
        "SET LOCAL statement_timeout = '4s'",
        "SET LOCAL lock_timeout = '800ms'",
        "SET LOCAL row_security = off",
    ] {
        sqlx::query(setting)
            .execute(&mut *read)
            .await
            .map_err(db_issue)?;
    }
    if let Request::Preview(plan) = request {
        let mut tables = vec![];
        for (i, src) in plan.sources.iter().enumerate() {
            let (relation, columns) = pg_checked(
                &mut read,
                &search_path,
                src.schema.as_deref(),
                &src.name,
                true,
            )
            .await?;
            tables.push(preview_table(Engine::Postgres, i, &relation, columns));
        }
        let q = plan.build(Engine::Postgres, &tables, false, "")?;
        let data = pg_fetch(&mut read, ReadShape::preview(q)).await;
        return Ok(TableRead {
            ddl: None,
            columns: vec![],
            data,
        });
    }
    let (schema, name) = request.target()?;
    let (relation, columns) = pg_checked(
        &mut read,
        &search_path,
        schema,
        name,
        request.plan().is_some(),
    )
    .await?;
    request.check_kind(relation.kind)?;
    let selected = if relation.readable {
        pg_data(&mut read, &relation, &columns, request.plan()).await
    } else {
        Err(ReadIssue::UnsupportedObject)
    };
    Ok(TableRead {
        ddl: None,
        data: selected,
        columns: columns.into_iter().map(|column| column.structure).collect(),
    })
}

async fn pg_relation(
    connection: &mut PgConnection,
    path: &[String],
    name: &str,
) -> Result<(i64, Relation), ReadIssue> {
    if !clean_name(name) {
        return Err(ReadIssue::UnsupportedObject);
    }
    let result: Option<(i64, String, String, String, bool)> = sqlx::query_as(
        "SELECT c.oid::bigint, n.nspname::text, c.relname::text,
                c.relkind::text,
                (c.relkind = 'r' AND am.amname = 'heap' AND NOT c.relrowsecurity
                 AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_inherits i WHERE i.inhparent = c.oid)
                 AND pg_catalog.has_table_privilege(c.oid, 'SELECT'))
         FROM pg_catalog.pg_class c
         JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
         LEFT JOIN pg_catalog.pg_am am ON am.oid = c.relam
         WHERE c.relname::text COLLATE pg_catalog.\"C\" = $1
           AND n.nspname::text COLLATE pg_catalog.\"C\" = ANY($2::pg_catalog.text[])
           AND pg_catalog.has_schema_privilege(n.oid, 'USAGE')
         ORDER BY pg_catalog.array_position($2, n.nspname::text) LIMIT 1",
    )
    .bind(name)
    .bind(path)
    .fetch_optional(connection)
    .await
    .map_err(db_issue)?;
    let (oid, schema, name, raw_kind, readable) = result.ok_or(ReadIssue::MissingObject)?;
    let system = schema.to_ascii_lowercase();
    if !clean_name(&schema) || system.starts_with("pg_") || system == "information_schema" {
        return Err(ReadIssue::UnsupportedObject);
    }
    Ok((
        oid,
        Relation {
            schema,
            name,
            kind: kind(&raw_kind)?,
            readable,
        },
    ))
}

async fn pg_columns(connection: &mut PgConnection, oid: i64) -> Result<Vec<Column>, ReadIssue> {
    let rows = sqlx::query(
        "SELECT a.attname::text AS name,
                pg_catalog.left(pg_catalog.format_type(a.atttypid, a.atttypmod), 2049) AS column_type,
                a.attnotnull AS not_null, t.typnotnull AS domain_not_null,
                p.ord AS pk_order,
                pg_catalog.left(pg_catalog.pg_get_expr(d.adbin, d.adrelid), 2049) AS default_value,
                nt.nspname::text AS type_schema, t.typname::text AS type_name,
                (a.attgenerated = 'v') AS virtual_generated
         FROM pg_catalog.pg_attribute a
         JOIN pg_catalog.pg_type t ON t.oid = a.atttypid
         JOIN pg_catalog.pg_namespace nt ON nt.oid = t.typnamespace
         LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
         LEFT JOIN LATERAL (
             SELECT n.ord
             FROM pg_catalog.pg_index i,
                  pg_catalog.unnest(i.indkey) WITH ORDINALITY AS n(attnum, ord)
             WHERE i.indrelid = a.attrelid AND i.indisprimary
               AND n.attnum = a.attnum AND n.ord <= i.indnkeyatts
             LIMIT 1
         ) p ON true
         WHERE a.attrelid = $1::bigint::oid AND a.attnum > 0 AND NOT a.attisdropped
         ORDER BY a.attnum LIMIT 65",
    )
    .bind(oid)
    .fetch_all(connection)
    .await
    .map_err(db_issue)?;
    rows.into_iter()
        .map(|row| {
            let schema: &str = row.try_get("type_schema").map_err(db_issue)?;
            let data_type: &str = row.try_get("type_name").map_err(db_issue)?;
            let not_null: bool = row.try_get("not_null").map_err(db_issue)?;
            let domain_not_null: bool = row.try_get("domain_not_null").map_err(db_issue)?;
            let pk: Option<i64> = row.try_get("pk_order").map_err(db_issue)?;
            Ok(Column {
                kind: postgres_kind(schema, data_type),
                virtual_generated: row.try_get("virtual_generated").map_err(db_issue)?,
                invisible: false,
                structure: StructureColumn {
                    name: row.try_get("name").map_err(db_issue)?,
                    data_type: row.try_get("column_type").map_err(db_issue)?,
                    nullable: !(not_null || domain_not_null),
                    primary_key: pk.unwrap_or(0),
                    default_value: row.try_get("default_value").map_err(db_issue)?,
                },
            })
        })
        .collect()
}

fn mysql_kind(data_type: &str) -> ValueKind {
    match data_type {
        "tinyint" | "smallint" | "mediumint" | "int" | "bigint" => ValueKind::Integer,
        "decimal" | "float" | "double" => ValueKind::Number,
        "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" => ValueKind::Text,
        "date" | "time" | "datetime" | "timestamp" | "year" => ValueKind::Scalar("DATE / TIME"),
        "json" => ValueKind::Scalar("JSON"),
        "enum" | "set" => ValueKind::Scalar("VALUE"),
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" | "bit" => {
            ValueKind::Binary
        }
        _ => ValueKind::Unsupported,
    }
}

async fn mysql_checked(
    read: &mut MySqlConnection,
    database: &str,
    mode: u64,
    schema: Option<&str>,
    name: &str,
    require_read: bool,
) -> Result<(Relation, Vec<Column>), ReadIssue> {
    if schema.is_some_and(|candidate| !mysql_case_equal(candidate, database, mode)) {
        return Err(ReadIssue::UnsupportedObject);
    }
    let relation = mysql_relation(read, database, name, mode).await?;

    if require_read && !relation.readable {
        return Err(ReadIssue::UnsupportedObject);
    }
    if relation.readable {
        // Opening this known base table without evaluating data acquires its
        // transaction metadata lock. Verify the catalog again before reading.
        let probe = format!(
            "SELECT 1 FROM {} WHERE FALSE LIMIT 0",
            relation.qualified(Engine::Mysql)
        );
        sqlx::query(AssertSqlSafe(probe))
            .execute(&mut *read)
            .await
            .map_err(db_issue)?;
        let locked = mysql_relation(read, &relation.schema, &relation.name, mode).await?;
        if !locked.readable || locked.schema != relation.schema || locked.name != relation.name {
            return Err(ReadIssue::MissingObject);
        }
    }
    let mut columns = mysql_columns(read, &relation).await?;
    check_columns(&mut columns)?;

    Ok((relation, columns))
}

async fn mysql(
    draft: &ProfileDraft,
    auth: &Credentials,
    request: &Request,
) -> Result<TableRead, ReadIssue> {
    let mut connection = connect_mysql(draft, auth)
        .await
        .map_err(|_| ReadIssue::Unavailable)?;
    for setting in [
        "SET SESSION max_execution_time = 4000",
        "SET SESSION lock_wait_timeout = 1",
        "SET TRANSACTION ISOLATION LEVEL READ COMMITTED",
    ] {
        sqlx::query(setting)
            .execute(&mut connection)
            .await
            .map_err(db_issue)?;
    }
    let mut read = connection
        .begin_with("START TRANSACTION READ ONLY")
        .await
        .map_err(db_issue)?;
    let (active_database, mode): (Option<String>, u64) =
        sqlx::query_as("SELECT DATABASE(), CAST(@@lower_case_table_names AS UNSIGNED)")
            .fetch_one(&mut *read)
            .await
            .map_err(db_issue)?;
    let database = active_database.ok_or(ReadIssue::Unavailable)?;
    if !clean_name(&database)
        || matches!(
            database.to_ascii_lowercase().as_str(),
            "mysql" | "information_schema" | "performance_schema" | "sys"
        )
        || !mysql_case_equal(draft.value(Field::Database), &database, mode)
    {
        return Err(ReadIssue::UnsupportedObject);
    }
    if let Request::Preview(plan) = request {
        let mut tables = vec![];
        for (i, src) in plan.sources.iter().enumerate() {
            let (relation, columns) = mysql_checked(
                &mut read,
                &database,
                mode,
                src.schema.as_deref(),
                &src.name,
                true,
            )
            .await?;
            tables.push(preview_table(Engine::Mysql, i, &relation, columns));
        }
        let q = plan.build(Engine::Mysql, &tables, true, "")?;
        let data = mysql_fetch(&mut read, ReadShape::preview(q)).await;
        return Ok(TableRead {
            ddl: None,
            columns: vec![],
            data,
        });
    }
    let (schema, name) = request.target()?;
    let (relation, columns) = mysql_checked(
        &mut read,
        &database,
        mode,
        schema,
        name,
        request.plan().is_some(),
    )
    .await?;
    request.check_kind(relation.kind)?;
    let selected = if relation.readable {
        mysql_data(&mut read, &relation, &columns, request.plan()).await
    } else {
        Err(ReadIssue::UnsupportedObject)
    };
    Ok(TableRead {
        ddl: None,
        data: selected,
        columns: columns.into_iter().map(|column| column.structure).collect(),
    })
}

fn mysql_case_equal(left: &str, right: &str, mode: u64) -> bool {
    left == right || (matches!(mode, 1 | 2) && left.eq_ignore_ascii_case(right))
}

async fn mysql_relation(
    connection: &mut MySqlConnection,
    database: &str,
    name: &str,
    mode: u64,
) -> Result<Relation, ReadIssue> {
    if !clean_name(name) {
        return Err(ReadIssue::UnsupportedObject);
    }
    let sql = if mode == 0 {
        "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE, ENGINE
         FROM information_schema.TABLES
         WHERE CAST(TABLE_SCHEMA AS BINARY) = CAST(? AS BINARY)
           AND CAST(TABLE_NAME AS BINARY) = CAST(? AS BINARY)"
    } else {
        "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE, ENGINE
         FROM information_schema.TABLES
         WHERE CAST(LOWER(TABLE_SCHEMA) AS BINARY) = CAST(LOWER(?) AS BINARY)
           AND CAST(LOWER(TABLE_NAME) AS BINARY) = CAST(LOWER(?) AS BINARY)"
    };
    let found: Option<(String, String, String, Option<String>)> = sqlx::query_as(sql)
        .bind(database)
        .bind(name)
        .fetch_optional(connection)
        .await
        .map_err(db_issue)?;
    let (schema, name, raw_kind, engine) = found.ok_or(ReadIssue::MissingObject)?;
    if !clean_name(&schema) || !clean_name(&name) {
        return Err(ReadIssue::UnsupportedObject);
    }
    let kind = kind(&raw_kind)?;
    let readable = kind == Kind::Table && engine.as_deref() == Some("InnoDB");
    Ok(Relation {
        schema,
        name,
        kind,
        readable,
    })
}

async fn mysql_columns(
    connection: &mut MySqlConnection,
    relation: &Relation,
) -> Result<Vec<Column>, ReadIssue> {
    let rows = sqlx::query(
        "SELECT c.COLUMN_NAME AS name, LEFT(c.COLUMN_TYPE, 2049) AS column_type,
                c.IS_NULLABLE AS nullable, c.DATA_TYPE AS type_name,
                LEFT(c.COLUMN_DEFAULT, 2049) AS default_value, c.EXTRA AS metadata,
                CAST(p.ORDINAL_POSITION AS SIGNED) AS pk_order
         FROM information_schema.COLUMNS c
         LEFT JOIN information_schema.KEY_COLUMN_USAGE p
           ON CAST(p.TABLE_SCHEMA AS BINARY) = CAST(c.TABLE_SCHEMA AS BINARY)
          AND CAST(p.TABLE_NAME AS BINARY) = CAST(c.TABLE_NAME AS BINARY)
          AND CAST(p.COLUMN_NAME AS BINARY) = CAST(c.COLUMN_NAME AS BINARY)
          AND p.CONSTRAINT_NAME = 'PRIMARY'
         WHERE CAST(c.TABLE_SCHEMA AS BINARY) = CAST(? AS BINARY)
           AND CAST(c.TABLE_NAME AS BINARY) = CAST(? AS BINARY)
         ORDER BY c.ORDINAL_POSITION LIMIT 65",
    )
    .bind(&relation.schema)
    .bind(&relation.name)
    .fetch_all(connection)
    .await
    .map_err(db_issue)?;
    rows.into_iter()
        .map(|row| {
            let data_type: &str = row.try_get("type_name").map_err(db_issue)?;
            let nullable: &str = row.try_get("nullable").map_err(db_issue)?;
            let metadata: &str = row.try_get("metadata").map_err(db_issue)?;
            let pk: Option<i64> = row.try_get("pk_order").map_err(db_issue)?;
            Ok(Column {
                kind: mysql_kind(data_type),
                virtual_generated: metadata.contains("VIRTUAL GENERATED"),
                invisible: metadata
                    .split_ascii_whitespace()
                    .any(|word| word == "INVISIBLE"),
                structure: StructureColumn {
                    name: row.try_get("name").map_err(db_issue)?,
                    data_type: row.try_get("column_type").map_err(db_issue)?,
                    nullable: nullable == "YES",
                    primary_key: pk.unwrap_or(0),
                    default_value: row.try_get("default_value").map_err(db_issue)?,
                },
            })
        })
        .collect()
}

fn check_columns(columns: &mut [Column]) -> Result<(), ReadIssue> {
    if columns.is_empty() {
        return Err(ReadIssue::MissingObject);
    }
    if columns.len() > MAX_COLUMNS {
        return Err(ReadIssue::TooLarge);
    }
    for column in columns {
        if !clean_name(&column.structure.name) {
            return Err(ReadIssue::UnsupportedObject);
        }
        clipped(&mut column.structure.data_type, TEXT_CHARS);
        if let Some(value) = &mut column.structure.default_value {
            clipped(value, TEXT_CHARS);
        }
    }
    Ok(())
}

fn display(engine: Engine, kind: ValueKind, name: &str) -> String {
    match (engine, kind) {
        (Engine::Postgres, ValueKind::Binary) => {
            format!(
                "pg_catalog.encode(pg_catalog.substr({name}, 1, {}), 'hex')",
                BINARY_BYTES + 1
            )
        }
        (Engine::Postgres, _) => format!(
            "pg_catalog.left({name}::pg_catalog.text, {})",
            TEXT_CHARS + 1
        ),
        (Engine::Mysql, ValueKind::Binary) => {
            format!("HEX(LEFT({name}, {}))", BINARY_BYTES + 1)
        }
        _ => format!(
            "LEFT(CAST({name} AS CHAR CHARACTER SET utf8mb4), {})",
            TEXT_CHARS + 1
        ),
    }
}
fn preview_table(
    engine: Engine,
    i: usize,
    relation: &Relation,
    columns: Vec<Column>,
) -> preview::Table {
    let only = if engine == Engine::Postgres {
        "ONLY "
    } else {
        ""
    };
    preview::Table {
        sql: format!("{only}{}", relation.qualified(engine)),
        columns: columns
            .into_iter()
            .map(|column| {
                let name = column.structure.name;
                let raw = format!("s{i}.{}", quote(engine, &name));
                let kind = column.kind;
                preview::Column {
                    name,
                    display: display(engine, kind, &raw),
                    raw,
                    truncation: None,
                    label: kind.label(),
                    hidden: column.invisible,
                    usable: !column.virtual_generated && kind != ValueKind::Unsupported,
                    comparable: kind.orderable(),
                    integer: matches!(kind, ValueKind::Integer | ValueKind::Number),
                    text: kind == ValueKind::Text,
                }
            })
            .collect(),
    }
}

struct ReadShape<'a> {
    sql: String,
    fields: Vec<ReadColumn>,
    params: Vec<&'a Literal>,
    limit: usize,
    can_cap: bool,
}

impl<'a> ReadShape<'a> {
    fn preview(q: preview::Query<'a>) -> Self {
        Self {
            sql: q.sql,
            fields: q.header,
            params: q.params,
            limit: MAX_ROWS,
            can_cap: true,
        }
    }

    // SQL fragments come only from fixed templates and validated, quoted
    // catalog names. Predicate values are bound separately by the driver.
    fn build(
        engine: Engine,
        relation: &Relation,
        columns: &'a [Column],
        plan: Option<&'a SelectPlan>,
    ) -> Result<Self, ReadIssue> {
        let lookup = |name: &str| {
            columns
                .iter()
                .find(|column| {
                    column.structure.name == name
                        || (engine == Engine::Mysql
                            && column.structure.name.eq_ignore_ascii_case(name))
                })
                .ok_or(ReadIssue::InvalidQuery)
                .and_then(|column| {
                    if column.virtual_generated || column.kind == ValueKind::Unsupported {
                        Err(ReadIssue::UnsupportedObject)
                    } else {
                        Ok(column)
                    }
                })
        };
        let fields = if let Some(plan) = plan.filter(|plan| !plan.fields.is_empty()) {
            plan.fields
                .iter()
                .map(|name| lookup(name))
                .collect::<Result<Vec<_>, _>>()?
        } else {
            columns
                .iter()
                .filter(|column| !column.invisible)
                .map(|column| lookup(&column.structure.name))
                .collect::<Result<Vec<_>, _>>()?
        };
        if fields.is_empty() {
            return Err(ReadIssue::UnsupportedObject);
        }
        if fields.len() > MAX_COLUMNS {
            return Err(ReadIssue::TooLarge);
        }
        let mut sql = String::from("SELECT ");
        for (index, column) in fields.iter().enumerate() {
            if index > 0 {
                sql.push_str(", ");
            }
            let name = quote(engine, &column.structure.name);
            let rendered = display(engine, column.kind, &format!("source.{name}"));
            sql.push_str(&rendered);
        }
        sql.push_str(" FROM ");
        if engine == Engine::Postgres {
            sql.push_str("ONLY ");
        }
        sql.push_str(&relation.qualified(engine));
        sql.push_str(" AS source");
        let mut filter = None;
        if let Some(predicate) = plan.and_then(|plan| plan.predicate.as_ref()) {
            let column = lookup(&predicate.column)?;
            if !column.kind.supports(&predicate.value) {
                return Err(ReadIssue::Unsupported);
            }
            let name = quote(engine, &column.structure.name);
            let op = predicate.comparison.sql();
            match engine {
                Engine::Postgres => sql.push_str(&format!(
                    " WHERE source.{name} OPERATOR(pg_catalog.{op}) $1"
                )),
                _ => sql.push_str(&format!(" WHERE source.{name} {op} ?")),
            }
            filter = Some(&predicate.value);
        }
        if let Some((column, desc)) = plan.and_then(|plan| plan.order.as_ref()) {
            let column = lookup(column)?;
            if !column.kind.orderable() {
                return Err(ReadIssue::Unsupported);
            }
            let name = quote(engine, &column.structure.name);
            let direction = if *desc { "DESC" } else { "ASC" };
            sql.push_str(&format!(" ORDER BY source.{name} {direction}"));
        }
        let requested = plan.and_then(|plan| plan.limit);
        let limit = requested.unwrap_or(MAX_ROWS).min(MAX_ROWS);
        let can_cap = requested.is_none_or(|requested| requested > MAX_ROWS);
        let fetch = limit + usize::from(can_cap);
        sql.push_str(&format!(" LIMIT {fetch}"));
        Ok(Self {
            sql,
            fields: fields
                .into_iter()
                .map(|c| ReadColumn {
                    name: c.structure.name.clone(),
                    data_type: c.kind.label(),
                })
                .collect(),
            params: filter.into_iter().collect(),
            limit,
            can_cap,
        })
    }
}

struct ResultRows {
    values: Vec<Vec<Option<String>>>,
    bytes: usize,
    limited: bool,
}

impl ResultRows {
    fn new() -> Self {
        Self {
            values: Vec::new(),
            bytes: 0,
            limited: false,
        }
    }

    fn push(&mut self, shape: &ReadShape<'_>, mut values: Vec<Option<String>>) -> bool {
        if self.values.len() == shape.limit {
            self.limited |= shape.can_cap;
            return false;
        }
        let mut bytes = size_of::<Vec<Option<String>>>();
        for (column, value) in shape.fields.iter().zip(&mut values) {
            if let Some(value) = value {
                self.limited |= clipped(value, TEXT_CHARS);
                if column.data_type == "BINARY" {
                    value.make_ascii_uppercase();
                    value.insert_str(0, "0x");
                }
            }
            bytes += size_of::<Option<String>>() + value.as_ref().map_or(0, String::len);
        }
        if self.bytes.saturating_add(bytes) > MAX_RESULT_BYTES {
            self.limited = true;
            return false;
        }
        self.bytes += bytes;
        self.values.push(values);
        true
    }

    fn finish(self, shape: ReadShape<'_>) -> ReadResults {
        ReadResults {
            columns: shape.fields,
            rows: self.values,
            limited: self.limited,
        }
    }
}

async fn pg_data(
    connection: &mut PgConnection,
    relation: &Relation,
    columns: &[Column],
    plan: Option<&SelectPlan>,
) -> Result<ReadResults, ReadIssue> {
    let shape = ReadShape::build(Engine::Postgres, relation, columns, plan)?;
    pg_fetch(connection, shape).await
}
async fn pg_fetch(
    connection: &mut PgConnection,
    shape: ReadShape<'_>,
) -> Result<ReadResults, ReadIssue> {
    let mut query = sqlx::query(AssertSqlSafe(shape.sql.as_str())).persistent(false);
    for param in &shape.params {
        query = match param {
            Literal::Integer(value) => query.bind(*value),
            Literal::Text(value) => query.bind(value.as_str()),
        };
    }
    let mut rows = query.fetch(connection);
    let mut result = ResultRows::new();
    while let Some(row) = rows.try_next().await.map_err(db_issue)? {
        let mut values = Vec::with_capacity(shape.fields.len());
        for index in 0..shape.fields.len() {
            values.push(row.try_get(index).map_err(db_issue)?);
        }
        if !result.push(&shape, values) {
            break;
        }
    }
    Ok(result.finish(shape))
}

async fn mysql_data(
    connection: &mut MySqlConnection,
    relation: &Relation,
    columns: &[Column],
    plan: Option<&SelectPlan>,
) -> Result<ReadResults, ReadIssue> {
    let shape = ReadShape::build(Engine::Mysql, relation, columns, plan)?;
    mysql_fetch(connection, shape).await
}
async fn mysql_fetch(
    connection: &mut MySqlConnection,
    shape: ReadShape<'_>,
) -> Result<ReadResults, ReadIssue> {
    let mut query = sqlx::query(AssertSqlSafe(shape.sql.as_str())).persistent(false);
    for param in &shape.params {
        query = match param {
            Literal::Integer(value) => query.bind(*value),
            Literal::Text(value) => query.bind(value.as_str()),
        };
    }
    let mut rows = query.fetch(connection);
    let mut result = ResultRows::new();
    while let Some(row) = rows.try_next().await.map_err(db_issue)? {
        let mut values = Vec::with_capacity(shape.fields.len());
        for index in 0..shape.fields.len() {
            values.push(row.try_get(index).map_err(db_issue)?);
        }
        if !result.push(&shape, values) {
            break;
        }
    }
    Ok(result.finish(shape))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_only_catalog_identifiers_and_bound_predicate_values() {
        let relation = Relation {
            schema: "app".into(),
            name: "table".into(),
            kind: Kind::Table,
            readable: true,
        };
        let columns = [Column {
            structure: StructureColumn {
                name: "first\"name".into(),
                data_type: "text".into(),
                nullable: true,
                primary_key: 0,
                default_value: None,
            },
            kind: ValueKind::Text,
            virtual_generated: false,
            invisible: false,
        }];
        let plan = SelectPlan::parse(
            Engine::Postgres,
            "SELECT \"first\"\"name\" FROM app.table WHERE \"first\"\"name\" = 'O''Brien'",
        )
        .unwrap();
        let shape = ReadShape::build(Engine::Postgres, &relation, &columns, Some(&plan)).unwrap();
        assert_eq!(shape.params, vec![&Literal::Text("O'Brien".into())]);
        assert!(shape.sql.contains("\"first\"\"name\""));
        assert!(shape.sql.contains("OPERATOR(pg_catalog.=) $1"));
        assert!(shape.sql.ends_with("LIMIT 257"));
        assert!(!shape.sql.contains("Brien"));
    }

    #[test]
    fn retains_null_and_caps_characters_and_rows_without_changing_the_selection_limit() {
        let columns = [Column {
            structure: StructureColumn {
                name: "note".into(),
                data_type: "text".into(),
                nullable: true,
                primary_key: 0,
                default_value: None,
            },
            kind: ValueKind::Text,
            virtual_generated: false,
            invisible: false,
        }];
        let shape = ReadShape {
            sql: String::new(),
            fields: vec![ReadColumn {
                name: columns[0].structure.name.clone(),
                data_type: "TEXT",
            }],
            params: vec![],
            limit: 2,
            can_cap: true,
        };
        let mut rows = ResultRows::new();
        assert!(rows.push(&shape, vec![None]));
        assert!(rows.push(&shape, vec![Some("é".repeat(TEXT_CHARS + 1))]));
        assert!(!rows.push(&shape, vec![None]));
        let output = rows.finish(shape);
        assert!(output.limited);
        assert_eq!(output.rows.len(), 2);
        assert_eq!(output.rows[0][0], None);
        let preview = output.rows[1][0].as_deref().unwrap();
        assert!(preview.ends_with('…'));
        assert_eq!(preview.chars().count(), TEXT_CHARS + 1);
    }

    fn fixture() -> (std::path::PathBuf, Credentials) {
        let path = std::path::PathBuf::from(
            std::env::var_os("DATASTUDIO_SERVER_READ_FIXTURE").expect("disposable TLS fixture"),
        );
        let password = std::fs::read_to_string(path.join("studio-qa-password.txt"))
            .expect("disposable fixture credentials");
        (
            path,
            Credentials::new("studio_qa".into(), password.trim().into()),
        )
    }

    fn fixture_profile(engine: Engine, path: &std::path::Path, ca: bool) -> ProfileDraft {
        let mut draft = ProfileDraft::default();
        draft.select_engine(engine);
        draft.live = true;
        draft.set(Field::Host, "127.0.0.1".into());
        let (port, database) = if engine == Engine::Postgres {
            ("44769", "kiri_pg")
        } else {
            ("44770", "kiri_mysql")
        };
        draft.set(Field::Port, port.into());
        draft.set(Field::Database, database.into());
        if ca {
            draft
                .set_sample_ca(Some(path.join("ca.pem").to_str().unwrap()))
                .unwrap();
        }
        draft
    }

    async fn inspect_fixture(engine: Engine) {
        let (path, auth) = fixture();
        let target = if engine == Engine::Postgres {
            "public"
        } else {
            "kiri_mysql"
        };
        let plan = || {
            SelectPlan::parse(
                engine,
                &format!(
                    "SELECT id, name FROM {target}.customers WHERE id >= 2 ORDER BY id LIMIT 2"
                ),
            )
            .unwrap()
        };
        let untrusted = fixture_profile(engine, &path, false);
        assert!(query(&untrusted, &auth, plan()).await.is_err());
        let draft = fixture_profile(engine, &path, true);
        let selected = query(&draft, &auth, plan())
            .await
            .expect("verified live SELECT");
        assert_eq!(
            selected
                .columns
                .iter()
                .map(|column| column.name.as_str())
                .collect::<Vec<_>>(),
            ["id", "name"]
        );
        assert_eq!(selected.rows.len(), 2);
        assert_eq!(selected.rows[0][0].as_deref(), Some("2"));
        assert_eq!(selected.rows[1][0].as_deref(), Some("3"));
        assert!(!selected.limited);
        let text_filter = SelectPlan::parse(
            engine,
            &format!("SELECT id FROM {target}.customers WHERE name = 'No match O''Brien'"),
        )
        .unwrap();
        assert!(
            query(&draft, &auth, text_filter)
                .await
                .unwrap()
                .rows
                .is_empty()
        );

        let table_data = table(
            &draft,
            &auth,
            Object {
                namespace: target.into(),
                name: "customers".into(),
                kind: Kind::Table,
            },
        )
        .await
        .expect("table structure");
        assert_eq!(table_data.data.unwrap().rows.len(), 3);
        let id = table_data
            .columns
            .iter()
            .find(|column| column.name == "id")
            .unwrap();
        assert_eq!(id.primary_key, 1);
        assert!(!id.nullable);
        let view_data = table(
            &draft,
            &auth,
            Object {
                namespace: target.into(),
                name: "customer_city".into(),
                kind: Kind::View,
            },
        )
        .await
        .expect("view structure");
        assert!(!view_data.columns.is_empty());
        assert_eq!(view_data.data.unwrap_err(), ReadIssue::UnsupportedObject);
    }

    #[test]
    #[ignore = "requires the disposable PostgreSQL TLS fixture"]
    fn postgres_server_reads_verified_fixture() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(inspect_fixture(Engine::Postgres));
    }

    #[test]
    #[ignore = "requires the disposable MySQL TLS fixture"]
    fn mysql_server_reads_verified_fixture() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(inspect_fixture(Engine::Mysql));
    }
}
