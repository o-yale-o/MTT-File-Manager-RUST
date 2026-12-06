use crate::ui::components::MediaPreview;
use crate::ui::preview_panel::actions::PreviewPanelAction;
use crate::ui::preview_panel::video_preview::fullscreen_transition::{leave_fullscreen, ExitOptions};
use crate::ui::preview_panel::video_preview::playback_surface::{render_playback_surface, DoubleClick};
use crate::ui::preview_panel::video_preview::snapshot::PlaybackSnapshot;
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui;

/// Send the fullscreen viewport command on the first frame this mode renders.
///
/// Timing requirement: entering fullscreen only flips the flags (detached
/// double-click / fullscreen button); the actual `Fullscreen(true)` command has
/// to be emitted from the render loop of the frame that draws the fullscreen
/// surface, so the viewport switch happens together with the surface — not
/// from the click handler of the previous mode.
fn enter_fullscreen(ui: &egui::Ui, preview: &mut MediaPreview) {
    if !preview.fullscreen_applied() {
        if preview.prev_app_maximized() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Maximized(false));
        }
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        preview.set_fullscreen_applied(true);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_fullscreen_video(
    ui: &mut egui::Ui,
    preview: &mut MediaPreview,
    svg_manager: &mut SvgIconManager,
    frame: Option<&eframe::Frame>,
    current_time: f64,
    duration: f64,
    volume: f32,
    is_muted: bool,
    is_playing: bool,
) -> Option<PreviewPanelAction> {
    enter_fullscreen(ui, preview);

    // Use viewport inner rect (actual drawable area)
    let screen_rect = ui
        .ctx()
        .input(|i| i.viewport().inner_rect)
        .unwrap_or_else(|| ui.ctx().viewport_rect());

    egui::Area::new(egui::Id::new("video_fullscreen"))
        .fixed_pos(screen_rect.min)
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            ui.set_min_size(screen_rect.size());
            ui.painter()
                .rect_filled(screen_rect, 0.0, egui::Color32::BLACK);

            let snapshot = PlaybackSnapshot {
                current_time,
                duration,
                volume,
                is_muted,
                is_playing,
            };

            // Double-click on the video area exits fullscreen.
            let vol_action = render_playback_surface(
                ui,
                preview,
                svg_manager,
                frame,
                screen_rect,
                snapshot,
                DoubleClick::ExitFullscreen,
            );

            // ESC to exit fullscreen
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                leave_fullscreen(
                    ui,
                    preview,
                    ExitOptions {
                        toggle_maximized: true,
                        clear_forced_size: true,
                        reset_last_rect: true,
                    },
                );
            }

            vol_action
        })
        .inner
}
