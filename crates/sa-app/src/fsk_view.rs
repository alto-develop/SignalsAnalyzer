//! FSK-2 (D-1…D-4) and universal MFSK (D-10…D-14) demodulator window, laid out as SA's
//! `SA - MFSK dem` (6.2.3.8, shots item232_1, item192_2; spec §5.4).
//!
//! * **Top bar**, left to right: the input filter group (`RRC` + cut-off combo, α field +
//!   slider — shown as in SA, not available yet) · **BR** field (type, Enter; copied from the
//!   global Br when the window opens, spec §3.3) with columns of ▲/▼ spin buttons, one per
//!   digit (±10, ±1 │ ±0.1 … ±0.00001 Bd) · phase tools: auto phase sync checkbox + `A`
//!   (adopt the automatic phase and switch to manual), `<= Exactly` (fine phase of the
//!   decision instant) and `<= Roughly` (coarse phase, manual mode) sliders · levels (2…256)
//!   and `Raw` (HEX bytes with `x` instead of the default 32-symbol map) · `More ▾` (bit
//!   mapping, invert, differential, format, integrate-and-dump, double half-wave, equal
//!   spacing, Copy / Save / Bit viewer — our extras, D-4, D-12, D-14).
//! * **Level display** (black): the values around every decision instant as green → yellow
//!   → white dot clouds, one column per `bits per pixel` symbols, one band per level; the
//!   white lines are the lines of solution (FSK-2: the decision line, draggable, D-3), the
//!   blue ▶ markers on the left edge sit on the extreme levels and can be dragged, inner level
//!   lines too (D-10); level numbers in a black column on the right. The right scroll bar is the brightness,
//!   the bottom one moves through the symbols. The popup switches the display to the eye
//!   diagram (D-13), the signal trace with the zero-beat lines (D-1) or the histogram of the
//!   levels at the sync instants with per-level statistics (D-3).
//! * **Text output** on the right (cyan on black): `SA - MFSK dem`, Levels, Fd, Br, Data as,
//!   Data (popup: Copy, Save, Bit viewer).
//! * **Bottom bar**: X scale `< ◀ [bits/pixel] ▶ >` (1…1000; the automatic fit
//!   is shown with its fractional value and marked `auto`), vertical zoom, progress, filter
//!   start / back to initial (shown as in SA, not available), `D` = output the bit stream
//!   (opens the bit viewer, D-30).

use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use egui_plot::{HLine, Line, Plot, PlotPoints, Points, VLine};
use sa_analysis::fsk::{self, BitMapping, FskDemodParams, FskDemodResult, demod};
use sa_analysis::phaseplane::BitFormat;
use sa_core::{DocId, Selection, Signal, SignalParams};
use std::sync::Arc;

use sa_jobs::{JobHandle, JobOutcome};

use crate::info_overlay::{DEFAULT_BR, Shared};
use crate::plot_cursor::{PlotDrag, PlotHit};
use crate::ui_kit;

const LEVEL: Color32 = Color32::from_rgb(90, 150, 255);
const EXTREME: Color32 = Color32::from_rgb(240, 70, 70);
const DECISION: Color32 = Color32::from_rgb(250, 210, 50);
const TRACE: Color32 = Color32::from_rgb(110, 220, 120);
const MARKER: Color32 = Color32::from_rgb(40, 90, 255);
const TEXT: Color32 = Color32::from_rgb(0, 230, 230);
/// Integrate-and-dump window set by the APCO-25 preset (C4FM SER 0.101 → 0.039 at 16 dB).
const APCO25_INTEGRATE: f64 = 0.5;
/// Largest X scale, symbols per pixel (SA: "max value 1000 bits per pixel").
const MAX_BPP: usize = 1000;
/// Width of the level-number column on the right of the level display: the dot clouds stop
/// before it, so the numbers stand on black as in SA (shots item232_1, item192_2).
const NUM_W: f32 = 40.0;
/// Most symbols drawn into one level-display image (caps bits/pixel × width).
const MAX_IMG_SYMBOLS: usize = 2_000_000;
/// Steps of the BR spin columns: 2 columns, then 5 (one per decimal shown).
const BR_STEPS: [&[f64]; 2] = [&[10.0, 1.0], &[0.1, 0.01, 0.001, 0.0001, 0.00001]];

/// Actions for the app.
#[derive(Debug, Clone)]
pub enum FskAction {
    /// Open the bit viewer with these bits.
    BitViewer(Vec<u8>, String),
    /// Save data to a file chosen by the user (`ext` suggestion).
    Save(Vec<u8>, &'static str),
    /// Run the Phase detector (function 17) on the document's current V × H selection and
    /// open an FSK dem with `levels` (and BR `br`) on its output, replacing this window.
    PhaseDetector { levels: u32, br: f64 },
}

/// Mapping preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum MapPreset {
    Natural,
    Gray,
    Apco25,
    Custom,
}

/// What the display shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum FskDisplay {
    /// SA's level display (dot clouds per symbol).
    Levels,
    /// Eye diagram (D-13).
    Eye,
    /// Discriminator trace with the zero-beat lines and the instants (D-1).
    Trace,
    /// Histogram of the values at the sync instants (D-3).
    Histogram,
}

/// Session state of an FSK-2 / MFSK window (E-5); the demodulation runs again.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FskState {
    sel: Selection,
    params: FskDemodParams,
    preset: MapPreset,
    map_text: String,
    invert: bool,
    differential: bool,
    format: BitFormat,
    pos: usize,
    span: usize,
    bpp: usize,
    bpp_auto: bool,
    vzoom: f64,
    bright: f64,
    display: FskDisplay,
    rrc_alpha: f64,
}

/// A demodulator window.
pub struct FskWin {
    pub id: u64,
    pub doc: DocId,
    doc_title: String,
    pub open: bool,
    sel: Selection,
    signal: Signal,
    pub params: FskDemodParams,
    preset: MapPreset,
    map_text: String,
    invert: bool,
    differential: bool,
    format: BitFormat,
    job: Option<JobHandle<Result<FskDemodResult, String>>>,
    result: Option<Arc<FskDemodResult>>,
    error: Option<String>,
    dirty: bool,
    /// First symbol shown.
    pos: usize,
    /// Symbols of the trace display.
    span: usize,
    /// X scale: symbols per pixel column.
    bpp: usize,
    /// The X scale follows the display width (until the user sets it).
    bpp_auto: bool,
    /// Pinch / Cmd + wheel zoom of the level display collected in octaves (U-10).
    zoom_acc: f64,
    /// The full-view button was pressed (U-3; the trace plot).
    full_now: bool,
    /// Vertical zoom of the level display.
    vzoom: f64,
    /// Brightness of the level display (right scroll bar position 0…0.9).
    bright: f64,
    display: FskDisplay,
    /// Drag of a level / decision line in the trace plot (U-20; Y range frozen meanwhile).
    tr_drag: Option<LvDrag>,
    /// The trace plot's Y range follows the data again (set when a drag there ends).
    tr_reauto: bool,
    /// Transform of the trace plot in the last frame (tests).
    tr_last: Option<egui_plot::PlotTransform>,
    /// A drag ended by a focus loss: no new drag until the button is released.
    drag_block: bool,
    /// Drag in progress in the level display (U-20): what was grabbed and the frozen
    /// vertical mapping.
    lv_drag: Option<LvDrag>,
    /// Value range kept after a level-display drag (U-20), valid while the level lines and
    /// the vertical zoom are the ones of the release.
    lv_view: Option<LvView>,
    status: Option<String>,
    /// Generation of `result` (bumped on every new result or when it is cleared).
    result_gen: u64,
    /// The user changed the integrate window (otherwise it follows the levels' default).
    integrate_set: bool,
    /// Bits of the current result and mapping (computed once per result / mapping change,
    /// never per frame).
    cache: Option<(BitsKey, std::sync::Arc<BitsCache>)>,
    /// Level-display texture and its key.
    tex: Option<egui::TextureHandle>,
    tex_key: Option<TexKey>,
    /// Level-display image being built, with its key.
    lv_job: Option<(TexKey, JobHandle<ColorImage>)>,
    /// Key the display wants now (screenshot mode: settled when the texture has it).
    lv_wanted: Option<TexKey>,
    /// Width of the display in the last frame.
    disp_w: usize,
    /// RRC roll-off of SA's input filter group (not available: shown disabled, cut-off blank).
    rrc_alpha: f64,
    /// What the window was opened on: an I/Q document is not demodulated (SA's FSK dem works
    /// on the phase-detector output in Hz).
    input: fsk::DemodInput,
    /// "Phase detector on the selection" was pressed and its job runs (the button is
    /// disabled: one click, one detector and one new window).
    pub pd_pending: bool,
    /// Buffers of the trace's sinc reconstruction (U-9).
    sinc: crate::plot_util::SincScratch,
}

/// Key of the bit cache: result generation, mapping preset, custom map, invert,
/// differential, format, levels.
type BitsKey = (u64, u8, String, bool, bool, BitFormat, u32);

/// Key of the level-display texture: result generation, first symbol, symbols per pixel,
/// size, view range bits, brightness bits.
type TexKey = (u64, usize, u64, [usize; 2], [u64; 2], u64);

/// Mapped bits of a result, with their text and inversion check.
#[derive(Debug)]
pub(crate) struct BitsCache {
    pub codes: Vec<u32>,
    pub bits: Vec<u8>,
    pub runs: demod::RunStats,
    /// The first [`BITS_SHOWN`] characters in the chosen format.
    pub text: String,
}

/// Characters of the bit stream shown in the window.
pub const BITS_SHOWN: usize = 4000;

/// Tooltip of the "Equal spacing" buttons (next to the level count and in More ▾).
const EQUAL_SPACING_TIP: &str = "Reset the inner level lines to equal spacing";

/// Width of the marker strip at the left edge of the level display (the ▶ markers), points.
const LV_STRIP: f32 = 16.0;
/// Pick distances of the level display (U-20), points: the ▶ markers in the left strip /
/// level-number column, the inner level lines there, any line across the dot clouds, and the
/// FSK-2 decision line. The inner-line distances shrink to a quarter of the line spacing when
/// lines are dense, so a gap for "move all" remains between them.
const PICK_MARKER: f32 = 7.0;
const PICK_LINE_STRIP: f32 = 6.0;
const PICK_LINE_PLOT: f32 = 4.0;
const PICK_DECISION: f32 = 6.0;

/// Largest gap kept between neighbouring level lines while dragging, points at the frozen
/// scale (U-20: lines cannot collapse onto each other). Dense MFSK gets less: half the
/// spacing at the press, at least [`LV_GAP_FLOOR`] (see [`lv_drag_apply`]).
const LV_MIN_GAP: f32 = 6.0;
/// Smallest gap kept between neighbouring level lines, points.
const LV_GAP_FLOOR: f32 = 1.0;
/// Pointer travel that decides which line of an overlapping group a drag takes, points.
const LV_GROUP_DECIDE: f32 = 3.0;
/// Lines closer than this to the nearest one count as one overlapping group, points (at
/// most a quarter of the mean line spacing).
const LV_GROUP_PX: f32 = 2.0;
/// Pointer travel below which a press is a click and changes nothing, points.
const LV_CLICK_PX: f32 = 1.0;
/// Pick distance of the level / decision lines in the trace plot, points.
const PICK_TRACE: f32 = 7.0;

/// What a press in the level display / trace plot grabbed (U-20).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LvGrab {
    /// Level line `i` (ascending; 0 and M − 1 are the ▶ markers).
    Line(usize),
    /// Overlapping level lines `a..=b`: the first few points of motion decide (up takes the
    /// topmost `b`, down the lowest `a`), so lines on top of each other can be pulled apart.
    Group(usize, usize),
    /// The FSK-2 decision line.
    Decision,
    /// All levels together (a press in the marker strip / number column between the ▶).
    All,
    /// Nothing (the press missed every handle).
    Nothing,
}

/// A drag of the level lines (U-20), in the level display or the trace plot.
#[derive(Debug, Clone)]
struct LvDrag {
    grab: LvGrab,
    /// Value range at the press: the mapping stays frozen until the release, so the grabbed
    /// line moves exactly with the pointer.
    view: (f64, f64),
    /// Value per point of the frozen mapping.
    px: f64,
    /// Pointer y and value at the press.
    y0: f32,
    v0: f64,
    /// Parameters at the press (the drag is applied to them, not incrementally).
    p0: FskDemodParams,
    /// The pointer moved more than [`LV_CLICK_PX`]: a drag, not a click.
    moved: bool,
}

impl LvDrag {
    /// Follow the pointer at `y` (value `v` in the frozen mapping): the level-line fields of
    /// `p` become those of the press moved by the drag. Nothing changes until the pointer
    /// moved more than [`LV_CLICK_PX`].
    fn follow(&mut self, p: &mut FskDemodParams, y: f32, v: f64) {
        if (y - self.y0).abs() > LV_CLICK_PX {
            self.moved = true;
        }
        if let LvGrab::Group(a, b) = self.grab
            && (y - self.y0).abs() >= LV_GROUP_DECIDE
        {
            // Up takes the topmost line of the group, down the lowest.
            self.grab = LvGrab::Line(if y < self.y0 { b } else { a });
        }
        if !self.moved {
            return;
        }
        let np = lv_drag_apply(&self.p0, self.grab, v - self.v0, self.view, self.px);
        set_line_fields(p, &np);
    }

    /// The release: a click (no motion) restores the parameters of the press. Returns `true`
    /// when the level lines changed.
    fn end(&self, p: &mut FskDemodParams) -> bool {
        if !self.moved {
            set_line_fields(p, &self.p0);
            return false;
        }
        line_key(p) != line_key(&self.p0)
    }
}

/// Copy the level-line fields (lo, hi, level lines, threshold) of `from` into `p`.
fn set_line_fields(p: &mut FskDemodParams, from: &FskDemodParams) {
    p.lo = from.lo;
    p.hi = from.hi;
    p.level_lines.clone_from(&from.level_lines);
    p.threshold = from.threshold;
}

/// Value range kept after a drag, with the level lines and vertical zoom it is valid for.
#[derive(Debug, Clone)]
struct LvView {
    view: (f64, f64),
    key: LineKey,
    vzoom: f64,
}

/// The parameters that place the level lines: levels, lo, hi, level lines, threshold.
type LineKey = (u32, f64, f64, Option<Vec<f64>>, Option<f64>);

fn line_key(p: &FskDemodParams) -> LineKey {
    (p.levels, p.lo, p.hi, p.level_lines.clone(), p.threshold)
}

/// The decision line drawn and dragged: FSK-2 only, default midway between the markers.
fn decision_line(p: &FskDemodParams) -> Option<f64> {
    (p.levels == 2).then(|| {
        let l = p.lines();
        p.threshold.unwrap_or(0.5 * (l[0] + l[l.len() - 1]))
    })
}

/// The line under `qy` among the level lines at `ys` (ascending values) and the decision
/// line at `dec`: the nearest within its pick distance `tol(i)` (`dec.1` for the decision
/// line, which wins a tie). Lines within [`LV_GROUP_PX`] (at most a quarter of the mean
/// spacing) of the picked one form a [`LvGrab::Group`].
fn pick_line(
    ys: &[f32],
    dec: Option<(f32, f32)>,
    qy: f32,
    tol: impl Fn(usize) -> f32,
) -> Option<LvGrab> {
    let m = ys.len();
    let mut best: Option<(LvGrab, f32)> = None;
    for (i, &y) in ys.iter().enumerate() {
        let d = (y - qy).abs();
        if d <= tol(i) && best.is_none_or(|b| d < b.1) {
            best = Some((LvGrab::Line(i), d));
        }
    }
    if let Some((y, t)) = dec {
        let d = (y - qy).abs();
        if d <= t && best.is_none_or(|b| d <= b.1) {
            best = Some((LvGrab::Decision, d));
        }
    }
    match best? {
        (LvGrab::Line(i), _) => {
            let avg = if m > 1 {
                (ys[0] - ys[m - 1]).abs() / (m - 1) as f32
            } else {
                0.0
            };
            let g = LV_GROUP_PX.min(0.25 * avg);
            let (mut a, mut b) = (i, i);
            while a > 0 && (ys[a - 1] - ys[i]).abs() <= g {
                a -= 1;
            }
            while b + 1 < m && (ys[b + 1] - ys[i]).abs() <= g {
                b += 1;
            }
            Some(if a == b {
                LvGrab::Line(i)
            } else {
                LvGrab::Group(a, b)
            })
        }
        (g, _) => Some(g),
    }
}

