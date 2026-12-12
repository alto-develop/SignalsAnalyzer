//! OFDM window (M6, O-1…O-36), opened from the sonogram on the V × H selection.
//!
//! Tabs:
//! * **Find CT** — MinBr/MaxBr (or LS in samples), Symbols (red below 40), Find CT / Stop; the
//!   results table (sortable by Am or K; double-click opens the channel analysis); the
//!   triangle map (auto-scaled, only the positive part drawn, yellow LU marker on the rising
//!   side — click / drag to move it, ←/→ keys step it); stepping by counts and by symbols,
//!   the Symbols slider and the stability readout (O-5); the review monitor (1024 samples
//!   with a start slider, the CP of every symbol shaded, O-6).
//! * **ADP** — block size, iterations; Br, channels, offset, LU/LG/LS, Shift, K (O-10, O-11);
//!   Set Params (Br, Shift, LU/LG into the document), Shift to the optimal position (new
//!   document), Use virtual shift.
//! * **Calculator K** — List of K with the Magic K matches highlighted, the reference table,
//!   the Shift/Br/K calculator, Resample to Fd = LS·Br (new document, Find CT + ADP repeated
//!   there, Br before/after compared) (O-20…O-23).
//! * **Channels** — FFT spectrum of the current symbol with the channel strip (click: channel,
//!   double-click: lowest channel), constellation of the channel (absolute / relative, Each /
//!   Start+), virtual shift, Sync to pilot, Auto (pilots or service symbols), modulation per
//!   channel and model
//!   A/B/C, channels × symbols matrix (O-30…O-36).
//!
//! All heavy work runs in background jobs; the triangle map / stability / spectra /
//! constellations are cached by the generation of the result they come from.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, ColorImage, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Vec2,
};
use egui_plot::{Line, Plot, PlotPoints, VLine};
use sa_analysis::OpError;
use sa_analysis::ofdm::channels::{ChannelMod, MatrixKind, symbol_spectrum};
use sa_analysis::ofdm::ct::{Stability, stability};
use sa_analysis::ofdm::{
    self, ChannelAnalysis, ChannelParams, CtCandidate, CtParams, CtResult, KList, KListParams,
    OfdmAdpParams, OfdmAdpResult, Prepared, TriangleMap, kcalc,
};
use sa_core::{Complex32, DocId, Selection, Signal};
use sa_jobs::{JobHandle, JobOutcome};

use crate::plot_cursor::{PlotDrag, PlotHit};
use crate::plot_util::{HZ_DEC, Wheel, clamp_range, fmt_freq, fmt_hz, nav_range};

const YELLOW: Color32 = Color32::from_rgb(250, 210, 50);
const GREEN: Color32 = Color32::from_rgb(90, 220, 110);
const RED: Color32 = Color32::from_rgb(240, 80, 70);
const AMBER: Color32 = Color32::from_rgb(255, 170, 40);
const CYAN: Color32 = Color32::from_rgb(110, 210, 255);
/// Samples of the review monitor (O-6).
pub const REVIEW_LEN: usize = 1024;
/// Most matrix columns drawn (symbols are decimated beyond).
const MATRIX_COLS: usize = 1200;

/// Actions for the app.
#[derive(Debug, Clone, PartialEq)]
pub enum OfdmAction {
    /// Write the ADP results into the document's parameters (G-5).
    SetParams {
        br: f64,
        shift: f64,
        info: sa_core::OfdmInfo,
        carrier: f64,
    },
    /// Shift the document by `hz` (new document) and open an OFDM window on it.
    Shift { hz: f64, br_before: f64 },
    /// Resample the document to `sr` (new document) and repeat the analysis there; ADP then
    /// assumes `assume_k` (a Magic K row) for its fine frequency stage.
    Resample {
        sr: f64,
        br_before: f64,
        assume_k: Option<(u64, u64)>,
    },
}

/// Tabs of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Tab {
    FindCt,
    Adp,
    CalcK,
    Channels,
}

/// What to run automatically once the previous step finished (screenshot mode, follow-up
/// windows after Resample / Shift).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Auto {
    None,
    FindCt,
    Adp,
    Channels,
}

type Job<T> = Option<JobHandle<Result<T, String>>>;

/// Key of the constellation cache: channel generation, bin, relative, Each, Start+, symbol
/// range.
type PtsKey = (u64, i64, bool, usize, usize, (usize, usize));

/// Key of the triangle map cache.
type TriKey = (u64, usize, usize, u64, usize, usize);

/// Session state of an OFDM window (E-5): the tab, the parameters of every stage and the
/// selected (LU, LG) candidate; Find CT / ADP / Channels results are recomputed on demand.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OfdmState {
    sel: Selection,
    tab: Tab,
    ct: CtParams,
    ls_in_samples: bool,
    sort_by_k: bool,
    cand: Option<CtCandidate>,
    tri_start: usize,
    tri_symbols: usize,
    step: usize,
    marker: Option<f64>,
    const_all: bool,
    const_span: usize,
    review_start: usize,
    adp_block: usize,
    adp_iterations: usize,
    br_before: Option<f64>,
    assume_k: Option<(u64, u64)>,
    k_br: f64,
    k_shift: f64,
    k_tol: f64,
    k_by_k: bool,
    calc_shift: f64,
    calc_br: f64,
    calc_k: f64,
    calc_use_k: bool,
    calc_n: usize,
    chp: Option<ChannelParams>,
    cur_symbol: usize,
    sel_bin: Option<i64>,
    relative: bool,
    each: usize,
    start_plus: usize,
    /// 0 amplitude, 1 phase, 2 relative phase.
    matrix: u8,
}

/// An OFDM window.
pub struct OfdmWin {
    pub id: u64,
    pub doc: DocId,
    pub title: String,
    pub open: bool,
    signal: Signal,
    sel: Selection,
    pub tab: Tab,
    auto: Auto,
    prep: Option<Arc<Prepared>>,
    prep_gen: u64,
    prep_job: Job<Arc<Prepared>>,
    error: Option<String>,
    status: Option<String>,
    // Find CT.
    pub ct: CtParams,
    ls_in_samples: bool,
    ct_job: Job<CtResult>,
    ct_result: Option<CtResult>,
    ct_elapsed: Option<f64>,
    ct_started: Option<std::time::Instant>,
    sort_by_k: bool,
    /// The candidate of the triangle map / ADP / channels.
    pub cand: Option<CtCandidate>,
    tri_start: usize,
    tri_symbols: usize,
    step: usize,
    /// LU marker: FFT start within the symbol, samples from `tri_start` (mod LS).
    marker: Option<f64>,
    tri_cache: Option<TriValue>,
    /// Background job of the triangle map (one at a time; a job of an outdated key is
    /// cancelled and the current key starts when it ends).
    tri_job: Job<TriValue>,
    /// Key of the running triangle job.
    tri_job_key: Option<TriKey>,
    /// Exact LS of the candidate for the stability (ADP refinement), computed once per key.
    exact_ls: Option<ExactLs>,
    /// Start sample of the Find CT search that produced `ct_result` (candidate apexes are
    /// relative to it).
    ct_start: usize,
    /// Set the LU marker from the next triangle map (candidate without a known apex).
    marker_from_tri: bool,
    /// Candidate `(LU, LS)` the running / last ADP was started for (a result for another
    /// candidate is stale).
    adp_for: Option<(usize, usize)>,
    /// LU / LG from the document's parameters, applied once the signal is prepared.
    prefill: Option<sa_core::OfdmInfo>,
    /// Triangle map scale, samples per pixel (`None` = auto).
    tri_spp: Option<f32>,
    /// Triangle map pan, samples from the apex-centred view (the map is circular, U-10).
    tri_pan: f64,
    /// (prep, LU, LG, LS) of the triangle `tri_pan` belongs to: a new triangle of another
    /// symbol starts centred on its apex again (stepping the start keeps the pan, O-5).
    tri_shape: Option<(u64, usize, usize, u64)>,
    /// The review plot's full-view button was pressed (U-3).
    review_full: bool,
    /// Buffers of the review plot's sinc reconstruction (U-9).
    review_sinc: crate::plot_util::SincScratch,
    /// Constellation of all symbols (otherwise `const_span` symbols around the current one).
    const_all: bool,
    const_span: usize,
    review_start: usize,
    // ADP.
    adp_block: usize,
    adp_iterations: usize,
    adp_job: Job<OfdmAdpResult>,
    pub adp: Option<OfdmAdpResult>,
    /// Br of the parent document's analysis (follow-up windows after Resample / Shift).
    pub br_before: Option<f64>,
    /// K assumed by ADP's fine stage (a Magic K row picked, or typed); `None` by default.
    pub assume_k: Option<(u64, u64)>,
    /// Text of the "Assume K" field.
    assume_k_text: String,
    // Calculator K.
    k_br: f64,
    k_shift: f64,
    k_tol: f64,
    k_list: Option<KList>,
    k_by_k: bool,
    k_selected: Option<usize>,
    /// Run List of K when ADP finishes.
    k_auto: bool,
    /// Apply Auto (pilots / service symbols) once to the next channel result (screenshot mode).
    auto_correct_once: bool,
    /// Start the channel analysis from the triangle (LU marker) once the map of the current
    /// key is ready (screenshot mode, as a double-click on the candidate).
    ch_from_tri: bool,
    calc_shift: f64,
    calc_br: f64,
    calc_k: f64,
    calc_use_k: bool,
    calc_n: usize,
    // Channels.
    pub chp: Option<ChannelParams>,
    ch_job: Job<Arc<ChannelAnalysis>>,
    ch: Option<Arc<ChannelAnalysis>>,
    ch_gen: u64,
    cur_symbol: usize,
    sel_bin: Option<i64>,
    relative: bool,
    each: usize,
    start_plus: usize,
    matrix_kind: MatrixKind,
    spec_cache: Option<((u64, usize), Vec<f32>)>,
    pts_cache: Option<(PtsKey, Arc<[Complex32]>)>,
    pts_tex: Option<(PtsKey, TextureHandle)>,
    matrix_tex: Option<((u64, u8), TextureHandle)>,
    /// Visible channel range of the spectrum and the matrix in bin coordinates (bin `b` spans
    /// `b ± 0.5`); `None` = all channels (U-11).
    ch_view: Option<(f64, f64)>,
    /// Screen rectangles of the last Channels tab frame (pointer tests, U-11).
    ch_rects: ChRects,
    /// Session restore: the candidate to select once the signal is prepared.
    restore_cand: Option<CtCandidate>,
}

impl std::fmt::Debug for OfdmWin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OfdmWin")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Status line of a Sync to pilot / Auto correction, with its warning (an assumption the
/// data do not settle).
fn sync_status(what: &str, s: &sa_analysis::ofdm::channels::PilotSync) -> String {
    let mut t = format!("{what}: {:+.4} Hz, LS {:.4}", s.residual_hz, s.ls);
    if let Some(w) = &s.warning {
        t.push_str(&format!(" — {w}"));
    }
    t
}

/// Map an analysis result to the job value (cancellation → job cancelled).
fn job_value<T>(r: Result<T, OpError>) -> Result<Result<T, String>, sa_jobs::Cancelled> {
    match r {
        Ok(v) => Ok(Ok(v)),
        Err(OpError::Cancelled) => Err(sa_jobs::Cancelled),
        Err(OpError::Invalid(m)) => Ok(Err(m)),
    }
}

/// State of a job after polling.
enum Taken<T> {
    /// Finished with a result or an error (failure / panic).
    Done(Result<T, String>),
    /// Stopped by the user.
    Cancelled,
    /// Running, or no job.
    Pending,
}

/// Take a finished job's outcome.
fn take<T>(job: &mut Job<T>) -> Taken<T> {
    let Some(o) = job.as_mut().and_then(|j| j.take_result()) else {
        return Taken::Pending;
    };
    *job = None;
    match o {
        JobOutcome::Done(r) => Taken::Done(r),
        JobOutcome::Panicked(m) => Taken::Done(Err(format!("internal error: {m}"))),
        JobOutcome::Cancelled => Taken::Cancelled,
    }
}

/// Largest `symbols × LS` of the triangle map / stability (samples per evaluation).
const MAX_TRI_SAMPLES: usize = 4_000_000;

/// Triangle map and stability of a key (computed in a job).
type TriValue = (
    TriKey,
    Option<TriangleMap>,
    Option<Stability>,
    Option<ExactLs>,
);

/// Key of the exact-LS cache: preparation generation, LU, LG, the starting LS (`ls_frac`).
type ExactKey = (u64, usize, usize, u64);
/// Exact LS of a candidate from the ADP Br refinement (`None`: ADP gave none).
type ExactLs = (ExactKey, Option<f64>);

fn running<T>(job: &Job<T>) -> Option<f32> {
    job.as_ref().map(|j| j.progress())
}

impl OfdmWin {
    /// New window on the V × H selection of `signal`; prepares the analytic signal.
    pub fn new(id: u64, doc: DocId, title: &str, signal: Signal, sel: Selection) -> OfdmWin {
        let mut w = OfdmWin {
            id,
            doc,
            title: format!("OFDM: {title}"),
            open: true,
            signal,
            sel,
            tab: Tab::FindCt,
            auto: Auto::None,
            prep: None,
            prep_gen: 0,
            prep_job: None,
            error: None,
            status: None,
            ct: CtParams::default(),
            ls_in_samples: false,
            ct_job: None,
            ct_result: None,
            ct_elapsed: None,
            ct_started: None,
            sort_by_k: false,
            cand: None,
            tri_start: 0,
            tri_symbols: ofdm::DEFAULT_SYMBOLS,
            step: 1,
            marker: None,
            tri_cache: None,
            tri_job_key: None,
            exact_ls: None,
            tri_job: None,
            ct_start: 0,
            marker_from_tri: false,
            adp_for: None,
            prefill: None,
            tri_spp: None,
            tri_pan: 0.0,
            tri_shape: None,
            review_full: false,
            review_sinc: crate::plot_util::SincScratch::default(),
            const_all: false,
            const_span: 200,
            review_start: 0,
            adp_block: 25,
            adp_iterations: 3,
            adp_job: None,
            adp: None,
            br_before: None,
            assume_k: None,
            assume_k_text: String::new(),
            k_br: 0.0,
            k_shift: 0.0,
            k_tol: 0.003,
            k_list: None,
            k_by_k: false,
            k_selected: None,
            k_auto: false,
            auto_correct_once: false,
            ch_from_tri: false,
            calc_shift: 0.0,
            calc_br: 0.0,
            calc_k: 0.25,
            calc_use_k: false,
            calc_n: 16,
            chp: None,
            ch_job: None,
            ch: None,
            ch_gen: 0,
            cur_symbol: 0,
            sel_bin: None,
            relative: false,
            each: 1,
            start_plus: 0,
            matrix_kind: MatrixKind::Amplitude,
            spec_cache: None,
            pts_cache: None,
            pts_tex: None,
            matrix_tex: None,
            ch_view: None,
            ch_rects: ChRects::default(),
            restore_cand: None,
        };
        w.start_prepare();
        w
    }

    /// Settings a session stores ([`OfdmState`]).
    pub fn session_state(&self) -> OfdmState {
        OfdmState {
            sel: self.sel,
            tab: self.tab,
            ct: self.ct,
            ls_in_samples: self.ls_in_samples,
            sort_by_k: self.sort_by_k,
            cand: self.cand.or(self.restore_cand),
            tri_start: self.tri_start,
            tri_symbols: self.tri_symbols,
            step: self.step,
            marker: self.marker,
            const_all: self.const_all,
            const_span: self.const_span,
            review_start: self.review_start,
            adp_block: self.adp_block,
            adp_iterations: self.adp_iterations,
            br_before: self.br_before,
            assume_k: self.assume_k,
            k_br: self.k_br,
            k_shift: self.k_shift,
            k_tol: self.k_tol,
            k_by_k: self.k_by_k,
            calc_shift: self.calc_shift,
            calc_br: self.calc_br,
            calc_k: self.calc_k,
            calc_use_k: self.calc_use_k,
            calc_n: self.calc_n,
            chp: self.chp,
            cur_symbol: self.cur_symbol,
            sel_bin: self.sel_bin,
            relative: self.relative,
            each: self.each,
            start_plus: self.start_plus,
            matrix: match self.matrix_kind {
                MatrixKind::Amplitude => 0,
                MatrixKind::Phase => 1,
                MatrixKind::RelPhase => 2,
            },
        }
    }

