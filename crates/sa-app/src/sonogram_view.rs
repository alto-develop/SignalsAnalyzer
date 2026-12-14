//! The sonogram (working) window body laid out as in SA 6.2.x (UI-1, SA help item22 /
//! item269_2):
//!
//! * upper toolbar: `SizeFFT · Shear · Image · WinF · Fl · Fu · ALC · HRes · Info · Waveform`
//!   (S-1…S-6, S-8; the automatic level and Top live in the Image combo, Kaiser β in WinF);
//! * the GPU sonogram with axes, V/H markers (S-7, M-1), the semi-transparent Info overlay
//!   (Fu, Fc, Fl, dF, t1, t2, dT, S, Br, Sc — see [`crate::info_overlay`]), the cursor readout
//!   (M-3) and floating measurement labels; levels on SA's scale `20·log10(|X|/N + 1)`
//!   (0 dB = silence, GitHub issue #4), stretched images drawn bicubic (issue #1);
//! * the colour control at the right of the plot ([`crate::color_strip`]);
//! * the Waveform strip under the time scale when the Waveform box is ticked (U-8, see
//!   `wave_strip`): the samples on the sonogram's time axis with the shared V markers;
//! * the time scroll bar;
//! * the lower toolbar: one row of icon buttons in SA's order (6.0.2 numbering 1–25 plus the
//!   6.2.x additions where the 6.2.5.8 toolbar has them; see [`SonogramView::sa_toolbar`]),
//!   ending with `R · [value ▾] · S` (Resample / Shift, T-19, T-20);
//! * the popup menu (C-1…C-4): Save as ▸, Wave Form module, Measurement of Freq, Auto define
//!   params, Correction of BR, Cancel.
//!
//! The Harmonics (X^N) window uses the same body with its own lower bar
//! ([`SonogramView::ui_with`], [`SonoMode::Harmonics`]).
//!
//! Mouse scheme: see [`crate::markers`] (Help › Markers and mouse).
//! Markers stay on screen when scrolling (U-13, Options menu, on by default): a pan of the
//! time axis (scroll bar, wheel, middle-drag — also in the Waveform strip) moves the V markers
//! with the screen ([`markers::follow_pan`]); a right click on a V marker fixes it (red): it
//! keeps its time and is the anchor of the next drag. Zooming never moves the markers.
//! Wheel / two-finger scroll → pan time; Cmd/Ctrl+wheel or pinch → zoom time;
//! Alt/Option+wheel or Alt+pinch → zoom frequency.
//!
//! Time scale (SA, S-1/S-2): every FFT column is one pixel — one logical point, so a window
//! shows as much signal as SA's window of the same size on a 100 % Windows display — on open
//! and after every Shear change (SizeFFT with Shear = Size/k), keeping the left edge. A larger
//! hop fits more signal into the window; a smaller one makes the signal wider than the
//! window and the scroll bar moves through it. A signal shorter than the window is shown from
//! its start. Resizing the window keeps the scale. Cmd+wheel zoom, the zoom buttons and a
//! restored session still set any scale.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Id, PointerButton, Pos2, Rect, RichText, Sense,
    Stroke, Vec2, pos2, vec2,
};
use sa_analysis::{OpKind, Operation, SonogramModel, Tile};
use sa_core::format::{format_mmss, freq_tick_label, nice_ticks, time_tick_label, time_ticks};
use sa_core::{Selection, Signal, SignalInfo};
use sa_dsp::{MAX_FFT_SIZE, MIN_FFT_SIZE, StftParams, WindowKind};
use sa_render::{BACKGROUND, LevelMap, Palette};

use crate::color_strip::{self, ColorStrip};
use crate::commands::Command;
use crate::info_overlay::{self, Shared};
use crate::markers::{self, Drag, LinePos, Zone};
use crate::overview::Overview;
use crate::plot_cursor::{PlotDrag, PlotHit};
use crate::plot_util::{HZ_DEC, HZ_DEC_FINE, fmt_freq, fmt_hz};
use crate::sa_icons::{Icon, icon_button};
use crate::ui_kit;
use crate::view_state::{Range, ViewState};

mod wave_strip;
pub use wave_strip::IqTrace;
use wave_strip::WaveStrip;

/// Width of the frequency axis gutter (the same as the WF window's Y scale, U-21).
const AXIS_W: f32 = crate::scales::AXIS_W;
/// Height of the time axis gutter (the same as the WF window's X scale, U-21).
const AXIS_H: f32 = crate::scales::AXIS_H;
/// Height of the time scroll bar (U-6).
const SCROLL_H: f32 = 16.0;

pub(crate) const V_COLOR: Color32 = Color32::from_rgb(255, 255, 255);
/// A fixed V marker (U-13), as the locked marker of the WF window.
pub(crate) const FIXED_COLOR: Color32 = Color32::from_rgb(235, 50, 50);
const H_COLOR: Color32 = Color32::from_rgb(255, 110, 255);
/// Dynamic ranges offered by the Image combo (SA shows "- 40 db" … "- 83 db").
const IMAGE_DB: [f32; 10] = [30.0, 40.0, 50.0, 60.0, 65.0, 70.0, 80.0, 90.0, 100.0, 120.0];

/// Something the user asked for that the app has to carry out (jobs, dialogs, audio).
#[derive(Debug, Clone, PartialEq)]
pub enum ViewAction {
    /// Run a signal-preparation operation on this window (result in a new window).
    Op(Operation),
    /// Save as ▸ WaveFile (E-1, C-1).
    SaveAs,
    /// Save as ▸ DataFile (headerless RAW).
    SaveAsData,
    /// Play the V fragment or the whole signal (T-2).
    Play,
    /// Stop playback.
    StopPlay,
    /// Stop the current process (G-6, lower-panel function 5): cancels the running jobs.
    StopJobs,
    /// Run an operation from the WaveForm window: the result opens as a WF window.
    OpWave(Operation),
    /// Open the WaveForm window of this document (C-2, "Wave Form module").
    OpenWave,
    /// Open a Spectrum window of the V fragment (SP-1).
    Spectrum,
    /// Measurement of Freq on the V × H selection (C-3).
    MeasureFreq,
    /// ADP / "Auto define params": estimate Br from the V × H selection (B-2).
    Adp,
    /// CCF of the V fragment drawn over the signal in the WF window (T-22, W-7).
    Ccf,
    /// Show the sonogram of a document whose window shows the WaveForm.
    ShowSonogram,
    /// Open a PhasePlane window on the V × H selection (P-1).
    PhasePlane,
    /// Open the Harmonics (X^N) window on the V × H selection (H-1).
    Harmonics,
    /// Open the AOF window on the V × H selection (A-1).
    Aof,
    /// Open an FSK-2 / MFSK demodulator on the V fragment (W-6); `levels` 0 → n-Ary or 4;
    /// `markers` on the extreme levels.
    FskDemod {
        levels: u32,
        markers: Option<(f64, f64)>,
    },
    /// Open the VMW raster window (V-1).
    Vmw,
    /// Open the OFDM window on the V × H selection (O-1…O-36).
    Ofdm,
    /// Set n-Ary and shift of the document (Count freqs / AOF).
    SetGrid(u32, Option<f64>),
    /// Open the Correction of BR dialog (C-4).
    CorrectBrDialog,
    /// Br typed into the Info overlay.
    SetBr(f64),
    /// Sc typed into the Info overlay.
    SetSc(f64),
}

/// Initial sonogram settings from the command line (mainly for `--screenshot`).
#[derive(Debug, Clone, Default)]
pub struct StartupView {
    pub fft_size: Option<usize>,
    pub hop: Option<usize>,
    pub window: Option<WindowKind>,
    pub palette: Option<Palette>,
    pub alc: bool,
    pub show_waveform: bool,
    pub image_db: Option<f32>,
    /// Fixed Top level (dB); `None` → automatic level.
    pub top_db: Option<f32>,
    /// Zoom to this time range (s).
    pub view_time: Option<(f64, f64)>,
    /// Zoom to this frequency range (Hz).
    pub view_freq: Option<(f64, f64)>,
    /// HRes on.
    pub hres: bool,
    /// Blocky (nearest) drawing of stretched images instead of bicubic.
    pub no_interp: bool,
}

/// Which window the sonogram body belongs to (popup menu and lower toolbar).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SonoMode {
    /// A document (working) window.
    #[default]
    Main,
    /// The Harmonics (X^N) window: popup with Measurement of Freq and Cancel only.
    Harmonics,
}

/// Upper-toolbar settings of a sonogram window ([`SonogramView::settings`]).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SonoSettings {
    /// SizeFFT.
    pub fft_size: usize,
    /// Shear (hop) in samples.
    pub hop: usize,
    /// Shear as SizeFFT / k.
    pub hop_ratio: Option<usize>,
    /// WinF.
    pub window: WindowKind,
    /// Kaiser β.
    pub beta: f64,
    /// Image / Top / ALC.
    pub map: LevelMap,
    /// Palette.
    pub palette: Palette,
    /// Automatic Top level.
    pub auto_level: bool,
    /// Edge of the band operations, Hz (`None`: automatic).
    pub edge_hz: Option<f64>,
    /// HRes (SA 6.1.2.0); absent in sessions saved before it existed (off).
    #[serde(default)]
    pub hres: bool,
    /// Scale of the levels in `map`: 1 = SA's `20·log10(|X|/N + 1)`; 0 (sessions saved
    /// before it existed) = dBFS, converted on load.
    #[serde(default)]
    pub level_scale: u8,
    /// The automatic levels set the range too (colour control); `false` (and sessions saved
    /// before it existed): the range is the Image value.
    #[serde(default)]
    pub range_auto: bool,
    /// Smooth (bicubic) drawing of stretched images (GitHub issue #1); on by default.
    #[serde(default = "yes")]
    pub interp: bool,
}

fn yes() -> bool {
    true
}

/// [`SonoSettings::level_scale`] of SA's scale.
pub const LEVEL_SCALE_SA: u8 = 1;

/// Session state of a sonogram window ([`SonogramView::session_state`]).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SonoState {
    pub settings: Option<SonoSettings>,
    /// Fixed Top level (dB) when the automatic level is off.
    pub top_db: Option<f32>,
    /// Visible `[t0, t1, f_lo, f_hi]` (s, Hz).
    pub range: Option<[f64; 4]>,
    pub info_on: Option<bool>,
    /// The Waveform check box (U-8).
    pub show_waveform: bool,
    /// Height of the Waveform strip (points); absent: the default.
    pub waveform_h: Option<f32>,
    /// Trace of an I/Q signal in the Waveform strip; absent: |I+jQ|.
    pub waveform_iq: Option<IqTrace>,
    /// The R/S value field.
    pub rs_text: Option<String>,
    /// Floating measurement labels `(t, f, text, offset)`.
    pub labels: Vec<(f64, f64, String, [f32; 2])>,
}

/// A floating measurement label (SA help item22: "the small floating window, which can be
/// moved by mouse, while left button is pushed. Right-mouse click removes the floating
/// window").
#[derive(Debug, Clone, PartialEq)]
pub struct FloatLabel {
    /// Anchor time (s) and frequency (Hz of this window).
    pub t: f64,
    pub f: f64,
    /// Text, e.g. `1729.32 Hz`.
    pub text: String,
    /// Offset from the anchor after dragging (points).
    pub offset: Vec2,
}

/// The `R · [value ▾] · S` presets of SA 6.2.1.8 (SA help item204 / item203_1): `Freq Rate`
/// (the sample rate), `Freq Up` / `Freq Low` (2 × the upper / lower H marker, for R) and
/// `dFreq+` / `dFreq-` (± the H-marker spacing, for S; 6.2.4+ captions). `None` where the H
/// markers are not set.
pub fn rs_presets(sr: f64, freq: Option<(f64, f64)>) -> [(&'static str, Option<f64>); 5] {
    let band = freq.map(|(a, b)| (a.min(b), a.max(b)));
    [
        ("Freq Rate", Some(sr)),
        ("Freq Up", band.map(|(_, hi)| 2.0 * hi.abs())),
        ("Freq Low", band.map(|(lo, _)| 2.0 * lo.abs())),
        ("dFreq+", band.map(|(lo, hi)| hi - lo)),
        ("dFreq-", band.map(|(lo, hi)| lo - hi)),
    ]
}

/// Characters field 24 shows without scrolling in the compact bar (U-15): a typed
/// `-nnnnnnnnnn.nn` ([`ui_kit::FREQ_FIELD_CHARS`]) and a preset of [`rs_preset_text`] below
/// 100 MHz with all its 6 decimals (`-99999999.999999`).
pub const RS_FIELD_CHARS: usize = 16;

/// Width of field 24 (U-15): [`RS_FIELD_CHARS`] characters of `font` in the compact bar, two
/// more in the normal one.
pub fn rs_field_width(ui: &egui::Ui, font: &FontId, compact: bool) -> f32 {
    let chars = RS_FIELD_CHARS + if compact { 0 } else { 2 };
    ui_kit::text_field_width(ui, font, chars, false)
}

/// Text a preset of field 24's list writes into the field: up to 6 decimals, exact rates
/// kept (`48000`, `-4999999.999999`).
pub fn rs_preset_text(v: f64) -> String {
    info_overlay::num(v, 6)
}

/// The lower toolbar of a sonogram window body: draws into the `Ui` under the scroll bar with
/// the view, its selection and the process indicator, and pushes actions.
pub type LowerBar<'a> = dyn FnMut(&mut SonogramView, &mut egui::Ui, &Selection, Option<(&str, f32)>, &mut Vec<ViewAction>)
    + 'a;

/// Sonogram state of one window.
pub struct SonogramView {
    /// The lower toolbar is narrow: compact process indicator and value field.
    compact_bar: bool,
    model: SonogramModel,
    model_id: u64,
    info: SignalInfo,
    // Upper toolbar.
    fft_size: usize,
    hop: usize,
    /// `Some(k)`: Shear follows SizeFFT / k ("Size", "Size/2" … "Size/64").
    hop_ratio: Option<usize>,
    window: WindowKind,
    beta: f64,
    pub map: LevelMap,
    pub palette: Palette,
    pub view: ViewState,
    /// Waveform strip under the sonogram (U-8: the Waveform check box; also View ▸ Waveform
    /// strip).
    pub show_waveform: bool,
    /// The Waveform strip's state (samples, pyramid, height).
    wave: WaveStrip,
    /// Height of the strip included in `bottom_h` (layout: a new height applies at once).
    wave_in_bottom: f32,
    /// The Waveform check box of the last frame (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    last_wave_box: Rect,
    /// The Remove DC offset button of the last frame (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    last_dc_button: Rect,
    /// Visible part of the lower toolbar's icon row and its scroll bar (U-22), last frame
    /// (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    last_lower_row: Rect,
    #[cfg_attr(not(test), allow(dead_code))]
    last_lower_bar: Option<Rect>,
    /// The Spectrum button of the last frame (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    last_spectrum_button: Rect,
    /// Info overlay on (the Info checkbox).
    pub info_on: bool,
    /// HRes checkbox (SA's sharpening along frequency, a display post-process).
    hres: bool,
    /// HRes tiles, computed on their own thread (started on the first use of HRes).
    hres_worker: Option<sa_analysis::hres_view::HresWorker>,
    /// HRes tiles of the last frame not computed yet.
    hres_missing: usize,
    /// Smooth (bicubic) drawing of stretched images.
    pub interp: bool,
    /// The automatic levels set the range too (else the Image value stays).
    range_auto: bool,
    /// SA level factor `k` of the current STFT parameters (`sa_dsp::level::sa_level_k`).
    level_k: f32,
    /// The colour control.
    strip: ColorStrip,
    /// Hop for which SA's time scale (1 FFT column per point) was set; `None`: not yet.
    fit_hop: Option<usize>,
    /// Plot width (points) of the last frame: resizing keeps the time scale.
    last_plot_w: Option<f32>,
    /// Popup menu and lower toolbar variant.
    pub mode: SonoMode,
    /// Markers hidden by a double-click (M-1, U-2).
    stash: Option<Selection>,
    drag: Option<Drag>,
    /// The fixed (red) V marker (U-13): its sample and its place on the screen when it was
    /// fixed (fraction of the plot width), where it returns when freed off screen.
    fixed_v: Option<(usize, f64)>,
    /// The fixed (locked) marker of the document's other window (its WF window), set by the
    /// app every frame: the markers are shared, so a pan here keeps it in place too (U-13).
    pub other_fixed: Option<usize>,
    /// Time-axis pans (s) not yet applied to the markers (U-13).
    panned: f64,
    /// Sub-sample remainder of the marker shifts (U-13): slow pans at a high zoom add up.
    pan_resid: f64,
    /// Markers moved by pans since the app last asked (before, after): view navigation, not
    /// an Undo step ([`SonogramView::take_marker_follow`]).
    followed: Option<(Selection, Selection)>,
    /// Exact tiles missing in the last frame (0 = the image is complete).
    missing: usize,
    total: usize,
    /// Cursor readout text.
    readout: Option<String>,
    /// Field 24 of the lower toolbar: new sample rate for R (23, T-19) or Δf for S (25,
    /// T-20); fractional values allowed.
    rs_text: String,
    /// Automatic Top level from the visible tiles (S-3, see `sa_analysis::levels`).
    pub auto_level: bool,
    /// Band whose statistics set the automatic level (the kept band of a Filter result,
    /// `sa_analysis::levels::level_band`); `None` → the visible band.
    pub level_band: Option<(f64, f64)>,
    /// DC offset removed from this document (U-1): an extra `DC` line in the Info overlay.
    pub dc: Option<sa_dsp::dc::DcOffset>,
    /// View and STFT parameters of the last automatic level; `pending`: recompute once the
    /// tiles of the current view are complete.
    level_key: Option<(Range, StftParams, u32)>,
    level_pending: bool,
    /// Input time (s) when `level_key` last changed (debounce while panning / zooming).
    level_key_time: f64,
    /// An automatic level has been computed at least once.
    level_done: bool,
    /// Height of everything below the plot in the last frame (layout).
    bottom_h: f32,
    /// Edge (transition width) of the band operations in Hz; `None` → automatic,
    /// 2 × the current sonogram bin width (`2·sr/SizeFFT`).
    pub edge_hz: Option<f64>,
    /// Set by the app: this window's signal is playing.
    pub playing: bool,
    /// Popup menu open at this position.
    menu: Option<Pos2>,
    /// Info overlay line being edited (Br / Sc) and its text.
    /// Overlay value being edited in place: `(line, text, seed)`; only a text that differs
    /// from the seed commits (U-16).
    edit: Option<(info_overlay::Line, String, String)>,
    /// Floating measurement labels.
    pub labels: Vec<FloatLabel>,
    label_rects: Vec<Rect>,
    /// The plot rectangle of the last frame (tests: the scales are under and left of it).
    #[cfg_attr(not(test), allow(dead_code))]
    last_plot: Rect,
    label_drag: Option<usize>,
    /// Horizontal marker line (Hz of this window): the Harmonics window's `Control`.
    pub control_hz: Option<f64>,
    /// Harmonics window: `(carrier, N)` of its `(q)` signal; the Info overlay and the cursor
    /// read-out also show the original frequency `carrier + f/N` of a `(q)` frequency `f`.
    pub harm_map: Option<(f64, u32)>,
    /// Measurement of Freq of the popup is disabled for this reason (Harmonics window while
    /// Stⁿ calculates or a measurement runs).
    pub measure_block: Option<String>,
    /// Annotations of the document's file (SigMF, F-11), drawn when Options ▸ Show
    /// annotations is on.
    pub annotations: Option<Arc<sa_core::AnnotationSet>>,
    /// Screenshot mode: open the popup menu / the R/S preset list in the next frame.
    pub force_popup: bool,
    pub force_presets: bool,
}

impl std::fmt::Debug for SonogramView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SonogramView")
            .field("model_id", &self.model_id)
            .finish_non_exhaustive()
    }
}

