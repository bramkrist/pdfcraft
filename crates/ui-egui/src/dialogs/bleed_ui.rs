//! Imposing ▸ Add bleed: every page grows by the bleed on each side, filled by mirroring its edge
//! or by scaling the page up, and gets a `TrimBox` at its old edge. A new document is made; this
//! one is not changed. The work is `pdfcraft-impose`'s `add_bleed` through the session.

use pdfcraft_engine::impose::{AddBleed, BleedMethod, EdgeParams};
use pdfcraft_engine::print::Content;

use crate::theme::Tokens;
use crate::units::Unit;
use crate::{PdfCraftApp, theme, widgets};

const MM: f64 = 72.0 / 25.4;

/// Dialog state. Lengths are in points.
#[derive(Clone, Debug, PartialEq)]
pub struct BleedDraft {
    /// The same bleed on every side.
    pub amount: f64,
    /// Left, bottom, right, top, when the sides differ.
    pub sides: [f64; 4],
    pub per_side: bool,
    pub method: BleedMethod,
    /// Smart bleed: cover thin white strips along the page edges (only when mirroring).
    pub smart: bool,
    /// Turn all text of the new document into outlines.
    pub outline_text: bool,
    /// What the last "Check the edges" found, one line per strip (`None` before a check).
    pub report: Option<Vec<String>>,
}

impl Default for BleedDraft {
    fn default() -> Self {
        Self { amount: 3.0 * MM, sides: [3.0 * MM; 4], per_side: false, method: BleedMethod::Mirror, smart: false, outline_text: false, report: None }
    }
}

impl BleedDraft {
    pub fn spec(&self) -> AddBleed {
        let amount = if self.per_side { self.sides } else { [self.amount; 4] };
        AddBleed { amount, method: self.method }
    }

    /// Whether the edge strips are covered on Finish: only a mirrored bleed can cover them.
    pub fn smart_active(&self) -> bool {
        self.smart && self.method == BleedMethod::Mirror
    }

    /// Whether Finish has anything to add.
    pub fn adds_bleed(&self) -> bool {
        self.spec().amount.iter().any(|a| a.is_finite() && *a > 0.0)
    }
}

fn length(ui: &mut egui::Ui, v: &mut f64, unit: Unit) {
    let k = unit.per_point();
    let mut shown = *v * k;
    let r = ui.add(
        egui::DragValue::new(&mut shown)
            .speed(unit.speed() / 5.0)
            .range(0.0..=500.0 * k)
            .max_decimals(unit.decimals() + 2)
            .suffix(format!(" {}", unit.label())),
    );
    if r.changed() && shown.is_finite() {
        *v = (shown / k).max(0.0);
    }
}

/// Draw the dialog body; returns (finish, cancel).
pub(crate) fn body(ui: &mut egui::Ui, app: &mut PdfCraftApp, _t: &Tokens) -> (bool, bool) {
    if app.active_ids().is_none() {
        return (false, true);
    }
    let unit = app.units;
    let d = &mut app.bleed_draft;
    let mut check = false;
    ui.label(egui::RichText::new(tl!("Add bleed")).font(theme::semibold(18.0)));
    ui.label(egui::RichText::new(tl!("A new document is made; this one is not changed.")).weak());
    ui.add_space(8.0);
    egui::Grid::new("bleed-grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
        ui.label(tl!("Bleed to add"));
        ui.vertical(|ui| {
            ui.add_enabled_ui(!d.per_side, |ui| length(ui, &mut d.amount, unit));
            ui.add(widgets::checkbox(&mut d.per_side, tl!("Set each side on its own")));
        });
        ui.end_row();
        if d.per_side {
            for (i, label) in [tl!("Left"), tl!("Bottom"), tl!("Right"), tl!("Top")].into_iter().enumerate() {
                ui.label(label);
                length(ui, &mut d.sides[i], unit);
                ui.end_row();
            }
        }
        ui.label(tl!("Fill the bleed by"));
        ui.vertical(|ui| {
            widgets::radio_value(ui, &mut d.method, BleedMethod::Mirror, tl!("Mirroring the edge (the artwork continues as its own reflection)"));
            widgets::radio_value(ui, &mut d.method, BleedMethod::Scale, tl!("Enlarging the page (the trim crops into the artwork)"));
        });
        ui.end_row();
        ui.label(tl!("Smart edges"));
        ui.vertical(|ui| {
            ui.add_enabled_ui(d.method == BleedMethod::Mirror, |ui| {
                ui.add(widgets::checkbox(&mut d.smart, tl!("Cover thin white gaps along the page edges (up to 1 mm)")));
            });
            if d.method != BleedMethod::Mirror {
                ui.label(egui::RichText::new(tl!("Needs the mirrored bleed.")).weak());
            }
            if widgets::pill_button(ui, tl!("Check the edges"), false).clicked() {
                check = true;
            }
            if let Some(lines) = &d.report {
                for l in lines {
                    ui.label(egui::RichText::new(l).weak());
                }
            }
        });
        ui.end_row();
        ui.label(tl!("Text"));
        ui.add(widgets::checkbox(&mut d.outline_text, tl!("Outline all text (opens without its fonts)")));
        ui.end_row();
    });
    ui.add_space(10.0);
    if check {
        check_edges(app);
        return (false, false);
    }
    let d = &app.bleed_draft;
    let (mut go, mut cancel) = (false, false);
    ui.horizontal(|ui| {
        go = ui.add_enabled(d.adds_bleed(), |ui: &mut egui::Ui| widgets::pill_button(ui, tl!("Finish"), true)).clicked();
        cancel = widgets::pill_button(ui, tl!("Cancel"), false).clicked();
    });
    (go, cancel)
}

