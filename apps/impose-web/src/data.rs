//! Variable data (a CSV merged onto a template page, with text, QR codes and Code 128
//! barcodes), one PDF laid over another, and pages rebuilt as grey pictures.

use pdfcraft_cos::{Dict, Object, Stream};
use pdfcraft_print::{Placement, Sheet};
use serde::Deserialize;

use crate::stamp::{ASCENT, Face, MAX_NUMBERED, copies_of, draw, line, save, undrawable};
use crate::{PlanPage, assemble, bad, open, pt};

const MAX_CSV: usize = 1 << 20;
const MAX_COLUMNS: usize = 50;
const MAX_FIELDS: usize = 24;
/// Longest value one field may print or encode.
const MAX_VALUE: usize = 300;
/// A barcode longer than this does not fit any ticket.
const MAX_CODE128: usize = 60;

/// How a field is shown.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    #[default]
    Text,
    Qr,
    Code128,
}

/// One thing printed per row. `text` is a template: `{Name}` takes the value of the column
/// headed `Name`. `x_mm` and `y_mm` are from the page's left and top edges to the field's top
/// left corner (its top centre when `center`). `size` is points for text and the width in
/// millimetres for a code (quiet zone included); `height_mm` is a barcode's height.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub text: String,
    #[serde(default)]
    pub kind: FieldKind,
    pub x_mm: f64,
    pub y_mm: f64,
    pub size: f64,
    #[serde(default)]
    pub height_mm: Option<f64>,
    #[serde(default)]
    pub center: bool,
    #[serde(default)]
    pub bold: bool,
}

/// The rows of a CSV, quotes handled. The separator is the one the heading line uses most of
/// comma, semicolon and tab. Blank lines are left out.
pub(crate) fn parse_csv(text: &str) -> Result<Vec<Vec<String>>, String> {
    if text.len() > MAX_CSV {
        return Err(bad("the data is larger than 1 MB"));
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let head = text.lines().next().unwrap_or_default();
    let sep = [',', ';', '\t'].into_iter().rev().max_by_key(|&s| head.matches(s).count()).unwrap_or(',');
    let (mut rows, mut row, mut cell, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = text.chars().chain(std::iter::once('\n')).peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c != '"' {
                cell.push(c);
            } else if chars.peek() == Some(&'"') {
                chars.next();
                cell.push('"');
            } else {
                quoted = false;
            }
        } else if c == '"' && cell.is_empty() {
            quoted = true;
        } else if c == sep {
            row.push(std::mem::take(&mut cell));
            if row.len() >= MAX_COLUMNS {
                return Err(bad(format!("the data has more than {MAX_COLUMNS} columns")));
            }
        } else if c == '\n' {
            row.push(std::mem::take(&mut cell));
            if row.iter().any(|v: &String| !v.trim().is_empty()) {
                rows.push(std::mem::take(&mut row));
            }
            row.clear();
            if rows.len() > MAX_NUMBERED + 1 {
                return Err(bad(format!("at most {MAX_NUMBERED} rows at a time")));
            }
        } else if c != '\r' {
            cell.push(c);
        }
    }
    if quoted {
        return Err(bad("a quoted value in the data is not closed"));
    }
    Ok(rows)
}

/// `template` with every `{heading}` replaced by this row's value.
fn fill(template: &str, heading: &[String], row: &[String]) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let (name, tail) = after.split_once('}').ok_or_else(|| bad("a { in a field is not closed"))?;
        let i = heading.iter().position(|h| h.trim() == name.trim()).ok_or_else(|| bad(format!("the data has no column {name:?}")))?;
        out.push_str(row.get(i).map(|v| v.trim()).unwrap_or_default());
        if out.len() > MAX_VALUE * 4 {
            break;
        }
        rest = tail;
    }
    out.push_str(rest);
    if out.chars().count() > MAX_VALUE {
        return Err(bad(format!("a field holds at most {MAX_VALUE} characters")));
    }
    Ok(out)
}

