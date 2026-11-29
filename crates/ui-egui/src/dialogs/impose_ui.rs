//! Imposition wizards: Step and repeat, n-up pages and Create booklet, in the order a press-room
//! imposition plug-in asks its questions — the pages first, then margins and marks, then the
//! sheet, with a running summary of the layout — and Finish making a new document. The layouts
//! come from `pdfcraft-impose` through the session; the original document is never changed.

use egui::{Align, Color32, CornerRadius, Layout, Rect, Stroke, pos2, vec2};
use pdfcraft_engine::impose::cutline::Holes;
use pdfcraft_engine::impose::{
    self, Align as BookletAlign, Binding, Booklet, CutSpec, Duplex, Fill, LastSignature, Margins, MarkStyle, Marks, StepRepeat,
};
use pdfcraft_engine::print::Sheet;

use crate::theme::{self, Tokens};
use crate::units::Unit;
use crate::{PdfCraftApp, widgets};

const MM: f64 = 72.0 / 25.4;

/// Which imposition the wizard makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImposeKind {
    /// Every page repeated to fill its own sheet.
    StepRepeat,
    /// Different pages combined on each sheet (ganging), optionally cut & stack.
    NUp,
    /// Pages in folding order, two to a sheet side.
    Booklet,
}

impl ImposeKind {
    fn title(self) -> &'static str {
        match self {
            ImposeKind::StepRepeat => "Step and repeat",
            ImposeKind::NUp => "n-up pages",
            ImposeKind::Booklet => "Create booklet",
        }
    }

    fn screens(self) -> usize {
        match self {
            ImposeKind::Booklet => 2,
            _ => 3,
        }
    }

    /// The suffix of the new document's name.
    fn suffix(self) -> &'static str {
        match self {
            ImposeKind::StepRepeat => "_STEPREPEAT",
            ImposeKind::NUp => "_NUP",
            ImposeKind::Booklet => "_BOOKLET",
        }
    }
}

/// Margins and spacing: none, one value each, or each side and gutter on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spacing {
    None,
    Simple,
    Advanced,
}

/// Which way the sheet is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orient {
    Tall,
    Wide,
    /// Whichever of tall and wide places more pages.
    Best,
}

/// The sheet sizes offered (millimetres, portrait); the last choice is a custom size.
pub const PRESETS: &[(&str, f64, f64)] =
    &[("A3+ 32 × 48 cm", 320.0, 480.0), ("33 × 48 cm", 330.0, 480.0), ("SRA3", 320.0, 450.0), ("A3", 297.0, 420.0), ("A4", 210.0, 297.0)];

/// The wizard's state. Lengths are in points.
#[derive(Clone, Debug, PartialEq)]
pub struct ImposeDraft {
    /// 0-based screen.
    pub screen: usize,
    // Screen 1: the pages.
    pub bleed: f64,
    pub duplex: Option<Duplex>,
    /// n-up: 0 places pages in reading order; n ≥ 1 cuts and stacks with the block repeated n times.
    pub stack_copies: usize,
    // Screen 2: margins and marks.
    pub spacing: Spacing,
    pub edge: f64,
    pub gap: f64,
    /// Advanced: left, bottom, right, top.
    pub margins: [f64; 4],
    /// Advanced: horizontal, vertical.
    pub gutter: (f64, f64),
    pub marks: bool,
    pub custom_marks: bool,
    pub mark: Marks,
    // Screen 3: the sheet.
    /// Index into [`PRESETS`], or `PRESETS.len()` for a custom size.
    pub preset: usize,
    /// Custom sheet, portrait.
    pub custom: (f64, f64),
    /// Custom sheet sizes kept for next time (width, height; portrait, in points), newest last.
    pub saved_sheets: Vec<(f64, f64)>,
    pub orient: Orient,
    /// Most columns and rows (0: as many as fit).
    pub max_cols: usize,
    pub max_rows: usize,
    pub rotate: bool,
    /// Page scale in percent (100: pages as they are).
    pub scale_pct: f64,
    /// Step & repeat: a fixed cell in points (0 × 0: the page's own size) and whether each page is
    /// scaled to fill it.
    pub cell: (f64, f64),
    pub fit_cell: bool,
    /// Step & repeat stickers: a cut line round each page's artwork.
    pub cut: bool,
    /// How far the cut line lies from the artwork's edge, in points: positive outside, negative
    /// inside.
    pub cut_offset: f64,
    /// Cut round the empty areas inside the artwork too.
    pub cut_holes: bool,
    /// A plotter-cutter's job: registration marks and a QR code on each sheet with cut lines, and
    /// a PLT file of the lines. Named `cutter_name` (empty: the document's name); the marks are
    /// `cutter_inset` points from the sheet's edge.
    pub cutter: bool,
    pub cutter_name: String,
    pub cutter_inset: f64,
    // Booklet.
    pub binding: usize,
    pub signature: usize,
    pub full_last: bool,
    pub rtl: bool,
    /// Turn all text of the imposed document into outlines.
    pub outline_text: bool,
    pub auto_sheet: bool,
    pub scale: bool,
    pub spine: bool,
    pub creep: f64,
    /// Booklet: two copies of the booklet on every press sheet (the "2 buku" job).
    pub two_up: bool,
    /// Index into [`PRESETS`] for the big sheet that carries the two booklets.
    pub big_preset: usize,
    pub big_margin: f64,
    pub big_gap: f64,
    pub big_marks: bool,
}

impl Default for ImposeDraft {
    fn default() -> Self {
        Self {
            screen: 0,
            bleed: 0.0,
            duplex: None,
            outline_text: false,
            stack_copies: 0,
            spacing: Spacing::Simple,
            edge: 5.0 * MM,
            gap: 0.0,
            margins: [5.0 * MM; 4],
            gutter: (0.0, 0.0),
            marks: true,
            custom_marks: false,
            mark: Marks::default(),
            preset: 0,
            custom: (320.0 * MM, 480.0 * MM),
            saved_sheets: Vec::new(),
            // Sheets stay as chosen (tall) and no rows are turned unless asked: a turned row is
            // cut the wrong way round, which matters most for two-sided work.
            orient: Orient::Tall,
            max_cols: 0,
            max_rows: 0,
            rotate: false,
            scale_pct: 100.0,
            cell: (0.0, 0.0),
            fit_cell: false,
            cut: false,
            cut_offset: 0.0,
            cut_holes: false,
            cutter: false,
            cutter_name: String::new(),
            cutter_inset: 10.0 * MM,
            binding: 0,
            signature: 16,
            full_last: false,
            rtl: false,
            auto_sheet: false,
            scale: true,
            spine: false,
            creep: 0.0,
            two_up: false,
            big_preset: 2,
            big_margin: 8.0 * MM,
            big_gap: 0.0,
            big_marks: true,
        }
    }
}

/// What a layout came to, for the summary and the preview.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub sheet: (f64, f64),
    pub cols: usize,
    pub rows: usize,
    pub per_sheet: usize,
    /// Columns × rows, row by row from the top where rows differ (turned rows): "5 × 4 + 8 × 1".
    pub layout: String,
    pub sides: usize,
    pub placed: usize,
    /// The first sheet side's page footprints and mark lines, for the preview.
    pub first: Option<Sheet>,
}

/// The four corners of `clip` through `m`, as a box.
pub(crate) fn footprint(m: [f64; 6], clip: [f64; 4]) -> [f64; 4] {
    let [a, b, c, d, e, f] = m;
    let pts = [(clip[0], clip[1]), (clip[2], clip[1]), (clip[0], clip[3]), (clip[2], clip[3])];
    let mut r = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for (x, y) in pts {
        let (px, py) = (a * x + c * y + e, b * x + d * y + f);
        r = [r[0].min(px), r[1].min(py), r[2].max(px), r[3].max(py)];
    }
    r
}

/// Distinct values, half a point apart.
fn distinct(mut v: Vec<f64>) -> usize {
    v.sort_by(f64::total_cmp);
    v.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    v.len()
}

