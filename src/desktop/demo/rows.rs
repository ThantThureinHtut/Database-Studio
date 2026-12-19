use super::super::profile::Engine;
use super::{
    Action, MAX_COLUMNS, MONGO_ROWS, confirmation_matches, fixture, identifier,
    query::{Cell, Column, Page, Results},
    relational,
    structure::{ColumnSnapshot, FieldDraft, Target},
};

#[path = "rows/history.rs"]
pub(crate) mod history;
use history::History;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_STORE_ID: AtomicU64 = AtomicU64::new(1);

const MAX_ROWS: usize = 64;
const MAX_STAGED: usize = 32;
pub const VALUE_BYTES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub slot: usize,
    pub values: Vec<String>,
    pub version: u64,
}

impl Record {
    pub fn id(&self) -> &str {
        &self.values[0]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Insert,
    Update,
    Delete,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Insert => "Add",
            Self::Update => "Edit",
            Self::Delete => "Delete",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub before: Option<Record>,
    pub after: Option<Record>,
}

impl Change {
    fn install(&self, records: &mut Vec<Record>) {
        match (&self.before, &self.after) {
            (None, Some(record)) => records.push(record.clone()),
            (Some(before), Some(record)) => {
                let current = records
                    .iter_mut()
                    .find(|row| row.slot == before.slot)
                    .expect("validated row");
                *current = record.clone();
                current.version += 1;
            }
            (Some(before), None) => records.retain(|record| record.slot != before.slot),
            _ => unreachable!("validated change"),
        }
    }

    pub fn kind(&self) -> Kind {
        match (&self.before, &self.after) {
            (None, Some(_)) => Kind::Insert,
            (Some(_), Some(_)) => Kind::Update,
            (Some(_), None) => Kind::Delete,
            _ => unreachable!("A staged change always has one side"),
        }
    }

    fn record(&self) -> &Record {
        self.before
            .as_ref()
            .or(self.after.as_ref())
            .expect("staged record")
    }

