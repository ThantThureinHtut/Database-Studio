use super::{
    MAX_COLUMNS, MAX_RESULT_BYTES, MAX_ROWS, ReadColumn, ReadIssue, ReadResults, StructureColumn,
    TableRead,
};
use crate::desktop::{
    live_catalog::{
        Credentials, Kind, Object, database, relational,
        server_select::{Literal, SelectPlan, preview},
    },
    profile::ProfileDraft,
};
use futures_util::TryStreamExt;
use std::time::Duration;
use tiberius::{Client, Query, Row, error::Error};
use tokio::net::TcpStream;
use tokio_util::compat::Compat;

type Connection = Client<Compat<TcpStream>>;
const CHANGED_OBJECT: u32 = 51_042;
const TEXT_UNITS: usize = 2048;
const BINARY_BYTES: usize = 2047;
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(4);
const CANCEL_TIMEOUT: Duration = Duration::from_millis(350);
const CURRENT_TABLE: &str = "EXISTS (
    SELECT 1 FROM sys.tables AS t
    WHERE t.object_id = @P1 AND t.object_id = OBJECT_ID(@P2, 'U')
      AND t.is_ms_shipped = 0 AND t.is_external = 0
      AND t.is_filetable = 0 AND t.is_memory_optimized = 0
      AND CONVERT(nvarchar(33), t.modify_date, 126) = @P3
)";

struct Session {
    connection: Connection,
    ignore_ascii_case: bool,
}

struct Relation {
    id: i32,
    qualified: String,
    revision: String,
    kind: Kind,
    can_preview: bool,
}

struct Column {
    structure: StructureColumn,
    scalar: Option<Scalar>,
}

#[derive(Clone, Copy)]
enum Scalar {
    Integer,
    Bit,
    Number,
    Float,
    Money,
    Temporal,
    Identifier,
    Text,
    Unicode,
    Binary,
}

impl Scalar {
    fn from_system_type(id: u8) -> Option<Self> {
        Some(match id {
            // The native system type is checked before formatting. Conversion
            // of a user-defined or computed value is outside this read path.
            48 | 52 | 56 | 127 => Self::Integer,
            104 => Self::Bit,
            106 | 108 => Self::Number,
            59 | 62 => Self::Float,
            60 | 122 => Self::Money,
            40..=43 | 58 | 61 => Self::Temporal,
            36 => Self::Identifier,
            167 | 175 => Self::Text,
            231 | 239 => Self::Unicode,
            165 | 173 | 189 => Self::Binary,
            _ => return None,
        })
    }

    fn label(self) -> &'static str {
        match self {
            Self::Integer => "INTEGER",
            Self::Bit => "BIT",
            Self::Number | Self::Money => "DECIMAL",
            Self::Float => "FLOAT",
            Self::Temporal => "DATETIME",
            Self::Identifier => "UNIQUEIDENTIFIER",
            Self::Text | Self::Unicode => "TEXT",
            Self::Binary => "BINARY",
        }
    }

    fn format(self, column: &str) -> String {
        match self {
            Self::Text | Self::Unicode => format!("CONVERT(nvarchar({TEXT_UNITS}), {column})"),
            Self::Binary => {
                format!("CONVERT(varchar(4096), SUBSTRING({column}, 1, {BINARY_BYTES}), 1)")
            }
            Self::Float => format!("CONVERT(nvarchar(128), {column}, 3)"),
            Self::Money => format!("CONVERT(nvarchar(128), {column}, 2)"),
            Self::Temporal => format!("CONVERT(nvarchar(128), {column}, 126)"),
            _ => format!("CONVERT(nvarchar(128), {column})"),
        }
    }

    fn truncation(self, column: &str) -> Option<String> {
        let bytes = match self {
            Self::Text => TEXT_UNITS,
            Self::Unicode => TEXT_UNITS * 2,
            Self::Binary => BINARY_BYTES,
            _ => return None,
        };
        Some(format!("DATALENGTH({column}) > {bytes}"))
    }

    fn allows_comparison(self, value: &Literal) -> bool {
        matches!(
            (self, value),
            (
                Self::Integer | Self::Bit | Self::Number | Self::Float | Self::Money,
                Literal::Integer(_)
            ) | (Self::Text | Self::Unicode, Literal::Text(_))
        )
    }
}

