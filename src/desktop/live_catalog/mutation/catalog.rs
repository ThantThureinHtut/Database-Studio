//! Reject tables whose affected rows we cannot enumerate or compare exactly.
use super::*;
use crate::desktop::live_catalog::create_plan::check_identifier;

const POSTGRES:&str="SELECT current_database()::text, n.nspname::text, t.relname::text,
 a.attname::text, CASE WHEN y.typname='numeric' THEN format_type(a.atttypid,a.atttypmod) ELSE y.typname::text END,
 CASE WHEN a.attnum=ANY(i.indkey) AND i.indisprimary THEN '1' ELSE '0' END,
 concat(t.oid,':',t.xmin,':',a.xmin,':',i.indexrelid,':',current_user),
 CASE WHEN a.attidentity<>'' OR (a.atthasdef AND pg_get_serial_sequence(format('%I.%I',n.nspname,t.relname),a.attname) IS NOT NULL) THEN 'auto'
      WHEN a.attnotnull OR a.atthasdef THEN 'required' ELSE 'optional' END
 FROM pg_class t JOIN pg_namespace n ON n.oid=t.relnamespace
 JOIN pg_attribute a ON t.oid=a.attrelid JOIN pg_type y ON y.oid=a.atttypid
 LEFT JOIN pg_index i ON i.indrelid=t.oid AND i.indisprimary AND i.indisvalid AND i.indnkeyatts=i.indnatts
 WHERE n.nspname::text=$1 AND t.relname::text=$2 AND t.relkind='r'
 AND NOT t.relhassubclass AND NOT t.relrowsecurity AND NOT t.relhasrules
 AND a.attnum>0 AND NOT a.attisdropped
 AND NOT EXISTS(SELECT 1 FROM pg_attribute f JOIN pg_type ty ON ty.oid=f.atttypid
   WHERE f.attrelid=t.oid AND f.attnum>0 AND NOT f.attisdropped AND (ty.typnamespace<>11 OR f.attgenerated<>''))
 AND NOT EXISTS(SELECT 1 FROM pg_trigger g WHERE g.tgrelid=t.oid AND NOT g.tgisinternal)
 AND NOT EXISTS(SELECT 1 FROM pg_constraint k WHERE k.confrelid=t.oid AND k.contype='f' AND (k.confdeltype IN ('c','n','d') OR k.confupdtype IN ('c','n','d')))
 ORDER BY a.attnum LIMIT 33";

const MYSQL:&str="SELECT DATABASE(), c.TABLE_SCHEMA, c.TABLE_NAME, c.COLUMN_NAME, IF(c.DATA_TYPE='decimal',c.COLUMN_TYPE,c.DATA_TYPE),
 IF(c.COLUMN_KEY='PRI','1','0'), CONCAT(t.CREATE_TIME,':',c.COLUMN_TYPE,':',CURRENT_USER()),
 IF(c.EXTRA='auto_increment','auto',IF(c.IS_NULLABLE='NO' OR c.COLUMN_DEFAULT IS NOT NULL,'required','optional'))
 FROM information_schema.COLUMNS c JOIN information_schema.TABLES t USING(TABLE_SCHEMA,TABLE_NAME)
 WHERE c.TABLE_SCHEMA=? AND c.TABLE_NAME=? AND t.TABLE_TYPE='BASE TABLE' AND t.ENGINE='InnoDB'
 AND @@foreign_key_checks=1 AND @@unique_checks=1
 AND (?=1 OR EXISTS(SELECT 1 FROM information_schema.USER_PRIVILEGES p WHERE REPLACE(p.GRANTEE,CHAR(39),'')=CURRENT_USER() AND p.PRIVILEGE_TYPE='TRIGGER')
 OR EXISTS(SELECT 1 FROM information_schema.SCHEMA_PRIVILEGES p WHERE REPLACE(p.GRANTEE,CHAR(39),'')=CURRENT_USER() AND p.PRIVILEGE_TYPE='TRIGGER' AND p.TABLE_SCHEMA=c.TABLE_SCHEMA)
 OR EXISTS(SELECT 1 FROM information_schema.TABLE_PRIVILEGES p WHERE REPLACE(p.GRANTEE,CHAR(39),'')=CURRENT_USER() AND p.PRIVILEGE_TYPE='TRIGGER' AND p.TABLE_SCHEMA=c.TABLE_SCHEMA AND p.TABLE_NAME=c.TABLE_NAME))
 AND NOT EXISTS(SELECT 1 FROM information_schema.TRIGGERS g WHERE g.EVENT_OBJECT_SCHEMA=c.TABLE_SCHEMA AND g.EVENT_OBJECT_TABLE=c.TABLE_NAME)
 AND NOT EXISTS(SELECT 1 FROM information_schema.COLUMNS f WHERE f.TABLE_SCHEMA=c.TABLE_SCHEMA AND f.TABLE_NAME=c.TABLE_NAME AND f.EXTRA NOT IN ('','auto_increment'))
 AND NOT EXISTS(SELECT 1 FROM information_schema.REFERENTIAL_CONSTRAINTS k WHERE k.UNIQUE_CONSTRAINT_SCHEMA=c.TABLE_SCHEMA AND k.REFERENCED_TABLE_NAME=c.TABLE_NAME AND (k.DELETE_RULE IN ('CASCADE','SET NULL','SET DEFAULT') OR k.UPDATE_RULE IN ('CASCADE','SET NULL','SET DEFAULT')))
 ORDER BY c.ORDINAL_POSITION LIMIT 33";

