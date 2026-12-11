mod export;
mod find;
mod sort;

use super::{Action, TableRef, Workbench, pane, table_controls};
use crate::desktop::chrome::{command, hover_hint, icon_button};
use crate::desktop::demo::query::{Cell, Column, Layout, PAGE_ROWS, Page, Results};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Sizable, WindowExt,
    input::{Input, InputEvent, InputState, Redo, Search, SelectAll, Undo},
    label::Label,
    menu::{ContextMenuExt, PopupMenuItem},
};
use gpui_kit::*;
use gpui_kit::{assets::IconName, prelude::FluentBuilder};
use std::{cell::OnceCell, fmt::Write, ops::Range, sync::Arc};

use crate::desktop::demo::{
    relational,
    rows::{Issue, Kind, Record, Rows, VALUE_BYTES},
};

const GRID_ROW: Pixels = px(26.);
const GRID_TEXT_SIZE: Pixels = px(13.);
const GRID_LINE_HEIGHT: Pixels = px(18.);
const RECORD_ROW: Pixels = px(42.);
const ROW_NUMBER: Pixels = px(52.);
const INLINE_BYTES: usize = 160;
const PREVIEW_BYTES: usize = 4096;
const COPY_BYTES: usize = 256 * 1024;
const GRID_CONTEXT: &str = "DataStudioTableGrid";
const RESULT_CONTEXT: &str = "DataStudioResults";
const FIND_CONTEXT: &str = "DataStudioResultFind";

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
    page: Page,
    display_rows: Vec<OnceCell<Vec<SharedString>>>,
    object_rows: Option<Vec<RowMarker>>,
    sort: Option<sort::Sort>,
    query_order: Option<Arc<[usize]>>,
    pending_sort: Option<Task<()>>,
    selection: Option<Selection>,
    find: Option<find::ResultFind>,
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
        cx: &mut Context<Self>,
    ) -> Self {
        let page = source.page(0);
        Self {
            columns: source.columns(),
            limited: false,
            display_rows: display_cache(&page),
            page,
            object_rows: None,
            sort: None,
            query_order: None,
            pending_sort: None,
            source: Arc::new(source),
            export: None,
            selection: None,
            find: None,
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
        let mut view = Self::new(source, Owner::Query, workbench, cx);
        view.limited = result.limited;
        view
    }

    pub(super) fn entry_focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn set_object_page(
        &mut self,
        (mut page, mut rows, columns): (Page, Vec<RowMarker>, Vec<Column>),
        cx: &mut Context<Self>,
    ) {
        if let Some(sort) = &mut self.sort {
            let name = self.columns.get(sort.column).map(|column| &column.name);
            if let Some(column) = columns.iter().position(|column| Some(&column.name) == name) {
                sort.column = column;
                sort::reorder_table(&mut page.rows, &mut rows, sort, columns[column].data_type);
            } else {
                self.sort = None;
            }
        }
        self.columns = columns;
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
        self.editing = recovery;
    }

    pub(super) fn is_empty(&self) -> bool {
        self.total() == 0
    }

    fn row_slot(&self, row: usize) -> Option<usize> {
        self.object_rows.as_ref()?.get(row).map(|(slot, _)| *slot)
    }

    fn row_for_slot(&self, slot: usize) -> Option<usize> {
        self.object_rows
            .as_ref()?
            .iter()
            .position(|(id, _)| *id == slot)
    }

    pub(super) fn refresh_inline_rows(&mut self, rows: &Rows, cx: &mut Context<Self>) {
        let selection = self.selection;
        let selected_slot = selection.and_then(|selection| self.row_slot(selection.cursor.row));
        let editing = self.editing.take();
        self.set_workspace_rows(rows, cx);

        // Keep an editor attached to the original record if another grid refreshes the sort.
        if let Some(mut edit) = editing {
            edit.row = self.row_for_slot(edit.original.slot);
            self.editing = Some(edit);
        }
        self.selection = if self.sort.is_some() {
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
        self.editing = Some(CellEditor {
            row: Some(position.row),
            display_column: position.column,
            table,
            column,
            original,
            input: input.clone(),
            _events: events,
        });
        self.find = None;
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
        self.object_rows
            .as_ref()
            .map_or_else(|| self.source.len(), Vec::len)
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
            let x = self.columns[..position.column]
                .iter()
                .fold(ROW_NUMBER, |left, col| left + px(col.width));
            let right = x + px(self.columns[position.column].width);
            let left = -self.columns_scroll.offset().x;
            let width = self.columns_scroll.bounds().size.width;
            let offset = left.clamp(right - width, x.max(right - width));
            self.columns_scroll
                .set_offset(point(-offset.max(px(0.)), px(0.)));
        }
    }

    fn change_page(&mut self, direction: isize, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.page.start / PAGE_ROWS;
        let last = self.total().saturating_sub(1) / PAGE_ROWS;
        let next = index.saturating_add_signed(direction).min(last);
        if next == index {
            return;
        }
        self.focus.focus(window, cx);
        self.show_query_page(next, cx);
    }

    fn show_query_page(&mut self, index: usize, cx: &mut Context<Self>) {
        self.page = self.source.ordered_page(index, self.query_order.as_deref());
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
        if (modifiers.platform || modifiers.control)
            && !modifiers.shift
            && !modifiers.alt
            && key == "v"
            && self.owner.editable_profile().is_some()
        {
            self.paste_cell(window, cx);
            cx.stop_propagation();
            return;
        }
        if modifiers.secondary(cx) && key == "c" && !modifiers.shift && !modifiers.alt {
            if self.selection.is_some() {
                self.copy(false, cx);
                cx.stop_propagation();
            }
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
            "escape" if self.find.is_some() => self.close_find(window, cx),
            "escape" if self.selection.is_some() => {
                self.selection = None;
                self.selection_changed(cx);
            }
            "f2" if self.selection.is_some() => {
                self.begin_inline(cursor, window, cx);
            }
            "enter" if self.selection.is_some() => {
                if !self.begin_inline(cursor, window, cx) {
                    self.preview(window, cx);
                }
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
                        self.page.start + cursor.row + 1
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
        let value = SharedString::from(value.to_owned());
        window.open_dialog(cx, move |dialog, window, cx| {
            dialog
                .centered()
                .entrance(gpui_kit::component::dialog::DialogEntrance::None)
                .w((window.viewport_size().width - px(48.)).clamp(px(200.), px(620.)))
                .title(title.clone())
                .child(
                    pane()
                        .gap_2()
                        .child(
                            div()
                                .id("bounded-value")
                                .max_h((window.viewport_size().height * 0.45).min(px(320.)))
                                .overflow_y_scroll()
                                .p_2()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(px(13.))
                                .child(value.clone()),
                        )
                        .children(truncated.then(|| Label::new("Preview limited to 4 KiB."))),
                )
        });
    }

    fn column_box(&self, width: Pixels, cx: &App) -> Div {
        div()
            .w(width)
            .flex_shrink_0()
            .min_w_0()
            .px_1p5()
            .border_r_1()
            .border_color(cx.theme().border)
            .overflow_hidden()
    }

    fn header(&self, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .h(px(33.))
            .flex_shrink_0()
            .items_stretch()
            .bg(cx.theme().table_head)
            .text_color(cx.theme().table_head_foreground)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                self.column_box(ROW_NUMBER, cx)
                    .id("select-result-page")
                    .role(Role::Button)
                    .aria_label("Select all rows on this page")
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_color(cx.theme().muted_foreground)
                    .child("#")
                    .on_click(cx.listener(|view, _, window, cx| view.select_page(window, cx))),
            )
            .children(self.columns.iter().enumerate().map(|(position, col)| {
                let direction = self
                    .sort
                    .as_ref()
                    .filter(|sort| sort.column == position)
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
                    .column_box(px(col.width), cx)
                    .id(("column-header", position))
                    .role(Role::ColumnHeader)
                    .aria_label(label)
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|style| style.bg(cx.theme().accent))
                    .hover(|style| style.bg(cx.theme().table_hover))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .flex()
                    .items_center()
                    .gap_1()
                    .line_height(px(13.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(col.name.clone().into_owned()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(col.data_type),
                            ),
                    )
                    .child(
                        Icon::new(direction.map_or(IconName::ArrowUpDown, sort::Direction::icon))
                            .size(px(13.))
                            .flex_shrink_0()
                            .text_color(accent),
                    )
                    .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                        if event.modifiers().shift {
                            view.select_axis(None, Some(position), true, window, cx);
                        } else {
                            view.cycle_sort(position, window, cx);
                        }
                    }));
                let results = cx.weak_entity();
                let workbench = self.workbench.clone();
                let table = self.owner.table();
                hover_hint(
                    header,
                    "Click to sort. Shift-click to select the column.",
                    None,
                )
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
                        crate::desktop::chrome::menu_command(IconName::Columns2, "Open Structure")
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
            .text_size(GRID_TEXT_SIZE)
            .line_height(GRID_LINE_HEIGHT)
    }

    fn focus_edge(cx: &App) -> Div {
        div()
            .absolute()
            .inset_0()
            .border_1()
            .border_color(cx.theme().ring)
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
            .when(selection.is_none(), |base| {
                base.hover(|style| style.bg(cx.theme().table_hover))
            })
            .when(selection.is_some(), |base| {
                base.bg(cx.theme().accent)
                    .text_color(cx.theme().accent_foreground)
            })
            .children(selection.filter(|_| !active).map(|selection| {
                let rows = selection.rows();
                let columns = selection.columns();
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .border_color(cx.theme().accent_foreground)
                    .when(position.row == rows.start, |edge| edge.border_t_1())
                    .when(position.row + 1 == rows.end, |edge| edge.border_b_1())
                    .when(position.column == columns.start, |edge| edge.border_l_1())
                    .when(position.column + 1 == columns.end, |edge| edge.border_r_1())
            }))
            .children(active.then(|| Self::focus_edge(cx)))
            .children(found.then(|| {
                div()
                    .absolute()
                    .inset_0()
                    .border_1()
                    .border_color(cx.theme().warning)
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

    fn row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let data = &self.page.rows[index];
        let marker = self.object_rows.as_ref().map(|rows| rows[index]);
        let staged = marker.and_then(|(_, kind)| kind);
        let line = div()
            .id(("result-row", marker.map_or(index, |(slot, _)| slot)))
            .w_full()
            .when(staged.is_some(), |row| row.bg(cx.theme().muted))
            .when(staged.is_none() && self.grid() && index % 2 == 1, |row| {
                row.bg(cx.theme().table_even)
            })
            .h(if self.grid() { GRID_ROW } else { RECORD_ROW })
            .border_b_1()
            .border_color(cx.theme().border);
        let line = match self.source.layout() {
            Layout::Grid => {
                let display = self.display_rows[index].get_or_init(|| format_row(data));
                line.flex()
                    .items_stretch()
                    .child(
                        self.column_box(ROW_NUMBER, cx)
                            .id(("result-row-header", index))
                            .role(Role::RowHeader)
                            .aria_label(format!("Select row {}", self.page.start + index + 1))
                            .flex()
                            .items_center()
                            .justify_end()
                            .bg(cx.theme().sidebar)
                            .text_color(cx.theme().muted_foreground)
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
                                    .child(kind.label())
                            } else {
                                div().child((self.page.start + index + 1).to_string())
                            }),
                    )
                    .children(self.columns.iter().zip(data.iter()).enumerate().map(
                        |(column, (col, value))| {
                            let position = Position { row: index, column };
                            if let Some(edit) = &self.editing
                                && edit.row == Some(index)
                                && edit.display_column == column
                            {
                                return self
                                    .grid_cell(px(col.width), cx)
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
                                            .text_size(GRID_TEXT_SIZE)
                                            .line_height(GRID_LINE_HEIGHT)
                                            .aria_label(format!("Edit {}", col.name)),
                                    )
                                    .into_any_element();
                            }
                            self.selectable(self.grid_cell(px(col.width), cx), position, cx)
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .when(value.is_none(), |cell| {
                                            cell.text_color(cx.theme().muted_foreground)
                                        })
                                        .child(display[column].clone()),
                                )
                                .into_any_element()
                        },
                    ))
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
                            .truncate()
                            .child(identity),
                    )
                    .child(div().truncate().child(inline(cell_text(value)))),
                )
            }
        };
        if let (Some(table), Some((row, kind))) = (self.owner.table(), marker)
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

    fn controls(&self, cx: &Context<Self>) -> Div {
        let size = self.total();
        let end = self.page.start + self.page.rows.len();
        let noun = match self.source.layout() {
            Layout::Grid => "rows",
            Layout::Documents => "documents",
            Layout::Keys => "keys",
        };
        let count = if size > PAGE_ROWS {
            format!("{}–{} of {size} {noun}", self.page.start + 1, end)
        } else if size == 1 {
            format!("1 {}", noun.trim_end_matches('s'))
        } else {
            format!("{size} {noun}")
        };
        table_controls(cx)
            .gap_1()
            .child(Label::new(count).text_color(cx.theme().muted_foreground))
            .when(self.limited, |bar| {
                bar.child(
                    Label::new("Result limit reached").text_color(cx.theme().muted_foreground),
                )
            })
            .children((size > PAGE_ROWS).then(|| {
                icon_button("previous-page", IconName::ChevronLeft, "Previous page")
                    .size(px(26.))
                    .disabled(self.page.start == 0)
                    .on_click(cx.listener(|view, _, window, cx| view.change_page(-1, window, cx)))
            }))
            .children((size > PAGE_ROWS).then(|| {
                icon_button("next-page", IconName::ChevronRight, "Next page")
                    .size(px(26.))
                    .disabled(end == size)
                    .on_click(cx.listener(|view, _, window, cx| view.change_page(1, window, cx)))
            }))
            .child(
                hover_hint(
                    icon_button("find-results", IconName::Search, "Find in this page"),
                    "Find in this page",
                    Some((&Search, RESULT_CONTEXT)),
                )
                .size(px(26.))
                .disabled(
                    self.editing.is_some() || (self.find.is_none() && self.page.rows.is_empty()),
                )
                .on_click(cx.listener(|view, _, window, cx| view.open_find(window, cx))),
            )
            .child(
                icon_button("result-copy", IconName::Copy, "Copy selected results")
                    .size(px(26.))
                    .disabled(self.selection.is_none())
                    .on_click(cx.listener(|view, _, _, cx| view.copy(false, cx))),
            )
            .children(self.grid().then(|| {
                command("result-copy-headers", IconName::Copy, "Copy with Headers")
                    .h(px(26.))
                    .disabled(self.selection.is_none())
                    .on_click(cx.listener(|view, _, _, cx| view.copy(true, cx)))
            }))
            .child(
                icon_button("result-preview", IconName::Eye, "Preview focused value")
                    .size(px(26.))
                    .disabled(self.selection.is_none())
                    .when(self.selection.is_some(), |button| {
                        hover_hint(button, "Preview focused value", None)
                    })
                    .on_click(cx.listener(|view, _, window, cx| view.preview(window, cx))),
            )
            .children(matches!(self.owner, Owner::Query).then(|| self.csv_control(cx)))
            .children(self.copy_status.map(Label::new))
    }
}