impl SonogramView {
    /// Create the view and its model for a signal.
    pub fn new(
        model_id: u64,
        samples: sa_core::Samples,
        info: SignalInfo,
        ctx: &egui::Context,
    ) -> Self {
        let params = StftParams::default();
        let level_k = sa_dsp::level::sa_level_k(&params, info.kind) as f32;
        let wave = WaveStrip::new(samples.clone());
        let model = SonogramModel::new(samples, info.sample_rate, params)
            .expect("default STFT parameters are valid");
        let ctx = ctx.clone();
        model.set_notify(move || ctx.request_repaint());
        let layout = model.layout();
        let view = ViewState::new(
            info.duration_secs(),
            info.sample_rate,
            layout.full_freq_range(),
        );
        SonogramView {
            model,
            model_id,
            fft_size: params.fft_size,
            hop: params.hop,
            hop_ratio: Some(1),
            window: params.window,
            beta: 8.0,
            // SA's scale; the automatic levels replace it with the first image.
            map: LevelMap {
                top_db: 80.0,
                range_db: 60.0,
                alc: false,
            },
            palette: Palette::default(),
            view,
            show_waveform: false,
            wave,
            wave_in_bottom: 0.0,
            last_wave_box: Rect::NOTHING,
            last_dc_button: Rect::NOTHING,
            last_lower_row: Rect::NOTHING,
            last_lower_bar: None,
            last_spectrum_button: Rect::NOTHING,
            info_on: false,
            hres: false,
            hres_worker: None,
            hres_missing: 0,
            interp: true,
            range_auto: true,
            level_k,
            strip: ColorStrip::default(),
            fit_hop: None,
            last_plot_w: None,
            mode: SonoMode::Main,
            stash: None,
            drag: None,
            fixed_v: None,
            other_fixed: None,
            panned: 0.0,
            pan_resid: 0.0,
            followed: None,
            missing: 0,
            total: 0,
            readout: None,
            rs_text: info_overlay::num(info.sample_rate, 6),
            auto_level: true,
            level_band: None,
            dc: None,
            level_key: None,
            level_pending: false,
            level_key_time: 0.0,
            level_done: false,
            bottom_h: 60.0,
            edge_hz: None,
            playing: false,
            menu: None,
            edit: None,
            labels: Vec::new(),
            label_rects: Vec::new(),
            last_plot: Rect::NOTHING,
            label_drag: None,
            control_hz: None,
            harm_map: None,
            measure_block: None,
            annotations: None,
            force_popup: false,
            force_presets: false,
            compact_bar: false,
            info,
        }
    }

    /// GPU model id of this view.
    pub fn model_id(&self) -> u64 {
        self.model_id
    }

    /// Take over the toolbar settings of another view (the Harmonics window keeps them when
    /// St^n recomputes its signal).
    pub fn adopt_settings(&mut self, o: &SonogramView) {
        // U-19: the same SizeFFT / Shear in samples, SizeFFT made valid for the new (q) length.
        let (fft_size, hop, hop_ratio) = clamp_stft(o.fft_size, o.hop, o.hop_ratio, self.info.len);
        self.fft_size = fft_size;
        self.hop_ratio = hop_ratio;
        self.hop = hop;
        self.window = o.window;
        self.beta = o.beta;
        self.hres = o.hres;
        self.map = o.map;
        self.palette = o.palette;
        self.interp = o.interp;
        self.range_auto = o.range_auto;
        self.info_on = o.info_on;
        self.auto_level = o.auto_level;
        self.show_waveform = o.show_waveform;
        self.wave.height = o.wave.height;
        self.wave.iq = o.wave.iq;
        if let Err(e) = self.model.set_params(self.params()) {
            eprintln!("invalid sonogram parameters ({e})");
        }
        self.update_level_k();
    }

    /// Recompute [`SonogramView::level_k`] for the current STFT parameters.
    fn update_level_k(&mut self) {
        self.level_k = sa_dsp::level::sa_level_k(&self.params(), self.info.kind) as f32;
    }

    /// The upper-toolbar settings (SizeFFT, Shear, WinF, Image, palette, edge) — what Undo /
    /// Redo track as "parameter edits" of the window (X-3). The automatic level's Top is a
    /// result, not an edit: with the automatic level on it reads as 0.
    pub fn settings(&self) -> SonoSettings {
        let mut map = self.map;
        if self.auto_level {
            map.top_db = 0.0;
            if self.range_auto {
                // The automatic range is a result too (it follows the view).
                map.range_db = 0.0;
            }
        }
        SonoSettings {
            fft_size: self.fft_size,
            hop: self.hop,
            hop_ratio: self.hop_ratio,
            window: self.window,
            beta: self.beta,
            map,
            palette: self.palette,
            auto_level: self.auto_level,
            edge_hz: self.edge_hz,
            hres: self.hres,
            level_scale: LEVEL_SCALE_SA,
            range_auto: self.range_auto,
            interp: self.interp,
        }
    }

    /// Apply [`SonogramView::settings`] (Undo / Redo, session restore); invalid STFT
    /// parameters fall back to the defaults.
    pub fn set_settings(&mut self, s: &SonoSettings) {
        self.fft_size = s.fft_size;
        self.hop = s.hop.max(1);
        self.hop_ratio = s.hop_ratio;
        self.window = s.window;
        self.beta = s.beta;
        let (top, range) = (self.map.top_db, self.map.range_db);
        self.map = s.map;
        if s.auto_level {
            // Keep the current automatic level until it is recomputed.
            self.map.top_db = top;
            if s.range_auto {
                self.map.range_db = range;
            }
            self.level_key = None;
        }
        self.palette = s.palette;
        self.auto_level = s.auto_level;
        self.edge_hz = s.edge_hz;
        self.hres = s.hres;
        self.range_auto = s.range_auto;
        self.interp = s.interp;
        if self.model.set_params(self.params()).is_err() {
            let d = StftParams::default();
            self.fft_size = d.fft_size;
            self.hop = d.hop;
            self.hop_ratio = Some(1);
            let _ = self.model.set_params(self.params());
        }
        self.update_level_k();
        if s.level_scale != LEVEL_SCALE_SA && !s.auto_level {
            // A fixed Top saved in dBFS: the same level on SA's scale.
            self.map.top_db = self.top_from_dbfs(s.map.top_db);
        }
    }

    /// A dBFS level (sessions saved before SA's scale) on SA's scale; ALC keeps its relative
    /// Top.
    fn top_from_dbfs(&self, db: f32) -> f32 {
        if self.map.alc {
            db
        } else {
            sa_dsp::level::sa_level(db, self.level_k)
        }
    }

    /// Everything of the window a session stores (E-5): the settings, the zoomed range,
    /// Info / waveform strip, the R/S field and the floating measurement labels.
    pub fn session_state(&self) -> SonoState {
        SonoState {
            settings: Some(self.settings()),
            top_db: Some(self.map.top_db),
            range: Some([
                self.view.r.t0,
                self.view.r.t1,
                self.view.r.f_lo,
                self.view.r.f_hi,
            ]),
            info_on: Some(self.info_on),
            show_waveform: self.show_waveform,
            waveform_h: Some(self.wave.height),
            waveform_iq: Some(self.wave.iq),
            rs_text: Some(self.rs_text.clone()),
            labels: self
                .labels
                .iter()
                .map(|l| (l.t, l.f, l.text.clone(), [l.offset.x, l.offset.y]))
                .collect(),
        }
    }

    /// Restore [`SonogramView::session_state`]; fields missing in the state keep their value.
    pub fn restore_session(&mut self, s: &SonoState) {
        if let Some(st) = &s.settings {
            self.set_settings(st);
            if !st.auto_level
                && let Some(t) = s.top_db
            {
                self.map.top_db = if st.level_scale == LEVEL_SCALE_SA {
                    t
                } else {
                    self.top_from_dbfs(t)
                };
            }
        }
        if let Some([t0, t1, f_lo, f_hi]) = s.range {
            self.view.restore(Range { t0, t1, f_lo, f_hi });
            // The saved range wins over SA's time scale.
            self.fit_hop = Some(self.hop);
        }
        if let Some(i) = s.info_on {
            self.info_on = i;
        }
        self.show_waveform = s.show_waveform;
        if let Some(h) = s.waveform_h {
            self.wave.height = h.clamp(wave_strip::MIN_H, wave_strip::MAX_H);
        }
        if let Some(iq) = s.waveform_iq {
            self.wave.iq = iq;
        }
        if let Some(t) = &s.rs_text {
            self.rs_text = t.clone();
        }
        self.labels = s
            .labels
            .iter()
            .map(|(t, f, text, [dx, dy])| FloatLabel {
                t: *t,
                f: *f,
                text: text.clone(),
                offset: vec2(*dx, *dy),
            })
            .collect();
    }

    /// The display settings a derived window takes over from this one (U-19).
    pub fn display_settings(&self) -> DisplaySettings {
        DisplaySettings {
            fft_size: self.fft_size,
            hop: self.hop,
            hop_ratio: self.hop_ratio,
            window: self.window,
            beta: self.beta,
            map: self.map,
            palette: self.palette,
            auto_level: self.auto_level,
            range_auto: self.range_auto,
            hres: self.hres,
            interp: self.interp,
        }
    }

    /// A derived window (U-19): open with the sonogram display settings `d` of its source
    /// window. SizeFFT / Shear are taken over in samples, as in the source (`Size/k` stays
    /// `Size/k`), so a result with another sample rate (X^N, Resample, I/Q → Real) shows the
    /// signal stretched by the rate ratio; a short result gets a SizeFFT that fits it
    /// ([`clamp_stft`]). `keep_top`: the
    /// operation keeps the signal levels ([`crate::view_state::op_keeps_levels`]), so a fixed
    /// Top still applies; otherwise the window opens with the automatic level (the Image
    /// range, ALC, palette… stay). Call before [`SonogramView::inherit_from`]: without an
    /// inherited time span the first frame sets SA's time scale with the inherited Shear.
    pub fn inherit_display(&mut self, d: &DisplaySettings, keep_top: bool) {
        let (fft_size, hop, hop_ratio) = clamp_stft(d.fft_size, d.hop, d.hop_ratio, self.info.len);
        self.fft_size = fft_size;
        self.hop = hop;
        self.hop_ratio = hop_ratio;
        self.window = d.window;
        self.beta = d.beta;
        self.map = d.map;
        self.palette = d.palette;
        self.auto_level = d.auto_level || !keep_top;
        self.range_auto = d.range_auto;
        self.hres = d.hres;
        self.interp = d.interp;
        self.level_key = None;
        self.level_done = false;
        if self.model.set_params(self.params()).is_err() {
            // Not reachable with clamped values; keep the toolbar and the model in sync.
            let p = StftParams::default();
            self.fft_size = p.fft_size;
            self.hop = p.hop;
            self.hop_ratio = Some(1);
            let _ = self.model.set_params(self.params());
        }
        self.update_level_k();
    }

    /// A derived window (U-4): open with the time span of the source window `src` when the
    /// result has the same duration (a resampled one: the same seconds), and with its band
    /// when `keeps_freqs` (the operation does not move frequencies) and the band fits
    /// ([`crate::view_state::inherit_view`]). The inherited time span wins over SA's scale.
    pub fn inherit_from(&mut self, src: &SonogramView, keeps_freqs: bool) {
        let tol = 2.0 / self.sr().min(src.sr()).max(1e-9);
        let inh = crate::view_state::inherit_view(
            &src.view.r,
            src.view.duration(),
            src.view.full_freq(),
            self.view.duration(),
            self.view.full_freq(),
            tol,
            keeps_freqs,
        );
        if self.view.apply_inherit(&inh) {
            self.fit_hop = Some(self.hop);
        }
    }

    /// The plot rectangle of the last frame (the time scale is the [`AXIS_H`] strip under
    /// it, the frequency scale the [`AXIS_W`] strip left of it).
    #[cfg(test)]
    pub fn last_plot(&self) -> Rect {
        self.last_plot
    }

    /// The Waveform strip's rectangle in the last frame it was shown (tests).
    #[cfg(test)]
    pub fn last_wave_strip(&self) -> Rect {
        self.wave.last_rect
    }

    /// The Waveform check box of the last frame (tests).
    #[cfg(test)]
    pub fn last_wave_box(&self) -> Rect {
        self.last_wave_box
    }

    /// The lower toolbar's Remove DC offset button of the last frame (tests).
    #[cfg(test)]
    pub fn last_dc_button(&self) -> Rect {
        self.last_dc_button
    }

    /// Visible part of the lower toolbar's icon row and the scroll bar under it, shown only
    /// when the row does not fit (U-22), as drawn in the last frame (tests).
    #[cfg(test)]
    pub fn last_lower_bar(&self) -> (Rect, Option<Rect>) {
        (self.last_lower_row, self.last_lower_bar)
    }

    /// The lower toolbar's Spectrum button of the last frame (tests).
    #[cfg(test)]
    pub fn last_spectrum_button(&self) -> Rect {
        self.last_spectrum_button
    }

    /// Visible time span (s), for a derived WF window (U-4).
    pub fn time_span(&self) -> (f64, f64) {
        (self.view.r.t0, self.view.r.t1)
    }

    /// Show the whole record and band instead of SA's time scale (the tours' files); Cmd+wheel,
    /// the zoom buttons and a Shear change work as usual afterwards.
    pub fn show_whole_record(&mut self) {
        self.view.reset();
        self.fit_hop = Some(self.hop);
    }

    /// `true` once every visible tile of the current parameters is computed (screenshot mode).
    pub fn is_settled(&self) -> bool {
        // An empty signal (0 samples) has no tiles to wait for.
        self.info.len == 0
            || ((!self.show_waveform || self.wave.is_ready())
                && self.missing == 0
                && self.hres_missing == 0
                && self.total > 0
                && !self.model.is_busy())
    }

    /// `true` while tiles for the visible range are being computed.
    pub fn is_computing(&self) -> bool {
        self.missing > 0 && !self.model.is_stopped()
    }

    fn sr(&self) -> f64 {
        self.info.sample_rate
    }

    /// Apply initial settings (screenshot / command-line mode).
    pub fn apply_startup(&mut self, st: &StartupView) {
        if let Some(n) = st.fft_size {
            self.fft_size = n;
        }
        if let Some(h) = st.hop {
            self.hop = h;
            self.hop_ratio = None;
        }
        if let Some(w) = st.window {
            if let WindowKind::Kaiser { beta } = w {
                self.beta = beta;
            }
            self.window = w;
        }
        if let Some(p) = st.palette {
            self.palette = p;
        }
        self.map.alc |= st.alc;
        self.hres |= st.hres;
        self.interp &= !st.no_interp;
        self.show_waveform |= st.show_waveform;
        if let Some(i) = st.image_db {
            self.map.range_db = i;
            self.range_auto = false;
        }
        if let Some(t) = st.top_db {
            self.map.top_db = t;
            self.auto_level = false;
        }
        if let Some((a, b)) = st.view_time {
            self.view.zoom_to_selection(
                &Selection::default().with_time(
                    (a.max(0.0) * self.sr()) as usize,
                    (b.max(0.0) * self.sr()) as usize,
                ),
                self.sr(),
            );
        }
        if let Some((lo, hi)) = st.view_freq {
            self.view.set_freq(lo, hi);
        }
        if let Err(e) = self.model.set_params(self.params()) {
            eprintln!("invalid sonogram parameters ({e}); using the defaults");
            let d = StftParams::default();
            self.fft_size = d.fft_size;
            self.hop = d.hop;
            self.hop_ratio = Some(1);
            // Keep the toolbar and the model in sync (defaults are always valid).
            let _ = self.model.set_params(self.params());
        }
        self.update_level_k();
        if let Some(k) = self.hop_ratio {
            // As the toolbar does every frame: Shear = SizeFFT / k.
            self.hop = (self.fft_size / k).max(1);
        }
        if st.view_time.is_some() {
            // An explicit time range wins over SA's time scale.
            self.fit_hop = Some(self.hop);
        }
    }

    fn params(&self) -> StftParams {
        StftParams {
            fft_size: self.fft_size,
            hop: self.hop.max(1),
            window: match self.window {
                WindowKind::Kaiser { .. } => WindowKind::Kaiser { beta: self.beta },
                w => w,
            },
        }
    }

