//! Mermaid support: splitting ` ```mermaid ` fenced blocks out of the
//! document (MadEdit mdpreview.rs port) and rendering them as diagrams via
//! fermaid → SVG → raster.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::ui::preview_panel::text_preview::paper_color;

/// 文件被切成的片段：一般 Markdown 或 Mermaid 圖表原始碼
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Segment {
    /// 交給 egui_commonmark 繪製的 Markdown 文字
    Markdown(String),
    /// Mermaid 圖表原始碼（不含圍欄行）
    Mermaid(String),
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

/// 將 Markdown 文字切成一般 Markdown 與 Mermaid 片段。
/// 其他語言的程式碼區塊（例如內容剛好寫了 mermaid 圍欄的 ```text）不受影響，
/// 因為只有開頭圍欄標示 mermaid 才會被擷取，且開頭圍欄在其他程式碼區塊內不會被辨識。
pub(crate) fn split_mermaid(text: &str) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut md = String::new();
    // 目前是否位於「非 mermaid」的程式碼區塊內（內部的 mermaid 字樣要忽略）
    let mut other_fence: Option<(char, usize)> = None;
    let mut lines = text.split_inclusive('\n');
    while let Some(line) = lines.next() {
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
                out.push(Segment::Markdown(std::mem::take(&mut md)));
            }
            let mut src = String::new();
            // 讀到關閉圍欄為止；沒有關閉圍欄時視為到文件結尾
            for l in lines.by_ref() {
                if is_fence_close(l.trim_end_matches(['\r', '\n']), ch, n) {
                    break;
                }
                src.push_str(l);
            }
            out.push(Segment::Mermaid(src));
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
        md.push_str(line);
    }
    if !md.is_empty() {
        out.push(Segment::Markdown(md));
    }
    out
}

/// Mermaid 圖表的 uri 前綴，只有這類 uri 交給 [`DiagramLoader`]（MadEdit 同款）。
const DIAGRAM_URI_PREFIX: &str = "bytes://mermaid-";
/// 圖表點陣化倍率上限（避免高倍縮放時產生過大的貼圖）。
const RASTER_MAX: f32 = 6.0;

/// 渲染完成、可顯示的 Mermaid 圖（MadEdit mdpreview 同款結構）。
struct Diagram {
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
    let fill = paper_color(dark);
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
            Self::install(
                ctx,
                crate::ui::preview_panel::remote_svg_loader::mermaid_svg_options(),
            );
            ctx.data_mut(|d| d.insert_temp(installed, ()));
        }
    }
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
        let key = (uri.to_owned(), size_hint);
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
                                    (render < scale)
                                        .then(|| egui::load::SizeHint::Scale(render.ord()))
                                });
                            capped.unwrap_or(size_hint)
                        }
                        other => other,
                    };
                    let max = ctx.input(|i| i.max_texture_side).max(1);
                    let r = egui_extras::image::load_svg_bytes_with_size(
                        &bytes,
                        hint,
                        &self.options,
                    )
                    .map(|img| {
                        Arc::new(crate::ui::preview_panel::remote_svg_loader::clamp_texture_size(
                            img, max,
                        ))
                    });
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
pub(crate) fn render_mermaid_block(ui: &mut egui::Ui, src: &str, dark: bool, max_width: f32) {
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
            let msg = egui::RichText::new(format!("⚠ {e}"))
                .color(egui::Color32::from_rgb(232, 17, 35));
            ui.label(msg);
        }
    }
}

#[cfg(test)]
mod mermaid_split_tests {
    use super::{split_mermaid, Segment};

    #[test]
    fn splits_out_a_mermaid_block() {
        let segs = split_mermaid("# 標題\n\n```mermaid\ngraph LR\n  A-->B\n```\n\n結尾\n");
        assert_eq!(
            segs,
            vec![
                Segment::Markdown("# 標題\n\n".into()),
                Segment::Mermaid("graph LR\n  A-->B\n".into()),
                Segment::Markdown("\n結尾\n".into()),
            ]
        );
    }

    #[test]
    fn ignores_mermaid_inside_other_code_blocks() {
        let text = "```text\n```mermaid\nx\n```\n";
        assert_eq!(
            split_mermaid(text),
            vec![Segment::Markdown(text.into())]
        );
    }

    #[test]
    fn requires_the_mermaid_info_word_and_supports_tilde_fences() {
        assert_eq!(
            split_mermaid("```mermaidx\nfoo\n```\n"),
            vec![Segment::Markdown("```mermaidx\nfoo\n```\n".into())]
        );
        assert_eq!(
            split_mermaid("~~~mermaid\r\npie\r\n  \"a\": 1\r\n"),
            vec![Segment::Mermaid("pie\r\n  \"a\": 1\r\n".into())]
        );
    }

    #[test]
    fn plain_text_has_one_markdown_piece() {
        assert_eq!(
            split_mermaid("沒有圖\n"),
            vec![Segment::Markdown("沒有圖\n".into())]
        );
        assert!(split_mermaid("").is_empty());
    }
}