pub(super) async fn query(
    draft: &ProfileDraft,
    auth: &Credentials,
    plan: SelectPlan,
) -> Result<ReadResults, ReadIssue> {
    let mut session = Session::open(draft, auth).await?;
    let relation = session
        .relation(plan.schema.as_deref(), &plan.table)
        .await?;
    if !relation.can_preview {
        return Err(ReadIssue::UnsupportedObject);
    }
    let columns = session.structure(relation.id).await?;
    session.preview(&relation, &columns, &plan).await
}

// Each join source needs its own schema-stability guard and parameter triple.
pub(super) async fn inspect_query(
    draft: &ProfileDraft,
    auth: &Credentials,
    plan: preview::Plan,
) -> Result<ReadResults, ReadIssue> {
    let mut session = Session::open(draft, auth).await?;
    let mut relations = vec![];
    let mut tables = vec![];
    let mut guards = vec![];
    for (i, src) in plan.sources.iter().enumerate() {
        let relation = session.relation(src.schema.as_deref(), &src.name).await?;
        if !relation.can_preview {
            return Err(ReadIssue::UnsupportedObject);
        }
        let mut columns = vec![];
        for c in session.structure(relation.id).await? {
            let name = c.structure.name;
            let raw = format!("s{i}.{}", quote_identifier(&name)?);
            let kind = c.scalar.unwrap_or(Scalar::Text);
            columns.push(preview::Column {
                name,
                display: kind.format(&raw),
                truncation: kind.truncation(&raw),
                raw,
                label: kind.label(),
                hidden: false,
                usable: c.scalar.is_some(),
                comparable: true,
                integer: kind.allows_comparison(&Literal::Integer(0)),
                text: matches!(kind, Scalar::Text | Scalar::Unicode),
            });
        }
        tables.push(preview::Table {
            sql: relation.qualified.clone(),
            columns,
        });
        relations.push(relation);
        guards.push(
            CURRENT_TABLE
                .replace("@P3", &format!("@P{}", i * 3 + 3))
                .replace("@P2,", &format!("@P{},", i * 3 + 2))
                .replace("@P1 ", &format!("@P{} ", i * 3 + 1)),
        );
    }
    let condition = guards.join(" AND ");
    let q = plan.build(draft.engine, &tables, session.ignore_ascii_case, &condition)?;
    // Literal-only queries have no table identity to verify.
    let guard = if guards.is_empty() {
        String::new()
    } else {
        format!(
            "IF NOT ({condition}) THROW {CHANGED_OBJECT}, 'The object changed during preview.', 1;"
        )
    };
    let mut query = Query::new(format!("{guard}\n{};\n{guard}", q.sql));
    for relation in &relations {
        query.bind(relation.id);
        query.bind(relation.qualified.as_str());
        query.bind(relation.revision.as_str());
    }
    for param in q.params {
        match param {
            Literal::Integer(value) => query.bind(*value),
            Literal::Text(value) => query.bind(value.as_str()),
        }
    }
    session.execute(query, q.header).await
}

pub(super) async fn table(
    draft: &ProfileDraft,
    auth: &Credentials,
    object: Object,
) -> Result<TableRead, ReadIssue> {
    let mut session = Session::open(draft, auth).await?;
    let relation = session
        .relation(Some(&object.namespace), &object.name)
        .await?;
    if relation.kind != object.kind {
        return Err(ReadIssue::MissingObject);
    }
    let columns = session.structure(relation.id).await?;
    let plan = SelectPlan {
        schema: Some(object.namespace),
        table: object.name,
        fields: Vec::new(),
        order: None,
        limit: None,
        predicate: None,
    };
    let data = session.preview(&relation, &columns, &plan).await;
    Ok(TableRead {
        ddl: None,
        data,
        columns: columns.into_iter().map(|column| column.structure).collect(),
    })
}

