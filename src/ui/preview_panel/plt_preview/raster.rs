//! PLT → bitmap rasterization with tiny-skia (same backend as the SVG
//! preview). Runs on the background worker thread; the UI thread only does
//! `ctx.load_texture` on the finished [`egui::ColorImage`].
//!
//! HPGL's origin is bottom-left with Y pointing up; egui/tiny-skia screens
//! have Y pointing down. The flip is applied manually to every point before
//! the path is built, and stroking uses `Transform::identity()` so stroke
//! widths are never scaled by a transform.

use eframe::egui;

use super::hpgl::{PltDrawing, PltStroke};

/// Horizontal render target in pixels (same class as the SVG preview).
pub(crate) const TARGET_WIDTH: usize = 1024;
/// 2% margin on every side of the bitmap.
const MARGIN_FRACTION: f64 = 0.02;
/// Stroke width in pixels.
const STROKE_WIDTH: f32 = 1.25;

/// Pen → RGB (dark ink on white; pure HPGL yellow would be invisible).
const COLOR_DEFAULT: [u8; 3] = [0x11, 0x11, 0x11];
const PEN_COLORS: &[[u8; 3]] = &[
    [0x11, 0x11, 0x11], // pen 0 → default ink
    [0x11, 0x11, 0x11], // pen 1 → black
    [0xC8, 0x96, 0x00], // pen 2 → deep gold (pure yellow is invisible on white)
    [0xD6, 0x27, 0x28], // pen 3 → red
    [0x2C, 0xA0, 0x2C], // pen 4 → green
    [0x1F, 0x77, 0xB4], // pen 5 → blue
    [0x94, 0x67, 0xBD], // pen 6 → purple
    [0x17, 0xBE, 0xCF], // pen 7 → cyan
    [0xFF, 0x7F, 0x0E], // pen 8 → orange
];

fn pen_color(pen: u8) -> tiny_skia::Color {
    let [r, g, b] = PEN_COLORS
        .get(pen as usize)
        .copied()
        .unwrap_or(COLOR_DEFAULT);
    tiny_skia::Color::from_rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0).unwrap()
}

