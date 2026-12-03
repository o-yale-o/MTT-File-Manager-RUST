//! Markdown preview rendered with `egui_commonmark` (same engine family as
//! MadEdit's in-app preview). Relative image paths are rewritten to absolute
//! `file:///` URIs against the .md file's directory before rendering.

use std::collections::HashMap;
use std::path::Path as StdPath;
use std::sync::{Arc, Mutex};

use eframe::egui;
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};

use super::text_preview;

/// Extensions that get the rich Markdown preview.
pub fn is_markdown_previewable(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "mdown" | "mkd")
}

/// Rewrite relative image URLs to absolute file:/// URIs so egui's file
/// image loader can find them (same approach as MadEdit's image_uri).
fn rewrite_image_paths(md: &str, base_dir: Option<&StdPath>) -> String {
    // Quick scan: only touch `](url)` image targets that are relative paths.
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(pos) = rest.find("](") {
        let (head, tail) = rest.split_at(pos + 2); // head ends with "]("
        // NOTE: `tail` starts at the URL's first character (head already
        // consumed "](") — do NOT skip further, or `ht` of `https` gets eaten.
        let url_end = tail.find(')').unwrap_or(tail.len());
        let url = &tail[..url_end.min(tail.len())];
        out.push_str(head);

        let abs = if url.is_empty()
            || url.starts_with('#')
            || url.contains("://")
            || url.starts_with("data:")
            || url.starts_with('/')
        {
            None
        } else {
            base_dir.map(|b| b.join(url.replace('/', "\\")))
        };

        if let Some(abs) = abs {
            let s = abs.to_string_lossy().replace('\\', "/");
            let uri = if let Some(stripped) = s.strip_prefix('/') {
                format!("file:///{stripped}")
            } else {
                format!("file:///{}", s)
            };
            out.push_str(&uri);
        } else {
            out.push_str(url);
        }
        rest = &tail[url_end.min(tail.len())..];
    }
    out.push_str(rest);
    out
}

