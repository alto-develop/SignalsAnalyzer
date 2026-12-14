//! Spectrum window (SP-1, SP-2): averaged high-resolution power spectrum of the V fragment
//! of a document, with SizeFFT up to 2²⁰, zero-padding, WinF, overlap, mean / max-hold,
//! dB or linear scale, two frequency markers Fl/Fu with dF, cursor readout, a peak list, and
//! "Measurement of Freq" on the marker range (C-3). Recomputed as a background job whenever a
//! parameter changes; the old curve stays visible meanwhile.
//!
//! U-17: opened from Tools ▸ Spectrum or the Spectrum icon of the sonogram's lower toolbar.
//! Fl/Fu follow the source's H markers one way ([`SpectrumWin::sync_h`]): on opening they are
//! the H markers (when on), and every later change of the H markers (drag, new selection,
//! Undo / Redo, scale drag, pan-follow) sets them again. Both axes are the signal's frequency
//! in Hz (two-sided, negative frequencies included, for I/Q), so the values are copied as they
//! are. H markers turned off keep Fl/Fu; moving Fl/Fu never touches the H markers. The
//! window's H band (Zoom to H, the band of the peak list) is the latest H markers seen; the
//! peaks are picked again from the computed spectrum (a background job, no new FFT) once the
//! H markers stop moving.

use std::sync::Arc;

use crate::loader::SpectrumPeaks;
use eframe::egui::{self, Color32, PointerButton, RichText};
use egui_plot::{Line, Plot, PlotPoint, Span, VLine};
use sa_core::{DocId, Selection};
use sa_dsp::WindowKind;
use sa_dsp::spectrum::{
    Averaging, MAX_FFT_LEN, MAX_SEGMENT, PeakRanking, PowerSpectrum, SpectralPeak, WelchParams,
};

use crate::plot_cursor::{PlotDrag, PlotHit};
use crate::plot_util::{HZ_DEC_FINE, fmt_freq, fmt_hz, max_pool};

/// What the spectrum window asks the app to do.
#[derive(Debug, Clone, PartialEq)]
pub enum SpectrumAction {
    /// Compute (again) with the current parameters.
    Recompute,
    /// Measurement of Freq on the source document in this selection (V range + band).
    Measure(Selection),
    /// Pick the peak lists of the current result again inside this band (U-17: the H markers
    /// moved); no new FFT.
    RepickPeaks(Option<(f64, f64)>),
}

/// Rest time of the H markers before the peaks are picked again (U-17), s.
pub const REPICK_DELAY_S: f64 = 0.2;

/// Hover hint of the Spectrum icon and of Tools ▸ Spectrum (U-17).
pub const SPECTRUM_TIP: &str = "Spectrum: averaged high-resolution spectrum of the fragment \
     between the V markers (whole signal without V markers), zoomed to the H band; its Fl/Fu \
     markers, Zoom to H and the peak list follow the H markers";

/// Can a Spectrum window be opened (U-17: the icon and Tools ▸ Spectrum agree)? It needs a
/// document window (`has_view`); the V markers are optional (whole signal without them).
pub fn spectrum_check(has_view: bool) -> Result<(), String> {
    if has_view {
        Ok(())
    } else {
        Err("open a signal window first".to_string())
    }
}

/// State of one Spectrum window.
#[derive(Debug)]
pub struct SpectrumWin {
    /// Unique window id.
    pub id: u64,
    /// Source document.
    pub doc: DocId,
    /// Window title.
    pub title: String,
    /// V range (and H band, used for the initial zoom and the peak list) of the source.
    pub sel: Selection,
    /// Parameters.
    pub params: WelchParams,
    /// Last result.
    pub result: Option<Arc<PowerSpectrum>>,
    /// A job is running.
    pub computing: bool,
    /// Last error.
    pub error: Option<String>,
    /// Parameters changed since the last computation.
    pub dirty: bool,
    /// Window open.
    pub open: bool,
    /// Number of the latest computation request (older results are dropped).
    pub request: u64,
    all_peaks: SpectrumPeaks,
    ranking: PeakRanking,
    markers: Option<(f64, f64)>,
    /// Fl/Fu hidden by a double-click (U-2).
    marker_stash: Option<(f64, f64)>,
    drag: Option<f64>,
    /// Both markers dragged on the frequency scale (U-5): markers and frequency at the press.
    move_both: Option<((f64, f64), f64)>,
    /// The full-view button was pressed (U-3).
    full_now: bool,
    npeaks: usize,
    peaks: Vec<SpectralPeak>,
    linear: bool,
    beta: f64,
    pending_x: Option<(f64, f64)>,
    readout: String,
    /// Screen rectangle of the plot in the last frame (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    last_plot: egui::Rect,
    /// Visible frequency range in the last frame (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    last_x: (f64, f64),
    zoomed_once: bool,
    /// Frequency range of the spectrum in the last frame: a pan is only a view move on the
    /// same range (U-13; a new result with another range is not a pan).
    last_full: Option<(f64, f64)>,
    /// The source's H markers last seen by [`SpectrumWin::sync_h`] (U-17); `None`: not seen
    /// yet (a restored session), the first look only records them.
    last_h: Option<Option<(f64, f64)>>,
    /// The latest H band of the source (U-17): Zoom to H and the band of the peak list. The
    /// H band at opening until the H markers change; H markers turned off keep it.
    h_band: Option<(f64, f64)>,
    /// The H markers changed since the last frame ([`SpectrumWin::sync_h`]); [`SpectrumWin::ui`]
    /// turns it into `h_changed_at`.
    h_changed: bool,
    /// Time (egui input time, s) of the last H change: the peaks are picked again only
    /// [`REPICK_DELAY_S`] after it, with no pointer button down (a drag in progress).
    h_changed_at: f64,
    /// Band the current peak lists were picked in.
    peaks_band: Option<(f64, f64)>,
    /// Band of the running spectrum job's peak lists.
    job_band: Option<(f64, f64)>,
    /// A peak re-pick job is running.
    peaks_pending: bool,
    /// Annotations of the source document (F-11) and the time span (s) of the fragment this
    /// spectrum is of, set by the app every frame; drawn when Options ▸ Show annotations is on.
    annotations: Option<(Arc<sa_core::AnnotationSet>, (f64, f64))>,
}

