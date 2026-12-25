use crate::data::{Field, FieldKind, GrayPage, code128, gray_pdf, overlay, parse_csv};
use crate::stamp::{Stamp, stamp};
use crate::{page_sizes, preflight};

fn template(w_mm: f64, h_mm: f64, pages: usize) -> Vec<u8> {
    let doc = pdfcraft_create::blank(crate::pt(w_mm), crate::pt(h_mm), pages).unwrap();
    pdfcraft_cos::write_full(&doc, &pdfcraft_cos::SaveOptions::default()).unwrap()
}

fn field(text: &str, kind: FieldKind, x_mm: f64, y_mm: f64, size: f64) -> Field {
    Field { text: text.into(), kind, x_mm, y_mm, size, height_mm: None, center: false, bold: false }
}

fn data(csv: &str, fields: Vec<Field>) -> Result<Vec<u8>, String> {
    stamp(template(90.0, 55.0, 1), &Stamp::Data { csv: csv.into(), fields, two_sided: false })
}

#[test]
fn csv_quotes_separators_and_blank_lines() {
    let rows = parse_csv("\u{feff}a;b\r\n\"x;y\";\"say \"\"hi\"\"\"\r\n\r\nz;\n").unwrap();
    assert_eq!(rows, [vec!["a", "b"], vec!["x;y", "say \"hi\""], vec!["z", ""]]);
    assert_eq!(parse_csv("a\tb\n1\t2").unwrap()[1], ["1", "2"]);
    assert!(parse_csv("a\n\"open").is_err());
}

#[test]
fn code128_patterns_are_the_right_length() {
    // Start, 3 characters, check, each 11 modules; the stop is 13.
    let (bars, width) = code128("A-1").unwrap();
    assert_eq!(width, 5 * 11 + 13);
    assert_eq!(bars.len(), 5 * 3 + 4);
    assert!(code128("é").is_err() && code128("").is_err());
}

#[test]
fn one_page_per_row_and_the_preflight_stays_green() {
    let fields = vec![
        field("Nama: {nama}", FieldKind::Text, 5.0, 5.0, 12.0),
        field("{kode}", FieldKind::Qr, 5.0, 15.0, 25.0),
        field("{kode}", FieldKind::Code128, 35.0, 30.0, 50.0),
    ];
    let out = data("nama,kode\nBudi,PXL-001\nSiti,PXL-002\n", fields).unwrap();
    assert_eq!(page_sizes(out.clone()).unwrap().len(), 2);
    if let Ok(dir) = std::env::var("DATA_OUT") {
        std::fs::write(format!("{dir}/data.pdf"), &out).unwrap();
    }
    let report = serde_json::to_string(&preflight(out).unwrap()).unwrap();
    assert!(!report.contains("\"fail\""), "{report}");
}

#[test]
fn bad_data_is_refused_with_a_reason() {
    let text = |t: &str| vec![field(t, FieldKind::Text, 5.0, 5.0, 12.0)];
    assert!(data("nama\nBudi", text("{umur}")).unwrap_err().contains("umur"));
    assert!(data("nama\nBudi", text("{nama")).is_err());
    assert!(data("nama", text("{nama}")).is_err());
    assert!(data("nama\nBudi", vec![field("x", FieldKind::Text, 500.0, 5.0, 12.0)]).is_err());
}

#[test]
fn an_overlay_keeps_the_base_page_size_and_count() {
    let out = overlay(template(90.0, 55.0, 3), template(20.0, 20.0, 1), false).unwrap();
    let sizes = page_sizes(out).unwrap();
    assert_eq!(sizes.len(), 3);
    assert!((sizes[0][0] - 90.0).abs() < 0.01 && (sizes[0][1] - 55.0).abs() < 0.01);
}

#[test]
fn grey_pixels_become_a_grey_only_pdf() {
    let pages = [GrayPage { px: [4, 2], mm: [20.0, 10.0] }];
    let out = gray_pdf(&[0, 64, 128, 255, 255, 128, 64, 0], &pages).unwrap();
    assert!(String::from_utf8_lossy(&out).contains("/DeviceGray"));
    assert_eq!(page_sizes(out).unwrap().len(), 1);
    assert!(gray_pdf(&[0; 7], &pages).is_err());
}