/// Columns × rows of `rects`, a run of rows with the same number of pages at a time, top first.
fn layout_label(rects: &[[f64; 4]]) -> String {
    // Pages per row, rows found by their bottom edge (half a point apart), top row first.
    let mut rows: Vec<(f64, usize)> = Vec::new();
    for r in rects {
        match rows.iter_mut().find(|(y, _)| (*y - r[1]).abs() < 0.5) {
            Some(row) => row.1 += 1,
            None => rows.push((r[1], 1)),
        }
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (_, n) in rows {
        match runs.last_mut() {
            Some((cols, count)) if *cols == n => *count += 1,
            _ => runs.push((n, 1)),
        }
    }
    if runs.is_empty() {
        return "0".to_owned();
    }
    runs.iter().map(|(cols, count)| format!("{cols} × {count}")).collect::<Vec<_>>().join(" + ")
}

fn summarize(sheets: &[Sheet]) -> Summary {
    let first = sheets.first();
    let rects: Vec<[f64; 4]> = first.map(|s| s.placed.iter().map(|p| footprint(p.matrix.0, p.clip)).collect()).unwrap_or_default();
    Summary {
        layout: layout_label(&rects),
        sheet: first.map_or((0.0, 0.0), |s| s.size),
        cols: distinct(rects.iter().map(|r| r[0]).collect()),
        rows: distinct(rects.iter().map(|r| r[1]).collect()),
        per_sheet: rects.len(),
        sides: sheets.len(),
        placed: sheets.iter().map(|s| s.placed.len()).sum(),
        first: first.cloned(),
    }
}

/// How many custom sheet sizes are kept.
pub const MAX_SAVED_SHEETS: usize = 24;
/// The smallest and largest side of a sheet that can be kept, in points (a PDF page is at most 14 400).
const SHEET_SIDE: std::ops::RangeInclusive<f64> = 10.0..=14_400.0;
/// Two sheet sizes this close (a twentieth of a millimetre) are the same size.
const SAME_SHEET: f64 = 0.05 * MM;

/// A saved sheet's name: its size in centimetres, as the built-in sizes are named ("32 × 48 cm").
pub fn sheet_label((w, h): (f64, f64)) -> String {
    let cm = |v: f64| ((v / MM / 10.0) * 100.0).round() / 100.0;
    format!("{} × {} cm", cm(w), cm(h))
}

/// The saved sheet sizes as settings keep them: `[width, height]` in millimetres.
pub fn sheets_to_settings(sheets: &[(f64, f64)]) -> serde_json::Value {
    serde_json::Value::Array(sheets.iter().map(|&(w, h)| serde_json::json!([w / MM, h / MM])).collect())
}

/// The saved sheet sizes back from settings: what is not a pair of sensible numbers is dropped,
/// a size twice is kept once, and no more than [`MAX_SAVED_SHEETS`] (the newest) are kept.
pub fn sheets_from_settings(v: &serde_json::Value) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    for e in v.as_array().into_iter().flatten() {
        let (Some(w), Some(h)) = (e[0].as_f64(), e[1].as_f64()) else { continue };
        let Some(s) = sheet_from_settings(w * MM, h * MM) else { continue };
        if !out.iter().any(|o| (o.0 - s.0).abs() < SAME_SHEET && (o.1 - s.1).abs() < SAME_SHEET) {
            out.push(s);
        }
    }
    let extra = out.len().saturating_sub(MAX_SAVED_SHEETS);
    out.drain(..extra);
    out
}

/// A sheet size read back from settings: finite, in range, portrait. Anything else is dropped.
pub fn sheet_from_settings(w: f64, h: f64) -> Option<(f64, f64)> {
    (SHEET_SIDE.contains(&w) && SHEET_SIDE.contains(&h)).then(|| (w.min(h), w.max(h)))
}

impl ImposeDraft {
    /// The custom size, portrait.
    fn custom_portrait(&self) -> (f64, f64) {
        (self.custom.0.min(self.custom.1), self.custom.0.max(self.custom.1))
    }

    /// Which saved size the custom size is, if it is one.
    pub fn saved_index(&self) -> Option<usize> {
        let (w, h) = self.custom_portrait();
        self.saved_sheets.iter().position(|s| (s.0 - w).abs() < SAME_SHEET && (s.1 - h).abs() < SAME_SHEET)
    }

    /// Whether the custom size can be saved: in range and not saved yet.
    pub fn can_save_sheet(&self) -> bool {
        // `f64::min`/`max` skip a NaN, so it is refused before the sides are put in order.
        if !(self.custom.0.is_finite() && self.custom.1.is_finite()) {
            return false;
        }
        let (w, h) = self.custom_portrait();
        SHEET_SIDE.contains(&w) && SHEET_SIDE.contains(&h) && self.saved_index().is_none()
    }

    /// Keep the custom size for next time. When the list is full the oldest one goes.
    pub fn save_custom_sheet(&mut self) -> bool {
        if !self.can_save_sheet() {
            return false;
        }
        self.saved_sheets.push(self.custom_portrait());
        let extra = self.saved_sheets.len().saturating_sub(MAX_SAVED_SHEETS);
        self.saved_sheets.drain(..extra);
        true
    }

    /// Choose saved size `i` as the custom size.
    pub fn use_saved_sheet(&mut self, i: usize) {
        if let Some(&s) = self.saved_sheets.get(i) {
            self.custom = s;
            self.preset = PRESETS.len();
        }
    }

    /// Forget saved size `i`; the sheet in use stays as it is.
    pub fn forget_saved_sheet(&mut self, i: usize) {
        if i < self.saved_sheets.len() {
            self.saved_sheets.remove(i);
        }
    }

    /// The sheet, portrait, in points.
    pub fn portrait(&self) -> (f64, f64) {
        let (w, h) = match PRESETS.get(self.preset) {
            Some(&(_, w, h)) => (w * MM, h * MM),
            None => self.custom,
        };
        (w.min(h), w.max(h))
    }

    fn margins_and_gutter(&self) -> (Margins, (f64, f64)) {
        match self.spacing {
            Spacing::None => (Margins::default(), (0.0, 0.0)),
            Spacing::Simple => (Margins::uniform(self.edge), (self.gap, self.gap)),
            Spacing::Advanced => {
                let [left, bottom, right, top] = self.margins;
                (Margins { left, bottom, right, top }, self.gutter)
            }
        }
    }

    /// The step & repeat / n-up spec for a sheet used `wide` or tall, with as many columns and
    /// rows as fit.
    fn spec(&self, kind: ImposeKind, wide: bool) -> StepRepeat {
        let (w, h) = self.portrait();
        let mut s = StepRepeat::new(if wide { (h, w) } else { (w, h) });
        (s.margins, s.gutter) = self.margins_and_gutter();
        s.fill = match (kind, self.stack_copies) {
            (ImposeKind::StepRepeat, _) => Fill::Repeat,
            (_, 0) => Fill::Sequential,
            (_, copies) => Fill::CutStack { copies },
        };
        s.bleed = self.bleed;
        s.duplex = self.duplex;
        s.marks = self.marks.then_some(self.mark);
        s.rotate = kind == ImposeKind::StepRepeat && self.rotate && self.max_cols == 0 && self.max_rows == 0;
        s.scale = self.scale_pct / 100.0;
        if kind == ImposeKind::StepRepeat && self.cell.0 > 0.0 && self.cell.1 > 0.0 {
            s.cell = Some(self.cell);
            s.fit_cell = self.fit_cell;
            // A fixed cell is what it is: no turning rows to make room.
            s.rotate = false;
        }
        s
    }

    /// The cut lines step & repeat adds, if they are asked for.
    pub fn cut_spec(&self, kind: ImposeKind) -> Option<CutSpec> {
        (kind == ImposeKind::StepRepeat && self.cut).then(|| CutSpec {
            offset: self.cut_offset,
            holes: if self.cut_holes { Holes::Keep } else { Holes::Fill },
            ..CutSpec::new()
        })
    }

    /// The plotter-cutter's marks and PLT, if they are asked for with cut lines; the job is
    /// named `name` unless a name was typed.
    pub fn cutter_spec(&self, kind: ImposeKind, name: &str) -> Option<pdfcraft_engine::impose::CutterSpec> {
        (self.cut_spec(kind).is_some() && self.cutter).then(|| pdfcraft_engine::impose::CutterSpec {
            name: if self.cutter_name.trim().is_empty() { name.to_owned() } else { self.cutter_name.clone() },
            layout: pdfcraft_engine::impose::cutter::Layout { inset_mm: self.cutter_inset / MM, ..Default::default() },
        })
    }

