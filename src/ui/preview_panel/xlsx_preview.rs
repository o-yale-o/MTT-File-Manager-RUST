//! XLSX/XLS inline preview for the right preview panel: reads cell data with
//! calamine (xlsx/xlsm/xls/ods) and renders a native egui table — full CJK
//! support (the BetterOffice raster engine embeds only a Latin font).
//!
//! Preview limits: first 500 rows × 60 columns; a note is shown when the
//! sheet is larger (open the standalone viewer for the full sheet).

use std::path::{Path, PathBuf};

use super::async_job::{JobPoll, PanelJob};
use super::layout::ERROR_COLOR;
use calamine::{open_workbook_auto, Reader};
use eframe::egui;
use egui_extras::{Column, TableBuilder};

const MAX_ROWS: usize = 500;
const MAX_COLS: usize = 60;
const MAX_CELL_CHARS: usize = 120;

pub(crate) struct SheetData {
    pub(crate) sheet_index: usize,
    pub(crate) sheet_names: Vec<String>,
    /// Cell text grid (already truncated to MAX_ROWS × MAX_COLS).
    pub(crate) rows: Vec<Vec<String>>,
    pub(crate) max_cols: usize,
    /// Per-column longest cell text (chars) for width computation.
    pub(crate) col_chars: Vec<usize>,
    pub(crate) total_rows: usize,
    pub(crate) total_cols: usize,
}

fn data_to_string(data: &calamine::Data) -> String {
    match data {
        calamine::Data::Empty => String::new(),
        calamine::Data::Error(err) => format!("#{err}"),
        other => {
            let s = other.to_string();
            if s.chars().count() > MAX_CELL_CHARS {
                format!("{}…", s.chars().take(MAX_CELL_CHARS).collect::<String>())
            } else {
                s
            }
        }
    }
}

pub(crate) fn load_sheet(path: &Path, sheet_index: usize) -> Result<SheetData, String> {
    let mut workbook = open_workbook_auto(path)
        .map_err(|e| format!("open failed: {e}"))?;
    let sheet_names: Vec<String> = workbook.sheet_names().to_vec();
    let name = sheet_names
        .get(sheet_index)
        .ok_or_else(|| "sheet index out of range".to_string())?
        .clone();
    let range = workbook
        .worksheet_range(&name)
        .map_err(|e| format!("read sheet failed: {e}"))?;

    let (total_rows, total_cols) = range.get_size();
    let mut rows: Vec<Vec<String>> = Vec::with_capacity(total_rows.min(MAX_ROWS));
    let mut max_cols = 0usize;
    let mut col_chars: Vec<usize> = Vec::new();
    for (row_idx, row) in range.rows().enumerate() {
        if row_idx >= MAX_ROWS {
            break;
        }
        let cols = row.len().min(MAX_COLS);
        max_cols = max_cols.max(cols);
        let cells = (0..cols)
            .map(|c| data_to_string(&row[c]))
            .collect::<Vec<_>>();
        if col_chars.len() < cols {
            col_chars.resize(cols, 0);
        }
        for (c, cell) in cells.iter().enumerate() {
            col_chars[c] = col_chars[c].max(cell.chars().count());
        }
        rows.push(cells);
    }
    for row in &rows {
        max_cols = max_cols.max(row.len());
    }
    col_chars.resize(max_cols, 0);

    Ok(SheetData {
        sheet_index,
        sheet_names,
        rows,
        max_cols,
        col_chars,
        total_rows,
        total_cols,
    })
}

#[derive(Default, Clone)]
struct XlsxPanelState {
    pub(crate) sheet_index: usize,
    pub(crate) sheet_names: Vec<String>,
    pub(crate) rows: Vec<Vec<String>>,
    pub(crate) max_cols: usize,
    pub(crate) col_chars: Vec<usize>,
    pub(crate) total_rows: usize,
    pub(crate) total_cols: usize,
    loaded: bool,
    job: PanelJob<SheetData>,
    failed: Option<String>,
    /// Display zoom multiplier for the cell table (1.0 = 100%).
    zoom: f32,
}

impl XlsxPanelState {
    fn zoom(&self) -> f32 {
        if self.zoom.is_finite() && self.zoom >= 0.25 {
            self.zoom
        } else {
            1.0
        }
    }
}

fn column_letter(mut col: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (col % 26) as u8);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

