//! Text put on pages: ticket numbering, page numbers and a customer proof. Numbering and proofs
//! are made before or after a layout, never inside it, so the layout engine stays untouched.

use std::sync::Arc;

use pdfcraft_cos::{Dict, Document, ObjRef, Object, SaveOptions, Stream};
use pdfcraft_fonts::INTER_REGULAR;
use pdfcraft_print::{Placement, Sheet};
use serde::Deserialize;
use skrifa::MetadataProvider as _;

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
    /// One copy of the first page per row of `csv`, with the row's values printed on it.
    Data {
        csv: String,
        fields: Vec<crate::data::Field>,
        #[serde(default)]
        two_sided: bool,
    },
}

pub(crate) fn save(doc: &Document) -> Result<Vec<u8>, String> {
    pdfcraft_cos::write_full(doc, &SaveOptions::default()).map_err(|e| e.to_string())
}

/// The part of the text size a capital or a digit stands above its baseline: how far below the
/// top a first baseline sits.
pub(crate) const ASCENT: f64 = 0.727;
/// Longest prefix, suffix or watermark, and longest note, in characters.
const MAX_TEXT: usize = 40;
const MAX_NOTE: usize = 200;
const NOTE_PT: f64 = 6.0;

/// A new document whose pages are the source pages `order` (0-based), each drawn as it is seen
/// (rotation and crop applied). A page used many times is stored once.
pub(crate) fn copies_of(src: &Document, order: &[usize]) -> Result<Document, String> {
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

/// The first character the embedded font has no glyph for.
pub(crate) fn undrawable(text: &str) -> Option<char> {
    let font = skrifa::FontRef::new(INTER_REGULAR).ok();
    let map = font.as_ref().map(|f| f.charmap());
    text.chars().find(|c| map.as_ref().and_then(|m| m.map(*c)).is_none())
}

/// Inter, embedded once for the whole document, for a fixed set of characters.
pub(crate) struct Face {
    pub(crate) font: ObjRef,
    /// The character at index `i` has the code `i + 1`.
    chars: Vec<char>,
}

impl Face {
    pub(crate) fn new(doc: &mut Document, text: &str) -> Result<Self, String> {
        let font = skrifa::FontRef::new(INTER_REGULAR).map_err(|e| e.to_string())?;
        let mut chars: Vec<char> = text.chars().collect();
        chars.sort_unstable();
        chars.dedup();
        let map = font.charmap();
        let glyphs = chars
            .iter()
            .map(|&c| map.map(c).map(|g| (c.to_string(), g)).ok_or_else(|| bad(format!("the font cannot draw {c:?}"))))
            .collect::<Result<Vec<_>, _>>()?;
        let mut fonts = Dict::new();
        let name = pdfcraft_fonts::embedding::embed_mapping(doc, &mut fonts, INTER_REGULAR, "Inter", &glyphs)?;
        let font = fonts.get(name.as_bytes()).and_then(|o| o.as_ref()).ok_or_else(|| bad("the font was not embedded"))?;
        Ok(Self { font, chars })
    }

    /// `text` as the hex string that shows it.
    pub(crate) fn hex(&self, text: &str) -> Result<String, String> {
        text.chars()
            .map(|c| {
                let i = self.chars.binary_search(&c).map_err(|_| bad(format!("no code for {c:?}")))?;
                Ok(format!("{:04X}", i + 1))
            })
            .collect()
    }
}

/// One line of text in black ink only, at the text matrix `at`. Bold is the letters stroked too.
pub(crate) fn line(hex: &str, size: f64, at: [f64; 6], bold: bool) -> String {
    let [a, b, c, d, e, f] = at;
    let stroke = if bold { format!("0 0 0 1 K {:.3} w 2 Tr ", size * 0.035) } else { String::new() };
    format!("q 0 0 0 1 k BT /FStamp {size:.3} Tf {stroke}{a:.5} {b:.5} {c:.5} {d:.5} {e:.3} {f:.3} Tm <{hex}> Tj ET Q\n")
}

/// `content` over the page, with the font as `/FStamp` and `state` as `/GStamp`. Only for pages
/// [`copies_of`] made: they have a direct resource dictionary and balanced content.
pub(crate) fn draw(doc: &mut Document, page: ObjRef, font: ObjRef, state: Option<ObjRef>, content: &str) -> Result<(), String> {
    let stream = doc.add(Object::Stream(Stream::flate(Dict::new(), content.as_bytes())));
    let dict = doc.get(page).as_dict().cloned().ok_or_else(|| bad("page lost"))?;
    let mut resources = dict.get(b"Resources").and_then(|r| doc.resolve(r).as_dict().cloned()).unwrap_or_default();
    for (kind, name, object) in [(&b"Font"[..], &b"FStamp"[..], Some(font)), (&b"ExtGState"[..], &b"GStamp"[..], state)] {
        let Some(object) = object else { continue };
        let mut entries = resources.get(kind).and_then(|f| doc.resolve(f).as_dict().cloned()).unwrap_or_default();
        entries.set(name.to_vec(), Object::Ref(object));
        resources.set(kind.to_vec(), Object::Dict(entries));
    }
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
            if let Some(c) = undrawable(&format!("{prefix}{suffix}")) {
                return Err(bad(format!("the font cannot draw {c:?}")));
            }
            if prefix.chars().count() + suffix.chars().count() > MAX_TEXT {
                return Err(bad(format!("prefix and suffix hold at most {MAX_TEXT} characters")));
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
            let face = Face::new(&mut doc, &format!("{prefix}{suffix}0123456789"))?;
            let pages = pdfcraft_organize::pages(&doc).map_err(|e| e.to_string())?;
            for (i, page) in pages.iter().step_by(sides).enumerate() {
                let text = format!("{prefix}{:0digits$}{suffix}", start + i as u64);
                let shown = face.hex(&text)?;
                let mut content = String::new();
                for [x, y] in places {
                    let (x, y) = (pt(*x), h - pt(*y) - size_pt * ASCENT);
                    content.push_str(&line(&shown, *size_pt, [1.0, 0.0, 0.0, 1.0, x, y], bold));
                }
                draw(&mut doc, page.obj, face.font, None, &content)?;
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
            let face = Face::new(&mut doc, "0123456789 of")?;
            let pages = pdfcraft_organize::pages(&doc).map_err(|e| e.to_string())?;
            for (i, (page, &(w, h))) in pages.iter().zip(&sizes).enumerate() {
                let number = u64::from(*start) + i as u64;
                let text = if *with_total { format!("{number} of {count}") } else { number.to_string() };
                let width = pdfcraft_fonts::inter_width(&text, *size_pt);
                let m = pt(*margin_mm);
                let x = match position % 3 {
                    0 => m,
                    1 => (w - width) / 2.0,
                    _ => w - m - width,
                };
                let y = if *position < 3 { h - m - size_pt * ASCENT } else { m };
                let content = line(&face.hex(&text)?, *size_pt, [1.0, 0.0, 0.0, 1.0, x, y], false);
                draw(&mut doc, page.obj, face.font, None, &content)?;
            }
            save(&doc)
        }
        Stamp::Proof { word, note } => proof(pdf, word, note),
        Stamp::Data { csv, fields, two_sided } => crate::data::merge(pdf, csv, fields, *two_sided),
    }
}

/// The word across each page, faint, and the note at its foot.
fn proof(pdf: Vec<u8>, word: &str, note: &str) -> Result<Vec<u8>, String> {
    if word.trim().is_empty() || word.chars().count() > MAX_TEXT {
        return Err(bad(format!("the watermark is 1 to {MAX_TEXT} characters")));
    }
    if let Some(c) = undrawable(word) {
        return Err(bad(format!("the font cannot draw {c:?}")));
    }
    // The note carries a file name, which may hold anything: what the font lacks becomes "?".
    let note: String = note.trim().chars().take(MAX_NOTE).map(|c| if undrawable(c.encode_utf8(&mut [0; 4])).is_some() { '?' } else { c }).collect();
    let src = open(pdf)?;
    let sizes = pdfcraft_print::page_sizes(&src);
    let mut doc = copies_of(&src, &(0..sizes.len()).collect::<Vec<_>>())?;
    let face = Face::new(&mut doc, &format!("{word}{note}?"))?;
    let mut faint = Dict::new();
    faint.set(b"Type".to_vec(), Object::name("ExtGState"));
    faint.set(b"ca".to_vec(), Object::Real(0.35));
    let faint = doc.add(Object::Dict(faint));
    let pages = pdfcraft_organize::pages(&doc).map_err(|e| e.to_string())?;
    let (shown_word, shown_note) = (face.hex(word)?, face.hex(&note)?);
    for (page, &(w, h)) in pages.iter().zip(&sizes) {
        // Along the diagonal, four fifths of its length.
        let diagonal = w.hypot(h);
        let (cos, sin) = (w / diagonal, h / diagonal);
        let size = (diagonal * 0.8 / pdfcraft_fonts::inter_width(word, 1.0).max(0.1)).min(h * 0.6);
        let (along, up) = (pdfcraft_fonts::inter_width(word, size) / 2.0, size * ASCENT / 2.0);
        let at = [cos, sin, -sin, cos, w / 2.0 - along * cos + up * sin, h / 2.0 - along * sin - up * cos];
        let mut content = format!("q /GStamp gs {}Q\n", line(&shown_word, size, at, false).replace("0 0 0 1 k", "0 0 0 0.5 k"));
        if !note.is_empty() {
            let x = (w - pdfcraft_fonts::inter_width(&note, NOTE_PT)) / 2.0;
            content.push_str(&line(&shown_note, NOTE_PT, [1.0, 0.0, 0.0, 1.0, x, 8.0], false));
        }
        draw(&mut doc, page.obj, face.font, Some(faint), &content)?;
    }
    save(&doc)
}
