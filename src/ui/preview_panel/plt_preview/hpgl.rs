//! HPGL (HP-GL plotter text) parser for the `.plt` graphic preview.
//!
//! Pure functions, no I/O. Token loop borrows the shape of cadcraft's
//! `plt_read.rs` but fixes its gaps: UTF-8 BOM safe (no `split_at(2)` panic),
//! `PA`/`PR` handling, `ESC%-1X` HP-GL/2 entry sequences, and arc (`AA`/`CI`)
//! flattening. Deliberately out of scope: LB label text, PE binary-encoded
//! polygons, HP-GL/2 fills and `IP`/`SC` windows.

/// One continuous pen-down polyline.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PltStroke {
    pub points: Vec<[f64; 2]>,
    pub pen: u8,
}

/// Parsed drawing: strokes plus the bounding box of every point
/// (`[minx, miny, maxx, maxy]`; `None` when there is nothing to draw).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct PltDrawing {
    pub strokes: Vec<PltStroke>,
    pub bbox: Option<[f64; 4]>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PltError {
    /// Content carries no recognizable HPGL mnemonic at all: not a plot file.
    NotHpgl,
    /// Parse-bomb guards hit (too many strokes / total points).
    TooManyPoints,
    Malformed(String),
}

/// Strokes per file.
const MAX_STROKES: usize = 65_536;
/// Points in one stroke; a longer polyline is auto-broken (never an error).
const MAX_POINTS_PER_STROKE: usize = 100_001;
/// Points across all strokes of one file (parse-bomb guard).
const MAX_TOTAL_POINTS: usize = 1_000_000;
/// Flattened segments per arc/circle (parse-bomb guard: `AA0,0,1e10` must
/// never allocate unbounded memory).
const MAX_ARC_SEGMENTS: usize = 4096;

/// Mnemonics accepted as "this looks like HPGL" (see `looks_like_hpgl`).
const SNIFF_MNEMONICS: &[&str] = &[
    "IN", "PA", "PU", "PD", "PR", "SP", "BP", "VS", "LT", "IP", "SC", "PW", "FS", "RO", "SI", "DI",
];

/// Cheap content sniff for the ambiguous `.plt` extension (Tecplot binary,
/// gnuplot / matplotlib scripts share it). Never reads a file: the caller
/// passes the first <= 8 KB.
pub(crate) fn looks_like_hpgl(sample: &[u8]) -> bool {
    // 1) BOM + HP-GL/2 entry sequences.
    let sample = strip_bom(sample);
    let sample = strip_entry_sequences(sample);
    // 2) NUL byte -> binary (Tecplot & co.).
    if sample.contains(&0) {
        return false;
    }
    // 3) Must be valid UTF-8 / ASCII.
    let Ok(text) = std::str::from_utf8(sample) else {
        return false;
    };
    // 4) First non-empty token's mnemonic decides.
    for token in tokenize(text) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        return match mnemonic(token) {
            Some(m) => SNIFF_MNEMONICS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(m)),
            None => false,
        };
    }
    false
}

/// Reject non-finite coordinates anywhere they would enter the state machine
/// (new points, stroke seeds, pen positions) so inf/NaN can never reach
/// strokes, the bbox or the rasterizer.
fn ensure_finite(x: f64, y: f64) -> Result<[f64; 2], PltError> {
    if !x.is_finite() || !y.is_finite() {
        return Err(PltError::Malformed(format!(
            "non-finite coordinate: ({x}, {y})"
        )));
    }
    Ok([x, y])
}