impl Render for ResultsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let grid = self.grid();
        let keyboard_focused = self.selection.is_none()
            && window.last_input_was_keyboard()
            && self.focus.is_focused(window);
        let width = self
            .columns
            .iter()
            .fold(ROW_NUMBER, |w, col| w + px(col.width));
        let rows = uniform_list(
            "result-rows",
            self.page.rows.len(),
            cx.processor(|view, range: Range<usize>, _, cx| {
                range.map(|row| view.row(row, cx)).collect()
            }),
        )
        .track_scroll(&self.rows_scroll)
        .flex_1()
        .min_h_0()
        .w_full();
        let body = pane()
            .flex_1()
            .when(grid, |body| {
                body.w(width)
                    .min_w_full()
                    .flex_shrink_0()
                    .child(self.header(cx))
            })
            .when(!grid, |body| body.w_full())
            .when(!self.page.rows.is_empty(), |body| body.child(rows));
        pane()
            .size_full()
            .child(self.controls(cx))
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
                    .when(
                        self.owner
                            .table()
                            .is_some_and(|table| relational(table.engine)),
                        |grid| {
                            grid.key_context("DataStudioResults DataStudioTableGrid")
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
                    .bg(cx.theme().table)
                    .font_family(cx.theme().mono_font_family.clone())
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
    }
}

