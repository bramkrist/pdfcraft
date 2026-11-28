//! `doc_impose` (step & repeat, gang n-up) and `doc_booklet` (saddle, perfect-bound and continuous
//! booklets) onto press sheets, `doc_impose_manual` (every page placed by hand) and `doc_bleed`
//! (generated bleed).

use pdfcraft_engine::impose::cutline::{Background, Holes};
use pdfcraft_engine::impose::{
    self, AddBleed, Align, Arrange, Binding, BleedMethod, Booklet, CutSpec, Duplex, Fill, LastSignature, Manual, ManualPage, Margins, MarkStyle,
    Marks, PageSet, PageTool, Shift, Shuffle, StepRepeat, Tile, Trim, TrimShift,
};
use pdfcraft_engine::print::Content;
use serde_json::{Value, json};

use crate::{Args, Automation, Result, ToolError, failed, write_atomic};

const MM: f64 = 72.0 / 25.4;

/// Sheet sizes in millimetres (width, height; portrait) by name.
const SHEETS: [(&str, (f64, f64)); 8] = [
    ("A5", (148.0, 210.0)),
    ("A4", (210.0, 297.0)),
    ("A3", (297.0, 420.0)),
    ("A3+", (329.0, 483.0)),
    ("SRA4", (225.0, 320.0)),
    ("SRA3", (320.0, 450.0)),
    ("12x18", (304.8, 457.2)),
    ("13x19", (330.2, 482.6)),
];

fn bad(m: impl Into<String>) -> ToolError {
    ToolError::InvalidArgs(m.into())
}

/// What outlining the text did, as the tools report it.
fn outline_json(r: &pdfcraft_engine::OutlineReport) -> Value {
    // The same reason on the same page, said once with how many text objects it covers.
    let mut groups: Vec<(usize, &str, usize)> = Vec::new();
    for k in &r.kept {
        match groups.iter_mut().find(|g| g.0 == k.page && g.1 == k.reason) {
            Some(g) => g.2 = g.2.saturating_add(1),
            None => groups.push((k.page, &k.reason, 1)),
        }
    }
    let kept: Vec<Value> = groups.iter().map(|(page, reason, count)| json!({ "page": page, "reason": reason, "count": count })).collect();
    json!({ "outlined": r.outlined, "glyphs": r.glyphs, "kept": kept })
}

/// With `outline_text` set, the finished PDF `bytes` with its text turned into outlines and the
/// report of what was done; otherwise `bytes` as they are.
fn outlined(a: &Args, bytes: Vec<u8>) -> Result<(Vec<u8>, Option<Value>)> {
    if !a.opt_bool("outline_text")?.unwrap_or(false) {
        return Ok((bytes, None));
    }
    let (out, report) = pdfcraft_engine::outline_pdf_bytes(bytes).map_err(failed)?;
    Ok((out, Some(outline_json(&report))))
}

/// The sheet in points: a named size or `sheet_width_mm` x `sheet_height_mm`, turned to landscape
/// when `landscape` is set.
fn sheet_size(a: &Args) -> Result<(f64, f64)> {
    sheet_size_oriented(a, false)
}

/// [`sheet_size`] with the orientation `landscape` defaults to.
fn sheet_size_oriented(a: &Args, landscape_default: bool) -> Result<(f64, f64)> {
    let (w, h) = match (a.opt_str("sheet")?, a.opt_num("sheet_width_mm")?, a.opt_num("sheet_height_mm")?) {
        (Some(name), None, None) => SHEETS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, s)| *s).ok_or_else(|| {
            bad(format!("unknown sheet {name:?}; choose one of {} or pass sheet_width_mm and sheet_height_mm", SHEETS.map(|(n, _)| n).join(", ")))
        })?,
        (None, Some(w), Some(h)) => (w, h),
        _ => return Err(bad("pass either sheet (a name) or both sheet_width_mm and sheet_height_mm")),
    };
    let (w, h) = (w * MM, h * MM);
    Ok(if a.opt_bool("landscape")?.unwrap_or(landscape_default) { (w.max(h), w.min(h)) } else { (w.min(h), w.max(h)) })
}

