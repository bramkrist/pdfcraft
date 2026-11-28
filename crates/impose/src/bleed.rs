//! Generated bleed: a page grown outward past its edge so the artwork reaches beyond the trim.
//!
//! Both methods are placements of the original page (see [`pdfcraft_print::Placement`]): nothing
//! is rasterised and the page content, its images and its fonts are not rewritten.
//!
//! A mirrored bleed can also be *smart* ([`add_bleed_with`]): given the thin white strips found
//! along a page's edges ([`crate::Defect`]), it takes the bleed from the artwork beyond a strip
//! at the edge instead of reflecting the strip, and paints a mirrored copy of the artwork next to
//! a strip further in over it. Both are still placements.

use pdfcraft_content::Matrix;
use pdfcraft_print::{Placement, Sheet};

use crate::{Defect, ImposeError, check_sheet_count, non_negative, positive};

/// A side of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Bottom,
    Right,
    Top,
}

/// How the new margin is filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BleedMethod {
    /// Each edge strip is reflected outward across the edge, so the artwork continues as its own
    /// mirror image (the usual way to cover a bleed behind a fine edge detail).
    #[default]
    Mirror,
    /// The whole page is enlarged, about its centre, until it covers the page plus the bleed. The
    /// trim edge then crops slightly into the artwork.
    Scale,
}

/// Bleed to add outside the edge of every page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AddBleed {
    /// Left, bottom, right and top amounts, in points.
    pub amount: [f64; 4],
    pub method: BleedMethod,
}

impl AddBleed {
    /// The same bleed on all four sides.
    #[must_use]
    pub fn uniform(amount: f64, method: BleedMethod) -> Self {
        AddBleed { amount: [amount; 4], method }
    }
}

fn place(page: usize, m: [f64; 6], clip: [f64; 4]) -> Placement {
    Placement { page, matrix: Matrix(m), clip }
}

/// An axis-aligned map `x' = sx·x + tx`, `y' = sy·y + ty` (these layouts only flip and shift).
#[derive(Clone, Copy, Debug)]
struct Ax {
    sx: f64,
    tx: f64,
    sy: f64,
    ty: f64,
}

impl Ax {
    fn matrix(self) -> [f64; 6] {
        [self.sx, 0.0, 0.0, self.sy, self.tx, self.ty]
    }

    /// `self` after `first`.
    fn after(self, first: Ax) -> Ax {
        Ax { sx: self.sx * first.sx, tx: self.sx * first.tx + self.tx, sy: self.sy * first.sy, ty: self.sy * first.ty + self.ty }
    }
}

/// What is known about one page's edges.
#[derive(Default)]
struct Fix {
    /// Width of the strip at each edge (left, bottom, right, top); 0 where the edge is clean.
    edge: [f64; 4],
    /// Strips further in.
    inner: Vec<Defect>,
}

fn side_index(s: Side) -> usize {
    match s {
        Side::Left => 0,
        Side::Bottom => 1,
        Side::Right => 2,
        Side::Top => 3,
    }
}

/// Checks the strips found on a `w`×`h` page and sorts them into edge and inner ones.
fn sort_defects(defects: &[Defect], w: f64, h: f64, bleed: [f64; 4]) -> Result<Fix, ImposeError> {
    let mut fix = Fix::default();
    for d in defects {
        let (from, to) = (d.from, d.to);
        let extent = match d.side {
            Side::Left | Side::Right => w,
            Side::Bottom | Side::Top => h,
        };
        // A strip lies within the half of the page it is on, so its neighbour inwards is on the page.
        if !(from.is_finite() && to.is_finite() && from >= 0.0 && to > from && to * 2.0 <= extent) {
            return Err(ImposeError::Invalid("edge strip", "a strip inside the half of the page it lies along"));
        }
        if d.touches_edge() {
            let slot = &mut fix.edge[side_index(d.side)];
            *slot = slot.max(to);
        } else {
            fix.inner.push(*d);
        }
    }
    // The source of a bleed taken beyond a strip must still be on the page.
    let [bl, bb, br, bt] = bleed;
    let [kl, kb, kr, kt] = fix.edge;
    if 2.0 * kl + bl > w || 2.0 * kr + br > w || 2.0 * kb + bb > h || 2.0 * kt + bt > h {
        return Err(ImposeError::Invalid("bleed", "smaller than the page once the strip at its edge is covered"));
    }
    Ok(fix)
}