const MSSQL:&str="SELECT TOP (33) DB_NAME(),s.name,t.name,c.name,CASE WHEN y.name IN ('decimal','numeric') THEN CONCAT(y.name,'(',c.precision,',',c.scale,')') ELSE y.name END,
 CASE WHEN EXISTS(SELECT 1 FROM sys.index_columns i JOIN sys.indexes x ON x.object_id=i.object_id AND x.index_id=i.index_id
 WHERE i.object_id=t.object_id AND x.is_primary_key=1 AND i.column_id=c.column_id AND i.key_ordinal>0) THEN N'1' ELSE N'0' END,
 CONCAT(t.object_id,N':',CONVERT(nvarchar(33),t.modify_date,126),N':',USER_NAME()),
 CASE WHEN c.is_identity=1 THEN N'auto' WHEN c.is_nullable=0 OR c.default_object_id<>0 THEN N'required' ELSE N'optional' END
 FROM sys.tables t JOIN sys.schemas s ON s.schema_id=t.schema_id JOIN sys.columns c ON c.object_id=t.object_id
 JOIN sys.types y ON y.user_type_id=c.user_type_id
 WHERE s.name=@P1 AND t.name=@P2 AND t.is_ms_shipped=0 AND t.is_external=0 AND t.is_memory_optimized=0 AND t.temporal_type=0
 AND HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'VIEW DEFINITION')=1
 AND NOT EXISTS(SELECT 1 FROM sys.columns f WHERE f.object_id=t.object_id AND (f.is_computed=1 OR f.is_hidden=1 OR f.is_masked=1 OR f.user_type_id<>f.system_type_id))
 AND NOT EXISTS(SELECT 1 FROM sys.triggers g WHERE g.parent_id=t.object_id)
 AND NOT EXISTS(SELECT 1 FROM sys.security_predicates p WHERE p.target_object_id=t.object_id)
 AND NOT EXISTS(SELECT 1 FROM sys.foreign_keys k WHERE k.referenced_object_id=t.object_id AND (k.delete_referential_action<>0 OR k.update_referential_action<>0))
 ORDER BY c.column_id";