/// Code 128 bar and space widths, values 0 to 105; the stop pattern follows.
const BARS: [&str; 106] = [
    "212222", "222122", "222221", "121223", "121322", "131222", "122213", "122312", "132212", "221213", "221312", "231212", "112232", "122132",
    "122231", "113222", "123122", "123221", "223211", "221132", "221231", "213212", "223112", "312131", "311222", "321122", "321221", "312212",
    "322112", "322211", "212123", "212321", "232121", "111323", "131123", "131321", "112313", "132113", "132311", "211313", "231113", "231311",
    "112133", "112331", "132131", "113123", "113321", "133121", "313121", "211331", "231131", "213113", "213311", "213131", "311123", "311321",
    "331121", "312113", "312311", "332111", "314111", "221411", "431111", "111224", "111422", "121124", "121421", "141122", "141221", "112214",
    "112412", "122114", "122411", "142112", "142211", "241211", "221114", "413111", "241112", "134111", "111242", "121142", "121241", "114212",
    "124112", "124211", "411212", "421112", "421211", "212141", "214121", "412121", "111143", "111341", "131141", "114113", "114311", "411113",
    "411311", "113141", "114131", "311141", "411131", "211412", "211214", "211232",
];
const STOP: &str = "2331112";

/// The bars of `value` in code set B: `(start, width)` in modules, and the symbol's width.
pub(crate) fn code128(value: &str) -> Result<(Vec<(u32, u32)>, u32), String> {
    if value.is_empty() || value.chars().count() > MAX_CODE128 {
        return Err(bad(format!("a barcode holds 1 to {MAX_CODE128} characters")));
    }
    let mut codes = vec![104_u32]; // start B
    let mut sum = 104_u32;
    for (i, c) in value.chars().enumerate() {
        if !(' '..='~').contains(&c) {
            return Err(bad(format!("a barcode cannot hold {c:?}")));
        }
        let v = c as u32 - 32;
        codes.push(v);
        sum = sum.saturating_add(v.saturating_mul(i as u32 + 1));
    }
    codes.push(sum % 103);
    let widths = codes.iter().filter_map(|&v| BARS.get(v as usize)).chain(std::iter::once(&STOP));
    let (mut bars, mut at) = (Vec::new(), 0_u32);
    for pattern in widths {
        for (i, w) in pattern.chars().filter_map(|c| c.to_digit(10)).enumerate() {
            if i % 2 == 0 {
                bars.push((at, w));
            }
            at = at.saturating_add(w);
        }
    }
    Ok((bars, at))
}

/// A white box with black-ink bars or squares. `(x, top)` is the box's top left corner.
fn code_content(field: &Field, value: &str, x: f64, top: f64) -> Result<String, String> {
    let width = pt(field.size);
    let (height, marks) = match field.kind {
        FieldKind::Qr => {
            let qr = qrcode::QrCode::with_error_correction_level(value.as_bytes(), qrcode::EcLevel::M).map_err(|e| bad(format!("QR code: {e}")))?;
            let n = qr.width();
            let module = width / (n + 8) as f64; // four quiet modules a side
            let colors = qr.to_colors();
            let squares: String = colors
                .iter()
                .enumerate()
                .filter(|(_, c)| **c == qrcode::Color::Dark)
                .map(|(i, _)| {
                    let (col, row) = ((i % n) as f64, (i / n) as f64);
                    format!("{:.4} {:.4} {module:.4} {module:.4} re ", x + (col + 4.0) * module, top - (row + 5.0) * module)
                })
                .collect();
            (width, squares)
        }
        _ => {
            let height = pt(field.height_mm.unwrap_or(12.0));
            let (bars, modules) = code128(value)?;
            let module = width / f64::from(modules + 20); // ten quiet modules a side
            let marks = bars
                .iter()
                .map(|&(at, w)| format!("{:.4} {:.4} {:.4} {height:.4} re ", x + f64::from(at + 10) * module, top - height, f64::from(w) * module))
                .collect();
            (height, marks)
        }
    };
    Ok(format!("q 0 0 0 0 k {x:.4} {:.4} {width:.4} {height:.4} re f 0 0 0 1 k {marks}f Q\n", top - height))
}

