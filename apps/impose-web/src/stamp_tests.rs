use super::*;
use crate::stamp::{Stamp, stamp};

fn blank(pages: usize) -> Vec<u8> {
    let plan = vec![PlanPage::Blank { blank_mm: [90.0, 55.0] }; pages];
    let one = tests_pdf();
    assemble(one, Vec::new(), &plan).unwrap()
}

fn tests_pdf() -> Vec<u8> {
    let body = "%PDF-1.7\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 255 156]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n";
    body.as_bytes().to_vec()
}

/// (page, text) of every line printed, read back through the font's own /ToUnicode.
fn texts(pdf: Vec<u8>) -> Vec<(usize, String)> {
    use pdfcraft_cos::Object;
    let doc = open(pdf).unwrap();
    let decoded = |o: &Object| match &*doc.resolve(o) {
        Object::Stream(s) => String::from_utf8_lossy(&s.decoded().unwrap()).into_owned(),
        _ => String::new(),
    };
    let dict_of = |o: &Object| doc.resolve(o).as_dict().cloned().unwrap();
    let mut out = Vec::new();
    for (i, page) in pdfcraft_organize::pages(&doc).unwrap().iter().enumerate() {
        let dict = doc.get(page.obj).as_dict().cloned().unwrap();
        let Some(Object::Array(contents)) = dict.get(b"Contents") else { continue };
        let fonts = dict_of(dict_of(dict.get(b"Resources").unwrap()).get(b"Font").unwrap());
        let cmap = decoded(dict_of(fonts.get(b"FStamp").unwrap()).get(b"ToUnicode").unwrap());
        let chars: std::collections::HashMap<&str, char> = cmap
            .lines()
            .filter_map(|l| l.strip_prefix('<')?.strip_suffix('>')?.split_once("> <"))
            .filter_map(|(code, uni)| Some((code, char::from_u32(u32::from_str_radix(uni, 16).ok()?)?)))
            .collect();
        for c in contents {
            for part in decoded(c).split("/FStamp ").skip(1) {
                let hex = part.split('<').nth(1).unwrap().split('>').next().unwrap();
                let text = (0..hex.len()).step_by(4).map(|k| chars[&hex[k..k + 4]]).collect();
                out.push((i, text));
            }
        }
    }
    out
}

fn numbering(count: usize, two_sided: bool) -> Stamp {
    Stamp::Numbering {
        count,
        start: 7,
        digits: 4,
        prefix: "NO ".into(),
        suffix: String::new(),
        places: vec![[5.0, 5.0], [70.0, 5.0]],
        size_pt: 10.0,
        bold: true,
        two_sided,
    }
}

#[test]
fn each_copy_gets_the_next_number_in_every_place() {
    let out = stamp(blank(1), &numbering(3, false)).unwrap();
    assert_eq!(page_sizes(out.clone()).unwrap().len(), 3);
    let t = texts(out);
    assert_eq!(t, [(0, "NO 0007"), (0, "NO 0007"), (1, "NO 0008"), (1, "NO 0008"), (2, "NO 0009"), (2, "NO 0009")].map(|(p, s)| (p, s.to_string())));
}

#[test]
fn backs_follow_their_fronts_and_are_not_numbered() {
    let out = stamp(blank(2), &numbering(3, true)).unwrap();
    assert_eq!(page_sizes(out.clone()).unwrap().len(), 6);
    assert!(texts(out).iter().all(|(p, _)| p % 2 == 0));
    assert!(stamp(blank(1), &numbering(3, true)).is_err());
}

#[test]
fn page_numbers_and_proof_keep_the_page_count() {
    let numbers = Stamp::PageNumbers { with_total: true, start: 1, position: 4, size_pt: 8.0, margin_mm: 5.0 };
    assert_eq!(page_sizes(stamp(blank(3), &numbers).unwrap()).unwrap().len(), 3);
    let proof = Stamp::Proof { word: "PROOF".into(), note: "file <<n>>.pdf".into() };
    assert_eq!(page_sizes(stamp(blank(2), &proof).unwrap()).unwrap().len(), 2);
}

#[test]
fn bad_numbering_is_refused() {
    assert!(stamp(blank(1), &numbering(0, false)).is_err());
    assert!(stamp(blank(1), &numbering(stamp::MAX_NUMBERED + 1, false)).is_err());
    let off = Stamp::Numbering {
        count: 1,
        start: 1,
        digits: 0,
        prefix: String::new(),
        suffix: String::new(),
        places: vec![[500.0, 1.0]],
        size_pt: 10.0,
        bold: false,
        two_sided: false,
    };
    assert!(stamp(blank(1), &off).is_err());
}

#[test]
fn the_new_modes_make_the_pages_they_say() {
    let job = |json: &str| serde_json::from_str::<Job>(json).unwrap();
    let out = impose(blank(2), &job(r#"{"mode":"resize","page_tool":{"size_mm":[210,297],"fit":"fit"}}"#)).unwrap();
    assert!((page_sizes(out).unwrap()[0][0] - 210.0).abs() < 0.01);
    assert!(impose(blank(2), &job(r#"{"mode":"flip","page_tool":{"horizontal":true}}"#)).is_ok());
    assert!(impose(blank(2), &job(r#"{"mode":"align","page_tool":{"pages":"even","shift_mm":[1,0],"degrees":0.3}}"#)).is_ok());
    assert!(impose(blank(2), &job(r#"{"mode":"align","page_tool":{"degrees":45}}"#)).is_err());
    let out = impose(blank(2), &job(r#"{"mode":"gang","sheet_mm":[320,480],"margin_mm":5,"quantities":[10,6]}"#)).unwrap();
    assert_eq!(page_sizes(out).unwrap().len(), 1);
}

/// The preflight must not turn a stamped file red: what it prints carries its own font.
#[test]
fn stamped_files_pass_the_preflight() {
    let numbers = Stamp::PageNumbers { with_total: false, start: 1, position: 4, size_pt: 8.0, margin_mm: 5.0 };
    let proof = Stamp::Proof { word: "PROOF".into(), note: "file.pdf".into() };
    for what in [numbering(2, false), numbers, proof] {
        let out = stamp(blank(1), &what).unwrap();
        let report = serde_json::to_string(&preflight(out).unwrap()).unwrap();
        assert!(!report.contains("\"fail\""), "{what:?}: {report}");
    }
}
