//! Harmonics (X^N) window (H-1…H-3) laid out as SA's `<file>(q)` window (UI-1, SA help
//! item25 / item11, shots item11_1…3, item94_5):
//!
//! * a full sonogram window ([`SonogramView`]) of the V × H selection raised to the power N
//!   **relative to the carrier** (`sa_analysis::involution::involution_signal`), with the
//!   normal upper toolbar and the Info overlay; its frequencies are "complex" `N·(f − fc)`;
//! * the lower bar `< << [carrier] >> >  Stⁿ  < [N] >  Control` (1–10 of the help):
//!   `<`/`>` ±1 Hz, `<<`/`>>` ±10 Hz, Stⁿ starts the calculation with the current settings
//!   (nothing recomputes by itself), `<`/`>` step N, Control draws a marker line at the
//!   frequency of the carrier field;
//! * a line is picked with the V and H markers, popup › Measurement of Freq measures it in
//!   the background; the real carrier `fc + f/N` appears as a draggable floating label
//!   (right-click removes it) and becomes Sc (PhasePlane's Carrier).
//!
//! Defaults: carrier = centre of the caller's H markers, N = 2; the first calculation runs
//! when the window opens.

use std::sync::Arc;

use eframe::egui::{self, Color32, RichText};
use sa_analysis::involution::InvolutionSignal;
use sa_core::{DocId, Selection};
use sa_dsp::involution::Normalize;

use crate::info_overlay::{self, Shared};
use crate::overview::Overview;
use crate::plot_util::{HZ_DEC, HZ_DEC_FINE, fmt_freq, fmt_hz};
use crate::sa_icons::{Icon, icon_button};
use crate::sonogram_view::{FloatLabel, SonoMode, SonogramView, ViewAction};

/// Largest N offered by the `<` / `>` buttons.
pub const MAX_N: u32 = 64;
/// Model ids of the Harmonics sonograms (kept apart from the document ids).
const MODEL_BASE: u64 = 1 << 48;

/// The significant lines of the window's X^N (`sa harmonics --n N`): shown under the bar so
/// the user sees every carrier candidate, not only the strongest line (SA article item101:
/// X^4 of a QAM-16 shows lines for 1667 and 1336 Hz, the carrier is ≈ 1336 Hz).
#[derive(Debug, Clone, PartialEq)]
pub struct HarmLines {
    /// Power N.
    pub n: u32,
    /// Candidates, strongest first.
    pub candidates: Vec<sa_analysis::involution::LineCandidate>,
    /// Several comparable lines: the strongest may not be the carrier.
    pub several: bool,
    /// Band centre (Hz).
    pub centre: Option<f64>,
    /// Br of the sidelines.
    pub br: Option<f64>,
}

impl HarmLines {
    /// From an analysis result.
    pub fn from_result(r: &sa_analysis::involution::HarmonicsResult) -> Self {
        HarmLines {
            n: r.n,
            candidates: r.candidates.clone(),
            several: r.several_lines,
            centre: r.centre.filter(|_| r.centre_clock),
            br: r.br_used,
        }
    }

    /// Tooltip: every candidate with its line, prominence and sidelines.
    pub fn details(&self) -> String {
        let mut s = format!(
            "Significant lines of X^{} (strongest first){}{}:\n",
            self.n,
            self.br
                .map(|b| format!(", sidelines N·Fc ± Br with Br {}", fmt_freq(b, HZ_DEC_FINE)))
                .unwrap_or_default(),
            self.centre
                .map(|c| format!(", band centre {}", fmt_hz(c, HZ_DEC)))
                .unwrap_or_default(),
        );
        for c in &self.candidates {
            s.push_str(&format!(
                "Fc {} (line {}): {:.1} dB{}{}{}\n",
                fmt_hz(c.carrier, HZ_DEC_FINE),
                fmt_hz(c.freq_n, HZ_DEC),
                c.prominence_db,
                c.side_db
                    .map(|(a, b)| format!(", sidelines −Br {a:.1} / +Br {b:.1} dB"))
                    .unwrap_or_default(),
                if c.at_centre { ", band centre" } else { "" },
                if c.clear { ", clear" } else { "" },
            ));
        }
        s.push_str(
            "The strongest line is not necessarily the carrier: a line whose carrier sits at \
             the centre of the band, with both sidelines, is the better candidate. Click a \
             frequency to put it into the carrier field.",
        );
        s
    }
}

