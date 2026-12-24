#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use pdfcraft_impose::{MAX_ALIGN_DEGREES, PageSet, ResizeFit, align, flip, resize};

const PAGES: [(f64, f64); 2] = [(200.0, 100.0), (200.0, 100.0)];

/// Where the page's point (x, y) lands on its sheet.
fn at(m: [f64; 6], x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
}

#[test]
fn resize_centres_and_scales_by_its_fit() {
    for (fit, low, high) in [
        (ResizeFit::Fit, (0.0, 100.0), (400.0, 300.0)),
        (ResizeFit::Fill, (-200.0, 0.0), (600.0, 400.0)),
        (ResizeFit::Stretch, (0.0, 0.0), (400.0, 400.0)),
    ] {
        let sheets = resize(&PAGES, (400.0, 400.0), fit).unwrap();
        assert_eq!(sheets.len(), 2);
        assert_eq!(sheets[0].size, (400.0, 400.0));
        let m = sheets[0].placed[0].matrix.0;
        assert!(near(at(m, 0.0, 0.0), low), "{fit:?}");
        assert!(near(at(m, 200.0, 100.0), high), "{fit:?}");
    }
    assert!(resize(&PAGES, (0.0, 400.0), ResizeFit::Fit).is_err());
    assert!(resize(&PAGES, (f64::NAN, 400.0), ResizeFit::Fit).is_err());
}

#[test]
fn flip_mirrors_only_the_chosen_pages() {
    let sheets = flip(&PAGES, &PageSet::Even, true, false).unwrap();
    assert!(near(at(sheets[0].placed[0].matrix.0, 10.0, 20.0), (10.0, 20.0)));
    assert!(near(at(sheets[1].placed[0].matrix.0, 10.0, 20.0), (190.0, 20.0)));
    assert!(flip(&PAGES, &PageSet::All, false, false).is_err());
}

#[test]
fn align_turns_about_the_centre_then_shifts() {
    let sheets = align(&PAGES, &PageSet::All, (3.0, -2.0), 2.0).unwrap();
    assert!(near(at(sheets[0].placed[0].matrix.0, 100.0, 50.0), (103.0, 48.0)));
    // Anticlockwise: a point right of the centre goes up.
    assert!(at(sheets[0].placed[0].matrix.0, 150.0, 50.0).1 > 48.0);
    assert!(align(&PAGES, &PageSet::All, (0.0, 0.0), MAX_ALIGN_DEGREES + 1.0).is_err());
    assert!(align(&PAGES, &PageSet::All, (f64::INFINITY, 0.0), 0.0).is_err());
}
