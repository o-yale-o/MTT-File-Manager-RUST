//! Pure geometry helpers for the detached (floating) video window.

use eframe::egui;

/// Bounds and screen constraints applied to restored floating-window geometry.
pub(crate) struct WindowGeometry {
    pub min_width: f32,
    pub min_height: f32,
    pub max_width: f32,
    pub max_height: f32,
    /// Current viewport rect; restored windows are pulled back inside it.
    pub screen: egui::Rect,
    /// Desired width/height ratio of the video (display aspect ratio).
    pub target_aspect: f32,
}

/// Clamp a restored window rect to the allowed size range, normalize it when it
/// drifts too far from the video aspect ratio, and pull it back on screen.
pub(crate) fn sanitize_rect(rect: egui::Rect, g: &WindowGeometry) -> egui::Rect {
    let mut w = rect.width().max(g.min_width).min(g.max_width);
    let mut h = rect.height().max(g.min_height).min(g.max_height);

    // If restored geometry diverges too much from video DAR, normalize it.
    let current_aspect = if h > 0.0 { w / h } else { g.target_aspect };
    let drift = (current_aspect / g.target_aspect - 1.0).abs();
    if drift > 0.22 {
        let h_from_w = (w / g.target_aspect).clamp(g.min_height, g.max_height);
        let w_from_h = (h * g.target_aspect).clamp(g.min_width, g.max_width);

        let cost_keep_w = (h_from_w - h).abs();
        let cost_keep_h = (w_from_h - w).abs();
        if cost_keep_w <= cost_keep_h {
            h = h_from_w;
        } else {
            w = w_from_h;
            h = (w / g.target_aspect).clamp(g.min_height, g.max_height);
        }
    }

    let max_x = (g.screen.max.x - w).max(g.screen.min.x);
    let max_y = (g.screen.max.y - h).max(g.screen.min.y);
    let x = rect.min.x.clamp(g.screen.min.x, max_x);
    let y = rect.min.y.clamp(g.screen.min.y, max_y);
    egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
}

/// Centered default-size rect inside `screen`, used when no previous window
/// rect is known.
pub(crate) fn centered_rect(screen: egui::Rect, width: f32, height: f32) -> egui::Rect {
    let center = screen.center();
    egui::Rect::from_min_size(
        egui::pos2(center.x - width / 2.0, center.y - height / 2.0),
        egui::vec2(width, height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry(screen: egui::Rect, target_aspect: f32) -> WindowGeometry {
        WindowGeometry {
            min_width: 780.0,
            min_height: 450.0,
            max_width: 1200.0,
            max_height: 800.0,
            screen,
            target_aspect,
        }
    }

    #[test]
    fn clamps_to_min_and_max_size() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(3000.0, 2000.0));
        let g = geometry(screen, 16.0 / 9.0);

        // Below minimums: both dimensions are raised.
        let tiny = sanitize_rect(
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 50.0)),
            &g,
        );
        assert_eq!(tiny.width(), 780.0);
        assert_eq!(tiny.height(), 450.0);

        // Above maximums: both dimensions are lowered.
        let huge = sanitize_rect(
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(5000.0, 4000.0)),
            &g,
        );
        assert_eq!(huge.width(), 1200.0);
        assert_eq!(huge.height(), 800.0);
    }

    #[test]
    fn normalizes_when_aspect_drift_exceeds_threshold() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(3000.0, 2000.0));
        let target = 16.0_f32 / 9.0;
        let g = geometry(screen, target);

        // Width in range, height wildly off the target aspect (>22% drift).
        // The height is first clamped to 800, then the cheaper correction
        // (derive width from height, then re-derive height from the new width)
        // wins, ending at 1200 x 675.
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(960.0, 900.0));
        let out = sanitize_rect(rect, &g);
        let drift = (out.aspect_ratio() / target - 1.0).abs();
        assert!(
            drift <= 0.22,
            "expected normalized aspect, got {} (drift {drift})",
            out.aspect_ratio()
        );
        assert_eq!(out.width(), 1200.0);
        assert_eq!(out.height(), 675.0);
    }

    #[test]
    fn pulls_off_screen_window_back_inside_screen() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0));
        let g = geometry(screen, 16.0 / 9.0);

        // Window completely outside the screen to the bottom-right.
        let rect = egui::Rect::from_min_size(egui::pos2(4000.0, 3000.0), egui::vec2(800.0, 450.0));
        let out = sanitize_rect(rect, &g);
        assert!(screen.contains_rect(out), "rect {out:?} escaped screen");

        // Window with negative position is clamped to the top-left corner.
        let rect = egui::Rect::from_min_size(egui::pos2(-500.0, -500.0), egui::vec2(800.0, 450.0));
        let out = sanitize_rect(rect, &g);
        assert_eq!(out.min, screen.min);
    }

    #[test]
    fn centered_rect_matches_screen_center() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0));
        let rect = centered_rect(screen, 800.0, 500.0);
        assert_eq!(rect.center(), screen.center());
        assert_eq!(rect.size(), egui::vec2(800.0, 500.0));
    }
}
