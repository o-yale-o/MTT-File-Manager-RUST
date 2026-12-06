//! Shared "leave fullscreen" sequence for the video preview.
//!
//! Every exit site previously hand-wrote a slightly different subset of these
//! steps; [`ExitOptions`] expresses the per-site differences so the sequence
//! lives in exactly one place.

use crate::ui::components::MediaPreview;
use eframe::egui;

/// Which side effects a specific exit site performs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ExitOptions {
    /// Flip `preview.is_maximized()` back off (only sites that actually leave
    /// fullscreen mode; restore/cleanup sites pass `false`).
    pub toggle_maximized: bool,
    /// Clear the MPV forced size (`set_forced_size(None)`).
    pub clear_forced_size: bool,
    /// Reset the native surface rect cache to force an MPV window resize.
    pub reset_last_rect: bool,
}

/// Restore from fullscreen: clears the applied flag, optionally resets the
/// forced size / saved rect / maximized flag, then sends `Fullscreen(false)`
/// and, when the app was maximized before fullscreen, `Maximized(true)`.
pub(crate) fn leave_fullscreen(ui: &egui::Ui, preview: &mut MediaPreview, opts: ExitOptions) {
    preview.set_fullscreen_applied(false);
    if opts.clear_forced_size {
        preview.set_forced_size(None); // Clear forced size when exiting fullscreen
    }
    if opts.reset_last_rect {
        preview.reset_last_rect(); // Force MPV window resize
    }
    if opts.toggle_maximized {
        preview.toggle_maximized();
    }
    ui.ctx()
        .send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
    if preview.prev_app_maximized() {
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::components::{MediaPreview, MpvPreview};
    use std::path::PathBuf;

    fn input_with_screen() -> egui::RawInput {
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        ));
        input
    }

    fn video_preview() -> MediaPreview {
        let path = PathBuf::from("video.mp4");
        MediaPreview::Video(Box::new(MpvPreview::new(path)))
    }

    fn commands_for(preview: &mut MediaPreview, opts: ExitOptions) -> Vec<egui::ViewportCommand> {
        let ctx = egui::Context::default();
        let out = ctx.run_ui(input_with_screen(), |ui| {
            leave_fullscreen(ui, preview, opts);
        });
        out.viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.commands.clone())
            .unwrap_or_default()
    }

    #[test]
    fn exit_sends_fullscreen_false_and_restores_maximized_when_needed() {
        let mut preview = video_preview();
        preview.toggle_maximized(); // enter fullscreen mode first
        preview.set_prev_app_maximized(true);
        let cmds = commands_for(
            &mut preview,
            ExitOptions {
                toggle_maximized: true,
                clear_forced_size: true,
                reset_last_rect: true,
            },
        );
        assert_eq!(
            cmds,
            vec![
                egui::ViewportCommand::Fullscreen(false),
                egui::ViewportCommand::Maximized(true),
            ]
        );
        assert!(!preview.fullscreen_applied());
        assert!(!preview.is_maximized());
    }

    #[test]
    fn exit_without_prev_maximized_omits_maximized_true() {
        let mut preview = video_preview();
        preview.toggle_maximized(); // enter fullscreen mode first
        preview.set_prev_app_maximized(false);
        let cmds = commands_for(
            &mut preview,
            ExitOptions {
                toggle_maximized: true,
                clear_forced_size: true,
                reset_last_rect: true,
            },
        );
        assert_eq!(cmds, vec![egui::ViewportCommand::Fullscreen(false)]);
    }

    #[test]
    fn cleanup_only_options_flip_nothing_but_flags() {
        let mut preview = video_preview();
        preview.toggle_maximized(); // enter fullscreen mode first
        preview.set_fullscreen_applied(true);
        preview.set_prev_app_maximized(true);
        let cmds = commands_for(
            &mut preview,
            ExitOptions {
                toggle_maximized: false,
                clear_forced_size: false,
                reset_last_rect: false,
            },
        );
        assert_eq!(
            cmds,
            vec![
                egui::ViewportCommand::Fullscreen(false),
                egui::ViewportCommand::Maximized(true),
            ]
        );
        // Without `toggle_maximized`, the fullscreen flag itself stays on.
        assert!(preview.is_maximized());
        assert!(!preview.fullscreen_applied());
    }

    #[test]
    fn cleanup_only_options_keep_forced_size() {
        let mut preview = video_preview();
        preview.set_forced_size(Some(egui::vec2(1280.0, 720.0)));
        let cmds = commands_for(
            &mut preview,
            ExitOptions {
                toggle_maximized: false,
                clear_forced_size: false,
                reset_last_rect: false,
            },
        );
        // prev_app_maximized defaults to false, so no Maximized(true) is sent.
        assert_eq!(cmds, vec![egui::ViewportCommand::Fullscreen(false)]);
        // forced_size is read through the public enum variant + pub field;
        // no change to src/ui/components/** is needed.
        if let MediaPreview::Video(player) = &preview {
            assert_eq!(player.forced_size, Some(egui::vec2(1280.0, 720.0)));
        } else {
            panic!("expected MediaPreview::Video");
        }
    }
}