/// What the window asks the app to do.
#[derive(Debug, Clone, PartialEq)]
pub enum HarmonicsAction {
    /// Stⁿ: compute the (q) signal with [`HarmonicsWin::params`].
    Compute,
    /// Measurement of Freq of the line in this selection of the (q) signal (H-3).
    Measure(Selection),
    /// An action of the sonogram body (Br / Sc typed into the overlay, Stop).
    View(Box<ViewAction>),
}

/// The lower bar's fields.
#[derive(Debug, Clone, PartialEq)]
struct Bar {
    carrier: f64,
    carrier_text: String,
    /// The carrier text was typed into since the last [`Bar::set_carrier`]: only then does
    /// leaving the field re-parse it (the display has 4 decimals, the value may have more).
    carrier_edited: bool,
    /// Where the carrier field was drawn last (tests).
    carrier_field: egui::Rect,
    n: u32,
    n_text: String,
    control: bool,
}

impl Bar {
    fn set_carrier(&mut self, v: f64) {
        self.carrier = v;
        self.carrier_text = info_overlay::num(v, 4);
        self.carrier_edited = false;
    }

    fn set_n(&mut self, n: u32) {
        self.n = n.clamp(1, MAX_N);
        self.n_text = self.n.to_string();
    }

    /// `< << [carrier] >> >  Stⁿ  < [N] >  Control`.
    fn ui(
        &mut self,
        ui: &mut egui::Ui,
        computing: bool,
        measuring: bool,
        out: &mut Vec<HarmonicsAction>,
    ) {
        ui.add_space(6.0);
        for (label, d, tip) in [
            ("<", -1.0, "Carrier − 1 Hz"),
            ("<<", -10.0, "Carrier − 10 Hz"),
        ] {
            if ui.button(label).on_hover_text(tip).clicked() {
                self.set_carrier(self.carrier + d);
            }
        }
        // Wide enough for a value `nnnnnnnnnn.nn` (U-15).
        let font = egui::FontId::monospace(13.0);
        let w = crate::ui_kit::text_field_width(ui, &font, crate::ui_kit::FREQ_FIELD_CHARS, true);
        let r = ui
            .add(
                egui::TextEdit::singleline(&mut self.carrier_text)
                    .desired_width(w)
                    .font(font),
            )
            .on_hover_text(
                "3. Frequency of the carrier (Hz) relative to which the signal is raised to the \
                 power N. Press Stⁿ to recalculate.",
            );
        self.carrier_field = r.rect;
        if r.changed() {
            self.carrier_edited = true;
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            // Esc reverts the typing: the text of the stored carrier again.
            self.set_carrier(self.carrier);
        } else if r.lost_focus() && self.carrier_edited {
            match info_overlay::parse_value(&self.carrier_text) {
                Some(v) => self.set_carrier(v),
                None => self.set_carrier(self.carrier),
            }
        }
        for (label, d, tip) in [
            (">>", 10.0, "Carrier + 10 Hz"),
            (">", 1.0, "Carrier + 1 Hz"),
        ] {
            if ui.button(label).on_hover_text(tip).clicked() {
                self.set_carrier(self.carrier + d);
            }
        }
        ui.add_space(8.0);
        let check = if computing {
            Err("the calculation is running".to_string())
        } else if measuring {
            Err("Measurement of Freq is running".to_string())
        } else {
            Ok(())
        };
        if icon_button(
            ui,
            Icon::Stn,
            "6. Stⁿ: start the calculation with the current carrier and N",
            check,
        )
        .clicked()
        {
            out.push(HarmonicsAction::Compute);
        }
        ui.add_space(4.0);
        if ui
            .add_enabled(self.n > 1, egui::Button::new("<"))
            .on_hover_text("Previous harmonic (N − 1)")
            .clicked()
        {
            self.set_n(self.n - 1);
        }
        let r = ui
            .add(
                egui::TextEdit::singleline(&mut self.n_text)
                    .desired_width(28.0)
                    .font(egui::FontId::monospace(13.0)),
            )
            .on_hover_text("8. The studied harmonic N (power)");
        if r.lost_focus() {
            match self.n_text.trim().parse::<u32>() {
                Ok(n) => self.set_n(n),
                Err(_) => self.set_n(self.n),
            }
        }
        if ui
            .add_enabled(self.n < MAX_N, egui::Button::new(">"))
            .on_hover_text("Next harmonic (N + 1)")
            .clicked()
        {
            self.set_n(self.n + 1);
        }
        ui.add_space(6.0);
        ui.checkbox(&mut self.control, "Control").on_hover_text(
            "Control: a marker line at the frequency of the carrier field; align it with the \
             line on the sonogram to read the exact carrier",
        );
    }
}