    /// Restore [`OfdmWin::session_state`]. The candidate is selected once the signal is
    /// prepared; the analyses run again when asked for.
    pub fn restore_session(&mut self, st: &OfdmState) {
        let sel_changed = st.sel != self.sel;
        self.sel = st.sel;
        self.tab = st.tab;
        self.ct = st.ct;
        self.ls_in_samples = st.ls_in_samples;
        self.sort_by_k = st.sort_by_k;
        self.tri_start = st.tri_start;
        self.tri_symbols = st.tri_symbols.max(1);
        self.step = st.step.max(1);
        self.const_all = st.const_all;
        self.const_span = st.const_span.max(1);
        self.review_start = st.review_start;
        self.adp_block = st.adp_block.max(1);
        self.adp_iterations = st.adp_iterations.max(1);
        self.br_before = st.br_before;
        self.set_assume_k(st.assume_k);
        self.k_br = st.k_br;
        self.k_shift = st.k_shift;
        self.k_tol = st.k_tol;
        self.k_by_k = st.k_by_k;
        self.calc_shift = st.calc_shift;
        self.calc_br = st.calc_br;
        self.calc_k = st.calc_k;
        self.calc_use_k = st.calc_use_k;
        self.calc_n = st.calc_n.max(1);
        self.chp = st.chp;
        self.cur_symbol = st.cur_symbol;
        self.sel_bin = st.sel_bin;
        self.relative = st.relative;
        self.each = st.each.max(1);
        self.start_plus = st.start_plus;
        self.matrix_kind = match st.matrix {
            1 => MatrixKind::Phase,
            2 => MatrixKind::RelPhase,
            _ => MatrixKind::Amplitude,
        };
        if sel_changed {
            self.prep = None;
            self.cand = None;
            self.start_prepare();
        }
        self.restore_cand = st.cand;
        self.apply_prefill();
        if self.cand.is_some()
            && let Some(m) = st.marker
        {
            self.marker = Some(m);
        }
    }

    /// Run the chain up to `a` automatically.
    /// Set (or clear) the K assumed by the next ADP, and its text field.
    pub fn set_assume_k(&mut self, k: Option<(u64, u64)>) {
        self.assume_k = k;
        self.assume_k_text = k.map_or(String::new(), |(n, d)| format!("{n}/{d}"));
    }

    pub fn set_auto(&mut self, a: Auto) {
        self.auto = a;
        if self.prep.is_some() && a >= Auto::FindCt && self.ct_result.is_none() {
            self.start_find_ct();
        }
    }

    /// No job running and nothing pending.
    pub fn is_settled(&mut self) -> bool {
        self.poll();
        self.prep_job.is_none()
            && self.ct_job.is_none()
            && self.adp_job.is_none()
            && self.ch_job.is_none()
            && self.tri_job.is_none()
            && !(self.ch_from_tri && self.cand.is_some() && self.error.is_none())
            && !(self.auto >= Auto::FindCt && self.ct_result.is_none() && self.error.is_none())
            && !(self.auto >= Auto::Adp && self.adp.is_none() && self.error.is_none())
            && !(self.auto >= Auto::Channels && self.ch.is_none() && self.error.is_none())
    }

    /// Screenshot-mode settings (`--demod KEY=VALUE`).
    pub fn apply_kv(&mut self, k: &str, v: &str) {
        let num = v.parse::<f64>().ok();
        match k {
            "tab" => {
                self.tab = match v {
                    "adp" => Tab::Adp,
                    "k" | "calck" | "calc" => Tab::CalcK,
                    "channels" | "ch" => Tab::Channels,
                    _ => Tab::FindCt,
                }
            }
            "auto" => self.set_auto(match v {
                "findct" | "1" => Auto::FindCt,
                "adp" | "2" => Auto::Adp,
                "channels" | "3" => Auto::Channels,
                _ => Auto::None,
            }),
            "assume_k" => self.set_assume_k(parse_fraction(v)),
            "min_br" => self.ct.min_br = num.unwrap_or(self.ct.min_br),
            "max_br" => self.ct.max_br = num.unwrap_or(self.ct.max_br),
            "symbols" => self.ct.symbols = num.map_or(self.ct.symbols, |n| n as usize),
            "bin" => self.sel_bin = num.map(|b| b as i64),
            "relative" => self.relative = v != "0",
            "each" => self.each = num.map_or(1, |n| (n as usize).max(1)),
            "start_plus" => self.start_plus = num.map_or(0, |n| n as usize),
            "symbol" => self.cur_symbol = num.map_or(0, |n| n as usize),
            "all_symbols" => self.const_all = v != "0",
            "tri_start" => {
                if let Some(n) = num {
                    self.set_tri_start(n.max(0.0) as usize);
                }
            }
            "matrix" => {
                self.matrix_kind = match v {
                    "phase" => MatrixKind::Phase,
                    "rel" | "relphase" => MatrixKind::RelPhase,
                    _ => MatrixKind::Amplitude,
                }
            }
            "autocorrect" => self.auto_correct_once = v != "0",
            "from_triangle" => self.ch_from_tri = v != "0",
            "klist" => {
                if v != "0" {
                    self.k_auto = true;
                }
            }
            _ => eprintln!("unknown OFDM key '{k}'"),
        }
    }

    fn start_prepare(&mut self) {
        let (s, sel) = (self.signal.clone(), self.sel);
        self.prep_job = Some(sa_jobs::spawn("OFDM: analytic signal", move |ctx| {
            let prog = crate::loader::job_progress(ctx, 1.0);
            job_value(ofdm::prepare(&s, &sel, &prog).map(Arc::new))
        }));
    }

    fn start_find_ct(&mut self) {
        let Some(pr) = self.prep.clone() else {
            return;
        };
        if let Some(j) = &self.ct_job {
            j.cancel();
        }
        let p = self.ct;
        self.error = None;
        self.ct_start = p.start;
        self.ct_started = Some(std::time::Instant::now());
        self.ct_job = Some(sa_jobs::spawn("Find CT", move |ctx| {
            let prog = crate::loader::job_progress(ctx, 1.0);
            job_value(ofdm::find_ct(&pr.z, pr.sr, &p, &prog))
        }));
    }

    fn start_adp(&mut self) {
        let (Some(pr), Some(c)) = (self.prep.clone(), self.cand) else {
            return;
        };
        if let Some(j) = &self.adp_job {
            j.cancel();
        }
        let mut p = OfdmAdpParams::new(c.lu, c.lg);
        // The fractional LS of Find CT: ADP's recheck folds `symbols` symbols at it (with many
        // symbols the integer LS smears the triangle at SR ≠ Fd).
        p.ls = Some(c.ls_frac);
        p.block = self.adp_block;
        p.iterations = self.adp_iterations;
        p.symbols = self.ct.symbols;
        p.start = self.tri_start;
        p.band = pr.band;
        p.assumed_k = self.assume_k;
        self.adp_for = Some((c.lu, c.ls));
        self.adp_job = Some(sa_jobs::spawn("OFDM ADP", move |ctx| {
            let prog = crate::loader::job_progress(ctx, 1.0);
            job_value(ofdm::ofdm_adp(&pr.z, pr.sr, pr.real, &p, &prog))
        }));
    }

    fn start_channels(&mut self) {
        let (Some(pr), Some(p)) = (self.prep.clone(), self.chp) else {
            return;
        };
        if let Some(j) = &self.ch_job {
            j.cancel();
        }
        self.ch_job = Some(sa_jobs::spawn("OFDM channels", move |ctx| {
            let prog = crate::loader::job_progress(ctx, 1.0);
            job_value(ofdm::analyze_channels(&pr.z, pr.sr, pr.real, &p, &prog).map(Arc::new))
        }));
    }

    /// The ADP result belongs to the current candidate.
    fn adp_current(&self) -> Option<&OfdmAdpResult> {
        let c = self.cand?;
        self.adp
            .as_ref()
            .filter(|a| a.lu == c.lu && self.adp_for == Some((c.lu, c.ls)))
    }

    /// Channel parameters of the current candidate: ADP timing/offset/fractional LU if ADP
    /// ran on it, otherwise the triangle at the current start (`tri_start + apex`) with the
    /// FFT window starting at the LU marker.
    fn channel_params_from_candidate(&self) -> Option<ChannelParams> {
        let c = self.cand?;
        if let Some(a) = self.adp_current() {
            return Some(ChannelParams::from_adp(
                a,
                self.prep.as_ref().and_then(|pr| pr.band),
            ));
        }
        let tri = self
            .tri_cache
            .as_ref()
            .filter(|(k, _, _, _)| k.1 == c.lu && k.4 == self.tri_start)
            .and_then(|(_, t, _, _)| t.clone());
        let (ls, apex_rel) = match &tri {
            Some(t) => (t.ls, t.apex),
            None => (
                c.ls as f64,
                (self.ct_start as f64 + c.apex - self.tri_start as f64).rem_euclid(c.ls as f64),
            ),
        };
        let mut p = ChannelParams::new(c.lu, c.lg, ls, self.tri_start as f64 + apex_rel);
        p.band = self.prep.as_ref().and_then(|pr| pr.band);
        if let Some(m) = self.marker {
            // The marker is the FFT start (relative to tri_start): backoff = apex − marker.
            p.backoff = (apex_rel - m).rem_euclid(ls).min(c.lg as f64);
        }
        Some(p)
    }

    /// Select a candidate (triangle map, ADP, channels follow). Its apex is relative to the
    /// start of the search; the LU marker is relative to `tri_start`.
    pub fn select(&mut self, c: CtCandidate) {
        self.cand = Some(c);
        let ls = c.ls as f64;
        let apex_abs = self.ct_start as f64 + c.apex;
        self.marker =
            Some((apex_abs - self.tri_start as f64 - (c.lg as f64 / 4.0).round()).rem_euclid(ls));
        self.tri_symbols = c.symbols.max(2);
        self.tri_cache = None;
    }

    /// Move the start of the triangle map; the LU marker keeps its absolute position.
    fn set_tri_start(&mut self, new: usize) {
        let ls = self.tri_ls();
        if let Some(m) = self.marker
            && ls > 0.0
        {
            self.marker = Some((m + self.tri_start as f64 - new as f64).rem_euclid(ls));
        }
        self.tri_start = new;
    }

    /// Use the LU / LG stored with the document (`SignalParams.ofdm`) as the first candidate.
    pub fn prefill(&mut self, info: sa_core::OfdmInfo) {
        self.prefill = Some(info);
        self.apply_prefill();
    }

    fn apply_prefill(&mut self) {
        if self.prep.is_some()
            && let Some(c) = self.restore_cand.take()
        {
            let marker = self.marker;
            self.select(c);
            if marker.is_some() {
                self.marker = marker;
            }
            self.prefill = None;
            return;
        }
        let (Some(info), Some(pr)) = (self.prefill, self.prep.as_ref()) else {
            return;
        };
        if self.cand.is_some() || !info.valid_at(pr.sr) {
            return;
        }
        let (lu, lg) = (info.lu as usize, info.lg as usize);
        let ls = lu + lg;
        self.prefill = None;
        self.select(CtCandidate {
            am: 0.0,
            sr: pr.sr,
            lu,
            lg,
            ls,
            br: pr.sr / ls as f64,
            shift: pr.sr / lu as f64,
            k: lg as f64 / lu as f64,
            apex: 0.0,
            phase: 0.0,
            positive: true,
            symbols: self.ct.symbols,
            ls_frac: ls as f64,
        });
        self.marker_from_tri = true;
        self.status = Some(format!("LU {lu} / LG {lg} from the document's parameters"));
    }

    fn set_ct_result(&mut self, r: CtResult) {
        self.ct_elapsed = self.ct_started.map(|t| t.elapsed().as_secs_f64());
        if let Some(c) = r.candidates.first() {
            self.select(*c);
        } else {
            self.cand = None;
            self.auto = Auto::None;
            self.status = Some("No triangle found".into());
        }
        self.ct_result = Some(r);
        if self.auto >= Auto::Adp && self.cand.is_some() {
            self.start_adp();
        }
    }

    fn set_adp(&mut self, r: OfdmAdpResult) {
        self.k_br = r.br;
        self.k_shift = r.shift;
        self.calc_shift = r.shift;
        self.calc_br = r.br;
        self.calc_n = r.channels.max(2);
        let p = ChannelParams::from_adp(&r, self.prep.as_ref().and_then(|pr| pr.band));
        self.chp = Some(p);
        if self.cand.is_some_and(|c| c.lu == r.lu) {
            // LU marker on the rising side of the exact triangle.
            let m = r.timing - self.tri_start as f64 - (r.lg as f64 / 4.0).round();
            self.marker = Some(m.rem_euclid(r.ls));
            self.tri_cache = None;
        }
        self.adp = Some(r);
        if self.k_auto {
            self.run_k_list();
        }
        if self.auto >= Auto::Channels {
            self.start_channels();
        }
    }

    fn set_channels(&mut self, a: ChannelAnalysis) {
        self.ch_gen += 1;
        if self.sel_bin.is_none_or(|b| !a.channel_bins.contains(&b)) {
            self.sel_bin = a
                .channel_bins
                .get(a.channel_bins.len() / 3)
                .copied()
                .or(a.channel_bins.first().copied());
        }
        self.cur_symbol = self.cur_symbol.min(a.nsym.saturating_sub(1));
        let fix = if self.auto_correct_once {
            self.auto_correct_once = false;
            a.auto_correct()
        } else {
            None
        };
        if let Some(s) = &fix {
            let mut q = a.params;
            q.offset_hz = s.offset_hz;
            q.ls = s.ls;
            q.rotation = s.rotation;
            self.chp = Some(q);
            self.status = Some(sync_status("Auto", s));
        }
        // The channel view (U-11) survives a new result over the same bins (the selection is
        // kept visible); another bin range (Find CT, another LU) shows all channels.
        let same_axis = self
            .ch
            .as_ref()
            .is_some_and(|o| spectrum_full(o) == spectrum_full(&a));
        if !same_axis {
            self.ch_view = None;
        }
        if let (Some(b), Some(v)) = (self.sel_bin, self.ch_view) {
            let full = spectrum_full(&a);
            self.ch_view = Some(keep_visible(clamp_range(v, full, 0.0), full, b));
        }
        self.ch = Some(Arc::new(a));
        self.spec_cache = None;
        self.pts_cache = None;
        if fix.is_some() {
            self.start_channels();
        }
    }

    /// No channel result (failed run): the caches go too.
    fn clear_channels(&mut self) {
        self.ch = None;
        self.ch_view = None;
        self.ch_gen += 1;
        self.spec_cache = None;
        self.pts_cache = None;
    }

    fn poll(&mut self) {
        match take(&mut self.prep_job) {
            Taken::Done(Ok(p)) => {
                self.review_start = 0;
                self.prep = Some(p);
                self.prep_gen += 1;
                self.tri_cache = None;
                self.apply_prefill();
                if self.auto >= Auto::FindCt {
                    self.start_find_ct();
                }
            }
            Taken::Done(Err(e)) => {
                self.error = Some(e);
                self.auto = Auto::None;
            }
            Taken::Cancelled => self.auto = Auto::None,
            Taken::Pending => {}
        }
        match take(&mut self.ct_job) {
            Taken::Done(Ok(r)) => self.set_ct_result(r),
            Taken::Done(Err(e)) => {
                self.error = Some(e);
                self.ct_result = None;
                self.cand = None;
                self.tri_cache = None;
                self.auto = Auto::None;
            }
            Taken::Cancelled => self.auto = Auto::None,
            Taken::Pending => {}
        }
        match take(&mut self.adp_job) {
            Taken::Done(Ok(r)) => {
                // A result for a candidate that is no longer selected is stale.
                if self
                    .cand
                    .is_some_and(|c| self.adp_for == Some((c.lu, c.ls)) && c.lu == r.lu)
                {
                    self.set_adp(r);
                } else {
                    self.status = Some("ADP result of another candidate ignored".into());
                }
            }
            Taken::Done(Err(e)) => {
                self.error = Some(e);
                self.adp = None;
                self.auto = Auto::None;
            }
            Taken::Cancelled => self.auto = Auto::None,
            Taken::Pending => {}
        }
        match take(&mut self.ch_job) {
            Taken::Done(Ok(a)) => self.set_channels(Arc::unwrap_or_clone(a)),
            Taken::Done(Err(e)) => {
                self.error = Some(e);
                self.clear_channels();
                self.auto = Auto::None;
            }
            Taken::Cancelled => self.auto = Auto::None,
            Taken::Pending => {}
        }
        match take(&mut self.tri_job) {
            Taken::Done(Ok(v)) => {
                if self.marker_from_tri
                    && let Some(t) = &v.1
                {
                    self.marker_from_tri = false;
                    self.marker = Some((t.apex - (t.lg as f64 / 4.0).round()).rem_euclid(t.ls));
                }
                if let Some(e) = v.3 {
                    self.exact_ls = Some(e);
                }
                self.tri_job_key = None;
                let shape = (v.0.0, v.0.1, v.0.2, v.0.3);
                if self.tri_shape != Some(shape) {
                    self.tri_shape = Some(shape);
                    self.tri_pan = 0.0;
                }
                self.tri_cache = Some(v);
                if self.ch_from_tri && self.tri_cache.as_ref().map(|c| c.0) == self.tri_key() {
                    self.ch_from_tri = false;
                    self.chp = self.channel_params_from_candidate();
                    self.start_channels();
                }
            }
            Taken::Done(Err(e)) => self.error = Some(e),
            Taken::Cancelled | Taken::Pending => {}
        }
        // The triangle is normally computed when the Find CT tab draws it; the "channels from
        // the triangle" request needs it on any tab.
        if self.ch_from_tri && self.cand.is_some() && self.ct_job.is_none() {
            let _ = self.triangle();
        }
    }

