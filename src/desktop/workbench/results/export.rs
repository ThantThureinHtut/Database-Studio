use super::{Column, GridButton, PAGE_ROWS, Results, ResultsView};
use crate::desktop::{
    chrome::command,
    storage::file::{publish_new, stage_file},
    toast::{ToastMessage, ToastWindowExt},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        dialog::DialogEntrance,
        label::Label,
        radio::RadioGroup,
    },
    *,
};
use std::{
    io::{self, BufWriter, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    CurrentPage,
    AllResults,
}

impl Scope {
    const ALL: [Self; 2] = [Self::CurrentPage, Self::AllResults];

    fn rows(self, start: usize, total: usize, size: usize) -> Range<usize> {
        match self {
            Self::AllResults => 0..total,
            Self::CurrentPage => start..(start + size).min(total),
        }
    }
    fn filename(self, page_start: usize, size: usize) -> String {
        match self {
            Self::CurrentPage => format!("query-results-page-{}.csv", page_start / size + 1),
            Self::AllResults => "query-results.csv".into(),
        }
    }
}

#[derive(Clone, Copy)]
struct Options {
    scope: Scope,
    protect_text: bool,
}

const WRITING: u8 = 0;
const CANCELLED: u8 = 1;
const PUBLISHING: u8 = 2;

#[derive(Default)]
struct ExportControl(AtomicU8);

impl ExportControl {
    fn cancel(&self) {
        let _ = self
            .0
            .compare_exchange(WRITING, CANCELLED, Ordering::AcqRel, Ordering::Acquire);
    }

    fn writing(&self) -> bool {
        self.0.load(Ordering::Acquire) == WRITING
    }

    fn check_cancel(&self) -> io::Result<()> {
        if self.0.load(Ordering::Acquire) == CANCELLED {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(())
    }

    fn publish(&self, staging: &Path, path: &Path) -> io::Result<()> {
        self.0
            .compare_exchange(WRITING, PUBLISHING, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| io::ErrorKind::Interrupted)?;
        publish_new(staging, path)
    }
}

pub(super) struct ExportJob(Arc<ExportControl>);

impl Drop for ExportJob {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl ResultsView {
    pub(super) fn csv_control(&self, cx: &Context<Self>) -> Button {
        if let Some(job) = &self.export {
            let ready = job.0.writing();
            return command("cancel-csv", IconName::Close, "Cancel CSV Export")
                .h(px(26.))
                .disabled(!ready)
                .on_click(cx.listener(|view, _, _, cx| {
                    if let Some(job) = &view.export {
                        job.0.cancel();
                        cx.notify();
                    }
                }));
        }
        super::Glyph::FileDown
            .button("export-csv", "Export CSV…", cx)
            .unavailable(self.editing.is_some() || self.pending_sort.is_some())
            .on_click(cx.listener(|view, _, window, cx| view.show_csv_options(window, cx)))
    }

    fn show_csv_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export.is_some()
            || window.has_active_dialog(cx)
            || self.editing.is_some()
            || self.pending_sort.is_some()
        {
            return;
        }
        let owner = cx.weak_entity();
        let page_start = self.page.start;
        let source = if let Some(table) = self.owner.table() {
            Arc::new(Results::snapshot(
                table.engine,
                self.columns.clone(),
                self.object_data
                    .as_ref()
                    .unwrap_or_else(|| self.full_page())
                    .rows
                    .iter()
                    .map(|row| row.to_vec())
                    .collect(),
            ))
        } else {
            self.source.clone()
        };
        let order = self.query_order.clone();
        let page_count = self.page.rows.len();
        let searched = self
            .search_indices()
            .map(|indices| search_order(indices, page_start, order.as_deref()));
        let total = self.total();
        let current = if searched.is_some() {
            format!(
                "Current page ({page_count} visible {})",
                row_noun(page_count)
            )
        } else if page_count == 0 {
            "Current page (0 rows)".to_owned()
        } else {
            format!(
                "Current page (rows {}–{} of {total})",
                page_start + 1,
                page_start + page_count
            )
        };
        let scope = if !self.has_filters() {
            "All results"
        } else {
            "All matching rows"
        };
        let all = format!("{scope} ({total} {})", row_noun(total));
        let options = cx.new(|_| Options {
            scope: Scope::CurrentPage,
            protect_text: true,
        });
        let cancel = cx.focus_handle();
        let choose = cx.focus_handle();
        let initial_focus = cancel.clone();
        crate::desktop::dialog::open(window, cx, move |dialog, _, _| {
            let settings = options.clone();
            let action = {
                let owner = owner.clone();
                let order = order.clone();
                let searched = searched.clone();
                let source = source.clone();
                move |window: &mut Window, cx: &mut App| {
                    let options = *settings.read(cx);
                    let owner = owner.clone();
                    let (start, order) = match (&searched, options.scope) {
                        (Some(visible), Scope::CurrentPage) => (0, Some(visible.clone())),
                        _ => (page_start, order.clone()),
                    };
                    let source = source.clone();
                    window.close_dialog(cx);
                    window.defer(cx, move |window, cx| {
                        let _ = owner.update(cx, |view, cx| {
                            view.export_csv(source, start, order, options, window, cx)
                        });
                    });
                }
            };
            let click = action.clone();
            let keyboard_focus = choose.clone();
            let scope_options = options.clone();
            let protection = options.clone();
            dialog
                .title("Export CSV")
                .centered()
                .width(px(380.))
                .entrance(DialogEntrance::None)
                .content({
                    let options = options.clone();
                    let current = current.clone();
                    let all = all.clone();
                    move |content, _, cx| {
                        let settings = *options.read(cx);
                        let scope_options = scope_options.clone();
                        let protection = protection.clone();
                        content.child(
                            RadioGroup::vertical("csv-scope")
                                .selected_index(Some(usize::from(settings.scope == Scope::AllResults)))
                                .children([current.clone(), all.clone()])
                                .on_change(move |&index, _, cx| {
                                    scope_options.update(cx, |options, cx| {
                                        options.scope = Scope::ALL[index];
                                        cx.notify();
                                    });
                                })
                        )
                        .child(Checkbox::new("csv-protect-text")
                            .label("Protect formula-like text")
                            .checked(settings.protect_text)
                            .on_change(move |checked: &bool, _, cx| {
                                protection.update(cx, |options, cx| {
                                    options.protect_text = *checked;
                                    cx.notify();
                                });
                            }))
                        .child(Label::new("Adds a leading apostrophe to text that could be read as a spreadsheet formula.")
                            .text_sm().text_color(cx.theme().muted_foreground))
                    }
                })
                .on_ok(move |_, window, cx| {
                    if keyboard_focus.is_focused(window) {
                        action(window, cx);
                    }
                    false
                })
                .footer(
                    crate::desktop::dialog::actions()
                        .child(crate::desktop::dialog::action_button("cancel-csv-options").label("Cancel").track_focus(&cancel)
                            .on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(crate::desktop::dialog::action_button("choose-csv-path").label("Choose…").accessibility_label("Choose File…").primary().track_focus(&choose)
                            .on_click(move |_, window, cx| click(window, cx))),
                )
        });
        window.on_next_frame(move |window, cx| initial_focus.focus(window, cx));
    }

    fn export_csv(
        &mut self,
        source: Arc<Results>,
        page_start: usize,
        order: Option<Arc<[usize]>>,
        options: Options,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.export.is_some() {
            return;
        }
        let row_range = options.scope.rows(
            page_start,
            order.as_ref().map_or(source.len(), |rows| rows.len()),
            self.page_size,
        );
        let directory = std::env::home_dir().unwrap_or_else(|| ".".into());
        // A filtered page uses a zero-based list of visible rows, but keeps its page number.
        let name = options.scope.filename(self.page.start, self.page_size);
        let picker = cx.prompt_for_new_path(&directory, Some(&name));
        let control = Arc::new(ExportControl::default());
        self.export = Some(ExportJob(control.clone()));
        cx.spawn_in(window, async move |view, cx| {
            let outcome = match picker.await {
                Ok(Ok(Some(path))) => {
                    cx.background_executor()
                        .spawn(async move {
                            export_to_path(
                                path,
                                &source,
                                order.as_deref(),
                                row_range,
                                options.protect_text,
                                &control,
                            )
                            .map(Some)
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err(io::Error::other("Could not open the Save dialog.")),
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.export = None;
                match outcome {
                    Ok(Some(count)) => window.show_toast(
                        ToastMessage::success(format!(
                            "Exported {count} {} to CSV.",
                            row_noun(count)
                        )),
                        cx,
                    ),
                    Ok(None) => {}
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                        window.show_toast(ToastMessage::info("CSV export canceled."), cx);
                    }
                    Err(error) => {
                        window.show_toast(ToastMessage::error(export_error(error.kind())), cx)
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn search_order(indices: &[usize], start: usize, order: Option<&[usize]>) -> Arc<[usize]> {
    indices
        .iter()
        .map(|i| order.map_or(start + i, |o| o[start + i]))
        .collect()
}

fn row_noun(count: usize) -> &'static str {
    if count == 1 { "row" } else { "rows" }
}

fn export_error(kind: io::ErrorKind) -> &'static str {
    match kind {
        io::ErrorKind::AlreadyExists => {
            "That file already exists. Choose a new filename for the CSV export."
        }
        io::ErrorKind::InvalidInput => "Choose a filename ending in .csv.",
        io::ErrorKind::PermissionDenied => {
            "The CSV could not be saved in that folder. Choose a folder you can write to."
        }
        _ => "Could not export the CSV. Check the destination and available disk space.",
    }
}

fn export_to_path(
    mut path: PathBuf,
    source: &Results,
    order: Option<&[usize]>,
    row_range: Range<usize>,
    protect: bool,
    control: &ExportControl,
) -> io::Result<usize> {
    control.check_cancel()?;
    match path.extension() {
        None => {
            path.set_extension("csv");
        }
        Some(ext) if ext.eq_ignore_ascii_case("csv") => {}
        Some(_) => return Err(io::ErrorKind::InvalidInput.into()),
    }
    let mut count = 0;
    stage_file(
        &path,
        None,
        |file| {
            let mut out = BufWriter::new(file);
            count = write_rows(&mut out, source, order, row_range, protect, control)?;
            out.flush()
        },
        |staging| control.publish(staging, &path),
    )?;
    Ok(count)
}

fn write_rows(
    out: &mut impl Write,
    source: &Results,
    order: Option<&[usize]>,
    row_range: Range<usize>,
    protect: bool,
    control: &ExportControl,
) -> io::Result<usize> {
    let columns = source.columns();
    write_record(
        out,
        columns
            .iter()
            .map(|Column { name, .. }| Some(name.as_ref())),
        protect,
    )?;
    let mut count = 0;
    for index in row_range.start / PAGE_ROWS..row_range.end.div_ceil(PAGE_ROWS) {
        control.check_cancel()?;
        for (offset, row) in source
            .ordered_page(index, order)
            .rows
            .into_iter()
            .enumerate()
        {
            if !row_range.contains(&(index * PAGE_ROWS + offset)) {
                continue;
            }
            control.check_cancel()?;
            write_record(out, row.iter().map(|cell| cell.as_deref()), protect)?;
            count += 1;
        }
    }
    Ok(count)
}

fn write_record<'a>(
    out: &mut impl Write,
    values: impl IntoIterator<Item = Option<&'a str>>,
    protect: bool,
) -> io::Result<()> {
    for (index, value) in values.into_iter().enumerate() {
        if index > 0 {
            out.write_all(b",")?;
        }
        write_field(out, value.unwrap_or_default(), protect)?;
    }
    out.write_all(b"\r\n")
}

fn write_field(out: &mut impl Write, value: &str, protect: bool) -> io::Result<()> {
    let protect = protect && is_formula_like(value);
    if !protect && !value.is_empty() && !value.contains([',', ';', '"', '\t', '\r', '\n']) {
        return out.write_all(value.as_bytes());
    }
    out.write_all(b"\"")?;
    if protect {
        out.write_all(b"'")?;
    }
    for (index, piece) in value.split('"').enumerate() {
        if index > 0 {
            out.write_all(b"\"\"")?;
        }
        out.write_all(piece.as_bytes())?;
    }
    out.write_all(b"\"")
}

fn is_formula_like(value: &str) -> bool {
    if value.starts_with(['\t', '\r', '\n']) {
        return true;
    }
    let value = value.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}');
    if !value.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠']) {
        return false;
    }
    // Ordinary signed numbers, including exponents, cannot evaluate operators or functions.
    !value.parse::<f64>().is_ok_and(f64::is_finite)
}

#[cfg(test)]
mod tests {
    use super::{ExportControl, PAGE_ROWS, Scope, export_to_path, write_record, write_rows};
    use crate::desktop::{
        demo::query::plan,
        profile::{Engine, ProfileDraft},
        storage::ConnectionFolder,
    };
    use std::{fs, io};

    #[test]
    fn quotes_cells_preserves_signed_numbers_and_can_export_exact_text() {
        let values = [
            Some("A, B"),
            Some("She said \"Hi\""),
            Some("line\r\nbreak"),
            None,
            Some(""),
            Some("=2+2"),
            Some("-1.25e3"),
            Some("東京"),
            Some(" ＠SUM(1)"),
            Some("\t=5"),
            Some("   +1-2"),
            Some("value;=1+2"),
            Some("value\t=1+2"),
        ];
        let mut csv = Vec::new();
        write_record(&mut csv, values, true).unwrap();
        assert_eq!(
            String::from_utf8(csv).unwrap(),
            "\"A, B\",\"She said \"\"Hi\"\"\",\"line\r\nbreak\",\"\",\"\",\"'=2+2\",-1.25e3,東京,\"' ＠SUM(1)\",\"'\t=5\",\"'   +1-2\",\"value;=1+2\",\"value\t=1+2\"\r\n"
        );
        let mut raw = Vec::new();
        write_record(&mut raw, [Some("=2+2"), Some("a")], false).unwrap();
        assert_eq!(raw, b"=2+2,a\r\n");
        let mut null = Vec::new();
        write_record(&mut null, [None], false).unwrap();
        assert_eq!(null, b"\"\"\r\n");
    }

    #[test]
    fn exports_the_requested_page_or_every_row_in_original_order() {
        let mut profile = ProfileDraft::default();
        profile.select_engine(Engine::Postgres);
        let result = plan(&profile, "SELECT email, id FROM customers_large LIMIT 515")
            .unwrap()
            .run();
        let mut ten = Vec::new();
        let page = result.page_with_size(25, None, 10);
        assert_eq!(page.start, 250);
        assert_eq!(page.rows.len(), 10);
        assert_eq!(
            write_rows(
                &mut ten,
                &result,
                None,
                Scope::CurrentPage.rows(page.start, result.len(), 10),
                true,
                &ExportControl::default()
            )
            .unwrap(),
            10
        );
        let text = String::from_utf8(ten).unwrap();
        assert!(
            text.lines().nth(1).unwrap().ends_with(",251")
                && text.lines().last().unwrap().ends_with(",260")
        );
        let export = |scope: Scope, start| {
            let mut csv = Vec::new();
            let rows = write_rows(
                &mut csv,
                &result,
                None,
                scope.rows(start, result.len(), PAGE_ROWS),
                true,
                &ExportControl::default(),
            )
            .unwrap();
            (rows, String::from_utf8(csv).unwrap())
        };
        let (rows, page) = export(Scope::CurrentPage, PAGE_ROWS);
        assert_eq!(rows, PAGE_ROWS);
        assert_eq!(page.lines().next(), Some("email,id"));
        assert_eq!(page.lines().nth(1), Some("sample257@example.test,257"));
        assert_eq!(page.lines().last(), Some("sample512@example.test,512"));

        let (rows, all) = export(Scope::AllResults, PAGE_ROWS);
        assert_eq!(rows, 515);
        assert_eq!(all.lines().count(), 516);
        assert_eq!(all.lines().nth(1), Some("alex@example.test,1"));
        assert_eq!(all.lines().nth(6), Some("\"\",6"));
        assert_eq!(all.lines().last(), Some("sample515@example.test,515"));
        assert_eq!(all.matches("email,id").count(), 1);
    }

    #[test]
    fn page_search_exports_visible_rows_in_display_order() {
        assert_eq!(&*super::search_order(&[0, 2], 10, None), &[10, 12]);
        assert_eq!(
            &*super::search_order(&[0, 2], 2, Some(&[2, 4, 3, 1, 0])),
            &[3, 0]
        );
    }

    #[test]
    fn csv_uses_the_displayed_sort_order_on_both_scopes() {
        let mut profile = ProfileDraft::default();
        profile.select_engine(Engine::Postgres);
        let result = plan(&profile, "SELECT id FROM customers_large LIMIT 515")
            .unwrap()
            .run();
        let order: Vec<_> = (0..result.len()).rev().collect();
        let export = |scope: Scope| {
            let mut csv = Vec::new();
            let count = write_rows(
                &mut csv,
                &result,
                Some(&order),
                scope.rows(PAGE_ROWS, result.len(), PAGE_ROWS),
                true,
                &ExportControl::default(),
            )
            .unwrap();
            (count, String::from_utf8(csv).unwrap())
        };
        let (count, csv) = export(Scope::CurrentPage);
        assert_eq!(count, PAGE_ROWS);
        assert_eq!(csv.lines().nth(1), Some("259"));
        assert_eq!(csv.lines().last(), Some("4"));
        let (count, csv) = export(Scope::AllResults);
        assert_eq!(count, 515);
        assert_eq!(csv.lines().nth(1), Some("515"));
        assert_eq!(csv.lines().last(), Some("1"));
    }

    #[test]
    fn exports_headers_for_empty_results_and_keeps_existing_files() {
        let mut profile = ProfileDraft::default();
        profile.select_engine(Engine::Postgres);
        let result = plan(&profile, "SELECT id FROM customers_large LIMIT 0")
            .unwrap()
            .run();
        let workspace = ConnectionFolder::create(&std::env::temp_dir(), "csv-export-test").unwrap();
        let path = workspace.path().join("report");
        let file = path.with_extension("csv");
        let canceled = ExportControl::default();
        canceled.cancel();
        let export = |control: &ExportControl| {
            export_to_path(
                path.clone(),
                &result,
                None,
                Scope::AllResults.rows(0, result.len(), PAGE_ROWS),
                true,
                control,
            )
        };
        assert_eq!(
            export(&canceled).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert!(!file.exists());
        assert_eq!(export(&ExportControl::default()).unwrap(), 0);
        assert_eq!(fs::read(&file).unwrap(), b"id\r\n");
        fs::write(&file, "Keep this").unwrap();
        assert_eq!(
            export(&ExportControl::default()).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&file).unwrap(), b"Keep this");
        assert_eq!(fs::read_dir(workspace.path()).unwrap().count(), 2);
        fs::remove_dir_all(workspace.path()).unwrap();
    }

    #[test]
    fn cancellation_after_staging_leaves_no_published_file_or_temporary_bytes() {
        let workspace =
            ConnectionFolder::create(&std::env::temp_dir(), "csv-cancel-staged").unwrap();
        let path = workspace.path().join("stopped.csv");
        let control = ExportControl::default();
        let result = super::stage_file(
            &path,
            None,
            |file| {
                use std::io::Write;
                file.write_all(b"id\r\n1\r\n")?;
                control.cancel();
                Ok(())
            },
            |staging| control.publish(staging, &path),
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(!path.exists());
        assert_eq!(fs::read_dir(workspace.path()).unwrap().count(), 1);
        fs::remove_dir_all(workspace.path()).unwrap();
    }
}