/// The level-line parameters after a drag of `grab` by `dv` (pointer value now − at the
/// press) from the parameters at the press `p0`, inside the frozen value range `view` with
/// `px` value units per point (U-20):
/// - a line moves by `dv` (it stays under the pointer), clamped to `view` (a line already
///   outside it does not move further out);
/// - the gap `g` between neighbouring lines is [`LV_MIN_GAP`] points, or half the mean
///   spacing M lines would have over the whole `view` if that is less (dense MFSK), at least
///   [`LV_GAP_FLOOR`] points; it depends on M and the display, not on the current spacing,
///   so repeated drags cannot shrink it;
/// - an inner line stays between its neighbours, at least `g` from each; lines already
///   closer can move apart but not closer;
/// - a ▶ marker scales the lines between it and the other ▶ proportionally (equally spaced
///   lines stay equally spaced, individual lines keep their relative positions; the end
///   lines are exactly lo and hi); a gap that reaches `g` (or its size at the press, if
///   smaller) stops shrinking and the lines pack against the moving marker, which stops
///   when every gap has, so the markers never cross; a fully collapsed stack (all lines on
///   one value) only loses the moved end line;
/// - the FSK-2 decision line stays between the markers, [`LV_MIN_GAP`] points inside when
///   the span allows; a ▶ marker moves it only when it pushes it;
/// - `All` shifts lo, hi, the individual lines and the decision line by one Δ, clamped so
///   that none leaves `view`;
/// - `Group` / `Nothing` change nothing (a group is resolved to a line first).
fn lv_drag_apply(
    p0: &FskDemodParams,
    grab: LvGrab,
    dv: f64,
    view: (f64, f64),
    px: f64,
) -> FskDemodParams {
    let gap = f64::from(LV_MIN_GAP) * px;
    let floor = f64::from(LV_GAP_FLOOR) * px;
    let mut p = p0.clone();
    let (vlo, vhi) = view;
    let l0 = p0.lines();
    let m = l0.len();
    let (a0, b0) = (l0[0], l0[m - 1]);
    let into_view = |x: f64, x0: f64| x.clamp(vlo.min(x0), vhi.max(x0));
    // Gap between neighbouring lines: [`LV_MIN_GAP`], or half the mean spacing M lines
    // would have over the whole display if less (dense MFSK). It depends on M and the
    // display only, never on the current (perhaps squeezed) spacing, so repeated drags
    // cannot shrink it.
    let g = gap
        .min(0.5 * (vhi - vlo).abs() / (m.max(2) - 1) as f64)
        .max(floor);
    // The decision line inside [lo, hi], `gap` from the markers when the span allows.
    let inside = |t: f64, lo: f64, hi: f64| {
        if hi - lo > 2.0 * gap {
            t.clamp(lo + gap, hi - gap)
        } else {
            t.clamp(lo, hi)
        }
    };
    match grab {
        LvGrab::Nothing | LvGrab::Group(..) => {}
        LvGrab::Decision => {
            let t0 = decision_line(p0).unwrap_or(0.5 * (a0 + b0));
            let t = into_view(t0 + dv, t0);
            p.threshold = Some(if (a0..=b0).contains(&t0) {
                inside(t, a0, b0)
            } else {
                t
            });
        }
        LvGrab::All => {
            let t0 = p0.threshold;
            let mn = t0.map_or(a0, |t| t.min(a0));
            let mx = t0.map_or(b0, |t| t.max(b0));
            let d = dv.clamp((vlo - mn).min(0.0), (vhi - mx).max(0.0));
            p.lo = p0.lo + d;
            p.hi = p0.hi + d;
            p.level_lines = p0
                .level_lines
                .as_ref()
                .map(|l| l.iter().map(|x| x + d).collect());
            p.threshold = t0.map(|t| t + d);
        }
        LvGrab::Line(i) if i == 0 || i + 1 >= m => {
            // A ▶ marker: proportional scaling between the markers ...
            let top = i != 0;
            let x0 = if top { b0 } else { a0 };
            let span0 = b0 - a0;
            let x = into_view(x0 + dv, x0);
            let (a, b) = if top {
                (a0, x.max(a0))
            } else {
                (x.min(b0), b0)
            };
            let mut l: Vec<f64> = if span0 > 0.0 {
                let f = (b - a) / span0;
                l0.iter().map(|l| a + (l - a0) * f).collect()
            } else {
                // A fully collapsed stack: only the moved end line leaves it.
                l0.clone()
            };
            l[0] = a;
            l[m - 1] = b;
            // ... then the gaps that reached `g` (or their size at the press, if smaller) pack
            // against the moving marker, which stops when all of them have.
            let gk = |k: usize| g.min(l0[k] - l0[k - 1]).max(0.0);
            if top {
                for k in 1..m {
                    l[k] = l[k].max(l[k - 1] + gk(k));
                }
            } else {
                for k in (0..m - 1).rev() {
                    l[k] = l[k].min(l[k + 1] - gk(k + 1));
                }
            }
            let (a, b) = (l[0], l[m - 1]);
            p.lo = a;
            p.hi = b;
            if p0.level_lines.is_some() {
                p.level_lines = Some(l);
            }
            // The decision line moves only when the marker pushes it (one gap inside).
            if let Some(t) = p.threshold {
                let room = b - a > 2.0 * gap;
                p.threshold = Some(if top {
                    t.min(if room { b - gap } else { b })
                } else {
                    t.max(if room { a + gap } else { a })
                });
            }
        }
        LvGrab::Line(i) => {
            let x0 = l0[i];
            let lower = (l0[i - 1] + g).min(x0);
            let upper = (l0[i + 1] - g).max(x0);
            let mut l = l0.clone();
            l[i] = into_view(x0 + dv, x0).clamp(lower, upper);
            p.lo = l[0];
            p.hi = l[m - 1];
            p.level_lines = Some(l);
        }
    }
    p
}