    fn run_k_list(&mut self) {
        let Some(pr) = &self.prep else {
            return;
        };
        match ofdm::k_list(&KListParams {
            sr: pr.sr,
            br: self.k_br,
            shift: (self.k_shift > 0.0).then_some(self.k_shift),
            k: None,
            tolerance: self.k_tol,
        }) {
            Ok(mut l) => {
                if self.k_by_k {
                    kcalc::sort_by_k(&mut l.entries);
                }
                self.k_selected = (!l.entries.is_empty()).then_some(0);
                self.k_list = Some(l);
            }
            Err(e) => {
                self.error = Some(e);
                self.k_list = None;
            }
        }
    }

    /// Draw the window.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> Vec<OfdmAction> {
        self.poll();
        let mut actions = Vec::new();
        ui.horizontal(|ui| {
            for (t, name) in [
                (Tab::FindCt, "Find CT"),
                (Tab::Adp, "ADP"),
                (Tab::CalcK, "Calculator K"),
                (Tab::Channels, "Channels"),
            ] {
                let r = ui.selectable_value(&mut self.tab, t, RichText::new(name).strong());
                if crate::tour::active(ui.ctx()) {
                    crate::tour::anchor(ui, &format!("ofdm:tab:{name}"), r.rect);
                }
            }
            ui.separator();
            if let Some(p) = running(&self.prep_job) {
                ui.add(
                    egui::ProgressBar::new(p)
                        .desired_width(120.0)
                        .text("analytic signal"),
                );
            }
            if let Some(pr) = &self.prep {
                ui.label(
                    RichText::new(format!(
                        "SR {} Hz, {} samples ({:.2} s){}",
                        pr.sr,
                        pr.z.len(),
                        pr.z.len() as f64 / pr.sr,
                        pr.band
                            .map(|(a, b)| {
                                format!(", band {}–{} Hz", fmt_freq(a, HZ_DEC), fmt_freq(b, HZ_DEC))
                            })
                            .unwrap_or_default()
                    ))
                    .weak(),
                );
            }
            if let Some(s) = &self.status {
                ui.label(RichText::new(s).color(GREEN));
            }
        });
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).color(RED));
        }
        ui.separator();
        match self.tab {
            Tab::FindCt => self.find_ct_tab(ui),
            Tab::Adp => self.adp_tab(ui, &mut actions),
            Tab::CalcK => self.calc_tab(ui, &mut actions),
            Tab::Channels => self.channels_tab(ui),
        }
        actions
    }

    // ---------------------------------------------------------------- Find CT

    fn find_ct_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.ls_in_samples, "LS in samples")
                .on_hover_text("Search range as LS min/max in samples instead of MinBr/MaxBr");
            if self.ls_in_samples {
                let sr = self.prep.as_ref().map_or(8000.0, |p| p.sr);
                let (mut a, mut b) = self.ct.ls_range.unwrap_or((
                    (sr / self.ct.max_br) as usize,
                    (sr / self.ct.min_br) as usize,
                ));
                ui.label("LS min");
                ui.add(egui::DragValue::new(&mut a).range(6..=ofdm::MAX_LS));
                ui.label("max");
                ui.add(egui::DragValue::new(&mut b).range(6..=ofdm::MAX_LS))
                    .on_hover_text(format!("LS up to {} samples (O-2)", ofdm::MAX_LS));
                self.ct.ls_range = Some((a, b));
            } else {
                self.ct.ls_range = None;
                ui.label("MinBr");
                precise_value(
                    ui,
                    egui::DragValue::new(&mut self.ct.min_br)
                        .range(0.1..=10000.0)
                        .speed(0.5),
                );
                ui.label("MaxBr");
                precise_value(
                    ui,
                    egui::DragValue::new(&mut self.ct.max_br)
                        .range(0.2..=20000.0)
                        .speed(1.0),
                );
                ui.label("Bd");
            }
            ui.separator();
            let few = self.ct.few_symbols();
            ui.label(if few {
                RichText::new("Symbols").color(RED)
            } else {
                RichText::new("Symbols")
            });
            ui.add(egui::DragValue::new(&mut self.ct.symbols).range(2..=2000))
                .on_hover_text("Symbols summed (40 recommended; fewer is shown in red, O-2)");
            ui.separator();
            if let Some(j) = &self.ct_job {
                if ui.button("Stop").clicked() {
                    j.cancel();
                }
                ui.add(
                    egui::ProgressBar::new(j.progress())
                        .desired_width(140.0)
                        .show_percentage(),
                );
            } else if crate::tour::anchored(
                ui.add_enabled(
                    self.prep.is_some(),
                    egui::Button::new(RichText::new("Find CT").strong()),
                )
                .on_hover_text(
                    "2-D search over (LS, LU) of the CP correlation triangle (O-1); \
                         results sorted by Am",
                ),
                "ofdm:findct",
            ) {
                self.start_find_ct();
            }
            if let (Some(r), Some(t)) = (&self.ct_result, self.ct_elapsed) {
                ui.label(
                    RichText::new(format!(
                        "{} pairs{}, {:.2} s",
                        r.evaluated,
                        if r.exhaustive { "" } else { " (pruned)" },
                        t
                    ))
                    .weak(),
                );
            }
        });
        if let Some(r) = &self.ct_result {
            for w in &r.warnings {
                ui.label(RichText::new(format!("⚠ {w}")).color(YELLOW));
            }
        }
        let h = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(430.0);
                ui.set_height(h);
                self.results_table(ui, h * 0.95);
            });
            ui.separator();
            ui.vertical(|ui| {
                self.triangle_panel(ui, h);
            });
        });
    }

    fn results_table(&mut self, ui: &mut egui::Ui, h: f32) {
        let Some(r) = &self.ct_result else {
            ui.label(RichText::new("Press Find CT").weak());
            return;
        };
        let mut rows: Vec<CtCandidate> = r.candidates.clone();
        if self.sort_by_k {
            rows.sort_by(|a, b| a.k.total_cmp(&b.k));
        }
        let mut clicked: Option<(CtCandidate, bool)> = None;
        let mut sort = None;
        crate::export::csv_button(ui, "find_ct", || sa_analysis::export::ct_table(&rows));
        egui::ScrollArea::vertical()
            .id_salt(("ofdm_results", self.id))
            .max_height(h)
            .show(ui, |ui| {
                egui::Grid::new(("ofdm_grid", self.id))
                    .striped(true)
                    .spacing([10.0, 2.0])
                    .show(ui, |ui| {
                        if ui
                            .selectable_label(!self.sort_by_k, RichText::new("Am").strong())
                            .on_hover_text("Sort by triangle amplitude")
                            .clicked()
                        {
                            sort = Some(false);
                        }
                        for hd in ["SR", "LU", "LG", "LS", "Br", "Shift"] {
                            ui.label(RichText::new(hd).strong());
                        }
                        if ui
                            .selectable_label(self.sort_by_k, RichText::new("K").strong())
                            .on_hover_text("Sort by K = LG/LU")
                            .clicked()
                        {
                            sort = Some(true);
                        }
                        ui.end_row();
                        for c in &rows {
                            let sel = self.cand.is_some_and(|s| s.lu == c.lu && s.ls == c.ls);
                            let resp = ui.selectable_label(sel, format!("{:.3}", c.am));
                            if resp.double_clicked() {
                                clicked = Some((*c, true));
                            } else if resp.clicked() {
                                clicked = Some((*c, false));
                            }
                            let mono = |s: String| RichText::new(s).monospace().size(11.5);
                            ui.label(mono(format!("{}", c.sr)));
                            ui.label(mono(format!("{}", c.lu)));
                            ui.label(mono(format!("{}", c.lg)));
                            ui.label(mono(format!("{}", c.ls)));
                            ui.label(mono(format!("{:.4}", c.br)));
                            ui.label(mono(format!("{:.3}", c.shift)));
                            let (n, d) = ofdm::reduce(c.lg as u64, c.lu as u64);
                            let magic = kcalc::magic_name(c.lg, c.lu);
                            let t = mono(format!("{:.4} ({n}/{d})", c.k));
                            let l = ui.label(if magic.is_some() { t.color(YELLOW) } else { t });
                            if let Some(m) = magic {
                                l.on_hover_text(format!("Magic K: {m}"));
                            }
                            ui.end_row();
                        }
                    });
            });
        if let Some(s) = sort {
            self.sort_by_k = s;
        }
        if let Some((c, double)) = clicked {
            self.select(c);
            if double {
                self.chp = self.channel_params_from_candidate();
                self.tab = Tab::Channels;
                self.start_channels();
            }
        }
    }

    /// [`OfdmWin::tri_ls`] is the exact LS of an ADP result (not Find CT's LS).
    fn tri_ls_is_exact(&self) -> bool {
        matches!((self.cand, &self.adp), (Some(c), Some(a)) if a.lu == c.lu && (a.ls - c.ls as f64).abs() < 3.0)
    }

    /// LS of the triangle map: the exact (fractional) LS of ADP when it ran on this
    /// candidate, else the candidate's fractional LS from Find CT (`ls_frac`) when the integer
    /// LS would smear the shown symbols, else the integer LS.
    fn tri_ls(&self) -> f64 {
        match (self.cand, &self.adp) {
            (Some(c), Some(a)) if a.lu == c.lu && (a.ls - c.ls as f64).abs() < 3.0 => a.ls,
            // Find CT's fractional LS when the integer one would smear the shown symbols by
            // more than a sample (SR ≠ Fd); at Fd the integer (ls_frac is a hair off it).
            (Some(c), _)
                if c.ls_frac.is_finite()
                    && (c.ls_frac - c.ls as f64).abs() <= 0.5
                    && (c.ls_frac - c.ls as f64).abs() * self.tri_symbols.max(1) as f64 > 1.0 =>
            {
                c.ls_frac
            }
            (Some(c), _) => c.ls as f64,
            _ => 0.0,
        }
    }

    /// Symbols of the triangle map, capped so that `symbols × LS ≤ MAX_TRI_SAMPLES`.
    fn tri_symbols_capped(&self, ls: f64) -> usize {
        self.tri_symbols
            .min(((MAX_TRI_SAMPLES as f64 / ls.max(1.0)) as usize).max(2))
    }

    /// Key of the triangle map for the current state.
    fn tri_key(&self) -> Option<TriKey> {
        let c = self.cand?;
        let ls = self.tri_ls();
        Some((
            self.prep_gen,
            c.lu,
            c.lg,
            ls.to_bits(),
            self.tri_start,
            self.tri_symbols_capped(ls),
        ))
    }

    /// The triangle map and stability of the current state, computed in a background job;
    /// until it is ready the last map (possibly of an older key) is shown.
    fn triangle(&mut self) -> Option<(TriangleMap, Option<Stability>)> {
        let key = self.tri_key()?;
        let stale = self.tri_cache.as_ref().is_none_or(|(k, _, _, _)| *k != key);
        // A job of an outdated key is cancelled (its ADP refinement can take a while).
        if stale
            && let (Some(j), Some(k)) = (&self.tri_job, self.tri_job_key)
            && k != key
        {
            j.cancel();
        }
        if stale
            && self.tri_job.is_none()
            && let (Some(pr), Some(c)) = (self.prep.clone(), self.cand)
        {
            let (lu, lg, ls, start, k) = (key.1, key.2, f64::from_bits(key.3), key.4, key.5);
            // Stability at the exact LS, as the CLI ([`ofdm::adp::candidate_stability`]): the
            // ADP LS of this candidate when there is one, else the ADP refinement seeded with
            // Find CT's ls_frac (cached per candidate; the integer LS of Find CT drifts at
            // SR ≠ Fd and makes a stable triangle look unstable).
            let ekey: ExactKey = (self.prep_gen, c.lu, c.lg, c.ls_frac.to_bits());
            let known: Option<Option<f64>> = if self.tri_ls_is_exact() {
                Some(Some(ls))
            } else {
                self.exact_ls.filter(|(k, _)| *k == ekey).map(|(_, v)| v)
            };
            let seed = c.ls_frac;
            self.tri_job_key = Some(key);
            self.tri_job = Some(sa_jobs::spawn("OFDM triangle", move |ctx| {
                let t = ofdm::triangle_map(&pr.z, lu, lg, ls, start, k);
                let (exact, computed) = match known {
                    Some(v) => (v, None),
                    None => {
                        let prog = crate::loader::job_progress(ctx, 1.0);
                        let v = match ofdm::adp::exact_ls(
                            &pr.z, pr.sr, pr.real, pr.band, lu, lg, seed, &prog,
                        ) {
                            Ok(v) => v,
                            Err(_) => return Err(sa_jobs::Cancelled),
                        };
                        (v, Some((ekey, v)))
                    }
                };
                let s = stability(&pr.z, lu, lg, exact.unwrap_or(ls), start, k);
                Ok(Ok((key, t, s, computed)))
            }));
        }
        let (_, t, s, _) = self.tri_cache.as_ref()?;
        Some((t.clone()?, s.clone()))
    }

    fn triangle_panel(&mut self, ui: &mut egui::Ui, h: f32) {
        let Some(c) = self.cand else {
            ui.label(RichText::new("No candidate").weak());
            return;
        };
        let n = self.prep.as_ref().map_or(0, |p| p.z.len());
        // Stepping controls (O-5).
        ui.horizontal_wrapped(|ui| {
            ui.label("Step");
            ui.add(egui::DragValue::new(&mut self.step).range(1..=c.ls.max(1)))
                .on_hover_text("Samples per step (counts)");
            if ui.button("◀").on_hover_text("Back by counts").clicked() {
                self.set_tri_start(self.tri_start.saturating_sub(self.step));
            }
            if ui.button("▶").on_hover_text("Forward by counts").clicked() {
                self.set_tri_start((self.tri_start + self.step).min(n.saturating_sub(1)));
            }
            ui.separator();
            if ui
                .button("◀ symbol")
                .on_hover_text("Back by one symbol (LS)")
                .clicked()
            {
                self.set_tri_start(self.tri_start.saturating_sub(c.ls));
            }
            if ui
                .button("symbol ▶")
                .on_hover_text("Forward by one symbol (LS)")
                .clicked()
            {
                self.set_tri_start((self.tri_start + c.ls).min(n.saturating_sub(1)));
            }
            ui.separator();
            ui.label("Symbols");
            ui.add(egui::Slider::new(&mut self.tri_symbols, 2..=400).logarithmic(true))
                .on_hover_text("The triangle must not move when this changes (O-5)");
            ui.label(format!("start {}", self.tri_start));
        });
        let Some((t, stab)) = self.triangle() else {
            if self.tri_job.is_some() {
                ui.label(RichText::new("computing the triangle…").weak());
            } else {
                ui.label(RichText::new("The fragment is too short for this start").color(RED));
            }
            return;
        };
        let mut info = format!(
            "LU {}  LG {}  LS {:.4}  Am {:.3}  apex {:.1}  CP phase {:+.1}°  raw triangle {}",
            c.lu,
            c.lg,
            t.ls,
            t.am,
            t.apex,
            t.phase.to_degrees(),
            if t.positive { "positive" } else { "negative" }
        );
        if let Some(m) = self.marker {
            info.push_str(&format!("  LU marker {m:.0}"));
        }
        ui.label(RichText::new(info).monospace().size(11.5));
        if let Some(s) = &stab {
            let txt = format!(
                "Stability (LS {:.4}): apex spread {:.2} samples over {} tests, score {:.2} — {}",
                s.ls,
                s.spread,
                s.apexes.len(),
                s.score,
                if s.stable { "stable" } else { "UNSTABLE" }
            );
            ui.label(RichText::new(txt).color(if s.stable { GREEN } else { RED }))
                .on_hover_text(
                    s.apexes
                        .iter()
                        .map(|(k, a)| format!("{k}: apex {a:.2}"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
        }
        // Triangle map (O-4): auto scale shows the whole symbol up to 30 samples/px, beyond
        // that 25 samples/px centred on the apex; the wheel (or the field) zooms.
        let nv = t.values.len().max(1);
        let width = ui.available_width().max(200.0);
        let fit = nv as f32 / width;
        ui.horizontal(|ui| {
            let mut auto = self.tri_spp.is_none();
            if ui
                .checkbox(&mut auto, "Auto scale")
                .on_hover_text("Whole symbol up to 30 samples/px, otherwise 25 samples/px")
                .changed()
            {
                self.tri_spp = if auto { None } else { Some(fit.min(25.0)) };
            }
            if let Some(spp) = &mut self.tri_spp {
                ui.add(
                    egui::DragValue::new(spp)
                        .range(0.02..=fit.max(0.05))
                        .speed(0.05)
                        .suffix(" samples/px"),
                );
            }
            if crate::plot_util::zoom_reset_button(ui, true) {
                self.tri_spp = None;
                self.tri_pan = 0.0;
            }
        });
        let spp = self
            .tri_spp
            .unwrap_or(if fit <= 30.0 { fit } else { 25.0 })
            .clamp(0.02, fit.max(0.02));
        let span = (width * spp) as f64;
        let v0 = if span >= nv as f64 - 1e-9 {
            0.0
        } else {
            t.apex - span / 2.0 + self.tri_pan
        };
        let size = Vec2::new(width, (h * 0.42).max(140.0));
        let (resp, painter) = ui.allocate_painter(size, Sense::click_and_drag());
        let rect = resp.rect;
        painter.rect_filled(rect, 2.0, Color32::from_rgb(12, 14, 30));
        let ymax = t.values.iter().copied().fold(0.0f32, f32::max).max(1e-6) * 1.08;
        let rel = |i: f64| (i - v0).rem_euclid(nv as f64);
        let x_of = |i: f64| rect.left() + ((rel(i) + 0.5) / spp as f64) as f32;
        let visible = |i: f64| rel(i) < span;
        let y_of = |v: f32| rect.bottom() - (v.max(0.0) / ymax) * (rect.height() - 14.0);
        let px_per = 1.0 / spp;
        for (i, &v) in t.values.iter().enumerate() {
            if v <= 0.0 || !visible(i as f64) {
                continue;
            }
            let x = x_of(i as f64);
            painter.line_segment(
                [Pos2::new(x, rect.bottom()), Pos2::new(x, y_of(v))],
                Stroke::new(px_per.max(1.0), Color32::from_rgb(70, 150, 255)),
            );
        }
        if visible(t.apex) {
            let apex_x = x_of(t.apex);
            painter.line_segment(
                [
                    Pos2::new(apex_x, rect.top()),
                    Pos2::new(apex_x, rect.bottom()),
                ],
                Stroke::new(1.0, GREEN.gamma_multiply(0.7)),
            );
        }
        if (resp.clicked() || resp.dragged())
            && let Some(p) = resp.interact_pointer_pos()
        {
            let i = (v0 + f64::from((p.x - rect.left()) * spp) - 0.5).round();
            self.marker = Some(i.rem_euclid(t.ls));
        }
        // Cursor (U-14): a click / drag puts the LU marker anywhere (crosshair); resize on the
        // marker line and while dragging it.
        let lu_x = self.marker.filter(|&m| visible(m)).map(x_of);
        crate::plot_cursor::apply(
            ui.ctx(),
            resp.hover_pos().map(|p| {
                match crate::plot_cursor::nearest(p.x, lu_x, crate::markers::PICK_PX) {
                    Some(_) => PlotHit::VMarker,
                    None => PlotHit::Select,
                }
            }),
            resp.dragged().then_some(PlotDrag::VMarker),
        );
        if resp.hovered() {
            let d = ui.input(|i| {
                f64::from(i.key_pressed(egui::Key::ArrowRight) as i32)
                    - f64::from(i.key_pressed(egui::Key::ArrowLeft) as i32)
            });
            if d != 0.0
                && let Some(m) = self.marker
            {
                self.marker = Some((m + d).rem_euclid(t.ls));
            }
        }
        // Wheel / trackpad (U-10): scroll pans the (circular) map, pinch or Cmd/Ctrl + wheel
        // zooms around the pointer.
        let w = crate::plot_util::read_wheel(ui, resp.hovered());
        if w.zoom_x != 1.0 {
            let new = (spp / w.zoom_x as f32).clamp(0.02, fit.max(0.02));
            // From the first sample actually shown (0 in the fitted view, not the apex
            // centring): the sample under the pointer (or the centre) stays there.
            let x = resp
                .hover_pos()
                .map_or(f64::from(width) / 2.0, |p| f64::from(p.x - rect.left()));
            self.tri_pan = tri_pan_for_zoom(v0, spp, new, x, t.apex, width, nv);
            self.tri_spp = Some(new);
        }
        if w.pan != 0.0 && span < nv as f64 - 1e-9 {
            self.tri_pan = (self.tri_pan - f64::from(w.pan * spp)).rem_euclid(nv as f64);
        }
        if let Some(m) = self.marker
            && visible(m)
        {
            let x = x_of(m);
            painter.line_segment(
                [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                Stroke::new(2.0, YELLOW),
            );
            painter.text(
                Pos2::new(x + 3.0, rect.top() + 2.0),
                egui::Align2::LEFT_TOP,
                "LU",
                egui::FontId::proportional(12.0),
                YELLOW,
            );
        }
        painter.text(
            rect.right_top() + Vec2::new(-4.0, 2.0),
            egui::Align2::RIGHT_TOP,
            format!(
                "{:.2} samples/px, {} symbols from {}",
                spp, t.symbols, t.start
            ),
            egui::FontId::proportional(11.0),
            Color32::from_gray(170),
        );
        resp.on_hover_text(
            "Correlation triangle: x = FFT start within the symbol. Click / drag (or ←/→) the \
             yellow LU marker; put it on the rising (left) side",
        );
        // Review monitor (O-6).
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Review");
            let max = n.saturating_sub(REVIEW_LEN);
            ui.add(egui::Slider::new(&mut self.review_start, 0..=max).text("start"))
                .on_hover_text("Monitor window of 1024 samples (O-6)");
            if crate::plot_util::zoom_reset_button(ui, true) {
                self.review_full = true;
            }
        });
        let review_full = std::mem::take(&mut self.review_full);
        let Some(pr) = &self.prep else {
            return;
        };
        let a = self.review_start.min(pr.z.len());
        let b = (a + REVIEW_LEN).min(pr.z.len());
        let pts: PlotPoints<'_> = (a..b).map(|i| [i as f64, f64::from(pr.z[i].re)]).collect();
        let ls = t.ls;
        let apex0 = self.tri_start as f64 + t.apex;
        let plot = Plot::new(("ofdm_review", self.id))
            .height(ui.available_height().max(80.0))
            .show_axes([true, false]);
        let spec = crate::plot_util::NavSpec {
            id: egui::Id::unique(("ofdm_review_nav", self.id)),
            full_x: (a as f64, (b.max(a + 2) - 1) as f64),
            min_span_x: 4.0,
            full_y: None,
            full_now: review_full,
        };
        // Readable on the white plot of the light theme too (U-12).
        let (cyan, yellow) = (
            crate::ui_kit::plot_ink(ui.visuals(), CYAN),
            crate::ui_kit::plot_ink(ui.visuals(), YELLOW),
        );
        let sinc = &mut self.review_sinc;
        let mut used = None;
        let review = crate::plot_util::nav_plot(ui, plot, spec, |pu| {
            // Zoomed in past 4 points per sample: the band-limited reconstruction of I (U-9).
            let z = &pr.z;
            let re = |i: usize| z[i].re;
            let pts =
                crate::plot_util::plot_sinc(pu, z.len(), (0.0, 1.0), &re, (a, b), sinc, &mut used)
                    .map_or(pts, PlotPoints::from);
            pu.line(Line::new("signal", pts).color(cyan));
            // CP of every symbol in view: from apex − LG to apex.
            let k0 = ((a as f64 - apex0) / ls).floor() as i64;
            let k1 = ((b as f64 - apex0) / ls).ceil() as i64 + 1;
            let inside = |x: f64| x >= a as f64 && x < b as f64;
            for k in k0..=k1 {
                let u = apex0 + k as f64 * ls;
                if inside(u) {
                    pu.vline(VLine::new("useful start", u).color(yellow.gamma_multiply(0.8)));
                }
                let cs = u - c.lg as f64;
                if inside(cs) {
                    pu.vline(VLine::new("CP start", cs).color(GREEN.gamma_multiply(0.5)));
                }
            }
        });
        crate::plot_util::sinc_settle(ui, used, &review.plot.transform);
    }

    // ---------------------------------------------------------------- ADP

    fn adp_tab(&mut self, ui: &mut egui::Ui, actions: &mut Vec<OfdmAction>) {
        ui.horizontal_wrapped(|ui| {
            match self.cand {
                Some(c) => ui.label(format!("Candidate LU {} LG {} LS {}", c.lu, c.lg, c.ls)),
                None => ui.label(RichText::new("Run Find CT and pick a candidate").weak()),
            };
            ui.separator();
            ui.label("Block");
            ui.add(egui::DragValue::new(&mut self.adp_block).range(adp_min()..=200))
                .on_hover_text("Symbols per block of the Br refinement (20–30, at least 6)");
            ui.label("symbols, iterations");
            ui.add(egui::DragValue::new(&mut self.adp_iterations).range(1..=6));
            if let Some(j) = &self.adp_job {
                if ui.button("Stop").clicked() {
                    j.cancel();
                }
                ui.add(egui::ProgressBar::new(j.progress()).desired_width(140.0));
            } else if crate::tour::anchored(
                ui.add_enabled(
                    self.cand.is_some(),
                    egui::Button::new(RichText::new("ADP").strong()),
                )
                .on_hover_text(
                    "Recheck CT, exact Br, frequency offset, positive triangle, channels \
                         (O-10)",
                ),
                "ofdm:adp",
            ) {
                self.start_adp();
            }
            ui.separator();
            ui.label("Assume K").on_hover_text(
                "K = LG/LU taken as exact for the fine frequency stage (e.g. a Magic K: \"Assume \
                 this K\" in List of K / Calculator K fills it). Empty: none. Refused if it \
                 disagrees with the measured LU/LS; unverified otherwise.",
            );
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.assume_k_text)
                    .hint_text("n/d")
                    .desired_width(70.0),
            );
            if edit.changed() {
                self.assume_k = parse_fraction(&self.assume_k_text);
            }
            if self.assume_k.is_some() && ui.small_button("Clear").clicked() {
                self.set_assume_k(None);
            }
            if !self.assume_k_text.trim().is_empty() && self.assume_k.is_none() {
                ui.label(RichText::new("n/d expected").color(RED));
            }
            ui.label(armed_text(self.assume_k));
        });
        let Some(r) = self.adp.clone() else {
            return;
        };
        ui.separator();
        reliability_banner(ui, &r);
        assumed_banner(ui, &r);
        let unrel = match r.reliability {
            ofdm::OfdmReliability::Reliable => "",
            ofdm::OfdmReliability::Weak => "  (uncertain)",
            ofdm::OfdmReliability::None => "  (not meaningful)",
        };
        egui::Grid::new(("ofdm_adp", self.id))
            .striped(true)
            .spacing([24.0, 4.0])
            .show(ui, |ui| {
                let big = |s: String| RichText::new(s).monospace().size(15.0).strong();
                let row = |ui: &mut egui::Ui, k: &str, v: String| {
                    ui.label(k);
                    ui.label(big(v));
                    ui.end_row();
                };
                row(ui, "Br", br_text(r.br, r.br_uncertainty));
                row(
                    ui,
                    "Channels",
                    format!(
                        "{}  (bins {}…{}){unrel}",
                        r.channels, r.first_bin, r.last_bin
                    ),
                );
                row(
                    ui,
                    "Frequency shift",
                    format!(
                        "{:+.4} Hz  ({}, k = 2; {})",
                        r.offset_hz,
                        pm(r.offset_unc_hz),
                        r.offset_method
                    ),
                );
                row(
                    ui,
                    "  coarse (CP)",
                    format!(
                        "{:+.4} Hz  ({}, k = 2; unconditional)",
                        r.offset_coarse_hz,
                        pm(r.offset_coarse_unc_hz)
                    ),
                );
                row(
                    ui,
                    "LU / LG / LS",
                    format!("{} / {} / {:.4}", r.lu, r.lg, r.ls),
                );
                row(ui, "LU (exact at this SR)", format!("{:.4}", r.lu_frac));
                row(ui, "Shift = SR/LU", format!("{:.5} Hz", r.shift));
                let kf = match r.k_frac {
                    Some((a, b)) if r.k_frac_proven => format!(" (= {a}/{b})"),
                    Some((a, b)) => format!(" (≈ {a}/{b})"),
                    None => String::new(),
                };
                row(ui, "K", format!("{:.5}{kf}{unrel}", r.k));
                row(
                    ui,
                    "Channel band",
                    format!(
                        "{} … {} Hz",
                        fmt_freq(r.band_hz.0, HZ_DEC),
                        fmt_freq(r.band_hz.1, HZ_DEC)
                    ),
                );
                row(
                    ui,
                    "Triangle",
                    format!(
                        "Am {:.3}, was {} (CP phase {:+.1}°)",
                        r.am,
                        if r.positive_before {
                            "positive"
                        } else {
                            "negative"
                        },
                        r.phase.to_degrees()
                    ),
                );
                let its: Vec<String> = r.iterations.iter().map(|b| format!("{b:.6}")).collect();
                row(
                    ui,
                    "Iterations",
                    format!(
                        "{}  ({} blocks × {})",
                        its.join(" → "),
                        r.blocks,
                        r.block_symbols
                    ),
                );
                if let Some(b) = self.br_before {
                    let ch = kcalc::br_change(b, r.br);
                    row(
                        ui,
                        "Br before / change",
                        format!("{b:.6} → {:.6}  ({:.5} %)", r.br, ch * 100.0),
                    );
                }
            });
        // The reliability message is the banner above, not repeated here.
        // Neither is the assumed-K note (the amber banner).
        let skip = usize::from(r.reliability != ofdm::OfdmReliability::Reliable);
        for w in r
            .warnings
            .iter()
            .skip(skip)
            .filter(|w| r.assumed_no_gain.as_ref() != Some(*w))
        {
            ui.label(RichText::new(format!("⚠ {w}")).color(YELLOW));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .button("Set Params")
                .on_hover_text("Br, Shift and LU/LG into the document's parameters (G-5)")
                .clicked()
            {
                let sr = self.prep.as_ref().map_or(0.0, |p| p.sr);
                actions.push(OfdmAction::SetParams {
                    br: r.br,
                    shift: r.shift,
                    info: sa_core::OfdmInfo {
                        lu: r.lu as u32,
                        lg: r.lg as u32,
                        sr,
                        channels: Some(r.channels as u32),
                        offset_hz: Some(r.offset_hz),
                    },
                    carrier: (r.band_hz.0 + r.band_hz.1) / 2.0,
                });
                self.status = Some("Params set".into());
            }
            if ui
                .button("Shift to optimal position")
                .on_hover_text(
                    "New document shifted by −offset: channels on the FFT bins, positive triangle",
                )
                .clicked()
            {
                actions.push(OfdmAction::Shift {
                    hz: -r.offset_hz,
                    br_before: r.br,
                });
            }
            if ui
                .button("Use virtual shift")
                .on_hover_text("Channel analysis with this offset (the signal is not moved)")
                .clicked()
            {
                let p = ChannelParams::from_adp(&r, self.prep.as_ref().and_then(|pr| pr.band));
                self.chp = Some(p);
                self.tab = Tab::Channels;
                self.start_channels();
            }
            if ui.button("Calculator K").clicked() {
                self.tab = Tab::CalcK;
                self.run_k_list();
            }
        });
    }

    // ---------------------------------------------------------------- Calculator K

    fn calc_tab(&mut self, ui: &mut egui::Ui, actions: &mut Vec<OfdmAction>) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Br");
            precise_value(
                ui,
                egui::DragValue::new(&mut self.k_br)
                    .speed(0.001)
                    .max_decimals(6),
            );
            ui.label("Shift");
            precise_value(
                ui,
                egui::DragValue::new(&mut self.k_shift)
                    .speed(0.001)
                    .max_decimals(5),
            );
            ui.label("tolerance");
            precise_value(
                ui,
                egui::DragValue::new(&mut self.k_tol)
                    .range(1e-5..=0.05)
                    .speed(0.0005)
                    .max_decimals(4),
            );
            let r = ui
                .button(RichText::new("List of K").strong())
                .on_hover_text(
                    "SRnew = n·Br in [SR, 2·SR]; odd LU and implausible entries removed (O-20)",
                );
            crate::tour::anchor(ui, "ofdm:klist", r.rect);
            if r.clicked() {
                self.run_k_list();
            }
            if ui.checkbox(&mut self.k_by_k, "sort by K").changed()
                && let Some(l) = &mut self.k_list
            {
                if self.k_by_k {
                    kcalc::sort_by_k(&mut l.entries);
                } else {
                    l.entries.sort_by(|a, b| a.score.total_cmp(&b.score));
                }
            }
        });
        let h = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(560.0);
                self.k_table(ui, h * 0.62, actions);
            });
            ui.separator();
            ui.vertical(|ui| {
                self.magic_table(ui);
                ui.separator();
                self.calculator(ui);
            });
        });
    }

    fn k_table(&mut self, ui: &mut egui::Ui, h: f32, actions: &mut Vec<OfdmAction>) {
        let Some(l) = &self.k_list else {
            ui.label(RichText::new("Run ADP, then List of K").weak());
            return;
        };
        ui.label(format!(
            "{} considered → {} odd LU removed, {} implausible removed → {} left",
            l.considered,
            l.removed_odd,
            l.removed_implausible,
            l.entries.len()
        ));
        let mut pick = None;
        egui::ScrollArea::vertical()
            .id_salt(("ofdm_k", self.id))
            .max_height(h)
            .show(ui, |ui| {
                egui::Grid::new(("ofdm_kgrid", self.id))
                    .striped(true)
                    .spacing([10.0, 2.0])
                    .show(ui, |ui| {
                        for hd in ["#", "SRnew (Fd)", "LS", "LU", "LG", "K", "dev", "Magic K"] {
                            ui.label(RichText::new(hd).strong());
                        }
                        ui.end_row();
                        for (i, e) in l.entries.iter().enumerate().take(300) {
                            let sel = self.k_selected == Some(i);
                            if ui.selectable_label(sel, format!("{}", i + 1)).clicked() {
                                pick = Some(i);
                            }
                            let m = |s: String| {
                                let t = RichText::new(s).monospace().size(11.5);
                                if e.magic.is_some() {
                                    t.color(YELLOW)
                                } else {
                                    t
                                }
                            };
                            ui.label(m(format!("{:.6}", e.sr_new)));
                            ui.label(m(format!("{}", e.ls)));
                            ui.label(m(format!("{}", e.lu)));
                            ui.label(m(format!("{}", e.lg)));
                            ui.label(m(format!("{:.5} ({}/{})", e.k, e.k_frac.0, e.k_frac.1)));
                            ui.label(m(format!("{:.3}", e.dev)));
                            ui.label(m(e.magic.clone().unwrap_or_default()));
                            ui.end_row();
                        }
                    });
            });
        if let Some(i) = pick {
            self.k_selected = Some(i);
        }
        let entry = self.k_selected.and_then(|i| l.entries.get(i)).cloned();
        let mut arm = None;
        ui.horizontal(|ui| {
            // Explicit: the selected row's K is assumed only on request.
            if let Some(e) = entry.as_ref()
                && ui
                    .button(format!("Assume this K ({}/{})", e.k_frac.0, e.k_frac.1))
                    .on_hover_text(
                        "The next ADP takes this K as exact for its fine frequency stage \
                         (unverified; shown next to the ADP button)",
                    )
                    .clicked()
            {
                arm = Some(e.k_frac);
            }
            let fd = entry.as_ref().map(|e| kcalc::fd_for(self.k_br, e.ls));
            if ui
                .add_enabled(
                    fd.is_some(),
                    egui::Button::new(
                        RichText::new(match fd {
                            Some(f) => format!("Resample to Fd = LS·Br = {f:.6} Hz"),
                            None => "Resample to Fd = LS·Br".into(),
                        })
                        .strong(),
                    ),
                )
                .on_hover_text(
                    "New document at the fractional rate Fd; Find CT and ADP are repeated there \
                     and Br is compared (O-23)",
                )
                .clicked()
                && let Some(f) = fd
            {
                actions.push(OfdmAction::Resample {
                    sr: f,
                    br_before: self.k_br,
                    // An armed assumption carries over (shown armed in the new window).
                    assume_k: self.assume_k,
                });
            }
            ui.label(armed_text(self.assume_k));
        });
        if let Some(k) = arm {
            self.set_assume_k(Some(k));
        }
    }

    fn magic_table(&self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Magic K (reference)").strong());
        let found: Vec<(u64, u64)> = self
            .k_list
            .iter()
            .flat_map(|l| l.entries.iter().take(10).map(|e| e.k_frac))
            .chain(self.cand.map(|c| ofdm::reduce(c.lg as u64, c.lu as u64)))
            .collect();
        egui::Grid::new(("ofdm_magic", self.id))
            .striped(true)
            .show(ui, |ui| {
                for m in ofdm::MAGIC_K {
                    let hit = found.contains(&(u64::from(m.num), u64::from(m.den)));
                    let c = if hit { YELLOW } else { Color32::from_gray(190) };
                    ui.label(RichText::new(m.name).color(c));
                    ui.label(
                        RichText::new(format!("{}/{}", m.num, m.den))
                            .monospace()
                            .color(c),
                    );
                    ui.label(RichText::new(format!("{:.5}", m.k())).monospace().color(c));
                    ui.label(if hit {
                        RichText::new("◀ match").color(YELLOW)
                    } else {
                        RichText::new("")
                    });
                    ui.end_row();
                }
            });
    }

    fn calculator(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Shift / Br / K calculator").strong())
            .on_hover_text("LU/LG pairs for even LU from N to 3N; a fractional LG flags an inconsistency (O-22)");
        ui.horizontal_wrapped(|ui| {
            ui.label("Shift");
            precise_value(
                ui,
                egui::DragValue::new(&mut self.calc_shift)
                    .speed(0.01)
                    .max_decimals(5),
            );
            ui.radio_value(&mut self.calc_use_k, false, "Br");
            let on = !self.calc_use_k;
            ui.add_enabled_ui(on, |ui| {
                precise_value(
                    ui,
                    egui::DragValue::new(&mut self.calc_br)
                        .speed(0.01)
                        .max_decimals(6),
                )
            });
            ui.radio_value(&mut self.calc_use_k, true, "K");
            let on = self.calc_use_k;
            ui.add_enabled_ui(on, |ui| {
                precise_value(
                    ui,
                    egui::DragValue::new(&mut self.calc_k)
                        .speed(0.001)
                        .max_decimals(5),
                )
            });
            ui.label("N");
            ui.add(egui::DragValue::new(&mut self.calc_n).range(2..=4096));
        });
        let pairs = kcalc::lu_lg_pairs(
            self.calc_shift,
            (!self.calc_use_k).then_some(self.calc_br),
            self.calc_use_k.then_some(self.calc_k),
            self.calc_n,
        );
        let mut assume = None;
        egui::ScrollArea::vertical()
            .id_salt(("ofdm_calc", self.id))
            .max_height(ui.available_height().max(60.0))
            .show(ui, |ui| {
                egui::Grid::new(("ofdm_calc_grid", self.id))
                    .striped(true)
                    .show(ui, |ui| {
                        for hd in ["LU", "LG", "Fd", "K", "", ""] {
                            ui.label(RichText::new(hd).strong());
                        }
                        ui.end_row();
                        for p in pairs
                            .iter()
                            .filter(|p| !p.fractional)
                            .chain(pairs.iter().filter(|p| p.fractional).take(40))
                        {
                            let c = if p.fractional {
                                RED
                            } else if p.magic.is_some() {
                                YELLOW
                            } else {
                                GREEN
                            };
                            let m = |s: String| RichText::new(s).monospace().size(11.5).color(c);
                            ui.label(m(format!("{}", p.lu)));
                            ui.label(m(format!("{:.3}", p.lg)));
                            ui.label(m(format!("{:.4}", p.fd)));
                            ui.label(m(format!("{:.5}", p.k)));
                            let mut note = if p.fractional {
                                "fractional LG".to_string()
                            } else {
                                p.magic.clone().unwrap_or_default()
                            };
                            if p.extended {
                                note.push_str(" (extended > 3N)");
                            }
                            ui.label(m(note));
                            // A Magic K row: an explicit button assumes it for the next ADP.
                            if p.magic.is_some() && !p.fractional {
                                let k = sa_analysis::ofdm::reduce(p.lg.round() as u64, p.lu as u64);
                                if ui
                                    .small_button("Assume this K")
                                    .on_hover_text(
                                        "The next ADP takes this K as exact (unverified)",
                                    )
                                    .clicked()
                                {
                                    assume = Some(k);
                                }
                            } else {
                                ui.label("");
                            }
                            ui.end_row();
                        }
                    });
            });
        if let Some(k) = assume {
            self.set_assume_k(Some(k));
        }
    }

    // ---------------------------------------------------------------- Channels

    fn channels_tab(&mut self, ui: &mut egui::Ui) {
        // The pointer over this tab (in this window, not one on top of it): ←/→, Home/End
        // select channels (U-11).
        let over_tab = ui.rect_contains_pointer(ui.max_rect());
        if self.chp.is_none() {
            self.chp = self.channel_params_from_candidate();
        }
        let Some(mut p) = self.chp else {
            ui.label(RichText::new("Run Find CT (and ADP) first").weak());
            return;
        };
        let before = p;
        if let Some(r) = self.adp.clone() {
            reliability_banner(ui, &r);
            assumed_banner(ui, &r);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("LU {}  LG {}", p.lu, p.lg));
            ui.label("LS");
            precise_value(
                ui,
                egui::DragValue::new(&mut p.ls).speed(0.001).max_decimals(4),
            );
            ui.label("timing");
            precise_value(
                ui,
                egui::DragValue::new(&mut p.timing)
                    .speed(0.1)
                    .max_decimals(2),
            )
            .on_hover_text("Start of the useful part of a symbol, samples");
            ui.label("backoff");
            precise_value(
                ui,
                egui::DragValue::new(&mut p.backoff)
                    .range(0.0..=p.lg as f64)
                    .speed(0.1),
            )
            .on_hover_text("FFT window start before the useful part (inside the CP)");
            ui.label("Virtual shift");
            precise_value(
                ui,
                egui::DragValue::new(&mut p.offset_hz)
                    .speed(0.01)
                    .max_decimals(4)
                    .suffix(" Hz"),
            )
            .on_hover_text(
                "The signal is multiplied by e^(−j2π·f·t) before the FFT; not moved \
                     physically (O-33). Adjust until the constellation stops rotating",
            );
            if let Some(j) = &self.ch_job {
                if ui.button("Stop").clicked() {
                    j.cancel();
                }
                ui.add(egui::ProgressBar::new(j.progress()).desired_width(100.0));
            } else if ui.button(RichText::new("Analyze").strong()).clicked() {
                self.chp = Some(p);
                self.start_channels();
            }
        });
        if p != before {
            self.chp = Some(p);
        }
        let Some(a) = self.ch.clone() else {
            if self.ch_job.is_none() {
                ui.label(RichText::new("Press Analyze").weak());
            }
            return;
        };
        // Skipped while any widget has keyboard focus (a Tab-focused Symbol slider steps with
        // ←/→ itself, a text field edits).
        if over_tab && ui.memory(|m| m.focused().is_none()) {
            self.channel_keys(ui, &a);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Symbol");
            let r = ui.add(egui::Slider::new(
                &mut self.cur_symbol,
                0..=a.nsym.saturating_sub(1),
            ));
            self.ch_rects.slider = Some(r.id);
            ui.separator();
            let sel = self.sel_bin;
            if ui
                .add_enabled(sel.is_some(), egui::Button::new("Sync to pilot"))
                .on_hover_text(
                    "Stop the rotation of the selected (pilot) channel: its rotation becomes a \
                     virtual frequency correction (O-33)",
                )
                .clicked()
                && let Some(s) = sel.and_then(|b| a.sync_to_pilot(b))
            {
                let mut q = a.params;
                q.offset_hz = s.offset_hz;
                q.rotation = s.rotation;
                self.chp = Some(q);
                self.status = Some(sync_status("Synced", &s));
                self.start_channels();
            }
            if ui
                .add_enabled(
                    !a.pilots.is_empty() || a.service.is_some(),
                    egui::Button::new("Auto"),
                )
                .on_hover_text(
                    "Frequency and LS from all pilots, or from the service symbols of every \
                     channel: stops the absolute constellations (O-36)",
                )
                .clicked()
                && let Some(s) = a.auto_correct()
            {
                let mut q = a.params;
                q.offset_hz = s.offset_hz;
                q.ls = s.ls;
                q.rotation = s.rotation;
                self.chp = Some(q);
                self.status = Some(sync_status("Auto", &s));
                self.start_channels();
            }
            ui.separator();
            ui.label(format!(
                "{} channels (bins {}…{}), {} pilots{}, model {}",
                a.channel_bins.len(),
                a.occupancy.first_bin,
                a.occupancy.last_bin,
                a.pilots.len(),
                a.service
                    .map(|(n, s)| format!(", service symbols Each {n} Start+ {s}"))
                    .unwrap_or_default(),
                a.formation.describe()
            ));
        });
        let h = ui.available_height();
        let w = ui.available_width();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width((w * 0.62).max(300.0));
                self.spectrum(ui, &a, (h * 0.36).max(120.0));
                self.matrix(ui, &a, (h * 0.52).max(100.0));
            });
            ui.separator();
            ui.vertical(|ui| {
                self.constellation(ui, &a, (h * 0.5).clamp(160.0, 420.0));
                self.mod_table(ui, &a);
            });
        });
    }

    /// ←/→: previous / next channel, Home/End: lowest / highest channel (U-11); called only
    /// while no widget has keyboard focus. The keys are consumed, so nothing later in the frame
    /// reacts to them too. When zoomed in, the view scrolls to keep the selected channel
    /// visible.
    fn channel_keys(&mut self, ui: &egui::Ui, a: &ChannelAnalysis) {
        if a.channel_bins.is_empty() {
            return;
        }
        let mut moved = false;
        let mut sel = self.sel_bin;
        ui.input_mut(|i| {
            // Every press (key repeat too) is one step, in order; only without any modifier
            // (exact match: Shift / Alt / ⌘ + arrow are left to others).
            i.events.retain(|e| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = e
                else {
                    return true;
                };
                let step = match key {
                    egui::Key::ArrowLeft => ChanStep::Prev,
                    egui::Key::ArrowRight => ChanStep::Next,
                    egui::Key::Home => ChanStep::First,
                    egui::Key::End => ChanStep::Last,
                    _ => return true,
                };
                if !modifiers.is_none() {
                    return true;
                }
                moved = true;
                sel = step_channel(&a.channel_bins, sel, step);
                false
            });
        });
        if moved {
            self.select_bin(a, sel);
        }
    }

    /// Select channel `bin` (every selection path: keys, spectrum, matrix, table); a zoomed
    /// view scrolls to keep it visible (U-11).
    fn select_bin(&mut self, a: &ChannelAnalysis, bin: Option<i64>) {
        self.sel_bin = bin;
        if let (Some(b), Some(v)) = (bin, self.ch_view) {
            let full = spectrum_full(a);
            self.ch_view = Some(keep_visible(clamp_range(v, full, 0.0), full, b));
        }
    }

    /// The visible channel range (U-11): the zoomed view, or all channels.
    fn chan_view(&self, a: &ChannelAnalysis) -> (f64, f64) {
        let full = spectrum_full(a);
        self.ch_view
            .map_or(full, |v| clamp_range(v, full, min_chan_span(full)))
    }

    /// Apply a wheel / pinch gesture to the channel view; `anchor` = the pointer's fraction
    /// of the current view, `px` = points per view width.
    fn chan_wheel(&mut self, a: &ChannelAnalysis, w: &Wheel, anchor: f64, px: f32) {
        if w.is_idle() {
            return;
        }
        let full = spectrum_full(a);
        let v = chan_nav(self.chan_view(a), full, w, anchor, px);
        self.ch_view = (v != full).then_some(v);
    }

    fn spectrum(&mut self, ui: &mut egui::Ui, a: &ChannelAnalysis, h: f32) {
        let key = (self.ch_gen, self.cur_symbol);
        if self.spec_cache.as_ref().is_none_or(|(k, _)| *k != key)
            && let Some(pr) = &self.prep
        {
            self.spec_cache = Some((key, symbol_spectrum(&pr.z, a, self.cur_symbol)));
        }
        if self.spec_cache.is_none() {
            return;
        }
        let lu = a.params.lu;
        let bin0 = -((lu / 2) as i64);
        // The stored bins ± a margin (the whole positive half for real records).
        let (lo, hi) = spectrum_bins(a);
        let full = spectrum_full(a);
        let mut reset = false;
        ui.horizontal(|ui| {
            reset = crate::plot_util::zoom_reset_button(ui, true);
            self.ch_rects.reset = ui.min_rect();
            ui.label(
                RichText::new(format!(
                    "FFT spectrum of symbol {} (FFT Size = LU = {lu}, bin {:.4} Hz)",
                    self.cur_symbol, a.shift
                ))
                .strong(),
            );
        });
        if reset {
            self.ch_view = None;
        }
        let (v0, v1) = self.chan_view(a);
        let span = (v1 - v0).max(1e-9);
        let strip = 10.0;
        let label_h = 13.0;
        let bar = crate::ui_kit::BAR;
        let width = ui.available_width();
        let plot_h = (h - strip - label_h - bar - 4.0).max(40.0);
        let (resp, painter) = ui.allocate_painter(Vec2::new(width, plot_h), Sense::click());
        let plot = resp.rect;
        let (scale_rect, scale) =
            ui.allocate_exact_size(Vec2::new(width, strip + label_h), Sense::click());
        let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(width, bar), Sense::hover());
        let scale_p = ui.painter_at(scale_rect);
        painter.rect_filled(plot, 2.0, Color32::from_rgb(12, 14, 30));
        scale_p.rect_filled(scale_rect, 0.0, Color32::from_rgb(12, 14, 30));
        let Some((_, db)) = &self.spec_cache else {
            return;
        };
        let vals: Vec<f32> = (lo..=hi).map(|b| db[(b - bin0) as usize]).collect();
        let top = vals.iter().copied().fold(f32::MIN, f32::max);
        let bottom = top - 60.0;
        let x_of = |b: i64| plot.left() + ((b as f64 - v0) / span) as f32 * plot.width();
        let bw = ((f64::from(plot.width()) / span) as f32 * 0.7).max(1.0);
        // Visible bins only (a zoomed view of a long spectrum draws a few lines).
        let b_first = ((v0 - 0.5).floor() as i64).max(lo);
        let b_last = ((v1 + 0.5).ceil() as i64).min(hi);
        let sel = self.sel_bin;
        let color = |b: i64, other: Color32| {
            if Some(b) == sel {
                RED
            } else if a.pilots.iter().any(|p| p.bin == b) {
                YELLOW
            } else {
                other
            }
        };
        for b in b_first..=b_last {
            let v = vals[(b - lo) as usize];
            let y = plot.bottom() - ((v - bottom) / (top - bottom)).clamp(0.0, 1.0) * plot.height();
            painter.line_segment(
                [Pos2::new(x_of(b), plot.bottom()), Pos2::new(x_of(b), y)],
                Stroke::new(bw, color(b, Color32::from_rgb(70, 150, 255))),
            );
        }
        // Channel strip (O-30) and the bin numbers under it when they fit (U-11).
        let sy = scale_rect.top() + strip;
        // `channel_bins` is ascending: the visible ones are a slice.
        let visible = {
            let bins = &a.channel_bins;
            &bins[bins.partition_point(|&b| b < b_first)..bins.partition_point(|&b| b <= b_last)]
        };
        for &b in visible {
            scale_p.line_segment(
                [Pos2::new(x_of(b), scale_rect.top()), Pos2::new(x_of(b), sy)],
                Stroke::new(bw.max(1.5), color(b, GREEN)),
            );
        }
        // A label needs at least a few points: skip laying out thousands that cannot fit.
        if !visible.is_empty() && (visible.len() as f32) * MIN_LABEL_PX < scale_rect.width() {
            let font = egui::FontId::monospace(10.0);
            let galleys: Vec<_> = visible
                .iter()
                .map(|&b| {
                    scale_p.layout_no_wrap(
                        b.to_string(),
                        font.clone(),
                        color(b, Color32::from_gray(190)),
                    )
                })
                .collect();
            let xs: Vec<f32> = visible.iter().map(|&b| x_of(b)).collect();
            let ws: Vec<f32> = galleys.iter().map(|g| g.size().x).collect();
            let shown = labels_fit(&xs, &ws, LABEL_GAP);
            if shown {
                for (g, x) in galleys.into_iter().zip(xs) {
                    let pos = Pos2::new(x - g.size().x / 2.0, sy);
                    scale_p.galley(pos, g, Color32::WHITE);
                }
            }
            self.ch_rects.labels = shown;
        } else {
            self.ch_rects.labels = false;
        }
        // Scroll bar of the channels (the shared thumb, U-6).
        let mut pos = v0 - full.0;
        if crate::ui_kit::scroll_bar_at(
            ui,
            ("ofdm_ch_bar", self.id),
            bar_rect,
            true,
            &mut pos,
            span,
            full.1 - full.0,
        ) {
            let v = clamp_range((full.0 + pos, full.0 + pos + span), full, 0.0);
            self.ch_view = (v != full).then_some(v);
        }
        let pick = |p: Pos2| -> i64 {
            let c = v0 + f64::from((p.x - plot.left()) / plot.width().max(1.0)) * span;
            (c.round() as i64).clamp(lo, hi)
        };
        // Cursor (U-14): a click in the spectrum or on the channel strip selects the nearest
        // channel.
        // (Without channels a click still selects the bin under it.)
        let hover = resp.hover_pos().or(scale.hover_pos());
        crate::plot_cursor::apply(ui.ctx(), hover.map(|_| PlotHit::Clickable), None);
        if scale.double_clicked() {
            // A double-click on the channel scale: all channels (U-10, U-11).
            self.ch_view = None;
        } else if resp.double_clicked() {
            self.select_bin(a, a.channel_bins.first().copied());
        } else if let Some(p) = [&resp, &scale]
            .into_iter()
            .find(|r| r.clicked())
            .and_then(|r| r.interact_pointer_pos())
        {
            // Nearest channel.
            let b = pick(p);
            let near = a
                .channel_bins
                .iter()
                .copied()
                .min_by_key(|c| c.abs_diff(b))
                .or(Some(b));
            self.select_bin(a, near);
        }
        if let Some(b) = self.sel_bin {
            painter.text(
                plot.left_top() + Vec2::new(4.0, 2.0),
                egui::Align2::LEFT_TOP,
                format!(
                    "channel bin {b} ({})",
                    fmt_hz(b as f64 * a.shift + a.params.offset_hz, HZ_DEC)
                ),
                egui::FontId::proportional(12.0),
                RED,
            );
        }
        // Wheel / trackpad (U-10): over the plot, the channel scale or the bar.
        let over = [plot, scale_rect, bar_rect]
            .into_iter()
            .any(|r| ui.rect_contains_pointer(r));
        let w = crate::plot_util::read_wheel(ui, over);
        let anchor = ui.ctx().pointer_hover_pos().map_or(0.5, |p| {
            f64::from((p.x - plot.left()) / plot.width().max(1.0))
        });
        self.chan_wheel(a, &w, anchor, plot.width());
        self.ch_rects.plot = plot;
        self.ch_rects.scale = scale_rect;
        self.ch_rects.bar = bar_rect;
        resp.on_hover_text(
            "Click: select a channel; double-click: the lowest channel. ←/→: previous / next \
             channel, Home/End: lowest / highest. Scroll: pan; pinch or ⌘/Ctrl + wheel: zoom",
        );
        scale.on_hover_text("Click: select a channel; double-click: all channels");
    }

    fn constellation(&mut self, ui: &mut egui::Ui, a: &ChannelAnalysis, size: f32) {
        let Some(b) = self.sel_bin else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("Channel {b}")).strong());
            ui.selectable_value(&mut self.relative, false, "Absolute");
            ui.selectable_value(&mut self.relative, true, "Relative")
                .on_hover_text("v(k)·v*(k−1): differential modulation (O-31)");
            ui.label("Each");
            ui.add(egui::DragValue::new(&mut self.each).range(1..=64))
                .on_hover_text("Show every N-th symbol (O-32)");
            ui.label("Start+");
            let m = self.each.max(1) - 1;
            ui.add(egui::DragValue::new(&mut self.start_plus).range(0..=m));
            ui.separator();
            ui.checkbox(&mut self.const_all, "All symbols")
                .on_hover_text("Otherwise the symbols around the current one (Symbol slider)");
            if !self.const_all {
                ui.add(
                    egui::DragValue::new(&mut self.const_span)
                        .range(2..=100_000)
                        .suffix(" symbols"),
                );
            }
        });
        self.start_plus = self.start_plus.min(self.each.max(1) - 1);
        // O-31: the constellation follows the symbol stepping.
        let range = if self.const_all {
            (0, a.nsym)
        } else {
            let half = self.const_span / 2;
            let lo = self.cur_symbol.saturating_sub(half);
            (lo, (lo + self.const_span).min(a.nsym))
        };
        let key = (
            self.ch_gen,
            b,
            self.relative,
            self.each,
            self.start_plus,
            range,
        );
        if self.pts_cache.as_ref().is_none_or(|(k, _)| *k != key) {
            let pts: Arc<[Complex32]> = a
                .constellation(b, self.relative, self.each, self.start_plus, Some(range))
                .into();
            self.pts_cache = Some((key, pts));
        }
        let pts = self
            .pts_cache
            .as_ref()
            .map(|(_, p)| p.clone())
            .unwrap_or_default();
        let (resp, painter) = ui.allocate_painter(Vec2::splat(size), Sense::hover());
        let rect = resp.rect;
        painter.rect_filled(rect, 0.0, Color32::from_rgb(10, 12, 30));
        let grid = Stroke::new(1.0, Color32::from_gray(60));
        painter.line_segment(
            [
                Pos2::new(rect.left(), rect.center().y),
                Pos2::new(rect.right(), rect.center().y),
            ],
            grid,
        );
        painter.line_segment(
            [
                Pos2::new(rect.center().x, rect.top()),
                Pos2::new(rect.center().x, rect.bottom()),
            ],
            grid,
        );
        let range = 1.8f32;
        painter.circle_stroke(rect.center(), rect.width() / 2.0 / range, grid);
        if self.pts_tex.as_ref().is_none_or(|(k, _)| *k != key) {
            let img = crate::phaseplane_view::density_image(&pts, range, 256, 4.0);
            self.pts_tex = Some((
                key,
                ui.ctx().load_texture(
                    format!("ofdm_pts{}", self.id),
                    img,
                    egui::TextureOptions::LINEAR,
                ),
            ));
        }
        if let Some((_, t)) = &self.pts_tex {
            painter.image(
                t.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let clusters = ofdm::channels::angle_clusters(&pts);
        let id = a.modulation.iter().find(|m| m.bin == b);
        painter.text(
            rect.left_top() + Vec2::new(4.0, 2.0),
            egui::Align2::LEFT_TOP,
            format!(
                "{} points, {}{}",
                pts.len(),
                if clusters > 0 {
                    format!("{clusters} clusters")
                } else {
                    "no clusters".into()
                },
                id.map(|m| format!(" — {}", m.modulation.label()))
                    .unwrap_or_default()
            ),
            egui::FontId::proportional(12.0),
            Color32::from_gray(210),
        );
    }

    fn mod_table(&mut self, ui: &mut egui::Ui, a: &ChannelAnalysis) {
        ui.label(
            RichText::new(format!(
                "Modulation: {} (heuristic, O-34)",
                modulation_text(
                    a.dominant_modulation().map_or("?", ChannelMod::label),
                    self.adp
                        .as_ref()
                        .filter(|r| r.rotation_assumed && a.params.symbol_rotation.is_some())
                        .and_then(|r| r.assumed_k)
                )
            ))
            .strong(),
        );
        if let Some(h) = a.dominant_modulation().and_then(ChannelMod::hint) {
            ui.label(RichText::new(format!("Hint: {h}")).color(YELLOW));
        }
        crate::export::csv_button(ui, "ofdm_channels", || {
            sa_analysis::export::channels_table(a)
        });
        let mut pick = None;
        egui::ScrollArea::vertical()
            .id_salt(("ofdm_mod", self.id))
            .max_height(ui.available_height().max(60.0))
            .show(ui, |ui| {
                egui::Grid::new(("ofdm_mod_grid", self.id))
                    .striped(true)
                    .spacing([10.0, 1.0])
                    .show(ui, |ui| {
                        for hd in ["bin", "Hz", "dB", "modulation", "A4", "R4"] {
                            ui.label(RichText::new(hd).strong());
                        }
                        ui.end_row();
                        for m in &a.modulation {
                            let c = if m.modulation == ChannelMod::Pilot {
                                Color32::from_rgb(200, 140, 0)
                            } else {
                                ui.visuals().text_color()
                            };
                            let t = |s: String| RichText::new(s).monospace().size(11.0).color(c);
                            if ui
                                .selectable_label(
                                    self.sel_bin == Some(m.bin),
                                    t(format!("{}", m.bin)),
                                )
                                .clicked()
                            {
                                pick = Some(m.bin);
                            }
                            ui.label(t(fmt_freq(
                                m.bin as f64 * a.shift + a.params.offset_hz,
                                HZ_DEC,
                            )));
                            ui.label(t(format!("{:+.1}", m.level_db)));
                            ui.label(t(m.modulation.label().to_string()));
                            ui.label(t(format!("{:.2}", m.abs_coh[2])));
                            ui.label(t(format!("{:.2}", m.rel_coh[2])));
                            ui.end_row();
                        }
                    });
            });
        if pick.is_some() {
            self.select_bin(a, pick);
        }
    }

    fn matrix(&mut self, ui: &mut egui::Ui, a: &ChannelAnalysis, h: f32) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Matrix channels × symbols").strong());
            ui.selectable_value(&mut self.matrix_kind, MatrixKind::Amplitude, "Amplitude");
            ui.selectable_value(&mut self.matrix_kind, MatrixKind::Phase, "Phase");
            ui.selectable_value(
                &mut self.matrix_kind,
                MatrixKind::RelPhase,
                "Relative phase",
            );
        });
        let kind_id = self.matrix_kind as u8;
        let key = (self.ch_gen, kind_id);
        let cols = a.nsym.min(MATRIX_COLS);
        if self.matrix_tex.as_ref().is_none_or(|(k, _)| *k != key) {
            let m = a.matrix(self.matrix_kind);
            let lut = sa_render::Palette::parse("inferno")
                .unwrap_or_default()
                .lut();
            let mut px = Vec::with_capacity(cols * a.nbins);
            // Row 0 at the top = highest bin.
            for j in (0..a.nbins).rev() {
                for c in 0..cols {
                    let k = c * a.nsym / cols;
                    let v = m[j * a.nsym + k];
                    let col = match self.matrix_kind {
                        MatrixKind::Amplitude => {
                            let t = ((v + 24.0) / 30.0).clamp(0.0, 1.0);
                            let l = lut[(t * 255.0) as usize];
                            Color32::from_rgb(l[0], l[1], l[2])
                        }
                        _ => phase_color(v),
                    };
                    px.push(col);
                }
            }
            let img = ColorImage::new([cols.max(1), a.nbins.max(1)], px);
            self.matrix_tex = Some((
                key,
                ui.ctx().load_texture(
                    format!("ofdm_mx{}", self.id),
                    img,
                    egui::TextureOptions::NEAREST,
                ),
            ));
        }
        let size = Vec2::new(ui.available_width(), h.max(60.0));
        let (resp, painter) = ui.allocate_painter(size, Sense::click());
        let rect = resp.rect;
        // The channels of the spectrum's view (U-11): zoomed and panned together; the margin
        // bins of the spectrum have no rows here.
        let (v0, v1) = self.chan_view(a);
        let mv = matrix_view((v0, v1), a.bin_lo, a.nbins);
        let row_y = |c: f64, (m0, m1): (f64, f64)| {
            rect.bottom() - ((c - m0) / (m1 - m0)) as f32 * rect.height()
        };
        painter.rect_filled(rect, 0.0, Color32::from_rgb(12, 14, 30));
        if let (Some((_, t)), Some((m0, m1))) = (&self.matrix_tex, mv) {
            let mlo = a.bin_lo as f64 - 0.5;
            let nb = a.nbins.max(1) as f64;
            painter.image(
                t.id(),
                rect,
                Rect::from_min_max(
                    Pos2::new(0.0, (1.0 - (m1 - mlo) / nb) as f32),
                    Pos2::new(1.0, (1.0 - (m0 - mlo) / nb) as f32),
                ),
                Color32::WHITE,
            );
        }
        // Current symbol and selected channel.
        let x = rect.left() + (self.cur_symbol as f32 + 0.5) / a.nsym.max(1) as f32 * rect.width();
        painter.line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            Stroke::new(1.0, Color32::WHITE.gamma_multiply(0.6)),
        );
        if let (Some(b), Some(m)) = (self.sel_bin, mv) {
            let y = row_y(b as f64, m);
            if (rect.top()..=rect.bottom()).contains(&y) {
                painter.line_segment(
                    [Pos2::new(rect.left(), y), Pos2::new(rect.left() + 8.0, y)],
                    Stroke::new(2.0, RED),
                );
            }
        }
        // Cursor (U-14): a click on a cell selects its symbol and channel.
        if mv.is_some() {
            crate::plot_cursor::apply(ui.ctx(), resp.hover_pos().map(|_| PlotHit::Clickable), None);
        }
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
            && let Some((m0, m1)) = mv
        {
            let k = ((p.x - rect.left()) / rect.width() * a.nsym as f32) as usize;
            let c = m0 + f64::from((rect.bottom() - p.y) / rect.height().max(1.0)) * (m1 - m0);
            self.cur_symbol = k.min(a.nsym.saturating_sub(1));
            let b = (c.round() as i64).clamp(a.bin_lo, a.bin_lo + a.nbins as i64 - 1);
            self.select_bin(a, Some(b));
        }
        // Wheel / trackpad (U-10, U-11): the channel axis is vertical here (bins upwards);
        // the pointer's bin stays put while zooming.
        let w = crate::plot_util::read_wheel(ui, ui.rect_contains_pointer(rect));
        if !w.is_idle() {
            let w = Wheel { pan: -w.pan, ..w };
            let anchor = ui.ctx().pointer_hover_pos().map_or(0.5, |p| {
                f64::from((rect.bottom() - p.y) / rect.height().max(1.0))
            });
            match mv {
                // Zoom / pan the matrix's own rows: the row under the pointer stays put.
                Some(m) => {
                    let full = spectrum_full(a);
                    let mfull = matrix_view(full, a.bin_lo, a.nbins).unwrap_or(full);
                    self.ch_view = matrix_nav(m, full, mfull, &w, anchor, rect.height());
                }
                None => self.chan_wheel(a, &w, 0.5, rect.height()),
            }
        }
        self.ch_rects.matrix = rect;
        resp.on_hover_text(format!(
            "Channels (bins {}…{}, bottom → top) × symbols (0…{}, left → right); click: symbol and \
             channel. Pilots are the steady rows (O-36). Scroll: pan the channels; pinch or \
             ⌘/Ctrl + wheel: zoom them (with the spectrum)",
            a.bin_lo,
            a.bin_lo + a.nbins as i64 - 1,
            a.nsym.saturating_sub(1)
        ));
    }
}