/// Convert raw HTML `<img src="...">` tags into Markdown `![](src)` images
/// (egui_commonmark never executes HTML; MadEdit does the same conversion).
fn convert_html_images(md: &str) -> String {
    if !md.contains("<img") {
        return md.to_string();
    }
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(start) = rest.find("<img") {
        // Only treat it as a tag if a tag end exists.
        let Some(tag_end_rel) = rest[start..].find('>') else {
            break;
        };
        let tag = &rest[start..start + tag_end_rel + 1];
        // Extract src="..." or src='...'.
        let src = (|| {
            for quote in ['"', '\''] {
                if let Some(p) = tag.find(&format!("src={quote}")) {
                    let after = &tag[p + 5..];
                    if let Some(end) = after.find(quote) {
                        return Some(after[..end].to_string());
                    }
                }
            }
            None
        })();
        // Height attr (坑 8): `height=80`, `height="80"`, `height=80px/` —
        // leading digits only, tolerant of dirty tails.
        let height = (|| {
            let lower = tag.to_ascii_lowercase();
            let p = lower.find("height")?;
            let digits: String = lower[p + 6..]
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            digits.parse::<u32>().ok().filter(|h| *h > 0)
        })();
        match src {
            Some(src) => {
                out.push_str(&rest[..start]);
                // Height travels to the image loader via a URI fragment
                // (方案 B has no height attr in markdown syntax).
                match height {
                    Some(h) => out.push_str(&format!("\n![]({src}#h={h})\n")),
                    None => out.push_str(&format!("\n![]({src})\n")),
                }
                rest = &rest[start + tag_end_rel + 1..];
            }
            None => {
                // Not an image tag after all; keep scanning from past "<img".
                out.push_str(&rest[..start + 4]);
                rest = &rest[start + 4..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Remove leftover `<p ...>` / `</p>` wrapper tags (only as standalone lines
/// or whole-line tags) that egui_commonmark would render as literal text.
fn strip_stray_html_paragraph_tags(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    for line in md.split_inclusive('\n') {
        let trimmed = line.trim();
        if (trimmed.starts_with("<p") || trimmed.starts_with("</p"))
            && trimmed.ends_with('>')
            && !trimmed[1..].contains('<')
        {
            continue; // whole-line paragraph tag (open or close) — drop
        }
        out.push_str(line);
    }
    out
}

/// Collapse runs of image-only lines (`![alt](uri)` possibly with a `#h=NN`
/// fragment) into a single line joined by spaces so egui lays them out
/// side-by-side, matching the original inline HTML flow.
fn merge_consecutive_image_lines(md: &str) -> String {
    fn is_pure_image_line(line: &str) -> bool {
        let t = line.trim();
        t.starts_with("![") && t.ends_with(')') && t.contains("](")
    }

    let mut out = String::with_capacity(md.len());
    let mut run: Vec<String> = Vec::new();
    for line in md.split_inclusive('\n') {
        if is_pure_image_line(line) {
            run.push(line.trim().to_string());
            continue;
        }
        // Blank/whitespace-only lines INSIDE a run must not break it — the
        // original `<img>` indentation leaves such lines between images.
        if !run.is_empty() && line.trim().is_empty() {
            continue;
        }
        if !run.is_empty() {
            out.push_str(&run.join(" "));
            out.push('\n');
            run.clear();
        }
        out.push_str(line);
    }
    if !run.is_empty() {
        out.push_str(&run.join(" "));
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

pub fn render_markdown_preview(ui: &mut egui::Ui, path: &StdPath) {
    // Reuse the text preview loader (encoding detection + cap + cache).
    let raw = text_preview::cached_text(ui.ctx(), path);

    // ```mermaid blocks render as diagrams (fermaid → SVG → raster); the
    // surrounding Markdown keeps the existing egui_commonmark pipeline.
    let dark_mode = ui.visuals().dark_mode;
    let avail_width = (ui.available_width() - 16.0).max(200.0);
    let pieces = split_mermaid(&raw.text);

    let id = egui::Id::new("md_preview_cache").with(path.as_os_str());
    let cache: Arc<Mutex<CommonMarkCache>> = ui
        .ctx()
        .data_mut(|d| d.get_temp::<Arc<Mutex<CommonMarkCache>>>(id))
        .unwrap_or_else(|| Arc::new(Mutex::new(CommonMarkCache::default())));
    // IMPORTANT: `ScrollArea::both()` — a fixed viewport. Markdown tables are
    // rendered as untruncated egui Grids whose minimum width can far exceed
    // the panel; without the horizontal clip that minimum propagates out and
    // pushes the whole preview panel off the window.
    egui::ScrollArea::both()
        .id_salt(("md_preview_scroll", path.as_os_str()))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut guard = cache.lock().unwrap();
            // `show` consumes the viewer, so build one per segment.
            if pieces.len() == 1 && matches!(pieces[0].seg, Segment::Markdown(_)) {
                // Fast path: no mermaid blocks — the exact single-shot
                // pipeline as before (byte-identical output).
                let md = markdown_pipeline(&raw.text, path.parent());
                CommonMarkViewer::new()
                    .max_image_width(Some(ui.available_width() as usize))
                    .show(ui, &mut guard, &md);
            } else {
                for (piece_index, piece) in pieces.iter().enumerate() {
                    match &piece.seg {
                        Segment::Markdown(md) => {
                            let md = markdown_pipeline(md, path.parent());
                            // MadEdit mdpreview.rs: every markdown block needs its
                            // OWN ui id — egui_commonmark numbers tables (`_table`
                            // + counter) from 0 inside each `show`, so two blocks
                            // sharing one id give their tables the SAME Grid id and
                            // egui shares the cached column widths → cell text from
                            // different tables paints on top of each other.
                            ui.push_id(piece_index, |ui| {
                                CommonMarkViewer::new()
                                    .max_image_width(Some(ui.available_width() as usize))
                                    .show(ui, &mut guard, &md);
                            });
                        }
                        Segment::Mermaid(src) => {
                            render_mermaid_block(ui, src, dark_mode, avail_width);
                        }
                    }
                }
            }
        });
    // CRITICAL ORDER (MadEdit: "載入器要後裝，egui 會先問後裝的載入器"):
    // egui_commonmark installs the built-in egui_extras loaders INSIDE its
    // render call, so our universal loader must be installed AFTER `show` to
    // become the most recently added — egui asks most-recent loaders first.
    // Installed before, it would never be consulted and every image with a
    // `#fragment` or query string would show as a broken-image warning.
    super::remote_svg_loader::PreviewImageLoader::install(ui.ctx());

    ui.ctx().data_mut(|d| d.insert_temp(id, cache));

    if raw.truncated {
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(rust_i18n::t!("preview.text_truncated").to_string())
                .small()
                .color(egui::Color32::GRAY),
        );
    }
}

/// The per-piece Markdown transform chain (was applied to the whole document
/// before mermaid splitting; per-piece keeps each segment's line-local
/// transforms identical).
fn markdown_pipeline(md: &str, base_dir: Option<&StdPath>) -> String {
    let md = rewrite_image_paths(&convert_html_images(md), base_dir);
    let md = strip_stray_html_paragraph_tags(&md);
    merge_consecutive_image_lines(&md)
}

// == Mermaid diagrams (ported from MadEdit's mdpreview.rs) ==

/// 文件被切成的片段：一般 Markdown 或 Mermaid 圖表原始碼
#[derive(Debug, Clone, PartialEq)]
enum Segment {
    /// 交給 egui_commonmark 繪製的 Markdown 文字
    Markdown(String),
    /// Mermaid 圖表原始碼（不含圍欄行）
    Mermaid(String),
}

/// 片段與其在文件中的起始行（從 0 起算；Mermaid 為開頭圍欄所在行）
#[derive(Debug, Clone, PartialEq)]
struct Piece {
    line: usize,
    seg: Segment,
}

/// 判斷一行是否為 mermaid 圍欄開頭，回傳（圍欄字元, 圍欄長度）
fn mermaid_fence_open(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start();
    // 縮排超過 3 個空白就是縮排程式碼區塊，不是圍欄
    if line.len() - t.len() > 3 {
        return None;
    }
    let ch = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|c| *c == ch).count();
    if n < 3 {
        return None;
    }
    // 圍欄後的第一個單字必須是 mermaid
    let info = t[n..].trim();
    (info.split_whitespace().next() == Some("mermaid")).then_some((ch, n))
}

/// 判斷一行是否為關閉圍欄（同字元、長度不少於開頭、之後只能有空白）
fn is_fence_close(line: &str, ch: char, n: usize) -> bool {
    let t = line.trim();
    t.chars().count() >= n && t.chars().all(|c| c == ch)
}

/// 將 Markdown 文字切成一般 Markdown 與 Mermaid 片段，並記錄各片段的起始行。
/// 其他語言的程式碼區塊（例如內容剛好寫了 mermaid 圍欄的 ```text）不受影響，
/// 因為只有開頭圍欄標示 mermaid 才會被擷取，且開頭圍欄在其他程式碼區塊內不會被辨識。
fn split_mermaid(text: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut md = String::new();
    // 目前片段的起始行、下一個要讀的行號
    let mut md_line = 0usize;
    let mut line_no = 0usize;
    // 目前是否位於「非 mermaid」的程式碼區塊內（內部的 mermaid 字樣要忽略）
    let mut other_fence: Option<(char, usize)> = None;
    let mut lines = text.split_inclusive('\n');
    while let Some(line) = lines.next() {
        let this_line = line_no;
        line_no += 1;
        let body = line.trim_end_matches(['\r', '\n']);
        if let Some((ch, n)) = other_fence {
            if is_fence_close(body, ch, n) {
                other_fence = None;
            }
            md.push_str(line);
            continue;
        }
        if let Some((ch, n)) = mermaid_fence_open(body) {
            if !md.is_empty() {
                out.push(Piece {
                    line: md_line,
                    seg: Segment::Markdown(std::mem::take(&mut md)),
                });
            }
            let mut src = String::new();
            // 讀到關閉圍欄為止；沒有關閉圍欄時視為到文件結尾
            for l in lines.by_ref() {
                line_no += 1;
                if is_fence_close(l.trim_end_matches(['\r', '\n']), ch, n) {
                    break;
                }
                src.push_str(l);
            }
            out.push(Piece {
                line: this_line,
                seg: Segment::Mermaid(src),
            });
            continue;
        }
        // 一般程式碼區塊開頭：記下來，避免區塊內容被誤判
        let t = body.trim_start();
        if body.len() - t.len() <= 3
            && let Some(ch) = t.chars().next().filter(|c| *c == '`' || *c == '~')
        {
            let n = t.chars().take_while(|c| *c == ch).count();
            if n >= 3 {
                other_fence = Some((ch, n));
            }
        }
        if md.is_empty() {
            md_line = this_line;
        }
        md.push_str(line);
    }
    if !md.is_empty() {
        out.push(Piece {
            line: md_line,
            seg: Segment::Markdown(md),
        });
    }
    out
}

fn paper_fill(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(24, 24, 24)
    } else {
        egui::Color32::WHITE
    }
}

/// Mermaid 圖表的 uri 前綴，只有這類 uri 交給 [`DiagramLoader`]（MadEdit 同款）。
const DIAGRAM_URI_PREFIX: &str = "bytes://mermaid-";
/// 圖表點陣化倍率上限（避免高倍縮放時產生過大的貼圖）。
const RASTER_MAX: f32 = 6.0;

/// 渲染完成、可顯示的 Mermaid 圖（MadEdit mdpreview 同款結構）。
struct Diagram {
    /// 原始碼相同且主題、排版寬度未變時，可直接沿用轉換結果。
    source: String,
    /// SVG 載入器的快取識別（含內容雜湊，內容或主題變更即換新）。
    uri: String,
    width: f32,
    height: f32,
}

/// 已轉換圖表的每幀快取：fermaid 轉換只跑一次，之後直接沿用 uri。
type BuiltDiagrams = Arc<Mutex<HashMap<u64, Result<Arc<Diagram>, (u32, u32, String)>>>>;

fn built_diagram_cache(ctx: &egui::Context) -> BuiltDiagrams {
    // MUST live in egui's data: dropping it would re-run fermaid every frame.
    ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(egui::Id::new("mermaid_built_cache"), || {
            Arc::new(Mutex::new(HashMap::new()))
        })
        .clone()
    })
}

fn built_diagram_key(src: &str, dark: bool, max_width: f32) -> u64 {
    use std::hash::{Hash, Hasher};
    let bucket = ((max_width / 64.0).round() as i64).max(1);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    dark.hash(&mut h);
    bucket.hash(&mut h);
    h.finish()
}

/// fermaid 轉換（一次），產出 uri 並把 SVG 位元組放進 egui 的 include 快取。
fn build_diagram(
    ctx: &egui::Context,
    src: &str,
    dark: bool,
    max_width: f32,
) -> Result<Arc<Diagram>, (u32, u32, String)> {
    use std::hash::{Hash, Hasher};
    let cache = built_diagram_cache(ctx);
    let key = built_diagram_key(src, dark, max_width);
    if let Some(hit) = cache.lock().unwrap().get(&key) {
        return hit.clone();
    }
    // SVG 載入器（resvg）不支援 CSS 變數，請 fermaid 直接依深淺色調色盤輸出實際顏色；
    // edge labels sit on patches of `bg`，用預覽紙色才不會顯示成色塊。
    let fill = paper_fill(dark);
    let mut palette = if dark {
        fermaid::Palette::dark()
    } else {
        fermaid::Palette::light()
    };
    palette.bg = format!("#{:02x}{:02x}{:02x}", fill.r(), fill.g(), fill.b());
    let opts = fermaid::RenderOptions {
        max_width: Some(max_width as f64),
        palette: Some(palette),
        ..Default::default()
    };
    let rendered = fermaid::render(src, &opts).map_err(|e| (e.line, e.column, e.message.clone()))?;
    let svg = rendered.svg;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    svg.hash(&mut h);
    let uri = format!("{DIAGRAM_URI_PREFIX}{:016x}.svg", h.finish());
    // 交給 egui 的位元組快取；同一內容的 uri 不變，已點陣化的圖會直接沿用。
    ctx.include_bytes(uri.clone(), svg.into_bytes());
    let diagram = Arc::new(Diagram {
        source: src.to_owned(),
        uri,
        width: rendered.width as f32,
        height: rendered.height as f32,
    });
    cache.lock().unwrap().insert(key, Ok(diagram.clone()));
    Ok(diagram)
}

/// Mermaid 圖表專用的 SVG 載入器（MadEdit mdpreview 同款）。
/// egui_extras 的 SVG 載入器要顯示文字就得載入全部系統字型（數百毫秒），
/// 這裡的字型資料庫只放選定的 CJK／UI 字型，圖表文字都用它們繪製。
struct DiagramLoader {
    options: usvg_045::Options<'static>,
    cache: Mutex<HashMap<(String, egui::load::SizeHint), Result<Arc<egui::ColorImage>, String>>>,
}

impl DiagramLoader {
    pub const ID: &'static str = egui::generate_loader_id!(DiagramLoader);

    /// 安裝到 egui（每個 Context 只裝一次）。
    fn install(ctx: &egui::Context, options: usvg_045::Options<'static>) {
        ctx.add_image_loader(Arc::new(Self {
            options,
            cache: Mutex::new(HashMap::new()),
        }));
    }

    fn ensure_installed(ctx: &egui::Context) {
        let installed = egui::Id::new("mermaid_loader_installed");
        if !ctx.data(|d| d.get_temp::<()>(installed).is_some()) {
            Self::install(ctx, mermaid_svg_options());
            ctx.data_mut(|d| d.insert_temp(installed, ()));
        }
    }
}

/// 點陣化用字型庫：與 UI 啟動字型同源的系統 CJK／UI 字型。
fn mermaid_svg_options() -> usvg_045::Options<'static> {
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

/// 高解析貼圖超過 GPU 紋理上限時等比壓回（MadEdit 同款）。
fn clamp_texture_size(ctx: &egui::Context, img: egui::ColorImage) -> Arc<egui::ColorImage> {
    let max = ctx.input(|i| i.max_texture_side).max(1) as usize;
    let [w, h] = img.size;
    if w <= max && h <= max {
        return Arc::new(img);
    }
    let scale = max as f32 / w.max(h) as f32;
    let nw = ((w as f32 * scale) as usize).max(1) as u32;
    let nh = ((h as f32 * scale) as usize).max(1) as u32;
    let src = image::RgbaImage::from_raw(
        w as u32,
        h as u32,
        img.pixels
            .iter()
            .flat_map(|c| c.to_srgba_unmultiplied())
            .collect::<Vec<u8>>(),
    )
    .expect("ColorImage 尺寸與像素數一致");
    let resized = image::imageops::resize(&src, nw, nh, image::imageops::FilterType::Triangle);
    Arc::new(egui::ColorImage::from_rgba_unmultiplied(
        [nw as usize, nh as usize],
        resized.as_raw(),
    ))
}

impl egui::load::ImageLoader for DiagramLoader {
    fn id(&self) -> &str {
        Self::ID
    }

    fn load(
        &self,
        ctx: &egui::Context,
        uri: &str,
        size_hint: egui::load::SizeHint,
    ) -> egui::load::ImageLoadResult {
        // 其他圖片（Markdown 內的 png、svg 等）交給 egui_extras 的載入器。
        if !uri.starts_with(DIAGRAM_URI_PREFIX) {
            return Err(egui::load::LoadError::NotSupported);
        }
        let key = (uri.to_owned(), size_hint.clone());
        let result = if let Some(r) = self.cache.lock().unwrap().get(&key) {
            r.clone()
        } else {
            match ctx.try_load_bytes(uri) {
                Ok(egui::load::BytesPoll::Ready { bytes, .. }) => {
                    use egui::emath::Float as _;
                    // 先解析自然尺寸：記錄類 SVG 可能大達數萬像素。呼叫端已給出
                    // 夠小的目標就直接用它；只有「按自然尺寸渲染」的要求才等比
                    // 壓到紋理上限內，否則會花費數十秒並凍結 UI。
                    let hint = match size_hint {
                        egui::load::SizeHint::Scale(f) => {
                            let scale = f.into_inner();
                            let capped = usvg_045::Tree::from_data(&bytes, &self.options)
                                .ok()
                                .and_then(|tree| {
                                    let size = tree.size();
                                    let max = ctx.input(|i| i.max_texture_side) as f32;
                                    let render = scale
                                        .min((max / size.width()).min(max / size.height()));
                                    (render < scale).then(|| egui::load::SizeHint::Scale(render.ord()))
                                });
                            capped.unwrap_or(size_hint)
                        }
                        other => other,
                    };
                    let r = egui_extras::image::load_svg_bytes_with_size(
                        &bytes,
                        hint,
                        &self.options,
                    )
                    .map(|img| clamp_texture_size(ctx, img));
                    self.cache.lock().unwrap().insert(key, r.clone());
                    r
                }
                Ok(egui::load::BytesPoll::Pending { size }) => {
                    return Ok(egui::load::ImagePoll::Pending { size });
                }
                Err(e) => return Err(e),
            }
        };
        result
            .map(|image| egui::load::ImagePoll::Ready { image })
            .map_err(egui::load::LoadError::Loading)
    }

    fn forget(&self, uri: &str) {
        self.cache.lock().unwrap().retain(|(u, _), _| u != uri);
    }

    fn forget_all(&self) {
        self.cache.lock().unwrap().clear();
    }

    fn byte_size(&self) -> usize {
        self.cache
            .lock()
            .unwrap()
            .values()
            .filter_map(|r| r.as_ref().ok())
            .map(|img| img.pixels.len() * 4)
            .sum()
    }
}

/// Show one mermaid block (MadEdit display logic): raster scale follows the
/// pixel ratio in 0.5 steps, natural width capped to the panel width; the
/// loader reports Pending → spinner, Ready → image.
fn render_mermaid_block(ui: &mut egui::Ui, src: &str, dark: bool, max_width: f32) {
    DiagramLoader::ensure_installed(ui.ctx());
    let diagram = match build_diagram(ui.ctx(), src, dark, max_width) {
        Ok(d) => d,
        Err((line, column, message)) => {
            ui.label(
                egui::RichText::new(format!(
                    "Mermaid syntax error: line {line}, column {column}: {message}"
                ))
                .color(egui::Color32::from_rgb(232, 17, 35)),
            );
            return;
        }
    };
    // 依縮放比例顯示；仍比面板寬才縮小。
    let scale = if diagram.width > max_width {
        max_width / diagram.width
    } else {
        1.0
    };
    let size = egui::vec2(diagram.width * scale, diagram.height * scale);
    // 點陣化倍率取 0.5 的級距（無條件進位）：縮放或拉寬視窗時不必每幀重新點陣化。
    let raster = ((scale * ui.ctx().pixels_per_point() * 2.0).ceil() / 2.0).clamp(0.5, RASTER_MAX);
    use egui::emath::Float as _;
    let hint = egui::load::SizeHint::Scale(raster.ord());
    match ui.ctx().try_load_texture(&diagram.uri, Default::default(), hint) {
        Ok(egui::load::TexturePoll::Ready { texture }) => {
            ui.add(egui::Image::from_texture(texture).fit_to_exact_size(size));
            ui.add_space(6.0);
        }
        Ok(egui::load::TexturePoll::Pending { .. }) => {
            ui.allocate_ui(size, |ui| ui.spinner());
        }
        Err(e) => {
            ui.label(egui::RichText::new(format!("⚠ {e}")).color(egui::Color32::from_rgb(232, 17, 35)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, RawInput, Vec2};

    /// Render the Markdown pipeline over a real file inside a headless egui
    /// context — any panic in egui_commonmark surfaces as a test failure.
    #[test]
    fn renders_real_world_markdown_without_panicking() {
        let path = StdPath::new(r"D:\OpenSource\sparrow\CADCraft人机双轨交互方案.md");
        let Ok(md) = std::fs::read_to_string(path) else {
            return; // file not present in CI
        };
        let _ = md;

        let ctx = Context::default();
        let mut t = 0.0f64;
        for _ in 0..3 {
            t += 0.05;
            let input = RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(400.0, 800.0),
                )),
                time: Some(t),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                render_markdown_preview(ui, path);
            });
        }
    }
}

