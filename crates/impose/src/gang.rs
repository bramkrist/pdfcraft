//! Gang sheet: different jobs, each in its own quantity, on as few press sheets as a shelf
//! packing gives. Pages are laid in rows, tallest first, so every row is cut off with one
//! straight cut and then cut into pieces.

use pdfcraft_print::Sheet;

use crate::{EPS, ImposeError, Rect, StepRepeat, Turn, build_turned, check_sheet_count, non_negative, positive};

/// Most pieces one gang job may ask for.
pub const MAX_GANG_PIECES: usize = 20_000;

/// A gang job.
#[derive(Clone, Debug, PartialEq)]
pub struct Gang {
    /// The sheet, its margins, the gutter, the bleed inside each page and the marks. The grid,
    /// fill, duplex and scale settings are not used.
    pub layout: StepRepeat,
    /// Copies wanted of each page, in page order (0 leaves a page out).
    pub quantities: Vec<usize>,
    /// Turn tall pieces a quarter turn so that rows are low and hold more.
    pub rotate: bool,
    /// The sheet is a roll: its height is the longest piece of it that may be cut off, and
    /// each output sheet is only as long as what is on it.
    pub roll: bool,
}

struct Piece {
    page: usize,
    size: (f64, f64),
    turned: bool,
    /// Footprint on the sheet (after turning).
    w: f64,
    h: f64,
}

struct Shelf {
    sheet: usize,
    height: f64,
    /// Distance from the top of the usable area.
    top: f64,
    used: f64,
    pieces: Vec<(usize, f64)>,
}

/// One-sided press sheets holding every piece.
pub fn gang(sizes: &[(f64, f64)], spec: &Gang) -> Result<Vec<Sheet>, ImposeError> {
    if sizes.is_empty() {
        return Err(ImposeError::NoPages);
    }
    let layout = &spec.layout;
    let (sw, sh) = layout.sheet;
    positive(sw, "sheet width")?;
    positive(sh, "sheet height")?;
    let m = layout.margins;
    for v in [m.left, m.bottom, m.right, m.top, layout.gutter.0, layout.gutter.1, layout.bleed] {
        non_negative(v, "margin, gutter or bleed")?;
    }
    let (uw, uh) = (sw - m.left - m.right, sh - m.top - m.bottom);
    if !(uw > EPS && uh > EPS) {
        return Err(ImposeError::Invalid("margins", "smaller than the sheet"));
    }
    if layout.duplex.is_some() {
        return Err(ImposeError::Invalid("gang sheet", "one-sided"));
    }
    if spec.quantities.len() > sizes.len() {
        return Err(ImposeError::Invalid("quantities", "no more than the pages"));
    }
    let total = spec.quantities.iter().try_fold(0usize, |a, &b| a.checked_add(b)).filter(|&n| n <= MAX_GANG_PIECES);
    let total = total.ok_or(ImposeError::TooLarge("more pieces than are supported"))?;
    if total == 0 {
        return Err(ImposeError::Invalid("quantities", "at least one copy"));
    }

    let mut pieces = Vec::with_capacity(total);
    for (page, (&size, &count)) in sizes.iter().zip(&spec.quantities).enumerate() {
        if count == 0 {
            continue;
        }
        let (w, h) = size;
        positive(w, "page width")?;
        positive(h, "page height")?;
        let fits = |a: f64, b: f64| a <= uw + EPS && b <= uh + EPS;
        // Upright unless turning is allowed and makes the piece lower, or it only fits turned.
        let turned = if spec.rotate && h > w && fits(h, w) { true } else { !fits(w, h) && spec.rotate && fits(h, w) };
        let (fw, fh) = if turned { (h, w) } else { (w, h) };
        if !fits(fw, fh) {
            return Err(ImposeError::OffSheet { page: page.saturating_add(1) });
        }
        pieces.extend((0..count).map(|_| Piece { page, size, turned, w: fw, h: fh }));
    }
    pieces.sort_by(|a, b| b.h.total_cmp(&a.h).then(b.w.total_cmp(&a.w)).then(a.page.cmp(&b.page)));

    let (gx, gy) = layout.gutter;
    let mut shelves: Vec<Shelf> = Vec::new();
    // Height taken on each sheet.
    let mut filled: Vec<f64> = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        if let Some(s) = shelves.iter_mut().find(|s| p.h <= s.height + EPS && s.used + gx + p.w <= uw + EPS) {
            s.pieces.push((i, s.used + gx));
            s.used += gx + p.w;
            continue;
        }
        let sheet = filled.iter().position(|&f| f + gy + p.h <= uh + EPS).unwrap_or(filled.len());
        check_sheet_count(sheet.saturating_add(1))?;
        let top = match filled.get_mut(sheet) {
            Some(f) => {
                let top = *f + gy;
                *f = top + p.h;
                top
            }
            None => {
                filled.push(p.h);
                0.0
            }
        };
        shelves.push(Shelf { sheet, height: p.h, top, used: p.w, pieces: vec![(i, 0.0)] });
    }

    let mut out = Vec::with_capacity(filled.len());
    for (sheet, &height) in filled.iter().enumerate() {
        let on_sheet = || shelves.iter().filter(move |s| s.sheet == sheet);
        // The block of rows is centred on the sheet's usable area; a roll is cut to it.
        let width = on_sheet().map(|s| s.used).fold(0.0, f64::max);
        let mut layout = layout.clone();
        if spec.roll {
            layout.sheet.1 = height + m.top + m.bottom;
        }
        let slack = if spec.roll { 0.0 } else { (uh - height) / 2.0 };
        let (left, top) = (m.left + (uw - width) / 2.0, layout.sheet.1 - m.top - slack);
        let (mut cells, mut slots, mut turns): (Vec<Rect>, Vec<_>, Vec<_>) = Default::default();
        for s in on_sheet() {
            for &(i, x) in &s.pieces {
                let Some(p) = pieces.get(i) else { continue };
                let (x0, y1) = (left + x, top - s.top);
                cells.push([x0, y1 - p.h, x0 + p.w, y1]);
                slots.push(Some((p.page, p.size)));
                turns.push(if p.turned { Turn::Ccw } else { Turn::None });
            }
        }
        out.push(build_turned(&layout, &cells, &slots, &turns));
    }
    Ok(out)
}

#[cfg(test)]
#[path = "gang_tests.rs"]
mod tests;