fn adp_min() -> usize {
    ofdm::adp::MIN_BLOCK
}

/// Cyclic colour of a phase (rad).
fn phase_color(ph: f32) -> Color32 {
    let h = (ph / std::f32::consts::TAU).rem_euclid(1.0) * 6.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    Color32::from_rgb((r * 220.0) as u8, (g * 220.0) as u8, (b * 220.0) as u8)
}

/// A `DragValue` of a high-precision value: shown rounded, but edited as text with full
/// precision, so leaving the field unchanged (Esc or a click elsewhere) never rounds the
/// value. egui 0.37 commits the edit text once more on the frame after the focus is lost, so a
/// rounded edit text would replace the value with its rounding.
fn precise_value(ui: &mut egui::Ui, dv: egui::DragValue<'_>) -> egui::Response {
    // The DragValue takes the next auto id: in text edit while it has the focus.
    let id = ui.next_auto_id();
    let editing = ui.memory(|m| m.has_focus(id));
    let dv = if editing {
        dv.custom_formatter(|v, _| format!("{v}"))
    } else {
        dv
    };
    ui.add(dv)
}

/// `± U` with a finite uncertainty, "± n/a" otherwise.
fn pm(u: f64) -> String {
    if u.is_finite() {
        format!("± {u:.4}")
    } else {
        "± n/a".to_string()
    }
}