    pub fn id(&self) -> &str {
        self.record().id()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Issue {
    Denied,
    Missing,
    Stale,
    Duplicate,
    Invalid,
    Required,
    SavedDraft,
    Limit,
    Empty,
    Unreconciled,
    ColumnValues,
}

impl Issue {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Denied => {
                "This connection is read-only or the sample object is outside its scope."
            }
            Self::Missing => "This record is unavailable. Return to the grid.",
            Self::Stale => {
                "The draft is stale. Discard staged changes and start from the current grid."
            }
            Self::Duplicate => "That record ID is already in use.",
            Self::SavedDraft => {
                "This row has a saved draft. Open Saved row changes in Table history."
            }
            Self::Required => "Fill in all required fields before staging the row.",
            Self::Invalid => "Enter a valid ID and values for this record.",
            Self::Limit => "The demo has reached its limit for rows or staged changes.",
            Self::Empty => "There are no staged changes.",
            Self::Unreconciled => "Reload the sample rows to reconcile the unknown outcome first.",
            Self::ColumnValues => "Existing values do not fit the new type or Allow nulls setting.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scenario {
    Normal,
    Stale,
    Conflict,
    Unknown,
}

impl Scenario {
    pub const ALL: [Self; 4] = [Self::Normal, Self::Stale, Self::Conflict, Self::Unknown];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Stale => "Stale snapshot",
            Self::Conflict => "Concurrent change",
            Self::Unknown => "Lost reply",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Applied(usize),
    Denied,
    Stale,
    Conflict { id: String, current: Option<Record> },
    Unknown,
    Confirmation,
    Used,
}

pub struct Plan {
    target: Target,
    changes: Vec<Change>,
    generation: u64,
    store_id: u64,
    claimed: bool,
}

impl Plan {
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn contains_delete(&self) -> bool {
        self.changes
            .iter()
            .any(|change| change.kind() == Kind::Delete)
    }
}

struct Uncertain {
    target: Target,
    rows: Vec<Record>,
}

pub struct Rows {
    store_id: u64,
    engine: Engine,
    records: Vec<Record>,
    columns: Vec<Column>,
    required: Vec<bool>,
    checked_types: Vec<bool>,
    custom: bool,
    staged: Vec<Change>,
    history: History,
    generation: u64,
    next_slot: usize,
    stale: bool,
    uncertain: Option<Uncertain>,
    reconciled: bool,
}

#[derive(Clone, Copy)]
pub enum ColumnEdit {
    Rename(usize),
    Delete(usize),
}

impl Rows {
    pub fn new(engine: Engine) -> Self {
        let values: Vec<Vec<String>> = if engine == Engine::Mongo {
            MONGO_ROWS
                .iter()
                .map(|&(id, name, active)| vec![id.into(), name.into(), active.to_string()])
                .collect()
        } else {
            fixture(engine)
                .rows
                .iter()
                .map(|row| row.iter().map(|value| (*value).into()).collect())
                .collect()
        };
        let records: Vec<_> = values
            .into_iter()
            .enumerate()
            .map(|(slot, values)| Record {
                slot,
                values,
                version: 1,
            })
            .collect();
        Self {
            store_id: NEXT_STORE_ID.fetch_add(1, Ordering::Relaxed),
            engine,
            next_slot: records.len(),
            records,
            columns: Results::object(engine).columns(),
            required: vec![true; fixture(engine).headers.len()],
            checked_types: vec![false; fixture(engine).headers.len()],
            custom: false,
            staged: Vec::new(),
            history: History::default(),
            generation: 0,
            stale: false,
            uncertain: None,
            reconciled: false,
        }
    }

    pub fn empty_table(engine: Engine, fields: &[super::structure::FieldDraft]) -> Self {
        let mut table = Self::new(engine);
        table.custom = true;
        table.records.clear();
        table.next_slot = 0;
        table.columns = fields
            .iter()
            .map(|field| Column {
                name: field.name.clone().into(),
                data_type: field.kind,
                width: 184.,
            })
            .collect();
        table.required = fields.iter().map(|field| field.required).collect();
        table.checked_types = vec![false; fields.len()];
        table.required[0] = true;
        table
    }

    pub fn required(&self, column: usize) -> bool {
        self.required[column]
    }

    pub fn column_snapshot(&self) -> ColumnSnapshot {
        ColumnSnapshot {
            store_id: self.store_id,
            generation: self.generation,
            row_count: self.records.len(),
            missing: (0..self.columns.len())
                .map(|index| {
                    self.records
                        .iter()
                        .any(|row| row.values[index].trim().is_empty())
                })
                .collect(),
            fields: self
                .columns
                .iter()
                .zip(&self.required)
                .map(|(column, required)| FieldDraft {
                    name: column.name.to_string(),
                    kind: column.data_type,
                    required: *required,
                })
                .collect(),
        }
    }

    pub fn apply_column_edits(
        &mut self,
        target: &Target,
        plan: &super::structure::Plan,
    ) -> Result<(), Issue> {
        if target.engine != self.engine
            || !relational(self.engine)
            || !target.permits(Action::AddField)
            || !plan.matches_target(target)
        {
            return Err(Issue::Denied);
        }
        self.available()?;
        let (original, fields) = plan.column_edits().ok_or(Issue::Invalid)?;
        if !self.staged.is_empty() || self.column_snapshot() != *original {
            return Err(Issue::Stale);
        }
        for (index, (before, after)) in original.fields.iter().zip(fields).enumerate() {
            if (before.kind != after.kind || before.required != after.required)
                && self.records.iter().any(|record| {
                    let value = &record.values[index];
                    if value.trim().is_empty() {
                        after.required && plan.fill_value(index).is_none()
                    } else {
                        before.kind != after.kind
                            && !fits_column_type(self.engine, value, after.kind)
                    }
                })
            {
                return Err(Issue::ColumnValues);
            }
        }
        let previous = history::Frame::capture(self);
        for (index, field) in fields.iter().enumerate() {
            if let Some(column) = self.columns.get_mut(index) {
                self.checked_types[index] |= column.data_type != field.kind;
                column.name = field.name.clone().into();
                column.data_type = field.kind;
                self.required[index] = field.required;
            } else {
                self.columns.push(Column {
                    name: field.name.clone().into(),
                    data_type: field.kind,
                    width: 184.,
                });
                self.required.push(field.required);
                self.checked_types.push(true);
            }
        }
        for record in &mut self.records {
            record.values.resize(fields.len(), String::new());
            for (index, value) in record.values.iter_mut().enumerate() {
                if value.trim().is_empty()
                    && let Some(fill) = plan.fill_value(index)
                {
                    *value = fill.to_owned();
                }
            }
        }
        self.history.record(previous, false);
        self.generation += 1;
        Ok(())
    }

    pub fn add_columns(
        &mut self,
        target: &Target,
        fields: &[super::structure::FieldDraft],
    ) -> Result<(), Issue> {
        if target.engine != self.engine
            || !relational(self.engine)
            || !target.permits(Action::AddField)
        {
            return Err(Issue::Denied);
        }
        self.available()?;
        if !self.staged.is_empty() {
            return Err(Issue::Stale);
        }
        if self.columns.len() + fields.len() > MAX_COLUMNS {
            return Err(Issue::Limit);
        }
        if fields.iter().any(|field| {
            self.columns
                .iter()
                .any(|column| column.name.eq_ignore_ascii_case(&field.name))
        }) || fields.iter().enumerate().any(|(index, field)| {
            fields[..index]
                .iter()
                .any(|prior| prior.name.eq_ignore_ascii_case(&field.name))
        }) {
            return Err(Issue::Duplicate);
        }
        if fields.is_empty()
            || fields.iter().any(|field| {
                field.required
                    || !identifier(&field.name.to_ascii_lowercase())
                    || !super::object_types(self.engine).contains(&field.kind)
            })
        {
            return Err(Issue::Invalid);
        }
        let previous = history::Frame::capture(self);
        self.columns.extend(fields.iter().map(|field| Column {
            name: field.name.clone().into(),
            data_type: field.kind,
            width: 184.,
        }));
        self.required.resize(self.columns.len(), false);
        self.checked_types.resize(self.columns.len(), false);
        for record in &mut self.records {
            record.values.resize(self.columns.len(), String::new());
        }
        self.history.record(previous, false);
        self.generation += 1;
        Ok(())
    }

    pub fn labels(&self) -> Vec<&str> {
        if self.engine == Engine::Mongo {
            vec!["_id", "Name", "Active (true or false)"]
        } else {
            self.columns
                .iter()
                .map(|column| column.name.as_ref())
                .collect()
        }
    }

    pub fn columns(&self) -> Vec<Column> {
        self.columns.clone()
    }

    pub fn edit_column(
        &mut self,
        target: &Target,
        edit: ColumnEdit,
        name: &str,
    ) -> Result<(), Issue> {
        if target.engine != self.engine
            || !relational(self.engine)
            || !target.permits(Action::AddField)
        {
            return Err(Issue::Denied);
        }
        self.available()?;
        if !self.staged.is_empty() {
            return Err(Issue::Stale);
        }
        let previous = history::Frame::capture(self);
        if !matches!(edit, ColumnEdit::Delete(_)) {
            if !identifier(name) {
                return Err(Issue::Invalid);
            }
            let existing = self
                .columns
                .iter()
                .position(|column| column.name.eq_ignore_ascii_case(name));
            if let Some(index) = existing
                && !matches!(edit, ColumnEdit::Rename(old) if old == index)
            {
                return Err(Issue::Duplicate);
            }
        }
        match edit {
            ColumnEdit::Rename(index) => {
                let column = self.columns.get_mut(index).ok_or(Issue::Missing)?;
                if column.name == name {
                    return Ok(());
                }
                column.name = name.to_owned().into();
            }
            ColumnEdit::Delete(index) => {
                if index == 0 {
                    return Err(Issue::Denied);
                }
                if index >= self.columns.len() {
                    return Err(Issue::Missing);
                }
                self.columns.remove(index);
                self.required.remove(index);
                self.checked_types.remove(index);
                for record in &mut self.records {
                    record.values.remove(index);
                }
            }
        }
        self.history.record(previous, false);
        self.generation += 1;
        Ok(())
    }

    #[cfg(test)]
    pub fn inline_record(
        &self,
        target: &Target,
        slot: usize,
        column: usize,
    ) -> Result<Record, Issue> {
        self.check_inline(target, slot, column)?;
        self.draft(slot)
            .map(|(_, visible)| visible)
            .filter(|row| column < row.values.len())
            .cloned()
            .ok_or(Issue::Missing)
    }

    fn check_inline(&self, target: &Target, slot: usize, column: usize) -> Result<(), Issue> {
        if target.engine != self.engine
            || !relational(self.engine)
            || !target.permits(Action::Edit(slot))
            || column == 0
        {
            return Err(Issue::Denied);
        }
        self.available()
    }

    pub(crate) fn editable_committed_row(&self, slot: usize) -> Result<&Record, Issue> {
        self.available()?;
        if self
            .staged
            .iter()
            .any(|change| change.record().slot == slot)
        {
            return Err(Issue::SavedDraft);
        }
        self.current(slot).ok_or(Issue::Missing)
    }

    pub(crate) fn committed_inline_record(
        &self,
        target: &Target,
        slot: usize,
        column: usize,
    ) -> Result<Record, Issue> {
        self.check_inline(target, slot, column)?;
        let row = self.editable_committed_row(slot)?;
        if column >= row.values.len() {
            return Err(Issue::Missing);
        }
        Ok(row.clone())
    }

    pub(crate) fn commit_inline(
        &mut self,
        target: &Target,
        original: &Record,
        column: usize,
        value: String,
    ) -> Result<(), Issue> {
        let mut edited = self.committed_inline_record(target, original.slot, column)?;
        if &edited != original {
            return Err(Issue::Stale);
        }
        edited.values[column] = value;
        self.commit_row(
            target,
            Action::Edit(original.slot),
            Some(original),
            edited.values,
        )
    }

    // The offline table uses a reviewed one-row operation. This path never consumes
    // saved drafts from the old batch workflow or dispatches work to a database.
    pub(crate) fn commit_row(
        &mut self,
        target: &Target,
        action: Action,
        original: Option<&Record>,
        values: Vec<String>,
    ) -> Result<(), Issue> {
        if target.engine != self.engine || !relational(self.engine) || !target.permits(action) {
            return Err(Issue::Denied);
        }
        self.available()?;
        let change = match action {
            Action::Add => {
                self.validate_insert(&values, false)?;
                let pending_inserts = self
                    .staged
                    .iter()
                    .filter(|change| change.before.is_none())
                    .count();
                if self.records.len() + pending_inserts >= MAX_ROWS {
                    return Err(Issue::Limit);
                }
                Change {
                    before: None,
                    after: Some(Record {
                        slot: self.next_slot,
                        values,
                        version: 1,
                    }),
                }
            }
            Action::Edit(slot) | Action::Delete(slot) => {
                let before = original
                    .filter(|row| row.slot == slot)
                    .ok_or(Issue::Missing)?;
                if self.editable_committed_row(slot)? != before {
                    return Err(Issue::Stale);
                }
                let after = if matches!(action, Action::Edit(_)) {
                    self.validate(&values)?;
                    if values[0] != before.id() {
                        return Err(Issue::Invalid);
                    }
                    if before.values == values {
                        return Ok(());
                    }
                    Some(Record {
                        slot,
                        values,
                        version: before.version,
                    })
                } else {
                    None
                };
                Change {
                    before: Some(before.clone()),
                    after,
                }
            }
            _ => return Err(Issue::Denied),
        };
        let previous = history::Frame::capture(self);
        if change.before.is_none() {
            self.next_slot += 1;
        }
        change.install(&mut self.records);
        self.history.record(previous, false);
        self.generation += 1;
        self.reconciled = false;
        Ok(())
    }

    #[cfg(test)]
    pub fn apply_inline(
        &mut self,
        target: &Target,
        original: &Record,
        column: usize,
        value: String,
    ) -> Result<(), Issue> {
        let mut edited = self.inline_record(target, original.slot, column)?;
        if &edited != original {
            return Err(Issue::Stale);
        }
        if edited.values[column] == value {
            return Ok(());
        }
        edited.values[column] = value;
        let base = self.draft(original.slot).ok_or(Issue::Missing)?.0.clone();
        self.stage(
            target,
            Action::Edit(original.slot),
            Some(base),
            edited.values,
        )
    }

    pub fn draft(&self, slot: usize) -> Option<(&Record, &Record)> {
        let staged = self
            .staged
            .iter()
            .find(|change| change.record().slot == slot);
        if let Some(change) = staged {
            return Some((change.record(), change.after.as_ref()?));
        }
        let record = self.current(slot)?;
        Some((record, record))
    }

    pub fn current(&self, slot: usize) -> Option<&Record> {
        self.records.iter().find(|record| record.slot == slot)
    }

    pub fn count(&self) -> usize {
        self.staged.len()
    }

    pub fn is_uncertain(&self) -> bool {
        self.uncertain.is_some()
    }

    pub fn is_reconciled(&self) -> bool {
        self.reconciled
    }

    pub fn is_stale(&self) -> bool {
        self.stale
    }

    pub fn invalidate_drafts(&mut self) {
        if !self.staged.is_empty() {
            self.stale = true;
            self.generation += 1;
        }
    }

    pub fn discard(&mut self) {
        if self.is_uncertain() {
            return;
        }
        if !self.staged.is_empty() && !self.stale && relational(self.engine) {
            self.history.record(history::Frame::capture(self), true);
        }
        self.clear_draft();
    }

    fn clear_draft(&mut self) {
        self.staged.clear();
        self.stale = false;
        self.generation += 1;
    }

    pub fn can_reconcile(&self, target: &Target) -> bool {
        self.uncertain
            .as_ref()
            .is_some_and(|review| target.can_read_same_object(&review.target))
    }

    pub fn reconcile(&mut self, target: &Target) {
        if self.can_reconcile(target)
            && let Some(uncertain) = self.uncertain.take()
        {
            self.records = uncertain.rows;
            self.history.clear_recent();
            self.clear_draft();
            self.reconciled = true;
        }
    }

    pub fn stage(
        &mut self,
        target: &Target,
        action: Action,
        original: Option<Record>,
        values: Vec<String>,
    ) -> Result<(), Issue> {
        if !target.permits(action) || target.engine != self.engine {
            return Err(Issue::Denied);
        }
        self.available()?;
        let previous = relational(self.engine).then(|| history::Frame::capture(self));
        match action {
            Action::Add => {
                self.validate_insert(&values, false)?;
                if self.records.len()
                    + self
                        .staged
                        .iter()
                        .filter(|c| c.kind() == Kind::Insert)
                        .count()
                    >= MAX_ROWS
                {
                    return Err(Issue::Limit);
                }
                let slot = self.next_slot;
                self.replace(
                    slot,
                    Some(Change {
                        before: None,
                        after: Some(Record {
                            slot,
                            values,
                            version: 1,
                        }),
                    }),
                )?;
                self.next_slot += 1;
            }
            Action::Edit(slot) | Action::Delete(slot) => {
                let original = original
                    .filter(|original| original.slot == slot)
                    .ok_or(Issue::Missing)?;
                let staged = self
                    .staged
                    .iter()
                    .find(|change| change.record().slot == slot);
                let inserted = staged.is_some_and(|change| change.kind() == Kind::Insert);
                let expected = if inserted {
                    staged.map(Change::record)
                } else {
                    self.current(slot)
                };
                if expected != Some(&original) {
                    return Err(Issue::Stale);
                }
                let deleting = matches!(action, Action::Delete(_));
                let change = if deleting && inserted
                    || !deleting && !inserted && original.values == values
                {
                    None
                } else {
                    let after = if deleting {
                        None
                    } else {
                        self.validate(&values)?;
                        if original.id() != values[0]
                            || self.engine == Engine::Redis && values[1] != original.values[1]
                        {
                            return Err(Issue::Invalid);
                        }
                        Some(Record {
                            slot,
                            values,
                            version: original.version,
                        })
                    };
                    Some(Change {
                        before: (!inserted).then_some(original),
                        after,
                    })
                };
                self.replace(slot, change)?;
            }
            _ => return Err(Issue::Denied),
        }
        if let Some(previous) = previous
            && self.staged != previous.staged
        {
            self.history.record(previous, true);
        }
        self.reconciled = false;
        Ok(())
    }

    pub fn can_stage(&self) -> bool {
        self.available().is_ok()
    }

    fn available(&self) -> Result<(), Issue> {
        if self.is_uncertain() {
            Err(Issue::Unreconciled)
        } else if self.stale {
            Err(Issue::Stale)
        } else {
            Ok(())
        }
    }

    fn replace(&mut self, slot: usize, change: Option<Change>) -> Result<(), Issue> {
        if let Some(index) = self
            .staged
            .iter()
            .position(|existing| existing.record().slot == slot)
        {
            if let Some(change) = change {
                self.staged[index] = change;
            } else {
                self.staged.remove(index);
            }
        } else if let Some(change) = change {
            if self.staged.len() == MAX_STAGED {
                return Err(Issue::Limit);
            }
            self.staged.push(change);
        }
        self.generation += 1;
        Ok(())
    }

    pub(crate) fn validate_insert(
        &self,
        values: &[String],
        allow_blank: bool,
    ) -> Result<(), Issue> {
        // Check entered values first so a missing field does not mask an invalid one.
        self.validate_values(values, relational(self.engine))?;
        if self.records.iter().any(|record| record.id() == values[0])
            || self.staged.iter().any(|change| change.id() == values[0])
        {
            return Err(Issue::Duplicate);
        }
        if !allow_blank
            && relational(self.engine)
            && values
                .iter()
                .zip(&self.required)
                .any(|(value, required)| *required && value.trim().is_empty())
        {
            return Err(Issue::Required);
        }
        Ok(())
    }

    fn validate(&self, values: &[String]) -> Result<(), Issue> {
        self.validate_values(values, false)
    }

    fn validate_values(&self, values: &[String], allow_blank: bool) -> Result<(), Issue> {
        let valid_shape = values.len()
            == if self.engine == Engine::Mongo {
                3
            } else {
                self.columns.len()
            }
            && values
                .iter()
                .all(|value| value.len() <= VALUE_BYTES && !value.chars().any(char::is_control));
        if !valid_shape {
            return Err(Issue::Invalid);
        }
        let id = &values[0];
        let valid = match self.engine {
            Engine::Mongo => {
                !id.is_empty()
                    && !values[1].trim().is_empty()
                    && matches!(values[2].as_str(), "true" | "false")
            }
            Engine::Redis => id.starts_with("demo:") && values[1] == "String",
            _ => {
                let key = if self.custom || id.trim().is_empty() {
                    allow_blank || !id.trim().is_empty()
                } else {
                    id.parse::<i32>()
                        .is_ok_and(|number| number > 0 && number.to_string() == *id)
                };
                key && self.validate_columns(values, allow_blank)
            }
        };
        if valid { Ok(()) } else { Err(Issue::Invalid) }
    }

    fn validate_columns(&self, values: &[String], allow_blank: bool) -> bool {
        values
            .iter()
            .zip(&self.columns)
            .zip(&self.required)
            .zip(&self.checked_types)
            .all(|(((value, column), required), checked)| {
                if value.trim().is_empty() {
                    return allow_blank || !required;
                }
                if *checked {
                    return fits_column_type(self.engine, value, column.data_type);
                }
                if !self.custom {
                    return true;
                }
                match column.data_type {
                    "INT" | "INTEGER" | "BIGINT" => value.parse::<i64>().is_ok(),
                    "BOOLEAN" | "BIT" => matches!(value.as_str(), "true" | "false" | "0" | "1"),
                    "REAL" | "DOUBLE" | "DECIMAL" | "NUMERIC" | "FLOAT" => {
                        value.parse::<f64>().is_ok_and(f64::is_finite)
                    }
                    _ => true,
                }
            })
    }

    pub fn plan(&self, target: Target) -> Result<Plan, Issue> {
        if target.engine != self.engine || !target.permits(Action::ReviewRows) {
            return Err(Issue::Denied);
        }
        self.available()?;
        if self.staged.is_empty() {
            return Err(Issue::Empty);
        }
        Ok(Plan {
            target,
            changes: self.staged.clone(),
            generation: self.generation,
            store_id: self.store_id,
            claimed: false,
        })
    }

    pub fn simulate(
        &mut self,
        plan: &mut Plan,
        target: &Target,
        current_review: bool,
        confirmation: &str,
        scenario: Scenario,
    ) -> Outcome {
        if plan.claimed {
            return Outcome::Used;
        }
        if !target.permits(Action::ReviewRows) {
            return Outcome::Denied;
        }
        if !current_review
            || *target != plan.target
            || plan.store_id != self.store_id
            || plan.generation != self.generation
            || self.available().is_err()
        {
            return Outcome::Stale;
        }
        if plan.contains_delete() && !confirmation_matches(plan.target.object(), confirmation) {
            return Outcome::Confirmation;
        }
        plan.claimed = true;
        if scenario == Scenario::Stale {
            self.invalidate_drafts();
            return Outcome::Stale;
        }
        if scenario == Scenario::Conflict {
            self.concurrent_demo_change(&plan.changes[0]);
        }

        // Check the entire batch against one sample snapshot before applying any of it.
        // A live path must use the policy permit, adapter-certified conditional writes,
        // match counts and settlement contract in docs/data-integrity.md.
        for change in &plan.changes {
            let current = self
                .records
                .iter()
                .find(|record| record.id() == change.id());
            if current != change.before.as_ref() {
                let current = current.cloned();
                self.invalidate_drafts();
                return Outcome::Conflict {
                    id: change.id().to_owned(),
                    current,
                };
            }
        }
        let mut next = self.records.clone();
        for change in &plan.changes {
            change.install(&mut next);
        }

        if scenario == Scenario::Unknown {
            self.uncertain = Some(Uncertain {
                target: target.clone(),
                rows: next,
            });
            self.generation += 1;
            return Outcome::Unknown;
        }
        if relational(self.engine) {
            let mut previous = history::Frame::capture(self);
            previous.staged.clear();
            self.history.record_applied(previous);
        }
        self.records = next;
        self.clear_draft();
        Outcome::Applied(plan.changes.len())
    }

    fn concurrent_demo_change(&mut self, change: &Change) {
        self.history.clear_recent();
        // This represents a separate actor on the same synthetic object.
        let value_index = if self.engine == Engine::Redis { 2 } else { 1 };
        let replace_value =
            !self.custom && !self.checked_types.get(value_index).copied().unwrap_or(true);
        if let Some(row) = self.records.iter_mut().find(|row| row.id() == change.id()) {
            if replace_value {
                row.values[value_index] = "Changed by another demo session".into();
            }
            row.version += 1;
        } else if let Some(after) = &change.after {
            let mut row = after.clone();
            if replace_value {
                row.values[value_index] = "Added by another demo session".into();
            }
            row.slot = self.next_slot;
            self.next_slot += 1;
            self.records.push(row);
        }
    }

    pub fn snapshot(&self) -> Vec<Vec<Cell>> {
        self.records
            .iter()
            .map(|record| self.cells(record))
            .collect()
    }

    pub(crate) fn committed_grid(&self) -> (Page, Vec<(usize, Option<Kind>)>) {
        let page = Page::from_rows(0, self.snapshot());
        let markers = self.records.iter().map(|row| (row.slot, None)).collect();
        (page, markers)
    }

    pub fn grid(&self) -> (Page, Vec<(usize, Option<Kind>)>) {
        let mut rows = Vec::new();
        let mut markers = Vec::new();
        for record in &self.records {
            let staged = self
                .staged
                .iter()
                .find(|change| change.record().slot == record.slot);
            let visible = staged
                .and_then(|change| change.after.as_ref())
                .unwrap_or(record);
            rows.push(self.cells(visible).into());
            markers.push((record.slot, staged.map(Change::kind)));
        }
        for change in self
            .staged
            .iter()
            .filter(|change| change.kind() == Kind::Insert)
        {
            rows.push(self.cells(change.record()).into());
            markers.push((change.record().slot, Some(Kind::Insert)));
        }
        (Page { start: 0, rows }, markers)
    }

    fn cells(&self, record: &Record) -> Vec<Cell> {
        let values = &record.values;
        if self.engine == Engine::Mongo {
            let escape = |value: &str| value.replace('\\', "\\\\").replace('"', "\\\"");
            let doc = format!(
                "{{ \"_id\": \"{}\", \"name\": \"{}\", \"active\": {} }}",
                escape(&values[0]),
                escape(&values[1]),
                values[2]
            );
            vec![Some(values[0].clone().into()), Some(doc.into())]
        } else {
            values
                .iter()
                .map(|value| Some(value.clone().into()))
                .collect()
        }
    }
}

pub(super) fn fits_column_type(engine: Engine, value: &str, kind: &str) -> bool {
    match kind {
        "TEXT" => true,
        "BIGINT" => value.parse::<i64>().is_ok(),
        "INTEGER" if engine == Engine::Sqlite => value.parse::<i64>().is_ok(),
        "INT" | "INTEGER" => value.parse::<i32>().is_ok(),
        "BOOLEAN" | "BIT" => matches!(value, "true" | "false" | "0" | "1"),
        "REAL" | "NUMERIC" => value.parse::<f64>().is_ok_and(f64::is_finite),
        "JSON" | "JSONB" => serde_json::from_str::<serde_json::Value>(value).is_ok(),
        "UUID" | "UNIQUEIDENTIFIER" => {
            value.len() == 36
                && value.bytes().enumerate().all(|(index, byte)| {
                    if matches!(index, 8 | 13 | 18 | 23) {
                        byte == b'-'
                    } else {
                        byte.is_ascii_hexdigit()
                    }
                })
        }
        "DATE" => valid_column_date(value),
        "DATETIME" | "DATETIME2" | "TIMESTAMPTZ" => valid_column_timestamp(value, kind),
        "BLOB" => {
            value.len().is_multiple_of(2) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
        }
        _ => {
            let Some((base, size)) = kind.strip_suffix(')').and_then(|kind| kind.split_once('('))
            else {
                return false;
            };
            let Ok(size) = size.parse::<usize>() else {
                return false;
            };
            match base {
                "NVARCHAR" => value.encode_utf16().count() <= size,
                "VARCHAR" => {
                    (engine != Engine::SqlServer || value.is_ascii()) && value.len() <= size
                }
                _ => false,
            }
        }
    }
}

fn valid_column_date(value: &str) -> bool {
    if !value.is_ascii() || value.len() != 10 || &value[4..5] != "-" || &value[7..8] != "-" {
        return false;
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        value[..4].parse::<u16>(),
        value[5..7].parse::<u8>(),
        value[8..].parse::<u8>(),
    ) else {
        return false;
    };
    if !value
        .bytes()
        .enumerate()
        .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
    {
        return false;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    year > 0 && (1..=days).contains(&day)
}

fn valid_column_timestamp(value: &str, kind: &str) -> bool {
    let Some((date, tail)) = value.split_at_checked(10) else {
        return false;
    };
    let Some(clock) = tail.strip_prefix(['T', ' ']) else {
        return false;
    };
    if !valid_column_date(date) || (kind == "DATETIME" && date < "1753-01-01") {
        return false;
    }
    let clock = if kind == "TIMESTAMPTZ" {
        if let Some(clock) = clock.strip_suffix('Z') {
            clock
        } else {
            let Some(offset) = clock.find(['+', '-']) else {
                return false;
            };
            let (clock, zone) = clock.split_at(offset);
            let Some((hours, minutes)) = zone[1..].split_once(':') else {
                return false;
            };
            if !valid_time_part(hours, 14) || !valid_time_part(minutes, 59) {
                return false;
            }
            clock
        }
    } else {
        clock
    };
    let (time, fraction) = clock.split_once('.').unwrap_or((clock, ""));
    let mut parts = time.split(':');
    [23, 59, 59]
        .into_iter()
        .all(|max| parts.next().is_some_and(|part| valid_time_part(part, max)))
        && parts.next().is_none()
        && (!clock.contains('.')
            || (!fraction.is_empty()
                && fraction.len() <= if kind == "DATETIME" { 3 } else { 7 }
                && fraction.bytes().all(|byte| byte.is_ascii_digit())))
}

fn valid_time_part(part: &str, max: u8) -> bool {
    part.len() == 2
        && part.bytes().all(|byte| byte.is_ascii_digit())
        && part.parse::<u8>().is_ok_and(|number| number <= max)
}

#[cfg(test)]
mod tests {
    use super::super::super::profile::{Environment, Field, ProfileDraft};
    use super::super::structure::{Draft, Error, ReviewRevision};
    use super::*;

    fn setup() -> (ProfileDraft, Target, Rows) {
        let profile = ProfileDraft::default();
        let target = Target::from_profile(&profile);
        let rows = Rows::new(profile.engine);
        (profile, target, rows)
    }

    fn sql_server_table() -> (Target, Rows) {
        let mut profile = ProfileDraft::default();
        profile.select_engine(Engine::SqlServer);
        (Target::from_profile(&profile), Rows::new(profile.engine))
    }

    #[test]
    fn reviewed_column_edits_and_additions_preserve_rows_and_have_one_undo_step() {
        let (target, mut rows) = sql_server_table();
        let original = rows.column_snapshot();
        let records = rows.records.clone();
        let mut fields = original.fields.clone();
        fields[1].name = "display_name".into();
        fields[1].kind = "NVARCHAR(50)";
        fields[2].required = false;
        fields.push(FieldDraft {
            name: "note".into(),
            kind: "NVARCHAR(200)",
            required: false,
        });
        let plan = Draft::EditColumns {
            fill: Vec::new(),
            original: original.clone(),
            fields: fields.clone(),
        }
        .prepare(&target)
        .unwrap();
        assert_eq!(rows.column_snapshot(), original);
        assert!(plan.text().contains(
            "Change [name] NVARCHAR(255) NOT NULL → [display_name] NVARCHAR(50) NOT NULL"
        ));
        rows.apply_column_edits(&target, &plan).unwrap();
        assert_eq!(rows.column_snapshot().fields, fields);
        assert_eq!(rows.columns().len(), 4);
        for (before, after) in records.iter().zip(&rows.records) {
            assert_eq!(before.slot, after.slot);
            assert_eq!(before.version, after.version);
            assert_eq!(after.values[..before.values.len()], before.values);
            assert!(after.values.last().unwrap().is_empty());
        }
        assert_eq!(rows.apply_column_edits(&target, &plan), Err(Issue::Stale));
        let saved = serde_json::to_string(&rows.saved().unwrap()).unwrap();
        let mut rows =
            Rows::from_saved(target.clone(), serde_json::from_str(&saved).unwrap(), false).unwrap();
        let row = rows.current(0).unwrap().clone();
        assert_eq!(
            rows.commit_inline(&target, &row, 1, "x".repeat(51)),
            Err(Issue::Invalid)
        );
        rows.step_history(&target, false).unwrap();
        assert_eq!(rows.column_snapshot().fields, original.fields);
        assert_eq!(rows.records, records);
        rows.step_history(&target, true).unwrap();
        assert_eq!(rows.column_snapshot().fields, fields);
    }

    #[test]
    fn schema_review_rejects_incompatible_values_and_a_stale_or_different_store() {
        let (target, mut rows) = sql_server_table();
        let original = rows.column_snapshot();
        let mut fields = original.fields.clone();
        fields[1].kind = "INT";
        fields[2].name = "contact".into();
        let plan = Draft::EditColumns {
            fill: Vec::new(),
            original: original.clone(),
            fields,
        }
        .prepare(&target)
        .unwrap();
        let records = rows.records.clone();
        assert_eq!(
            rows.apply_column_edits(&target, &plan),
            Err(Issue::ColumnValues)
        );
        assert_eq!(rows.column_snapshot(), original);
        assert_eq!(rows.records, records);
        assert_eq!(
            Rows::new(Engine::SqlServer).apply_column_edits(&target, &plan),
            Err(Issue::Stale)
        );
        let row = rows.current(0).unwrap().clone();
        rows.commit_inline(&target, &row, 1, "Changed while reviewing".into())
            .unwrap();
        assert_eq!(rows.apply_column_edits(&target, &plan), Err(Issue::Stale));
    }

    #[test]
    fn column_plans_keep_the_row_id_and_reject_duplicate_names_and_required_new_columns() {
        let (target, rows) = sql_server_table();
        let original = rows.column_snapshot();
        let prepare = |fields| {
            Draft::EditColumns {
                fill: Vec::new(),
                original: original.clone(),
                fields,
            }
            .prepare(&target)
        };
        let mut fields = original.fields.clone();
        fields[0].kind = "BIT";
        assert_eq!(prepare(fields).unwrap_err(), Error::IdentityColumn);
        let mut fields = original.fields.clone();
        fields[1].name = original.fields[2].name.to_ascii_uppercase();
        assert!(matches!(prepare(fields), Err(Error::Duplicate(_))));
        let mut fields = original.fields.clone();
        fields.push(FieldDraft {
            name: "required_note".into(),
            kind: "NVARCHAR(50)",
            required: true,
        });
        assert_eq!(prepare(fields).unwrap_err(), Error::ColumnFill);
        assert_eq!(
            prepare(original.fields.clone()).unwrap_err(),
            Error::NoColumnChanges
        );
    }

    #[test]
    fn required_columns_fill_existing_rows_in_the_same_undo_step() {
        let (target, mut rows) = sql_server_table();
        let original = rows.column_snapshot();
        let mut fields = original.fields.clone();
        let index = fields.len();
        fields.push(FieldDraft {
            name: "phone".into(),
            kind: "NVARCHAR(50)",
            required: true,
        });
        let mut fill = vec![None; index];
        fill.push(Some("555-0100".into()));
        let plan = Draft::EditColumns {
            original: original.clone(),
            fields,
            fill,
        }
        .prepare(&target)
        .unwrap();
        rows.apply_column_edits(&target, &plan).unwrap();
        assert!(rows.required(index));
        assert!(
            rows.records
                .iter()
                .all(|row| row.values[index] == "555-0100")
        );
        rows.step_history(&target, false).unwrap();
        assert_eq!(rows.column_snapshot().fields, original.fields);
    }

    #[test]
    fn schema_value_checks_accept_known_formats_and_reject_invalid_values() {
        let sql = Engine::SqlServer;
        assert!(fits_column_type(sql, "2024-02-29", "DATE"));
        assert!(!fits_column_type(sql, "2025-02-29", "DATE"));
        assert!(fits_column_type(
            sql,
            "2024-12-31T23:59:59.1234567",
            "DATETIME2"
        ));
        assert!(!fits_column_type(sql, "2024-12-31T24:00:00", "DATETIME2"));
        assert!(fits_column_type(
            Engine::Postgres,
            "2024-01-01 13:17:23+05:30",
            "TIMESTAMPTZ"
        ));
        assert!(!fits_column_type(sql, "2147483648", "INT"));
        assert!(!fits_column_type(sql, "hello", "BIT"));
        assert!(!fits_column_type(sql, &"🎵".repeat(26), "NVARCHAR(50)"));
    }

    #[test]
    fn one_row_actions_apply_immediately_and_survive_reopening_with_undo() {
        let (_, target, mut rows) = setup();
        let values = ["10", "New record", "new@example.test"]
            .map(str::to_owned)
            .to_vec();
        rows.commit_row(&target, Action::Add, None, values).unwrap();
        let added = rows.records.last().unwrap().clone();
        assert_eq!(added.id(), "10");
        assert_eq!(rows.count(), 0);

        rows.commit_inline(&target, &added, 1, "Edited".into())
            .unwrap();
        let edited = rows.current(added.slot).unwrap().clone();
        assert_eq!(edited.values[1], "Edited");
        assert_eq!(
            rows.commit_row(&target, Action::Delete(added.slot), Some(&added), vec![]),
            Err(Issue::Stale)
        );
        rows.commit_row(&target, Action::Delete(edited.slot), Some(&edited), vec![])
            .unwrap();
        assert!(rows.current(edited.slot).is_none());
        assert!(
            rows.committed_grid()
                .1
                .iter()
                .all(|(_, kind)| kind.is_none())
        );

        let mut rows = Rows::from_saved(target.clone(), rows.saved().unwrap(), false).unwrap();
        rows.step_history(&target, false).unwrap();
        assert_eq!(rows.current(edited.slot), Some(&edited));
        rows.step_history(&target, false).unwrap();
        assert_eq!(rows.current(added.slot), Some(&added));
        rows.step_history(&target, true).unwrap();
        assert_eq!(rows.current(edited.slot), Some(&edited));
        rows.step_history(&target, true).unwrap();
        assert!(rows.current(edited.slot).is_none());
    }

    #[test]
    fn immediate_edits_preserve_saved_drafts_and_enforce_scope() {
        let (mut profile, target, mut rows) = setup();
        let first = rows.current(0).unwrap().clone();
        let second = rows.current(1).unwrap().clone();
        let mut draft = first.values.clone();
        draft[1] = "Pending from previous version".into();
        rows.stage(&target, Action::Edit(0), Some(first.clone()), draft)
            .unwrap();

        assert_eq!(
            rows.commit_row(&target, Action::Delete(0), Some(&first), vec![]),
            Err(Issue::SavedDraft)
        );
        profile.session.environment = Environment::Production;
        let protected = Target::from_profile(&profile);
        assert_eq!(
            rows.commit_row(&protected, Action::Delete(1), Some(&second), vec![]),
            Err(Issue::Denied)
        );
        let mut changed = second.values.clone();
        changed[1] = "Applied immediately".into();
        rows.commit_row(&target, Action::Edit(1), Some(&second), changed)
            .unwrap();
        assert_eq!(rows.count(), 1);
        assert_eq!(rows.current(0), Some(&first));
        assert_eq!(rows.current(1).unwrap().values[1], "Applied immediately");
        assert_eq!(rows.plan(target).unwrap().changes().len(), 1);
    }

    #[test]
    fn add_row_draft_validates_entered_values_and_requires_fields_on_stage() {
        let (_, target, mut rows) = setup();
        let values =
            |id: &str, name: &str, email: &str| [id, name, email].map(str::to_owned).to_vec();
        let blank = values("", "", "");
        assert_eq!(rows.validate_insert(&blank, true), Ok(()));
        assert_eq!(
            rows.stage(&target, Action::Add, None, blank),
            Err(Issue::Required)
        );
        assert_eq!(
            rows.validate_insert(&values("bad", "", ""), true),
            Err(Issue::Invalid)
        );
        assert_eq!(
            rows.validate_insert(&values("1", "", ""), true),
            Err(Issue::Duplicate)
        );
        assert_eq!(
            rows.validate_insert(&values("100", "", ""), false),
            Err(Issue::Required)
        );
        assert_eq!(
            rows.validate_insert(&values("100", "Demo", "demo@example.test"), false),
            Ok(())
        );
    }

    #[test]
    fn inline_edits_validate_and_undo_without_applying_other_staged_rows() {
        let (_, target, mut rows) = setup();
        let other = rows.current(1).unwrap().clone();
        rows.stage(&target, Action::Delete(1), Some(other.clone()), vec![])
            .unwrap();
        let original = rows.inline_record(&target, 0, 1).unwrap();
        assert_eq!(
            rows.apply_inline(&target, &original, 1, " ".into()),
            Err(Issue::Invalid)
        );
        rows.apply_inline(&target, &original, 1, "First edit".into())
            .unwrap();
        assert_eq!(
            rows.apply_inline(&target, &original, 1, "Stale edit".into()),
            Err(Issue::Stale)
        );
        let first = rows.inline_record(&target, 0, 1).unwrap();
        rows.apply_inline(&target, &first, 1, "Second edit".into())
            .unwrap();
        assert_eq!(rows.draft(0).unwrap().1.values[1], "Second edit");
        assert_eq!(rows.inline_record(&target, 1, 1), Err(Issue::Missing));
        rows.step_history(&target, false).unwrap();
        assert_eq!(rows.draft(0).unwrap().1.values[1], "First edit");
        rows.step_history(&target, false).unwrap();
        assert_eq!(rows.current(0).unwrap().values, original.values);
        assert_eq!(rows.current(1), Some(&other));
        assert_eq!(rows.count(), 1);
        rows.step_history(&target, false).unwrap();
        assert_eq!(rows.count(), 0);
        assert_eq!(rows.step_history(&target, false), Err(Issue::Empty));
        rows.step_history(&target, true).unwrap();
        assert_eq!(rows.count(), 1);
    }

    #[test]
    fn sql_server_column_edits_keep_rows_and_view_projection_aligned() {
        use super::ColumnEdit;
        let mut profile = ProfileDraft::default();
        profile.select_engine(Engine::SqlServer);
        let target = Target::from_profile(&profile);
        let mut rows = Rows::new(Engine::SqlServer);
        rows.edit_column(&target, ColumnEdit::Rename(1), "display_name")
            .unwrap();
        rows.add_columns(
            &target,
            &[super::super::structure::FieldDraft {
                name: "region".into(),
                kind: "NVARCHAR(255)",
                required: false,
            }],
        )
        .unwrap();
        assert_eq!(rows.labels(), ["id", "display_name", "email", "region"]);
        let names = rows
            .columns()
            .into_iter()
            .map(|col| col.name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["id", "display_name", "email", "region"]);
        assert_eq!(rows.snapshot()[0][1].as_deref(), Some("Alex Tan"));
        assert_eq!(
            rows.edit_column(&target, ColumnEdit::Delete(0), ""),
            Err(Issue::Denied)
        );
        rows.edit_column(&target, ColumnEdit::Delete(2), "")
            .unwrap();
        assert_eq!(rows.labels(), ["id", "display_name", "region"]);
        let original = rows.current(0).unwrap().clone();
        let mut values = original.values.clone();
        values[1] = "Alex Demo".into();
        rows.stage(&target, Action::Edit(0), Some(original), values)
            .unwrap();
        assert_eq!(
            rows.edit_column(&target, ColumnEdit::Delete(1), ""),
            Err(Issue::Stale)
        );
        let mut plan = rows.plan(target.clone()).unwrap();
        assert_eq!(
            rows.simulate(&mut plan, &target, true, "", Scenario::Normal),
            Outcome::Applied(1)
        );
        assert_eq!(rows.snapshot()[0][1].as_deref(), Some("Alex Demo"));
    }

    fn edit(rows: &mut Rows, target: &Target, slot: usize, name: &str) {
        let original = rows.current(slot).unwrap().clone();
        let mut values = original.values.clone();
        values[1] = name.into();
        rows.stage(target, Action::Edit(slot), Some(original), values)
            .unwrap();
    }

    fn delete(rows: &mut Rows, target: &Target, slot: usize) {
        let original = rows.current(slot).unwrap().clone();
        rows.stage(target, Action::Delete(slot), Some(original), vec![])
            .unwrap();
    }

    #[test]
    fn staged_grid_shows_new_values_and_keeps_deleted_rows_until_review() {
        let (profile, target, mut rows) = setup();
        edit(&mut rows, &target, 0, "Staged name");
        delete(&mut rows, &target, 1);
        let (grid, marks) = rows.grid();
        assert_eq!(grid.rows[0][1].as_deref(), Some("Staged name"));
        assert_eq!(grid.rows[1][0].as_deref(), Some("2"));
        assert_eq!(
            marks[..2],
            [(0, Some(Kind::Update)), (1, Some(Kind::Delete))]
        );
        assert_eq!(rows.count(), 2);
        let query =
            || super::super::query::plan(&profile, "SELECT name FROM customers LIMIT 1").unwrap();
        assert_eq!(
            query().with_sample(Some(&rows)).run().page(0).rows[0][0].as_deref(),
            Some("Alex Tan")
        );
        let mut plan = rows.plan(target.clone()).unwrap();
        assert_eq!(
            plan.changes()[0].before.as_ref().unwrap().values[1],
            "Alex Tan"
        );
        assert_eq!(
            plan.changes()[0].after.as_ref().unwrap().values[1],
            "Staged name"
        );
        assert!(plan.changes()[1].after.is_none());
        assert_eq!(
            rows.simulate(&mut plan, &target, true, "Customers", Scenario::Normal),
            Outcome::Confirmation
        );
        assert_eq!(
            rows.simulate(&mut plan, &target, true, "customers", Scenario::Normal),
            Outcome::Applied(2)
        );
        assert_eq!(
            rows.simulate(&mut plan, &target, true, "customers", Scenario::Normal),
            Outcome::Used
        );
        assert_eq!(rows.count(), 0);
        assert!(rows.current(1).is_none());
        assert_eq!(rows.current(2).unwrap().id(), "3");
        assert_eq!(
            query().with_sample(Some(&rows)).run().page(0).rows[0][0].as_deref(),
            Some("Staged name")
        );
    }

    #[test]
    fn discard_and_scope_changes_invalidate_frozen_reviews() {
        let (mut profile, target, mut rows) = setup();
        edit(&mut rows, &target, 0, "Draft value");
        let revision = ReviewRevision::default();
        let stamp = revision.capture();
        let mut plan = rows.plan(target.clone()).unwrap();
        revision.invalidate();
        assert_eq!(
            rows.simulate(&mut plan, &target, stamp.is_current(), "", Scenario::Normal),
            Outcome::Stale
        );
        let mut plan = rows.plan(target.clone()).unwrap();
        profile.set(Field::Name, "Another connection".into());
        assert_eq!(
            rows.simulate(
                &mut plan,
                &Target::from_profile(&profile),
                true,
                "",
                Scenario::Normal
            ),
            Outcome::Stale
        );
        rows.discard();
        assert_eq!(rows.count(), 0);
        assert_eq!(
            rows.simulate(&mut plan, &target, true, "", Scenario::Normal),
            Outcome::Stale
        );
        assert_eq!(rows.current(0).unwrap().values[1], "Alex Tan");
    }

    #[test]
    fn read_only_conflict_and_stale_snapshot_leave_the_batch_unapplied() {
        let (mut profile, target, mut rows) = setup();
        edit(&mut rows, &target, 0, "First draft");
        edit(&mut rows, &target, 1, "Second draft");
        let mut plan = rows.plan(target.clone()).unwrap();
        profile.session.environment = Environment::Production;
        let denied = Target::from_profile(&profile);
        assert_eq!(
            rows.stage(&denied, Action::Add, None, vec![]),
            Err(Issue::Denied)
        );
        assert!(matches!(rows.plan(denied.clone()), Err(Issue::Denied)));
        assert_eq!(
            rows.simulate(&mut plan, &denied, true, "", Scenario::Normal),
            Outcome::Denied
        );

        let outcome = rows.simulate(&mut plan, &target, true, "", Scenario::Conflict);
        let Outcome::Conflict {
            id,
            current: Some(current),
        } = outcome
        else {
            panic!("Expected conflict")
        };
        assert_eq!(id, "1");
        assert_eq!(current.values[1], "Changed by another demo session");
        assert_eq!(rows.current(1).unwrap().values[1], "Sam Lee");
        assert!(matches!(rows.plan(target.clone()), Err(Issue::Stale)));
        rows.discard();

        edit(&mut rows, &target, 1, "Try from current");
        let mut plan = rows.plan(target.clone()).unwrap();
        assert_eq!(
            rows.simulate(&mut plan, &target, true, "", Scenario::Stale),
            Outcome::Stale
        );
        assert_eq!(rows.current(1).unwrap().values[1], "Sam Lee");
        assert!(matches!(rows.plan(target), Err(Issue::Stale)));
    }

    #[test]
    fn an_unknown_outcome_is_single_use_and_reconciles_only_its_target() {
        let (mut profile, target, mut rows) = setup();
        edit(&mut rows, &target, 0, "Possibly committed");
        let mut plan = rows.plan(target.clone()).unwrap();
        assert_eq!(
            rows.simulate(&mut plan, &target, true, "", Scenario::Unknown),
            Outcome::Unknown
        );
        assert_eq!(
            rows.simulate(&mut plan, &target, true, "", Scenario::Normal),
            Outcome::Used
        );
        assert!(matches!(
            rows.plan(target.clone()),
            Err(Issue::Unreconciled)
        ));
        rows.discard();
        assert!(rows.is_uncertain());
        assert_eq!(rows.current(0).unwrap().values[1], "Alex Tan");
        profile.set(Field::Host, "another.test".into());
        rows.reconcile(&Target::from_profile(&profile));
        assert!(rows.is_uncertain());
        rows.reconcile(&target);
        assert_eq!(rows.current(0).unwrap().values[1], "Possibly committed");
        assert_eq!(rows.current(0).unwrap().version, 2);
        assert!(rows.is_reconciled());
        assert_eq!(rows.count(), 0);
        assert!(matches!(rows.plan(target), Err(Issue::Empty)));
    }

    #[test]
    fn matching_profiles_have_separate_sample_stores_and_stable_ids() {
        let (_profile, target, mut first) = setup();
        let mut second = Rows::new(target.engine);
        edit(&mut first, &target, 0, "First connection");
        edit(&mut second, &target, 0, "Second connection");
        let mut plan = first.plan(target.clone()).unwrap();
        assert_eq!(
            second.simulate(&mut plan, &target, true, "", Scenario::Normal),
            Outcome::Stale
        );
        assert_eq!(second.current(0).unwrap().values[1], "Alex Tan");
        let values = vec!["4".into(), "New row".into(), "new@example.test".into()];
        first
            .stage(&target, Action::Add, None, values.clone())
            .unwrap();
        assert_eq!(
            first.stage(&target, Action::Add, None, values),
            Err(Issue::Duplicate)
        );
        assert!(first.current(3).is_none());
        let mut plan = first.plan(target.clone()).unwrap();
        assert_eq!(
            first.simulate(&mut plan, &target, true, "", Scenario::Normal),
            Outcome::Applied(2)
        );
        assert_eq!(first.current(3).unwrap().id(), "4");
    }

    #[test]
    fn document_and_key_edits_preserve_identity_and_render_sample_values() {
        for engine in [Engine::Mongo, Engine::Redis] {
            let mut profile = ProfileDraft::default();
            profile.select_engine(engine);
            let target = Target::from_profile(&profile);
            let mut rows = Rows::new(engine);
            let fixture = super::super::query::Results::object(engine).page(0);
            let actual = rows.snapshot();
            assert!(
                actual
                    .iter()
                    .map(Vec::as_slice)
                    .eq(fixture.rows.iter().map(AsRef::as_ref))
            );
            let original = rows.current(0).unwrap().clone();
            let mut proposed = original.values.clone();
            if engine == Engine::Mongo {
                proposed[1] = "Name with \"quotes\"".into();
            } else {
                proposed[2] = "New value".into();
            }
            rows.stage(&target, Action::Edit(0), Some(original.clone()), proposed)
                .unwrap();
            let (grid, markers) = rows.grid();
            assert_eq!(markers[0], (0, Some(Kind::Update)));
            assert_eq!(grid.rows[0][0].as_deref(), Some(original.id()));
            if engine == Engine::Mongo {
                assert!(
                    grid.rows[0][1]
                        .as_deref()
                        .unwrap()
                        .contains("Name with \\\"quotes\\\"")
                );
            } else {
                assert_eq!(grid.rows[0][2].as_deref(), Some("New value"));
            }
            assert_eq!(rows.current(0), Some(&original));
        }
    }
}