/// Rasterize `drawing` into a white-background `egui::ColorImage`.
/// `max_side` is `ctx.max_texture_side().min(4096)` computed on the UI
/// thread before the job spawns. `None` when there is nothing to draw
/// (empty bbox — the caller reports `plt_no_strokes`).
pub(crate) fn rasterize(drawing: &PltDrawing, max_side: usize) -> Option<egui::ColorImage> {
    let [minx, miny, maxx, maxy] = drawing.bbox?;
    let bw = maxx - minx;
    let bh = maxy - miny;
    const EPS: f64 = 1e-9;

    // Degenerate extent (a single point): a small square with a dot.
    let (width, height, degenerate) = if bw < EPS && bh < EPS {
        (64_u32, 64_u32, true)
    } else {
        // Target width 1024, height from the aspect ratio. A near-zero
        // extent on one axis means an infinitely tall/wide ratio: fall back
        // to the other axis (the fit below handles the letterboxing).
        let aspect = if bw > EPS {
            (bh / bw) as f32
        } else {
            f32::INFINITY
        };
        let (mut w, mut h) = if aspect.is_finite() {
            let h = (aspect * TARGET_WIDTH as f32).round();
            (TARGET_WIDTH as u32, (h.max(1.0) as u32))
        } else {
            (1_u32, TARGET_WIDTH as u32)
        };
        // Never exceed the GPU texture limit: shrink proportionally.
        let largest = w.max(h);
        if largest > max_side as u32 {
            let factor = max_side as f32 / largest as f32;
            w = ((w as f32 * factor).round().max(1.0) as u32).min(max_side as u32);
            h = ((h as f32 * factor).round().max(1.0) as u32).min(max_side as u32);
        }
        // A pure horizontal/vertical line would collapse to a 1 px side and
        // become invisible after display scaling; give the short side a
        // 64 px floor (same floor class as svg_preview), still <= max_side.
        let floor = 64_u32.min(max_side as u32);
        w = w.max(floor);
        h = h.max(floor);
        (w, h, false)
    };

    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    pixmap.fill(tiny_skia::Color::WHITE);

    if degenerate {
        // A 2 px dot at the center, in the ink of the (single) stroke.
        let cx = width as f32 / 2.0;
        let cy = height as f32 / 2.0;
        let mut pb = tiny_skia::PathBuilder::new();
        pb.move_to(cx - 1.0, cy);
        pb.line_to(cx + 1.0, cy);
        if let Some(path) = pb.finish() {
            let pen = drawing.strokes.first().map(|s| s.pen).unwrap_or(0);
            let paint = dot_paint(pen);
            pixmap.stroke_path(
                &path,
                &paint,
                &stroke_of(),
                tiny_skia::Transform::identity(),
                None,
            );
        }
    } else {
        // Content → pixel mapping: fit inside the usable area (2% margins),
        // centered, with Y flipped (HPGL: origin bottom-left, Y up).
        let usable_w = width as f64 * (1.0 - 2.0 * MARGIN_FRACTION);
        let usable_h = height as f64 * (1.0 - 2.0 * MARGIN_FRACTION);
        let scale_w = if bw > EPS {
            usable_w / bw
        } else {
            f64::INFINITY
        };
        let scale_h = if bh > EPS {
            usable_h / bh
        } else {
            f64::INFINITY
        };
        let scale = scale_w.min(scale_h);
        let offset_x = (width as f64 - bw * scale) / 2.0;
        let offset_y = (height as f64 - bh * scale) / 2.0;
        let map = |point: [f64; 2]| -> [f32; 2] {
            let px = offset_x + (point[0] - minx) * scale;
            let py = offset_y + (maxy - point[1]) * scale; // Y flip
            [px as f32, py as f32]
        };
        for stroke_points in &drawing.strokes {
            draw_stroke(&mut pixmap, stroke_points, map);
        }
    }

    // Premultiplied RGBA (tiny_skia) → straight RGBA.
    let mut rgba = Vec::with_capacity(pixmap.data().len());
    for px in pixmap.data().as_chunks::<4>().0 {
        let a = px[3] as u32;
        let un = |c: u8| (((c as u32) * 255 + a / 2) / a.max(1)).min(255) as u8;
        rgba.extend_from_slice(&[un(px[0]), un(px[1]), un(px[2]), px[3]]);
    }
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [width as usize, height as usize],
        &rgba,
    ))
}

/// Round-capped stroke style (pen-independent).
fn stroke_of() -> tiny_skia::Stroke {
    tiny_skia::Stroke {
        width: STROKE_WIDTH,
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..tiny_skia::Stroke::default()
    }
}

fn dot_paint(pen: u8) -> tiny_skia::Paint<'static> {
    tiny_skia::Paint {
        shader: tiny_skia::Shader::SolidColor(pen_color(pen)),
        anti_alias: true,
        ..tiny_skia::Paint::default()
    }
}

