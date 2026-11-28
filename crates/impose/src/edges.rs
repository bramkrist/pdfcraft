//! Thin white strips along the edge of a page: the gap a background image leaves when it stops a
//! hair short of the page, or a hairline an export left near the edge.
//!
//! The detector works on a rendering of the page (the caller makes it, like the cut trace does),
//! so it sees what the press would print and not how the file was built. It looks for *runs of
//! lines* (columns along the left and right edges, rows along the top and bottom) that are white
//! along (nearly) the whole length of the side, narrow enough to be a defect and not a designed
//! margin, and that the artwork continues past.
//!
//! What it does not do: judge colour. A gap that is not white (a strip of the wrong colour) is
//! not found; a deliberate thin white border is, and is only reported unless the caller asks to
//! fix it.

use crate::bleed::Side;

/// A strip that is not artwork, measured from the page edge it lies along.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Defect {
    pub side: Side,
    /// Distance from the page edge to the strip's near side, in points (0 = it touches the edge).
    pub from: f64,
    /// Distance from the page edge to the strip's far side, in points.
    pub to: f64,
}

impl Defect {
    /// The strip's width, in points.
    #[must_use]
    pub fn width(&self) -> f64 {
        self.to - self.from
    }

    /// Whether the strip starts at the page edge.
    #[must_use]
    pub fn touches_edge(&self) -> bool {
        self.from <= 0.0
    }
}

/// A page as pixels. `rgba` is row-major, top row first; `size` is the page in points.
#[derive(Clone, Copy, Debug)]
pub struct EdgeRaster<'a> {
    pub width: usize,
    pub height: usize,
    pub rgba: &'a [u8],
    /// Whether the colour channels are straight (not multiplied by alpha). Pages rendered on
    /// paper are opaque, where the two are the same.
    pub straight: bool,
    pub size: (f64, f64),
}

/// What counts as a defect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeParams {
    /// How far in from each edge to look, in millimetres.
    pub zone_mm: f64,
    /// The widest strip that is a defect, in millimetres. Wider white is a design.
    pub max_mm: f64,
}

impl Default for EdgeParams {
    fn default() -> Self {
        EdgeParams { zone_mm: 10.0, max_mm: 1.0 }
    }
}

/// A line is white when this share of its pixels is.
const WHITE_SHARE: f64 = 0.97;
/// A pixel is white when every channel is at least this.
const WHITE_LEVEL: u8 = 245;
/// A line beside a white run belongs to the gap when this share of it is white (a ragged edge) ...
const RAGGED_SHARE: f64 = 0.25;
/// ... and at most this many lines on each side are taken that way.
const RAGGED_LINES: usize = 3;
/// Most defects kept per side.
const MAX_PER_SIDE: usize = 8;
/// Largest raster looked at, in pixels (a guard against a caller that hands in something huge).
const MAX_PIXELS: usize = 1 << 28;
const PT_PER_MM: f64 = 72.0 / 25.4;

/// The thin white strips along the four edges of the page, nearest the edge first on each side.
///
/// Total: a raster that does not match its size, a page without a size and a zone that does not
/// fit give none.
#[must_use]
pub fn find_edge_defects(r: &EdgeRaster<'_>, p: &EdgeParams) -> Vec<Defect> {
    let ok = r.width >= 2
        && r.height >= 2
        && r.width.checked_mul(r.height).is_some_and(|n| n <= MAX_PIXELS && n.checked_mul(4) == Some(r.rgba.len()))
        && r.size.0.is_finite()
        && r.size.1.is_finite()
        && r.size.0 > 0.0
        && r.size.1 > 0.0
        && p.zone_mm.is_finite()
        && p.max_mm.is_finite()
        && p.zone_mm > 0.0
        && p.max_mm > 0.0;
    if !ok {
        return Vec::new();
    }
    let mut out = Vec::new();
    for side in [Side::Left, Side::Bottom, Side::Right, Side::Top] {
        out.extend(side_defects(r, p, side));
    }
    out
}

fn is_white(r: &EdgeRaster<'_>, x: usize, y: usize) -> bool {
    let Some(px) = r.rgba.get((y * r.width + x) * 4..(y * r.width + x) * 4 + 4) else {
        return false;
    };
    let a = u32::from(px[3]);
    px[..3].iter().all(|&c| {
        let c = u32::from(c);
        // Onto white paper.
        let over = if r.straight { (c * a + 127) / 255 + (255 - a) } else { c + (255 - a) };
        over >= u32::from(WHITE_LEVEL)
    })
}

