//! WaveForm (WF) window (W-1..W-9, spec §4) and, in lag mode, the ACF window (T-10).
//!
//! Layout as in SA 6.2.5.9 (shots item272_3, item195_1, item12_5):
//! * **top toolbar**, left to right: `LPF` value combo (type + Enter, or the list; copied from
//!   the global Br when the window opens, spec §3.3) · `<==` / `==>`, the filter switch (U-24,
//!   SA 6.2.1.4: the arrow points at the active filter, LPF or RRC; clicking a caption switches
//!   too; in RRC mode the combo is the RRC's Br) · `RRC` α field + slider (RRC mode only) ·
//!   frequency read-out of the V fragment (W-5) ·
//!   `- VMW -` (this window switches to the VMW mode, §4.6) · `Sum` (histogram, §4.5) ·
//!   `Info` (overlay `t1 t2 dT S Br` in the upper-right corner);
//! * **plot**: black, light-blue trace (green after the phase detector), min/max-decimated
//!   through a background-built [`Pyramid`] so spikes stay visible at any zoom (W-1). V
//!   markers are lines with green ▼ triangles at the top; left-drag moves / sets them, a
//!   **right click on a marker locks it (red)** — one marker at a time (6.0.5.0). With
//!   Markers stay on screen when scrolling (U-13, on by default, as in SA) a pan (scroll bar,
//!   wheel) moves the V markers with the screen and dT stays; the locked marker keeps its time
//!   (only the other one rides), so a long dT can be measured across pages; freed off screen
//!   it returns to its place on the screen. The horizontal scroll bar moves through the file, the **right scroll bar shifts the trace
//!   relative to zero** (it does not scroll);
//! * **lower toolbar**: `◀▶` / `▶◀` horizontal zoom, `▲▼` / `▼▲` vertical zoom, `Z+` (the
//!   V-marker span fills the window) / `Z-` (back), the full-view ✕ (U-3), `Peak` (U-23: the V
//!   markers jump to the nearest ACF / CCF peak), progress, `▶LPF` / `▶RRC` (start the active
//!   filter), the back icon (raise the signal before the WF filters, U-24), `■` (stop), `Copy`
//!   (fragment to a new window, W-6), `Save`, `FSK dem` (W-6), `ACF`, `CCF` (W-7), then the
//!   cursor read-out.
//! * Popup (right click on the plot): `Save as…`, `Count freqs` (Sum), HPF / DC-block (W-4),
//!   Measurement of Freq, Spectrum, I/Q traces, … — our functions without a place in SA's
//!   toolbars. The wheel follows the rule of every plot ([`crate::plot_util`], U-10): scroll
//!   pans, pinch or Cmd/Ctrl + wheel zooms at the cursor, Alt + wheel the vertical scale; a
//!   double-click in the plot hides this window's V markers, the next one shows them (U-2).
//!
//! Every filter / copy / correlation produces a new document (G-3); the back icon of the
//! lower toolbar raises the window of the signal before the WF processing chain instead of
//! undoing in place.
//!
//! Lag mode (ACF documents): x in milliseconds of lag, marker read-out Δlag and 1/Δlag, and a
//! list of the strongest ACF peaks with their lag and 1/lag.
//!
//! Peak snapping (U-23, GitHub issue #15): `Peak`, or Shift held while a V-marker drag is
//! released, moves a marker to the highest local maximum of the shown correlation (the ACF
//! curve, or the CCF overlay) within ±[`SNAP_PX`] pixels (at least ±[`SNAP_MIN`] samples) of
//! it; a locked (red) marker and, in the ACF, a marker at lag 0 stay. The marker stays on the
//! peak's sample, its sub-sample position (parabola through the 3 samples,
//! [`sa_dsp::peak`]) is kept with it and used by the Info overlay, the ACF peak list and VMW
//! (TS = the refined Δt).

use std::sync::Arc;

use eframe::egui::{self, Color32, PointerButton, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use sa_analysis::{OpKind, Operation};
use sa_core::format::format_mmss;
use sa_core::{Samples, Selection, Signal, SignalKind, SignalParams};
use sa_jobs::{JobHandle, JobOutcome};

use crate::hist_panel::{HistAction, HistPanel, YMap};
use crate::info_overlay::{DEFAULT_BR, Shared};
use crate::plot_util::{HZ_DEC, HZ_DEC_FINE, Pyramid, decimate, fmt_freq_upto, fmt_hz, trim_num};
use crate::sonogram_view::ViewAction;
use crate::ui_kit;
use crate::vmw_view::VmwPanel;

/// Largest V fragment for the quick (zero-crossing) frequency read-out.
const QUICK_MAX: usize = 1 << 21;
const MARKER: Color32 = Color32::from_rgb(220, 220, 220);
const MARK_TRI: Color32 = Color32::from_rgb(40, 160, 40);
const LOCKED: Color32 = Color32::from_rgb(235, 50, 50);
const CCF_COLOR: Color32 = Color32::from_rgb(255, 90, 200);
const FRAG_COLOR: Color32 = Color32::from_rgba_premultiplied(120, 110, 0, 90);
const TRACE: Color32 = Color32::from_rgb(40, 220, 240);
const TRACE_HZ: Color32 = Color32::from_rgb(60, 230, 60);
const HIST: Color32 = Color32::from_rgb(60, 220, 60);
const HIST_HZ: Color32 = Color32::from_rgb(250, 230, 40);
/// LPF list (SA's list contents are not described).
const LPF_LIST: [f64; 10] = [
    10.0, 30.0, 50.0, 100.0, 300.0, 600.0, 1000.0, 1200.0, 2400.0, 4800.0,
];
/// Pixels of a marker's hit zone.
const HIT: f32 = 5.0;
/// Peak snapping (U-23): search window on each side of a marker, in screen pixels…
pub const SNAP_PX: f64 = 12.0;
/// … and at least this many samples (zoomed far in).
pub const SNAP_MIN: usize = 3;

/// The filter of the WF top toolbar (U-24, SA 6.2.1.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WfFilter {
    /// Soft zero-phase Butterworth LPF with cycles (W-3).
    #[default]
    Lpf,
    /// Zero-phase RRC matched filter for Br with roll-off α ([`OpKind::Rrc`]).
    Rrc,
}

/// What the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveMode {
    /// A signal vs time (WF).
    Signal,
    /// A lag-domain series (ACF document): x is the lag.
    Lag,
}

/// CCF result drawn over the signal (W-7).
#[derive(Debug, Clone)]
pub struct CcfOverlay {
    /// Normalized CCF; value `k` belongs to the start position `k`.
    pub values: Arc<[f32]>,
    /// Its min/max pyramid.
    pub pyr: Arc<Pyramid>,
    /// The fragment that was correlated `[start, end)`.
    pub frag: (usize, usize),
}

/// Everything that needs a full pass over the samples, computed in the background job.
struct OverviewData {
    pyrs: Vec<Pyramid>,
    /// Largest |value| of the displayed components.
    peak: f64,
    /// Smallest and largest value of the first component.
    range: (f64, f64),
    /// ACF peaks (lag mode).
    peaks: Vec<LagPeak>,
}

enum Pyr {
    Building(JobHandle<OverviewData>),
    Ready(Arc<Vec<Pyramid>>),
    Failed,
}

/// An ACF peak (lag mode).
#[derive(Debug, Clone, Copy)]
struct LagPeak {
    lag: usize,
    /// Sub-sample lag (parabolic refinement, U-23).
    lagf: f64,
    value: f32,
}

/// Horizontal view: first visible sample and samples per pixel.
#[derive(Debug, Clone, Copy, PartialEq)]
struct HView {
    x0: f64,
    spp: f64,
}

/// A V-marker drag: the end that stays; `both`: the pair moves together (a press between
/// the ▼ triangles of the top band, U-5) — the pair at the press and the sample pressed.
#[derive(Debug, Clone, Copy)]
struct Drag {
    fixed: usize,
    both: Option<((usize, usize), usize)>,
}

/// Height of the band at the top of the plot with the markers' ▼ triangles: it works as a
/// time scale (U-5: between the triangles a drag moves both markers).
const TRI_BAND: f32 = 12.0;

/// Session state of a WF window ([`WaveView::session_state`]).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct WaveState {
    /// First visible sample and samples per pixel.
    pub view: Option<[f64; 2]>,
    pub vzoom: f64,
    pub vpos: f64,
    /// I, Q, |z| traces.
    pub show: [bool; 3],
    pub lpf_fc: f64,
    pub lpf_cycles: u32,
    pub hpf_fc: f64,
    pub rrc_alpha: f64,
    /// Active filter (U-24); older sessions: LPF.
    pub filter: WfFilter,
    /// Br of the RRC filter; 0 in older sessions (then the LPF value is taken).
    pub rrc_br: f64,
    /// Sub-sample offsets of the V markers snapped to a peak (U-23): `(sample, offset)`.
    pub refined: Vec<(usize, f64)>,
    pub sum: bool,
    pub hist_markers: [Option<f64>; 2],
    pub info: bool,
    pub locked: Option<usize>,
    /// Where the locked marker was on the screen when it was locked (fraction of the plot
    /// width, U-13); `None` in older sessions.
    pub locked_frac: Option<f64>,
    pub show_peaks: bool,
    pub fullscreen: bool,
    pub vmw_mode: bool,
    pub vmw: Option<crate::vmw_view::VmwState>,
}

impl Default for WaveState {
    fn default() -> Self {
        WaveState {
            view: None,
            vzoom: 1.0,
            vpos: 0.45,
            show: [true, false, false],
            lpf_fc: DEFAULT_BR,
            lpf_cycles: 1,
            hpf_fc: 30.0,
            rrc_alpha: 0.5,
            filter: WfFilter::Lpf,
            rrc_br: 0.0,
            refined: Vec::new(),
            sum: false,
            hist_markers: [None, None],
            info: false,
            locked: None,
            locked_frac: None,
            show_peaks: true,
            fullscreen: false,
            vmw_mode: false,
            vmw: None,
        }
    }
}

/// State of one WF (or ACF) window.
pub struct WaveView {
    salt: u64,
    mode: WaveMode,
    sr: f64,
    len: usize,
    kind: SignalKind,
    peak: f64,
    /// Value range of the signal (the initial vertical view).
    range: (f64, f64),
    pyr: Pyr,
    show_i: bool,
    show_q: bool,
    show_mag: bool,
    /// Horizontal view (`None`: fit the whole signal in the next frame).
    view: Option<HView>,
    /// `Z+` history for `Z-`.
    zstack: Vec<HView>,
    /// Zoom to these samples in the next frame.
    pending_span: Option<(f64, f64)>,
    /// Vertical zoom (1: the peak fills 90 % of the height).
    vzoom: f64,
    /// Right scroll bar position 0…0.9 (0.45 = zero in the middle).
    vpos: f64,
    lpf_fc: f64,
    lpf_cycles: u32,
    hpf_fc: f64,
    /// RRC α (SA 6.2.1.4), 0.05…1.
    rrc_alpha: f64,
    /// Active filter of the top toolbar (U-24).
    filter: WfFilter,
    /// Br of the RRC filter (the value combo in RRC mode; copied from Br at open, as LPF's).
    rrc_br: f64,
    /// Sub-sample offsets of V markers snapped to a correlation peak (U-23): `(sample,
    /// offset)`, kept while a marker is on that sample.
    refined: Vec<(usize, f64)>,
    /// Sample a one-marker drag last moved its marker to (Shift snap on release, U-23).
    drag_to: Option<usize>,
    /// The correlation curve the refinements were measured on ([`Self::curve_key`]); `None`
    /// after a session restore (the next curve seen is taken as theirs). A replaced / cleared
    /// CCF overlay or a rebuilt lag signal clears them.
    refined_key: Option<usize>,
    /// CCF overlay (W-7).
    pub ccf: Option<CcfOverlay>,
    /// Quick frequency of the V fragment, cached per fragment.
    quick: Option<((usize, usize), String)>,
    /// Full-screen toggle (W-2): the app maximizes the window.
    pub fullscreen: bool,
    drag: Option<Drag>,
    /// V markers hidden by a double-click (U-2).
    marker_stash: Option<(usize, usize)>,
    /// The locked (red) V marker, as its sample position.
    locked: Option<usize>,
    /// Where the locked marker was on the screen when it was locked (fraction of the plot
    /// width; NaN: unknown, e.g. after a session restore) — it returns there when freed off
    /// screen (U-13).
    locked_frac: f64,
    /// The fixed marker of the document's sonogram window, set by the app every frame: the
    /// markers are shared, so a pan here keeps it in place too (U-13).
    pub other_fixed: Option<usize>,
    /// Pans (samples) not yet applied to the markers (U-13).
    panned: f64,
    /// Sub-sample remainder of the marker shifts (U-13).
    pan_resid: f64,
    /// Markers moved by pans since the app last asked (before, after): view navigation, not
    /// an Undo step ([`WaveView::take_marker_follow`]).
    followed: Option<(Selection, Selection)>,
    readout: String,
    peaks: Vec<LagPeak>,
    show_peaks: bool,
    /// `true` if this view is the main body of its document window (offers "Sonogram").
    pub is_main: bool,
    /// The values are in Hz (phase-detector output, W-8): set by the app from the document.
    pub hz_scale: bool,
    /// "Sum" mode: level histogram with Count freqs (W-8).
    pub sum: bool,
    hist: HistPanel,
    /// `Info` overlay (off by default; a new window takes Options ▸ Info by default).
    pub info: bool,
    /// Global Br shown in the overlay.
    br: f64,
    /// The document's parameters were seen once (LPF cut-off copied from Br at open).
    params_seen: bool,
    /// VMW mode (spec §4.6) and its state.
    vmw_mode: bool,
    vmw: Option<VmwPanel>,
    /// The back icon pressed (U-24; `<==` before): the app raises the initial signal's window.
    back: bool,
    /// Last visible sample range (Sum mode, Count freqs).
    visible: (usize, usize),
    /// Width of the plot in the last frame, pixels.
    visible_px: f64,
    /// The plot rectangle of the last frame (tests).
    last_canvas: Rect,
    /// The X, Y and CCF-overlay scale ticks of the last frame (U-21; empty without scales,
    /// the third without a CCF overlay). The buffers are reused from frame to frame.
    last_ticks: [Vec<crate::scales::Tick>; 3],
    /// Rectangles of the X, Y and CCF labels drawn in the last frame, and of the Info panel
    /// (U-21: labels never overlap each other or the panel).
    last_labels: [Vec<Rect>; 3],
    last_info: Option<Rect>,
    /// Buffers of the sinc reconstruction (U-9).
    sinc: crate::plot_util::SincScratch,
}

impl std::fmt::Debug for WaveView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WaveView")
            .field("salt", &self.salt)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

fn components(s: &Samples) -> usize {
    match s {
        Samples::Real(_) => 1,
        Samples::Complex(_) => 3,
    }
}

/// Sample `i` of component `c` (real: 0; complex: 0 = I, 1 = Q, 2 = |z|).
fn comp(s: &Samples, c: usize, i: usize) -> f32 {
    match s {
        Samples::Real(v) => v[i],
        Samples::Complex(v) => match c {
            0 => v[i].re,
            1 => v[i].im,
            _ => v[i].norm(),
        },
    }
}

/// Horizontal view after zooming `v` by `factor` (< 1 zooms in) around pixel `at` of a
/// `w`-pixel plot, clamped to a signal of `len` samples.
fn zoom_view(v: HView, factor: f64, at: f64, w: f64, len: usize) -> HView {
    let centre = v.x0 + at * v.spp;
    let max_spp = (len as f64 / w.max(1.0)).max(1.0 / 64.0);
    let spp = (v.spp * factor).clamp(1.0 / 64.0, max_spp);
    clamp_view(
        HView {
            x0: centre - at * spp,
            spp,
        },
        w,
        len,
    )
}

/// Keep the view inside the signal.
fn clamp_view(v: HView, w: f64, len: usize) -> HView {
    let page = v.spp * w;
    let x0 = v.x0.clamp(0.0, (len as f64 - page).max(0.0));
    HView { x0, spp: v.spp }
}

impl WaveView {
    /// New view of `signal`; the min/max pyramid is built in the background.
    pub fn new(salt: u64, signal: &Signal, mode: WaveMode) -> WaveView {
        let samples = signal.samples.clone();
        let len = samples.len();
        // All full passes over the samples (pyramids, peak level, ACF peaks) run here, never
        // on the UI thread.
        let handle = sa_jobs::spawn("waveform overview", move |ctx| {
            let mut pyrs = Vec::new();
            for c in 0..components(&samples) {
                ctx.check()?;
                pyrs.push(Pyramid::build(len, |i| comp(&samples, c, i)));
            }
            let samples_ref = &samples;
            let peak = pyrs
                .iter()
                .enumerate()
                .take(2)
                .filter_map(|(c, p)| p.range(0, len, &|i| comp(samples_ref, c, i)))
                .fold(0.0f64, |a, (lo, hi)| {
                    a.max(f64::from(lo.abs())).max(f64::from(hi.abs()))
                })
                .max(1e-12);
            let range = pyrs
                .first()
                .and_then(|p| p.range(0, len, &|i| comp(samples_ref, 0, i)))
                .map_or((-peak, peak), |(lo, hi)| (f64::from(lo), f64::from(hi)));
            ctx.check()?;
            let peaks = if mode == WaveMode::Lag {
                lag_peaks(samples.as_real().unwrap_or(&[]), 8)
            } else {
                Vec::new()
            };
            Ok(OverviewData {
                pyrs,
                peak,
                range,
                peaks,
            })
        });
        let sr = signal.info.sample_rate;
        WaveView {
            salt,
            mode,
            sr,
            len,
            kind: signal.info.kind,
            peak: 1.0,
            range: (-1.0, 1.0),
            pyr: Pyr::Building(handle),
            show_i: true,
            show_q: false,
            show_mag: false,
            view: None,
            zstack: Vec::new(),
            pending_span: None,
            vzoom: 1.0,
            vpos: 0.45,
            lpf_fc: DEFAULT_BR,
            lpf_cycles: 1,
            hpf_fc: 30.0f64.min(sr / 4.0),
            rrc_alpha: 0.5,
            filter: WfFilter::Lpf,
            rrc_br: DEFAULT_BR,
            refined: Vec::new(),
            drag_to: None,
            refined_key: None,
            ccf: None,
            quick: None,
            fullscreen: false,
            drag: None,
            marker_stash: None,
            locked: None,
            locked_frac: f64::NAN,
            other_fixed: None,
            panned: 0.0,
            pan_resid: 0.0,
            followed: None,
            readout: String::new(),
            peaks: Vec::new(),
            show_peaks: true,
            is_main: false,
            hz_scale: false,
            sum: false,
            hist: HistPanel::new(salt),
            info: false,
            br: DEFAULT_BR,
            params_seen: false,
            vmw_mode: false,
            vmw: None,
            back: false,
            visible: (0, len),
            visible_px: 800.0,
            last_canvas: Rect::NOTHING,
            last_ticks: [Vec::new(), Vec::new(), Vec::new()],
            last_labels: [Vec::new(), Vec::new(), Vec::new()],
            last_info: None,
            sinc: crate::plot_util::SincScratch::default(),
        }
    }

    /// Follow the document's parameters and the session values: Hz scale, and the global Br
    /// of the overlay (the session's last Br, as in the sonogram's overlay); the LPF cut-off
    /// is copied from Br only the first time (when the window opens, spec §3.3: the
    /// session's measured Br — the document's own never overrides it — else 33.33).
    pub fn set_doc_params(&mut self, p: &SignalParams, shared: &Shared) {
        self.hz_scale = p.hz_scale;
        self.br = shared.br;
        if !self.params_seen {
            self.params_seen = true;
            let br = shared.br_at_open(p).unwrap_or(DEFAULT_BR);
            self.lpf_fc = br.clamp(1.0, (self.sr / 2.0 * 0.98).max(1.0));
            self.rrc_br = br.clamp(1.0, (self.sr / 2.0).max(1.0));
        }
    }