    /// Draw the document window body with SA's lower toolbar; returns the actions the user
    /// triggered. `busy`: label and progress of the current background process, for the
    /// process indicator (function 4).
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        sel: &mut Selection,
        signal: &Signal,
        overview: &Overview,
        render_ok: bool,
        busy: Option<(&str, f32)>,
        shared: &Shared,
    ) -> Vec<ViewAction> {
        self.ui_with(
            ui,
            sel,
            overview,
            render_ok,
            busy,
            shared,
            &mut |v, ui, sel, busy, actions| v.sa_toolbar(ui, sel, signal, busy, actions),
        )
    }

    /// The window body with a custom lower toolbar `lower` (drawn under the scroll bar).
    #[allow(clippy::too_many_arguments)]
    pub fn ui_with(
        &mut self,
        ui: &mut egui::Ui,
        sel: &mut Selection,
        overview: &Overview,
        render_ok: bool,
        busy: Option<(&str, f32)>,
        shared: &Shared,
        lower: &mut LowerBar<'_>,
    ) -> Vec<ViewAction> {
        let mut actions = Vec::new();
        let before = (self.view.r, self.params());
        self.upper_toolbar(ui);
        ui.add_space(2.0);

        // Everything below the plot (measured in the last frame) keeps its height; a new
        // Waveform strip height (or the strip turned on / off) applies in this frame.
        let avail = ui.available_size();
        let wave_h = if self.show_waveform {
            self.wave.height + 2.0
        } else {
            0.0
        };
        let plot_h = (avail.y - (self.bottom_h - self.wave_in_bottom) - wave_h).max(120.0);
        self.wave_in_bottom = wave_h;
        let (outer, _) = ui.allocate_exact_size(vec2(avail.x.max(200.0), plot_h), Sense::hover());
        let strip_w = color_strip::STRIP_W + color_strip::STRIP_GAP;
        let plot = Rect::from_min_max(
            pos2(outer.left() + AXIS_W, outer.top()),
            pos2(outer.right() - strip_w, outer.bottom() - AXIS_H),
        );
        let faxis = Rect::from_min_max(outer.left_top(), pos2(plot.left(), plot.bottom()));
        let taxis = Rect::from_min_max(
            pos2(plot.left(), plot.bottom()),
            pos2(plot.right(), outer.bottom()),
        );
        let strip_rect = Rect::from_min_max(
            pos2(plot.right() + color_strip::STRIP_GAP, plot.top()),
            pos2(outer.right(), plot.bottom()),
        );

        self.time_scale(plot.width());
        self.last_plot = plot;
        let wave_rect = self
            .show_waveform
            .then(|| self.wave_strip_rect(ui, plot, avail.x.max(200.0)));
        self.handle_input(ui, plot, faxis, taxis, sel);
        self.follow_markers(ui.ctx(), sel);
        if let Some(r) = wave_rect {
            // U-8: the strip shares the time axis and the V markers.
            self.waveform_strip(ui, r, sel, overview);
        }
        self.popup_menu(ui, plot, &mut actions);
        self.paint_plot(ui, plot, render_ok);
        self.paint_annotations(ui, plot);
        self.paint_markers(ui, plot, sel);
        self.paint_labels(ui, plot);
        self.paint_axes(ui, plot, faxis, taxis);
        self.overlay(ui, plot, sel, shared, &mut actions);
        self.paint_readout(ui, plot);
        let auto_on = self.auto_level && !self.map.alc;
        let strip = self.strip.ui(
            ui,
            strip_rect,
            Id::unique(("color_strip", self.model_id)),
            &mut self.map,
            &mut self.palette,
            &mut self.interp,
            auto_on,
        );
        if strip.manual {
            self.auto_level = false;
        }
        if strip.auto {
            self.auto_level = true;
            self.range_auto = true;
            self.level_key = None;
            self.level_done = false;
        }
        self.scrollbar(ui, plot);
        self.follow_markers(ui.ctx(), sel);
        lower(self, ui, sel, busy, &mut actions);
        let bottom_h = (ui.cursor().top() - outer.bottom() + ui.spacing().item_spacing.y).max(30.0);
        // The plot height of this frame used the last frame's `bottom_h`: when the part below
        // the plot grows or shrinks (the toolbar's scroll bar appears or goes away, U-22),
        // draw once more so the layout settles at once, not at the next input event.
        if (bottom_h - self.bottom_h).abs() > 0.5 {
            ui.ctx().request_repaint();
        }
        self.bottom_h = bottom_h;

        // Parameter changes start a new generation; any change resumes a stopped computation.
        let params = self.params();
        if params != before.1 {
            if let Err(e) = self.model.set_params(params) {
                // Should not happen: the toolbar only offers valid values.
                eprintln!("invalid sonogram parameters: {e}");
            }
            self.update_level_k();
            self.model.resume();
        } else if self.view.r != before.0 {
            self.model.resume();
        }
        actions
    }

    /// SA's time scale (see the module docs): after open and every Shear change one FFT
    /// column per point of the plot width `plot_w`, keeping the left edge; a resize keeps the
    /// seconds per point.
    fn time_scale(&mut self, plot_w: f32) {
        let w = f64::from(plot_w.max(1.0));
        if self.fit_hop != Some(self.hop) {
            let t0 = if self.fit_hop.is_some() {
                self.view.r.t0.max(0.0)
            } else {
                0.0
            };
            self.view
                .set_time_scale(t0, fit_span(plot_w, self.hop, self.sr()));
            self.fit_hop = Some(self.hop);
        } else if let Some(w0) = self.last_plot_w
            && (w0 - plot_w).abs() > 0.5
            && w0 > 1.0
        {
            let span = self.view.span_t() * w / f64::from(w0);
            self.view.set_time_scale(self.view.r.t0, span);
        }
        self.last_plot_w = Some(plot_w);
    }

    /// Automatic levels (S-3, colour control) and the strip's histogram: recomputed from the
    /// visible (plain) tiles when the view or the STFT parameters changed — at once for the
    /// first image, otherwise once the new view's tiles are complete — with hysteresis, so it
    /// never flickers per frame. Levels on SA's scale ([`sa_analysis::levels::sa_values`]).
    fn update_levels(
        &mut self,
        ui: &egui::Ui,
        tiles: &[std::sync::Arc<sa_analysis::Tile>],
        missing: usize,
    ) {
        let now = ui.input(|i| i.time);
        let range_key = if self.range_auto {
            0
        } else {
            self.map.range_db.to_bits()
        };
        let key = (self.view.r, self.params(), range_key);
        if self.level_key != Some(key) {
            self.level_key = Some(key);
            self.level_key_time = now;
            self.level_pending = true;
        }
        let stable = now - self.level_key_time;
        let dragging = self.drag.is_some();
        match level_due(
            self.level_done,
            self.level_pending,
            missing,
            stable,
            dragging,
        ) {
            LevelDue::No => return,
            LevelDue::Later => {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(LEVEL_SETTLE_S));
                return;
            }
            LevelDue::Now => {}
        }
        use sa_analysis::levels;
        let r = self.view.r;
        let k = self.level_k;
        // A Filter / up-sampling result (or a child of one): the kept band only, for the
        // automatic levels and the histogram (its empty or stop band would cap the level).
        let (f_lo, f_hi) = match self.level_band {
            Some((a, b)) if r.f_lo.max(a) < r.f_hi.min(b) => (r.f_lo.max(a), r.f_hi.min(b)),
            _ => (r.f_lo, r.f_hi),
        };
        // Histogram of the visible levels (none with ALC: relative per column).
        self.strip.hist = if self.map.alc {
            None
        } else {
            levels::visible_values(tiles, r.t0, r.t1, f_lo, f_hi)
                .and_then(|v| levels::histogram(&levels::sa_values(v, k), levels::HISTOGRAM_BIN_DB))
        };
        // A partial first image is refined once complete.
        self.level_pending = missing > 0;
        if !self.auto_level || self.map.alc {
            // Only the histogram: later views wait for their tiles (no per-frame work).
            self.level_done = true;
            return;
        }
        let Some(st) = levels::visible_values(tiles, r.t0, r.t1, f_lo, f_hi)
            .and_then(|v| levels::stats_sa(levels::sa_values(v, k)))
        else {
            return;
        };
        let (top, range) = if self.range_auto {
            levels::auto_levels(&st)
        } else {
            (
                levels::auto_top_db(&st, self.map.range_db),
                self.map.range_db,
            )
        };
        let cur = self.level_done.then_some(self.map.top_db);
        let new_top = levels::with_hysteresis(cur, top);
        if !self.level_done || new_top != self.map.top_db {
            self.map.range_db = range;
        } else {
            self.map.range_db = levels::with_hysteresis(Some(self.map.range_db), range);
        }
        self.map.top_db = new_top;
        self.level_done = true;
    }

    /// `SizeFFT · Shear · Image · WinF · Fl · Fu · ALC · HRes · Info` (SA 6.2.x), then our
    /// `Waveform` (U-8).
    fn upper_toolbar(&mut self, ui: &mut egui::Ui) {
        let id = self.model_id;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.label("SizeFFT");
            egui::ComboBox::from_id_salt(("fft", id))
                .width(62.0)
                .selected_text(self.fft_size.to_string())
                .show_ui(ui, |ui| {
                    // SA 6.2.6.7's list (64 … 16384), then the larger sizes this clone adds
                    // for wideband I/Q recordings.
                    for n in (6..=14).map(|p| 1usize << p) {
                        ui.selectable_value(&mut self.fft_size, n, n.to_string());
                    }
                    ui.separator();
                    for n in (15..)
                        .map(|p| 1usize << p)
                        .take_while(|&n| n <= MAX_FFT_SIZE)
                    {
                        ui.selectable_value(&mut self.fft_size, n, n.to_string());
                    }
                })
                .response
                .on_hover_text(format!(
                    "FFT size of the sonogram: {} Hz per bin",
                    fmt_freq(self.sr() / self.fft_size as f64, HZ_DEC_FINE)
                ));
            if let Some(k) = self.hop_ratio {
                self.hop = (self.fft_size / k).max(1);
            }
            ui.label("Shear");
            let shear_text = match self.hop_ratio {
                Some(1) => "Size".to_string(),
                Some(k) => format!("Size/{k}"),
                None => self.hop.to_string(),
            };
            egui::ComboBox::from_id_salt(("shear", id))
                .width(62.0)
                .selected_text(shear_text)
                .show_ui(ui, |ui| {
                    for k in [1usize, 2, 4, 8, 16, 32, 64] {
                        let label = if k == 1 {
                            "Size".to_string()
                        } else {
                            format!("Size/{k}")
                        };
                        if ui
                            .selectable_label(self.hop_ratio == Some(k), label)
                            .clicked()
                        {
                            self.hop_ratio = Some(k);
                            self.hop = (self.fft_size / k).max(1);
                        }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Samples");
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.hop)
                                    .range(1..=MAX_FFT_SIZE * 4)
                                    .speed(4.0),
                            )
                            .on_hover_text("Any step between FFT blocks, in samples")
                            .changed()
                        {
                            self.hop_ratio = None;
                        }
                    });
                })
                .response
                .on_hover_text("Shear: step between the FFT blocks");
            ui.label("Image");
            let image_text = image_label(
                self.map.range_db,
                self.auto_level && self.range_auto && !self.map.alc,
            );
            egui::ComboBox::from_id_salt(("image", id))
                .width(88.0)
                .selected_text(image_text)
                .show_ui(ui, |ui| {
                    for db in IMAGE_DB {
                        if ui
                            .selectable_value(&mut self.map.range_db, db, format!("- {db} db"))
                            .clicked()
                        {
                            // A chosen Image is kept; the automatic level sets Top only.
                            self.range_auto = false;
                        }
                    }
                    ui.separator();
                    let r = ui
                        .add_enabled(
                            !self.map.alc,
                            egui::Checkbox::new(&mut self.auto_level, "auto level"),
                        )
                        .on_hover_text(
                            "Automatic level: Top = 99.5th percentile of the visible sonogram \
                             + 5 dB, at least median + 35 dB; the range (Image) automatic too \
                             (the noise floor 6 dB above Bottom) unless an Image value was \
                             chosen; recomputed when the view or SizeFFT, Shear, WinF change. \
                             Levels in SA's dB: 20·log10(|X|/N + 1), 0 dB = silence.",
                        );
                    if r.changed() {
                        self.level_key = None;
                        self.level_done = false;
                    }
                    ui.horizontal(|ui| {
                        ui.label("Top");
                        let r = ui
                            .add_enabled(
                                !self.map.alc,
                                egui::DragValue::new(&mut self.map.top_db)
                                    .range(color_strip::LEVEL_DB.0..=color_strip::LEVEL_DB.1)
                                    .speed(0.5)
                                    .max_decimals(1)
                                    .suffix(" dB"),
                            )
                            .on_hover_text(
                                "Level drawn with the top colour. Editing it switches the \
                                 automatic level off.",
                            );
                        if r.changed() {
                            self.auto_level = false;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Range");
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.map.range_db)
                                    .range(color_strip::RANGE_DB.0..=color_strip::RANGE_DB.1)
                                    .speed(0.5)
                                    .suffix(" dB"),
                            )
                            .changed()
                        {
                            self.range_auto = false;
                        }
                    });
                })
                .response
                .on_hover_text(
                    "Image: dynamic range; levels below Top − Image are drawn with the lowest \
                     colour",
                );
            ui.label("WinF");
            egui::ComboBox::from_id_salt(("win", id))
                .width(100.0)
                // All ten entries, the separators and the Kaiser b row without scrolling
                // (egui's default popup height is 200 pt).
                .height(400.0)
                .selected_text(winf_text(self.window, self.beta))
                .show_ui(ui, |ui| {
                    // SA's six windows in SA's order, then ours.
                    for (k, (name, w)) in WINF_ENTRIES.iter().enumerate() {
                        if k == WINF_SA {
                            ui.separator();
                        }
                        if ui
                            .selectable_label(winf_selected(*w, self.window, self.beta), *name)
                            .clicked()
                        {
                            self.window = *w;
                            if let WindowKind::Kaiser { beta } = *w {
                                self.beta = beta;
                            }
                        }
                    }
                    if matches!(self.window, WindowKind::Kaiser { .. }) {
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label("Kaiser b");
                            ui.add(
                                egui::DragValue::new(&mut self.beta)
                                    .range(0.0..=30.0)
                                    .speed(0.05)
                                    .max_decimals(2),
                            );
                        });
                    }
                })
                .response
                .on_hover_text("WinF: window function of the FFT");
            let (full_lo, full_hi) = self.view.full_freq();
            let (lo_changed, hi_changed) = self.view.freq_changed();
            let mut lo = self.view.r.f_lo;
            let mut hi = self.view.r.f_hi;
            let speed = (full_hi - full_lo) / 1000.0;
            // A band field (in a scope) does not wrap by itself: its label and it go to the
            // next row together when they do not fit (instead of widening the window).
            let wrap = |ui: &mut egui::Ui| {
                // (In a wrapping layout `available_width` is the whole row's width.)
                if ui.max_rect().right() - ui.cursor().min.x < 100.0 {
                    ui.end_row();
                }
            };
            wrap(ui);
            ui.label("Fl");
            let r1 = band_field(ui, &mut lo, (full_lo, full_hi), speed, lo_changed)
                .on_hover_text("Lower edge of the shown band (dark blue: zoomed)");
            wrap(ui);
            ui.label("Fu");
            let r2 = band_field(ui, &mut hi, (full_lo, full_hi), speed, hi_changed)
                .on_hover_text("Upper edge of the shown band (dark blue: zoomed)");
            if r1.changed() || r2.changed() {
                self.view.set_freq(lo, hi);
            }
            ui.label("ALC");
            let tip = crate::commands::with_shortcut(
                ui.ctx(),
                "ALC: normalize every FFT block by its strongest component",
                Command::ToggleAlc,
            );
            ui.checkbox(&mut self.map.alc, "").on_hover_text(tip);
            ui.label("HRes");
            ui.checkbox(&mut self.hres, "").on_hover_text(
                "HRes (HighResolution, SA 6.1.2.0): SA's sharpening (unsharp mask) along the \
                 frequency axis of every displayed column — narrower traces, a darker and \
                 flatter floor, for finding clock lines and studying harmonics. It adds no \
                 real frequency resolution, and each column is rescaled to its own strongest \
                 signal: do not measure levels with HRes on. Kernel (L·x − neighbours) of \
                 (round(pixels per bin) + 1)·18 pixels; recomputed when the plot height or \
                 the frequency zoom change. Off by default.",
            );
            ui.label("Waveform");
            let r = ui.checkbox(&mut self.show_waveform, "").on_hover_text(
                "Waveform: the signal's samples in a strip under the sonogram, on the same \
                 time axis (it scrolls and zooms with the sonogram). Drag in the strip to set \
                 new V markers; double-click: the markers off / on; drag its top edge \
                 to change its height; right-click: |I+jQ| or I and Q for an I/Q signal. \
                 Zoomed in past 4 points per sample it draws the band-limited (sinc) \
                 reconstruction between the samples.",
            );
            self.last_wave_box = r.rect;
            ui.label("Info");
            let tip = crate::commands::with_shortcut(
                ui.ctx(),
                "Info: show the measurements (Fu, Fc, Fl, dF, t1, t2, dT, S, Br, Sc) in the \
                 upper-right corner. Default: Options › Info by default.",
                Command::ToggleInfo,
            );
            let r = ui.checkbox(&mut self.info_on, "").on_hover_text(tip);
            crate::tour::anchor(ui, "sono:info", r.rect);
        });
    }

    /// Pan the time axis by `dt` seconds (view navigation): the markers follow in
    /// [`SonogramView::follow_markers`] (U-13).
    fn pan_by(&mut self, dt: f64) {
        let t0 = self.view.r.t0;
        self.view.pan_time(dt);
        self.panned += self.view.r.t0 - t0;
    }

    /// Scroll the time axis to start at `t0` (scroll bar), as [`SonogramView::pan_by`].
    fn pan_to(&mut self, t0: f64) {
        let old = self.view.r.t0;
        self.view.set_t0(t0);
        self.panned += self.view.r.t0 - old;
    }

    /// A marker is being dragged in the plot, on a scale or in the Waveform strip.
    fn dragging_marker(&self) -> bool {
        matches!(self.drag, Some(d) if !matches!(d, Drag::Pan | Drag::Thumb(_)))
            || self.wave.dragging_marker()
    }

    /// U-13: with Markers stay on screen when scrolling, the pans since the last call move
    /// the V markers by the same time (a fixed marker keeps its time; the pair stops at the
    /// record's ends). Not while a marker is dragged (its anchor keeps its time). Off: the
    /// markers keep their times.
    fn follow_markers(&mut self, ctx: &egui::Context, sel: &mut Selection) {
        let dt = std::mem::take(&mut self.panned);
        if dt == 0.0 || !dt.is_finite() {
            return;
        }
        let Some(time) = sel
            .time
            .filter(|_| crate::plot_util::markers_on_screen(ctx) && !self.dragging_marker())
        else {
            self.pan_resid = 0.0;
            return;
        };
        let want = self.pan_resid + dt * self.sr();
        let d = want.round();
        self.pan_resid = want - d;
        if d == 0.0 {
            return;
        }
        let Some(fixed) = markers::pan_anchor(time, self.fixed_v.map(|f| f.0), self.other_fixed)
        else {
            // Both markers are fixed (one here, one in the other window): nothing moves.
            self.pan_resid = 0.0;
            return;
        };
        let new = markers::follow_pan(time, d as i64, fixed, self.info.len);
        if markers::moved_by(time, new) != markers::expected_move(time, d as i64, fixed) {
            // Stopped at an end: no remainder to carry.
            self.pan_resid = 0.0;
        }
        let before = *sel;
        *sel = sel.with_time(new.0, new.1);
        if *sel != before {
            self.followed = Some((self.followed.map_or(before, |f| f.0), *sel));
        }
    }

    /// Markers moved by pans (U-13) since the last call: `(before, after)`. The app keeps
    /// them out of Undo (view navigation, [`crate::history::History::follow_view`]).
    pub fn take_marker_follow(&mut self) -> Option<(Selection, Selection)> {
        self.followed.take()
    }

    /// The fixed V marker (U-13), if any.
    pub fn fixed_marker(&self) -> Option<usize> {
        self.fixed_v.map(|f| f.0)
    }

    /// The popup menu is open (tests).
    #[cfg(test)]
    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// Right click at `x` (plot, time scale or Waveform strip — the same x range as `plot`):
    /// a V marker within the pick distance is fixed (red), or freed if it was the fixed one;
    /// one fixed marker per window (U-13). A freed marker whose time is off screen returns to
    /// its place on the screen when it was fixed (only with Markers stay on screen). Returns
    /// `true` if there was a marker (the popup menu then does not open).
    /// `edge`: an off-screen fixed marker is hit at its edge mark (drawn in the plot only, not
    /// in the Waveform strip).
    fn toggle_fixed_at(
        &mut self,
        ctx: &egui::Context,
        plot: Rect,
        sel: &mut Selection,
        x: f32,
        edge: bool,
    ) -> bool {
        let Some((s, e)) = sel.time else {
            return false;
        };
        let sr = self.sr();
        let fixed = self.fixed_v.map(|f| f.0);
        let Some(m) = [s, e]
            .into_iter()
            .map(|m| {
                // A fixed marker off screen is clicked at its edge mark (`fixed_edge_x`).
                let mx = self.t_to_x(plot, m as f64 / sr);
                let mx = if edge && fixed == Some(m) {
                    fixed_edge_x(plot, mx)
                } else {
                    mx
                };
                (m, (mx - x).abs())
            })
            .filter(|(_, d)| *d <= markers::PICK_PX)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(m, _)| m)
        else {
            return false;
        };
        let r = self.view.r;
        match self.fixed_v {
            Some((f, frac)) if f == m => {
                self.fixed_v = None;
                if crate::plot_util::markers_on_screen(ctx)
                    && let Some(to) =
                        markers::unfix_target(f, frac, (r.t0 * sr, r.t1 * sr), self.info.len)
                {
                    let other = if f == s { e } else { s };
                    *sel = sel.with_time(other, to);
                }
            }
            _ => {
                let frac = (m as f64 / sr - r.t0) / (r.t1 - r.t0).max(1e-300);
                self.fixed_v = Some((m, frac));
            }
        }
        true
    }

    fn x_to_t(&self, plot: Rect, x: f32) -> f64 {
        let r = &self.view.r;
        r.t0 + f64::from((x - plot.left()) / plot.width().max(1.0)) * (r.t1 - r.t0)
    }

    fn t_to_x(&self, plot: Rect, t: f64) -> f32 {
        let r = &self.view.r;
        plot.left() + ((t - r.t0) / (r.t1 - r.t0)) as f32 * plot.width()
    }

    fn y_to_f(&self, plot: Rect, y: f32) -> f64 {
        let r = &self.view.r;
        r.f_hi - f64::from((y - plot.top()) / plot.height().max(1.0)) * (r.f_hi - r.f_lo)
    }

    fn f_to_y(&self, plot: Rect, f: f64) -> f32 {
        let r = &self.view.r;
        plot.top() + ((r.f_hi - f) / (r.f_hi - r.f_lo)) as f32 * plot.height()
    }

    fn t_to_sample(&self, t: f64) -> usize {
        (t * self.sr()).round().clamp(0.0, self.info.len as f64) as usize
    }

    fn clamp_f(&self, f: f64) -> f64 {
        let (lo, hi) = self.view.full_freq();
        f.clamp(lo, hi)
    }

    /// Screen positions of the marker lines (for hit-testing).
    fn line_pos(&self, plot: Rect, sel: &Selection) -> LinePos {
        LinePos {
            v: sel.time.map(|(s, e)| {
                (
                    self.t_to_x(plot, s as f64 / self.sr()),
                    self.t_to_x(plot, e as f64 / self.sr()),
                )
            }),
            h: sel
                .freq
                .map(|(lo, hi)| (self.f_to_y(plot, lo), self.f_to_y(plot, hi))),
        }
    }

    /// Index of the floating label under `p` (rectangles of the last frame).
    fn label_at(&self, p: Pos2) -> Option<usize> {
        self.label_rects.iter().rposition(|r| r.contains(p))
    }

    fn handle_input(
        &mut self,
        ui: &mut egui::Ui,
        plot: Rect,
        faxis: Rect,
        taxis: Rect,
        sel: &mut Selection,
    ) {
        let id = Id::unique(("sonogram", self.model_id));
        let resp = ui.interact(plot, id.with("plot"), Sense::click_and_drag());
        // Right click without dragging: remove a floating label under the pointer, else open
        // the popup menu (C-1…C-4).
        // A right click on a V marker fixes / frees it instead (U-13).
        if let Some(f) = self.fixed_v
            && !sel.time.is_some_and(|(s, e)| s == f.0 || e == f.0)
        {
            self.fixed_v = None;
        }
        if resp.secondary_clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            match self.label_at(p) {
                Some(k) => {
                    self.labels.remove(k);
                    self.label_rects.clear();
                }
                None if self.toggle_fixed_at(ui.ctx(), plot, sel, p.x, true) => {}
                None => self.menu = Some(p),
            }
        }
        if std::mem::take(&mut self.force_popup) {
            self.menu = Some(plot.center() - vec2(plot.width() * 0.15, plot.height() * 0.2));
        }
        let fresp = ui.interact(faxis, id.with("faxis"), Sense::click_and_drag());
        let tresp = ui.interact(taxis, id.with("taxis"), Sense::click_and_drag());
        // The marker's place on the time scale (U-13).
        if tresp.secondary_clicked()
            && let Some(p) = tresp.interact_pointer_pos()
        {
            self.toggle_fixed_at(ui.ctx(), plot, sel, p.x, true);
        }

        // Hover: cursor readout and marker pick cursor.
        self.readout = None;
        let lines = self.line_pos(plot, sel);
        let hover = resp.hover_pos();
        if let Some(p) = hover {
            let t = self.x_to_t(plot, p.x);
            let f = self.y_to_f(plot, p.y);
            let level = self
                .model
                .level_at(t, f)
                .map(|l| format!("{:.1} dB", sa_dsp::level::sa_level(l, self.level_k)))
                .unwrap_or_else(|| "-".into());
            self.readout = Some(format!(
                "t {}   f {}   level {}",
                format_mmss(t),
                fmt_hz(f, HZ_DEC),
                level
            ));
            if let Some((carrier, n)) = self.harm_map
                && let Some(r) = &mut self.readout
            {
                let real = sa_analysis::involution::carrier_of_line(carrier, n, f);
                r.push_str(&format!("   (X^{n} of {})", fmt_hz(real, HZ_DEC)));
            }
        }
        // Scales (U-5): the marker under a press on a scale (drag start below).
        let scale_hit = |zone: Zone, p: Pos2| match zone {
            Zone::TimeAxis => markers::scale_hit(lines.v, p.x, markers::PICK_PX),
            _ => markers::scale_hit(lines.h, p.y, markers::PICK_PX),
        };
        // Cursor (U-14, `plot_cursor`): the same hit rules as the drag start below.
        let fixed_x = self
            .fixed_v
            .map(|f| fixed_edge_x(plot, self.t_to_x(plot, f.0 as f64 / self.sr())));
        let on_fixed = |x: f32| fixed_x.is_some_and(|fx| (fx - x).abs() <= markers::PICK_PX);
        // A scale (or the plot's top / right band): between the markers a drag moves both,
        // on one or elsewhere it moves / sets one end. With a fixed V marker the time scale
        // anchors there (the other marker follows).
        let scale_cursor = |zone: Zone, p: Pos2| match zone {
            Zone::TimeAxis if on_fixed(p.x) => PlotHit::Locked,
            Zone::TimeAxis if self.fixed_v.is_some() => PlotHit::VMarker,
            Zone::TimeAxis => match markers::scale_hit(lines.v, p.x, markers::PICK_PX) {
                markers::ScaleHit::Between => PlotHit::Pair,
                _ => PlotHit::VMarker,
            },
            _ => match markers::scale_hit(lines.h, p.y, markers::PICK_PX) {
                markers::ScaleHit::Between => PlotHit::Pair,
                _ => PlotHit::HMarker,
            },
        };
        let mods_now = ui.input(|i| i.modifiers);
        // In the plot a press never grabs a marker line (U-13, SA: only the triangles and
        // the scales move markers): crosshair over the lines too; the edge bands with the
        // triangles are scales.
        let plot_hit = |p: Pos2| {
            if self.label_at(p).is_some() {
                return PlotHit::Movable;
            }
            let plain = !mods_now.shift && !mods_now.command;
            match edge_zone(plot, p, &lines, fixed_x).filter(|_| plain) {
                Some(z) => scale_cursor(z, p),
                None => PlotHit::Select,
            }
        };
        let hit = if let Some(p) = fresp.hover_pos() {
            Some(scale_cursor(Zone::FreqAxis, p))
        } else if let Some(p) = tresp.hover_pos() {
            Some(scale_cursor(Zone::TimeAxis, p))
        } else {
            hover.map(plot_hit)
        };
        let drag = match self.drag {
            Some(Drag::V(_)) => Some(PlotDrag::VMarker),
            Some(Drag::H(_)) => Some(PlotDrag::HMarker),
            Some(Drag::MoveV { .. } | Drag::MoveH { .. }) => Some(PlotDrag::Pair),
            Some(Drag::Rect { .. }) => Some(PlotDrag::Select),
            Some(Drag::Pan) => Some(PlotDrag::Pan),
            Some(Drag::Thumb(_)) => None,
            None => self.label_drag.map(|_| PlotDrag::Pair),
        };
        // A thumb drag keeps the scroll bar's own cursor.
        if !matches!(self.drag, Some(Drag::Thumb(_))) {
            crate::plot_cursor::apply(ui.ctx(), hit, drag);
        }

        // Wheel / trackpad / pinch (U-10, the rule of every plot): scroll pans time, pinch
        // or Cmd/Ctrl + wheel zooms time around the pointer, Alt zooms frequency. The view
        // may go a little past the ends (black, SA).
        let over = resp.hovered() || fresp.hovered() || tresp.hovered();
        if let Some(p) = ui.input(|i| i.pointer.hover_pos()).filter(|_| over) {
            let w = crate::plot_util::read_wheel(ui, true);
            if w.zoom_y != 1.0 {
                let f = self.y_to_f(plot, p.y.max(plot.top()).min(plot.bottom()));
                self.view.zoom_freq(w.zoom_y, f);
            }
            if w.zoom_x != 1.0 {
                let t = self.x_to_t(plot, p.x.max(plot.left()).min(plot.right()));
                self.view.zoom_time(w.zoom_x, t);
            }
            if w.pan != 0.0 {
                let dt = -f64::from(w.pan / plot.width().max(1.0)) * self.view.span_t();
                self.pan_by(dt);
            }
        }

        // Drag start: the press position decides (egui reports the drag only after the
        // pointer moved a few points, which could already be off the grabbed line).
        let (press, mods) = ui.input(|i| {
            (
                i.pointer.press_origin(),
                markers::Mods {
                    shift: i.modifiers.shift,
                    command: i.modifiers.command,
                },
            )
        });
        let started = [
            (&resp, Zone::Plot),
            (&fresp, Zone::FreqAxis),
            (&tresp, Zone::TimeAxis),
        ]
        .into_iter()
        .find_map(|(r, z)| {
            let button = if r.drag_started_by(PointerButton::Primary) {
                markers::Button::Primary
            } else if r.drag_started_by(PointerButton::Secondary) {
                markers::Button::Secondary
            } else if r.drag_started_by(PointerButton::Middle) {
                markers::Button::Middle
            } else {
                return None;
            };
            let p = press.or_else(|| r.interact_pointer_pos())?;
            // The plot's top band (the V markers' ▼ triangles) works as the time scale, its
            // left (the H markers' ▶ triangles) and right bands as the frequency scale (U-5):
            // on a triangle a left drag moves that marker, between the markers both;
            // elsewhere in a band the press is a plain plot press (a rectangle from the
            // edge). Inside the plot a marker line is not grabbed (U-13).
            let z = match (z, button) {
                (Zone::Plot, markers::Button::Primary)
                    if !mods.shift && !mods.command && self.label_at(p).is_none() =>
                {
                    edge_zone(plot, p, &lines, fixed_x).unwrap_or(Zone::Plot)
                }
                _ => z,
            };
            Some((z, button, p))
        });
        if let Some((zone, button, p)) = started {
            // A floating label is dragged with the left button.
            let label = (zone == Zone::Plot && button == markers::Button::Primary)
                .then(|| self.label_at(p))
                .flatten();
            if let Some(k) = label {
                self.label_drag = Some(k);
            } else {
                // Inside the plot a marker line is never grabbed (U-13): a press there is a
                // press on the empty plot (new rectangle / V / H pair).
                let hit = None;
                let s = self.t_to_sample(self.x_to_t(plot, p.x));
                let f = self.clamp_f(self.y_to_f(plot, p.y));
                // A rectangle changes an axis only past markers::MIN_RECT_PX points.
                let pt_per_sample =
                    f64::from(plot.width()) / (self.view.span_t() * self.sr()).max(1e-9);
                let pt_per_hz =
                    f64::from(plot.height()) / (self.view.r.f_hi - self.view.r.f_lo).max(1e-9);
                // A fixed V marker (U-13) never moves: it is the anchor of every drag that
                // sets V markers (a rectangle in the plot, the time scale / top band, any
                // modifier); the other marker follows.
                let anchor = self.fixed_v.map(|f| f.0);
                let d = if zone == Zone::Plot {
                    let d = markers::begin(sel, zone, hit, button, mods, s, f)
                        .with_scale(pt_per_sample, pt_per_hz);
                    // The anchor applies to the V part only: a rectangle keeps setting the
                    // H markers (a vertical drag only them) and its V side runs from the
                    // fixed marker.
                    match (anchor, d) {
                        (
                            Some(a),
                            Drag::Rect {
                                f0, orig, scale, ..
                            },
                        ) => Drag::Rect {
                            s0: a,
                            f0,
                            orig,
                            scale,
                        },
                        (Some(a), Drag::V(_)) => Drag::V(a),
                        (_, d) => d,
                    }
                } else if let Some(a) = anchor.filter(|_| zone == Zone::TimeAxis) {
                    Drag::V(a)
                } else {
                    // A scale (U-5): between the markers moves both, on one moves it,
                    // elsewhere a new pair.
                    markers::begin_scale(
                        sel,
                        zone,
                        scale_hit(zone, p),
                        s,
                        f,
                        self.info.len,
                        self.view.full_freq(),
                    )
                };
                if d != Drag::Pan {
                    // New markers: a double-click no longer brings back the old ones.
                    self.stash = None;
                }
                self.drag = Some(d);
            }
        }

        // Drag update.
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let delta = ui.input(|i| i.pointer.delta());
        let dragging = resp.dragged() || fresp.dragged() || tresp.dragged();
        if let (Some(k), true) = (self.label_drag, dragging) {
            if let Some(l) = self.labels.get_mut(k) {
                l.offset += delta;
            }
        } else if let (Some(d), Some(p), true) = (self.drag, pointer, dragging) {
            match d {
                Drag::Pan => {
                    let dt = -f64::from(delta.x / plot.width().max(1.0)) * self.view.span_t();
                    self.pan_by(dt);
                }
                Drag::Thumb(_) => {}
                _ => {
                    let s = self.t_to_sample(self.x_to_t(plot, p.x));
                    let f = self.clamp_f(self.y_to_f(plot, p.y));
                    let moved = ui
                        .input(|i| i.pointer.press_origin())
                        .map(|o| (p.x - o.x, p.y - o.y));
                    *sel = markers::update_moved(d, *sel, s, f, moved);
                }
            }
        }
        if resp.drag_stopped() || fresp.drag_stopped() || tresp.drag_stopped() {
            self.drag = None;
            self.label_drag = None;
        }

        // Double-click in the plot: this window's markers off, again: back on (M-1, U-2);
        // on a scale: the full view (U-10).
        if resp.double_clicked() {
            markers::toggle(sel, &mut self.stash);
        }
        if fresp.double_clicked() || tresp.double_clicked() {
            self.view.reset();
        }
    }

    /// The popup menu of the sonogram (SA 6.2.2.7, help item215_2): Save as ▸ (WaveFile /
    /// DataFile), Wave Form module, Measurement of Freq, Auto define params, Correction of
    /// BR, Cancel. The Harmonics window has Measurement of Freq and Cancel only.
    fn popup_menu(&mut self, ui: &mut egui::Ui, plot: Rect, actions: &mut Vec<ViewAction>) {
        let Some(pos) = self.menu else {
            return;
        };
        let mut open = true;
        let mode = self.mode;
        let block = self.measure_block.clone();
        egui::Popup::new(
            Id::unique(("sono_popup", self.model_id)),
            ui.ctx().clone(),
            egui::PopupAnchor::Position(pos.clamp(plot.min, plot.max)),
            ui.layer_id(),
        )
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .style(egui::containers::menu::menu_style)
        .open_bool(&mut open)
        .show(|ui| {
            ui.set_min_width(170.0);
            fn item(
                ui: &mut egui::Ui,
                label: &str,
                tip: &str,
                a: Option<ViewAction>,
                actions: &mut Vec<ViewAction>,
            ) {
                if ui.button(label).on_hover_text(tip).clicked() {
                    if let Some(a) = a {
                        actions.push(a);
                    }
                    ui.close();
                }
            }
            if mode == SonoMode::Main {
                ui.menu_button("Save as", |ui| {
                    if ui
                        .button("WaveFile")
                        .on_hover_text("Save the signal of this window as a WAV file")
                        .clicked()
                    {
                        actions.push(ViewAction::SaveAs);
                        ui.close();
                    }
                    if ui
                        .button("DataFile")
                        .on_hover_text("Save the samples as a headerless data (RAW) file")
                        .clicked()
                    {
                        actions.push(ViewAction::SaveAsData);
                        ui.close();
                    }
                });
                item(
                    ui,
                    "Wave Form module",
                    "Open the WaveForm (WF) window, zoomed to the V fragment if set",
                    Some(ViewAction::OpenWave),
                    actions,
                );
            }
            let tip = if mode == SonoMode::Main {
                "Precise frequency of the strongest line in the V × H selection; the result \
                 becomes Br (Info overlay) and is offered to PhasePlane, FSK dem and WF"
            } else {
                "Precise frequency of the line in the V × H selection, converted back to the \
                 real carrier; the result becomes Sc (PhasePlane's Carrier)"
            };
            let r = ui
                .add_enabled(block.is_none(), egui::Button::new("Measurement of Freq"))
                .on_hover_text(tip)
                .on_disabled_hover_text(format!(
                    "{tip}\n\nUnavailable: {}",
                    block.as_deref().unwrap_or("")
                ));
            if r.clicked() {
                actions.push(ViewAction::MeasureFreq);
                ui.close();
            }
            if mode == SonoMode::Main {
                item(
                    ui,
                    "Auto define params",
                    "Estimate Br automatically from the V × H selection (1–20 s recommended) \
                     with both clock detectors (ADP); the result becomes Br",
                    Some(ViewAction::Adp),
                    actions,
                );
                item(
                    ui,
                    "Correction of BR",
                    OpKind::CorrectBr.tooltip(),
                    Some(ViewAction::CorrectBrDialog),
                    actions,
                );
            }
            item(ui, "Cancel", "Close this menu", None, actions);
        });
        if !open {
            self.menu = None;
        }
    }

    fn paint_plot(&mut self, ui: &egui::Ui, plot: Rect, render_ok: bool) {
        let painter = ui.painter_at(plot);
        let [r, g, b, _] = BACKGROUND;
        painter.rect_filled(plot, 0.0, Color32::from_rgb(r, g, b));
        let ppp = ui.ctx().pixels_per_point();
        let width_px = plot.width() * ppp;
        let v = self.view.r;
        let height_px = plot.height() * ppp;
        let tiles = self
            .model
            .tiles_for_view_2d(v.t0, v.t1, width_px, v.f_lo, v.f_hi, height_px);
        self.missing = tiles.missing;
        self.total = tiles.total;
        // Levels and histogram from the plain tiles (HRes distorts the levels).
        self.update_levels(ui, &tiles.tiles, tiles.missing);
        let shown = if self.hres {
            let still =
                ui.input(|i| i.time) - self.level_key_time >= LEVEL_SETTLE_S && self.drag.is_none();
            if !still {
                // Request the HRes tiles once the view is still.
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(LEVEL_SETTLE_S));
            }
            if self.hres_worker.is_none() {
                let w = sa_analysis::hres_view::HresWorker::new();
                let c = ui.ctx().clone();
                w.set_notify(move || c.request_repaint());
                self.hres_worker = Some(w);
            }
            self.hres_view(&tiles.tiles, plot.height(), still)
        } else {
            if let Some(w) = &self.hres_worker {
                w.clear();
            }
            self.hres_missing = 0;
            tiles.tiles
        };
        if render_ok && !shown.is_empty() {
            painter.add(egui_wgpu::Callback::new_paint_callback(
                plot,
                sa_render::gpu::SonogramCallback {
                    model_id: self.model_id,
                    tiles: shown,
                    t0: v.t0,
                    t1: v.t1,
                    f_lo: v.f_lo,
                    f_hi: v.f_hi,
                    size_px: [plot.width() * ppp, plot.height() * ppp],
                    map: self.map,
                    palette: self.palette,
                    scale_k: self.level_k,
                    interp: self.interp,
                    // The root window's frame number: views in floating windows (other
                    // viewports, G-10) share one LRU clock with the main window's.
                    frame: ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT),
                },
            ));
        }
        if !render_ok {
            painter.text(
                plot.center(),
                Align2::CENTER_CENTER,
                "GPU rendering is not available",
                FontId::proportional(16.0),
                Color32::LIGHT_RED,
            );
        }
        // File bounds.
        for t in [0.0, self.view.duration()] {
            let x = self.t_to_x(plot, t);
            if x > plot.left() + 1.0 && x < plot.right() - 1.0 {
                painter.line_segment(
                    [pos2(x, plot.top()), pos2(x, plot.bottom())],
                    Stroke::new(1.0, Color32::from_rgb(70, 90, 160)),
                );
            }
        }
    }

    /// HRes tiles of `tiles` for a plot `height` points high (SA's method,
    /// [`sa_analysis::sonogram::hres_tile`]): the kernel `L` of SA's formula for the visible
    /// bins, converted to each tile's (pooled) bins and quantized
    /// ([`sa_analysis::hres_view::quantize_len`]), over the tile's visible bins. Computed on the
    /// HRes thread; only requested once the view is `still` (no work per frame while zooming);
    /// meanwhile the previous HRes tile (or the plain one) is drawn.
    fn hres_view(&mut self, tiles: &[Arc<Tile>], height: f32, still: bool) -> Vec<Arc<Tile>> {
        use sa_analysis::hres_view::{HresRequest, quantize_len};
        let r = self.view.r;
        let h = f64::from(height.max(1.0));
        let hz_per_px = (r.f_hi - r.f_lo) / h;
        let bin_hz = self.sr() / self.fft_size as f64;
        let l_px = sa_dsp::hres::hres_kernel_px(h, (r.f_hi - r.f_lo) / bin_hz);
        let reqs: Vec<HresRequest> = tiles
            .iter()
            .map(|t| {
                let len = quantize_len(sa_dsp::hres::hres_kernel_bins(l_px, t.df / hz_per_px));
                let b = |f: f64| (t.freq_to_bin(f) + 0.5).clamp(0.0, t.bins as f64);
                let (b0, b1) = (b(r.f_lo).floor() as usize, b(r.f_hi).ceil() as usize);
                HresRequest {
                    tile: t.clone(),
                    len,
                    bins: b0..b1.max(b0),
                    k: self.level_k,
                }
            })
            .collect();
        let Some(w) = &self.hres_worker else {
            return tiles.to_vec();
        };
        let (out, missing) = w.view(&reqs, still);
        self.hres_missing = missing;
        out
    }

    /// SigMF annotations (F-11): outlined, labelled rectangles under the markers, and a
    /// tooltip for the one under the pointer (not while a marker is dragged).
    fn paint_annotations(&self, ui: &egui::Ui, plot: Rect) {
        let Some(set) = self.annotations.as_ref().filter(|s| !s.is_empty()) else {
            return;
        };
        if !crate::annotations_view::show_annotations(ui.ctx()) {
            return;
        }
        let r = self.view.r;
        let view = crate::annotations_view::View {
            plot,
            t0: r.t0,
            t1: r.t1,
            f_lo: r.f_lo,
            f_hi: r.f_hi,
        };
        let hover = (self.drag.is_none() && self.menu.is_none() && ui.rect_contains_pointer(plot))
            .then(|| ui.input(|i| i.pointer.hover_pos()))
            .flatten();
        let painter = ui.painter_at(plot);
        if let Some((a, _)) = crate::annotations_view::paint_sonogram(&painter, &view, set, hover) {
            crate::annotations_view::show_tooltip(ui, self.model_id, a);
        }
    }

    fn paint_markers(&self, ui: &egui::Ui, plot: Rect, sel: &Selection) {
        let painter = ui.painter_at(plot);
        let stroke_v = Stroke::new(1.0, V_COLOR);
        let stroke_h = Stroke::new(1.5, H_COLOR);
        if let Some((s, e)) = sel.time {
            let xs = self.t_to_x(plot, s as f64 / self.sr());
            let xe = self.t_to_x(plot, e as f64 / self.sr());
            let band = Rect::from_x_y_ranges(xs.min(xe)..=xs.max(xe), plot.y_range());
            painter.rect_filled(band, 0.0, Color32::from_white_alpha(18));
            for (m, x) in [(s, xs), (e, xe)] {
                // A fixed marker (U-13) is red.
                let (stroke, fill) = if self.fixed_v.is_some_and(|f| f.0 == m) {
                    (Stroke::new(1.0, FIXED_COLOR), FIXED_COLOR)
                } else {
                    (stroke_v, V_COLOR)
                };
                painter.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], stroke);
                // Handle: small triangle at the top.
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        pos2(x - 5.0, plot.top()),
                        pos2(x + 5.0, plot.top()),
                        pos2(x, plot.top() + 8.0),
                    ],
                    fill,
                    Stroke::NONE,
                ));
                if self.fixed_v.is_some_and(|f| f.0 == m) {
                    paint_fixed_edge(&painter, plot, x);
                }
            }
        }
        if let Some((lo, hi)) = sel.freq {
            let ylo = self.f_to_y(plot, lo);
            let yhi = self.f_to_y(plot, hi);
            if sel.time.is_none() {
                let band = Rect::from_x_y_ranges(plot.x_range(), yhi.min(ylo)..=yhi.max(ylo));
                painter.rect_filled(band, 0.0, Color32::from_white_alpha(14));
            }
            for y in [ylo, yhi] {
                painter.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], stroke_h);
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        pos2(plot.left(), y - 5.0),
                        pos2(plot.left(), y + 5.0),
                        pos2(plot.left() + 8.0, y),
                    ],
                    H_COLOR,
                    Stroke::NONE,
                ));
            }
        }
        if let Some(f) = self.control_hz {
            let y = self.f_to_y(plot, f);
            painter.add(egui::Shape::dashed_line(
                &[pos2(plot.left(), y), pos2(plot.right(), y)],
                Stroke::new(1.0, Color32::from_rgb(255, 220, 0)),
                6.0,
                4.0,
            ));
        }
    }

    /// Floating measurement labels: dark red boxes with white text and border (SA shots
    /// item94_5 / item97_2).
    fn paint_labels(&mut self, ui: &egui::Ui, plot: Rect) {
        let painter = ui.painter_at(plot);
        self.label_rects.clear();
        for l in &self.labels {
            let anchor = pos2(self.t_to_x(plot, l.t), self.f_to_y(plot, l.f)) + l.offset;
            let galley =
                painter.layout_no_wrap(l.text.clone(), FontId::proportional(13.0), Color32::WHITE);
            let size = galley.size() + vec2(10.0, 4.0);
            let rect = Rect::from_min_size(anchor - vec2(0.0, size.y / 2.0), size);
            painter.rect_filled(rect, 0.0, Color32::from_rgb(130, 0, 0));
            painter.rect_stroke(
                rect,
                0.0,
                Stroke::new(1.0, Color32::WHITE),
                egui::StrokeKind::Inside,
            );
            painter.galley(rect.min + vec2(5.0, 2.0), galley, Color32::WHITE);
            self.label_rects.push(rect);
        }
    }

    /// The Info overlay (upper-right corner, semi-transparent). Br and Sc are edited by
    /// clicking their value: a text field opens in place; Enter or clicking elsewhere applies,
    /// Esc cancels.
    fn overlay(
        &mut self,
        ui: &mut egui::Ui,
        plot: Rect,
        sel: &Selection,
        shared: &Shared,
        actions: &mut Vec<ViewAction>,
    ) {
        if !self.info_on {
            self.edit = None;
            return;
        }
        let mut lines = match self.harm_map {
            Some((carrier, n)) => info_overlay::harmonics_lines(
                sel,
                self.sr(),
                self.view.full_freq(),
                shared,
                carrier,
                n,
            ),
            None => info_overlay::lines(sel, self.sr(), self.view.full_freq(), shared),
        };
        if let Some(dc) = &self.dc {
            lines.push((info_overlay::Line::Dc, info_overlay::dc_text(dc)));
        }
        let font = FontId::proportional(13.0);
        let row_h = 16.0;
        let width = if self.harm_map.is_some() {
            236.0
        } else {
            168.0
        };
        // An I/Q DC line ("DC = I -0.0123, Q +0.0234") needs more room.
        let width = if self.dc.is_some_and(|d| d.q.is_some()) {
            f32::max(width, 216.0)
        } else {
            width
        };
        let Some(rect) = info_overlay::panel(
            &ui.painter_at(plot),
            plot,
            vec2(width, row_h * lines.len() as f32 + 6.0),
        ) else {
            return;
        };
        let id = Id::unique(("overlay", self.model_id));
        for (k, (line, value)) in lines.iter().enumerate() {
            let row = Rect::from_min_size(
                pos2(rect.left() + 8.0, rect.top() + 3.0 + k as f32 * row_h),
                vec2(width - 12.0, row_h),
            );
            let label = format!("{} = ", line.label());
            let painter = ui.painter_at(plot);
            let lw = painter
                .layout_no_wrap(label.clone(), font.clone(), Color32::WHITE)
                .size()
                .x;
            painter.text(
                row.left_center(),
                Align2::LEFT_CENTER,
                &label,
                font.clone(),
                Color32::WHITE,
            );
            let vrect = Rect::from_min_max(pos2(row.left() + lw, row.top()), row.max);
            let editable = matches!(line, info_overlay::Line::Br | info_overlay::Line::Sc);
            let editing = self.edit.as_ref().is_some_and(|(l, _, _)| l == line);
            if editing {
                let mut commit = None;
                if let Some((_, text, _)) = &mut self.edit {
                    let te = ui.put(
                        vrect,
                        egui::TextEdit::singleline(text)
                            .id(id.with(("edit", k)))
                            .font(font.clone())
                            .margin(vec2(2.0, 0.0)),
                    );
                    if !te.has_focus() && !te.lost_focus() {
                        te.request_focus();
                    }
                    if te.lost_focus() {
                        commit = Some(!ui.input(|i| i.key_pressed(egui::Key::Escape)));
                    }
                }
                if let Some(ok) = commit {
                    let (l, text, seed) = self.edit.take().expect("editing");
                    // Enter or a click elsewhere without typing keeps the exact value.
                    if ok
                        && text.trim() != seed.trim()
                        && let Some(v) = info_overlay::parse_value(&text)
                    {
                        actions.push(match l {
                            info_overlay::Line::Br => ViewAction::SetBr(v),
                            _ => ViewAction::SetSc(v),
                        });
                    }
                }
                continue;
            }
            painter.text(
                vrect.left_center(),
                Align2::LEFT_CENTER,
                value,
                font.clone(),
                Color32::WHITE,
            );
            // Only the editable values (Br, Sc) take clicks; the rest of the overlay leaves
            // clicks, double-clicks and right-clicks to the sonogram under it.
            if editable {
                let vw = painter
                    .layout_no_wrap(value.clone(), font.clone(), Color32::WHITE)
                    .size()
                    .x;
                let hit = Rect::from_min_size(vrect.min, vec2(vw + 6.0, vrect.height()));
                let r = ui
                    .interact(hit, id.with(("row", k)), Sense::click())
                    .on_hover_text(line.hint());
                if r.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::Text);
                    painter.line_segment(
                        [vrect.left_bottom(), vrect.right_bottom()],
                        Stroke::new(1.0, Color32::from_white_alpha(140)),
                    );
                }
                if r.clicked() {
                    // The field opens with every digit of the value, not the rounded
                    // display (U-16).
                    let text = info_overlay::edit_value(
                        *line,
                        sel,
                        self.view.full_freq(),
                        shared,
                        self.harm_map,
                    )
                    .filter(|v| info_overlay::parse_value(value) != Some(*v))
                    .map_or_else(|| value.clone(), |v| format!("{v}"));
                    self.edit = Some((*line, text.clone(), text));
                }
            }
        }
    }

    /// Cursor readout (M-3) in the lower-left corner of the plot while hovering.
    fn paint_readout(&self, ui: &egui::Ui, plot: Rect) {
        let Some(text) = &self.readout else {
            return;
        };
        let painter = ui.painter_at(plot);
        let galley = painter.layout_no_wrap(text.clone(), FontId::monospace(11.0), Color32::WHITE);
        let rect = Rect::from_min_size(
            pos2(plot.left() + 4.0, plot.bottom() - galley.size().y - 6.0),
            galley.size() + vec2(8.0, 4.0),
        );
        painter.rect_filled(rect, 2.0, Color32::from_black_alpha(120));
        painter.galley(rect.min + vec2(4.0, 2.0), galley, Color32::WHITE);
    }

    fn paint_axes(&self, ui: &egui::Ui, plot: Rect, faxis: Rect, taxis: Rect) {
        let painter = ui.painter();
        let text_color = ui.visuals().text_color();
        let tick = Stroke::new(1.0, ui.visuals().weak_text_color());
        let font = FontId::proportional(11.0);
        let r = self.view.r;
        // Frequency axis.
        let n = ((plot.height() / crate::scales::Y_TICK_PX) as usize).max(2);
        let (ticks, step) = nice_ticks(r.f_lo, r.f_hi, n);
        for f in ticks {
            let y = self.f_to_y(plot, f);
            painter.line_segment([pos2(plot.left() - 4.0, y), pos2(plot.left(), y)], tick);
            painter.text(
                pos2(faxis.right() - 6.0, y),
                Align2::RIGHT_CENTER,
                freq_tick_label(f, step, r.f_hi - r.f_lo),
                font.clone(),
                text_color,
            );
        }
        // Time axis.
        let n = ((plot.width() / crate::scales::X_TICK_PX) as usize).max(2);
        let (ticks, step) = time_ticks(r.t0, r.t1, n);
        // One notation per axis (m:ss for all ticks once one reaches a minute).
        let tmax = ticks.iter().fold(0.0f64, |m, t| m.max(t.abs()));
        for t in ticks {
            let x = self.t_to_x(plot, t);
            painter.line_segment([pos2(x, plot.bottom()), pos2(x, plot.bottom() + 4.0)], tick);
            // Keep edge labels inside the axis area.
            let label = time_tick_label(t, step, tmax);
            let half = 3.2 * label.len() as f32;
            let lx = x.clamp(taxis.left() + half, taxis.right() - half);
            painter.text(
                pos2(lx, taxis.top() + 4.0),
                Align2::CENTER_TOP,
                label,
                font.clone(),
                text_color,
            );
        }
        painter.rect_stroke(plot, 0.0, tick, egui::StrokeKind::Outside);
    }

    fn scrollbar(&mut self, ui: &mut egui::Ui, plot: Rect) {
        let (r, resp) = ui.allocate_exact_size(
            vec2(ui.available_width(), SCROLL_H),
            Sense::click_and_drag(),
        );
        let track = Rect::from_min_max(
            pos2(plot.left(), r.top() + 1.0),
            pos2(plot.right(), r.bottom() - 1.0),
        );
        let dur = self.view.duration();
        let v = self.view.r;
        let lo = v.t0.min(0.0);
        let hi = v.t1.max(dur);
        let to_x = |t: f64| track.left() + ((t - lo) / (hi - lo)) as f32 * track.width();
        let painter = ui.painter();
        painter.rect_filled(track, 3.0, crate::ui_kit::track_color(ui.visuals()));
        // At least ui_kit::THUMB_MIN long, always inside the track (U-6).
        let (th, off) = crate::ui_kit::thumb_span(
            track.width(),
            (v.t1 - v.t0) / (hi - lo),
            (v.t0 - lo) / ((hi - lo) - (v.t1 - v.t0)).max(1e-300),
        );
        let x0 = if th > to_x(v.t1) - to_x(v.t0) {
            track.left() + off
        } else {
            to_x(v.t0)
        };
        let thumb = Rect::from_min_max(pos2(x0, track.top()), pos2(x0 + th, track.bottom()));
        let hot = resp.hovered() || matches!(self.drag, Some(Drag::Thumb(_)));
        crate::ui_kit::paint_thumb(painter, thumb, true, hot);
        let x_to_t =
            |x: f32| lo + f64::from((x - track.left()) / track.width().max(1.0)) * (hi - lo);
        if resp.drag_started()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let t = x_to_t(p.x);
            let off = if thumb.contains(p) {
                t - v.t0
            } else {
                self.view.span_t() / 2.0
            };
            self.drag = Some(Drag::Thumb(off));
        }
        if let (Some(Drag::Thumb(off)), Some(p)) = (self.drag, resp.interact_pointer_pos())
            && resp.dragged()
        {
            self.pan_to(x_to_t(p.x) - off);
        }
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            self.pan_to(x_to_t(p.x) - self.view.span_t() / 2.0);
        }
        if resp.drag_stopped() {
            self.drag = None;
        }
    }

    /// Edge (transition width) of the band operations in Hz and its explanation.
    pub fn edge(&self) -> (f64, String) {
        let sr = self.sr();
        let auto_edge = 2.0 * sr / self.fft_size as f64;
        let edge = self.edge_hz.unwrap_or(auto_edge);
        let spec = sa_dsp::spectral::BandSpec {
            transition_hz: Some(edge),
            ..Default::default()
        };
        let taps = spec.taps(sr);
        let tip = format!(
            "Edge: transition width of Filter, Remove band/rectangle, Translation of the H band \
             down, Invert and (real signals) Shift spectrum. The band between the H markers \
             stays flat; everything farther than the edge from it is ≥ 90 dB down.\n\
             Now {edge:.2} Hz{}: {taps} taps, impulse response {:.3} s (a narrower edge \
             means a longer filter and longer ringing).",
            if self.edge_hz.is_none() {
                " (auto: 2 × sonogram bin)"
            } else {
                ""
            },
            taps as f64 / sr
        );
        (edge, tip)
    }

    /// R (23): resample to the value of field 24, and whether it can run.
    fn resample_op(&self, signal: &Signal, sel: &Selection) -> (Operation, Result<(), String>) {
        let value = info_overlay::parse_value(&self.rs_text);
        let mut rs = Operation::new(OpKind::Resample);
        rs.params.sr = value;
        let check = match value {
            None => Err("type a number into field 24 (or pick from its list)".to_string()),
            Some(v) if v > 0.0 => rs.check(signal, sel),
            Some(_) => Err("the new sample rate must be > 0".into()),
        };
        (rs, check)
    }

    /// A lower-toolbar function run by its menu command / shortcut (X-2): the same operation
    /// and the same check as the button. `Ok(None)`: a zoom step, done by
    /// [`SonogramView::run_command`]. `None`: `cmd` is not a toolbar function.
    fn command_op(
        &self,
        cmd: Command,
        signal: &Signal,
        sel: &Selection,
    ) -> Option<Result<Option<ViewAction>, String>> {
        let (edge, _) = self.edge();
        let vh = || -> Result<(), String> {
            if sel.time.is_none() || sel.freq.is_none() {
                Err("set the V and H markers (time and band of the signal) first".into())
            } else {
                Ok(())
            }
        };
        let op = |kind: OpKind, edge_param: bool| {
            let mut op = Operation::new(kind);
            if edge_param {
                op.params.transition_hz = Some(edge);
            }
            op.check(signal, sel).map(|()| Some(ViewAction::Op(op)))
        };
        Some(match cmd {
            Command::ZoomToMarkers => {
                if sel.freq.is_some() || sel.time.is_some() {
                    Ok(None)
                } else {
                    Err("set the H markers (and/or V markers) first".into())
                }
            }
            Command::ZoomBack => {
                if self.view.can_go_back() {
                    Ok(None)
                } else {
                    Err("nothing to go back to".into())
                }
            }
            Command::Filter => op(OpKind::Filter, true),
            Command::ShiftDown => op(OpKind::ShiftDown, true),
            Command::ShiftResampleBand => op(OpKind::ShiftResampleBand, false),
            Command::RemoveDc => op(OpKind::RemoveDc, false),
            Command::Copy => op(OpKind::Copy, false),
            Command::Acf => op(OpKind::Acf, false),
            Command::PhaseDetector => {
                let pd = Operation::new(OpKind::PhaseDetector);
                pd.check(signal, sel).map(|()| Some(ViewAction::OpWave(pd)))
            }
            Command::Resample => {
                let (rs, check) = self.resample_op(signal, sel);
                check.map(|()| Some(ViewAction::Op(rs)))
            }
            Command::PhasePlane => vh().map(|()| Some(ViewAction::PhasePlane)),
            Command::Harmonics => vh().map(|()| Some(ViewAction::Harmonics)),
            Command::Ofdm => vh().map(|()| Some(ViewAction::Ofdm)),
            _ => return None,
        })
    }

    /// Whether the toolbar function `cmd` can run now (`None`: not a toolbar function).
    pub fn command_check(
        &self,
        cmd: Command,
        signal: &Signal,
        sel: &Selection,
    ) -> Option<Result<(), String>> {
        self.command_op(cmd, signal, sel).map(|r| r.map(|_| ()))
    }

    /// Run a View command (zoom, Info, ALC) on this window, or return the action of a
    /// toolbar function (X-2). Nothing happens when the function cannot run now.
    pub fn run_command(
        &mut self,
        cmd: Command,
        signal: &Signal,
        sel: &Selection,
    ) -> Option<ViewAction> {
        match cmd {
            Command::ZoomReset => {
                self.view.reset();
                return None;
            }
            Command::ToggleInfo => {
                self.info_on = !self.info_on;
                return None;
            }
            Command::ToggleAlc => {
                self.map.alc = !self.map.alc;
                return None;
            }
            _ => {}
        }
        match self.command_op(cmd, signal, sel)? {
            Ok(Some(a)) => Some(a),
            Ok(None) => {
                match cmd {
                    Command::ZoomToMarkers => {
                        self.view.zoom_to_selection(sel, self.sr());
                    }
                    Command::ZoomBack => self.view.back(),
                    _ => {}
                }
                None
            }
            Err(_) => None,
        }
    }

    /// Lower-toolbar functions 1–5 shared by the document and Harmonics windows: zoom to the
    /// H band, step back, full reset, the process indicator and Stop.
    pub fn zoom_tools(
        &mut self,
        ui: &mut egui::Ui,
        sel: &Selection,
        busy: Option<(&str, f32)>,
        actions: &mut Vec<ViewAction>,
    ) {
        let has_markers = sel.freq.is_some() || sel.time.is_some();
        let markers_ok = if has_markers {
            Ok(())
        } else {
            Err("set the H markers (and/or V markers) first".to_string())
        };
        // The shortcuts act on the active signal window, not on the Harmonics window.
        let key = |c: Command| (self.mode == SonoMode::Main).then_some(c);
        if tool_key(
            ui,
            Icon::ZoomIn,
            Some(1),
            "Zoom to the band of the H markers (and the V interval, if set)",
            "H markers",
            markers_ok,
            key(Command::ZoomToMarkers),
        ) {
            self.view.zoom_to_selection(sel, self.sr());
        }
        let back_ok = if self.view.can_go_back() {
            Ok(())
        } else {
            Err("nothing to go back to".to_string())
        };
        if tool_key(
            ui,
            Icon::ZoomBack,
            Some(2),
            "Zoom: step back (previous view)",
            "",
            back_ok,
            key(Command::ZoomBack),
        ) {
            self.view.back();
        }
        if tool_key(
            ui,
            Icon::ZoomReset,
            Some(3),
            "Zoom: full reset (whole record, whole band)",
            "",
            Ok(()),
            key(Command::ZoomReset),
        ) {
            self.view.reset();
        }
        // 4–5: process indicator and Stop (G-6): background jobs, else the sonogram.
        let sono = self.is_computing().then(|| {
            let p = if self.total > 0 {
                1.0 - self.missing as f32 / self.total as f32
            } else {
                0.0
            };
            ("Sonogram", p)
        });
        let current = busy.or(sono);
        match current {
            Some((text, p)) => ui
                .add(
                    egui::ProgressBar::new(p)
                        .desired_width(if self.compact_bar { 48.0 } else { 80.0 })
                        .desired_height(16.0)
                        .text(RichText::new(short_label(text)).size(10.0)),
                )
                .on_hover_text(format!("4. Process indicator — {text}")),
            None => {
                // An empty sunken field, as SA's idle indicator.
                let w = if self.compact_bar { 48.0 } else { 80.0 };
                let (r, resp) = ui.allocate_exact_size(vec2(w, 16.0), Sense::hover());
                ui.painter()
                    .rect_filled(r, 3.0, ui.visuals().extreme_bg_color);
                ui.painter().rect_stroke(
                    r,
                    3.0,
                    ui.visuals().widgets.inactive.bg_stroke,
                    egui::StrokeKind::Inside,
                );
                resp.on_hover_text("4. Process indicator — no process is running")
            }
        };
        let stop_ok = if current.is_some() {
            Ok(())
        } else {
            Err("no process is running".to_string())
        };
        if tool(
            ui,
            Icon::Stop,
            Some(5),
            "Stop the current process",
            "",
            stop_ok,
        ) {
            if busy.is_some() {
                actions.push(ViewAction::StopJobs);
            }
            if sono.is_some() {
                self.model.stop();
            }
        }
    }

    /// SA's lower toolbar, one row of icons in the original order (6.0.2 numbers in the
    /// hints; the 6.2.x additions where the 6.2.5.8 toolbar has them):
    /// 1 Zoom to H band · 2 Zoom back · 3 Full reset · 4 process indicator · 5 Stop ·
    /// 6 Play V · 7 Stop playback · 8 Filter (∩) · 9 Remove V×H (□) · 10 Remove H (∪) ·
    /// double half-wave detector (本, not implemented) · 11 Quadrature amplitude detector ·
    /// 12 Modified amplitude detector · dT (derivative) · Spectrum of the V fragment (U-17,
    /// not an SA function) · 13 xⁿ Harmonics · 14 Ph PhasePlane ·
    /// 15 ACF · 16 AOF · CCF · OFDM · 17 Phase detector · 18 Hard limiter · 19 I/Q→Real ·
    /// 20 Shift band down · 21 … with inversion · in-band inversion · 22 Copy V ·
    /// 23 R · 24 value combo · 25 S. Buttons are disabled with the reason when the markers or
    /// the signal kind do not fit.
    fn sa_toolbar(
        &mut self,
        ui: &mut egui::Ui,
        sel: &Selection,
        signal: &Signal,
        busy: Option<(&str, f32)>,
        actions: &mut Vec<ViewAction>,
    ) {
        let (edge, _) = self.edge();
        let vh_check = || -> Result<(), String> {
            if sel.time.is_none() || sel.freq.is_none() {
                Err("set the V and H markers (time and band of the signal) first".into())
            } else {
                Ok(())
            }
        };
        // One row, as in SA: narrow windows use a compact indicator and value field, and the
        // row scrolls sideways if it still does not fit, with the program's scroll bar below
        // the icons (U-22).
        self.compact_bar = ui.available_width() < 1250.0;
        let id = Id::unique(("sa_lower_bar", self.model_id));
        let out = ui_kit::scroll_row(ui, id, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                self.zoom_tools(ui, sel, busy, actions);
                // 6–7: playback (T-2).
                if tool(
                    ui,
                    Icon::Play,
                    Some(6),
                    "Play the V fragment through the default audio device (the whole signal \
                 without V markers; I/Q plays its real part). Any other function stops it.",
                    "",
                    Ok(()),
                ) {
                    actions.push(ViewAction::Play);
                }
                let playing_ok = if self.playing {
                    Ok(())
                } else {
                    Err("nothing is playing".to_string())
                };
                if tool(ui, Icon::StopPlay, Some(7), "Stop playback", "", playing_ok) {
                    actions.push(ViewAction::StopPlay);
                }
                // 8–10: band operations (T-3, T-5, T-4).
                for (n, icon, kind) in [
                    (8, Icon::KeepBand, OpKind::Filter),
                    (9, Icon::RemoveRect, OpKind::RemoveRect),
                    (10, Icon::RemoveBand, OpKind::RemoveBand),
                ] {
                    let mut op = Operation::new(kind);
                    op.params.transition_hz = Some(edge);
                    self.op_tool(ui, icon, Some(n), op, signal, sel, actions);
                }
                // Double half-wave detector (SA 6.2.1.2), left of the clock detectors.
                self.op_tool(
                    ui,
                    Icon::DoubleHalfWave,
                    None,
                    Operation::new(OpKind::DoubleHalfWave),
                    signal,
                    sel,
                    actions,
                );
                // 11–12: clock detectors (T-6, T-7).
                self.op_tool(
                    ui,
                    Icon::AmDet,
                    Some(11),
                    Operation::new(OpKind::Envelope),
                    signal,
                    sel,
                    actions,
                );
                self.op_tool(
                    ui,
                    Icon::ModAmDet,
                    Some(12),
                    Operation::new(OpKind::MfskClock),
                    signal,
                    sel,
                    actions,
                );
                self.op_tool(
                    ui,
                    Icon::Derivative,
                    None,
                    Operation::new(OpKind::Derivative),
                    signal,
                    sel,
                    actions,
                );
                // Spectrum of the V fragment (U-17, user request; SA has no such button — its
                // spectrum viewer is PhasePlane's spectrum mode): next to the spectral modules
                // 13–14, enabled exactly as Tools ▸ Spectrum (this window is a document window).
                let r = ui.scope(|ui| {
                    tool(
                        ui,
                        Icon::Spectrum,
                        None,
                        crate::spectrum_view::SPECTRUM_TIP,
                        "",
                        crate::spectrum_view::spectrum_check(true),
                    )
                });
                self.last_spectrum_button = r.response.rect;
                if r.inner {
                    actions.push(ViewAction::Spectrum);
                }
                // 13–14: Harmonics and PhasePlane.
                if tool(
                    ui,
                    Icon::Xn,
                    Some(13),
                    "St^n: Harmonics module (involution X^N) of the V × H selection — opens the \
                 (q) window; carrier = centre of the H markers, N = 2, recompute with St^n",
                    "V and H markers",
                    vh_check(),
                ) {
                    actions.push(ViewAction::Harmonics);
                }
                if tool(
                    ui,
                    Icon::Ph,
                    Some(14),
                    "Ph: PhasePlane — phase viewer / PSK demodulator on the V × H selection; BR \
                 and Carrier default to Br and Sc of the Info overlay",
                    "V and H markers",
                    vh_check(),
                ) {
                    actions.push(ViewAction::PhasePlane);
                }
                // 15–16 and the later correlation / OFDM modules.
                self.op_tool(
                    ui,
                    Icon::Acf,
                    Some(15),
                    Operation::new(OpKind::Acf),
                    signal,
                    sel,
                    actions,
                );
                if tool(
                    ui,
                    Icon::Aof,
                    Some(16),
                    "AOF — approximation by one frequency: a sliding block of the V × H \
                 selection is fitted by one tone; histogram mode gives the number of tones \
                 and spacing",
                    "V and H markers",
                    vh_check(),
                ) {
                    actions.push(ViewAction::Aof);
                }
                let ccf = Operation::new(OpKind::Ccf);
                if tool(
                    ui,
                    Icon::Ccf,
                    None,
                    OpKind::Ccf.tooltip(),
                    needs_text(OpKind::Ccf),
                    ccf.check(signal, sel),
                ) {
                    actions.push(ViewAction::Ccf);
                }
                if tool(
                    ui,
                    Icon::Ofdm,
                    None,
                    "OFDM module on the V × H selection: Find CT (correlation triangle), ADP \
                 (exact Br, offset, channels), Calculator K, channel constellations. Keep 2–3 \
                 empty channels on each side of the H band and no pauses in the V fragment",
                    "V and H markers",
                    vh_check(),
                ) {
                    actions.push(ViewAction::Ofdm);
                }
                let pd = Operation::new(OpKind::PhaseDetector);
                if tool(
                    ui,
                    Icon::PhaseDet,
                    Some(17),
                    OpKind::PhaseDetector.tooltip(),
                    needs_text(OpKind::PhaseDetector),
                    pd.check(signal, sel),
                ) {
                    actions.push(ViewAction::OpWave(pd));
                }
                // 18–22: signal preparation (T-13, T-14, T-15, T-16, T-17, T-18).
                self.op_tool(
                    ui,
                    Icon::Limiter,
                    Some(18),
                    Operation::new(OpKind::Limiter),
                    signal,
                    sel,
                    actions,
                );
                self.op_tool(
                    ui,
                    Icon::IqReal,
                    Some(19),
                    Operation::new(OpKind::IqToReal),
                    signal,
                    sel,
                    actions,
                );
                for (n, icon, kind) in [
                    (20, Icon::ShiftDown, OpKind::ShiftDown),
                    (21, Icon::ShiftDownInv, OpKind::ShiftDownInverted),
                ] {
                    let mut op = Operation::new(kind);
                    op.params.transition_hz = Some(edge);
                    self.op_tool(ui, icon, Some(n), op, signal, sel, actions);
                }
                let mut inv = Operation::new(OpKind::Invert);
                inv.params.transition_hz = Some(edge);
                self.op_tool(ui, Icon::Invert, None, inv, signal, sel, actions);
                self.op_tool(
                    ui,
                    Icon::Copy,
                    Some(22),
                    Operation::new(OpKind::Copy),
                    signal,
                    sel,
                    actions,
                );
                // 23–25: R · value · S (T-19, T-20).
                self.rs_controls(ui, sel, signal, edge, actions);
                // Not an SA function (user request): Shift & resample to the H band, at the end.
                ui.add_space(6.0);
                self.op_tool(
                    ui,
                    Icon::ShiftResample,
                    None,
                    Operation::new(OpKind::ShiftResampleBand),
                    signal,
                    sel,
                    actions,
                );
                // Remove DC offset (U-1, user request): the same as Tools ▸ Lower toolbar ▸
                // Remove DC offset.
                let dc = Operation::new(OpKind::RemoveDc);
                let check = dc.check(signal, sel);
                let r = ui.scope(|ui| {
                    tool_key(
                        ui,
                        Icon::RemoveDc,
                        None,
                        "Remove DC offset: subtract the mean of the record (I and Q separately)",
                        "",
                        check,
                        Some(Command::RemoveDc),
                    )
                });
                self.last_dc_button = r.response.rect;
                if r.inner {
                    actions.push(ViewAction::Op(dc));
                }
            })
        });
        self.last_lower_row = out.row;
        self.last_lower_bar = out.bar;
    }

    /// `R · [value ▾] · S` (SA 6.2.1.8+): an editable combo whose list fills the value from
    /// the sample rate / H markers; R resamples to it, S shifts by it.
    fn rs_controls(
        &mut self,
        ui: &mut egui::Ui,
        sel: &Selection,
        signal: &Signal,
        edge: f64,
        actions: &mut Vec<ViewAction>,
    ) {
        let value = info_overlay::parse_value(&self.rs_text);
        let need = |v: Option<f64>| -> Result<f64, String> {
            v.ok_or_else(|| "type a number into field 24 (or pick from its list)".to_string())
        };
        let (rs, rs_check) = self.resample_op(signal, sel);
        if tool(
            ui,
            Icon::Resample,
            Some(23),
            "R: resample the whole record to the frequency in field 24 (fractional values \
             allowed); the result opens in a new window (r_<SR>)",
            "",
            rs_check,
        ) {
            actions.push(ViewAction::Op(rs));
        }
        let id = Id::unique(("rs", self.model_id));
        let font = FontId::monospace(13.0);
        let width = rs_field_width(ui, &font, self.compact_bar);
        egui::Frame::new()
            .stroke(ui.visuals().widgets.inactive.bg_stroke)
            .fill(ui.visuals().extreme_bg_color)
            .corner_radius(2.0)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.rs_text)
                            .id(id.with("text"))
                            .desired_width(width)
                            .frame(egui::Frame::NONE)
                            .font(font),
                    )
                    .on_hover_text(
                        "24. Field of dual use: the new sampling frequency for R, or the shift \
                         (Hz, negative = down) for S. Type a value (fractional allowed) or pick \
                         one from the list.",
                    );
                    let arrow = ui.add(egui::Button::new("▼").frame(false));
                    if std::mem::take(&mut self.force_presets) {
                        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&arrow));
                    }
                    egui::Popup::menu(&arrow)
                        .align(egui::RectAlign::BOTTOM_END)
                        .show(|ui| {
                            ui.set_min_width(width.max(150.0));
                            for (label, v) in rs_presets(self.sr(), sel.freq) {
                                let tip = match v {
                                    Some(v) => format!("{label} = {}", rs_preset_text(v)),
                                    None => format!("{label}: set the H markers first"),
                                };
                                let b = ui.add_enabled(
                                    v.is_some(),
                                    egui::Button::new(RichText::new(label).monospace()),
                                );
                                let b = b.on_hover_text(&tip).on_disabled_hover_text(&tip);
                                if b.clicked()
                                    && let Some(v) = v
                                {
                                    self.rs_text = rs_preset_text(v);
                                    ui.close();
                                }
                            }
                        });
                });
            });
        let mut sh = Operation::new(OpKind::Shift);
        sh.params.hz = value;
        sh.params.transition_hz = Some(edge);
        let sh_check = need(value).and_then(|_| sh.check(signal, sel));
        if tool(
            ui,
            Icon::Shift,
            Some(25),
            "S: shift the spectrum by the value in field 24 (positive = up, negative = down); \
             the result opens in a new window (s_<Δf>)",
            "",
            sh_check,
        ) {
            actions.push(ViewAction::Op(sh));
        }
    }

    /// A lower-toolbar icon for an operation (result in a new window, G-3).
    #[allow(clippy::too_many_arguments)]
    fn op_tool(
        &self,
        ui: &mut egui::Ui,
        icon: Icon,
        n: Option<u32>,
        op: Operation,
        signal: &Signal,
        sel: &Selection,
        actions: &mut Vec<ViewAction>,
    ) {
        let mut tip = op.kind.tooltip().to_string();
        if op.kind == OpKind::Invert {
            tip.push_str(if sel.freq.is_some() {
                "\n\nNow: inside the H band."
            } else {
                "\n\nNow: whole spectrum (H markers off)."
            });
        }
        if tool(
            ui,
            icon,
            n,
            &tip,
            needs_text(op.kind),
            op.check(signal, sel),
        ) {
            actions.push(ViewAction::Op(op));
        }
    }
}