/// Session state of a Spectrum window (E-5); the spectrum is recomputed.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SpectrumState {
    pub sel: Selection,
    pub params: WelchParams,
    /// Peak list ranked by level (else by prominence).
    pub by_level: bool,
    pub markers: Option<(f64, f64)>,
    pub npeaks: usize,
    pub linear: bool,
    pub beta: f64,
}

impl SpectrumWin {
    /// Settings a session stores ([`SpectrumState`]).
    pub fn session_state(&self) -> SpectrumState {
        SpectrumState {
            // The latest H band (U-17), so a restored window starts on it.
            sel: Selection {
                freq: self.h_band,
                ..self.sel
            },
            params: self.params,
            by_level: self.ranking == PeakRanking::Level,
            markers: self.markers,
            npeaks: self.npeaks,
            linear: self.linear,
            beta: self.beta,
        }
    }

    /// Restore [`SpectrumWin::session_state`]; the spectrum is computed again.
    pub fn restore_session(&mut self, st: &SpectrumState) {
        self.sel = st.sel;
        self.h_band = st.sel.freq;
        self.params = st.params;
        self.ranking = if st.by_level {
            PeakRanking::Level
        } else {
            PeakRanking::Prominence
        };
        self.markers = st.markers;
        // The restored Fl/Fu stay until the H markers change after the restore (U-17).
        self.last_h = None;
        self.npeaks = st.npeaks.clamp(1, 50);
        self.linear = st.linear;
        if st.beta.is_finite() {
            self.beta = st.beta;
        }
        self.dirty = true;
    }

    /// New window for the selection `sel` of document `doc`; Fl/Fu start at its H markers
    /// (U-17).
    pub fn new(id: u64, doc: DocId, title: String, sel: Selection) -> SpectrumWin {
        SpectrumWin {
            id,
            doc,
            title,
            sel,
            params: WelchParams::default(),
            result: None,
            computing: false,
            error: None,
            dirty: true,
            open: true,
            request: 0,
            all_peaks: SpectrumPeaks::default(),
            ranking: PeakRanking::Prominence,
            markers: sel.freq,
            marker_stash: None,
            drag: None,
            move_both: None,
            full_now: false,
            npeaks: 10,
            peaks: Vec::new(),
            linear: false,
            beta: 8.0,
            pending_x: None,
            readout: String::new(),
            last_plot: egui::Rect::NOTHING,
            last_x: (0.0, 0.0),
            zoomed_once: false,
            last_full: None,
            last_h: Some(sel.freq),
            h_band: sel.freq,
            h_changed: false,
            h_changed_at: f64::NEG_INFINITY,
            peaks_band: None,
            job_band: sel.freq,
            peaks_pending: false,
            annotations: None,
        }
    }

    /// The annotations of the source and the span (s) of its fragment (the whole signal
    /// without V markers) for the bands drawn in the plot.
    pub fn set_annotations(&mut self, a: Option<(Arc<sa_core::AnnotationSet>, (f64, f64))>) {
        self.annotations = a;
    }

    /// The V range of the fragment, samples (`None`: the whole signal).
    pub fn fragment(&self) -> Option<(usize, usize)> {
        self.sel.time
    }

    /// The selection of a new spectrum job: the V range, and the latest H band for its peak
    /// lists (remembered for [`SpectrumWin::set_result`]).
    pub fn job_selection(&mut self) -> Selection {
        self.job_band = self.h_band;
        Selection {
            freq: self.h_band,
            ..self.sel
        }
    }

    /// The latest H band (Zoom to H, the band of the peak list; U-17; tests).
    #[cfg(test)]
    pub fn h_band(&self) -> Option<(f64, f64)> {
        self.h_band
    }

    /// Band the peak list was picked in (tests).
    #[cfg(test)]
    pub fn peaks_band(&self) -> Option<(f64, f64)> {
        self.peaks_band
    }

    /// The current result (for a peak re-pick job).
    pub fn result(&self) -> Option<Arc<PowerSpectrum>> {
        self.result.clone()
    }

    /// Peak lists picked again in `band` arrived (U-17).
    /// A result for a band the H markers have left since is dropped (a fresh re-pick
    /// follows) instead of showing old-band peaks for a moment.
    pub fn set_peaks(&mut self, band: Option<(f64, f64)>, peaks: SpectrumPeaks) {
        self.peaks_pending = false;
        if band != self.h_band {
            return;
        }
        self.peaks_band = band;
        self.all_peaks = peaks;
        self.update_peaks();
    }