impl std::fmt::Debug for FskWin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FskWin")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl FskWin {
    /// New window on the V fragment `sel` of `signal`; `levels` 2 → FSK-2. BR is copied from
    /// the global Br (spec §3.3) only here.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: u64,
        doc: DocId,
        title: &str,
        signal: Signal,
        sel: Selection,
        params: &SignalParams,
        shared: &Shared,
        levels: u32,
        markers: Option<(f64, f64)>,
    ) -> FskWin {
        let br = shared.br_at_open(params).unwrap_or(DEFAULT_BR);
        let levels = levels.clamp(2, demod::MAX_LEVELS);
        let input = fsk::DemodInput::of(&signal, params);
        // Default markers: the 2 % / 98 % quantiles of a decimated copy.
        let (lo, hi) = markers.unwrap_or_else(|| quantiles(&signal, &sel));
        let p = FskDemodParams::new(br, levels, lo, hi);
        FskWin {
            id,
            doc,
            doc_title: title.to_string(),
            open: true,
            sel,
            signal,
            params: p,
            preset: MapPreset::Natural,
            map_text: String::new(),
            invert: false,
            differential: false,
            format: BitFormat::Symbols,
            job: None,
            result: None,
            error: None,
            // An I/Q input is never demodulated (the window shows why and offers the phase
            // detector).
            dirty: input != fsk::DemodInput::Iq,
            pos: 0,
            span: 24,
            bpp: 0,
            bpp_auto: true,
            zoom_acc: 0.0,
            full_now: false,
            sinc: crate::plot_util::SincScratch::default(),
            vzoom: 1.0,
            lv_drag: None,
            lv_view: None,
            bright: 0.3,
            display: FskDisplay::Levels,
            tr_drag: None,
            tr_reauto: false,
            drag_block: false,
            tr_last: None,
            status: None,
            result_gen: 0,
            integrate_set: false,
            cache: None,
            tex: None,
            tex_key: None,
            lv_job: None,
            lv_wanted: None,
            disp_w: 600,
            rrc_alpha: 0.5,
            input,
            pd_pending: false,
        }
    }

    /// Settings a session stores ([`FskState`]).
    pub fn session_state(&self) -> FskState {
        FskState {
            sel: self.sel,
            params: self.params.clone(),
            preset: self.preset,
            map_text: self.map_text.clone(),
            invert: self.invert,
            differential: self.differential,
            format: self.format,
            pos: self.pos,
            span: self.span,
            bpp: self.bpp,
            bpp_auto: self.bpp_auto,
            vzoom: self.vzoom,
            bright: self.bright,
            display: self.display,
            rrc_alpha: self.rrc_alpha,
        }
    }

    /// Restore [`FskWin::session_state`]; demodulates again (not an I/Q input).
    pub fn restore_session(&mut self, st: &FskState) {
        self.sel = st.sel;
        self.params = st.params.clone();
        self.preset = st.preset;
        self.map_text = st.map_text.clone();
        self.invert = st.invert;
        self.differential = st.differential;
        self.format = st.format;
        self.pos = st.pos;
        self.span = st.span.max(1);
        self.bpp = st.bpp;
        self.bpp_auto = st.bpp_auto;
        if st.vzoom.is_finite() && st.vzoom > 0.0 {
            self.vzoom = st.vzoom;
        }
        if st.bright.is_finite() {
            self.bright = st.bright;
        }
        self.display = st.display;
        if st.rrc_alpha.is_finite() {
            self.rrc_alpha = st.rrc_alpha;
        }
        self.dirty = self.input != fsk::DemodInput::Iq;
        self.tex_key = None;
    }

    /// The input check of the window (I/Q / plain real values / phase-detector output).
    pub fn input(&self) -> fsk::DemodInput {
        self.input
    }

    /// No job running.
    pub fn is_settled(&mut self) -> bool {
        self.poll();
        let image_ok = self.display != FskDisplay::Levels
            || self.result.is_none()
            || (self.lv_job.is_none()
                && self.lv_wanted.is_some()
                && self.lv_wanted == self.tex_key);
        self.job.is_none() && !self.dirty && image_ok
    }

    /// Window title (follows the number of levels).
    pub fn title(&self) -> String {
        if self.params.levels == 2 {
            format!("FSK-2 dem: {}", self.doc_title)
        } else {
            format!("MFSK-{} dem: {}", self.params.levels, self.doc_title)
        }
    }

    /// Screenshot mode settings.
    pub fn apply_kv(&mut self, k: &str, v: &str) {
        let num = v.parse::<f64>().ok();
        match k {
            "br" => {
                if let Some(b) = num {
                    self.params.br = b;
                }
            }
            "lo" => self.params.lo = num.unwrap_or(self.params.lo),
            "hi" => self.params.hi = num.unwrap_or(self.params.hi),
            "levels" => {
                if let Some(n) = num {
                    self.params.levels = (n as u32).clamp(2, demod::MAX_LEVELS);
                    if !self.integrate_set {
                        self.params.integrate = demod::default_integrate(self.params.levels);
                    }
                }
            }
            "threshold" => self.params.threshold = num,
            "rectify" => self.params.set_rectify(v != "0"),
            "rect_centre" => self.params.rect_centre = num,
            "map" if v == "apco25" => self.select_apco25(),
            "gray" => self.preset = MapPreset::Gray,
            "pos" => self.pos = num.map_or(0, |n| n as usize),
            "format" => {
                if let Some(f) = BitFormat::parse(v) {
                    self.format = f;
                }
            }
            "display" => {
                self.display = match v {
                    "eye" => FskDisplay::Eye,
                    "trace" => FskDisplay::Trace,
                    "hist" | "histogram" => FskDisplay::Histogram,
                    _ => FskDisplay::Levels,
                }
            }
            "bpp" => {
                self.bpp = num.map_or(0, |n| (n as usize).clamp(1, MAX_BPP));
                self.bpp_auto = self.bpp == 0;
            }
            _ => eprintln!("unknown FSK demodulator key '{k}'"),
        }
        self.dirty = true;
    }

    fn poll(&mut self) {
        if let Some(h) = &mut self.job
            && let Some(o) = h.take_result()
        {
            self.job = None;
            match o {
                JobOutcome::Done(Ok(r)) => self.set_result(r),
                JobOutcome::Done(Err(e)) => {
                    self.error = Some(e);
                    self.clear_result();
                }
                JobOutcome::Panicked(m) => {
                    self.error = Some(format!("internal error: {m}"));
                    self.clear_result();
                }
                JobOutcome::Cancelled => {}
            }
        }
    }

    /// Select the APCO-25 map preset: unless the user set the integrate window, it becomes
    /// [`APCO25_INTEGRATE`] (C4FM SER 0.101 → 0.039 at 16 dB).
    fn select_apco25(&mut self) {
        self.preset = MapPreset::Apco25;
        if !self.integrate_set && self.params.integrate != APCO25_INTEGRATE {
            self.params.integrate = APCO25_INTEGRATE;
            self.dirty = true;
        }
    }

    /// A new result (bit cache invalidated).
    pub(crate) fn set_result(&mut self, r: FskDemodResult) {
        self.result = Some(Arc::new(r));
        self.result_gen += 1;
        self.cache = None;
        self.error = None;
    }

    /// No result (failed run / invalid parameters): the bit cache goes too.
    pub(crate) fn clear_result(&mut self) {
        self.result = None;
        self.result_gen += 1;
        self.cache = None;
    }

    fn start(&mut self) {
        self.dirty = false;
        let (s, sel, p) = (self.signal.clone(), self.sel, self.params.clone());
        if let Err(e) = p.check(s.info.sample_rate) {
            self.error = Some(e);
            self.clear_result();
            self.job = None;
            return;
        }
        self.job = Some(sa_jobs::spawn("FSK demodulator", move |ctx| {
            let prog = crate::loader::job_progress(ctx, 1.0);
            Ok(fsk::demodulate(&s, &sel, &p, &prog).map_err(|e| e.to_string()))
        }));
    }

    /// Bit mapping for `m` levels.
    fn mapping(&self, m: u32) -> Result<BitMapping, String> {
        Ok(BitMapping {
            gray: self.preset == MapPreset::Gray,
            invert: self.invert,
            differential: self.differential,
            custom: match self.preset {
                MapPreset::Apco25 => Some(demod::parse_map(demod::APCO25_MAP, m)?),
                MapPreset::Custom => Some(demod::parse_map(&self.map_text, m)?),
                _ => None,
            },
        })
    }

    /// Bits for the bit viewer (screenshot mode).
    pub fn bits_for_viewer(&mut self) -> Option<Vec<u8>> {
        self.bits().map(|b| b.bits.clone())
    }

    /// Mapped bits of the current result and mapping, cached per (result generation,
    /// mapping, format).
    pub(crate) fn bits(&mut self) -> Option<std::sync::Arc<BitsCache>> {
        // The levels of the result (not the live parameters, which may already be edited
        // while the next run is pending); no result → no bits.
        let levels = self.result.as_ref()?.params.levels;
        let key: BitsKey = (
            self.result_gen,
            self.preset as u8,
            self.map_text.clone(),
            self.invert,
            self.differential,
            self.format,
            levels,
        );
        if let Some((k, c)) = &self.cache
            && *k == key
        {
            return Some(c.clone());
        }
        let map = self.mapping(levels).ok()?;
        let r = self.result.as_ref()?;
        let (codes, bits) = demod::map_symbols(&r.symbols, levels, &map);
        let runs = demod::run_stats(&bits);
        let v = demod::format_bits(
            &bits[..bits.len().min(BITS_SHOWN * 8)],
            &codes[..codes.len().min(BITS_SHOWN)],
            levels,
            self.format,
        );
        let text = String::from_utf8_lossy(&v[..v.len().min(BITS_SHOWN)]).into_owned();
        let c = std::sync::Arc::new(BitsCache {
            codes,
            bits,
            runs,
            text,
        });
        self.cache = Some((key, c.clone()));
        Some(c)
    }

    /// Draw the window. The document's parameters are not followed after the window opened
    /// (SA copies Br only at module start, spec §3.3).
    /// `doc_sel`: the document's current V × H selection (for the phase-detector button).
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        _doc_params: &SignalParams,
        doc_sel: &Selection,
    ) -> Vec<FskAction> {
        self.poll();
        let mut actions = Vec::new();
        let before = self.params.clone();
        self.top_bar(ui, &mut actions);
        if self.params != before {
            self.dirty = true;
        }
        if self.input == fsk::DemodInput::Iq {
            self.dirty = false;
        }
        let _ = self.input_banner(ui, doc_sel, &mut actions);
        // Keep custom lines consistent with the level count.
        if let Some(l) = &self.params.level_lines
            && l.len() != self.params.levels as usize
        {
            self.params.level_lines = None;
        }
        if self.dirty {
            self.start();
        }
        let bottom_h = 28.0;
        let h = (ui.available_height() - bottom_h).max(160.0);
        ui.horizontal(|ui| {
            let text_w = 270.0f32.min(ui.available_width() * 0.35);
            let w = (ui.available_width() - text_w - 6.0).max(200.0);
            let (outer, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
            self.display_area(ui, outer);
            self.text_panel(ui, Vec2::new(text_w, h), &mut actions);
        });
        self.bottom_bar(ui, &mut actions);
        self.end_unseen_drags(ui);
        actions
    }

    /// A release the displays did not see (another display drawn, focus lost) ends a drag
    /// (U-20). Called at the end of every frame.
    fn end_unseen_drags(&mut self, ui: &egui::Ui) {
        let (down, focused) = ui.input(|i| (i.pointer.primary_down(), i.focused));
        // Focus lost with the button down: no new drag from that press until it is
        // released (egui keeps the button down and the press after a focus loss).
        if !down {
            self.drag_block = false;
        } else if !focused && (self.lv_drag.is_some() || self.tr_drag.is_some()) {
            self.drag_block = true;
        }
        if !down || !focused {
            self.end_lv_drag();
            self.end_tr_drag();
        }
    }

    /// The input warning (not a phase-detector output) with the one-click phase detector.
    /// Returns the button's rectangle (tests).
    fn input_banner(
        &mut self,
        ui: &mut egui::Ui,
        doc_sel: &Selection,
        actions: &mut Vec<FskAction>,
    ) -> Option<Rect> {
        let msg = self.input.warning()?;
        let mut rect = None;
        let iq = self.input == fsk::DemodInput::Iq;
        let check = sa_analysis::ops::Operation::new(sa_analysis::ops::OpKind::PhaseDetector)
            .check(&self.signal, doc_sel);
        egui::Frame::new()
            .fill(if iq {
                Color32::from_rgb(90, 20, 10)
            } else {
                Color32::from_rgb(60, 50, 10)
            })
            .inner_margin(egui::Margin::symmetric(6, 3))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(msg)
                            .color(if iq {
                                Color32::from_rgb(255, 150, 110)
                            } else {
                                Color32::from_rgb(250, 220, 120)
                            })
                            .strong(),
                    );
                    let b = ui
                        .add_enabled(
                            check.is_ok() && !self.pd_pending,
                            egui::Button::new(if self.pd_pending {
                                "Phase detector running…"
                            } else {
                                "Phase detector on the selection"
                            }),
                        )
                        .on_hover_text(
                            "Run the Phase detector (function 17) on the document's V × H \
                             selection (H markers on the signal band) and open the FSK dem on \
                             its output in Hz",
                        );
                    let b = match &check {
                        _ if self.pd_pending => b.on_disabled_hover_text(
                            "The phase detector runs; the FSK dem opens on its output",
                        ),
                        Err(e) => b.on_disabled_hover_text(format!(
                            "Set the H markers on the signal band first ({e})"
                        )),
                        Ok(()) => b,
                    };
                    rect = Some(b.rect);
                    if b.clicked() {
                        self.pd_pending = true;
                        actions.push(FskAction::PhaseDetector {
                            levels: self.params.levels,
                            br: self.params.br,
                        });
                    }
                });
            });
        rect
    }

    fn top_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<FskAction>) {
        let group = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
            egui::Frame::group(ui.style())
                .inner_margin(egui::Margin::symmetric(4, 2))
                .show(ui, |ui| add(ui));
        };
        ui.horizontal(|ui| {
            // Input filter group (as in SA; not available yet).
            group(ui, &mut |ui| {
                ui.add_enabled_ui(false, |ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            let mut on = false;
                            ui.checkbox(&mut on, "RRC");
                            // No input filter runs here, so no cut-off is shown (a number
                            // would suggest one is applied).
                            egui::ComboBox::from_id_salt(("fsk_rrc_cut", self.id))
                                .selected_text("")
                                .width(64.0)
                                .show_ui(ui, |_| {});
                        });
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::DragValue::new(&mut self.rrc_alpha)
                                    .min_decimals(2)
                                    .max_decimals(2),
                            );
                            ui.add(
                                egui::Slider::new(&mut self.rrc_alpha, 0.05..=1.0)
                                    .show_value(false),
                            );
                        });
                    });
                })
                .response
                .on_disabled_hover_text(
                    "Input filter of the dem (LPF / RRC, SA 6.2.1.4): not available here — \
                     filter in the WaveForm (▶LPF) before sending the fragment",
                );
            });
            // BR field + spin columns.
            group(ui, &mut |ui| {
                br_control(ui, self.id, &mut self.params.br);
            });
            // Phase tools.
            group(ui, &mut |ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.params.auto_phase, "")
                            .on_hover_text("Automatic phase synchronization (D-2, default on)");
                        let can = self.result.as_ref().is_some_and(|r| r.params.auto_phase);
                        if ui
                            .add_enabled(can, egui::Button::new(RichText::new("A").strong()))
                            .on_hover_text(
                                "Adopt the phase found by the automatic synchronization and \
                                 continue by hand (Roughly / Exactly)",
                            )
                            .clicked()
                            && let Some(r) = &self.result
                        {
                            self.params.phase = r.timing.phase.rem_euclid(1.0);
                            self.params.auto_phase = false;
                        }
                        ui.add(
                            egui::Slider::new(&mut self.params.fine, -0.5..=0.5).show_value(false),
                        )
                        .on_hover_text("Exact phase of the decision instant (±0.5 symbol)");
                        ui.label("<= Exactly");
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(46.0);
                        ui.add_enabled(
                            !self.params.auto_phase,
                            egui::Slider::new(&mut self.params.phase, 0.0..=1.0).show_value(false),
                        )
                        .on_hover_text("Rough phase: position of a symbol boundary (symbols)")
                        .on_disabled_hover_text("Switch the automatic phase off first");
                        ui.label("<= Roughly");
                    });
                });
            });
            // Levels and output format.
            group(ui, &mut |ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.params.levels)
                                    .range(2..=demod::MAX_LEVELS),
                            )
                            .on_hover_text("Number of levels 2…256 (D-10)")
                            .changed()
                            && !self.integrate_set
                        {
                            self.params.integrate = demod::default_integrate(self.params.levels);
                        }
                        // U-20: the reset of dragged inner lines, next to the count.
                        if ui
                            .add_enabled(
                                self.params.levels > 2 && self.params.level_lines.is_some(),
                                egui::Button::new("Equal spacing").small(),
                            )
                            .on_hover_text(EQUAL_SPACING_TIP)
                            .on_disabled_hover_text(EQUAL_SPACING_TIP)
                            .clicked()
                        {
                            self.params.level_lines = None;
                        }
                    });
                    let mut raw = self.format == BitFormat::Hex;
                    if ui
                        .checkbox(&mut raw, "Raw")
                        .on_hover_text(
                            "Raw: HEX bytes separated by x; off: the default 32-symbol map",
                        )
                        .changed()
                    {
                        self.format = if raw {
                            BitFormat::Hex
                        } else {
                            BitFormat::Symbols
                        };
                    }
                });
            });
            ui.menu_button("More ▾", |ui| self.more_menu(ui, actions));
            if self.job.is_some() {
                ui.spinner();
            }
        });
    }

    /// Our extras without a place in SA's toolbars (bit mapping D-14, D-4, integrate, …).
    fn more_menu(&mut self, ui: &mut egui::Ui, actions: &mut Vec<FskAction>) {
        ui.label(RichText::new("Bits").strong());
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.preset, MapPreset::Natural, "Natural");
            ui.selectable_value(&mut self.preset, MapPreset::Gray, "Gray");
            if ui
                .selectable_label(self.preset == MapPreset::Apco25, "APCO-25")
                .on_hover_text(format!(
                    "C4FM dibits from the lowest level: {}. Also sets the integrate window to \
                     {APCO25_INTEGRATE} symbols (unless you changed it): C4FM SER 0.101 → \
                     0.039 at 16 dB",
                    demod::APCO25_MAP
                ))
                .clicked()
            {
                self.select_apco25();
            }
            ui.selectable_value(&mut self.preset, MapPreset::Custom, "Custom map");
        });
        if self.preset == MapPreset::Custom {
            ui.add(
                egui::TextEdit::singleline(&mut self.map_text)
                    .desired_width(180.0)
                    .hint_text("0:10,1:00,2:01,3:11"),
            )
            .on_hover_text("Bits per level (0 = lowest), e.g. 0→10, 1→00, 2→01, 3→11 (D-14)");
        }
        if let Err(e) = self.mapping(
            self.result
                .as_ref()
                .map_or(self.params.levels, |r| r.params.levels),
        ) {
            ui.label(RichText::new(e).color(Color32::from_rgb(255, 160, 80)));
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.invert, "Invert");
            ui.checkbox(&mut self.differential, "Differential");
        });
        ui.horizontal(|ui| {
            ui.label("Format");
            for f in BitFormat::ALL {
                ui.selectable_value(&mut self.format, f, f.label());
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Integrate");
            if ui
                .add(
                    egui::DragValue::new(&mut self.params.integrate)
                        .range(0.0..=0.9)
                        .speed(0.01)
                        .max_decimals(2),
                )
                .on_hover_text(
                    "Integrate-and-dump window around the decision instant, symbols (0 = point \
                     sample). Default 0.5 for FSK-2, 0 for MFSK (close levels). For C4FM / \
                     raised-cosine 4-level FSK at low SNR try 0.5: SER 0.10 → 0.04 at 16 dB. \
                     The level display always shows point samples.",
                )
                .changed()
            {
                self.integrate_set = true;
            }
        });
        let mut rect = self.params.rectify;
        if ui
            .checkbox(&mut rect, "Double half-wave")
            .on_hover_text(
                "Double half-wave detector (D-4): decide on |x − c|, c frozen at the middle of \
                 the markers when switched on; the ±1/±3 levels of C4FM fold into inner/outer — \
                 set the markers on the folded levels",
            )
            .changed()
        {
            self.params.set_rectify(rect);
        }
        if self.params.rectify {
            let mut c = self.params.rect_centre();
            ui.horizontal(|ui| {
                ui.label("c");
                if ui
                    .add(egui::DragValue::new(&mut c).speed(1.0).max_decimals(3))
                    .on_hover_text("Centre of the double half-wave detector (raw domain)")
                    .changed()
                {
                    self.params.rect_centre = Some(c);
                }
            });
        }
        if self.params.levels > 2
            && ui
                .button("Equal spacing")
                .on_hover_text(EQUAL_SPACING_TIP)
                .clicked()
        {
            self.params.level_lines = None;
        }
        ui.separator();
        if let Some(c) = self.bits() {
            ui.label(
                RichText::new(format!("Inversion check: {}", c.runs.summary()))
                    .size(11.0)
                    .weak(),
            );
        }
        self.output_buttons(ui, actions);
        if let Some(r) = &self.result
            && !r.params.rectify
            && r.lines.len() >= 2
        {
            let (b0, b1) = fsk::suggested_band(r.lines[0], r.lines[r.lines.len() - 1], r.params.br);
            ui.label(
                RichText::new(format!(
                    "Tip: phase detector H band {}…{} Hz (tones ± Br/2) gives the lowest \
                     implementation loss",
                    crate::plot_util::fmt_freq(b0, crate::plot_util::HZ_DEC),
                    crate::plot_util::fmt_freq(b1, crate::plot_util::HZ_DEC),
                ))
                .weak()
                .size(11.0),
            );
        }
    }

    /// Copy / Save / Bit viewer.
    fn output_buttons(&mut self, ui: &mut egui::Ui, actions: &mut Vec<FskAction>) {
        let m_res = self
            .result
            .as_ref()
            .map_or(self.params.levels, |r| r.params.levels);
        let Some(c) = self.bits() else {
            return;
        };
        ui.horizontal(|ui| {
            if ui.button("Copy").clicked() {
                let v = demod::format_bits(&c.bits, &c.codes, m_res, self.format);
                ui.ctx().copy_text(String::from_utf8_lossy(&v).into_owned());
                self.status = Some("Copied".into());
                ui.close();
            }
            if ui.button("Save…").clicked() {
                let v = demod::format_bits(&c.bits, &c.codes, m_res, self.format);
                let ext = if self.format == BitFormat::Bytes {
                    "bin"
                } else {
                    "txt"
                };
                actions.push(FskAction::Save(v, ext));
                ui.close();
            }
            if ui
                .button("Bit viewer")
                .on_hover_text("Open the bits in the bit stream viewer (D-30)")
                .clicked()
            {
                actions.push(FskAction::BitViewer(c.bits.clone(), self.title()));
                ui.close();
            }
        });
    }

    /// Value range `(lo, hi)` of the level display: around the level lines and scaled by the
    /// vertical zoom, or the range kept after a drag (U-20) while the lines and the zoom are
    /// the ones of the release.
    fn value_range(&self) -> (f64, f64) {
        if let Some(k) = &self.lv_view
            && k.vzoom == self.vzoom
            && k.key == line_key(&self.params)
        {
            return k.view;
        }
        // Around the lines and the markers (individual lines all on one value from an old
        // session still get the markers' span); everything on one value: ±5 % around it
        // (at least ±1), so the stack can be grabbed and pulled apart (U-20).
        let lines = self.params.lines();
        let (lo, hi) = (
            self.params.lo.min(self.params.hi),
            self.params.lo.max(self.params.hi),
        );
        let (mut a, mut b) = (
            lines.first().copied().unwrap_or(-1.0).min(lo),
            lines.last().copied().unwrap_or(1.0).max(hi),
        );
        let c = 0.5 * (a + b);
        if b - a <= 1e-9 * (1.0 + c.abs()) {
            let s = (0.05 * c.abs()).max(1.0);
            (a, b) = (c - s, c + s);
        }
        let m = f64::from(self.params.levels.max(2));
        let step = ((b - a) / (m - 1.0)).abs().max(1e-9);
        let half = (0.5 * (b - a).abs() + 0.8 * step) / self.vzoom;
        (c - half, c + half)
    }

    fn display_area(&mut self, ui: &mut egui::Ui, outer: Rect) {
        let rect = Rect::from_min_max(
            outer.min,
            Pos2::new(outer.right() - ui_kit::BAR, outer.bottom() - ui_kit::BAR),
        );
        let num_w = if self.display == FskDisplay::Levels {
            NUM_W
        } else {
            0.0
        };
        self.disp_w = (rect.width() - num_w).max(16.0) as usize;
        // Right scroll bar: brightness / contrast.
        ui_kit::scroll_bar_at(
            ui,
            ("fsk_bright", self.id),
            Rect::from_min_max(
                Pos2::new(rect.right(), rect.top()),
                Pos2::new(outer.right(), rect.bottom()),
            ),
            false,
            &mut self.bright,
            0.1,
            1.0,
        );
        // Bottom scroll bar: moving through the symbols.
        let n = self.result.as_ref().map_or(0, |r| r.instants.len());
        let per_page = match self.display {
            FskDisplay::Levels => (self.disp_w as f64 * self.spp()).ceil() as usize,
            _ => self.span,
        };
        let mut pos = self.pos as f64;
        if ui_kit::scroll_bar_at(
            ui,
            ("fsk_nav", self.id),
            Rect::from_min_max(
                Pos2::new(rect.left(), rect.bottom()),
                Pos2::new(rect.right(), outer.bottom()),
            ),
            true,
            &mut pos,
            per_page as f64,
            n.max(1) as f64,
        ) {
            self.pos = pos.round() as usize;
        }
        let resp = ui.interact(
            rect,
            egui::Id::unique(("fsk_disp", self.id)),
            Sense::click_and_drag(),
        );
        // Wheel / trackpad (U-10): scroll moves through the symbols, pinch or Cmd/Ctrl + wheel
        // zooms the X scale by octaves of bits per pixel around the pointer. Inside the
        // signal. (The other displays are plots with the same rule.)
        if self.display == FskDisplay::Levels {
            let w = crate::plot_util::read_wheel(ui, resp.hovered());
            let x = resp
                .hover_pos()
                .map_or(0.0, |p| f64::from((p.x - rect.left()).max(0.0)));
            let (pos, bpp) = levels_nav(
                (self.pos, self.spp()),
                &w,
                &mut self.zoom_acc,
                x,
                self.disp_w as f64,
                n,
            );
            if let Some(b) = bpp {
                self.bpp = b;
                self.bpp_auto = false;
            }
            self.pos = pos;
        }
        resp.context_menu(|ui| {
            for (d, l) in [
                (FskDisplay::Levels, "Levels (SA)"),
                (FskDisplay::Eye, "Eye diagram"),
                (FskDisplay::Trace, "Signal trace"),
                (FskDisplay::Histogram, "Levels at the sync instants"),
            ] {
                if ui.selectable_label(self.display == d, l).clicked() {
                    self.display = d;
                    ui.close();
                }
            }
        });
        match self.display {
            FskDisplay::Levels => self.levels_view(ui, rect, &resp),
            other => {
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                let h = rect.height();
                match other {
                    FskDisplay::Eye => self.eye_plot(&mut child, h),
                    FskDisplay::Trace => self.signal_plot(&mut child, h),
                    _ => self.level_panel(&mut child, h),
                }
            }
        }
        if let Some(e) = &self.error {
            ui.painter_at(rect).text(
                rect.left_bottom() + Vec2::new(8.0, -6.0),
                egui::Align2::LEFT_BOTTOM,
                e,
                egui::FontId::proportional(12.0),
                Color32::from_rgb(255, 120, 90),
            );
        }
    }

    /// SA's level display: dot clouds per symbol, lines of solution, ▶ markers.
    fn levels_view(&mut self, ui: &mut egui::Ui, rect: Rect, resp: &egui::Response) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, Color32::BLACK);
        // While a line is dragged the mapping stays the one of the press (U-20).
        let (vlo, vhi) = self
            .lv_drag
            .as_ref()
            .map_or_else(|| self.value_range(), |d| d.view);
        let y_of = |v: f64| rect.bottom() - ((v - vlo) / (vhi - vlo)) as f32 * rect.height();
        let v_of =
            |y: f32| vlo + f64::from(rect.bottom() - y) / f64::from(rect.height()) * (vhi - vlo);
        // Without a result (running, or invalid parameters such as lo == hi from an old
        // session) the lines and markers stay draggable (U-20); an I/Q input has none.
        let res = self.result.clone();
        match &res {
            Some(r) => self.pos = self.pos.min(r.instants.len().saturating_sub(1)),
            None => {
                p.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    if self.job.is_some() {
                        "demodulating…"
                    } else {
                        ""
                    },
                    egui::FontId::proportional(13.0),
                    Color32::GRAY,
                );
                if self.input == fsk::DemodInput::Iq {
                    return;
                }
            }
        }
        let spp = self.spp();
        let num_x = (rect.right() - NUM_W).max(rect.left() + 16.0);
        self.levels_input(ui, rect, num_x, resp, (vlo, vhi));
        // The dot clouds; the level numbers get the column on the right.
        let img_rect = Rect::from_min_max(
            rect.min,
            Pos2::new(
                (rect.right() - NUM_W).max(rect.left() + 16.0),
                rect.bottom(),
            ),
        );
        let size = [
            (img_rect.width() as usize).max(1),
            (img_rect.height() as usize).max(1),
        ];
        let key: TexKey = (
            self.result_gen,
            self.pos,
            spp.to_bits(),
            size,
            [vlo.to_bits(), vhi.to_bits()],
            self.bright.to_bits(),
        );
        if let Some(r) = &res {
            // The image is built in a job; the old one stays (stretched) until the new one is
            // ready. No rebuild while the window is being resized.
            self.poll_level_image(ui.ctx());
            let resizing =
                ui.input(|i| i.pointer.any_down()) && self.tex_key.is_some_and(|k| k.3 != size);
            self.lv_wanted = Some(key);
            if self.tex_key != Some(key) && self.lv_job.is_none() && !resizing {
                let (s, pos, boost) = (
                    self.signal.clone(),
                    self.pos,
                    (1.0 - self.bright / 0.9) as f32,
                );
                let rr = r.clone();
                self.lv_job = Some((
                    key,
                    sa_jobs::spawn("FSK level display", move |ctx| {
                        ctx.check()?;
                        Ok(level_image(&s, &rr, pos, spp, size, (vlo, vhi), boost))
                    }),
                ));
            }
            if self.lv_job.is_some() {
                ui.ctx().request_repaint();
            }
            if let Some(t) = &self.tex {
                p.image(
                    t.id(),
                    img_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
        }
        // Lines of solution (between the levels; FSK-2: the decision line), drawn from the
        // parameters so a drag shows them live (the demodulation runs on the release).
        let lines = self.params.lines();
        let m = lines.len();
        if let Some(t) = decision_line(&self.params) {
            p.line_segment(
                [
                    Pos2::new(rect.left(), y_of(t)),
                    Pos2::new(rect.right(), y_of(t)),
                ],
                Stroke::new(1.0, Color32::WHITE),
            );
        } else {
            for w in lines.windows(2) {
                let y = y_of(0.5 * (w[0] + w[1]));
                p.line_segment(
                    [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                    Stroke::new(1.0, Color32::WHITE),
                );
            }
        }
        // Level numbers in their own column on the right (on black, as in SA), markers on
        // the left edge.
        let num_size = if m <= 8 { 17.0 } else { 13.0 };
        for (i, &l) in lines.iter().enumerate() {
            let y = y_of(l);
            if m <= 32 {
                p.text(
                    Pos2::new(img_rect.right() + 0.5 * NUM_W, y),
                    egui::Align2::CENTER_CENTER,
                    format!("{i}"),
                    egui::FontId::monospace(num_size),
                    if i % 2 == 0 {
                        Color32::from_rgb(80, 160, 255)
                    } else {
                        Color32::from_rgb(255, 80, 80)
                    },
                );
            }
            if i != 0 && i + 1 != m {
                p.line_segment(
                    [Pos2::new(rect.left(), y), Pos2::new(rect.left() + 14.0, y)],
                    Stroke::new(1.0, LEVEL),
                );
            }
        }
        for v in [lines[0], lines[m - 1]] {
            let y = y_of(v);
            p.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(rect.left(), y - 6.0),
                    Pos2::new(rect.left() + 10.0, y),
                    Pos2::new(rect.left(), y + 6.0),
                ],
                MARKER,
                Stroke::NONE,
            ));
        }
        // Cursor (U-14): resize-vertical on the lines / ▶ markers a drag moves, grab in the
        // marker strip / number column between the ▶ (a drag moves all levels), grabbing
        // while moving them.
        let hit = resp
            .hover_pos()
            .map(|q| match self.lv_pick(q, rect, num_x, (vlo, vhi)) {
                LvGrab::Line(_) | LvGrab::Group(..) | LvGrab::Decision => PlotHit::HMarker,
                LvGrab::All => PlotHit::Pair,
                LvGrab::Nothing => PlotHit::Inert,
            });
        let drag = self.lv_drag.as_ref().and_then(|d| match d.grab {
            LvGrab::Line(_) | LvGrab::Group(..) | LvGrab::Decision => Some(PlotDrag::HMarker),
            LvGrab::All => Some(PlotDrag::Pair),
            LvGrab::Nothing => None,
        });
        crate::plot_cursor::apply(ui.ctx(), hit, drag);
        if let Some(q) = resp.hover_pos() {
            let k = self.pos + (f64::from(q.x - rect.left()) * spp) as usize;
            resp.clone().on_hover_text_at_pointer(format!(
                "symbol {k}, {:.2}  (drag the ▶ markers / lines, between the ▶ at the left \
                 edge: all levels; popup: other displays)",
                v_of(q.y)
            ));
        }
    }

    /// What a press at `q` grabs in the level display (U-20). The handle zones are the
    /// marker strip at the left edge (the ▶) and the level-number column from `num_x`:
    /// there the ▶ markers pick within [`PICK_MARKER`], the inner lines within
    /// [`PICK_LINE_STRIP`], and between the two ▶ away from a line a press grabs all
    /// levels. Across the dot clouds every line picks within [`PICK_LINE_PLOT`]. The FSK-2
    /// decision line picks within [`PICK_DECISION`] everywhere and wins a tie. The
    /// inner-line distances shrink to a quarter of the mean line spacing when lines are
    /// dense. The nearest wins; lines on top of each other form a group the drag direction
    /// resolves ([`pick_line`]).
    fn lv_pick(&self, q: Pos2, rect: Rect, num_x: f32, view: (f64, f64)) -> LvGrab {
        let (vlo, vhi) = view;
        let y_of = |v: f64| rect.bottom() - ((v - vlo) / (vhi - vlo)) as f32 * rect.height();
        let handle = q.x < rect.left() + LV_STRIP || q.x >= num_x;
        let lines = self.params.lines();
        let m = lines.len();
        let ys: Vec<f32> = lines.iter().map(|&l| y_of(l)).collect();
        let avg = (ys[0] - ys[m - 1]).abs() / (m - 1) as f32;
        let inner = if handle {
            PICK_LINE_STRIP
        } else {
            PICK_LINE_PLOT
        }
        .min(0.25 * avg);
        let dec = decision_line(&self.params).map(|t| (y_of(t), PICK_DECISION));
        let tol = |i: usize| match (i == 0 || i + 1 == m, handle) {
            (true, true) => PICK_MARKER,
            (true, false) => PICK_LINE_PLOT,
            (false, _) => inner,
        };
        match pick_line(&ys, dec, q.y, tol) {
            Some(g) => g,
            None if handle && q.y > ys[m - 1].min(ys[0]) && q.y < ys[m - 1].max(ys[0]) => {
                LvGrab::All
            }
            None => LvGrab::Nothing,
        }
    }

    /// Mouse on the level display (U-20): the press picks (at the press position, not after
    /// egui's drag threshold), the vertical mapping `view` is frozen until the release, the
    /// lines follow the pointer every frame, and the demodulation runs once on the release.
    fn levels_input(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        num_x: f32,
        resp: &egui::Response,
        view: (f64, f64),
    ) {
        let (down, press, latest, focused) = ui.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.press_origin(),
                i.pointer.latest_pos(),
                i.focused,
            )
        });
        let h = f64::from(rect.height().max(1.0));
        let v_at =
            |(vlo, vhi): (f64, f64), y: f32| vlo + f64::from(rect.bottom() - y) / h * (vhi - vlo);
        if self.lv_drag.is_none()
            && down
            && focused
            && !self.drag_block
            && resp.is_pointer_button_down_on()
            && let Some(q) = press
        {
            self.lv_drag = Some(LvDrag {
                grab: self.lv_pick(q, rect, num_x, view),
                view,
                px: (view.1 - view.0) / h,
                y0: q.y,
                v0: v_at(view, q.y),
                p0: self.params.clone(),
                moved: false,
            });
        }
        let Some(d) = &mut self.lv_drag else {
            return;
        };
        if let Some(q) = latest {
            let v = v_at(d.view, q.y);
            d.follow(&mut self.params, q.y, v);
        }
        if !down {
            self.end_lv_drag();
        }
    }

    /// End of a level-display drag (release, also unseen: focus lost or the display not
    /// drawn): demodulate once if the lines changed; keep the scale of the drag while every
    /// line still fits it with a margin, otherwise the range is derived from the lines again.
    fn end_lv_drag(&mut self) {
        let Some(d) = self.lv_drag.take() else {
            return;
        };
        if d.end(&mut self.params) {
            self.dirty = true;
            let (a, b) = d.view;
            let pad = 0.02 * (b - a);
            let fits = self
                .params
                .lines()
                .into_iter()
                .chain(decision_line(&self.params))
                .all(|x| x >= a + pad && x <= b - pad);
            self.lv_view = fits.then_some(LvView {
                view: d.view,
                key: line_key(&self.params),
                vzoom: self.vzoom,
            });
        }
    }

    /// End of a trace-plot drag: demodulate once if the lines changed; the plot's Y range
    /// follows the data again.
    fn end_tr_drag(&mut self) {
        let Some(d) = self.tr_drag.take() else {
            return;
        };
        if d.end(&mut self.params) {
            self.dirty = true;
        }
        self.tr_reauto = true;
    }

    /// A finished level-display job becomes the texture.
    fn poll_level_image(&mut self, ctx: &egui::Context) {
        let Some((key, h)) = &mut self.lv_job else {
            return;
        };
        let Some(o) = h.take_result() else {
            return;
        };
        let key = *key;
        self.lv_job = None;
        if let JobOutcome::Done(img) = o {
            match &mut self.tex {
                Some(t) => t.set(img, egui::TextureOptions::NEAREST),
                None => {
                    self.tex = Some(ctx.load_texture(
                        format!("fsk_lv{}", self.id),
                        img,
                        egui::TextureOptions::NEAREST,
                    ))
                }
            }
            self.tex_key = Some(key);
        }
    }

    /// Symbols per pixel column of the level display: automatic = all symbols fill the
    /// width (fractional, also below 1 for short signals), else the bits per pixel set in
    /// the lower bar; at most [`MAX_IMG_SYMBOLS`] symbols per image.
    fn spp(&self) -> f64 {
        let w = self.disp_w.max(1) as f64;
        let cap = MAX_IMG_SYMBOLS as f64 / w;
        let n = self.result.as_ref().map_or(0, |r| r.instants.len());
        if self.bpp_auto {
            (n.max(1) as f64 / w).clamp(1e-3, cap)
        } else {
            (self.bpp.max(1) as f64).min(cap)
        }
    }

    fn text_panel(&mut self, ui: &mut egui::Ui, size: Vec2, actions: &mut Vec<FskAction>) {
        let header = {
            let r = self.result.as_ref();
            let lv = r.map_or(self.params.levels, |r| r.params.levels);
            let br = r.map_or(self.params.br, |r| r.params.br);
            let mut h = format!(
                "SA - MFSK dem\nLevels: {lv}\nFd: {}\nBr: {}\nData as: {}\n",
                crate::plot_util::trim_num(self.signal.info.sample_rate, 3),
                crate::plot_util::fmt_freq_upto(br, 5),
                match self.format {
                    BitFormat::Symbols => "Default map",
                    BitFormat::Hex => "Raw",
                    BitFormat::Bits => "Bits",
                    BitFormat::Bytes => "Bytes (HEX)",
                }
            );
            if let Some(r) = r
                && r.params.auto_phase
                && !r.timing.locked
            {
                h.push_str(&format!(
                    "Clock line weak ({:.1} dB): check Br\n",
                    r.timing.line_db
                ));
            }
            h.push_str("Data:\n");
            h
        };
        let data = self.bits().map(|c| c.text.clone()).unwrap_or_default();
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter_at(rect).rect_filled(rect, 0.0, Color32::BLACK);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink(4.0))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let r = egui::ScrollArea::vertical()
            .id_salt(("fsk_text", self.id))
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{header}{data}"))
                            .monospace()
                            .size(13.0)
                            .color(TEXT),
                    )
                    .wrap_mode(egui::TextWrapMode::Wrap),
                )
            });
        r.inner.context_menu(|ui| self.output_buttons(ui, actions));
        let _ = r;
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<FskAction>) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // The automatic fit may be fractional: it is shown as it is (two decimals) and
            // marked "auto"; the buttons and the field then set whole bits per pixel.
            let spp = self.spp();
            let b = (spp.round() as usize).clamp(1, MAX_BPP);
            let mut set = None;
            if ui_kit::tool(ui, true, "<", "X scale ÷2 (bits per pixel)").clicked() {
                set = Some((b / 2).max(1));
            }
            if ui_kit::tool(ui, true, "◀", "X scale −1 bit per pixel").clicked() {
                set = Some((b - 1).max(1));
            }
            let (mut v, r) = if self.bpp_auto {
                let mut v = spp;
                let r = ui.add(
                    egui::DragValue::new(&mut v)
                        .range(1e-3..=MAX_BPP as f64)
                        .max_decimals(2)
                        .min_decimals(if spp.fract() == 0.0 { 0 } else { 2 })
                        .speed(0.1),
                );
                (v, r)
            } else {
                let mut v = b as f64;
                let r = ui.add(
                    egui::DragValue::new(&mut v)
                        .range(1.0..=MAX_BPP as f64)
                        .max_decimals(0)
                        .speed(0.1),
                );
                (v, r)
            };
            if r.on_hover_text(
                "X scale: bits per pixel (1…1000); \"auto\": all symbols fit the width",
            )
            .changed()
            {
                v = v.round().clamp(1.0, MAX_BPP as f64);
                set = Some(v as usize);
            }
            if ui_kit::tool(ui, true, "▶", "X scale +1 bit per pixel").clicked() {
                set = Some((b + 1).min(MAX_BPP));
            }
            if ui_kit::tool(ui, true, ">", "X scale ×2 (bits per pixel)").clicked() {
                set = Some((b * 2).min(MAX_BPP));
            }
            if let Some(n) = set {
                self.bpp = n;
                self.bpp_auto = false;
            }
            if self.bpp_auto {
                ui.label(RichText::new("auto").weak())
                    .on_hover_text("The X scale follows the display width");
            }
            if crate::plot_util::zoom_reset_button(ui, true) {
                self.full_view();
            }
            ui.add_space(6.0);
            if ui_kit::tool(ui, true, "▲▼", "Vertical scale: stretch").clicked() {
                self.set_vzoom(self.vzoom * 1.5);
            }
            if ui_kit::tool(ui, true, "▼▲", "Vertical scale: shrink").clicked() {
                self.set_vzoom(self.vzoom / 1.5);
            }
            ui.add_space(6.0);
            let busy = self.job.is_some();
            let stats = self.result.as_ref().map_or_else(
                || "no result yet".to_string(),
                |r| {
                    let t = &r.timing;
                    format!(
                        "{} symbols · phase {:.3} · clock line {:.1} dB · Br {:.4} · ambiguous \
                         {:.2} %",
                        r.symbols.len(),
                        if t.phase > 0.9995 { 0.0 } else { t.phase },
                        t.line_db,
                        t.br_tracked,
                        100.0 * r.ambiguous
                    )
                },
            );
            ui.add(
                egui::ProgressBar::new(if busy { 0.5 } else { 0.0 })
                    .desired_width(80.0)
                    .desired_height(12.0)
                    .corner_radius(0.0)
                    .animate(busy),
            )
            .on_hover_text(stats);
            ui.add_space(6.0);
            ui_kit::tool(
                ui,
                false,
                "▶F",
                "Start the input filter (SA): not available here — filter in the WaveForm",
            );
            ui_kit::tool(
                ui,
                false,
                "↺",
                "Back to the initial signal (SA): the window always works on the signal it was \
                 opened with",
            );
            ui.add_space(6.0);
            let has = self.result.is_some();
            if ui_kit::tool(
                ui,
                has,
                "D",
                "Output the bit stream (opens the bit viewer, D-30)",
            )
            .clicked()
                && let Some(c) = self.bits()
            {
                actions.push(FskAction::BitViewer(c.bits.clone(), self.title()));
            }
            ui.add_space(8.0);
            if let Some(s) = &self.status {
                ui.label(RichText::new(s).weak());
            }
        });
    }

    /// Vertical zoom of the level display (0.05…100); the display fits the lines again
    /// (U-20: the range kept after a drag is dropped).
    fn set_vzoom(&mut self, z: f64) {
        self.vzoom = z.clamp(0.05, 100.0);
        self.lv_view = None;
    }

    /// The full view (U-3): all symbols fit the width (automatic X scale), from the first
    /// one, vertical scale 1; the trace plot shows its whole page.
    fn full_view(&mut self) {
        self.bpp_auto = true;
        self.zoom_acc = 0.0;
        self.pos = 0;
        self.vzoom = 1.0;
        // The level display fits the lines again (U-20).
        self.lv_view = None;
        self.full_now = true;
    }

    fn signal_plot(&mut self, ui: &mut egui::Ui, h: f32) {
        let full_now = std::mem::take(&mut self.full_now);
        let Some(r) = self.result.as_ref() else {
            ui.label(RichText::new("demodulating…").weak());
            return;
        };
        let n = r.instants.len();
        let sr = r.sr;
        let sps = sr / r.params.br;
        let k0 = self.pos.min(n.saturating_sub(1));
        let k1 = (k0 + self.span).min(n);
        let (t0, t1) = if n > 0 {
            (r.instants[k0] - sps, r.instants[k1.max(1) - 1] + sps)
        } else {
            (0.0, 1.0)
        };
        let full: &[f32] = match &self.signal.samples {
            sa_core::Samples::Real(v) => v,
            // Never demodulated (no result to plot).
            sa_core::Samples::Complex(_) => &[],
        };
        let b = (t1.max(0.0) as usize + 2).min(full.len());
        let a = (t0.max(0.0) as usize).min(b);
        let x = &full[a..b];
        let base = t0.max(0.0).floor();
        let centre = r.params.rect_centre();
        let rect = r.params.rectify;
        let pts: PlotPoints<'_> = x
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let v = if rect {
                    (f64::from(v) - centre).abs()
                } else {
                    f64::from(v)
                };
                [(base + i as f64) / sps, v]
            })
            .collect();
        // A drag follows the pointer before the lines are drawn (no frame of lag): the Y
        // range is frozen, so the last frame's transform maps as this one's.
        if let (Some(d), Some(t), Some(q)) = (
            &mut self.tr_drag,
            self.tr_last,
            ui.input(|i| i.pointer.latest_pos()),
        ) {
            let v = t.value_from_position(q).y;
            d.follow(&mut self.params, q.y, v);
        }
        // The lines from the parameters, so a drag shows them live (U-20).
        let lines = self.params.lines();
        let thr = decision_line(&self.params);
        // During a line drag the Y range stays the one of the press; after it, auto again.
        let freeze_y = self.tr_drag.as_ref().map(|d| d.view);
        let reauto = std::mem::take(&mut self.tr_reauto);
        let plot = Plot::new(("fsk_sig", self.id))
            .height(h)
            .allow_drag(false)
            .x_axis_label("symbols (zero-beat lines at the boundaries)");
        let spec = crate::plot_util::NavSpec {
            id: egui::Id::unique(("fsk_sig_nav", self.id)),
            full_x: (t0 / sps, t1 / sps),
            min_span_x: 0.5,
            full_y: None,
            full_now,
        };
        let trace_c = crate::ui_kit::plot_ink(ui.visuals(), TRACE);
        let sinc = &mut self.sinc;
        let mut used = None;
        let resp = crate::plot_util::nav_plot(ui, plot, spec, |pu| {
            if let Some((y0, y1)) = freeze_y {
                pu.set_plot_bounds_y(y0..=y1);
            } else if reauto {
                pu.set_auto_bounds(egui::Vec2b::new(false, true));
            }
            // Zoomed in past 4 points per sample: the band-limited reconstruction (U-9).
            let get = |i: usize| full[i];
            let pts = match crate::plot_util::plot_sinc(
                pu,
                full.len(),
                (0.0, 1.0 / sps),
                &get,
                (a, b),
                sinc,
                &mut used,
            ) {
                Some(mut v) => {
                    if rect {
                        for p in &mut v {
                            p[1] = (p[1] - centre).abs();
                        }
                    }
                    PlotPoints::from(v)
                }
                None => pts,
            };
            pu.line(Line::new("signal", pts).color(trace_c).width(1.0));
            // Zero-beat lines (symbol boundaries, D-1) and the instants.
            for &t in &r.instants[k0..k1] {
                pu.vline(
                    VLine::new("", t / sps - 0.5)
                        .color(Color32::from_gray(70))
                        .width(1.0),
                );
            }
            let inst: PlotPoints<'_> = r.instants[k0..k1]
                .iter()
                .zip(&r.values[k0..k1])
                .map(|(&t, &v)| [t / sps, f64::from(v)])
                .collect();
            pu.points(
                Points::new("instants", inst)
                    .radius(3.5)
                    .color(Color32::from_rgb(230, 60, 200)),
            );
            let m = lines.len();
            for (i, &l) in lines.iter().enumerate() {
                let extreme = i == 0 || i + 1 == m;
                pu.hline(
                    HLine::new("", l)
                        .color(if extreme { EXTREME } else { LEVEL })
                        .width(if extreme { 1.8 } else { 1.0 }),
                );
            }
            if let Some(t) = thr {
                pu.hline(HLine::new("decision", t).color(DECISION).width(1.5));
            }
        })
        .plot;
        crate::plot_util::sinc_settle(ui, used, &resp.transform);
        self.tr_last = Some(resp.transform);
        self.trace_input(ui, &resp.response, &resp.transform);
    }

    /// Mouse on the trace plot (U-20): as in the level display, the press picks a level /
    /// decision line (within [`PICK_TRACE`], the decision line wins a tie, overlapping lines
    /// by the drag direction), the plot's Y range is frozen until the release, the line moves
    /// with the pointer by the rules of [`lv_drag_apply`], and the demodulation runs once on
    /// the release.
    fn trace_input(&mut self, ui: &egui::Ui, resp: &egui::Response, tr: &egui_plot::PlotTransform) {
        let (down, press, latest, focused) = ui.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.press_origin(),
                i.pointer.latest_pos(),
                i.focused,
            )
        });
        let lines = self.params.lines();
        let thr = decision_line(&self.params);
        let pick = |qy: f32| {
            let ys: Vec<f32> = lines.iter().map(|&l| tr.position_from_point_y(l)).collect();
            let dec = thr.map(|t| (tr.position_from_point_y(t), PICK_TRACE));
            pick_line(&ys, dec, qy, |_| PICK_TRACE)
        };
        if self.tr_drag.is_none()
            && down
            && focused
            && !self.drag_block
            && resp.is_pointer_button_down_on()
            && let Some(q) = press
        {
            let b = tr.bounds();
            let h = f64::from(tr.frame().height().max(1.0));
            self.tr_drag = Some(LvDrag {
                grab: pick(q.y).unwrap_or(LvGrab::Nothing),
                view: (b.min()[1], b.max()[1]),
                px: (b.max()[1] - b.min()[1]) / h,
                y0: q.y,
                v0: tr.value_from_position(q).y,
                p0: self.params.clone(),
                moved: false,
            });
        }
        // Cursor (U-14): resize-vertical on a level / decision line and while dragging one;
        // elsewhere a click does nothing (no egui_plot crosshair).
        let hit = resp.hover_pos().map(|q| match pick(q.y) {
            Some(_) => PlotHit::HMarker,
            None => PlotHit::Plain,
        });
        let dragging = self
            .tr_drag
            .as_ref()
            .filter(|d| d.grab != LvGrab::Nothing)
            .map(|_| PlotDrag::HMarker);
        crate::plot_cursor::apply(ui.ctx(), hit, dragging);
        let Some(d) = &mut self.tr_drag else {
            return;
        };
        if let Some(q) = latest {
            // The Y range is frozen: the transform maps as at the press.
            let v = tr.value_from_position(q).y;
            d.follow(&mut self.params, q.y, v);
        }
        if !down {
            self.end_tr_drag();
        }
    }

    fn eye_plot(&self, ui: &mut egui::Ui, h: f32) {
        let Some(r) = &self.result else { return };
        let ink = |c: Color32| crate::ui_kit::plot_ink(ui.visuals(), c);
        let (trace_c, zero_c) = (
            ink(Color32::from_rgba_unmultiplied(110, 220, 120, 60)),
            ink(Color32::WHITE),
        );
        Plot::new(("fsk_eye", self.id))
            .height(h)
            .allow_drag(false)
            .allow_zoom(false)
            .allow_scroll(false)
            .x_axis_label("symbols (eye)")
            .show(ui, |pu| {
                let pps = demod::EYE_PPS as f64;
                for tr in r.eye.iter().take(200) {
                    let pts: PlotPoints<'_> = tr
                        .iter()
                        .enumerate()
                        .map(|(j, &v)| [j as f64 / pps - 1.0, f64::from(v)])
                        .collect();
                    pu.line(Line::new("", pts).color(trace_c).width(1.0));
                }
                pu.vline(VLine::new("", 0.0).color(zero_c).width(1.0));
                for &l in &r.lines {
                    pu.hline(HLine::new("", l).color(LEVEL.gamma_multiply(0.6)));
                }
            });
    }

    fn level_panel(&self, ui: &mut egui::Ui, h: f32) {
        let Some(r) = &self.result else { return };
        ui.label(RichText::new("Levels at the sync instants").strong());
        let hist = &r.sync_hist;
        let mx = hist.counts.iter().copied().fold(0.0, f64::max).max(1.0);
        Plot::new(("fsk_lv", self.id))
            .height((h - 24.0).max(60.0))
            .allow_drag(false)
            .allow_zoom(false)
            .allow_scroll(false)
            .show_axes([false, true])
            .show(ui, |pu| {
                let bw = hist.bin_width();
                let bars: Vec<egui_plot::Bar> = hist
                    .counts
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| **c > 0.0)
                    .map(|(k, &c)| egui_plot::Bar::new(hist.centre(k), c / mx).width(bw))
                    .collect();
                pu.bar_chart(
                    egui_plot::BarChart::new("levels", bars)
                        .horizontal()
                        .color(TRACE),
                );
                for &l in &r.lines {
                    pu.hline(HLine::new("", l).color(LEVEL.gamma_multiply(0.6)));
                }
            });
    }
}