#[cfg(test)]
mod mermaid_split_tests {
    use super::{split_mermaid, Piece, Segment};

    #[test]
    fn splits_out_a_mermaid_block() {
        let segs = split_mermaid("# 標題\n\n```mermaid\ngraph LR\n  A-->B\n```\n\n結尾\n");
        assert_eq!(
            segs,
            vec![
                Piece { line: 0, seg: Segment::Markdown("# 標題\n\n".into()) },
                Piece { line: 2, seg: Segment::Mermaid("graph LR\n  A-->B\n".into()) },
                Piece { line: 6, seg: Segment::Markdown("\n結尾\n".into()) },
            ]
        );
    }

    #[test]
    fn ignores_mermaid_inside_other_code_blocks() {
        let text = "```text\n```mermaid\nx\n```\n";
        assert_eq!(
            split_mermaid(text),
            vec![Piece { line: 0, seg: Segment::Markdown(text.into()) }]
        );
    }

    #[test]
    fn requires_the_mermaid_info_word_and_supports_tilde_fences() {
        assert_eq!(
            split_mermaid("```mermaidx\nfoo\n```\n"),
            vec![Piece {
                line: 0,
                seg: Segment::Markdown("```mermaidx\nfoo\n```\n".into())
            }]
        );
        assert_eq!(
            split_mermaid("~~~mermaid\r\npie\r\n  \"a\": 1\r\n"),
            vec![Piece {
                line: 0,
                seg: Segment::Mermaid("pie\r\n  \"a\": 1\r\n".into())
            }]
        );
    }

