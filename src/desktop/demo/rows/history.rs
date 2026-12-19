use super::super::{Action, MAX_COLUMNS, identifier, object_types, query::Results, relational};
use super::{Change, Column, Issue, MAX_ROWS, MAX_STAGED, Record, Rows, Target, Uncertain};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const MAX_STEPS: usize = 32;
const RECENT_BYTES: usize = 256 * 1024;

#[derive(Clone, Serialize, Deserialize)]
struct Field {
    name: String,
    kind: String,
    required: bool,
    width: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    checked_type: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Frame {
    fields: Vec<Field>,
    records: Vec<Record>,
    pub(super) staged: Vec<Change>,
}

impl Frame {
    pub(super) fn capture(rows: &Rows) -> Self {
        Self {
            fields: rows
                .columns
                .iter()
                .zip(&rows.required)
                .zip(&rows.checked_types)
                .map(|((column, required), checked_type)| Field {
                    name: column.name.to_string(),
                    kind: column.data_type.into(),
                    required: *required,
                    width: column.width,
                    checked_type: *checked_type,
                })
                .collect(),
            records: rows.records.clone(),
            staged: rows.staged.clone(),
        }
    }

    fn install(&self, rows: &mut Rows) -> Result<(), Issue> {
        let built_in = Results::object(rows.engine).columns();
        let columns = self
            .fields
            .iter()
            .map(|field| {
                let data_type = object_types(rows.engine)
                    .iter()
                    .copied()
                    .chain(built_in.iter().map(|column| column.data_type))
                    .find(|label| *label == field.kind)
                    .ok_or(Issue::Invalid)?;
                Ok(Column {
                    name: field.name.clone().into(),
                    data_type,
                    width: field.width,
                })
            })
            .collect::<Result<Vec<_>, Issue>>()?;
        rows.columns = columns;
        rows.required = self.fields.iter().map(|field| field.required).collect();
        rows.checked_types = self.fields.iter().map(|field| field.checked_type).collect();
        rows.records.clone_from(&self.records);
        rows.staged.clone_from(&self.staged);
        Ok(())
    }

    fn bytes(&self) -> usize {
        let record_size = |row: &Record| {
            32 + row
                .values
                .iter()
                .map(|value| 16 + value.len())
                .sum::<usize>()
        };
        128 + self.fields.len() * 128
            + self.records.iter().map(record_size).sum::<usize>()
            + self
                .staged
                .iter()
                .flat_map(|c| c.before.iter().chain(&c.after))
                .map(record_size)
                .sum::<usize>()
    }

