//! Settings section for the MTT search service: live status plus a single
//! "install / update" entry that reuses the elevated install flow (stop the
//! running service, re-register the portable folder's service executable in
//! place, restart). This is the always-visible entry point — the warning
//! toast button only appears while the service is offline.

use crate::app::ImageViewerApp;
use crate::application::notification::NotificationLevel;
use crate::ui::components::settings_ui;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

pub(crate) fn render_search_service_section(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    settings_ui::section_header(
        ui,
        &t!("settings.search_service"),
        &t!("settings.search_service_description"),
    );

    let (status_text, status_color) = if app.global_search.service_install_in_flight {
        (
            t!("settings.search_service_status_installing").to_string(),
            NotificationLevel::Warning.accent_color(),
        )
    } else if app.global_search.available {
        (
            t!("settings.search_service_status_online").to_string(),
            NotificationLevel::Success.accent_color(),
        )
    } else {
        (
            t!("settings.search_service_status_offline").to_string(),
            NotificationLevel::Error.accent_color(),
        )
    };

    ui.horizontal(|ui| {
        ui.label(t!("settings.search_service_status_label").to_string());
        ui.label(
            egui::RichText::new(status_text)
                .strong()
                .color(status_color),
        );
    });
    ui.add_space(8.0);

    let installing = app.global_search.service_install_in_flight;
    let button = egui::Button::new(t!("settings.search_service_install_update"));
    if ui
        .add_enabled(!installing, button)
        .clicked()
    {
        crate::app::operations::search_service::start_search_service_install(app);
    }
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(t!("settings.search_service_note").to_string())
            .small()
            .color(theme::secondary_text_color(ui.ctx())),
    );
}