/// Rectangles of the BR control (tests).
#[derive(Debug)]
struct BrRects {
    field: Rect,
    /// `(step, ▲, ▼)` per spin column.
    spins: Vec<(f64, Rect, Rect)>,
}

/// SA's BR control: the field (type, Enter commits; D-1) and the ▲/▼ columns, one per digit
/// (±10, ±1 │ ±0.1 … ±0.00001 Bd); the value stays on the 0.00001 grid.
fn br_control(ui: &mut egui::Ui, id: u64, br: &mut f64) -> BrRects {
    let mut out = BrRects {
        field: Rect::NOTHING,
        spins: Vec::new(),
    };
    ui.vertical(|ui| {
        let mut v = *br;
        let (ch, r) = ui_kit::num_field(
            ui,
            ("fsk_br", id),
            &mut v,
            |v| format!("{v:.5}"),
            96.0,
            true,
        );
        out.field = r.rect;
        r.on_hover_text(
            "Symbol rate, Bd: type and press Enter (D-1), or use the ▲/▼ columns \
             (±10, ±1 │ ±0.1 … ±0.00001)",
        );
        if ch && v > 0.0 {
            *br = v;
        }
    });
    let snap = |v: f64| (v * 1e5).round() / 1e5;
    for steps in BR_STEPS {
        ui.add_space(4.0);
        for &d in steps {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let tip = format!("BR ± {}", crate::plot_util::trim_num(d, 5));
                let up = ui.small_button("▲").on_hover_text(&tip);
                if up.clicked() {
                    *br = snap(*br + d);
                }
                let down = ui.small_button("▼").on_hover_text(&tip);
                if down.clicked() && *br - d > 0.0 {
                    *br = snap(*br - d);
                }
                out.spins.push((d, up.rect, down.rect));
            });
        }
    }
    out
}