    fn validate(&self, rows: &mut Rows, stale: bool) -> Result<(), Issue> {
        let mut names = HashSet::new();
        if !(1..=MAX_COLUMNS).contains(&self.fields.len())
            || !self.fields[0].required
            || self.fields.iter().any(|field| {
                !identifier(&field.name.to_ascii_lowercase())
                    || !names.insert(field.name.to_ascii_lowercase())
                    || !(64. ..=384.).contains(&field.width)
            })
            || self.records.len() > MAX_ROWS
            || self.staged.len() > MAX_STAGED
        {
            return Err(Issue::Invalid);
        }
        self.install(rows)?;
        let valid_row = |row: &Record| {
            row.slot < rows.next_slot
                && (1..u64::MAX).contains(&row.version)
                && rows.validate(&row.values).is_ok()
        };
        let mut ids = HashSet::new();
        let mut slots = HashSet::new();
        if self
            .records
            .iter()
            .any(|row| !valid_row(row) || !ids.insert(row.id()) || !slots.insert(row.slot))
        {
            return Err(Issue::Invalid);
        }
        let mut edited = HashSet::new();
        let mut inserted = 0;
        for change in &self.staged {
            let original = change.before.as_ref();
            let replacement = change.after.as_ref();
            let row = original.or(replacement).ok_or(Issue::Invalid)?;
            if !edited.insert(row.slot)
                || original.is_some_and(|old| {
                    !valid_row(old) || !stale && rows.current(old.slot) != Some(old)
                })
                || replacement.is_some_and(|new| {
                    !valid_row(new) || new.slot != row.slot || new.id() != row.id()
                })
            {
                return Err(Issue::Invalid);
            }
            if original.is_none() {
                inserted += 1;
                if !stale && (!ids.insert(row.id()) || !slots.insert(row.slot)) {
                    return Err(Issue::Invalid);
                }
            }
        }
        if !stale && self.records.len() + inserted > MAX_ROWS {
            return Err(Issue::Limit);
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Step {
    state: Frame,
    draft: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct History {
    start: Option<Frame>,
    past: Vec<Step>,
    future: Vec<Step>,
}

impl History {
    pub(super) fn record(&mut self, previous: Frame, draft: bool) {
        self.start.get_or_insert_with(|| previous.clone());
        self.future.clear();
        self.past.push(Step {
            state: previous,
            draft,
        });
        while self.past.len() > 1
            && (self.past.len() > MAX_STEPS
                || self
                    .past
                    .iter()
                    .map(|step| step.state.bytes())
                    .sum::<usize>()
                    > RECENT_BYTES)
        {
            self.past.remove(0);
        }
    }

    pub(super) fn record_applied(&mut self, previous: Frame) {
        while self.past.last().is_some_and(|step| step.draft) {
            self.past.pop();
        }
        self.record(previous, false);
    }

    pub(super) fn clear_recent(&mut self) {
        self.past.clear();
        self.future.clear();
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct SavedRows {
    current: Frame,
    history: History,
    stale: bool,
    next_slot: usize,
    uncertain: Option<SavedUncertain>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedUncertain {
    endpoint: String,
    object: String,
    rows: Vec<Record>,
}

impl Rows {
    pub fn can_step(&self, redo: bool) -> bool {
        if redo {
            !self.history.future.is_empty()
        } else {
            !self.history.past.is_empty()
        }
    }
    pub fn step_history(&mut self, target: &Target, redo: bool) -> Result<(), Issue> {
        self.check_history_target(target)?;
        let current = Frame::capture(self);
        let (from, to) = if redo {
            (&mut self.history.future, &mut self.history.past)
        } else {
            (&mut self.history.past, &mut self.history.future)
        };
        let step = from.pop().ok_or(Issue::Empty)?;
        to.push(Step {
            state: current,
            draft: step.draft,
        });
        step.state.install(self)?;
        self.generation += 1;
        self.reconciled = false;
        Ok(())
    }

    fn check_history_target(&self, target: &Target) -> Result<(), Issue> {
        if target.engine != self.engine
            || !relational(self.engine)
            || !target.permits(Action::ReviewRows)
        {
            return Err(Issue::Denied);
        }
        self.available()
    }

    pub fn has_starting_point(&self) -> bool {
        self.history.start.is_some()
    }

    pub fn restore_starting_point(&mut self, target: &Target) -> Result<(), Issue> {
        self.check_history_target(target)?;
        let start = self.history.start.clone().ok_or(Issue::Empty)?;
        self.history.record(Frame::capture(self), false);
        start.install(self)?;
        self.generation += 1;
        self.reconciled = false;
        Ok(())
    }

    pub fn saved(&self) -> Option<SavedRows> {
        (relational(self.engine)
            && (self.custom
                || self.history.start.is_some()
                || self.stale
                || self.uncertain.is_some()))
        .then(|| SavedRows {
            current: Frame::capture(self),
            history: self.history.clone(),
            stale: self.stale,
            next_slot: self.next_slot,
            uncertain: self.uncertain.as_ref().map(|state| SavedUncertain {
                endpoint: state.target.endpoint.clone(),
                object: state.target.object().to_owned(),
                rows: state.rows.clone(),
            }),
        })
    }

    pub fn from_saved(target: Target, saved: SavedRows, custom: bool) -> Result<Self, Issue> {
        if !relational(target.engine)
            || saved.next_slot > u32::MAX as usize
            || saved.history.past.len() + saved.history.future.len() > MAX_STEPS
        {
            return Err(Issue::Invalid);
        }
        let mut rows = Self::new(target.engine);
        rows.custom = custom;
        rows.next_slot = saved.next_slot;
        for entry in saved.history.past.iter().chain(&saved.history.future) {
            entry.state.validate(&mut rows, false)?;
        }
        if let Some(start) = &saved.history.start {
            start.validate(&mut rows, false)?;
        }
        if let Some(state) = saved.uncertain {
            if state.endpoint.len() > 1024 || !identifier(&state.object) {
                return Err(Issue::Invalid);
            }
            let mut frame = saved.current.clone();
            frame.records = state.rows;
            frame.staged.clear();
            frame.validate(&mut rows, false)?;
            let mut target = target.with_object(&state.object);
            target.endpoint = state.endpoint;
            rows.uncertain = Some(Uncertain {
                target,
                rows: frame.records,
            });
        }
        saved.current.validate(&mut rows, saved.stale)?;
        rows.stale = saved.stale;
        rows.history = saved.history;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::super::profile::ProfileDraft;
    use super::super::{Outcome, Scenario};
    use super::*;

    #[test]
    fn restores_pending_applied_and_redo_across_reopen() {
        let profile = ProfileDraft::default();
        let target = Target::from_profile(&profile);
        let mut rows = Rows::new(profile.engine);
        let initial = rows.current(0).unwrap().clone();
        rows.apply_inline(&target, &initial, 1, "Applied".into())
            .unwrap();
        let mut review = rows.plan(target.clone()).unwrap();
        assert_eq!(
            rows.simulate(&mut review, &target, true, "", Scenario::Normal),
            Outcome::Applied(1)
        );
        let applied = rows.current(0).unwrap().clone();
        rows.apply_inline(&target, &applied, 1, "Pending".into())
            .unwrap();
        rows.step_history(&target, false).unwrap();
        let bytes = serde_json::to_vec(&rows.saved().unwrap()).unwrap();
        let mut rows = Rows::from_saved(
            target.clone(),
            serde_json::from_slice(&bytes).unwrap(),
            false,
        )
        .unwrap();
        assert_eq!(rows.current(0), Some(&applied));
        rows.step_history(&target, true).unwrap();
        assert_eq!(rows.draft(0).unwrap().1.values[1], "Pending");
        rows.step_history(&target, false).unwrap();
        rows.step_history(&target, false).unwrap();
        assert_eq!(rows.current(0), Some(&initial));
        rows.apply_inline(&target, &initial, 1, "New edit".into())
            .unwrap();
        assert_eq!(rows.step_history(&target, true), Err(Issue::Empty));
        rows.restore_starting_point(&target).unwrap();
        assert_eq!(rows.current(0), Some(&initial));
        assert_eq!(rows.count(), 0);
    }

    #[test]
    fn restores_a_stale_insert_when_the_other_actor_filled_the_table() {
        let profile = ProfileDraft::default();
        let target = Target::from_profile(&profile);
        let mut rows = Rows::new(profile.engine);
        for id in 4..64 {
            rows.stage(
                &target,
                Action::Add,
                None,
                vec![id.to_string(), "Name".into(), "test@example.invalid".into()],
            )
            .unwrap();
            let mut review = rows.plan(target.clone()).unwrap();
            assert_eq!(
                rows.simulate(&mut review, &target, true, "", Scenario::Normal),
                Outcome::Applied(1)
            );
        }
        rows.stage(
            &target,
            Action::Add,
            None,
            vec!["64".into(), "Name".into(), "test@example.invalid".into()],
        )
        .unwrap();
        let mut review = rows.plan(target.clone()).unwrap();
        assert!(matches!(
            rows.simulate(&mut review, &target, true, "", Scenario::Conflict),
            Outcome::Conflict { .. }
        ));
        let saved = serde_json::to_vec(&rows.saved().unwrap()).unwrap();
        let rows =
            Rows::from_saved(target, serde_json::from_slice(&saved).unwrap(), false).unwrap();
        assert!(rows.is_stale());
        assert_eq!(rows.snapshot().len(), 64);
        assert_eq!(rows.count(), 1);
    }

    #[test]
    fn keeps_the_starting_point_after_recent_steps_expire() {
        let profile = ProfileDraft::default();
        let target = Target::from_profile(&profile);
        let mut rows = Rows::new(profile.engine);
        let initial = rows.current(0).unwrap().clone();
        for number in 0..MAX_STEPS + 5 {
            let visible = rows.inline_record(&target, 0, 1).unwrap();
            rows.apply_inline(&target, &visible, 1, format!("Draft {number}"))
                .unwrap();
        }
        let mut rows = Rows::from_saved(target.clone(), rows.saved().unwrap(), false).unwrap();
        for _ in 0..MAX_STEPS {
            rows.step_history(&target, false).unwrap();
        }
        assert_eq!(rows.step_history(&target, false), Err(Issue::Empty));
        assert_eq!(rows.count(), 1);
        rows.restore_starting_point(&target).unwrap();
        assert_eq!(rows.current(0), Some(&initial));
        assert_eq!(rows.count(), 0);
    }
}