    /// The layout for one orientation: columns and rows as many as fit, then capped by the
    /// maximums (a maximum is never a minimum).
    fn layout_one(&self, kind: ImposeKind, sizes: &[(f64, f64)], wide: bool) -> Result<(StepRepeat, Vec<Sheet>), String> {
        let mut spec = self.spec(kind, wide);
        let mut sheets = impose::step_and_repeat(sizes, &spec).map_err(|e| e.to_string())?;
        if self.max_cols > 0 || self.max_rows > 0 {
            let fit = summarize(&sheets);
            let cols = if self.max_cols > 0 { self.max_cols.min(fit.cols) } else { fit.cols };
            let rows = if self.max_rows > 0 { self.max_rows.min(fit.rows) } else { fit.rows };
            if let Fill::CutStack { copies } = spec.fill
                && cols % copies.max(1) != 0
            {
                return Err(crate::i18n::fmt(
                    tl!("{cols} columns can't hold {n} copies of the block"),
                    &[("cols", &cols.to_string()), ("n", &copies.to_string())],
                ));
            }
            spec.cols = Some(cols.max(1));
            spec.rows = Some(rows.max(1));
            sheets = impose::step_and_repeat(sizes, &spec).map_err(|e| e.to_string())?;
        }
        Ok((spec, sheets))
    }

    /// The step & repeat or n-up layout of pages of `sizes`, with Best fit resolved: the
    /// orientation that places more pages on a sheet, then the one needing fewer sheets, tall on a tie.
    pub fn layout(&self, kind: ImposeKind, sizes: &[(f64, f64)]) -> Result<(StepRepeat, Vec<Sheet>), String> {
        match self.orient {
            Orient::Tall => self.layout_one(kind, sizes, false),
            Orient::Wide => self.layout_one(kind, sizes, true),
            Orient::Best => match (self.layout_one(kind, sizes, false), self.layout_one(kind, sizes, true)) {
                (Ok(t), Ok(w)) => {
                    let (st, sw) = (summarize(&t.1), summarize(&w.1));
                    Ok(if sw.per_sheet > st.per_sheet || (sw.per_sheet == st.per_sheet && sw.sides < st.sides) { w } else { t })
                }
                (Ok(t), Err(_)) => Ok(t),
                (Err(_), Ok(w)) => Ok(w),
                (Err(e), Err(_)) => Err(e),
            },
        }
    }

    pub fn booklet_spec(&self) -> Booklet {
        let (w, h) = self.portrait();
        let mut b = Booklet::new();
        // A booklet sheet holds two pages side by side: use it wide unless asked otherwise.
        // Two booklets on a press sheet: the booklet's own sheet is the smallest that holds two pages.
        b.sheet = (!(self.auto_sheet || self.two_up)).then_some(if self.orient == Orient::Tall { (w, h) } else { (h, w) });
        b.binding = match self.binding {
            1 => Binding::Perfect {
                signature: self.signature.max(4) / 4 * 4,
                last: if self.full_last { LastSignature::Full } else { LastSignature::MultipleOfFour },
            },
            2 => Binding::Continuous,
            _ => Binding::Saddle,
        };
        b.scale = self.scale;
        b.align = if self.spine { BookletAlign::Spine } else { BookletAlign::Centre };
        b.edge = if self.spacing == Spacing::None { 0.0 } else { self.edge };
        b.right_to_left = self.rtl;
        b.creep = self.creep;
        b
    }

    /// The big sheet of a two-booklets-per-sheet job; `None` when the booklet is made on its own.
    pub fn two_up_spec(&self) -> Option<impose::TwoUp> {
        let &(_, w, h) = PRESETS.get(self.big_preset)?;
        self.two_up.then_some(impose::TwoUp { sheet: (w * MM, h * MM), margin: self.big_margin, gap: self.big_gap, marks: self.big_marks })
    }

    /// What turning rows would give, when it would fit more copies on a sheet than the layout
    /// now does: `(copies now, copies with rows turned)`. Only a suggestion; nothing turns until
    /// the person asks (`rotate`). `None` when rows are already turned, can't be (a fixed cell,
    /// or fixed columns/rows), or turning would not help.
    pub fn turn_hint(&self, kind: ImposeKind, sizes: &[(f64, f64)]) -> Option<(usize, usize)> {
        let fixed_cell = self.cell.0 > 0.0 && self.cell.1 > 0.0;
        if kind != ImposeKind::StepRepeat || self.rotate || fixed_cell || self.max_cols != 0 || self.max_rows != 0 {
            return None;
        }
        let now = self.summary(kind, sizes).ok()?.per_sheet;
        let turned = ImposeDraft { rotate: true, ..self.clone() }.summary(kind, sizes).ok()?.per_sheet;
        (turned > now).then_some((now, turned))
    }

    /// Whether not even one cell fits the sheet, in every orientation that is allowed: the pages
    /// (with their bleed and page scale) are bigger than what the sheet can print on.
    pub fn too_big(&self, kind: ImposeKind, sizes: &[(f64, f64)]) -> bool {
        if kind == ImposeKind::Booklet || sizes.is_empty() {
            return false;
        }
        let wides: &[bool] = match self.orient {
            Orient::Tall => &[false],
            Orient::Wide => &[true],
            Orient::Best => &[false, true],
        };
        wides.iter().all(|&wide| matches!(impose::step_and_repeat(sizes, &self.spec(kind, wide)), Err(impose::ImposeError::DoesNotFit { .. })))
    }

    /// The page scale in percent, to a tenth, at which the pages just fit the sheet: the largest
    /// that does, below the scale now. `None` when the pages fit already, or when even the
    /// smallest scale does not help (a sheet with no room left once its margins are taken).
    pub fn fit_scale_pct(&self, kind: ImposeKind, sizes: &[(f64, f64)]) -> Option<f64> {
        if !self.too_big(kind, sizes) {
            return None;
        }
        // Only the different page sizes matter, and a handful of them: the layout is tried many times.
        let mut distinct: Vec<(f64, f64)> = Vec::new();
        for &s in sizes {
            if distinct.len() < 64 && !distinct.contains(&s) {
                distinct.push(s);
            }
        }
        let fits = |pct: f64| !ImposeDraft { scale_pct: pct, ..self.clone() }.too_big(kind, &distinct);
        let (mut lo, mut hi) = (1.0, self.scale_pct.max(1.0));
        if !fits(lo) {
            return None;
        }
        for _ in 0..16 {
            let mid = (lo + hi) / 2.0;
            if fits(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        // Rounded down, so the tenth shown still fits.
        let pct = (lo * 10.0).floor() / 10.0;
        (pct >= 0.1).then_some(pct)
    }

    /// The summary of what Finish would make from pages of `sizes`.
    pub fn summary(&self, kind: ImposeKind, sizes: &[(f64, f64)]) -> Result<Summary, String> {
        match kind {
            ImposeKind::Booklet => {
                let sheets = impose::booklet(sizes, &self.booklet_spec()).map_err(|e| e.to_string())?;
                let Some(two) = self.two_up_spec() else { return Ok(summarize(&sheets)) };
                // The booklet sides are the pages of the second layout: two copies on each side of the press sheet.
                let leaves: Vec<(f64, f64)> = sheets.iter().map(|s| s.size).collect();
                let leaf = leaves.first().copied().ok_or_else(|| impose::ImposeError::NoPages.to_string())?;
                let spec = impose::two_up_spec(leaf, &two).map_err(|e| e.to_string())?;
                impose::step_and_repeat(&leaves, &spec).map(|s| summarize(&s)).map_err(|e| e.to_string())
            }
            _ => self.layout(kind, sizes).map(|(_, s)| summarize(&s)),
        }
    }
}

/// A length field in `unit`, holding points.
fn length(ui: &mut egui::Ui, v: &mut f64, unit: Unit, min: f64) -> egui::Response {
    let k = unit.per_point();
    let mut shown = *v * k;
    let r = ui.add(
        egui::DragValue::new(&mut shown)
            .speed(unit.speed() / 5.0)
            .range(min * k..=5_000.0 * k)
            .max_decimals(unit.decimals() + 2)
            .suffix(format!(" {}", unit.label())),
    );
    if r.changed() && shown.is_finite() {
        *v = (shown / k).max(min);
    }
    r
}

fn count(ui: &mut egui::Ui, v: &mut usize) {
    let mut n = *v as u32;
    if ui
        .add(egui::DragValue::new(&mut n).range(0..=200).custom_formatter(|n, _| if n < 0.5 { tl!("Any").to_owned() } else { format!("{n:.0}") }))
        .changed()
    {
        *v = n as usize;
    }
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new(text).font(theme::semibold(13.0)));
}

fn screen_pages(ui: &mut egui::Ui, d: &mut ImposeDraft, kind: ImposeKind, unit: Unit) {
    heading(ui, tl!("The pages"));
    ui.label(egui::RichText::new(tl!("A new document is made; this one is not changed.")).weak());
    ui.horizontal(|ui| {
        ui.label(tl!("Bleed included in each page"));
        length(ui, &mut d.bleed, unit, 0.0);
    });
    ui.label(egui::RichText::new(tl!("The trim edge lies this far inside every page; marks are drawn at the trim.")).weak().small());
    heading(ui, tl!("Printing"));
    widgets::radio_value(ui, &mut d.duplex, None, tl!("One-sided"));
    widgets::radio_value(ui, &mut d.duplex, Some(Duplex::LongEdge), tl!("Two-sided, turned over the long edge (pages come in front/back pairs)"));
    widgets::radio_value(ui, &mut d.duplex, Some(Duplex::ShortEdge), tl!("Two-sided, turned over the short edge"));
    if kind == ImposeKind::NUp {
        heading(ui, tl!("Page order on the sheet"));
        let mut stacked = d.stack_copies > 0;
        widgets::radio_value(ui, &mut stacked, false, tl!("In reading order (1 2 3 4 on the first sheet)"));
        widgets::radio_value(ui, &mut stacked, true, tl!("Cut & stack: each stack runs on from sheet to sheet"));
        if stacked {
            if d.stack_copies == 0 {
                d.stack_copies = 1;
            }
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                ui.label(tl!("Copies of the block across the sheet"));
                let mut n = d.stack_copies as u32;
                if ui.add(egui::DragValue::new(&mut n).range(1..=20)).changed() {
                    d.stack_copies = n as usize;
                }
            });
        } else {
            d.stack_copies = 0;
        }
    }
}

