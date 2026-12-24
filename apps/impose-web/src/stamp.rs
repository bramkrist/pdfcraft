//! Text put on pages: ticket numbering, page numbers and a customer proof. Numbering and proofs
//! are made before or after a layout, never inside it, so the layout engine stays untouched.

use std::sync::Arc;

use pdfcraft_cos::{Dict, Document, ObjRef, Object, SaveOptions, Stream};
use pdfcraft_edit::{AddedText, Context, Family, HeaderFooter, Watermark};
use pdfcraft_print::{Placement, Sheet};
use serde::Deserialize;

use crate::{bad, open, pt};

/// Most numbered copies one job may make.
pub const MAX_NUMBERED: usize = 2000;
/// Most places a number is printed on one ticket (the ticket and its stubs).
const MAX_PLACES: usize = 8;

/// What to print. Lengths are millimetres, text sizes points.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Stamp {
    /// `count` copies of the first page, each with the next number. With `two_sided` the second
    /// page is its back and follows every copy. Each of `places` is `[from the left, from the
    /// top]` of the number's first line.
    Numbering {
        count: usize,
        start: u64,
        #[serde(default)]
        digits: usize,
        #[serde(default)]
        prefix: String,
        #[serde(default)]
        suffix: String,
        places: Vec<[f64; 2]>,
        size_pt: f64,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        two_sided: bool,
    },
    /// The page number on every page. `position`: 0-2 top left, centre, right; 3-5 bottom.
    PageNumbers {
        #[serde(default)]
        with_total: bool,
        start: u32,
        position: usize,
        size_pt: f64,
        margin_mm: f64,
    },
    /// A faint word across every page and a line at its foot (file name, size, date), for a
    /// customer to approve.
    Proof { word: String, note: String },
}

fn save(doc: &Document) -> Result<Vec<u8>, String> {
    pdfcraft_cos::write_full(doc, &SaveOptions::default()).map_err(|e| e.to_string())
}

/// Helvetica's ascent as a part of the text size: how far below the top a first baseline sits.
const ASCENT: f64 = 0.718;

/// A new document whose pages are the source pages `order` (0-based), each drawn as it is seen
/// (rotation and crop applied). A page used many times is stored once.
fn copies_of(src: &Document, order: &[usize]) -> Result<Document, String> {
    let sizes = pdfcraft_print::page_sizes(src);
    let sheets: Vec<Sheet> = order
        .iter()
        .filter_map(|&page| {
            let &(w, h) = sizes.get(page)?;
            Some(Sheet {
                size: (w, h),
                placed: vec![Placement { page, matrix: pdfcraft_content::Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]), clip: [0.0, 0.0, w, h] }],
                ..Sheet::default()
            })
        })
        .collect();
    let out = pdfcraft_print::impose_sheets(src, &sheets, pdfcraft_print::Content::Document).map_err(|e| e.to_string())?;
    Document::open(Arc::new(out)).map_err(|e| e.to_string())
}

/// The standard Helvetica, not embedded: every RIP carries it.
fn add_font(doc: &mut Document, bold: bool) -> ObjRef {
    let mut font = Dict::new();
    font.set(b"Type".to_vec(), Object::name("Font"));
    font.set(b"Subtype".to_vec(), Object::name("Type1"));
    font.set(b"BaseFont".to_vec(), Object::name(if bold { "Helvetica-Bold" } else { "Helvetica" }));
    font.set(b"Encoding".to_vec(), Object::name("WinAnsiEncoding"));
    doc.add(Object::Dict(font))
}

/// `text` at each baseline start in `at`, in black ink only (`0 0 0 1 k`), over the page. Only
/// for pages [`copies_of`] made: they have a direct resource dictionary and balanced content.
fn print_black(doc: &mut Document, page: ObjRef, font: ObjRef, size: f64, text: &str, at: &[(f64, f64)]) -> Result<(), String> {
    // WinAnsi bytes as a hex string, so nothing in the text needs escaping.
    let mut hex = String::new();
    for c in text.chars() {
        let byte = u8::try_from(u32::from(c)).map_err(|_| bad(format!("the number cannot hold {c:?}")))?;
        hex.push_str(&format!("{byte:02X}"));
    }
    let mut content = String::new();
    for (x, y) in at {
        content.push_str(&format!("q 0 0 0 1 k BT /FStamp {size:.3} Tf {x:.3} {y:.3} Td <{hex}> Tj ET Q\n"));
    }
    let stream = doc.add(Object::Stream(Stream::flate(Dict::new(), content.as_bytes())));
    let dict = doc.get(page).as_dict().cloned().ok_or_else(|| bad("page lost"))?;
    let mut resources = dict.get(b"Resources").and_then(|r| doc.resolve(r).as_dict().cloned()).unwrap_or_default();
    let mut fonts = resources.get(b"Font").and_then(|f| doc.resolve(f).as_dict().cloned()).unwrap_or_default();
    fonts.set(b"FStamp".to_vec(), Object::Ref(font));
    resources.set(b"Font".to_vec(), Object::Dict(fonts));
    let mut contents = match dict.get(b"Contents") {
        Some(Object::Array(a)) => a.clone(),
        Some(c) => vec![c.clone()],
        None => Vec::new(),
    };
    contents.push(Object::Ref(stream));
    doc.update_dict(page, |d| {
        d.set(b"Resources".to_vec(), Object::Dict(resources));
        d.set(b"Contents".to_vec(), Object::Array(contents));
    })
    .map_err(|e| e.to_string())
}