    /// A peak re-pick job ended without a result.
    pub fn peaks_failed(&mut self) {
        self.peaks_pending = false;
    }

    /// U-17: follow the source's H markers `h` (its current `selection.freq`), called every
    /// frame before [`SpectrumWin::ui`]. Only a change since the last call acts (a compare, no
    /// allocation): new H markers become Fl/Fu — also a pair hidden by a double-click (U-2),
    /// which stays hidden with the new values — and H markers turned off leave Fl/Fu as they
    /// are. A local Fl/Fu move is kept until the next H change. Returns `true` when Fl/Fu
    /// were set.
    pub fn sync_h(&mut self, h: Option<(f64, f64)>) -> bool {
        if let Some((a, b)) = h
            && !(a.is_finite() && b.is_finite())
        {
            return false;
        }
        let seen = self.last_h.replace(h);
        if seen.is_none() || seen == Some(h) {
            return false;
        }
        let Some((a, b)) = h else {
            return false;
        };
        let (lo, hi) = (a.min(b), a.max(b));
        self.h_changed = true;
        self.h_band = Some((lo, hi));
        if self.markers.is_none() && self.marker_stash.is_some() {
            self.marker_stash = Some((lo, hi));
        } else {
            self.markers = Some((lo, hi));
            // Bring a pair that lies wholly outside the view into it (a jump, not a pan).
            let (v0, v1) = self.last_x;
            if v1 > v0 && (hi < v0 || lo > v1) {
                let pad = if hi > lo { (hi - lo) * 0.05 } else { 1.0 };
                self.pending_x = Some((lo - pad, hi + pad));
            }
        }
        // A marker drag in progress on the old values ends.
        self.drag = None;
        self.move_both = None;
        true
    }

    /// A new result arrived.
    pub fn set_result(&mut self, r: PowerSpectrum, peaks: SpectrumPeaks) {
        self.all_peaks = peaks;
        self.peaks_band = self.job_band;
        self.peaks_pending = false;
        self.computing = false;
        self.error = None;
        if !self.zoomed_once {
            self.zoomed_once = true;
            let (lo, hi) = match self.h_band {
                Some((a, b)) => {
                    let pad = (b - a) * 0.05;
                    (a - pad, b + pad)
                }
                None => (r.f0, r.f0 + r.df * (r.db.len() - 1) as f64),
            };
            self.pending_x = Some((lo, hi));
        }
        self.result = Some(Arc::new(r));
        self.update_peaks();
    }

    fn update_peaks(&mut self) {
        let list = match self.ranking {
            PeakRanking::Prominence => &self.all_peaks.prominence,
            PeakRanking::Level => &self.all_peaks.level,
        };
        self.peaks = list.iter().take(self.npeaks).copied().collect();
    }

    /// `true` when nothing is pending (screenshot mode), also no peak re-pick waiting for
    /// the H markers to rest.
    pub fn is_settled(&self) -> bool {
        !self.computing
            && !self.dirty
            && !self.peaks_pending
            && (self.result.is_none() || self.peaks_band == self.h_band)
    }

