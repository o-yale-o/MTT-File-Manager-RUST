use super::detail_row;
use crate::domain::file_entry::FileEntry;
use crate::ui::preview_panel::actions::PreviewPanelAction;
use eframe::egui;
use rust_i18n::t;

/// i18n label per logical version-resource field. Only fields that have no
/// row elsewhere in the info table are mapped — the General rows already
/// cover type / dates / size, so those are never duplicated here.
fn label_for_key(key: &str) -> String {
    match key {
        "FileDescription" => t!("file_info.ver_file_description").to_string(),
        "FileVersion" => t!("file_info.ver_file_version").to_string(),
        "ProductName" => t!("file_info.ver_product_name").to_string(),
        "ProductVersion" => t!("file_info.ver_product_version").to_string(),
        "CompanyName" => t!("file_info.ver_company").to_string(),
        "LegalCopyright" => t!("file_info.ver_copyright").to_string(),
        "Language" => t!("file_info.ver_language").to_string(),
        other => format!("{other}:"),
    }
}

/// "详细信息" section: the PE version-resource rows (file description,
/// file/product version, product name, company, copyright, language) shown
/// for non-previewable files (the fallback visual). Data arrives from the
/// background worker keyed by (path, mtime, size) — a stale entry never
/// reaches here because the panel only accepts an exact key match, so an
/// on-disk replacement always triggers a fresh read.
pub(super) fn render_version_rows(
    ui: &mut egui::Ui,
    file: &FileEntry,
    version_rows: Option<&[(String, String)]>,
    is_loading: bool,
) -> Option<PreviewPanelAction> {
    if !crate::app::file_version_info::can_show_file_version_info(file) {
        return None;
    }

    let Some(rows) = version_rows else {
        if is_loading {
            // First read in flight: stay quiet until data lands.
            return None;
        }
        // No keyed result yet (fresh selection or the file changed on disk).
        return Some(PreviewPanelAction::LoadFileVersion(file.path.clone()));
    };
    if rows.is_empty() {
        // No version resource: nothing to show, nothing to request.
        return None;
    }

    ui.add_space(6.0);
    ui.separator();
    ui.add_space(6.0);

    for (key, value) in rows {
        detail_row(ui, &label_for_key(key), |ui| {
            ui.add(egui::Label::new(value.clone()).wrap());
        });
    }

    None
}