fn screen_marks(ui: &mut egui::Ui, d: &mut ImposeDraft, kind: ImposeKind, unit: Unit) {
    heading(ui, tl!("Margins and spacing"));
    widgets::radio_value(ui, &mut d.spacing, Spacing::None, tl!("No margins or spacing"));
    widgets::radio_value(ui, &mut d.spacing, Spacing::Simple, tl!("Margins and spacing"));
    if d.spacing == Spacing::Simple {
        egui::Grid::new("impose-simple").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label(tl!("Space at edge of sheet"));
            length(ui, &mut d.edge, unit, 0.0);
            ui.end_row();
            if kind != ImposeKind::Booklet {
                ui.label(tl!("Space between pages"));
                length(ui, &mut d.gap, unit, 0.0);
                ui.end_row();
            }
        });
    }
    if kind != ImposeKind::Booklet {
        widgets::radio_value(ui, &mut d.spacing, Spacing::Advanced, tl!("Advanced margins and spacing"));
        if d.spacing == Spacing::Advanced {
            egui::Grid::new("impose-advanced").num_columns(4).spacing([12.0, 6.0]).show(ui, |ui| {
                for (label, i) in [(tl!("Top"), 3), (tl!("Bottom"), 1), (tl!("Left"), 0), (tl!("Right"), 2)] {
                    ui.label(label);
                    if let Some(m) = d.margins.get_mut(i) {
                        length(ui, m, unit, 0.0);
                    }
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
                ui.label(tl!("Horizontal spacing"));
                length(ui, &mut d.gutter.0, unit, 0.0);
                ui.label(tl!("Vertical spacing"));
                length(ui, &mut d.gutter.1, unit, 0.0);
                ui.end_row();
            });
        }
    } else if d.spacing == Spacing::Advanced {
        d.spacing = Spacing::Simple;
    }
    if kind == ImposeKind::Booklet {
        return;
    }
    heading(ui, tl!("Marks"));
    ui.horizontal(|ui| {
        ui.add(widgets::checkbox(&mut d.marks, tl!("Add crop marks")));
        if d.marks && ui.button(if d.custom_marks { tl!("Hide custom") } else { tl!("Custom…") }).clicked() {
            d.custom_marks = !d.custom_marks;
        }
    });
    if d.marks && d.custom_marks {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            egui::Grid::new("impose-marks").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label(tl!("Style"));
                let styles = [
                    (MarkStyle::Corner, tl!("Corner marks")),
                    (MarkStyle::Japanese, tl!("Japanese (trim and bleed)")),
                    (MarkStyle::Centred, tl!("INDIE Crop Mark")),
                ];
                let cur = styles.iter().find(|(s, _)| *s == d.mark.style).map_or("", |(_, l)| *l);
                craft_ui::ComboBox::from_id_salt("impose-mark-style").selected_text(cur).show_ui(ui, |ui| {
                    for (s, l) in styles {
                        ui.selectable_value(&mut d.mark.style, s, l);
                    }
                });
                ui.end_row();
                if d.mark.style != MarkStyle::Centred {
                    ui.label(tl!("Distance from page edge"));
                    let k = unit.per_point();
                    let mut v = d.mark.offset * k;
                    if ui
                        .add(
                            egui::DragValue::new(&mut v)
                                .speed(unit.speed() / 5.0)
                                .range(-50.0 * MM * k..=50.0 * MM * k)
                                .max_decimals(unit.decimals() + 2)
                                .suffix(format!(" {}", unit.label())),
                        )
                        .changed()
                        && v.is_finite()
                    {
                        d.mark.offset = v / k;
                    }
                    ui.end_row();
                }
                ui.label(tl!("Length"));
                length(ui, &mut d.mark.length, unit, 0.5);
                ui.end_row();
                ui.label(tl!("Width of line"));
                length(ui, &mut d.mark.width, unit, 0.05);
                ui.end_row();
                ui.label("");
                ui.add(widgets::checkbox(&mut d.mark.registration, tl!("Registration colour (every plate)")));
                ui.end_row();
                ui.label("");
                if ui.button(tl!("Get default values")).clicked() {
                    d.mark = Marks { style: d.mark.style, ..Marks::default() };
                }
                ui.end_row();
            });
        });
    }
}

fn sheet_choice(ui: &mut egui::Ui, d: &mut ImposeDraft, unit: Unit) {
    let custom = d.preset >= PRESETS.len();
    let cur = match PRESETS.get(d.preset) {
        Some(p) => p.0.to_owned(),
        None => d.saved_index().and_then(|i| d.saved_sheets.get(i)).map_or_else(|| tl!("Custom size").to_owned(), |&s| sheet_label(s)),
    };
    let saved_now = if custom { d.saved_index() } else { None };
    craft_ui::ComboBox::from_id_salt("impose-sheet").selected_text(cur).show_ui(ui, |ui| {
        for (i, p) in PRESETS.iter().enumerate() {
            ui.selectable_value(&mut d.preset, i, p.0);
        }
        // The custom sizes kept from before, between the built-in sizes and "Custom size".
        let mut picked = None;
        for (i, &s) in d.saved_sheets.iter().enumerate() {
            if ui.selectable_label(saved_now == Some(i), sheet_label(s)).clicked() {
                picked = Some(i);
            }
        }
        if let Some(i) = picked {
            d.use_saved_sheet(i);
        }
        ui.selectable_value(&mut d.preset, PRESETS.len(), tl!("Custom size"));
    });
    if d.preset >= PRESETS.len() {
        length(ui, &mut d.custom.0, unit, 10.0);
        ui.label("×");
        length(ui, &mut d.custom.1, unit, 10.0);
    }
}

/// Under the sheet choice, for a custom size: keep it for next time, or forget it again.
fn saved_sheet_row(ui: &mut egui::Ui, d: &mut ImposeDraft) {
    if d.preset < PRESETS.len() {
        return;
    }
    if let Some(i) = d.saved_index() {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tl!("Saved: it is in the list of sizes.")).weak().small());
            if ui.small_button(tl!("Forget this size")).clicked() {
                d.forget_saved_sheet(i);
            }
        });
    } else if d.can_save_sheet() {
        let label = crate::i18n::fmt(tl!("Save {size} for next time"), &[("size", &sheet_label(d.custom_portrait()))]);
        if ui.small_button(label).clicked() {
            d.save_custom_sheet();
        }
    }
}

