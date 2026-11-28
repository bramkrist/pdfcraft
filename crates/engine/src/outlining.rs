//! Outline all text: every glyph of an embedded font becomes a path, so the file prints and opens
//! in a layout program without its fonts (`pdfcraft_prepress::outline`).

use pdfcraft_cos::{SaveOptions, write_full};
pub use pdfcraft_prepress::outline::{Kept, OutlineReport};

use crate::{DocId, EditError, Session, guard};

/// Turn the text of the finished PDF `pdf` into outlines; what cannot be (Type 3 fonts, fonts that
/// are not embedded, clipping text) stays text and is listed in the report. Never panics: a file
/// the interpreter cannot read gives an error and the caller keeps its own copy.
pub fn outline_pdf_bytes(pdf: Vec<u8>) -> Result<(Vec<u8>, OutlineReport), EditError> {
    guard(|| pdfcraft_prepress::outline::outline_text(pdf)).map_err(EditError::Print)?.map_err(EditError::Print)
}

impl Session {
    /// Document `id` as a new PDF with its text outlined. The same permissions and layer rules apply
    /// as for [`Session::impose_pdf`]; encryption is not carried over.
    pub fn outline_pdf(&self, id: DocId) -> Result<(Vec<u8>, OutlineReport), EditError> {
        let cos = self.imposition_source(id)?;
        let bytes = write_full(&cos, &SaveOptions::default()).map_err(|e| EditError::Write(e.to_string()))?;
        outline_pdf_bytes(bytes)
    }
}