    /// Settings a session stores (E-5): horizontal / vertical zoom, traces, LPF / HPF fields,
    /// Sum mode with its histogram markers, Info, the locked marker and the VMW mode with its
    /// settings.
    pub fn session_state(&self) -> WaveState {
        WaveState {
            view: self.view.map(|v| [v.x0, v.spp]),
            vzoom: self.vzoom,
            vpos: self.vpos,
            show: [self.show_i, self.show_q, self.show_mag],
            lpf_fc: self.lpf_fc,
            lpf_cycles: self.lpf_cycles,
            hpf_fc: self.hpf_fc,
            rrc_alpha: self.rrc_alpha,
            filter: self.filter,
            rrc_br: self.rrc_br,
            refined: self.refined.clone(),
            sum: self.sum,
            hist_markers: self.hist.markers,
            info: self.info,
            locked: self.locked,
            locked_frac: self.locked_frac.is_finite().then_some(self.locked_frac),
            show_peaks: self.show_peaks,
            fullscreen: self.fullscreen,
            vmw_mode: self.vmw_mode,
            vmw: self.vmw.as_ref().map(|v| v.session_state()),
        }
    }

    /// Restore [`WaveView::session_state`] on the window's signal (`sel`: the document's
    /// markers, used when the VMW mode is switched on).
    pub fn restore_session(&mut self, st: &WaveState, signal: &Signal, sel: &Selection) {
        let fin = |v: f64| v.is_finite();
        if let Some([x0, spp]) = st.view
            && fin(x0)
            && fin(spp)
            && spp > 0.0
        {
            self.view = Some(HView { x0, spp });
        }
        if fin(st.vzoom) && st.vzoom > 0.0 {
            self.vzoom = st.vzoom;
        }
        if fin(st.vpos) {
            self.vpos = st.vpos.clamp(0.0, 0.9);
        }
        [self.show_i, self.show_q, self.show_mag] = st.show;
        if fin(st.lpf_fc) && st.lpf_fc > 0.0 {
            self.lpf_fc = st.lpf_fc;
            // The saved cut-off wins over the one copied from Br at open.
            self.params_seen = true;
        }
        self.lpf_cycles = st.lpf_cycles.max(1);
        if fin(st.hpf_fc) && st.hpf_fc > 0.0 {
            self.hpf_fc = st.hpf_fc;
        }
        if fin(st.rrc_alpha) {
            self.rrc_alpha = st.rrc_alpha.clamp(0.05, 1.0);
        }
        self.filter = st.filter;
        if fin(st.rrc_br) && st.rrc_br > 0.0 {
            self.rrc_br = st.rrc_br;
        } else if fin(st.lpf_fc) && st.lpf_fc > 0.0 {
            // An older session: the RRC's Br as the LPF value (both default to Br).
            self.rrc_br = st.lpf_fc.min(self.sr / 2.0);
        }
        self.refined = st
            .refined
            .iter()
            .copied()
            .filter(|(k, o)| *k <= self.len && o.is_finite() && o.abs() <= 0.5)
            .collect();
        self.refined_key = None;
        self.sum = st.sum && self.mode == WaveMode::Signal;
        self.hist.markers = st.hist_markers;
        self.info = st.info;
        self.locked = st.locked.filter(|&p| p <= self.len);
        self.locked_frac = st.locked_frac.filter(|f| f.is_finite()).unwrap_or(f64::NAN);
        self.show_peaks = st.show_peaks;
        self.fullscreen = st.fullscreen;
        if st.vmw_mode {
            self.open_vmw(signal, sel);
        }
        if let (Some(v), Some(vs)) = (self.vmw.as_mut(), st.vmw.as_ref()) {
            v.restore_session(vs);
        }
        self.vmw_mode = st.vmw_mode && self.vmw.is_some();
    }

    /// LPF cut-off (Hz).
    #[cfg(test)]
    pub fn lpf_cutoff(&self) -> f64 {
        self.lpf_fc
    }

    /// The back icon ("Back to the signal before the filter", U-24) was pressed since the
    /// last call.
    pub fn take_back(&mut self) -> bool {
        std::mem::take(&mut self.back)
    }

    /// The active filter of the top toolbar (U-24, tests).
    #[cfg(test)]
    pub fn filter(&self) -> WfFilter {
        self.filter
    }

    /// The filter switch `<==` / `==>` (U-24): LPF ⇄ RRC. A click on the `LPF` / `RRC`
    /// caption selects that filter instead (no toggle).
    pub fn toggle_filter(&mut self) {
        self.filter = match self.filter {
            WfFilter::Lpf => WfFilter::Rrc,
            WfFilter::Rrc => WfFilter::Lpf,
        };
    }

    /// The operation of the run button (`▶LPF` / `▶RRC`) with the toolbar's values.
    pub fn filter_op(&self) -> Operation {
        match self.filter {
            WfFilter::Lpf => {
                let mut op = Operation::new(OpKind::Lowpass);
                op.params.cutoff_hz = Some(self.lpf_fc);
                op.params.passes = Some(self.lpf_cycles);
                op
            }
            WfFilter::Rrc => {
                let mut op = Operation::new(OpKind::Rrc);
                op.params.br = Some(self.rrc_br);
                op.params.rrc = Some(self.rrc_alpha);
                op
            }
        }
    }

