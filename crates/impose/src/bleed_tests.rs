use super::*;

/// Where a placement puts its visible part on the sheet: the clip rectangle through the matrix
/// (axis-aligned: these layouts only scale, flip and shift).
fn covered(p: &pdfcraft_print::Placement) -> Rect {
    let [a, _, _, d, e, f] = p.matrix.0;
    let (x0, x1) = (a * p.clip[0] + e, a * p.clip[2] + e);
    let (y0, y1) = (d * p.clip[1] + f, d * p.clip[3] + f);
    [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]
}

fn area(r: Rect) -> f64 {
    (r[2] - r[0]) * (r[3] - r[1])
}

/// The visible parts tile the whole sheet: all inside it, none overlapping, areas adding up.
fn assert_tiles(sheet: &Sheet) {
    let whole = [0.0, 0.0, sheet.size.0, sheet.size.1];
    let rects: Vec<Rect> = sheet.placed.iter().map(covered).collect();
    for (i, r) in rects.iter().enumerate() {
        assert!(r[0] >= -EPS && r[1] >= -EPS && r[2] <= whole[2] + EPS && r[3] <= whole[3] + EPS, "{r:?} leaves the sheet");
        for q in rects.iter().skip(i + 1) {
            assert!(!overlaps(*r, *q), "{r:?} overlaps {q:?}");
        }
    }
    let total: f64 = rects.iter().map(|r| area(*r)).sum();
    assert!((total - area(whole)).abs() < 1e-6, "the parts cover {total} of {}", area(whole));
}

#[test]
fn a_mirrored_bleed_grows_the_page_and_marks_the_old_edge_as_the_trim() {
    let sheets = add_bleed(&[(100.0, 60.0)], &AddBleed::uniform(10.0, BleedMethod::Mirror)).expect("layout");
    assert_eq!(sheets.len(), 1);
    assert_eq!(sheets[0].size, (120.0, 80.0));
    assert_eq!(sheets[0].trim, Some([10.0, 10.0, 110.0, 70.0]));
    // The page, four strips and four corners.
    assert_eq!(sheets[0].placed.len(), 9);
    assert_tiles(&sheets[0]);
}

#[test]
fn the_parts_tile_the_sheet_for_any_mix_of_sides() {
    for amount in [[10.0, 0.0, 0.0, 0.0], [0.0, 5.0, 0.0, 9.0], [3.0, 4.0, 5.0, 6.0], [20.0, 20.0, 20.0, 20.0], [0.0, 0.0, 7.0, 7.0]] {
        let spec = AddBleed { amount, method: BleedMethod::Mirror };
        let sheets = add_bleed(&[(100.0, 60.0), (80.0, 80.0)], &spec).expect("layout");
        for s in &sheets {
            assert_tiles(s);
            let (w, h) = if s.size.0 - amount[0] - amount[2] == 100.0 { (100.0, 60.0) } else { (80.0, 80.0) };
            assert_eq!(s.size, (w + amount[0] + amount[2], h + amount[1] + amount[3]));
        }
    }
}

#[test]
fn a_bleed_as_wide_as_the_page_cannot_be_mirrored() {
    for amount in [[0.0, 60.0, 0.0, 0.0], [0.0, 0.0, 0.0, 70.0], [100.0, 1.0, 1.0, 1.0]] {
        let spec = AddBleed { amount, method: BleedMethod::Mirror };
        assert!(matches!(add_bleed(&[(100.0, 60.0)], &spec), Err(ImposeError::Invalid("bleed", _))), "{amount:?}");
    }
}

#[test]
fn a_scaled_bleed_enlarges_the_page_about_its_centre_to_cover_the_new_edge() {
    let sheets = add_bleed(&[(100.0, 60.0)], &AddBleed::uniform(10.0, BleedMethod::Scale)).expect("layout");
    let s = &sheets[0];
    assert_eq!((s.size, s.trim, s.placed.len()), ((120.0, 80.0), Some([10.0, 10.0, 110.0, 70.0]), 1));
    let p = &s.placed[0];
    // The larger of 120/100 and 80/60.
    assert!((p.matrix.0[0] - 80.0 / 60.0).abs() < 1e-9 && p.matrix.0[0] == p.matrix.0[3]);
    assert_tiles(s);
}

#[test]
fn bad_bleeds_are_errors_never_panics() {
    let page = [(100.0, 60.0)];
    assert_eq!(add_bleed(&[], &AddBleed::uniform(3.0, BleedMethod::Mirror)), Err(ImposeError::NoPages));
    for f in [f64::NAN, f64::INFINITY, -1.0] {
        for method in [BleedMethod::Mirror, BleedMethod::Scale] {
            assert!(add_bleed(&page, &AddBleed::uniform(f, method)).is_err(), "{f} {method:?}");
        }
    }
    for method in [BleedMethod::Mirror, BleedMethod::Scale] {
        assert!(add_bleed(&page, &AddBleed::uniform(0.0, method)).is_err(), "no bleed at all is not a job");
        assert!(add_bleed(&[(0.0, 60.0)], &AddBleed::uniform(3.0, method)).is_err());
    }
}