/// The wheel on the level display (U-10): `(pos, spp)` = first symbol and symbols per pixel
/// now, `w` the gesture, `acc` the octave accumulator ([`crate::plot_util::octave_steps`]),
/// `x` the pointer's column, `width` the display width (pixels), `n` the number of symbols.
/// Pinch / Cmd + wheel zooms by whole octaves of bits per pixel (1…[`MAX_BPP`]) keeping the
/// symbol under the pointer; scroll moves through the symbols. The first symbol stays inside
/// the signal (a full page at the end when there is one). Returns the new first symbol and
/// the new bits per pixel if the X scale changed.
fn levels_nav(
    (pos, spp): (usize, f64),
    w: &crate::plot_util::Wheel,
    acc: &mut f64,
    x: f64,
    width: f64,
    n: usize,
) -> (usize, Option<usize>) {
    let mut pos = pos as f64;
    let mut spp = spp;
    let mut bpp = None;
    let steps = crate::plot_util::octave_steps(acc, w.zoom_x);
    // Computed from the current `spp` (the automatic fit may be below 1 bit per pixel): a
    // zoom-in never raises it, a zoom-out never lowers it.
    let nb = if steps > 0 && spp > 1.0 {
        let k = 2f64.powi(steps.min(31));
        Some(((spp / k).round() as usize).clamp(1, MAX_BPP))
    } else if steps < 0 {
        let k = 2f64.powi((-steps).min(16));
        Some(
            ((spp * k).round() as usize)
                .clamp(1, MAX_BPP)
                .max(spp.ceil() as usize),
        )
    } else {
        None
    };
    if let Some(nb) = nb.filter(|&nb| nb as f64 != spp) {
        // The symbol under the pointer stays there.
        pos += x * (spp - nb as f64);
        spp = nb as f64;
        bpp = Some(nb);
    }
    if w.pan != 0.0 {
        pos -= f64::from(w.pan) * spp;
    }
    let max = (n as f64 - (width * spp).ceil()).max(0.0);
    (pos.round().clamp(0.0, max) as usize, bpp)
}

/// SA's level display as an image of `size` pixels: from symbol `pos` on, `spp` symbols per
/// pixel column (below 1 a symbol spans several columns and its samples spread over them),
/// the samples within ±0.3 symbol of every decision instant are accumulated per pixel and
/// coloured green → yellow → white; `boost` (−1…1) is the brightness. At most
/// [`MAX_IMG_SYMBOLS`] symbols are read.
fn level_image(
    signal: &Signal,
    r: &FskDemodResult,
    pos: usize,
    spp: f64,
    size: [usize; 2],
    (vlo, vhi): (f64, f64),
    boost: f32,
) -> ColorImage {
    let [w, h] = size;
    let mut counts = vec![0u32; w * h];
    let spp = spp.max(1e-6);
    let sps = r.sr / r.params.br.max(1e-9);
    let reach = (0.3 * sps).max(0.0);
    // Columns per symbol: zoomed in, more samples per symbol so its cloud fills them.
    let cols = 1.0 / spp;
    let points = (6.0f64).max(cols.min(2.0 * reach));
    let step = (2.0 * reach / points).max(1.0);
    let centre = r.params.rect_centre();
    let rect = r.params.rectify;
    let get = |i: usize| -> Option<f64> {
        let v = match &signal.samples {
            sa_core::Samples::Real(x) => f64::from(*x.get(i)?),
            sa_core::Samples::Complex(_) => return None,
        };
        Some(if rect { (v - centre).abs() } else { v })
    };
    let span = (vhi - vlo).max(1e-12);
    let n = r.instants.len();
    let last = (pos + (w as f64 * spp).ceil() as usize + 1)
        .min(n)
        .min(pos + MAX_IMG_SYMBOLS);
    for (k, &t) in r.instants.iter().enumerate().take(last).skip(pos) {
        let x0 = (k - pos) as f64 / spp;
        let mut o = -reach;
        while o <= reach + 1e-9 {
            // Position of the sample inside the symbol's columns.
            let frac = if reach > 0.0 {
                (o + reach) / (2.0 * reach + 1e-9)
            } else {
                0.5
            };
            let col = (x0 + frac * cols.max(0.0)).floor();
            let i = (t + o).round();
            if col >= 0.0
                && (col as usize) < w
                && i >= 0.0
                && let Some(v) = get(i as usize)
            {
                let y = ((vhi - v) / span * h as f64).floor();
                if y >= 0.0 && (y as usize) < h {
                    counts[y as usize * w + col as usize] += 1;
                }
            }
            o += step;
        }
    }
    let max = counts.iter().copied().max().unwrap_or(0).max(1) as f32;
    let gain = 10f32.powf(boost * 1.5 - 1.0);
    let pixels = counts
        .iter()
        .map(|&c| {
            if c == 0 {
                Color32::BLACK
            } else {
                let t = ((1.0 + c as f32 * gain).ln() / (1.0 + max * gain).ln()).clamp(0.0, 1.0);
                // green → yellow → white
                if t < 0.7 {
                    let u = t / 0.7;
                    Color32::from_rgb((u * 255.0) as u8, (170.0 + u * 85.0) as u8, 0)
                } else {
                    let u = (t - 0.7) / 0.3;
                    Color32::from_rgb(255, 255, (u * 255.0) as u8)
                }
            }
        })
        .collect();
    ColorImage::new([w, h], pixels)
}