impl XlsxPanelState {
    fn request_sheet(&mut self, path: &Path, sheet_index: usize) {
        if self.job.is_busy() {
            log::warn!("[XlsxPreview] request skipped: already in flight");
            return;
        }
        log::info!("[XlsxPreview] requesting sheet {sheet_index} of {}", path.display());
        let path_buf = path.to_path_buf();
        self.failed = None;
        self.job.spawn("xlsx-preview", "xlsx", move || {
            let result = load_sheet(&path_buf, sheet_index);
            log::info!(
                "[XlsxPreview] load thread done rows={} err={:?}",
                result.as_ref().map(|d| d.rows.len()).unwrap_or(0),
                result.as_ref().err()
            );
            result
        });
    }
}

// ── Zoom persistence (small file in the app data dir) ──────────────────────

/// Parse a persisted zoom value: trimmed float, clamped to the 0.25–5.0
/// range; anything else (missing/garbled/out of range) yields `None`.
fn parse_zoom_text(text: &str) -> Option<f32> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|z| (0.25..=5.0).contains(z))
}

fn zoom_store_path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|dir| {
        dir.join("mtt-file-manager")
            .join("xlsx_preview_zoom.txt")
    })
}

fn load_zoom_default() -> f32 {
    zoom_store_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| parse_zoom_text(&s))
        .unwrap_or(1.0)
}

fn save_zoom(zoom: f32) {
    if let Some(path) = zoom_store_path() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, format!("{zoom:.3}"));
    }
}

pub fn is_xlsx_previewable(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "xlsx" | "xlsm" | "xls")
}

pub fn render_xlsx_preview(ui: &mut egui::Ui, ctx: &egui::Context, path: &Path) {

    // Cache id includes (mtime, size): same-named files overwritten in place
    // must re-load (see file_stamp.rs).
    let id = super::file_stamp::stamped_id("xlsx_preview_cache", path);
    let mut state: XlsxPanelState = ctx.data_mut(|d| d.get_temp(id).unwrap_or_default());
    if state.zoom < 0.25 {
        // Fresh state: start from the persisted zoom preference.
        state.zoom = load_zoom_default();
    }
    let mut zoom_saved = state.zoom;

    // Poll the in-flight sheet load.
    match state.job.poll(ctx) {
        JobPoll::Ready(data) => {
            state.sheet_index = data.sheet_index;
            state.sheet_names = data.sheet_names;
            state.rows = data.rows;
            state.max_cols = data.max_cols;
            state.total_rows = data.total_rows;
            state.total_cols = data.total_cols;
            state.loaded = true;
            state.failed = None;
        }
        JobPoll::Failed(err) => {
            state.failed = Some(err);
        }
        JobPoll::Pending => {}
    }

    if !state.loaded && !state.job.is_busy() && state.failed.is_none() {
        state.request_sheet(path, state.sheet_index);
    }

    let mut show_spinner = false;
    let mut switch_to: Option<usize> = None;
    if let Some(err) = &state.failed {
        ui.colored_label(ERROR_COLOR, err);
    } else if !state.loaded {
        show_spinner = true;
        ui.add_space(30.0);
        ui.add(egui::Spinner::new().size(28.0));
        ui.label(egui::RichText::new(rust_i18n::t!("preview.pdf_rendering").to_string()).small());
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }

    // NOTE: no early `return` above — the state (in-flight job and error
    // included) is persisted at the single exit at the bottom of this
    // function, every frame.
    if !show_spinner {
        // Data table in a fixed-height viewport so the sheet tabs below stay
        // pinned at the bottom of the panel (Office-style).
        let table_height = (ui.available_height() - 70.0).max(120.0);
        let grid = ui.visuals().widgets.noninteractive.bg_stroke;
        egui::ScrollArea::both()
            .id_salt(("xlsx_preview_table", path.as_os_str()))
            .auto_shrink([false, false])
            .max_height(table_height)
            .show(ui, |ui| {
                // Excel-like grid: neighbouring cells must sit flush against
                // each other, otherwise the separator lines can never join.
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                let zoom = state.zoom();
                let row_height = (24.0 * zoom).max(18.0);
                let mut table = TableBuilder::new(ui)
                    .striped(true)
                    .vscroll(false)
                    .min_scrolled_height(0.0);
                table = table.column(Column::auto().resizable(false));
                // Column width = longest content scaled by zoom (fonts and
                // widths scale together); resizable lets the user adjust.
                for c in 0..state.max_cols {
                    let chars = *state.col_chars.get(c).unwrap_or(&8) as f32;
                    let w = (chars * 9.0 * zoom + 18.0).clamp(36.0, 1200.0);
                    table = table.column(Column::initial(w).resizable(true));
                }
                // Grid lines are painted per ROW, not per cell: only then do
                // the vertical separators span a row that grew taller than its
                // nominal height (wrapped text), and the horizontal separators
                // join seamlessly across every column.
                let mut cell_rects: Vec<egui::Rect> = Vec::with_capacity(state.max_cols + 2);
                let mut separators: Vec<f32> = Vec::with_capacity(state.max_cols + 2);
                let mut painter: Option<egui::Painter> = None;
                let mut row_bottom = 0.0f32;
                table
                    .header(row_height, |mut header| {
                        header.col(|ui| {
                            ui.strong("行");
                        });
                        for c in 0..state.max_cols {
                            header.col(|ui| {
                                ui.strong(column_letter(c));
                            });
                        }
                    })
                    .body(|mut body| {
                        for (row_idx, row) in state.rows.iter().enumerate() {
                            cell_rects.clear();
                            row_bottom = 0.0;
                            body.row(row_height, |mut table_row| {
                                let (used, _) = table_row.col(|ui| {
                                    cell_rects.push(ui.max_rect());
                                    painter = Some(ui.painter().clone());
                                    ui.label(
                                        egui::RichText::new(format!("{}", row_idx + 1))
                                            .small()
                                            .weak(),
                                    );
                                });
                                row_bottom = row_bottom.max(used.bottom());
                                for c in 0..state.max_cols {
                                    let text = row.get(c).cloned().unwrap_or_default();
                                    let (used, _) = table_row.col(|ui| {
                                        cell_rects.push(ui.max_rect());
                                        if !text.is_empty() {
                                            // Padding only — no per-cell box:
                                            // the grid lines mark the cells.
                                            egui::Frame::new()
                                                .inner_margin(egui::Margin::symmetric(4, 3))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        egui::RichText::new(text)
                                                            .size((13.0 * zoom).max(9.0)),
                                                    );
                                                });
                                        }
                                    });
                                    row_bottom = row_bottom.max(used.bottom());
                                }
                                paint_grid_row(
                                    &painter,
                                    &cell_rects,
                                    &mut separators,
                                    row_bottom,
                                    grid,
                                );
                            });
                        }
                    });
            });
    }

    if state.total_rows > state.rows.len() || state.total_cols > state.max_cols {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(format!(
                "预览仅显示前 {} 行 × {} 列（共 {} 行 × {} 列），完整内容请打开阅读器",
                state.rows.len(),
                state.max_cols,
                state.total_rows,
                state.total_cols
            ))
            .small()
            .color(egui::Color32::GRAY),
        );
    }

    ui.add_space(6.0);
    // Bottom sheet tabs (Office-style). Returns the clicked sheet index.
    switch_to = render_sheet_tabs(ui, &state.sheet_names, state.sheet_index, state.job.is_busy(), &mut state.zoom);

    // Persist the zoom once it settles (small file in the app data dir).
    if (state.zoom - zoom_saved).abs() > 0.001 {
        save_zoom(state.zoom);
        zoom_saved = state.zoom;
    }

    if let Some(idx) = switch_to {
        if idx != state.sheet_index {
            state.sheet_index = idx;
            state.loaded = false;
            state.rows = Vec::new();
            state.failed = None;
            state.request_sheet(path, idx);
            ctx.request_repaint();
        }
    }

    // Persist the panel state every frame on this single exit — this is what
    // keeps the in-flight job and the error flag alive across frames.
    ctx.data_mut(|d| d.insert_temp(id, state));
}