    /// Caption of the run button.
    pub fn run_label(&self) -> &'static str {
        match self.filter {
            WfFilter::Lpf => "▶LPF",
            WfFilter::Rrc => "▶RRC",
        }
    }

    /// Sub-sample position of the V marker at sample `t` (U-23): `t` plus the refinement of a
    /// peak snap on that sample.
    fn marker_pos(&self, t: usize) -> f64 {
        t as f64
            + self
                .refined
                .iter()
                .find(|(k, _)| *k == t)
                .map_or(0.0, |r| r.1)
    }

    /// `true` if one of the V markers carries a refinement (U-23).
    fn has_refined(&self, sel: &Selection) -> bool {
        sel.time
            .is_some_and(|(s, e)| self.refined.iter().any(|(k, _)| *k == s || *k == e))
    }

    /// The V markers clamped to the signal, at their refined positions (U-23).
    pub fn marker_span(&self, sel: &Selection) -> Option<(f64, f64)> {
        sel.time_clamped(self.len)
            .map(|(a, b)| (self.marker_pos(a), self.marker_pos(b)))
    }

    /// Δt in seconds of the V markers with their refinements (U-23; VMW's TS); `None` without
    /// a non-empty pair.
    pub fn marker_dt(&self, sel: &Selection) -> Option<f64> {
        self.marker_span(sel)
            .map(|(a, b)| (b - a) / self.sr)
            .filter(|d| *d > 0.0)
    }

    /// Drop refinements of samples no marker is on any more.
    fn prune_refined(&mut self, sel: &Selection) {
        let keep = sel.time;
        self.refined
            .retain(|(k, _)| keep.is_some_and(|(s, e)| *k == s || *k == e));
    }

    /// Identity of the shown correlation (U-23): the lag signal's samples in the ACF window,
    /// the CCF overlay's values in WF (0 without one).
    fn curve_key(&self, signal: &Signal) -> usize {
        match self.mode {
            WaveMode::Lag => match &signal.samples {
                Samples::Real(v) => v.as_ptr() as usize,
                Samples::Complex(v) => v.as_ptr() as usize,
            },
            WaveMode::Signal => self.ccf.as_ref().map_or(0, |c| c.values.as_ptr() as usize),
        }
    }

    /// Drop the refinements when the curve they were measured on is gone (a new / cleared
    /// CCF, a rebuilt lag signal): stale offsets must not feed Info, the Δt or VMW.
    fn check_curve(&mut self, signal: &Signal) {
        let key = self.curve_key(signal);
        match self.refined_key {
            Some(k) if k != key => {
                self.refined.clear();
                self.refined_key = Some(key);
            }
            Some(_) => {}
            None => self.refined_key = Some(key),
        }
    }

    fn set_refined(&mut self, k: usize, off: f64) {
        self.refined.retain(|(j, _)| *j != k);
        self.refined.push((k, off));
    }

    /// `Peak` is available (U-23): the ACF window, or a CCF overlay in WF.
    pub fn snap_available(&self) -> bool {
        match self.mode {
            WaveMode::Lag => self.len >= 3,
            WaveMode::Signal => self.ccf.as_ref().is_some_and(|c| c.values.len() >= 3),
        }
    }

    /// Half-width of the peak search window in samples: ±[`SNAP_PX`] pixels of the current
    /// view, at least [`SNAP_MIN`] samples.
    fn snap_half(&self) -> usize {
        let spp = self
            .view
            .map_or(self.len as f64 / self.visible_px.max(1.0), |v| v.spp);
        ((SNAP_PX * spp).round() as usize).max(SNAP_MIN)
    }

    /// The peak a marker at sample `t` snaps to and its refined position: on the ACF (never
    /// lag 0) or on the CCF overlay.
    fn find_peak(&self, signal: &Signal, t: usize) -> Option<(usize, f64)> {
        use sa_dsp::peak::{refine_peak, snap_peak};
        let half = self.snap_half();
        match self.mode {
            WaveMode::Lag => {
                if t == 0 {
                    return None;
                }
                let s = &signal.samples;
                let y = |i: usize| match s {
                    Samples::Real(v) => f64::from(v[i]),
                    Samples::Complex(v) => f64::from(v[i].norm()),
                };
                let k = snap_peak(y, s.len(), t, half, 1)?;
                Some((k, refine_peak(y, s.len(), k)))
            }
            WaveMode::Signal => {
                let v = &self.ccf.as_ref()?.values;
                let y = |i: usize| f64::from(v[i]);
                let k = snap_peak(y, v.len(), t, half, 0)?;
                Some((k, refine_peak(y, v.len(), k)))
            }
        }
    }

    /// Peak snapping (U-23): move the V markers (`only`: just the one at that sample) to the
    /// nearest peak of the shown correlation and keep their refined positions; a locked marker
    /// and, in the ACF, a marker at lag 0 stay; a marker never lands on the other one.
    /// Returns `true` if a peak was found for a marker.
    pub fn snap_markers(
        &mut self,
        sel: &mut Selection,
        signal: &Signal,
        only: Option<usize>,
    ) -> bool {
        let Some((s, e)) = sel.time else {
            return false;
        };
        if !self.snap_available() {
            return false;
        }
        self.check_curve(signal);
        let mut ends = [s, e];
        let mut found = false;
        for i in 0..2 {
            let t = ends[i];
            if self.locked == Some(t) || only.is_some_and(|o| o != t) {
                continue;
            }
            if let Some((k, r)) = self.find_peak(signal, t)
                && k != ends[1 - i]
            {
                found = true;
                ends[i] = k;
                // Refined after the move: an old refinement of `t` must not stay on `k`.
                self.refined.retain(|(j, _)| *j != t);
                self.set_refined(k, r - k as f64);
            }
        }
        *sel = sel.with_time(ends[0], ends[1]);
        self.prune_refined(sel);
        if found {
            self.readout = self.span_text(sel);
        }
        found
    }

    /// `dlag … 1/lag …` (ACF) or `dT … S …` of the V markers with their refinements.
    fn span_text(&self, sel: &Selection) -> String {
        let Some((a, b)) = self.marker_span(sel) else {
            return String::new();
        };
        let dt = (b - a) / self.sr;
        let f = if dt > 0.0 { 1.0 / dt } else { 0.0 };
        match self.mode {
            WaveMode::Lag => format!(
                "dlag = {}   1/lag = {}",
                lag_text_fine(dt, self.sr),
                fmt_hz(f, 6)
            ),
            WaveMode::Signal => format!("dT = {}   S = {}", format_mmss(dt), fmt_hz(f, 6)),
        }
    }

    /// Switch to the VMW mode (spec §4.6): the line time is the Δt of the V markers (the last
    /// dT measured in WF), the raster starts at the first V marker.
    pub fn open_vmw(&mut self, signal: &Signal, sel: &Selection) {
        if self.mode != WaveMode::Signal {
            return;
        }
        // The refined Δt of a peak snap (U-23), else the markers' samples.
        self.check_curve(signal);
        self.prune_refined(sel);
        let t = self.marker_dt(sel);
        let start = sel.time.map(|(a, _)| self.marker_pos(a) / self.sr);
        let comp = self.primary();
        match &mut self.vmw {
            // Kept across toggles: only TS / start follow the markers, the source follows
            // the component selection (no copy of the record on the UI thread).
            Some(v) => {
                v.set_source(signal, comp);
                v.retarget(t, start);
            }
            None => {
                self.vmw = Some(VmwPanel::new(
                    self.salt,
                    signal,
                    comp,
                    t,
                    start.unwrap_or(0.0),
                ))
            }
        }
        self.vmw_mode = true;
    }

    /// Component used by Sum and VMW: real records 0; I/Q: I (0), or |z| (2) when the `|z|`
    /// trace is on.
    fn primary(&self) -> usize {
        if self.kind == SignalKind::Complex && self.show_mag {
            2
        } else {
            0
        }
    }

    /// Name of [`Self::primary`] for the overlay (`None` for real records).
    fn primary_name(&self) -> Option<&'static str> {
        (self.kind == SignalKind::Complex).then_some(if self.show_mag { "|z|" } else { "I" })
    }

    /// The VMW state (screenshot mode).
    pub fn vmw_mut(&mut self) -> Option<&mut VmwPanel> {
        self.vmw.as_mut()
    }

    /// `true` while the window shows the VMW mode (also: context help, X-1).
    pub fn in_vmw(&self) -> bool {
        self.vmw_mode
    }

    /// `true` once the overview is ready (screenshot mode).
    pub fn is_settled(&mut self) -> bool {
        self.poll();
        let vmw_ok = !self.vmw_mode || self.vmw.as_mut().is_none_or(|v| v.is_settled());
        !matches!(self.pyr, Pyr::Building(_)) && (!self.sum || self.hist.is_settled()) && vmw_ok
    }

    /// Markers of the histogram (for the demodulators, W-6).
    pub fn hist_markers(&self) -> Option<(f64, f64)> {
        match self.hist.markers {
            [Some(a), Some(b)] => Some((a.min(b), a.max(b))),
            _ => None,
        }
    }

    /// Grid size found by Count freqs.
    pub fn hist_grid(&self) -> Option<usize> {
        self.hist.grid().map(|g| g.n)
    }

    /// Screenshot mode: show the histogram with markers and run Count freqs.
    pub fn startup_hist(&mut self, signal: &Signal, sel: &Selection, lo: f64, hi: f64) {
        self.sum = true;
        self.hist.markers = [Some(lo), Some(hi)];
        let r = sel.time_clamped(self.len).unwrap_or((0, self.len));
        self.hist.start_count(signal, r, self.primary());
    }

    fn poll(&mut self) {
        if let Pyr::Building(h) = &mut self.pyr
            && let Some(o) = h.take_result()
        {
            self.pyr = match o {
                JobOutcome::Done(d) => {
                    self.peak = d.peak;
                    self.range = d.range;
                    self.peaks = d.peaks;
                    Pyr::Ready(Arc::new(d.pyrs))
                }
                _ => Pyr::Failed,
            };
        }
    }

    /// Zoom to the V fragment in the next frame (W-2 quick zoom).
    pub fn zoom_to(&mut self, sel: &Selection) {
        if let Some((a, b)) = sel.time_clamped(self.len) {
            let pad = (b - a) as f64 * 0.02;
            self.pending_span = Some((a as f64 - pad, b as f64 + pad));
        }
    }

    /// Show the whole signal in the next frame (e.g. to see all CCF peaks).
    pub fn show_all(&mut self) {
        self.view = None;
    }

    /// Visible time span (s) when zoomed; `None` for the whole signal (U-4).
    pub fn time_span(&self) -> Option<(f64, f64)> {
        let v = self.view?;
        let page = v.spp * self.visible_px;
        let whole = v.x0 <= 0.0 && v.x0 + page >= self.len as f64;
        (!whole && self.sr > 0.0).then(|| (v.x0 / self.sr, (v.x0 + page) / self.sr))
    }

    /// Open showing `(t0, t1)` seconds (a derived window, U-4); clamped to the signal.
    pub fn set_time_span(&mut self, (t0, t1): (f64, f64)) {
        if t0.is_finite() && t1.is_finite() && t1 > t0 && self.sr > 0.0 {
            self.pending_span = Some((t0 * self.sr, t1 * self.sr));
        }
    }

    /// The full view (U-3): the whole signal, vertical scale 1.
    pub fn full_view(&mut self) {
        if let Some(v) = self.view {
            self.zstack.push(v);
        }
        self.view = None;
        self.vzoom = 1.0;
    }

    /// U-13: with Markers stay on screen when scrolling, the pans since the last call move
    /// the V markers by the same number of samples (the locked marker keeps its sample; the
    /// pair stops at the signal's ends). Not while a marker is dragged. Off: the markers keep
    /// their samples.
    fn follow_markers(&mut self, ctx: &egui::Context, sel: &mut Selection) {
        let ds = std::mem::take(&mut self.panned);
        if ds == 0.0 || !ds.is_finite() {
            return;
        }
        let Some(time) = sel
            .time
            .filter(|_| crate::plot_util::markers_on_screen(ctx) && self.drag.is_none())
        else {
            self.pan_resid = 0.0;
            return;
        };
        let want = self.pan_resid + ds;
        let d = want.round();
        self.pan_resid = want - d;
        if d == 0.0 {
            return;
        }
        let Some(fixed) = crate::markers::pan_anchor(time, self.locked, self.other_fixed) else {
            // Both markers are fixed (one here, one in the sonogram): nothing moves.
            self.pan_resid = 0.0;
            return;
        };
        let new = crate::markers::follow_pan(time, d as i64, fixed, self.len);
        if crate::markers::moved_by(time, new)
            != crate::markers::expected_move(time, d as i64, fixed)
        {
            self.pan_resid = 0.0;
        }
        let before = *sel;
        *sel = sel.with_time(new.0, new.1);
        // Refinements (U-23) ride with their markers when both move by the same number of
        // samples; on a one-sided pan (a locked / fixed marker) the moved marker leaves its
        // peak: only the refinement of the one that stayed is kept.
        let (d0, d1) = (new.0 as i64 - time.0 as i64, new.1 as i64 - time.1 as i64);
        if d0 == d1 {
            for r in &mut self.refined {
                r.0 = if r.0 == time.0 {
                    new.0
                } else if r.0 == time.1 {
                    new.1
                } else {
                    r.0
                };
            }
        } else {
            let stayed = |k: usize| (k == time.0 || k == time.1) && (k == new.0 || k == new.1);
            self.refined.retain(|(k, _)| stayed(*k));
        }
        if *sel != before {
            self.followed = Some((self.followed.map_or(before, |f| f.0), *sel));
        }
    }

    /// The locked (red) V marker, if any (U-13: the sonogram keeps it in place when it pans).
    pub fn locked_marker(&self) -> Option<usize> {
        self.locked
    }

    /// Lock a V marker (tests).
    #[cfg(test)]
    pub fn set_locked(&mut self, at: Option<usize>) {
        self.locked = at;
    }

    /// The plot rectangle of the last frame (tests).
    #[cfg(test)]
    pub fn plot_rect(&self) -> Rect {
        self.last_canvas
    }

    /// The X and Y scale ticks of the last frame (tests; empty without scales, U-21).
    #[cfg(test)]
    pub fn scale_ticks_shown(&self) -> &[Vec<crate::scales::Tick>; 3] {
        &self.last_ticks
    }

    /// Markers moved by pans (U-13) since the last call: `(before, after)`; the app keeps
    /// them out of Undo.
    pub fn take_marker_follow(&mut self) -> Option<(Selection, Selection)> {
        self.followed.take()
    }

    /// Time (s) or lag (ms) text of sample `i`.
    /// `fine`: a sample and a pixel are both shorter than 1 µs (a high sample rate zoomed in):
    /// the text resolves nanoseconds so it agrees with the sub-µs scale labels (U-21);
    /// otherwise the usual µs text.
    fn x_text(&self, i: f64, fine: bool) -> String {
        let t = i / self.sr;
        match (self.mode, fine) {
            (WaveMode::Signal, false) => format_mmss(t),
            (WaveMode::Signal, true) => mmss_ns(t),
            (WaveMode::Lag, false) => lag_text(t),
            (WaveMode::Lag, true) => lag_text_ns(t),
        }
    }

    /// Draw the window body.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        sel: &mut Selection,
        signal: &Signal,
    ) -> Vec<ViewAction> {
        self.poll();
        self.check_curve(signal);
        self.prune_refined(sel);
        let mut actions = Vec::new();
        let dt = self.marker_dt(sel);
        if self.vmw_mode
            && let Some(v) = self.vmw.as_mut()
        {
            // `As time`: the refined Δt of a peak snap (U-23).
            if v.ui(ui, dt, self.info).back {
                self.vmw_mode = false;
            }
            return actions;
        }
        self.vmw_mode = false;
        self.top_toolbar(ui, sel, signal);
        let low_h = 26.0;
        let side = if self.mode == WaveMode::Lag && self.show_peaks && !self.peaks.is_empty() {
            300.0
        } else {
            0.0
        };
        let h = (ui.available_height() - low_h).max(120.0);
        ui.horizontal(|ui| {
            let w = (ui.available_width() - side).max(200.0);
            let (outer, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
            self.canvas(ui, outer, sel, signal, &mut actions);
            if side > 0.0 {
                ui.vertical(|ui| {
                    ui.set_width(side - 10.0);
                    self.peak_panel(ui, sel);
                });
            }
        });
        self.lower_toolbar(ui, sel, signal, &mut actions);
        actions
    }

    /// Set the active filter of the top toolbar (U-24, tests).
    #[cfg(test)]
    pub fn set_filter(&mut self, f: WfFilter) {
        self.filter = f;
    }

    fn top_toolbar(&mut self, ui: &mut egui::Ui, sel: &Selection, signal: &Signal) {
        let sr = self.sr;
        ui.horizontal(|ui| {
            if self.mode == WaveMode::Lag {
                ui.label(
                    RichText::new(format!(
                        "ACF: {} lags, {} per sample",
                        signal.info.len,
                        lag_text(1.0 / sr)
                    ))
                    .weak(),
                );
                ui.add_space(ui.available_width() - 60.0);
                ui.checkbox(&mut self.info, "Info");
                return;
            }
            // The filter switch (U-24, SA 6.2.1.4): `LPF [value] <== RRC [α] [slider]`; the arrow
            // points at the active filter and toggles it, the other side is greyed; a click on a
            // caption selects that filter (nothing happens on the active one — SA's help says
            // the caption "switches"; a selection is less surprising). In RRC mode the value
            // combo is the RRC's Br.
            let rrc = self.filter == WfFilter::Rrc;
            let caption = |ui: &mut egui::Ui, text: &str, active: bool, tip: &str| {
                let t = RichText::new(text).strong();
                let t = if active { t } else { t.weak() };
                let r = ui
                    .add(egui::Label::new(t).sense(Sense::click()))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(tip);
                crate::tour::anchored(r, &format!("tool:{text}"))
            };
            let switch_tip = "The filter switch: click to change between LPF and RRC (the \
                              arrow points at the active filter; ▶LPF / ▶RRC below runs it)";
            let mut toggle = false;
            let mut select = None;
            if caption(
                ui,
                "LPF",
                !rrc,
                "Click to select the LPF (the <== arrow toggles LPF / RRC)",
            ) {
                select = Some(WfFilter::Lpf);
            }
            let mut value = if rrc { self.rrc_br } else { self.lpf_fc };
            let (br, cycles) = (self.br, &mut self.lpf_cycles);
            // One editable combo: type + Enter, or pick from the list (SA's LPF box).
            let (ch, r) = ui_kit::edit_combo(
                ui,
                ("lpf", self.salt),
                &mut value,
                |v| trim_num(v, 3),
                54.0,
                |ui, v| {
                    if br < sr / 2.0
                        && ui
                            .selectable_label(
                                false,
                                format!("{} (Br)", fmt_freq_upto(br, HZ_DEC_FINE)),
                            )
                            .clicked()
                    {
                        *v = br;
                        ui.close();
                    }
                    for f in LPF_LIST {
                        if f < sr / 2.0 && ui.selectable_label(*v == f, trim_num(f, 0)).clicked() {
                            *v = f;
                            ui.close();
                        }
                    }
                    if !rrc {
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label("cycles");
                            ui.add(egui::DragValue::new(cycles).range(1..=sa_dsp::iir::MAX_CYCLES))
                                .on_hover_text("Number of soft filtering passes (W-3)");
                        });
                    }
                },
            );
            if rrc {
                r.on_hover_text(format!(
                    "RRC mode: Br of the RRC matched filter, Bd (type and press Enter, or pick \
                     from the list; copied from Br when the window opens). ▶RRC below starts \
                     the filter: zero-phase root-raised cosine, α {}, −3 dB at Br/2.",
                    trim_num(self.rrc_alpha, 2)
                ));
            } else {
                r.on_hover_text(format!(
                    "LPF cut-off, 1 Hz … Fd/2 (type and press Enter, or pick from the list; \
                     copied from Br when the window opens). ▶LPF below starts the filter.\n\
                     {} cycle(s): {:.1} dB at 2 × cut-off (bilinear Butterworth, zero phase).",
                    self.lpf_cycles,
                    20.0 * sa_dsp::iir::lowpass_gain_digital(
                        2.0 * self.lpf_fc,
                        self.lpf_fc,
                        self.lpf_cycles,
                        sr
                    )
                    .max(1e-30)
                    .log10()
                ));
            }
            if ch {
                if rrc {
                    self.rrc_br = value.clamp(1.0, (sr / 2.0).max(1.0));
                } else {
                    self.lpf_fc = value.clamp(1.0, sr / 2.0 * 0.98);
                }
            }
            if crate::tour::anchored(
                ui.button(RichText::new(if rrc { "==>" } else { "<==" }).strong())
                    .on_hover_text(switch_tip),
                "tool:filter switch",
            ) {
                toggle = true;
            }
            if caption(
                ui,
                "RRC",
                rrc,
                "Click to select the RRC matched filter (the <== arrow toggles LPF / RRC). A \
                 small α (< 0.2) needs a longer filter (4/α symbols): slower, longer transients \
                 at the ends",
            ) {
                select = Some(WfFilter::Rrc);
            }
            ui.add_enabled_ui(rrc, |ui| {
                ui.add(
                    egui::DragValue::new(&mut self.rrc_alpha)
                        .range(0.05..=1.0)
                        .speed(0.01)
                        .fixed_decimals(2),
                )
                .on_hover_text("RRC roll-off α (0.05 … 1)");
                ui.add(egui::Slider::new(&mut self.rrc_alpha, 0.05..=1.0).show_value(false))
                    .on_hover_text("RRC roll-off α (0.05 … 1)");
            })
            .response
            .on_disabled_hover_text("RRC roll-off α: switch the filter to RRC first (<==)");
            if toggle {
                self.toggle_filter();
            } else if let Some(f) = select {
                self.filter = f;
            }
            // Quick frequency of the V fragment (W-5).
            let q = self.quick_text(sel, signal);
            egui::Frame::new()
                .fill(ui.visuals().extreme_bg_color)
                .inner_margin(egui::Margin::symmetric(8, 2))
                .show(ui, |ui| {
                    ui.set_min_width(130.0);
                    ui.label(RichText::new(q).monospace());
                })
                .response
                .on_hover_text(
                    "Operative measurement of the frequency of the fragment between the V \
                     markers (zero crossings; I/Q: mean phase step)",
                );
            if ui
                .add(
                    egui::Button::new(RichText::new("- VMW -").color(Color32::WHITE))
                        .fill(Color32::from_rgb(60, 120, 210)),
                )
                .on_hover_text("Switch this window to the VMW raster (V-1); WaveForm returns")
                .clicked()
            {
                self.open_vmw(signal, sel);
            }
            let r = ui.checkbox(&mut self.sum, "Sum").on_hover_text(
                "Histogram of the visible part (W-8): yellow when the values are in Hz (phase \
                 detector), green otherwise. Right-drag sets the H markers; popup → Count freqs",
            );
            crate::tour::anchor(ui, "tool:Sum", r.rect);
            ui.checkbox(&mut self.info, "Info");
        });
    }

    /// Text of the frequency read-out, computed once per V fragment.
    fn quick_text(&mut self, sel: &Selection, signal: &Signal) -> String {
        let Some((a, b)) = sel.time_clamped(self.len).filter(|(a, b)| b - a >= 3) else {
            return fmt_hz(0.0, HZ_DEC);
        };
        if b - a > QUICK_MAX {
            return "fragment too long".into();
        }
        if let Some((k, t)) = &self.quick
            && *k == (a, b)
        {
            return t.clone();
        }
        let frag = sa_dsp::pointwise::copy_range(&signal.samples, (a, b));
        let t = match sa_dsp::measure::quick_freq(&frag, self.sr) {
            Some(f) => fmt_hz(f, HZ_DEC),
            None => fmt_hz(0.0, HZ_DEC),
        };
        self.quick = Some(((a, b), t.clone()));
        t
    }

    fn lower_toolbar(
        &mut self,
        ui: &mut egui::Ui,
        sel: &mut Selection,
        signal: &Signal,
        actions: &mut Vec<ViewAction>,
    ) {
        let w = self.last_width();
        let len = self.len;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let v = self.view.unwrap_or(HView {
                x0: 0.0,
                spp: (len.max(1) as f64 / w).max(1.0 / 64.0),
            });
            if ui_kit::tool(ui, true, "◀▶", "Horizontal scale: stretch").clicked() {
                self.view = Some(zoom_view(v, 0.5, w / 2.0, w, len.max(1)));
            }
            if ui_kit::tool(ui, true, "▶◀", "Horizontal scale: shrink").clicked() {
                self.view = Some(zoom_view(v, 2.0, w / 2.0, w, len.max(1)));
            }
            if ui_kit::tool(ui, true, "▲▼", "Vertical scale: stretch").clicked() {
                self.vzoom = (self.vzoom * 2.0).min(1e6);
            }
            if ui_kit::tool(ui, true, "▼▲", "Vertical scale: shrink").clicked() {
                self.vzoom = (self.vzoom / 2.0).max(1e-3);
            }
            let zin = sel.time_clamped(len).is_some_and(|(a, b)| b > a);
            if ui_kit::tool(
                ui,
                zin,
                "Z+",
                "Fragment between the V markers over the whole window",
            )
            .clicked()
                && let Some((a, b)) = sel.time_clamped(len)
            {
                if let Some(v) = self.view {
                    self.zstack.push(v);
                }
                self.pending_span = Some((a as f64, b as f64));
            }
            if ui_kit::tool(
                ui,
                !self.zstack.is_empty(),
                "Z-",
                "Back to the scale before Z+",
            )
            .clicked()
            {
                self.view = self.zstack.pop();
            }
            if crate::plot_util::zoom_reset_button(ui, true) {
                self.full_view();
            }
            // U-23: the V markers jump to the nearest peak of the ACF / CCF.
            let peak_ok = self.snap_available() && sel.time.is_some();
            let lag = self.mode == WaveMode::Lag;
            let tip = format!(
                "Set each V marker to the nearest peak of the {} (highest local maximum within \
                 ±{SNAP_PX:.0} px); the locked (red) marker{} stays. The peak's lag is refined \
                 between samples (parabola through 3 samples): Info, the ACF peak list and VMW \
                 use it. Shift while releasing a marker drag snaps that marker.{}",
                if lag { "ACF" } else { "CCF" },
                if lag { " and a marker at lag 0" } else { "" },
                if peak_ok {
                    ""
                } else {
                    "\n\nUnavailable: needs the ACF window or a CCF overlay, and V markers"
                }
            );
            if ui_kit::tool(ui, peak_ok, "Peak", &tip).clicked() {
                self.snap_markers(sel, signal, None);
            }
            ui.add_space(4.0);
            let busy =
                matches!(self.pyr, Pyr::Building(_)) || (self.sum && !self.hist.is_settled());
            ui.add(
                egui::ProgressBar::new(if busy { 0.5 } else { 0.0 })
                    .desired_width(70.0)
                    .desired_height(12.0)
                    .corner_radius(0.0)
                    .animate(busy),
            );
            ui.add_space(4.0);
            if self.mode == WaveMode::Signal {
                // The active filter of the top toolbar (U-24).
                op_tool(
                    ui,
                    &self.filter_op(),
                    signal,
                    sel,
                    self.run_label(),
                    actions,
                );
                // The old `<==`: raise the signal before the WF processing chain (U-24, #18).
                if crate::sa_icons::icon_button(
                    ui,
                    crate::sa_icons::Icon::Back,
                    "Back to the signal before the filter: raise the window of the signal before \
                     the WF processing (LPF / RRC / HPF / Copy) — every filter here made a new \
                     window",
                    Ok(()),
                )
                .clicked()
                {
                    self.back = true;
                }
                if ui_kit::tool(ui, true, "■", "Stop the current process").clicked() {
                    actions.push(ViewAction::StopJobs);
                }
                op_tool(
                    ui,
                    &Operation::new(OpKind::Copy),
                    signal,
                    sel,
                    "Copy",
                    actions,
                );
            }
            if ui_kit::tool(ui, true, "Save", "Save as… (WAV / RAW, W-9)").clicked() {
                actions.push(ViewAction::SaveAs);
            }
            if self.mode == WaveMode::Signal {
                let markers = self.hist_markers();
                if ui_kit::tool(
                    ui,
                    true,
                    "FSK dem",
                    "Send the V fragment (whole signal without V markers) to the FSK-2 / MFSK \
                     demodulator (W-6); levels from Count freqs (else 2), the Sum H markers \
                     become its level markers. It works on the phase-detector output (Hz); an \
                     I/Q signal is not demodulated — the window offers the Phase detector",
                )
                .clicked()
                {
                    let levels = self.hist_grid().map_or(2, |n| n as u32);
                    actions.push(ViewAction::FskDemod { levels, markers });
                }
                op_tool(
                    ui,
                    &Operation::new(OpKind::Acf),
                    signal,
                    sel,
                    "ACF",
                    actions,
                );
                let ccf = Operation::new(OpKind::Ccf);
                let check = ccf.check(signal, sel);
                let tip = "CCF of the V fragment with the whole signal, drawn over the dimmed \
                           signal; the fragment is painted yellow (W-7)";
                if ui_kit::tool(ui, check.is_ok(), "CCF", tip).clicked() {
                    actions.push(ViewAction::Ccf);
                }
            }
            ui.add_space(8.0);
            ui.label(RichText::new(&self.readout).monospace().size(11.0));
            match self.pyr {
                Pyr::Building(_) => {
                    ui.label(RichText::new("building overview… (preview)").weak());
                }
                Pyr::Failed => {
                    ui.label(RichText::new("overview unavailable (preview)").weak());
                }
                Pyr::Ready(_) => {}
            }
        });
    }

    /// Plot, X scale and Y scale rectangles in `outer` (the plot area with its scroll bars):
    /// with `scales` (U-21) the Y scale is the [`crate::scales::AXIS_W`] strip left of the
    /// plot and the X scale the [`crate::scales::AXIS_H`] strip between the plot and the
    /// horizontal scroll bar; without, the plot is exactly what it was before the scales.
    fn layout(outer: Rect, scales: bool) -> (Rect, Option<Rect>, Option<Rect>) {
        use crate::scales::{AXIS_H, AXIS_W};
        let (aw, ah) = if scales { (AXIS_W, AXIS_H) } else { (0.0, 0.0) };
        // A very narrow / low area keeps at least a 1-point plot.
        let right = outer.right() - ui_kit::BAR;
        let bottom = outer.bottom() - ui_kit::BAR - ah;
        let rect = Rect::from_min_max(
            Pos2::new((outer.left() + aw).min(right - 1.0), outer.top()),
            Pos2::new(right, bottom.max(outer.top() + 1.0)),
        );
        if !scales {
            return (rect, None, None);
        }
        let xaxis = Rect::from_min_max(
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom() + ah),
        );
        let yaxis = Rect::from_min_max(
            Pos2::new(outer.left(), rect.top()),
            Pos2::new(rect.left(), rect.bottom()),
        );
        (rect, Some(xaxis), Some(yaxis))
    }

    /// Ticks of the X scale (time, or lag in lag mode) and the Y scale (value, or Hz after
    /// the phase detector) of the plot `rect` with the view `v` and the vertical mapping
    /// `ym` (U-21). A tick's position is exactly where the cursor read-out shows its value.
    fn scale_ticks(&self, rect: Rect, v: HView, ym: YMap, out: &mut [Vec<crate::scales::Tick>; 3]) {
        use crate::scales::{Tick, XUnit, YUnit, x_ticks, y_ticks};
        let [xs, ys, cs] = out;
        xs.clear();
        ys.clear();
        cs.clear();
        // The CCF overlay's own correlation scale (W-7), at the plot's right edge.
        if self.ccf.is_some() {
            let (lo, hi) = self.ccf_range();
            cs.extend(
                y_ticks(YUnit::Value, lo, hi, rect.height())
                    .into_iter()
                    .map(|(val, label)| Tick {
                        pos: ccf_y(rect, (lo, hi), val),
                        value: val,
                        label,
                    }),
            );
        }
        if self.sr > 0.0 {
            let unit = match self.mode {
                WaveMode::Signal => XUnit::Time,
                WaveMode::Lag => XUnit::Lag,
            };
            let w = f64::from(rect.width());
            let (lo, hi) = (v.x0 / self.sr, (v.x0 + w * v.spp) / self.sr);
            xs.extend(
                x_ticks(unit, lo, hi, rect.width())
                    .into_iter()
                    .map(|(t, label)| Tick {
                        pos: rect.left() + ((t * self.sr - v.x0) / v.spp) as f32,
                        value: t,
                        label,
                    }),
            );
        }
        let unit = if self.hz_scale && self.mode == WaveMode::Signal {
            YUnit::Hz
        } else {
            YUnit::Value
        };
        ys.extend(
            y_ticks(unit, ym.v(rect.bottom()), ym.v(rect.top()), rect.height())
                .into_iter()
                .map(|(val, label)| Tick {
                    pos: ym.y(val),
                    value: val,
                    label,
                }),
        );
    }

    /// Paint the X and Y scales (U-21) around the plot `rect`.
    fn paint_scales(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        xaxis: Rect,
        yaxis: Rect,
        v: HView,
        ym: YMap,
    ) {
        let mut ticks = std::mem::take(&mut self.last_ticks);
        self.scale_ticks(rect, v, ym, &mut ticks);
        self.last_labels[0] = crate::scales::paint_x(ui, rect, xaxis, &ticks[0]);
        self.last_labels[1] = crate::scales::paint_y(ui, rect, yaxis, &ticks[1]);
        // The CCF overlay's labels are painted after the Info panel, around it.
        self.last_ticks = ticks;
    }

    /// Fixed vertical range of the CCF overlay (W-7): ±1 (I/Q: 0…1) with a margin.
    fn ccf_range(&self) -> (f64, f64) {
        if self.kind == SignalKind::Complex {
            (-0.05, 1.1)
        } else {
            (-1.1, 1.1)
        }
    }

    /// Width of the plot in the last frame (zoom buttons).
    fn last_width(&self) -> f64 {
        self.visible_px.max(100.0)
    }

    #[allow(clippy::too_many_lines)]
    fn canvas(
        &mut self,
        ui: &mut egui::Ui,
        outer: Rect,
        sel: &mut Selection,
        signal: &Signal,
        actions: &mut Vec<ViewAction>,
    ) {
        // Options ▸ Show scales (U-21): the Y scale left of the plot, the X scale between the
        // plot and the horizontal scroll bar; off: the plot fills the space (as before).
        let scales = crate::scales::show_scales(ui.ctx());
        let (rect, xaxis, yaxis) = Self::layout(outer, scales);
        let w = f64::from(rect.width()).max(1.0);
        self.visible_px = w;
        let len = self.len.max(1);
        // Horizontal view.
        if let Some((a, b)) = self.pending_span.take() {
            let spp = ((b - a) / w).max(1.0 / 64.0);
            self.view = Some(clamp_view(HView { x0: a, spp }, w, len));
        }
        let fit = HView {
            x0: 0.0,
            spp: (len as f64 / w).max(1.0 / 64.0),
        };
        let mut v = clamp_view(self.view.unwrap_or(fit), w, len);
        // Horizontal scroll bar: moving through the file.
        let mut x0 = v.x0;
        if ui_kit::scroll_bar_at(
            ui,
            ("wf_h", self.salt),
            Rect::from_min_max(
                Pos2::new(rect.left(), xaxis.map_or(rect.bottom(), |a| a.bottom())),
                Pos2::new(rect.right(), outer.bottom()),
            ),
            true,
            &mut x0,
            v.spp * w,
            len as f64,
        ) {
            self.panned += x0 - v.x0;
            v.x0 = x0;
        }
        // Right scroll bar: displacement of the trace relative to zero.
        ui_kit::scroll_bar_at(
            ui,
            ("wf_v", self.salt),
            Rect::from_min_max(
                Pos2::new(rect.right(), rect.top()),
                Pos2::new(outer.right(), rect.bottom()),
            ),
            false,
            &mut self.vpos,
            0.1,
            1.0,
        );
        let resp = ui.interact(
            rect,
            egui::Id::unique(("wf_canvas", self.salt)),
            Sense::click_and_drag(),
        );
        // The scales (U-21): the X scale works the V markers as the top band (U-5) and
        // takes a right click on a marker (lock, U-13); a double-click on either scale gives
        // the full view (U-10). The Y scale has no markers.
        let tresp = xaxis.map(|a| {
            ui.interact(
                a,
                egui::Id::unique(("wf_xscale", self.salt)),
                Sense::click_and_drag(),
            )
        });
        let yresp = yaxis.map(|a| {
            ui.interact(
                a,
                egui::Id::unique(("wf_yscale", self.salt)),
                Sense::click(),
            )
        });
        let on_scale =
            |r: &Option<egui::Response>, f: fn(&egui::Response) -> bool| r.as_ref().is_some_and(f);
        let scale_hovered =
            on_scale(&tresp, egui::Response::hovered) || on_scale(&yresp, egui::Response::hovered);
        // Wheel / trackpad (U-10, as every plot): scroll pans, pinch or Cmd/Ctrl + wheel
        // zooms at the cursor, Alt + wheel zooms the vertical scale; inside the signal. The
        // same over the scales.
        let wheel = crate::plot_util::read_wheel(ui, resp.hovered() || scale_hovered);
        if !wheel.is_idle() {
            let at = resp
                .hover_pos()
                .or_else(|| {
                    ui.input(|i| i.pointer.hover_pos())
                        .filter(|_| scale_hovered)
                })
                .map_or(w / 2.0, |p| f64::from(p.x - rect.left()).clamp(0.0, w));
            if wheel.zoom_x != 1.0 || wheel.pan != 0.0 {
                let v_before_spp = v.spp;
                // At most 64 points per sample.
                let (lo, hi) = crate::plot_util::nav_range(
                    (v.x0, v.x0 + v.spp * w),
                    (0.0, len as f64),
                    w / 64.0,
                    &wheel,
                    at / w,
                    rect.width(),
                );
                let old = v.x0;
                v = clamp_view(
                    HView {
                        x0: lo,
                        spp: (hi - lo) / w,
                    },
                    w,
                    len,
                );
                if wheel.zoom_x == 1.0 {
                    // A pan (a zoom keeps the markers at their samples, U-13).
                    self.panned += v.x0 - old;
                } else if wheel.pan != 0.0 {
                    // Zoom and pan in one frame (trackpad): only the pan part moves the
                    // markers — the view after the zoom alone, compared with the result.
                    let zoom_only = crate::plot_util::Wheel { pan: 0.0, ..wheel };
                    let (zlo, zhi) = crate::plot_util::nav_range(
                        (old, old + v_before_spp * w),
                        (0.0, len as f64),
                        w / 64.0,
                        &zoom_only,
                        at / w,
                        rect.width(),
                    );
                    let z = clamp_view(
                        HView {
                            x0: zlo,
                            spp: (zhi - zlo) / w,
                        },
                        w,
                        len,
                    );
                    self.panned += v.x0 - z.x0;
                }
            }
            if wheel.zoom_y != 1.0 {
                self.vzoom = (self.vzoom * wheel.zoom_y).clamp(1e-3, 1e6);
            }
        }
        self.follow_markers(ui.ctx(), sel);
        // Vertical mapping.
        let half = f64::from(rect.height()) * 0.45;
        // Real signals: the value range fills the plot (a phase-detector output in Hz is not
        // centred on zero); I/Q: zero in the middle. The right scroll bar shifts it.
        let (mid, amp) = if self.kind == SignalKind::Complex {
            (0.0, self.peak)
        } else {
            (
                0.5 * (self.range.0 + self.range.1),
                (0.5 * (self.range.1 - self.range.0)).max(self.peak * 1e-6),
            )
        };
        let upp = amp / self.vzoom / half.max(1.0);
        let centre = mid + (self.vpos / 0.9 * 2.0 - 1.0) * 2.0 * amp / self.vzoom;
        let ym = YMap { centre, upp, rect };
        let v0 = v;
        let x_of = move |i: f64| rect.left() + ((i - v0.x0) / v0.spp) as f32;
        let s_of = move |x: f32| {
            (v0.x0 + f64::from(x - rect.left()) * v0.spp)
                .round()
                .clamp(0.0, len as f64) as usize
        };
        let i0 = v.x0.floor().max(0.0) as usize;
        let i1 = ((v.x0 + w * v.spp).ceil() as usize).min(self.len);
        self.visible = (i0.min(i1), i1);
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, Color32::BLACK);
        let border = Stroke::new(1.0, Color32::from_rgb(170, 160, 40));
        p.line_segment([rect.left_top(), rect.right_top()], border);
        p.line_segment([rect.left_bottom(), rect.right_bottom()], border);
        let y0 = ym.y(0.0);
        if rect.y_range().contains(y0) {
            p.line_segment(
                [Pos2::new(rect.left(), y0), Pos2::new(rect.right(), y0)],
                Stroke::new(1.0, Color32::from_gray(110)),
            );
            p.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(rect.left(), y0 - 5.0),
                    Pos2::new(rect.left() + 8.0, y0),
                    Pos2::new(rect.left(), y0 + 5.0),
                ],
                MARK_TRI,
                Stroke::NONE,
            ));
        }
        // CCF fragment (yellow, W-7).
        if let Some(c) = &self.ccf {
            let (a, b) = (
                x_of(c.frag.0 as f64),
                x_of(c.frag.1 as f64).max(x_of(c.frag.0 as f64) + 1.0),
            );
            p.rect_filled(
                Rect::from_x_y_ranges(a..=b, rect.y_range()),
                0.0,
                FRAG_COLOR,
            );
        }
        // Traces (dimmed under the histogram or the CCF).
        let pyr = match &self.pyr {
            Pyr::Ready(p) => Some(Arc::clone(p)),
            _ => None,
        };
        let dim = self.sum || self.ccf.is_some();
        let shows = [
            self.kind == SignalKind::Real || self.show_i,
            self.kind == SignalKind::Complex && self.show_q,
            self.kind == SignalKind::Complex && self.show_mag,
        ];
        let colors = if self.kind == SignalKind::Complex {
            [TRACE, Color32::from_rgb(255, 160, 60), TRACE_HZ]
        } else if self.hz_scale {
            [TRACE_HZ; 3]
        } else {
            [TRACE; 3]
        };
        let px = (w as usize).max(16);
        // Zoomed in past 4 points per sample: the band-limited reconstruction (U-9), computed
        // once per frame for I and Q (|z| from the reconstructed I and Q); every sample is a
        // vertex of the line.
        let sinc = crate::plot_util::wants_sinc(w * v.spp, w);
        if sinc && self.len > 0 && shows.iter().any(|s| *s) {
            let samples = &signal.samples;
            let (re, im) = (|i| comp(samples, 0, i), |i| comp(samples, 1, i));
            let q: Option<crate::plot_util::SampleFn<'_>> =
                (self.kind == SignalKind::Complex).then_some(&im);
            self.sinc.eval(
                self.len,
                &re,
                q,
                (v.x0, v.x0 + w * v.spp),
                (0.0, self.len as f64),
                1.0 / v.spp,
            );
        }
        for (c, show) in shows.iter().enumerate() {
            if !*show || self.len == 0 {
                continue;
            }
            let samples = &signal.samples;
            let raw = |i: usize| comp(samples, c, i);
            let dec;
            let pts: &[[f64; 2]] = if sinc {
                self.sinc.points(match c {
                    0 => crate::plot_util::SincPart::I,
                    1 => crate::plot_util::SincPart::Q,
                    _ => crate::plot_util::SincPart::Mag,
                })
            } else {
                dec = decimate(
                    self.len,
                    0.0,
                    1.0,
                    (v.x0, v.x0 + w * v.spp),
                    px,
                    &raw,
                    pyr.as_ref().and_then(|p| p.get(c)),
                    &|y| y,
                );
                &dec
            };
            let line: Vec<Pos2> = pts
                .iter()
                .map(|q| {
                    Pos2::new(
                        x_of(q[0]),
                        ym.y(q[1]).clamp(rect.top() - 2.0, rect.bottom() + 2.0),
                    )
                })
                .collect();
            let col = if dim {
                colors[c].gamma_multiply(0.35)
            } else {
                colors[c]
            };
            if line.len() > 1 {
                p.add(egui::Shape::line(line, Stroke::new(1.0, col)));
            }
        }
        // CCF over the dimmed signal (full height ±1, I/Q: 0…1).
        if let Some(c) = &self.ccf {
            let range = self.ccf_range();
            let cy = |val: f64| ccf_y(rect, range, val);
            let vals = &c.values;
            let raw = |i: usize| vals[i];
            let pts = decimate(
                vals.len(),
                0.0,
                1.0,
                (v.x0, v.x0 + w * v.spp),
                px,
                &raw,
                Some(&c.pyr),
                &|y| y,
            );
            let line: Vec<Pos2> = pts
                .iter()
                .map(|q| Pos2::new(x_of(q[0]), cy(q[1])))
                .collect();
            if line.len() > 1 {
                p.add(egui::Shape::line(line, Stroke::new(1.2, CCF_COLOR)));
            }
            p.text(
                Pos2::new(x_of(c.frag.0 as f64) + 3.0, rect.top() + 3.0),
                egui::Align2::LEFT_TOP,
                "CCF fragment",
                egui::FontId::proportional(11.0),
                Color32::from_rgb(230, 200, 0),
            );
        }
        // Sum: the histogram of the visible part.
        if self.sum && self.mode == WaveMode::Signal {
            self.hist.ensure(signal, self.visible, self.primary());
            self.hist
                .draw(&p, ym, if self.hz_scale { HIST_HZ } else { HIST });
        } else if self.hz_scale && self.mode == WaveMode::Signal {
            // After the phase detector the H markers measure frequencies (spec §4.3).
            self.hist.draw_markers(&p, ym);
        }
        self.last_canvas = rect;
        // ACF peaks (lag mode).
        if self.mode == WaveMode::Lag {
            for (k, pk) in self.peaks.iter().take(3).enumerate() {
                let x = x_of(pk.lag as f64);
                if rect.x_range().contains(x) {
                    p.text(
                        Pos2::new(x, ym.y(f64::from(pk.value)) - 2.0),
                        egui::Align2::CENTER_BOTTOM,
                        format!("{}", k + 1),
                        egui::FontId::proportional(12.0),
                        Color32::YELLOW,
                    );
                }
            }
        }
        // Locked marker must still be a marker.
        if let Some(l) = self.locked
            && !sel.time.is_some_and(|(s, e)| s == l || e == l)
        {
            self.locked = None;
        }
        // V markers: lines with ▼ triangles at the top (red when locked).
        if let Some((s, e)) = sel.time {
            for t in [s, e] {
                let x = x_of(t as f64);
                let lk = self.locked == Some(t);
                if !rect.x_range().contains(x) {
                    if lk {
                        // Off screen: a red mark at the edge, right-click it to unlock (U-13).
                        crate::sonogram_view::paint_fixed_edge(&p, rect, x);
                    }
                    continue;
                }
                p.line_segment(
                    [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                    Stroke::new(1.0, if lk { LOCKED } else { MARKER }),
                );
                p.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(x - 6.0, rect.top()),
                        Pos2::new(x + 6.0, rect.top()),
                        Pos2::new(x, rect.top() + 9.0),
                    ],
                    if lk { LOCKED } else { MARK_TRI },
                    Stroke::NONE,
                ));
            }
        }
        // Scales (U-21), painted over the strips around the plot.
        if let (Some(xa), Some(ya)) = (xaxis, yaxis) {
            self.paint_scales(ui, rect, xa, ya, v, ym);
        } else {
            self.last_ticks.iter_mut().for_each(Vec::clear);
            self.last_labels.iter_mut().for_each(Vec::clear);
        }
        // Interaction.
        let tr = tresp.as_ref();
        let pointer = resp
            .interact_pointer_pos()
            .or_else(|| tr.and_then(egui::Response::interact_pointer_pos))
            .or(resp.hover_pos())
            .or_else(|| tr.and_then(egui::Response::hover_pos));
        let hist_took = (self.sum || self.hz_scale)
            && self.mode == WaveMode::Signal
            && self.hist.interact(ui, &resp, ym);
        let locked = self.locked;
        let near_marker = |x: f32| -> Option<usize> {
            sel.time.and_then(|(s, e)| {
                [s, e]
                    .into_iter()
                    .map(|t| {
                        (
                            t,
                            (marker_x(rect, x_of(t as f64), locked == Some(t)) - x).abs(),
                        )
                    })
                    .filter(|(_, d)| *d <= HIT)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(t, _)| t)
            })
        };
        // A right click that (un)locks a marker must not open the popup.
        let mut marker_click = hist_took && resp.secondary_clicked();
        let mut unlocked_to = None;
        if !hist_took {
            if (resp.secondary_clicked() || tr.is_some_and(egui::Response::secondary_clicked))
                && let Some(pp) = pointer
                && let Some(t) = near_marker(pp.x)
            {
                // Right click on a marker locks it (only one); again unlocks. Unlocked off
                // screen, it returns to its place on the screen (U-13).
                marker_click = true;
                if self.locked == Some(t) {
                    self.locked = None;
                    if crate::plot_util::markers_on_screen(ui.ctx())
                        && let Some((s, e)) = sel.time
                        && let Some(to) = crate::markers::unfix_target(
                            t,
                            // Unknown place (an older session): just inside the nearer edge.
                            if self.locked_frac.is_finite() {
                                self.locked_frac
                            } else if (t as f64) < v.x0 {
                                0.02
                            } else {
                                0.98
                            },
                            (v.x0, v.x0 + w * v.spp),
                            self.len,
                        )
                    {
                        unlocked_to = Some((if t == s { e } else { s }, to));
                    }
                } else {
                    self.locked = Some(t);
                    self.locked_frac = f64::from(x_of(t as f64) - rect.left()) / w;
                }
            }
            // The press point decides (egui reports the drag a few points later, which could
            // already be off the grabbed marker).
            let scale_drag = tr.is_some_and(|r| r.drag_started_by(PointerButton::Primary));
            if (resp.drag_started_by(PointerButton::Primary) || scale_drag)
                && let Some(pp) = ui.input(|i| i.pointer.press_origin()).or(pointer)
            {
                let at = s_of(pp.x);
                // New markers: a double-click no longer brings back the old ones.
                self.marker_stash = None;
                let one = |fixed| Drag { fixed, both: None };
                // As in SA a marker is grabbed only by its ▼ triangle (U-13): the top band of
                // the triangles is a time scale (U-5) — on a triangle that marker moves,
                // between them both; elsewhere (also on a marker line below the band) a drag
                // sets a new pair. A locked marker stays put, as everywhere.
                // The X scale under the plot works the same way (U-21).
                let in_band = scale_drag || pp.y <= rect.top() + TRI_BAND;
                let on_tri = near_marker(pp.x).filter(|_| in_band);
                self.drag = match (sel.time, on_tri, self.locked) {
                    (Some(_), _, Some(l)) => Some(one(l)),
                    (Some((s, e)), Some(t), None) => Some(one(if t == s { e } else { s })),
                    (Some((s, e)), None, None)
                        if in_band && pp.x > x_of(s as f64) && pp.x < x_of(e as f64) =>
                    {
                        Some(Drag {
                            fixed: s,
                            both: Some(((s, e), at)),
                        })
                    }
                    _ => Some(one(at)),
                };
                // The moved markers leave their peaks (U-23): their refinements go.
                self.drag_to = None;
                match self.drag {
                    Some(Drag { fixed, both: None }) => self.refined.retain(|(k, _)| *k == fixed),
                    _ => self.refined.clear(),
                }
            }
            if (resp.dragged_by(PointerButton::Primary)
                || tr.is_some_and(|r| r.dragged_by(PointerButton::Primary)))
                && let (Some(d), Some(pp)) = (self.drag, pointer)
            {
                // Dragging past an edge scrolls the view.
                if pp.x > rect.right() {
                    v.x0 += f64::from(pp.x - rect.right()) * v.spp * 0.5;
                } else if pp.x < rect.left() {
                    v.x0 -= f64::from(rect.left() - pp.x) * v.spp * 0.5;
                }
                v = clamp_view(v, w, len);
                let to = (v.x0 + f64::from(pp.x - rect.left()) * v.spp)
                    .round()
                    .clamp(0.0, self.len as f64) as usize;
                *sel = match d.both {
                    Some((orig, at)) => {
                        let (a, b) = crate::markers::shift_pair(
                            (orig.0 as f64, orig.1 as f64),
                            to as f64 - at as f64,
                            (0.0, self.len as f64),
                        );
                        sel.with_time(a.round() as usize, b.round() as usize)
                    }
                    None => {
                        self.drag_to = Some(to);
                        sel.with_time(d.fixed, to)
                    }
                };
                ui.ctx().request_repaint();
            }
            if resp.drag_stopped() || tr.is_some_and(egui::Response::drag_stopped) {
                // Shift while releasing a one-marker drag: that marker snaps to the nearest
                // ACF / CCF peak (U-23).
                let shift = ui.input(|i| {
                    i.modifiers.shift
                        || i.events.iter().any(|e| {
                            matches!(e, egui::Event::PointerButton { pressed: false, modifiers, .. }
                                if modifiers.shift)
                        })
                });
                if let (Some(d), Some(to)) = (self.drag, self.drag_to)
                    && d.both.is_none()
                    && shift
                {
                    self.snap_markers(sel, signal, Some(to));
                }
                self.drag = None;
                self.drag_to = None;
            }
        }
        if let Some((a, b)) = unlocked_to {
            *sel = sel.with_time(a, b);
        }
        // Double-click in the plot: this window's V markers off, again: back on (U-2). The
        // H markers (not shown here) stay.
        if resp.double_clicked() {
            crate::markers::toggle_pair(&mut sel.time, &mut self.marker_stash);
        }
        if let Some(pp) = resp.hover_pos() {
            let i = s_of(pp.x);
            // Enough decimals to resolve one pixel (at least 6), so the read-out agrees
            // with the finest scale labels (U-21).
            let d = ((-ym.upp.abs().log10()).ceil() + 1.0).clamp(6.0, 15.0) as usize;
            let fine = 1.0 / self.sr < 1e-6 && v0.spp / self.sr < 1e-6;
            self.readout = format!("{}   {:.d$}", self.x_text(i as f64, fine), ym.v(pp.y));
            if self.ccf.is_some() {
                // The CCF overlay's scale value at the pointer (its right-edge labels).
                let (lo, hi) = self.ccf_range();
                let c = lo + f64::from((rect.bottom() - pp.y) / rect.height().max(1.0)) * (hi - lo);
                self.readout.push_str(&format!("   CCF {c:.4}"));
            }
        }
        let dragging = resp.dragged() || tr.is_some_and(egui::Response::dragged);
        let scale_hover = tr.and_then(egui::Response::hover_pos);
        self.set_cursor(ui, &resp, scale_hover, dragging, sel, ym, x_of);
        self.view = Some(v);
        // Double-click on a scale: the full view (U-10, as the other windows' scales).
        if on_scale(&tresp, egui::Response::double_clicked)
            || on_scale(&yresp, egui::Response::double_clicked)
        {
            self.full_view();
        }
        // Info overlay.
        self.last_info = if self.info {
            let lines = self.info_lines(sel, ym);
            crate::info_overlay::paint_lines(&p, rect, &lines)
        } else {
            None
        };
        // The CCF overlay's correlation labels (U-21), kept clear of the Info panel.
        self.last_labels[2] = if self.last_ticks[2].is_empty() {
            Vec::new()
        } else {
            crate::scales::paint_overlay_y(ui, rect, &self.last_ticks[2], CCF_COLOR, self.last_info)
        };
        if self.sum && self.mode == WaveMode::Signal {
            for a in self.hist.label_ui(ui, rect, self.hz_scale) {
                match a {
                    HistAction::SetGrid(n, shift) => actions.push(ViewAction::SetGrid(n, shift)),
                }
            }
        }
        if !marker_click {
            self.context_menu(&resp, sel, signal, actions);
        }
    }

    /// Lines of the Info overlay: on a Hz scale (Sum or the phase detector's H markers)
    /// `Fu Fc Fl dF Hz/pix` first, then `t1 t2 dT S Br` (without V markers t1/t2 are the
    /// view's range), and the component of Sum / VMW for I/Q.
    fn info_lines(&self, sel: &Selection, ym: YMap) -> Vec<String> {
        let mut lines = Vec::new();
        if self.mode == WaveMode::Signal && self.hz_scale {
            lines.extend(self.hist.info_lines(ym, true));
        }
        // The markers at their refined positions after a peak snap (U-23), shown with enough
        // decimals for a thousandth of a sample.
        let refined = self.has_refined(sel);
        let (a, b) = self
            .marker_span(sel)
            .unwrap_or((self.visible.0 as f64, self.visible.1 as f64));
        let dt = (b - a).max(0.0) / self.sr;
        if self.mode == WaveMode::Lag {
            let lt = |t: f64| {
                if refined {
                    lag_text_fine(t, self.sr)
                } else {
                    lag_text(t)
                }
            };
            lines.push(format!("lag1 = {}", lt(a / self.sr)));
            lines.push(format!("lag2 = {}", lt(b / self.sr)));
            lines.push(format!("dlag = {}", lt(dt)));
        } else {
            lines.push(format!("t1 = {}", format_mmss(a / self.sr)));
            lines.push(format!("t2 = {}", format_mmss(b / self.sr)));
            lines.push(format!("dT = {}", format_mmss(dt)));
        }
        lines.push(format!(
            "S = {}",
            fmt_freq_upto(
                if dt > 0.0 { 1.0 / dt } else { 0.0 },
                if refined { 6 } else { 4 }
            )
        ));
        if self.mode == WaveMode::Signal {
            lines.push(format!("Br = {}", fmt_freq_upto(self.br, HZ_DEC_FINE)));
            if self.sum
                && let Some(c) = self.primary_name()
            {
                lines.push(format!("Sum of {c}"));
            }
        }
        lines
    }

    fn context_menu(
        &mut self,
        resp: &egui::Response,
        sel: &Selection,
        signal: &Signal,
        actions: &mut Vec<ViewAction>,
    ) {
        let lag = self.mode == WaveMode::Lag;
        // SA's popup: Save as ▸ / Count freqs / Cancel; our functions are under More ▸.
        resp.context_menu(|ui| {
            ui.menu_button("Save as", |ui| {
                if ui
                    .button("WAV / RAW file…")
                    .on_hover_text("Save the signal of this window (W-9)")
                    .clicked()
                {
                    actions.push(ViewAction::SaveAs);
                    ui.close();
                }
            });
            if !lag
                && ui
                    .add_enabled(self.sum, egui::Button::new("Count freqs"))
                    .on_hover_text(
                        "Grid size N (4…400) from the lines between the two H markers on the \
                         extreme channels (Sum mode); works with 20–30 % of the channels present",
                    )
                    .on_disabled_hover_text("Turn Sum on and set the H markers first")
                    .clicked()
            {
                self.hist.start_count(signal, self.visible, self.primary());
                ui.close();
            }
            ui.menu_button("More", |ui| self.more_menu(ui, sel, signal, actions));
            if ui.button("Cancel").clicked() {
                ui.close();
            }
        });
    }

    /// Our functions without a place in SA's WF (popup → More ▸).
    fn more_menu(
        &mut self,
        ui: &mut egui::Ui,
        sel: &Selection,
        signal: &Signal,
        actions: &mut Vec<ViewAction>,
    ) {
        let lag = self.mode == WaveMode::Lag;
        {
            if !lag {
                ui.menu_button("HPF / DC-block", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("cut-off");
                        ui.add(
                            egui::DragValue::new(&mut self.hpf_fc)
                                .range(0.01..=self.sr / 2.0 * 0.98)
                                .speed(0.5)
                                .max_decimals(3)
                                .suffix(" Hz"),
                        );
                    });
                    let mut hp = Operation::new(OpKind::Highpass);
                    hp.params.cutoff_hz = Some(self.hpf_fc);
                    let ok = hp.check(signal, sel);
                    if ui
                        .add_enabled(ok.is_ok(), egui::Button::new("Run HPF"))
                        .on_hover_text(OpKind::Highpass.tooltip())
                        .clicked()
                    {
                        actions.push(ViewAction::OpWave(hp));
                        ui.close();
                    }
                });
                if ui.button("Measurement of Freq").clicked() {
                    actions.push(ViewAction::MeasureFreq);
                    ui.close();
                }
                if ui.button("Spectrum").clicked() {
                    actions.push(ViewAction::Spectrum);
                    ui.close();
                }
                if self.kind == SignalKind::Complex {
                    ui.separator();
                    // I is always drawn; Q and |z| are added on request. Sum and VMW use I,
                    // or |z| when it is on.
                    ui.checkbox(&mut self.show_q, "Show Q");
                    ui.checkbox(&mut self.show_mag, "|z|")
                        .on_hover_text("Draw |z|; Sum and VMW then use |z| instead of I");
                }
            } else {
                ui.checkbox(&mut self.show_peaks, "ACF peaks list");
            }
            if self.ccf.is_some() && ui.button("Clear CCF").clicked() {
                self.ccf = None;
                ui.close();
            }
            ui.separator();
            if ui.button("Show the whole signal").clicked() {
                self.view = None;
                ui.close();
            }
            ui.checkbox(&mut self.fullscreen, "Full screen");
            if self.is_main && !lag && ui.button("Sonogram").clicked() {
                actions.push(ViewAction::ShowSonogram);
                ui.close();
            }
        }
    }

    fn peak_panel(&mut self, ui: &mut egui::Ui, sel: &mut Selection) {
        ui.label(RichText::new("ACF peaks").strong());
        egui::Grid::new(("lag_peaks", self.salt))
            .num_columns(4)
            .striped(true)
            .show(ui, |ui| {
                ui.label("#");
                ui.label("lag");
                ui.label("1/lag");
                ui.label("r");
                ui.end_row();
                for (i, p) in self.peaks.clone().iter().enumerate() {
                    // The refined lag (parabola through the 3 samples, U-23).
                    let t = p.lagf / self.sr;
                    if ui
                        .selectable_label(false, format!("{}", i + 1))
                        .on_hover_text("Put the V markers at lag 0 and this peak")
                        .clicked()
                    {
                        *sel = sel.with_time(0, p.lag);
                        self.refined.clear();
                        self.set_refined(p.lag, p.lagf - p.lag as f64);
                    }
                    ui.label(RichText::new(lag_text_fine(t, self.sr)).monospace());
                    ui.label(RichText::new(fmt_hz(1.0 / t, HZ_DEC_FINE)).monospace());
                    ui.label(RichText::new(format!("{:.3}", p.value)).monospace());
                    ui.end_row();
                }
            });
    }

    /// Mouse cursor over the plot (U-14): resize near a V marker (and while dragging one),
    /// NotAllowed on the locked (red) marker (also at its edge mark off screen), grab in the top
    /// band between the markers (a drag moves both, U-5) and grabbing while moving them, resize-vertical on the H markers of Sum / the
    /// phase detector (NotAllowed on the fixed one), crosshair elsewhere (a drag sets the V
    /// markers). Uses the same pick distances as the mouse handling in [`Self::canvas`].
    #[allow(clippy::too_many_arguments)]
    fn set_cursor(
        &self,
        ui: &egui::Ui,
        resp: &egui::Response,
        scale_hover: Option<Pos2>,
        dragging: bool,
        sel: &Selection,
        ym: YMap,
        x_of: impl Fn(f64) -> f32,
    ) {
        use crate::plot_cursor::{PlotDrag, PlotHit, apply, nearest};
        let hist_on = (self.sum || self.hz_scale) && self.mode == WaveMode::Signal;
        let rect = self.last_canvas;
        // The X scale (U-21) as the sonogram's time scale: NotAllowed on the locked marker,
        // resize on a marker and elsewhere (a drag sets a new pair, or with a locked marker
        // the other end), grab between the markers (a drag moves both).
        let scale_hit = scale_hover.map(|pp| {
            let Some((s, e)) = sel.time else {
                return PlotHit::VMarker;
            };
            let xs = [s, e].map(|t| marker_x(rect, x_of(t as f64), self.locked == Some(t)));
            match nearest(pp.x, xs, HIT).map(|i| [s, e][i]) {
                Some(t) if self.locked == Some(t) => PlotHit::Locked,
                None if self.locked.is_none() && pp.x > xs[0] && pp.x < xs[1] => PlotHit::Pair,
                _ => PlotHit::VMarker,
            }
        });
        let hit = scale_hit.or_else(|| {
            resp.hover_pos().map(|pp| {
                if let Some(fixed) = hist_on.then(|| self.hist.hover_hit(ym, pp)).flatten() {
                    return if fixed {
                        PlotHit::Locked
                    } else {
                        PlotHit::HMarker
                    };
                }
                let Some((s, e)) = sel.time else {
                    return PlotHit::Select;
                };
                // Below the band of the ▼ triangles a drag sets a new pair, also on a marker
                // line (U-13): crosshair.
                if pp.y > rect.top() + TRI_BAND {
                    return PlotHit::Select;
                }
                let xs = [s, e].map(|t| marker_x(rect, x_of(t as f64), self.locked == Some(t)));
                match nearest(pp.x, xs, HIT).map(|i| [s, e][i]) {
                    Some(t) if self.locked == Some(t) => PlotHit::Locked,
                    Some(_) => PlotHit::VMarker,
                    // The top band of the triangles between the markers: a drag moves both
                    // (U-5), the same condition as the drag start in `canvas`.
                    None if self.locked.is_none()
                        && pp.y <= rect.top() + TRI_BAND
                        && pp.x > xs[0]
                        && pp.x < xs[1] =>
                    {
                        PlotHit::Pair
                    }
                    None => PlotHit::Select,
                }
            })
        });
        let drag = if hist_on && self.hist.dragging() {
            Some(PlotDrag::HMarker)
        } else {
            self.drag.filter(|_| dragging).map(|d| match d.both {
                Some(_) => PlotDrag::Pair,
                None => PlotDrag::VMarker,
            })
        };
        apply(ui.ctx(), hit, drag);
    }
}

