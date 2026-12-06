//! SVG rasterization options: the two font strategies the preview uses.
//!
//! - [`raster_options`] (markdown images): load ALL system fonts — badge and
//!   page SVGs may reference any installed face.
//! - [`mermaid_svg_options`] (Mermaid diagrams): egui_extras' SVG loader
//!   needs the whole system font set to show text (hundreds of ms), so the
//!   diagram fontdb only carries the selected CJK/UI faces, which are fast
//!   to load and cover every glyph the diagrams draw.

/// Rasterization options for markdown-embedded images: full system fonts.
pub(crate) fn raster_options() -> usvg_045::Options<'static> {
    let mut options = usvg_045::Options::default();
    let mut db = fontdb_sys::Database::new();
    db.load_system_fonts();
    options.fontdb = std::sync::Arc::new(db);
    options
}

/// 點陣化用字型庫：與 UI 啟動字型同源的系統 CJK／UI 字型。
pub(crate) fn mermaid_svg_options() -> usvg_045::Options<'static> {
    let mut options = usvg_045::Options::default();
    options.font_family = "Microsoft YaHei".to_string();
    let mut db = usvg_045::fontdb::Database::new();
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .map(|w| w.join("Fonts"));
    if let Some(dir) = dir {
        for file in [
            "msyh.ttc",
            "msjh.ttc",
            "YuGothR.ttc",
            "msgothic.ttc",
            "malgun.ttf",
            "segoeui.ttf",
        ] {
            db.load_font_source(usvg_045::fontdb::Source::File(dir.join(file)));
        }
    }
    let sans = db
        .faces()
        .next()
        .map(|face| {
            face.families
                .first()
                .map(|(name, _)| name.clone())
                .unwrap_or_else(|| "sans-serif".to_string())
        })
        .unwrap_or_else(|| "sans-serif".to_string());
    db.set_sans_serif_family(&sans);
    db.set_serif_family(&sans);
    db.set_monospace_family(&sans);
    *options.fontdb_mut() = db;
    options
}