/// Amber (weak) or red (none) banner of the ADP reliability; nothing when reliable.
fn reliability_banner(ui: &mut egui::Ui, r: &ofdm::OfdmAdpResult) {
    let Some(msg) = r.reliability.message(r.am) else {
        return;
    };
    let c = if r.reliability == ofdm::OfdmReliability::Weak {
        AMBER
    } else {
        RED
    };
    ui.label(RichText::new(format!("⚠ {msg}")).color(c).strong());
}

/// `n/d` with positive integers.
fn parse_fraction(s: &str) -> Option<(u64, u64)> {
    let (n, d) = s.trim().split_once('/')?;
    let (n, d) = (n.trim().parse::<u64>().ok()?, d.trim().parse::<u64>().ok()?);
    (n > 0 && d > 0).then_some((n, d))
}

/// Armed-state label next to the ADP button / Resample: the K assumed by the next ADP.
fn armed_text(k: Option<(u64, u64)>) -> RichText {
    match k {
        Some((n, d)) => RichText::new(format!("armed: assume K = {n}/{d}"))
            .color(AMBER)
            .strong(),
        None => RichText::new("no K assumed").weak(),
    }
}

/// Banner text while ADP's offset rests on an assumed K, or when the assumed K added no
/// precision and the CP value was kept (`None` otherwise).
fn assumed_banner_text(r: &ofdm::OfdmAdpResult) -> Option<String> {
    if let Some(msg) = &r.assumed_no_gain {
        let mut m = msg.clone();
        if let Some(c) = m.get(..1) {
            let up = c.to_uppercase();
            m.replace_range(..1, &up);
        }
        return Some(format!("{m}."));
    }
    let (n, d) = r.assumed_k?;
    let what = if r.rotation_assumed {
        "Offset and rotation assume"
    } else {
        "Offset assumes"
    };
    let cp = if r.offset_coarse_unc_hz.is_finite() {
        format!(
            "{:+.4} ± {:.4} Hz",
            r.offset_coarse_hz, r.offset_coarse_unc_hz
        )
    } else {
        format!("{:+.4} Hz (± n/a)", r.offset_coarse_hz)
    };
    Some(format!(
        "{what} K = {n}/{d} (unverified). Unconditional CP: {cp}."
    ))
}