/// Fl / Fu field: grey for the full band, dark blue with yellow text when zoomed (SA).
fn band_field(
    ui: &mut egui::Ui,
    value: &mut f64,
    (lo, hi): (f64, f64),
    speed: f64,
    zoomed: bool,
) -> egui::Response {
    ui.scope(|ui| {
        let (bg, fg) = if zoomed {
            (Color32::from_rgb(0, 0, 150), Color32::from_rgb(255, 255, 0))
        } else {
            // Windows read-only field look (SA: grey for the full band).
            (Color32::from_rgb(212, 208, 200), Color32::BLACK)
        };
        let v = ui.visuals_mut();
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
        ] {
            w.bg_fill = bg;
            w.weak_bg_fill = bg;
            w.fg_stroke.color = fg;
        }
        v.override_text_color = Some(fg);
        ui.add_sized(
            [68.0, 18.0],
            egui::DragValue::new(value)
                .range(lo..=hi)
                .speed(speed)
                .max_decimals(1),
        )
    })
    .inner
}

/// What an operation needs, for the tooltip.
fn needs_text(kind: OpKind) -> &'static str {
    let n = kind.needs();
    match (n.time, n.freq, n.complex) {
        (true, true, _) => "V and H markers",
        (false, true, _) => "H markers",
        (true, false, _) => "V markers",
        (false, false, true) => "an I/Q signal",
        _ => match kind {
            OpKind::Envelope | OpKind::MfskClock => {
                "nothing (whole record; V/H markers limit it to the fragment / band)"
            }
            OpKind::DoubleHalfWave => {
                "a real signal (detector output; V/H markers limit it to the fragment / band)"
            }
            OpKind::Acf => "nothing (V fragment, or the whole record)",
            _ => "",
        },
    }
}