impl Session {
    async fn open(draft: &ProfileDraft, auth: &Credentials) -> Result<Self, ReadIssue> {
        let configured = database(draft).map_err(|_| ReadIssue::Unavailable)?;
        let mut connection = relational::connect_sql_server(draft, auth)
            .await
            .map_err(|_| ReadIssue::Unavailable)?;
        let identity = connection.query(
            "SELECT DB_NAME(), DB_ID(), DB_ID(@P1),
                    CONVERT(bit, CASE WHEN N'a' COLLATE DATABASE_DEFAULT = N'A' COLLATE DATABASE_DEFAULT THEN 1 ELSE 0 END)",
            &[&configured],
        ).await.map_err(read_error)?.into_row().await.map_err(read_error)?.ok_or(ReadIssue::Unavailable)?;
        let actual = required_text(&identity, 0)?;
        if matches!(
            actual.to_ascii_lowercase().as_str(),
            "master" | "msdb" | "model" | "tempdb"
        ) || required::<i32>(&identity, 1)? != required::<i32>(&identity, 2)?
        {
            return Err(ReadIssue::UnsupportedObject);
        }
        let mut settings = connection.simple_query("SET LOCK_TIMEOUT 1500; SET DEADLOCK_PRIORITY LOW; SET QUERY_GOVERNOR_COST_LIMIT 5;").await.map_err(read_error)?;
        while settings.try_next().await.map_err(read_error)?.is_some() {}
        drop(settings);
        Ok(Self {
            connection,
            ignore_ascii_case: required::<bool>(&identity, 3)?,
        })
    }

    async fn relation(&mut self, schema: Option<&str>, table: &str) -> Result<Relation, ReadIssue> {
        let row = self
            .connection
            .query(
                "SELECT TOP (1) o.object_id, s.name, o.name, o.type,
                    CONVERT(nvarchar(33), o.modify_date, 126),
                    CONVERT(bit, CASE WHEN o.type = 'U' AND t.is_external = 0 AND t.is_filetable = 0
                    AND t.is_memory_optimized = 0 THEN 1 ELSE 0 END)
             FROM sys.objects AS o
             JOIN sys.schemas AS s ON s.schema_id = o.schema_id
             LEFT JOIN sys.tables AS t ON t.object_id = o.object_id
             WHERE o.is_ms_shipped = 0 AND o.name = @P2
               AND ((@P1 IS NOT NULL AND s.name = @P1)
                    OR (@P1 IS NULL AND (s.name = SCHEMA_NAME() OR s.name = N'dbo')))
             ORDER BY CASE WHEN s.name = SCHEMA_NAME() THEN 0 ELSE 1 END",
                &[&schema, &table],
            )
            .await
            .map_err(read_error)?
            .into_row()
            .await
            .map_err(read_error)?
            .ok_or(ReadIssue::MissingObject)?;
        let namespace = required_text(&row, 1)?;
        if namespace.eq_ignore_ascii_case("sys")
            || namespace.eq_ignore_ascii_case("information_schema")
        {
            return Err(ReadIssue::UnsupportedObject);
        }
        let kind = match required_text(&row, 3)?.trim_end() {
            "V" => Kind::View,
            "U" | "ET" => Kind::Table,
            _ => return Err(ReadIssue::UnsupportedObject),
        };
        Ok(Relation {
            id: required(&row, 0)?,
            qualified: format!(
                "{}.{}",
                quote_identifier(namespace)?,
                quote_identifier(required_text(&row, 2)?)?
            ),
            revision: required_text(&row, 4)?.to_owned(),
            kind,
            can_preview: kind == Kind::Table && required::<bool>(&row, 5)?,
        })
    }