/// Screen x where the V marker at `x` is hit: a locked marker off screen is hit at its red
/// edge mark (U-13); every other marker at its line.
fn marker_x(rect: Rect, x: f32, locked: bool) -> f32 {
    if locked {
        crate::sonogram_view::fixed_edge_x(rect, x)
    } else {
        x
    }
}

/// Screen y of the CCF value `val` in the plot `rect` with the overlay's range `(lo, hi)`.
fn ccf_y(rect: Rect, (lo, hi): (f64, f64), val: f64) -> f32 {
    rect.bottom() - ((val - lo) / (hi - lo)) as f32 * rect.height()
}

/// A lower-toolbar operation button (disabled with the reason when `check` fails).
fn op_tool(
    ui: &mut egui::Ui,
    op: &Operation,
    signal: &Signal,
    sel: &Selection,
    label: &str,
    actions: &mut Vec<ViewAction>,
) {
    let check = op.check(signal, sel);
    let tip = op.kind.tooltip();
    let tip = match &check {
        Err(m) => format!("{tip}\n\nUnavailable: {m}"),
        Ok(()) => tip.to_string(),
    };
    if ui_kit::tool(ui, check.is_ok(), label, &tip).clicked() {
        actions.push(ViewAction::OpWave(*op));
    }
}

