use super::profile::{Engine, Field};

pub const FIELDS: [Field; 4] = [
    Field::Timeout,
    Field::ResponseTimeout,
    Field::ServerSelectionTimeout,
    Field::BusyTimeout,
];

pub struct LimitSpec {
    pub field: Field,
    pub unit: &'static str,
    pub default: u16,
    pub min: u16,
    pub max: u16,
    pub description: &'static str,
}

impl LimitSpec {
    pub fn parse(&self, value: &str) -> Option<u16> {
        if !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        value
            .parse()
            .ok()
            .filter(|value| (self.min..=self.max).contains(value))
    }
}

const CONNECTION: LimitSpec = LimitSpec {
    field: Field::Timeout,
    unit: "seconds",
    default: 10,
    min: 1,
    max: 60,
    description: "How long a network connection attempt may wait.",
};

const RESPONSE: LimitSpec = LimitSpec {
    field: Field::ResponseTimeout,
    unit: "seconds",
    default: 30,
    min: 1,
    max: 120,
    description: "How long to wait for a response after connecting.",
};

const SERVER_SELECTION: LimitSpec = LimitSpec {
    field: Field::ServerSelectionTimeout,
    unit: "seconds",
    default: 15,
    min: 1,
    max: 60,
    description: "How long MongoDB may wait to find an eligible server.",
};

const BUSY: LimitSpec = LimitSpec {
    field: Field::BusyTimeout,
    unit: "ms",
    default: 1000,
    min: 0,
    max: 5000,
    description: "How long SQLite may wait for a file lock. Zero skips the wait.",
};

pub fn specs(engine: Engine) -> &'static [LimitSpec] {
    match engine {
        Engine::Sqlite => &[BUSY],
        Engine::Mongo => &[CONNECTION, RESPONSE, SERVER_SELECTION],
        Engine::Postgres | Engine::Mysql | Engine::SqlServer | Engine::Redis => {
            &[CONNECTION, RESPONSE]
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum LimitError {
    Unsupported(Field),
    Duplicate(Field),
    Invalid(Field),
}

#[derive(Debug, PartialEq, Eq)]
pub struct DriverLimits([Option<u16>; FIELDS.len()]);

impl DriverLimits {
    pub fn parse<'a>(
        engine: Engine,
        overrides: impl IntoIterator<Item = (Field, &'a str)>,
    ) -> Result<Self, LimitError> {
        let mut limits = Self([None; FIELDS.len()]);
        for (field, raw) in overrides {
            let spec = specs(engine)
                .iter()
                .find(|spec| spec.field == field)
                .ok_or(LimitError::Unsupported(field))?;
            let index = FIELDS
                .iter()
                .position(|entry| *entry == field)
                .ok_or(LimitError::Unsupported(field))?;
            if limits.0[index].is_some() {
                return Err(LimitError::Duplicate(field));
            }
            limits.0[index] = Some(spec.parse(raw).ok_or(LimitError::Invalid(field))?);
        }
        Ok(limits)
    }

    pub fn overrides(&self) -> impl Iterator<Item = (Field, u16)> + '_ {
        FIELDS
            .into_iter()
            .zip(self.0)
            .filter_map(|(field, value)| value.map(|value| (field, value)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptors_have_unique_keys_and_bounded_defaults() {
        for engine in Engine::ALL {
            let descriptors = specs(engine);
            for (index, spec) in descriptors.iter().enumerate() {
                assert!(
                    descriptors[..index]
                        .iter()
                        .all(|other| other.field != spec.field)
                );
                assert_eq!(spec.parse(&spec.default.to_string()), Some(spec.default));
                assert_eq!(spec.parse(&spec.min.to_string()), Some(spec.min));
                assert_eq!(spec.parse(&spec.max.to_string()), Some(spec.max));
                assert_eq!(spec.parse(&(spec.max + 1).to_string()), None);
                for raw in ["+5", "-5", "1.5", "1e2", " 5", "65536"] {
                    assert_eq!(spec.parse(raw), None);
                }
            }
        }
    }

    #[test]
    fn rejects_repeated_keys_and_unsupported_options() {
        assert_eq!(
            DriverLimits::parse(
                Engine::Postgres,
                [(Field::Timeout, "10"), (Field::Timeout, "010")]
            ),
            Err(LimitError::Duplicate(Field::Timeout)),
        );
        assert_eq!(
            DriverLimits::parse(Engine::Sqlite, [(Field::Timeout, "10")]),
            Err(LimitError::Unsupported(Field::Timeout)),
        );
        assert_eq!(
            DriverLimits::parse(Engine::Postgres, [(Field::Timeout, "0")]),
            Err(LimitError::Invalid(Field::Timeout)),
        );
    }
}