/// Amber banner of an assumed K (ADP and Channels tabs).
fn assumed_banner(ui: &mut egui::Ui, r: &ofdm::OfdmAdpResult) {
    if let Some(t) = assumed_banner_text(r) {
        ui.label(RichText::new(format!("⚠ {t}")).color(AMBER).strong());
    }
}

/// A modulation label, marked when its QPSK / π/4 split rests on an assumed K.
fn modulation_text(label: &str, assumed: Option<(u64, u64)>) -> String {
    match assumed {
        Some((n, d)) => format!("{label} (assuming K = {n}/{d})"),
        None => label.to_string(),
    }
}

/// Br with its uncertainty; an exactly snapped LS shows as exact, not as float noise.
fn br_text(br: f64, unc: f64) -> String {
    if !unc.is_finite() {
        format!("{br:.6} Bd  (± n/a)")
    } else if unc <= 1e-12 * br {
        format!("{br:.6} Bd  (exact: LS snapped)")
    } else {
        format!("{br:.6} Bd  (± {unc:.1e})")
    }
}

/// The window's buttons for the tours (X-1, "Do it for me").
impl OfdmWin {
    /// ADP tab ▸ ADP.
    pub fn press_adp(&mut self) {
        self.tab = Tab::Adp;
        self.start_adp();
    }