/// First word of a job label, for the narrow process indicator.
fn short_label(s: &str) -> String {
    let w: String = s.chars().take(12).collect();
    if s.chars().count() > 12 {
        format!("{w}…")
    } else {
        w
    }
}

/// A lower-toolbar icon with the hint "N. name — needs: …"; disabled with the reason.
fn tool(
    ui: &mut egui::Ui,
    icon: Icon,
    n: Option<u32>,
    name: &str,
    needs: &str,
    check: Result<(), String>,
) -> bool {
    tool_key(ui, icon, n, name, needs, check, icon_command(icon))
}

/// [`tool`] whose tooltip shows the shortcut of `cmd` (X-2).
fn tool_key(
    ui: &mut egui::Ui,
    icon: Icon,
    n: Option<u32>,
    name: &str,
    needs: &str,
    check: Result<(), String>,
    cmd: Option<Command>,
) -> bool {
    let mut tip = match n {
        Some(n) => format!("{n}. {name}"),
        None => name.to_string(),
    };
    if !needs.is_empty() {
        tip.push_str(&format!(" — needs: {needs}"));
    }
    if let Some(c) = cmd {
        tip = crate::commands::with_shortcut(ui.ctx(), &tip, c);
    }
    icon_button(ui, icon, &tip, check).clicked()
}