fn screen_sheet(ui: &mut egui::Ui, d: &mut ImposeDraft, kind: ImposeKind, unit: Unit) {
    heading(ui, tl!("Sheet size"));
    ui.horizontal(|ui| sheet_choice(ui, d, unit));
    saved_sheet_row(ui, d);
    ui.horizontal(|ui| {
        widgets::radio_value(ui, &mut d.orient, Orient::Tall, tl!("Tall"));
        widgets::radio_value(ui, &mut d.orient, Orient::Wide, tl!("Wide"));
        widgets::radio_value(ui, &mut d.orient, Orient::Best, tl!("Best fit (may use the sheet wide)"));
    });
    heading(ui, tl!("Layout"));
    egui::Grid::new("impose-grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label(tl!("Maximum columns"));
        count(ui, &mut d.max_cols);
        ui.end_row();
        ui.label(tl!("Maximum rows"));
        count(ui, &mut d.max_rows);
        ui.end_row();
        ui.label(tl!("Page scale (%)"));
        ui.add(egui::DragValue::new(&mut d.scale_pct).range(1.0..=10_000.0).speed(1.0).max_decimals(1));
        ui.end_row();
        if kind == ImposeKind::StepRepeat {
            ui.label(tl!("Cell size (mm, 0 = the page's own size)"));
            ui.horizontal(|ui| {
                let (mut w, mut h) = (d.cell.0 / MM, d.cell.1 / MM);
                ui.add(egui::DragValue::new(&mut w).range(0.0..=5000.0).speed(1.0).max_decimals(1));
                ui.label("×");
                ui.add(egui::DragValue::new(&mut h).range(0.0..=5000.0).speed(1.0).max_decimals(1));
                d.cell = (w * MM, h * MM);
            });
            ui.end_row();
            ui.label("");
            ui.add_enabled(d.cell.0 > 0.0 && d.cell.1 > 0.0, widgets::checkbox(&mut d.fit_cell, tl!("Scale each page to fill its cell")));
            ui.end_row();
        }
    });
    if kind == ImposeKind::StepRepeat {
        let auto = d.max_cols == 0 && d.max_rows == 0;
        ui.add_enabled(auto, widgets::checkbox(&mut d.rotate, tl!("Turn rows of pages to fit more copies (optional; risky for two-sided cutting)")));
        if !auto {
            ui.label(egui::RichText::new(tl!("Turning rows needs Any columns and rows.")).weak().small());
        }
        cut_section(ui, d);
    }
}

/// Sticker cut lines: where the line lies against the artwork, in the three ways a cutter job
/// is set up (on the picture's edge, a little outside it, or inside it).
fn cut_section(ui: &mut egui::Ui, d: &mut ImposeDraft) {
    heading(ui, tl!("Cutting line"));
    ui.add(widgets::checkbox(&mut d.cut, tl!("Add a cut line round each page's artwork (stickers)")));
    if !d.cut {
        return;
    }
    ui.horizontal(|ui| {
        for (label, mm) in [(tl!("On the edge"), 0.0), (tl!("1 mm outside"), 1.0), (tl!("1 mm inside"), -1.0)] {
            if ui.selectable_label((d.cut_offset / MM - mm).abs() < 1e-9, label).clicked() {
                d.cut_offset = mm * MM;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label(tl!("Distance from the artwork (mm; minus is inside)"));
        let mut mm = d.cut_offset / MM;
        ui.add(egui::DragValue::new(&mut mm).range(-100.0..=100.0).speed(0.1).max_decimals(2));
        d.cut_offset = mm * MM;
    });
    ui.add(widgets::checkbox(&mut d.cut_holes, tl!("Also cut round empty areas inside the artwork")));
    ui.label(egui::RichText::new(tl!("Measured on the sheet, after the page scale. The line is a spot colour on its own layer.")).weak().small());
    ui.add(widgets::checkbox(&mut d.cutter, tl!("For a plotter-cutter: registration marks, QR code and a PLT file")));
    if d.cutter {
        ui.horizontal(|ui| {
            ui.label(tl!("Job name (QR code and PLT file; empty: the document's name)"));
            ui.add(egui::TextEdit::singleline(&mut d.cutter_name).desired_width(140.0));
        });
        ui.horizontal(|ui| {
            ui.label(tl!("Marks from the sheet's edge (mm)"));
            let mut mm = d.cutter_inset / MM;
            ui.add(egui::DragValue::new(&mut mm).range(5.0..=100.0).speed(0.1).max_decimals(1));
            d.cutter_inset = mm * MM;
        });
        ui.label(egui::RichText::new(tl!("Keep the artwork and its cut line inside the marks: use a page margin of at least the distance above plus the cut offset. The PLT is saved after the PDF opens.")).weak().small());
    }
}

fn screen_booklet(ui: &mut egui::Ui, d: &mut ImposeDraft) {
    heading(ui, tl!("Binding"));
    widgets::radio_value(ui, &mut d.binding, 0, tl!("Saddle stitch: one folded signature"));
    widgets::radio_value(ui, &mut d.binding, 1, tl!("Perfect bound: signatures read one after another"));
    if d.binding == 1 {
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            ui.label(tl!("Pages per signature"));
            let mut n = d.signature as u32;
            if ui.add(egui::DragValue::new(&mut n).range(4..=128).speed(0.1)).changed() {
                d.signature = (n as usize).max(4) / 4 * 4;
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            ui.add(widgets::checkbox(&mut d.full_last, tl!("Pad the last signature to full size")));
        });
    }
    widgets::radio_value(ui, &mut d.binding, 2, tl!("Continuous: two pages a side, not folded"));
    ui.add_space(4.0);
    ui.add(widgets::checkbox(&mut d.rtl, tl!("Bound on the right (right-to-left)")));
}

fn screen_booklet_sheet(ui: &mut egui::Ui, d: &mut ImposeDraft, unit: Unit) {
    heading(ui, tl!("Sheet size"));
    widgets::radio_value(ui, &mut d.auto_sheet, true, tl!("Smallest sheet that holds two pages"));
    ui.horizontal(|ui| {
        if ui.add(widgets::radio(!d.auto_sheet, tl!("Sheet"))).clicked() {
            d.auto_sheet = false;
        }
        ui.add_enabled_ui(!d.auto_sheet, |ui| sheet_choice(ui, d, unit));
    });
    if !d.auto_sheet {
        saved_sheet_row(ui, d);
    }
    heading(ui, tl!("Pages"));
    widgets::radio_value(ui, &mut d.scale, true, tl!("Scale pages to fill their half of the sheet"));
    widgets::radio_value(ui, &mut d.scale, false, tl!("Do not scale pages (100% only)"));
    widgets::radio_value(ui, &mut d.spine, false, tl!("Centre each page in its half"));
    widgets::radio_value(ui, &mut d.spine, true, tl!("Pull pages to the spine"));
    ui.horizontal(|ui| {
        ui.label(tl!("Space at edge of sheet"));
        length(ui, &mut d.edge, unit, 0.0);
    });
    if d.spacing == Spacing::None {
        d.spacing = Spacing::Simple;
    }
    heading(ui, tl!("Copies"));
    ui.add(widgets::checkbox(&mut d.two_up, tl!("Two booklets on each press sheet (the same booklet twice, to cut apart)")));
    if d.two_up {
        ui.label(
            egui::RichText::new(tl!("Each booklet sheet is the smallest that holds two pages; the sheet chosen above is not used.")).weak().small(),
        );
    }
    ui.add_enabled_ui(d.two_up, |ui| {
        ui.horizontal(|ui| {
            ui.label(tl!("Press sheet"));
            craft_ui::ComboBox::from_id_salt("impose-big-sheet").selected_text(PRESETS.get(d.big_preset).map_or("", |p| p.0)).show_ui(ui, |ui| {
                for (i, p) in PRESETS.iter().enumerate() {
                    ui.selectable_value(&mut d.big_preset, i, p.0);
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label(tl!("Margin"));
            length(ui, &mut d.big_margin, unit, 0.0);
            ui.label(tl!("Gap"));
            length(ui, &mut d.big_gap, unit, 0.0);
        });
        ui.add(widgets::checkbox(&mut d.big_marks, tl!("Registration marks around each booklet sheet")));
    });
    if d.binding != 2 {
        ui.horizontal(|ui| {
            ui.label(tl!("Creep per sheet"));
            length(ui, &mut d.creep, unit, 0.0);
        });
        ui.label(egui::RichText::new(tl!("Inner sheets move this much more towards the spine for each sheet outside them.")).weak().small());
    }
}

/// The summary lines and a small picture of the first sheet side.
fn summary_ui(ui: &mut egui::Ui, s: &Result<Summary, String>, unit: Unit, t: &Tokens) {
    let (r, _) = ui.allocate_exact_size(vec2(200.0, 200.0), egui::Sense::hover());
    match s {
        Err(e) => {
            ui.painter().rect_stroke(r.shrink(20.0), CornerRadius::ZERO, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
            ui.label(egui::RichText::new(e).color(Color32::from_rgb(0xc0, 0x39, 0x2b)));
        }
        Ok(s) => {
            let (w, h) = (s.sheet.0.max(1.0), s.sheet.1.max(1.0));
            let k = (190.0 / w.max(h)) as f32;
            let sheet = Rect::from_center_size(r.center(), vec2(w as f32 * k, h as f32 * k));
            let p = ui.painter();
            p.rect_filled(sheet, CornerRadius::ZERO, Color32::WHITE);
            p.rect_stroke(sheet, CornerRadius::ZERO, Stroke::new(1.0, t.border), egui::StrokeKind::Outside);
            let to = |x: f64, y: f64| pos2(sheet.left() + x as f32 * k, sheet.bottom() - y as f32 * k);
            if let Some(first) = &s.first {
                for pl in &first.placed {
                    let f = footprint(pl.matrix.0, pl.clip);
                    let cell = Rect::from_two_pos(to(f[0], f[1]), to(f[2], f[3]));
                    p.rect_filled(cell, CornerRadius::ZERO, t.accent.gamma_multiply(0.18));
                    p.rect_stroke(cell, CornerRadius::ZERO, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
                    p.text(cell.center(), egui::Align2::CENTER_CENTER, (pl.page + 1).to_string(), theme::regular(10.0), t.text_faint);
                }
                for l in &first.lines {
                    p.line_segment([to(l[0], l[1]), to(l[2], l[3])], Stroke::new(0.8, Color32::BLACK));
                }
            }
            egui::Grid::new("impose-summary").num_columns(2).spacing([10.0, 2.0]).show(ui, |ui| {
                ui.label(tl!("Sheet"));
                ui.label(unit.size(s.sheet.0, s.sheet.1));
                ui.end_row();
                ui.label(tl!("Layout"));
                ui.label(&s.layout);
                ui.end_row();
                ui.label(tl!("Pages per sheet"));
                ui.label(s.per_sheet.to_string());
                ui.end_row();
                ui.label(tl!("Sheet sides"));
                ui.label(s.sides.to_string());
                ui.end_row();
                ui.label(tl!("Total pages placed"));
                ui.label(s.placed.to_string());
                ui.end_row();
            });
        }
    }
}

/// Draw the wizard; returns (finish, cancel).
pub(crate) fn body(ui: &mut egui::Ui, app: &mut PdfCraftApp, t: &Tokens, kind: ImposeKind) -> (bool, bool) {
    let Some((_, id)) = app.active_ids() else { return (false, true) };
    let Some(doc) = app.session.get(id) else { return (false, true) };
    let sizes: Vec<(f64, f64)> = doc.info.pages.iter().map(|p| (f64::from(p.width), f64::from(p.height))).collect();
    let unit = app.units;
    let d = &mut app.impose_draft;
    let last = kind.screens() - 1;
    d.screen = d.screen.min(last);
    ui.label(egui::RichText::new(tl!(kind.title())).font(theme::semibold(18.0)));
    ui.label(
        egui::RichText::new(crate::i18n::fmt(tl!("Step {n} of {of}"), &[("n", &(d.screen + 1).to_string()), ("of", &(last + 1).to_string())])).weak(),
    );
    ui.add_space(4.0);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(440.0);
            match (kind, d.screen) {
                (ImposeKind::Booklet, 0) => screen_booklet(ui, d),
                (ImposeKind::Booklet, _) => screen_booklet_sheet(ui, d, unit),
                (_, 0) => screen_pages(ui, d, kind, unit),
                (_, 1) => screen_marks(ui, d, kind, unit),
                _ => screen_sheet(ui, d, kind, unit),
            }
        });
        ui.add_space(12.0);
        ui.vertical(|ui| {
            let s = d.summary(kind, &sizes);
            summary_ui(ui, &s, unit, t);
            if s.is_err() && d.too_big(kind, &sizes) {
                ui.add_space(6.0);
                ui.set_max_width(200.0);
                if d.screen == last {
                    match d.fit_scale_pct(kind, &sizes) {
                        Some(pct) => {
                            ui.label(egui::RichText::new(tl!("The pages are bigger than the sheet. Shrink them, or choose a bigger sheet.")).small());
                            let label = crate::i18n::fmt(tl!("Shrink to fit the sheet ({pct} %)"), &[("pct", &format!("{pct}"))]);
                            if ui.button(label).clicked() {
                                d.scale_pct = pct;
                            }
                            ui.label(egui::RichText::new(tl!("Or type your own Page scale (%).")).weak().small());
                        }
                        None => {
                            ui.label(
                                egui::RichText::new(tl!(
                                    "The pages do not fit even when shrunk: the margins leave no room. Choose a bigger sheet or smaller margins."
                                ))
                                .small(),
                            );
                        }
                    }
                } else {
                    ui.label(
                        egui::RichText::new(tl!(
                            "The pages are bigger than the sheet so far. On the last step you choose the sheet and can shrink the pages to fit it."
                        ))
                        .weak()
                        .small(),
                    );
                }
            }
            if let Some((now, turned)) = d.turn_hint(kind, &sizes) {
                ui.add_space(6.0);
                ui.set_max_width(200.0);
                ui.label(
                    egui::RichText::new(crate::i18n::fmt(
                        tl!("Turning rows would fit {turned} copies per sheet instead of {now}. Careful when cutting, especially two-sided."),
                        &[("turned", &turned.to_string()), ("now", &now.to_string())],
                    ))
                    .small(),
                );
                if ui.button(tl!("Try turning rows")).clicked() {
                    d.rotate = true;
                }
            }
        });
    });
    ui.add_space(12.0);
    if d.screen == last {
        ui.add(widgets::checkbox(&mut d.outline_text, tl!("Outline all text (opens without its fonts)")));
        ui.add_space(6.0);
    }
    let (mut finish, mut cancel) = (false, false);
    let ok = d.summary(kind, &sizes).is_ok();
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if d.screen == last {
            if ui.add_enabled_ui(ok, |ui| widgets::pill_button(ui, tl!("Finish"), true)).inner.clicked() {
                finish = true;
            }
        } else if widgets::pill_button(ui, tl!("Next"), true).clicked() {
            d.screen += 1;
        }
        if d.screen > 0 && widgets::pill_button(ui, tl!("Back"), false).clicked() {
            d.screen -= 1;
        }
        if widgets::pill_button(ui, tl!("Cancel"), false).clicked() {
            cancel = true;
        }
    });
    (finish, cancel)
}

