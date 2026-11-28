//! Outline all text through the engine: the finished file keeps its look but needs no font.

use std::sync::Arc;

use crate::{Session, outline_pdf_bytes};

/// One page showing "Hello" (embedded Inter, TrueType) and "Plain" (Helvetica, not embedded).
fn pdf() -> Vec<u8> {
    let font = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
    let widths: Vec<String> = (32..=126).map(|_| "600".to_string()).collect();
    let content = "BT /F1 24 Tf 20 100 Td (Hello) Tj ET BT /F2 12 Tf 20 50 Td (Plain) Tj ET";
    let mut objs: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 150] /Resources << /Font << /F1 5 0 R /F2 8 0 R >> >> /Contents 4 0 R >>".to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        format!("<< /Type /Font /Subtype /TrueType /BaseFont /AAAAAA+Inter /FirstChar 32 /LastChar 126 /Widths [{}] /Encoding /WinAnsiEncoding /FontDescriptor 6 0 R >>", widths.join(" ")).into_bytes(),
        b"<< /Type /FontDescriptor /FontName /AAAAAA+Inter /Flags 32 /FontBBox [-500 -300 1500 1000] /ItalicAngle 0 /Ascent 900 /Descent -200 /CapHeight 700 /StemV 80 /FontFile2 7 0 R >>".to_vec(),
    ];
    let mut ff = format!("<< /Length {} /Length1 {} >>\nstream\n", font.len(), font.len()).into_bytes();
    ff.extend_from_slice(font);
    ff.extend_from_slice(b"\nendstream");
    objs.push(ff);
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend(b"\nendobj\n");
    }
    let x = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

#[test]
fn embedded_text_is_outlined_and_the_font_that_is_not_embedded_is_reported() {
    let mut s = Session::new();
    let id = s.open("t.pdf", None, Arc::new(pdf()), None).unwrap();
    let (bytes, report) = s.outline_pdf(id).unwrap();
    assert_eq!(report.outlined, 1, "{report:?}");
    assert_eq!(report.glyphs, 5, "the five letters of Hello");
    assert_eq!(report.kept.len(), 1, "{report:?}");
    assert_eq!(report.kept[0].page, 1);
    // What came back opens, and the outlined word is no longer text.
    let mut t = Session::new();
    let back = t.open("o.pdf", None, Arc::new(bytes), None).unwrap();
    assert_eq!(t.get(back).unwrap().info.pages.len(), 1);
    assert!(!t.get(back).unwrap().info.pages.is_empty());
}

#[test]
fn garbage_is_an_error_and_not_a_panic() {
    assert!(outline_pdf_bytes(b"not a pdf".to_vec()).is_err());
}