/// `base` of `page` (an axis-aligned map with the part `clip` visible), then the mirrored
/// artwork that covers each inner strip it shows.
fn emit(out: &mut Vec<Placement>, page: usize, base: Ax, clip: [f64; 4], inner: &[Defect], size: (f64, f64)) {
    out.push(place(page, base.matrix(), clip));
    let (w, h) = size;
    for d in inner {
        // The strip as an interval of the page, and the axis the artwork beside it is reflected about.
        let (vertical, lo, hi, axis) = match d.side {
            Side::Left => (true, d.from, d.to, d.to),
            Side::Right => (true, w - d.to, w - d.from, w - d.to),
            Side::Bottom => (false, d.from, d.to, d.to),
            Side::Top => (false, h - d.to, h - d.from, h - d.to),
        };
        let (c0, c1) = if vertical { (clip[0], clip[2]) } else { (clip[1], clip[3]) };
        // The part of the strip this placement shows.
        let (ua, ub) = (lo.max(c0), hi.min(c1));
        if ub - ua <= 1e-9 {
            continue;
        }
        let (src0, src1) = (2.0 * axis - ub, 2.0 * axis - ua);
        let (cover, cclip) = if vertical {
            (Ax { sx: -1.0, tx: 2.0 * axis, sy: 1.0, ty: 0.0 }, [src0, clip[1], src1, clip[3]])
        } else {
            (Ax { sx: 1.0, tx: 0.0, sy: -1.0, ty: 2.0 * axis }, [clip[0], src0, clip[2], src1])
        };
        out.push(place(page, base.after(cover).matrix(), cclip));
    }
}

/// One sheet per page: the page with its bleed, whose `TrimBox` is the original page edge.
pub fn add_bleed(sizes: &[(f64, f64)], spec: &AddBleed) -> Result<Vec<Sheet>, ImposeError> {
    add_bleed_with(sizes, spec, &[])
}

