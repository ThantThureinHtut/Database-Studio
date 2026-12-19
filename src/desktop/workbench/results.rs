pub(super) mod actions;
mod clauses;
mod export;
mod filter;
mod find;
mod paging;
mod sort;
mod viewport;
pub(super) use paging::Dock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct GridDefaults {
    pub limit: bool,
    pub page_size: u16,
    pub history: u16,
    pub dock: Dock,
    pub stripes: bool,
    pub show_types: bool,
    pub color_values: bool,
    pub custom_font: bool,
    pub font_size: u16,
    pub line_height: u16,
}
impl Default for GridDefaults {
    fn default() -> Self {
        Self {
            limit: true,
            page_size: PAGE_ROWS as u16,
            history: 12,
            dock: Dock::Center,
            stripes: false,
            show_types: false,
            color_values: false,
            custom_font: false,
            font_size: 13,
            line_height: 18,
        }
    }
}
impl GridDefaults {
    pub fn size(self) -> usize {
        if self.limit {
            self.page_size.clamp(1, 1000) as usize
        } else {
            1000
        }
    }
    fn font(self) -> Pixels {
        if self.custom_font {
            px(self.font_size.clamp(10, 22) as f32)
        } else {
            GRID_TEXT_SIZE
        }
    }
    fn leading(self) -> Pixels {
        if self.custom_font {
            px(self.line_height.clamp(12, 36) as f32).max(self.font() + px(2.))
        } else {
            GRID_LINE_HEIGHT
        }
    }
    fn row_height(self) -> Pixels {
        GRID_ROW.max(self.leading() + px(9.))
    }
}

use viewport::{ColumnWindow, DisplayRow, display_cache};
mod panel;
use crate::desktop::chrome::grid::{Glyph, GridButton};
use panel::Panel;

use super::{Action, TableRef, Workbench, pane, table_controls};
use crate::desktop::chrome::{ExplorerIcon, command, hover_hint, icon_button};
use crate::desktop::demo::query::{Cell, Column, Layout, PAGE_ROWS, Page, Results};
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, WindowExt,
    input::{Copy, Input, InputEvent, InputState, Paste, Redo, Search, SelectAll, Undo},
    label::Label,
    menu::{ContextMenuExt, PopupMenuItem},
};
use gpui_kit::*;
use gpui_kit::{assets::IconName, prelude::FluentBuilder};
use std::{fmt::Write, ops::Range, sync::Arc};

use crate::desktop::demo::{
    relational,
    rows::{Issue, Kind, Record, Rows, VALUE_BYTES},
};

const GRID_ROW: Pixels = px(27.);
const GRID_TEXT_SIZE: Pixels = px(13.);
const GRID_LINE_HEIGHT: Pixels = px(18.);
const RECORD_ROW: Pixels = px(42.);

const MIN_COLUMN_WIDTH: f32 = 134.;
const INLINE_BYTES: usize = 160;
const PREVIEW_BYTES: usize = 4096;
const COPY_BYTES: usize = 256 * 1024;
const GRID_CONTEXT: &str = "DataStudioTableGrid";
const RESULT_CONTEXT: &str = "DataStudioResults";
const FIND_CONTEXT: &str = "DataStudioResultFind";

actions!(
    datastudio_grid,
    [EditGridCell, ShowGridRecord, ShowGridValue, AddGridRow]
);