/// The menu command of a lower-toolbar icon of the document window (its shortcut is shown
/// in the tooltip).
fn icon_command(icon: Icon) -> Option<Command> {
    Some(match icon {
        Icon::Play | Icon::StopPlay => Command::PlayStop,
        Icon::KeepBand => Command::Filter,
        Icon::Xn => Command::Harmonics,
        Icon::Ph => Command::PhasePlane,
        Icon::Acf => Command::Acf,
        Icon::Ofdm => Command::Ofdm,
        Icon::PhaseDet => Command::PhaseDetector,
        Icon::ShiftDown => Command::ShiftDown,
        Icon::Copy => Command::Copy,
        Icon::Resample => Command::Resample,
        Icon::ShiftResample => Command::ShiftResampleBand,
        _ => return None,
    })
}

/// Entries of the WinF combo: SA's six windows in SA's order and with SA's names, then (after
/// a separator, from index [`WINF_SA`]) our extra windows. "Kaiser b" sets any other β.
const WINF_ENTRIES: [(&str, WindowKind); 10] = [
    ("Kaiser 8", WindowKind::Kaiser { beta: 8.0 }),
    ("Kaiser 6", WindowKind::Kaiser { beta: 6.0 }),
    ("Kaiser 4", WindowKind::Kaiser { beta: 4.0 }),
    ("Hamming", WindowKind::Hamming),
    ("Triangular", WindowKind::Triangular),
    ("None", WindowKind::Rectangular),
    ("Hann", WindowKind::Hann),
    ("Blackman", WindowKind::Blackman),
    ("Blackman-Harris", WindowKind::BlackmanHarris),
    ("Flat-top", WindowKind::FlatTop),
];
/// Number of SA's own entries at the start of [`WINF_ENTRIES`].
const WINF_SA: usize = 6;