    /// Calculator K ▸ List of K.
    pub fn press_list_of_k(&mut self) {
        self.tab = Tab::CalcK;
        self.run_k_list();
    }

    /// Channels of the candidate (as a double-click on it).
    pub fn press_channels(&mut self) {
        self.chp = self.channel_params_from_candidate();
        self.tab = Tab::Channels;
        self.start_channels();
    }

    /// List of K has a result.
    pub fn has_k_list(&self) -> bool {
        self.k_list.is_some()
    }

    /// The channel analysis has a result.
    pub fn has_channels(&self) -> bool {
        self.ch.is_some()
    }
}

/// What the U-11 app tests read from the Channels tab.
#[cfg(test)]
#[derive(Debug, Clone)]
pub(crate) struct ChProbe {
    pub sel_bin: Option<i64>,
    /// The zoomed view (`None` = all channels).
    pub view: Option<(f64, f64)>,
    pub full: (f64, f64),
    pub bins: Vec<i64>,
    pub plot: Rect,
    pub scale: Rect,
    pub bar: Rect,
    pub matrix: Rect,
    pub reset: Rect,
    pub labels: bool,
    pub cur_symbol: usize,
    pub slider: Option<egui::Id>,
    /// The bin coordinates of the matrix rows (bin `b` spans `b ± 0.5`).
    pub rows: (f64, f64),
}

#[cfg(test)]
impl OfdmWin {
    pub(crate) fn ch_probe(&self) -> Option<ChProbe> {
        let a = self.ch.as_ref()?;
        let r = self.ch_rects;
        Some(ChProbe {
            sel_bin: self.sel_bin,
            view: self.ch_view,
            full: spectrum_full(a),
            bins: a.channel_bins.clone(),
            plot: r.plot,
            scale: r.scale,
            bar: r.bar,
            matrix: r.matrix,
            reset: r.reset,
            labels: r.labels,
            cur_symbol: self.cur_symbol,
            slider: r.slider,
            rows: (
                a.bin_lo as f64 - 0.5,
                a.bin_lo as f64 + a.nbins as f64 - 0.5,
            ),
        })
    }
}

/// The triangle map zoomed from `spp` to `new` samples/px (U-10): the pan (relative to the
/// apex-centred view of [`OfdmWin::triangle_panel`]) that keeps the sample at point `x` of the
/// view starting at `v0` (the first sample actually shown) at the same point.
fn tri_pan_for_zoom(v0: f64, spp: f32, new: f32, x: f64, apex: f64, width: f32, nv: usize) -> f64 {
    let v0_new = v0 + x * f64::from(spp - new);
    let centred = apex - f64::from(width * new) / 2.0;
    (v0_new - centred).rem_euclid(nv.max(1) as f64)
}

// ------------------------------------------------------------------ Channels: keys and zoom

/// Smallest visible channel span, bins (U-11).
const MIN_CHAN_SPAN: f64 = 4.0;
/// Space between two bin labels of the channel scale, points.
const LABEL_GAP: f32 = 4.0;
/// Fewer points per visible channel than this: the labels are not even laid out.
const MIN_LABEL_PX: f32 = 6.0;

/// Screen rectangles of the Channels tab's last frame (U-11 pointer tests); `labels`: the bin
/// numbers were drawn.
#[derive(Debug, Clone, Copy)]
struct ChRects {
    plot: Rect,
    scale: Rect,
    bar: Rect,
    matrix: Rect,
    reset: Rect,
    labels: bool,
    /// The Symbol slider.
    slider: Option<egui::Id>,
}

impl Default for ChRects {
    fn default() -> Self {
        ChRects {
            plot: Rect::NOTHING,
            scale: Rect::NOTHING,
            bar: Rect::NOTHING,
            matrix: Rect::NOTHING,
            reset: Rect::NOTHING,
            labels: false,
            slider: None,
        }
    }
}

/// A channel-selection key (U-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChanStep {
    /// ← : the next lower channel.
    Prev,
    /// → : the next higher channel.
    Next,
    /// Home: the lowest channel.
    First,
    /// End: the highest channel.
    Last,
}

/// The channel selected by `step` from `cur` among the ascending `bins` (U-11): clamped at
/// both ends (no wrap); from a bin that is not a channel (a click on a gap, a stale
/// selection), ←/→ go to the nearest channel below / above it. `None` only without channels.
fn step_channel(bins: &[i64], cur: Option<i64>, step: ChanStep) -> Option<i64> {
    let (&first, &last) = (bins.first()?, bins.last()?);
    let Some(c) = cur else {
        return Some(match step {
            ChanStep::Prev | ChanStep::Last => last,
            ChanStep::Next | ChanStep::First => first,
        });
    };
    Some(match step {
        ChanStep::First => first,
        ChanStep::Last => last,
        ChanStep::Prev => bins.iter().rev().copied().find(|&b| b < c).unwrap_or(first),
        ChanStep::Next => bins.iter().copied().find(|&b| b > c).unwrap_or(last),
    })
}

/// Bins `lo..=hi` of the Channels spectrum: the stored bins ± 4, inside the FFT.
fn spectrum_bins(a: &ChannelAnalysis) -> (i64, i64) {
    let bin0 = -((a.params.lu / 2) as i64);
    let lo = (a.bin_lo - 4).max(bin0);
    let hi = (a.bin_lo + a.nbins as i64 + 4).min(bin0 + a.params.lu as i64 - 1);
    (lo, hi.max(lo))
}

/// The whole channel axis in bin coordinates (bin `b` spans `b ± 0.5`).
fn spectrum_full(a: &ChannelAnalysis) -> (f64, f64) {
    let (lo, hi) = spectrum_bins(a);
    (lo as f64 - 0.5, hi as f64 + 0.5)
}

/// Smallest span of the channel view: [`MIN_CHAN_SPAN`] bins, at most the whole axis.
fn min_chan_span(full: (f64, f64)) -> f64 {
    MIN_CHAN_SPAN.min(full.1 - full.0)
}

/// The channel view after a wheel / pinch gesture (U-10 rule via [`nav_range`]): zoom around
/// `anchor` (fraction of the view), pan by points of a `px`-point view; stays inside `full`
/// with at least [`MIN_CHAN_SPAN`] bins.
fn chan_nav(view: (f64, f64), full: (f64, f64), w: &Wheel, anchor: f64, px: f32) -> (f64, f64) {
    nav_range(view, full, min_chan_span(full), w, anchor, px)
}

/// The view moved (not resized) so that channel `bin` is inside it (U-11), then kept inside
/// `full`.
fn keep_visible(view: (f64, f64), full: (f64, f64), bin: i64) -> (f64, f64) {
    let (lo, hi) = view;
    let (b0, b1) = (bin as f64 - 0.5, bin as f64 + 0.5);
    let d = if b0 < lo {
        b0 - lo
    } else if b1 > hi {
        b1 - hi
    } else {
        0.0
    };
    clamp_range((lo + d, hi + d), full, 0.0)
}

/// The part of the channel view that has matrix rows (bins `bin_lo..bin_lo + nbins`), or
/// `None` when the view shows only the spectrum's margin.
fn matrix_view(view: (f64, f64), bin_lo: i64, nbins: usize) -> Option<(f64, f64)> {
    let m0 = view.0.max(bin_lo as f64 - 0.5);
    let m1 = view.1.min(bin_lo as f64 + nbins as f64 - 0.5);
    (m1 > m0).then_some((m0, m1))
}

/// The channel view after a wheel / pinch gesture over the matrix (U-11). The gesture acts on
/// the rows the matrix shows (`m`, inside its rows `mfull`), so the row at `anchor` (fraction
/// from the bottom) stays under the pointer even when the spectrum's view includes margin bins
/// without rows; the spectrum then shows the same channels. Zooming out to all rows gives all
/// channels (`None`, the margin bins too).
fn matrix_nav(
    m: (f64, f64),
    full: (f64, f64),
    mfull: (f64, f64),
    w: &Wheel,
    anchor: f64,
    px: f32,
) -> Option<(f64, f64)> {
    let v = nav_range(m, mfull, min_chan_span(mfull), w, anchor, px);
    let all = v == mfull && (w.zoom_x < 1.0 || m == mfull);
    (!all && v != full).then_some(v)
}

/// `true` when labels of widths `ws` centred at the ascending `xs` do not overlap, with `gap`
/// points between neighbours (U-11: all bin numbers or none).
fn labels_fit(xs: &[f32], ws: &[f32], gap: f32) -> bool {
    xs.windows(2)
        .zip(ws.windows(2))
        .all(|(x, w)| x[1] - x[0] >= (w[0] + w[1]) / 2.0 + gap)
}