    async fn structure(&mut self, object_id: i32) -> Result<Vec<Column>, ReadIssue> {
        let rows = self.connection.query(
            "SELECT TOP (65) c.name, y.name, c.is_nullable,
                    CONVERT(bigint, COALESCE((SELECT MAX(ic.key_ordinal)
                        FROM sys.indexes AS i JOIN sys.index_columns AS ic
                          ON ic.object_id = i.object_id AND ic.index_id = i.index_id
                        WHERE i.object_id = c.object_id AND ic.column_id = c.column_id AND i.is_primary_key = 1), 0)),
                    CONVERT(nvarchar(2048), OBJECT_DEFINITION(c.default_object_id)),
                    c.system_type_id, y.is_user_defined, c.is_computed,
                    CONVERT(bit, CASE WHEN c.encryption_type IS NOT NULL THEN 1 ELSE 0 END),
                    c.max_length, c.precision, c.scale
             FROM sys.columns AS c JOIN sys.types AS y ON y.user_type_id = c.user_type_id
             WHERE c.object_id = @P1 AND c.is_hidden = 0 ORDER BY c.column_id",
            &[&object_id],
        ).await.map_err(read_error)?.into_first_result().await.map_err(read_error)?;
        if rows.is_empty() {
            return Err(ReadIssue::MissingObject);
        }
        if rows.len() > MAX_COLUMNS {
            return Err(ReadIssue::TooLarge);
        }
        rows.iter()
            .map(|row| {
                let type_name = required_text(row, 1)?;
                let scalar = if required::<bool>(row, 6)?
                    || required::<bool>(row, 7)?
                    || required::<bool>(row, 8)?
                {
                    None
                } else {
                    Scalar::from_system_type(required(row, 5)?)
                };
                Ok(Column {
                    structure: StructureColumn {
                        name: required_text(row, 0)?.to_owned(),
                        data_type: display_type(
                            type_name,
                            required(row, 9)?,
                            required(row, 10)?,
                            required(row, 11)?,
                        ),
                        nullable: required(row, 2)?,
                        primary_key: required(row, 3)?,
                        default_value: row
                            .try_get::<&str, _>(4)
                            .map_err(read_error)?
                            .map(str::to_owned),
                    },
                    scalar,
                })
            })
            .collect()
    }