/// [`add_bleed`] with the thin white strips found along each page's edges (`fixes[page]`; pages
/// past the end of `fixes` have none), covered. Only a mirrored bleed can do this.
pub fn add_bleed_with(sizes: &[(f64, f64)], spec: &AddBleed, fixes: &[Vec<Defect>]) -> Result<Vec<Sheet>, ImposeError> {
    if sizes.is_empty() {
        return Err(ImposeError::NoPages);
    }
    check_sheet_count(sizes.len())?;
    let [bl, bb, br, bt] = spec.amount;
    for (v, what) in [(bl, "left bleed"), (bb, "bottom bleed"), (br, "right bleed"), (bt, "top bleed")] {
        non_negative(v, what)?;
    }
    if spec.amount.iter().all(|v| *v == 0.0) {
        return Err(ImposeError::Invalid("bleed", "greater than zero on at least one side"));
    }
    if spec.method == BleedMethod::Scale && fixes.iter().any(|f| !f.is_empty()) {
        return Err(ImposeError::Invalid("edge strips", "covered only by a mirrored bleed"));
    }
    let mut out = Vec::with_capacity(sizes.len());
    for (page, &(w, h)) in sizes.iter().enumerate() {
        positive(w, "page width")?;
        positive(h, "page height")?;
        let (sw, sh) = (bl + w + br, bb + h + bt);
        let trim = [bl, bb, bl + w, bb + h];
        let placed = match spec.method {
            BleedMethod::Mirror => {
                // A reflected strip can be no wider than the page it is reflected from.
                if bl >= w || br >= w || bb >= h || bt >= h {
                    return Err(ImposeError::Invalid("bleed", "smaller than the page it is added to"));
                }
                let fix = match fixes.get(page) {
                    Some(d) if !d.is_empty() => sort_defects(d, w, h, spec.amount)?,
                    _ => Fix::default(),
                };
                let [kl, kb, kr, kt] = fix.edge;
                let mut v = Vec::new();
                let size = (w, h);
                emit(&mut v, page, Ax { sx: 1.0, tx: bl, sy: 1.0, ty: bb }, [0.0, 0.0, w, h], &fix.inner, size);
                // Past an edge with a strip on it the bleed is reflected about the strip's inner
                // side, so the strip itself is painted over as well as the margin beyond it.
                let (has_l, has_b, has_r, has_t) = (bl > 0.0 || kl > 0.0, bb > 0.0 || kb > 0.0, br > 0.0 || kr > 0.0, bt > 0.0 || kt > 0.0);
                // For each side: the map's scale and shift, and the part of the page it reflects.
                let x_left = (Ax { sx: -1.0, tx: bl + 2.0 * kl, sy: 1.0, ty: bb }, [kl, 2.0 * kl + bl]);
                let x_right = (Ax { sx: -1.0, tx: bl + 2.0 * (w - kr), sy: 1.0, ty: bb }, [w - 2.0 * kr - br, w - kr]);
                let y_bottom = (Ax { sx: 1.0, tx: bl, sy: -1.0, ty: bb + 2.0 * kb }, [kb, 2.0 * kb + bb]);
                let y_top = (Ax { sx: 1.0, tx: bl, sy: -1.0, ty: bb + 2.0 * (h - kt) }, [h - 2.0 * kt - bt, h - kt]);
                if has_l {
                    emit(&mut v, page, x_left.0, [x_left.1[0], 0.0, x_left.1[1], h], &fix.inner, size);
                }
                if has_r {
                    emit(&mut v, page, x_right.0, [x_right.1[0], 0.0, x_right.1[1], h], &fix.inner, size);
                }
                if has_b {
                    emit(&mut v, page, y_bottom.0, [0.0, y_bottom.1[0], w, y_bottom.1[1]], &fix.inner, size);
                }
                if has_t {
                    emit(&mut v, page, y_top.0, [0.0, y_top.1[0], w, y_top.1[1]], &fix.inner, size);
                }
                // Corners: reflected across both edges, so they continue the neighbouring strips.
                for (xs, x_on, ys, y_on) in [
                    (x_left, has_l, y_bottom, has_b),
                    (x_right, has_r, y_bottom, has_b),
                    (x_left, has_l, y_top, has_t),
                    (x_right, has_r, y_top, has_t),
                ] {
                    if x_on && y_on {
                        let base = Ax { sx: xs.0.sx, tx: xs.0.tx, sy: ys.0.sy, ty: ys.0.ty };
                        emit(&mut v, page, base, [xs.1[0], ys.1[0], xs.1[1], ys.1[1]], &fix.inner, size);
                    }
                }
                v
            }
            BleedMethod::Scale => {
                let k = (sw / w).max(sh / h);
                if !(k.is_finite() && k > 0.0) {
                    return Err(ImposeError::Invalid("bleed", "a finite amount"));
                }
                // The enlarged page is centred on the grown page, then cut to the sheet.
                let (ox, oy) = ((sw - w * k) / 2.0, (sh - h * k) / 2.0);
                let clip = [(-ox / k).max(0.0), (-oy / k).max(0.0), ((sw - ox) / k).min(w), ((sh - oy) / k).min(h)];
                vec![place(page, [k, 0.0, 0.0, k, ox, oy], clip)]
            }
        };
        out.push(Sheet { size: (sw, sh), placed, trim: Some(trim), ..Sheet::default() });
    }
    Ok(out)
}