/// Is the WinF entry `entry` the current window `window` with Kaiser β `beta`? A Kaiser entry
/// only when β is exactly its β (β = 6 selects only "Kaiser 6").
fn winf_selected(entry: WindowKind, window: WindowKind, beta: f64) -> bool {
    match (entry, window) {
        (WindowKind::Kaiser { beta: b }, WindowKind::Kaiser { .. }) => b == beta,
        (e, w) => e.same_kind(w) && !matches!(w, WindowKind::Kaiser { .. }),
    }
}

/// Text of the WinF combo: the entry's name ("Kaiser 8", "None"…), or "Kaiser, b=5.5" for a
/// Kaiser β that is not one of SA's entries.
fn winf_text(window: WindowKind, beta: f64) -> String {
    match WINF_ENTRIES
        .iter()
        .find(|(_, e)| winf_selected(*e, window, beta))
    {
        Some((name, _)) => (*name).to_string(),
        None => format!("Kaiser, b={}", info_overlay::num(beta, 2)),
    }
}

/// Text of the Image combo: SA's "- 50 db" for a chosen range, "auto (61 db)" when the
/// automatic levels set it.
fn image_label(range_db: f32, auto_range: bool) -> String {
    let r = (range_db * 10.0).round() / 10.0;
    let r = if r.fract() == 0.0 || auto_range {
        format!("{r:.0}")
    } else {
        format!("{r:.1}")
    };
    if auto_range {
        format!("auto ({r} db)")
    } else {
        format!("- {r} db")
    }
}

/// Inset of the edge mark of a fixed marker that is off screen (U-13).
pub(crate) const FIXED_EDGE_INSET: f32 = 4.0;

/// Screen x of a fixed V marker at `x` (U-13): off screen it is shown (and right-clicked to
/// free it) as a red mark just inside the nearer edge of `plot`.
pub(crate) fn fixed_edge_x(plot: Rect, x: f32) -> f32 {
    if x.is_nan() || x < plot.left() {
        plot.left() + FIXED_EDGE_INSET
    } else if x > plot.right() {
        plot.right() - FIXED_EDGE_INSET
    } else {
        x
    }
}

/// The red edge mark of a fixed V marker that is off screen at `x` (U-13): a small triangle
/// at the top of `rect` pointing out of the window towards the marker.
pub(crate) fn paint_fixed_edge(painter: &egui::Painter, rect: Rect, x: f32) {
    if !(x < rect.left() || x > rect.right()) {
        return;
    }
    let left = x < rect.left();
    let ex = fixed_edge_x(rect, x);
    let (tip, base) = if left {
        (ex - FIXED_EDGE_INSET, ex + 4.0)
    } else {
        (ex + FIXED_EDGE_INSET, ex - 4.0)
    };
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(base, rect.top()),
            pos2(tip, rect.top() + 6.0),
            pos2(base, rect.top() + 12.0),
        ],
        FIXED_COLOR,
        Stroke::NONE,
    ));
}

/// Width of the plot's bands that work as scales (U-5, U-13): the top band holds the V
/// markers' ▼ triangles, the left band the H markers' ▶ triangles; the right band is a
/// frequency scale too.
const EDGE_BAND: f32 = 10.0;

/// The scale a press at `p` in one of the plot's edge bands stands for (U-5, U-13: as in SA a
/// marker is grabbed only by its triangle or on a scale). A band acts as its scale only on a
/// triangle of that axis or between that axis's two markers (a drag there moves both): the
/// top band with a V ▼ triangle (or the fixed marker's red edge mark at `fixed_x`) → the time
/// scale, the left / right band with an H ▶ triangle → the frequency scale. Any other press,
/// in a band too, is `None` = the plain plot (a rectangle / V / H selection, so a drag can
/// start at the very edge). In a corner an H triangle wins unless a V triangle is there too.
fn edge_zone(plot: Rect, p: Pos2, lines: &LinePos, fixed_x: Option<f32>) -> Option<Zone> {
    if !plot.contains(p) {
        return None;
    }
    let top = p.y <= plot.top() + EDGE_BAND;
    let side = p.x <= plot.left() + EDGE_BAND || p.x >= plot.right() - EDGE_BAND;
    let pick = markers::PICK_PX;
    // On a triangle of the axis, or strictly between its two markers (both move).
    let v_hit = markers::scale_hit(lines.v, p.x, pick);
    let on_v = matches!(v_hit, markers::ScaleHit::First | markers::ScaleHit::Second)
        || fixed_x.is_some_and(|fx| (fx - p.x).abs() <= pick);
    let v_grab = on_v || v_hit == markers::ScaleHit::Between;
    let h_hit = markers::scale_hit(lines.h, p.y, pick);
    let on_h = matches!(h_hit, markers::ScaleHit::First | markers::ScaleHit::Second);
    let h_grab = on_h || h_hit == markers::ScaleHit::Between;
    if top && side && on_h && !on_v {
        Some(Zone::FreqAxis)
    } else if top && v_grab {
        Some(Zone::TimeAxis)
    } else if side && h_grab {
        Some(Zone::FreqAxis)
    } else {
        None
    }
}