/// State of one Harmonics window.
#[derive(Debug)]
pub struct HarmonicsWin {
    /// Unique window id.
    pub id: u64,
    /// Document.
    pub doc: DocId,
    /// Title (`<document>(q)`).
    pub title: String,
    /// V × H selection of the document.
    pub sel: Selection,
    bar: Bar,
    /// Normalization before powering.
    pub normalize: Normalize,
    /// The current (q) signal.
    pub q: Option<Arc<InvolutionSignal>>,
    overview: Option<Overview>,
    /// Its sonogram.
    sono: Option<SonogramView>,
    /// V × H markers of the (q) window.
    pub qsel: Selection,
    /// Job running.
    pub computing: bool,
    /// The first calculation is due.
    pub dirty: bool,
    /// Request counter (also numbers the sonogram models).
    pub request: u64,
    /// Request that produced the current (q) signal (measurements of an older one are not
    /// labelled on the new sonogram).
    pub q_request: u64,
    /// A Measurement of Freq is running.
    pub measuring: bool,
    /// Last error.
    pub error: Option<String>,
    /// Open.
    pub open: bool,
    /// Info overlay default of new sonograms.
    pub info_default: bool,
    /// Screenshot mode: open the popup menu once the sonogram exists.
    pub force_popup: bool,
    /// Session restore: the (q) window's sonogram state and markers, applied to the next
    /// (q) signal.
    pending_sono: Option<(Option<crate::sonogram_view::SonoState>, Selection)>,
    /// Significant lines of the current X^N.
    pub lines: Option<HarmLines>,
    /// Display settings of the document's sonogram window (U-19), taken over by the first
    /// (q) sonogram; later ones keep the (q) window's own settings, a session its saved ones.
    pub inherit: Option<crate::sonogram_view::DisplaySettings>,
}

/// Session state of a Harmonics window (E-5); the (q) signal is recomputed.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HarmState {
    pub sel: Selection,
    pub carrier: f64,
    pub n: u32,
    pub control: bool,
    pub normalize: Normalize,
    pub qsel: Selection,
    /// Sonogram settings of the (q) window.
    #[serde(default)]
    pub sono: Option<crate::sonogram_view::SonoState>,
}

impl HarmonicsWin {
    /// Settings a session stores ([`HarmState`]).
    pub fn session_state(&self) -> HarmState {
        HarmState {
            sel: self.sel,
            carrier: self.bar.carrier,
            n: self.bar.n,
            control: self.bar.control,
            normalize: self.normalize,
            qsel: self.qsel,
            sono: self.sono.as_ref().map(|s| s.session_state()),
        }
    }

    /// Restore [`HarmonicsWin::session_state`]; St^n runs again with these values. The (q)
    /// window's sonogram settings apply once its signal is there.
    pub fn restore_session(&mut self, st: &HarmState) {
        self.sel = st.sel;
        if st.carrier.is_finite() {
            self.bar.set_carrier(st.carrier);
        }
        self.bar.set_n(st.n);
        self.bar.control = st.control;
        self.normalize = st.normalize;
        self.pending_sono = Some((st.sono.clone(), st.qsel));
        // A restored window keeps its own saved settings (or the defaults), not the parent's.
        self.inherit = None;
        self.dirty = true;
    }