/// Make the imposed document and open it in a new tab.
pub(crate) fn finish(app: &mut PdfCraftApp, kind: ImposeKind) {
    let Some((_, id)) = app.active_ids() else { return };
    let Some(doc) = app.session.get(id) else { return };
    let sizes: Vec<(f64, f64)> = doc.info.pages.iter().map(|p| (f64::from(p.width), f64::from(p.height))).collect();
    let stem = doc.name.strip_suffix(".pdf").or_else(|| doc.name.strip_suffix(".PDF")).unwrap_or(&doc.name).to_owned();
    let content = pdfcraft_engine::print::Content::DocumentAndMarkups;
    let mut plts: Vec<pdfcraft_engine::impose::CutterFile> = Vec::new();
    let made = match kind {
        ImposeKind::Booklet => match app.impose_draft.two_up_spec() {
            Some(two) => app.session.booklet_two_up_pdf(id, &app.impose_draft.booklet_spec(), &two, content).map_err(|e| e.to_string()),
            None => app.session.booklet_pdf(id, &app.impose_draft.booklet_spec(), content).map_err(|e| e.to_string()),
        },
        _ => match app.impose_draft.layout(kind, &sizes) {
            Ok((spec, _)) => match app.impose_draft.cut_spec(kind) {
                Some(cut) => {
                    let cutter = app.impose_draft.cutter_spec(kind, &stem);
                    app.session.impose_cut_job(id, &spec, &cut, cutter.as_ref(), content).map_err(|e| e.to_string()).map(|job| {
                        plts = job.files;
                        job.pdf
                    })
                }
                None => app.session.impose_pdf(id, &spec, content).map_err(|e| e.to_string()),
            },
            Err(e) => Err(e),
        },
    };
    let made = made.and_then(|bytes| crate::outline_ui::apply(app.impose_draft.outline_text, bytes));
    match made {
        Ok((bytes, said)) => {
            let two = kind == ImposeKind::Booklet && app.impose_draft.two_up;
            let name = format!("{stem}{}{}.pdf", kind.suffix(), if two { "_2UP" } else { "" });
            match app.open_bytes(&name, None, bytes) {
                Ok(()) => {
                    app.impose_draft.screen = 0;
                    if let Some(said) = said {
                        app.notify(said);
                    }
                    if !plts.is_empty() {
                        app.save_cutter_files(plts);
                    }
                }
                Err(e) => app.notify_error(e),
            }
        }
        Err(e) => app.notify_error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A5: (f64, f64) = (148.0 * MM, 210.0 * MM);

    #[test]
    fn best_fit_picks_the_orientation_that_places_more() {
        let mut d = ImposeDraft { spacing: Spacing::None, marks: false, rotate: false, orient: Orient::Best, ..Default::default() };
        d.preset = 3; // A3 holds 2 x 2 A5 tall, 2 x 1 wide.
        let s = d.summary(ImposeKind::StepRepeat, &[A5]).unwrap();
        assert_eq!((s.cols, s.rows, s.per_sheet), (2, 2, 4));
        // Business cards 90 x 55 on A4: tall 2 x 5 = 10, wide 3 x 3 = 9; best fit takes tall.
        let card = (90.0 * MM, 55.0 * MM);
        d.preset = 4;
        let best = d.summary(ImposeKind::StepRepeat, &[card]).unwrap();
        d.orient = Orient::Wide;
        let wide = d.summary(ImposeKind::StepRepeat, &[card]).unwrap();
        assert_eq!(wide.per_sheet, 9);
        assert_eq!(best.per_sheet, 10);
        assert!(best.sheet.0 < best.sheet.1, "tall sheet chosen");
    }

    #[test]
    fn plotter_cutter_output_needs_cut_lines_and_defaults_its_name_to_the_documents() {
        let mut d = ImposeDraft { cutter: true, ..Default::default() };
        assert!(d.cutter_spec(ImposeKind::StepRepeat, "labels").is_none(), "marks are made of cut lines");
        d.cut = true;
        let spec = d.cutter_spec(ImposeKind::StepRepeat, "labels").expect("spec");
        assert_eq!(spec.name, "labels");
        assert!((spec.layout.inset_mm - 10.0).abs() < 1e-9);
        d.cutter_name = "271739".into();
        assert_eq!(d.cutter_spec(ImposeKind::StepRepeat, "labels").map(|s| s.name).as_deref(), Some("271739"));
        assert!(d.cutter_spec(ImposeKind::Booklet, "labels").is_none(), "only step & repeat has cut lines");
        d.cutter = false;
        assert!(d.cutter_spec(ImposeKind::StepRepeat, "labels").is_none());
    }

    #[test]
    fn page_scale_changes_how_many_fit() {
        let mut d = ImposeDraft { spacing: Spacing::None, marks: false, orient: Orient::Tall, preset: 3, ..Default::default() };
        let full = d.summary(ImposeKind::StepRepeat, &[A5]).unwrap();
        d.scale_pct = 50.0;
        let half = d.summary(ImposeKind::StepRepeat, &[A5]).unwrap();
        assert!(half.per_sheet >= full.per_sheet * 4, "{} against {}", half.per_sheet, full.per_sheet);
        d.scale_pct = 0.0;
        assert!(d.summary(ImposeKind::StepRepeat, &[A5]).is_err(), "no page is scaled to nothing");
    }

    #[test]
    fn the_cut_line_is_only_for_step_and_repeat_and_only_when_asked() {
        let mut d = ImposeDraft::default();
        assert_eq!(d.cut_spec(ImposeKind::StepRepeat), None, "off by default");
        d.cut = true;
        d.cut_offset = 1.0 * MM;
        let spec = d.cut_spec(ImposeKind::StepRepeat).expect("on");
        assert_eq!((spec.offset, spec.holes), (1.0 * MM, Holes::Fill));
        d.cut_holes = true;
        assert_eq!(d.cut_spec(ImposeKind::StepRepeat).map(|c| c.holes), Some(Holes::Keep));
        assert_eq!(d.cut_spec(ImposeKind::NUp), None, "n-up and booklets cut nothing");
        assert_eq!(d.cut_spec(ImposeKind::Booklet), None);
    }

    #[test]
    fn a_fixed_cell_fits_pages_of_any_shape() {
        // A5 pages into 100 x 100 mm cells on SRA3: as many as the cells allow, and with
        // fit-to-cell the page is drawn at the size of the cell, not its own.
        let mut d = ImposeDraft { spacing: Spacing::None, marks: false, orient: Orient::Tall, preset: 3, ..Default::default() };
        d.cell = (100.0 * MM, 100.0 * MM);
        let fixed = d.summary(ImposeKind::StepRepeat, &[A5]).unwrap();
        let (_, sheets) = d.layout(ImposeKind::StepRepeat, &[A5]).unwrap();
        let pl = &sheets[0].placed[0];
        assert!((pl.matrix.0[0] - 1.0).abs() < 1e-9, "without fit the page keeps its size");
        d.fit_cell = true;
        let (_, fitted) = d.layout(ImposeKind::StepRepeat, &[A5]).unwrap();
        let m = fitted[0].placed[0].matrix.0;
        // A5 is 148 x 210 mm: the long side goes into 100 mm.
        assert!((m[0] - 100.0 / 210.0).abs() < 1e-6, "scaled by {}", m[0]);
        assert_eq!(d.summary(ImposeKind::StepRepeat, &[A5]).unwrap().per_sheet, fixed.per_sheet);
    }

    #[test]
    fn maximum_columns_and_rows_cap_but_never_add() {
        let mut d = ImposeDraft { spacing: Spacing::None, marks: false, orient: Orient::Tall, preset: 3, ..Default::default() };
        d.max_cols = 1;
        let s = d.summary(ImposeKind::StepRepeat, &[A5]).unwrap();
        assert_eq!((s.cols, s.rows), (1, 2));
        d.max_cols = 9;
        d.max_rows = 9;
        let s = d.summary(ImposeKind::StepRepeat, &[A5]).unwrap();
        assert_eq!((s.cols, s.rows), (2, 2), "a maximum larger than fits is not a minimum");
    }

    #[test]
    fn n_up_counts_sheets_and_cut_stack_needs_columns_for_its_copies() {
        let mut d = ImposeDraft { spacing: Spacing::None, marks: false, orient: Orient::Tall, preset: 3, ..Default::default() };
        let s = d.summary(ImposeKind::NUp, &[A5; 10]).unwrap();
        assert_eq!((s.per_sheet, s.sides, s.placed), (4, 3, 10));
        d.stack_copies = 3;
        d.max_cols = 2;
        assert!(d.summary(ImposeKind::NUp, &[A5; 10]).is_err(), "2 columns can't hold 3 copies of the block");
    }

    #[test]
    fn booklets_pad_to_four_and_marks_draw_on_step_and_repeat() {
        let d = ImposeDraft { auto_sheet: true, ..Default::default() };
        let s = d.summary(ImposeKind::Booklet, &[A5; 6]).unwrap();
        assert_eq!(s.sides, 4, "6 pages saddle-stitched: 8 pages on 2 sheets, 4 sides");
        let d = ImposeDraft { orient: Orient::Tall, preset: 3, ..Default::default() };
        let s = d.summary(ImposeKind::StepRepeat, &[A5]).unwrap();
        assert!(s.first.as_ref().is_some_and(|f| !f.lines.is_empty()), "crop marks are on by default");
    }

    #[test]
    fn turned_rows_are_counted_row_by_row() {
        // Business cards on A3+ wide: straight rows and then a row turned a quarter turn, which
        // has more columns; one "cols × rows" would be wrong.
        let card = (90.0 * MM, 55.0 * MM);
        let d = ImposeDraft { orient: Orient::Wide, rotate: true, ..Default::default() };
        let s = d.summary(ImposeKind::StepRepeat, &[card]).unwrap();
        assert_eq!(s.layout, "5 × 4 + 8 × 1");
        assert_eq!(s.per_sheet, 28);
        let d = ImposeDraft { rotate: false, orient: Orient::Wide, ..Default::default() };
        assert_eq!(d.summary(ImposeKind::StepRepeat, &[card]).unwrap().layout, "5 × 5");
    }

    #[test]
    fn turning_rows_is_suggested_only_when_it_fits_more_and_never_done_unasked() {
        let card = (90.0 * MM, 55.0 * MM);
        let d = ImposeDraft { orient: Orient::Wide, ..Default::default() };
        let (now, turned) = d.turn_hint(ImposeKind::StepRepeat, &[card]).expect("business cards gain from turned rows");
        assert!(turned > now);
        assert_eq!(d.summary(ImposeKind::StepRepeat, &[card]).unwrap().per_sheet, now, "the layout itself stays unturned");
        // Already turned, a fixed cell, fixed columns, or another kind: no suggestion.
        assert!(ImposeDraft { rotate: true, ..d.clone() }.turn_hint(ImposeKind::StepRepeat, &[card]).is_none());
        assert!(ImposeDraft { cell: (90.0 * MM, 55.0 * MM), ..d.clone() }.turn_hint(ImposeKind::StepRepeat, &[card]).is_none());
        assert!(ImposeDraft { max_cols: 3, ..d.clone() }.turn_hint(ImposeKind::StepRepeat, &[card]).is_none());
        assert!(d.turn_hint(ImposeKind::NUp, &[card]).is_none());
    }

    #[test]
    fn a_fresh_wizard_keeps_the_sheet_tall_and_turns_no_rows() {
        let d = ImposeDraft::default();
        assert_eq!(d.orient, Orient::Tall);
        assert!(!d.rotate);
        let card = (90.0 * MM, 55.0 * MM);
        let s = d.summary(ImposeKind::StepRepeat, &[card]).unwrap();
        assert!(s.sheet.0 < s.sheet.1, "tall sheet");
        assert!(!s.layout.contains('+'), "no turned rows: {}", s.layout);
    }

    #[test]
    fn a_page_too_big_for_the_sheet_says_so() {
        let d = ImposeDraft { preset: 4, ..Default::default() };
        assert!(d.summary(ImposeKind::StepRepeat, &[(600.0 * MM, 900.0 * MM)]).is_err());
    }

    #[test]
    fn two_booklets_per_sheet_summarise_the_press_sheet_and_refuse_a_sheet_too_small() {
        // 8 A5 pages: 4 booklet sides of 296 x 210 mm; two of them stack on SRA3 portrait.
        // No space at the edge of the booklet sheet (5 mm each side would not leave room for 8 mm margins on SRA3).
        let mut d = ImposeDraft { two_up: true, big_preset: 2, spacing: Spacing::None, ..Default::default() };
        let s = d.summary(ImposeKind::Booklet, &[A5; 8]).unwrap();
        assert_eq!((s.cols, s.rows, s.per_sheet, s.sides), (1, 2, 2, 4));
        assert!(s.sheet.0 < s.sheet.1, "the press sheet stays portrait: {:?}", s.sheet);
        // A4 cannot hold two A5 spreads at all; neither can SRA3 once the booklet sheet keeps 5 mm at its edge.
        d.big_preset = 4;
        assert!(d.summary(ImposeKind::Booklet, &[A5; 8]).is_err());
        d.big_preset = 2;
        d.spacing = Spacing::Simple;
        assert!(d.summary(ImposeKind::Booklet, &[A5; 8]).is_err());
        d.spacing = Spacing::None;
        // Off, the booklet is the booklet it was.
        d.two_up = false;
        assert_eq!(d.summary(ImposeKind::Booklet, &[A5; 8]).unwrap().per_sheet, 2);
        assert!(d.two_up_spec().is_none());
    }
    #[test]
    fn a_custom_sheet_is_kept_once_and_chosen_again_from_the_list() {
        let mut d = ImposeDraft { preset: PRESETS.len(), custom: (500.0 * MM, 330.0 * MM), ..Default::default() };
        assert!(d.can_save_sheet());
        assert!(d.save_custom_sheet());
        // Kept tall, as the sheet is always taken.
        assert_eq!(d.saved_sheets.len(), 1);
        assert!((d.saved_sheets[0].0 - 330.0 * MM).abs() < 1e-9 && (d.saved_sheets[0].1 - 500.0 * MM).abs() < 1e-9);
        assert_eq!(sheet_label(d.saved_sheets[0]), "33 × 50 cm");
        // The same size, even typed the other way round, is not kept twice.
        assert_eq!(d.saved_index(), Some(0));
        assert!(!d.can_save_sheet() && !d.save_custom_sheet());
        assert_eq!(d.saved_sheets.len(), 1);
        // Another size is picked from the list and uses it.
        d.preset = 0;
        d.use_saved_sheet(0);
        assert_eq!(d.preset, PRESETS.len());
        assert_eq!(d.portrait(), d.saved_sheets[0]);
        // Forgetting it leaves the sheet in use alone.
        d.forget_saved_sheet(0);
        assert!(d.saved_sheets.is_empty() && d.portrait() == (330.0 * MM, 500.0 * MM));
        // Out of range does nothing.
        d.forget_saved_sheet(7);
        d.use_saved_sheet(7);
        assert_eq!(d.preset, PRESETS.len());
    }

    #[test]
    fn saved_sheets_stop_at_the_limit_and_refuse_nonsense() {
        let mut d = ImposeDraft { preset: PRESETS.len(), ..Default::default() };
        for i in 0..MAX_SAVED_SHEETS + 5 {
            d.custom = ((100.0 + i as f64) * MM, 400.0 * MM);
            assert!(d.save_custom_sheet());
        }
        assert_eq!(d.saved_sheets.len(), MAX_SAVED_SHEETS);
        // The oldest went.
        assert!((d.saved_sheets[0].0 - 105.0 * MM).abs() < 1e-6);
        for bad in [(0.0, 300.0), (f64::NAN, 300.0), (300.0, f64::INFINITY), (-5.0, 300.0), (1.0e9, 300.0)] {
            d.custom = bad;
            assert!(!d.can_save_sheet() && !d.save_custom_sheet(), "{bad:?}");
        }
    }

    #[test]
    fn saved_sheets_survive_settings_and_garbage_is_dropped() {
        let sheets = vec![(330.0 * MM, 500.0 * MM), (400.0 * MM, 600.0 * MM)];
        assert_eq!(sheets_from_settings(&sheets_to_settings(&sheets)).len(), 2);
        let back = sheets_from_settings(&sheets_to_settings(&sheets));
        assert!(back.iter().zip(&sheets).all(|(a, b)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6));
        let v = serde_json::json!([5, "x", [1], [null, 2], [-1, 300], [0, 0], [1.0e12, 300], [500, 330], [330, 500], [210, 297]]);
        let got = sheets_from_settings(&v);
        // 500 × 330 and 330 × 500 are one size; the rest that is sound is the A4.
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got.iter().all(|s| s.0 <= s.1));
        assert!(sheets_from_settings(&serde_json::json!("nope")).is_empty());
        assert!(sheets_from_settings(&serde_json::Value::Null).is_empty());
    }

    #[test]
    fn pages_bigger_than_the_sheet_can_be_shrunk_to_just_fit() {
        // The 40.6 cm square page with bleed on the 32 × 48 cm sheet: too big as it is.
        let sq = [(1150.87, 1150.87)];
        let mut d = ImposeDraft::default();
        assert!(d.summary(ImposeKind::StepRepeat, &sq).is_err() && d.too_big(ImposeKind::StepRepeat, &sq));
        let pct = d.fit_scale_pct(ImposeKind::StepRepeat, &sq).expect("a scale fits");
        assert!(pct > 50.0 && pct < 100.0, "{pct}");
        d.scale_pct = pct;
        assert!(d.summary(ImposeKind::StepRepeat, &sq).is_ok(), "fits at {pct} %");
        // The largest such tenth: one tenth more does not fit.
        d.scale_pct = pct + 0.1;
        assert!(d.summary(ImposeKind::StepRepeat, &sq).is_err(), "{} % is already too big", pct + 0.1);
        // Fitting pages ask nothing; a sheet with no room left offers no scale; a booklet has its own scaling.
        d.scale_pct = 100.0;
        assert_eq!(d.fit_scale_pct(ImposeKind::StepRepeat, &[(100.0, 100.0)]), None);
        let no_room = ImposeDraft { edge: 200.0 * MM, ..Default::default() };
        assert!(no_room.too_big(ImposeKind::StepRepeat, &sq));
        assert_eq!(no_room.fit_scale_pct(ImposeKind::StepRepeat, &sq), None);
        assert!(!d.too_big(ImposeKind::Booklet, &sq));
        // Pages of different shapes: the biggest decides.
        let mixed = [(100.0, 100.0), (1150.87, 1150.87), (300.0, 1400.0)];
        let p2 = d.fit_scale_pct(ImposeKind::NUp, &mixed).expect("fits");
        d.scale_pct = p2;
        assert!(d.summary(ImposeKind::NUp, &mixed).is_ok());
    }
}