pub(super) fn init(cx: &mut App) {
    let (undo, redo) = if cfg!(target_os = "macos") {
        ("cmd-z", "cmd-shift-z")
    } else {
        ("ctrl-z", "ctrl-shift-z")
    };
    cx.bind_keys([
        KeyBinding::new(undo, Undo, Some(GRID_CONTEXT)),
        KeyBinding::new(redo, Redo, Some(GRID_CONTEXT)),
        KeyBinding::new("ctrl-y", Redo, Some(GRID_CONTEXT)),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            },
            SelectAll,
            Some(RESULT_CONTEXT),
        ),
    ]);
    let find = if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    };
    cx.bind_keys([
        KeyBinding::new(find, Search, Some(RESULT_CONTEXT)),
        KeyBinding::new(find, Search, Some(FIND_CONTEXT)),
    ]);
    let (copy, paste, record) = if cfg!(target_os = "macos") {
        ("cmd-c", "cmd-v", "cmd-shift-enter")
    } else {
        ("ctrl-c", "ctrl-v", "ctrl-shift-enter")
    };
    cx.bind_keys([
        KeyBinding::new(copy, Copy, Some(RESULT_CONTEXT)),
        KeyBinding::new(paste, Paste, Some(GRID_CONTEXT)),
        KeyBinding::new("enter", EditGridCell, Some(RESULT_CONTEXT)),
        KeyBinding::new("shift-enter", ShowGridValue, Some(RESULT_CONTEXT)),
        KeyBinding::new(record, ShowGridRecord, Some(RESULT_CONTEXT)),
        KeyBinding::new("ctrl-enter", AddGridRow, Some(GRID_CONTEXT)),
    ]);
    if cfg!(target_os = "macos") {
        cx.bind_keys([KeyBinding::new("ctrl-z", Undo, Some(GRID_CONTEXT))]);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Position {
    row: usize,
    column: usize,
}

#[derive(Clone, Copy)]
struct Selection {
    anchor: Position,
    cursor: Position,
}

impl Selection {
    fn page_end(rows: usize, cols: usize) -> Option<Position> {
        Some(Position {
            row: rows.checked_sub(1)?,
            column: cols.checked_sub(1)?,
        })
    }

    fn rows(self) -> Range<usize> {
        self.anchor.row.min(self.cursor.row)..self.anchor.row.max(self.cursor.row) + 1
    }

    fn columns(self) -> Range<usize> {
        self.anchor.column.min(self.cursor.column)..self.anchor.column.max(self.cursor.column) + 1
    }

    fn contains(self, position: Position) -> bool {
        self.rows().contains(&position.row) && self.columns().contains(&position.column)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Owner {
    Object(TableRef),
    Query,
}

impl Owner {
    fn editable_profile(self) -> Option<usize> {
        self.table().map(|table| table.profile)
    }

    fn table(self) -> Option<TableRef> {
        match self {
            Self::Object(table) => Some(table),
            Self::Query => None,
        }
    }
}

type RowMarker = (usize, Option<Kind>);

pub(super) struct ResultsView {
    source: Arc<Results>,
    limited: bool,
    export: Option<export::ExportJob>,
    columns: Vec<Column>,
    column_icons: Vec<ExplorerIcon>,
    page: Page,
    display_rows: Vec<DisplayRow>,
    object_rows: Option<Vec<RowMarker>>,
    object_data: Option<Page>,
    defaults: GridDefaults,
    page_size: usize,
    dock: Dock,
    sort: Option<sort::Sort>,
    bar: clauses::Bar,
    show_types: bool,
    stripes: bool,
    panel: Option<Panel>,
    chart_column: Option<usize>,
    color_values: bool,
    filter_editor: Option<filter::FilterEditor>,
    filters: std::collections::BTreeMap<usize, filter::ColumnFilter>,
    query_order: Option<Arc<[usize]>>,
    pending_sort: Option<Task<()>>,
    selection: Option<Selection>,
    find: Option<find::ResultFind>,
    find_history: Vec<SharedString>,
    last_find: SharedString,
    editing: Option<CellEditor>,
    focus: FocusHandle,
    rows_scroll: UniformListScrollHandle,
    columns_scroll: ScrollHandle,
    copy_status: Option<&'static str>,
    owner: Owner,
    workbench: WeakEntity<Workbench>,
}

struct CellEditor {
    row: Option<usize>,
    display_column: usize,
    table: TableRef,
    column: usize,
    original: Record,
    input: Entity<InputState>,
    _events: Subscription,
}

impl ResultsView {
    pub(super) fn new(
        source: Results,
        owner: Owner,
        workbench: WeakEntity<Workbench>,
        defaults: GridDefaults,
        cx: &mut Context<Self>,
    ) -> Self {
        let page = if defaults.size() == PAGE_ROWS {
            source.page(0)
        } else {
            source.page_with_size(0, None, defaults.size())
        };
        Self {
            columns: source.columns(),
            column_icons: Vec::new(),
            limited: false,
            display_rows: display_cache(&page),
            page,
            object_rows: None,
            object_data: None,
            defaults,
            page_size: defaults.size(),
            dock: defaults.dock,
            sort: None,
            bar: Default::default(),
            show_types: defaults.show_types,
            stripes: defaults.stripes,
            panel: None,
            chart_column: None,
            color_values: defaults.color_values,
            filter_editor: None,
            filters: Default::default(),
            query_order: None,
            pending_sort: None,
            source: Arc::new(source),
            export: None,
            selection: None,
            find: None,
            find_history: Vec::new(),
            last_find: SharedString::default(),
            editing: None,
            focus: cx.focus_handle(),
            rows_scroll: UniformListScrollHandle::new(),
            columns_scroll: ScrollHandle::new(),
            copy_status: None,
            owner,
            workbench,
        }
    }

    pub(super) fn live(
        result: crate::desktop::live_catalog::read::ReadResults,
        engine: super::Engine,
        workbench: WeakEntity<Workbench>,
        defaults: GridDefaults,
        cx: &mut Context<Self>,
    ) -> Self {
        let columns = result.columns.into_iter().map(|column| Column {
            name: column.name.into(),
            data_type: column.data_type,
            width: 180.,
        });
        let rows = result
            .rows
            .into_iter()
            .map(|row| row.into_iter().map(|cell| cell.map(Into::into)).collect())
            .collect();
        let source = Results::snapshot(engine, columns.collect(), rows);
        let mut view = Self::new(source, Owner::Query, workbench, defaults, cx);
        view.limited = result.limited;
        view
    }

    pub(super) fn set_structure_icons(
        &mut self,
        columns: &[crate::desktop::live_catalog::read::StructureColumn],
    ) {
        if columns
            .iter()
            .map(|c| c.name.as_str())
            .eq(self.columns.iter().map(|c| c.name.as_ref()))
        {
            self.column_icons = columns
                .iter()
                .map(|c| {
                    if c.primary_key > 0 {
                        ExplorerIcon::Primary
                    } else if c.nullable {
                        ExplorerIcon::Column
                    } else {
                        ExplorerIcon::Required
                    }
                })
                .collect();
        }
    }

    pub(super) fn can_auto_refresh(&self, window: &Window, cx: &App) -> bool {
        self.selection.is_none()
            && self.find.is_none()
            && self.pending_sort.is_none()
            && self.export.is_none()
            && self.filter_editor.is_none()
            && !self.bar.focused(window, cx)
    }

    pub(super) fn restore_view(
        &mut self,
        previous: &Self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_types = previous.show_types;
        self.dock = previous.dock;
        if self.page_size != previous.page_size {
            self.page_size = previous.page_size;
            self.show_query_page(0, cx);
        }
        self.stripes = previous.stripes;
        self.color_values = previous.color_values;
        self.panel = previous.panel;
        if self
            .columns
            .iter()
            .map(|c| (&c.name, c.data_type))
            .ne(previous.columns.iter().map(|c| (&c.name, c.data_type)))
        {
            return;
        }
        self.columns.clone_from(&previous.columns);
        self.chart_column = previous.chart_column;
        self.sort.clone_from(&previous.sort);
        self.filters.clone_from(&previous.filters);
        self.bar.clone_from(&previous.bar);
        if self.sort.is_some() || self.has_filters() {
            self.page.rows.clear();
            self.display_rows.clear();
            self.refresh_order(window, cx);
        }
    }

    pub(super) fn entry_focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn set_object_page(
        &mut self,
        (mut page, mut rows, columns): (Page, Vec<RowMarker>, Vec<Column>),
        cx: &mut Context<Self>,
    ) {
        self.filter_editor = None;
        self.filters = std::mem::take(&mut self.filters)
            .into_iter()
            .filter_map(|(index, filter)| {
                let previous = self.columns.get(index)?;
                let index = columns.iter().position(|column| {
                    column.name == previous.name && column.data_type == filter.kind
                })?;
                Some((index, filter))
            })
            .collect();
        if columns.len() != self.columns.len()
            || columns
                .iter()
                .zip(&self.columns)
                .any(|(a, b)| a.name != b.name || a.data_type != b.data_type)
        {
            self.bar = clauses::Bar::default();
            self.chart_column = None;
        }
        if self.has_filters() {
            (page.rows, rows) = std::mem::take(&mut page.rows)
                .into_iter()
                .zip(std::mem::take(&mut rows))
                .filter(|(cells, _)| {
                    self.filters
                        .iter()
                        .all(|(column, filter)| filter.matches(&cells[*column]))
                        && self
                            .bar
                            .conditions
                            .iter()
                            .all(|c| c.matches(|i| cells[i].clone()))
                })
                .unzip();
        }
        if let Some(sort) = &mut self.sort {
            let name = self.columns.get(sort.column).map(|column| &column.name);
            if let Some(column) = columns.iter().position(|column| Some(&column.name) == name) {
                sort.column = column;
                for extra in self.bar.extra.iter().rev() {
                    sort::reorder_table(
                        &mut page.rows,
                        &mut rows,
                        extra,
                        columns[extra.column].data_type,
                    );
                }
                sort::reorder_table(&mut page.rows, &mut rows, sort, columns[column].data_type);
            } else {
                self.sort = None;
            }
        }
        self.columns = columns;
        let visible = paging::slice(&page, 0, self.page_size);
        self.object_data = Some(page);
        let page = visible;
        self.display_rows = display_cache(&page);
        self.page = page;
        self.object_rows = Some(rows);
        self.selection = None;
        self.editing = None;
        self.refresh_find(false, cx);
        self.copy_status = None;
        cx.notify();
    }

    fn workspace_page(&self, source: &Rows) -> (Page, Vec<RowMarker>, Vec<Column>) {
        let (page, markers) = if self
            .owner
            .table()
            .is_some_and(|table| relational(table.engine))
        {
            source.committed_grid()
        } else {
            source.grid()
        };
        (page, markers, source.columns())
    }

    pub(super) fn set_workspace_rows(&mut self, source: &Rows, cx: &mut Context<Self>) {
        let recovery = self.editing.take_if(|edit| edit.row.is_none());
        self.set_object_page(self.workspace_page(source), cx);
        self.column_icons = (0..self.columns.len())
            .map(|i| {
                if i == 0 {
                    ExplorerIcon::Primary
                } else if source.required(i) {
                    ExplorerIcon::Required
                } else {
                    ExplorerIcon::Column
                }
            })
            .collect();
        self.editing = recovery;
    }

    pub(super) fn retrieved_rows(&self) -> (usize, bool) {
        (self.source.len(), self.limited)
    }

    fn grid_surface(&self, cx: &App) -> Hsla {
        if matches!(self.owner, Owner::Query)
            && let Some(owner) = self.workbench.upgrade()
        {
            return owner
                .read(cx)
                .preferences
                .appearance
                .output_colors(cx.theme())
                .surface;
        }
        cx.theme().table
    }

    pub(super) fn is_empty(&self) -> bool {
        self.total() == 0 && !self.has_filters()
    }

    fn row_slot(&self, row: usize) -> Option<usize> {
        self.visible_markers()?
            .get(self.page_row(row))
            .map(|(slot, _)| *slot)
    }
    fn visible_markers(&self) -> Option<&[RowMarker]> {
        paging::markers(self.full_page(), self.object_rows.as_deref()?)
    }
    fn row_for_slot(&self, slot: usize) -> Option<usize> {
        self.visible_markers()?
            .iter()
            .position(|(id, _)| *id == slot)
            .and_then(|index| self.display_row(index))
    }
    pub(super) fn refresh_inline_rows(&mut self, rows: &Rows, cx: &mut Context<Self>) {
        let selection = self.selection;
        let selected_slot = selection.and_then(|selection| self.row_slot(selection.cursor.row));
        let editing = self.editing.take();
        let old_start = self.page.start;
        self.set_workspace_rows(rows, cx);
        let slot = editing.as_ref().map(|e| e.original.slot).or(selected_slot);
        let anchor = slot
            .and_then(|slot| {
                self.object_rows
                    .as_ref()?
                    .iter()
                    .position(|(id, _)| *id == slot)
            })
            .unwrap_or(old_start);
        let page = anchor.min(self.total().saturating_sub(1)) / self.page_size;
        if page > 0 {
            self.show_query_page(page, cx);
        }

        // Keep an editor attached to the original record if another grid refreshes the sort.
        if let Some(mut edit) = editing {
            edit.row = self.row_for_slot(edit.original.slot);
            self.editing = Some(edit);
        }
        self.selection = if self.page_size < self.total()
            || self.page.start != old_start
            || self.find.is_some()
            || self.sort.is_some()
            || self.has_filters()
        {
            selection.filter(|s| s.cursor == s.anchor).and_then(|s| {
                let row = self.row_for_slot(selected_slot?)?;
                let position = Position {
                    row,
                    column: s.cursor.column,
                };
                Some(Selection {
                    anchor: position,
                    cursor: position,
                })
            })
        } else {
            selection
        }
        .filter(|selection| {
            [selection.anchor, selection.cursor].iter().all(|position| {
                position.row < self.page.rows.len() && position.column < self.columns.len()
            })
        });
    }

    fn edit_target(
        &self,
        position: Position,
        cx: &App,
    ) -> Result<(TableRef, usize, Record), Issue> {
        let table = self
            .owner
            .table()
            .filter(|_| self.grid())
            .ok_or(Issue::Denied)?;
        let slot = self.row_slot(position.row).ok_or(Issue::Missing)?;
        let view = self.workbench.upgrade().ok_or(Issue::Missing)?;
        let profile = &view.read(cx).profiles[table.profile];
        if !profile.has_table(table) {
            return Err(Issue::Stale);
        }
        let rows = profile.rows_for(table.id).ok_or(Issue::Missing)?;
        let column = position.column;
        let record = rows.committed_inline_record(&profile.target_for(table.id), slot, column)?;
        Ok((table, column, record))
    }

    fn begin_inline(
        &mut self,
        position: Position,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (table, column, original) = match self.edit_target(position, cx) {
            Ok(target) => target,
            Err(Issue::Denied | Issue::Missing) => return false,
            Err(issue) => {
                self.inline_feedback(Err(issue), cx);
                return true;
            }
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(original.values[column].clone())
                .validate(|text, _| text.len() <= VALUE_BYTES)
        });
        let focus = input.read(cx).focus_handle(cx);
        let events = cx.subscribe_in(&input, window, |view, input, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                view.finish_inline(input.read(cx).value().to_string(), window, cx);
            }
        });
        let row = self.page_row(position.row);
        self.dismiss_find(cx);
        self.editing = Some(CellEditor {
            row: Some(row),
            display_column: position.column,
            table,
            column,
            original,
            input: input.clone(),
            _events: events,
        });
        window.on_next_frame(move |window, cx| {
            focus.focus(window, cx);
            input.update(cx, |input, cx| input.select_all(window, cx));
        });
        cx.notify();
        true
    }

    pub(super) fn unsaved_edit(&self, cx: &App) -> Option<(EntityId, SharedString)> {
        let edit = self.editing.as_ref()?;
        let text = edit.input.read(cx).value();
        (text != edit.original.values[edit.column]).then_some((edit.input.entity_id(), text))
    }

    pub(super) fn save_inline_on_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.unsaved_edit(cx)
            .is_none_or(|(_, text)| self.finish_inline(text.to_string(), window, cx))
    }

    fn finish_inline(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = &self.editing else {
            return true;
        };
        if edit.row.is_none() {
            self.copy_status =
                Some("This row no longer exists. Its unsaved text is still available.");
            cx.notify();
            return false;
        }
        let result = self.apply_inline(edit.table, &edit.original, edit.column, value, window, cx);
        if result.is_ok() {
            self.editing = None;
            self.focus.focus(window, cx);
        }
        let saved = result.is_ok();
        self.inline_feedback(result, cx);
        saved
    }

    fn apply_inline(
        &self,
        table: TableRef,
        original: &Record,
        column: usize,
        value: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Issue> {
        let owner = self.workbench.clone();
        self.workbench
            .update(cx, |view, cx| {
                let index = table.profile;
                let profile = &mut view.profiles[index];
                if !profile.has_table(table) {
                    return Err(Issue::Stale);
                }
                let target = profile.target_for(table.id);
                profile
                    .rows_for_mut(table.id)
                    .commit_inline(&target, original, column, value)?;
                view.persist_session(window, cx);
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |view, cx| view.refresh_inline_grids(index, cx));
                });
                Ok(())
            })
            .unwrap_or(Err(Issue::Missing))
    }

    fn step_history(&mut self, redo: bool, window: &Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || self.editing.is_some() {
            return;
        }
        let Some(table) = self.owner.table() else {
            return;
        };
        let owner = self.workbench.clone();
        let result = self
            .workbench
            .update(cx, |view, cx| {
                let index = table.profile;
                let profile = &mut view.profiles[index];
                if !profile.has_table(table) {
                    return Err(Issue::Stale);
                }
                let target = profile.target_for(table.id);
                profile.rows_for_mut(table.id).step_history(&target, redo)?;
                view.persist_session(window, cx);
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |view, cx| view.refresh_inline_grids(index, cx));
                });
                Ok(())
            })
            .unwrap_or(Err(Issue::Missing));
        if result == Err(Issue::Empty) {
            self.copy_status = Some(if redo {
                "No changes to redo."
            } else {
                "No changes to undo."
            });
            cx.notify();
        } else {
            self.inline_feedback(result, cx);
        }
    }

    fn paste_cell(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(selection) = self.selection else {
            return;
        };
        if selection.anchor != selection.cursor {
            self.copy_status = Some("Select one cell to paste a value.");
            cx.notify();
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let result =
            self.edit_target(selection.cursor, cx)
                .and_then(|(table, column, original)| {
                    self.apply_inline(table, &original, column, text, window, cx)
                });
        self.inline_feedback(result, cx);
    }

    fn inline_feedback(&mut self, result: Result<(), Issue>, cx: &mut Context<Self>) {
        self.copy_status = result.err().map(|issue| match issue {
            Issue::Empty => "No changes to review.",
            Issue::Stale => "The row changed or has staged edits. Refresh the grid and try again.",
            Issue::Invalid => "Enter a valid value in this cell.",
            _ => issue.message(),
        });
        cx.notify();
    }

    fn total(&self) -> usize {
        self.object_rows.as_ref().map_or_else(
            || {
                self.query_order
                    .as_ref()
                    .map_or_else(|| self.source.len(), |order| order.len())
            },
            Vec::len,
        )
    }

    fn has_filters(&self) -> bool {
        !self.filters.is_empty() || !self.bar.conditions.is_empty()
    }
    fn grid(&self) -> bool {
        self.source.layout() == Layout::Grid
    }

    fn selection_changed(&mut self, cx: &mut Context<Self>) {
        self.copy_status = None;
        cx.notify();
    }

    fn select(&mut self, cursor: Position, extend: bool, cx: &mut Context<Self>) {
        let anchor = self
            .selection
            .filter(|_| extend)
            .map_or(cursor, |s| s.anchor);
        self.selection = Some(Selection { anchor, cursor });
        self.selection_changed(cx);
    }

    fn select_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return;
        }
        let cols = if self.grid() { self.columns.len() } else { 1 };
        if let Some(cursor) = Selection::page_end(self.page.rows.len(), cols) {
            self.focus.focus(window, cx);
            self.selection = Some(Selection {
                anchor: Position::default(),
                cursor,
            });
            self.selection_changed(cx);
        }
    }

    fn select_axis(
        &mut self,
        row: Option<usize>,
        column: Option<usize>,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_some() {
            return;
        }
        let Some(end) = Selection::page_end(self.page.rows.len(), self.columns.len()) else {
            return;
        };
        let prior = self
            .selection
            .filter(|_| extend)
            .map(|selection| selection.anchor);
        let anchor = Position {
            row: row.map_or(0, |row| prior.map_or(row, |anchor| anchor.row)),
            column: column.map_or(0, |column| prior.map_or(column, |anchor| anchor.column)),
        };
        let cursor = Position {
            row: row.unwrap_or(end.row),
            column: column.unwrap_or(end.column),
        };
        self.focus.focus(window, cx);
        self.selection = Some(Selection { anchor, cursor });
        self.selection_changed(cx);
    }

    fn scroll_to(&self, position: Position) {
        self.rows_scroll
            .scroll_to_item(position.row, ScrollStrategy::Top);
        if self.grid() {
            let offset = viewport::reveal_column(
                &self.columns,
                position.column,
                self.row_number_width(),
                -self.columns_scroll.offset().x,
                self.columns_scroll.bounds().size.width,
            );
            self.columns_scroll.set_offset(point(-offset, px(0.)));
        }
    }

    fn change_page(&mut self, direction: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() || self.pending_sort.is_some() {
            return;
        }
        let index = self.page.start / self.page_size;
        let last = self.total().saturating_sub(1) / self.page_size;
        let next = index.saturating_add_signed(direction).min(last);
        if next == index {
            return;
        }
        self.focus.focus(window, cx);
        self.show_query_page(next, cx);
    }

    fn show_query_page(&mut self, index: usize, cx: &mut Context<Self>) {
        self.page = if let Some(data) = &self.object_data {
            paging::slice(data, index, self.page_size)
        } else {
            self.source
                .page_with_size(index, self.query_order.as_deref(), self.page_size)
        };
        self.display_rows = display_cache(&self.page);
        self.rows_scroll
            .scroll_to_item_strict(0, ScrollStrategy::Top);
        self.selection = None;
        self.refresh_find(true, cx);
        self.selection_changed(cx);
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if !self.focus.is_focused(window) || self.editing.is_some() {
            return;
        }
        if cfg!(target_os = "macos")
            && modifiers.control
            && !modifiers.platform
            && !modifiers.shift
            && !modifiers.alt
            && key == "v"
            && self.owner.editable_profile().is_some()
        {
            self.paste_cell(window, cx);
            cx.stop_propagation();
            return;
        }
        if key == "escape" && self.find.is_some() {
            self.close_find(window, cx);
            cx.stop_propagation();
            return;
        }
        if modifiers.alt || modifiers.control || modifiers.platform || self.page.rows.is_empty() {
            return;
        }
        let last_row = self.page.rows.len() - 1;
        let last_column = if self.grid() {
            self.columns.len() - 1
        } else {
            0
        };
        let mut cursor = self.selection.map_or(Position::default(), |s| s.cursor);
        match key {
            "escape" if self.selection.is_some() => {
                self.selection = None;
                self.selection_changed(cx);
            }
            "f2" if self.selection.is_some() => {
                self.begin_inline(cursor, window, cx);
            }
            "pageup" => self.change_page(-1, window, cx),
            "pagedown" => self.change_page(1, window, cx),
            "up" | "down" | "left" | "right" | "home" | "end" => {
                if self.selection.is_some() {
                    match key {
                        "up" => cursor.row = cursor.row.saturating_sub(1),
                        "down" => cursor.row = (cursor.row + 1).min(last_row),
                        "left" => cursor.column = cursor.column.saturating_sub(1),
                        "right" => cursor.column = (cursor.column + 1).min(last_column),
                        "home" if self.grid() => cursor.column = 0,
                        "end" if self.grid() => cursor.column = last_column,
                        "home" => cursor.row = 0,
                        "end" => cursor.row = last_row,
                        _ => unreachable!(),
                    }
                }
                self.select(cursor, modifiers.shift, cx);
                self.scroll_to(cursor);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn copy(&mut self, with_headers: bool, cx: &mut Context<Self>) {
        if let Some(selection) = self.selection {
            let headers = (with_headers && self.grid()).then_some(self.columns.as_slice());
            self.copy_status =
                match selection_text(&self.page, self.source.layout(), selection, headers) {
                    Some(payload) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(payload));
                        Some("Copied")
                    }
                    None => Some("Select less data to copy (256 KiB limit)."),
                };
            cx.notify();
        }
    }

    fn preview(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Selection { cursor, .. }) = self.selection else {
            return;
        };
        let row = &self.page.rows[cursor.row];
        let (title, value) = match self.source.layout() {
            Layout::Grid => {
                let column = &self.columns[cursor.column];
                (
                    format!(
                        "{} · {} · Row {}",
                        column.name,
                        column.data_type,
                        self.page.start + self.page_row(cursor.row) + 1
                    ),
                    cell_text(&row[cursor.column]),
                )
            }
            Layout::Documents => (
                format!("Document {}", cell_text(&row[0])),
                cell_text(&row[1]),
            ),
            Layout::Keys => (
                format!("{} · {}", cell_text(&row[0]), cell_text(&row[1])),
                cell_text(&row[2]),
            ),
        };
        let (value, truncated) = prefix(value, PREVIEW_BYTES);
        let width = crate::desktop::dialog::preview_width(value);
        let value = SharedString::from(value.to_owned());
        crate::desktop::dialog::open(window, cx, move |dialog, window, cx| {
            dialog
                .centered()
                .entrance(gpui_kit::component::dialog::DialogEntrance::None)
                .width(width)
                .title(title.clone())
                .child(
                    pane()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("bounded-value")
                                .max_h((window.viewport_size().height * 0.45).min(px(320.)))
                                .overflow_y_scroll()
                                .p(px(6.))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(px(13.))
                                .child(value.clone()),
                        )
                        .children(truncated.then(|| Label::new("Preview limited to 4 KiB."))),
                )
        });
    }

    fn row_number_width(&self) -> Pixels {
        let digits = (self.page.start + self.full_page().rows.len())
            .max(1)
            .ilog10()
            + 1;
        px((digits as f32 * 8. + 10.).max(34.))
    }
    fn column_box(&self, width: Pixels, cx: &App) -> Div {
        div()
            .w(width)
            .flex_shrink_0()
            .min_w_0()
            .px(px(4.))
            .border_r_1()
            .border_color(cx.theme().border)
            .overflow_hidden()
    }

    fn column_icon(&self, index: usize) -> ExplorerIcon {
        self.column_icons
            .get(index)
            .copied()
            .unwrap_or(ExplorerIcon::Column)
    }
    fn header(&self, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .h(px(if self.show_types { 33. } else { 27. }))
            .flex_shrink_0()
            .items_stretch()
            .bg(cx.theme().table_head)
            .text_color(cx.theme().table_head_foreground)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                self.column_box(self.row_number_width(), cx)
                    .id("select-result-page")
                    .role(Role::Button)
                    .aria_label("Select all rows on this page")
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_color(cx.theme().muted_foreground)
                    .on_click(cx.listener(|view, _, window, cx| view.select_page(window, cx))),
            )
            .children(self.columns.iter().enumerate().map(|(position, col)| {
                let direction = self
                    .sort
                    .iter()
                    .chain(self.bar.extra.iter())
                    .find(|sort| sort.column == position)
                    .map(|sort| sort.direction);
                let label = match direction {
                    Some(direction) => {
                        format!("Sort column {}, sorted {}", col.name, direction.label())
                    }
                    None => format!("Sort column {}", col.name),
                };
                let accent = if direction.is_some() {
                    cx.theme().info
                } else {
                    cx.theme().muted_foreground
                };
                let header = self
                    .column_box(px(col.width.max(MIN_COLUMN_WIDTH)), cx)
                    .id(("column-header", position))
                    .when(
                        self.selection
                            .is_some_and(|s| s.columns().contains(&position)),
                        |cell| cell.bg(cx.theme().table_active),
                    )
                    .role(Role::ColumnHeader)
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .line_height(px(if self.show_types { 13. } else { 18. }))
                    .children(Some(
                        self.column_icon(position)
                            .glyph(cx.theme().mode.is_dark(), false),
                    ))
                    .child(hover_hint(
                        div()
                            .id(("sort-column", position))
                            .role(Role::Button)
                            .aria_label(label)
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(|style| style.bg(cx.theme().accent))
                            .hover(|style| style.bg(cx.theme().table_hover))
                            .cursor_pointer()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .truncate()
                                    .child(col.name.clone().into_owned()),
                            )
                            .children(self.show_types.then(|| {
                                div()
                                    .text_size(px(12.))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(col.data_type)
                            }))
                            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                                if event.modifiers().shift {
                                    view.select_axis(None, Some(position), true, window, cx);
                                } else {
                                    view.cycle_sort(position, window, cx);
                                }
                            })),
                        "Click to sort. Shift-click to select the column.",
                        None,
                    ))
                    .child(self.filter_trigger(position, cx))
                    .child(hover_hint(
                        icon_button(
                            ("sort-direction", position),
                            direction.map_or_else(
                                || {
                                    gpui_kit::component::Icon::default()
                                        .path("explorer/sort-pair.svg")
                                },
                                |d| gpui_kit::component::Icon::new(d.icon()),
                            ),
                            format!("Sort {}", col.name),
                        )
                        .size(px(22.))
                        .text_color(accent)
                        .disabled(self.editing.is_some() || self.pending_sort.is_some())
                        .on_click(cx.listener(
                            move |view, _, window, cx| view.cycle_sort(position, window, cx),
                        )),
                        "Sort this column",
                        None,
                    ));
                let results = cx.weak_entity();
                let workbench = self.workbench.clone();
                let table = self.owner.table();
                header
                    .context_menu(move |menu, _, cx| {
                        let results = results.clone();
                        let menu = menu.accessibility_label("Column actions").item(
                            PopupMenuItem::new("Select Column").on_click(move |_, window, cx| {
                                let _ = results.update(cx, |view, cx| {
                                    view.select_axis(None, Some(position), false, window, cx)
                                });
                            }),
                        );
                        let Some(table) = table else { return menu };
                        let Some(view) = workbench.upgrade() else {
                            return menu;
                        };
                        let profile = &view.read(cx).profiles[table.profile];
                        if !profile.has_table(table) || !relational(table.engine) {
                            return menu;
                        }
                        let workbench = workbench.clone();
                        menu.item(
                            crate::desktop::chrome::menu_command(
                                IconName::Columns2,
                                "Open Structure",
                            )
                            .on_click(move |_, window, cx| {
                                let _ = workbench.update(cx, |view, cx| {
                                    if !view.profiles[table.profile].has_table(table) {
                                        return;
                                    }
                                    view.choose_table(table.profile, table.id, cx);
                                    view.profiles[table.profile].show_structure = true;
                                    view.reveal_tab(table.profile, super::Tab::Object, window, cx);
                                });
                            }),
                        )
                    })
                    .into_any_element()
            }))
    }

    fn grid_cell(&self, width: Pixels, cx: &App) -> Div {
        self.column_box(width, cx)
            .relative()
            .flex()
            .items_center()
            .text_size(self.defaults.font())
            .line_height(self.defaults.leading())
    }

    fn focus_edge(cx: &App) -> Div {
        div()
            .absolute()
            .inset_0()
            .border_1()
            .border_color(cx.theme().table_active_border)
    }

    fn selectable(&self, base: Div, position: Position, cx: &Context<Self>) -> Stateful<Div> {
        let slot = self.row_slot(position.row);
        let selection = self.selection.filter(|s| s.contains(position));
        let active = selection.is_some_and(|s| s.cursor == position);
        let found = selection.is_none()
            && self
                .find
                .as_ref()
                .is_some_and(|find| find.matches_cell(position));
        base.id(("result-cell", position.column))
            .relative()
            .cursor_pointer()
            .when(
                self.color_values
                    && selection.is_none()
                    && self.selection.is_some_and(|s| {
                        self.page.rows[s.cursor.row][s.cursor.column]
                            == self.page.rows[position.row][position.column]
                    }),
                |b| b.bg(cx.theme().info.opacity(0.16)),
            )
            .when(found, |base| {
                base.bg(if cx.theme().mode.is_dark() {
                    rgb(0x104957)
                } else {
                    rgb(0xc3edf1)
                })
            })
            .when(selection.is_none() && !found, |base| {
                base.hover(|style| style.bg(cx.theme().table_hover))
            })
            .when(selection.is_some(), |base| {
                base.bg(cx.theme().table_active)
                    .text_color(cx.theme().table_head_foreground)
            })
            .when(active, |base| base.child(Self::focus_edge(cx)))
            .children(selection.filter(|_| !active).map(|selection| {
                let rows = selection.rows();
                let columns = selection.columns();
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .border_color(cx.theme().table_active_border)
                    .when(position.row == rows.start, |edge| edge.border_t_1())
                    .when(position.row + 1 == rows.end, |edge| edge.border_b_1())
                    .when(position.column == columns.start, |edge| edge.border_l_1())
                    .when(position.column + 1 == columns.end, |edge| edge.border_r_1())
            }))
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                if view.editing.as_ref().is_some_and(|edit| edit.row.is_none()) {
                    return;
                }
                let mut position = position;
                if let Some(slot) = slot {
                    let Some(row) = view.row_for_slot(slot) else {
                        return;
                    };
                    position.row = row;
                }
                view.editing = None;
                view.focus.focus(window, cx);
                view.select(position, event.modifiers().shift, cx);
                if event.click_count() == 2 && !view.begin_inline(position, window, cx) {
                    view.preview(window, cx);
                }
            }))
    }

    fn cancel_inline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        self.copy_status = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn removed_row_draft(&self, edit: &CellEditor, cx: &Context<Self>) -> impl IntoElement {
        table_controls(cx)
            .id("removed-row-draft")
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    view.cancel_inline(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(Label::new(
                "This row was removed. Copy your unsaved text before discarding it.",
            ))
            .child(
                Input::new(&edit.input)
                    .small()
                    .flex_1()
                    .min_w(px(120.))
                    .aria_label("Unsaved text for removed row"),
            )
            .child(
                command("discard-removed-row-draft", IconName::Close, "Discard")
                    .h(px(26.))
                    .on_click(cx.listener(|view, _, window, cx| view.cancel_inline(window, cx))),
            )
    }

    fn row(&self, index: usize, visible: &ColumnWindow, cx: &Context<Self>) -> AnyElement {
        let data = &self.page.rows[index];
        let marker = self
            .visible_markers()
            .map(|rows| rows[self.page_row(index)]);
        let staged = marker.and_then(|(_, kind)| kind);
        let line = div()
            .id(("result-row", marker.map_or(index, |(slot, _)| slot)))
            .w_full()
            .when(staged.is_some(), |row| row.bg(cx.theme().muted))
            .when(
                staged.is_none() && self.grid() && self.stripes && index % 2 == 1,
                |row| row.bg(cx.theme().table_even),
            )
            .h(if self.grid() {
                self.defaults.row_height()
            } else {
                RECORD_ROW
            })
            .border_b_1()
            .border_color(cx.theme().border);
        let line = match self.source.layout() {
            Layout::Grid => {
                let display = &self.display_rows[index];
                line.flex()
                    .items_stretch()
                    .child(
                        self.column_box(self.row_number_width(), cx)
                            .id(("result-row-header", index))
                            .role(Role::RowHeader)
                            .aria_label(format!(
                                "Select row {}",
                                self.page.start + self.page_row(index) + 1
                            ))
                            .flex()
                            .items_center()
                            .justify_end()
                            .bg(cx.theme().sidebar)
                            .text_color(cx.theme().muted_foreground.opacity(0.68))
                            .when(
                                self.selection.is_some_and(|s| s.rows().contains(&index)),
                                |b| {
                                    b.bg(cx.theme().table_active)
                                        .text_color(cx.theme().table_head_foreground)
                                },
                            )
                            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                                view.select_axis(
                                    Some(index),
                                    None,
                                    event.modifiers().shift,
                                    window,
                                    cx,
                                )
                            }))
                            .child(if let Some(kind) = staged {
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if kind == Kind::Delete {
                                        cx.theme().danger
                                    } else {
                                        cx.theme().foreground
                                    })
                                    .child(match kind {
                                        Kind::Delete => "−",
                                        Kind::Insert => "+",
                                        _ => "•",
                                    })
                            } else {
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .child((self.page.start + self.page_row(index) + 1).to_string())
                            }),
                    )
                    .when(visible.before > px(0.), |d| {
                        d.child(div().w(visible.before).flex_shrink_0())
                    })
                    .children(visible.columns.clone().map(|column| {
                        let col = &self.columns[column];
                        let value = &data[column];
                        let position = Position { row: index, column };
                        if let Some(edit) = &self.editing
                            && edit.row == Some(index)
                            && edit.display_column == column
                        {
                            return self
                                .grid_cell(px(col.width.max(MIN_COLUMN_WIDTH)), cx)
                                .id(("inline-cell", column))
                                .child(Self::focus_edge(cx))
                                .capture_key_down(cx.listener(
                                    |view, event: &KeyDownEvent, window, cx| {
                                        if event.keystroke.key == "escape" {
                                            view.cancel_inline(window, cx);
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                                .child(
                                    Input::new(&edit.input)
                                        .appearance(false)
                                        .size_full()
                                        .p_0()
                                        .min_w_0()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(self.defaults.font())
                                        .line_height(self.defaults.leading())
                                        .aria_label(format!("Edit {}", col.name)),
                                )
                                .into_any_element();
                        }
                        self.selectable(
                            self.grid_cell(px(col.width.max(MIN_COLUMN_WIDTH)), cx),
                            position,
                            cx,
                        )
                        .child(
                            div()
                                .w_full()
                                .font_family(cx.theme().mono_font_family.clone())
                                .truncate()
                                .when(sort::numeric(col.data_type), |cell| cell.text_right())
                                .when(
                                    value.is_none()
                                        && !self.selection.is_some_and(|s| s.contains(position)),
                                    |cell| cell.text_color(cx.theme().muted_foreground),
                                )
                                .child(display.text(data, column)),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |v, _, w, c| {
                                if v.editing.is_none() && v.pending_sort.is_none() {
                                    v.focus.focus(w, c);
                                    if !v.selection.is_some_and(|s| s.contains(position)) {
                                        v.select(position, false, c);
                                    }
                                }
                            }),
                        )
                        .context_menu(self.cell_menu(position, cx))
                        .into_any_element()
                    }))
            }
            layout => {
                let (identity, value) = match layout {
                    Layout::Documents => {
                        (format!("{} · JSON document", cell_text(&data[0])), &data[1])
                    }
                    Layout::Keys => (
                        format!("{} · {}", cell_text(&data[0]), cell_text(&data[1])),
                        &data[2],
                    ),
                    Layout::Grid => unreachable!(),
                };
                let identity = match staged {
                    Some(kind) => format!("{identity} · Staged {}", kind.label()),
                    None => identity,
                };
                line.child(
                    self.selectable(
                        div()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .w_full()
                            .h_full()
                            .px_3()
                            .overflow_hidden(),
                        Position {
                            row: index,
                            column: 0,
                        },
                        cx,
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .font_family(cx.theme().mono_font_family.clone())
                            .truncate()
                            .child(identity),
                    )
                    .child(
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .truncate()
                            .child(inline(cell_text(value))),
                    ),
                )
            }
        };
        if !self.grid()
            && let (Some(table), Some((row, kind))) = (self.owner.table(), marker)
            && kind != Some(Kind::Delete)
        {
            let workbench = self.workbench.clone();
            line.context_menu(move |menu, _, cx| {
                let Some(view) = workbench.upgrade() else {
                    return menu;
                };
                let profile = &view.read(cx).profiles[table.profile];
                if !profile.has_table(table)
                    || !profile.rows_for(table.id).is_some_and(Rows::can_stage)
                    || !Action::Edit(row).allowed_for(&profile.draft)
                {
                    return menu;
                }
                [
                    (
                        Action::Edit(row),
                        IconName::Pencil,
                        Action::Edit(row).label(table.engine),
                    ),
                    (
                        Action::Delete(row),
                        IconName::Trash,
                        if relational(table.engine) {
                            "Delete row…".to_owned()
                        } else {
                            "Stage deletion…".to_owned()
                        },
                    ),
                ]
                .into_iter()
                .fold(
                    menu.accessibility_label("Row actions"),
                    |menu, (action, icon, label)| {
                        let workbench = workbench.clone();
                        menu.item(crate::desktop::chrome::menu_command(icon, label).on_click(
                            move |_, window, cx| {
                                let _ = workbench.update(cx, |view, cx| {
                                    view.open_row_tool_for(table, action, window, cx)
                                });
                            },
                        ))
                    },
                )
            })
            .into_any_element()
        } else {
            line.into_any_element()
        }
    }

    fn controls(&self, tools: Option<TableTools>, cx: &Context<Self>) -> Div {
        let (leading, sql) = tools.map_or((None, None), |t| (Some(t.leading), t.sql));
        let left = tool_group()
            .when_some(leading, |g, tools| {
                g.child(tools).child(actions::divider(cx))
            })
            .children(
                self.owner
                    .table()
                    .filter(|_| self.grid())
                    .map(|table| self.editing_tools(table, cx)),
            )
            .children((self.dock == Dock::Toolbar).then(|| self.pager(cx)))
            .when(self.limited, |bar| {
                bar.child(
                    Label::new("Result limit reached").text_color(cx.theme().muted_foreground),
                )
            })
            .child(
                Glyph::Search
                    .button("find-results", "Find on Current Page", cx)
                    .pressed(self.find.is_some(), cx)
                    .unavailable(self.editing.is_some())
                    .on_click(cx.listener(|view, _, window, cx| {
                        if view.find.is_some() {
                            view.close_find(window, cx)
                        } else {
                            view.open_find(window, cx)
                        }
                    })),
            )
            .children(self.grid().then(|| self.view_tools(cx)));
        let right = tool_group()
            .when_some(sql, |g, sql| g.child(sql).child(actions::divider(cx)))
            .child(
                Glyph::Copy
                    .button("result-copy", "Copy selected results", cx)
                    .unavailable(self.selection.is_none())
                    .on_click(cx.listener(|view, _, _, cx| view.copy(false, cx))),
            )
            .children(self.grid().then(|| {
                Glyph::ClipboardCopy
                    .button("result-copy-headers", "Copy with Headers", cx)
                    .unavailable(self.selection.is_none())
                    .on_click(cx.listener(|view, _, _, cx| view.copy(true, cx)))
            }))
            .children((!self.filters.is_empty()).then(|| {
                command("clear-result-filters", IconName::X, "Clear filters")
                    .h(px(26.))
                    .unavailable(self.editing.is_some() || self.pending_sort.is_some())
                    .on_click(cx.listener(|view, _, window, cx| view.clear_filters(window, cx)))
            }))
            .children(
                (self.grid() || matches!(self.owner, Owner::Query)).then(|| self.csv_control(cx)),
            )
            .child(
                Glyph::Eye
                    .button("result-preview", "Preview focused value", cx)
                    .unavailable(self.selection.is_none())
                    .on_click(cx.listener(|view, _, window, cx| view.preview(window, cx))),
            );
        action_bar(left, right, cx)
            .bg(self.grid_surface(cx))
            .children(self.grid().then(|| self.settings_tools(cx)))
    }
}