/// Tester's U-11 tests (keys, zoom, bin numbers on `sa gen` OFDM signals).
#[cfg(test)]
mod u11_tester_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// U-11: ←/→ step through the channels (gaps skipped), clamped at both ends; Home/End
    /// give the extremes; a selection off the channels steps to the nearest one.
    #[test]
    fn channel_selection_clamps() {
        let bins = [-12, -11, -10, -5, 3, 4];
        let s = |cur, st| step_channel(&bins, cur, st);
        assert_eq!(s(Some(-11), ChanStep::Next), Some(-10));
        assert_eq!(s(Some(-10), ChanStep::Next), Some(-5), "gap skipped");
        assert_eq!(s(Some(-5), ChanStep::Prev), Some(-10));
        assert_eq!(s(Some(4), ChanStep::Next), Some(4), "clamped at the top");
        assert_eq!(
            s(Some(-12), ChanStep::Prev),
            Some(-12),
            "clamped at the bottom"
        );
        assert_eq!(s(Some(3), ChanStep::First), Some(-12));
        assert_eq!(s(Some(-11), ChanStep::Last), Some(4));
        // Not a channel: the nearest one in the direction of the key.
        assert_eq!(s(Some(0), ChanStep::Next), Some(3));
        assert_eq!(s(Some(0), ChanStep::Prev), Some(-5));
        assert_eq!(s(Some(100), ChanStep::Next), Some(4));
        assert_eq!(s(Some(-100), ChanStep::Prev), Some(-12));
        assert_eq!(s(None, ChanStep::Next), Some(-12));
        assert_eq!(s(None, ChanStep::Prev), Some(4));
        assert_eq!(step_channel(&[], Some(1), ChanStep::Next), None);
    }

    /// U-11: the selected channel scrolls into view; the span is kept, the view stays inside
    /// the axis.
    #[test]
    fn keep_visible_scrolls_minimally() {
        let full = (-20.5, 20.5);
        // Inside: unchanged.
        assert_eq!(keep_visible((-5.5, 4.5), full, 0), (-5.5, 4.5));
        // Right of the view: the view ends just after it.
        assert_eq!(keep_visible((-5.5, 4.5), full, 7), (-2.5, 7.5));
        // Left of the view: it starts just before it.
        assert_eq!(keep_visible((-5.5, 4.5), full, -9), (-9.5, 0.5));
        // Near the end of the axis: clamped, span kept.
        assert_eq!(keep_visible((0.5, 10.5), full, 20), (10.5, 20.5));
        assert_eq!(keep_visible((0.5, 10.5), full, -20), (-20.5, -10.5));
    }

    /// U-11: the bin numbers are shown only when no two overlap.
    #[test]
    fn labels_fit_without_overlap() {
        assert!(labels_fit(&[], &[], LABEL_GAP));
        assert!(labels_fit(&[10.0], &[30.0], LABEL_GAP));
        // Centres 20 apart, labels 12 wide: 12 + 4 ≤ 20.
        assert!(labels_fit(&[0.0, 20.0, 40.0], &[12.0, 12.0, 12.0], 4.0));
        // A wider label between them collides.
        assert!(!labels_fit(&[0.0, 20.0, 40.0], &[12.0, 30.0, 12.0], 4.0));
        // Exactly touching with the gap still fits.
        assert!(labels_fit(&[0.0, 16.0], &[12.0, 12.0], 4.0));
        assert!(!labels_fit(&[0.0, 15.9], &[12.0, 12.0], 4.0));
    }

    /// U-11: zoom around the pointer and pan never leave the axis nor go below
    /// [`MIN_CHAN_SPAN`]; the matrix shows the part of the view that has rows.
    #[test]
    fn channel_zoom_clamps() {
        let full = (-20.5, 20.5);
        let zoom = |f: f64| Wheel {
            zoom_x: f,
            ..Wheel::default()
        };
        let pan = |p: f32| Wheel {
            pan: p,
            ..Wheel::default()
        };
        // ×4 around the centre: 41 → 10.25 bins, centred.
        let v = chan_nav(full, full, &zoom(4.0), 0.5, 400.0);
        assert!((v.1 - v.0 - 10.25).abs() < 1e-9 && (v.0 + v.1).abs() < 1e-9);
        // Huge zoom: the minimum span, around the anchor's bin.
        let v = chan_nav(full, full, &zoom(1e6), 0.75, 400.0);
        assert!((v.1 - v.0 - MIN_CHAN_SPAN).abs() < 1e-9);
        // The anchor at 3/4 of the axis: bin coordinate 10.25 stays at 3/4 of the view.
        assert!((v.0 + 0.75 * (v.1 - v.0) - 10.25).abs() < 1e-9, "{v:?}");
        // Zoom out past the axis: all channels.
        assert_eq!(chan_nav((-5.0, 5.0), full, &zoom(0.01), 0.1, 400.0), full);
        // Pans clamp at both ends with the span kept.
        assert_eq!(
            chan_nav((-5.5, 4.5), full, &pan(-1e5), 0.5, 400.0),
            (10.5, 20.5)
        );
        assert_eq!(
            chan_nav((-5.5, 4.5), full, &pan(1e5), 0.5, 400.0),
            (-20.5, -10.5)
        );
        // 40 points of a 400-point view of 10 bins: 1 bin.
        let v = chan_nav((-5.5, 4.5), full, &pan(-40.0), 0.5, 400.0);
        assert!((v.0 + 4.5).abs() < 1e-9 && (v.1 - 5.5).abs() < 1e-9);
        // An axis narrower than the minimum span: the whole axis.
        let tiny = (-1.5, 1.5);
        assert_eq!(chan_nav(tiny, tiny, &zoom(8.0), 0.5, 400.0), tiny);
        // The matrix part of a view (rows of bins −16…15).
        assert_eq!(matrix_view(full, -16, 32), Some((-16.5, 15.5)));
        assert_eq!(matrix_view((0.5, 10.5), -16, 32), Some((0.5, 10.5)));
        assert_eq!(matrix_view((-20.5, -16.5), -16, 32), None);
    }

    /// U-11: a gesture over the matrix acts on its rows: the row under the pointer stays put
    /// although the spectrum's full view has margin bins without rows.
    #[test]
    fn matrix_zoom_keeps_the_row_under_the_pointer() {
        let full = (-20.5, 20.5);
        let mfull = (-16.5, 15.5);
        let zoom = |f: f64| Wheel {
            zoom_x: f,
            ..Wheel::default()
        };
        // ×2 at the bottom row's centre (fraction 0.5/32 from the bottom).
        let a = 0.5 / 32.0;
        let v = matrix_nav(mfull, full, mfull, &zoom(2.0), a, 320.0).expect("zoomed");
        assert!((v.1 - v.0 - 16.0).abs() < 1e-9);
        assert!(((-16.0 - v.0) / (v.1 - v.0) - a).abs() < 1e-9, "{v:?}");
        // Zooming out to all rows: all channels (the margins too).
        assert_eq!(matrix_nav(v, full, mfull, &zoom(0.1), 0.5, 320.0), None);
        // A pan of the full view changes nothing.
        let pan = Wheel {
            pan: 50.0,
            ..Wheel::default()
        };
        assert_eq!(matrix_nav(mfull, full, mfull, &pan, 0.5, 320.0), None);
        // A pan of a zoomed view stays inside the rows.
        let v = matrix_nav((-0.5, 7.5), full, mfull, &pan, 0.5, 320.0).unwrap();
        assert!(
            (v.0 + 1.75).abs() < 1e-9 && (v.1 - 6.25).abs() < 1e-9,
            "{v:?}"
        );
        let far = Wheel {
            pan: 1e6,
            ..Wheel::default()
        };
        assert_eq!(
            matrix_nav((-0.5, 7.5), full, mfull, &far, 0.5, 320.0),
            Some((-16.5, -8.5))
        );
    }

    /// U-10: zooming the triangle map keeps the sample under the pointer, also on the first
    /// zoom from the fitted view (which starts at sample 0, not at the apex centring).
    #[test]
    fn triangle_zoom_keeps_the_pointer_sample() {
        let (nv, width, apex) = (1000usize, 500.0f32, 700.0);
        // Fitted: 2 samples/px from sample 0; the pointer at point 100 = sample 200.
        let pan = tri_pan_for_zoom(0.0, 2.0, 0.5, 100.0, apex, width, nv);
        let v0 = apex - f64::from(width * 0.5) / 2.0 + pan;
        let under = (v0 + 100.0 * 0.5).rem_euclid(nv as f64);
        assert!((under - 200.0).abs() < 1e-9, "{under}");
        // Zoomed already (v0 = 300): zoom in again at point 40.
        let pan = tri_pan_for_zoom(300.0, 0.5, 0.25, 40.0, apex, width, nv);
        let v0 = apex - f64::from(width * 0.25) / 2.0 + pan;
        assert!(((v0 + 40.0 * 0.25).rem_euclid(nv as f64) - 320.0).abs() < 1e-9);
    }

    #[test]
    fn assumed_banner_reads_rotation_assumed() {
        let mut p = sa_gen::OfdmParams::mil39(8000.0).with_duration(8.0);
        p.sample_rate = p.fd;
        let s = Signal::new(sa_gen::ofdm(&p), p.fd, "m");
        let pr = ofdm::prepare(&s, &Selection::default(), &sa_dsp::no_progress).unwrap();
        let mut q = OfdmAdpParams::new(128, 34);
        q.band = pr.band;
        q.assumed_k = Some((17, 64));
        let mut r = ofdm::ofdm_adp(&pr.z, pr.sr, pr.real, &q, &sa_dsp::no_progress).unwrap();
        assert_eq!(r.assumed_k, Some((17, 64)));
        r.rotation_assumed = false;
        let t = assumed_banner_text(&r).unwrap();
        assert!(
            t.starts_with("Offset assumes K = 17/64 (unverified). Unconditional CP: "),
            "{t}"
        );
        r.rotation_assumed = true;
        let t = assumed_banner_text(&r).unwrap();
        assert!(
            t.starts_with("Offset and rotation assume K = 17/64 (unverified)."),
            "{t}"
        );
        r.assumed_k = None;
        assert!(assumed_banner_text(&r).is_none());
        r.assumed_no_gain = Some("assuming K = 21/79 adds no precision at this SNR (x)".into());
        assert_eq!(
            assumed_banner_text(&r).unwrap(),
            "Assuming K = 21/79 adds no precision at this SNR (x)."
        );
    }

    #[test]
    fn assumed_k_texts_read_rotation_assumed() {
        assert_eq!(modulation_text("QPSK/DQPSK", None), "QPSK/DQPSK");
        assert_eq!(
            modulation_text("π/4-DQPSK", Some((17, 64))),
            "π/4-DQPSK (assuming K = 17/64)"
        );
        assert_eq!(
            br_text(43.298284, 1e-17),
            "43.298284 Bd  (exact: LS snapped)"
        );
        assert_eq!(br_text(43.298284, 2e-5), "43.298284 Bd  (± 2.0e-5)");
        assert_eq!(br_text(43.0, f64::NAN), "43.000000 Bd  (± n/a)");
    }

    fn wait(w: &mut OfdmWin) {
        // Generous: a loaded CI runner may take much longer than a desktop.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while std::time::Instant::now() < deadline {
            if w.is_settled() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("OFDM window did not settle");
    }

    /// The chain Find CT → ADP → channels runs in jobs; results replace caches by generation.
    #[test]
    fn auto_chain_and_caches() {
        let p = sa_gen::OfdmParams::test2().with_duration(4.0);
        let s = Signal::new(sa_gen::ofdm(&p), 6400.0, "t2");
        let mut w = OfdmWin::new(1, DocId(1), "t2", s, Selection::default());
        w.set_auto(Auto::Channels);
        wait(&mut w);
        let c = w.cand.expect("candidate");
        assert_eq!((c.lu, c.lg), (80, 16));
        let a = w.adp.clone().expect("adp");
        assert_eq!(a.channels, 30);
        let ch = w.ch.clone().expect("channels");
        assert_eq!(ch.channel_bins.len(), 30);
        let g = w.ch_gen;
        // A failed channel run clears the result and bumps the generation (and the channel
        // zoom, U-11).
        w.ch_view = Some((10.0, 20.0));
        w.clear_channels();
        assert!(w.ch.is_none() && w.ch_gen == g + 1 && w.ch_view.is_none());
        // Triangle cache is keyed by its inputs (computed in a job).
        let tri = |w: &mut OfdmWin| {
            for _ in 0..60_000 {
                if let Some(t) = w.triangle()
                    && w.tri_cache.as_ref().map(|c| c.0) == w.tri_key()
                {
                    return t.0;
                }
                w.poll();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            panic!("no triangle");
        };
        let t1 = tri(&mut w);
        w.set_tri_start(w.tri_start + 96);
        let t2 = tri(&mut w);
        assert!(
            (t1.apex - t2.apex).abs() < 1.0,
            "stepping by a symbol keeps the apex"
        );
        assert!(w.tri_cache.as_ref().unwrap().0.4 == w.tri_start);
        // Calculator K from the ADP result: K = 1/5 at Fd 6400.
        w.run_k_list();
        let l = w.k_list.as_ref().unwrap();
        assert!(l.entries.iter().take(3).any(|e| e.lu == 80 && e.lg == 16));
    }

    /// Review A: stepping by a non-multiple of LS keeps the LU marker on the same absolute
    /// sample and the channel parameters from the triangle (no ADP) point at the true symbol
    /// boundaries: the π/4-DQPSK relative constellation has 4 points.
    #[test]
    fn stepping_by_counts_keeps_the_timing() {
        let p = sa_gen::OfdmParams::test2().with_duration(4.0);
        let s = Signal::new(sa_gen::ofdm(&p), 6400.0, "t2");
        let mut w = OfdmWin::new(1, DocId(1), "t2", s, Selection::default());
        w.set_auto(Auto::FindCt);
        wait(&mut w);
        let c = w.cand.expect("candidate");
        assert_eq!((c.lu, c.lg, c.ls), (80, 16, 96));
        // Useful parts start at 16 + k·96; the marker is LG/4 = 4 samples before.
        let abs_marker = |w: &OfdmWin| w.tri_start as f64 + w.marker.unwrap();
        let m0 = abs_marker(&w).rem_euclid(96.0);
        assert!((m0 - 12.0).abs() <= 1.0, "marker {m0}");
        for step in [37usize, 37 + 5, 250] {
            w.set_tri_start(w.tri_start + step);
            assert!(
                (abs_marker(&w).rem_euclid(96.0) - m0).abs() < 1e-9,
                "marker moved with start"
            );
            wait(&mut w);
            let _ = w.triangle();
            wait(&mut w);
            let t = w.triangle().expect("triangle").0;
            assert!(
                ((w.tri_start as f64 + t.apex).rem_euclid(96.0) - 16.0).abs() <= 1.0,
                "apex at start {}: {}",
                w.tri_start,
                t.apex
            );
            let cp = w.channel_params_from_candidate().unwrap();
            assert!(((cp.timing.rem_euclid(96.0)) - 16.0).abs() <= 1.0, "{cp:?}");
            assert!((cp.backoff - 4.0).abs() <= 1.0, "{cp:?}");
            w.chp = Some(cp);
            w.start_channels();
            wait(&mut w);
            let ch = w.ch.clone().expect("channels");
            assert_eq!(ch.channel_bins.len(), 30);
            let rel = ch.constellation(15, true, 1, 0, None);
            assert_eq!(
                ofdm::channels::angle_clusters(&rel),
                4,
                "start {}",
                w.tri_start
            );
        }
    }

    /// Review C: a cancelled / empty Find CT ends the automatic chain (the window settles).
    #[test]
    fn cancelled_or_empty_chain_settles() {
        let s = Signal::new(vec![0.0f32; 16_000].into(), 8000.0, "silence");
        let mut w = OfdmWin::new(1, DocId(1), "s", s, Selection::default());
        w.set_auto(Auto::Channels);
        wait(&mut w);
        assert!(w.cand.is_none() && w.auto == Auto::None);
        let p = sa_gen::OfdmParams::test2().with_duration(4.0);
        let s = Signal::new(sa_gen::ofdm(&p), 6400.0, "t2");
        let mut w = OfdmWin::new(1, DocId(1), "t2", s, Selection::default());
        wait(&mut w);
        w.set_auto(Auto::Adp);
        if let Some(j) = &w.ct_job {
            j.cancel();
        }
        wait(&mut w);
        assert!(w.auto == Auto::None || w.adp.is_some());
    }

    /// Review N: an ADP result for a candidate that is no longer selected is ignored.
    #[test]
    fn stale_adp_is_ignored() {
        let p = sa_gen::OfdmParams::test2().with_duration(4.0);
        let s = Signal::new(sa_gen::ofdm(&p), 6400.0, "t2");
        let mut w = OfdmWin::new(1, DocId(1), "t2", s, Selection::default());
        w.set_auto(Auto::FindCt);
        wait(&mut w);
        let c = w.cand.unwrap();
        w.start_adp();
        let mut other = c;
        other.lu += 1;
        other.ls += 1;
        w.select(other);
        wait(&mut w);
        assert!(w.adp.is_none(), "stale ADP result applied");
        w.select(c);
        w.start_adp();
        wait(&mut w);
        assert!(w.adp_current().is_some());
    }

    /// Prefill from `SignalParams.ofdm`.
    #[test]
    fn prefill_from_document_params() {
        let p = sa_gen::OfdmParams::test2().with_duration(3.0);
        let s = Signal::new(sa_gen::ofdm(&p), 6400.0, "t2");
        let mut w = OfdmWin::new(1, DocId(1), "t2", s, Selection::default());
        w.prefill(sa_core::OfdmInfo {
            lu: 80,
            lg: 16,
            sr: 6400.0,
            channels: None,
            offset_hz: None,
        });
        wait(&mut w);
        let c = w.cand.expect("prefilled candidate");
        assert_eq!((c.lu, c.lg, c.ls), (80, 16, 96));
        let _ = w.triangle();
        wait(&mut w);
        let m = w.marker.unwrap();
        assert!((m - 12.0).abs() <= 1.0, "marker from the triangle: {m}");
    }

    #[test]
    fn phase_colors_cycle() {
        assert_eq!(phase_color(0.0), phase_color(std::f32::consts::TAU));
        assert_ne!(phase_color(0.0), phase_color(std::f32::consts::PI));
    }

    /// fix5: at SR ≠ Fd (WinDRM-like at 8000 Hz, LS 213.36) with 600 symbols and Find CT only
    /// (no ADP yet), the window finds the true LU and judges the stability at the exact LS
    /// (stable; at the integer LS the 1200-symbol test drifted by hundreds of samples), as
    /// the CLI does.
    #[test]
    fn find_ct_600_symbols_and_exact_ls_stability_at_sr_ne_fd() {
        let mut p = sa_gen::OfdmParams::windrm(8000.0).with_duration(18.0);
        p.seed = 3;
        let s = Signal::new(sa_gen::add_awgn(&sa_gen::ofdm(&p), 20.0, 4), 8000.0, "drm");
        let ls_t = p.ls() as f64 * 8000.0 / p.fd;
        let lu_t = p.lu as f64 * 8000.0 / p.fd;
        let mut w = OfdmWin::new(1, DocId(1), "drm", s, Selection::default());
        w.apply_kv("symbols", "600");
        w.set_auto(Auto::FindCt);
        wait(&mut w);
        let c = w.cand.expect("candidate");
        assert!((c.lu as f64 - lu_t).abs() < 1.0, "{c:?}");
        assert!((c.ls_frac - ls_t).abs() < 0.02, "{c:?} vs {ls_t}");
        assert!(w.adp.is_none());
        let _ = w.triangle();
        wait(&mut w);
        let (t, st) = w.triangle().expect("triangle");
        assert!((t.ls - ls_t).abs() < 0.02, "map LS {}", t.ls);
        let st = st.expect("stability");
        assert!((st.ls - ls_t).abs() < 0.01, "{st:?}");
        assert!(st.stable, "{st:?}");
    }

    /// U-14: the FFT spectrum (a click selects the nearest channel) and the matrix (a click
    /// selects a cell) show the pointing hand; outside them the cursor is not set.
    #[test]
    fn channels_tab_cursor_is_a_pointing_hand() {
        use crate::ui_kit::harness::Harness;
        let p = sa_gen::OfdmParams::test2().with_duration(4.0);
        let s = Signal::new(sa_gen::ofdm(&p), 6400.0, "t2");
        let mut w = OfdmWin::new(1, DocId(1), "t2", s, Selection::default());
        w.set_auto(Auto::Channels);
        wait(&mut w);
        assert!(w.ch.is_some(), "channels");
        w.tab = Tab::Channels;
        let mut h = Harness::new();
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui);
        };
        for _ in 0..3 {
            h.frame(Vec::new(), &mut f);
        }
        let ChRects {
            plot: spec,
            scale,
            matrix,
            ..
        } = w.ch_rects;
        assert!(
            spec.is_positive() && matrix.is_positive(),
            "{spec:?} {matrix:?}"
        );
        let mut f = |ui: &mut egui::Ui| {
            let _ = w.ui(ui);
        };
        for (p, want) in [
            (spec.center(), egui::CursorIcon::PointingHand),
            (scale.center(), egui::CursorIcon::PointingHand),
            (matrix.center(), egui::CursorIcon::PointingHand),
            (Harness::nowhere(), egui::CursorIcon::Default),
        ] {
            h.frame(vec![egui::Event::PointerMoved(p)], &mut f);
            h.frame(Vec::new(), &mut f);
            assert_eq!(h.cursor, want, "at {p:?}");
        }
    }
}
