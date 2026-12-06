//! Texture-size clamping shared by every raster produced for the markdown
//! preview (remote images, local SVGs and Mermaid diagrams alike): egui
//! asserts texture sides ≤ max_texture_side (2048 on glow); oversized images
//! PANIC, so every raster passes through this clamp (坑 5).

use eframe::egui;

/// 高解析貼圖超過 GPU 紋理上限時等比壓回（MadEdit 同款）。
///
/// NOTE: this is the LOADER variant's semantics (round, premultiplied bytes
/// fed straight to `from_rgba_unmultiplied`), kept verbatim from
/// `remote_svg_loader.rs`; the old markdown-preview variant (`to_srgba_
/// unmultiplied` + truncate) is retired. The mermaid path is safe with it:
/// `diagram loader` already caps the render scale to the texture limit, so
/// for diagrams this clamp is a no-op kept purely as a guard.
pub(crate) fn clamp_texture_size(image: egui::ColorImage, max_side: usize) -> egui::ColorImage {
    let [w, h] = image.size;
    let max = w.max(h);
    if max <= max_side {
        return image;
    }
    let scale = max_side as f32 / max as f32;
    let new_w = ((w as f32) * scale).round().max(1.0) as u32;
    let new_h = ((h as f32) * scale).round().max(1.0) as u32;
    // ColorImage.pixels is Vec<Color32>; flatten to RGBA bytes for `image`.
    let mut rgba_bytes = Vec::with_capacity(image.pixels.len() * 4);
    for c in &image.pixels {
        rgba_bytes.extend_from_slice(&[c.r(), c.g(), c.b(), c.a()]);
    }
    let rgba =
        image::RgbaImage::from_raw(w as u32, h as u32, rgba_bytes)
            .expect("pixel buffer size matches dimensions");
    let resized = image::DynamicImage::ImageRgba8(rgba)
        .resize_exact(new_w, new_h, image::imageops::FilterType::Triangle);
    egui::ColorImage::from_rgba_unmultiplied(
        [new_w as usize, new_h as usize],
        &resized.to_rgba8(),
    )
}