    #[test]
    fn plain_text_has_one_markdown_piece() {
        assert_eq!(
            split_mermaid("沒有圖\n"),
            vec![Piece { line: 0, seg: Segment::Markdown("沒有圖\n".into()) }]
        );
        assert!(split_mermaid("").is_empty());
    }
}

#[cfg(test)]
mod rewrite_probe {
    #[test]
    fn probe_readme_badge_lines() {
        let path = std::path::Path::new(r"G:\back\share\sparrow\里程碑备份\sparrow\README.md");
        let Ok(raw) = std::fs::read_to_string(path) else { return };
        let md = super::rewrite_image_paths(&super::convert_html_images(&raw), path.parent());
        for line in md.lines() {
            if line.contains("badge.svg") || line.contains("zenodo") {
                println!("LINE: {line}");
            }
        }
    }
}

#[cfg(test)]
mod rewrite_isolate {
    #[test]
    fn isolate_h_loss() {
        let md = "[![CI](https://github.com/x/badge.svg?branch=main)](https://github.com/x/ci)";
        let after_rewrite = super::rewrite_image_paths(md, None);
        println!("AFTER_REWRITE: {after_rewrite}");
        let after_html = super::convert_html_images(&after_rewrite);
        println!("AFTER_HTML: {after_html}");
        assert_eq!(after_rewrite, md, "rewrite must not modify absolute URLs");
    }
}