/// `format_mmss` with a nanosecond group: `"00:05.000.300.400"` (U-21, high sample rates).
pub fn mmss_ns(t: f64) -> String {
    if !t.is_finite() {
        return format_mmss(t);
    }
    let n = (t.abs() * 1e9).round();
    let us = (n / 1000.0).floor();
    let ns = n - us * 1000.0;
    format!(
        "{}{}.{ns:03.0}",
        if t < 0.0 && n > 0.0 { "-" } else { "" },
        format_mmss(us * 1e-6)
    )
}

/// [`lag_text`] with ns resolution: `"0.300400 ms"` (U-21, high sample rates).
pub fn lag_text_ns(t: f64) -> String {
    if t.abs() >= 10.0 {
        format!("{} s", trim_num(t, 9))
    } else {
        format!("{:.6} ms", t * 1000.0)
    }
}

/// A refined lag (U-23) in ms with enough decimals for a thousandth of a sample at `sr`
/// (at least 4: `"106.6669 ms"`; at most 9), seconds above 10 s.
pub fn lag_text_fine(t: f64, sr: f64) -> String {
    let d = if sr > 0.0 {
        ((-(1.0 / sr).log10()).ceil()).clamp(4.0, 9.0) as usize
    } else {
        4
    };
    if t.abs() >= 10.0 {
        format!("{} s", trim_num(t, d + 3))
    } else {
        format!("{:.d$} ms", t * 1000.0)
    }
}

/// Lag/time in ms with µs resolution, e.g. `"12.345 ms"` (seconds above 10 s).
pub fn lag_text(t: f64) -> String {
    if t.abs() >= 10.0 {
        format!("{} s", trim_num(t, 6))
    } else {
        format!("{:.3} ms", t * 1000.0)
    }
}