pub(super) fn tool_group() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .flex_shrink_0()
        .whitespace_nowrap()
}

// Keep the gear anchored while wide groups scroll as a single strip in split panes.
fn action_bar(left: Div, right: Div, cx: &App) -> Div {
    table_controls(cx)
        .flex_nowrap()
        .min_w_0()
        .h(px(34.))
        .bg(cx.theme().table)
        .gap(px(4.))
        .px_2()
        .child(ToolStrip { left, right })
}

#[derive(IntoElement)]
struct ToolStrip {
    left: Div,
    right: Div,
}

fn toolbar_step(offset: Pixels, width: Pixels, max: Pixels, forward: bool) -> Pixels {
    // Leave some overlap so an action at the cut edge becomes fully visible.
    let step = (width - px(56.)).max(width / 2.);
    (if forward {
        offset - step
    } else {
        offset + step
    })
    .clamp(-max, px(0.))
}

impl RenderOnce for ToolStrip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::base::ElementExt;
        let state = window.use_state(cx, |_, _| {
            (ScrollHandle::new(), std::cell::Cell::new(false))
        });
        let (scroll, visible) = state.read(cx);
        let arrows = visible.get();
        let button = |forward| {
            let handle = scroll.clone();
            let (id, icon, label) = if forward {
                (
                    "toolbar-forward",
                    IconName::ChevronRight,
                    "Scroll toolbar right",
                )
            } else {
                ("toolbar-back", IconName::ChevronLeft, "Scroll toolbar left")
            };
            hover_hint(icon_button(id, icon, label), label, None)
                .size(px(22.))
                .on_click(move |_, window, _| {
                    let x = toolbar_step(
                        handle.offset().x,
                        handle.bounds().size.width,
                        handle.max_offset().x,
                        forward,
                    );
                    handle.set_offset(point(x, px(0.)));
                    window.refresh();
                })
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .child(action_strip(self.left, self.right).track_scroll(scroll))
            .when(arrows, |bar| {
                bar.child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .w(px(44.))
                        .child(button(false))
                        .child(button(true)),
                )
            })
            .on_prepaint(move |_, window, cx| {
                let (scroll, visible) = state.read(cx);
                // Discount the space reserved by the arrows when resizing back.
                let overflow = scroll.max_offset().x > if arrows { px(44.) } else { px(0.) };
                if visible.replace(overflow) != overflow {
                    window.request_animation_frame();
                }
            })
    }
}