    /// New window on `sel` of document `doc`; carrier = centre of the H markers, N = 2.
    pub fn new(id: u64, doc: DocId, title: String, sel: Selection, carrier: f64) -> HarmonicsWin {
        let mut bar = Bar {
            carrier,
            carrier_text: String::new(),
            carrier_edited: false,
            carrier_field: egui::Rect::NOTHING,
            n: 2,
            n_text: String::new(),
            control: false,
        };
        bar.set_carrier(carrier);
        bar.set_n(2);
        HarmonicsWin {
            id,
            doc,
            title,
            sel,
            bar,
            normalize: Normalize::Magnitude,
            q: None,
            overview: None,
            sono: None,
            qsel: Selection::default(),
            computing: false,
            dirty: true,
            request: 0,
            q_request: 0,
            measuring: false,
            error: None,
            open: true,
            info_default: false,
            force_popup: false,
            pending_sono: None,
            lines: None,
            inherit: None,
        }
    }

    /// Set the carrier field and N (screenshot mode / scripting).
    pub fn set_bar(&mut self, carrier: Option<f64>, n: Option<u32>) {
        if let Some(c) = carrier.filter(|c| c.is_finite()) {
            self.bar.set_carrier(c);
        }
        if let Some(n) = n {
            self.bar.set_n(n);
        }
    }

    /// `(N, carrier, normalization)` of the next calculation.
    pub fn params(&self) -> (u32, f64, Normalize) {
        (self.bar.n, self.bar.carrier, self.normalize)
    }

    /// The (q) window's sonogram (tests: the user's own edits).
    #[cfg(test)]
    pub fn sono_mut(&mut self) -> Option<&mut SonogramView> {
        self.sono.as_mut()
    }

    /// GPU model id of the current sonogram.
    pub fn model_id(&self) -> Option<u64> {
        self.sono.as_ref().map(|s| s.model_id())
    }

    /// `true` when nothing is pending (screenshot mode).
    pub fn is_settled(&self) -> bool {
        !self.computing
            && !self.dirty
            && !self.measuring
            && self.sono.as_ref().is_none_or(|s| s.is_settled())
    }

    /// `true` while the sonogram computes tiles.
    pub fn is_computing(&self) -> bool {
        self.sono.as_ref().is_some_and(|s| s.is_computing())
    }

    /// A new (q) signal arrived: a new sonogram with the previous toolbar settings. Returns
    /// the GPU model id of the replaced sonogram (to release).
    pub fn set_result(
        &mut self,
        q: InvolutionSignal,
        overview: Overview,
        lines: Option<HarmLines>,
        ctx: &egui::Context,
    ) -> Option<u64> {
        self.lines = lines;
        self.computing = false;
        self.q_request = self.request;
        self.error = None;
        let info = q.signal.info.clone();
        let model = MODEL_BASE + (self.id << 16) + (self.request & 0xffff);
        let mut sono = SonogramView::new(model, q.signal.samples.clone(), info, ctx);
        sono.mode = SonoMode::Harmonics;
        sono.harm_map = Some((q.carrier, q.n));
        sono.info_on = self.info_default;
        let old = self.sono.take();
        if let Some(o) = &old {
            sono.adopt_settings(o);
        } else if let Some(d) = &self.inherit {
            // X^N changes the levels: the automatic level, not a fixed Top.
            sono.inherit_display(d, false);
        }
        if std::mem::take(&mut self.force_popup) {
            sono.force_popup = true;
        }
        self.qsel = Selection::default();
        if let Some((st, qsel)) = self.pending_sono.take() {
            if let Some(st) = st {
                sono.restore_session(&st);
            }
            self.qsel = qsel;
        }
        self.sono = Some(sono);
        self.q = Some(Arc::new(q));
        self.overview = Some(overview);
        old.map(|o| o.model_id())
    }

