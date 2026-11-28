//! Smart bleed: the thin white strips along the edges of each page, found on a rendering of the
//! page as the press would print it (`pdfcraft_impose::find_edge_defects`).

use std::sync::Arc;

use pdfcraft_impose::{Defect, EdgeParams, EdgeRaster, find_edge_defects};
use pdfcraft_render::{PRINT_TAG, PageRenderer, RenderConfig, RenderRequest, effective_scale};

/// What the scan looks at: a strip of 0.2 mm is three pixels wide at this.
const SCAN_SCALE: f32 = 600.0 / 72.0;

/// The strips found on one page.
#[derive(Clone, Debug, PartialEq)]
pub struct PageEdges {
    /// The page, 0-based.
    pub page: usize,
    pub defects: Vec<Defect>,
}

/// The strips on every page of `src` that has any, in page order. `config` renders them, onto
/// white paper (what is not painted reads as a gap, as it prints).
pub(crate) fn scan_edges(
    src: &pdfcraft_cos::Document,
    config: &RenderConfig,
    content: pdfcraft_print::Content,
    params: &EdgeParams,
) -> Result<Vec<PageEdges>, String> {
    let sizes = pdfcraft_print::page_sizes(src);
    // The scan sees what prints: annotations that don't print are gone from this copy.
    let mut view = src.clone();
    pdfcraft_print::keep_printed(&mut view, content);
    let bytes = pdfcraft_cos::write_incremental(&view, &pdfcraft_cos::SaveOptions::default()).map_err(|e| e.to_string())?;
    let mut renderer = PageRenderer::new(Arc::new(bytes), RenderConfig { transparent: false, hide_comments: false, ..config.clone() });
    let mut found = Vec::new();
    for (page, &size) in sizes.iter().enumerate() {
        let label = page.saturating_add(1);
        if !(size.0.is_finite() && size.1.is_finite() && size.0 > 0.0 && size.1 > 0.0) {
            return Err(format!("page {label} has no size to scan"));
        }
        let scale = effective_scale(size.0 as f32, size.1 as f32, SCAN_SCALE);
        let rendered = renderer.render(RenderRequest { page, scale, tag: PRINT_TAG, ..Default::default() });
        if let Some(e) = rendered.error {
            return Err(format!("page {label}: {e}"));
        }
        let raster = EdgeRaster { width: rendered.width as usize, height: rendered.height as usize, rgba: &rendered.rgba, straight: false, size };
        let defects = find_edge_defects(&raster, params);
        if !defects.is_empty() {
            found.push(PageEdges { page, defects });
        }
    }
    Ok(found)
}

/// `found` as the per-page lists `pdfcraft_impose::add_bleed_with` takes, for `pages` pages.
pub(crate) fn fixes(found: &[PageEdges], pages: usize) -> Vec<Vec<Defect>> {
    let mut out = vec![Vec::new(); pages];
    for p in found {
        if let Some(slot) = out.get_mut(p.page) {
            slot.clone_from(&p.defects);
        }
    }
    out
}