/// The press sheet of a two-booklets-per-sheet job (`two_up_sheet`, a name from [`SHEETS`]), or
/// `None` when the booklet is made on its own.
fn two_up_arg(a: &Args) -> Result<Option<impose::TwoUp>> {
    let Some(name) = a.opt_str("two_up_sheet")? else { return Ok(None) };
    let (w, h) = SHEETS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, s)| *s)
        .ok_or_else(|| bad(format!("unknown two_up_sheet {name:?}; choose one of {}", SHEETS.map(|(n, _)| n).join(", "))))?;
    let mut two = impose::TwoUp::new((w * MM, h * MM));
    if let Some(m) = mm(a, "two_up_margin_mm")? {
        two.margin = m;
    }
    two.gap = mm(a, "two_up_gap_mm")?.unwrap_or(0.0);
    two.marks = a.opt_bool("two_up_marks")?.unwrap_or(false);
    Ok(Some(two))
}

/// A count argument: at least 1.
fn count(a: &Args, key: &str) -> Result<Option<usize>> {
    match a.opt_int(key)? {
        None => Ok(None),
        Some(n) if n >= 1 => Ok(Some(n as usize)),
        Some(_) => Err(bad(format!("{key} must be at least 1"))),
    }
}

/// `key` in millimetres as points.
fn mm(a: &Args, key: &str) -> Result<Option<f64>> {
    Ok(a.opt_num(key)?.map(|v| v * MM))
}

/// The cut lines `cut_offset_mm` asks for, or `None` when it is not given. The offset is signed:
/// positive cuts outside the artwork, negative inside it, zero on its edge. The other `cut_*`
/// arguments refine it and are refused without it.
fn cut_arg(a: &Args) -> Result<Option<CutSpec>> {
    let Some(offset) = mm(a, "cut_offset_mm")? else {
        for key in ["cut_holes", "cut_background", "cut_spot", "cut_width_pt", "cut_min_area_mm2"] {
            if a.get(key).is_some() {
                return Err(bad(format!("{key} needs cut_offset_mm (0 cuts on the artwork's edge)")));
            }
        }
        return Ok(None);
    };
    // A cutter works within a few millimetres; a wild number is a typo, and the tracer's own
    // limit is in pixels, so refuse it here with a message about the argument.
    if !offset.is_finite() || offset.abs() > 100.0 * MM {
        return Err(bad("cut_offset_mm must be between -100 and 100"));
    }
    let mut cut = CutSpec::new();
    cut.offset = offset;
    cut.holes = match a.opt_str("cut_holes")?.unwrap_or("fill") {
        "fill" => Holes::Fill,
        "keep" => Holes::Keep,
        h => return Err(bad(format!("unknown cut_holes {h:?}"))),
    };
    cut.background = match a.opt_str("cut_background")?.unwrap_or("auto") {
        "auto" => Background::Auto,
        "transparent" => Background::Transparent,
        "white" => Background::White,
        b => return Err(bad(format!("unknown cut_background {b:?}"))),
    };
    if let Some(name) = a.opt_str("cut_spot")? {
        cut.paint.name = name.to_string();
    }
    if let Some(width) = a.opt_num("cut_width_pt")? {
        if !(width.is_finite() && width > 0.0 && width <= 100.0) {
            return Err(bad("cut_width_pt must be greater than 0 and at most 100"));
        }
        cut.paint.width = width;
    }
    if let Some(area) = a.opt_num("cut_min_area_mm2")? {
        if !(area.is_finite() && (0.0..=1e6).contains(&area)) {
            return Err(bad("cut_min_area_mm2 must be between 0 and 1000000"));
        }
        cut.min_area = area * MM * MM;
    }
    Ok(Some(cut))
}