/// Geometry of one grid row: `(top, bottom, x_start, x_end)`.
///
/// `cell_rects` holds the *nominal* cell rects of the row (full column width,
/// nominal row height) and `row_bottom` the row's real bottom — a cell whose
/// wrapped text is taller than the nominal height grows the whole row.
/// The x position of every vertical separator (one per column boundary plus the
/// right edge of the last cell) is pushed into `separators`.
fn grid_row_geometry(
    cell_rects: &[egui::Rect],
    row_bottom: f32,
    separators: &mut Vec<f32>,
) -> Option<(f32, f32, f32, f32)> {
    let first = cell_rects.first()?;
    let last = cell_rects.last()?;
    separators.clear();
    separators.extend(cell_rects.iter().skip(1).map(egui::Rect::left));
    separators.push(last.right());
    Some((
        first.top(),
        row_bottom.max(first.bottom()),
        first.left(),
        last.right(),
    ))
}

/// Paint one row of the Excel-like grid: a horizontal separator on the row's
/// top and bottom edge plus a vertical separator on every column boundary
/// (including the right edge of the last cell). Painted per row so the vertical
/// lines follow the row's real (auto-grown) height.
fn paint_grid_row(
    painter: &Option<egui::Painter>,
    cell_rects: &[egui::Rect],
    separators: &mut Vec<f32>,
    row_bottom: f32,
    stroke: egui::Stroke,
) {
    let Some(painter) = painter.as_ref() else {
        return;
    };
    let Some((top, bottom, x_start, x_end)) = grid_row_geometry(cell_rects, row_bottom, separators)
    else {
        return;
    };
    let snap = |v: f32| {
        let pp = painter.ctx().pixels_per_point().max(0.5);
        ((v * pp).round() + 0.5) / pp // centre a 1px line on a physical pixel
    };
    let (top, bottom) = (snap(top), snap(bottom));
    let (x_start, x_end) = (snap(x_start), snap(x_end));
    painter.hline(x_start..=x_end, top, stroke);
    painter.hline(x_start..=x_end, bottom, stroke);
    for x in separators.iter() {
        painter.vline(snap(*x), top..=bottom, stroke);
    }
}

