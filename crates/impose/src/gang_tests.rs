use super::*;

fn spec(q: &[usize], rotate: bool) -> Gang {
    Gang { layout: StepRepeat::new((300.0, 200.0)), quantities: q.to_vec(), rotate, roll: false }
}

/// Footprints of the placed pieces, to check that none overlap or leave the sheet.
fn boxes(s: &pdfcraft_print::Sheet) -> Vec<[f64; 4]> {
    s.placed
        .iter()
        .map(|p| {
            let [a, b, c, d, e, f] = p.matrix.0;
            let [u0, v0, u1, v1] = p.clip;
            let (x0, y0) = (a * u0 + c * v0 + e, b * u0 + d * v0 + f);
            let (x1, y1) = (a * u1 + c * v1 + e, b * u1 + d * v1 + f);
            [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]
        })
        .collect()
}

#[test]
fn every_piece_is_placed_once_without_overlap() {
    let sizes = [(100.0, 60.0), (50.0, 90.0), (140.0, 40.0)];
    for rotate in [false, true] {
        let sheets = gang(&sizes, &spec(&[7, 5, 3], rotate)).unwrap();
        let count = |page| sheets.iter().flat_map(|s| &s.placed).filter(|p| p.page == page).count();
        assert_eq!([count(0), count(1), count(2)], [7, 5, 3]);
        for s in &sheets {
            let b = boxes(s);
            for (i, a) in b.iter().enumerate() {
                assert!(a[0] >= -1e-6 && a[1] >= -1e-6 && a[2] <= 300.0 + 1e-6 && a[3] <= 200.0 + 1e-6, "{a:?}");
                for c in &b[i + 1..] {
                    assert!(!crate::overlaps(*a, *c), "{a:?} {c:?}");
                }
            }
        }
    }
}

#[test]
fn one_full_sheet_then_the_rest_on_the_next() {
    // 3 x 2 pieces of 100 x 100 fill a 300 x 200 sheet.
    let sheets = gang(&[(100.0, 100.0)], &spec(&[7], false)).unwrap();
    assert_eq!(sheets.iter().map(|s| s.placed.len()).collect::<Vec<_>>(), [6, 1]);
}

#[test]
fn bad_jobs_are_refused() {
    let sizes = [(100.0, 100.0)];
    assert!(gang(&sizes, &spec(&[0], false)).is_err());
    assert!(gang(&sizes, &spec(&[1, 1], false)).is_err());
    assert!(gang(&sizes, &spec(&[usize::MAX], false)).is_err());
    assert!(gang(&[(400.0, 100.0)], &spec(&[1], false)).is_err());
    // Too wide upright, fits turned.
    assert!(gang(&[(100.0, 250.0)], &spec(&[1], false)).is_err());
    assert_eq!(gang(&[(100.0, 250.0)], &spec(&[1], true)).unwrap().len(), 1);
}

#[test]
fn a_roll_sheet_is_only_as_long_as_its_pieces() {
    // Three 100 x 60 pieces make one row on a 300 mm wide roll.
    let mut job = spec(&[3], false);
    job.layout.sheet = (300.0, 2000.0);
    job.roll = true;
    let sheets = gang(&[(100.0, 60.0)], &job).unwrap();
    assert_eq!(sheets.len(), 1);
    assert_eq!(sheets[0].size, (300.0, 60.0));
    assert!(boxes(&sheets[0]).iter().all(|b| b[1].abs() < 1e-6 && (b[3] - 60.0).abs() < 1e-6));
}