fn action_strip(left: Div, right: Div) -> Stateful<Div> {
    div()
        .id("grid-action-strip")
        .flex()
        .flex_nowrap()
        .items_center()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_x_scroll()
        .child(left)
        .child(div().flex_1().min_w(px(8.)))
        .child(right)
}

pub(super) struct TableTools {
    pub leading: Div,
    pub sql: Option<gpui_kit::component::button::Button>,
}
impl TableTools {
    pub fn standalone(self, cx: &App) -> Div {
        action_bar(self.leading, tool_group().children(self.sql), cx)
    }
    pub fn with_grid(self, grid: Entity<ResultsView>) -> impl IntoElement {
        TableGrid { grid, tools: self }
    }
}

// A table contributes its own controls without storing callbacks in the grid.
// Keep the result entity as the view identity for focus, selection and redraws.
struct TableGrid {
    grid: Entity<ResultsView>,
    tools: TableTools,
}
impl IntoElement for TableGrid {
    type Element = ViewElement<Self>;
    fn into_element(self) -> Self::Element {
        ViewElement::new(self)
    }
}
impl View for TableGrid {
    fn entity_id(&self) -> Option<EntityId> {
        Some(self.grid.entity_id())
    }
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.grid.update(cx, |view, cx| {
            view.render_grid(Some(self.tools), window, cx)
        })
    }
}