/// Bottom sheet tab bar (Office-style). Returns the clicked sheet index.
fn render_sheet_tabs(
    ui: &mut egui::Ui,
    sheet_names: &[String],
    sheet_index: usize,
    busy: bool,
    zoom: &mut f32,
) -> Option<usize> {
    if sheet_names.is_empty() {
        return None;
    }
    ui.separator();
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        for (idx, name) in sheet_names.iter().enumerate() {
            let selected = idx == sheet_index;
            if ui
                .add_enabled(!busy, egui::Button::selectable(selected, name))
                .clicked()
            {
                clicked = Some(idx);
            }
        }
        // Excel-style zoom slider, pinned to the right edge of the tab row.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new(format!("{:.0}%", *zoom * 100.0))
                    .small()
                    .weak(),
            );
            ui.add(egui::Slider::new(zoom, 0.5..=3.0).show_value(false));
        });
    });
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(x: f32, y: f32, w: f32, h: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
    }

    /// The preview no longer draws a box per cell, so the grid must separate
    /// every column boundary and span the row's real height (a wrapped cell
    /// grows the whole row taller than the nominal row height).
    #[test]
    fn grid_row_separates_every_column_and_follows_a_grown_row() {
        let cells = [
            cell(0.0, 10.0, 40.0, 20.0),
            cell(40.0, 10.0, 60.0, 20.0),
            cell(100.0, 10.0, 30.0, 20.0),
        ];
        let mut separators = Vec::new();
        let (top, bottom, x_start, x_end) =
            grid_row_geometry(&cells, 80.0, &mut separators).expect("geometry");

        assert_eq!((top, x_start, x_end), (10.0, 0.0, 130.0));
        assert_eq!(bottom, 80.0, "a grown row reaches the tallest cell");
        // One separator per column boundary plus the right edge of the last cell.
        assert_eq!(separators, vec![40.0, 100.0, 130.0]);

        // Without content growth the row stops at its nominal height.
        let (_, bottom, _, _) = grid_row_geometry(&cells, 0.0, &mut separators).expect("geometry");
        assert_eq!(bottom, 30.0);

        // A new row replaces the previous separators instead of appending.
        let single = [cell(5.0, 0.0, 25.0, 12.0)];
        let (_, _, x_start, x_end) =
            grid_row_geometry(&single, 0.0, &mut separators).expect("geometry");
        assert_eq!((x_start, x_end), (5.0, 30.0));
        assert_eq!(separators, vec![30.0]);
    }

    #[test]
    fn grid_row_without_cells_has_no_geometry() {
        let mut separators = Vec::new();
        assert_eq!(grid_row_geometry(&[], 10.0, &mut separators), None);
        assert!(separators.is_empty());
    }

    #[test]
    fn parse_zoom_accepts_valid_values_and_rejects_the_rest() {
        assert_eq!(parse_zoom_text("1.750"), Some(1.75));
        assert_eq!(parse_zoom_text(" 2.5 "), Some(2.5));
        // Below the supported range → rejected (same rule as load_zoom_default).
        assert_eq!(parse_zoom_text("0.1"), None);
        assert_eq!(parse_zoom_text("x"), None);
        assert_eq!(parse_zoom_text(""), None);
    }

    /// Roundtrip of the on-disk zoom text format: `format!("{:.3}")` write →
    /// read → `parse_zoom_text`. Only the formatting + file I/O + parsing is
    /// exercised; the real store lives in the app-data dir (untouched here),
    /// so this runs in a unique temp subdirectory.
    #[test]
    fn zoom_text_format_parse_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "mtt-xlsx-zoom-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("xlsx_preview_zoom.txt");
        std::fs::write(&path, format!("{:.3}", 1.75_f32)).unwrap();
        let stored = std::fs::read_to_string(&path).unwrap();
        assert_eq!(parse_zoom_text(&stored), Some(1.75));
        std::fs::remove_dir_all(&dir).ok();
    }
}