#[cfg(test)]
mod md_probe {
    #[test]
    fn probe_readme_processed() {
        // Edition 2024: `set_var` is unsafe (env changes are not thread-safe).
        unsafe { std::env::set_var("PROBE_MD", "1") };
        let path = std::path::Path::new(r"G:\back\share\sparrow\里程碑备份\sparrow\README.md");
        let raw = match std::fs::read_to_string(path) { Ok(r) => r, Err(_) => return };
        let md = super::rewrite_image_paths(&super::convert_html_images(&raw), path.parent());
        let md = super::strip_stray_html_paragraph_tags(&md);
        for line in md.lines() {
            if line.contains("<p") || line.contains("<img") || line.contains("![]") {
                println!("MDLINE: {line}");
            }
        }
    }
}

#[cfg(test)]
mod demo_gif_probe {
    #[test]
    fn probe_demo_gif_line() {
        let path = std::path::Path::new(r"G:\back\share\sparrow\里程碑备份\sparrow\README.md");
        let raw = match std::fs::read_to_string(path) { Ok(r) => r, Err(_) => return };
        let step1 = super::convert_html_images(&raw);
        let step2 = super::rewrite_image_paths(&step1, path.parent());
        let md = super::strip_stray_html_paragraph_tags(&step2);
        for (label, text) in [("RAW", &raw), ("S1", &step1), ("S2", &step2), ("MD", &md)] {
            let hit = text.lines().find(|l| l.contains("demo.gif"));
            println!("{label}: {:?}", hit.map(|l| l.trim_start()).unwrap_or("<LINE LOST>"));
        }
    }
}

