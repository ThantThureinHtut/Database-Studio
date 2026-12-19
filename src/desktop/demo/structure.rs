use super::super::{
    catalog,
    profile::{Engine, Field, ProfileDraft},
};
use super::{
    Action, MAX_COLUMNS, confirmation_matches, fixture, object_types, quote_pair, relational,
};
use std::cell::Cell;
use std::rc::Rc;

pub const NAME_BYTES: usize = 63;
pub const VALUE_BYTES: usize = 1024;

/// Every review holds the revision it opened with, including when revisiting a profile.
#[derive(Clone, Default)]
pub struct ReviewRevision(Rc<Cell<u64>>);

impl ReviewRevision {
    pub fn capture(&self) -> ReviewStamp {
        ReviewStamp {
            revision: self.clone(),
            opened_at: self.0.get(),
        }
    }

    pub fn invalidate(&self) {
        self.0.set(self.0.get() + 1);
    }
}

pub struct ReviewStamp {
    revision: ReviewRevision,
    opened_at: u64,
}

impl ReviewStamp {
    pub fn is_current(&self) -> bool {
        self.revision.0.get() == self.opened_at
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub connection: String,
    pub endpoint: String,
    pub engine: Engine,
    pub namespace: &'static str,
    pub environment: &'static str,
    read_only: bool,
    default_visible: bool,
    object_name: String,
}

impl Target {
    pub fn from_profile(profile: &ProfileDraft) -> Self {
        let engine = profile.engine;
        let namespace = match engine {
            Engine::Mongo => "shop",
            Engine::Redis => "DB 0 · demo:*",
            _ => catalog::fixture(engine).default_scope(),
        };
        Self {
            connection: profile.value(Field::Name).to_owned(),
            endpoint: profile.endpoint_preview().unwrap_or_default(),
            engine,
            namespace,
            environment: profile.environment_label(),
            read_only: profile.is_read_only(),
            default_visible: profile.catalog_scope.includes_default(),
            object_name: if engine == Engine::Redis {
                fixture(engine).rows[0][0]
            } else {
                engine.object()
            }
            .into(),
        }
    }

    pub fn permits(&self, action: Action) -> bool {
        action.allowed(self.engine, self.read_only) && action.in_scope(self.default_visible)
    }

    pub fn can_read_same_object(&self, original: &Self) -> bool {
        self.default_visible
            && self.engine == original.engine
            && self.endpoint == original.endpoint
            && self.namespace == original.namespace
            && self.object() == original.object()
    }

    pub fn with_object(mut self, name: &str) -> Self {
        self.object_name = name.to_owned();
        self
    }