/// One copy of the template (and its back) per data row, each filled from that row.
pub(crate) fn merge(pdf: Vec<u8>, csv: &str, fields: &[Field], two_sided: bool) -> Result<Vec<u8>, String> {
    if fields.is_empty() || fields.len() > MAX_FIELDS {
        return Err(bad(format!("give 1 to {MAX_FIELDS} fields")));
    }
    let mut rows = parse_csv(csv)?;
    if rows.len() < 2 {
        return Err(bad("the data needs a heading line and at least one row"));
    }
    let heading = rows.remove(0);
    let src = open(pdf)?;
    let sizes = pdfcraft_print::page_sizes(&src);
    let sides = if two_sided { 2 } else { 1 };
    if sizes.len() < sides {
        return Err(bad("a two-sided job needs a second page for its back"));
    }
    let &(w, h) = sizes.first().ok_or_else(|| bad("the document has no pages"))?;
    for f in fields {
        let size_ok = match f.kind {
            FieldKind::Text => (2.0..=200.0).contains(&f.size),
            _ => (5.0..=1000.0).contains(&f.size),
        };
        if !size_ok || !f.height_mm.is_none_or(|v| (2.0..=500.0).contains(&v)) {
            return Err(bad("text is 2 to 200 pt, a code 5 to 1000 mm wide and a barcode 2 to 500 mm high"));
        }
        if !(f.x_mm >= 0.0 && f.y_mm >= 0.0 && pt(f.x_mm) < w && pt(f.y_mm) < h) {
            return Err(bad("a field's place is off the page"));
        }
    }
    // Every value is worked out before anything is built, so a bad row is named.
    let mut values = Vec::with_capacity(rows.len());
    let mut letters = String::from(" ");
    for (n, row) in rows.iter().enumerate() {
        let filled = fields.iter().map(|f| fill(&f.text, &heading, row)).collect::<Result<Vec<_>, _>>()?;
        for (f, v) in fields.iter().zip(&filled) {
            if f.kind == FieldKind::Text {
                if let Some(c) = undrawable(v) {
                    return Err(bad(format!("row {}: the font cannot draw {c:?}", n + 2)));
                }
                letters.push_str(v);
                let mut unique: Vec<char> = letters.chars().collect();
                unique.sort_unstable();
                unique.dedup();
                letters = unique.into_iter().collect();
            }
        }
        values.push(filled);
    }
    let order: Vec<usize> = values.iter().flat_map(|_| 0..sides).collect();
    let mut doc = copies_of(&src, &order)?;
    let face = Face::new(&mut doc, &letters)?;
    let pages = pdfcraft_organize::pages(&doc).map_err(|e| e.to_string())?;
    for (n, (page, row)) in pages.iter().step_by(sides).zip(&values).enumerate() {
        let mut content = String::new();
        for (f, v) in fields.iter().zip(row) {
            if v.is_empty() {
                continue;
            }
            let (x, top) = (pt(f.x_mm), h - pt(f.y_mm));
            if f.kind == FieldKind::Text {
                let x = if f.center { x - pdfcraft_fonts::inter_width(v, f.size) / 2.0 } else { x };
                content.push_str(&line(&face.hex(v)?, f.size, [1.0, 0.0, 0.0, 1.0, x, top - f.size * ASCENT], f.bold));
            } else {
                let x = if f.center { x - pt(f.size) / 2.0 } else { x };
                content.push_str(&code_content(f, v, x, top).map_err(|e| format!("row {}: {e}", n + 2))?);
            }
        }
        draw(&mut doc, page.obj, face.font, None, &content)?;
    }
    save(&doc)
}

/// Every page of `pdf` with a page of `top` laid over it (under it with `under`), centred at its
/// own size. A shorter `top` repeats from its first page.
pub fn overlay(pdf: Vec<u8>, top: Vec<u8>, under: bool) -> Result<Vec<u8>, String> {
    let count = |bytes: &[u8]| open(bytes.to_vec()).map(|d| pdfcraft_print::page_sizes(&d));
    let (base, over) = (count(&pdf)?, count(&top)?);
    if base.is_empty() || over.is_empty() {
        return Err(bad("both files need at least one page"));
    }
    let plan: Vec<PlanPage> = (0..base.len())
        .map(|page| PlanPage::Page { src: 0, page, rotate: 0 })
        .chain((0..over.len()).map(|page| PlanPage::Page { src: 1, page, rotate: 0 }))
        .collect();
    let joined = open(assemble(pdf, vec![top], &plan)?)?;
    let identity = |e: f64, f: f64| pdfcraft_content::Matrix([1.0, 0.0, 0.0, 1.0, e, f]);
    let sheets: Vec<Sheet> = base
        .iter()
        .enumerate()
        .filter_map(|(i, &(w, h))| {
            let j = i % over.len().max(1);
            let &(ow, oh) = over.get(j)?;
            let below = Placement { page: i, matrix: identity(0.0, 0.0), clip: [0.0, 0.0, w, h] };
            let above = Placement { page: base.len() + j, matrix: identity((w - ow) / 2.0, (h - oh) / 2.0), clip: [0.0, 0.0, ow, oh] };
            let placed = if under { vec![above, below] } else { vec![below, above] };
            Some(Sheet { size: (w, h), placed, ..Sheet::default() })
        })
        .collect();
    pdfcraft_print::impose_sheets(&joined, &sheets, pdfcraft_print::Content::Document).map_err(|e| e.to_string())
}

