//! Keyboard shortcuts shared by the fullscreen and detached video surfaces.

use crate::ui::components::MediaPreview;
use eframe::egui;

/// Volume change per key press, clamped to `0.0..=1.0`.
pub(crate) fn step_volume(volume: f32, up: bool) -> f32 {
    const VOLUME_STEP: f32 = 0.05;
    if up {
        (volume + VOLUME_STEP).min(1.0)
    } else {
        (volume - VOLUME_STEP).max(0.0)
    }
}

/// Seek by one step, clamped to `0.0..=duration`.
pub(crate) fn step_seek(position: f64, duration: f64, forward: bool) -> f64 {
    const SEEK_STEP: f64 = 5.0;
    if forward {
        (position + SEEK_STEP).min(duration)
    } else {
        (position - SEEK_STEP).max(0.0)
    }
}

/// Handle volume (Up/Down) and seek (Left/Right) shortcuts with OSD feedback
/// rendered natively by MPV via the show-text command.
pub(crate) fn handle_shortcuts(
    ui: &egui::Ui,
    preview: &mut MediaPreview,
    volume: f32,
    current_time: f64,
    duration: f64,
    use_native_osc: bool,
) {
    const OSD_DURATION_MS: i64 = 2000;

    if use_native_osc {
        return;
    }

    if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
        let new_vol = step_volume(volume, true);
        preview.set_volume(new_vol);
        let msg = format!("Volume: {}%", (new_vol * 100.0).round() as i32);
        preview.show_osd(&msg, OSD_DURATION_MS);
        preview.reset_mouse_activity();
    }
    if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
        let new_vol = step_volume(volume, false);
        preview.set_volume(new_vol);
        let msg = format!("Volume: {}%", (new_vol * 100.0).round() as i32);
        preview.show_osd(&msg, OSD_DURATION_MS);
        preview.reset_mouse_activity();
    }
    if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
        let new_time = step_seek(current_time, duration, true);
        preview.seek(new_time);
        let display_time = crate::ui::components::media_preview::format_time(new_time);
        let display_dur = crate::ui::components::media_preview::format_time(duration);
        let msg = format!("{} / {}", display_time, display_dur);
        preview.show_osd(&msg, OSD_DURATION_MS);
        preview.reset_mouse_activity();
    }
    if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
        let new_time = step_seek(current_time, duration, false);
        preview.seek(new_time);
        let display_time = crate::ui::components::media_preview::format_time(new_time);
        let display_dur = crate::ui::components::media_preview::format_time(duration);
        let msg = format!("{} / {}", display_time, display_dur);
        preview.show_osd(&msg, OSD_DURATION_MS);
        preview.reset_mouse_activity();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_steps_are_clamped_at_both_bounds() {
        assert_eq!(step_volume(0.0, true), 0.05);
        assert_eq!(step_volume(0.0, false), 0.0);
        assert_eq!(step_volume(1.0, true), 1.0);
        assert_eq!(step_volume(1.0, false), 0.95);
        assert_eq!(step_volume(0.98, true), 1.0);
        assert_eq!(step_volume(0.02, false), 0.0);
    }

    #[test]
    fn seek_steps_are_clamped_at_zero_and_duration() {
        assert_eq!(step_seek(0.0, 100.0, true), 5.0);
        assert_eq!(step_seek(0.0, 100.0, false), 0.0);
        assert_eq!(step_seek(100.0, 100.0, true), 100.0);
        assert_eq!(step_seek(98.0, 100.0, true), 100.0);
        assert_eq!(step_seek(2.0, 100.0, false), 0.0);
    }
}