    async fn preview(
        &mut self,
        relation: &Relation,
        columns: &[Column],
        plan: &SelectPlan,
    ) -> Result<ReadResults, ReadIssue> {
        if !relation.can_preview {
            return Err(ReadIssue::UnsupportedObject);
        }
        let requested_rows = plan.limit.unwrap_or(MAX_ROWS + 1).min(MAX_ROWS + 1);
        let resolve = |name: &str| {
            columns
                .iter()
                .find(|column| {
                    column.structure.name == name
                        || self.ignore_ascii_case
                            && column.structure.name.eq_ignore_ascii_case(name)
                })
                .ok_or(ReadIssue::InvalidQuery)
        };
        let projected = if plan.fields.is_empty() {
            columns.iter().collect()
        } else {
            if plan.fields.len() > MAX_COLUMNS {
                return Err(ReadIssue::TooLarge);
            }
            plan.fields
                .iter()
                .map(|name| resolve(name))
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut header = Vec::with_capacity(projected.len());
        let mut selection = Vec::with_capacity(projected.len());
        let mut checks = Vec::new();
        for column in projected {
            let scalar = column.scalar.ok_or(ReadIssue::UnsupportedObject)?;
            let quoted = quote_identifier(&column.structure.name)?;
            header.push(ReadColumn {
                name: column.structure.name.clone(),
                data_type: scalar.label(),
            });
            selection.push(scalar.format(&quoted));
            checks.extend(scalar.truncation(&quoted));
        }
        let cap = if checks.is_empty() {
            "CONVERT(bit, 0)".into()
        } else {
            format!(
                "CONVERT(bit, CASE WHEN {} THEN 1 ELSE 0 END)",
                checks.join(" OR ")
            )
        };
        let mut select = format!(
            "SELECT TOP ({requested_rows}) {}, {cap} FROM {} WHERE {CURRENT_TABLE}",
            selection.join(", "),
            relation.qualified,
        );
        if let Some(predicate) = &plan.predicate {
            let column = resolve(&predicate.column)?;
            if !column
                .scalar
                .is_some_and(|scalar| scalar.allows_comparison(&predicate.value))
            {
                return Err(ReadIssue::Unsupported);
            }
            select.push_str(&format!(
                " AND {} {} @P4",
                quote_identifier(&column.structure.name)?,
                predicate.comparison.sql()
            ));
        }
        if let Some((column, descending)) = &plan.order {
            let column = resolve(column)?;
            if column.scalar.is_none() {
                return Err(ReadIssue::UnsupportedObject);
            }
            let direction = if *descending { "DESC" } else { "ASC" };
            select.push_str(&format!(
                " ORDER BY {} {direction}",
                quote_identifier(&column.structure.name)?
            ));
        }
        // Check the catalog identity during the SELECT's schema stability lock.
        // The checks around the SELECT also distinguish a stale table from no matches.
        let guard = format!(
            "IF NOT {CURRENT_TABLE} THROW {CHANGED_OBJECT}, 'The object changed during preview.', 1;"
        );
        let mut query = Query::new(format!("{guard}\n{select};\n{guard}"));
        query.bind(relation.id);
        query.bind(relation.qualified.as_str());
        query.bind(relation.revision.as_str());
        if let Some(predicate) = &plan.predicate {
            match &predicate.value {
                Literal::Integer(value) => query.bind(*value),
                Literal::Text(value) => query.bind(value.as_str()),
            }
        }
        self.execute(query, header).await
    }

    async fn execute(
        &mut self,
        query: Query<'_>,
        header: Vec<ReadColumn>,
    ) -> Result<ReadResults, ReadIssue> {
        match tokio::time::timeout(
            PREVIEW_TIMEOUT,
            collect(&mut self.connection, query, header),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => {
                let _ = tokio::time::timeout(CANCEL_TIMEOUT, self.connection.cancel_query()).await;
                Err(ReadIssue::Timeout)
            }
        }
    }
}

async fn collect(
    connection: &mut Connection,
    query: Query<'_>,
    header: Vec<ReadColumn>,
) -> Result<ReadResults, ReadIssue> {
    let mut stream = query
        .query(connection)
        .await
        .map_err(read_error)?
        .into_row_stream();
    let mut rows = Vec::new();
    let mut limited = false;
    let mut bytes = header.iter().map(|column| column.name.len()).sum::<usize>();
    while let Some(row) = stream.try_next().await.map_err(read_error)? {
        // Drain the at-most-257 bounded rows so a failed final identity guard
        // cannot publish rows from a different table.
        if rows.len() >= MAX_ROWS || bytes >= MAX_RESULT_BYTES {
            limited = true;
            continue;
        }
        limited |= required::<bool>(&row, header.len())?;
        let mut values = Vec::with_capacity(header.len());
        bytes += size_of::<Vec<Option<String>>>();
        for index in 0..header.len() {
            let value = row.try_get::<&str, _>(index).map_err(read_error)?;
            bytes += size_of::<Option<String>>() + value.map_or(0, str::len);
            if bytes >= MAX_RESULT_BYTES {
                limited = true;
                break;
            }
            values.push(value.map(str::to_owned));
        }
        if values.len() == header.len() {
            rows.push(values);
        }
    }
    Ok(ReadResults {
        columns: header,
        rows,
        limited,
    })
}

fn quote_identifier(name: &str) -> Result<String, ReadIssue> {
    if name.is_empty() || name.encode_utf16().count() > 128 || name.chars().any(char::is_control) {
        return Err(ReadIssue::Unsupported);
    }
    Ok(format!("[{}]", name.replace(']', "]]")))
}

fn display_type(name: &str, length: i16, precision: u8, scale: u8) -> String {
    match name {
        "nchar" | "nvarchar" if length >= 0 => format!("{name}({})", length / 2),
        "char" | "varchar" | "binary" | "varbinary" if length >= 0 => format!("{name}({length})"),
        "nvarchar" | "varchar" | "varbinary" => format!("{name}(max)"),
        "decimal" | "numeric" => format!("{name}({precision},{scale})"),
        "time" | "datetime2" | "datetimeoffset" => format!("{name}({scale})"),
        _ => name.to_owned(),
    }
}

fn required<'row, T: tiberius::FromSql<'row>>(
    row: &'row Row,
    index: usize,
) -> Result<T, ReadIssue> {
    row.try_get(index)
        .map_err(read_error)?
        .ok_or(ReadIssue::Unavailable)
}

fn required_text(row: &Row, index: usize) -> Result<&str, ReadIssue> {
    required(row, index)
}

fn read_error(error: Error) -> ReadIssue {
    match error {
        Error::Server(error) => match error.code() {
            CHANGED_OBJECT | 207 | 208 => ReadIssue::MissingObject,
            229 | 297 | 916 => ReadIssue::UnsupportedObject,
            1205 | 1222 => ReadIssue::Locked,
            8649 => ReadIssue::Timeout,
            _ => ReadIssue::InvalidQuery,
        },
        _ => ReadIssue::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{
        live_catalog::read::{ReadJob, ReadSession},
        profile::{Engine, Field},
    };
    use std::{path::PathBuf, sync::Arc};
    use zeroize::Zeroizing;

    #[test]
    fn sql_server_read_quotes_delimiters_and_bounds_binary_conversion() {
        assert_eq!(quote_identifier("odd] name"), Ok("[odd]] name]".into()));
        assert_eq!(quote_identifier("line\nbreak"), Err(ReadIssue::Unsupported));
        assert_eq!(
            quote_identifier(&"a".repeat(129)),
            Err(ReadIssue::Unsupported)
        );
        assert_eq!(
            Scalar::Binary.format("[payload]"),
            "CONVERT(varchar(4096), SUBSTRING([payload], 1, 2047), 1)"
        );
        assert!(Scalar::from_system_type(240).is_none());
        assert_eq!(display_type("nvarchar", 192, 0, 0), "nvarchar(96)");
        assert_eq!(display_type("decimal", 9, 19, 4), "decimal(19,4)");
    }

    #[test]
    #[ignore = "requires the disposable Kiri SQL Server TLS read fixture"]
    fn sql_server_read_loads_table_structure_and_filtered_selection() {
        let root = PathBuf::from(
            std::env::var_os("DATASTUDIO_KIRI_SQLSERVER_READ_FIXTURE")
                .expect("disposable SQL Server read fixture directory"),
        );
        let mut draft = ProfileDraft::default();
        draft.select_engine(Engine::SqlServer);
        draft.live = true;
        draft.set(Field::Host, "localhost".into());
        draft.set(Field::Port, "44771".into());
        draft.set(Field::Database, "kiri_sqlserver".into());
        draft.set_sample_ca(root.join("ca.pem").to_str()).unwrap();
        let password = Zeroizing::new(
            std::fs::read_to_string(root.join("studio-qa-password.txt"))
                .expect("fixture authentication"),
        );
        let auth = Arc::new(Credentials::new("studio_qa".into(), password.trim().into()));
        let session = || ReadSession::Server(Arc::clone(&auth));
        let object = |kind, name: &str| Object {
            namespace: "dbo".into(),
            kind,
            name: name.into(),
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let table = ReadJob::table(draft.clone(), session(), object(Kind::Table, "customers"))
                .unwrap()
                .finish()
                .await
                .expect("SQL Server table and structure over verified TLS");
            assert_eq!(table.data.expect("table data").rows.len(), 3);
            assert_eq!(table.columns.len(), 3);
            assert_eq!(table.columns[0].name, "id");
            assert_eq!(table.columns[0].primary_key, 1);
            assert!(!table.columns[0].nullable);
            assert!(table.columns[2].nullable);
            assert!(table.columns[2].default_value.is_some());

            let selected = ReadJob::query(
                draft.clone(),
                session(),
                "SELECT TOP (1) id, city FROM customers WHERE id >= 2 ORDER BY id DESC;".into(),
            )
            .unwrap()
            .finish()
            .await
            .expect("selection with a bound numeric filter");
            assert_eq!(selected.rows.len(), 1);
            assert_eq!(selected.rows[0], vec![Some("3".into()), None]);
            assert!(!selected.limited);

            let filtered = ReadJob::query(
                draft.clone(),
                session(),
                "SELECT [id] FROM [dbo].[customers] WHERE [name] = 'Katherine Johnson';".into(),
            )
            .unwrap()
            .finish()
            .await
            .expect("selection with a bound text filter");
            assert_eq!(filtered.rows, vec![vec![Some("3".into())]]);

            let view = ReadJob::table(
                draft.clone(),
                session(),
                object(Kind::View, "customer_names"),
            )
            .unwrap()
            .finish()
            .await
            .expect("visible view structure");
            assert!(!view.columns.is_empty());
            assert!(matches!(view.data, Err(ReadIssue::UnsupportedObject)));

            assert!(matches!(
                ReadJob::query(
                    draft.clone(),
                    session(),
                    "UPDATE dbo.customers SET name = 'fixture write';".into(),
                ),
                Err(ReadIssue::Unsupported),
            ));
            draft.set_sample_ca(None).unwrap();
            assert!(matches!(
                ReadJob::query(draft, session(), "SELECT id FROM dbo.customers;".into())
                    .unwrap()
                    .finish()
                    .await,
                Err(ReadIssue::Unavailable),
            ));
        });
    }
}