    /// Measurement of Freq of the (q) window finished: `f_w` Hz of the (q) signal of request
    /// `q_request`, `fc` the real carrier computed by the job from that signal. Adds the
    /// floating label if the signal is still the one shown; returns `true` if it was.
    pub fn measured(&mut self, q_request: u64, f_w: f64, fc: f64) -> bool {
        self.measuring = false;
        if q_request != self.q_request {
            return false;
        }
        let Some(q) = self.q.as_ref() else {
            return false;
        };
        let sr = q.signal.info.sample_rate;
        let t = self
            .qsel
            .time
            .map_or(q.signal.info.duration_secs() / 2.0, |(a, b)| {
                a.max(b) as f64 / sr
            });
        if let Some(s) = &mut self.sono {
            s.labels.push(FloatLabel {
                t,
                f: f_w,
                text: fmt_hz(fc, HZ_DEC_FINE),
                offset: egui::vec2(6.0, 0.0),
            });
        }
        true
    }

    /// Draw the window.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        render_ok: bool,
        busy: Option<(&str, f32)>,
        shared: &Shared,
    ) -> Vec<HarmonicsAction> {
        let mut out = Vec::new();
        if self.dirty && !self.computing {
            self.dirty = false;
            self.computing = true;
            out.push(HarmonicsAction::Compute);
        }
        let computing = self.computing;
        let measuring = self.measuring;
        match (self.sono.as_mut(), self.q.as_ref(), self.overview.as_ref()) {
            (Some(sono), Some(q), Some(ov)) => {
                // Control: the carrier field's frequency in the (q) domain, N·(fc' − fc).
                sono.control_hz = self
                    .bar
                    .control
                    .then(|| f64::from(q.n) * (self.bar.carrier - q.carrier));
                sono.measure_block = if computing {
                    Some("Stⁿ is calculating a new signal".into())
                } else if measuring {
                    Some("a Measurement of Freq is running".into())
                } else {
                    None
                };
                let bar = &mut self.bar;
                let acts = sono.ui_with(
                    ui,
                    &mut self.qsel,
                    ov,
                    render_ok,
                    busy,
                    shared,
                    &mut |v, ui, sel, busy, actions| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            v.zoom_tools(ui, sel, busy, actions);
                            bar.ui(ui, computing, measuring, &mut out);
                        });
                    },
                );
                // The (q) markers are not tracked by Undo: marker moves from pans (U-13)
                // need no bookkeeping.
                let _ = sono.take_marker_follow();
                for a in acts {
                    match a {
                        ViewAction::MeasureFreq => {
                            self.measuring = true;
                            out.push(HarmonicsAction::Measure(self.qsel));
                        }
                        a
                        @ (ViewAction::SetBr(_) | ViewAction::SetSc(_) | ViewAction::StopJobs) => {
                            out.push(HarmonicsAction::View(Box::new(a)))
                        }
                        _ => {}
                    }
                }
            }
            _ => {
                let h = (ui.available_height() - 40.0).max(80.0);
                ui.allocate_ui(egui::vec2(ui.available_width(), h), |ui| {
                    ui.centered_and_justified(|ui| {
                        if computing {
                            ui.spinner();
                        } else {
                            ui.label(RichText::new("Press Stⁿ to calculate").weak());
                        }
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    self.bar.ui(ui, computing, measuring, &mut out);
                });
            }
        }
        if let Some(l) = &self.lines {
            let axis = self.q.as_ref().map(|q| (q.carrier, q.n));
            lines_row(ui, l, axis, &mut self.bar);
        }
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).color(crate::ui_kit::error_text(ui.visuals())));
        }
        if out.contains(&HarmonicsAction::Compute) {
            self.computing = true;
        }
        out
    }
}