    /// Draw the window body.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> Vec<SpectrumAction> {
        let mut actions = Vec::new();
        self.toolbar(ui);
        if self.dirty && !self.computing {
            self.dirty = false;
            self.computing = true;
            actions.push(SpectrumAction::Recompute);
        }
        // U-17: the peak list follows the H band once the H markers rest: REPICK_DELAY_S
        // after the last change and no pointer button down (a drag in progress); a repaint
        // is scheduled so the trailing re-pick happens without input.
        let (now, down) = ui.input(|i| (i.time, i.pointer.any_down()));
        if std::mem::take(&mut self.h_changed) {
            self.h_changed_at = now;
        }
        if self.result.is_some()
            && !self.computing
            && !self.peaks_pending
            && self.peaks_band != self.h_band
        {
            let wait = REPICK_DELAY_S - (now - self.h_changed_at);
            if wait > 0.0 || down {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(wait.max(0.05)));
            } else {
                self.peaks_pending = true;
                actions.push(SpectrumAction::RepickPeaks(self.h_band));
            }
        }
        let h = (ui.available_height() - 28.0).max(140.0);
        let side = 250.0;
        ui.horizontal(|ui| {
            let w = (ui.available_width() - side).max(240.0);
            ui.allocate_ui_with_layout(
                egui::vec2(w, h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| self.plot(ui, h, &mut actions),
            );
            ui.vertical(|ui| {
                ui.set_width(side - 10.0);
                self.peak_list(ui, &mut actions);
            });
        });
        self.info_row(ui);
        actions
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let before = self.params;
        ui.horizontal_wrapped(|ui| {
            ui.label("SizeFFT");
            egui::ComboBox::from_id_salt(("sp_fft", self.id))
                .width(80.0)
                .selected_text(self.params.fft_size.to_string())
                .show_ui(ui, |ui| {
                    let mut n = 256;
                    while n <= MAX_SEGMENT {
                        ui.selectable_value(&mut self.params.fft_size, n, n.to_string());
                        n *= 2;
                    }
                });
            ui.label("Zero-pad");
            egui::ComboBox::from_id_salt(("sp_zp", self.id))
                .width(40.0)
                .selected_text(format!("×{}", self.params.zero_pad))
                .show_ui(ui, |ui| {
                    for z in [1, 2, 4, 8, 16] {
                        ui.selectable_value(&mut self.params.zero_pad, z, format!("×{z}"));
                    }
                });
            while self.params.fft_size * self.params.zero_pad > MAX_FFT_LEN {
                self.params.zero_pad /= 2;
            }
            ui.label("WinF");
            egui::ComboBox::from_id_salt(("sp_win", self.id))
                .width(110.0)
                .selected_text(self.params.window.name())
                .show_ui(ui, |ui| {
                    for w in WindowKind::ALL {
                        if ui
                            .selectable_label(self.params.window.same_kind(w), w.name())
                            .clicked()
                        {
                            self.params.window = match w {
                                WindowKind::Kaiser { .. } => WindowKind::Kaiser { beta: self.beta },
                                w => w,
                            };
                        }
                    }
                });
            if let WindowKind::Kaiser { beta } = &mut self.params.window {
                ui.label("β");
                ui.add(egui::DragValue::new(beta).range(0.0..=30.0).speed(0.05));
                self.beta = *beta;
            }
            ui.label("Overlap");
            ui.add(
                egui::DragValue::new(&mut self.params.overlap)
                    .range(0.0..=0.95)
                    .speed(0.01)
                    .max_decimals(2),
            );
            ui.separator();
            for a in [Averaging::Mean, Averaging::MaxHold] {
                ui.selectable_value(&mut self.params.averaging, a, a.name())
                    .on_hover_text(match a {
                        Averaging::Mean => "Average power over the segments (Welch)",
                        Averaging::MaxHold => "Maximum power of every bin over the segments",
                    });
            }
            ui.separator();
            ui.selectable_value(&mut self.linear, false, "dB");
            ui.selectable_value(&mut self.linear, true, "Linear");
            ui.separator();
            if ui
                .add_enabled(self.h_band.is_some(), egui::Button::new("Zoom to H"))
                .on_hover_text("Zoom to the latest H markers of the source")
                .on_disabled_hover_text("The source has no H markers")
                .clicked()
                && let Some((a, b)) = self.h_band
            {
                self.pending_x = Some((a, b));
            }
            if ui
                .add_enabled(self.markers.is_some(), egui::Button::new("Zoom to markers"))
                .clicked()
                && let Some((a, b)) = self.markers
            {
                self.pending_x = Some((a, b));
            }
            if crate::plot_util::zoom_reset_button(ui, self.result.is_some()) {
                self.full_now = true;
            }
            if self.computing {
                ui.spinner();
                ui.label(RichText::new("computing…").weak());
            }
        });
        if self.params != before {
            self.dirty = true;
        }
    }

    fn plot(&mut self, ui: &mut egui::Ui, height: f32, actions: &mut Vec<SpectrumAction>) {
        let linear = self.linear;
        let y_map = move |db: f64| if linear { 10f64.powf(db / 20.0) } else { db };
        let unit = if linear { "" } else { " dB" };
        let plot = Plot::new(("sp_plot", self.id))
            .height(height)
            .pan_pointer_button(PointerButton::Middle)
            .x_axis_label("frequency, Hz")
            .y_axis_label(if linear { "amplitude" } else { "level, dB" })
            .label_formatter(move |h| {
                let p = match h {
                    egui_plot::HoverPosition::NearDataPoint { position, .. }
                    | egui_plot::HoverPosition::Elsewhere { position } => position,
                };
                Some(format!("{}\n{:.2}{unit}", fmt_hz(p.x, HZ_DEC_FINE), p.y))
            });
        let pending = self.pending_x.take();
        let jumped = pending.is_some();
        let result = self.result.clone();
        let mut markers = self.markers;
        let mut drag = self.drag;
        let mut readout = String::new();
        let peaks = self.peaks.clone();
        // Readable on the white plot of the light theme too (U-12).
        let ink = |c: Color32| crate::ui_kit::plot_ink(ui.visuals(), c);
        let (trace_c, peak_c, mark_c) = (
            ink(Color32::from_rgb(90, 200, 255)),
            // Peak numbers: yellow on the dark plot, dark orange on the white one.
            if ui.visuals().dark_mode {
                Color32::YELLOW
            } else {
                Color32::from_rgb(170, 70, 0)
            },
            ink(Color32::from_rgb(255, 110, 255)),
        );
        let full_x = self.full_x();
        let notes = self
            .annotations
            .clone()
            .filter(|_| crate::annotations_view::show_annotations(ui.ctx()));
        let visuals = notes.is_some().then(|| ui.visuals().clone());
        let spec = crate::plot_util::NavSpec {
            id: egui::Id::unique(("sp_nav", self.id)),
            full_x: full_x.unwrap_or((0.0, 0.0)),
            min_span_x: self
                .result
                .as_ref()
                .map_or(1e-9, |r| (r.df * 4.0).max(1e-9)),
            full_y: None,
            full_now: std::mem::take(&mut self.full_now),
        };
        let nav = crate::plot_util::nav_plot(ui, plot, spec, |pu| {
            if let Some((a, b)) = pending {
                pu.set_plot_bounds_x(a..=b);
                pu.set_auto_bounds(egui::Vec2b::new(false, true));
            }
            let b = pu.plot_bounds();
            let px = (pu.transform().frame().width() as usize).max(16);
            if let Some(r) = &result {
                let pts = max_pool(&r.db, r.f0, r.df, (b.min()[0], b.max()[0]), px, &y_map);
                pu.line(Line::new(r.averaging.name(), pts).color(trace_c).width(1.0));
                for (i, p) in peaks.iter().enumerate().take(5) {
                    pu.text(
                        egui_plot::Text::new(
                            "",
                            PlotPoint::new(p.freq, y_map(p.level_db)),
                            RichText::new(format!("{}", i + 1)).color(peak_c),
                        )
                        .anchor(egui::Align2::CENTER_BOTTOM),
                    );
                }
            }
            if let (Some((set, span)), Some(visuals)) = (&notes, &visuals) {
                let (x0, x1) = (b.min()[0], b.max()[0]);
                let top = b.max()[1];
                for (a, clip) in crate::annotations_view::spectrum_bands(set, *span, (x0, x1)) {
                    let c = crate::annotations_view::spectrum_colour(visuals, a);
                    pu.span(
                        Span::new(a.title(), clip.lo..=clip.hi)
                            .fill(c.gamma_multiply(0.18))
                            .border(egui::Stroke::new(1.0, c.gamma_multiply(0.7))),
                    );
                    if !a.title().is_empty() {
                        pu.text(
                            egui_plot::Text::new(
                                "",
                                PlotPoint::new(clip.lo, top),
                                RichText::new(a.title()).color(c),
                            )
                            .anchor(egui::Align2::LEFT_TOP),
                        );
                    }
                }
            }
            if let Some((a, c)) = markers {
                pu.span(
                    Span::new("Fl–Fu", a..=c)
                        .fill(Color32::from_rgba_unmultiplied(255, 110, 255, 24)),
                );
                pu.vline(VLine::new("Fl", a).color(mark_c));
                pu.vline(VLine::new("Fu", c).color(mark_c));
            }
            let r = pu.response().clone();
            let pointer = pu.pointer_coordinate();
            if let (Some(p), Some(res)) = (pointer, &result) {
                let lvl = res
                    .level_at(p.x)
                    .map(|l| format!("{l:.2} dB"))
                    .unwrap_or_else(|| "-".into());
                readout = format!("f {}   level {lvl}", fmt_hz(p.x, HZ_DEC_FINE));
            }
            // In the plot a drag always sets a new Fl/Fu pair, also on a marker line: as in
            // SA a marker is moved only on the frequency scale (U-13, U-5 below).
            if r.drag_started_by(PointerButton::Primary)
                && let Some(p) = pointer
            {
                drag = Some(p.x);
            }
            if r.dragged_by(PointerButton::Primary)
                && let (Some(fixed), Some(p)) = (drag, pointer)
            {
                markers = Some((fixed.min(p.x), fixed.max(p.x)));
            }
            if r.drag_stopped() {
                drag = None;
            }
            // Cursor (U-14): crosshair over the whole plot, also over Fl / Fu (a drag sets a
            // new pair; the markers are moved on the scale, U-13).
            let hit = r.hover_pos().and(pointer).map(|_| PlotHit::Select);
            let dragging = if drag.is_some() && r.dragged_by(PointerButton::Primary) {
                Some(PlotDrag::VMarker)
            } else if r.dragged_by(PointerButton::Middle) {
                Some(PlotDrag::Pan)
            } else {
                None
            };
            (hit, dragging)
        });
        // Drag on the frequency scale (U-5): between Fl and Fu moves both, on one moves it,
        // elsewhere starts a new pair.
        let tr = nav.plot.transform;
        let xs = &nav.x_scale;
        let press = ui.input(|i| i.pointer.press_origin());
        if xs.drag_started()
            && let Some(p) = press.or_else(|| xs.interact_pointer_pos())
        {
            let f = tr.value_from_position(p).x;
            let px =
                markers.map(|(a, c)| (tr.position_from_point_x(a), tr.position_from_point_x(c)));
            self.move_both = None;
            drag = match (
                markers,
                crate::markers::scale_hit(px, p.x, crate::markers::PICK_PX),
            ) {
                (Some((_, c)), crate::markers::ScaleHit::First) => Some(c),
                (Some((a, _)), crate::markers::ScaleHit::Second) => Some(a),
                (Some(m), crate::markers::ScaleHit::Between) => {
                    self.move_both = Some((m, f));
                    None
                }
                _ => Some(f),
            };
        }
        if xs.dragged()
            && let Some(p) = xs.interact_pointer_pos()
        {
            let f = tr.value_from_position(p).x;
            if let Some((orig, at)) = self.move_both {
                let lim = full_x.unwrap_or((f64::NEG_INFINITY, f64::INFINITY));
                markers = Some(crate::markers::shift_pair(orig, f - at, lim));
            } else if let Some(fixed) = drag {
                markers = Some((fixed.min(f), fixed.max(f)));
            }
        }
        if xs.drag_stopped() {
            drag = None;
            self.move_both = None;
        }
        // Cursor (U-14), as on the sonogram's scales: between the markers → grab both,
        // elsewhere (on a marker, or a new pair) → resize. In the plot: after Plot::show, so it
        // wins over egui_plot's own hover cursor.
        crate::plot_cursor::apply(ui.ctx(), nav.plot.inner.0, nav.plot.inner.1);
        let scale_hit = xs.hover_pos().map(|p| {
            let px =
                markers.map(|(a, c)| (tr.position_from_point_x(a), tr.position_from_point_x(c)));
            match crate::markers::scale_hit(px, p.x, crate::markers::PICK_PX) {
                crate::markers::ScaleHit::Between => PlotHit::Pair,
                _ => PlotHit::VMarker,
            }
        });
        let scale_drag = xs.dragged().then_some(if self.move_both.is_some() {
            PlotDrag::Pair
        } else {
            PlotDrag::VMarker
        });
        crate::plot_cursor::apply(ui.ctx(), scale_hit, scale_drag);
        // New markers: a double-click no longer brings back the old ones.
        if nav.plot.response.drag_started_by(PointerButton::Primary)
            || xs.drag_started_by(PointerButton::Primary)
        {
            self.marker_stash = None;
        }
        // Double-click in the plot: Fl/Fu off, again: back on (U-2).
        if nav.plot.response.double_clicked() {
            drag = None;
            self.move_both = None;
            crate::markers::toggle_pair(&mut markers, &mut self.marker_stash);
        }
        let resp = nav.plot;
        let view = (tr.bounds().min()[0], tr.bounds().max()[0]);
        // U-13: a pan of the frequency axis (wheel / trackpad, middle-drag) moves Fl/Fu by the
        // same Δf, so they keep their screen place and dF; zooms, the full view and the Zoom
        // to H / markers jumps do not. Not while a marker is being dragged.
        if let Some(full) = full_x
            && self.last_full == Some(full)
            && !jumped
            && drag.is_none()
            && self.move_both.is_none()
            && crate::plot_util::markers_on_screen(ui.ctx())
            && let Some(m) = markers
            && let Some(d) = crate::markers::view_pan(self.last_x, view, full)
        {
            markers = Some(crate::markers::follow_pan_f64(m, d, full));
            // The lines were drawn with last frame's values: draw them once more in place.
            ui.ctx().request_repaint();
        }
        self.last_full = full_x;
        self.last_plot = resp.response.rect;
        self.last_x = view;
        self.markers = markers;
        self.drag = drag;
        self.readout = readout;
        let sel = self.sel;
        resp.response.context_menu(|ui| {
            let r = ui
                .add_enabled(markers.is_some(), egui::Button::new("Measurement of Freq"))
                .on_hover_text("Precise frequency of the strongest line between Fl and Fu")
                .on_disabled_hover_text("Left-drag in the plot to set the Fl/Fu markers first");
            if r.clicked()
                && let Some((a, c)) = markers
            {
                let mut s = Selection { freq: None, ..sel };
                s = s.with_freq(a, c);
                actions.push(SpectrumAction::Measure(s));
                ui.close();
            }
            if ui
                .add_enabled(markers.is_some(), egui::Button::new("Clear markers"))
                .clicked()
            {
                self.markers = None;
                ui.close();
            }
            if ui.button("Copy peak list").clicked() {
                let text: String = self
                    .peaks
                    .iter()
                    .map(|p| format!("{:.6}\t{:.2}\n", p.freq, p.level_db))
                    .collect();
                ui.ctx().copy_text(text);
                ui.close();
            }
        });
    }

    /// Frequency range of the computed spectrum.
    pub(crate) fn full_x(&self) -> Option<(f64, f64)> {
        let r = self.result.as_ref()?;
        (r.db.len() > 1).then(|| (r.f0, r.f0 + r.df * (r.db.len() - 1) as f64))
    }

    /// Set the Fl/Fu markers (tests).
    #[cfg(test)]
    pub fn set_markers(&mut self, m: Option<(f64, f64)>) {
        self.markers = m;
    }

    /// Show the full view in the next frame, as the ✕ button (tests).
    #[cfg(test)]
    pub fn request_full_view(&mut self) {
        self.full_now = true;
    }

    /// Screen rectangle of the plot in the last frame (tests).
    #[cfg(test)]
    pub fn last_plot(&self) -> egui::Rect {
        self.last_plot
    }

    /// Visible frequency range of the last frame (tests).
    #[cfg(test)]
    pub fn view_x(&self) -> (f64, f64) {
        self.last_x
    }

    /// The Fl/Fu markers (tests).
    #[cfg(test)]
    pub fn markers(&self) -> Option<(f64, f64)> {
        self.markers
    }

    /// The peak list shown (tests).
    #[cfg(test)]
    pub fn peaks(&self) -> &[SpectralPeak] {
        &self.peaks
    }

    /// Fl/Fu hidden by a double-click (tests).
    #[cfg(test)]
    pub fn hidden_markers(&self) -> Option<(f64, f64)> {
        self.marker_stash
    }

    /// Hide / show Fl/Fu as a double-click in the plot does (tests).
    #[cfg(test)]
    pub fn toggle_markers(&mut self) {
        crate::markers::toggle_pair(&mut self.markers, &mut self.marker_stash);
    }

    fn peak_list(&mut self, ui: &mut egui::Ui, actions: &mut Vec<SpectrumAction>) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Peaks").strong());
            let before = (self.npeaks, self.ranking);
            ui.add(egui::DragValue::new(&mut self.npeaks).range(1..=crate::loader::MAX_PEAKS));
            for r in [PeakRanking::Prominence, PeakRanking::Level] {
                ui.selectable_value(&mut self.ranking, r, r.name())
                    .on_hover_text(match r {
                        PeakRanking::Prominence => {
                            "Rank by how far a peak stands out of its surroundings (lines first; \
                             at least 6 dB)"
                        }
                        PeakRanking::Level => "Rank by absolute level (all local maxima)",
                    });
            }
            if before != (self.npeaks, self.ranking) {
                self.update_peaks();
            }
            if let Some((a, b)) = self.peaks_band {
                ui.label(RichText::new("H").weak()).on_hover_text(format!(
                    "Peaks inside the H band of the source ({}–{}); the list follows the H \
                     markers",
                    fmt_hz(a, 3),
                    fmt_hz(b, 3)
                ));
            }
        });
        if !self.peaks.is_empty() {
            crate::export::csv_button(ui, "spectrum_peaks", || {
                sa_analysis::export::spectrum_peaks_table(&self.peaks)
            });
        }
        let bin = self
            .result
            .as_ref()
            .map_or(1.0, |r| r.sample_rate / r.seg_len.max(1) as f64);
        egui::ScrollArea::vertical()
            .id_salt(("sp_peaks", self.id))
            .show(ui, |ui| {
                egui::Grid::new(("sp_peak_grid", self.id))
                    .num_columns(4)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.label("#");
                        ui.label("Hz");
                        ui.label("dB");
                        ui.label("");
                        ui.end_row();
                        for (i, p) in self.peaks.iter().enumerate() {
                            ui.label(format!("{}", i + 1));
                            ui.label(RichText::new(fmt_freq(p.freq, HZ_DEC_FINE)).monospace());
                            ui.label(RichText::new(format!("{:.1}", p.level_db)).monospace());
                            if ui
                                .small_button("Measure")
                                .on_hover_text(
                                    "Measurement of Freq of this line (±4 bins around it)",
                                )
                                .clicked()
                            {
                                let s = Selection {
                                    freq: None,
                                    ..self.sel
                                }
                                .with_freq(p.freq - 4.0 * bin, p.freq + 4.0 * bin);
                                actions.push(SpectrumAction::Measure(s));
                            }
                            ui.end_row();
                        }
                    });
            });
    }

    fn info_row(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some((a, c)) = self.markers {
                for (k, v) in [
                    ("Fl", fmt_hz(a, HZ_DEC_FINE)),
                    ("Fu", fmt_hz(c, HZ_DEC_FINE)),
                    ("dF", fmt_hz(c - a, HZ_DEC_FINE)),
                ] {
                    ui.label(RichText::new(k).strong());
                    ui.label(RichText::new(v).monospace());
                }
                ui.separator();
            }
            if let Some(r) = &self.result {
                ui.label(
                    RichText::new(format!(
                        "{} segment(s) × {} samples, FFT {}, {:.4} Hz/bin, ENBW {:.4} Hz",
                        r.segments, r.seg_len, r.fft_len, r.df, r.enbw_hz
                    ))
                    .weak(),
                );
                ui.separator();
            }
            if let Some(e) = &self.error {
                ui.label(RichText::new(e).color(crate::ui_kit::error_text(ui.visuals())));
            }
            ui.label(RichText::new(&self.readout).monospace().size(12.0));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(h: Option<(f64, f64)>) -> SpectrumWin {
        let sel = Selection {
            time: Some((100, 9000)),
            freq: h,
        };
        SpectrumWin::new(1, DocId(1), "Spectrum".into(), sel)
    }

    /// U-17: on opening Fl/Fu are the source's H markers; without H markers there are none.
    #[test]
    fn opens_with_the_h_markers() {
        assert_eq!(win(Some((500.0, 900.0))).markers(), Some((500.0, 900.0)));
        assert_eq!(
            win(Some((-1200.0, -300.0))).markers(),
            Some((-1200.0, -300.0))
        );
        assert_eq!(win(None).markers(), None);
    }

    /// U-17: an H change sets Fl/Fu; the same H again does nothing (a local Fl/Fu move is
    /// kept); H off keeps Fl/Fu; H back on sets them.
    #[test]
    fn h_change_sets_fl_fu_one_way() {
        let mut w = win(Some((500.0, 900.0)));
        assert!(!w.sync_h(Some((500.0, 900.0))), "no change");
        assert!(w.sync_h(Some((600.0, 1000.0))));
        assert_eq!(w.markers(), Some((600.0, 1000.0)));
        // Fl/Fu moved in the spectrum: kept while H stays.
        w.set_markers(Some((700.0, 750.0)));
        for _ in 0..3 {
            assert!(!w.sync_h(Some((600.0, 1000.0))));
        }
        assert_eq!(w.markers(), Some((700.0, 750.0)));
        // H off: Fl/Fu stay.
        assert!(!w.sync_h(None));
        assert_eq!(w.markers(), Some((700.0, 750.0)));
        // H on again (same values as before): a change from "off", so Fl/Fu follow.
        assert!(w.sync_h(Some((600.0, 1000.0))));
        assert_eq!(w.markers(), Some((600.0, 1000.0)));
        // Negative frequencies (I/Q) and a reversed pair are copied as an ordered pair.
        assert!(w.sync_h(Some((-200.0, -900.0))));
        assert_eq!(w.markers(), Some((-900.0, -200.0)));
    }

    /// U-17 with U-2: a pair hidden by a double-click stays hidden but takes the new values;
    /// cleared markers come back with the next H change.
    #[test]
    fn hidden_pair_stays_hidden_with_new_values() {
        let mut w = win(Some((500.0, 900.0)));
        w.toggle_markers();
        assert_eq!(w.markers(), None);
        assert!(w.sync_h(Some((550.0, 950.0))));
        assert_eq!(w.markers(), None, "still hidden");
        assert_eq!(w.hidden_markers(), Some((550.0, 950.0)));
        w.toggle_markers();
        assert_eq!(w.markers(), Some((550.0, 950.0)));
        // Cleared (context menu): the next H change shows them again.
        w.set_markers(None);
        assert!(w.sync_h(Some((10.0, 20.0))));
        assert_eq!(w.markers(), Some((10.0, 20.0)));
    }

    /// U-17, sessions: restored Fl/Fu are kept until the H markers change after the restore.
    #[test]
    fn restored_markers_kept_until_h_changes() {
        let mut w = win(Some((500.0, 900.0)));
        w.set_markers(Some((700.0, 750.0)));
        let st = w.session_state();
        let mut r = win(None);
        r.restore_session(&st);
        assert!(!r.sync_h(Some((500.0, 900.0))), "first look only records");
        assert_eq!(r.markers(), Some((700.0, 750.0)));
        assert!(r.sync_h(Some((520.0, 900.0))));
        assert_eq!(r.markers(), Some((520.0, 900.0)));
    }

    /// U-17: non-finite H markers are ignored (not even recorded).
    #[test]
    fn non_finite_h_ignored() {
        let mut w = win(Some((500.0, 900.0)));
        assert!(!w.sync_h(Some((f64::NAN, 900.0))));
        assert!(!w.sync_h(Some((500.0, f64::INFINITY))));
        assert_eq!(w.markers(), Some((500.0, 900.0)));
        assert_eq!(w.h_band(), Some((500.0, 900.0)));
        assert!(
            !w.sync_h(Some((500.0, 900.0))),
            "the last finite pair is still current"
        );
    }

    /// U-17 (a): the window's H band (Zoom to H, peak list, the next job, the session) is
    /// the latest H markers; H off keeps it.
    #[test]
    fn h_band_follows_h() {
        let mut w = win(Some((500.0, 900.0)));
        assert_eq!(w.job_selection().freq, Some((500.0, 900.0)));
        w.sync_h(Some((600.0, 1000.0)));
        assert_eq!(w.h_band(), Some((600.0, 1000.0)));
        w.sync_h(None);
        assert_eq!(w.h_band(), Some((600.0, 1000.0)), "H off keeps it");
        let sel = w.job_selection();
        assert_eq!(sel.freq, Some((600.0, 1000.0)));
        assert_eq!(sel.time, Some((100, 9000)), "the V range stays");
        assert_eq!(w.session_state().sel.freq, Some((600.0, 1000.0)));
        // Without H at opening: none until the first H markers.
        let mut n = win(None);
        assert_eq!(n.h_band(), None);
        n.sync_h(Some((1.0, 2.0)));
        assert_eq!(n.h_band(), Some((1.0, 2.0)));
    }

    /// U-17 (c): a new Fl/Fu pair wholly outside the view is brought into it (5 % padding);
    /// a pair (partly) inside, or a hidden pair, leaves the view alone.
    #[test]
    fn pair_outside_the_view_comes_into_view() {
        let mut w = win(Some((500.0, 900.0)));
        w.last_x = (400.0, 1000.0);
        w.sync_h(Some((900.0, 1200.0)));
        assert_eq!(w.pending_x, None, "partly inside");
        w.sync_h(Some((3000.0, 3200.0)));
        let (a, b) = w.pending_x.take().expect("jump");
        assert!(
            (a - 2990.0).abs() < 1e-9 && (b - 3210.0).abs() < 1e-9,
            "{a} {b}"
        );
        w.toggle_markers();
        w.sync_h(Some((100.0, 200.0)));
        assert_eq!(w.pending_x, None, "hidden pair: no jump");
    }

    /// U-17: a re-pick result for a band the H markers have left is dropped (no old-band
    /// peaks for a moment); one for the current band is taken.
    #[test]
    fn stale_repick_dropped() {
        let mut w = win(Some((500.0, 900.0)));
        w.peaks_band = Some((500.0, 900.0));
        w.sync_h(Some((600.0, 1000.0)));
        w.peaks_pending = true;
        w.set_peaks(Some((550.0, 950.0)), SpectrumPeaks::default());
        assert!(!w.peaks_pending, "a fresh re-pick may start");
        assert_eq!(w.peaks_band(), Some((500.0, 900.0)), "stale result dropped");
        w.peaks_pending = true;
        w.set_peaks(Some((600.0, 1000.0)), SpectrumPeaks::default());
        assert_eq!(w.peaks_band(), Some((600.0, 1000.0)));
    }

    /// U-17: the icon and Tools ▸ Spectrum share one enabling rule.
    #[test]
    fn spectrum_needs_a_document_window() {
        assert!(spectrum_check(true).is_ok());
        assert!(spectrum_check(false).is_err());
    }
}