    pub fn object(&self) -> &str {
        &self.object_name
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDraft {
    pub name: String,
    pub kind: &'static str,
    pub required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnSnapshot {
    pub(super) store_id: u64,
    pub(super) generation: u64,
    pub(super) row_count: usize,
    pub fields: Vec<FieldDraft>,
    pub(super) missing: Vec<bool>,
}

impl ColumnSnapshot {
    pub fn needs_value(&self, index: usize) -> bool {
        self.row_count != 0 && self.missing.get(index).copied().unwrap_or(true)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyType {
    String,
    Hash,
    List,
    Set,
    SortedSet,
    Stream,
}

impl KeyType {
    pub const ALL: [Self; 6] = [
        Self::String,
        Self::Hash,
        Self::List,
        Self::Set,
        Self::SortedSet,
        Self::Stream,
    ];

    pub fn label(self) -> &'static str {
        object_types(Engine::Redis)[self as usize]
    }

    pub fn detail_label(self) -> Option<&'static str> {
        match self {
            Self::Hash | Self::Stream => Some("Field name"),
            Self::SortedSet => Some("Score"),
            _ => None,
        }
    }

    pub fn value_label(self) -> &'static str {
        match self {
            Self::List => "First item",
            Self::Set | Self::SortedSet => "First member",
            _ => "Sample value",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Draft {
    Database {
        name: String,
        first_collection: String,
    },
    Create {
        name: String,
        fields: Vec<FieldDraft>,
    },
    AddFields(Vec<FieldDraft>),
    EditColumns {
        original: ColumnSnapshot,
        fields: Vec<FieldDraft>,
        fill: Vec<Option<String>>,
    },
    CreateKey {
        name: String,
        kind: KeyType,
        detail: String,
        value: String,
    },
    Drop,
}

impl Draft {
    fn action(&self) -> Action {
        match self {
            Self::Database { .. } => Action::Namespace,
            Self::Create { .. } | Self::CreateKey { .. } => Action::Create,
            Self::AddFields(_) | Self::EditColumns { .. } => Action::AddField,
            Self::Drop => Action::Drop,
        }
    }

    pub fn prepare(self, target: &Target) -> Result<Plan, Error> {
        self.prepare_for_columns(target, None)
    }

    pub(crate) fn preview_definition(
        self,
        target: &Target,
        table_columns: Option<&[String]>,
        review_attempted: bool,
    ) -> Result<Option<Plan>, Error> {
        let (name, mut fields) = match self {
            Self::Create { name, fields } if relational(target.engine) => (Some(name), fields),
            Self::AddFields(fields) if relational(target.engine) => (None, fields),
            Self::EditColumns { .. } => {
                return match self.prepare(target) {
                    Err(Error::MissingColumnName) if !review_attempted => Ok(None),
                    Err(Error::NoColumnChanges) if !review_attempted => Ok(None),
                    result => result.map(Some),
                };
            }
            draft => return draft.prepare_for_columns(target, table_columns).map(Some),
        };
        let adding = name.is_none();
        let action = if adding {
            Action::AddField
        } else {
            Action::Create
        };
        if !target.permits(action) {
            return Err(Error::Denied);
        }
        let missing_table = name.as_deref() == Some("");
        let missing_column = fields.iter().any(|field| field.name.is_empty());
        if !missing_table && !missing_column {
            let draft = match name {
                Some(name) => Self::Create { name, fields },
                None => Self::AddFields(fields),
            };
            return draft.prepare_for_columns(target, table_columns).map(Some);
        }

        if let Some(name) = name.as_deref().filter(|name| !name.is_empty()) {
            check_object_name(target, name)?;
        }
        fields.retain(|field| !field.name.is_empty());
        if !fields.is_empty() {
            validate_fields(target.engine, &fields, adding, table_columns)?;
        }
        if review_attempted {
            Err(if missing_table {
                Error::MissingTableName
            } else {
                Error::MissingColumnName
            })
        } else {
            Ok(None)
        }
    }

    pub fn prepare_for_columns(
        mut self,
        target: &Target,
        table_columns: Option<&[String]>,
    ) -> Result<Plan, Error> {
        let engine = target.engine;
        if !target.permits(self.action()) {
            return Err(Error::Denied);
        }
        match &self {
            Self::Database {
                name,
                first_collection,
            } => {
                check_name(name)?;
                let exists = match engine {
                    Engine::Mongo => ["shop", "sandbox"].contains(&name.as_str()),
                    Engine::Mysql => catalog::fixture(engine).branches[0]
                        .contains_name(name, |left, right| same_name(engine, left, right)),
                    _ => ["sample", "archive"]
                        .iter()
                        .any(|db| same_name(engine, db, name)),
                };
                if exists {
                    return Err(Error::ExistingName(name.clone()));
                }
                if engine == Engine::Mongo {
                    check_name(first_collection)?;
                }
            }
            Self::Create { name, fields } => {
                if engine == Engine::Redis {
                    return Err(Error::Denied);
                }
                check_object_name(target, name)?;
                validate_fields(engine, fields, false, None)?;
            }
            Self::AddFields(fields) => validate_fields(engine, fields, true, table_columns)?,
            Self::EditColumns {
                original,
                fields,
                fill,
            } => {
                if !relational(engine) {
                    return Err(Error::Denied);
                }
                validate_column_edits(engine, original, fields, fill)?;
            }
            Self::CreateKey {
                name,
                kind,
                detail,
                value,
            } => {
                if engine != Engine::Redis {
                    return Err(Error::Denied);
                }
                // The visible keyspace is demo:*.
                let suffix = name.strip_prefix("demo:").unwrap_or_default();
                if suffix.is_empty()
                    || name.len() > NAME_BYTES
                    || !suffix
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                {
                    return Err(Error::KeyName);
                }
                if name == target.object() {
                    return Err(Error::ExistingName(name.clone()));
                }
                check_value(value)?;
                match kind {
                    KeyType::Hash | KeyType::Stream => check_value(detail)?,
                    KeyType::SortedSet
                        if detail.len() > 32
                            || !detail.parse::<f64>().is_ok_and(f64::is_finite) =>
                    {
                        return Err(Error::Score);
                    }
                    _ => {}
                }
            }
            Self::Drop => {}
        }
        if relational(engine)
            && let Self::Create { fields, .. } = &mut self
        {
            fields[0].required = true;
        }
        Ok(Plan {
            target: target.clone(),
            draft: self,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Denied,
    Name,
    MissingColumnName,
    MissingTableName,
    ExistingName(String),
    Duplicate(String),
    FieldCount,
    FieldType,
    RequiredField,
    ColumnFill,
    NoColumnChanges,
    IdentityColumn,
    KeyName,
    Value,
    Score,
}

impl Error {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Denied => "This action is unavailable for the selected connection or namespace.",
            Self::Name => {
                "Start names with a letter or underscore. Use up to 63 letters, digits or underscores."
            }
            Self::MissingTableName => "Enter a table name before reviewing.",
            Self::MissingColumnName => "Enter a name for each column before reviewing.",
            Self::ExistingName(_) => "That name already exists in the demo target.",
            Self::Duplicate(_) => "That name is already in this draft.",
            Self::FieldCount => "Add between 1 and 12 columns or fields.",
            Self::FieldType => "Choose a type supported by this engine.",
            Self::RequiredField => "New columns in the sample table must allow NULL.",
            Self::ColumnFill => "Enter a valid value for the empty rows in each required column.",
            Self::NoColumnChanges => "Edit or add a column before reviewing.",
            Self::IdentityColumn => "Keep the row ID type and required setting.",
            Self::KeyName => "Use demo: followed by letters, digits, hyphens or underscores.",
            Self::Value => "Enter a sample value or field name up to 1 KiB.",
            Self::Score => "Enter a finite number for the sorted set score.",
        }
    }
}

fn check_name(name: &str) -> Result<(), Error> {
    let mut bytes = name.bytes();
    if name.len() <= NAME_BYTES
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        Ok(())
    } else {
        Err(Error::Name)
    }
}

fn check_object_name(target: &Target, name: &str) -> Result<(), Error> {
    check_name(name)?;
    let exists = if target.engine == Engine::Mongo {
        catalog::fixture(target.engine).branches[0].contains_name(name, |left, right| left == right)
    } else {
        same_name(target.engine, target.object(), name)
    };
    if exists {
        Err(Error::ExistingName(name.into()))
    } else {
        Ok(())
    }
}

fn same_name(engine: Engine, left: &str, right: &str) -> bool {
    match engine {
        Engine::Mysql | Engine::SqlServer | Engine::Sqlite => left.eq_ignore_ascii_case(right),
        _ => left == right,
    }
}

fn check_value(value: &str) -> Result<(), Error> {
    if value.trim().is_empty() || value.len() > VALUE_BYTES || value.chars().any(char::is_control) {
        Err(Error::Value)
    } else {
        Ok(())
    }
}

fn validate_fields(
    engine: Engine,
    fields: &[FieldDraft],
    adding: bool,
    table_columns: Option<&[String]>,
) -> Result<(), Error> {
    if fields.is_empty() || fields.len() > MAX_COLUMNS {
        return Err(Error::FieldCount);
    }
    let existing: &[&str] = if engine == Engine::Mongo {
        // _id is always supplied by MongoDB. Other fields come from the sample documents.
        if adding {
            &["_id", "name", "active"]
        } else {
            &["_id"]
        }
    } else if adding && table_columns.is_none() {
        fixture(engine).headers
    } else {
        &[]
    };
    for (index, field) in fields.iter().enumerate() {
        check_name(&field.name)?;
        if existing
            .iter()
            .any(|&name| same_name(engine, name, &field.name))
            || table_columns.is_some_and(|columns| {
                columns
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&field.name))
            })
        {
            return Err(Error::ExistingName(field.name.clone()));
        }
        if fields[..index]
            .iter()
            .any(|prior| same_name(engine, &prior.name, &field.name))
        {
            return Err(Error::Duplicate(field.name.clone()));
        }
        if !object_types(engine).contains(&field.kind) {
            return Err(Error::FieldType);
        }
        if field.required && (adding || !relational(engine)) {
            return Err(Error::RequiredField);
        }
    }
    Ok(())
}

fn validate_column_edits(
    engine: Engine,
    snapshot: &ColumnSnapshot,
    fields: &[FieldDraft],
    fill: &[Option<String>],
) -> Result<(), Error> {
    let original = &snapshot.fields;
    if original.is_empty() || fields.len() < original.len() || fields.len() > MAX_COLUMNS {
        return Err(Error::FieldCount);
    }
    if fields[0].kind != original[0].kind || !fields[0].required {
        return Err(Error::IdentityColumn);
    }
    for (index, field) in fields.iter().enumerate() {
        if field.name.is_empty() {
            return Err(Error::MissingColumnName);
        }
        check_name(&field.name)?;
        if fields[..index]
            .iter()
            .any(|prior| prior.name.eq_ignore_ascii_case(&field.name))
        {
            return Err(Error::Duplicate(field.name.clone()));
        }
        if !object_types(engine).contains(&field.kind)
            && original
                .get(index)
                .is_none_or(|before| before.kind != field.kind)
        {
            return Err(Error::FieldType);
        }
        if field.required
            && snapshot.needs_value(index)
            && original.get(index).is_none_or(|before| !before.required)
        {
            let value = fill
                .get(index)
                .and_then(Option::as_deref)
                .ok_or(Error::ColumnFill)?;
            check_value(value)?;
            if value.trim().is_empty() || !super::rows::fits_column_type(engine, value, field.kind)
            {
                return Err(Error::ColumnFill);
            }
        }
    }
    if original.as_slice() == fields {
        return Err(Error::NoColumnChanges);
    }
    Ok(())
}

/// Validated, immutable input for a demo review. Rendering and finishing have no write path.
#[derive(Debug)]
pub struct Plan {
    target: Target,
    draft: Draft,
}

impl Plan {
    pub fn table_definition(&self) -> Option<(&str, &[FieldDraft])> {
        match &self.draft {
            Draft::Create { name, fields } if relational(self.target.engine) => {
                Some((name, fields))
            }
            _ => None,
        }
    }

    pub fn added_fields(&self) -> Option<&[FieldDraft]> {
        match &self.draft {
            Draft::AddFields(fields) if relational(self.target.engine) => Some(fields),
            _ => None,
        }
    }

    pub fn column_edits(&self) -> Option<(&ColumnSnapshot, &[FieldDraft])> {
        match &self.draft {
            Draft::EditColumns {
                original, fields, ..
            } => Some((original, fields)),
            _ => None,
        }
    }

    pub(super) fn fill_value(&self, index: usize) -> Option<&str> {
        match &self.draft {
            Draft::EditColumns {
                original,
                fields,
                fill,
            } if fields.get(index).is_some_and(|field| field.required)
                && original.needs_value(index)
                && original
                    .fields
                    .get(index)
                    .is_none_or(|field| !field.required) =>
            {
                fill.get(index).and_then(Option::as_deref)
            }
            _ => None,
        }
    }

    pub fn matches_target(&self, target: &Target) -> bool {
        &self.target == target
    }

    pub fn exact_confirmation(&self) -> Option<&str> {
        matches!(self.draft, Draft::Drop).then(|| self.target.object())
    }

    pub fn finish(&self, stamp: &ReviewStamp, confirmation: &str) -> Result<(), &'static str> {
        if !stamp.is_current() {
            return Err("The target changed. Open this action again to start a new review.");
        }
        if self
            .exact_confirmation()
            .is_some_and(|id| !confirmation_matches(id, confirmation))
        {
            return Err("Enter the exact name or ID shown above.");
        }
        Ok(())
    }

    pub fn text(&self) -> String {
        self.target.describe(&self.draft)
    }
}
impl Target {
    pub fn ddl(&self, fields: Vec<FieldDraft>) -> String {
        self.describe(&Draft::Create {
            name: self.object().to_owned(),
            fields,
        })
    }
    fn describe(&self, draft: &Draft) -> String {
        let engine = self.engine;
        let ns = self.namespace;
        let object = self.object();
        let (open, close) = quote_pair(engine);
        let quote = |name: &str| format!("{open}{name}{close}");
        let qualified = |name| format!("{}.{}", quote(ns), quote(name));
        let column = |field: &FieldDraft| {
            let required = if field.required {
                " NOT NULL"
            } else if engine == Engine::SqlServer {
                " NULL"
            } else {
                ""
            };
            format!("{} {}{required}", quote(&field.name), field.kind)
        };
        let mongo = || format!("db.getSiblingDB(\"{ns}\")");
        match draft {
            Draft::Database {
                name,
                first_collection,
            } if engine == Engine::Mongo => {
                format!(
                    "// MongoDB creates the database with its first collection.\ndb.getSiblingDB(\"{name}\").createCollection(\"{first_collection}\");"
                )
            }
            Draft::Database { name, .. } => format!("CREATE DATABASE {};", quote(name)),
            Draft::Create { name, fields } if engine == Engine::Mongo => {
                let properties = fields
                    .iter()
                    .map(|field| {
                        let kind = match field.kind {
                            "ObjectId" => "objectId",
                            "Int32" => "int",
                            "Boolean" => "bool",
                            "Date" => "date",
                            "Array" => "array",
                            "Object" => "object",
                            _ => "string",
                        };
                        format!("      \"{}\": {{ bsonType: \"{kind}\" }}", field.name)
                    })
                    .collect::<Vec<_>>()
                    .join(",\n");
                format!(
                    "{}.createCollection(\"{name}\", {{\n  validator: {{ $jsonSchema: {{ bsonType: \"object\", properties: {{\n{properties}\n  }} }} }}\n}});",
                    mongo()
                )
            }
            Draft::Create { name, fields } => {
                let definitions = fields
                    .iter()
                    .enumerate()
                    .map(|(index, field)| {
                        if index == 0 {
                            format!("  {} PRIMARY KEY", column(field))
                        } else {
                            format!("  {}", column(field))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(",\n");
                format!("CREATE TABLE {} (\n{definitions}\n);", qualified(name))
            }
            Draft::AddFields(fields) if engine == Engine::Mongo => {
                let fields = fields
                    .iter()
                    .map(|field| format!("  {}  {}", field.name, field.kind))
                    .collect::<Vec<_>>()
                    .join("\n");
                format!(
                    "Collection {ns}.{object}\nAdd optional fields to the demo field model\n{fields}\nExisting documents are unchanged."
                )
            }
            Draft::AddFields(fields) => {
                let add = if engine == Engine::SqlServer {
                    "ADD"
                } else {
                    "ADD COLUMN"
                };
                fields
                    .iter()
                    .map(|field| {
                        format!("ALTER TABLE {} {add} {};", qualified(object), column(field))
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            Draft::EditColumns {
                original, fields, ..
            } => {
                let state = |field: &FieldDraft| {
                    let nulls = if field.required { "NOT NULL" } else { "NULL" };
                    format!("{} {} {nulls}", quote(&field.name), field.kind)
                };
                let mut changes = vec![format!(
                    "Demo table {}\nExisting rows to check: {}",
                    qualified(object),
                    original.row_count
                )];
                for (index, field) in fields.iter().enumerate() {
                    match original.fields.get(index) {
                        Some(before) if before != field => {
                            changes.push(format!("Change {} → {}", state(before), state(field)))
                        }
                        None => changes.push(format!("Add {}", state(field))),
                        _ => {}
                    }
                }
                changes.join("\n")
            }
            Draft::CreateKey {
                name,
                kind,
                detail,
                value,
            } => {
                let redis_arg =
                    |text: &str| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
                let key = redis_arg(name);
                let value = redis_arg(value);
                let field = redis_arg(detail);
                let command = match kind {
                    KeyType::String => format!("SET {key} {value} NX"),
                    KeyType::Hash => format!("HSET {key} {field} {value}"),
                    KeyType::List => format!("RPUSH {key} {value}"),
                    KeyType::Set => format!("SADD {key} {value}"),
                    KeyType::SortedSet => format!("ZADD {key} {detail} {value}"),
                    KeyType::Stream => format!("XADD {key} * {field} {value}"),
                };
                format!("Precondition: key must be absent\n{command}")
            }
            Draft::Drop => match engine {
                Engine::Mongo => format!("{}.getCollection(\"{object}\").drop();", mongo()),
                Engine::Redis => format!("DEL \"{object}\""),
                _ => format!("DROP TABLE {};", qualified(object)),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::profile::Environment;
    use super::*;

    fn target(engine: Engine) -> Target {
        let mut profile = ProfileDraft::default();
        profile.select_engine(engine);
        Target::from_profile(&profile)
    }

    fn field(name: &str, kind: &'static str, required: bool) -> FieldDraft {
        FieldDraft {
            name: name.into(),
            kind,
            required,
        }
    }

    #[test]
    fn added_column_preview_keeps_blank_names_quiet_until_review() {
        let target = target(Engine::Postgres);
        let existing = ["email".to_owned()];
        let preview = |names: &[&str], attempted| {
            Draft::AddFields(
                names
                    .iter()
                    .map(|name| field(name, "TEXT", false))
                    .collect(),
            )
            .preview_definition(&target, Some(&existing), attempted)
        };
        assert!(preview(&[""], false).unwrap().is_none());
        assert_eq!(preview(&[""], true).unwrap_err(), Error::MissingColumnName);
        assert_eq!(preview(&["9bad"], false).unwrap_err(), Error::Name);
        assert_eq!(preview(&["", "9bad"], false).unwrap_err(), Error::Name);
        assert_eq!(
            preview(&["", "email"], false).unwrap_err(),
            Error::ExistingName("email".into())
        );
        assert!(preview(&["note", ""], false).unwrap().is_none());
        assert!(preview(&["note"], false).unwrap().is_some());
        assert!(
            Draft::AddFields(vec![field("note", "TEXT", false), field("", "TEXT", false)])
                .prepare_for_columns(&target, Some(&existing))
                .is_err()
        );
    }

    #[test]
    fn create_table_preview_distinguishes_blank_names_from_invalid_names() {
        let target = target(Engine::Postgres);
        let preview = |name: &str, column, attempted| {
            Draft::Create {
                name: name.into(),
                fields: vec![field(column, "TEXT", false)],
            }
            .preview_definition(&target, None, attempted)
        };
        assert!(preview("", "id", false).unwrap().is_none());
        assert_eq!(
            preview("", "id", true).unwrap_err(),
            Error::MissingTableName
        );
        assert!(preview("items", "", false).unwrap().is_none());
        assert_eq!(
            preview("items", "", true).unwrap_err(),
            Error::MissingColumnName
        );
        assert_eq!(preview("", "9id", false).unwrap_err(), Error::Name);
        assert_eq!(preview("9items", "", false).unwrap_err(), Error::Name);
        assert!(preview("items", "id", false).unwrap().is_some());
    }

    #[test]
    fn diagnostics_do_not_echo_draft_names() {
        let draft_name = "input_that_should_stay_in_the_form";
        assert!(
            !Error::ExistingName(draft_name.into())
                .message()
                .contains(draft_name)
        );
        assert!(
            !Error::Duplicate(draft_name.into())
                .message()
                .contains(draft_name)
        );
    }

    #[test]
    fn sql_previews_quote_names_and_use_each_dialect() {
        for (engine, create, add, drop) in [
            (
                Engine::Postgres,
                "CREATE TABLE \"public\".\"Order\"",
                "ALTER TABLE \"public\".\"customers\" ADD COLUMN \"Extra\" INTEGER;",
                "DROP TABLE \"public\".\"customers\";",
            ),
            (
                Engine::Mysql,
                "CREATE TABLE `shop`.`Order`",
                "ALTER TABLE `shop`.`customers` ADD COLUMN `Extra` INT;",
                "DROP TABLE `shop`.`customers`;",
            ),
            (
                Engine::SqlServer,
                "CREATE TABLE [dbo].[Order]",
                "ALTER TABLE [dbo].[customers] ADD [Extra] INT NULL;",
                "DROP TABLE [dbo].[customers];",
            ),
            (
                Engine::Sqlite,
                "CREATE TABLE \"main\".\"Order\"",
                "ALTER TABLE \"main\".\"customers\" ADD COLUMN \"Extra\" INTEGER;",
                "DROP TABLE \"main\".\"customers\";",
            ),
        ] {
            let target = target(engine);
            let kind = object_types(engine)[0];
            let table = Draft::Create {
                name: "Order".into(),
                fields: vec![field("Value", kind, true)],
            }
            .prepare(&target)
            .unwrap();
            assert!(table.text().starts_with(create));
            assert!(table.text().contains(&format!("{kind} NOT NULL")));
            assert_eq!(
                Draft::AddFields(vec![field("Extra", kind, false)])
                    .prepare(&target)
                    .unwrap()
                    .text(),
                add
            );
            assert_eq!(Draft::Drop.prepare(&target).unwrap().text(), drop);
        }
    }

    #[test]
    fn type_changes_and_duplicate_names_are_validated_against_the_demo_schema() {
        let pg = target(Engine::Postgres);
        let preview = |kind| Draft::AddFields(vec![field("Summary", kind, false)]).prepare(&pg);
        assert!(preview("TEXT").unwrap().text().contains("\"Summary\" TEXT"));
        assert!(
            preview("JSONB")
                .unwrap()
                .text()
                .contains("\"Summary\" JSONB")
        );
        assert_eq!(preview("NVARCHAR(255)").unwrap_err(), Error::FieldType);

        let sqlite = target(Engine::Sqlite);
        assert_eq!(
            Draft::AddFields(vec![field("EMAIL", "TEXT", false)])
                .prepare(&sqlite)
                .unwrap_err(),
            Error::ExistingName("EMAIL".into())
        );
        assert_eq!(
            Draft::Create {
                name: "orders".into(),
                fields: vec![
                    field("Entry", "INTEGER", false),
                    field("entry", "TEXT", false)
                ],
            }
            .prepare(&sqlite)
            .unwrap_err(),
            Error::Duplicate("entry".into())
        );
        assert!(
            Draft::AddFields(vec![field("EMAIL", "TEXT", false)])
                .prepare(&pg)
                .is_ok()
        );
        assert_eq!(
            Draft::AddFields(vec![field("extra", "TEXT", true)])
                .prepare(&pg)
                .unwrap_err(),
            Error::RequiredField
        );
        assert_eq!(
            Draft::AddFields(vec![field("a\"b", "TEXT", false)])
                .prepare(&pg)
                .unwrap_err(),
            Error::Name
        );
    }

    #[test]
    fn mongo_database_and_collection_plans_use_bson_fields() {
        let mongo = target(Engine::Mongo);
        let database = Draft::Database {
            name: "archive".into(),
            first_collection: "records".into(),
        };
        assert!(
            database
                .prepare(&mongo)
                .unwrap()
                .text()
                .contains("db.getSiblingDB(\"archive\").createCollection(\"records\")")
        );
        let collection = Draft::Create {
            name: "archive".into(),
            fields: vec![field("birthday", "Date", false)],
        };
        assert!(
            collection
                .prepare(&mongo)
                .unwrap()
                .text()
                .contains("\"birthday\": { bsonType: \"date\" }")
        );
        assert_eq!(
            Draft::AddFields(vec![field("active", "Boolean", false)])
                .prepare(&mongo)
                .unwrap_err(),
            Error::ExistingName("active".into())
        );
        let add = Draft::AddFields(vec![field("birthday", "Date", false)])
            .prepare(&mongo)
            .unwrap()
            .text();
        assert!(add.contains("shop.customers"));
        assert!(add.contains("birthday  Date"));
        assert!(add.contains("Existing documents are unchanged."));
    }

    #[test]
    fn redis_key_types_get_their_own_proposal_and_validation() {
        let redis = target(Engine::Redis);
        for (kind, command, detail) in [
            (KeyType::String, "SET", ""),
            (KeyType::Hash, "HSET", "message"),
            (KeyType::List, "RPUSH", ""),
            (KeyType::Set, "SADD", ""),
            (KeyType::SortedSet, "ZADD", "1"),
            (KeyType::Stream, "XADD", "message"),
        ] {
            let plan = Draft::CreateKey {
                name: "demo:archive".into(),
                kind,
                detail: detail.into(),
                value: "A \"quoted\" value".into(),
            }
            .prepare(&redis)
            .unwrap();
            assert!(plan.text().starts_with(&format!(
                "Precondition: key must be absent\n{command} \"demo:archive\""
            )));
            assert!(plan.text().contains("A \\\"quoted\\\" value"));
        }
        assert_eq!(
            Draft::CreateKey {
                name: "demo:archive".into(),
                kind: KeyType::SortedSet,
                detail: "NaN".into(),
                value: "member".into(),
            }
            .prepare(&redis)
            .unwrap_err(),
            Error::Score
        );
        assert_eq!(
            Draft::CreateKey {
                name: "other:archive".into(),
                kind: KeyType::String,
                detail: String::new(),
                value: "text".into(),
            }
            .prepare(&redis)
            .unwrap_err(),
            Error::KeyName
        );
        assert!(!redis.permits(Action::Namespace));
        assert!(!redis.permits(Action::AddField));
    }

    #[test]
    fn reviews_require_exact_confirmation_current_target_and_policy() {
        let mut profile = ProfileDraft::default();
        let revision = ReviewRevision::default();
        let stamp = revision.capture();
        let original = fixture(profile.engine).rows;
        let drop = Draft::Drop
            .prepare(&Target::from_profile(&profile))
            .unwrap();
        assert_eq!(drop.exact_confirmation(), Some("customers"));
        assert!(drop.finish(&stamp, "Customers").is_err());
        assert!(drop.finish(&stamp, "customers").is_ok());
        revision.invalidate();
        assert!(drop.finish(&stamp, "customers").is_err());
        assert!(revision.capture().is_current());
        assert_eq!(fixture(profile.engine).rows, original);

        profile.session.environment = Environment::Production;
        assert!(!Action::Create.allowed_for(&profile));
        assert_eq!(
            Draft::Drop
                .prepare(&Target::from_profile(&profile))
                .unwrap_err(),
            Error::Denied
        );
        profile.session.environment = Environment::Local;
        let catalog = catalog::fixture(profile.engine);
        profile
            .catalog_scope
            .set_leaf(0, &catalog.branches[0], 0, false);
        assert!(!Action::AddField.allowed_for(&profile));
        assert_eq!(
            Draft::Drop
                .prepare(&Target::from_profile(&profile))
                .unwrap_err(),
            Error::Denied
        );
        assert!(Action::Namespace.allowed_for(&profile));
    }
}
