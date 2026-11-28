//! Imposing ▸ Outline all text, and the "Outline all text" option of Add bleed and Impose: every
//! glyph of an embedded font becomes a path, so the file opens in a layout program and prints
//! without its fonts. A new document is made; this one is not changed. The work is
//! `pdfcraft_prepress::outline` through the session.

use pdfcraft_engine::OutlineReport;

use crate::PdfCraftApp;

/// One line saying what outlining did.
pub(crate) fn summary(r: &OutlineReport) -> String {
    let n = r.outlined.to_string();
    if r.outlined == 0 && r.kept.is_empty() {
        crate::i18n::t("There is no text to outline.").to_string()
    } else if r.kept.is_empty() {
        crate::i18n::fmt(crate::i18n::t("All text outlined ({n} text objects)."), &[("n", &n)])
    } else {
        let kept = r.kept.len().to_string();
        crate::i18n::fmt(
            crate::i18n::t("{n} text objects outlined; {kept} left as text (Type 3 fonts, fonts that are not embedded, or clipping text)."),
            &[("n", &n), ("kept", &kept)],
        )
    }
}

/// `bytes` with their text outlined when `on`, and the line to tell the user.
pub(crate) fn apply(on: bool, bytes: Vec<u8>) -> Result<(Vec<u8>, Option<String>), String> {
    if !on {
        return Ok((bytes, None));
    }
    let (out, report) = pdfcraft_engine::outline_pdf_bytes(bytes).map_err(|e| e.to_string())?;
    Ok((out, Some(summary(&report))))
}

/// Imposing ▸ Outline all text: the active document with its text outlined, in a new tab.
pub(crate) fn run(app: &mut PdfCraftApp) {
    let Some((_, id)) = app.active_ids() else { return };
    let Some(doc) = app.session.get(id) else { return };
    let stem = doc.name.strip_suffix(".pdf").or_else(|| doc.name.strip_suffix(".PDF")).unwrap_or(&doc.name).to_owned();
    match app.session.outline_pdf(id) {
        Ok((bytes, report)) => match app.open_bytes(&format!("{stem}_OUTLINED.pdf"), None, bytes) {
            Ok(()) => app.notify(summary(&report)),
            Err(e) => app.notify_error(e),
        },
        Err(e) => app.notify_error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfcraft_engine::OutlineKept;

    #[test]
    fn the_summary_says_what_stayed_text() {
        let none = OutlineReport::default();
        assert!(summary(&none).contains("no text"));
        let all = OutlineReport { outlined: 3, glyphs: 20, kept: vec![] };
        assert!(summary(&all).contains('3') && !summary(&all).contains("left as text"));
        let some = OutlineReport { outlined: 2, glyphs: 9, kept: vec![OutlineKept { page: 1, reason: "font Type 3".into() }] };
        assert!(summary(&some).contains("1 left as text"), "{}", summary(&some));
    }

    #[test]
    fn off_leaves_the_bytes_alone_and_garbage_is_an_error() {
        let (b, say) = apply(false, b"x".to_vec()).unwrap();
        assert_eq!((b, say), (b"x".to_vec(), None));
        assert!(apply(true, b"not a pdf".to_vec()).is_err());
    }
}
