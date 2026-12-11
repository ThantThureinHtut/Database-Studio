//! Bounded, offline seed planning for the synthetic fixture catalog.

use super::{Action, structure::Target};
use std::{collections::HashSet, fmt};

pub const MIN_ROWS: usize = 1;
pub const MAX_ROWS: usize = 12;
pub const DEFAULT_ROWS: &str = "3";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Schema {
    #[default]
    Customers,
    Products,
}

impl Schema {
    pub const ALL: [Self; 2] = [Self::Customers, Self::Products];

    pub fn name(self) -> &'static str {
        match self {
            Self::Customers => "fixtures.customers",
            Self::Products => "fixtures.products",
        }
    }

    fn fields(self) -> [Field; 3] {
        let id = Field("id", Rule::Integer(1, MAX_ROWS));
        match self {
            Self::Customers => [
                id,
                Field("name", Rule::Text(40)),
                Field("email", Rule::ExampleEmail(64)),
            ],
            Self::Products => [
                id,
                Field("name", Rule::Text(40)),
                Field("stock", Rule::Integer(0, 100)),
            ],
        }
    }

    fn generate(self, index: usize) -> Row {
        let id = ("id", Some(Value::Integer(index)));
        match self {
            Self::Customers => [
                id,
                (
                    "name",
                    Some(Value::Text(format!("Demo Customer {index:02}"))),
                ),
                (
                    "email",
                    Some(Value::Text(format!("customer{index:02}@example.test"))),
                ),
            ],
            Self::Products => [
                id,
                (
                    "name",
                    Some(Value::Text(format!("Demo Product {index:02}"))),
                ),
                ("stock", Some(Value::Integer(index * 5))),
            ],
        }
    }
}

struct Field(&'static str, Rule);

enum Rule {
    Integer(usize, usize),
    Text(usize),
    ExampleEmail(usize),
}

#[derive(Debug)]
enum Value {
    Integer(usize),
    Text(String),
}

impl fmt::Display for Value {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Integer(value) => write!(output, "{value}"),
            Self::Text(value) => output.write_str(value),
        }
    }
}