/// The candidates under the bar: each carrier is a link that sets the carrier field.
/// `axis`: `(carrier, N)` of the shown (q) signal, explained at the start of the row (its 0 Hz
/// is the carrier field, its frequencies are N times the offset from it).
fn lines_row(ui: &mut egui::Ui, l: &HarmLines, axis: Option<(f64, u32)>, bar: &mut Bar) {
    let tip = l.details();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if let Some((c, n)) = axis {
            ui.label(
                RichText::new(format!(
                    "Axis: {n}·(f − {c}), 0 Hz = carrier field  ·",
                    c = fmt_freq(c, HZ_DEC),
                ))
                .small()
                .weak(),
            )
            .on_hover_text(
                "The (q) window shows the selection raised to the power N relative to the \
                 carrier field: a component at f of the signal appears at N·(f − carrier), so \
                 the carrier field is at 0 Hz and every offset is N times larger. The Info \
                 overlay and the cursor read-out also show the original frequency \
                 (carrier + f/N); Measurement of Freq gives the real carrier.",
            );
        }
        ui.label(
            RichText::new(format!("X^{} lines → Fc:", l.n))
                .small()
                .weak(),
        )
        .on_hover_text(&tip);
        if l.candidates.is_empty() {
            ui.label(RichText::new("none").small().weak());
        }
        for c in l.candidates.iter().take(4) {
            let mut t = RichText::new(format!(
                "{}{}",
                fmt_freq(c.carrier, HZ_DEC),
                if c.at_centre { " (centre)" } else { "" }
            ))
            .small()
            .color(crate::ui_kit::link_text(ui.visuals()));
            if c.at_centre {
                t = t.strong();
            }
            if ui
                .link(t)
                .on_hover_text(format!(
                    "Put {} into the carrier field (then Stⁿ)\n\n{tip}",
                    fmt_hz(c.carrier, HZ_DEC_FINE)
                ))
                .clicked()
            {
                bar.set_carrier(c.carrier);
            }
        }
        if l.several {
            ui.label(
                RichText::new("several lines: the strongest may not be the carrier")
                    .small()
                    .color(Color32::from_rgb(190, 120, 20)),
            )
            .on_hover_text(&tip);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_bar_steps() {
        let sel = Selection::default().with_freq(1000.0, 2164.0);
        let mut w = HarmonicsWin::new(1, DocId(1), "a(q)".into(), sel, 1582.0);
        assert_eq!(w.params(), (2, 1582.0, Normalize::Magnitude));
        assert!(w.dirty && !w.is_settled());
        w.bar.set_carrier(w.bar.carrier + 10.0);
        w.bar.set_n(0);
        assert_eq!(w.params().0, 1);
        w.bar.set_n(1000);
        assert_eq!(w.params().0, MAX_N);
        assert_eq!(w.params().1, 1592.0);
        assert_eq!(w.bar.carrier_text, "1592");
        // No (q) signal yet: no label.
        assert!(!w.measured(0, 10.0, 1600.0));
        assert!(!w.measuring);
    }

    /// The lines row lists every candidate with its implied carrier; a click puts it into
    /// the carrier field (SA article item101: X^4 lines for 1667 and 1336 Hz).
    #[test]
    fn lines_row_and_carrier_link() {
        let c = |carrier: f64, at_centre: bool, chosen: bool, prom: f64| {
            sa_analysis::involution::LineCandidate {
                freq_n: 4.0 * carrier,
                carrier,
                prominence_db: prom,
                snr_db: 20.0,
                clear: false,
                side_db: Some((7.5, 12.1)),
                at_centre,
                chosen,
            }
        };
        let l = HarmLines {
            n: 4,
            candidates: vec![c(1668.8, false, true, 17.0), c(1336.15, true, false, 16.6)],
            several: true,
            centre: Some(1369.6),
            br: Some(1336.05),
        };
        let d = l.details();
        assert!(d.contains("1668.8") && d.contains("1336.15") && d.contains("band centre"));
        let mut w = HarmonicsWin::new(1, DocId(1), "t(q)".into(), Selection::default(), 1500.0);
        w.set_bar(Some(1336.15), Some(12));
        assert_eq!(w.params().0, 12);
        assert!((w.params().1 - 1336.15).abs() < 1e-9);
        // The row draws (labels, links, the warning) without a (q) signal yet.
        w.lines = Some(l);
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            lines_row(ui, w.lines.as_ref().unwrap(), Some((1500.0, 4)), &mut w.bar);
        });
        out.textures_delta.clear();
    }

    /// U-16: the Carrier field shows 4 decimals; leaving it without typing keeps the full
    /// carrier, typing still sets it.
    #[test]
    fn carrier_field_unedited_keeps_full_precision() {
        use crate::ui_kit::harness::Harness;
        use eframe::egui::PointerButton;
        let mut w = HarmonicsWin::new(1, DocId(1), "a(q)".into(), Selection::default(), 1500.0);
        w.set_bar(Some(1_336.123_456_7), None);
        let mut h = Harness::new();
        let mut out = Vec::new();
        let mut f = |ui: &mut egui::Ui| w.bar.ui(ui, false, false, &mut out);
        h.frame(Vec::new(), &mut f);
        let at = w.bar.carrier_field.center();
        assert_eq!(w.bar.carrier_text, "1336.1235");
        let mut f = |ui: &mut egui::Ui| w.bar.ui(ui, false, false, &mut out);
        h.click(at, PointerButton::Primary, &mut f);
        h.click(Harness::nowhere(), PointerButton::Primary, &mut f);
        h.frame(Vec::new(), &mut f);
        assert_eq!(w.params().1, 1_336.123_456_7);
        // A typed value is taken.
        let mut f = |ui: &mut egui::Ui| w.bar.ui(ui, false, false, &mut out);
        h.click(at, PointerButton::Primary, &mut f);
        h.key(egui::Key::End, &mut f);
        h.key(egui::Key::Backspace, &mut f);
        h.click(Harness::nowhere(), PointerButton::Primary, &mut f);
        h.frame(Vec::new(), &mut f);
        assert_eq!(w.params().1, 1336.123);
        // Typing then Esc reverts: the carrier and its text stay.
        let mut f = |ui: &mut egui::Ui| w.bar.ui(ui, false, false, &mut out);
        h.click(at, PointerButton::Primary, &mut f);
        h.key(egui::Key::End, &mut f);
        h.frame(vec![egui::Event::Text("9".into())], &mut f);
        h.key(egui::Key::Escape, &mut f);
        h.frame(Vec::new(), &mut f);
        assert_eq!(w.params().1, 1336.123);
        assert_eq!(w.bar.carrier_text, "1336.123");
        assert!(!w.bar.carrier_edited);
    }

    /// A measurement of an older (q) signal (St^n pressed meanwhile) is not labelled on the
    /// new sonogram; one of the current signal is.
    #[test]
    fn stale_measurement_is_not_labelled() {
        let ctx = egui::Context::default();
        let sel = Selection::default().with_freq(1000.0, 2000.0);
        let mut w = HarmonicsWin::new(7, DocId(1), "a(q)".into(), sel, 1500.0);
        let q = |carrier: f64| InvolutionSignal {
            signal: sa_core::Signal::new(
                vec![sa_core::Complex32::new(1.0, 0.0); 4096].into(),
                4000.0,
                "q",
            ),
            n: 2,
            carrier,
            range: (0, 4096),
            band: (1000.0, 2000.0),
        };
        w.request = 1;
        let ov = crate::overview::compute(&q(1500.0).signal.samples, 4000.0, 16);
        w.set_result(q(1500.0), ov.clone(), None, &ctx);
        assert_eq!(w.q_request, 1);
        // Measurement started on request 1, then St^n (request 2) finished first.
        w.measuring = true;
        w.request = 2;
        w.set_result(q(1510.0), ov, None, &ctx);
        assert!(!w.measured(1, 20.0, 1510.0));
        assert!(!w.measuring);
        assert!(w.sono.as_ref().unwrap().labels.is_empty());
        assert!(w.measured(2, 20.0, 1520.0));
        assert_eq!(w.sono.as_ref().unwrap().labels.len(), 1);
        assert_eq!(w.sono.as_ref().unwrap().labels[0].text, "1520.000 Hz");
    }
}