/// Parse a full HPGL text into strokes.
pub(crate) fn parse_hpgl(text: &str) -> Result<PltDrawing, PltError> {
    let mut cx = 0.0_f64;
    let mut cy = 0.0_f64;
    let mut pen_down = false;
    let mut pen = 0_u8;
    let mut open: Option<usize> = None;
    let mut drawing = PltDrawing::default();
    let mut total_points = 0_usize;
    let mut recognized = false;
    let mut saw_token = false;

    // Append one pen-down point at `(x, y)`. `seed_x/seed_y` is the pen
    // position *before* this move: a newly opened stroke starts there.
    #[allow(clippy::too_many_arguments)]
    fn handle_coord(
        drawing: &mut PltDrawing,
        open: &mut Option<usize>,
        total_points: &mut usize,
        seed_x: f64,
        seed_y: f64,
        x: f64,
        y: f64,
        pen: u8,
    ) -> Result<(), PltError> {
        // PR accumulation (and raw file junk) can overflow to inf/NaN; the
        // seed is a pen position too, so both endpoints must be finite.
        ensure_finite(seed_x, seed_y)?;
        ensure_finite(x, y)?;
        if open.is_none() {
            if drawing.strokes.len() >= MAX_STROKES {
                return Err(PltError::TooManyPoints);
            }
            drawing.strokes.push(PltStroke {
                points: vec![[seed_x, seed_y]],
                pen,
            });
            *open = Some(drawing.strokes.len() - 1);
            *total_points += 1;
        }
        let index = open.unwrap();
        // Auto-break a giant polyline instead of erroring: close it and
        // start a new one whose first point is the last point of the old one.
        if drawing.strokes[index].points.len() >= MAX_POINTS_PER_STROKE {
            let last = drawing.strokes[index].points[drawing.strokes[index].points.len() - 1];
            if drawing.strokes.len() >= MAX_STROKES {
                return Err(PltError::TooManyPoints);
            }
            drawing.strokes.push(PltStroke {
                points: vec![last],
                pen,
            });
            *open = Some(drawing.strokes.len() - 1);
            *total_points += 1;
            if *total_points > MAX_TOTAL_POINTS {
                return Err(PltError::TooManyPoints);
            }
        }
        drawing.strokes[open.unwrap()].points.push([x, y]);
        *total_points += 1;
        if *total_points > MAX_TOTAL_POINTS {
            return Err(PltError::TooManyPoints);
        }
        Ok(())
    }

    for token in tokenize(&preprocess(text)) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        saw_token = true;
        let Some(mnemonic) = mnemonic(token) else {
            continue; // unrecognized junk (LB label fragments, ...)
        };
        let args_text = token[2..].trim();
        // Arguments are parsed only for commands we understand, so junk
        // tokens (LB label text, "set terminal ...") never become errors.
        let mut args: Vec<f64> = Vec::new();

        if mnemonic.eq_ignore_ascii_case("IN") {
            recognized = true;
            close_stroke(&mut open);
            pen_down = false;
            pen = 0;
        } else if mnemonic.eq_ignore_ascii_case("PU") {
            recognized = true;
            close_stroke(&mut open);
            pen_down = false;
            args = parse_args(args_text)?;
        } else if mnemonic.eq_ignore_ascii_case("SP") {
            recognized = true;
            close_stroke(&mut open);
            pen_down = false;
            args = parse_args(args_text)?;
            pen = args.first().map(|v| *v as u8).unwrap_or(0);
        } else if mnemonic.eq_ignore_ascii_case("PD")
            || mnemonic.eq_ignore_ascii_case("PA")
            || mnemonic.eq_ignore_ascii_case("PR")
        {
            recognized = true;
            if mnemonic.eq_ignore_ascii_case("PD") {
                pen_down = true;
            }
            args = parse_args(args_text)?;
        } else if mnemonic.eq_ignore_ascii_case("AA") {
            recognized = true;
            let [ccx, ccy, theta, chord] = arc_args(&parse_args(args_text)?)?;
            // Arc geometry: radius via hypot (powi(2) overflows near 1e155);
            // non-finite center/radius/theta is malformed input.
            let radius = (cx - ccx).hypot(cy - ccy);
            if !radius.is_finite() || !theta.is_finite() {
                return Err(PltError::Malformed("AA has non-finite geometry".into()));
            }
            let start_angle = (cy - ccy).atan2(cx - ccx);
            let step = if chord > 0.0 { chord } else { 5.0 };
            let segments = arc_segments(theta.abs() / step.min(10.0));
            // Stream points straight into handle_coord so the
            // MAX_TOTAL_POINTS guard stays effective; never materialize the
            // whole arc first. (cx, cy) is still the pre-arc pen position
            // while the first point opens a stroke seeded from it.
            if pen_down {
                for i in 1..=segments {
                    // HPGL AA theta is in degrees; atan2 above is radians.
                    let angle = start_angle + theta.to_radians() * (i as f64 / segments as f64);
                    let x = ccx + radius * angle.cos();
                    let y = ccy + radius * angle.sin();
                    handle_coord(
                        &mut drawing,
                        &mut open,
                        &mut total_points,
                        cx,
                        cy,
                        x,
                        y,
                        pen,
                    )?;
                    cx = x;
                    cy = y;
                }
            } else {
                let angle = start_angle + theta.to_radians();
                let [ex, ey] =
                    ensure_finite(ccx + radius * angle.cos(), ccy + radius * angle.sin())?;
                cx = ex;
                cy = ey;
            }
        } else if mnemonic.eq_ignore_ascii_case("CI") {
            recognized = true;
            let [radius, chord] = circle_args(&parse_args(args_text)?)?;
            if !radius.is_finite() {
                return Err(PltError::Malformed("CI has a non-finite radius".into()));
            }
            let step = if chord > 0.0 { chord } else { 5.0 };
            let segments = arc_segments(360.0 / step.min(10.0));
            // The circle starts (and closes) at the 0-degree position; the
            // pen also ends there. No radial spoke from the center: close
            // any open stroke, then open a fresh one seeded at that point.
            let start_x = cx + radius;
            let start_y = cy;
            close_stroke(&mut open);
            if pen_down {
                let mut cx_cursor = start_x;
                let mut cy_cursor = start_y;
                for i in 1..segments {
                    let angle = std::f64::consts::TAU * (i as f64 / segments as f64);
                    let x = cx + radius * angle.cos();
                    let y = cy + radius * angle.sin();
                    handle_coord(
                        &mut drawing,
                        &mut open,
                        &mut total_points,
                        cx_cursor,
                        cy_cursor,
                        x,
                        y,
                        pen,
                    )?;
                    cx_cursor = x;
                    cy_cursor = y;
                }
                // The closing point lands exactly on the circle start.
                handle_coord(
                    &mut drawing,
                    &mut open,
                    &mut total_points,
                    cx_cursor,
                    cy_cursor,
                    start_x,
                    start_y,
                    pen,
                )?;
            }
            cx = start_x;
            cy = start_y;
        } // VS LT FS PW IP SC SI DI EP EA PE LB ... - ignored

        // Coordinate walking for PU/PD/PA/PR after the branch chain above.
        if mnemonic.eq_ignore_ascii_case("PU")
            || mnemonic.eq_ignore_ascii_case("PD")
            || mnemonic.eq_ignore_ascii_case("PA")
            || mnemonic.eq_ignore_ascii_case("PR")
        {
            let relative = mnemonic.eq_ignore_ascii_case("PR");
            for pair in args.chunks(2) {
                let (mut x, mut y) = match pair {
                    [x, y] => (*x, *y),
                    _ => break, // trailing odd coordinate: silently dropped
                };
                if relative {
                    x += cx;
                    y += cy;
                    // Pen-up PR moves still update (cx, cy): an overflow
                    // here would poison every later stroke seed.
                    ensure_finite(x, y)?;
                }
                if pen_down {
                    handle_coord(
                        &mut drawing,
                        &mut open,
                        &mut total_points,
                        cx,
                        cy,
                        x,
                        y,
                        pen,
                    )?;
                }
                cx = x;
                cy = y;
            }
        }
    }

    if !recognized && saw_token {
        return Err(PltError::NotHpgl);
    }
    close_stroke(&mut open);
    drawing.strokes.retain(|stroke| stroke.points.len() >= 2);
    drawing.bbox = bbox(&drawing.strokes);
    Ok(drawing)
}