impl Render for ResultsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_grid(None, window, cx)
    }
}
impl ResultsView {
    fn render_grid(
        &mut self,
        tools: Option<TableTools>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let grid = self.grid();
        let keyboard_focused = self.selection.is_none()
            && window.last_input_was_keyboard()
            && self.focus.is_focused(window);
        let width = self.columns.iter().fold(self.row_number_width(), |w, col| {
            w + px(col.width.max(MIN_COLUMN_WIDTH))
        });
        let row_height = if grid {
            self.defaults.row_height()
        } else {
            RECORD_ROW
        };
        let row_count = self.page.rows.len();
        let scroll_tail = if row_count == 0 {
            0
        } else {
            self.dock.scroll_tail(row_height)
        };
        let rows = uniform_list(
            "result-rows",
            row_count + scroll_tail,
            cx.processor(move |view, range: Range<usize>, window, cx| {
                // Compute once per list pass, including after horizontal scroll.
                let visible = ColumnWindow::for_grid(view, window);
                range
                    .map(|row| {
                        if row < row_count {
                            view.row(row, &visible, cx)
                        } else {
                            div().h(row_height).into_any_element()
                        }
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.rows_scroll)
        .flex_1()
        .min_h_0()
        .w_full();
        // A zero flex basis would collapse the scroll extent to the viewport.
        // The body must keep the full width even when only a few cells are mounted.
        let body = pane()
            .when(grid, |body| {
                body.flex_none()
                    .w(width)
                    .min_w_full()
                    .child(self.header(cx))
            })
            .when(!grid, |body| body.flex_1().w_full())
            .when(!self.page.rows.is_empty(), |body| body.child(rows))
            .when(
                self.page.rows.is_empty() && self.has_filters() && self.find.is_none(),
                |body| {
                    body.child(
                        div()
                            .px_3()
                            .py_2()
                            .text_color(cx.theme().muted_foreground)
                            .child("No rows match the filters."),
                    )
                },
            );
        let main = pane()
            .flex_1()
            .relative()
            .when(grid && self.find.is_none() && !self.bar.hidden, |body| {
                body.child(self.clause_bar(window, cx))
            })
            .children(
                self.editing
                    .as_ref()
                    .filter(|edit| edit.row.is_none())
                    .map(|edit| self.removed_row_draft(edit, cx)),
            )
            .children(self.find.as_ref().map(|find| self.find_bar(find, cx)))
            .child(
                div()
                    .id("results-data")
                    .track_focus(&self.focus)
                    .tab_stop(true)
                    .key_context(RESULT_CONTEXT)
                    .on_action(cx.listener(|view, _: &SelectAll, window, cx| {
                        if view.focus.is_focused(window) {
                            view.select_page(window, cx);
                        }
                    }))
                    .on_action(cx.listener(|view, _: &Search, window, cx| {
                        if view.focus.is_focused(window) {
                            view.open_find(window, cx);
                        }
                    }))
                    .on_action(cx.listener(|view, _: &Copy, window, cx| {
                        if view.focus.is_focused(window) && view.editing.is_none() {
                            view.copy(false, cx);
                        } else {
                            cx.propagate();
                        }
                    }))
                    .on_action(cx.listener(|view, _: &EditGridCell, window, cx| {
                        if let Some(cursor) = view.grid_shortcut_target(window)
                            && !view.begin_inline(cursor, window, cx)
                        {
                            view.preview(window, cx);
                        }
                    }))
                    .on_action(cx.listener(|view, _: &ShowGridRecord, window, cx| {
                        if view.grid() && view.grid_shortcut_target(window).is_some() {
                            view.show_cell_panel(Panel::Record, cx);
                        }
                    }))
                    .on_action(cx.listener(|view, _: &ShowGridValue, window, cx| {
                        if view.grid()
                            && let Some(cursor) = view.grid_shortcut_target(window)
                        {
                            view.select(cursor, false, cx);
                            view.show_cell_panel(Panel::Value, cx);
                        }
                    }))
                    .when(
                        self.owner
                            .table()
                            .is_some_and(|table| relational(table.engine)),
                        |grid| {
                            grid.key_context("DataStudioResults DataStudioTableGrid")
                                .on_action(cx.listener(|view, _: &Paste, window, cx| {
                                    if view.grid_shortcut_target(window).is_some() {
                                        view.paste_cell(window, cx);
                                    } else {
                                        cx.propagate();
                                    }
                                }))
                                .on_action(cx.listener(|view, _: &AddGridRow, window, cx| {
                                    if view.focus.is_focused(window) {
                                        view.add_grid_row(window, cx);
                                    }
                                }))
                                .on_action(cx.listener(|view, _: &Undo, window, cx| {
                                    view.step_history(false, window, cx)
                                }))
                                .on_action(cx.listener(|view, _: &Redo, window, cx| {
                                    view.step_history(true, window, cx)
                                }))
                        },
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, _, window, cx| {
                            if view.editing.is_none() {
                                view.focus.focus(window, cx);
                            }
                        }),
                    )
                    .on_key_down(cx.listener(Self::key_down))
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .bg(self.grid_surface(cx))
                    .text_color(cx.theme().table_head_foreground)
                    .text_size(px(13.))
                    .child(
                        div()
                            .id("results-scroll")
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .when(grid, |surface| {
                                surface
                                    .overflow_x_scroll()
                                    .track_scroll(&self.columns_scroll)
                            })
                            .child(body),
                    )
                    .children(keyboard_focused.then(|| {
                        div()
                            .absolute()
                            .inset_0()
                            .border_1()
                            .border_color(cx.theme().ring)
                    })),
            )
            .children(self.dock.overlay(|| self.pager(cx)));
        pane()
            .size_full()
            .child(self.controls(tools, cx))
            .children(self.copy_status.map(|status| {
                div()
                    .px_2()
                    .py_1()
                    .text_size(px(12.))
                    .child(Label::new(status))
            }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(main)
                    .children(self.panel.filter(|_| grid).map(|p| self.inspector(p, cx))),
            )
            .children(
                self.chart_column
                    .filter(|i| *i < self.columns.len() && !self.page.rows.is_empty())
                    .map(|i| self.line_chart(i, cx)),
            )
    }
}

fn cell_text(cell: &Cell) -> &str {
    cell.as_deref().unwrap_or("NULL")
}

fn prefix(text: &str, max_bytes: usize) -> (&str, bool) {
    if text.len() <= max_bytes {
        return (text, false);
    }
    (&text[..text.floor_char_boundary(max_bytes)], true)
}

fn inline(value: &str) -> String {
    let (text, truncated) = prefix(value, INLINE_BYTES);
    let mut text = text.replace(['\n', '\r', '\t'], " ");
    if truncated {
        text.push('…');
    }
    text
}

fn write_tsv(out: &mut String, value: &str) {
    if value.contains(['\t', '\n', '\r', '"']) {
        let _ = write!(out, "\"{}\"", value.replace('"', "\"\""));
    } else {
        out.push_str(value);
    }
}

fn selection_text(
    page: &Page,
    layout: Layout,
    selection: Selection,
    headers: Option<&[Column]>,
) -> Option<String> {
    let mut out = String::new();
    if let Some(headers) = headers {
        for (index, heading) in headers[selection.columns()].iter().enumerate() {
            if index > 0 {
                out.push('\t');
            }
            write_tsv(&mut out, &heading.name);
            if out.len() >= COPY_BYTES {
                return None;
            }
        }
        out.push('\n');
    }
    for (line, row) in page.rows[selection.rows()].iter().enumerate() {
        if line > 0 {
            out.push('\n');
        }
        if layout == Layout::Documents {
            out.push_str(cell_text(&row[1]));
        } else {
            let columns = if layout == Layout::Keys {
                0..row.len()
            } else {
                selection.columns()
            };
            for (index, col) in columns.enumerate() {
                if index > 0 {
                    out.push('\t');
                }
                write_tsv(&mut out, cell_text(&row[col]));
                if out.len() > COPY_BYTES {
                    return None;
                }
            }
        }
        if out.len() > COPY_BYTES {
            return None;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{
        COPY_BYTES, Layout, PAGE_ROWS, PREVIEW_BYTES, Page, Position, Results, Selection, inline,
        prefix, selection_text,
    };

    #[test]
    fn grid_defaults_keep_legacy_pages_and_bound_imported_values() {
        use super::{GRID_ROW, GridDefaults, px};
        let mut grid: GridDefaults = serde_json::from_str("{}").unwrap();
        assert_eq!(grid.size(), PAGE_ROWS);
        assert_eq!(grid.row_height(), GRID_ROW);
        grid.page_size = 0;
        assert_eq!(grid.size(), 1);
        grid.limit = false;
        assert_eq!(grid.size(), 1000);
        grid.limit = true;
        grid.page_size = u16::MAX;
        grid.custom_font = true;
        grid.font_size = u16::MAX;
        grid.line_height = 1;
        assert_eq!(grid.size(), 1000);
        assert_eq!(grid.font(), px(22.));
        assert_eq!(grid.leading(), px(24.));
        assert_eq!(grid.row_height(), px(33.));
    }

    #[test]
    fn toolbar_steps_reach_both_ends_and_overlap_in_small_panes() {
        use super::{px, toolbar_step};
        assert_eq!(toolbar_step(px(0.), px(100.), px(80.), true), px(-50.));
        assert_eq!(toolbar_step(px(-50.), px(100.), px(80.), true), px(-80.));
        assert_eq!(toolbar_step(px(-80.), px(100.), px(80.), false), px(-30.));
        assert_eq!(toolbar_step(px(-30.), px(100.), px(80.), false), px(0.));
        assert_eq!(toolbar_step(px(-30.), px(600.), px(0.), true), px(0.));
    }

    #[test]
    fn narrow_table_toolbar_scrolls_without_wrapping_or_squeezing_groups() {
        use gpui_kit::{FlexWrap, Overflow, Styled};
        let mut group = super::tool_group();
        assert_eq!(group.style().flex_shrink, Some(0.));
        let mut strip = super::action_strip(group, super::tool_group());
        assert_eq!(strip.style().flex_wrap, Some(FlexWrap::NoWrap));
        assert_eq!(strip.style().overflow.x, Some(Overflow::Scroll));
        assert_ne!(strip.style().overflow.y, Some(Overflow::Scroll));
    }

    #[test]
    fn grid_caches_visible_text_without_changing_raw_cells() {
        use super::display_cache;
        let page = Page::from_rows(
            0,
            vec![vec![Some("a	b".into()), None], vec![Some("unseen".into())]],
        );
        let cache = display_cache(&page);
        assert!(cache.iter().all(|row| row.is_empty()));
        let visible = |i| cache[0].text(&page.rows[0], i);
        assert_eq!(visible(0).as_ref(), "a b");
        assert_eq!(visible(1).as_ref(), "NULL");
        assert_eq!(page.rows[0][0].as_deref(), Some("a	b"));
        assert!(cache[1].is_empty());
        assert!(display_cache(&page).iter().all(|row| row.is_empty()));
    }

    #[test]
    #[ignore = "manual release timing, without painting or GPU timing"]
    fn time_grid_text_preparation() {
        use super::display_cache;
        use crate::desktop::{demo::query::plan, profile::ProfileDraft};
        use std::{hint::black_box, time::Instant};

        let page = plan(&ProfileDraft::default(), "SELECT * FROM customers_large")
            .unwrap()
            .run()
            .page(0);
        let visible = 18;
        let redraws = 12_000;
        let measure = |cached| {
            let cache = display_cache(&page);
            let start = Instant::now();
            for frame in 0..redraws {
                let first = frame % (page.rows.len() - visible + 1);
                for index in first..first + visible {
                    let row = &page.rows[index];
                    if cached {
                        for column in 0..row.len() {
                            black_box(cache[index].text(row, column));
                        }
                    } else {
                        for cell in row.iter() {
                            black_box(gpui_kit::SharedString::from(inline(super::cell_text(cell))));
                        }
                    }
                }
            }
            start.elapsed()
        };
        let mut before = (0..7).map(|_| measure(false)).collect::<Vec<_>>();
        let mut after = (0..7).map(|_| measure(true)).collect::<Vec<_>>();
        before.sort_unstable();
        after.sort_unstable();
        println!(
            "Median across seven trials for {redraws} redraws x {visible} rows: {:?} before, {:?} cached",
            before[3], after[3]
        );
    }

    #[test]
    fn grid_copy_includes_only_the_selected_rectangle() {
        let page = Page::from_rows(
            PAGE_ROWS,
            vec![
                vec![Some("unselected".into()), Some("a\tb".into()), None],
                vec![
                    Some("unselected".into()),
                    Some("c\nd".into()),
                    Some("end".into()),
                ],
                vec![Some("unselected".into()), Some("unselected".into()), None],
            ],
        );
        let selection = Selection {
            anchor: Position { row: 1, column: 2 },
            cursor: Position { row: 0, column: 1 },
        };
        assert!(selection.contains(Position { row: 1, column: 1 }));
        assert!(!selection.contains(Position { row: 1, column: 0 }));
        assert_eq!(
            selection_text(&page, Layout::Grid, selection, None).as_deref(),
            Some("\"a\tb\"\tNULL\n\"c\nd\"\tend"),
        );
        let names = ["unselected", "a\tb", "last"].map(|name| super::Column {
            name: name.into(),
            data_type: "text",
            width: 100.,
        });
        assert_eq!(
            selection_text(&page, Layout::Grid, selection, Some(&names)).as_deref(),
            Some("\"a\tb\"\tlast\n\"a\tb\"\tNULL\n\"c\nd\"\tend"),
        );
    }

    #[test]
    fn record_copy_uses_only_selected_documents_or_keys() {
        use crate::desktop::profile::Engine;
        let selection = Selection {
            anchor: Position::default(),
            cursor: Position::default(),
        };
        let documents = Results::object(Engine::Mongo).page(0);
        let copy = selection_text(&documents, Layout::Documents, selection, None).unwrap();
        assert!(copy.contains("\"_id\": \"demo-1\""));
        assert!(!copy.contains("demo-2"));
        let keys = Results::object(Engine::Redis).page(0);
        assert_eq!(
            selection_text(&keys, Layout::Keys, selection, None).as_deref(),
            Some("demo:greeting\tString\tHello from Redis"),
        );
    }

    #[test]
    fn payload_limit_preserves_previous_clipboard_and_preview_keeps_utf8() {
        let selection = Selection {
            anchor: Position::default(),
            cursor: Position::default(),
        };
        let page = Page::from_rows(0, vec![vec![Some("x".repeat(COPY_BYTES + 1).into())]]);
        assert!(selection_text(&page, Layout::Grid, selection, None).is_none());
        let value = "界".repeat(PREVIEW_BYTES);
        let (preview, truncated) = prefix(&value, PREVIEW_BYTES);
        assert!(truncated);
        assert_eq!(preview.len(), PREVIEW_BYTES - 1);
        assert!(inline(&value).ends_with('…'));
    }
}
