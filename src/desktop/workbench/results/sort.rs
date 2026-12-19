use super::{Cell, ResultsView};
use crate::desktop::demo::query::ResultRow;
use gpui_kit::{assets::IconName, *};
use std::{cmp::Ordering, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Ascending,
    Descending,
}

impl Direction {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Ascending => "ascending",
            Self::Descending => "descending",
        }
    }

    pub(super) fn icon(self) -> IconName {
        match self {
            Self::Ascending => IconName::ArrowUp,
            Self::Descending => IconName::ArrowDown,
        }
    }
}

#[derive(Clone)]
pub(super) struct Sort {
    pub column: usize,
    pub direction: Direction,
}

impl Sort {
    pub(super) fn next(current: Option<&Self>, column: usize) -> Option<Self> {
        let direction = match current
            .filter(|sort| sort.column == column)
            .map(|sort| sort.direction)
        {
            Some(Direction::Ascending) => Direction::Descending,
            Some(Direction::Descending) => return None,
            None => Direction::Ascending,
        };
        Some(Self { column, direction })
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Text,
    ExactNumber,
    Float,
    Boolean,
}

pub(super) fn numeric(data_type: &str) -> bool {
    matches!(Kind::from_type(data_type), Kind::ExactNumber | Kind::Float)
}
impl Kind {
    fn from_type(data_type: &str) -> Self {
        let stem = data_type.split('(').next().unwrap_or_default().trim_end();
        match stem {
            "BIGINT" | "INT" | "INTEGER" | "SMALLINT" | "TINYINT" | "DECIMAL" | "NUMERIC" => {
                Self::ExactNumber
            }
            "REAL" | "DOUBLE" | "DOUBLE PRECISION" | "FLOAT" => Self::Float,
            "BOOLEAN" | "BIT" => Self::Boolean,
            _ => Self::Text,
        }
    }
}

// Compare decimal digits exactly, including values beyond floating-point precision.
struct Decimal {
    sign: i8,
    whole_digits: i32,
    digits: Vec<u8>,
}

impl Decimal {
    fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        let (sign, value) = match value.as_bytes().first()? {
            b'-' => (-1, &value[1..]),
            b'+' => (1, &value[1..]),
            _ => (1, value),
        };
        let (mantissa, exponent) = match value.split_once(['e', 'E']) {
            Some((base, exponent)) => (base, exponent.parse::<i32>().ok()?),
            None => (value, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        if mantissa == "."
            || mantissa.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let digits: Vec<_> = whole.bytes().chain(fraction.bytes()).collect();
        let Some(first) = digits.iter().position(|&digit| digit != b'0') else {
            return Some(Self {
                sign: 0,
                whole_digits: 0,
                digits: Vec::new(),
            });
        };
        let last = digits.iter().rposition(|&digit| digit != b'0')?;
        let whole_digits = (whole.len() as i32 - first as i32).checked_add(exponent)?;
        Some(Self {
            sign,
            whole_digits,
            digits: digits[first..=last].to_vec(),
        })
    }

    fn cmp(&self, other: &Self) -> Ordering {
        self.sign.cmp(&other.sign).then_with(|| {
            let magnitude = self
                .whole_digits
                .cmp(&other.whole_digits)
                .then_with(|| self.digits.cmp(&other.digits));
            if self.sign < 0 {
                magnitude.reverse()
            } else {
                magnitude
            }
        })
    }
}

enum Key {
    Exact(Decimal),
    Float(f64),
    Boolean(bool),
    Text(String),
    Null,
}

impl Key {
    fn new(kind: Kind, value: Cell) -> Self {
        let Some(value) = value else {
            return Self::Null;
        };
        match kind {
            Kind::ExactNumber => {
                if let Some(number) = Decimal::parse(&value) {
                    return Self::Exact(number);
                }
            }
            Kind::Float => {
                if let Ok(number) = value.trim().parse::<f64>()
                    && number.is_finite()
                {
                    return Self::Float(number);
                }
            }
            Kind::Boolean => match value.as_ref() {
                "false" | "0" => return Self::Boolean(false),
                "true" | "1" => return Self::Boolean(true),
                _ => {}
            },
            Kind::Text => {}
        }
        Self::Text(value.to_lowercase())
    }

