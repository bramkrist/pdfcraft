//! Smart bleed through the engine: the white strips along page edges, found on real renderings.

use std::sync::Arc;

use pdfcraft_impose::{EdgeParams, Side};
use pdfcraft_render::RenderConfig;

use crate::bleed_edges::{PageEdges, fixes, scan_edges};
use crate::print;

/// A PDF with one page per entry: (width, height, content stream).
fn pdf(pages: &[(u32, u32, &str)]) -> Vec<u8> {
    let mut objs: Vec<String> = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string()];
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 3 + 2 * i)).collect();
    objs.push(format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()));
    for (i, (w, h, body)) in pages.iter().enumerate() {
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents {} 0 R >>", 4 + 2 * i));
        objs.push(format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()));
    }
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let x = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

fn scan(pages: &[(u32, u32, &str)]) -> Vec<PageEdges> {
    let doc = pdfcraft_cos::Document::open_with_password(Arc::new(pdf(pages)), None).expect("open");
    scan_edges(&doc, &RenderConfig::default(), print::Content::default(), &EdgeParams::default()).expect("scan")
}

const BLUE_TO_99_5: &str = "0 0.3 0.8 rg 0 0 99.5 60 re f";
const BLUE_FULL: &str = "0 0.3 0.8 rg 0 0 100 60 re f";

#[test]
fn artwork_that_stops_short_of_the_page_edge_leaves_a_gap_that_is_found() {
    let found = scan(&[(100, 60, BLUE_FULL), (100, 60, BLUE_TO_99_5)]);
    // Only the second page has one, on the right, touching the edge, about its own width.
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].page, 1);
    let [d] = found[0].defects.as_slice() else { panic!("{found:?}") };
    assert_eq!(d.side, Side::Right);
    assert!(d.touches_edge());
    assert!(d.to >= 0.5 && d.to < 0.8, "0.5 pt of gap measured as {}", d.to);
}

#[test]
fn a_page_with_a_designed_white_margin_has_no_defect() {
    // A 5 mm white margin all round (14 pt) is a design, not a gap.
    let found = scan(&[(100, 60, "0 0.3 0.8 rg 14 14 72 32 re f")]);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn the_per_page_lists_for_the_bleed_follow_the_pages() {
    let found = scan(&[(100, 60, BLUE_FULL), (100, 60, BLUE_TO_99_5), (100, 60, BLUE_FULL)]);
    let f = fixes(&found, 3);
    assert_eq!(f.iter().map(Vec::len).collect::<Vec<_>>(), [0, 1, 0]);
    // A page number past the document is ignored, not an index panic.
    assert_eq!(fixes(&found, 1).iter().map(Vec::len).collect::<Vec<_>>(), [0]);
}