/// 2 % / 98 % quantiles of the V fragment (decimated to ≤ 200k values).
fn quantiles(signal: &Signal, sel: &Selection) -> (f64, f64) {
    let sa_core::Samples::Real(x) = &signal.samples else {
        // I/Q is not demodulated.
        return (-1.0, 1.0);
    };
    let len = signal.info.len;
    let (a, b) = sel.time_clamped(len).unwrap_or((0, len));
    let step = ((b - a) / 200_000).max(1);
    let mut v: Vec<f32> = (a..b)
        .step_by(step)
        .map(|i| x[i])
        .filter(|v| v.is_finite())
        .collect();
    if v.is_empty() {
        return (-1.0, 1.0);
    }
    v.sort_by(f32::total_cmp);
    let q = |f: f64| f64::from(v[((v.len() - 1) as f64 * f) as usize]);
    let (lo, hi) = (q(0.02), q(0.98));
    if hi > lo {
        (lo, hi)
    } else {
        (lo - 1.0, lo + 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fsk_signal(seed: u64) -> Signal {
        let p = sa_gen::FskParams {
            sample_rate: 8000.0,
            carrier: 1500.0,
            shift: 200.0,
            levels: 2,
            baud: 100.0,
            len: 16_000,
            amp: 0.5,
            complex: false,
            seed,
        };
        let x = sa_gen::fsk(&p);
        let z = sa_dsp::discriminator::phase_detector(
            &x,
            8000.0,
            Some((1200.0, 1800.0)),
            None,
            true,
            &sa_dsp::no_progress,
        )
        .unwrap();
        Signal::new(z.into(), 8000.0, "f")
    }

    /// Like M4 N1: a new result and any mapping change replace the cached bits / text /
    /// inversion check; an unchanged state reuses the cache.
    #[test]
    fn bit_cache_follows_results_and_mapping() {
        let s1 = fsk_signal(1);
        let dp = FskDemodParams::new(100.0, 2, 1400.0, 1600.0);
        let r1 = fsk::demodulate(&s1, &Selection::default(), &dp, &sa_dsp::no_progress).unwrap();
        let mut w = FskWin::new(
            1,
            DocId(1),
            "t",
            s1.clone(),
            Selection::default(),
            &SignalParams::default(),
            &Shared::default(),
            2,
            Some((1400.0, 1600.0)),
        );
        w.set_result(r1);
        let c1 = w.bits().unwrap();
        // Same state: the same cached object.
        assert!(std::sync::Arc::ptr_eq(&c1, &w.bits().unwrap()));
        // Invert: new bits, complementary.
        w.invert = true;
        let c2 = w.bits().unwrap();
        assert!(!std::sync::Arc::ptr_eq(&c1, &c2));
        assert!(c1.bits.iter().zip(&c2.bits).all(|(a, b)| a ^ b == 1));
        assert_eq!(c1.runs.ones, c2.runs.zeros);
        w.invert = false;
        // A new result with the same symbol count replaces the cache.
        let r2 = fsk::demodulate(
            &fsk_signal(2),
            &Selection::default(),
            &dp,
            &sa_dsp::no_progress,
        )
        .unwrap();
        w.set_result(r2);
        let c3 = w.bits().unwrap();
        assert_ne!(c1.text, c3.text);
        // Format change re-renders the text.
        w.format = BitFormat::Hex;
        assert!(w.bits().unwrap().text.contains('x'));
        // Levels edited while the next run is pending: the bits stay those of the result
        // (its own M), not re-mapped with the live M.
        let before = w.bits().unwrap().bits.clone();
        w.params.levels = 4;
        let during = w.bits().unwrap();
        assert_eq!(during.bits, before, "bits of the result, M = 2");
        assert_eq!(during.bits.len(), during.codes.len());
        // A failed run clears the result: no stale bits.
        w.clear_result();
        assert!(w.bits().is_none());
        assert!(w.bits_for_viewer().is_none());
    }

    /// M5 carry-over: the APCO-25 preset sets integrate 0.5 unless the user changed it.
    #[test]
    fn apco25_preset_sets_integrate() {
        let s = Signal::new(vec![0.0f32; 800].into(), 8000.0, "f");
        let mk = || {
            FskWin::new(
                1,
                DocId(1),
                "t",
                s.clone(),
                Selection::default(),
                &SignalParams::default(),
                &Shared::default(),
                4,
                Some((-1.0, 1.0)),
            )
        };
        let mut w = mk();
        assert_eq!(w.params.integrate, demod::default_integrate(4));
        w.select_apco25();
        assert_eq!(w.preset, MapPreset::Apco25);
        assert_eq!(w.params.integrate, APCO25_INTEGRATE);
        let mut w = mk();
        w.params.integrate = 0.2;
        w.integrate_set = true;
        w.select_apco25();
        assert_eq!(w.params.integrate, 0.2, "user value kept");
        let mut w = mk();
        w.apply_kv("map", "apco25");
        assert_eq!(w.params.integrate, APCO25_INTEGRATE);
    }

    /// BR is copied from the global Br at open only; the default output is SA's map.
    #[test]
    fn br_copied_at_open_and_default_map() {
        let s = Signal::new(vec![0.0f32; 800].into(), 8000.0, "f");
        // The document has its own ADP Br 1200; the session measured 1199.9: the global last
        // measurement wins.
        let mut p = SignalParams::default();
        p.set_baud_rate(Some(1200.0), sa_core::ParamSource::Adp);
        let mut sh = Shared::default();
        sh.set_br(1199.9);
        let mut w = FskWin::new(1, DocId(1), "t", s, Selection::default(), &p, &sh, 2, None);
        assert_eq!(w.params.br, 1199.9);
        assert_eq!(w.format, BitFormat::Symbols);
        // A later measurement does not change the running module.
        p.set_baud_rate(Some(600.0), sa_core::ParamSource::Measured);
        sh.set_br(600.0);
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            w.ui(ui, &p, &Selection::default());
        });
        out.textures_delta.clear();
        assert_eq!(w.params.br, 1199.9);
    }

    /// An I/Q document is not demodulated: the window says so and offers the phase detector
    /// on the document's V × H selection (enabled only with H markers).
    #[test]
    fn iq_input_is_not_demodulated() {
        use crate::ui_kit::harness::Harness;
        use egui::PointerButton;
        let p = sa_gen::FskParams {
            sample_rate: 8000.0,
            carrier: 300.0,
            shift: 200.0,
            levels: 2,
            baud: 100.0,
            len: 16_000,
            amp: 0.5,
            complex: true,
            seed: 5,
        };
        let s = Signal::new(sa_gen::fsk(&p), 8000.0, "iq");
        let mut sh = Shared::default();
        sh.set_br(100.0);
        let mut w = FskWin::new(
            1,
            DocId(1),
            "iq",
            s,
            Selection::default(),
            &SignalParams::default(),
            &sh,
            2,
            None,
        );
        assert_eq!(w.input(), fsk::DemodInput::Iq);
        let mut h = Harness::new();
        let mut acts = Vec::new();
        // The window never demodulates the I/Q input.
        let none = Selection::default();
        for _ in 0..3 {
            h.frame(Vec::new(), &mut |ui| {
                acts.extend(w.ui(ui, &SignalParams::default(), &none));
            });
        }
        assert!(acts.is_empty(), "{acts:?}");
        assert!(w.job.is_none() && w.result.is_none(), "never demodulated");
        assert!(w.is_settled());
        // The banner's button: disabled without H markers.
        let mut rect = None;
        h.frame(Vec::new(), &mut |ui| {
            rect = w.input_banner(ui, &none, &mut acts);
        });
        let r = rect.expect("banner with the button");
        h.click(r.center(), PointerButton::Primary, &mut |ui| {
            w.input_banner(ui, &none, &mut acts);
        });
        assert!(acts.is_empty(), "{acts:?}");
        // With the H band: one click asks for the phase detector with the window's BR.
        let band = Selection::default().with_freq(100.0, 500.0);
        h.click(r.center(), PointerButton::Primary, &mut |ui| {
            w.input_banner(ui, &band, &mut acts);
        });
        assert!(
            matches!(acts.as_slice(), [FskAction::PhaseDetector { levels: 2, br }] if *br == 100.0),
            "{acts:?}"
        );
        // A second (double) click does nothing while the detector runs.
        assert!(w.pd_pending);
        for _ in 0..2 {
            h.click(r.center(), PointerButton::Primary, &mut |ui| {
                w.input_banner(ui, &band, &mut acts);
            });
        }
        assert_eq!(acts.len(), 1, "{acts:?}");
        assert!(w.job.is_none() && w.result.is_none());
    }

    /// The level display puts the two FSK-2 bands in the upper and lower half.
    #[test]
    fn level_image_shows_two_bands() {
        let s = fsk_signal(3);
        let dp = FskDemodParams::new(100.0, 2, 1400.0, 1600.0);
        let r = fsk::demodulate(&s, &Selection::default(), &dp, &sa_dsp::no_progress).unwrap();
        let img = level_image(&s, &r, 0, 1.0, [100, 60], (1300.0, 1700.0), 0.0);
        let lit = |rows: std::ops::Range<usize>| {
            rows.flat_map(|y| (0..100).map(move |x| (x, y)))
                .filter(|&(x, y)| img.pixels[y * 100 + x] != Color32::BLACK)
                .count()
        };
        let (top, mid, bottom) = (lit(0..25), lit(28..32), lit(35..60));
        assert!(top > 50 && bottom > 50, "top {top}, bottom {bottom}");
        assert!(mid < top / 4, "the gap between the bands is dark: {mid}");
        // Few symbols (zoomed in, 0.1 symbol per pixel): the image is filled to the right.
        let img = level_image(&s, &r, 0, 0.1, [100, 60], (1300.0, 1700.0), 0.0);
        let right = (0..60)
            .filter(|&y| (90..100).any(|x| img.pixels[y * 100 + x] != Color32::BLACK))
            .count();
        assert!(right > 0, "the last columns are drawn");
    }

    /// U-10 on the level display: pinch zooms by octaves of bits per pixel around the
    /// pointer, scroll moves through the symbols, both inside the signal.
    #[test]
    fn level_display_wheel() {
        use crate::plot_util::Wheel;
        let z = |f: f64| Wheel {
            zoom_x: f,
            ..Wheel::default()
        };
        let mut acc = 0.0;
        // 8 bits per pixel, pointer at column 100 → symbol 1000 + 800 stays under it.
        let (pos, b) = levels_nav((1000, 8.0), &z(2.0), &mut acc, 100.0, 500.0, 100_000);
        assert_eq!(b, Some(4));
        assert_eq!(pos + 100 * 4, 1800);
        // Out by two octaves.
        let (_, b) = levels_nav((1000, 8.0), &z(0.25), &mut acc, 0.0, 500.0, 100_000);
        assert_eq!(b, Some(32));
        // Half an octave: nothing yet, the rest of the gesture completes it.
        let (_, b) = levels_nav((1000, 8.0), &z(2f64.sqrt()), &mut acc, 0.0, 500.0, 100_000);
        assert_eq!(b, None);
        let (_, b) = levels_nav((1000, 8.0), &z(2f64.sqrt()), &mut acc, 0.0, 500.0, 100_000);
        assert_eq!(b, Some(4));
        // Limits: 1 … MAX_BPP bits per pixel.
        let mut acc = 0.0;
        assert_eq!(
            levels_nav((0, 1.0), &z(4.0), &mut acc, 0.0, 500.0, 10).1,
            None
        );
        assert_eq!(
            levels_nav((0, 3.0), &z(4.0), &mut acc, 0.0, 500.0, 10).1,
            Some(1)
        );
        // Automatic fit below 1 bit per pixel: a pinch-in never zooms out (0.25 → 1 was
        // the bug); a zoom-out goes to 1 bit per pixel.
        let mut acc = 0.0;
        assert_eq!(
            levels_nav((50, 0.25), &z(2.0), &mut acc, 10.0, 500.0, 100),
            (0, None)
        );
        let (_, b) = levels_nav((0, 0.25), &z(0.5), &mut acc, 0.0, 500.0, 100);
        assert_eq!(b, Some(1));
        let (_, b) = levels_nav((0, 900.0), &z(0.5), &mut acc, 0.0, 500.0, 10);
        assert_eq!(b, Some(MAX_BPP));
        // Scroll: 10 points at 3 symbols per pixel = 30 symbols; inside the signal.
        let pan = |p: f32| Wheel {
            pan: p,
            ..Wheel::default()
        };
        let mut acc = 0.0;
        assert_eq!(
            levels_nav((1000, 3.0), &pan(-10.0), &mut acc, 0.0, 500.0, 100_000),
            (1030, None)
        );
        assert_eq!(
            levels_nav((10, 3.0), &pan(100.0), &mut acc, 0.0, 500.0, 100_000).0,
            0
        );
        // The last page: 100 000 − 500 · 3.
        assert_eq!(
            levels_nav((98_000, 3.0), &pan(-1e6), &mut acc, 0.0, 500.0, 100_000).0,
            98_500
        );
        // Fewer symbols than a page: always from the first.
        assert_eq!(
            levels_nav((5, 3.0), &pan(-50.0), &mut acc, 0.0, 500.0, 100).0,
            0
        );
    }

    /// Automatic X scale fills the display width, also with few symbols.
    #[test]
    fn auto_x_scale_fills_the_width() {
        let s = fsk_signal(4);
        let dp = FskDemodParams::new(100.0, 2, 1400.0, 1600.0);
        let r = fsk::demodulate(&s, &Selection::default(), &dp, &sa_dsp::no_progress).unwrap();
        let n = r.instants.len();
        let mut w = FskWin::new(
            1,
            DocId(1),
            "t",
            s,
            Selection::default(),
            &SignalParams::default(),
            &Shared::default(),
            2,
            None,
        );
        assert_eq!(
            w.params.br, DEFAULT_BR,
            "default Br 33.33 without a measurement"
        );
        w.set_result(r);
        w.disp_w = 1000;
        assert!((w.spp() * 1000.0 - n as f64).abs() < 1e-6, "n = {n}");
        w.bpp_auto = false;
        w.bpp = 3;
        assert_eq!(w.spp(), 3.0);
    }

    /// The lower bar shows the automatic X scale as it is (fractional, "auto") and drawing it
    /// does not turn the automatic fit off; `▶` sets whole bits per pixel.
    #[test]
    fn auto_x_scale_shown_fractional() {
        use crate::ui_kit::harness::Harness;
        let s = fsk_signal(4);
        let dp = FskDemodParams::new(100.0, 2, 1400.0, 1600.0);
        let r = fsk::demodulate(&s, &Selection::default(), &dp, &sa_dsp::no_progress).unwrap();
        let n = r.instants.len();
        let mut w = FskWin::new(
            1,
            DocId(1),
            "t",
            s,
            Selection::default(),
            &SignalParams::default(),
            &Shared::default(),
            2,
            None,
        );
        w.set_result(r);
        w.disp_w = ((n as f64) / 1.14).round() as usize;
        let spp = w.spp();
        assert!(spp > 1.0 && spp < 1.5, "{spp}");
        let mut h = Harness::new();
        let mut acts = Vec::new();
        for _ in 0..3 {
            h.frame(Vec::new(), &mut |ui| w.bottom_bar(ui, &mut acts));
        }
        assert!(w.bpp_auto, "drawing must not leave the automatic scale");
        assert_eq!(w.spp(), spp);
        // A manual step from the shown value: round(1.14) + 1 = 2 whole bits per pixel.
        w.bpp_auto = false;
        w.bpp = (spp.round() as usize + 1).min(MAX_BPP);
        assert_eq!(w.spp(), 2.0);
    }

    /// The BR spin columns step one digit each (±10, ±1, ±0.1 … ±0.00001); Enter commits a
    /// typed value.
    #[test]
    fn br_spin_steps_and_enter() {
        use crate::ui_kit::harness::Harness;
        use egui::PointerButton;
        let mut h = Harness::new();
        let mut br = 1200.0;
        let rects = std::cell::RefCell::new(BrRects {
            field: Rect::NOTHING,
            spins: Vec::new(),
        });
        let mut f = |ui: &mut egui::Ui| {
            ui.horizontal(|ui| *rects.borrow_mut() = br_control(ui, 7, &mut br));
        };
        h.frame(Vec::new(), &mut f);
        let spins: Vec<(f64, Rect, Rect)> = rects.borrow().spins.clone();
        let field = rects.borrow().field;
        assert_eq!(
            spins.iter().map(|s| s.0).collect::<Vec<_>>(),
            vec![10.0, 1.0, 0.1, 0.01, 0.001, 0.0001, 0.00001]
        );
        let mut want = 1200.0;
        for (d, up, down) in &spins {
            h.click(up.center(), PointerButton::Primary, &mut f);
            want += d;
            h.click(up.center(), PointerButton::Primary, &mut f);
            want += d;
            h.click(down.center(), PointerButton::Primary, &mut f);
            want -= d;
        }
        assert!((br - 1211.11111).abs() < 1e-9, "{br}");
        assert!((br - want).abs() < 1e-6);
        // Type a value: committed by Enter only.
        let mut f = |ui: &mut egui::Ui| {
            ui.horizontal(|ui| {
                br_control(ui, 7, &mut br);
            });
        };
        h.click(field.center(), PointerButton::Primary, &mut f);
        h.key(egui::Key::A, &mut f);
        h.frame(
            vec![egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            &mut f,
        );
        h.type_text("4800", &mut f);
        h.key(egui::Key::Enter, &mut f);
        h.frame(Vec::new(), &mut f);
        assert_eq!(br, 4800.0);
    }

    /// U-14: in the level display the lines a drag moves show the resize-vertical cursor;
    /// elsewhere (a click does nothing) the cursor is left alone.
    #[test]
    fn levels_view_cursor_on_the_lines() {
        use crate::ui_kit::harness::Harness;
        let s = fsk_signal(4);
        let dp = FskDemodParams::new(100.0, 2, 1400.0, 1600.0);
        let r = fsk::demodulate(&s, &Selection::default(), &dp, &sa_dsp::no_progress).unwrap();
        let mut w = FskWin::new(
            1,
            DocId(1),
            "t",
            s,
            Selection::default(),
            &SignalParams::default(),
            &Shared::default(),
            2,
            None,
        );
        // The result of the window's parameters (the lines are drawn from them, U-20).
        w.params = dp;
        w.set_result(r);
        let rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(800.0, 400.0));
        let mut h = Harness::new();
        let mut f = |ui: &mut egui::Ui| {
            let resp = ui.interact(rect, egui::Id::unique("lv"), Sense::click_and_drag());
            w.levels_view(ui, rect, &resp);
        };
        h.frame(Vec::new(), &mut f);
        let (vlo, vhi) = w.value_range();
        let y_of = |v: f64| rect.bottom() - ((v - vlo) / (vhi - vlo)) as f32 * rect.height();
        let lines = w.result.as_ref().unwrap().lines.clone();
        assert!(lines.len() >= 2, "{lines:?}");
        let ys: Vec<f32> = lines.iter().map(|&l| y_of(l)).collect();
        let mut f = |ui: &mut egui::Ui| {
            let resp = ui.interact(rect, egui::Id::unique("lv"), Sense::click_and_drag());
            w.levels_view(ui, rect, &resp);
        };
        let mut at = |h: &mut Harness, p: Pos2| {
            h.frame(vec![egui::Event::PointerMoved(p)], &mut f);
            h.frame(Vec::new(), &mut f);
            h.cursor
        };
        let x = rect.center().x;
        assert_eq!(
            at(&mut h, Pos2::new(x, ys[0] + 3.0)),
            egui::CursorIcon::ResizeVertical
        );
        // A quarter of the way between the outer lines (away from the decision line).
        let away = ys[0] + 0.25 * (ys[ys.len() - 1] - ys[0]);
        assert!(
            (away - ys[0]).abs() > 10.0,
            "lines far enough apart: {ys:?}"
        );
        assert_eq!(at(&mut h, Pos2::new(x, away)), egui::CursorIcon::Default);
    }

    // ---- U-20: dragging in the level display ----

    const LV_RECT: Rect = Rect {
        min: Pos2::new(20.0, 20.0),
        max: Pos2::new(820.0, 420.0),
    };

    /// A window on the FSK test signal with `levels` levels between 1400 and 1600 Hz and its
    /// result, the level display drawn in [`LV_RECT`].
    fn lv_win(levels: u32) -> FskWin {
        let s = fsk_signal(4);
        let dp = FskDemodParams::new(100.0, levels, 1400.0, 1600.0);
        let r = fsk::demodulate(&s, &Selection::default(), &dp, &sa_dsp::no_progress).unwrap();
        let mut w = FskWin::new(
            1,
            DocId(1),
            "t",
            s,
            Selection::default(),
            &SignalParams::default(),
            &Shared::default(),
            levels,
            None,
        );
        w.params = dp;
        w.set_result(r);
        w.dirty = false;
        w
    }

    fn lv_frame(h: &mut crate::ui_kit::harness::Harness, w: &mut FskWin, ev: Vec<egui::Event>) {
        h.frame(ev, &mut |ui: &mut egui::Ui| {
            let resp = ui.interact(LV_RECT, egui::Id::unique("lv"), Sense::click_and_drag());
            w.levels_view(ui, LV_RECT, &resp);
        });
    }

    fn button(p: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// y of value `v` in the range `(vlo, vhi)` of [`LV_RECT`].
    fn lv_y(view: (f64, f64), v: f64) -> f32 {
        LV_RECT.bottom() - ((v - view.0) / (view.1 - view.0)) as f32 * LV_RECT.height()
    }

    /// Value per point of the range `view` in [`LV_RECT`].
    fn per_px(view: (f64, f64)) -> f64 {
        (view.1 - view.0) / f64::from(LV_RECT.height())
    }

    /// Hover, press at `p` (two frames); returns the value range at the press.
    fn press_at(h: &mut crate::ui_kit::harness::Harness, w: &mut FskWin, p: Pos2) -> (f64, f64) {
        lv_frame(h, w, Vec::new());
        lv_frame(h, w, vec![egui::Event::PointerMoved(p)]);
        let view = w.value_range();
        lv_frame(h, w, vec![button(p, true)]);
        view
    }

    /// U-20: the top ▶ marker follows the pointer exactly at the scale of the press for many
    /// frames (no runaway rescaling); the demodulation runs once, on the release.
    #[test]
    fn lv_marker_drag_stays_under_the_pointer() {
        use crate::ui_kit::harness::Harness;
        let mut w = lv_win(2);
        let mut h = Harness::new();
        let hi0 = w.params.hi;
        lv_frame(&mut h, &mut w, Vec::new());
        let view = w.value_range();
        let p0 = Pos2::new(LV_RECT.left() + 4.0, lv_y(view, hi0) + 2.0);
        assert_eq!(press_at(&mut h, &mut w, p0), view);
        for k in 1..=60 {
            let p = Pos2::new(p0.x, p0.y - k as f32);
            lv_frame(&mut h, &mut w, vec![egui::Event::PointerMoved(p)]);
            // 1 point is still a click (nothing moves); from then on exactly with the
            // pointer.
            let want = if k == 1 {
                hi0
            } else {
                hi0 + f64::from(k) * per_px(view)
            };
            assert!(
                (w.params.hi - want).abs() < 1e-6 * want,
                "frame {k}: hi {} want {want}",
                w.params.hi
            );
            assert_eq!(w.lv_drag.as_ref().unwrap().view, view, "frozen mapping");
            assert!(!w.dirty, "no demodulation during the drag");
            assert_eq!(h.cursor, egui::CursorIcon::ResizeVertical);
        }
        assert_eq!(w.params.lo, 1400.0, "the other marker stays");
        let p = Pos2::new(p0.x, p0.y - 60.0);
        lv_frame(&mut h, &mut w, vec![button(p, false)]);
        assert!(w.lv_drag.is_none());
        assert!(w.dirty, "demodulated once on the release");
        // The scale of the drag stays while the lines fit it.
        assert_eq!(w.value_range(), view);
    }

    /// U-20: dragging a marker to the edge clamps it to the frozen range; after the release
    /// the range is derived from the lines again.
    #[test]
    fn lv_marker_clamped_to_the_frozen_range() {
        use crate::ui_kit::harness::Harness;
        let mut w = lv_win(2);
        let mut h = Harness::new();
        lv_frame(&mut h, &mut w, Vec::new());
        let view = w.value_range();
        let p0 = Pos2::new(LV_RECT.left() + 4.0, lv_y(view, w.params.hi));
        press_at(&mut h, &mut w, p0);
        for y in [p0.y - 50.0, 0.0, -500.0] {
            lv_frame(
                &mut h,
                &mut w,
                vec![egui::Event::PointerMoved(Pos2::new(p0.x, y))],
            );
        }
        assert!(
            (w.params.hi - view.1).abs() < 1e-9,
            "{} {view:?}",
            w.params.hi
        );
        lv_frame(&mut h, &mut w, vec![button(Pos2::new(p0.x, -500.0), false)]);
        assert_ne!(w.value_range(), view, "range follows the lines again");
    }

    /// U-20: a press exactly on an inner line and a move smaller than egui's drag threshold
    /// already takes that line (first time).
    #[test]
    fn lv_inner_line_picked_on_the_press() {
        use crate::ui_kit::harness::Harness;
        for x in [LV_RECT.left() + 8.0, LV_RECT.center().x] {
            let mut w = lv_win(4);
            let mut h = Harness::new();
            lv_frame(&mut h, &mut w, Vec::new());
            let view = w.value_range();
            let l1 = w.params.lines()[1];
            let p0 = Pos2::new(x, lv_y(view, l1));
            press_at(&mut h, &mut w, p0);
            lv_frame(
                &mut h,
                &mut w,
                vec![egui::Event::PointerMoved(p0 + Vec2::new(0.0, -2.0))],
            );
            let l = w.params.lines();
            assert!(
                (l[1] - (l1 + 2.0 * per_px(view))).abs() < 1e-6,
                "x {x}: {l:?}"
            );
            assert_eq!((l[0], l[3]), (1400.0, 1600.0));
            lv_frame(
                &mut h,
                &mut w,
                vec![button(p0 + Vec2::new(0.0, -2.0), false)],
            );
        }
    }

    /// U-20: a press in the marker strip between the ▶ (not on a line) moves all levels by
    /// the same Δ; grab / grabbing cursors.
    #[test]
    fn lv_move_all_levels() {
        use crate::ui_kit::harness::Harness;
        let mut w = lv_win(4);
        // Individual lines and an FSK-2-style threshold are shifted too.
        w.params.level_lines = Some(vec![1400.0, 1450.0, 1530.0, 1600.0]);
        let mut h = Harness::new();
        lv_frame(&mut h, &mut w, Vec::new());
        let view = w.value_range();
        let l0 = w.params.lines();
        let y = 0.5 * (lv_y(view, l0[1]) + lv_y(view, l0[2]));
        let p0 = Pos2::new(LV_RECT.left() + 5.0, y);
        lv_frame(&mut h, &mut w, vec![egui::Event::PointerMoved(p0)]);
        lv_frame(&mut h, &mut w, Vec::new());
        assert_eq!(h.cursor, egui::CursorIcon::Grab);
        // The level-number column works the same.
        let pn = Pos2::new(LV_RECT.right() - 5.0, y);
        lv_frame(&mut h, &mut w, vec![egui::Event::PointerMoved(pn)]);
        lv_frame(&mut h, &mut w, Vec::new());
        assert_eq!(h.cursor, egui::CursorIcon::Grab);
        // Across the dot clouds between the lines: nothing to grab.
        let pc = Pos2::new(LV_RECT.center().x, y);
        lv_frame(&mut h, &mut w, vec![egui::Event::PointerMoved(pc)]);
        lv_frame(&mut h, &mut w, Vec::new());
        assert_eq!(h.cursor, egui::CursorIcon::Default);
        press_at(&mut h, &mut w, p0);
        for k in 1..=20 {
            lv_frame(
                &mut h,
                &mut w,
                vec![egui::Event::PointerMoved(p0 + Vec2::new(0.0, k as f32))],
            );
        }
        assert_eq!(h.cursor, egui::CursorIcon::Grabbing);
        let d = -20.0 * per_px(view);
        let l = w.params.lines();
        for (a, b) in l.iter().zip(&l0) {
            assert!((a - (b + d)).abs() < 1e-6, "{l:?} vs {l0:?}");
        }
        assert!((w.params.lo - (1400.0 + d)).abs() < 1e-6);
        assert!((w.params.hi - (1600.0 + d)).abs() < 1e-6);
        lv_frame(
            &mut h,
            &mut w,
            vec![button(p0 + Vec2::new(0.0, 20.0), false)],
        );
        assert!(w.dirty);
    }

    /// U-20 cursors: resize-vertical on a ▶ marker and an inner line in the strip.
    #[test]
    fn lv_cursor_zones() {
        use crate::ui_kit::harness::Harness;
        let mut w = lv_win(4);
        let mut h = Harness::new();
        lv_frame(&mut h, &mut w, Vec::new());
        let view = w.value_range();
        let l = w.params.lines();
        for (v, dy) in [(l[3], 6.0), (l[0], -6.0), (l[1], 5.0)] {
            let p = Pos2::new(LV_RECT.left() + 3.0, lv_y(view, v) + dy);
            lv_frame(&mut h, &mut w, vec![egui::Event::PointerMoved(p)]);
            lv_frame(&mut h, &mut w, Vec::new());
            assert_eq!(h.cursor, egui::CursorIcon::ResizeVertical, "{v} {dy}");
        }
        // Above the top ▶ in the strip: outside the pair zone.
        let p = Pos2::new(LV_RECT.left() + 3.0, lv_y(view, l[3]) - 20.0);
        lv_frame(&mut h, &mut w, vec![egui::Event::PointerMoved(p)]);
        lv_frame(&mut h, &mut w, Vec::new());
        assert_eq!(h.cursor, egui::CursorIcon::Default);
    }

    /// U-20: an inner line dragged onto its neighbour stops [`LV_MIN_GAP`] points before it
    /// (the user's collapse of MFSK-8 lines), and a ▶ marker cannot squeeze the lines
    /// together below that gap either.
    #[test]
    fn lv_lines_cannot_collapse() {
        use crate::ui_kit::harness::Harness;
        let mut w = lv_win(8);
        let mut h = Harness::new();
        lv_frame(&mut h, &mut w, Vec::new());
        let view = w.value_range();
        let gap = f64::from(LV_MIN_GAP) * per_px(view);
        // Lines 6, 5, …, 1 each dragged far down: each stops `gap` above the one below.
        for i in (1..7).rev() {
            let l = w.params.lines();
            let p0 = Pos2::new(LV_RECT.left() + 8.0, lv_y(w.value_range(), l[i]));
            press_at(&mut h, &mut w, p0);
            let v = w.lv_drag.as_ref().unwrap().view;
            assert_eq!(w.lv_drag.as_ref().unwrap().grab, LvGrab::Line(i));
            lv_frame(
                &mut h,
                &mut w,
                vec![egui::Event::PointerMoved(Pos2::new(p0.x, 2000.0))],
            );
            let l = w.params.lines();
            let g = f64::from(LV_MIN_GAP) * per_px(v);
            assert!((l[i] - (l[i - 1] + g)).abs() < 1e-6, "line {i}: {l:?}");
            lv_frame(&mut h, &mut w, vec![button(Pos2::new(p0.x, 2000.0), false)]);
        }
        let l = w.params.lines();
        for k in 1..l.len() {
            assert!(l[k] > l[k - 1], "order kept {l:?}");
        }
        // The top ▶ dragged down onto the bottom one: the smallest gap stays ≥ gap.
        let p = w.params.clone();
        let gaps = |l: &[f64]| {
            l.windows(2)
                .map(|w| w[1] - w[0])
                .fold(f64::INFINITY, f64::min)
        };
        let g = gap.min(0.5 * gaps(&p.lines()));
        let q = lv_drag_apply(&p, LvGrab::Line(7), -1e6, (0.0, 1e4), per_px(view));
        let lq = q.lines();
        assert!(gaps(&lq) >= g * (1.0 - 1e-9), "{lq:?}");
        assert!(q.hi > q.lo);
    }

    /// U-20: lines on top of each other can be pulled apart: moving up takes the topmost of
    /// the group, moving down the lowest.
    #[test]
    fn lv_overlapping_lines_separate_by_direction() {
        use crate::ui_kit::harness::Harness;
        for (dy, moved) in [(-30.0f32, 2usize), (30.0, 1)] {
            let mut w = lv_win(4);
            w.params.level_lines = Some(vec![1400.0, 1500.0, 1500.0, 1600.0]);
            let mut h = Harness::new();
            lv_frame(&mut h, &mut w, Vec::new());
            let view = w.value_range();
            let p0 = Pos2::new(LV_RECT.left() + 8.0, lv_y(view, 1500.0));
            press_at(&mut h, &mut w, p0);
            assert_eq!(w.lv_drag.as_ref().unwrap().grab, LvGrab::Group(1, 2));
            // Below the decision distance nothing moves yet.
            lv_frame(
                &mut h,
                &mut w,
                vec![egui::Event::PointerMoved(p0 + Vec2::new(0.0, dy.signum()))],
            );
            assert_eq!(w.params.lines()[1..3], [1500.0, 1500.0]);
            let p = p0 + Vec2::new(0.0, dy);
            lv_frame(&mut h, &mut w, vec![egui::Event::PointerMoved(p)]);
            let l = w.params.lines();
            let want = 1500.0 - f64::from(dy) * per_px(view);
            assert!((l[moved] - want).abs() < 1e-6, "dy {dy}: {l:?}");
            assert_eq!(l[3 - moved], 1500.0, "the other line stays");
            lv_frame(&mut h, &mut w, vec![button(p, false)]);
        }
    }

    /// U-20 rules of [`lv_drag_apply`]: markers scale individual lines proportionally, the
    /// markers cannot cross, the decision line stays between them, "all" stops at the range.
    #[test]
    fn lv_drag_apply_rules() {
        let view = (0.0, 100.0);
        // One value unit of gap ([`LV_MIN_GAP`] points).
        const PX: f64 = 1.0 / LV_MIN_GAP as f64;
        let mut p = FskDemodParams::new(100.0, 4, 20.0, 80.0);
        p.level_lines = Some(vec![20.0, 30.0, 60.0, 80.0]);
        // Top ▶ 80 → 50: span 60 → 30, inner lines keep their relative positions.
        let q = lv_drag_apply(&p, LvGrab::Line(3), -30.0, view, PX);
        assert_eq!(q.lines(), vec![20.0, 25.0, 40.0, 50.0]);
        assert_eq!((q.lo, q.hi), (20.0, 50.0));
        // Bottom ▶ up 10: 30 … 80.
        let q = lv_drag_apply(&p, LvGrab::Line(0), 10.0, view, PX);
        let l = q.lines();
        assert!((l[1] - (30.0 + 10.0 * 50.0 / 60.0)).abs() < 1e-9, "{l:?}");
        // Equal spacing stays equal.
        let e = FskDemodParams::new(100.0, 4, 20.0, 80.0);
        let q = lv_drag_apply(&e, LvGrab::Line(3), 10.0, view, PX);
        assert!(q.level_lines.is_none());
        assert_eq!(q.hi, 90.0);
        // The ▶ cannot cross: the gaps shrink to one unit each and pack against it.
        let q = lv_drag_apply(&p, LvGrab::Line(3), -500.0, view, PX);
        assert_eq!(q.lines(), vec![20.0, 21.0, 22.0, 23.0]);
        // Squeezing again (from the packed lines) does not shrink the gap further.
        let q2 = lv_drag_apply(&q, LvGrab::Line(3), -500.0, view, PX);
        assert_eq!(q2.lines(), q.lines());
        // A decision line on the other marker stays when a marker moves without pushing it.
        let mut d = FskDemodParams::new(100.0, 2, 20.0, 80.0);
        d.threshold = Some(20.0);
        let q = lv_drag_apply(&d, LvGrab::Line(1), -10.0, view, PX);
        assert_eq!(q.threshold, Some(20.0));
        // A fully collapsed stack: the top ▶ takes only the top line out.
        let mut c = FskDemodParams::new(100.0, 4, 50.0, 50.0);
        c.level_lines = Some(vec![50.0; 4]);
        let q = lv_drag_apply(&c, LvGrab::Line(3), 10.0, view, PX);
        assert_eq!(q.lines(), vec![50.0, 50.0, 50.0, 60.0]);
        // Clamped to the view.
        let q = lv_drag_apply(&p, LvGrab::Line(3), 500.0, view, PX);
        assert_eq!(q.hi, 100.0);
        // FSK-2 decision line: between the markers; a marker pushes it along.
        let mut f = FskDemodParams::new(100.0, 2, 20.0, 80.0);
        let q = lv_drag_apply(&f, LvGrab::Decision, 90.0, view, PX);
        assert_eq!(q.threshold, Some(79.0), "one gap inside the markers");
        f.threshold = Some(70.0);
        let q = lv_drag_apply(&f, LvGrab::Line(1), -20.0, view, PX);
        assert_eq!((q.hi, q.threshold), (60.0, Some(59.0)));
        // All: one Δ, stopped by the range.
        let q = lv_drag_apply(&f, LvGrab::All, 50.0, view, PX);
        assert_eq!((q.lo, q.hi, q.threshold), (40.0, 100.0, Some(90.0)));
        let q = lv_drag_apply(&p, LvGrab::All, -5.0, view, PX);
        assert_eq!(q.lines(), vec![15.0, 25.0, 55.0, 75.0]);
        // Group / Nothing: no change.
        assert_eq!(lv_drag_apply(&p, LvGrab::Group(1, 2), 5.0, view, PX), p);
        assert_eq!(lv_drag_apply(&p, LvGrab::Nothing, 5.0, view, PX), p);
    }

    /// Press at `p`, move to each of `ys` (same x), release at the last one.
    fn lv_drag_to(
        h: &mut crate::ui_kit::harness::Harness,
        w: &mut FskWin,
        p: Pos2,
        ys: &[f32],
    ) -> (f64, f64) {
        let view = press_at(h, w, p);
        for &y in ys {
            lv_frame(h, w, vec![egui::Event::PointerMoved(Pos2::new(p.x, y))]);
        }
        let end = Pos2::new(p.x, ys.last().copied().unwrap_or(p.y));
        lv_frame(h, w, vec![button(end, false)]);
        view
    }

    /// U-20 review: dense MFSK (128 levels, ≈ 3 points apart): the top ▶ still narrows the
    /// span, and an inner line moves over its whole allowed range (half way to each
    /// neighbour).
    #[test]
    fn lv_dense_mfsk_lines_move() {
        use crate::ui_kit::harness::Harness;
        let mut w = lv_win(128);
        let mut h = Harness::new();
        lv_frame(&mut h, &mut w, Vec::new());
        let view = w.value_range();
        let px = per_px(view);
        let (lo0, hi0) = (w.params.lo, w.params.hi);
        let p0 = Pos2::new(LV_RECT.left() + 4.0, lv_y(view, hi0));
        press_at(&mut h, &mut w, p0);
        assert_eq!(w.lv_drag.as_ref().unwrap().grab, LvGrab::Line(127));
        lv_frame(
            &mut h,
            &mut w,
            vec![egui::Event::PointerMoved(p0 + Vec2::new(0.0, 40.0))],
        );
        assert!(
            (w.params.hi - (hi0 - 40.0 * px)).abs() < 1e-6,
            "{} vs {}",
            w.params.hi,
            hi0 - 40.0 * px
        );
        assert_eq!(w.params.lo, lo0);
        lv_frame(
            &mut h,
            &mut w,
            vec![button(p0 + Vec2::new(0.0, 40.0), false)],
        );
        // An inner line: up to one gap below the upper neighbour, then down to one gap
        // above the lower one (one drag); the gap is half the mean spacing of 128 lines
        // over the display (< 6 points).
        let mut w = lv_win(128);
        let mut h = Harness::new();
        lv_frame(&mut h, &mut w, Vec::new());
        let view = w.value_range();
        let l = w.params.lines();
        let g = (view.1 - view.0) * 0.5 / 127.0;
        assert!(g < f64::from(LV_MIN_GAP) * per_px(view));
        let p0 = Pos2::new(LV_RECT.left() + 8.0, lv_y(view, l[64]));
        press_at(&mut h, &mut w, p0);
        assert_eq!(w.lv_drag.as_ref().unwrap().grab, LvGrab::Line(64));
        for (y, want) in [(p0.y - 30.0, l[65] - g), (p0.y + 30.0, l[63] + g)] {
            lv_frame(
                &mut h,
                &mut w,
                vec![egui::Event::PointerMoved(Pos2::new(p0.x, y))],
            );
            let got = w.params.lines()[64];
            assert!((got - want).abs() < 1e-6, "{got} vs {want}");
        }
    }

    /// U-20 review: a click without motion changes nothing (no individual lines, no pinned
    /// threshold, no lo / hi swap, no demodulation); neither does a 1-point jitter.
    #[test]
    fn lv_click_changes_nothing() {
        use crate::ui_kit::harness::Harness;
        // FSK-2 with swapped markers, a click on the decision line.
        let mut w = lv_win(2);
        (w.params.lo, w.params.hi) = (1600.0, 1400.0);
        let before = w.params.clone();
        let mut h = Harness::new();
        lv_frame(&mut h, &mut w, Vec::new());
        let view = w.value_range();
        let p = Pos2::new(LV_RECT.center().x, lv_y(view, 1500.0));
        lv_drag_to(&mut h, &mut w, p, &[]);
        assert_eq!(w.params, before);
        assert!(!w.dirty);
        // MFSK-4, a click with 1 point of jitter on an inner line.
        let mut w = lv_win(4);
        let before = w.params.clone();
        let mut h = Harness::new();
        lv_frame(&mut h, &mut w, Vec::new());
        let view = w.value_range();
        let p = Pos2::new(LV_RECT.left() + 8.0, lv_y(view, w.params.lines()[1]));
        lv_drag_to(&mut h, &mut w, p, &[p.y + 1.0]);
        assert_eq!(w.params, before);
        assert!(w.params.level_lines.is_none());
        assert!(!w.dirty);
    }

    /// U-20 review: the FSK-2 decision line wins a tie with a level line (so it can always
    /// be pulled off a marker it sits on).
    #[test]
    fn lv_decision_wins_a_tie() {
        use crate::ui_kit::harness::Harness;
        let mut w = lv_win(2);
        w.params.threshold = Some(1400.0);
        let mut h = Harness::new();
        lv_frame(&mut h, &mut w, Vec::new());
        let view = w.value_range();
        let num_x = LV_RECT.right() - NUM_W;
        for x in [LV_RECT.left() + 4.0, LV_RECT.center().x] {
            let q = Pos2::new(x, lv_y(view, 1400.0));
            assert_eq!(w.lv_pick(q, LV_RECT, num_x, view), LvGrab::Decision);
        }
    }

    /// U-20 review: the vertical zoom buttons and the full view drop the range kept after a
    /// drag.
    #[test]
    fn lv_zoom_drops_the_kept_range() {
        use crate::ui_kit::harness::Harness;
        let mut w = lv_win(2);
        let mut h = Harness::new();
        lv_frame(&mut h, &mut w, Vec::new());
        let view = w.value_range();
        let p = Pos2::new(LV_RECT.left() + 4.0, lv_y(view, w.params.hi));
        lv_drag_to(&mut h, &mut w, p, &[p.y + 10.0]);
        assert!(w.lv_view.is_some());
        w.set_vzoom(w.vzoom * 1.5);
        assert!(w.lv_view.is_none());
        assert_ne!(w.value_range(), view);
        lv_drag_to(&mut h, &mut w, p, &[p.y + 10.0]);
        assert!(w.lv_view.is_some());
        w.full_view();
        assert!(w.lv_view.is_none());
        // At the zoom limit the button still drops it.
        w.vzoom = 100.0;
        w.lv_view = Some(LvView {
            view,
            key: line_key(&w.params),
            vzoom: 100.0,
        });
        w.set_vzoom(150.0);
        assert_eq!(w.vzoom, 100.0);
        assert!(w.lv_view.is_none());
    }

    fn tr_frame(h: &mut crate::ui_kit::harness::Harness, w: &mut FskWin, ev: Vec<egui::Event>) {
        h.frame(ev, &mut |ui: &mut egui::Ui| w.signal_plot(ui, 300.0));
    }

    /// U-20 review: in the trace plot a level line moves with the pointer at the Y range of
    /// the press (frozen), the lines keep their gap, the demodulation runs on the release
    /// only, and a click changes nothing.
    #[test]
    fn trace_line_drag() {
        use crate::ui_kit::harness::Harness;
        let mut w = lv_win(4);
        w.display = FskDisplay::Trace;
        let mut h = Harness::new();
        tr_frame(&mut h, &mut w, Vec::new());
        tr_frame(&mut h, &mut w, Vec::new());
        let tr = w.tr_last.unwrap();
        let b0 = (tr.bounds().min()[1], tr.bounds().max()[1]);
        let px = (b0.1 - b0.0) / f64::from(tr.frame().height());
        let l0 = w.params.lines();
        let x = tr.frame().center().x;
        // A click on line 2: nothing.
        let before = w.params.clone();
        let p = Pos2::new(x, tr.position_from_point_y(l0[2]));
        for ev in [
            vec![egui::Event::PointerMoved(p)],
            vec![button(p, true)],
            vec![button(p, false)],
        ] {
            tr_frame(&mut h, &mut w, ev);
        }
        assert_eq!(w.params, before);
        assert!(!w.dirty);
        // Line 2 down by 1 point per frame: exactly with the pointer, Y range frozen.
        tr_frame(&mut h, &mut w, vec![button(p, true)]);
        for k in 1..=20 {
            tr_frame(
                &mut h,
                &mut w,
                vec![egui::Event::PointerMoved(p + Vec2::new(0.0, k as f32))],
            );
            let t = w.tr_last.unwrap();
            assert_eq!((t.bounds().min()[1], t.bounds().max()[1]), b0, "frame {k}");
            let got = w.params.lines()[2];
            // 1 point is still a click.
            let want = if k == 1 {
                l0[2]
            } else {
                l0[2] - f64::from(k) * px
            };
            assert!((got - want).abs() < 1e-6 * want.abs(), "{got} vs {want}");
            assert!(!w.dirty);
            assert_eq!(h.cursor, egui::CursorIcon::ResizeVertical);
        }
        // Far down: stops one gap above line 1.
        let far = p + Vec2::new(0.0, 2000.0);
        tr_frame(&mut h, &mut w, vec![egui::Event::PointerMoved(far)]);
        let l = w.params.lines();
        let g = f64::from(LV_MIN_GAP) * px;
        assert!((l[2] - (l0[1] + g)).abs() < 1e-6 * l0[1], "{l:?}");
        tr_frame(&mut h, &mut w, vec![button(far, false)]);
        assert!(w.tr_drag.is_none());
        assert!(w.dirty, "demodulated once on the release");
    }

    /// U-20 review: a drag whose release the display does not see (focus lost) ends in
    /// `ui()` and demodulates once; the same press does not start a new drag.
    #[test]
    fn lv_drag_ends_when_the_focus_is_lost() {
        use crate::ui_kit::harness::Harness;
        let mut w = lv_win(2);
        let mut h = Harness::new();
        lv_frame(&mut h, &mut w, Vec::new());
        let view = w.value_range();
        let p = Pos2::new(LV_RECT.left() + 4.0, lv_y(view, w.params.hi));
        press_at(&mut h, &mut w, p);
        lv_frame(
            &mut h,
            &mut w,
            vec![egui::Event::PointerMoved(p + Vec2::new(0.0, 10.0))],
        );
        assert!(w.lv_drag.is_some());
        // Frames of the display plus the end-of-frame check of `ui()`.
        let mut t = 1000.0;
        let mut frame = |h: &mut Harness, w: &mut FskWin, focused: bool, ev: Vec<egui::Event>| {
            t += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 1000.0))),
                time: Some(t),
                focused,
                events: ev,
                ..Default::default()
            };
            let out = h.ctx.run_ui(input, |ui| {
                let resp = ui.interact(LV_RECT, egui::Id::unique("lv"), Sense::click_and_drag());
                w.levels_view(ui, LV_RECT, &resp);
                w.end_unseen_drags(ui);
            });
            out.drop_without_applying_deltas();
        };
        frame(&mut h, &mut w, false, Vec::new());
        assert!(w.lv_drag.is_none());
        assert!(w.drag_block);
        assert!(w.dirty, "demodulation once");
        w.dirty = false;
        let after = w.params.clone();
        // More unfocused frames with the button down and the pointer moving, then a
        // focused one, still down: no new drag, nothing moves, no new demodulation.
        for k in 1..=4 {
            let q = p + Vec2::new(0.0, 10.0 + 5.0 * k as f32);
            frame(&mut h, &mut w, false, vec![egui::Event::PointerMoved(q)]);
            assert!(w.lv_drag.is_none(), "unfocused frame {k}");
            assert_eq!(w.params, after);
            assert!(!w.dirty);
        }
        let q = p + Vec2::new(0.0, 40.0);
        frame(&mut h, &mut w, true, vec![egui::Event::PointerMoved(q)]);
        assert!(w.lv_drag.is_none());
        assert_eq!(w.params, after);
        assert!(!w.dirty);
        assert!(w.drag_block);
        // The release clears the block; the next press drags again.
        frame(&mut h, &mut w, true, vec![button(q, false)]);
        assert!(!w.drag_block);
        assert_eq!(w.params, after);
    }
}

#[cfg(test)]
mod u20_tester_tests;