const SQLITE:&str="SELECT 'main','main',s.name,c.name,lower(c.type),
 CASE WHEN c.pk>0 THEN '1' ELSE '0' END,CAST(v.schema_version AS TEXT)||':'||s.rootpage,
 CASE WHEN c.pk>0 AND lower(c.type)='integer' THEN 'auto' WHEN c.[notnull] OR c.dflt_value IS NOT NULL THEN 'required' ELSE 'optional' END
 FROM main.sqlite_schema s JOIN pragma_table_xinfo(s.name,'main') c JOIN pragma_schema_version v
 WHERE ?='main' AND s.name=? AND s.type='table' AND s.name NOT LIKE 'sqlite_%'
 AND upper(s.sql) NOT LIKE '%VIRTUAL TABLE%' AND upper(s.sql) NOT LIKE '%ON CONFLICT%'
 AND NOT EXISTS(SELECT 1 FROM pragma_table_xinfo(s.name,'main') h WHERE h.hidden<>0)
 AND NOT EXISTS(SELECT 1 FROM main.sqlite_schema g WHERE g.type='trigger' AND g.tbl_name=s.name COLLATE NOCASE)
 AND NOT EXISTS(SELECT 1 FROM main.sqlite_schema f JOIN pragma_foreign_key_list(f.name,'main') k
 WHERE f.type='table' AND k.[table]=s.name COLLATE NOCASE AND (k.on_delete IN ('CASCADE','SET NULL','SET DEFAULT') OR k.on_update IN ('CASCADE','SET NULL','SET DEFAULT')))
 ORDER BY c.cid LIMIT 33";

#[derive(PartialEq, Eq)]
pub(super) struct Column {
    pub name: String,
    pub integer: bool,
    pub decimal: Option<(u8, u8)>,
    pub key: bool,
    pub auto: bool,
    pub required: bool,
    signature: String,
}
impl Column {
    pub fn accepts(&self, v: &Value) -> bool {
        match v {
            Value::Null => !self.key && !self.required,
            Value::Int(_) => self.integer,
            Value::Decimal(_) => self.decimal.is_some(),
            Value::Text(_) => !self.integer && self.decimal.is_none(),
        }
    }
}
pub(super) async fn columns(db: &mut Db, req: &Request) -> Result<Vec<Column>> {
    describe(db, req, req.table(), false).await
}
pub(super) async fn source_columns(db: &mut Db, req: &Request, table: &str) -> Result<Vec<Column>> {
    describe(db, req, table, true).await
}
async fn describe(
    db: &mut Db,
    req: &Request,
    table_name: &str,
    source: bool,
) -> Result<Vec<Column>> {
    let e = req.draft.engine;
    let mut q = Query::new(match e {
        Engine::Postgres => POSTGRES,
        Engine::Mysql => MYSQL,
        Engine::SqlServer => MSSQL,
        Engine::Sqlite => SQLITE,
        _ => return Err(Error::Denied),
    });
    q.params = vec![
        Value::Text(req.schema.clone()),
        Value::Text(table_name.to_owned()),
    ];
    if e == Engine::Mysql {
        q.params.push(Value::Int(i64::from(source)));
    }
    let rows = db.rows(q).await?;
    if rows.is_empty() || rows.len() > 32 {
        return Err(Error::Unsupported);
    }
    let mut fields = vec![];
    for row in rows {
        let [
            Some(database),
            Some(schema),
            Some(table),
            Some(name),
            Some(ty),
            Some(pk),
            Some(token),
            Some(mode),
        ] = row.as_slice()
        else {
            return Err(Error::Unsupported);
        };
        if database != &req.database || schema != &req.schema || table != table_name {
            return Err(Error::Changed);
        }
        check_identifier(e, name).map_err(|_| Error::Unsupported)?;
        let decimal = ty
            .strip_prefix("decimal(")
            .or_else(|| ty.strip_prefix("numeric("))
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.split_once(','))
            .and_then(|(p, s)| Some((p.parse::<u8>().ok()?, s.parse::<u8>().ok()?)))
            .filter(|&(p, s)| e != Engine::Sqlite && (1..=38).contains(&p) && s <= p && s <= 30);
        let integer = match ty.split('(').next().unwrap_or("") {
            _ if decimal.is_some() => false,
            "int2" | "int4" | "int8" | "integer" | "int" | "smallint" | "bigint" | "tinyint"
            | "mediumint" => true,
            "text" | "varchar" | "nvarchar" | "mediumtext" | "longtext" | "tinytext" => false,
            _ => return Err(Error::Unsupported),
        };
        fields.push(Column {
            name: name.clone(),
            integer,
            decimal,
            key: pk == "1",
            auto: mode == "auto",
            required: mode == "required",
            signature: format!("{ty}:{token}"),
        });
    }
    if !source && !(1..=4).contains(&fields.iter().filter(|f| f.key).count()) {
        return Err(Error::Unsupported);
    }
    Ok(fields)
}