/// Build one stroke's polyline path (coordinates already in pixel space via
/// `map`) and stroke it with `Transform::identity()`.
fn draw_stroke(
    pixmap: &mut tiny_skia::Pixmap,
    stroke: &PltStroke,
    map: impl Fn([f64; 2]) -> [f32; 2],
) {
    let mut points = stroke.points.iter().copied().map(map);
    let Some(first) = points.next() else {
        return;
    };
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(first[0], first[1]);
    for point in points {
        pb.line_to(point[0], point[1]);
    }
    let Some(path) = pb.finish() else {
        return;
    };
    let paint = dot_paint(stroke.pen);
    pixmap.stroke_path(
        &path,
        &paint,
        &stroke_of(),
        // Coordinates are already mapped to pixel space above; identity
        // keeps the stroke width untouched by any transform.
        tiny_skia::Transform::identity(),
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::preview_panel::plt_preview::hpgl::parse_hpgl;

    /// Lowest/highest rows (pixel Y) that contain any non-white ink.
    fn ink_rows(image: &egui::ColorImage) -> (usize, usize) {
        let [w, h] = image.size;
        let mut first = None;
        let mut last = 0;
        for y in 0..h {
            let row_has_ink = (0..w).any(|x| {
                let c = image.pixels[y * w + x];
                c.r() < 200 || c.g() < 200 || c.b() < 200
            });
            if row_has_ink {
                if first.is_none() {
                    first = Some(y);
                }
                last = y;
            }
        }
        (first.expect("image must contain ink"), last)
    }

    #[test]
    fn wide_drawing_gets_a_wide_image() {
        let d = parse_hpgl("IN;PU0,0;PD200,0;200,50;PU;").expect("parse");
        let image = rasterize(&d, 4096).expect("raster");
        let [w, h] = image.size;
        assert_eq!(w, TARGET_WIDTH);
        assert!(w > h, "200×50 content must render wide, got {w}×{h}");
    }

    #[test]
    fn y_axis_is_flipped() {
        // Asymmetric content: a long horizontal line at HPGL y=100 plus a
        // tiny blob at y=0 (so the bbox spans the full y range). With Y
        // flipped, most ink must be in the UPPER half; without the flip it
        // would be in the lower half — not tautological.
        let d = parse_hpgl("IN;PU0,0;PD1,1;PU0,100;PD100,100;PU;").expect("parse");
        let image = rasterize(&d, 4096).expect("raster");
        let [w, h] = image.size;
        let mut top_ink = 0usize;
        let mut bottom_ink = 0usize;
        for y in 0..h {
            for x in 0..w {
                let c = image.pixels[y * w + x];
                if c.r() < 200 || c.g() < 200 || c.b() < 200 {
                    if y < h / 2 {
                        top_ink += 1;
                    } else {
                        bottom_ink += 1;
                    }
                }
            }
        }
        assert!(
            top_ink > bottom_ink * 5 && top_ink > 0,
            "most ink (the y=100 line) must be in the upper half: top={top_ink} bottom={bottom_ink}"
        );
    }

    #[test]
    fn single_axis_degenerate_line_gets_visible_short_side() {
        // A pure horizontal line has bh == 0; its height must not collapse
        // to 1 px — the short side floor is 64 px.
        let d = parse_hpgl("IN;PU0,0;PD100,0;PU;").expect("parse");
        let image = rasterize(&d, 4096).expect("raster");
        let [w, h] = image.size;
        assert!(w >= 64 && h >= 64, "short side floor 64px, got {w}x{h}");
    }

    #[test]
    fn oversized_content_is_capped_to_max_side() {
        let d = parse_hpgl("IN;PU0,0;PD1,10000;PU;").expect("parse");
        let image = rasterize(&d, 2048).expect("raster");
        let [w, h] = image.size;
        assert!(w <= 2048 && h <= 2048, "must respect max_side, got {w}×{h}");
    }

    #[test]
    fn single_point_dots_a_small_square() {
        // A degenerate stroke (both ends at the same point) renders as a
        // small square with a centered dot.
        let d = parse_hpgl("IN;PU500,500;PD500,500;PU;").expect("parse");
        let image = rasterize(&d, 4096).expect("raster");
        assert_eq!(image.size, [64, 64]);
        let (top, bottom) = ink_rows(&image);
        assert!(top <= 31 && bottom >= 32, "dot must sit at the center");
    }

    #[test]
    fn empty_drawing_is_none() {
        let d = parse_hpgl("IN;PU10,10;").expect("parse");
        assert!(rasterize(&d, 4096).is_none());
    }

    #[test]
    fn pen_two_is_visible_dark_gold() {
        let d = parse_hpgl("IN;SP2;PU0,0;PD100,100;PU;").expect("parse");
        let image = rasterize(&d, 4096).expect("raster");
        let has_gold = image.pixels.iter().any(|c| {
            // Deep gold #C89600: red high, green mid, blue ~0.
            c.r() > 150 && c.g() > 100 && c.b() < 80
        });
        assert!(has_gold, "pen 2 strokes must be drawn in visible dark gold");
    }
}