/// Time span (s) of a plot `plot_w` points wide at SA's scale: one FFT column (`hop`
/// samples at `sr`) per point.
fn fit_span(plot_w: f32, hop: usize, sr: f64) -> f64 {
    f64::from(plot_w.max(1.0)) * hop.max(1) as f64 / if sr > 0.0 { sr } else { 1.0 }
}

/// Sonogram display settings a window made by an operation takes over from the window it
/// came from (U-19, [`SonogramView::display_settings`] / [`SonogramView::inherit_display`]):
/// SizeFFT, Shear, WinF (with Kaiser β), Image / Top / ALC, the automatic level and range,
/// the palette, HRes and the smooth drawing of stretched images. Not the Info box (Options ▸
/// Info by default), the Waveform strip, the band-operation Edge or the R/S field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplaySettings {
    pub fft_size: usize,
    pub hop: usize,
    pub hop_ratio: Option<usize>,
    pub window: WindowKind,
    pub beta: f64,
    pub map: LevelMap,
    pub palette: Palette,
    pub auto_level: bool,
    pub range_auto: bool,
    pub hres: bool,
    pub interp: bool,
}

/// Smallest SizeFFT of SA's list: the floor of a SizeFFT clamped to a short result.
const SA_MIN_FFT: usize = 64;

/// U-19: SizeFFT / Shear of a source window for a result `len` samples long, in samples as
/// in the source (whatever the result's sample rate), made valid for the result:
///
/// * Shear: the source's hop in samples (`Size/k` gives `SizeFFT/k`), at least 1 and at most
///   `4·MAX_FFT_SIZE` (the toolbar's range);
/// * SizeFFT: the source's, an odd value rounded to the nearest power of two on a log scale,
///   at most `pow2_floor(len/4)` so a short result has several columns, never below 64 (SA's
///   smallest list entry), within `MIN_FFT_SIZE..=MAX_FFT_SIZE`;
/// * the Shear stays `Size/k` when the hop still is the new SizeFFT/k, else it becomes an
///   explicit Shear in samples (the hop wins over the ratio).
///
/// Returns `(fft_size, hop, hop_ratio)`.
pub fn clamp_stft(
    fft_size: usize,
    hop: usize,
    hop_ratio: Option<usize>,
    len: usize,
) -> (usize, usize, Option<usize>) {
    let pow2_floor = |n: usize| {
        if n == 0 {
            0
        } else {
            1usize << (usize::BITS - 1 - n.leading_zeros())
        }
    };
    let ratio = hop_ratio.filter(|&k| k > 0);
    let src_hop = match ratio {
        Some(k) => (fft_size / k).max(1),
        None => hop.max(1),
    };
    let hop = src_hop.min(4 * MAX_FFT_SIZE);
    let (lo, hi) = (MIN_FFT_SIZE.trailing_zeros(), MAX_FFT_SIZE.trailing_zeros());
    let exp = (fft_size.max(1) as f64)
        .log2()
        .round()
        .clamp(f64::from(lo), f64::from(hi)) as u32;
    let cap = pow2_floor(len / 4).max(SA_MIN_FFT);
    let fft = (1usize << exp)
        .min(cap)
        .max(SA_MIN_FFT)
        .clamp(MIN_FFT_SIZE, MAX_FFT_SIZE);
    let ratio = ratio.filter(|&k| (fft / k).max(1) == hop);
    (fft, hop, ratio)
}

/// The view must be unchanged this long (s) before the automatic level is recomputed.
const LEVEL_SETTLE_S: f64 = 0.15;

/// Whether the automatic level is to be recomputed in this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LevelDue {
    /// Nothing to do (up to date, or waiting for tiles).
    No,
    /// Pending, but the view is still moving: ask for a repaint after the settle time.
    Later,
    /// Recompute now.
    Now,
}

/// Debounce of the automatic level: the first image is levelled at once (even from partial
/// tiles); later changes only once the view has been still for [`LEVEL_SETTLE_S`], nothing is
/// being dragged and the tiles of the view are complete — so panning and zooming never
/// recompute it per frame.
fn level_due(done: bool, pending: bool, missing: usize, stable_s: f64, dragging: bool) -> LevelDue {
    if !pending {
        return LevelDue::No;
    }
    if !done {
        return LevelDue::Now;
    }
    if missing > 0 {
        return LevelDue::No;
    }
    if dragging || stable_s < LEVEL_SETTLE_S {
        return LevelDue::Later;
    }
    LevelDue::Now
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_level_debounce() {
        // First image: at once, even while tiles are missing.
        assert_eq!(level_due(false, true, 10, 0.0, false), LevelDue::Now);
        // Up to date.
        assert_eq!(level_due(true, false, 0, 9.0, false), LevelDue::No);
        // Panning / zooming: the key keeps changing → later; dragging → later.
        assert_eq!(level_due(true, true, 0, 0.0, false), LevelDue::Later);
        assert_eq!(level_due(true, true, 0, 0.1, false), LevelDue::Later);
        assert_eq!(level_due(true, true, 0, 1.0, true), LevelDue::Later);
        // Waiting for the tiles of the new view.
        assert_eq!(level_due(true, true, 3, 1.0, false), LevelDue::No);
        // Still for the settle time with complete tiles → now.
        assert_eq!(
            level_due(true, true, 0, LEVEL_SETTLE_S, false),
            LevelDue::Now
        );
    }

    /// U-19: SizeFFT / Shear of the source for the result: in samples as in the source,
    /// SizeFFT fitted to a short result, nearest valid values.
    #[test]
    fn clamp_stft_for_the_result() {
        // The same sample rate, long enough: kept.
        assert_eq!(
            clamp_stft(4096, 256, Some(16), 80_000),
            (4096, 256, Some(16))
        );
        assert_eq!(clamp_stft(1024, 300, None, 80_000), (1024, 300, None));
        // A short burst: SizeFFT ≤ len/4 (several columns), the hop (stretch) kept, so the
        // Shear becomes explicit.
        assert_eq!(clamp_stft(16384, 1024, Some(16), 3000), (512, 1024, None));
        // … and stays Size/k when the hop still is SizeFFT/k.
        assert_eq!(
            clamp_stft(16384, 1024, Some(16), 70_000),
            (16384, 1024, Some(16))
        );
        assert_eq!(clamp_stft(16384, 16384, Some(1), 2048), (512, 16384, None));
        // Never below SA's smallest entry because of the length.
        assert_eq!(clamp_stft(1024, 64, Some(16), 20), (64, 64, None));
        assert_eq!(clamp_stft(1024, 64, Some(16), 20).0, SA_MIN_FFT);
        // Size/128 of a small SizeFFT: at least one sample.
        assert_eq!(clamp_stft(64, 1, Some(128), 10_000), (64, 1, Some(128)));
        // An explicit Shear: within the toolbar's range.
        assert_eq!(clamp_stft(1024, 0, None, 10_000), (1024, 1, None));
        assert_eq!(clamp_stft(1024, 1 << 30, None, 1 << 22).1, 4 * MAX_FFT_SIZE);
        // Out-of-range or odd SizeFFT: the nearest valid power of two (on a log scale).
        assert_eq!(clamp_stft(1 << 20, 4096, Some(1), 1 << 22).0, MAX_FFT_SIZE);
        assert_eq!(clamp_stft(3000, 1500, Some(2), 80_000), (4096, 1500, None));
        assert_eq!(clamp_stft(8, 8, None, 80_000).0, SA_MIN_FFT);
        // Ratio 0 (nonsense) is an explicit Shear.
        assert_eq!(clamp_stft(1024, 128, Some(0), 80_000), (1024, 128, None));
    }

    /// U-19: a derived view takes over the display settings, clamped to its signal.
    #[test]
    fn inherit_display_settings() {
        let ctx = egui::Context::default();
        let sr = 8000.0;
        let mk = |len: usize, id: u64| {
            let sig = Signal::new(sa_gen::tone(sr, len, 1000.0, 0.5, 0.0), sr, "t");
            SonogramView::new(id, sig.samples, sig.info, &ctx)
        };
        let mut src = mk(80_000, 1);
        src.set_settings(&SonoSettings {
            fft_size: 16384,
            hop: 1024,
            hop_ratio: Some(16),
            window: WindowKind::Kaiser { beta: 5.0 },
            beta: 5.0,
            map: LevelMap {
                top_db: 70.0,
                range_db: 40.0,
                alc: true,
            },
            palette: Palette::Grayscale,
            auto_level: false,
            edge_hz: None,
            hres: true,
            level_scale: LEVEL_SCALE_SA,
            range_auto: false,
            interp: false,
        });
        let d = src.display_settings();
        // A result as long as the source: everything as in the source.
        let mut same = mk(80_000, 2);
        same.inherit_display(&d, true);
        assert_eq!(same.display_settings(), d);
        assert_eq!(same.params(), src.params());
        // Another sample rate (X^N, Resample…): SizeFFT / Shear in samples as in the source
        // (Size/16 stays Size/16), not converted to keep the seconds.
        let sig = Signal::new(
            sa_gen::tone(57_272.0, 80_000, 1000.0, 0.5, 0.0),
            57_272.0,
            "q",
        );
        let mut other = SonogramView::new(5, sig.samples, sig.info, &ctx);
        other.inherit_display(&d, true);
        assert_eq!(other.display_settings(), d);
        assert_eq!(other.params(), src.params());
        // A short burst: SizeFFT clamped, the hop (stretch) kept as an explicit Shear, the
        // rest kept.
        let mut burst = mk(3000, 3);
        burst.inherit_display(&d, true);
        let b = burst.display_settings();
        assert_eq!((b.fft_size, b.hop, b.hop_ratio), (512, 1024, None));
        assert_eq!(
            DisplaySettings {
                fft_size: d.fft_size,
                hop: d.hop,
                hop_ratio: d.hop_ratio,
                ..b
            },
            d
        );
        assert_eq!(burst.model.layout().params, burst.params());
        // An operation that changes the levels: the automatic level instead of the fixed Top,
        // the Image range and the rest kept.
        let mut det = mk(80_000, 4);
        det.inherit_display(&d, false);
        let e = det.display_settings();
        assert!(e.auto_level && !e.range_auto);
        assert_eq!(
            DisplaySettings {
                auto_level: false,
                ..e
            },
            d
        );
    }

    /// SA's time scale: one FFT column per point, so Size / Shear change the time span.
    #[test]
    fn size_and_shear_set_the_time_span() {
        // 1000 points, hop 1024 at 8 kHz: 128 s; Size/4 of 1024: 32 s; hop 64: 8 s.
        assert_eq!(fit_span(1000.0, 1024, 8000.0), 128.0);
        assert_eq!(fit_span(1000.0, 256, 8000.0), 32.0);
        assert_eq!(fit_span(1000.0, 64, 8000.0), 8.0);
        // Doubling SizeFFT with Shear = Size doubles the span.
        assert_eq!(
            fit_span(800.0, 2048, 48_000.0),
            2.0 * fit_span(800.0, 1024, 48_000.0)
        );
        assert!(fit_span(0.0, 0, 0.0) > 0.0);
        // In the view: a 10 s signal at hop 64 is wider than an 800-point window (6.4 s) and
        // keeps its left edge; at hop 1024 it is shown from the start.
        let mut v = ViewState::new(10.0, 8000.0, (0.0, 4000.0));
        v.set_t0(2.0);
        v.set_time_scale(v.r.t0, fit_span(800.0, 64, 8000.0));
        assert_eq!((v.r.t0, v.r.t1), (2.0, 8.4));
        v.set_time_scale(v.r.t0, fit_span(800.0, 1024, 8000.0));
        assert_eq!((v.r.t0, v.r.t1), (0.0, 102.4));
    }

    /// Automatic levels are results, not edits: their Top and range never make
    /// `settings()` differ (no Undo steps while panning), and applying settings keeps them.
    #[test]
    fn automatic_levels_are_not_settings_edits() {
        let sig = Signal::new(sa_gen::tone(8000.0, 8000, 1000.0, 0.5, 0.0), 8000.0, "t");
        let mut v = SonogramView::new(1, sig.samples, sig.info, &egui::Context::default());
        assert!(v.auto_level && v.range_auto);
        let s0 = v.settings();
        v.map.top_db = 71.5;
        v.map.range_db = 47.0;
        assert_eq!(
            v.settings(),
            s0,
            "automatic Top / range changed the settings"
        );
        v.set_settings(&s0);
        assert_eq!((v.map.top_db, v.map.range_db), (71.5, 47.0));
        // A chosen Image (fixed range) is an edit; so is a manual Top.
        v.range_auto = false;
        let s1 = v.settings();
        assert_eq!(s1.map.range_db, 47.0);
        v.map.range_db = 60.0;
        assert_ne!(v.settings(), s1);
        v.auto_level = false;
        assert_eq!(v.settings().map.top_db, 71.5);
    }

    /// WinF: SA's six windows first (Kaiser 8 / 6 / 4, Hamming, Triangular, None), then ours;
    /// a Kaiser entry is selected only for its exact β, other β show "Kaiser, b=…".
    #[test]
    fn winf_entries_labels_and_selection() {
        let names: Vec<&str> = WINF_ENTRIES.iter().map(|(n, _)| *n).collect();
        assert_eq!(
            &names[..WINF_SA],
            &[
                "Kaiser 8",
                "Kaiser 6",
                "Kaiser 4",
                "Hamming",
                "Triangular",
                "None"
            ]
        );
        assert_eq!(
            &names[WINF_SA..],
            &["Hann", "Blackman", "Blackman-Harris", "Flat-top"]
        );
        // Every window kind is offered.
        for w in WindowKind::ALL {
            assert!(WINF_ENTRIES.iter().any(|(_, e)| e.same_kind(w)), "{w:?}");
        }
        let k = |b: f64| WindowKind::Kaiser { beta: b };
        // The window's own β field is not used: the view's β counts.
        assert_eq!(winf_text(k(8.0), 6.0), "Kaiser 6");
        assert_eq!(winf_text(k(8.0), 8.0), "Kaiser 8");
        assert_eq!(winf_text(k(8.0), 4.0), "Kaiser 4");
        assert_eq!(winf_text(k(8.0), 5.5), "Kaiser, b=5.5");
        assert_eq!(winf_text(WindowKind::Rectangular, 8.0), "None");
        assert_eq!(winf_text(WindowKind::Hann, 8.0), "Hann");
        let selected = |w: WindowKind, beta: f64| -> Vec<&str> {
            WINF_ENTRIES
                .iter()
                .filter(|(_, e)| winf_selected(*e, w, beta))
                .map(|(n, _)| *n)
                .collect()
        };
        assert_eq!(selected(k(6.0), 6.0), vec!["Kaiser 6"]);
        assert!(selected(k(6.0), 7.0).is_empty());
        assert_eq!(selected(WindowKind::Triangular, 6.0), vec!["Triangular"]);
    }

    #[test]
    fn image_combo_label() {
        assert_eq!(image_label(50.0, false), "- 50 db");
        assert_eq!(image_label(61.3, false), "- 61.3 db");
        assert_eq!(image_label(61.3, true), "auto (61 db)");
    }

    #[test]
    fn rs_field_fits_a_signed_value() {
        // U-15: field 24 shows `-1234567890.12` and the longest presets without scrolling
        // in both bars.
        let mut h = crate::ui_kit::harness::Harness::new();
        let mut done = false;
        h.frame(vec![], &mut |ui| {
            let font = FontId::monospace(13.0);
            let compact = rs_field_width(ui, &font, true);
            let normal = rs_field_width(ui, &font, false);
            let mut texts = vec!["-1234567890.12".to_string()];
            // dFreq- of markers at 5 MHz / 0.000001 Hz; Freq Rate just below 100 MHz.
            for (sr, band) in [
                (20e6, Some((0.000_001, 5_000_000.0))),
                (99_999_999.999_999, None),
            ] {
                for (_, v) in rs_presets(sr, band) {
                    texts.extend(v.map(rs_preset_text));
                }
            }
            assert!(texts.iter().any(|t| t == "-4999999.999999"), "{texts:?}");
            assert!(
                texts.iter().any(|t| t.len() == RS_FIELD_CHARS - 1),
                "{texts:?}"
            );
            for t in &texts {
                let text_w = ui
                    .painter()
                    .layout_no_wrap(t.clone(), font.clone(), Color32::WHITE)
                    .size()
                    .x;
                assert!(compact >= text_w + 1.0, "{t}: compact {compact} < {text_w}");
            }
            let widest = ui
                .painter()
                .layout_no_wrap("-99999999.999999".into(), font.clone(), Color32::WHITE)
                .size()
                .x;
            assert!(compact >= widest + 1.0, "compact {compact} < {widest}");
            assert!(normal > compact, "normal {normal} <= compact {compact}");
            // Wider than the old fixed widths (64 / 96 points), which scrolled.
            assert!(compact > 64.0 && normal > 96.0, "{compact} {normal}");
            done = true;
        });
        assert!(done);
    }

    #[test]
    fn rs_presets_from_sr_and_markers() {
        let p = rs_presets(48_000.0, Some((5_666_667.0, 5_000.0)));
        assert_eq!(p[0], ("Freq Rate", Some(48_000.0)));
        assert_eq!(p[1], ("Freq Up", Some(11_333_334.0)));
        assert_eq!(p[2], ("Freq Low", Some(10_000.0)));
        assert_eq!(p[3], ("dFreq+", Some(5_661_667.0)));
        assert_eq!(p[4], ("dFreq-", Some(-5_661_667.0)));
        // Without H markers only Freq Rate is available.
        let p = rs_presets(8000.0, None);
        assert_eq!(p[0].1, Some(8000.0));
        assert!(p[1..].iter().all(|(_, v)| v.is_none()));
        // I/Q: negative markers give positive rates.
        let p = rs_presets(8000.0, Some((-1500.0, -500.0)));
        assert_eq!(p[1].1, Some(1000.0));
        assert_eq!(p[2].1, Some(3000.0));
        assert_eq!(p[3].1, Some(1000.0));
    }
}

/// QA of GitHub issue #4: session compatibility of the level scale (tester's tests).
#[cfg(test)]
mod qa_issue4;