fn display_cache(page: &Page) -> Vec<OnceCell<Vec<SharedString>>> {
    // Keep one page of cache slots. Format each visible grid row only on its first paint.
    (0..page.rows.len()).map(|_| OnceCell::new()).collect()
}

fn format_row(row: &[Cell]) -> Vec<SharedString> {
    row.iter()
        .map(|cell| inline(cell_text(cell)).into())
        .collect()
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
    fn grid_caches_visible_text_without_changing_raw_cells() {
        use super::{display_cache, format_row};
        let page = Page::from_rows(
            0,
            vec![vec![Some("a	b".into()), None], vec![Some("unseen".into())]],
        );
        let cache = display_cache(&page);
        assert!(cache.iter().all(|row| row.get().is_none()));
        let visible = cache[0].get_or_init(|| format_row(&page.rows[0]));
        assert_eq!(visible[0].as_ref(), "a b");
        assert_eq!(visible[1].as_ref(), "NULL");
        assert_eq!(page.rows[0][0].as_deref(), Some("a	b"));
        assert!(cache[1].get().is_none());
        assert!(display_cache(&page).iter().all(|row| row.get().is_none()));
    }

    #[test]
    #[ignore = "manual release timing, without painting or GPU timing"]
    fn time_grid_text_preparation() {
        use super::{display_cache, format_row};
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
                        for cell in cache[index].get_or_init(|| format_row(row)) {
                            black_box(cell.clone());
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