/// The stamped PDF.
pub fn stamp(pdf: Vec<u8>, what: &Stamp) -> Result<Vec<u8>, String> {
    match what {
        Stamp::Numbering { count, start, digits, prefix, suffix, places, size_pt, bold, two_sided } => {
            let (count, start, digits, bold, two_sided) = (*count, *start, *digits, *bold, *two_sided);
            if count == 0 || count > MAX_NUMBERED {
                return Err(bad(format!("number between 1 and {MAX_NUMBERED} copies at a time")));
            }
            if places.is_empty() || places.len() > MAX_PLACES {
                return Err(bad(format!("give 1 to {MAX_PLACES} places for the number")));
            }
            if !(size_pt.is_finite() && *size_pt >= 2.0 && *size_pt <= 200.0) || digits > 20 {
                return Err(bad("the number's size is 2 to 200 pt and its digits at most 20"));
            }
            if start.checked_add(count as u64).is_none() {
                return Err(bad("the numbers run past what can be counted"));
            }
            if let Some(c) = pdfcraft_edit::first_undrawable(&AddedText { text: format!("{prefix}{suffix}"), ..AddedText::default() }) {
                return Err(bad(format!("the standard fonts cannot draw {c:?}")));
            }
            let src = open(pdf)?;
            let sizes = pdfcraft_print::page_sizes(&src);
            let sides = if two_sided { 2 } else { 1 };
            if sizes.len() < sides {
                return Err(bad("a two-sided ticket needs a second page for its back"));
            }
            let &(w, h) = sizes.first().ok_or_else(|| bad("the document has no pages"))?;
            if places.iter().any(|[x, y]| !(*x >= 0.0 && *y >= 0.0 && pt(*x) < w && pt(*y) < h)) {
                return Err(bad("a number's place is off the page"));
            }
            // Every copy draws the same page form, so the file grows by the numbers only.
            let order: Vec<usize> = (0..count).flat_map(|_| 0..sides).collect();
            let mut doc = copies_of(&src, &order)?;
            let font = add_font(&mut doc, bold);
            let pages = pdfcraft_organize::pages(&doc).map_err(|e| e.to_string())?;
            for (i, page) in pages.iter().step_by(sides).enumerate() {
                let text = format!("{prefix}{:0digits$}{suffix}", start + i as u64);
                let at: Vec<(f64, f64)> = places.iter().map(|[x, y]| (pt(*x), h - pt(*y) - size_pt * ASCENT)).collect();
                print_black(&mut doc, page.obj, font, *size_pt, &text, &at)?;
            }
            save(&doc)
        }
        Stamp::PageNumbers { with_total, start, position, size_pt, margin_mm } => {
            if !(margin_mm.is_finite() && *margin_mm >= 0.0 && *margin_mm <= 1000.0) {
                return Err(bad("the margin is 0 to 1000 mm"));
            }
            if !(size_pt.is_finite() && *size_pt >= 2.0 && *size_pt <= 200.0) || *position > 5 {
                return Err(bad("the number's size is 2 to 200 pt and its position 0 to 5"));
            }
            let src = open(pdf)?;
            let sizes = pdfcraft_print::page_sizes(&src);
            let count = sizes.len();
            let mut doc = copies_of(&src, &(0..count).collect::<Vec<_>>())?;
            let font = add_font(&mut doc, false);
            let pages = pdfcraft_organize::pages(&doc).map_err(|e| e.to_string())?;
            for (i, (page, &(w, h))) in pages.iter().zip(&sizes).enumerate() {
                let number = u64::from(*start) + i as u64;
                let text = if *with_total { format!("{number} of {count}") } else { number.to_string() };
                let width = Family::Helvetica.width(&text, *size_pt, false, false);
                let m = pt(*margin_mm);
                let x = match position % 3 {
                    0 => m,
                    1 => (w - width) / 2.0,
                    _ => w - m - width,
                };
                let y = if *position < 3 { h - m - size_pt * ASCENT } else { m };
                print_black(&mut doc, page.obj, font, *size_pt, &text, &[(x, y)])?;
            }
            save(&doc)
        }
        Stamp::Proof { word, note } => {
            let mut doc = open(pdf)?;
            let pages: Vec<usize> = (0..pdfcraft_print::page_sizes(&doc).len()).collect();
            let mark = Watermark { text: word.clone(), color: [0.5, 0.5, 0.5], opacity: 0.35, ..Watermark::default() };
            pdfcraft_edit::add_watermark(&mut doc, &pages, &mark, false).map_err(|e| e.to_string())?;
            if !note.trim().is_empty() {
                // The note is the customer's file name and the like: no tokens are read from it.
                let mut hf = HeaderFooter { font_size: 6.0, margins: [8.0; 4], ..HeaderFooter::default() };
                if let Some(slot) = hf.text.get_mut(4) {
                    *slot = note.replace("<<", "< <");
                }
                pdfcraft_edit::add_header_footer(&mut doc, &pages, &hf, false, &Context::default()).map_err(|e| e.to_string())?;
            }
            save(&doc)
        }
    }
}