/// A plotter-cutter's marks and code from `cutter_marks` and the `cutter_*` arguments; `None`
/// unless `cutter_marks` is true, which needs cut lines. The job is named `cutter_name`, else the
/// output file's name.
fn cutter_arg(a: &Args, has_cut: bool, path: &std::path::Path) -> Result<Option<impose::CutterSpec>> {
    if !a.opt_bool("cutter_marks")?.unwrap_or(false) {
        for key in ["cutter_name", "cutter_inset_mm", "cutter_mark_mm", "cutter_code_mm"] {
            if a.get(key).is_some() {
                return Err(bad(format!("{key} needs cutter_marks")));
            }
        }
        return Ok(None);
    }
    if !has_cut {
        return Err(bad("cutter_marks needs cut_offset_mm: the PLT is made of the cut lines"));
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = a.opt_str("cutter_name")?.map_or(stem, str::to_string);
    let mut layout = impose::cutter::Layout::default();
    for (key, slot, range) in [
        ("cutter_inset_mm", &mut layout.inset_mm, 1.0..=100.0),
        ("cutter_mark_mm", &mut layout.mark_mm, 1.0..=50.0),
        ("cutter_code_mm", &mut layout.code_mm, 3.0..=50.0),
    ] {
        if let Some(v) = a.opt_num(key)? {
            if !(v.is_finite() && range.contains(&v)) {
                return Err(bad(format!("{key} must be between {} and {}", range.start(), range.end())));
            }
            *slot = v;
        }
    }
    impose::cutter::clean_name(&name).map_err(|e| bad(format!("cutter_name: {e}")))?;
    Ok(Some(impose::CutterSpec { name, layout }))
}

/// What prints besides the page content: `comments_forms`.
fn content_arg(a: &Args) -> Result<Content> {
    Ok(match a.opt_str("comments_forms")?.unwrap_or("document") {
        "document" => Content::Document,
        "document-and-markups" => Content::DocumentAndMarkups,
        "document-and-stamps" => Content::DocumentAndStamps,
        "form-fields-only" => Content::FormFieldsOnly,
        c => return Err(bad(format!("unknown comments_forms {c:?}"))),
    })
}

/// Trim marks from `marks` and the `mark_*` arguments; `None` unless `marks` is true.
fn marks_arg(a: &Args) -> Result<Option<Marks>> {
    if !a.opt_bool("marks")?.unwrap_or(false) {
        return Ok(None);
    }
    let default = Marks::default();
    Ok(Some(Marks {
        length: mm(a, "mark_length_mm")?.unwrap_or(default.length),
        offset: mm(a, "mark_offset_mm")?.unwrap_or(default.offset),
        style: match a.opt_str("mark_style")?.unwrap_or("corner") {
            "corner" => MarkStyle::Corner,
            "japanese" => MarkStyle::Japanese,
            "centred" | "centered" => MarkStyle::Centred,
            m => return Err(bad(format!("unknown mark_style {m:?}"))),
        },
        width: a.opt_num("mark_width_pt")?.unwrap_or(default.width),
        registration: a.opt_bool("mark_registration")?.unwrap_or(false),
    }))
}

/// The `sheets` argument of `doc_impose_manual`: an array of sheet sides, each an array of
/// `{page (1-based), x_mm, y_mm, turn}`.
fn manual_sheets(a: &Args) -> Result<Vec<Vec<ManualPage>>> {
    let sides = a.get("sheets").and_then(Value::as_array).ok_or_else(|| bad("sheets: an array of sheet sides is required"))?;
    sides
        .iter()
        .enumerate()
        .map(|(i, side)| {
            let cells = side.as_array().ok_or_else(|| bad(format!("sheets[{i}] must be an array of pages")))?;
            cells
                .iter()
                .map(|c| {
                    let n = |k: &str| c.get(k).and_then(Value::as_f64);
                    let page = c
                        .get("page")
                        .and_then(Value::as_u64)
                        .filter(|p| *p >= 1)
                        .ok_or_else(|| bad(format!("sheets[{i}]: every page needs page (1-based)")))?;
                    let (x, y) = n("x_mm").zip(n("y_mm")).ok_or_else(|| bad(format!("sheets[{i}]: every page needs x_mm and y_mm")))?;
                    let turns = match c.get("turn").and_then(Value::as_i64).unwrap_or(0).rem_euclid(360) {
                        0 => 0,
                        90 => 1,
                        180 => 2,
                        270 => 3,
                        t => return Err(bad(format!("sheets[{i}]: turn must be 0, 90, 180 or 270, not {t}"))),
                    };
                    let page = usize::try_from(page - 1).map_err(|_| bad("page out of range"))?;
                    Ok(ManualPage { page, at: (x * MM, y * MM), turns })
                })
                .collect()
        })
        .collect()
}

impl Automation {
    /// `doc_impose`: lay the document's pages out on press sheets and save the print-ready PDF.
    pub(crate) fn doc_impose(&mut self, a: &Args) -> Result<Value> {
        let doc = self.doc(a)?;
        let id = doc.id;
        let sizes: Vec<(f64, f64)> = doc.info.pages.iter().map(|p| (p.width as f64, p.height as f64)).collect();
        let gutter = mm(a, "gutter_mm")?.unwrap_or(0.0);
        let mut spec = StepRepeat::new(sheet_size(a)?);
        spec.margins = Margins::uniform(mm(a, "margin_mm")?.unwrap_or(10.0 * MM));
        spec.fill = match a.opt_str("fill")?.unwrap_or("repeat") {
            "repeat" => Fill::Repeat,
            "sequential" => Fill::Sequential,
            "cut-stack" => Fill::CutStack { copies: count(a, "copies")?.unwrap_or(1) },
            f => return Err(bad(format!("unknown fill {f:?}"))),
        };
        spec.cols = count(a, "cols")?;
        spec.rows = count(a, "rows")?;
        spec.gutter = (mm(a, "gutter_x_mm")?.unwrap_or(gutter), mm(a, "gutter_y_mm")?.unwrap_or(gutter));
        spec.cell = match (mm(a, "cell_width_mm")?, mm(a, "cell_height_mm")?) {
            (None, None) => None,
            (Some(w), Some(h)) => Some((w, h)),
            _ => return Err(bad("pass both cell_width_mm and cell_height_mm, or neither")),
        };
        spec.bleed = mm(a, "bleed_mm")?.unwrap_or(0.0);
        spec.duplex = match a.opt_str("duplex")?.unwrap_or("off") {
            "off" => None,
            "long-edge" => Some(Duplex::LongEdge),
            "short-edge" => Some(Duplex::ShortEdge),
            d => return Err(bad(format!("unknown duplex {d:?}"))),
        };
        spec.rotate = a.opt_bool("rotate")?.unwrap_or(false);
        // The scale arrives as a percentage, as in a print dialog; 100 leaves the pages alone.
        if let Some(pct) = a.opt_num("scale_percent")? {
            spec.scale = pct / 100.0;
        }
        spec.fit_cell = a.opt_bool("fit_cell")?.unwrap_or(false);
        spec.marks = marks_arg(a)?;
        let content = content_arg(a)?;
        let sheets = impose::step_and_repeat(&sizes, &spec).map_err(|e| bad(e.to_string()))?;
        let up = sheets.iter().map(|s| s.placed.len()).max().unwrap_or(0);
        let cut = cut_arg(a)?;
        let path = self.resolve(a.str("path")?, true)?;
        let cutter = cutter_arg(a, cut.is_some(), &path)?;
        let (bytes, stats, files) = match &cut {
            Some(cut) => {
                let job = self.session.impose_cut_job(id, &spec, cut, cutter.as_ref(), content).map_err(failed)?;
                (job.pdf, Some(job.stats), job.files)
            }
            None => (self.session.impose_pdf(id, &spec, content).map_err(failed)?, None, Vec::new()),
        };
        let (bytes, text) = outlined(a, bytes)?;
        write_atomic(&path, &bytes)?;
        // The cutter's files go beside the PDF: the same folder, so inside whatever root it is in.
        let mut written = Vec::new();
        for file in &files {
            let at = path.with_file_name(&file.name);
            write_atomic(&at, &file.bytes)?;
            written.push(json!({ "path": at.to_string_lossy(), "bytes": file.bytes.len() }));
        }
        let mut out = json!({ "sheets": sheets.len(), "up": up, "bytes": bytes.len(), "path": path.to_string_lossy() });
        if let Some(text) = text {
            out["text"] = text;
        }
        if let (Some(stats), Some(cut)) = (stats, &cut) {
            // `empty` traces found nothing to cut (blank pages, or an offset that left nothing).
            out["cut"] = json!({ "paths": stats.paths, "traces": stats.traces, "empty": stats.empty, "spot": cut.paint.name });
            if !written.is_empty() {
                out["cut"]["cutter"] = Value::Array(written);
            }
        }
        Ok(out)
    }

    /// `doc_booklet`: make the document into a booklet and save the print-ready PDF.
    pub(crate) fn doc_booklet(&mut self, a: &Args) -> Result<Value> {
        let doc = self.doc(a)?;
        let id = doc.id;
        let sizes: Vec<(f64, f64)> = doc.info.pages.iter().map(|p| (p.width as f64, p.height as f64)).collect();
        let mut spec = Booklet::new();
        // A booklet sheet is wide: two pages side by side.
        spec.sheet = match (a.opt_str("sheet")?, a.opt_num("sheet_width_mm")?, a.opt_num("sheet_height_mm")?) {
            (None, None, None) => None,
            _ => Some(sheet_size_oriented(a, true)?),
        };
        spec.binding = match a.opt_str("binding")?.unwrap_or("saddle") {
            "saddle" => Binding::Saddle,
            "continuous" => Binding::Continuous,
            "perfect" => {
                let signature =
                    count(a, "signature")?.ok_or_else(|| bad("perfect binding needs signature (pages per signature, a multiple of 4)"))?;
                let last = match a.opt_str("last_signature")?.unwrap_or("multiple-of-four") {
                    "full" => LastSignature::Full,
                    "multiple-of-four" => LastSignature::MultipleOfFour,
                    l => return Err(bad(format!("unknown last_signature {l:?}"))),
                };
                Binding::Perfect { signature, last }
            }
            b => return Err(bad(format!("unknown binding {b:?}"))),
        };
        spec.scale = a.opt_bool("scale")?.unwrap_or(true);
        spec.align = match a.opt_str("align")?.unwrap_or("centre") {
            "centre" | "center" => Align::Centre,
            "spine" => Align::Spine,
            v => return Err(bad(format!("unknown align {v:?}"))),
        };
        spec.edge = mm(a, "edge_mm")?.unwrap_or(0.0);
        spec.right_to_left = a.opt_bool("right_to_left")?.unwrap_or(false);
        spec.creep = mm(a, "creep_mm")?.unwrap_or(0.0);
        let content = content_arg(a)?;
        let sides = impose::booklet(&sizes, &spec).map_err(|e| bad(e.to_string()))?;
        let two = two_up_arg(a)?;
        let bytes = match &two {
            Some(two) => {
                // Check the pair fits before the work starts, so the refusal names the room it needed.
                let leaf = sides.first().map(|s| s.size).ok_or_else(|| bad("there are no pages to impose"))?;
                impose::two_up_spec(leaf, two).map_err(|e| bad(e.to_string()))?;
                self.session.booklet_two_up_pdf(id, &spec, two, content).map_err(failed)?
            }
            None => self.session.booklet_pdf(id, &spec, content).map_err(failed)?,
        };
        let path = self.resolve(a.str("path")?, true)?;
        write_atomic(&path, &bytes)?;
        Ok(json!({ "pages": sizes.len(), "sides": sides.len(), "two_up": two.is_some(), "bytes": bytes.len(), "path": path.to_string_lossy() }))
    }

    /// `doc_impose_manual`: place pages on sheets by hand and save the print-ready PDF.
    pub(crate) fn doc_impose_manual(&mut self, a: &Args) -> Result<Value> {
        let doc = self.doc(a)?;
        let id = doc.id;
        let sizes: Vec<(f64, f64)> = doc.info.pages.iter().map(|p| (p.width as f64, p.height as f64)).collect();
        let spec = Manual { sheet: sheet_size(a)?, bleed: mm(a, "bleed_mm")?.unwrap_or(0.0), marks: marks_arg(a)?, sheets: manual_sheets(a)? };
        let content = content_arg(a)?;
        let sheets = impose::manual(&sizes, &spec).map_err(|e| bad(e.to_string()))?;
        let bytes = self.session.manual_pdf(id, &spec, content).map_err(failed)?;
        let path = self.resolve(a.str("path")?, true)?;
        write_atomic(&path, &bytes)?;
        let placed: usize = sheets.iter().map(|s| s.placed.len()).sum();
        Ok(json!({ "sheets": sheets.len(), "placed": placed, "bytes": bytes.len(), "path": path.to_string_lossy() }))
    }

    /// `doc_inks`: the spot colours the document uses and the pages they are on.
    pub(crate) fn doc_inks(&mut self, a: &Args) -> Result<Value> {
        let id = self.doc(a)?.id;
        let spots = self.session.spot_inks(id).map_err(failed)?;
        Ok(json!({ "spots": spots.iter().map(|s| json!({ "name": s.name, "pages": s.pages })).collect::<Vec<_>>() }))
    }

    /// `doc_inks_apply`: save a copy with spots printed in process or on another spot's plate.
    pub(crate) fn doc_inks_apply(&mut self, a: &Args) -> Result<Value> {
        use std::collections::BTreeMap;
        let id = self.doc(a)?.id;
        let mut actions = BTreeMap::new();
        if let Some(v) = a.get("to_process") {
            for n in v.as_array().ok_or_else(|| bad("to_process must be an array of spot names"))? {
                let n = n.as_str().filter(|n| !n.is_empty()).ok_or_else(|| bad("to_process: every entry is a spot name"))?;
                actions.insert(n.to_string(), pdfcraft_engine::inks::InkAction::ToProcess);
            }
        }
        if let Some(v) = a.get("alias") {
            for (from, to) in v.as_object().ok_or_else(|| bad("alias must be an object of spot name to spot name"))? {
                let to = to.as_str().filter(|n| !n.is_empty()).ok_or_else(|| bad(format!("alias[{from:?}]: the target is a spot name")))?;
                if actions.insert(from.clone(), pdfcraft_engine::inks::InkAction::Alias(to.to_string())).is_some() {
                    return Err(bad(format!("{from:?} is both in to_process and alias")));
                }
            }
        }
        if actions.is_empty() {
            return Err(bad("nothing to do: give to_process and/or alias"));
        }
        let known: Vec<String> = self.session.spot_inks(id).map_err(failed)?.into_iter().map(|s| s.name).collect();
        for name in actions.keys() {
            if !known.contains(name) {
                return Err(bad(format!("the document has no spot colour {name:?}; it has {known:?}")));
            }
        }
        let (bytes, report) = self.session.manage_inks_pdf(id, &actions).map_err(failed)?;
        let path = self.resolve(a.str("path")?, true)?;
        write_atomic(&path, &bytes)?;
        Ok(
            json!({ "converted": report.converted, "aliased": report.aliased, "kept": report.kept, "bytes": bytes.len(), "path": path.to_string_lossy() }),
        )
    }

    /// `doc_page_tool`: reverse, shuffle even/odd, trim and shift, or tile the pages into a new PDF.
    pub(crate) fn doc_page_tool(&mut self, a: &Args) -> Result<Value> {
        let doc = self.doc(a)?;
        let id = doc.id;
        let n = doc.info.pages.len();
        let sizes: Vec<(f64, f64)> = doc.info.pages.iter().map(|p| (p.width as f64, p.height as f64)).collect();
        let pair = |key: &str| -> Result<Option<(f64, f64)>> {
            match a.get(key) {
                None => Ok(None),
                Some(v) => {
                    let xy = v.as_array().filter(|v| v.len() == 2).and_then(|v| Some((v.first()?.as_f64()?, v.get(1)?.as_f64()?)));
                    xy.map(|(x, y)| Some((x * MM, y * MM))).ok_or_else(|| bad(format!("{key} must be [x_mm, y_mm]")))
                }
            }
        };
        let tool = match a.str("tool")? {
            "reverse" => PageTool::Reverse,
            "shuffle" => PageTool::Shuffle(Shuffle {
                arrange: match a.opt_str("arrange")?.unwrap_or("odds-first") {
                    "keep" => Arrange::Keep,
                    "odds-first" => Arrange::OddsFirst,
                    "interleave" => Arrange::Interleave,
                    m => return Err(bad(format!("unknown arrange {m:?}"))),
                },
                reverse_evens: a.opt_bool("reverse_evens")?.unwrap_or(false),
                turn_evens: a.opt_bool("turn_evens")?.unwrap_or(false),
            }),
            "trim_shift" => {
                let pages = match a.get("pages") {
                    None => PageSet::All,
                    Some(Value::String(s)) => match s.as_str() {
                        "all" => PageSet::All,
                        "odd" => PageSet::Odd,
                        "even" => PageSet::Even,
                        s => return Err(bad(format!("pages must be all, odd, even or a list of page numbers, not {s:?}"))),
                    },
                    Some(Value::Array(v)) => {
                        let mut list = Vec::with_capacity(v.len().min(n));
                        for p in v {
                            match p.as_u64().and_then(|p| usize::try_from(p).ok()) {
                                Some(p) if (1..=n).contains(&p) => list.push(p - 1),
                                _ => return Err(bad(format!("pages: {p} is not a page of this {n}-page document"))),
                            }
                        }
                        PageSet::Listed(list)
                    }
                    Some(_) => return Err(bad("pages must be all, odd, even or a list of page numbers")),
                };
                let trim = match (a.get("trim_mm"), pair("same_size_mm")?) {
                    (Some(_), Some(_)) => return Err(bad("give trim_mm or same_size_mm, not both")),
                    (None, Some((w, h))) => Trim::SameSize(w, h),
                    (None, None) => Trim::None,
                    (Some(v), None) => {
                        let e: Option<Vec<f64>> = v.as_array().filter(|v| v.len() == 4).map(|v| v.iter().filter_map(Value::as_f64).collect());
                        match e.as_deref() {
                            Some(&[l, b, r, t]) => Trim::Edges([l * MM, b * MM, r * MM, t * MM]),
                            _ => return Err(bad("trim_mm must be [left, bottom, right, top] in mm (negative adds space)")),
                        }
                    }
                };
                let shift = match (pair("shift_mm")?, pair("shift_first_mm")?, pair("shift_last_mm")?) {
                    (None, None, None) => Shift::None,
                    (Some(s), None, None) => Shift::Fixed(s.0, s.1),
                    (None, Some(first), Some(last)) => Shift::Variable { first, last },
                    _ => return Err(bad("give shift_mm, or both shift_first_mm and shift_last_mm")),
                };
                PageTool::TrimShift(TrimShift { pages, trim, shift })
            }
            "tile" => PageTool::Tile(Tile {
                cols: count(a, "cols")?.unwrap_or(2),
                rows: count(a, "rows")?.unwrap_or(1),
                overlap: mm(a, "overlap_mm")?.unwrap_or(0.0),
                only_wide: a.opt_bool("only_wide")?.unwrap_or(false),
            }),
            t => return Err(bad(format!("unknown tool {t:?}"))),
        };
        let sheets = match &tool {
            PageTool::Reverse => impose::reverse(&sizes),
            PageTool::Shuffle(s) => impose::shuffle(&sizes, s),
            PageTool::TrimShift(t) => impose::trim_and_shift(&sizes, t),
            PageTool::Tile(t) => impose::tile(&sizes, t),
        }
        .map_err(|e| bad(e.to_string()))?;
        let content = content_arg(a)?;
        let bytes = self.session.pages_pdf(id, &tool, content).map_err(failed)?;
        let path = self.resolve(a.str("path")?, true)?;
        write_atomic(&path, &bytes)?;
        let first = sheets.first().map(|s| s.size).unwrap_or_default();
        Ok(json!({ "pages": sheets.len(), "first_page_mm": [first.0 / MM, first.1 / MM], "bytes": bytes.len(), "path": path.to_string_lossy() }))
    }

    /// `doc_outline_text`: save a copy of the document with every glyph of an embedded font turned
    /// into a path, so it opens anywhere without its fonts.
    pub(crate) fn doc_outline_text(&mut self, a: &Args) -> Result<Value> {
        let doc = self.doc(a)?;
        let (bytes, report) = self.session.outline_pdf(doc.id).map_err(failed)?;
        let path = self.resolve(a.str("path")?, true)?;
        write_atomic(&path, &bytes)?;
        let mut out = outline_json(&report);
        out["bytes"] = json!(bytes.len());
        out["path"] = json!(path.to_string_lossy());
        Ok(out)
    }

    /// `doc_bleed`: add bleed around every page and save the print-ready PDF.
    pub(crate) fn doc_bleed(&mut self, a: &Args) -> Result<Value> {
        let doc = self.doc(a)?;
        let id = doc.id;
        let sizes: Vec<(f64, f64)> = doc.info.pages.iter().map(|p| (p.width as f64, p.height as f64)).collect();
        let all = mm(a, "bleed_mm")?;
        let side = |key: &str| -> Result<f64> { Ok(mm(a, key)?.or(all).unwrap_or(0.0)) };
        let spec = AddBleed {
            amount: [side("left_mm")?, side("bottom_mm")?, side("right_mm")?, side("top_mm")?],
            method: match a.opt_str("method")?.unwrap_or("mirror") {
                "mirror" => BleedMethod::Mirror,
                "scale" => BleedMethod::Scale,
                m => return Err(bad(format!("unknown method {m:?}"))),
            },
        };
        let content = content_arg(a)?;
        let sheets = impose::add_bleed(&sizes, &spec).map_err(|e| bad(e.to_string()))?;
        // Smart bleed: look for thin white strips along the page edges; `fix` covers them.
        let fix = match a.opt_str("edges")?.unwrap_or("off") {
            "off" => None,
            "check" => Some(false),
            "fix" => Some(true),
            e => return Err(bad(format!("unknown edges {e:?}"))),
        };
        if fix.is_some() && spec.method == BleedMethod::Scale {
            return Err(bad("edges check/fix needs method \"mirror\"; a scaled bleed cannot cover an edge strip".to_string()));
        }
        let params = impose::EdgeParams { zone_mm: a.opt_num("edge_zone_mm")?.unwrap_or(10.0), max_mm: a.opt_num("edge_max_mm")?.unwrap_or(1.0) };
        if !(params.zone_mm.is_finite() && params.zone_mm > 0.0 && params.max_mm.is_finite() && params.max_mm > 0.0) {
            return Err(bad("edge_zone_mm and edge_max_mm must be greater than zero".to_string()));
        }
        let (bytes, found) = match fix {
            None => (self.session.bleed_pdf(id, &spec, content).map_err(failed)?, Vec::new()),
            Some(fix) => self.session.bleed_smart_pdf(id, &spec, &params, fix, content).map_err(failed)?,
        };
        let (bytes, text) = outlined(a, bytes)?;
        let path = self.resolve(a.str("path")?, true)?;
        write_atomic(&path, &bytes)?;
        let first = sheets.first().map(|s| s.size).unwrap_or_default();
        let strips: Vec<Value> = found
            .iter()
            .flat_map(|p| {
                p.defects.iter().map(move |d| {
                    let side = match d.side {
                        impose::Side::Left => "left",
                        impose::Side::Bottom => "bottom",
                        impose::Side::Right => "right",
                        impose::Side::Top => "top",
                    };
                    json!({ "page": p.page + 1, "side": side, "from_mm": d.from / MM, "to_mm": d.to / MM, "width_mm": d.width() / MM, "touches_edge": d.touches_edge() })
                })
            })
            .collect();
        let mut out =
            json!({ "pages": sheets.len(), "first_page_mm": [first.0 / MM, first.1 / MM], "bytes": bytes.len(), "path": path.to_string_lossy() });
        if let Some(text) = text {
            out["text"] = text;
        }
        if fix.is_some() {
            out["edge_strips"] = Value::Array(strips);
            out["edge_strips_covered"] = Value::Bool(fix == Some(true));
        }
        Ok(out)
    }
}