#[cfg(test)]
mod pipeline_probe2 {
    #[test]
    fn probe_merged_output() {
        let path = std::path::Path::new(r"G:\back\share\sparrow\里程碑备份\sparrow\README.md");
        let raw = match std::fs::read_to_string(path) { Ok(r) => r, Err(_) => return };
        let md = super::rewrite_image_paths(&super::convert_html_images(&raw), path.parent());
        let md = super::strip_stray_html_paragraph_tags(&md);
        let md = super::merge_consecutive_image_lines(&md);
        for line in md.lines() {
            if line.contains("![](") || line.contains("<p") {
                println!("MLINE: {line}");
            }
        }
    }
}

#[cfg(test)]
mod e2e_gif_probe {
    use eframe::egui::load::{ImagePoll, SizeHint};

    /// End-to-end: render the processed README through CommonMarkViewer with
    /// the app's loader chain, then poll egui for the demo.gif image result.
    #[test]
    fn probe_egui_render_of_demo_gif() {
        let path = std::path::Path::new(r"G:\back\share\sparrow\里程碑备份\sparrow\README.md");
        let raw = match std::fs::read_to_string(path) { Ok(r) => r, Err(_) => return };
        let ctx = eframe::egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        crate::ui::preview_panel::remote_svg_loader::PreviewImageLoader::install(&ctx);
        let md = super::rewrite_image_paths(&super::convert_html_images(&raw), path.parent());
        let md = super::strip_stray_html_paragraph_tags(&md);
        let md = super::merge_consecutive_image_lines(&md);

        let cache = std::sync::Arc::new(std::sync::Mutex::new(
            egui_commonmark::CommonMarkCache::default(),
        ));
        let mut t = 0.0f64;
        for i in 0..20 {
            t += 0.1;
            let input = eframe::egui::RawInput {
                screen_rect: Some(eframe::egui::Rect::from_min_size(
                    eframe::egui::Pos2::ZERO,
                    eframe::egui::vec2(400.0, 800.0),
                )),
                time: Some(t),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                let mut guard = cache.lock().unwrap();
                egui_commonmark::CommonMarkViewer::new()
                    .max_image_width(Some(ui.available_width() as usize))
                    .show(ui, &mut guard, &md);
            });
            let _ = i;
        }
        let uri = "file://G:/back/share/sparrow/里程碑备份/sparrow/data/demo.gif";
        match ctx.try_load_image(uri, SizeHint::default()) {
            Ok(ImagePoll::Ready { image }) => println!("GIF READY {:?}", image.size),
            Ok(ImagePoll::Pending { .. }) => println!("GIF PENDING"),
            Err(e) => println!("GIF ERR {e:?}"),
        }
    }
}
