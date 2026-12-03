use super::*;

/// The panel fill comes from the active palette: `System` samples the Windows
/// palette live, so only the "no palette" modes fall back to egui's default.
fn expected_panel_fill(ctx: &egui::Context, dark: bool) -> egui::Color32 {
    effective_palette(ctx, ThemeMode::System, dark)
        .map(|palette| palette.background)
        .unwrap_or_else(|| {
            if dark {
                egui::Visuals::dark().panel_fill
            } else {
                egui::Visuals::light().panel_fill
            }
        })
}

#[test]
fn system_theme_uses_the_resolved_value_and_preserves_system_mode() {
    let ctx = egui::Context::default();
    for dark in [true, false, true] {
        apply_system_theme_visuals(&ctx, dark);
        assert_eq!(current_mode(&ctx), ThemeMode::System);
        assert_eq!(ctx.global_style().visuals.dark_mode, dark);
        assert_eq!(
            ctx.global_style().visuals.panel_fill,
            expected_panel_fill(&ctx, dark)
        );
    }
}