/// The strongest ACF peaks beyond the zero-lag lobe (first local minimum), at least that far
/// apart, best first.
fn lag_peaks(r: &[f32], n: usize) -> Vec<LagPeak> {
    if r.len() < 4 {
        return Vec::new();
    }
    let mut k0 = 1;
    while k0 + 1 < r.len() && r[k0 + 1] <= r[k0] {
        k0 += 1;
    }
    let sep = k0.max(2);
    let mut cand: Vec<LagPeak> = (k0.max(1)..r.len() - 1)
        .filter(|&k| r[k] > r[k - 1] && r[k] >= r[k + 1] && r[k] > 0.0)
        .map(|k| LagPeak {
            lag: k,
            lagf: sa_dsp::peak::refine_peak(|i| f64::from(r[i]), r.len(), k),
            value: r[k],
        })
        .collect();
    cand.sort_by(|a, b| b.value.total_cmp(&a.value));
    let mut out: Vec<LagPeak> = Vec::new();
    for c in cand {
        if out.iter().all(|o| o.lag.abs_diff(c.lag) >= sep) {
            out.push(c);
            if out.len() == n {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lag_peaks_skip_zero_lobe() {
        let r: Vec<f32> = (0..2000)
            .map(|k| {
                let t = k as f32 / 100.0;
                (std::f32::consts::TAU * t).cos() * (-t / 10.0).exp()
            })
            .collect();
        let p = lag_peaks(&r, 3);
        assert_eq!(p[0].lag, 100);
        assert_eq!(p[1].lag, 200);
        assert_eq!(lag_text(0.0123456), "12.346 ms");
        assert_eq!(lag_text(12.5), "12.5 s");
    }

    /// U-21: the X read-out of a high sample rate zoomed in resolves nanoseconds.
    #[test]
    fn ns_readout_texts() {
        assert_eq!(mmss_ns(5.000_300_4), "00:05.000.300.400");
        assert_eq!(mmss_ns(65.000_000_999_6), "01:05.000.001.000");
        assert_eq!(mmss_ns(-0.000_000_05), "-00:00.000.000.050");
        assert_eq!(lag_text_ns(0.000_300_4), "0.300400 ms");
        assert_eq!(lag_text_ns(12.5), "12.5 s");
    }

    #[test]
    fn zoom_buttons_keep_the_centre_and_stay_inside() {
        let v = HView {
            x0: 1000.0,
            spp: 10.0,
        };
        let z = zoom_view(v, 0.5, 50.0, 100.0, 100_000);
        assert_eq!(z.spp, 5.0);
        // Centre sample 1500 stays under pixel 50.
        assert!((z.x0 + 50.0 * z.spp - 1500.0).abs() < 1e-9);
        // Shrinking beyond the whole signal fits it.
        let z = zoom_view(v, 1e6, 50.0, 100.0, 100_000);
        assert_eq!(z.spp, 1000.0);
        assert_eq!(z.x0, 0.0);
        // Scrolling past the end is clamped.
        let c = clamp_view(HView { x0: 1e9, spp: 10.0 }, 100.0, 100_000);
        assert_eq!(c.x0, 99_000.0);
    }

    #[test]
    fn lpf_cutoff_copied_from_br_only_at_open() {
        let s = Signal::new(vec![0.0f32; 8000].into(), 8000.0, "t");
        // The document's own ADP Br 1200; the session measured 1199.9: that one is taken.
        let mut p = SignalParams::default();
        p.set_baud_rate(Some(1200.0), sa_core::ParamSource::Adp);
        let mut sh = Shared::default();
        sh.set_br(1199.9);
        let mut w = WaveView::new(1, &s, WaveMode::Signal);
        w.set_doc_params(&p, &sh);
        assert_eq!(w.lpf_cutoff(), 1199.9);
        // A later measurement does not change the module's field (spec §3.3); the Info
        // overlay shows the session's last Br.
        sh.set_br(600.0);
        w.set_doc_params(&p, &sh);
        assert_eq!(w.lpf_cutoff(), 1199.9);
        assert_eq!(w.br, 600.0, "the Info overlay shows the last Br");
        // Nothing measured in the session: SA's default Br 33.33, even with a document Br.
        let mut w = WaveView::new(2, &s, WaveMode::Signal);
        w.set_doc_params(&p, &Shared::default());
        assert_eq!(w.lpf_cutoff(), DEFAULT_BR);
    }

    #[test]
    fn vmw_is_a_mode_of_the_window() {
        let s = Signal::new(vec![0.0f32; 8000].into(), 8000.0, "t");
        let mut w = WaveView::new(1, &s, WaveMode::Signal);
        let sel = Selection::default().with_time(800, 1600);
        w.open_vmw(&s, &sel);
        assert!(w.in_vmw());
        // Line time = Δt of the V markers.
        assert!((w.vmw_mut().unwrap().period() - 0.1).abs() < 1e-12);
        // Back to WF and again: the panel (and its settings) is kept, TS / start follow the
        // markers.
        w.vmw_mut().unwrap().apply_kv("step", "4");
        w.vmw_mode = false;
        w.open_vmw(&s, &Selection::default().with_time(1000, 1400));
        let v = w.vmw_mut().unwrap();
        assert!((v.period() - 0.05).abs() < 1e-12);
        assert_eq!(v.step(), 4, "settings kept");
        // Without markers TS stays.
        w.open_vmw(&s, &Selection::default());
        assert!((w.vmw_mut().unwrap().period() - 0.05).abs() < 1e-12);
        // Not in the ACF window.
        let mut a = WaveView::new(2, &s, WaveMode::Lag);
        a.open_vmw(&s, &sel);
        assert!(!a.in_vmw());
    }

    /// I/Q: I only by default; Sum and VMW follow the component (I, or |z| when shown).
    #[test]
    fn iq_shows_i_and_sum_follows_the_component() {
        let z: Vec<sa_core::Complex32> = (0..4000)
            .map(|k| sa_core::Complex32::new((k as f32 * 0.1).cos(), (k as f32 * 0.1).sin()))
            .collect();
        let s = Signal::new(sa_core::Samples::Complex(z.into()), 8000.0, "t");
        let mut w = WaveView::new(1, &s, WaveMode::Signal);
        assert!(w.show_i && !w.show_q && !w.show_mag);
        assert_eq!((w.primary(), w.primary_name()), (0, Some("I")));
        w.show_mag = true;
        assert_eq!((w.primary(), w.primary_name()), (2, Some("|z|")));
        w.open_vmw(&s, &Selection::default().with_time(0, 800));
        assert_eq!(w.vmw_mut().unwrap().component(), 2);
    }

    /// A right click on a V marker locks it (red) and does not open the popup; elsewhere the
    /// popup opens. A locked marker stays put while the other one is dragged.
    #[test]
    fn right_click_locks_a_marker_without_the_popup() {
        use crate::ui_kit::harness::Harness;
        let s = Signal::new(vec![0.0f32; 8000].into(), 8000.0, "t");
        let mut w = WaveView::new(1, &s, WaveMode::Signal);
        let mut sel = Selection::default().with_time(2000, 6000);
        let mut h = Harness::new();
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        for _ in 0..3 {
            h.frame(Vec::new(), &mut f);
        }
        let r = w.last_canvas;
        let x_at = |i: f64| r.left() + (i * f64::from(r.width()) / 8000.0) as f32;
        let at = Pos2::new(x_at(2000.0), r.center().y);
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.click(at, PointerButton::Secondary, &mut f);
        h.frame(Vec::new(), &mut f);
        assert_eq!(w.locked, Some(2000));
        assert!(
            !egui::Popup::is_any_open(&h.ctx),
            "no popup on a marker click"
        );
        // Drag from anywhere: the locked marker stays, the other follows.
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        let (p0, p1) = (
            Pos2::new(x_at(3000.0), r.center().y),
            Pos2::new(x_at(7000.0), r.center().y),
        );
        h.frame(vec![egui::Event::PointerMoved(p0)], &mut f);
        let btn = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.frame(vec![btn(p0, true)], &mut f);
        for k in 1..=5 {
            let q = p0 + (p1 - p0) * (k as f32 / 5.0);
            h.frame(vec![egui::Event::PointerMoved(q)], &mut f);
        }
        h.frame(vec![btn(p1, false)], &mut f);
        // Elsewhere the popup opens.
        h.click(
            Pos2::new(x_at(4500.0), r.center().y),
            PointerButton::Secondary,
            &mut f,
        );
        h.frame(Vec::new(), &mut f);
        let (a, b) = sel.time.unwrap();
        assert_eq!(a, 2000, "locked marker kept");
        assert!(b.abs_diff(7000) <= 20, "other marker moved: {b}");
        assert!(egui::Popup::is_any_open(&h.ctx), "popup elsewhere");
    }

    /// A WF window of a 10 s (80 000-sample) signal showing 2…4 s with V markers at
    /// 20 000…24 000, after a few frames.
    fn u13_window() -> (WaveView, Signal, Selection, crate::ui_kit::harness::Harness) {
        let s = Signal::new(vec![0.0f32; 80_000].into(), 8000.0, "t");
        let mut w = WaveView::new(1, &s, WaveMode::Signal);
        w.set_time_span((2.0, 4.0));
        let mut sel = Selection::default().with_time(20_000, 24_000);
        let mut h = crate::ui_kit::harness::Harness::new();
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        for _ in 0..3 {
            h.frame(Vec::new(), &mut f);
        }
        (w, s, sel, h)
    }

    fn u13_wheel(p: Pos2, dy: f32) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(p),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, dy),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    }

    /// U-13 in the WF window: a wheel pan moves both markers by the panned samples (dT kept);
    /// a locked marker keeps its sample while the other rides; off, the markers stay.
    #[test]
    fn wf_markers_stay_on_screen_when_scrolling() {
        let (mut w, s, mut sel, mut h) = u13_window();
        let x0 = w.view.unwrap().x0;
        let c = w.last_canvas.center();
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.frame(u13_wheel(c, -200.0), &mut f);
        for _ in 0..30 {
            h.frame(Vec::new(), &mut f);
        }
        let moved = w.view.unwrap().x0 - x0;
        assert!(moved > 100.0, "panned: {moved}");
        let (a, b) = sel.time.unwrap();
        assert_eq!(b - a, 4000, "dT kept");
        assert!((a as f64 - 20_000.0 - moved).abs() <= 2.0, "{a} vs {moved}");
        assert!(
            w.take_marker_follow().is_some(),
            "reported as view navigation"
        );
        // Lock the left marker: it keeps its sample, the other rides.
        let r = w.last_canvas;
        let v = w.view.unwrap();
        let x_at = |i: usize| r.left() + ((i as f64 - v.x0) / v.spp) as f32;
        let (a0, b0) = (a, b);
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.click(
            Pos2::new(x_at(a0), r.center().y),
            PointerButton::Secondary,
            &mut f,
        );
        h.frame(Vec::new(), &mut f);
        let x1 = w.view.unwrap().x0;
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.frame(u13_wheel(c, -200.0), &mut f);
        for _ in 0..30 {
            h.frame(Vec::new(), &mut f);
        }
        assert_eq!(w.locked, Some(a0));
        let moved = w.view.unwrap().x0 - x1;
        let (a, b) = sel.time.unwrap();
        assert_eq!(a, a0, "locked marker keeps its time");
        assert!(
            (b as f64 - b0 as f64 - moved).abs() <= 2.0,
            "{b} vs {moved}"
        );
        // Off: nothing moves.
        crate::plot_util::set_markers_on_screen(&h.ctx, false);
        let before = sel;
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.frame(u13_wheel(c, 200.0), &mut f);
        for _ in 0..30 {
            h.frame(Vec::new(), &mut f);
        }
        assert_eq!(sel, before, "off: markers keep their samples");
    }

    /// U-13: a locked marker scrolled off screen is unlocked by a right click on its edge
    /// mark and returns to its place on the screen; a zoom never moves the markers.
    #[test]
    fn wf_unlock_off_screen_returns_to_screen_place() {
        let (mut w, s, mut sel, mut h) = u13_window();
        let r = w.last_canvas;
        let v = w.view.unwrap();
        let x_at = |i: usize| r.left() + ((i as f64 - v.x0) / v.spp) as f32;
        let frac = f64::from(x_at(20_000) - r.left()) / f64::from(r.width());
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.click(
            Pos2::new(x_at(20_000), r.center().y),
            PointerButton::Secondary,
            &mut f,
        );
        h.frame(Vec::new(), &mut f);
        // Zoom (◀▶ button, half the samples per pixel): the markers stay.
        assert_eq!(w.locked, Some(20_000));
        // Scroll far right (the scroll bar would do the same): the locked marker leaves.
        let c = r.center();
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.frame(u13_wheel(c, -3000.0), &mut f);
        for _ in 0..40 {
            h.frame(Vec::new(), &mut f);
        }
        let v = w.view.unwrap();
        assert!(v.x0 > 20_000.0, "locked marker off screen: {}", v.x0);
        assert_eq!(sel.time.unwrap().0, 20_000);
        let page = v.spp * f64::from(r.width());
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.click(
            Pos2::new(
                r.left() + crate::sonogram_view::FIXED_EDGE_INSET,
                r.center().y,
            ),
            PointerButton::Secondary,
            &mut f,
        );
        h.frame(Vec::new(), &mut f);
        assert_eq!(w.locked, None, "unlocked");
        assert!(!egui::Popup::is_any_open(&h.ctx), "no popup");
        let want = v.x0 + frac * page;
        let (a, b) = sel.time.unwrap();
        assert!(
            (a as f64 - want).abs() <= 2.0 || (b as f64 - want).abs() <= 2.0,
            "back at its screen place: {a}..{b} vs {want}"
        );
        // A zoom keeps them.
        let before = sel;
        w.view = Some(zoom_view(
            w.view.unwrap(),
            0.5,
            100.0,
            f64::from(r.width()),
            80_000,
        ));
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.frame(Vec::new(), &mut f);
        assert_eq!(sel, before);
    }

    /// U-5 in the WF window: the top band of the ▼ triangles is a time scale — between the
    /// triangles a drag moves both markers (dT kept); on a triangle only that one.
    #[test]
    fn wf_top_band_moves_both_markers() {
        let (mut w, s, mut sel, mut h) = u13_window();
        let r = w.last_canvas;
        let v = w.view.unwrap();
        let x_at = |i: usize| r.left() + ((i as f64 - v.x0) / v.spp) as f32;
        let y = r.top() + 4.0;
        let btn = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let drag = |h: &mut crate::ui_kit::harness::Harness,
                    w: &mut WaveView,
                    sel: &mut Selection,
                    p0: Pos2,
                    p1: Pos2| {
            let mut f = |ui: &mut egui::Ui| {
                let _ = w.ui(ui, sel, &s);
            };
            h.frame(vec![egui::Event::PointerMoved(p0)], &mut f);
            h.frame(vec![btn(p0, true)], &mut f);
            for k in 1..=5 {
                let q = p0 + (p1 - p0) * (k as f32 / 5.0);
                h.frame(vec![egui::Event::PointerMoved(q)], &mut f);
            }
            h.frame(vec![btn(p1, false)], &mut f);
            h.frame(Vec::new(), &mut f);
        };
        let p0 = Pos2::new(x_at(22_000), y);
        drag(&mut h, &mut w, &mut sel, p0, p0 + Vec2::new(100.0, 0.0));
        let (a, b) = sel.time.unwrap();
        assert_eq!(b - a, 4000, "both moved, dT kept");
        assert!(a > 20_500, "moved right: {a}");
        // On a triangle: only that marker.
        let p0 = Pos2::new(x_at(b), y);
        drag(&mut h, &mut w, &mut sel, p0, p0 + Vec2::new(40.0, 0.0));
        let (a2, b2) = sel.time.unwrap();
        assert_eq!(a2, a);
        assert!(b2 > b);
        // Lower in the plot between the markers: a new pair (as before).
        let p0 = Pos2::new(x_at(a2 + 500), r.center().y);
        drag(&mut h, &mut w, &mut sel, p0, p0 + Vec2::new(30.0, 0.0));
        let (a3, b3) = sel.time.unwrap();
        assert!(a3 > a2 && b3 < b2, "new pair: {a3}..{b3}");
        // U-13: a drag starting on a marker line below the band sets a new pair from there
        // (the marker is moved only by its triangle).
        let p0 = Pos2::new(x_at(b3), r.center().y);
        drag(&mut h, &mut w, &mut sel, p0, p0 + Vec2::new(-200.0, 0.0));
        let (a4, b4) = sel.time.unwrap();
        assert!(b4.abs_diff(b3) <= 12, "new pair from the press: {a4}..{b4}");
        assert!(
            a4 < a3,
            "new start at the pointer, left of the old one: {a4}"
        );
    }

    /// U-14 / U-13: crosshair over the plot, also over a marker line (a drag there sets a new
    /// pair); resize on a V marker's triangle (and while dragging it), NotAllowed on the
    /// locked (red) marker's triangle, default outside the plot.
    #[test]
    fn cursor_over_the_plot_and_the_markers() {
        use crate::ui_kit::harness::Harness;
        use egui::CursorIcon;
        let s = Signal::new(vec![0.0f32; 8000].into(), 8000.0, "t");
        let mut w = WaveView::new(1, &s, WaveMode::Signal);
        let mut sel = Selection::default().with_time(2000, 6000);
        let mut h = Harness::new();
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        for _ in 0..3 {
            h.frame(Vec::new(), &mut f);
        }
        let r = w.last_canvas;
        let x_at = |i: f64| r.left() + (i * f64::from(r.width()) / 8000.0) as f32;
        let y = r.center().y;
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        let mut at = |h: &mut Harness, p: Pos2| {
            h.frame(vec![egui::Event::PointerMoved(p)], &mut f);
            h.frame(Vec::new(), &mut f);
            h.cursor
        };
        assert_eq!(
            at(&mut h, Pos2::new(x_at(4000.0), y)),
            CursorIcon::Crosshair
        );
        assert_eq!(
            at(&mut h, Pos2::new(x_at(6000.0) + 3.0, y)),
            CursorIcon::Crosshair,
            "on a marker line in the plot"
        );
        assert_eq!(
            at(&mut h, Pos2::new(x_at(6000.0) + 3.0, r.top() + 3.0)),
            CursorIcon::ResizeHorizontal,
            "on its triangle"
        );
        assert_eq!(
            at(&mut h, Pos2::new(x_at(2000.0), r.top() + 3.0)),
            CursorIcon::ResizeHorizontal,
            "on the triangle"
        );
        assert_eq!(
            at(&mut h, Pos2::new(r.right() + 200.0, r.bottom() + 200.0)),
            CursorIcon::Default
        );
        // Lock the left marker (right click on its line): NotAllowed on its triangle, the
        // other one's triangle still resizes.
        h.click(Pos2::new(x_at(2000.0), y), PointerButton::Secondary, &mut f);
        assert_eq!(w.locked, Some(2000));
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        let mut at = |h: &mut Harness, p: Pos2| {
            h.frame(vec![egui::Event::PointerMoved(p)], &mut f);
            h.frame(Vec::new(), &mut f);
            h.cursor
        };
        assert_eq!(
            at(&mut h, Pos2::new(x_at(2000.0) - 2.0, r.top() + 3.0)),
            CursorIcon::NotAllowed
        );
        assert_eq!(
            at(&mut h, Pos2::new(x_at(2000.0) - 2.0, y)),
            CursorIcon::Crosshair
        );
        assert_eq!(
            at(&mut h, Pos2::new(x_at(6000.0), r.top() + 3.0)),
            CursorIcon::ResizeHorizontal
        );
        // While dragging the right marker by its triangle the cursor stays resize, also
        // between frames where the pointer is away from the line.
        let p0 = Pos2::new(x_at(6000.0), r.top() + 3.0);
        let btn = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.frame(vec![btn(p0, true)], &mut f);
        let mut during = Vec::new();
        for k in 1..=4 {
            let q = p0 + egui::vec2(-40.0 * k as f32, 0.0);
            h.frame(vec![egui::Event::PointerMoved(q)], &mut f);
            during.push(h.cursor);
        }
        h.frame(vec![btn(p0 + egui::vec2(-160.0, 0.0), false)], &mut f);
        assert!(
            during[1..]
                .iter()
                .all(|c| *c == CursorIcon::ResizeHorizontal),
            "{during:?}"
        );
        assert!(sel.time.unwrap().1 < 6000, "marker moved: {:?}", sel.time);
    }

    /// U-14 with U-5 / U-13: grab in the top band between the markers and grabbing while the
    /// drag moves both; crosshair below it; NotAllowed at the red edge mark of a locked marker
    /// scrolled off screen; no cursor while the popup covers the plot.
    #[test]
    fn cursor_top_band_edge_mark_and_popup() {
        use egui::CursorIcon;
        let (mut w, s, mut sel, mut h) = u13_window();
        let r = w.last_canvas;
        let v = w.view.unwrap();
        let x_at = |i: usize| r.left() + ((i as f64 - v.x0) / v.spp) as f32;
        let btn = |pos, pressed, button| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        let at =
            |h: &mut crate::ui_kit::harness::Harness, f: &mut dyn FnMut(&mut egui::Ui), p: Pos2| {
                h.frame(vec![egui::Event::PointerMoved(p)], f);
                h.frame(Vec::new(), f);
                h.cursor
            };
        let band = Pos2::new(x_at(22_000), r.top() + 4.0);
        assert_eq!(
            at(&mut h, &mut f, band),
            CursorIcon::Grab,
            "top band between"
        );
        assert_eq!(
            at(&mut h, &mut f, Pos2::new(x_at(22_000), r.center().y)),
            CursorIcon::Crosshair,
            "below the band: a new pair"
        );
        assert_eq!(
            at(&mut h, &mut f, Pos2::new(x_at(24_000), r.top() + 4.0)),
            CursorIcon::ResizeHorizontal,
            "on a triangle"
        );
        h.frame(vec![egui::Event::PointerMoved(band)], &mut f);
        h.frame(vec![btn(band, true, PointerButton::Primary)], &mut f);
        let mut during = Vec::new();
        for k in 1..=4 {
            h.frame(
                vec![egui::Event::PointerMoved(
                    band + Vec2::new(15.0 * k as f32, 0.0),
                )],
                &mut f,
            );
            during.push(h.cursor);
        }
        h.frame(
            vec![btn(
                band + Vec2::new(60.0, 0.0),
                false,
                PointerButton::Primary,
            )],
            &mut f,
        );
        h.frame(Vec::new(), &mut f);
        assert!(
            during[1..].iter().all(|c| *c == CursorIcon::Grabbing),
            "{during:?}"
        );
        let (a, b) = sel.time.unwrap();
        assert_eq!(b - a, 4000, "both moved");
        // Lock the left marker, scroll it off screen: NotAllowed at its edge mark.
        let v = w.view.unwrap();
        let xa = r.left() + ((a as f64 - v.x0) / v.spp) as f32;
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.click(
            Pos2::new(xa, r.center().y),
            PointerButton::Secondary,
            &mut f,
        );
        h.frame(Vec::new(), &mut f);
        h.frame(u13_wheel(r.center(), -3000.0), &mut f);
        for _ in 0..40 {
            h.frame(Vec::new(), &mut f);
        }
        assert_eq!(w.locked, Some(a));
        assert!(w.view.unwrap().x0 > a as f64, "locked marker off screen");
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        // The edge mark is drawn in the band of the triangles.
        let edge = Pos2::new(
            r.left() + crate::sonogram_view::FIXED_EDGE_INSET,
            r.top() + 4.0,
        );
        assert_eq!(
            at(&mut h, &mut f, edge),
            CursorIcon::NotAllowed,
            "edge mark"
        );
        // The popup (right click away from the markers) covers the plot: no plot cursor.
        let q = Pos2::new(r.left() + 0.6 * r.width(), r.center().y);
        assert_eq!(at(&mut h, &mut f, q), CursorIcon::Crosshair);
        h.click(q, PointerButton::Secondary, &mut f);
        h.frame(Vec::new(), &mut f);
        assert!(egui::Popup::is_any_open(&h.ctx), "popup open");
        let c = at(&mut h, &mut f, q + Vec2::new(20.0, 8.0));
        assert_ne!(c, CursorIcon::Crosshair, "the popup is on top");
    }
    // ------------------------------------------------------------------ U-21 scales

    /// Seconds of a `format_mmss` text (`"mm:ss.mmm.uuu"`).
    fn parse_mmss(t: &str) -> f64 {
        let (neg, t) = t.strip_prefix('-').map_or((false, t), |r| (true, r));
        let (m, rest) = t.split_once(':').unwrap();
        let p: Vec<&str> = rest.split('.').collect();
        let v = m.parse::<f64>().unwrap() * 60.0
            + p[0].parse::<f64>().unwrap()
            + p[1].parse::<f64>().unwrap() * 1e-3
            + p[2].parse::<f64>().unwrap() * 1e-6
            + p.get(3).map_or(0.0, |ns| ns.parse::<f64>().unwrap() * 1e-9);
        if neg { -v } else { v }
    }

    /// Half the last digit of an X read-out text (s): µs texts 0.5e-6, ns texts 0.5e-9.
    fn x_res(x: &str) -> f64 {
        if let Some(ms) = x.strip_suffix(" ms") {
            let d = ms.split('.').nth(1).map_or(0, str::len);
            0.5 * 10f64.powi(-(d as i32)) * 1e-3
        } else if x.contains(':') && x.split('.').count() == 4 {
            0.5e-9
        } else {
            0.5e-6
        }
    }

    /// Seconds of a `lag_text` text (`"12.345 ms"` / `"12.5 s"`).
    fn parse_lag(t: &str) -> f64 {
        match t.strip_suffix(" ms") {
            Some(ms) => ms.parse::<f64>().unwrap() * 1e-3,
            None => t.strip_suffix(" s").unwrap().parse().unwrap(),
        }
    }

    /// Draw `w` for a few frames.
    fn settle(
        h: &mut crate::ui_kit::harness::Harness,
        w: &mut WaveView,
        sel: &mut Selection,
        s: &Signal,
    ) {
        // The overview job sets the value range (the vertical mapping): wait for it.
        let t0 = std::time::Instant::now();
        while !w.is_settled() {
            assert!(t0.elapsed().as_secs() < 30, "overview job");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, sel, s);
        };
        for _ in 0..4 {
            h.frame(Vec::new(), &mut f);
        }
    }

    /// The cursor read-out `(x text, value)` with the pointer at `p`.
    fn readout_at(
        h: &mut crate::ui_kit::harness::Harness,
        w: &mut WaveView,
        sel: &mut Selection,
        s: &Signal,
        p: Pos2,
    ) -> (String, f64, Option<f64>) {
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, sel, s);
        };
        h.frame(vec![egui::Event::PointerMoved(p)], &mut f);
        h.frame(Vec::new(), &mut f);
        let parts: Vec<&str> = w.readout.split("   ").collect();
        assert!(parts.len() >= 2, "read-out {}", w.readout);
        let ccf = parts
            .get(2)
            .map(|c| c.strip_prefix("CCF ").unwrap().parse().unwrap());
        (parts[0].to_string(), parts[1].trim().parse().unwrap(), ccf)
    }

    /// Every label of `ticks` parses back within half the grid step of its value.
    fn check_labels(ticks: &[crate::scales::Tick]) {
        if ticks.len() < 2 {
            return;
        }
        let step = (ticks[1].value - ticks[0].value).abs();
        assert!(
            ticks.windows(2).all(|k| k[0].label != k[1].label),
            "labels repeat: {ticks:?}"
        );
        for t in ticks {
            let back = crate::scales::parse_label(&t.label);
            assert!(
                (back - t.value).abs() <= step / 2.0,
                "label {} vs value {} (step {step})",
                t.label,
                t.value
            );
        }
    }

    /// Check every tick of the scales against the cursor read-out at its position: the X
    /// value within a sample, the Y value within half a pixel, the CCF overlay's ticks against
    /// the read-out's CCF value; every label parses back within half a step (U-21). Returns
    /// the ticks.
    fn check_ticks_against_readout(
        h: &mut crate::ui_kit::harness::Harness,
        w: &mut WaveView,
        sel: &mut Selection,
        s: &Signal,
        parse_x: fn(&str) -> f64,
    ) -> [Vec<crate::scales::Tick>; 3] {
        settle(h, w, sel, s);
        let ticks = w.last_ticks.clone();
        let r = w.last_canvas;
        assert!(ticks[0].len() >= 2 && ticks[1].len() >= 2, "{ticks:?}");
        ticks.iter().for_each(|t| check_labels(t));
        let sr = w.sr;
        let per_px = |y: &[crate::scales::Tick]| {
            (y[1].value - y[0].value).abs() / f64::from((y[1].pos - y[0].pos).abs())
        };
        for t in &ticks[0] {
            if t.pos < r.left() + 1.0 || t.pos > r.right() - 1.0 {
                continue;
            }
            let (x, ..) = readout_at(h, w, sel, s, Pos2::new(t.pos, r.center().y + 7.0));
            let got = parse_x(&x);
            assert!(
                (got - t.value).abs() <= 0.5 / sr + x_res(&x) + 1e-12,
                "X tick {} ({}) vs read-out {x}",
                t.label,
                t.value
            );
        }
        for (k, tol) in [(1, per_px(&ticks[1])), (2, 0.0)] {
            let tol = if k == 2 && ticks[2].len() >= 2 {
                per_px(&ticks[2]) * 0.6 + 6e-5
            } else {
                tol * 0.6
            };
            for t in &ticks[k] {
                if t.pos < r.top() + 1.0 || t.pos > r.bottom() - 1.0 {
                    continue;
                }
                let (_, v, c) = readout_at(h, w, sel, s, Pos2::new(r.center().x + 3.0, t.pos));
                let got = if k == 1 { v } else { c.expect("CCF read-out") };
                // The read-out's own rounding: at least 6 decimals, finer than a pixel.
                let round = if k == 1 { 0.5e-6_f64.min(tol) } else { 0.0 };
                assert!(
                    (got - t.value).abs() <= tol + round,
                    "tick {} ({}) of scale {k} vs read-out {got} (tol {tol})",
                    t.label,
                    t.value
                );
            }
        }
        ticks
    }

    /// U-21: the WF time and amplitude scales agree with the cursor read-out, also after the
    /// vertical zoom and the right scroll bar's offset; a pan moves the time ticks; after
    /// the phase detector the Y scale is in Hz.
    #[test]
    fn wf_scales_agree_with_the_readout() {
        let x: Vec<f32> = (0..8000).map(|k| 0.7 * (k as f32 * 0.05).sin()).collect();
        let s = Signal::new(x.into(), 8000.0, "t");
        let mut w = WaveView::new(1, &s, WaveMode::Signal);
        w.set_time_span((0.2, 0.6));
        let mut sel = Selection::default();
        let mut h = crate::ui_kit::harness::Harness::new();
        let t = check_ticks_against_readout(&mut h, &mut w, &mut sel, &s, parse_mmss);
        assert!(t[0].iter().all(|k| k.label.ends_with(" s")), "{:?}", t[0]);
        assert!(
            t[0].iter().any(|k| (k.value - 0.4).abs() < 1e-9),
            "{:?}",
            t[0]
        );
        assert!(t[1].iter().any(|k| k.value == 0.0), "zero on the scale");
        // Vertical zoom and offset (▲▼ / the right scroll bar).
        w.vzoom = 4.0;
        w.vpos = 0.3;
        let t2 = check_ticks_against_readout(&mut h, &mut w, &mut sel, &s, parse_mmss);
        assert_ne!(
            t2[1].iter().map(|k| k.value).collect::<Vec<_>>(),
            t[1].iter().map(|k| k.value).collect::<Vec<_>>(),
            "the Y scale follows vzoom / vpos"
        );
        // A pan moves the time ticks.
        w.set_time_span((0.5, 0.9));
        let t3 = check_ticks_against_readout(&mut h, &mut w, &mut sel, &s, parse_mmss);
        assert!(
            t3[0]
                .iter()
                .all(|k| k.value >= 0.5 - 1e-9 && k.value <= 0.9 + 1e-9),
            "{:?}",
            t3[0]
        );
        // Phase-detector output: Hz.
        let hz: Vec<f32> = (0..8000)
            .map(|k| 1500.0 + 400.0 * (k as f32 * 0.01).sin())
            .collect();
        let s = Signal::new(hz.into(), 8000.0, "pd");
        let mut w = WaveView::new(2, &s, WaveMode::Signal);
        w.hz_scale = true;
        let t = check_ticks_against_readout(&mut h, &mut w, &mut sel, &s, parse_mmss);
        assert!(t[1].iter().all(|k| k.label.ends_with("Hz")), "{:?}", t[1]);
        assert!(t[1].iter().any(|k| k.value == 1500.0), "{:?}", t[1]);
    }

    /// U-21 at the extremes: a 2 MHz recording zoomed in to 64 points per sample (a sub-µs
    /// grid), a constant signal (its Y range is ±1e-7 around the value), and a CCF overlay with
    /// its own correlation scale at the right edge; every scale agrees with the read-out and
    /// every label is distinct and exact.
    #[test]
    fn scales_at_high_rate_constant_signal_and_ccf() {
        let mut h = crate::ui_kit::harness::Harness::new();
        let mut sel = Selection::default();
        let x: Vec<f32> = (0..200_000).map(|k| (k as f32 * 0.3).sin()).collect();
        let s = Signal::new(x.into(), 2e6, "fast");
        let mut w = WaveView::new(1, &s, WaveMode::Signal);
        w.set_time_span((0.05, 0.05 + 1e-6));
        let t = check_ticks_against_readout(&mut h, &mut w, &mut sel, &s, parse_mmss);
        assert_eq!(w.view.unwrap().spp, 1.0 / 64.0, "64 points per sample");
        assert!(
            t[0].iter().all(|k| k.label.len() > "0.050000 s".len()),
            "sub-µs labels: {:?}",
            t[0]
        );
        // A constant signal.
        let s = Signal::new(vec![0.1f32; 8000].into(), 8000.0, "dc");
        let mut w = WaveView::new(2, &s, WaveMode::Signal);
        let t = check_ticks_against_readout(&mut h, &mut w, &mut sel, &s, parse_mmss);
        assert!(
            t[1].iter().all(|k| (k.value - 0.1).abs() < 1e-6),
            "{:?}",
            t[1]
        );
        // A CCF overlay: its own right-edge scale, the signal's on the left.
        let x: Vec<f32> = (0..8000).map(|k| 3.0 * (k as f32 * 0.05).sin()).collect();
        let s = Signal::new(x.into(), 8000.0, "sig");
        let vals: Vec<f32> = (0..8000).map(|k| (k as f32 * 0.01).cos()).collect();
        let pyr = Pyramid::build(vals.len(), |i| vals[i]);
        let mut w = WaveView::new(3, &s, WaveMode::Signal);
        w.ccf = Some(CcfOverlay {
            values: vals.into(),
            pyr: Arc::new(pyr),
            frag: (100, 400),
        });
        let t = check_ticks_against_readout(&mut h, &mut w, &mut sel, &s, parse_mmss);
        assert!(t[2].len() >= 3, "CCF ticks {:?}", t[2]);
        assert!(t[2].iter().any(|k| k.value == 0.0), "{:?}", t[2]);
        assert!(t[2].iter().all(|k| k.value.abs() <= 1.1), "{:?}", t[2]);
        assert!(
            t[1].iter().any(|k| k.value.abs() > 1.5),
            "the left scale is the signal's: {:?}",
            t[1]
        );
        // Without the overlay its ticks are gone.
        w.ccf = None;
        let t = check_ticks_against_readout(&mut h, &mut w, &mut sel, &s, parse_mmss);
        assert!(t[2].is_empty());
    }

    /// U-21: labels never overlap — at 10 MHz zoomed to 64 points per sample the long sub-µs
    /// time labels are thinned out — and the CCF overlay's labels stay clear of the Info panel.
    #[test]
    fn labels_never_overlap_and_avoid_the_info_panel() {
        let mut h = crate::ui_kit::harness::Harness::new();
        let mut sel = Selection::default();
        let apart = |rs: &[Rect]| {
            rs.windows(2)
                .all(|w| !w[0].intersects(w[1]) && w[0].min != w[1].min)
        };
        let x: Vec<f32> = (0..400_000).map(|k| (k as f32 * 0.3).sin()).collect();
        let s = Signal::new(x.into(), 1e7, "fast");
        let mut w = WaveView::new(1, &s, WaveMode::Signal);
        w.set_time_span((0.012_345_6, 0.012_345_6 + 1e-7));
        settle(&mut h, &mut w, &mut sel, &s);
        assert_eq!(w.view.unwrap().spp, 1.0 / 64.0);
        assert!(w.last_labels[0].len() >= 2, "{:?}", w.last_ticks[0]);
        assert!(apart(&w.last_labels[0]), "{:?}", w.last_labels[0]);
        assert!(apart(&w.last_labels[1]), "{:?}", w.last_labels[1]);
        // CCF overlay with the Info panel (top right).
        let x: Vec<f32> = (0..8000).map(|k| (k as f32 * 0.05).sin()).collect();
        let s = Signal::new(x.into(), 8000.0, "sig");
        let vals: Vec<f32> = (0..8000).map(|k| (k as f32 * 0.01).cos()).collect();
        let pyr = Pyramid::build(vals.len(), |i| vals[i]);
        let mut w = WaveView::new(2, &s, WaveMode::Signal);
        w.ccf = Some(CcfOverlay {
            values: vals.into(),
            pyr: Arc::new(pyr),
            frag: (100, 400),
        });
        settle(&mut h, &mut w, &mut sel, &s);
        let all = w.last_labels[2].len();
        assert!(
            all >= 3 && apart(&w.last_labels[2]),
            "{:?}",
            w.last_labels[2]
        );
        w.info = true;
        settle(&mut h, &mut w, &mut sel, &s);
        let info = w.last_info.expect("Info panel");
        assert!(
            w.last_labels[2].iter().all(|r| !r.intersects(info)),
            "{info:?} {:?}",
            w.last_labels[2]
        );
        assert!(
            w.last_labels[2].len() < all,
            "the labels under the panel are left out"
        );
    }

    /// U-21: in lag mode (ACF / CCF) X is the lag in ms and Y the correlation value, both as
    /// the read-out.
    #[test]
    fn lag_scales_agree_with_the_readout() {
        let r: Vec<f32> = (0..4000)
            .map(|k| {
                let t = k as f32 / 100.0;
                (std::f32::consts::TAU * t).cos() * (-t / 10.0).exp()
            })
            .collect();
        let s = Signal::new(r.into(), 8000.0, "acf");
        let mut w = WaveView::new(1, &s, WaveMode::Lag);
        let mut sel = Selection::default();
        let mut h = crate::ui_kit::harness::Harness::new();
        let t = check_ticks_against_readout(&mut h, &mut w, &mut sel, &s, parse_lag);
        assert!(t[0].iter().all(|k| k.label.ends_with(" ms")), "{:?}", t[0]);
        assert_eq!(t[0][0].label, "0 ms");
        assert!(t[1].iter().any(|k| k.label == "0.4"), "{:?}", t[1]);
    }

    /// U-21: with the option off the plot is exactly the area of the layout without scales
    /// (outer minus the scroll bars) and no ticks are kept; on, the plot gives the Y scale
    /// its width on the left and the X scale its height at the bottom.
    #[test]
    fn scales_option_layout() {
        use crate::scales::{AXIS_H, AXIS_W};
        let outer = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(600.0, 300.0));
        let (r, x, y) = WaveView::layout(outer, false);
        assert_eq!(
            r,
            Rect::from_min_max(
                outer.min,
                Pos2::new(outer.right() - ui_kit::BAR, outer.bottom() - ui_kit::BAR)
            )
        );
        assert!(x.is_none() && y.is_none());
        let (on, x, y) = WaveView::layout(outer, true);
        let (x, y) = (x.unwrap(), y.unwrap());
        assert_eq!(on.left(), r.left() + AXIS_W);
        assert_eq!(on.bottom(), r.bottom() - AXIS_H);
        assert_eq!((on.top(), on.right()), (r.top(), r.right()));
        assert_eq!(x.min, Pos2::new(on.left(), on.bottom()));
        assert_eq!(x.max, Pos2::new(on.right(), r.bottom()));
        assert_eq!(y.min, Pos2::new(outer.left(), on.top()));
        assert_eq!(y.max, Pos2::new(on.left(), on.bottom()));
        // Tiny areas never give an inverted plot.
        let tiny = Rect::from_min_size(Pos2::ZERO, Vec2::new(50.0, 20.0));
        let (t, ..) = WaveView::layout(tiny, true);
        assert!(t.width() >= 1.0 && t.height() >= 1.0, "{t:?}");
        // In a window: switching the option changes the plot at once.
        let s = Signal::new(vec![0.1f32; 8000].into(), 8000.0, "t");
        let mut w = WaveView::new(1, &s, WaveMode::Signal);
        let mut sel = Selection::default();
        let mut h = crate::ui_kit::harness::Harness::new();
        settle(&mut h, &mut w, &mut sel, &s);
        let r_on = w.last_canvas;
        assert!(!w.last_ticks[0].is_empty());
        crate::scales::set_show_scales(&h.ctx, false);
        settle(&mut h, &mut w, &mut sel, &s);
        let r_off = w.last_canvas;
        assert_eq!(r_off.left(), r_on.left() - AXIS_W);
        assert_eq!(r_off.bottom(), r_on.bottom() + AXIS_H);
        assert_eq!((r_off.top(), r_off.right()), (r_on.top(), r_on.right()));
        assert!(w.last_ticks.iter().all(Vec::is_empty));
    }

    /// One left drag from `p0` to `p1` in a few steps.
    fn drag_in(
        h: &mut crate::ui_kit::harness::Harness,
        w: &mut WaveView,
        sel: &mut Selection,
        s: &Signal,
        p0: Pos2,
        p1: Pos2,
    ) {
        let btn = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, sel, s);
        };
        h.frame(vec![egui::Event::PointerMoved(p0)], &mut f);
        h.frame(vec![btn(p0, true)], &mut f);
        for k in 1..=5 {
            let q = p0 + (p1 - p0) * (k as f32 / 5.0);
            h.frame(vec![egui::Event::PointerMoved(q)], &mut f);
        }
        h.frame(vec![btn(p1, false)], &mut f);
        h.frame(Vec::new(), &mut f);
    }

    /// The mouse cursor with the pointer at `p`.
    fn cursor_at(
        h: &mut crate::ui_kit::harness::Harness,
        w: &mut WaveView,
        sel: &mut Selection,
        s: &Signal,
        p: Pos2,
    ) -> egui::CursorIcon {
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, sel, s);
        };
        h.frame(vec![egui::Event::PointerMoved(p)], &mut f);
        h.frame(Vec::new(), &mut f);
        h.cursor
    }

    /// U-21 with U-5 / U-13 / U-14 on the X scale: a drag between the markers moves both, on
    /// a marker only it, elsewhere a new pair; a right click on a marker locks it without the
    /// popup; a locked marker anchors; cursors as on the sonogram's time scale.
    #[test]
    fn x_scale_works_the_markers() {
        use egui::CursorIcon;
        let (mut w, s, mut sel, mut h) = u13_window();
        let r = w.last_canvas;
        let ya = r.bottom() + crate::scales::AXIS_H / 2.0;
        let v = w.view.unwrap();
        let x_at = |i: usize| r.left() + ((i as f64 - v.x0) / v.spp) as f32;
        let at = |i: usize| Pos2::new(x_at(i), ya);
        assert_eq!(
            cursor_at(&mut h, &mut w, &mut sel, &s, at(22_000)),
            CursorIcon::Grab
        );
        for i in [24_000, 28_000] {
            assert_eq!(
                cursor_at(&mut h, &mut w, &mut sel, &s, at(i)),
                CursorIcon::ResizeHorizontal
            );
        }
        // Between: both move, dT kept.
        let p0 = at(22_000);
        drag_in(&mut h, &mut w, &mut sel, &s, p0, p0 + Vec2::new(100.0, 0.0));
        let (a, b) = sel.time.unwrap();
        assert_eq!(b - a, 4000, "both moved");
        assert!(a > 20_500, "moved right: {a}");
        // On a marker: only it.
        let p0 = at(b);
        drag_in(&mut h, &mut w, &mut sel, &s, p0, p0 + Vec2::new(40.0, 0.0));
        let (a2, b2) = sel.time.unwrap();
        assert_eq!(a2, a);
        assert!(b2 > b, "{b2} > {b}");
        // Elsewhere: a new pair from the press.
        let p0 = at(30_000);
        drag_in(&mut h, &mut w, &mut sel, &s, p0, p0 + Vec2::new(60.0, 0.0));
        let (a3, b3) = sel.time.unwrap();
        assert!(
            a3.abs_diff(30_000) <= 12 && b3 > a3 + 100,
            "new pair {a3}..{b3}"
        );
        // A right click on a marker on the scale locks it, no popup.
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.click(at(a3), PointerButton::Secondary, &mut f);
        h.frame(Vec::new(), &mut f);
        assert_eq!(w.locked, Some(a3));
        assert!(!egui::Popup::is_any_open(&h.ctx), "no popup");
        assert_eq!(
            cursor_at(&mut h, &mut w, &mut sel, &s, at(a3)),
            CursorIcon::NotAllowed
        );
        // The locked marker anchors a drag between the markers too.
        let p0 = at((a3 + b3) / 2);
        drag_in(&mut h, &mut w, &mut sel, &s, p0, p0 + Vec2::new(80.0, 0.0));
        let (a4, b4) = sel.time.unwrap();
        assert_eq!(a4, a3, "locked marker kept");
        assert!(b4 > b3, "the other end follows: {b4}");
    }

    /// U-21 with U-10: the wheel over a scale pans as over the plot; a double-click on the X
    /// or the Y scale gives the full view and keeps the markers.
    #[test]
    fn scales_wheel_and_double_click() {
        let (mut w, s, mut sel, mut h) = u13_window();
        let r = w.last_canvas;
        let ya = r.bottom() + crate::scales::AXIS_H / 2.0;
        let x0 = w.view.unwrap().x0;
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.frame(u13_wheel(Pos2::new(r.center().x, ya), -200.0), &mut f);
        for _ in 0..20 {
            h.frame(Vec::new(), &mut f);
        }
        assert!(w.view.unwrap().x0 > x0 + 100.0, "panned from the scale");
        for p in [
            Pos2::new(r.center().x, ya),
            Pos2::new(r.left() - 30.0, r.center().y),
        ] {
            w.set_time_span((2.0, 4.0));
            settle(&mut h, &mut w, &mut sel, &s);
            assert!(w.time_span().is_some(), "zoomed");
            let before = sel;
            let mut f = |ui: &mut egui::Ui| {
                let _ = w.ui(ui, &mut sel, &s);
            };
            h.click(p, PointerButton::Primary, &mut f);
            h.click(p, PointerButton::Primary, &mut f);
            h.frame(Vec::new(), &mut f);
            h.frame(Vec::new(), &mut f);
            assert_eq!(
                w.time_span(),
                None,
                "full view after a double-click at {p:?}"
            );
            assert_eq!(sel, before, "the markers stay");
        }
    }

    // ---- U-23 (GitHub issue #15): peak snapping with a refined lag ----

    /// 106.667 ms at 8 kHz: 853.336 samples, not a whole number.
    const U23_P: f64 = 0.106_667 * 8000.0;

    /// A frame-periodic signal (harmonics 1…40 of 1/106.667 ms, fixed phases), 5 s at 8 kHz.
    fn u23_periodic() -> Samples {
        let f0 = 8000.0 / U23_P;
        let tones: Vec<(f64, f64, f64)> = (1..=40)
            .map(|h| {
                let h = f64::from(h);
                (
                    h * f0,
                    1.0 / h.sqrt(),
                    (h * 2.399).rem_euclid(std::f64::consts::TAU),
                )
            })
            .collect();
        sa_gen::multitone(8000.0, 40_000, &tones)
    }

    /// The ACF window of [`u23_periodic`] (lags up to 4000), settled.
    fn u23_acf_window() -> (WaveView, Signal, crate::ui_kit::harness::Harness) {
        let r = sa_dsp::correlate::acf(&u23_periodic(), 4000, true, &sa_dsp::no_progress).unwrap();
        let s = Signal::new(r.into(), 8000.0, "acf");
        let mut w = WaveView::new(1, &s, WaveMode::Lag);
        let mut h = crate::ui_kit::harness::Harness::new();
        let mut sel = Selection::default();
        settle(&mut h, &mut w, &mut sel, &s);
        (w, s, h)
    }

    /// Peak in the ACF: the marker at lag 0 stays, the other one jumps to the peak of the
    /// first period (from a few samples off), its refined lag is within 0.01 sample of the
    /// true period; Info, the read-out and the peak list show the refined value.
    #[test]
    fn u23_acf_peak_snaps_with_a_refined_lag() {
        let (mut w, s, _h) = u23_acf_window();
        let mut sel = Selection::default().with_time(0, 848);
        assert!(w.snap_available());
        assert!(w.snap_markers(&mut sel, &s, None));
        assert_eq!(
            sel.time,
            Some((0, 853)),
            "lag 0 stays, the other on the peak"
        );
        let dt = w.marker_dt(&sel).unwrap();
        let lag = dt * 8000.0;
        assert!((lag - U23_P).abs() < 0.01, "refined lag {lag} vs {U23_P}");
        assert!((lag - 853.0).abs() > 0.2, "not the sample: {lag}");
        let ym = YMap {
            centre: 0.0,
            upp: 0.01,
            rect: Rect::from_min_size(Pos2::ZERO, Vec2::splat(100.0)),
        };
        let info = w.info_lines(&sel, ym);
        let want = format!("dlag = {}", lag_text_fine(dt, 8000.0));
        assert!(info.contains(&want), "{info:?}");
        assert!(want.starts_with("dlag = 106.66"), "{want}");
        assert!(info[0].starts_with("lag1 = 0.0000 ms"), "{info:?}");
        assert!(info.iter().any(|l| l.starts_with("S = 9.37")), "{info:?}");
        assert!(w.readout.starts_with("dlag = 106.66"), "{}", w.readout);
        // The peak list: the first peak at the refined period.
        let p = w.peaks[0];
        assert_eq!(p.lag, 853);
        assert!((p.lagf - U23_P).abs() < 0.01, "list {}", p.lagf);
        // A second Peak changes nothing; moving the marker by hand drops the refinement.
        assert!(w.snap_markers(&mut sel, &s, None));
        assert_eq!(sel.time, Some((0, 853)));
        assert!((w.marker_dt(&sel).unwrap() - dt).abs() < 1e-15);
        sel = sel.with_time(0, 900);
        w.prune_refined(&sel);
        assert_eq!(w.marker_dt(&sel), Some(900.0 / 8000.0));
        assert!(!w.has_refined(&sel));
        // The second period (two markers off lag 0): both snap, Δ = one period.
        let mut sel = Selection::default().with_time(851, 1709);
        w.snap_markers(&mut sel, &s, None);
        assert_eq!(sel.time, Some((853, 1707)));
        let d = w.marker_dt(&sel).unwrap() * 8000.0;
        assert!((d - U23_P).abs() < 0.02, "{d}");
    }

    /// The locked (red) marker and lag 0 never move; no peak in reach = no move; without
    /// markers nothing happens; a marker never lands on the other one.
    #[test]
    fn u23_peak_keeps_locked_and_lag0() {
        let (mut w, s, _h) = u23_acf_window();
        let mut sel = Selection::default().with_time(848, 1700);
        w.set_locked(Some(848));
        w.snap_markers(&mut sel, &s, None);
        assert_eq!(sel.time, Some((848, 1707)), "the locked marker stays");
        assert!(w.marker_pos(848) == 848.0);
        w.set_locked(None);
        // Lag 0 and a marker in the zero-lag lobe (no local maximum near it).
        let mut sel = Selection::default().with_time(0, 2);
        assert!(!w.snap_markers(&mut sel, &s, None));
        assert_eq!(sel.time, Some((0, 2)));
        // Halfway between two frame peaks, out of reach of both (±12 px of the view): the
        // marker goes to a local maximum near it, never to a frame peak.
        let mut sel = Selection::default().with_time(0, 1280);
        w.snap_markers(&mut sel, &s, None);
        let b = sel.time.unwrap().1;
        assert!(
            b.abs_diff(1280) <= w.snap_half() && b.abs_diff(853) > 100,
            "{b}"
        );
        let mut none = Selection::default();
        assert!(!w.snap_markers(&mut none, &s, None));
        assert_eq!(none.time, None);
        // Both markers aiming at the same peak: the second stays.
        let mut sel = Selection::default().with_time(850, 856);
        w.snap_markers(&mut sel, &s, None);
        let (a, b) = sel.time.unwrap();
        assert!(a != b && (a == 853 || b == 853), "{a} {b}");
        // Not in a WF window without a CCF.
        let sig = Signal::new(u23_periodic(), 8000.0, "x");
        let mut wf = WaveView::new(2, &sig, WaveMode::Signal);
        let mut sel = Selection::default().with_time(100, 900);
        assert!(!wf.snap_available());
        assert!(!wf.snap_markers(&mut sel, &sig, None));
        assert_eq!(sel.time, Some((100, 900)));
    }

    /// Shift while releasing a marker drag snaps that marker (only it); without Shift the
    /// marker stays where it was dropped.
    #[test]
    fn u23_shift_release_snaps_the_dragged_marker() {
        let (mut w, s, mut h) = u23_acf_window();
        let mut sel = Selection::default().with_time(0, 2000);
        settle(&mut h, &mut w, &mut sel, &s);
        let r = w.last_canvas;
        let v = w.view.unwrap();
        let x_at = |i: f64| r.left() + ((i - v.x0) / v.spp) as f32;
        let top = r.top() + 4.0;
        for shift in [false, true] {
            sel = Selection::default().with_time(0, 2000);
            w.refined.clear();
            let (p0, p1) = (Pos2::new(x_at(2000.0), top), Pos2::new(x_at(1712.0), top));
            let mods = if shift {
                egui::Modifiers::SHIFT
            } else {
                egui::Modifiers::NONE
            };
            let btn = |pos, pressed, modifiers| egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            };
            let mut f = |ui: &mut egui::Ui| {
                let _ = w.ui(ui, &mut sel, &s);
            };
            h.frame(vec![egui::Event::PointerMoved(p0)], &mut f);
            h.frame(vec![btn(p0, true, egui::Modifiers::NONE)], &mut f);
            for k in 1..=6 {
                let q = p0 + (p1 - p0) * (k as f32 / 6.0);
                h.frame(vec![egui::Event::PointerMoved(q)], &mut f);
            }
            h.frame(vec![btn(p1, false, mods)], &mut f);
            h.frame(Vec::new(), &mut f);
            let (a, b) = sel.time.unwrap();
            assert_eq!(a, 0, "lag 0 stays");
            if shift {
                assert_eq!(b, 1707, "snapped to the second period's peak");
                let lag = w.marker_dt(&sel).unwrap() * 8000.0;
                assert!((lag - 2.0 * U23_P).abs() < 0.02, "{lag}");
            } else {
                assert!(b.abs_diff(1712) <= 6 && b != 1707, "dropped at {b}");
                assert!(!w.has_refined(&sel));
            }
        }
    }

    /// Peak on a CCF overlay in WF: both markers go to the CCF peaks (the fragment's own
    /// position and the next frame), the refined Δt is one period; VMW opened from the
    /// window takes it as TS (and `As time` too); the refinement rides a U-13 pan and is
    /// saved with the session.
    #[test]
    fn u23_ccf_peak_feeds_vmw_and_sessions() {
        let x = u23_periodic();
        let s = Signal::new(x.clone(), 8000.0, "x");
        let frag = (4000, 4400);
        let vals = sa_dsp::correlate::ccf(&x, frag, &sa_dsp::no_progress).unwrap();
        let pyr = Pyramid::build(vals.len(), |i| vals[i]);
        let mut w = WaveView::new(1, &s, WaveMode::Signal);
        w.ccf = Some(CcfOverlay {
            values: vals.into(),
            pyr: Arc::new(pyr),
            frag,
        });
        let mut h = crate::ui_kit::harness::Harness::new();
        let mut sel = Selection::default().with_time(3995, 4860);
        settle(&mut h, &mut w, &mut sel, &s);
        assert!(w.snap_available());
        assert!(w.snap_markers(&mut sel, &s, None));
        let (a, b) = sel.time.unwrap();
        assert_eq!(a, 4000, "the fragment's own peak");
        assert_eq!(b, 4853);
        let dt = w.marker_dt(&sel).unwrap();
        assert!((dt * 8000.0 - U23_P).abs() < 0.02, "{}", dt * 8000.0);
        // VMW: TS = the refined Δt.
        w.open_vmw(&s, &sel);
        assert!((w.vmw_mut().unwrap().period() - dt).abs() < 1e-12);
        // Session: the refinement is saved and restored.
        let st = w.session_state();
        assert_eq!(st.refined.len(), 2, "both markers on CCF peaks");
        let mut w2 = WaveView::new(2, &s, WaveMode::Signal);
        w2.restore_session(&st, &s, &sel);
        assert!((w2.marker_dt(&sel).unwrap() - dt).abs() < 1e-15);
        // A U-13 pan moves both markers by the same samples: the refinement rides along.
        w.vmw_mode = false;
        w.panned = 120.0;
        w.follow_markers(&h.ctx, &mut sel);
        assert_eq!(sel.time, Some((4120, 4973)));
        assert!((w.marker_dt(&sel).unwrap() - dt).abs() < 1e-15);
        // One-sided pan (the left marker locked): the moved marker drops its refinement, the
        // locked one keeps its own.
        let off_left = w.marker_pos(4120) - 4120.0;
        w.set_locked(Some(4120));
        w.panned = 50.0;
        w.follow_markers(&h.ctx, &mut sel);
        assert_eq!(sel.time, Some((4120, 5023)));
        assert_eq!(w.marker_pos(5023), 5023.0, "moved marker: no refinement");
        assert_eq!(
            w.marker_pos(4120) - 4120.0,
            off_left,
            "locked marker keeps it"
        );
        w.set_locked(None);
        // A replaced CCF overlay (or a cleared one) drops the refinements.
        let mut sel = Selection::default().with_time(3995, 4860);
        assert!(w.snap_markers(&mut sel, &s, None));
        assert!(w.has_refined(&sel));
        let vals2 = sa_dsp::correlate::ccf(&x, (8000, 8400), &sa_dsp::no_progress).unwrap();
        let pyr2 = Pyramid::build(vals2.len(), |i| vals2[i]);
        w.ccf = Some(CcfOverlay {
            values: vals2.into(),
            pyr: Arc::new(pyr2),
            frag: (8000, 8400),
        });
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.frame(Vec::new(), &mut f);
        assert!(!w.has_refined(&sel), "new CCF: refinements dropped");
        assert_eq!(sel.time, Some((4000, 4853)));
        assert_eq!(w.marker_dt(&sel), Some(853.0 / 8000.0));
        assert!(w.snap_markers(&mut sel, &s, None));
        assert!(w.has_refined(&sel));
        w.ccf = None;
        w.open_vmw(&s, &sel);
        assert!(!w.has_refined(&sel), "cleared CCF: refinements dropped");
    }

    /// The `Peak` button in the lower toolbar: enabled in the ACF window, a click snaps.
    #[test]
    fn u23_peak_button() {
        let (mut w, s, mut h) = u23_acf_window();
        crate::tour::set_active(&h.ctx, true);
        let mut sel = Selection::default().with_time(0, 849);
        settle(&mut h, &mut w, &mut sel, &s);
        let b = crate::tour::find_anchor(&h.ctx, "tool:Peak", None).expect("Peak button");
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui, &mut sel, &s);
        };
        h.click(b.center(), PointerButton::Primary, &mut f);
        h.frame(Vec::new(), &mut f);
        assert_eq!(sel.time, Some((0, 853)));
        assert!(w.has_refined(&sel));
    }

    #[test]
    fn u23_lag_text_fine() {
        assert_eq!(lag_text_fine(0.106_666_9, 8000.0), "106.6669 ms");
        assert_eq!(lag_text_fine(0.001, 48_000.0), "1.00000 ms");
        assert_eq!(lag_text_fine(0.001, 0.0), "1.0000 ms");
        assert_eq!(lag_text_fine(12.5, 8000.0), "12.5 s");
    }

    // ---- U-24 (GitHub issues #17, #18): RRC and the LPF / RRC switch ----

    /// The switch: LPF by default; `<==` / a caption click switch to RRC (`==>`, ▶RRC with Br
    /// and α), again back to LPF; the back icon sets the back flag; filter type, Br and α are
    /// saved; an older session (no such fields) loads as LPF with the RRC's Br = the LPF value.
    #[test]
    fn u24_filter_switch_run_button_back_and_sessions() {
        let s = Signal::new(vec![0.0f32; 16_000].into(), 8000.0, "t");
        let mut w = WaveView::new(1, &s, WaveMode::Signal);
        let mut p = SignalParams::default();
        p.set_baud_rate(Some(1200.0), sa_core::ParamSource::Adp);
        let mut sh = Shared::default();
        sh.set_br(1200.0);
        w.set_doc_params(&p, &sh);
        assert_eq!(w.filter(), WfFilter::Lpf);
        assert_eq!(w.run_label(), "▶LPF");
        assert_eq!(w.filter_op().kind, OpKind::Lowpass);
        assert_eq!(w.filter_op().params.cutoff_hz, Some(1200.0));
        let mut h = crate::ui_kit::harness::Harness::new();
        crate::tour::set_active(&h.ctx, true);
        let mut sel = Selection::default().with_time(1000, 3000);
        settle(&mut h, &mut w, &mut sel, &s);
        let click = |h: &mut crate::ui_kit::harness::Harness,
                     w: &mut WaveView,
                     sel: &mut Selection,
                     name: &str| {
            let b = crate::tour::find_anchor(&h.ctx, name, None).expect(name);
            let mut f = |ui: &mut egui::Ui| {
                let _ = w.ui(ui, sel, &s);
            };
            h.click(b.center(), PointerButton::Primary, &mut f);
            h.frame(Vec::new(), &mut f);
            h.frame(Vec::new(), &mut f);
        };
        click(&mut h, &mut w, &mut sel, "tool:filter switch");
        assert_eq!(w.filter(), WfFilter::Rrc, "<== switches to RRC");
        assert_eq!(w.run_label(), "▶RRC");
        let op = w.filter_op();
        assert_eq!(op.kind, OpKind::Rrc);
        assert_eq!((op.params.br, op.params.rrc), (Some(1200.0), Some(0.5)));
        assert!(op.check(&s, &sel).is_ok());
        assert!(
            crate::tour::find_anchor(&h.ctx, "tool:▶RRC", None).is_some(),
            "the run button reads ▶RRC"
        );
        // A caption click selects that filter; on the active one it changes nothing.
        click(&mut h, &mut w, &mut sel, "tool:RRC");
        assert_eq!(w.filter(), WfFilter::Rrc, "the active caption: no change");
        click(&mut h, &mut w, &mut sel, "tool:LPF");
        assert_eq!(w.filter(), WfFilter::Lpf, "a caption click selects LPF");
        click(&mut h, &mut w, &mut sel, "tool:LPF");
        assert_eq!(w.filter(), WfFilter::Lpf, "the active caption: no change");
        click(&mut h, &mut w, &mut sel, "tool:RRC");
        assert_eq!(w.filter(), WfFilter::Rrc, "a caption click selects RRC");
        // The arrow toggles both ways.
        click(&mut h, &mut w, &mut sel, "tool:filter switch");
        assert_eq!(w.filter(), WfFilter::Lpf, "==> back to LPF");
        click(&mut h, &mut w, &mut sel, "tool:filter switch");
        assert_eq!(w.filter(), WfFilter::Rrc);
        // The back icon (the old `<==`).
        assert!(!w.take_back());
        click(&mut h, &mut w, &mut sel, "icon:Back");
        assert!(w.take_back(), "back icon pressed");
        assert!(!w.take_back(), "taken once");
        // Sessions.
        w.rrc_alpha = 0.35;
        w.rrc_br = 2400.0;
        let st = w.session_state();
        let json = serde_json::to_value(&st).unwrap();
        assert_eq!(json["filter"], "rrc");
        let back: WaveState = serde_json::from_value(json.clone()).unwrap();
        let mut w2 = WaveView::new(2, &s, WaveMode::Signal);
        w2.restore_session(&back, &s, &sel);
        assert_eq!(w2.filter(), WfFilter::Rrc);
        let op = w2.filter_op();
        assert_eq!((op.params.br, op.params.rrc), (Some(2400.0), Some(0.35)));
        // An older session: no filter / rrc_br / refined keys.
        let mut old = json;
        for k in ["filter", "rrc_br", "refined"] {
            old.as_object_mut().unwrap().remove(k);
        }
        let old: WaveState = serde_json::from_value(old).unwrap();
        let mut w3 = WaveView::new(3, &s, WaveMode::Signal);
        w3.restore_session(&old, &s, &sel);
        assert_eq!(w3.filter(), WfFilter::Lpf);
        assert_eq!(w3.rrc_br, 1200.0, "the RRC's Br from the LPF value");
    }
}