fn side_defects(r: &EdgeRaster<'_>, p: &EdgeParams, side: Side) -> Vec<Defect> {
    // Lines run along the side; `depth` is how many there are going inwards, `len` the pixels in one.
    let (len, depth, px_per_pt) = match side {
        Side::Left | Side::Right => (r.height, r.width, r.width as f64 / r.size.0),
        Side::Bottom | Side::Top => (r.width, r.height, r.height as f64 / r.size.1),
    };
    // At most the outer half of the page, so the two sides' zones never meet.
    let zone = ((p.zone_mm * PT_PER_MM * px_per_pt).ceil() as usize).min(depth / 2);
    if zone == 0 || px_per_pt <= 0.0 {
        return Vec::new();
    }
    let white_share = |k: usize| -> f64 {
        let mut white = 0usize;
        for i in 0..len {
            let (x, y) = match side {
                Side::Left => (k, i),
                Side::Right => (depth - 1 - k, i),
                Side::Top => (i, k),
                Side::Bottom => (i, depth - 1 - k),
            };
            white += usize::from(is_white(r, x, y));
        }
        if len == 0 { 0.0 } else { white as f64 / len as f64 }
    };
    let shares: Vec<f64> = (0..zone).map(white_share).collect();
    let lines: Vec<bool> = shares.iter().map(|&s| s >= WHITE_SHARE).collect();
    let max_px = p.max_mm * PT_PER_MM * px_per_pt;
    let mut out = Vec::new();
    let mut k = 0;
    while k < zone {
        if !lines[k] {
            k += 1;
            continue;
        }
        let mut start = k;
        while k < zone && lines[k] {
            k += 1;
        }
        // White to the end of the zone: no artwork to compare it with, so a margin, not a gap.
        if k >= zone {
            break;
        }
        // The inner edge of a gap is ragged when the artwork was resampled: the lines beside the
        // white run are white only along part of their length. They are part of the gap, a few at most.
        let mut grown = 0;
        while start > 0 && grown < RAGGED_LINES && shares.get(start - 1).is_some_and(|&s| s >= RAGGED_SHARE) {
            start -= 1;
            grown += 1;
        }
        grown = 0;
        while k + 1 < zone && grown < RAGGED_LINES && shares.get(k).is_some_and(|&s| s >= RAGGED_SHARE) {
            k += 1;
            grown += 1;
        }
        let run = (k - start) as f64;
        if run > max_px {
            continue;
        }
        // One line more on each side: a line the strip only half covers is not white, but is tinted.
        let from = if start == 0 { 0.0 } else { (start as f64 - 1.0) / px_per_pt };
        let to = (k as f64 + 1.0) / px_per_pt;
        if out.len() < MAX_PER_SIDE {
            out.push(Defect { side, from, to });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of `w`×`h` pixels, `size` points, mid-grey, with `paint` called on each pixel.
    fn raster(w: usize, h: usize, paint: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        let mut v = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let [r, g, b] = paint(x, y);
                v.extend([r, g, b, 255]);
            }
        }
        v
    }

    const GREY: [u8; 3] = [120, 130, 140];
    const WHITE: [u8; 3] = [255, 255, 255];

    fn scan(w: usize, h: usize, paint: impl Fn(usize, usize) -> [u8; 3]) -> Vec<Defect> {
        let rgba = raster(w, h, paint);
        // 1 px = 0.1 pt, so a 0.5 pt gap is 5 px and the 10 mm zone is 283 px.
        let r = EdgeRaster { width: w, height: h, rgba: &rgba, straight: false, size: (w as f64 / 10.0, h as f64 / 10.0) };
        find_edge_defects(&r, &EdgeParams::default())
    }

    #[test]
    fn a_white_gap_on_the_right_edge_is_found_with_its_width() {
        let found = scan(600, 800, |x, _| if x >= 595 { WHITE } else { GREY });
        assert_eq!(found.len(), 1, "{found:?}");
        let d = found[0];
        assert_eq!(d.side, Side::Right);
        assert!(d.touches_edge());
        // 5 px plus the line of margin: 0.6 pt.
        assert!((d.to - 0.6).abs() < 1e-9, "{d:?}");
    }

    #[test]
    fn a_ragged_inner_edge_belongs_to_the_gap_but_a_few_white_pixels_do_not() {
        // Two white columns, then two that are white on every other row: the gap is 4 px wide.
        let ragged = scan(600, 800, |x, y| if x >= 598 || (x >= 596 && y % 2 == 0) { WHITE } else { GREY });
        assert_eq!(ragged.len(), 1, "{ragged:?}");
        assert!((ragged[0].to - 0.5).abs() < 1e-9, "{:?}", ragged[0]);
        // The same gap with a column that is white on one row in ten is not widened by it.
        let speckle = scan(600, 800, |x, y| if x >= 598 || (x == 597 && y % 10 == 0) { WHITE } else { GREY });
        assert_eq!(speckle.len(), 1, "{speckle:?}");
        assert!((speckle[0].to - 0.3).abs() < 1e-9, "{:?}", speckle[0]);
    }

    #[test]
    fn each_side_is_found_on_its_own() {
        let top = scan(600, 800, |_, y| if y < 4 { WHITE } else { GREY });
        let bottom = scan(600, 800, |_, y| if y >= 797 { WHITE } else { GREY });
        let left = scan(600, 800, |x, _| if x < 3 { WHITE } else { GREY });
        assert_eq!(top.iter().map(|d| d.side).collect::<Vec<_>>(), [Side::Top]);
        assert_eq!(bottom.iter().map(|d| d.side).collect::<Vec<_>>(), [Side::Bottom]);
        assert_eq!(left.iter().map(|d| d.side).collect::<Vec<_>>(), [Side::Left]);
    }

    #[test]
    fn a_thin_white_line_inside_the_zone_is_found_apart_from_the_edge() {
        let found = scan(600, 800, |x, _| if (520..527).contains(&x) { WHITE } else { GREY });
        assert_eq!(found.len(), 1, "{found:?}");
        let d = found[0];
        assert_eq!(d.side, Side::Right);
        assert!(!d.touches_edge());
        // Columns 520..527 are 73..80 px from the right edge: 7.2 pt to 8.1 pt with the margin.
        assert!((d.from - 7.2).abs() < 1e-9 && (d.to - 8.1).abs() < 1e-9, "{d:?}");
    }

    #[test]
    fn white_that_is_a_margin_is_not_a_defect() {
        // Wider than the default 1 mm (28 px here)...
        assert!(scan(600, 800, |x, _| if x >= 560 { WHITE } else { GREY }).is_empty());
        // ...and a page that is white all the way across the zone has nothing to compare with.
        assert!(scan(600, 800, |_, _| WHITE).is_empty());
    }

    #[test]
    fn a_strip_that_only_part_of_the_side_has_is_artwork() {
        // White along half of the height: a shape in the design, not a gap.
        assert!(scan(600, 800, |x, y| if x >= 595 && y < 400 { WHITE } else { GREY }).is_empty());
        // Along nearly all of it (a few pixels of ink): still a gap.
        assert_eq!(scan(600, 800, |x, y| if x >= 595 && y > 10 { WHITE } else { GREY }).len(), 1);
    }

    #[test]
    fn a_raster_that_does_not_fit_its_description_gives_nothing() {
        let rgba = raster(10, 10, |_, _| GREY);
        let ok = EdgeRaster { width: 10, height: 10, rgba: &rgba, straight: false, size: (10.0, 10.0) };
        let p = EdgeParams::default();
        assert!(find_edge_defects(&EdgeRaster { width: 11, ..ok }, &p).is_empty());
        assert!(find_edge_defects(&EdgeRaster { size: (0.0, 10.0), ..ok }, &p).is_empty());
        assert!(find_edge_defects(&EdgeRaster { size: (f64::NAN, 10.0), ..ok }, &p).is_empty());
        assert!(find_edge_defects(&EdgeRaster { width: usize::MAX, height: 2, ..ok }, &p).is_empty());
        assert!(find_edge_defects(&ok, &EdgeParams { zone_mm: 0.0, max_mm: 1.0 }).is_empty());
        assert!(find_edge_defects(&ok, &EdgeParams { zone_mm: f64::INFINITY, max_mm: 1.0 }).is_empty());
    }

    #[test]
    fn transparent_pixels_count_as_the_white_paper_under_them() {
        // Premultiplied: nothing painted (all zero) is paper.
        let (w, h) = (600usize, 800usize);
        let mut rgba = raster(w, h, |_, _| GREY);
        for y in 0..h {
            for x in 595..w {
                rgba[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[0, 0, 0, 0]);
            }
        }
        let r = EdgeRaster { width: w, height: h, rgba: &rgba, straight: false, size: (60.0, 80.0) };
        assert_eq!(find_edge_defects(&r, &EdgeParams::default()).len(), 1);
    }
}
