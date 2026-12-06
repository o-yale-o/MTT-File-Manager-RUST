//! Shared rendering of the video playback surface (video area + auto-hiding
//! control bar), used by both the fullscreen and the detached window modes.

use crate::ui::components::MediaPreview;
use crate::ui::preview_panel::actions::PreviewPanelAction;
use crate::ui::preview_panel::video_preview::controls::{
    CONTROL_BAR_HEIGHT, ControlAction, draw_video_controls,
};
use crate::ui::preview_panel::video_preview::fullscreen_transition::{
    ExitOptions, leave_fullscreen,
};
use crate::ui::preview_panel::video_preview::shortcuts::handle_shortcuts;
use crate::ui::preview_panel::video_preview::snapshot::PlaybackSnapshot;
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui;

/// What a double click on the video surface should do.
#[derive(Clone, Copy, Debug)]
pub(crate) enum DoubleClick {
    /// Detached window: record the pre-fullscreen maximized state and flip the
    /// flag; the `Fullscreen(true)` command is sent by `render_fullscreen_video`
    /// on the next frame.
    EnterFullscreen,
    /// Fullscreen mode: run the full leave-fullscreen sequence.
    ExitFullscreen,
}

/// Split the total surface into the video rect and the control-bar rect.
/// When `show_controls` is false the control bar has zero height and the video
/// takes the whole surface.
pub(crate) fn layout(total: egui::Rect, show_controls: bool) -> (egui::Rect, egui::Rect) {
    let control_height = if show_controls {
        CONTROL_BAR_HEIGHT
    } else {
        0.0
    };
    let video_height = total.height() - control_height;
    let video_rect = egui::Rect::from_min_size(total.min, egui::vec2(total.width(), video_height));
    let controls_rect = egui::Rect::from_min_size(
        egui::pos2(total.min.x, total.min.y + video_height),
        egui::vec2(total.width(), control_height),
    );
    (video_rect, controls_rect)
}

/// Control-area rect used for hover detection (always `CONTROL_BAR_HEIGHT`
/// tall, independent of whether controls are currently shown).
fn controls_hover_rect(total: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_size(
        egui::pos2(total.min.x, total.max.y - CONTROL_BAR_HEIGHT),
        egui::vec2(total.width(), CONTROL_BAR_HEIGHT),
    )
}

/// Render the playback surface: hover keep-alive, auto-hide controls, the
/// video area, the control bar and the repaint schedule.
pub(crate) fn render_playback_surface(
    ui: &mut egui::Ui,
    preview: &mut MediaPreview,
    svg_manager: &mut SvgIconManager,
    frame: Option<&eframe::Frame>,
    total_rect: egui::Rect,
    snapshot: PlaybackSnapshot,
    double_click: DoubleClick,
) -> Option<PreviewPanelAction> {
    let use_native_osc = preview.native_osc_active();
    let mut vol_action: Option<PreviewPanelAction> = None;
    let total_size = total_rect.size();

    // Control area rect (always calculate for hover detection)
    let control_rect_hover = controls_hover_rect(total_rect);

    if !use_native_osc {
        // Check if mouse is over control area and keep visible
        let mouse_over_controls = ui.input(|i| {
            i.pointer
                .hover_pos()
                .map(|p| control_rect_hover.contains(p))
                .unwrap_or(false)
        });

        if mouse_over_controls {
            preview.reset_mouse_activity();
        }
    }

    // Determine if controls should be visible
    let show_controls = if use_native_osc {
        false
    } else {
        preview.controls_active()
    };

    let (video_rect, control_rect) = layout(total_rect, show_controls);

    // Allocate the full area with click detection
    let video_response = ui.allocate_exact_size(total_size, egui::Sense::click());

    // Double-click on video area enters/exits fullscreen.
    if video_response.1.double_clicked() {
        match double_click {
            DoubleClick::EnterFullscreen => {
                let was_maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
                preview.set_prev_app_maximized(was_maximized);
                preview.set_fullscreen_applied(false);
                preview.toggle_maximized();
            }
            DoubleClick::ExitFullscreen => {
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
        }
    }

    // Keyboard shortcuts: volume (Up/Down) and seek (Left/Right)
    handle_shortcuts(
        ui,
        preview,
        snapshot.volume,
        snapshot.current_time,
        snapshot.duration,
        use_native_osc,
    );

    // Render Video
    let mut video_ui = ui.new_child(egui::UiBuilder::new().max_rect(video_rect));
    preview.set_forced_size(Some(video_rect.size()));
    preview.show(&mut video_ui, frame);

    // Render Controls when active
    if show_controls {
        // Background - use theme-aware colors (same as windowed mode)
        let bg_color = if ui.visuals().dark_mode {
            egui::Color32::from_rgb(35, 35, 38) // Dark mode panel background
        } else {
            egui::Color32::from_rgb(245, 245, 248) // Light mode panel background
        };
        ui.painter().rect_filled(control_rect, 0.0, bg_color);

        let mut control_ui = ui.new_child(egui::UiBuilder::new().max_rect(control_rect));
        control_ui.add_space(6.0);
        if let Some(ctrl) = draw_video_controls(
            &mut control_ui,
            preview,
            control_rect.width() - 20.0,
            svg_manager,
            snapshot.is_playing,
            snapshot.current_time,
            snapshot.duration,
            snapshot.volume,
            snapshot.is_muted,
            true, // use_detached_layout (fullscreen/detached both use the full control set)
        ) {
            match ctrl {
                ControlAction::VolumeChanged(vol) => {
                    vol_action = Some(PreviewPanelAction::VolumeChanged(vol));
                }
                ControlAction::DetachRequested => {
                    // Already detached / not applicable in fullscreen — ignore.
                }
            }
        }
    }

    // Request repaint to check timeout and hide controls
    // Only repaint when video is playing or controls visible (perf optimization)
    if snapshot.is_playing || preview.controls_active() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(200));
    }

    vol_action
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total() -> egui::Rect {
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))
    }

    #[test]
    fn with_controls_visible_video_sits_above_full_height_control_bar() {
        let total = total();
        let (video, controls) = layout(total, true);
        assert_eq!(video.height(), total.height() - CONTROL_BAR_HEIGHT);
        assert_eq!(controls.height(), CONTROL_BAR_HEIGHT);
        assert_eq!(video.min, total.min);
        assert_eq!(controls.min.y, video.max.y);
        assert_eq!(controls.max, total.max);
        assert_eq!(video.width(), total.width());
    }

    #[test]
    fn with_controls_hidden_video_takes_the_whole_surface() {
        let total = total();
        let (video, controls) = layout(total, false);
        assert_eq!(video, total);
        assert_eq!(controls.height(), 0.0);
        assert_eq!(controls.min.y, total.max.y);
    }

    #[test]
    fn hover_rect_always_covers_the_bottom_control_strip() {
        let total = total();
        let hover = controls_hover_rect(total);
        assert_eq!(hover.height(), CONTROL_BAR_HEIGHT);
        assert_eq!(hover.max, total.max);
    }
}