/// Close the currently open stroke (pen-up semantics).
fn close_stroke(open: &mut Option<usize>) {
    *open = None;
}

/// Flattened segment count for AA/CI: at least 4, each step <= 10 degrees,
/// capped at [`MAX_ARC_SEGMENTS`] so pathological theta values (`AA0,0,1e10`)
/// cannot request an unbounded allocation.
fn arc_segments(raw_steps: f64) -> usize {
    if !raw_steps.is_finite() {
        return MAX_ARC_SEGMENTS;
    }
    (raw_steps.ceil() as usize).clamp(4, MAX_ARC_SEGMENTS)
}

/// `mnemonic(token)`: first two ASCII letters as a borrowed slice,
/// case-insensitive comparisons done by the caller. Unicode-safe
/// (`get(..2)` instead of cadcraft's panic-prone `split_at(2)`); no
/// allocation, so multi-MB files do not allocate per token.
fn mnemonic(token: &str) -> Option<&str> {
    let head = token.get(..2)?;
    let mut chars = head.chars();
    let a = chars.next()?;
    let b = chars.next()?;
    if a.is_ascii_alphabetic() && b.is_ascii_alphabetic() {
        Some(head)
    } else {
        None
    }
}

/// Shared preprocessing (spec order): 1) strip BOM; 2) strip `ESC%-1X` entry
/// sequences; 3) other control chars become `;` (so ETX ends a command too);
/// \t\r\n stay as whitespace.
fn preprocess(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let cleaned = strip_entry_sequences_str(text);
    let mut out = String::with_capacity(cleaned.len());
    for ch in cleaned.chars() {
        if ch < '\u{20}' && !matches!(ch, '\t' | '\r' | '\n') {
            out.push(';');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Split into `;`-separated token strings (whitespace kept for `trim` later).
fn tokenize(text: &str) -> impl Iterator<Item = &str> {
    text.split(';')
}

fn parse_args(args: &str) -> Result<Vec<f64>, PltError> {
    let mut out = Vec::new();
    for chunk in args.split(',') {
        for piece in chunk.split_whitespace() {
            match piece.parse::<f64>() {
                Ok(v) if v.is_finite() => out.push(v),
                _ => {
                    return Err(PltError::Malformed(format!(
                        "not a finite number: `{piece}`"
                    )));
                }
            }
        }
    }
    Ok(out)
}

/// `AA x,y,theta[,chord]` needs at least 3 numbers.
fn arc_args(args: &[f64]) -> Result<[f64; 4], PltError> {
    if args.len() < 3 {
        return Err(PltError::Malformed("AA needs x,y,theta".into()));
    }
    Ok([
        args[0],
        args[1],
        args[2],
        args.get(3).copied().unwrap_or(5.0),
    ])
}

/// `CI r[,chord]` needs at least the radius.
fn circle_args(args: &[f64]) -> Result<[f64; 2], PltError> {
    if args.is_empty() {
        return Err(PltError::Malformed("CI needs a radius".into()));
    }
    Ok([args[0], args.get(1).copied().unwrap_or(5.0)])
}

fn bbox(strokes: &[PltStroke]) -> Option<[f64; 4]> {
    let mut result: Option<[f64; 4]> = None;
    for stroke in strokes {
        for &[x, y] in &stroke.points {
            result = Some(match result {
                None => [x, y, x, y],
                Some([minx, miny, maxx, maxy]) => {
                    [minx.min(x), miny.min(y), maxx.max(x), maxy.max(y)]
                }
            });
        }
    }
    result
}

/// Byte-level variant for `looks_like_hpgl` (raw samples).
fn strip_bom(sample: &[u8]) -> &[u8] {
    sample.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(sample)
}

/// Remove a leading `ESC %-1 <letter>` HP-GL/2 entry sequence from raw bytes.
fn strip_entry_sequences(sample: &[u8]) -> &[u8] {
    const SEQ: &[u8] = b"\x1b%-1";
    let Some(pos) = sample.windows(SEQ.len()).position(|w| w == SEQ) else {
        return sample;
    };
    let mut end = pos + SEQ.len();
    if end < sample.len() && sample[end].is_ascii_alphabetic() {
        end += 1;
    }
    &sample[end..]
}

/// String-level variant for the parser (keeps text after the sequence).
fn strip_entry_sequences_str(text: &str) -> String {
    const SEQ: &str = "\u{1b}%-1";
    if !text.contains(SEQ) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find(SEQ) {
        out.push_str(&rest[..pos]);
        rest = &rest[pos + SEQ.len()..];
        // One letter completes the entry sequence (A = enter HP-GL/2 mode).
        if let Some(first) = rest.chars().next()
            && first.is_ascii_alphabetic()
        {
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> PltDrawing {
        parse_hpgl(text).expect("parse ok")
    }

    #[test]
    fn basic_pu_pd_walk() {
        let d = parse("IN;PU0,0;PD100,0;PD100,100;PU;");
        assert_eq!(d.strokes.len(), 1);
        assert_eq!(d.strokes[0].points.len(), 3);
        assert_eq!(d.strokes[0].points[2], [100.0, 100.0]);
        assert_eq!(d.bbox, Some([0.0, 0.0, 100.0, 100.0]));
    }

    #[test]
    fn utf8_bom_does_not_panic() {
        // cadcraft's split_at(2) panics here; we must not.
        let d = parse("\u{feff}IN;PU10,20;PD30,40;");
        assert_eq!(d.strokes.len(), 1);
        assert_eq!(d.bbox, Some([10.0, 20.0, 30.0, 40.0]));
    }

    #[test]
    fn esc_entry_sequence_is_stripped() {
        let text = "\u{1b}%-1AIN;SP1;PU5,5;PD15,5;";
        let d = parse(text);
        assert_eq!(d.strokes.len(), 1);
    }

    #[test]
    fn etx_becomes_a_token_boundary() {
        // ETX (0x03) inside a stream still terminates a command.
        let text = "IN;PU0,0;\u{3}PD10,10;PU;";
        let d = parse(text);
        assert_eq!(d.strokes.len(), 1);
        assert_eq!(d.strokes[0].points.len(), 2);
    }

    #[test]
    fn pa_moves_without_pen_down() {
        let d = parse("IN;PA50,60;PU70,80;");
        assert!(d.strokes.is_empty(), "PA with pen up only moves");
    }

    #[test]
    fn pa_draws_while_pen_down() {
        let d = parse("IN;PU0,0;PD;PA10,10;PA20,20;PU;");
        assert_eq!(d.strokes.len(), 1);
        assert_eq!(d.strokes[0].points.len(), 3);
        assert_eq!(d.strokes[0].points[2], [20.0, 20.0]);
    }

    #[test]
    fn pr_is_relative() {
        let d = parse("IN;PU10,10;PD;PR10,0;PR0,10;PU;");
        assert_eq!(d.strokes[0].points.last().copied(), Some([20.0, 20.0]));
    }

    #[test]
    fn pen_changes_recorded() {
        let d = parse("IN;SP1;PU0,0;PD1,1;PU;SP2;PU5,5;PD6,6;PU;");
        assert_eq!(d.strokes.len(), 2);
        assert_eq!(d.strokes[0].pen, 1);
        assert_eq!(d.strokes[1].pen, 2);
    }

    #[test]
    fn sp_without_arg_resets_pen() {
        let d = parse("IN;SP3;PU0,0;PD1,1;PU;SP;PU5,5;PD6,6;PU;");
        assert_eq!(d.strokes[1].pen, 0);
    }

    #[test]
    fn ci_flattens_full_circle_without_spoke() {
        let d = parse("IN;PU100,100;PD;CI50;PU;");
        assert_eq!(d.strokes.len(), 1);
        let pts = &d.strokes[0].points;
        assert!(pts.len() >= 4, "arc flattened to at least 4 segments");
        // The stroke starts at the circle's 0-degree position (150,100), NOT
        // at the center: no radial spoke may exist.
        assert_eq!(pts[0], [150.0, 100.0]);
        assert!(
            pts.iter().all(|p| !(p[0] == 100.0 && p[1] == 100.0)),
            "no point may sit on the circle center"
        );
        // The circle closes back onto its start.
        assert_eq!(*pts.last().unwrap(), [150.0, 100.0]);
        // HP-GL/2: the pen ends at the 0-degree position, so a following PD
        // continues from (150,100).
        let d2 = parse("IN;PU100,100;PD;CI50;PD200,100;PU;");
        let stroke = &d2.strokes[0];
        assert_eq!(stroke.points[stroke.points.len() - 2], [150.0, 100.0]);
        assert_eq!(*stroke.points.last().unwrap(), [200.0, 100.0]);
        assert_eq!(d2.bbox.unwrap(), [50.0, 50.0, 200.0, 150.0]);
    }

    #[test]
    fn aa_flattens_arc() {
        let d = parse("IN;PU100,0;PD;AA0,0,90;PU;");
        assert_eq!(d.strokes.len(), 1);
        let last = d.strokes[0].points.last().copied().unwrap();
        // 90 deg CCW from (100,0) around (0,0) lands at (0,100).
        assert!(last[0].abs() < 1e-6 && (last[1] - 100.0).abs() < 1e-6);
    }

    #[test]
    fn aa_huge_theta_is_capped_not_oom() {
        // 1e10 degrees would ask for ~2e9 segments unbounded; must be capped
        // and return quickly with a bounded stroke.
        let d = parse("IN;PU0,0;PD;AA0,0,1e10;");
        assert_eq!(d.strokes.len(), 1);
        assert_eq!(
            d.strokes[0].points.len(),
            1 + MAX_ARC_SEGMENTS,
            "seed point + at most MAX_ARC_SEGMENTS arc points"
        );
    }

    #[test]
    fn pr_overflow_is_malformed() {
        assert!(matches!(
            parse_hpgl("IN;PU1e308,0;PD;PR1e308,0;"),
            Err(PltError::Malformed(_))
        ));
    }

    #[test]
    fn pen_up_pr_overflow_is_malformed() {
        // Pen-up PR moves silently accumulate into (cx, cy); the overflow
        // must surface here (and not later as an inf-seeded stroke).
        assert!(matches!(
            parse_hpgl("IN;PU0,0;PR1e308,0;PR1e308,0;PD;PA5,5;PU;"),
            Err(PltError::Malformed(_))
        ));
    }

    #[test]
    fn lb_label_text_skipped() {
        let d = parse("IN;LBhello world;PU0,0;PD10,10;PU;");
        assert_eq!(d.strokes.len(), 1);
    }

    #[test]
    fn unknown_commands_ignored() {
        let d = parse("IN;VS3;LT2;IP0,0,100,100;SC0,100;PW0.3;PU0,0;PD1,1;PU;");
        assert_eq!(d.strokes.len(), 1);
    }

    #[test]
    fn odd_trailing_coordinate_dropped() {
        let d = parse("IN;PU0,0;PD10,10,99;");
        assert_eq!(d.strokes[0].points.len(), 2);
    }

    #[test]
    fn malformed_number_is_error() {
        assert!(matches!(
            parse_hpgl("IN;PUabc,5;"),
            Err(PltError::Malformed(_))
        ));
        assert!(matches!(
            parse_hpgl("IN;PUnan,5;"),
            Err(PltError::Malformed(_))
        ));
    }

    #[test]
    fn empty_drawing_has_no_bbox() {
        let d = parse("IN;PU10,10;");
        assert!(d.strokes.is_empty());
        assert_eq!(d.bbox, None);
    }

    #[test]
    fn giant_polyline_is_auto_broken_not_error() {
        let mut text = String::from("IN;PU0,0;PD;");
        for i in 0..150_000 {
            text.push_str(&format!(";PA{i},1"));
        }
        text.push_str(";PU;");
        let d = parse_hpgl(&text).expect("auto-break keeps parsing");
        assert!(
            d.strokes.len() >= 2,
            "one stroke exceeds the per-stroke cap"
        );
        let total: usize = d.strokes.iter().map(|s| s.points.len()).sum();
        assert!(total >= 150_000);
    }

    #[test]
    fn no_recognized_commands_is_not_hpgl() {
        assert!(matches!(
            parse_hpgl("set terminal png;plot x"),
            Err(PltError::NotHpgl)
        ));
    }

    #[test]
    fn sniff_typical_hpgl() {
        assert!(looks_like_hpgl(b"IN;PA;PU;SP1;PD100,100;"));
        assert!(looks_like_hpgl(b"\xEF\xBB\xBFIN;SP1;PU0,0;"));
        assert!(looks_like_hpgl(b"\x1b%-1AIN;PU0,0;"));
    }

    #[test]
    fn sniff_rejects_other_plt_dialects() {
        // Tecplot binary-ish: NUL byte.
        let mut tecplot = b"#!TDV106".to_vec();
        tecplot.extend_from_slice(&[0x00, 0x01, 0x02]);
        assert!(!looks_like_hpgl(&tecplot));
        // gnuplot script.
        assert!(!looks_like_hpgl(
            b"set terminal pngcairo\nset output 'x.png'\nplot sin(x)"
        ));
        // matplotlib script / plain text.
        assert!(!looks_like_hpgl(b"import matplotlib.pyplot as plt"));
        assert!(!looks_like_hpgl(b"just some plain text, nothing here"));
        // Invalid UTF-8.
        assert!(!looks_like_hpgl(&[0xFF, 0xFE, 0x00, b'I', b'N']));
    }
}