/// Most pixels one grey job may hold.
const MAX_GRAY_PIXELS: usize = 200 << 20;

/// A page to rebuild from grey pixels.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GrayPage {
    pub px: [u32; 2],
    pub mm: [f64; 2],
}

/// A PDF whose pages are the grey pictures in `pixels` (one byte a pixel, page after page), so
/// it prints on the black plate only.
pub fn gray_pdf(pixels: &[u8], pages: &[GrayPage]) -> Result<Vec<u8>, String> {
    if pages.is_empty() || pages.len() > MAX_NUMBERED {
        return Err(bad("there are no pages, or too many"));
    }
    let mut lengths = Vec::with_capacity(pages.len());
    let mut total = 0_usize;
    for p in pages {
        let [w, h] = p.mm;
        if !(w > 0.0 && h > 0.0 && w <= 5080.0 && h <= 5080.0) {
            return Err(bad("a page is up to 5080 mm"));
        }
        let n = (p.px[0] as usize).checked_mul(p.px[1] as usize).filter(|&n| n > 0).ok_or_else(|| bad("a page has no pixels"))?;
        total =
            total.checked_add(n).filter(|&t| t <= MAX_GRAY_PIXELS).ok_or_else(|| bad("too many pixels: use a lower resolution or fewer pages"))?;
        lengths.push(n);
    }
    if total != pixels.len() {
        return Err(bad("the pixels do not match the pages"));
    }
    let blank: Vec<(f64, f64, Dict, Vec<u8>)> = pages.iter().map(|p| (pt(p.mm[0]), pt(p.mm[1]), Dict::new(), Vec::new())).collect();
    let mut doc = pdfcraft_create::from_contents(&blank).map_err(|e| e.to_string())?;
    let objects = pdfcraft_organize::pages(&doc).map_err(|e| e.to_string())?;
    let mut rest = pixels;
    for ((page, p), n) in objects.iter().zip(pages).zip(lengths) {
        let (data, tail) = rest.split_at_checked(n).ok_or_else(|| bad("the pixels ran out"))?;
        rest = tail;
        let mut image = Dict::new();
        image.set(b"Type".to_vec(), Object::name("XObject"));
        image.set(b"Subtype".to_vec(), Object::name("Image"));
        image.set(b"Width".to_vec(), Object::Int(i64::from(p.px[0])));
        image.set(b"Height".to_vec(), Object::Int(i64::from(p.px[1])));
        image.set(b"ColorSpace".to_vec(), Object::name("DeviceGray"));
        image.set(b"BitsPerComponent".to_vec(), Object::Int(8));
        let image = doc.add(Object::Stream(Stream::flate(image, data)));
        let content = format!("q {:.4} 0 0 {:.4} 0 0 cm /Im0 Do Q\n", pt(p.mm[0]), pt(p.mm[1]));
        let content = doc.add(Object::Stream(Stream::flate(Dict::new(), content.as_bytes())));
        let mut xobjects = Dict::new();
        xobjects.set(b"Im0".to_vec(), Object::Ref(image));
        let mut resources = Dict::new();
        resources.set(b"XObject".to_vec(), Object::Dict(xobjects));
        doc.update_dict(page.obj, |d| {
            d.set(b"Resources".to_vec(), Object::Dict(resources));
            d.set(b"Contents".to_vec(), Object::Ref(content));
        })
        .map_err(|e| e.to_string())?;
    }
    save(&doc)
}
