use crate::ui::components::MediaPreview;
use crate::ui::preview_panel::actions::PreviewPanelAction;
use crate::ui::preview_panel::video_preview::fullscreen_transition::{leave_fullscreen, ExitOptions};
use crate::ui::preview_panel::video_preview::playback_surface::{render_playback_surface, DoubleClick};
use crate::ui::preview_panel::video_preview::snapshot::PlaybackSnapshot;
use crate::ui::preview_panel::video_preview::window_geometry::{self, WindowGeometry};
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui;

#[allow(clippy::too_many_arguments)]
pub fn render_detached_video(
    ui: &mut egui::Ui,
    preview: &mut MediaPreview,
    svg_manager: &mut SvgIconManager,
    frame: Option<&eframe::Frame>,
    filename: &str,
    current_time: f64,
    duration: f64,
    volume: f32,
    is_muted: bool,
    is_playing: bool,
) -> Option<PreviewPanelAction> {
    // 2. Floating Window logic
    let mut open = true;
    let mut should_restore = preview.should_restore();
    let last_known_rect = preview.get_last_window_rect();

    // Detect minimize/restore cycle to preserve window position
    let is_minimized = ui.ctx().input(|i| i.viewport().minimized.unwrap_or(false));
    if is_minimized && !preview.was_minimized() {
        // Just got minimized - mark it
        preview.set_was_minimized(true);
    } else if !is_minimized && preview.was_minimized() {
        // Just got restored from minimize - force window restore
        preview.set_was_minimized(false);
        if last_known_rect.is_some() {
            should_restore = true;
            preview.set_restore_needed(true);
        }
    }

    // Restore from fullscreen if needed
    if preview.fullscreen_applied() && !preview.is_maximized() {
        leave_fullscreen(
            ui,
            preview,
            ExitOptions {
                toggle_maximized: false,
                clear_forced_size: false,
                reset_last_rect: false,
            },
        );
    }

    // Condition Window Builder
    // Minimum width to fit all controls properly (increased to prevent overlap)
    let min_window_width = 780.0;
    let min_window_height = 450.0;
    let default_window_width = 800.0;
    let default_window_height = 500.0;
    let screen = ui.ctx().viewport_rect();
    let max_window_width = (screen.width() * 0.92).max(min_window_width);
    let max_window_height = (screen.height() * 0.90).max(min_window_height);
    let target_aspect: f32 = preview
        .video_aspect()
        .filter(|a| a.is_finite() && *a > 0.2 && *a < 5.0)
        .map(|a| a as f32)
        .unwrap_or(16.0_f32 / 9.0_f32);

    let geometry = WindowGeometry {
        min_width: min_window_width,
        min_height: min_window_height,
        max_width: max_window_width,
        max_height: max_window_height,
        screen,
        target_aspect,
    };
    let sanitize_rect = |rect: egui::Rect| window_geometry::sanitize_rect(rect, &geometry);

    let mut window_builder = egui::Window::new(filename)
        .open(&mut open)
        .collapsible(false)
        .title_bar(true)
        // Fix Z-Order overlap with Resize Handles (which are Foreground)
        .order(egui::Order::Foreground)
        .min_size([min_window_width, min_window_height])
        .max_size([max_window_width, max_window_height]);

    if should_restore {
        // Force restoration to previous size for one frame
        let rect = last_known_rect
            .map(sanitize_rect)
            .unwrap_or_else(|| window_geometry::centered_rect(screen, default_window_width, default_window_height));
        window_builder = window_builder.current_pos(rect.min).fixed_size(rect.size());
    } else {
        // Normal Floating State - use last known position if available
        window_builder = match last_known_rect {
            Some(rect) => {
                let rect = sanitize_rect(rect);
                window_builder
                    .default_pos(rect.min)
                    .default_size([rect.width(), rect.height()])
                    .resizable(true)
            }
            None => window_builder
                .default_size([default_window_width, default_window_height])
                .resizable(true),
        };
    }

    let snapshot = PlaybackSnapshot {
        current_time,
        duration,
        volume,
        is_muted,
        is_playing,
    };

    // Volume changes from the control bar are propagated to the caller.
    let mut vol_action_out = None;
    let window_response = window_builder.show(ui.ctx(), |ui| {
        // Video takes 100% when idle, shrinks when controls are shown.
        // Double-click on the video area enters fullscreen (flags only; the
        // Fullscreen(true) command is sent by render_fullscreen_video next frame).
        let total_rect = ui.available_rect_before_wrap();
        vol_action_out = render_playback_surface(
            ui,
            preview,
            svg_manager,
            frame,
            total_rect,
            snapshot,
            DoubleClick::EnterFullscreen,
        )
    });
    let vol_action = vol_action_out;

    // Post-Show Logic (only for windowed mode)
    // 1. If Normal State, update last_known_rect
    // PROTECT: Only save if NOT minimized AND size is valid (>50px) to prevent "squashed" restore
    if !should_restore && !is_minimized {
        if let Some(inner) = &window_response {
            let r = inner.response.rect;
            if r.width() > 50.0 && r.height() > 50.0 {
                let corrected = sanitize_rect(r);
                preview.set_last_window_rect(corrected);
            }
        }
    }

    // 2. Clear Restore Flag
    if should_restore {
        preview.complete_restore();
    }

    // Handle close
    if !open {
        if preview.is_maximized() {
            leave_fullscreen(
                ui,
                preview,
                ExitOptions {
                    toggle_maximized: false,
                    clear_forced_size: true,
                    reset_last_rect: true,
                },
            );
        }
        preview.set_detached(false);
    }

    // ESC in detached window mode should re-dock only when player/app is focused.
    if open && !preview.is_maximized() && ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
        let app_focused = ui.ctx().input(|i| i.viewport().focused.unwrap_or(false));

        #[cfg(target_os = "windows")]
        let player_focused = {
            preview
                .get_hwnd()
                .map(crate::infrastructure::windows::is_foreground_window)
                .unwrap_or(false)
        };

        #[cfg(not(target_os = "windows"))]
        let player_focused = false;

        if app_focused || player_focused {
            preview.set_detached(false);
        }
    }

    vol_action
}