    fn compare(&self, other: &Self, direction: Direction) -> Ordering {
        let order = match (self, other) {
            (Self::Null, Self::Null) => return Ordering::Equal,
            (Self::Null, _) => return Ordering::Greater,
            (_, Self::Null) => return Ordering::Less,
            (Self::Exact(a), Self::Exact(b)) => a.cmp(b),
            (Self::Float(a), Self::Float(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            (Self::Boolean(a), Self::Boolean(b)) => a.cmp(b),
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
            (Self::Text(_), _) => Ordering::Greater,
            (_, Self::Text(_)) => Ordering::Less,
            _ => unreachable!("a column has one value type"),
        };
        if direction == Direction::Descending {
            order.reverse()
        } else {
            order
        }
    }
}

pub(super) fn compare_cells(kind: &str, a: Cell, b: Cell) -> Ordering {
    let kind = Kind::from_type(kind);
    Key::new(kind, a).compare(&Key::new(kind, b), Direction::Ascending)
}
pub(super) fn valid_literal(kind: &str, value: &str) -> bool {
    match Kind::from_type(kind) {
        Kind::Text => true,
        Kind::ExactNumber => Decimal::parse(value).is_some(),
        Kind::Float => value.parse::<f64>().is_ok_and(f64::is_finite),
        Kind::Boolean => matches!(value, "0" | "1" | "true" | "false"),
    }
}

pub(super) fn ordered_indices(
    values: impl IntoIterator<Item = Cell>,
    data_type: &str,
    direction: Direction,
) -> Vec<usize> {
    let kind = Kind::from_type(data_type);
    let keys: Vec<_> = values
        .into_iter()
        .map(|value| Key::new(kind, value))
        .collect();
    let mut indices: Vec<_> = (0..keys.len()).collect();
    indices.sort_by(|&a, &b| keys[a].compare(&keys[b], direction));
    indices
}

pub(super) fn reorder_table<T>(
    rows: &mut Vec<ResultRow>,
    markers: &mut Vec<T>,
    sort: &Sort,
    data_type: &str,
) {
    let order = ordered_indices(
        rows.iter().map(|row| row[sort.column].clone()),
        data_type,
        sort.direction,
    );
    let mut records: Vec<_> = std::mem::take(rows)
        .into_iter()
        .zip(std::mem::take(markers))
        .map(Some)
        .collect();
    (*rows, *markers) = order
        .into_iter()
        .map(|index| records[index].take().expect("each row is moved once"))
        .unzip();
}

impl ResultsView {
    pub(super) fn cycle_sort(
        &mut self,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_some() || self.pending_sort.is_some() {
            return;
        }
        if self.columns.get(column).is_none() {
            return;
        }
        self.bar.reset_inputs();
        self.bar.extra.clear();
        self.sort = Sort::next(self.sort.as_ref(), column);
        self.refresh_order(window, cx);
    }

    pub(super) fn refresh_order(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(table) = self.owner.table() {
            let Some(owner) = self.workbench.upgrade() else {
                return;
            };
            let profile = &owner.read(cx).profiles[table.profile];
            if !profile.has_table(table) {
                return;
            }
            let Some(rows) = profile.rows_for(table.id) else {
                return;
            };
            let page = self.workspace_page(rows);
            self.set_object_page(page, cx);
            self.rows_scroll
                .scroll_to_item_strict(0, ScrollStrategy::Top);
            return;
        }
        let sorts: Vec<_> = self
            .sort
            .iter()
            .chain(self.bar.extra.iter())
            .map(|sort| {
                (
                    sort.column,
                    sort.direction,
                    self.columns[sort.column].data_type,
                )
            })
            .collect();
        let conditions = self.bar.conditions.clone();
        let filters = self.filters.clone();
        if sorts.is_empty() && filters.is_empty() && conditions.is_empty() {
            self.query_order = None;
            self.show_query_page(0, cx);
            return;
        }
        let source = self.source.clone();
        self.pending_sort = Some(cx.spawn_in(window, async move |view, cx| {
            let order =
                cx.background_executor()
                    .spawn(async move {
                        let mut selected = (0..source.len())
                            .filter(|&row| {
                                filters.iter().all(|(column, filter)| {
                                    filter.matches(&source.cell(row, *column))
                                }) && conditions
                                    .iter()
                                    .all(|c| c.matches(|i| source.cell(row, i)))
                            })
                            .collect::<Vec<_>>();
                        for (column, direction, data_type) in sorts.into_iter().rev() {
                            selected = ordered_indices(
                                selected.iter().map(|&row| source.cell(row, column)),
                                data_type,
                                direction,
                            )
                            .into_iter()
                            .map(|position| selected[position])
                            .collect();
                        }
                        Arc::from(selected)
                    })
                    .await;
            let _ = view.update_in(cx, |view, _, cx| {
                view.pending_sort = None;
                view.query_order = Some(order);
                view.show_query_page(0, cx);
            });
        }));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Direction, Sort, ordered_indices, reorder_table};
    use crate::desktop::{
        demo::{
            query::{PAGE_ROWS, plan},
            rows::Rows,
            structure::Target,
        },
        profile::{Engine, ProfileDraft},
    };

    #[test]
    fn sorts_numbers_exactly_and_keeps_nulls_last_and_ties_stable() {
        let values = [
            Some("9"),
            Some("-3"),
            None,
            Some("9007199254740993"),
            Some("9007199254740992"),
            Some("1.01"),
            Some("1.01000"),
            Some("1.1e0"),
            Some("-2.01"),
            Some("0.000"),
            Some("-0"),
        ];
        let order =
            |direction| ordered_indices(values.map(|v| v.map(Into::into)), "NUMERIC", direction);
        assert_eq!(
            order(Direction::Ascending),
            [1, 8, 9, 10, 5, 6, 7, 0, 4, 3, 2]
        );
        assert_eq!(
            order(Direction::Descending),
            [3, 4, 0, 7, 5, 6, 9, 10, 8, 1, 2]
        );
        let values = [Some("bob"), Some("Amy"), Some("BOB"), None];
        assert_eq!(
            ordered_indices(
                values.map(|v| v.map(Into::into)),
                "TEXT",
                Direction::Ascending
            ),
            [1, 0, 2, 3]
        );
    }

    #[test]
    fn boolean_sort_groups_numeric_and_text_representations() {
        let values = [Some("true"), Some("0"), Some("1"), Some("false"), None];
        let keys = values.map(|value| value.map(Into::into));
        assert_eq!(
            ordered_indices(keys, "BIT", Direction::Ascending),
            [1, 3, 0, 2, 4]
        );
    }

    #[test]
    fn sort_applies_before_pagination_and_cycles_back_to_source_order() {
        let mut profile = ProfileDraft::default();
        profile.select_engine(Engine::Postgres);
        let source = plan(&profile, "SELECT id FROM customers_large LIMIT 515")
            .unwrap()
            .run();
        let ascending = Sort::next(None, 0).unwrap();
        let descending = Sort::next(Some(&ascending), 0).unwrap();
        let order = ordered_indices(
            (0..source.len()).map(|row| source.cell(row, 0)),
            "INTEGER",
            descending.direction,
        );
        let ids: Vec<usize> = (0..source.len().div_ceil(PAGE_ROWS))
            .flat_map(|page| source.ordered_page(page, Some(&order)).rows)
            .map(|row| row[0].as_deref().unwrap().parse::<usize>().unwrap())
            .collect();
        assert_eq!(ids, (1..=515).rev().collect::<Vec<_>>());
        assert!(Sort::next(Some(&descending), 0).is_none());
        assert_eq!(source.page(0).rows[0][0].as_deref(), Some("1"));
    }

    #[test]
    fn sorting_an_editable_grid_keeps_displayed_values_and_commit_targets_together() {
        let mut profile = ProfileDraft::default();
        profile.select_engine(Engine::Postgres);
        let target = Target::from_profile(&profile);
        let mut rows = Rows::new(profile.engine);
        let (mut page, mut markers) = rows.committed_grid();
        let original_first = page.rows[0].clone();
        let sort = Sort {
            column: 0,
            direction: Direction::Descending,
        };
        reorder_table(&mut page.rows, &mut markers, &sort, "INTEGER");
        let displayed_id = page.rows[0][0].as_deref().unwrap();
        let selected = rows
            .committed_inline_record(&target, markers[0].0, 1)
            .unwrap();
        assert_eq!(selected.id(), displayed_id);
        assert_ne!(Some(selected.id()), original_first[0].as_deref());
        rows.commit_inline(&target, &selected, 1, "Edited after sorting".into())
            .unwrap();
        let updated = rows.snapshot();
        assert_eq!(updated[0].as_slice(), original_first.as_ref());
        let edited = updated
            .iter()
            .find(|row| row[0].as_deref() == Some(displayed_id))
            .unwrap();
        assert_eq!(edited[1].as_deref(), Some("Edited after sorting"));
    }
}