fn right_gap(to: f64) -> Defect {
    Defect { side: Side::Right, from: 0.0, to }
}

fn inner(side: Side, from: f64, to: f64) -> Defect {
    Defect { side, from, to }
}

#[test]
fn no_strips_found_leaves_the_layout_exactly_as_it_was() {
    let spec = AddBleed { amount: [3.0, 4.0, 5.0, 6.0], method: BleedMethod::Mirror };
    let sizes = [(100.0, 60.0), (80.0, 80.0)];
    let plain = add_bleed(&sizes, &spec).expect("plain");
    assert_eq!(add_bleed_with(&sizes, &spec, &[]).expect("none"), plain);
    assert_eq!(add_bleed_with(&sizes, &spec, &[vec![], vec![]]).expect("empty"), plain);
}

#[test]
fn a_gap_at_the_edge_moves_the_reflection_inward_and_paints_over_the_gap() {
    let spec = AddBleed::uniform(10.0, BleedMethod::Mirror);
    let sheets = add_bleed_with(&[(100.0, 60.0)], &spec, &[vec![right_gap(2.0)]]).expect("layout");
    let right = sheets[0].placed.iter().find(|p| p.clip[3] == 60.0 && p.matrix.0[0] == -1.0 && p.clip[2] > 90.0).expect("the right strip");
    // It reflects page x 88..98 (the artwork beyond the 2 pt gap) about x = 98...
    assert_eq!(right.clip, [86.0, 0.0, 98.0, 60.0]);
    // ...and lands on 98..110 of the page, which is the gap and then the bleed (10 pt in the sheet).
    let c = covered(right);
    assert!((c[0] - 108.0).abs() < EPS && (c[2] - 120.0).abs() < EPS, "{c:?}");
    // The other sides are as they were.
    let plain = add_bleed(&[(100.0, 60.0)], &spec).expect("plain");
    assert_eq!(sheets[0].placed.len(), plain[0].placed.len());
}

#[test]
fn a_line_inside_the_page_is_covered_by_the_artwork_next_to_it() {
    let spec = AddBleed::uniform(10.0, BleedMethod::Mirror);
    // A 1.5 pt line 6 pt in from the right edge: page x 92.5..94.
    let sheets = add_bleed_with(&[(100.0, 60.0)], &spec, &[vec![inner(Side::Right, 6.0, 7.5)]]).expect("layout");
    let page = &sheets[0].placed[0];
    assert_eq!(page.clip, [0.0, 0.0, 100.0, 60.0]);
    // The cover follows the page placement and draws page x 91..92.5 reflected onto the line.
    let cover = &sheets[0].placed[1];
    assert_eq!(cover.clip, [91.0, 0.0, 92.5, 60.0]);
    let c = covered(cover);
    assert!((c[0] - 102.5).abs() < EPS && (c[2] - 104.0).abs() < EPS, "{c:?}");
    // The bleed strip on the right shows the line too (it is within 10 pt), and is covered as well.
    let n = sheets[0].placed.iter().filter(|p| p.clip[0] <= 92.5 && p.clip[2] >= 91.0 && p.clip[2] - p.clip[0] < 2.0).count();
    assert!(n >= 2, "{n} covers");
}

#[test]
fn strips_that_cannot_be_covered_are_refused() {
    let spec = AddBleed::uniform(10.0, BleedMethod::Mirror);
    let page = [(100.0, 60.0)];
    for bad in [
        right_gap(f64::NAN),
        right_gap(0.0),
        right_gap(-1.0),
        inner(Side::Left, 5.0, 4.0),
        inner(Side::Top, 20.0, 31.0),
        inner(Side::Left, f64::INFINITY, f64::INFINITY),
    ] {
        assert!(matches!(add_bleed_with(&page, &spec, &[vec![bad]]), Err(ImposeError::Invalid("edge strip", _))), "{bad:?}");
    }
    // A gap so wide that the bleed beyond it would need more page than there is.
    assert!(matches!(
        add_bleed_with(&page, &AddBleed::uniform(10.0, BleedMethod::Mirror), &[vec![right_gap(48.0)]]),
        Err(ImposeError::Invalid("bleed", _))
    ));
    // A scaled bleed has no way to cover a strip.
    assert!(matches!(
        add_bleed_with(&page, &AddBleed::uniform(10.0, BleedMethod::Scale), &[vec![right_gap(1.0)]]),
        Err(ImposeError::Invalid("edge strips", _))
    ));
}

#[test]
fn a_gap_on_a_side_with_no_bleed_is_still_covered() {
    let spec = AddBleed { amount: [0.0, 0.0, 0.0, 8.0], method: BleedMethod::Mirror };
    let sheets = add_bleed_with(&[(100.0, 60.0)], &spec, &[vec![right_gap(1.0)]]).expect("layout");
    let right = sheets[0].placed.iter().find(|p| p.matrix.0[0] == -1.0).expect("a strip over the gap");
    let c = covered(right);
    assert!((c[0] - 99.0).abs() < EPS && (c[2] - 100.0).abs() < EPS, "{c:?}");
}