type Row = [(&'static str, Option<Value>); 3];

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Target,
    Count,
    FieldName(usize, &'static str),
    MissingValue(usize, &'static str),
    Type(usize, &'static str, &'static str),
    Constraint(usize, &'static str),
    DuplicateId(usize),
}

impl Error {
    pub fn message(&self) -> String {
        match self {
            Self::Target => {
                "Seed Studio is available on writable Local / Test relational profiles.".into()
            }
            Self::Count => format!("Enter a whole number from {MIN_ROWS} to {MAX_ROWS}."),
            Self::FieldName(row, field) => {
                format!("Row {row} has the wrong field name. Expected {field}.")
            }
            Self::MissingValue(row, field) => format!("Row {row} needs a value for {field}."),
            Self::Type(row, field, expected) => format!("Row {row}: {field} must be {expected}."),
            Self::Constraint(row, field) => {
                format!("Row {row}: {field} is outside the fixture's allowed values.")
            }
            Self::DuplicateId(row) => format!("Row {row} has a duplicate id."),
        }
    }
}

pub fn row_count(input: &str) -> Result<usize, Error> {
    let input = input.trim();
    if input.is_empty() || input.len() > 2 || !input.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Error::Count);
    }
    input
        .parse()
        .ok()
        .filter(|count| (MIN_ROWS..=MAX_ROWS).contains(count))
        .ok_or(Error::Count)
}

#[derive(Debug)]
pub struct Plan {
    schema: Schema,
    rows: Vec<Row>,
}

impl Plan {
    pub fn preview(target: &Target, schema: Schema, count: &str) -> Result<Self, Error> {
        if !target.permits(Action::Seed) {
            return Err(Error::Target);
        }
        let count = row_count(count)?;
        Self::validated(
            schema,
            (1..=count).map(|index| schema.generate(index)).collect(),
        )
    }

    fn validated(schema: Schema, rows: Vec<Row>) -> Result<Self, Error> {
        if !(MIN_ROWS..=MAX_ROWS).contains(&rows.len()) {
            return Err(Error::Count);
        }
        let fields = schema.fields();
        let mut ids = HashSet::with_capacity(rows.len());
        for (index, row) in rows.iter().enumerate() {
            let position = index + 1;
            for (Field(field, rule), (name, value)) in fields.iter().zip(row) {
                if field != name {
                    return Err(Error::FieldName(position, field));
                }
                let Some(value) = value else {
                    return Err(Error::MissingValue(position, field));
                };
                let valid = match (rule, value) {
                    (Rule::Integer(min, max), Value::Integer(value)) => {
                        (*min..=*max).contains(value)
                    }
                    (Rule::Text(max), Value::Text(value)) => {
                        !value.is_empty() && value.len() <= *max
                    }
                    (Rule::ExampleEmail(max), Value::Text(value)) => {
                        value.len() <= *max
                            && value.strip_suffix("@example.test").is_some_and(|local| {
                                !local.is_empty()
                                    && local.bytes().all(|byte| byte.is_ascii_alphanumeric())
                            })
                    }
                    (Rule::Integer(..), _) => {
                        return Err(Error::Type(position, field, "a whole number"));
                    }
                    _ => return Err(Error::Type(position, field, "text")),
                };
                if !valid {
                    return Err(Error::Constraint(position, field));
                }
            }
            if let Some(Value::Integer(id)) = row[0].1
                && !ids.insert(id)
            {
                return Err(Error::DuplicateId(position));
            }
        }
        Ok(Self { schema, rows })
    }

    pub fn schema(&self) -> Schema {
        self.schema
    }

    pub fn headers(&self) -> [&'static str; 3] {
        self.schema.fields().map(|Field(name, _)| name)
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn rows(&self) -> impl Iterator<Item = [String; 3]> + '_ {
        self.rows.iter().map(|row| {
            row.each_ref().map(|(_, value)| match value {
                Some(value) => value.to_string(),
                None => "NULL".into(),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_counts_cannot_produce_a_plan() {
        let target = Target::from_profile(&Default::default());
        for input in ["", " ", "word", "0", "13", "-1", "+1", "1.5", "9999"] {
            assert_eq!(
                Plan::preview(&target, Schema::Customers, input).unwrap_err(),
                Error::Count
            );
        }
        assert_eq!(row_count("1"), Ok(1));
        assert_eq!(row_count("12"), Ok(12));
    }

    #[test]
    fn preview_requires_a_writable_relational_local_profile() {
        use super::super::super::profile::{Engine, Environment, ProfileDraft};

        let mut profile = ProfileDraft::default();
        for engine in Engine::ALL {
            profile.select_engine(engine);
            let target = Target::from_profile(&profile);
            let plan = Plan::preview(&target, Schema::Customers, "3");
            if matches!(engine, Engine::Mongo | Engine::Redis) {
                assert_eq!(plan.unwrap_err(), Error::Target);
            } else {
                assert!(plan.is_ok());
            }
        }

        profile.select_engine(Engine::Postgres);
        profile.session.local_read_only = true;
        let target = Target::from_profile(&profile);
        assert_eq!(
            Plan::preview(&target, Schema::Customers, "3").unwrap_err(),
            Error::Target
        );

        profile.session.local_read_only = false;
        profile.session.environment = Environment::Production;
        let target = Target::from_profile(&profile);
        assert_eq!(
            Plan::preview(&target, Schema::Customers, "3").unwrap_err(),
            Error::Target
        );
    }

    #[test]
    fn plans_match_the_selected_schema_and_count() {
        let target = Target::from_profile(&Default::default());
        let customers = Plan::preview(&target, Schema::Customers, "12").unwrap();
        assert_eq!(customers.headers(), ["id", "name", "email"]);
        assert_eq!(customers.len(), 12);
        assert_eq!(customers.rows().count(), 12);
        assert!(
            customers
                .rows()
                .all(|row| row[2].ends_with("@example.test"))
        );

        let products = Plan::preview(&target, Schema::Products, "1").unwrap();
        assert_eq!(products.headers(), ["id", "name", "stock"]);
        assert_eq!(
            products.rows().collect::<Vec<_>>(),
            [["1", "Demo Product 01", "5"]]
        );
    }

    #[test]
    fn incompatible_rows_are_rejected_before_preview_or_review() {
        let mut row = Schema::Products.generate(1);
        row[2].1 = Some(Value::Text("5".into()));
        let error = Plan::validated(Schema::Products, vec![row]).unwrap_err();
        assert_eq!(error, Error::Type(1, "stock", "a whole number"));
        assert!(error.message().contains("stock must be a whole number"));

        let mut row = Schema::Products.generate(1);
        row[2].1 = Some(Value::Integer(101));
        assert_eq!(
            Plan::validated(Schema::Products, vec![row]).unwrap_err(),
            Error::Constraint(1, "stock")
        );

        let mut row = Schema::Products.generate(1);
        row[2].1 = None;
        assert_eq!(
            Plan::validated(Schema::Products, vec![row]).unwrap_err(),
            Error::MissingValue(1, "stock")
        );

        let mut row = Schema::Products.generate(1);
        row[1].1 = Some(Value::Text("x".repeat(41)));
        assert_eq!(
            Plan::validated(Schema::Products, vec![row]).unwrap_err(),
            Error::Constraint(1, "name")
        );

        let row = Schema::Customers.generate(1);
        assert_eq!(
            Plan::validated(Schema::Products, vec![row]).unwrap_err(),
            Error::FieldName(1, "stock")
        );

        let rows = vec![Schema::Customers.generate(1), Schema::Customers.generate(1)];
        assert_eq!(
            Plan::validated(Schema::Customers, rows).unwrap_err(),
            Error::DuplicateId(2)
        );
    }
}