const MAX_LINES: usize = 6;

/// Look for thin white strips along the edges and keep a short report for the dialog.
fn check_edges(app: &mut PdfCraftApp) {
    let Some((_, id)) = app.active_ids() else { return };
    let found = app.session.edge_defects(id, &EdgeParams::default(), Content::DocumentAndMarkups);
    let lines = match found {
        Err(e) => vec![e.to_string()],
        Ok(pages) => {
            let mut lines: Vec<String> = Vec::new();
            let mut total = 0usize;
            for p in &pages {
                for d in &p.defects {
                    total += 1;
                    if lines.len() < MAX_LINES {
                        let side = match d.side {
                            pdfcraft_engine::impose::Side::Left => tl!("left"),
                            pdfcraft_engine::impose::Side::Bottom => tl!("bottom"),
                            pdfcraft_engine::impose::Side::Right => tl!("right"),
                            pdfcraft_engine::impose::Side::Top => tl!("top"),
                        };
                        let page = (p.page + 1).to_string();
                        let width = format!("{:.2}", d.width() / MM);
                        let template = if d.touches_edge() {
                            tl!("Page {page}, {side}: white at the edge, {width} mm")
                        } else {
                            tl!("Page {page}, {side}: white line inside, {width} mm")
                        };
                        lines.push(crate::i18n::fmt(template, &[("page", &page), ("side", side), ("width", &width)]));
                    }
                }
            }
            if total == 0 {
                lines.push(tl!("No thin white strips found.").to_string());
            } else if total > lines.len() {
                let more = (total - lines.len()).to_string();
                lines.push(crate::i18n::fmt(tl!("… and {more} more"), &[("more", &more)]));
            }
            lines
        }
    };
    app.bleed_draft.report = Some(lines);
}

/// Make the new document with the bleed added and open it.
pub(crate) fn finish(app: &mut PdfCraftApp) {
    let Some((_, id)) = app.active_ids() else { return };
    let Some(doc) = app.session.get(id) else { return };
    let stem = doc.name.strip_suffix(".pdf").or_else(|| doc.name.strip_suffix(".PDF")).unwrap_or(&doc.name).to_owned();
    let spec = app.bleed_draft.spec();
    let made = if app.bleed_draft.smart_active() {
        app.session
            .bleed_smart_pdf(id, &spec, &EdgeParams::default(), true, Content::DocumentAndMarkups)
            .map(|(b, found)| (b, found.iter().map(|p| p.defects.len()).sum::<usize>()))
    } else {
        app.session.bleed_pdf(id, &spec, Content::DocumentAndMarkups).map(|b| (b, 0))
    }
    .map_err(|e| e.to_string());
    match made {
        Ok((bytes, covered)) => {
            let (bytes, said) = match crate::outline_ui::apply(app.bleed_draft.outline_text, bytes) {
                Ok(done) => done,
                Err(e) => return app.notify_error(e),
            };
            if let Err(e) = app.open_bytes(&format!("{stem}_BLEED.pdf"), None, bytes) {
                return app.notify_error(e);
            }
            let mut lines: Vec<String> = Vec::new();
            if covered > 0 {
                lines.push(crate::i18n::fmt(tl!("{n} edge strips covered"), &[("n", &covered.to_string())]));
            }
            lines.extend(said);
            if !lines.is_empty() {
                app.notify(lines.join(" "));
            }
        }
        Err(e) => app.notify_error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_three_millimetres_mirrored_on_every_side() {
        let d = BleedDraft::default();
        assert!(d.adds_bleed());
        let spec = d.spec();
        assert_eq!(spec.method, BleedMethod::Mirror);
        assert!(spec.amount.iter().all(|a| (a - 3.0 * MM).abs() < 1e-9));
    }

    #[test]
    fn smart_edges_need_the_mirrored_bleed() {
        let mut d = BleedDraft { smart: true, ..Default::default() };
        assert!(d.smart_active());
        d.method = BleedMethod::Scale;
        assert!(!d.smart_active());
        assert!(!BleedDraft::default().smart_active());
    }

    #[test]
    fn each_side_on_its_own_replaces_the_single_amount() {
        let d = BleedDraft { per_side: true, sides: [1.0, 2.0, 3.0, 4.0], amount: 99.0, ..Default::default() };
        assert_eq!(d.spec().amount, [1.0, 2.0, 3.0, 4.0]);
        let none = BleedDraft { amount: 0.0, ..Default::default() };
        assert!(!none.adds_bleed());
        let nan = BleedDraft { amount: f64::NAN, ..Default::default() };
        assert!(!nan.adds_bleed());
    }
}
