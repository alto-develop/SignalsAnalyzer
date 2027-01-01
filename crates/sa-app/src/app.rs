//! Main application state and UI.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use eframe::egui::{self, Color32, Id, RichText};
use sa_analysis::ops::TITLE_SEP;
use sa_analysis::{OpKind, Operation};
use sa_core::{DocGraph, DocId, Selection, SignalKind};
use sa_io::{ChannelSelection, RawFormat, SampleType, WavFormat};
use sa_jobs::{JobHandle, JobOutcome};

use crate::audio::{self, Player};
use crate::commands::{self, CmdEnv, Command, Menu};
use crate::harmonics_view::{HarmonicsAction, HarmonicsWin};
use crate::info_overlay::Shared;
use crate::loader::{
    self, DemoKind, JobResult, JobValue, LoadSource, Loaded, OpInput, OpenAs, SaveFormat,
};
use crate::overview::Overview;
use crate::phaseplane_view::{Display, PhasePlaneWin, PpAction, PpMode};
use crate::results::{ResultAction, ResultKind, ResultWin};
use crate::screenshot::{Screenshot, ScreenshotOptions};
use crate::settings::ThemeChoice;
use crate::sonogram_view::{SonogramView, StartupView, ViewAction};
use crate::spectrum_view::{SpectrumAction, SpectrumWin};
use crate::wave_view::{CcfOverlay, WaveMode, WaveView};

#[cfg(test)]
mod d33_tests;
#[cfg(test)]
mod d33t_tests;
#[cfg(test)]
mod e6_tester_tests;
#[cfg(test)]
mod f11_annotation_tests;
// The F-12 tests share the U-7 app harness, which is Unix-only.
#[cfg(all(test, unix))]
mod f12_tester_tests;
#[cfg(all(test, unix))]
mod f12_tests;
#[cfg(test)]
mod g10_tests;
#[cfg(test)]
mod hz_save_tests;
#[cfg(test)]
mod info_default_tests;
#[cfg(test)]
mod isd_e_tester_tests;
#[cfg(test)]
mod k5_tests;
#[cfg(test)]
mod k5t_tests;
#[cfg(test)]
mod lock_tester_tests;
/// Tester's O-44: the OFDM window's real jobs in the busy indicator.
#[cfg(test)]
mod o44t_tester_tests;
#[cfg(test)]
mod pp25_tester_tests;
#[cfg(test)]
mod pp40_tester_tests;
#[cfg(test)]
mod pp40_tests;
#[cfg(test)]
mod pp46t_tester_tests;
#[cfg(test)]
mod pp49_tests;
#[cfg(test)]
mod s10t_tester_tests;
mod session;
#[cfg(test)]
mod status_bar_tests;
#[cfg(test)]
mod t25_tests;
#[cfg(test)]
mod t25t_tests;
mod tours;
#[cfg(test)]
mod u10_tester_tests;
#[cfg(test)]
mod u10_tests;
#[cfg(test)]
mod u11_tester_tests;
#[cfg(test)]
mod u11_tests;
#[cfg(test)]
mod u12_tester_tests;
#[cfg(test)]
mod u12_tests;
#[cfg(test)]
mod u13_tester_tests;
#[cfg(test)]
mod u13_tests;
#[cfg(test)]
mod u14_tester_tests;
#[cfg(test)]
mod u14_tests;
#[cfg(test)]
mod u15_u16_tester_tests;
#[cfg(test)]
mod u17_tester_tests;
#[cfg(test)]
mod u17_tests;
#[cfg(all(test, unix))]
mod u18_tester_tests;
#[cfg(all(test, unix))]
mod u18_tests;
#[cfg(test)]
mod u19_tester_tests;
#[cfg(test)]
mod u19_tests;
#[cfg(test)]
mod u21_tester_tests;
#[cfg(test)]
mod u21_tests;
#[cfg(test)]
mod u22_tester_tests;
#[cfg(test)]
mod u22_tests;
#[cfg(test)]
mod u23_tester_tests;
#[cfg(test)]
mod u23_tests;
#[cfg(test)]
mod u25_tester_tests;
#[cfg(test)]
mod u25_tests;
#[cfg(test)]
mod u27_tester_tests;
#[cfg(test)]
mod u27_tests;
#[cfg(test)]
mod u28_u30_tester_tests;
#[cfg(test)]
mod u30_tests;
#[cfg(test)]
mod u31_tests;
#[cfg(test)]
mod u31_u32t_tester_tests;
#[cfg(test)]
mod u32_tests;
#[cfg(test)]
mod u34_option_tests;
#[cfg(test)]
mod u34o_tester_tests;
#[cfg(test)]
mod u34t_tester_tests;
#[cfg(test)]
mod u35_tests;
#[cfg(test)]
mod u35t_tester_tests;
#[cfg(test)]
mod u36_tests;
#[cfg(test)]
mod u38_tests;
#[cfg(test)]
mod u38t_tester_tests;
#[cfg(all(test, unix))]
mod u39_tests;
/// Tester's U-39 tests: numeric controls in real windows (drag option, wheel, keys).
#[cfg(test)]
mod u39t_tester_tests;
/// U-40: the explorer's list order is taken from and written back to the settings.
#[cfg(test)]
mod u40_tests;
/// Tester's U-40 tests: sorting the Open file list in the app (clicks, settings, start-up).
#[cfg(test)]
mod u40t_tester_tests;

// Tests: the settings the next app on this thread starts with (as if read from settings.json,
// which tests never read nor write).
#[cfg(test)]
thread_local! {
    pub(crate) static TEST_START_SETTINGS: std::cell::RefCell<Option<crate::settings::Settings>> =
        const { std::cell::RefCell::new(None) };
}

/// The settings of a run that does not read settings.json (screenshots, tests): the defaults,
/// or in tests the ones set in [`TEST_START_SETTINGS`].
fn start_settings_without_file() -> crate::settings::Settings {
    #[cfg(test)]
    if let Some(s) = TEST_START_SETTINGS.with(|t| t.borrow_mut().take()) {
        return s;
    }
    crate::settings::Settings::default()
}
#[cfg(all(test, unix))]
mod u7_tests;
#[cfg(test)]
mod u8_tester_tests;
#[cfg(test)]
mod u8_tests;
#[cfg(test)]
mod v14_palette_tester_tests;
#[cfg(test)]
mod v14_stage2_tester_tests;
#[cfg(test)]
mod v14_tester_tests;
#[cfg(test)]
mod v14_tests;
#[cfg(test)]
mod v15_tester_tests;
#[cfg(test)]
mod v16_tests;
#[cfg(test)]
mod v16t_tests;
#[cfg(test)]
mod v17_v18_tester_tests;
#[cfg(test)]
mod w10_tester_tests;

/// A window to open on the target document in screenshot mode (`--open`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupOpen {
    /// Spectrum window of the selection.
    Spectrum,
    /// WaveForm window.
    Wave,
    /// ACF of the selection (opens the ACF window).
    Acf,
    /// CCF of the V fragment over the WaveForm.
    Ccf,
    /// PhasePlane window of the V × H selection.
    PhasePlane,
    /// Harmonics (X^N) window of the V × H selection.
    Harmonics,
    /// WaveForm with the "Sum" histogram and Count freqs (`--demod lo=… hi=…`).
    WaveHist,
    /// AOF window of the V × H selection.
    Aof,
    /// FSK-2 demodulator of the document.
    Fsk2,
    /// MFSK demodulator of the document.
    Mfsk,
    /// VMW raster of the document.
    Vmw,
    /// Bit viewer of the MFSK demodulator's bits.
    Bits,
    /// OFDM window of the V × H selection (`--demod tab=… auto=…`).
    Ofdm,
    /// Multitone grid window of the V × H selection (T-25).
    Multitone,
}

/// A measurement to run on the target document in screenshot mode (`--measure`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupMeasure {
    /// Measurement of Freq.
    Freq,
    /// ADP.
    Adp,
    /// Tools ▸ Classify (K-5).
    Classify,
}

/// Command-line options of the app.
#[derive(Debug, Default)]
pub struct StartupOptions {
    /// Files to open.
    pub files: Vec<PathBuf>,
    /// Screenshot mode.
    pub screenshot: Option<ScreenshotOptions>,
    /// Initial sonogram settings for every opened document.
    pub view: StartupView,
    /// Load stereo files from the command line as I/Q without asking.
    pub iq: bool,
    /// Apply this operation to the first opened document (screenshot mode).
    pub op: Option<Operation>,
    /// Windows to open on the target document (the `op` result, or the first document).
    pub open: Vec<StartupOpen>,
    /// Measurements to run on the target document.
    pub measure: Vec<StartupMeasure>,
    /// V markers (seconds) to place on the `op` result (screenshot mode).
    pub derived_time: Option<(f64, f64)>,
    /// H markers (Hz) to place on the `op` result (screenshot mode).
    pub derived_freq: Option<(f64, f64)>,
    /// PhasePlane settings `KEY=VALUE` for `--open phaseplane` (screenshot mode).
    pub demod: Vec<(String, String)>,
    /// `--raw FORMAT`: open the command-line files as headerless data of this sample type
    /// (and I/Q flag), without the "Open As Data" dialog.
    pub raw: Option<(SampleType, bool)>,
    /// `--sr N`: sample rate of command-line RAW files (overrides file-name hints).
    pub raw_sr: Option<f64>,
    /// Screenshot mode: open the popup menu of the target window (`--show popup`).
    pub show_popup: bool,
    /// Screenshot mode: open the R/S preset list of the target window (`--show presets`).
    pub show_presets: bool,
    /// `--show open`: open the Open file explorer with the first file selected (and its
    /// preview) instead of loading the files.
    pub show_open: bool,
    /// `--data-start BYTES`: SA's Data start of command-line files read as data.
    pub data_start: Option<u64>,
    /// `--prescale X`: SA's pre-scaler of command-line files read as data.
    pub prescale: Option<f32>,
    /// Show the Signal Generator dialog (`--show generator`).
    pub show_generator: bool,
    /// Open a generated signal (`--generate "<sa gen args>"`).
    pub generate: Option<sa_gen::GenSpec>,
    /// Show Help ▸ Keyboard Shortcuts (`--show shortcuts`).
    pub show_shortcuts: bool,
    /// Open this menu (or Tools submenu) of the menu bar (`--show menu-file`, `menu-tools-sonogram` …).
    pub show_menu: Option<Menu>,
    /// Screenshot mode: keep Options ▸ Default palette open (`--show menu-options-palette`,
    /// U-35).
    pub show_palette_menu: bool,
    /// Screenshot mode: also export the topmost window's content to this PNG / PDF
    /// (`--export-window`), through the same path as File ▸ Export image….
    pub export_window: Option<PathBuf>,
    /// Open a saved session (`--session FILE`, E-5).
    pub session: Option<PathBuf>,
    /// Show the History panel (`--show history`).
    pub show_history: bool,
    /// Screenshot mode: show the busy indicator (U-38) with sample jobs and a finish notice
    /// on a fixed clock (`--show busy`).
    pub show_busy: bool,
    /// Show the Signal info window (`--show info`); with `--show metadata` also its
    /// Metadata section expanded.
    pub show_info: bool,
    /// Options ▸ Info by default on for this run, not remembered (`--show info-overlay`).
    pub info_overlay: bool,
    pub show_metadata: bool,
    /// Show Help ▸ User Guide at this section (`--show help`, `--help-section SLUG`; empty:
    /// the start).
    pub show_help: Option<String>,
    /// Start this tour (`--tour NAME`) and do its steps before step `.1` (0-based,
    /// `--tour-step N`) for the user ("Do it for me").
    pub tour: Option<(crate::tour::TourId, usize)>,
    /// Screenshot mode: arrange the windows with this Windows command once the documents are
    /// open (`--layout cascade|tile|tile-h|tile-v|minimize`).
    pub layout: Option<Command>,
    /// Screenshot mode: new windows open cascaded instead of maximized (`--new-windows`).
    pub new_windows_cascaded: bool,
    /// Light or dark theme for this run instead of Options ▸ Theme (`--theme`, U-12; the
    /// remembered choice is not changed).
    pub theme: Option<egui::Theme>,
    /// Options ▸ Bright icons on for this run (`--bright-icons`, not remembered).
    pub bright_icons: bool,
    /// Hide SigMF annotations for this run (`--no-annotations`, not remembered).
    pub no_annotations: bool,
    /// Options ▸ Cursor marks for this run instead of the remembered choice
    /// (`--cursor-marks normal|large`, U-34; not remembered).
    pub cursor_marks: Option<crate::marker_tri::MarkSize>,
    /// Options ▸ Default palette ▸ Sonogram for this run instead of the remembered choice
    /// (`--palette`, U-35; not remembered).
    pub sonogram_palette: Option<sa_render::Palette>,
    /// Options ▸ Default palette ▸ VMW for this run (`--vmw-palette`, U-35; `Some(None)`:
    /// Auto (SA); not remembered).
    pub vmw_palette: Option<Option<sa_render::Palette>>,
}

/// Rate mismatches of one playback request before giving up (the request is prepared again
/// after each of the first `MAX_PLAY_RETRIES − 1`).
const MAX_PLAY_RETRIES: u32 = 3;

/// A running background job with a label for the status bar.
struct PendingJob {
    label: String,
    handle: JobHandle<JobValue>,
    /// Playback preparation (cancelled by any other action).
    audio: bool,
    /// Spectrum job of this Spectrum window.
    spectrum: Option<(u64, u64)>,
    /// Window to open on the document this job loads (OFDM: Resample / Shift from an OFDM
    /// window; FSK dem: its phase-detector button); dropped with the job when it fails or is
    /// cancelled.
    follow: Option<Follow>,
    /// Job of a PhasePlane / Harmonics window.
    win: Option<(u64, WinJob)>,
}

/// Kind of a PhasePlane / Harmonics window job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WinJob {
    Demod,
    PpSpectrum,
    PpPreview,
    PpQuality,
    Isd,
    Harmonics,
    HarmLine,
}

/// Per-document view state (not part of the document model).
struct DocView {
    overview: Overview,
    details: Vec<(String, String)>,
    sono: SonogramView,
    open: bool,
    /// Index used to cascade new windows.
    order: usize,
    /// What the document window shows.
    body: OpenAs,
    /// WaveForm view: the body for `OpenAs::Wave` / `Lag`, otherwise the separate WF window.
    wave: Option<WaveView>,
    /// The separate WF window is open (sonogram documents).
    wave_open: bool,
}

/// State of the stereo / multi-channel question (F-4).
struct ChannelPrompt {
    path: PathBuf,
    format: WavFormat,
    channel: u16,
    /// Options of the open (Segment… of the explorer), for the load after the answer.
    opts: loader::LoadOptions,
}

/// Hz with at most 2 decimals, trailing zeros trimmed (Save As "Real" settings).
fn fmt_rate(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// State of the Save As dialog (E-1, C-1).
struct SaveDialog {
    doc: DocId,
    format: SaveFormat,
    /// I/Q documents only: the "Real" output (E-6) and its settings; `None` for a real
    /// document.
    real: Option<RealSaveState>,
}

/// The Save As "Real" output of an I/Q document (E-6).
struct RealSaveState {
    /// "Real" chosen (else "I/Q (stereo / interleaved)", the default).
    on: bool,
    /// Carrier of the real source along the chain of operations, if known.
    centre: Option<f64>,
    /// The settings, made (with the occupied band measured) when Real is first chosen.
    settings: Option<RealSettings>,
}

/// Settings of the Save As "Real" output (E-6).
struct RealSettings {
    /// Shift (Hz) and output rate; `scale` is built from `keep` / `peak_db` at Save.
    params: sa_analysis::real_save::RealSaveParams,
    /// Keep the level (else normalize the peak to `peak_db`).
    keep: bool,
    /// Target of the peak normalization, dBFS.
    peak_db: f64,
    /// The defaults (with the measured occupied band) the dialog started from.
    defaults: sa_analysis::real_save::RealDefaults,
}

impl RealSettings {
    fn params(&self) -> sa_analysis::real_save::RealSaveParams {
        use sa_analysis::real_save::RealScale;
        sa_analysis::real_save::RealSaveParams {
            scale: if self.keep {
                RealScale::Keep
            } else {
                RealScale::Peak(self.peak_db)
            },
            ..self.params
        }
    }
}

/// The Signals Analyzer application.
pub struct SaApp {
    graph: DocGraph,
    views: HashMap<DocId, DocView>,
    active: Option<DocId>,
    jobs: Vec<PendingJob>,
    channel_prompt: Option<ChannelPrompt>,
    /// Segment dialogs of large files (U-7), the front one shown; several files opened at
    /// once wait in turn.
    segment_dialogs: std::collections::VecDeque<crate::segment_dialog::SegmentDialog>,
    /// SA's Open file explorer (F-1, F-3).
    explorer: crate::explorer::Explorer,
    errors: Vec<String>,
    show_about: bool,
    ctx: egui::Context,
    render_state: Option<egui_wgpu::RenderState>,
    /// Area available for document windows (central panel), from the last frame.
    doc_area: egui::Rect,
    opened: usize,
    screenshot: Option<Screenshot>,
    startup_view: StartupView,
    /// Stereo files are loaded as I/Q without asking (`--iq`).
    auto_iq: bool,
    save_dialog: Option<SaveDialog>,
    show_history: bool,
    /// Window to bring to the front in the next frame.
    focus: Option<DocId>,
    /// Documents made by WF functions (from a WF window): the chain `<==` walks back.
    wf_made: std::collections::HashSet<DocId>,
    /// Playing document and its stream (T-2).
    player: Option<(DocId, Player)>,
    /// Operation to apply to the first opened document (screenshot mode).
    startup_op: Option<Operation>,
    /// Last informational message for the status bar (e.g. "Saved …").
    status_msg: Option<String>,
    /// Playback request counter: results of older requests are dropped.
    audio_gen: u64,
    /// Document and selection being played (or prepared); a selection change stops it.
    play_req: Option<(DocId, Selection)>,
    /// Consecutive "the device changed its sample rate" restarts of the current request.
    play_retries: u32,
    /// Annotations of the documents that have any (F-11), by document.
    annotations: HashMap<DocId, std::sync::Arc<sa_core::AnnotationSet>>,
    /// Spectrum windows (SP-1).
    spectra: Vec<SpectrumWin>,
    /// Measurement / ADP result windows (C-3, B-2).
    results: Vec<ResultWin>,
    /// Id source of the auxiliary windows.
    next_win: u64,
    /// Windows to bring to the front after the document focus of this frame.
    raise: Vec<Id>,
    /// Screenshot mode: windows / measurements for the target document.
    startup_open: Vec<StartupOpen>,
    startup_measure: Vec<StartupMeasure>,
    startup_target_pending: bool,
    derived_time: Option<(f64, f64)>,
    derived_freq: Option<(f64, f64)>,
    /// PhasePlane windows (P-1, P-2).
    phaseplanes: Vec<PhasePlaneWin>,
    /// Harmonics windows (H-1…H-3).
    harmonics: Vec<HarmonicsWin>,
    /// Screenshot mode: PhasePlane settings.
    startup_demod: Vec<(String, String)>,
    /// Screenshot mode: open the bit viewer once the demodulator has bits.
    startup_bits: bool,
    /// AOF windows (A-1…A-4).
    aofs: Vec<crate::aof_view::AofWin>,
    /// Multitone grid windows (T-25).
    multitones: Vec<crate::multitone_view::MultitoneWin>,
    /// FSK-2 / MFSK demodulator windows (D-1…D-14).
    fsks: Vec<crate::fsk_view::FskWin>,
    /// Bit viewers (D-30).
    bitwins: Vec<crate::bits_view::BitWin>,
    /// OFDM windows (O-1…O-36).
    ofdms: Vec<crate::ofdm_view::OfdmWin>,
    /// Files given on the command line (`--raw` / `--sr` apply to them only).
    cli_files: Vec<PathBuf>,
    cli_raw: Option<(SampleType, bool)>,
    cli_raw_sr: Option<f64>,
    cli_data_start: Option<u64>,
    cli_prescale: Option<f32>,
    /// Maximize / restore / tile / cascade of the inner windows.
    mdi: crate::mdi::Mdi,
    /// Session-wide last measurements Br and Sc (Info overlay, UI-1).
    shared: Shared,
    /// Options › Info by default (off by default; remembered in settings.json, not changed
    /// by opening a session, whose windows restore their own Info state): the Info overlay
    /// of new sonogram, Harmonics and WF windows.
    info_default: bool,
    /// The Correction of BR dialog (C-4).
    correct_br: Option<CorrectBrDialog>,
    /// Help › Markers and mouse.
    show_mouse_help: bool,
    /// Tools › Signal info.
    show_signal_info: bool,
    /// The Metadata section of Signal info starts expanded (`--show metadata`).
    metadata_open: bool,
    /// Screenshot mode with `--show info` / `metadata`: Signal info stays above the
    /// (maximized) document windows.
    info_on_top: bool,
    /// Window under the pointer in the last frame (status bar), else the topmost module
    /// window (Spectrum, Harmonics, PhasePlane, AOF, FSK dem, Bits of a demodulator, OFDM),
    /// if it is above the document windows. A module window stands for its document.
    hovered: Option<StatusTarget>,
    top_win: Option<StatusTarget>,
    /// Screenshot mode: popup menu / R-S preset list of the target window.
    startup_popup: bool,
    startup_presets: bool,
    /// Screenshot mode `--open acf`: the ACF result's WaveForm (lag) opens over its sonogram
    /// (U-30), so the shot shows the ACF window as before.
    startup_acf_wave: bool,
    /// File › Generate signal… (GEN-1, GEN-2).
    generator: crate::gen_dialog::GenDialog,
    /// Help › Keyboard Shortcuts (X-2).
    show_shortcuts: bool,
    /// Screenshot mode: the menu to open, and the ids of the menu buttons.
    startup_menu: Option<Menu>,
    /// Screenshot mode: keep Options ▸ Default palette open (U-35).
    startup_palette_menu: bool,
    menu_ids: HashMap<&'static str, Id>,
    /// File › Export image… / title-bar popup (E-4).
    image_export: crate::export::ImageExport,
    /// Screenshot mode: export the topmost window here.
    startup_export: Option<PathBuf>,
    /// Undo / Redo, closed documents and the recipes of all documents (X-3, E-5).
    history: crate::history::History,
    /// The missing-source dialog of Open Session… (E-5).
    session_prompt: Option<session::SourcePrompt>,
    /// Open Session… asks before it replaces the current windows: the chosen file.
    confirm_open: Option<PathBuf>,
    /// An Open Recent entry whose file is gone (U-31): the question to remove it.
    recent_missing: Option<PathBuf>,
    /// Bit viewers of a restored session waiting for their FSK window's bits.
    pending_bits: Vec<(
        u64,
        crate::bits_view::BitsState,
        Option<sa_session::Placement>,
    )>,
    /// Last session file saved or opened (default name of Save Session…).
    session_path: Option<PathBuf>,
    /// Help ▸ User Guide (X-1).
    help: crate::help::HelpWindow,
    /// The running tour (Help ▸ Tours, X-1).
    tour: Option<crate::tour::TourState>,
    /// Measurements of Freq finished in Harmonics windows (a tour step waits for a new one).
    harm_measures: u64,
    /// Palette entries of the opened files (G-10).
    colors: crate::mdi::FileColors,
    /// Options ▸ Colour windows by file (G-10).
    file_colors_on: bool,
    /// What the window colours were last computed for (`update_tints`).
    tint_sig: Option<u64>,
    /// Options are remembered between runs (not in screenshot mode and tests).
    persist_settings: bool,
    /// Busy indicator (U-38): the followed jobs and the finish notices.
    busy: crate::busy::BusyTracker,
    /// Clock of the busy indicator (fixed in tests and `--show busy`).
    busy_clock: crate::busy::Clock,
    /// Finish alerts raised (chime + attention request, at most one per frame; with Options
    /// ▸ Sound when a long job finishes on) — counted also where nothing is played (tests,
    /// screenshot mode).
    busy_alerts: u32,
    /// Jobs stopped by the user (the panel's or the status bar's Stop, the lower toolbar's
    /// stop): only these leave a "Cancelled" notice (U-38); jobs the program cancels itself
    /// (superseded requests, closed windows) end silently.
    busy_user_stops: std::collections::HashSet<u64>,
    /// The remembered options as last loaded / chosen in the Options menu (command-line
    /// overrides such as `--new-windows` are not written back).
    settings: crate::settings::Settings,
    /// Screenshot mode: arrange the windows once the documents are open (`--layout`).
    startup_layout: Option<Command>,
    /// Frames to wait after that arrangement (its placements take two frames).
    layout_wait: u8,
}

/// A row of the History panel.
struct HistNode {
    id: DocId,
    parent: Option<DocId>,
    title: String,
    op: sa_core::OpRecord,
    summary: String,
    live: bool,
    replayable: bool,
}

/// What a click in the History panel asks for.
enum HistAct {
    Focus(DocId),
    Close(Vec<DocId>, String),
    Reopen(Vec<DocId>),
}

/// The window the main status bar describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusTarget {
    Doc(DocId),
    Harmonics(u64),
}

/// State of the Correction of BR dialog (SA help item10_10).
struct CorrectBrDialog {
    doc: DocId,
    existent: String,
    required: String,
}

/// Label prefix of the Signal Generator jobs.
const GENERATING: &str = "Generating";

/// Tooltip of Tools ▸ Classify (K-5).
const CLASSIFY_TIP: &str = "Most probable signal class with its confidence, the ranked \
     alternatives with their evidence and the measured parameters (bandwidth, Br, carrier or \
     tones, n-Ary, OFDM, PRF) of the V × H selection; without markers the band of the \
     strongest signal and its most active stretch (≤ 30 s) are chosen. Runs in the background";

/// Largest relative change of Correction of BR ("Max delta change: +/- 30%").
const CORRECT_BR_MAX_DELTA: f64 = 0.3;

/// An OFDM window to open on a derived document once it is loaded (O-23: Resample to Fd and
/// repeat; ADP: shift to the optimal position).
#[derive(Debug, Clone)]
struct OfdmFollow {
    sel: Selection,
    br_before: f64,
    tab: crate::ofdm_view::Tab,
    /// K assumed by the repeated ADP (a Magic K row of List of K).
    assume_k: Option<(u64, u64)>,
}

/// A window to open on the document a job loads.
#[derive(Debug, Clone)]
enum Follow {
    Ofdm(OfdmFollow),
    /// FSK dem with these levels and BR; `replace`: the FSK window that asked for it (closed
    /// once the new one opens).
    Fsk {
        levels: u32,
        br: f64,
        replace: u64,
    },
}

impl SaApp {
    pub fn new(cc: &eframe::CreationContext<'_>, opts: StartupOptions) -> Self {
        Self::with_context(cc.egui_ctx.clone(), cc.wgpu_render_state.clone(), opts)
    }

    /// The app on an egui context (`render_state` is `None` without a GPU: headless tests).
    fn with_context(
        egui_ctx: egui::Context,
        render_state: Option<egui_wgpu::RenderState>,
        opts: StartupOptions,
    ) -> Self {
        if let Some(rs) = &render_state {
            sa_render::gpu::SonogramRenderer::install(rs);
        }
        let extra = opts.open.iter().filter(|o| **o == StartupOpen::Acf).count();
        // Physical memory for the "Load full file" warning (U-18), read off the UI thread.
        crate::segment_dialog::warm_physical_memory();
        let mut app = SaApp {
            graph: DocGraph::new(),
            views: HashMap::new(),
            active: None,
            jobs: Vec::new(),
            channel_prompt: None,
            segment_dialogs: Default::default(),
            explorer: crate::explorer::Explorer::new(opts.screenshot.is_none()),
            errors: Vec::new(),
            show_about: false,
            ctx: egui_ctx.clone(),
            render_state,
            doc_area: egui_ctx.content_rect(),
            opened: 0,
            screenshot: opts.screenshot.map(|o| {
                let docs = if opts.show_open {
                    0
                } else {
                    opts.files.len()
                        + usize::from(opts.op.is_some())
                        + usize::from(opts.generate.is_some())
                        + usize::from(opts.session.is_some())
                        + extra
                };
                Screenshot::new(o, docs)
            }),
            startup_view: opts.view,
            auto_iq: opts.iq,
            save_dialog: None,
            show_history: opts.show_history,
            focus: None,
            wf_made: Default::default(),
            player: None,
            startup_op: opts.op,
            status_msg: None,
            audio_gen: 0,
            play_req: None,
            play_retries: 0,
            annotations: HashMap::new(),
            spectra: Vec::new(),
            results: Vec::new(),
            next_win: 1,
            raise: Vec::new(),
            startup_target_pending: !opts.open.is_empty() || !opts.measure.is_empty(),
            startup_open: opts.open,
            startup_measure: opts.measure,
            derived_time: opts.derived_time,
            derived_freq: opts.derived_freq,
            phaseplanes: Vec::new(),
            harmonics: Vec::new(),
            startup_demod: opts.demod,
            startup_bits: false,
            aofs: Vec::new(),
            multitones: Vec::new(),
            fsks: Vec::new(),
            bitwins: Vec::new(),
            ofdms: Vec::new(),
            cli_files: opts.files.clone(),
            cli_raw: opts.raw,
            cli_raw_sr: opts.raw_sr,
            cli_data_start: opts.data_start,
            cli_prescale: opts.prescale,
            mdi: crate::mdi::Mdi::new_maximized(),
            shared: Shared::default(),
            info_default: false,
            correct_br: None,
            show_mouse_help: false,
            show_signal_info: opts.show_info || opts.show_metadata,
            metadata_open: opts.show_metadata,
            info_on_top: opts.show_info || opts.show_metadata,
            hovered: None,
            top_win: None,
            startup_popup: opts.show_popup,
            startup_presets: opts.show_presets,
            startup_acf_wave: false,
            generator: {
                // `--generate` also preselects the dialog (screenshots of its settings).
                let mut g = opts
                    .generate
                    .clone()
                    .map(crate::gen_dialog::GenDialog::new)
                    .unwrap_or_default();
                g.open = opts.show_generator;
                g
            },
            show_shortcuts: opts.show_shortcuts,
            startup_menu: opts.show_menu,
            startup_palette_menu: opts.show_palette_menu,
            menu_ids: HashMap::new(),
            image_export: Default::default(),
            startup_export: opts.export_window,
            history: Default::default(),
            session_prompt: None,
            confirm_open: None,
            recent_missing: None,
            pending_bits: Vec::new(),
            session_path: None,
            help: Default::default(),
            tour: None,
            harm_measures: 0,
            colors: Default::default(),
            file_colors_on: true,
            tint_sig: None,
            persist_settings: false,
            busy: Default::default(),
            busy_clock: crate::busy::Clock::Real(std::time::Instant::now()),
            busy_alerts: 0,
            busy_user_stops: Default::default(),
            settings: Default::default(),
            startup_layout: opts.layout,
            layout_wait: 0,
        };
        // Options ▸ New windows / Colour windows by file (G-10), remembered between runs.
        app.persist_settings = app.screenshot.is_none() && !cfg!(test);
        let settings = if app.persist_settings {
            crate::settings::Settings::load()
        } else {
            start_settings_without_file()
        };
        app.mdi.open_maximized = settings.new_windows_maximized && !opts.new_windows_cascaded;
        app.file_colors_on = settings.file_colors;
        // Options ▸ Theme / Bright icons (U-12); `--theme` / `--bright-icons` win for this run
        // without being written back.
        app.ctx.set_theme(match opts.theme {
            Some(t) => egui::ThemePreference::from(t),
            None => settings.theme.preference(),
        });
        crate::ui_kit::set_bright_icons(&app.ctx, settings.bright_icons || opts.bright_icons);
        // Options ▸ Markers stay on screen when scrolling (U-13).
        crate::plot_util::set_markers_on_screen(&app.ctx, settings.markers_on_screen);
        // Options ▸ Show scales (U-21).
        crate::scales::set_show_scales(&app.ctx, settings.show_scales);
        // Options ▸ Show annotations (F-11); `--no-annotations` hides them for this run.
        crate::annotations_view::set_show_annotations(
            &app.ctx,
            settings.show_annotations && !opts.no_annotations,
        );
        // Options ▸ Cursor marks (U-34); `--cursor-marks` wins for this run.
        crate::marker_tri::set_mark_size(opts.cursor_marks.unwrap_or(settings.cursor_marks));
        // Options ▸ Default palette (U-35); `--palette` / `--vmw-palette` win for this run.
        crate::palette_defaults::set_sonogram(
            opts.sonogram_palette.unwrap_or(settings.sonogram_palette),
        );
        crate::palette_defaults::set_vmw(opts.vmw_palette.unwrap_or(settings.vmw_palette));
        // Options ▸ Info by default; `--show info-overlay` turns it on for this run only.
        app.info_default = settings.info_default || opts.info_overlay;
        // Help ▸ Show tooltips (U-36; off by default, GitHub #37).
        crate::tooltips::set_show_tooltips(&app.ctx, settings.show_tooltips);
        // Options ▸ Drag to change values (U-39; on by default, GitHub #47).
        crate::ui_kit::set_drag_values(&app.ctx, settings.drag_values);
        // The order of the Open file list (U-40, GitHub #48).
        app.explorer.sort = settings.explorer_sort;
        app.settings = settings;
        // The last used filter rows of the WF window and the FSK dem (U-32).
        app.apply_remembered_filters();
        if let Some(s) = &opts.show_help {
            app.help.open_at(s);
        }
        if let Some((t, step)) = opts.tour {
            app.start_tour(t);
            if let Some(tour) = &mut app.tour {
                tour.run_to = (step > 0).then_some(step);
            }
        }
        // Screenshot of the busy indicator (U-38): sample jobs on a fixed clock.
        if opts.show_busy {
            app.busy_clock = crate::busy::Clock::Fixed(100.0);
            app.busy.demo(100.0);
            app.settings.busy.indicator = true;
        }
        // ⌘+ / ⌘- / ⌘0 are the sonogram zoom commands (SA functions 1–3), not egui's UI zoom.
        app.ctx.options_mut(|o| o.zoom_with_keyboard = false);
        if let Some(s) = &app.screenshot {
            s.start_watchdog(&app.ctx);
        }
        app.explorer.ignore_pointer = app.screenshot.is_some();
        if opts.show_open {
            // Screenshot of the explorer: the first file selected, nothing loaded. Command-line
            // RAW options switch Use options on.
            if let Some(p) = opts.files.first() {
                let fmt = if app.cli_has_data_options() {
                    app.cli_data_format(p)
                } else {
                    None
                };
                app.explorer.show_file(p, fmt);
            } else {
                app.explorer.show();
            }
            return app;
        }
        // Files given on the command line are opened like dropped files.
        for p in opts.files {
            app.open_wav(p);
        }
        if let Some(spec) = opts.generate {
            app.start_generate(spec, loader::GenTarget::Open);
        }
        if let Some(p) = opts.session {
            app.open_session(p);
        }
        app
    }

    fn file_name(path: &Path) -> String {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string())
    }

    /// `true` if command-line options force the command-line files (WAV too) to be read as
    /// data: `--raw`, `--data-start`, `--prescale`. `--sr` alone only applies to RAW files.
    fn cli_forces_data(&self) -> bool {
        self.cli_raw.is_some() || self.cli_data_start.is_some() || self.cli_prescale.is_some()
    }

    /// `true` if command-line data options are given (RAW files then open without the
    /// explorer; `--show open` switches Use options on).
    fn cli_has_data_options(&self) -> bool {
        self.cli_forces_data() || self.cli_raw_sr.is_some()
    }

    /// Data format of a command-line file for `--show open`: header / guess with the
    /// command-line options; `None` if it cannot be read as data.
    fn cli_data_format(&self, path: &Path) -> Option<RawFormat> {
        let (format, wav) = sa_io::forced_data_format(path).ok()?;
        self.apply_cli_format(&format, wav).ok()
    }

    /// Apply `--raw` / `--iq` / `--sr` / `--data-start` / `--prescale` to `format` through SA's
    /// Use options model (a stereo WAV stays two channels).
    fn apply_cli_format(&self, format: &RawFormat, wav: bool) -> sa_io::Result<RawFormat> {
        sa_io::DataOverrides {
            sample_type: self.cli_raw,
            iq: self.auto_iq,
            sample_rate: self.cli_raw_sr,
            data_start: self.cli_data_start,
            prescale: self.cli_prescale,
            ..Default::default()
        }
        .apply(format, wav)
    }

    /// Start opening a file: parse the WAV header in the background first; data files (raw
    /// extension, or forced by command-line RAW options) go to the Open file explorer with
    /// Use options (F-3, F-9); a file that is not a sound file goes there with "Please set /
    /// use options." (F-12) unless command-line data options are given.
    fn open_wav(&mut self, path: PathBuf) {
        self.open_wav_with(path, loader::LoadOptions::default());
    }

    /// [`SaApp::open_wav`] with options (Segment… of the explorer) that go with this open
    /// only: through the header probe and the channel question to the load.
    fn open_wav_with(&mut self, path: PathBuf, opts: loader::LoadOptions) {
        let label = format!("Reading header of {}", Self::file_name(&path));
        let force_raw = self.cli_forces_data() && self.cli_files.contains(&path);
        let handle = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::probe(path, force_raw, opts, ctx)
        });
        self.jobs.push(PendingJob {
            label,
            handle,
            audio: false,
            spectrum: None,
            win: None,
            follow: None,
        });
    }

    /// Load a file: whole, or the segment dialog first for a large file (U-7).
    fn start_load(&mut self, path: PathBuf, source: LoadSource) {
        self.start_load_with(path, source, loader::LoadOptions::default());
    }

    /// Load a file with options (Segment… of the explorer, a chosen segment).
    fn start_load_with(&mut self, path: PathBuf, source: LoadSource, opts: loader::LoadOptions) {
        let label = format!("Loading {}", Self::file_name(&path));
        let handle = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::load_with(path, source, opts, ctx)
        });
        self.jobs.push(PendingJob {
            label,
            handle,
            audio: false,
            spectrum: None,
            win: None,
            follow: None,
        });
    }

    /// Level band of document `id` along its chain of operations (an up-sampled record and
    /// its children; a re-opened file: the band saved with it). `sa_analysis::levels`.
    fn level_band_of(&self, id: DocId) -> Option<(f64, f64)> {
        let mut chain = Vec::new();
        let mut p = Some(id);
        while let Some(node) = p.and_then(|id| self.graph.get(id)) {
            chain.push(&node.op);
            p = node.parent;
        }
        sa_analysis::levels::level_band_chain(chain.into_iter().rev())
    }

    fn add_document(&mut self, l: Loaded) {
        let Loaded {
            signal,
            overview,
            op,
            title,
            details,
            parent,
            params,
            open_as,
            recipe,
            source,
            reuse_id,
            annotations,
        } = l;
        // A file the user opened (not a session restore, Redo or Reopen): Open Recent (U-31).
        if reuse_id.is_none()
            && let Some(s) = &source
        {
            self.note_recent(&s.path);
        }
        let samples = signal.samples.clone();
        let info = signal.info.clone();
        // U-1: the DC offset removed by this document's operation (or its open), for Info.
        let dc = sa_analysis::ops::removed_dc(&op);
        let op_name = op.name.clone();
        // The level band follows the chain of operations (a Copy of an up-sampled record
        // keeps the original band).
        let level_band = sa_analysis::levels::level_band_inherited(
            &op,
            parent.and_then(|p| self.level_band_of(p)),
        );
        // An operation result whose parent vanished (CloseAllWindows / a new session while it
        // ran) is stale: dropped.
        if reuse_id.is_none()
            && let Some(p) = parent
            && !self.graph.contains(p)
            && !self.history.closed.contains_key(&p)
        {
            return;
        }
        // F-11: the annotations of the file; a result of an operation keeps those of its
        // parent when the operation keeps the time and frequency scales (see
        // `sa_analysis::annotations`), a Redo / Reopen its own.
        let mut details = details;
        let annotations = annotations
            .or_else(|| reuse_id.and_then(|id| self.annotations.get(&id).cloned()))
            .or_else(|| {
                let p = parent?;
                let set = self.annotations.get(&p)?;
                let sr = self.graph.get(p)?.signal.info.sample_rate;
                match sa_analysis::annotations::derive_for_op(set, &op, sr, info.duration_secs()) {
                    Some(d) if d.is_empty() => {
                        push_note(
                            &mut details,
                            "annotations: none of them lies inside this fragment".to_string(),
                        );
                        None
                    }
                    Some(d) => Some(std::sync::Arc::new(d)),
                    // The operation changes the axes: say why this window has none.
                    None => {
                        push_note(
                            &mut details,
                            sa_analysis::annotations::not_carried_note(&op),
                        );
                        None
                    }
                }
            });
        let id = match reuse_id {
            // Redo / Reopen / session: back under its own id (no new undo step).
            Some(id) => {
                if !self
                    .graph
                    .insert_with_id(id, parent, op, signal, params, title)
                {
                    return;
                }
                id
            }
            None => {
                let label = match &op.name {
                    n if n.starts_with("open_") => format!("open {}", short_title(&title)),
                    _ => short_title(&title).to_string(),
                };
                let id = self.graph.insert(parent, op, signal, params, title);
                let recipe = match source {
                    Some(src) => Some(sa_session::Recipe::Open {
                        source: self.history.source_index(&src.path, &src.open, src.segment),
                        remove_dc: src.remove_dc,
                    }),
                    None => recipe,
                };
                if let Some(r) = recipe {
                    self.history.recipes.insert(id, r);
                }
                self.history.push(crate::history::UndoEntry::Created {
                    docs: vec![id],
                    label,
                });
                id
            }
        };
        // Results of WF functions (LPF / HPF / Copy … from a WF window) open as WF: `<==`
        // walks back through these only.
        if parent.is_some() && open_as == OpenAs::Wave {
            self.wf_made.insert(id);
        }
        let mut sono = SonogramView::new(id.0, samples, info.clone(), &self.ctx);
        if let Some(set) = annotations {
            self.annotations.insert(id, set.clone());
            sono.annotations = Some(set);
        }
        sono.level_band = level_band;
        sono.dc = dc;
        sono.apply_startup(&self.startup_view);
        sono.info_on = self.info_default;
        // U-4: a new derived window opens with its source window's zoom and time span where
        // they still apply (not for Redo / Reopen / sessions, nor over an explicit startup
        // view, nor for a Lag result of ACF / CCF: its axis is a lag, not the source's time).
        // Redo / Reopen / sessions restore the window's own saved state instead (U-19 too).
        // Results made from module windows (PhasePlane, OFDM, demodulators…) have the
        // document as parent: they take over its main sonogram window's settings.
        let inherit_src = parent.filter(|_| {
            reuse_id.is_none()
                && open_as != OpenAs::Lag
                && self.startup_view.view_time.is_none()
                && self.startup_view.view_freq.is_none()
        });
        if let Some(pv) = inherit_src.and_then(|p| self.views.get(&p)) {
            // U-19: and its sonogram display settings (SizeFFT, Shear, WinF, levels…), before
            // the view, so SA's time scale uses the inherited Shear.
            sono.inherit_display(
                &pv.sono.display_settings(),
                crate::view_state::op_keeps_levels(&op_name),
            );
            // An ACF's axis is a lag, not the source's time: no view taken over (U-4, U-30).
            if op_name != OpKind::Acf.name() {
                sono.inherit_from(&pv.sono, crate::view_state::op_keeps_frequencies(&op_name));
            }
        }
        if parent.is_none()
            && let Some(shot) = &self.screenshot
            && let Some(node) = self.graph.get_mut(id)
        {
            node.selection = shot.initial_selection(info.sample_rate);
        }
        // Screenshot mode: markers on the result of `--op`.
        if parent.is_some()
            && self.screenshot.is_some()
            && self.startup_target_pending
            && let Some(node) = self.graph.get_mut(id)
        {
            let sr = info.sample_rate;
            let mut sel = Selection::default();
            if let Some((a, b)) = self.derived_time {
                let s = |t: f64| (t.max(0.0) * sr).round() as usize;
                sel = sel.with_time(s(a), s(b));
            }
            if let Some((lo, hi)) = self.derived_freq {
                sel = sel.with_freq(lo, hi);
            }
            node.selection = sel;
        }
        let wave = match open_as {
            OpenAs::Sonogram => None,
            OpenAs::Wave | OpenAs::Lag => {
                let node = self.graph.get(id).expect("just inserted");
                let mode = if open_as == OpenAs::Lag {
                    WaveMode::Lag
                } else {
                    WaveMode::Signal
                };
                let mut w = WaveView::new(id.0, &node.signal, mode);
                w.is_main = true;
                w.info = self.info_default;
                if mode == WaveMode::Signal
                    && let Some(span) = inherit_src.and_then(|p| self.wave_span_of(p, &info))
                {
                    w.set_time_span(span);
                }
                Some(w)
            }
        };
        self.views.insert(
            id,
            DocView {
                overview,
                details,
                sono,
                open: true,
                order: self.opened,
                body: open_as,
                wave,
                wave_open: false,
            },
        );
        self.opened += 1;
        self.active = Some(id);
        self.focus = Some(id);

        if parent.is_some()
            && op_name == OpKind::Acf.name()
            && std::mem::take(&mut self.startup_acf_wave)
        {
            self.handle_action(id, ViewAction::OpenWave);
        }

        // Screenshot mode: the target is the `--op` result, else the first document.
        let is_target = parent.is_some() || self.startup_op.is_none();
        if parent.is_none()
            && let Some(op) = self.startup_op.take()
        {
            self.start_op(id, op, OpenAs::Sonogram);
        } else if self.startup_target_pending {
            self.startup_target_pending = false;
            for o in std::mem::take(&mut self.startup_open) {
                match o {
                    StartupOpen::Spectrum => self.handle_action(id, ViewAction::Spectrum),
                    StartupOpen::Wave => self.handle_action(id, ViewAction::OpenWave),
                    StartupOpen::Acf => {
                        let n = self.jobs.len();
                        self.handle_action(id, ViewAction::Op(Operation::new(OpKind::Acf)));
                        // Only while its job runs (a refused ACF leaves nothing to open).
                        self.startup_acf_wave = self.jobs.len() > n;
                    }
                    StartupOpen::Ccf => self.handle_action(id, ViewAction::Ccf),
                    StartupOpen::PhasePlane => {
                        self.handle_action(id, ViewAction::PhasePlane);
                        self.apply_startup_demod();
                    }
                    StartupOpen::Harmonics => {
                        // Screenshot mode: --demod n=N / fc=HZ set the lower bar, br=BD the
                        // session's Br (as typed into the Info overlay).
                        let kv = self.startup_demod.clone();
                        let get = |k: &str| {
                            kv.iter()
                                .find(|(a, _)| a == k)
                                .and_then(|(_, v)| v.parse::<f64>().ok())
                        };
                        if let Some(b) = get("br") {
                            self.shared.set_br(b);
                        }
                        self.handle_action(id, ViewAction::Harmonics);
                        if let Some(h) = self.harmonics.last_mut() {
                            h.set_bar(get("fc"), get("n").map(|n| n as u32));
                        }
                    }
                    StartupOpen::WaveHist => {
                        self.open_wave(id);
                        let kv = self.startup_demod.clone();
                        let get = |k: &str| {
                            kv.iter()
                                .find(|(a, _)| a == k)
                                .and_then(|(_, v)| v.parse::<f64>().ok())
                        };
                        if let (Some(lo), Some(hi), Some(node), Some(v)) = (
                            get("lo"),
                            get("hi"),
                            self.graph.get(id),
                            self.views.get_mut(&id),
                        ) && let Some(w) = v.wave.as_mut()
                        {
                            w.startup_hist(&node.signal, &node.selection, lo, hi);
                        }
                    }
                    StartupOpen::Aof => {
                        self.handle_action(id, ViewAction::Aof);
                        let kv = self.startup_demod.clone();
                        if let Some(w) = self.aofs.last_mut() {
                            for (k, v) in kv.iter().filter(|(k, _)| k == "block" || k == "step") {
                                w.apply_kv(k, v);
                            }
                        }
                    }
                    StartupOpen::Fsk2 | StartupOpen::Mfsk | StartupOpen::Bits => {
                        let levels = if o == StartupOpen::Mfsk { 4 } else { 2 };
                        self.handle_action(
                            id,
                            ViewAction::FskDemod {
                                levels,
                                markers: None,
                            },
                        );
                        let kv = self.startup_demod.clone();
                        if let Some(w) = self.fsks.last_mut() {
                            for (k, v) in &kv {
                                if [
                                    "br",
                                    "lo",
                                    "hi",
                                    "levels",
                                    "threshold",
                                    "rectify",
                                    "map",
                                    "gray",
                                    "pos",
                                    "format",
                                    "display",
                                    "bpp",
                                ]
                                .contains(&k.as_str())
                                {
                                    w.apply_kv(k, v);
                                }
                            }
                        }
                        // `pd=1`: press "Phase detector on the selection" (I/Q input).
                        if kv.iter().any(|(k, v)| k == "pd" && v != "0")
                            && let Some(w) = self.fsks.last()
                            && w.input() != sa_analysis::fsk::DemodInput::PhaseDetector
                        {
                            let (win, levels, br) = (w.id, w.params.levels, w.params.br);
                            self.fsk_phase_detector(id, win, levels, br);
                        }
                        if o == StartupOpen::Bits {
                            self.startup_bits = true;
                        }
                    }
                    StartupOpen::Ofdm => {
                        self.handle_action(id, ViewAction::Ofdm);
                        let kv = self.startup_demod.clone();
                        if let Some(w) = self.ofdms.last_mut() {
                            for (k, v) in &kv {
                                w.apply_kv(k, v);
                            }
                        }
                    }
                    StartupOpen::Multitone => self.handle_action(id, ViewAction::Multitone),
                    StartupOpen::Vmw => {
                        self.handle_action(id, ViewAction::Vmw);
                        let kv = self.startup_demod.clone();
                        if let Some(w) = self
                            .views
                            .get_mut(&id)
                            .and_then(|v| v.wave.as_mut())
                            .and_then(|w| w.vmw_mut())
                        {
                            for (k, v) in &kv {
                                w.apply_kv(k, v);
                            }
                        }
                    }
                }
            }
            for m in std::mem::take(&mut self.startup_measure) {
                match m {
                    StartupMeasure::Freq => self.handle_action(id, ViewAction::MeasureFreq),
                    StartupMeasure::Adp => self.handle_action(id, ViewAction::Adp),
                    StartupMeasure::Classify => self.start_classify(id),
                }
            }
        }
        if is_target {
            if self.startup_popup
                && let Some(h) = self.harmonics.last_mut()
            {
                h.force_popup = true;
                self.startup_popup = false;
            }
            if let Some(v) = self.views.get_mut(&id) {
                v.sono.force_popup |= std::mem::take(&mut self.startup_popup);
                v.sono.force_presets |= std::mem::take(&mut self.startup_presets);
            }
        }
    }

    /// Busy indicator (U-38): job `id` ended. A job that ran ≥ `busy::NOTIFY_AFTER` seconds
    /// writes its notice text on the status bar and, with Options ▸ Busy indicator on, keeps
    /// the notice in the panel. Returns whether it asks for the alert (a done or failed job,
    /// with Options ▸ Sound when a long job finishes on).
    fn busy_finish(&mut self, id: u64, fin: crate::busy::Finish) -> bool {
        let now = self.busy_clock.now();
        let Some(n) = self.busy.finish(id, fin, now) else {
            return false;
        };
        let (nid, alerts) = (n.id, n.finish.alerts());
        self.status_msg = Some(n.text());
        if !self.settings.busy.indicator {
            self.busy.dismiss(nid);
        }
        alerts && self.settings.busy.sound
    }

    /// Busy indicator (U-38): the finish alert — the chime, and the OS attention request when
    /// the window is not focused (taskbar flash / Dock bounce until the window is
    /// activated). Both follow Options ▸ Sound when a long job finishes; never in tests or
    /// screenshot mode.
    fn busy_alert(&mut self) {
        self.busy_alerts += 1;
        if self.screenshot.is_some() || cfg!(test) {
            return;
        }
        crate::audio::play_chime();
        if self.ctx.input(|i| i.viewport().focused) == Some(false) {
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                    egui::UserAttentionType::Critical,
                ));
        }
    }

    /// Busy indicator (U-38): follow this frame's jobs and show the panel (Options ▸ Busy
    /// indicator); apply Stop / Dismiss / collapse.
    fn busy_frame(&mut self, ctx: &egui::Context) {
        let now = self.busy_clock.now();
        // The OFDM windows' own jobs (O-44): their ends first (the tracker still knows them;
        // as for the main jobs, a cancellation leaves a notice only after the panel's Stop),
        // then the running ones with the main jobs.
        // Collected here, not only by their UI (a collapsed window draws nothing) or by the
        // settle check after this (it stops at the first unsettled window).
        for w in &mut self.ofdms {
            w.poll_jobs();
        }
        let ended: Vec<(u64, crate::busy::Finish)> = self
            .ofdms
            .iter_mut()
            .flat_map(|w| std::mem::take(&mut w.ended))
            .collect();
        let mut alert = false;
        for (id, fin) in ended {
            let user_stop = self.busy_user_stops.remove(&id);
            // Cancelled by the program (superseded, a new analysis): no notice.
            if fin == crate::busy::Finish::Cancelled && !user_stop {
                continue;
            }
            alert |= self.busy_finish(id, fin);
        }
        if alert {
            self.busy_alert();
        }
        let ofdm_jobs: Vec<(u64, String, f32)> =
            self.ofdms.iter().flat_map(|w| w.busy_jobs()).collect();
        self.busy.update(
            now,
            self.jobs
                .iter()
                .filter(|j| !j.audio)
                .map(|j| (j.handle.id(), j.label.as_str(), j.handle.progress()))
                .chain(ofdm_jobs.iter().map(|(i, l, p)| (*i, l.as_str(), *p))),
        );
        if !self.settings.busy.indicator {
            return;
        }
        // Above an open modal dialog the panel takes no clicks (both are foreground layers).
        let blocked = ctx.memory(|m| m.top_modal_layer()).is_some();
        let actions = crate::busy::overlay(
            ctx,
            self.doc_area,
            &self.busy,
            now,
            self.settings.busy.collapsed,
            !blocked,
        );
        for a in actions {
            match a {
                crate::busy::BusyAction::Stop(id) => {
                    if let Some(j) = self.jobs.iter().find(|j| j.handle.id() == id) {
                        j.handle.cancel();
                        self.busy_user_stops.insert(id);
                    } else if self.ofdms.iter().any(|w| w.cancel_job(id)) {
                        self.busy_user_stops.insert(id);
                    }
                }
                crate::busy::BusyAction::Dismiss(id) => self.busy.dismiss(id),
                crate::busy::BusyAction::Collapse(c) => {
                    self.settings.busy.collapsed = c;
                    if self.persist_settings {
                        self.settings.save();
                    }
                }
            }
        }
    }

    /// Options ▸ Busy indicator / Sound when a long job finishes (U-38).
    fn busy_options(&mut self, ui: &mut egui::Ui) {
        let mut b = self.settings.busy;
        ui.checkbox(&mut b.indicator, "Busy indicator")
            .on_hover_text(
                "A large floating panel while a long operation runs (progress, elapsed time, ETA, \
             Stop) and a notice when one that took 10 s or more finishes (remembered)",
            );
        ui.checkbox(&mut b.sound, "Sound when a long job finishes")
            .on_hover_text(
                "A short chime when an operation that took 10 s or more finishes or fails, and \
                 a taskbar flash / Dock bounce when the program is not the active window \
                 (remembered)",
            );
        if b != self.settings.busy {
            self.settings.busy = b;
            if self.persist_settings {
                self.settings.save();
            }
        }
    }

    fn win_id(&mut self) -> u64 {
        self.next_win += 1;
        self.next_win
    }

    fn push_job(&mut self, label: String, handle: sa_jobs::JobHandle<JobValue>) {
        self.jobs.push(PendingJob {
            label,
            handle,
            audio: false,
            spectrum: None,
            win: None,
            follow: None,
        });
    }

    /// WF back icon ("Back to the signal before the filter", U-24; SA's `<==`, spec §4.2):
    /// raise the WaveForm of the signal before the WF processing chain (LPF / RRC / HPF / Copy
    /// made from WF windows) that led to `id`.
    fn wave_back(&mut self, id: DocId) {
        match wf_back_target(&self.graph, &self.wf_made, id) {
            None => self
                .errors
                .push("Back: this is the initial signal (no WF processing to undo)".into()),
            Some(cur) => {
                // An existing WF keeps its zoom.
                self.show_wave(cur, false);
                self.focus = Some(cur);
            }
        }
    }

    /// Open the WaveForm window of `id` (C-2), zoomed to the V fragment.
    fn open_wave(&mut self, id: DocId) {
        self.show_wave(id, true);
    }

    /// Show (create or raise) the WaveForm of `id`; `zoom`: zoom it to the V fragment (a new
    /// WF is always zoomed).
    fn show_wave(&mut self, id: DocId, zoom: bool) {
        let (Some(node), Some(view)) = (self.graph.get(id), self.views.get_mut(&id)) else {
            return;
        };
        let new = view.wave.is_none();
        let info = self.info_default;
        // The LPF cut-off follows the session's Br when the module opens: the window takes
        // it in its first `set_doc_params` (spec §3.3).
        // The WaveForm of an ACF document (or of a Copy / LPF … of one) is the ACF window
        // (lag mode, U-30); a phase-detector output gets its Hz scale from the document's params.
        let mode = wave_mode_of(node);
        let w = view.wave.get_or_insert_with(|| {
            let mut w = WaveView::new(id.0, &node.signal, mode);
            w.info = info;
            w
        });
        if zoom || new {
            w.zoom_to(&node.selection);
        }
        if view.body == OpenAs::Sonogram {
            view.wave_open = true;
        }
        self.raise.push(wave_window_id(id));
    }

    fn open_spectrum(&mut self, id: DocId) {
        let Some(node) = self.graph.get(id) else {
            return;
        };
        let sel = node.selection;
        let info = &node.signal.info;
        let mut title = format!("Spectrum: {}", short_title(&node.title));
        if let Some((a, b)) = sel.time_clamped(info.len) {
            title.push_str(&format!(
                " ({:.3}–{:.3} s)",
                a as f64 / info.sample_rate,
                b as f64 / info.sample_rate
            ));
        }
        let w = self.win_id();
        self.spectra.push(SpectrumWin::new(w, id, title, sel));
    }

    /// Cancel the computations of a Spectrum window (closed, or superseded).
    fn cancel_spectrum_jobs(&self, win: u64) {
        for j in self
            .jobs
            .iter()
            .filter(|j| j.spectrum.is_some_and(|(w, _)| w == win))
        {
            j.handle.cancel();
        }
    }

    fn start_spectrum(&mut self, win: u64) {
        self.cancel_spectrum_jobs(win);
        let Some(sp) = self.spectra.iter_mut().find(|s| s.id == win) else {
            return;
        };
        sp.request += 1;
        let request = sp.request;
        let Some(node) = self.graph.get(sp.doc) else {
            return;
        };
        let (signal, sel, params) = (node.signal.clone(), sp.job_selection(), sp.params);
        let label = format!("Spectrum ({})", short_title(&node.title));
        let handle = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::run_spectrum(win, request, signal, sel, params, ctx)
        });
        self.jobs.push(PendingJob {
            label,
            handle,
            audio: false,
            spectrum: Some((win, request)),
            win: None,
            follow: None,
        });
    }

    /// U-17: pick the peaks of Spectrum window `win`'s current result again inside `band`.
    fn start_spectrum_peaks(&mut self, win: u64, band: Option<(f64, f64)>) {
        let Some(sp) = self.spectra.iter_mut().find(|s| s.id == win) else {
            return;
        };
        let Some(spec) = sp.result() else {
            sp.peaks_failed();
            return;
        };
        let request = sp.request;
        let label = "Spectrum peaks".to_string();
        let handle = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::run_spectrum_peaks(win, request, spec, band, ctx)
        });
        self.jobs.push(PendingJob {
            label,
            handle,
            audio: false,
            spectrum: Some((win, request)),
            win: None,
            follow: None,
        });
    }

    fn start_measure(&mut self, id: DocId, sel: Selection) {
        let Some(node) = self.graph.get(id) else {
            return;
        };
        let signal = node.signal.clone();
        let label = format!("Measurement of Freq ({})", short_title(&node.title));
        let handle = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::run_measure(id, signal, sel, ctx)
        });
        self.push_job(label, handle);
    }

    fn start_adp(&mut self, id: DocId) {
        let Some(node) = self.graph.get(id) else {
            return;
        };
        let (signal, sel) = (node.signal.clone(), node.selection);
        let hz_scale = node.params.hz_scale;
        let label = format!("ADP ({})", short_title(&node.title));
        let handle = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::run_adp(id, signal, sel, hz_scale, ctx)
        });
        self.push_job(label, handle);
    }

    fn start_ccf(&mut self, id: DocId) {
        let Some(node) = self.graph.get(id) else {
            return;
        };
        if let Err(m) = Operation::new(OpKind::Ccf).check(&node.signal, &node.selection) {
            self.errors.push(format!("CCF: {m}"));
            return;
        }
        let (signal, sel) = (node.signal.clone(), node.selection);
        let label = format!("CCF ({})", short_title(&node.title));
        let handle = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::run_ccf(id, signal, sel, ctx)
        });
        self.push_job(label, handle);
        self.open_wave(id);
    }

    /// Run `op` on document `id` as a background job; the result opens in a new window.
    fn start_op(&mut self, id: DocId, op: Operation, open_as: OpenAs) {
        self.start_op_follow(id, op, open_as, None);
    }

    /// [`Self::start_op`] that opens an OFDM / FSK dem window on the result (`follow`).
    fn start_op_follow(
        &mut self,
        id: DocId,
        op: Operation,
        open_as: OpenAs,
        follow: Option<Follow>,
    ) {
        let Some(node) = self.graph.get(id) else {
            return;
        };
        if let Err(m) = op.check(&node.signal, &node.selection) {
            self.errors.push(format!("{}: {m}", op.kind.label()));
            return;
        }
        let input = OpInput {
            parent: id,
            parent_title: node.title.clone(),
            signal: node.signal.clone(),
            selection: node.selection,
            params: node.params,
            open_as,
        };
        let label = format!("{} ({})", op.kind.label(), short_title(&node.title));
        let handle = sa_jobs::spawn(label.clone(), move |ctx| loader::run_op(op, input, ctx));
        self.jobs.push(PendingJob {
            label,
            handle,
            audio: false,
            spectrum: None,
            win: None,
            follow,
        });
    }

    /// FSK dem's "Phase detector on the selection": the Phase detector (function 17) on the
    /// document's current V × H selection; the FSK dem window `win` is replaced by one on
    /// its output (in Hz) once it is loaded. The window's BR feeds the detector's LPF (SA's
    /// default 33.33 Bd is not a measurement and is not passed).
    fn fsk_phase_detector(&mut self, doc: DocId, win: u64, levels: u32, br: f64) {
        let mut op = Operation::new(OpKind::PhaseDetector);
        if br.is_finite() && br > 0.0 && (br - crate::info_overlay::DEFAULT_BR).abs() > 1e-9 {
            op.params.br = Some(br);
            op.params.n_ary = Some(levels);
        }
        let follow = Follow::Fsk {
            levels,
            br,
            replace: win,
        };
        self.start_op_follow(doc, op, OpenAs::Wave, Some(follow));
    }

    /// Open the FSK dem on the phase-detector output `id` (follow-up of
    /// [`Self::fsk_phase_detector`]), closing the window `replace` that asked for it.
    fn open_fsk_on_pd(&mut self, id: DocId, levels: u32, br: f64, replace: u64) {
        self.handle_action(
            id,
            ViewAction::FskDemod {
                levels,
                markers: None,
            },
        );
        if let Some(w) = self.fsks.last_mut()
            && w.doc == id
        {
            w.params.br = br;
        }
        if let Some(w) = self.fsks.iter_mut().find(|w| w.id == replace) {
            w.open = false;
        }
        self.fsks.retain(|w| w.open);
    }

    /// Stop playback and cancel a playback preparation in progress (T-2).
    fn stop_playback(&mut self) {
        self.player = None;
        self.play_req = None;
        self.audio_gen += 1;
        for j in self.jobs.iter().filter(|j| j.audio) {
            j.handle.cancel();
        }
    }

    /// Carry out a window's action. Any action stops playback first (T-2).
    fn handle_action(&mut self, id: DocId, action: ViewAction) {
        self.stop_playback();
        match action {
            ViewAction::Op(op) => self.start_op(id, op, OpenAs::Sonogram),
            ViewAction::OpWave(op) => self.start_op(id, op, OpenAs::Wave),
            ViewAction::OpenWave => self.open_wave(id),
            ViewAction::Spectrum => self.open_spectrum(id),
            ViewAction::MeasureFreq => {
                if let Some(sel) = self.graph.get(id).map(|n| n.selection) {
                    self.start_measure(id, sel);
                }
            }
            ViewAction::Adp => self.start_adp(id),
            ViewAction::CorrectBrDialog => self.open_correct_br(id),
            ViewAction::SetBr(v) => self.shared.set_br(v),
            ViewAction::SetSc(v) => self.shared.set_sc(v),
            ViewAction::SaveAsData => {
                self.save_dialog = self.save_dialog_for(id, SaveFormat::RawF32)
            }
            ViewAction::Ccf => self.start_ccf(id),
            ViewAction::PhasePlane => self.open_phaseplane(id),
            ViewAction::Harmonics => self.open_harmonics(id, None),
            ViewAction::Aof => {
                if let Some(node) = self.graph.get(id) {
                    let w = self.next_win + 1;
                    self.next_win = w;
                    // Block from the session's measured Br (only an intrinsic Br of the
                    // document overrides it).
                    let br = self.shared.br_at_open(&node.params);
                    self.aofs.push(crate::aof_view::AofWin::new(
                        w,
                        id,
                        short_title(&node.title),
                        node.signal.clone(),
                        node.selection,
                        br,
                    ));
                }
            }
            ViewAction::Multitone => {
                if let Some(node) = self.graph.get(id) {
                    self.next_win += 1;
                    self.multitones
                        .push(crate::multitone_view::MultitoneWin::new(
                            self.next_win,
                            id,
                            short_title(&node.title),
                            node.signal.clone(),
                            node.selection,
                        ));
                }
            }
            ViewAction::FskDemod { levels, markers } => {
                self.push_shared_to_doc(id, false);
                if let Some(node) = self.graph.get(id) {
                    let w = self.next_win + 1;
                    self.next_win = w;
                    let levels = if levels == 0 {
                        node.params.n_ary.unwrap_or(4).max(2)
                    } else {
                        levels
                    };
                    // BR: the session's Br, else SA's default 33.33.
                    self.fsks.push(crate::fsk_view::FskWin::new(
                        w,
                        id,
                        short_title(&node.title),
                        node.signal.clone(),
                        node.selection,
                        &node.params,
                        &self.shared,
                        levels,
                        markers,
                    ));
                }
            }
            ViewAction::Vmw => {
                // VMW is a mode of the WaveForm window (spec §4.6).
                self.open_wave(id);
                if let (Some(node), Some(w)) = (
                    self.graph.get(id),
                    self.views.get_mut(&id).and_then(|v| v.wave.as_mut()),
                ) {
                    w.open_vmw(&node.signal, &node.selection);
                }
            }
            ViewAction::VmwPeriod(ts) => {
                // V-9: the ACF's refined lag becomes TS of the source signal's VMW: the first
                // ancestor without a lag axis (past a Copy / LPF / Resample of the ACF, U-30).
                let mut src = self.graph.live_parent(id);
                while let Some(p) = src
                    && self.graph.get(p).is_some_and(|n| n.params.lag)
                {
                    src = self.graph.live_parent(p);
                }
                if let Some(src) = src {
                    self.open_wave(src);
                    if let (Some(node), Some(w)) = (
                        self.graph.get(src),
                        self.views.get_mut(&src).and_then(|v| v.wave.as_mut()),
                    ) {
                        w.open_vmw_with(&node.signal, &node.selection, Some(ts));
                    }
                } else {
                    self.status_msg = Some("VMW: the signal of this ACF is closed".into());
                }
            }
            ViewAction::Ofdm => self.open_ofdm(id, None),
            ViewAction::SetGrid(n, shift) => {
                if let Some(node) = self.graph.get_mut(id) {
                    node.params.n_ary = Some(n);
                    if let Some(s) = shift {
                        node.params
                            .set_shift(Some(s), sa_core::ParamSource::Measured);
                    }
                }
            }
            ViewAction::ShowSonogram => {
                if let Some(v) = self.views.get_mut(&id)
                    && v.body == OpenAs::Wave
                {
                    v.body = OpenAs::Sonogram;
                    if let Some(w) = &mut v.wave {
                        w.is_main = false;
                    }
                    v.wave_open = true;
                }
            }
            ViewAction::SaveAs => {
                self.save_dialog = self.save_dialog_for(id, SaveFormat::default())
            }
            ViewAction::Play => {
                self.play_retries = 0;
                self.start_play(id);
            }
            ViewAction::StopPlay => {}
            ViewAction::StopJobs => {
                for j in self.jobs.iter().filter(|j| !j.audio) {
                    j.handle.cancel();
                    self.busy_user_stops.insert(j.handle.id());
                }
            }
        }
    }

    /// Modules take the session's last measurements when they open (SA 6.0.6.3: "the
    /// remembered values are used as default settings"): a measured Br (and, for PhasePlane,
    /// Sc) is written into the document's parameters (G-5), which the module reads.
    fn push_shared_to_doc(&mut self, id: DocId, carrier: bool) {
        if let Some(n) = self.graph.get_mut(id) {
            self.shared.apply_to(&mut n.params, carrier);
        }
    }

    /// Open the Correction of BR dialog (C-4) for document `id`: Existent = the session's Br
    /// (an intrinsic Br of the document wins; 33.33 while there is none), Required = the
    /// nearest standard rate.
    fn open_correct_br(&mut self, id: DocId) {
        let Some(n) = self.graph.get(id) else {
            return;
        };
        let br = self
            .shared
            .br_at_open(&n.params)
            .unwrap_or(crate::info_overlay::DEFAULT_BR);
        let (existent, required) = correct_br_prefill(br);
        self.correct_br = Some(CorrectBrDialog {
            doc: id,
            existent,
            required,
        });
    }

    fn start_play(&mut self, id: DocId) {
        let Some(node) = self.graph.get(id) else {
            return;
        };
        let range = node
            .selection
            .time_clamped(node.signal.info.len)
            .unwrap_or((0, node.signal.info.len));
        let samples = node.signal.samples.clone();
        let sr = node.signal.info.sample_rate;
        let generation = self.audio_gen;
        self.play_req = Some((id, node.selection));
        let label = format!("Preparing playback ({})", short_title(&node.title));
        let handle = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::prepare_audio(id, generation, samples, range, sr, ctx)
        });
        self.jobs.push(PendingJob {
            label,
            handle,
            audio: true,
            spectrum: None,
            win: None,
            follow: None,
        });
    }

    /// The Save As dialog for document `id`; an I/Q document gets the "Real" output (E-6)
    /// with the source carrier along the chain of operations (the occupied band is measured
    /// when Real is first chosen).
    fn save_dialog_for(&self, id: DocId, format: SaveFormat) -> Option<SaveDialog> {
        let node = self.graph.get(id)?;
        let real = node.signal.samples.as_complex().map(|_| {
            let mut chain = Vec::new();
            let mut p = Some(id);
            while let Some(n) = p.and_then(|id| self.graph.get(id)) {
                chain.push(&n.op);
                p = n.parent;
            }
            RealSaveState {
                on: false,
                centre: sa_analysis::real_save::source_centre_of_chain(chain),
                settings: None,
            }
        });
        Some(SaveDialog {
            doc: id,
            format,
            real,
        })
    }

    fn start_save(
        &mut self,
        doc: DocId,
        format: SaveFormat,
        real: Option<sa_analysis::real_save::RealSaveParams>,
    ) {
        let Some(node) = self.graph.get(doc) else {
            return;
        };
        // The dialog disables the integer formats for a trace in Hz; refuse here as well.
        if node.params.hz_scale && format.is_integer() {
            self.errors.push(sa_io::HZ_SCALE_INTEGER_MSG.to_string());
            return;
        }
        let name = format!(
            "{}.{}",
            sanitize(short_title(&node.title)),
            format.extension()
        );
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save As")
            .set_file_name(name)
            .save_file()
        else {
            return;
        };
        // G-2: never overwrite an original recording (of this or any open window).
        if let Some(src) = self.source_hit(&save_targets(&path, format)) {
            self.errors.push(format!(
                "Refusing to overwrite the source file {} — source files are never modified. \
                 Choose another name.",
                src.display()
            ));
            return;
        }
        let Some(node) = self.graph.get(doc) else {
            return;
        };
        let samples = node.signal.samples.clone();
        let sr = node.signal.info.sample_rate;
        // E-1 / G-5: the document's operation, parameters and demodulation hints go along.
        let mut meta = sa_analysis::ops::doc_meta(&node.op, &node.params);
        // The level band follows the chain of operations (re-opened copies keep it).
        meta.level_band = self.level_band_of(node.id);
        let meta = Some(meta.to_json());
        let label = format!("Saving {}", Self::file_name(&path));
        let handle = sa_jobs::spawn(label.clone(), move |ctx| match real {
            Some(r) => loader::save_real(path, samples, sr, format, meta, r, ctx),
            None => loader::save(path, samples, sr, format, meta, ctx),
        });
        self.jobs.push(PendingJob {
            label,
            handle,
            audio: false,
            spectrum: None,
            win: None,
            follow: None,
        });
    }

    /// Signal Generator: Open, or Save As… (choose the file first).
    fn generator_action(&mut self, a: crate::gen_dialog::GenAction) {
        use crate::gen_dialog::GenAction;
        match a {
            GenAction::Open(spec) => self.start_generate(spec, loader::GenTarget::Open),
            GenAction::SaveAs(spec, format) => {
                let name = format!("{}.{}", sanitize(&spec.title()), format.extension());
                let Some(path) = rfd::FileDialog::new()
                    .set_title("Save generated signal")
                    .set_file_name(name)
                    .save_file()
                else {
                    return;
                };
                // G-2: never overwrite an original recording.
                if let Some(src) = self.source_hit(&save_targets(&path, format)) {
                    self.errors.push(format!(
                        "Refusing to overwrite the source file {} — source files are never \
                         modified. Choose another name.",
                        src.display()
                    ));
                    return;
                }
                self.start_generate(spec, loader::GenTarget::Save { path, format });
            }
        }
    }

    /// Generate a signal in a background job (GEN-1, GEN-2).
    fn start_generate(&mut self, spec: sa_gen::GenSpec, target: loader::GenTarget) {
        let label = format!("{GENERATING} {}", spec.title());
        let h = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::run_generate(spec, target, ctx)
        });
        self.push_job(label, h);
    }

    fn poll_jobs(&mut self) {
        let mut busy_alert = false;
        self.poll_jobs_inner(&mut busy_alert);
        // One chime / attention request even if several long jobs ended together.
        if busy_alert {
            self.busy_alert();
        }
    }

    fn poll_jobs_inner(&mut self, busy_alert: &mut bool) {
        let mut finished = Vec::new();
        self.jobs.retain_mut(|j| {
            // Keep the job until its result has actually been taken: `is_finished` may become
            // true between a `take_result` returning `None` and a second check.
            if let Some(outcome) = j.handle.take_result() {
                let cancelled = j.handle.is_cancel_requested();
                finished.push((
                    j.handle.id(),
                    j.label.clone(),
                    j.spectrum,
                    j.win,
                    j.follow.take(),
                    outcome,
                    cancelled,
                ));
                false
            } else {
                true
            }
        });
        for (job_id, label, spectrum, win, follow, outcome, cancelled) in finished {
            // Busy indicator (U-38): a long job leaves a notice (and the chime).
            let user_stop = self.busy_user_stops.remove(&job_id);
            let fin = match &outcome {
                JobOutcome::Cancelled if user_stop => Some(crate::busy::Finish::Cancelled),
                _ if cancelled && user_stop => Some(crate::busy::Finish::Cancelled),
                // Cancelled by the program itself (superseded, window closed): no notice.
                JobOutcome::Cancelled => None,
                _ if cancelled => None,
                JobOutcome::Done(Ok(_)) => Some(crate::busy::Finish::Done),
                JobOutcome::Done(Err(m)) => Some(crate::busy::Finish::Failed(m.clone())),
                JobOutcome::Panicked(m) => {
                    Some(crate::busy::Finish::Failed(format!("internal error: {m}")))
                }
            };
            if let Some(fin) = fin {
                *busy_alert |= self.busy_finish(job_id, fin);
            }
            // The FSK dem's phase detector ended without a document: its button is free again.
            if let Some(Follow::Fsk { replace, .. }) = &follow
                && !matches!(outcome, JobOutcome::Done(Ok(JobResult::Loaded(_))))
                && let Some(w) = self.fsks.iter_mut().find(|w| w.id == *replace)
            {
                w.pd_pending = false;
            }
            // Screenshot `--open acf`: an ACF that failed or was cancelled opens no WaveForm
            // later on another document.
            if self.startup_acf_wave
                && label.starts_with(OpKind::Acf.label())
                && !matches!(outcome, JobOutcome::Done(Ok(JobResult::Loaded(_))))
            {
                self.startup_acf_wave = false;
            }
            if let Some((w, kind)) = win
                && !matches!(outcome, JobOutcome::Done(Ok(_)))
            {
                let msg = match &outcome {
                    JobOutcome::Done(Err(m)) => Some(m.clone()),
                    JobOutcome::Panicked(m) => Some(format!("internal error: {m}")),
                    _ => None,
                };
                self.window_job_failed(w, kind, msg);
                continue;
            }
            // A Spectrum window whose *current* request ended without a result stops waiting
            // (errors or cancellations of superseded requests are ignored).
            if let Some((w, req)) = spectrum
                && !matches!(outcome, JobOutcome::Done(Ok(_)))
                && let Some(sp) = self.spectra.iter_mut().find(|s| s.id == w)
                && req == sp.request
            {
                sp.computing = false;
                sp.peaks_failed();
                if let JobOutcome::Done(Err(m)) = &outcome {
                    sp.error = Some(m.clone());
                }
            }
            match outcome {
                JobOutcome::Done(Ok(JobResult::Spectrum {
                    win,
                    request,
                    spec,
                    peaks,
                })) => {
                    if let Some(sp) = self.spectra.iter_mut().find(|s| s.id == win)
                        && request == sp.request
                    {
                        sp.set_result(spec, peaks);
                    }
                }
                JobOutcome::Done(Ok(JobResult::SpectrumPeaks {
                    win,
                    request,
                    band,
                    peaks,
                })) => {
                    if let Some(sp) = self.spectra.iter_mut().find(|s| s.id == win)
                        && request == sp.request
                    {
                        sp.set_peaks(band, peaks);
                    }
                }
                JobOutcome::Done(Ok(JobResult::Demod {
                    win,
                    request,
                    result,
                })) => {
                    if let Some(w) = self.phaseplanes.iter_mut().find(|w| w.id == win)
                        && w.request == request
                    {
                        w.set_result(*result);
                    }
                }
                JobOutcome::Done(Ok(JobResult::PpPreview { win, doc, view })) => {
                    if let Some(w) = self
                        .phaseplanes
                        .iter_mut()
                        .find(|w| w.id == win && w.doc == doc)
                    {
                        w.set_preview(*view);
                    }
                }
                JobOutcome::Done(Ok(JobResult::PpQuality { win, doc, curve })) => {
                    if let Some(w) = self
                        .phaseplanes
                        .iter_mut()
                        .find(|w| w.id == win && w.doc == doc)
                    {
                        w.set_quality(*curve);
                    }
                }
                JobOutcome::Done(Ok(JobResult::PpSpectrum { win, spec })) => {
                    if let Some(w) = self.phaseplanes.iter_mut().find(|w| w.id == win) {
                        w.sp_computing = false;
                        w.spectrum = Some(std::sync::Arc::new(spec));
                    }
                }
                JobOutcome::Done(Ok(JobResult::Isd { win, session, view })) => {
                    let more = self
                        .phaseplanes
                        .iter_mut()
                        .find(|w| w.id == win)
                        .is_some_and(|w| w.isd_done(*session, *view, cancelled));
                    if more {
                        self.start_isd(win, crate::loader::IsdTask::Step);
                    }
                }
                JobOutcome::Done(Ok(JobResult::Involution {
                    win,
                    request,
                    q,
                    overview,
                    lines,
                })) => {
                    let mut old_model = None;
                    if let Some(w) = self.harmonics.iter_mut().find(|w| w.id == win)
                        && w.request == request
                    {
                        old_model = w.set_result(*q, overview, lines, &self.ctx);
                    }
                    if let Some(m) = old_model {
                        self.forget_model(m);
                    }
                }
                JobOutcome::Done(Ok(JobResult::QMeasured {
                    win,
                    q_request,
                    f_w,
                    carrier,
                })) => {
                    // The job converted the line with its own (q) signal, so the carrier is
                    // right even if St^n replaced the signal meanwhile (then only the label is
                    // skipped).
                    let doc = self.harmonics.iter_mut().find(|w| w.id == win).map(|w| {
                        w.measured(q_request, f_w, carrier);
                        w.doc
                    });
                    // Sc = the last measurement in the Harmonics window (also the document's
                    // carrier, G-5).
                    if let Some((doc, fc)) = doc.map(|d| (d, carrier)) {
                        self.harm_measures += 1;
                        self.shared.set_sc(fc);
                        if let Some(n) = self.graph.get_mut(doc) {
                            n.params
                                .set_carrier(Some(fc), sa_core::ParamSource::Measured);
                        }
                    }
                }
                JobOutcome::Done(Ok(JobResult::HarmonicsAuto { doc, auto })) => {
                    let advice = auto.advice();
                    let msg = match (auto.n_ary, auto.carrier) {
                        (Some(n), Some(fc)) => {
                            if let Some(node) = self.graph.get_mut(doc) {
                                node.params.n_ary = Some(n);
                            }
                            format!(
                                "X^N auto: n-Ary {n}{}, carrier {fc:.3} Hz (n-Ary set for \
                                 PhasePlane), confidence {}",
                                auto.qam_note(),
                                auto.confidence.map_or("low", |c| c.label())
                            )
                        }
                        // MSK / FSK-like, or why there is no n-Ary.
                        _ => format!("X^N auto: {}", auto.verdict()),
                    };
                    // H-4: the reasons (tones removed, rejected lines; why nothing qualified).
                    let reasons = auto.reasons();
                    let mut msg = match advice {
                        Some(a) => format!("{msg}. {a}"),
                        None => msg,
                    };
                    if !reasons.is_empty() {
                        const SHOWN: usize = 3;
                        msg.push_str(". ");
                        msg.push_str(&reasons[..reasons.len().min(SHOWN)].join("; "));
                        if reasons.len() > SHOWN {
                            msg.push_str(&format!(
                                " (+{} more; `sa harmonics --auto` lists all)",
                                reasons.len() - SHOWN
                            ));
                        }
                    }
                    self.status_msg = Some(msg);
                }
                JobOutcome::Done(Ok(JobResult::Measured { doc, m })) => {
                    // Br = the last Measurement of Freq (SA 6.0.6.3), shown as a floating
                    // label next to the selection.
                    self.shared.set_br(m.line.freq);
                    if let (Some(v), Some(node)) = (self.views.get_mut(&doc), self.graph.get(doc)) {
                        let sr = node.signal.info.sample_rate;
                        let t = node
                            .selection
                            .time
                            .map_or(node.signal.info.duration_secs() / 2.0, |(a, b)| {
                                a.max(b) as f64 / sr
                            });
                        v.sono.labels.push(crate::sonogram_view::FloatLabel {
                            t,
                            f: m.line.freq,
                            text: format!(
                                "Freq: {}",
                                crate::plot_util::fmt_hz(
                                    m.line.freq,
                                    crate::plot_util::HZ_DEC_FINE
                                )
                            ),
                            offset: egui::vec2(6.0, 0.0),
                        });
                    }
                    self.add_result(doc, ResultKind::Freq(m));
                }
                JobOutcome::Done(Ok(JobResult::Adp { doc, r })) => {
                    if let Some(b) = r.best {
                        self.shared.set_br(b.br);
                    }
                    self.add_result(doc, ResultKind::Adp(r));
                }
                JobOutcome::Done(Ok(JobResult::Classify { doc, r })) => {
                    self.status_msg = Some(format!("Classify: {} ({:.2})", r.label, r.confidence));
                    self.add_result(doc, ResultKind::Classify(r));
                }
                JobOutcome::Done(Ok(JobResult::Ccf {
                    doc,
                    frag,
                    values,
                    pyr,
                })) => {
                    if self.graph.get(doc).is_some() {
                        self.open_wave(doc);
                        if let Some(w) = self.views.get_mut(&doc).and_then(|v| v.wave.as_mut()) {
                            w.show_all();
                            w.set_ccf(Some(CcfOverlay {
                                values,
                                pyr: std::sync::Arc::new(pyr),
                                frag,
                            }));
                        }
                    }
                }
                JobOutcome::Done(Ok(JobResult::Probed { path, format, opts })) => {
                    // `--iq`, Signals Analyzer metadata saying I/Q (Save As, generator), or an
                    // `auxi` chunk (an SDR recording: the two channels are I and Q).
                    let meta_iq = format
                        .sa_meta
                        .as_deref()
                        .and_then(sa_core::DocMeta::parse)
                        .is_some_and(|m| m.is_iq())
                        || format.auxi_says_iq();
                    if format.channels >= 2 && (self.auto_iq || meta_iq) {
                        self.start_load_with(path, LoadSource::Wav(ChannelSelection::IQ), opts);
                    } else if format.channels == 1 || self.screenshot.is_some() {
                        // Screenshot mode never asks: channel L.
                        self.start_load_with(path, LoadSource::Wav(ChannelSelection::LEFT), opts);
                    } else {
                        self.channel_prompt = Some(ChannelPrompt {
                            path,
                            format,
                            channel: 0,
                            opts,
                        });
                    }
                }
                JobOutcome::Done(Ok(JobResult::ProbedRaw {
                    path,
                    mut format,
                    hints,
                    wav,
                    confirmed,
                })) => {
                    let cli = self.cli_files.contains(&path);
                    if cli {
                        format = match self.apply_cli_format(&format, wav) {
                            Ok(f) => f,
                            Err(e) => {
                                self.errors.push(format!("{}: {e}", path.display()));
                                continue;
                            }
                        };
                    }
                    // Command-line RAW options / screenshot mode open at once; otherwise the
                    // explorer shows the file with Use options, so the guessed format can be
                    // checked on the preview first.
                    // F-12: a file that is not a sound file opens directly only with the
                    // user's command-line options; else the explorer asks for Use options.
                    let user_options = cli && self.cli_has_data_options();
                    let direct = user_options || (confirmed && self.screenshot.is_some());
                    if !direct && !confirmed {
                        self.explorer.show_file(&path, Some(format));
                        self.explorer.ask_options();
                    } else if direct {
                        if !wav
                            && hints.sample_rate.is_none()
                            && !(cli && self.cli_raw_sr.is_some())
                        {
                            eprintln!(
                                "{}: no sample rate in the file name, using {} Hz (use --sr)",
                                path.display(),
                                format.sample_rate
                            );
                        }
                        self.start_load(path, LoadSource::Raw(format));
                    } else {
                        self.explorer.show_file(&path, Some(format));
                    }
                }
                JobOutcome::Done(Ok(JobResult::NeedsSegment {
                    path,
                    source,
                    extent,
                    opts,
                })) => {
                    if extent.frames == 0 {
                        let o = opts.with_segment(loader::SegmentAsk::Whole);
                        self.start_load_with(path, source, o);
                    } else if self.screenshot.is_some() {
                        // Screenshot mode never asks: the default segment.
                        let seg = extent.default_segment(sa_io::DECODED_BUDGET_BYTES);
                        let o = opts.with_segment(loader::SegmentAsk::Use(seg));
                        self.start_load_with(path, source, o);
                    } else {
                        self.segment_dialogs
                            .push_back(crate::segment_dialog::SegmentDialog::new(
                                path, source, extent, opts,
                            ));
                    }
                }
                JobOutcome::Done(Ok(JobResult::Loaded(l))) => {
                    self.add_document(*l);
                    match (follow, self.active) {
                        (Some(Follow::Ofdm(f)), Some(id)) => self.open_ofdm(id, Some(f)),
                        (
                            Some(Follow::Fsk {
                                levels,
                                br,
                                replace,
                            }),
                            Some(id),
                        ) => self.open_fsk_on_pd(id, levels, br, replace),
                        _ => {}
                    }
                }
                JobOutcome::Done(Ok(JobResult::Saved(p))) => {
                    self.status_msg = Some(format!("Saved {}", p.display()));
                }
                JobOutcome::Done(Ok(JobResult::SessionSaved(p))) => {
                    self.status_msg = Some(format!("Session saved: {}", p.display()));
                    self.session_path = Some(p);
                }
                JobOutcome::Done(Ok(JobResult::SessionChecked {
                    path,
                    session,
                    status,
                })) => self.session_checked(path, *session, status),
                JobOutcome::Done(Ok(JobResult::Reopened {
                    docs,
                    annotations,
                    failed,
                    wanted,
                    purpose,
                })) => self.finish_reopen(docs, annotations, failed, wanted, purpose),
                JobOutcome::Done(Ok(JobResult::LocatedChecked {
                    index,
                    path,
                    status,
                })) => self.located_checked(index, path, status),
                JobOutcome::Done(Ok(JobResult::Audio {
                    doc,
                    generation,
                    buf,
                    truncated,
                    device,
                })) => {
                    let current = generation == self.audio_gen
                        && self.play_req.is_some_and(|(d, _)| d == doc)
                        && self.graph.get(doc).is_some();
                    if current {
                        match Player::start(buf, &device) {
                            Ok(p) => {
                                self.player = Some((doc, p));
                                self.play_retries = 0;
                                if truncated {
                                    self.status_msg = Some(format!(
                                        "Playing the first {} minutes of the selection",
                                        audio::MAX_PLAY_SECS / 60.0
                                    ));
                                }
                            }
                            Err(audio::StartError::RateChanged)
                                if self.play_retries + 1 < MAX_PLAY_RETRIES =>
                            {
                                // The output device changed while preparing: prepare again.
                                self.play_retries += 1;
                                let retries = self.play_retries;
                                self.stop_playback();
                                self.play_retries = retries;
                                self.start_play(doc);
                            }
                            Err(audio::StartError::RateChanged) => {
                                self.play_req = None;
                                self.play_retries = 0;
                                self.errors.push(
                                    "Play: the audio device keeps changing its sample rate".into(),
                                );
                            }
                            Err(audio::StartError::Audio(e)) => {
                                self.play_req = None;
                                self.errors.push(format!("Play: {e}"));
                            }
                        }
                    }
                }
                JobOutcome::Done(Err(msg)) => self.errors.push(msg),
                JobOutcome::Cancelled => {}
                JobOutcome::Panicked(msg) => {
                    self.errors.push(format!("{label}: internal error: {msg}"))
                }
            }
        }
    }

    /// A PhasePlane / Harmonics job ended without a result.
    fn window_job_failed(&mut self, w: u64, kind: WinJob, msg: Option<String>) {
        // A superseded run (Break, then a parameter edit started a new one) ending late must
        // not touch the window: its state (Start / Break, error, result) follows the live run.
        if matches!(
            kind,
            WinJob::Demod | WinJob::Harmonics | WinJob::PpPreview | WinJob::PpQuality
        ) && live_win_job(&self.jobs, w, kind)
        {
            return;
        }
        if let Some(p) = self.phaseplanes.iter_mut().find(|p| p.id == w) {
            match kind {
                WinJob::Demod => {
                    p.computing = false;
                    if msg.is_some() {
                        p.error = msg.clone();
                        p.result = None;
                    }
                }
                WinJob::PpSpectrum => p.sp_computing = false,
                WinJob::PpPreview => p.preview_failed(msg.clone()),
                WinJob::PpQuality => p.quality_failed(msg.clone()),
                WinJob::Isd => p.isd_failed(msg.clone()),
                _ => {}
            }
        }
        if let Some(h) = self.harmonics.iter_mut().find(|h| h.id == w) {
            match kind {
                WinJob::Harmonics => {
                    h.computing = false;
                    if msg.is_some() {
                        h.error = msg;
                    }
                }
                WinJob::HarmLine => {
                    h.measuring = false;
                    if msg.is_some() {
                        h.error = msg;
                    }
                }
                _ => {}
            }
        }
    }

    fn push_win_job(&mut self, label: String, handle: JobHandle<JobValue>, win: u64, kind: WinJob) {
        // A newer request of the same kind supersedes the running one.
        if matches!(
            kind,
            WinJob::Demod
                | WinJob::Harmonics
                | WinJob::PpSpectrum
                | WinJob::PpPreview
                | WinJob::PpQuality
        ) {
            for j in self.jobs.iter().filter(|j| j.win == Some((win, kind))) {
                j.handle.cancel();
            }
        }
        self.jobs.push(PendingJob {
            label,
            handle,
            audio: false,
            spectrum: None,
            win: Some((win, kind)),
            follow: None,
        });
    }

    fn cancel_window_jobs(&self, win: u64) {
        for j in self
            .jobs
            .iter()
            .filter(|j| j.win.is_some_and(|(w, _)| w == win))
        {
            j.handle.cancel();
        }
    }

    /// Open a PhasePlane window on the V × H selection of `id` (P-1, P-2).
    fn open_phaseplane(&mut self, id: DocId) {
        let w = self.win_id();
        self.push_shared_to_doc(id, true);
        let Some(node) = self.graph.get(id) else {
            return;
        };
        let sel = node.selection;
        let guess = sel.freq.map_or(0.0, |(a, b)| (a + b) / 2.0);
        // Carrier / BR: values intrinsic to the signal (ISD output), else the session's Sc /
        // Br (the document's other values never override them), else the H markers' centre
        // and SA's default 33.33 (the demodulation then waits for a Br).
        let mut pp = PhasePlaneWin::new(
            w,
            id,
            node.title.clone(),
            sel,
            &node.params,
            &self.shared,
            guess,
        );
        apply_demod_hints(&mut pp, &node.op);
        self.phaseplanes.push(pp);
    }

    /// Open the Harmonics (X^N) window `<document>(q)` (H-1): carrier = centre of the H
    /// markers, N = 2; the first calculation runs at once.
    fn open_harmonics(&mut self, id: DocId, sel: Option<Selection>) {
        let w = self.win_id();
        let Some(node) = self.graph.get(id) else {
            return;
        };
        let sel = sel.unwrap_or(node.selection);
        let carrier = sel
            .freq
            .map(|(a, b)| (a + b) / 2.0)
            .or(node.params.carrier.map(|c| c.value))
            .unwrap_or(0.0);
        let title = format!("{}(q)", node.title);
        let mut h = HarmonicsWin::new(w, id, title, sel, carrier);
        h.info_default = self.info_default;
        // U-19: the (q) sonogram opens with the document window's display settings.
        h.inherit = self.views.get(&id).map(|v| v.sono.display_settings());
        self.harmonics.push(h);
    }

    /// Screenshot mode: `--demod KEY=VALUE` on the newest PhasePlane window.
    fn apply_startup_demod(&mut self) {
        let kv = std::mem::take(&mut self.startup_demod);
        let Some(w) = self.phaseplanes.last_mut() else {
            return;
        };
        let mut isd_task = None;
        let mut isd_steps: Option<usize> = None;
        let mut start = false;
        for (k, v) in kv {
            let num = v.parse::<f64>().ok();
            match k.as_str() {
                "fc" | "carrier" => w.params.carrier = num.unwrap_or(w.params.carrier),
                "br" => w.params.br = num.unwrap_or(w.params.br),
                "n" | "n_ary" | "nary" => w.params.n_ary = num.map_or(w.params.n_ary, |n| n as u32),
                "kind" | "constellation" => {
                    if let Some(c) = sa_analysis::phaseplane::ConstellationKind::parse(&v) {
                        w.params.kind = c;
                    }
                }
                "display" => {
                    if let Some(d) = Display::parse(&v) {
                        w.display = d;
                    }
                }
                "relative" => w.relative = v != "0" && v != "false",
                "pll" => {
                    if let Some(p) = sa_analysis::phaseplane::PllSpeed::parse(&v) {
                        w.params.pll = p;
                    }
                }
                "rrc" => w.params.rrc = num.filter(|a| *a > 0.0),
                // GitHub #27: the carrier range, Hz (0 = auto).
                "carrier_range" => {
                    if let Some(r) = num.filter(|r| r.is_finite() && *r >= 0.0) {
                        w.params.carrier_range = r;
                    }
                }
                "clock" => w.params.clock_recovery = v != "0" && v != "off",
                // The adaptive equalizer (P-46).
                "eq" => {
                    w.params.eq.enabled = !matches!(
                        v.to_ascii_lowercase().as_str(),
                        "0" | "off" | "false" | "no"
                    )
                }
                "eq_taps" => {
                    if let Some(n) = num.filter(|n| n.is_finite() && *n >= 0.0) {
                        w.params.eq.taps = sa_analysis::phaseplane::EqParams::odd_taps(n as u32);
                    }
                }
                "eq_mu" => {
                    if let Some(m) = num.filter(|m| m.is_finite() && *m > 0.0) {
                        w.params.eq.mu = m.min(sa_analysis::phaseplane::equalizer::EQ_MU_MAX);
                    }
                }
                // P-57: the equalizer's training (none, s4285).
                "eq_training" => {
                    w.params.eq.training = match v.to_ascii_lowercase().as_str() {
                        "s4285" | "stanag4285" => sa_analysis::phaseplane::EqTraining::S4285,
                        _ => sa_analysis::phaseplane::EqTraining::None,
                    }
                }
                "offset" => {
                    w.params.offset = match v.as_str() {
                        "on" => sa_analysis::phaseplane::OffsetMode::On,
                        "auto" => sa_analysis::phaseplane::OffsetMode::Auto,
                        _ => sa_analysis::phaseplane::OffsetMode::Off,
                    }
                }
                "mode" => {
                    w.mode = if v == "spectrum" {
                        PpMode::Spectrum
                    } else {
                        PpMode::Plane
                    }
                }
                "bits" => w.show_bits = v != "0",
                "isd" => {
                    w.isd.show = true;
                    match v.as_str() {
                        "xn" => (w.isd.params.am, w.isd.params.xn) = (false, true),
                        "both" => (w.isd.params.am, w.isd.params.xn) = (true, true),
                        _ => (w.isd.params.am, w.isd.params.xn) = (true, false),
                    }
                    isd_task = Some(true);
                }
                "isd_degree" | "degree" => w.isd.params.degree = num.map_or(4, |n| n as u32),
                "isd_steps" => isd_steps = num.map(|n| n as usize),
                "isd_blocks" => w.isd.params.blocks = num.map_or(30, |n| n as usize),
                "start_after_isd" => w.start_after_isd = v != "0" && v != "off",
                "isd_before" => w.isd.show_after = v == "0",
                "then_n" | "then_n_ary" => w.then_n_ary = num.map(|n| n as u32),
                "life" => w.life = v != "0" && v != "off",
                "nonstop" => {
                    w.continuous = v != "0" && v != "off";
                    w.params.passes = if w.continuous { 2 } else { 1 };
                }
                "run" => start = v != "0" && v != "off",
                _ => eprintln!("unknown --demod key '{k}'"),
            }
        }
        w.dirty = true;
        if start {
            // As the Start button: the Carrier / BR fields end on the tracked values.
            w.press_start();
        }
        if let Some(n) = isd_steps {
            // As pressing `Auto` n times (single steps), not "Run to convergence".
            w.isd_more_steps = n.saturating_sub(1);
            if w.isd.params.am == w.isd.params.xn && isd_task.is_none() {
                (w.isd.params.am, w.isd.params.xn) = (false, true);
            }
        }
        if isd_task.is_some() || isd_steps.is_some() {
            // As the panel builds a new session (improved on, the upper graph's window, P-55).
            let (p, _) = w.isd_session_params();
            let id = w.id;
            self.start_isd(
                id,
                if isd_steps.is_some() {
                    crate::loader::IsdTask::NewStep(p)
                } else {
                    crate::loader::IsdTask::NewAuto(p, 40)
                },
            );
        }
    }

    fn start_demod(&mut self, win: u64) {
        let Some(w) = self.phaseplanes.iter_mut().find(|w| w.id == win) else {
            return;
        };
        w.request += 1;
        // A fresh snapshot slot per job: a cancelled job cannot write into the next one's.
        w.live = crate::phaseplane_view::LiveTrack::default();
        let live = w.live.clone();
        // Run segment (P-43): the demodulation runs on that part only.
        let (req, sel, params, doc) = (w.request, w.demod_sel(), w.params, w.doc);
        w.demod_seg = w.segment;
        // Corr-ON: demodulate the corrected signal (the session is cheap to clone: shared
        // samples and the training span).
        w.demod_isd = w.corr_on();
        let corrected = w
            .demod_isd
            .and(w.isd.session.as_ref())
            .map(|s| Box::new(s.clone()));
        let Some(node) = self.graph.get(doc) else {
            return;
        };
        if let Err(m) = params.check(&node.signal) {
            w.computing = false;
            w.error = Some(m);
            w.result = None;
            return;
        }
        let signal = node.signal.clone();
        let label = if corrected.is_some() {
            format!("PhasePlane, ISD corrected ({})", short_title(&node.title))
        } else {
            format!("PhasePlane ({})", short_title(&node.title))
        };
        let h = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::run_demod(win, req, signal, sel, params, live, corrected, ctx)
        });
        self.push_win_job(label, h, win, WinJob::Demod);
    }

    fn start_isd(&mut self, win: u64, task: crate::loader::IsdTask) {
        let Some(w) = self.phaseplanes.iter_mut().find(|w| w.id == win) else {
            return;
        };
        let Some(node) = self.graph.get(w.doc) else {
            return;
        };
        let session = match task {
            crate::loader::IsdTask::Step | crate::loader::IsdTask::Auto(_) => {
                match &w.isd.session {
                    Some(s) => Some(Box::new(s.clone())),
                    None => return,
                }
            }
            _ => None,
        };
        w.isd.busy = true;
        w.isd.error = None;
        let (signal, sel) = (node.signal.clone(), w.sel);
        let label = format!("ISD corrector ({})", short_title(&node.title));
        let h = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::run_isd(win, signal, sel, session, task, ctx)
        });
        self.push_win_job(label, h, win, WinJob::Isd);
    }

    fn handle_pp(&mut self, win: u64, a: PpAction) {
        match a {
            PpAction::Demod => self.start_demod(win),
            PpAction::Spectrum => {
                let Some(w) = self.phaseplanes.iter().find(|w| w.id == win) else {
                    return;
                };
                let Some(node) = self.graph.get(w.doc) else {
                    return;
                };
                let (signal, sel) = (node.signal.clone(), w.sel);
                let label = format!("Spectrum ({})", short_title(&node.title));
                let h = sa_jobs::spawn(label.clone(), move |ctx| {
                    loader::run_pp_spectrum(win, signal, sel, ctx)
                });
                self.push_win_job(label, h, win, WinJob::PpSpectrum);
            }
            PpAction::Preview(params) => {
                let Some(w) = self.phaseplanes.iter().find(|w| w.id == win) else {
                    return;
                };
                let doc = w.doc;
                let Some(node) = self.graph.get(doc) else {
                    return;
                };
                let (signal, sel) = (node.signal.clone(), w.sel);
                let label = format!("PhasePlane graph ({})", short_title(&node.title));
                let h = sa_jobs::spawn(label.clone(), move |ctx| {
                    loader::run_pp_preview(win, doc, signal, sel, params, ctx)
                });
                self.push_win_job(label, h, win, WinJob::PpPreview);
            }
            PpAction::Quality(params) => {
                let Some(w) = self.phaseplanes.iter().find(|w| w.id == win) else {
                    return;
                };
                let doc = w.doc;
                let Some(node) = self.graph.get(doc) else {
                    return;
                };
                let (signal, sel) = (node.signal.clone(), w.sel);
                // Corr-ON (P-55): the curve of the corrected signal, as the plane shows it.
                let session = w.corr_on().and(w.isd.session.clone()).map(Box::new);
                let label = format!(
                    "PhasePlane quality ({}{})",
                    short_title(&node.title),
                    if session.is_some() { ", corrected" } else { "" }
                );
                let h = sa_jobs::spawn(label.clone(), move |ctx| {
                    loader::run_pp_quality(win, doc, signal, sel, params, session, ctx)
                });
                self.push_win_job(label, h, win, WinJob::PpQuality);
            }
            PpAction::SetMarkers(s, e) => {
                // P-42 / P-44: the document's V markers (an Undo step: `track_edits`).
                let Some(doc) = self.phaseplanes.iter().find(|w| w.id == win).map(|w| w.doc) else {
                    return;
                };
                if let Some(node) = self.graph.get_mut(doc) {
                    let len = node.signal.info.len;
                    let (s, e) = (s.min(len), e.min(len));
                    if e > s {
                        node.selection.time = Some((s, e));
                    }
                }
            }
            PpAction::Isd(t) => self.start_isd(win, t),
            PpAction::CancelDemod => {
                for j in self
                    .jobs
                    .iter()
                    .filter(|j| j.win == Some((win, WinJob::Demod)))
                {
                    j.handle.cancel();
                }
            }
            PpAction::IsdStop => {
                for j in self
                    .jobs
                    .iter()
                    .filter(|j| j.win == Some((win, WinJob::Isd)))
                {
                    j.handle.cancel();
                }
            }
            PpAction::IsdSave => {
                let Some(w) = self.phaseplanes.iter().find(|w| w.id == win) else {
                    return;
                };
                let (Some(s), Some(node)) = (&w.isd.session, self.graph.get(w.doc)) else {
                    return;
                };
                let session = Box::new(s.clone());
                let (doc, title, path, params) = (
                    w.doc,
                    node.title.clone(),
                    node.signal.info.source_path.clone(),
                    node.params,
                );
                let iq = node.signal.info.kind == SignalKind::Complex;
                let label = format!("ISD corrector → new window ({})", short_title(&title));
                let h = sa_jobs::spawn(label.clone(), move |ctx| {
                    loader::run_isd_output(doc, title, path, params, iq, session, ctx)
                });
                self.push_job(label, h);
            }
            PpAction::Harmonics => {
                if let Some(w) = self.phaseplanes.iter().find(|w| w.id == win) {
                    let (doc, sel) = (w.doc, w.sel);
                    self.open_harmonics(doc, Some(sel));
                }
            }
            PpAction::LoadDoc(id) => {
                let Some(node) = self.graph.get(id) else {
                    return;
                };
                let (title, sel, params) = (node.title.clone(), node.selection, node.params);
                let op = node.op.clone();
                if let Some(w) = self.phaseplanes.iter_mut().find(|w| w.id == win) {
                    let mut n = PhasePlaneWin::new(
                        win,
                        id,
                        title,
                        sel,
                        &params,
                        &self.shared,
                        sel.freq.map_or(w.params.carrier, |(a, b)| (a + b) / 2.0),
                    );
                    n.params = load_doc_params(&w.params, &w.hints, &n.params, &op);
                    n.display = w.display;
                    // An ISD output loaded into the window: re-timed and matched-filtered.
                    apply_demod_hints(&mut n, &op);
                    n.dirty = true;
                    n.request = w.request + 1;
                    *w = n;
                }
            }
            PpAction::BitViewer(bits, title) => {
                let doc = self.phaseplanes.iter().find(|w| w.id == win).map(|w| w.doc);
                let w = self.win_id();
                let mut b = crate::bits_view::BitWin::new(w, &title, bits);
                b.doc = doc;
                self.bitwins.push(b);
            }
            PpAction::SaveBits => {
                let src = self.source_files();
                let Some(w) = self.phaseplanes.iter_mut().find(|w| w.id == win) else {
                    return;
                };
                let Some(data) = w.bit_file() else {
                    return;
                };
                let ext = match w.bit_format {
                    sa_analysis::phaseplane::BitFormat::Bytes => "bin",
                    _ => "txt",
                };
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Save bit stream")
                    .set_file_name(format!("bits.{ext}"))
                    .save_file()
                {
                    if src.iter().any(|s| sa_io::same_file(&path, s)) {
                        self.errors
                            .push("Refusing to overwrite a source file".into());
                        return;
                    }
                    match std::fs::write(&path, data) {
                        Ok(()) => w.status = Some(format!("Saved {}", path.display())),
                        Err(e) => self.errors.push(format!("{}: {e}", path.display())),
                    }
                }
            }
        }
    }

    fn handle_harm(&mut self, win: u64, a: HarmonicsAction) {
        let Some(h) = self.harmonics.iter_mut().find(|h| h.id == win) else {
            return;
        };
        let doc = h.doc;
        match a {
            HarmonicsAction::Compute => {
                h.request += 1;
                h.computing = true;
                h.error = None;
                let (req, sel, (n, carrier, normalize)) = (h.request, h.sel, h.params());
                let Some(node) = self.graph.get(doc) else {
                    return;
                };
                let signal = node.signal.clone();
                let br = self.shared.br_at_open(&node.params);
                let label = format!("Harmonics X^{n} ({})", short_title(&node.title));
                let hd = sa_jobs::spawn(label.clone(), move |ctx| {
                    loader::run_involution(win, req, signal, sel, n, carrier, normalize, br, ctx)
                });
                self.push_win_job(label, hd, win, WinJob::Harmonics);
            }
            HarmonicsAction::Measure(qsel) => {
                let Some(q) = h.q.clone() else {
                    h.measuring = false;
                    return;
                };
                let q_request = h.q_request;
                let label = format!("Measurement of Freq X^{}", q.n);
                let hd = sa_jobs::spawn(label.clone(), move |ctx| {
                    loader::run_q_measure(win, q_request, q, qsel, ctx)
                });
                self.push_win_job(label, hd, win, WinJob::HarmLine);
            }
            HarmonicsAction::View(a) => self.handle_action(doc, *a),
        }
    }

    /// PhasePlane and Harmonics windows.
    fn analysis_windows(&mut self, ctx: &egui::Context, area: egui::Rect) {
        let docs: Vec<(DocId, String)> = self
            .graph
            .iter()
            .map(|n| (n.id, short_title(&n.title).to_string()))
            .collect();
        // Status bar: the module window under the pointer / on top (the doc windows set
        // `hovered` before).
        let under = ctx.pointer_hover_pos().and_then(|p| ctx.layer_id_at(p));
        let top = ctx.top_layer_id();
        let mut pp_actions = Vec::new();
        let shared_br = self.shared.br_set.then_some(self.shared.br);
        for (k, w) in self.phaseplanes.iter_mut().enumerate() {
            let off = 24.0 * (k % 6) as f32;
            let mut open = w.open;
            let Some(node) = self.graph.get_mut(w.doc) else {
                w.open = false;
                continue;
            };
            // SA's PhasePlane has a fixed size (spec §5.1): not resizable, not maximizable;
            // on a smaller screen the content scrolls.
            let wid = Id::unique(("phaseplane", w.id));
            let size = (crate::phaseplane_view::CONTENT + egui::vec2(24.0, 44.0))
                .min(area.size() - egui::vec2(8.0, 8.0));
            self.mdi.set_fixed_size(wid, size);
            let resp = self.mdi.show(
                ctx,
                wid,
                RichText::new(w.title()),
                &mut open,
                egui::Rect::from_min_size(
                    area.min + egui::vec2(area.width() * 0.04 + off, area.height() * 0.03 + off),
                    size,
                ),
                [320.0, 200.0],
                area,
                false,
                |ui| {
                    egui::ScrollArea::both()
                        .id_salt(("pp_scroll", w.id))
                        .auto_shrink([true, true])
                        .show(ui, |ui| {
                            w.session_br = shared_br;
                            w.sample_rate = node.signal.info.sample_rate;
                            w.doc_v = node.selection.time_clamped(node.signal.info.len);
                            for a in w.ui(ui, &node.params, &docs) {
                                pp_actions.push((w.id, a));
                            }
                        });
                },
            );
            // PhasePlane works on its document's signal: the status bar shows that one.
            status_target(
                resp.map(|r| r.response.layer_id),
                (under, top),
                StatusTarget::Doc(w.doc),
                (&mut self.hovered, &mut self.top_win),
            );
            w.open = open;
        }
        for w in self.phaseplanes.iter().filter(|w| !w.open) {
            self.cancel_window_jobs(w.id);
        }
        self.phaseplanes.retain(|w| w.open);
        for (w, a) in pp_actions {
            self.handle_pp(w, a);
        }
        let mut h_actions = Vec::new();
        let render_ok = self.render_state.is_some();
        let busy: Option<(String, f32)> = self
            .jobs
            .iter()
            .find(|j| !j.audio)
            .map(|j| (j.label.clone(), j.handle.progress()));
        let shared = self.shared;
        for (k, h) in self.harmonics.iter_mut().enumerate() {
            let off = 24.0 * (k % 6) as f32;
            let mut open = h.open;
            let resp = self.mdi.show(
                ctx,
                Id::unique(("harmonics", h.id)),
                RichText::new(&h.title),
                &mut open,
                egui::Rect::from_min_size(
                    area.min + egui::vec2(area.width() * 0.08 + off, area.height() * 0.1 + off),
                    egui::vec2(area.width() * 0.86, area.height() * 0.8),
                ),
                [560.0, 320.0],
                area,
                false,
                |ui| {
                    let busy = busy.as_ref().map(|(l, p)| (l.as_str(), *p));
                    for a in h.ui(ui, render_ok, busy, &shared) {
                        h_actions.push((h.id, a));
                    }
                },
            );
            status_target(
                resp.map(|r| r.response.layer_id),
                (under, top),
                StatusTarget::Harmonics(h.id),
                (&mut self.hovered, &mut self.top_win),
            );
            h.open = open;
        }
        let closed: Vec<(u64, Option<u64>)> = self
            .harmonics
            .iter()
            .filter(|h| !h.open)
            .map(|h| (h.id, h.model_id()))
            .collect();
        for (w, model) in closed {
            self.cancel_window_jobs(w);
            if let Some(m) = model {
                self.forget_model(m);
            }
        }
        self.harmonics.retain(|h| h.open);
        for (w, a) in h_actions {
            self.handle_harm(w, a);
        }
        self.m5_windows(ctx, area, (under, top));
        self.m6_windows(ctx, area, (under, top));
    }

    /// AOF, FSK demodulator, VMW and bit viewer windows (M5).
    /// Open an OFDM window on document `id` (its V × H selection, or `follow.sel` for a
    /// derived document, with the chain Find CT → ADP run automatically).
    fn open_ofdm(&mut self, id: DocId, follow: Option<OfdmFollow>) {
        let w = self.win_id();
        let Some(node) = self.graph.get(id) else {
            return;
        };
        let sel = follow.as_ref().map_or(node.selection, |f| f.sel);
        let mut win = crate::ofdm_view::OfdmWin::new(
            w,
            id,
            short_title(&node.title),
            node.signal.clone(),
            sel,
        );
        if let Some(info) = node.params.ofdm
            && info.valid_at(node.signal.info.sample_rate)
        {
            win.prefill(info);
        }
        if let Some(f) = follow {
            win.br_before = Some(f.br_before);
            win.tab = f.tab;
            win.set_assume_k(f.assume_k);
            win.set_auto(crate::ofdm_view::Auto::Adp);
        }
        self.ofdms.push(win);
    }

    /// OFDM windows (M6); `pointer`: the layers under the pointer and on top (status bar).
    fn m6_windows(
        &mut self,
        ctx: &egui::Context,
        area: egui::Rect,
        pointer: (Option<egui::LayerId>, Option<egui::LayerId>),
    ) {
        let mut acts = Vec::new();
        for (k, w) in self.ofdms.iter_mut().enumerate() {
            let mut open = w.open;
            let off = 24.0 * (k % 6) as f32;
            let rect = egui::Rect::from_min_size(
                area.min + egui::vec2(area.width() * 0.02 + off, area.height() * 0.03 + off),
                egui::vec2(area.width() * 0.96, area.height() * 0.94),
            );
            let resp = self.mdi.show(
                ctx,
                Id::unique(("ofdm", w.id)),
                RichText::new(&w.title),
                &mut open,
                rect,
                [760.0, 480.0],
                area,
                false,
                |ui| {
                    for a in w.ui(ui) {
                        acts.push((w.doc, a));
                    }
                },
            );
            status_target(
                resp.map(|r| r.response.layer_id),
                pointer,
                StatusTarget::Doc(w.doc),
                (&mut self.hovered, &mut self.top_win),
            );
            w.open = open;
        }
        self.ofdms
            .retain(|w| w.open && self.graph.get(w.doc).is_some());
        for (doc, a) in acts {
            use crate::ofdm_view::OfdmAction;
            match a {
                OfdmAction::SetParams {
                    br,
                    shift,
                    info,
                    carrier,
                } => {
                    // OFDM's ADP is a Br measurement too (last measurement wins).
                    self.shared.set_br(br);
                    if let Some(n) = self.graph.get_mut(doc) {
                        n.params.set_baud_rate(Some(br), sa_core::ParamSource::Adp);
                        n.params.set_shift(Some(shift), sa_core::ParamSource::Adp);
                        n.params
                            .set_carrier(Some(carrier), sa_core::ParamSource::Adp);
                        n.params.ofdm = Some(info);
                    }
                }
                OfdmAction::Shift { hz, br_before } => {
                    let Some(n) = self.graph.get(doc) else {
                        continue;
                    };
                    // The same V fragment; the H band moves with the signal.
                    let mut sel = Selection::default();
                    if let Some((a, b)) = n.selection.time {
                        sel = sel.with_time(a, b);
                    }
                    if let Some((lo, hi)) = n.selection.freq {
                        let sr = n.signal.info.sample_rate;
                        let (lo, hi) = (lo + hz, hi + hz);
                        let (lo, hi) = if n.signal.info.kind == sa_core::SignalKind::Real {
                            (lo.max(0.0), hi.min(sr / 2.0))
                        } else {
                            (lo, hi)
                        };
                        if hi > lo {
                            sel = sel.with_freq(lo, hi);
                        }
                    }
                    let mut op = Operation::new(OpKind::Shift);
                    op.params.hz = Some(hz);
                    let follow = OfdmFollow {
                        sel,
                        br_before,
                        tab: crate::ofdm_view::Tab::Adp,
                        assume_k: None,
                    };
                    self.start_op_follow(doc, op, OpenAs::Sonogram, Some(Follow::Ofdm(follow)));
                }
                OfdmAction::Resample {
                    sr,
                    br_before,
                    assume_k,
                } => {
                    let Some(n) = self.graph.get(doc) else {
                        continue;
                    };
                    // The V × H selection at the new rate.
                    let r = sr / n.signal.info.sample_rate;
                    let mut sel = Selection::default();
                    if let Some((a, b)) = n.selection.time {
                        let s = |x: usize| (x as f64 * r).round() as usize;
                        sel = sel.with_time(s(a), s(b));
                    }
                    if let Some((lo, hi)) = n.selection.freq {
                        sel = sel.with_freq(lo, hi);
                    }
                    let mut op = Operation::new(OpKind::Resample);
                    op.params.sr = Some(sr);
                    let follow = OfdmFollow {
                        sel,
                        br_before,
                        tab: crate::ofdm_view::Tab::Adp,
                        assume_k,
                    };
                    self.start_op_follow(doc, op, OpenAs::Sonogram, Some(Follow::Ofdm(follow)));
                }
            }
        }
    }

    /// AOF, FSK dem, bit viewer and OFDM windows; `pointer`: the layers under the pointer and
    /// on top (status bar).
    fn m5_windows(
        &mut self,
        ctx: &egui::Context,
        area: egui::Rect,
        pointer: (Option<egui::LayerId>, Option<egui::LayerId>),
    ) {
        let rect = |k: usize, fw: f32, fh: f32| {
            let off = 24.0 * (k % 6) as f32;
            egui::Rect::from_min_size(
                area.min
                    + egui::vec2(
                        area.width() * (1.0 - fw) / 2.0 + off,
                        area.height() * 0.04 + off,
                    ),
                egui::vec2(area.width() * fw, area.height() * fh),
            )
        };
        let mut aof_actions = Vec::new();
        for (k, w) in self.aofs.iter_mut().enumerate() {
            let mut open = w.open;
            let resp = self.mdi.show(
                ctx,
                Id::unique(("aof", w.id)),
                RichText::new(&w.title),
                &mut open,
                rect(k, 0.9, 0.9),
                [600.0, 360.0],
                area,
                false,
                |ui| {
                    for a in w.ui(ui) {
                        aof_actions.push((w.doc, a));
                    }
                },
            );
            status_target(
                resp.map(|r| r.response.layer_id),
                pointer,
                StatusTarget::Doc(w.doc),
                (&mut self.hovered, &mut self.top_win),
            );
            w.open = open;
        }
        self.aofs
            .retain(|w| w.open && self.graph.get(w.doc).is_some());
        for (doc, a) in aof_actions {
            if let Some(n) = self.graph.get_mut(doc) {
                match a {
                    crate::aof_view::AofAction::SetNary(k) => n.params.n_ary = Some(k),
                    crate::aof_view::AofAction::SetShift(s) => {
                        n.params.set_shift(Some(s), sa_core::ParamSource::Measured)
                    }
                }
            }
        }
        for (k, w) in self.multitones.iter_mut().enumerate() {
            w.poll_export(ctx);
            let mut open = w.open;
            let resp = self.mdi.show(
                ctx,
                Id::unique(("multitone", w.id)),
                RichText::new(&w.title),
                &mut open,
                rect(k, 0.9, 0.9),
                [640.0, 420.0],
                area,
                false,
                |ui| w.ui(ui),
            );
            status_target(
                resp.map(|r| r.response.layer_id),
                pointer,
                StatusTarget::Doc(w.doc),
                (&mut self.hovered, &mut self.top_win),
            );
            w.open = open;
        }
        self.multitones
            .retain(|w| w.open && self.graph.get(w.doc).is_some());
        let mut fsk_actions = Vec::new();
        for (k, w) in self.fsks.iter_mut().enumerate() {
            let mut open = w.open;
            let Some(node) = self.graph.get(w.doc) else {
                w.open = false;
                continue;
            };
            let params = node.params;
            let sel = node.selection;
            let resp = self.mdi.show(
                ctx,
                Id::unique(("fsk", w.id)),
                RichText::new(w.title()),
                &mut open,
                rect(k, 0.94, 0.92),
                [700.0, 460.0],
                area,
                false,
                |ui| {
                    for a in w.ui(ui, &params, &sel) {
                        fsk_actions.push((w.doc, w.id, a));
                    }
                },
            );
            // FSK dem works on its document's signal: the status bar shows that one.
            status_target(
                resp.map(|r| r.response.layer_id),
                pointer,
                StatusTarget::Doc(w.doc),
                (&mut self.hovered, &mut self.top_win),
            );
            w.open = open;
        }
        self.fsks.retain(|w| w.open);
        for (doc, win, a) in fsk_actions {
            match a {
                crate::fsk_view::FskAction::BitViewer(bits, title) => {
                    let w = self.win_id();
                    let mut b = crate::bits_view::BitWin::new(w, &title, bits);
                    b.doc = Some(doc);
                    self.bitwins.push(b);
                }
                crate::fsk_view::FskAction::Save(data, ext) => self.save_bytes(data, ext),
                crate::fsk_view::FskAction::PhaseDetector { levels, br } => {
                    self.fsk_phase_detector(doc, win, levels, br)
                }
            }
        }
        let mut text_saves = Vec::new();
        for (k, w) in self.bitwins.iter_mut().enumerate() {
            let mut open = w.open;
            let resp = self.mdi.show(
                ctx,
                Id::unique(("bits", w.id)),
                RichText::new(&w.title),
                &mut open,
                rect(k + 1, 0.85, 0.8),
                [420.0, 260.0],
                area,
                false,
                |ui| w.ui(ui),
            );
            // Bits of a demodulator: the status bar shows its document.
            if let Some(doc) = w.doc {
                status_target(
                    resp.map(|r| r.response.layer_id),
                    pointer,
                    StatusTarget::Doc(doc),
                    (&mut self.hovered, &mut self.top_win),
                );
            }
            w.open = open;
            text_saves.extend(w.take_save_request());
        }
        self.bitwins.retain(|w| w.open);
        for t in text_saves {
            self.save_text(t);
        }
        // Screenshot mode: the bit viewer of the newest demodulator once it has bits.
        if self.startup_bits
            && let Some(w) = self.fsks.last_mut()
            && w.is_settled()
            && let Some(bits) = w.bits_for_viewer()
        {
            self.startup_bits = false;
            let (title, doc) = (w.title(), w.doc);
            let id = self.win_id();
            let mut b = crate::bits_view::BitWin::new(id, &title, bits);
            b.doc = Some(doc);
            for (k, v) in self
                .startup_demod
                .iter()
                .filter(|(k, _)| crate::bits_view::BitWin::KV_KEYS.contains(&k.as_str()))
            {
                b.apply_kv(k, v);
            }
            self.bitwins.push(b);
        }
    }

    /// Save bytes (a bit stream) to a file chosen by the user; never over a source file.
    fn save_bytes(&mut self, data: Vec<u8>, ext: &str) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save bit stream")
            .set_file_name(format!("bits.{ext}"))
            .save_file()
        else {
            return;
        };
        self.write_export(&path, &data);
    }

    /// Save the decoded text of a bit viewer (D-33) to a file chosen by the user; never over
    /// a source file.
    fn save_text(&mut self, text: String) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save decoded text")
            .set_file_name("decoded.txt")
            .save_file()
        else {
            return;
        };
        self.write_export(&path, text.as_bytes());
    }

    /// `path` is one of the source files of the open documents (G-2: never written).
    fn is_source(&self, path: &Path) -> bool {
        self.source_hit(&[path.to_path_buf()]).is_some()
    }

    /// The source file of an open document (both files of a SigMF pair count) or the bit
    /// file of a bit viewer (D-33) that one of `targets` would overwrite (G-2).
    fn source_hit(&self, targets: &[PathBuf]) -> Option<PathBuf> {
        self.source_files()
            .into_iter()
            .find(|s| targets.iter().any(|t| sa_io::same_file(t, s)))
    }

    /// Files never written (G-2): the documents' sources and the bit viewers' bit files.
    fn source_files(&self) -> Vec<PathBuf> {
        self.graph
            .iter()
            .filter_map(|n| n.signal.info.source_path.as_deref())
            .flat_map(sa_io::sigmf::companion_paths)
            .chain(self.bitwins.iter().filter_map(|w| w.source.clone()))
            .collect()
    }

    /// Write an exported file (bit stream, CSV); never over a source file (G-2).
    fn write_export(&mut self, path: &Path, data: &[u8]) {
        if self.is_source(path) {
            self.errors
                .push("Refusing to overwrite a source file".into());
            return;
        }
        match std::fs::write(path, data) {
            Ok(()) => self.status_msg = Some(format!("Saved {}", path.display())),
            Err(e) => self.errors.push(format!("{}: {e}", path.display())),
        }
    }

    /// CSV exports asked for by the windows this frame (E-4).
    fn csv_exports(&mut self, ctx: &egui::Context) {
        for r in crate::export::take_csv_requests(ctx) {
            let Some(path) = rfd::FileDialog::new()
                .set_title("Export CSV")
                .add_filter("CSV", &["csv"])
                .set_file_name(format!("{}.csv", r.name))
                .save_file()
            else {
                continue;
            };
            let path = if path.extension().is_none() {
                path.with_extension("csv")
            } else {
                path
            };
            self.write_export(&path, r.csv.as_bytes());
        }
    }

    /// File › Export image… of window `id`: ask for the file, raise the window and save its
    /// content in a few frames (E-4).
    fn export_image(&mut self, _ctx: &egui::Context, id: Id) {
        let title = self.mdi.windows().iter().find(|w| w.id == id).map_or_else(
            || "window".to_string(),
            |w| short_title(&w.title).to_string(),
        );
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export image")
            .add_filter("PNG image", &["png"])
            .add_filter("PDF document", &["pdf"])
            .set_file_name(format!("{}.png", crate::export::sanitize(&title)))
            .save_file()
        else {
            return;
        };
        let path = if path.extension().is_none() {
            path.with_extension("png")
        } else {
            path
        };
        if self.is_source(&path) {
            self.errors
                .push("Refusing to overwrite a source file".into());
            return;
        }
        // The export reads the main window's pixels: a floating window is docked first.
        self.mdi.dock(id);
        self.mdi.request_raise(id);
        self.image_export.start(id, path);
    }

    /// Per-frame state of the command enabling rules (X-2).
    fn cmd_env(&self) -> CmdEnv {
        let mut env = CmdEnv {
            windows: self.mdi.windows().len(),
            playing: self.player.is_some()
                || self.play_req.is_some()
                || self.phaseplanes.iter().any(|w| w.playing),
            session: !self.graph.is_empty() || !self.history.closed.is_empty(),
            floating: self.mdi.any_floating(),
            ..CmdEnv::default()
        };
        // Off while windows are being reopened.
        if !self.history.busy() {
            (env.undo, env.redo) = self.undo_redo_labels();
        }
        if let Some(id) = self.active
            && let (Some(node), Some(v)) = (self.graph.get(id), self.views.get(&id))
        {
            env.document = true;
            env.sonogram = v.body == OpenAs::Sonogram;
            if env.sonogram {
                for c in commands::COMMANDS
                    .iter()
                    .filter(|c| c.needs == commands::Needs::Tool)
                {
                    if let Some(r) = v.sono.command_check(c.cmd, &node.signal, &node.selection) {
                        env.tools.insert(c.cmd, r);
                    }
                }
            }
        }
        env
    }

    /// Run a menu command / shortcut (X-2). The caller checked it with [`CmdEnv::check`].
    fn run_command(&mut self, ctx: &egui::Context, cmd: Command) {
        match cmd {
            Command::OpenFile => self.explorer.show(),
            Command::GenerateSignal => self.generator.open = true,
            Command::SaveAs => {
                if let Some(id) = self.active {
                    self.handle_action(id, ViewAction::SaveAs);
                }
            }
            Command::ExportImage => {
                if let Some(id) = self.mdi.top(ctx) {
                    self.export_image(ctx, id);
                }
            }
            Command::Exit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Command::PlayStop => self.play_stop(),
            Command::CloseWindow => {
                if let Some(id) = self.mdi.top(ctx) {
                    self.mdi.request_close(id);
                }
            }
            Command::CloseAllWindows => self.close_all(),
            Command::NextWindow | Command::PrevWindow => {
                if let Some(id) = self.mdi.cycle(ctx, cmd == Command::NextWindow) {
                    self.mdi.activate(ctx, id);
                }
            }
            // SA's cascading windows (G-10): the docked windows of the main window.
            Command::Tile
            | Command::Cascade
            | Command::TileHorizontally
            | Command::TileVertically
            | Command::ArrangeIcons
            | Command::MinimizeAll
            | Command::RestoreAll => {
                let ids = self.mdi.arrangeable(ctx);
                let area = self.doc_area;
                match cmd {
                    Command::Tile => self.mdi.tile(&ids, area),
                    Command::Cascade => self.mdi.cascade(&ids, area),
                    Command::TileHorizontally => self.mdi.tile_strips(&ids, area, true),
                    Command::TileVertically => self.mdi.tile_strips(&ids, area, false),
                    Command::ArrangeIcons => self.mdi.arrange_icons(&ids, area),
                    Command::MinimizeAll => self.mdi.minimize_all(&ids, area),
                    _ => self.mdi.restore_all(&ids),
                }
            }
            Command::FloatWindow => {
                if let Some(id) = self.mdi.float_target(ctx) {
                    self.mdi.toggle_float(ctx, id);
                }
            }
            Command::DockAll => self.mdi.dock_all(),
            Command::Maximize => {
                if let Some(id) = self.active {
                    self.mdi.toggle_max(ctx, doc_window_id(id));
                }
            }
            Command::KeyboardShortcuts => self.show_shortcuts = true,
            Command::Undo => {
                self.undo();
            }
            Command::Redo => {
                self.redo();
            }
            Command::OpenSession => self.open_session_dialog(),
            Command::SaveSession => {
                self.save_session_dialog();
            }
            Command::MarkersHelp => self.show_mouse_help = true,
            Command::About => self.show_about = true,
            Command::UserGuide => {
                let slug = self.help.current_slug();
                self.help.open_at(slug);
            }
            Command::ContextHelp => self.context_help(ctx),
            Command::TourFirstSteps | Command::TourPsk | Command::TourFsk | Command::TourOfdm => {
                if let Some(t) = crate::tour::TourId::ALL
                    .into_iter()
                    .find(|t| t.command() == cmd)
                {
                    self.start_tour(t);
                }
            }
            // T-25: any signal window (sonogram, WaveForm, VMW); no H markers needed.
            Command::MultitoneGrid => {
                if let Some(id) = self.active {
                    self.handle_action(id, ViewAction::Multitone);
                }
            }
            // View and Functions: the active sonogram window.
            _ => {
                let Some(id) = self.active else {
                    return;
                };
                let (Some(node), Some(v)) = (self.graph.get(id), self.views.get_mut(&id)) else {
                    return;
                };
                if v.body != OpenAs::Sonogram {
                    return;
                }
                if let Some(a) = v.sono.run_command(cmd, &node.signal, &node.selection) {
                    self.handle_action(id, a);
                }
            }
        }
    }

    /// Space: stop a PhasePlane demonstration (SA: "Space stops the demo"); otherwise stop
    /// the playback, or play the V fragment of the active window.
    fn play_stop(&mut self) {
        let demo = self.phaseplanes.iter().any(|w| w.playing);
        let mut acts = Vec::new();
        for w in self.phaseplanes.iter_mut().filter(|w| w.playing) {
            let mut a = Vec::new();
            w.press_break(&mut a);
            acts.extend(a.into_iter().map(|a| (w.id, a)));
        }
        for (w, a) in acts {
            self.handle_pp(w, a);
        }
        if demo {
            return;
        }
        if self.player.is_some() || self.play_req.is_some() {
            self.stop_playback();
        } else if let Some(id) = self.active
            && self
                .views
                .get(&id)
                .is_some_and(|v| v.body == OpenAs::Sonogram)
        {
            self.handle_action(id, ViewAction::Play);
        }
    }

    fn add_result(&mut self, doc: DocId, kind: ResultKind) {
        let Some(node) = self.graph.get(doc) else {
            return;
        };
        let (title, sr) = (node.title.clone(), node.signal.info.sample_rate);
        let id = self.win_id();
        self.results.push(ResultWin::new(id, doc, title, sr, kind));
    }

    fn apply_result(&mut self, a: ResultAction) {
        match a {
            // Adopting a measured value from a result window is a new measurement for the
            // session (last measurement wins).
            ResultAction::SetBr(doc, v, src) => {
                self.shared.set_br(v);
                if let Some(n) = self.graph.get_mut(doc) {
                    n.params.set_baud_rate(Some(v), src);
                }
            }
            ResultAction::SetCarrier(doc, v, src) => {
                self.shared.set_sc(v);
                if let Some(n) = self.graph.get_mut(doc) {
                    n.params.set_carrier(Some(v), src);
                }
            }
            // K-5: Classify's measured Br / carrier / n-Ary / shift into the document (G-5), one
            // Undo step; Br and carrier are also the session's last measurement.
            ResultAction::ApplyParams(doc, p) => {
                let Some(n) = self.graph.get_mut(doc) else {
                    return;
                };
                let before = n.params;
                let after = p.applied(&before);
                if after == before {
                    self.status_msg =
                        Some("Classify: the document already has these values".into());
                    return;
                }
                n.params = after;
                let label = format!("Classify parameters of {}", short_title(&n.title));
                self.history.push(crate::history::UndoEntry::Params {
                    doc,
                    change: Box::new(crate::history::ParamsChange::between(&before, &after)),
                    label,
                });
                if let Some((b, _)) = p.br {
                    self.shared.set_br(b);
                }
                if let Some(c) = p.carrier {
                    self.shared.set_sc(c);
                }
                self.status_msg = Some(format!("Classify: {} set", p.describe()));
            }
            // The segment / band Classify analysed as the document's markers (an Undo step:
            // `track_edits`).
            ResultAction::SetMarkers(doc, (s, e), band) => {
                if let Some(n) = self.graph.get_mut(doc) {
                    let len = n.signal.info.len;
                    let (s, e) = (s.min(len), e.min(len));
                    if e > s {
                        n.selection.time = Some((s, e));
                    }
                    if band.0.is_finite() && band.1.is_finite() && band.1 > band.0 {
                        n.selection.freq = Some(band);
                    }
                }
            }
        }
    }

    /// K-5 Tools ▸ Classify: the auto-classifier on the V × H selection of `id` (without
    /// markers, the automatic band / segment) as a cancellable background job; the report opens
    /// in a result window.
    pub(crate) fn start_classify(&mut self, id: DocId) {
        let Some(node) = self.graph.get(id) else {
            return;
        };
        let (signal, sel) = (node.signal.clone(), node.selection);
        let label = format!("Classify ({})", short_title(&node.title));
        let handle = sa_jobs::spawn(label.clone(), move |ctx| {
            loader::run_classify(id, signal, sel, ctx)
        });
        self.push_job(label, handle);
    }

    fn close_all(&mut self) {
        self.stop_playback();
        // Results of running jobs would land on windows that are gone: stop them (not the
        // writing of files: Save As / Save Session).
        for j in self.jobs.iter().filter(|j| !j.label.starts_with("Saving")) {
            j.handle.cancel();
        }
        self.spectra.clear();
        self.results.clear();
        // F-11: a restored session reads the annotations of its files again; nothing here is
        // needed for the documents that are gone.
        self.annotations.clear();
        for w in &self.phaseplanes {
            self.cancel_window_jobs(w.id);
        }
        for h in &self.harmonics {
            self.cancel_window_jobs(h.id);
            if let Some(m) = h.model_id() {
                self.forget_model(m);
            }
        }
        self.phaseplanes.clear();
        self.harmonics.clear();
        self.aofs.clear();
        self.multitones.clear();
        self.fsks.clear();
        self.bitwins.clear();
        self.ofdms.clear();
        for id in self.graph.ids() {
            self.forget_gpu(id);
        }
        self.graph.clear();
        self.views.clear();
        self.active = None;
        self.hovered = None;
        self.top_win = None;
        self.correct_br = None;
        self.wf_made.clear();
        // SA's full reset: the history (closed documents, Undo / Redo) goes too.
        self.history.clear();
        self.pending_bits.clear();
        reset_session(&mut self.shared, &mut self.mdi);
        self.colors.clear();
        self.tint_sig = None;
    }

    /// Release the GPU tiles of a closed document.
    fn forget_gpu(&self, id: DocId) {
        self.forget_model(id.0);
    }

    /// Release the GPU tiles of a sonogram model.
    fn forget_model(&self, model: u64) {
        if let Some(rs) = &self.render_state {
            sa_render::gpu::SonogramRenderer::remove_model(rs, model);
        }
    }

    /// Main menu (SA 6.2.x, help item215_2 / item215_3): File (Open file… — SA's own explorer
    /// with preview and Use options, 6.1.1.3+ — Demo…, Exit), Windows (CloseAllWindows; Tile,
    /// Cascade, Maximize), Options (Info by default, Size of start SA), Help; the functions
    /// this program has beyond SA are in Tools, which (X-2) also has the submenus Sonogram
    /// (zoom, Play / Stop, Info, ALC) and Lower toolbar (the toolbar functions with SA's
    /// numbers). The File / Windows / Help items, those submenus and their shortcuts come from
    /// [`commands::COMMANDS`].
    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let env = self.cmd_env();
        let mut clicked = None;
        // Screenshot mode: keep the requested menu open.
        if let Some(m) = self.startup_menu
            && let Some(id) = self.menu_ids.get(m.parent().unwrap_or(m.title()))
        {
            egui::Popup::open_id(ui.ctx(), id.with("popup"));
        }
        if self.startup_palette_menu
            && let Some(id) = self.menu_ids.get("Options")
        {
            egui::Popup::open_id(ui.ctx(), id.with("popup"));
        }
        let mut ids = Vec::new();
        let mut recent_pick = None;
        egui::MenuBar::new().ui(ui, |ui| {
            let r = ui.menu_button("File", |ui| {
                for c in commands::in_menu(Menu::File) {
                    if c.sep {
                        ui.separator();
                    }
                    if commands::menu_item(ui, c.cmd, &env) {
                        clicked = Some(c.cmd);
                    }
                    if c.cmd == Command::OpenFile {
                        // File ▸ Open Recent (U-31).
                        let recent = &self.settings.recent;
                        if let Some(Some(a)) = ui
                            .menu_button("Open Recent", |ui| recent.menu_items(ui))
                            .inner
                        {
                            recent_pick = Some(a);
                        }
                    }
                    if c.cmd != Command::GenerateSignal {
                        continue;
                    }
                    ui.menu_button("Demo...", |ui| {
                        for k in DemoKind::ALL {
                            if ui
                                .button(k.label())
                                .on_hover_text("Open a generated test signal (20 s, 8000 Hz)")
                                .clicked()
                            {
                                let label = format!("Demo: {}", k.label());
                                let h = sa_jobs::spawn(label.clone(), move |ctx| {
                                    loader::run_demo(k, ctx)
                                });
                                self.push_job(label, h);
                                ui.close();
                            }
                        }
                    });
                }
            });
            ids.push(("File", r.response.id));
            let mut activate = None;
            let r = ui.menu_button("Windows", |ui| {
                for c in commands::in_menu(Menu::Windows) {
                    if c.sep {
                        ui.separator();
                    }
                    if commands::menu_item(ui, c.cmd, &env) {
                        clicked = Some(c.cmd);
                    }
                }
                activate = self.window_list(ui);
            });
            if let Some(id) = activate {
                self.mdi.activate(ui.ctx(), id);
            }
            ids.push(("Windows", r.response.id));
            let r = ui.menu_button("Options", |ui| {
                self.window_options(ui);
                ui.menu_button("Info by default", |ui| {
                    for (on, label) in [(true, "On"), (false, "Off")] {
                        if ui
                            .radio(self.info_default == on, label)
                            .on_hover_text(
                                "Show the Info overlay in every sonogram window and in new \
                                 Harmonics and WF windows (remembered)",
                            )
                            .clicked()
                        {
                            self.choose_info_default(on);
                            ui.close();
                        }
                    }
                });
                ui.separator();
                self.busy_options(ui);
                ui.separator();
                ui.menu_button("Size of start SA", |ui| {
                    for (w, h) in [
                        (800.0, 600.0),
                        (1024.0, 768.0),
                        (1280.0, 800.0),
                        (1600.0, 1000.0),
                    ] {
                        if ui.button(format!("{w} x {h}")).clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(
                                egui::vec2(w, h),
                            ));
                            ui.close();
                        }
                    }
                    if ui.button("Full screen").clicked() {
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                        ui.close();
                    }
                    ui.label(
                        RichText::new("Applies now (not remembered between sessions)")
                            .weak()
                            .small(),
                    );
                });
            });
            ids.push(("Options", r.response.id));
            let force = self
                .startup_menu
                .filter(|m| matches!(m, Menu::Sonogram | Menu::LowerToolbar));
            let r = self.tools_menu(ui, &env, &mut clicked, force);
            ids.push(("Tools", r.id));
            let force_tours = self.startup_menu == Some(Menu::Tours);
            let r = ui.menu_button("Help", |ui| {
                for c in commands::in_menu(Menu::Help) {
                    if c.sep {
                        ui.separator();
                    }
                    if commands::menu_item(ui, c.cmd, &env) {
                        clicked = Some(c.cmd);
                    }
                    // Help ▸ Tours ▸ … under the help items (X-1).
                    if c.cmd != Command::ContextHelp {
                        continue;
                    }
                    if force_tours {
                        let next = ui.next_auto_id();
                        egui::containers::menu::MenuState::from_ui(ui, |st, _| {
                            st.open_item =
                                Some(egui::containers::menu::SubMenu::id_from_widget_id(next));
                        });
                    }
                    ui.menu_button(Menu::Tours.title(), |ui| {
                        for c in commands::in_menu(Menu::Tours) {
                            if commands::menu_item(ui, c.cmd, &env) {
                                clicked = Some(c.cmd);
                            }
                        }
                    });
                }
                ui.separator();
                self.show_tooltips_item(ui);
            });
            ids.push(("Help", r.response.id));
        });
        self.menu_ids.extend(ids);
        if let Some(c) = clicked {
            self.run_command(&ui.ctx().clone(), c);
        }
        if let Some(a) = recent_pick {
            self.recent_action(a);
        }
    }

    /// The open windows at the bottom of the Windows menu (G-10): number, colour of the file,
    /// title, "floating"; the topmost is selected. Returns the window clicked.
    fn window_list(&self, ui: &mut egui::Ui) -> Option<Id> {
        let wins = self.mdi.windows();
        if wins.is_empty() {
            return None;
        }
        ui.separator();
        let top = self.mdi.top(ui.ctx());
        let mut chosen = None;
        const MAX: usize = 40;
        for (k, w) in wins.iter().enumerate().take(MAX) {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                if let Some(c) = self.mdi.tint(w.id) {
                    ui.painter().rect_filled(r, 2.0, c);
                }
                let title: String = if w.title.chars().count() > 60 {
                    format!("{}…", w.title.chars().take(60).collect::<String>())
                } else {
                    w.title.clone()
                };
                let label = format!(
                    "{} {title}{}",
                    k + 1,
                    if w.floating { "  (floating)" } else { "" }
                );
                if ui
                    .selectable_label(top == Some(w.id), label)
                    .on_hover_text("Bring this window to the front")
                    .clicked()
                {
                    chosen = Some(w.id);
                    ui.close();
                }
            });
        }
        if wins.len() > MAX {
            ui.label(RichText::new(format!("… {} more", wins.len() - MAX)).weak());
        }
        chosen
    }

    /// Options ▸ New windows and Colour windows by file (G-10), Theme and Bright icons
    /// (U-12), Markers stay on screen when scrolling (U-13), Show scales (U-21), remembered
    /// between runs.
    fn window_options(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        ui.menu_button("New windows", |ui| {
            for (max, label, tip) in [
                (
                    true,
                    "Maximized",
                    "A new window fills the main window (Restore gives its cascaded place)",
                ),
                (
                    false,
                    "Cascaded",
                    "A new window opens at normal size, cascaded over the others (as in SA)",
                ),
            ] {
                if ui
                    .radio(self.mdi.open_maximized == max, label)
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.mdi.open_maximized = max;
                    self.settings.new_windows_maximized = max;
                    changed = true;
                    ui.close();
                }
            }
        });
        if ui
            .checkbox(&mut self.file_colors_on, "Colour windows by file")
            .on_hover_text(
                "Frame and title bar of every window in the colour of its source file (the \
                 windows made from it share it); also in the History panel",
            )
            .changed()
        {
            self.settings.file_colors = self.file_colors_on;
            changed = true;
        }
        ui.menu_button("Theme", |ui| {
            let now = ui.ctx().options(|o| o.theme_preference);
            for (choice, label) in ThemeChoice::ALL {
                let tip = match choice {
                    ThemeChoice::System => "Follow the system's light / dark setting",
                    ThemeChoice::Light => "Dark text on light windows",
                    ThemeChoice::Dark => "Light text on dark windows",
                };
                if ui
                    .radio(now == choice.preference(), label)
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.choose_theme(ui.ctx(), choice);
                    changed = true;
                    ui.close();
                }
            }
        });
        let mut bright = crate::ui_kit::bright_icons(ui.ctx());
        if ui
            .checkbox(&mut bright, "Bright icons")
            .on_hover_text("Brighter toolbar buttons (face and drawing) in every window")
            .changed()
        {
            self.choose_bright_icons(ui.ctx(), bright);
            changed = true;
        }
        let mut on_screen = crate::plot_util::markers_on_screen(ui.ctx());
        if ui
            .checkbox(&mut on_screen, "Markers stay on screen when scrolling")
            .on_hover_text(
                "As in SA: scrolling the time axis (scroll bar, wheel, drag) keeps the V markers \
                 at their place on the screen; the signal slides under them and dT stays. A \
                 right-clicked (red, fixed) marker keeps its time. Off: the markers keep their \
                 times and move with the signal",
            )
            .changed()
        {
            self.choose_markers_on_screen(ui.ctx(), on_screen);
            changed = true;
        }
        let mut scales = crate::scales::show_scales(ui.ctx());
        if ui
            .checkbox(&mut scales, "Show scales")
            .on_hover_text(
                "X / Y scales (axes with values) in the WaveForm and ACF / CCF windows: time or \
                 lag under the plot, amplitude (Hz after the phase detector) or correlation left \
                 of it. The sonogram, Harmonics and Spectrum windows always have theirs",
            )
            .changed()
        {
            self.choose_show_scales(ui.ctx(), scales);
            changed = true;
        }
        let mut notes = crate::annotations_view::show_annotations(ui.ctx());
        if ui
            .checkbox(&mut notes, "Show annotations")
            .on_hover_text(
                "SigMF annotations (core:label, time span and frequency edges of the .sigmf-meta) \
                 as outlined, labelled rectangles on the sonogram and shaded bands on the \
                 Spectrum; hover a rectangle for its details. Kept by Copy, filters, Resample and \
                 Shift; the other operations make windows without them",
            )
            .changed()
        {
            self.choose_show_annotations(ui.ctx(), notes);
            changed = true;
        }
        let mut drag = crate::ui_kit::drag_values(ui.ctx());
        if ui
            .checkbox(&mut drag, "Drag to change values")
            .on_hover_text(
                "A horizontal drag on a numeric field changes its value. Off: values change only \
                 by typing, the wheel over a digit, or Up / Down while editing (Left / Right \
                 pick the digit); a click still opens the field for typing",
            )
            .changed()
        {
            self.choose_drag_values(ui.ctx(), drag);
            changed = true;
        }
        ui.menu_button("Cursor marks", |ui| {
            let now = crate::marker_tri::mark_size();
            for (choice, label) in crate::marker_tri::MarkSize::ALL {
                let tip = match choice {
                    crate::marker_tri::MarkSize::Normal => {
                        "Small plain triangles on the markers and cursors (as in SA)"
                    }
                    crate::marker_tri::MarkSize::Large => {
                        "Triangles twice as large with an outline in the complementary colour, \
                         easier to see and to grab"
                    }
                };
                if ui.radio(now == choice, label).on_hover_text(tip).clicked() {
                    self.choose_cursor_marks(choice);
                    changed = true;
                    ui.close();
                }
            }
        });
        if self.startup_palette_menu {
            // Screenshot mode: keep the submenu open.
            let next = ui.next_auto_id();
            egui::containers::menu::MenuState::from_ui(ui, |st, _| {
                st.open_item = Some(egui::containers::menu::SubMenu::id_from_widget_id(next));
            });
        }
        ui.menu_button("Default palette", |ui| {
            if self.default_palette_menu(ui) {
                changed = true;
                ui.close();
            }
        });
        if changed && self.persist_settings {
            self.settings.save();
        }
        ui.separator();
    }

    /// Options ▸ Default palette (U-35): the palette of new sonogram windows and of new VMW
    /// rasters (Auto (SA): the V-14 rule). True when a choice was made.
    fn default_palette_menu(&mut self, ui: &mut egui::Ui) -> bool {
        let mut picked = false;
        ui.label(egui::RichText::new("Sonogram").strong())
            .on_hover_text(
                "Palette of newly opened sonogram windows. A window made from another one \
                 keeps its source's palette (U-19); sessions keep their saved palettes",
            );
        let now = crate::palette_defaults::sonogram();
        for p in sa_render::Palette::ALL {
            if ui
                .radio(now == p, p.name())
                .on_hover_text(palette_tip(p))
                .clicked()
            {
                self.choose_sonogram_palette(p);
                picked = true;
            }
        }
        ui.separator();
        ui.label(egui::RichText::new("VMW").strong()).on_hover_text(
            "Palette of newly opened VMW rasters; sessions keep their saved palettes",
        );
        let now = crate::palette_defaults::vmw();
        for p in std::iter::once(None).chain(sa_render::Palette::ALL.map(Some)) {
            let tip = match p {
                None => {
                    "As in SA: SA red for an amplitude or any other source, SA violet for a \
                     phase-detector output (Hz)"
                }
                Some(p) => palette_tip(p),
            };
            if ui
                .radio(now == p, crate::palette_defaults::vmw_label(p))
                .on_hover_text(tip)
                .clicked()
            {
                self.choose_vmw_palette(p);
                picked = true;
            }
        }
        picked
    }

    /// Options ▸ Default palette ▸ Sonogram (U-35): new sonogram windows open with `p`
    /// (open windows keep theirs); remembered.
    pub(crate) fn choose_sonogram_palette(&mut self, p: sa_render::Palette) {
        crate::palette_defaults::set_sonogram(p);
        self.settings.sonogram_palette = p;
    }

    /// Options ▸ Default palette ▸ VMW (U-35): new VMW rasters open with `p` (`None`: Auto
    /// (SA), V-14); open ones keep theirs; remembered.
    pub(crate) fn choose_vmw_palette(&mut self, p: Option<sa_render::Palette>) {
        crate::palette_defaults::set_vmw(p);
        self.settings.vmw_palette = p;
    }

    /// Options ▸ Cursor marks (U-34): every window draws and grabs its marker triangles in
    /// `size` from the next frame; remembered.
    pub(crate) fn choose_cursor_marks(&mut self, size: crate::marker_tri::MarkSize) {
        crate::marker_tri::set_mark_size(size);
        self.settings.cursor_marks = size;
    }

    /// A file or session was opened: it goes to the top of File ▸ Open Recent (U-31).
    pub(crate) fn note_recent(&mut self, path: &Path) {
        if self.settings.recent.add(path) && self.persist_settings {
            self.settings.save();
        }
    }

    /// An entry or `Clear list` of an Open Recent list (File menu, the explorer's Recent ▾).
    pub(crate) fn recent_action(&mut self, a: crate::recent::RecentAction) {
        match a {
            crate::recent::RecentAction::Clear => {
                self.settings.recent.clear();
                if self.persist_settings {
                    self.settings.save();
                }
            }
            crate::recent::RecentAction::Open(p) => self.open_recent(p),
        }
    }

    /// Open an Open Recent entry the way it was opened before: a session as File ▸ Open
    /// Session (asking first when windows are open), a file as a drop does (its header, a
    /// raw extension or sidecar; a file that needs Use options goes to the explorer). A missing
    /// file asks whether to remove it from the list.
    pub(crate) fn open_recent(&mut self, path: PathBuf) {
        if !path.is_file() {
            self.recent_missing = Some(path);
            return;
        }
        self.explorer.open = false;
        if crate::recent::is_session(&path) {
            if self.graph.is_empty() && self.history.closed.is_empty() {
                self.open_session(path);
            } else {
                self.confirm_open = Some(path);
            }
        } else {
            self.open_wav(path);
        }
    }

    /// "File not found" for an Open Recent entry: Remove from list / Keep.
    fn recent_missing_modal(&mut self, ctx: &egui::Context) {
        let Some(path) = self.recent_missing.clone() else {
            return;
        };
        let (mut remove, mut keep) = (false, false);
        egui::Modal::new(Id::unique("recent_missing")).show(ctx, |ui| {
            ui.set_max_width(520.0);
            ui.heading("File not found");
            ui.label(format!(
                "{} does not exist any more (moved, renamed or on a drive that is not \
                 connected). Remove it from the Open Recent list?",
                path.display()
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                remove = ui.button("Remove from list").clicked();
                keep = ui
                    .button("Keep")
                    .on_hover_text("Keep the entry (the file may come back)")
                    .clicked();
            });
        });
        if remove || keep {
            self.resolve_recent_missing(remove);
        }
    }

    /// The answer to "File not found": remove the entry from Open Recent, or keep it.
    pub(crate) fn resolve_recent_missing(&mut self, remove: bool) {
        let Some(path) = self.recent_missing.take() else {
            return;
        };
        if remove && self.settings.recent.remove(&path) && self.persist_settings {
            self.settings.save();
        }
    }

    /// Give the windows the filter rows remembered in the settings (U-32, GitHub #29).
    pub(crate) fn apply_remembered_filters(&self) {
        crate::wave_view::remember_wf_filter(&self.ctx, self.settings.wf_filter);
        crate::fsk_view::remember_fsk_filter(&self.ctx, self.settings.fsk_filter);
        crate::wave_view::remember_wf_sum(&self.ctx, self.settings.wf_sum);
    }

    /// The last used filter rows changed in a window (U-32): remember them in the settings
    /// (written once the pointer is released, not on every frame of a slider drag).
    pub(crate) fn sync_remembered_filters(&mut self, ctx: &egui::Context) {
        let wf = crate::wave_view::remembered_wf_filter(ctx);
        let fsk = crate::fsk_view::remembered_fsk_filter(ctx);
        let sum = crate::wave_view::remembered_wf_sum(ctx);
        if (wf, fsk, sum)
            == (
                self.settings.wf_filter,
                self.settings.fsk_filter,
                self.settings.wf_sum,
            )
            || ctx.input(|i| i.pointer.any_down())
        {
            return;
        }
        self.settings.wf_filter = wf;
        self.settings.fsk_filter = fsk;
        self.settings.wf_sum = sum;
        if self.persist_settings {
            self.settings.save();
        }
    }

    /// Options ▸ Info by default: switch the Info overlay of every sonogram window (new
    /// Harmonics and WF windows follow it) and remember the choice in settings.json. Only
    /// this menu (and `--show info-overlay` for one run) sets it; sessions do not.
    pub(crate) fn choose_info_default(&mut self, on: bool) {
        self.info_default = on;
        for v in self.views.values_mut() {
            v.sono.info_on = on;
        }
        for h in &mut self.harmonics {
            h.info_default = on;
        }
        self.settings.info_default = on;
        if self.persist_settings {
            self.settings.save();
        }
    }

    /// Help ▸ Show tooltips (U-36, GitHub #37): the checkable item that switches every hover
    /// tooltip of the program on or off at once; remembered in settings.json.
    fn show_tooltips_item(&mut self, ui: &mut egui::Ui) {
        let mut on = crate::tooltips::show_tooltips(ui.ctx());
        if ui
            .checkbox(&mut on, "Show tooltips")
            .on_hover_text(
                "Hover tooltips on the menus, toolbars and windows. The read-outs of the \
                 plots (cursor time / frequency, markers) are always shown",
            )
            .changed()
        {
            self.choose_show_tooltips(ui.ctx(), on);
        }
    }

    /// Help ▸ Show tooltips (U-36): apply now and remember it.
    pub(crate) fn choose_show_tooltips(&mut self, ctx: &egui::Context, on: bool) {
        crate::tooltips::set_show_tooltips(ctx, on);
        self.settings.show_tooltips = on;
        if self.persist_settings {
            self.settings.save();
        }
    }

    /// Options ▸ Theme (U-12): apply `choice` now and remember it (also over a `--theme` of
    /// this run).
    fn choose_theme(&mut self, ctx: &egui::Context, choice: ThemeChoice) {
        ctx.set_theme(choice.preference());
        self.settings.theme = choice;
    }

    /// Options ▸ Bright icons (U-12): switch every toolbar now and remember it.
    fn choose_bright_icons(&mut self, ctx: &egui::Context, on: bool) {
        crate::ui_kit::set_bright_icons(ctx, on);
        self.settings.bright_icons = on;
    }

    /// Options ▸ Markers stay on screen when scrolling (U-13): every time plot follows it at
    /// once; remembered.
    pub(crate) fn choose_markers_on_screen(&mut self, ctx: &egui::Context, on: bool) {
        crate::plot_util::set_markers_on_screen(ctx, on);
        self.settings.markers_on_screen = on;
    }

    /// Options ▸ Show scales (U-21): every WF / ACF / CCF window shows or hides its scales at
    /// once; remembered.
    pub(crate) fn choose_show_scales(&mut self, ctx: &egui::Context, on: bool) {
        crate::scales::set_show_scales(ctx, on);
        self.settings.show_scales = on;
    }

    /// Options ▸ Show annotations (F-11): every sonogram and Spectrum window draws or hides
    /// the SigMF annotations at once; remembered.
    pub(crate) fn choose_show_annotations(&mut self, ctx: &egui::Context, on: bool) {
        crate::annotations_view::set_show_annotations(ctx, on);
        self.settings.show_annotations = on;
    }

    /// Options ▸ Drag to change values (U-39, GitHub #47): every numeric control follows it at
    /// once; remembered.
    pub(crate) fn choose_drag_values(&mut self, ctx: &egui::Context, on: bool) {
        crate::ui_kit::set_drag_values(ctx, on);
        self.settings.drag_values = on;
    }

    /// Tools: the functions of this program that SA does not have (on the active window).
    /// The Tools ▸ Sonogram / Lower toolbar submenus come first (X-2); `force`: screenshot
    /// mode keeps that submenu open. Returns the menu button's response.
    fn tools_menu(
        &mut self,
        ui: &mut egui::Ui,
        env: &CmdEnv,
        clicked: &mut Option<Command>,
        force: Option<Menu>,
    ) -> egui::Response {
        ui.menu_button("Tools", |ui| {
            // X-3 (SA has no undo): operations, closed windows, marker / setting edits.
            for c in commands::in_menu(Menu::Tools) {
                if commands::menu_item(ui, c.cmd, env) {
                    *clicked = Some(c.cmd);
                }
            }
            ui.separator();
            for m in [Menu::Sonogram, Menu::LowerToolbar] {
                if force == Some(m) {
                    let next = ui.next_auto_id();
                    egui::containers::menu::MenuState::from_ui(ui, |st, _| {
                        st.open_item =
                            Some(egui::containers::menu::SubMenu::id_from_widget_id(next));
                    });
                }
                ui.menu_button(m.title(), |ui| {
                    for c in commands::in_menu(m) {
                        if c.sep {
                            ui.separator();
                        }
                        if commands::menu_item(ui, c.cmd, env) {
                            *clicked = Some(c.cmd);
                        }
                    }
                });
            }
            ui.separator();
            let active = self.active;
            let has = active.is_some_and(|id| self.views.contains_key(&id));
            if ui
                .add_enabled(
                    crate::spectrum_view::spectrum_check(has).is_ok(),
                    egui::Button::new("Spectrum"),
                )
                .on_hover_text(crate::spectrum_view::SPECTRUM_TIP)
                .clicked()
                && let Some(id) = active
            {
                self.handle_action(id, ViewAction::Spectrum);
                ui.close();
            }
            if ui
                .add_enabled(has, egui::Button::new("X^N: suggest n-Ary"))
                .on_hover_text(
                    "Try N = 2, 3, 4, 6, 8, 12, 16 on the V × H selection and suggest the n-Ary \
                     (smallest N with a clear line; a first line at 12 means QAM); sets the \
                     document's n-Ary for PhasePlane. Uses the measured Br for the band centre \
                     and warns when several lines compete for the carrier",
                )
                .clicked()
                && let Some(id) = active
                && let Some(node) = self.graph.get(id)
            {
                let (signal, sel) = (node.signal.clone(), node.selection);
                let br = self.shared.br_at_open(&node.params);
                let label = format!("X^N auto ({})", short_title(&node.title));
                let h = sa_jobs::spawn(label.clone(), move |ctx| {
                    loader::run_harmonics_auto(id, signal, sel, br, ctx)
                });
                self.push_job(label, h);
                ui.close();
            }
            if ui
                .add_enabled(has, egui::Button::new("Classify"))
                .on_hover_text(CLASSIFY_TIP)
                .clicked()
                && let Some(id) = active
            {
                self.start_classify(id);
                ui.close();
            }
            ui.separator();
            if let Some(v) = active.and_then(|id| self.views.get_mut(&id)) {
                let (edge, tip) = v.sono.edge();
                let sr = v.sono.view.full_freq().1.abs().max(1.0) * 2.0;
                ui.horizontal(|ui| {
                    ui.label("Edge").on_hover_text(&tip);
                    let mut e = edge;
                    if ui
                        .add(
                            crate::ui_kit::NumDrag::new(&mut e)
                                .range(sr * 1e-6..=sr / 4.0)
                                .speed(0.1)
                                .max_decimals(3)
                                .suffix(" Hz"),
                        )
                        .on_hover_text(&tip)
                        .changed()
                    {
                        v.sono.edge_hz = Some(e);
                    }
                    if ui
                        .add(egui::Button::selectable(v.sono.edge_hz.is_none(), "auto").small())
                        .on_hover_text("Edge = 2 × the sonogram bin width (follows SizeFFT)")
                        .clicked()
                    {
                        v.sono.edge_hz = None;
                    }
                });
                ui.checkbox(&mut v.sono.show_waveform, "Waveform strip")
                    .on_hover_text("Show the waveform strip under the sonogram");
                ui.menu_button("Palette", |ui| {
                    for p in sa_render::Palette::ALL {
                        ui.radio_value(&mut v.sono.palette, p, p.name());
                    }
                });
            } else {
                ui.add_enabled(false, egui::Button::new("Edge, waveform strip, palette"));
            }
            ui.separator();
            ui.checkbox(&mut self.show_signal_info, "Signal info");
            ui.checkbox(&mut self.show_history, "History");
            if ui
                .button("Open bit stream...")
                .on_hover_text("Bit stream viewer (D-30): 0/1 text, HEX with x, or bytes")
                .clicked()
                && let Some(p) = rfd::FileDialog::new()
                    .set_title("Open bit stream")
                    .pick_file()
            {
                match std::fs::read(&p) {
                    Ok(d) => {
                        let w = self.win_id();
                        let mut b = crate::bits_view::BitWin::from_file(w, &Self::file_name(&p), d);
                        b.source = Some(p.clone());
                        self.bitwins.push(b);
                    }
                    Err(e) => self.errors.push(format!("{}: {e}", p.display())),
                }
                ui.close();
            }
        })
        .response
    }

    /// Main status bar (SA 6.0.7.0): `SamplingRate = …` | `BitPerSample = …` | the full path
    /// of the original file of the window under the pointer (else the active one); then
    /// messages and the running processes.
    fn status_bar(&mut self, ui: &mut egui::Ui) {
        // The jobs and playback take their place at the right first; the file's figures and
        // path get the rest and are cut short (…) instead of running under them (GitHub #26:
        // an ISD corrector and a PhasePlane job at once overlapped the path).
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.status_jobs(ui);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    self.status_file(ui);
                });
            });
        });
    }

    /// Left part of the status bar: rate, bits and path of the window under the pointer.
    fn status_file(&mut self, ui: &mut egui::Ui) {
        let target = self
            .hovered
            .or(self.top_win)
            .or(self.active.map(StatusTarget::Doc));
        // A Harmonics (q) window: its own rate, 32-bit float, the original's path.
        let q = match target {
            Some(StatusTarget::Harmonics(w)) => self
                .harmonics
                .iter()
                .find(|h| h.id == w)
                .and_then(|h| h.q.clone()),
            _ => None,
        };
        let doc = match target {
            Some(StatusTarget::Doc(id)) => Some(id),
            _ => None,
        };
        if let Some(q) = q {
            let info = &q.signal.info;
            ui.label(format!(
                "SamplingRate = {}",
                crate::info_overlay::num(info.sample_rate, 6)
            ));
            ui.separator();
            ui.label("BitPerSample = 32 (float)");
            ui.separator();
            ui.label(
                info.source_path
                    .as_ref()
                    .map(|p| format!("{}(q)", p.display()))
                    .unwrap_or_else(|| info.source.clone()),
            );
        } else if let Some(node) = doc.and_then(|id| self.graph.get(id)) {
            let info = &node.signal.info;
            ui.label(format!(
                "SamplingRate = {}",
                crate::info_overlay::num(info.sample_rate, 6)
            ));
            ui.separator();
            ui.label(format!("BitPerSample = {}", bits_per_sample(info)));
            ui.separator();
            let path = info
                .source_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| info.source.clone());
            let r = ui.add(egui::Label::new(path).truncate());
            let details = self.views.get(&node.id).map(|v| v.details.clone());
            let dc = sa_analysis::ops::removed_dc(&node.op);
            // The file's details are shown only here: not a tooltip (U-36).
            crate::tooltips::details_on_hover(&r, |ui| {
                info_grid(
                    ui,
                    node.id,
                    info,
                    details.as_deref().unwrap_or(&[]),
                    dc,
                    false,
                )
            });
        } else {
            ui.label("SamplingRate =");
            ui.separator();
            ui.label("BitPerSample =");
        }
        if let Some(m) = &self.status_msg {
            ui.separator();
            ui.add(egui::Label::new(RichText::new(m).weak()).truncate());
        }
    }

    /// Right part of the status bar: playback and every running job (Stop, progress and its
    /// name, at most [`STATUS_JOB_W`] wide).
    fn status_jobs(&mut self, ui: &mut egui::Ui) {
        let mut stop = false;
        if let Some((_, p)) = &self.player {
            stop = ui.small_button("Stop").clicked();
            ui.add(
                egui::ProgressBar::new(p.progress())
                    .desired_width(120.0)
                    .text("Playing"),
            );
        }
        if stop {
            self.stop_playback();
        }
        for j in &self.jobs {
            if ui.small_button("Stop").clicked() {
                j.handle.cancel();
                self.busy_user_stops.insert(j.handle.id());
            }
            ui.add(
                egui::ProgressBar::new(j.handle.progress())
                    .desired_width(110.0)
                    .show_percentage(),
            );
            ui.scope(|ui| {
                ui.set_max_width(STATUS_JOB_W);
                ui.add(egui::Label::new(&j.label).truncate())
                    .on_hover_text(&j.label);
            });
            ui.separator();
        }
    }

    /// The root document (the opened file) of `id`'s chain: up through the parents, live or
    /// closed (G-10).
    pub(crate) fn root_doc(&self, id: DocId) -> DocId {
        let mut cur = id;
        // Bounded: a broken parent cycle cannot hang the UI.
        for _ in 0..10_000 {
            let parent = match self.graph.get(cur) {
                Some(n) => n.parent,
                None => self
                    .history
                    .closed
                    .get(&cur)
                    .and_then(|c| c.record.parent.map(DocId)),
            };
            match parent {
                Some(p) if p != cur => cur = p,
                _ => break,
            }
        }
        cur
    }

    /// Colour of the windows of document `id` (G-10), if colours are on and it has one.
    pub(crate) fn doc_color(&self, id: DocId) -> Option<Color32> {
        if !self.file_colors_on {
            return None;
        }
        self.colors
            .get(self.root_doc(id).0)
            .map(crate::mdi::file_color)
    }

    /// Screenshot mode (`--layout`): once every expected document has its window, run the
    /// Windows arrangement command and wait a few frames for the placements.
    fn startup_arrange(&mut self, ctx: &egui::Context) {
        self.layout_wait = self.layout_wait.saturating_sub(1);
        let Some(cmd) = self.startup_layout else {
            return;
        };
        let Some(shot) = &self.screenshot else {
            self.startup_layout = None;
            return;
        };
        let docs_shown = self
            .graph
            .ids()
            .into_iter()
            .filter(|id| {
                self.mdi
                    .windows()
                    .iter()
                    .any(|w| w.id == doc_window_id(*id))
            })
            .count();
        let ready = self.jobs.is_empty()
            && self.graph.len() >= shot.expected_docs()
            && docs_shown == self.graph.len();
        if ready || !self.errors.is_empty() {
            self.startup_layout = None;
            self.layout_wait = 4;
            self.run_command(ctx, cmd);
        }
    }

    /// Give every open file a colour (new ones the least used) and colour the frames of all
    /// windows of its chain: document, WF, and the module windows (G-10).
    fn update_tints(&mut self) {
        // Only when the windows, the history or the option changed.
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            self.file_colors_on.hash(&mut h);
            self.graph.ids().hash(&mut h);
            // The separate WF window of each document (closing / reopening it).
            let mut waves: Vec<(u64, bool)> =
                self.views.iter().map(|(d, v)| (d.0, v.wave_open)).collect();
            waves.sort_unstable();
            waves.hash(&mut h);
            let mut closed: Vec<u64> = self.history.closed.keys().map(|d| d.0).collect();
            closed.sort_unstable();
            closed.hash(&mut h);
            let w =
                |h: &mut std::collections::hash_map::DefaultHasher, tag: u8, v: &[(u64, u64)]| {
                    tag.hash(h);
                    v.hash(h);
                };
            w(
                &mut h,
                1,
                &self
                    .spectra
                    .iter()
                    .map(|x| (x.id, x.doc.0))
                    .collect::<Vec<_>>(),
            );
            w(
                &mut h,
                2,
                &self
                    .phaseplanes
                    .iter()
                    .map(|x| (x.id, x.doc.0))
                    .collect::<Vec<_>>(),
            );
            w(
                &mut h,
                3,
                &self
                    .harmonics
                    .iter()
                    .map(|x| (x.id, x.doc.0))
                    .collect::<Vec<_>>(),
            );
            w(
                &mut h,
                4,
                &self
                    .aofs
                    .iter()
                    .map(|x| (x.id, x.doc.0))
                    .collect::<Vec<_>>(),
            );
            w(
                &mut h,
                5,
                &self
                    .fsks
                    .iter()
                    .map(|x| (x.id, x.doc.0))
                    .collect::<Vec<_>>(),
            );
            let bits: Vec<(u64, u64)> = self
                .bitwins
                .iter()
                .map(|x| (x.id, x.doc.map_or(u64::MAX, |d| d.0)))
                .collect();
            w(&mut h, 6, &bits);
            w(
                &mut h,
                7,
                &self
                    .ofdms
                    .iter()
                    .map(|x| (x.id, x.doc.0))
                    .collect::<Vec<_>>(),
            );
            w(
                &mut h,
                8,
                &self
                    .multitones
                    .iter()
                    .map(|x| (x.id, x.doc.0))
                    .collect::<Vec<_>>(),
            );
            h.finish()
        };
        if self.tint_sig == Some(sig) {
            return;
        }
        self.tint_sig = Some(sig);
        let mut roots: Vec<u64> = Vec::new();
        for id in self.graph.ids() {
            let r = self.root_doc(id).0;
            if !roots.contains(&r) {
                roots.push(r);
            }
        }
        for root in &roots {
            self.colors.assign(*root, roots.iter().copied());
        }
        let mut tints: Vec<(Id, Option<Color32>)> = Vec::new();
        // The document window each window belongs to (stacking, `mdi::ZOrder`): a result
        // to its source, the WF and the modules to their document.
        let mut owners: Vec<(Id, Option<Id>)> = Vec::new();
        for id in self.graph.ids() {
            let c = self.doc_color(id);
            tints.push((doc_window_id(id), c));
            tints.push((wave_window_id(id), c));
            let parent = self.graph.get(id).and_then(|n| n.parent);
            owners.push((doc_window_id(id), parent.map(doc_window_id)));
            owners.push((wave_window_id(id), Some(doc_window_id(id))));
        }
        let own = |d: DocId| Some(doc_window_id(d));
        for (w, d) in self
            .spectra
            .iter()
            .map(|x| (Id::unique(("spectrum", x.id)), own(x.doc)))
            .chain(
                self.phaseplanes
                    .iter()
                    .map(|x| (Id::unique(("phaseplane", x.id)), own(x.doc))),
            )
            .chain(
                self.harmonics
                    .iter()
                    .map(|x| (Id::unique(("harmonics", x.id)), own(x.doc))),
            )
            .chain(
                self.aofs
                    .iter()
                    .map(|x| (Id::unique(("aof", x.id)), own(x.doc))),
            )
            .chain(
                self.multitones
                    .iter()
                    .map(|x| (Id::unique(("multitone", x.id)), own(x.doc))),
            )
            .chain(
                self.fsks
                    .iter()
                    .map(|x| (Id::unique(("fsk", x.id)), own(x.doc))),
            )
            .chain(
                self.bitwins
                    .iter()
                    .map(|x| (Id::unique(("bits", x.id)), x.doc.and_then(own))),
            )
            .chain(
                self.ofdms
                    .iter()
                    .map(|x| (Id::unique(("ofdm", x.id)), own(x.doc))),
            )
        {
            owners.push((w, d));
        }
        for (w, d) in owners {
            self.mdi.set_owner(w, d);
        }
        let win = |kind: &str, w: u64| Id::unique((kind, w));
        for w in &self.spectra {
            tints.push((win("spectrum", w.id), self.doc_color(w.doc)));
        }
        for w in &self.phaseplanes {
            tints.push((win("phaseplane", w.id), self.doc_color(w.doc)));
        }
        for w in &self.harmonics {
            tints.push((win("harmonics", w.id), self.doc_color(w.doc)));
        }
        for w in &self.aofs {
            tints.push((win("aof", w.id), self.doc_color(w.doc)));
        }
        for w in &self.multitones {
            tints.push((win("multitone", w.id), self.doc_color(w.doc)));
        }
        for w in &self.fsks {
            tints.push((win("fsk", w.id), self.doc_color(w.doc)));
        }
        for w in &self.bitwins {
            tints.push((win("bits", w.id), w.doc.and_then(|d| self.doc_color(d))));
        }
        for w in &self.ofdms {
            tints.push((win("ofdm", w.id), self.doc_color(w.doc)));
        }
        for (id, c) in tints {
            self.mdi.set_tint(id, c);
        }
    }

    fn doc_windows(&mut self, ctx: &egui::Context) {
        // One z-order step per frame (see `mdi::ZOrder`): the focused document, above it the
        // windows of it opened this frame, then the explicit raises (WF, `<==`).
        if let Some(id) = self.focus.take() {
            self.mdi.request_focus(doc_window_id(id));
            self.active = Some(id);
        }
        for w in std::mem::take(&mut self.raise) {
            self.mdi.request_raise(w);
        }
        let top = ctx.top_layer_id();
        // A floating window with the keyboard focus makes its document the active one.
        let focused_float = self.mdi.focused_float();
        let mut new_active = None;
        let mut actions = Vec::new();
        let mut backs = Vec::new();
        let area = self.doc_area;
        let render_ok = self.render_state.is_some();
        let playing = self.play_req.map(|(d, _)| d);
        // The position of a PhasePlane run on its document's sonogram (P-41).
        let pp_cursors: Vec<(DocId, f64)> = self
            .phaseplanes
            .iter()
            .filter_map(|w| w.position_secs().map(|t| (w.doc, t)))
            .collect();
        let shared = self.shared;
        let mut hovered = None;
        // Only the window whose layer is under the pointer counts (overlapping windows).
        let under = ctx.pointer_hover_pos().and_then(|p| ctx.layer_id_at(p));
        // Process indicator of the lower panel (functions 4–5): the oldest running job.
        let busy: Option<(String, f32)> = self
            .jobs
            .iter()
            .find(|j| !j.audio)
            .map(|j| (j.label.clone(), j.handle.progress()));
        for id in self.graph.ids() {
            let (Some(node), Some(view)) = (self.graph.get_mut(id), self.views.get_mut(&id)) else {
                continue;
            };
            let is_active = self.active == Some(id);
            let title = RichText::new(format!("{}  {}", node.title, id));
            let title = if is_active { title.strong() } else { title };
            // Cascade new windows over the central area (SA, G-10); with Options ▸ New
            // windows ▸ Maximized this is the rectangle Restore returns to.
            let rect = crate::mdi::cascade_rect(view.order, area);
            view.sono.playing = playing == Some(id);
            view.sono.pp_cursor = pp_cursors.iter().find(|(d, _)| *d == id).map(|(_, t)| *t);
            // The sonogram and its WF window share the markers: a pan in one keeps the
            // other's fixed marker in place (U-13).
            view.sono.other_fixed = view
                .wave
                .as_ref()
                .filter(|_| view.wave_open || view.body != OpenAs::Sonogram)
                .and_then(|w| w.locked_marker());
            if let Some(w) = view.wave.as_mut() {
                w.other_fixed = view.sono.fixed_marker();
            }
            let full =
                view.body != OpenAs::Sonogram && view.wave.as_ref().is_some_and(|w| w.fullscreen);
            let resp = self.mdi.show(
                ctx,
                doc_window_id(id),
                title,
                &mut view.open,
                rect,
                [480.0, 320.0],
                area,
                full,
                |ui| {
                    let a = match (view.body, view.wave.as_mut()) {
                        (OpenAs::Wave | OpenAs::Lag, Some(w)) => {
                            w.set_doc_params(&node.params, &shared);
                            let a = w.ui(ui, &mut node.selection, &node.signal);
                            if w.take_back() {
                                backs.push(id);
                            }
                            a
                        }
                        _ => view.sono.ui(
                            ui,
                            &mut node.selection,
                            &node.signal,
                            &view.overview,
                            render_ok,
                            busy.as_ref().map(|(l, p)| (l.as_str(), *p)),
                            &shared,
                        ),
                    };
                    actions.extend(a.into_iter().map(|a| (id, a)));
                },
            );
            if let Some(r) = &resp {
                if Some(r.response.layer_id) == top || focused_float == Some(doc_window_id(id)) {
                    new_active = Some(id);
                }
                if under == Some(r.response.layer_id) {
                    hovered = Some(StatusTarget::Doc(id));
                }
            }
            // Separate WaveForm window of a sonogram document (C-2).
            if view.body == OpenAs::Sonogram
                && view.wave_open
                && let Some(w) = view.wave.as_mut()
            {
                let mut open = true;
                let full = w.fullscreen;
                let r = self.mdi.show(
                    ctx,
                    wave_window_id(id),
                    RichText::new(format!("WF: {}  {}", node.title, id)),
                    &mut open,
                    egui::Rect::from_center_size(
                        area.center(),
                        egui::vec2(area.width() * 0.8, area.height() * 0.6),
                    ),
                    [420.0, 260.0],
                    area,
                    full,
                    |ui| {
                        w.set_doc_params(&node.params, &shared);
                        let a = w.ui(ui, &mut node.selection, &node.signal);
                        if w.take_back() {
                            backs.push(id);
                        }
                        a
                    },
                );
                if let Some(r) = r {
                    if let Some(a) = r.inner {
                        actions.extend(a.into_iter().map(|a| (id, a)));
                    }
                    if Some(r.response.layer_id) == top || focused_float == Some(wave_window_id(id))
                    {
                        new_active = Some(id);
                    }
                    if under == Some(r.response.layer_id) {
                        hovered = Some(StatusTarget::Doc(id));
                    }
                }
                if !open {
                    view.wave_open = false;
                }
            }
            // Markers moved by a pan (U-13) are view navigation, not an Undo step.
            let follows = [
                view.sono.take_marker_follow(),
                view.wave.as_mut().and_then(|w| w.take_marker_follow()),
            ];
            for (before, after) in follows.into_iter().flatten() {
                self.history.follow_view(id, before, after);
            }
        }
        if new_active.is_some() {
            self.active = new_active;
        }
        self.hovered = hovered;
        // Module windows (Spectrum, PhasePlane, …) set the top target below.
        self.top_win = None;
        for (id, a) in actions {
            self.handle_action(id, a);
        }
        for id in backs {
            self.wave_back(id);
        }
        self.aux_windows(ctx, area);
        self.analysis_windows(ctx, area);
        // Remove windows closed via their close button.
        let closed: Vec<DocId> = self
            .views
            .iter()
            .filter(|(_, v)| !v.open)
            .map(|(&id, _)| id)
            .collect();
        for id in closed {
            // Kept in the history as a closed node (X-3): Undo / History ▸ Reopen bring it
            // back.
            let label = self
                .graph
                .get(id)
                .map(|n| format!("close {}", short_title(&n.title)))
                .unwrap_or_default();
            self.close_docs(&[id], Some(label));
        }
    }

    /// U-4: the visible time span (s) a derived WF window of `info` takes over from its
    /// source document `src`: the source's WF view (if it shows a WF and is zoomed), else the
    /// sonogram's visible span; only when the result has the source's duration (a resampled
    /// result too: the same seconds).
    fn wave_span_of(&self, src: DocId, info: &sa_core::SignalInfo) -> Option<(f64, f64)> {
        let (pv, pn) = (self.views.get(&src)?, self.graph.get(src)?);
        let pinfo = &pn.signal.info;
        let tol = 2.0 / info.sample_rate.min(pinfo.sample_rate).max(1e-9);
        if (info.duration_secs() - pinfo.duration_secs()).abs() > tol {
            return None;
        }
        let dur = pinfo.duration_secs();
        match pv.wave.as_ref() {
            Some(w) if pv.body != OpenAs::Sonogram || pv.wave_open => w.time_span(),
            _ => {
                let (a, b) = pv.sono.time_span();
                (a > 0.0 || b < dur).then_some((a.max(0.0), b.min(dur)))
            }
        }
    }

    /// Remove a document and everything shown for it (its window was closed).
    fn remove_doc(&mut self, id: DocId) {
        if self.play_req.is_some_and(|(d, _)| d == id) {
            self.stop_playback();
        }
        self.views.remove(&id);
        self.mdi.forget(doc_window_id(id));
        self.mdi.forget(wave_window_id(id));
        self.graph.remove(id);
        self.forget_gpu(id);
        let gone: Vec<u64> = self
            .spectra
            .iter()
            .filter(|s| s.doc == id)
            .map(|s| s.id)
            .collect();
        for w in gone {
            self.cancel_spectrum_jobs(w);
        }
        self.spectra.retain(|s| s.doc != id);
        for w in self.phaseplanes.iter().filter(|w| w.doc == id) {
            self.cancel_window_jobs(w.id);
        }
        for h in self.harmonics.iter().filter(|h| h.doc == id) {
            self.cancel_window_jobs(h.id);
            if let Some(m) = h.model_id() {
                self.forget_model(m);
            }
        }
        self.phaseplanes.retain(|w| w.doc != id);
        self.harmonics.retain(|h| h.doc != id);
        self.aofs.retain(|w| w.doc != id);
        self.multitones.retain(|w| w.doc != id);
        self.fsks.retain(|w| w.doc != id);
        self.ofdms.retain(|w| w.doc != id);
        self.results.retain(|r| r.doc != id);
        if self.active == Some(id) {
            self.active = self.graph.ids().last().copied();
        }
    }

    /// Spectrum and result windows.
    fn aux_windows(&mut self, ctx: &egui::Context, area: egui::Rect) {
        let pointer = (
            ctx.pointer_hover_pos().and_then(|p| ctx.layer_id_at(p)),
            ctx.top_layer_id(),
        );
        let mut sp_actions = Vec::new();
        for (k, sp) in self.spectra.iter_mut().enumerate() {
            // U-17: Fl/Fu follow the source's H markers (one way).
            if let Some(node) = self.graph.get(sp.doc) {
                sp.sync_h(node.selection.freq);
                // F-11: the annotations that overlap this spectrum's fragment.
                let sr = node.signal.info.sample_rate;
                let span = match sp.fragment() {
                    Some((a, b)) if sr > 0.0 => (a.min(b) as f64 / sr, a.max(b) as f64 / sr),
                    _ => (0.0, f64::INFINITY),
                };
                sp.set_annotations(self.annotations.get(&sp.doc).map(|s| (s.clone(), span)));
            }
            let off = 20.0 * (k % 6) as f32;
            let mut open = sp.open;
            let resp = self.mdi.show(
                ctx,
                Id::unique(("spectrum", sp.id)),
                RichText::new(&sp.title),
                &mut open,
                egui::Rect::from_min_size(
                    area.min + egui::vec2(area.width() * 0.12 + off, area.height() * 0.18 + off),
                    egui::vec2(area.width() * 0.82, area.height() * 0.72),
                ),
                [520.0, 280.0],
                area,
                false,
                |ui| {
                    for a in sp.ui(ui) {
                        sp_actions.push((sp.id, sp.doc, a));
                    }
                },
            );
            status_target(
                resp.map(|r| r.response.layer_id),
                pointer,
                StatusTarget::Doc(sp.doc),
                (&mut self.hovered, &mut self.top_win),
            );
            sp.open = open;
        }
        let closed: Vec<u64> = self
            .spectra
            .iter()
            .filter(|s| !s.open)
            .map(|s| s.id)
            .collect();
        for w in closed {
            self.cancel_spectrum_jobs(w);
        }
        self.spectra.retain(|s| s.open);
        for (win, doc, a) in sp_actions {
            match a {
                SpectrumAction::Recompute => self.start_spectrum(win),
                SpectrumAction::Measure(sel) => self.start_measure(doc, sel),
                SpectrumAction::RepickPeaks(band) => self.start_spectrum_peaks(win, band),
            }
        }
        let mut res_actions = Vec::new();
        for (k, r) in self.results.iter_mut().enumerate() {
            let off = 48.0 * (k % 6) as f32;
            let wid = Id::unique(("result", r.id));
            let mut open = r.open && !self.mdi.take_close(wid);
            let mut content = None;
            egui::Window::new(r.title())
                .id(wid)
                .open(&mut open)
                .default_pos(area.right_top() + egui::vec2(-470.0 - 2.0 * off, 40.0 + off))
                .default_width(420.0)
                .resizable(false)
                .collapsible(true)
                .show(ctx, |ui| {
                    res_actions.extend(r.ui(ui));
                    content = Some(ui.min_rect());
                });
            // Close window (⌘W), Next window and Export image know the result windows too.
            if let Some(c) = content {
                self.mdi.note(wid, r.title(), c);
            }
            r.open = open;
        }
        self.results.retain(|r| r.open);
        for a in res_actions {
            self.apply_result(a);
        }
    }

    /// History panel (X-3): the graph "window → derived window" of the live and the closed
    /// documents. Click: bring the window to the front; context menu: Close, Close branch,
    /// Reopen (closed nodes), Reopen branch. Undo / Redo at the top.
    fn history_panel(&mut self, ui: &mut egui::Ui) {
        // Long titles are truncated (full text on hover) so the panel can be narrowed.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        ui.horizontal(|ui| {
            ui.heading("History");
            let (u, r) = self.undo_redo_labels();
            let busy = self.history.busy();
            let (u, r) = if busy { (None, None) } else { (u, r) };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(r.is_some(), egui::Button::new("Redo").small())
                    .on_hover_text(r.map_or("Nothing to redo".into(), |l| format!("Redo {l}")))
                    .clicked()
                {
                    self.redo();
                }
                if ui
                    .add_enabled(u.is_some(), egui::Button::new("Undo").small())
                    .on_hover_text(u.map_or("Nothing to undo".into(), |l| format!("Undo {l}")))
                    .clicked()
                {
                    self.undo();
                }
            });
        });
        ui.separator();
        let nodes = self.history_nodes();
        let mut act = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if nodes.is_empty() {
                    ui.label(RichText::new("No windows").weak());
                }
                let ids: std::collections::HashSet<DocId> = nodes.iter().map(|n| n.id).collect();
                for n in nodes
                    .iter()
                    .filter(|n| n.parent.is_none_or(|p| !ids.contains(&p)))
                {
                    self.history_node(ui, &nodes, n.id, 0, &mut act);
                }
            });
        match act {
            Some(HistAct::Focus(id)) => self.focus = Some(id),
            Some(HistAct::Close(ids, label)) => self.close_docs(&ids, Some(label)),
            Some(HistAct::Reopen(ids)) => {
                let label = format!(
                    "reopen {}",
                    ids.first()
                        .and_then(|id| self.history.closed.get(id))
                        .map_or("", |c| short_title(&c.record.title))
                );
                let entry = crate::history::UndoEntry::Created {
                    docs: ids.clone(),
                    label,
                };
                self.reopen_step(ids, entry, crate::history::StepDir::New);
            }
            None => {}
        }
    }

    /// Live and closed documents for the History panel, in id order.
    fn history_nodes(&self) -> Vec<HistNode> {
        let mut v: Vec<HistNode> = self
            .graph
            .iter()
            .map(|n| HistNode {
                id: n.id,
                parent: n.parent,
                title: n.title.clone(),
                op: n.op.clone(),
                summary: n.params.summary(),
                live: true,
                replayable: true,
            })
            .collect();
        for (id, c) in &self.history.closed {
            if !self.graph.contains(*id) {
                v.push(HistNode {
                    id: *id,
                    parent: c.record.parent.map(DocId),
                    title: c.record.title.clone(),
                    op: c.record.op.clone(),
                    summary: c.record.params.summary(),
                    live: false,
                    replayable: c.kept.is_some()
                        || !matches!(
                            self.history.recipes.get(id),
                            None | Some(sa_session::Recipe::Unavailable { .. })
                        ),
                });
            }
        }
        v.sort_by_key(|n| n.id);
        v
    }

    fn history_node(
        &self,
        ui: &mut egui::Ui,
        nodes: &[HistNode],
        id: DocId,
        depth: usize,
        act: &mut Option<HistAct>,
    ) {
        let Some(node) = nodes.iter().find(|n| n.id == id) else {
            return;
        };
        let text = if depth == 0 {
            node.title.clone()
        } else {
            short_title(&node.title).to_string()
        };
        let children: Vec<DocId> = nodes
            .iter()
            .filter(|n| n.parent == Some(id))
            .map(|n| n.id)
            .collect();
        ui.horizontal(|ui| {
            ui.add_space(14.0 * depth as f32);
            if depth > 0 {
                ui.label(RichText::new("└").weak());
            }
            // The colour of its file (G-10), as on its window frames.
            if let Some(c) = self.doc_color(id) {
                let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 14.0), egui::Sense::hover());
                let c = if node.live { c } else { c.gamma_multiply(0.5) };
                ui.painter().rect_filled(r, 2.0, c);
            }
            let summary = &node.summary;
            let label = if summary.is_empty() {
                format!("{text}  {id}")
            } else {
                format!("{text}  {id}\n    {summary}")
            };
            let mut rt = RichText::new(label);
            if !node.live {
                rt = rt.italics().weak();
            }
            let r = ui
                .selectable_label(node.live && self.active == Some(id), rt)
                .on_hover_text(format!(
                    "{}{}\nop: {}\nparams: {}{}",
                    node.title,
                    if node.live {
                        ""
                    } else if node.replayable {
                        "\n(closed — right-click › Reopen)"
                    } else {
                        "\n(closed — cannot be recomputed)"
                    },
                    node.op.name,
                    node.op.params,
                    if summary.is_empty() {
                        String::new()
                    } else {
                        format!("\nsignal parameters: {summary}")
                    }
                ));
            if r.clicked() && node.live {
                *act = Some(HistAct::Focus(id));
            }
            r.context_menu(|ui| {
                if node.live {
                    if ui.button("Bring to front").clicked() {
                        *act = Some(HistAct::Focus(id));
                        ui.close();
                    }
                    if ui.button("Close").clicked() {
                        *act = Some(HistAct::Close(
                            vec![id],
                            format!("close {}", short_title(&node.title)),
                        ));
                        ui.close();
                    }
                    let branch = self.branch(id);
                    if ui
                        .add_enabled(branch.len() > 1, egui::Button::new("Close branch"))
                        .on_hover_text("Close this window and every window derived from it")
                        .clicked()
                    {
                        *act = Some(HistAct::Close(
                            branch,
                            format!("close branch {}", short_title(&node.title)),
                        ));
                        ui.close();
                    }
                } else {
                    if ui
                        .add_enabled(
                            node.replayable && !self.history.busy(),
                            egui::Button::new("Reopen"),
                        )
                        .on_hover_text("Recompute the document by replaying its operation")
                        .clicked()
                    {
                        *act = Some(HistAct::Reopen(vec![id]));
                        ui.close();
                    }
                    let closed: Vec<DocId> = self.closed_branch(nodes, id);
                    if ui
                        .add_enabled(
                            node.replayable && closed.len() > 1 && !self.history.busy(),
                            egui::Button::new("Reopen branch"),
                        )
                        .on_hover_text("Reopen it and the closed windows derived from it")
                        .clicked()
                    {
                        *act = Some(HistAct::Reopen(closed));
                        ui.close();
                    }
                }
            });
        });
        for child in children {
            self.history_node(ui, nodes, child, depth + 1, act);
        }
    }

    /// `id` and its closed descendants (through closed nodes only).
    fn closed_branch(&self, nodes: &[HistNode], id: DocId) -> Vec<DocId> {
        let mut out = vec![id];
        let mut i = 0;
        while i < out.len() {
            let cur = out[i];
            out.extend(
                nodes
                    .iter()
                    .filter(|n| n.parent == Some(cur) && !n.live)
                    .map(|n| n.id),
            );
            i += 1;
        }
        out
    }

    fn save_modal(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.save_dialog else {
            return;
        };
        let Some(node) = self.graph.get(d.doc) else {
            self.save_dialog = None;
            return;
        };
        let mut done: Option<bool> = None;
        egui::Modal::new(Id::unique("save_dialog")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading("Save As");
            ui.label(&node.title);
            ui.add_space(6.0);
            // A trace in Hz (phase-detector output) would be clipped to ±1 by the integer
            // formats: they are disabled, float formats stay available.
            let hz = node.params.hz_scale;
            if hz && d.format.is_integer() {
                d.format = SaveFormat::WavF32;
            }
            for f in SaveFormat::ALL {
                let blocked = hz && f.is_integer();
                ui.add_enabled_ui(!blocked, |ui| {
                    ui.radio_value(&mut d.format, f, f.label())
                        .on_disabled_hover_text(sa_io::HZ_SCALE_INTEGER_MSG);
                });
            }
            if hz {
                ui.label(
                    RichText::new("This trace holds frequency in Hz: 32-bit float formats only")
                        .weak(),
                );
            }
            let info = &node.signal.info;
            let mut out_rate = info.sample_rate;
            let mut can_save = true;
            if let Some(r) = &mut d.real {
                ui.separator();
                ui.label(RichText::new("Output").strong());
                ui.radio_value(&mut r.on, false, "I/Q (stereo / interleaved)")
                    .on_hover_text("Stereo WAV (L = I, R = Q), interleaved I/Q RAW or cf32 SigMF");
                ui.radio_value(&mut r.on, true, "Real").on_hover_text(
                    "A standard real (mono) file for external demodulators: the I/Q moved up \
                     by Shift, resampled to the sample rate and scaled",
                );
                if r.on {
                    // The defaults (occupied band: a Welch spectrum of at most 2^18 samples,
                    // a few ms) once, when Real is first chosen.
                    let centre = r.centre;
                    let set = r.settings.get_or_insert_with(|| {
                        let x = node.signal.samples.as_complex().unwrap_or(&[]);
                        let defaults =
                            sa_analysis::real_save::defaults(x, info.sample_rate, centre);
                        RealSettings {
                            params: defaults.params,
                            keep: false,
                            peak_db: sa_analysis::real_save::DEFAULT_PEAK_DBFS,
                            defaults,
                        }
                    });
                    out_rate = set.params.sample_rate;
                    can_save = Self::real_save_settings(ui, set, info.sample_rate, d.format);
                } else {
                    ui.label(
                        RichText::new("I/Q: stereo WAV (L = I, R = Q) or interleaved I/Q RAW")
                            .weak(),
                    );
                }
            }
            if out_rate.fract() != 0.0
                && matches!(d.format, SaveFormat::WavF32 | SaveFormat::WavPcm16)
            {
                ui.label(
                    RichText::new(format!(
                        "The WAV header stores an integer rate: {} Hz (exact: {} Hz)",
                        out_rate.round(),
                        out_rate
                    ))
                    .color(Color32::from_rgb(230, 180, 60)),
                );
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(can_save, egui::Button::new("Save…"))
                    .clicked()
                {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        if let Some(ok) = done {
            let d = self.save_dialog.take().expect("dialog is open");
            if ok {
                let real = d
                    .real
                    .filter(|r| r.on)
                    .and_then(|r| r.settings)
                    .map(|r| r.params());
                self.start_save(d.doc, d.format, real);
            }
        }
    }

    /// The settings of the Save As "Real" output (E-6): Shift, sample rate (common rates or a
    /// typed value), scale, the occupied band and where it lands, alias warnings. `doc_sr`:
    /// the document's rate. Returns `false` when the settings are not valid.
    fn real_save_settings(
        ui: &mut egui::Ui,
        r: &mut RealSettings,
        doc_sr: f64,
        format: SaveFormat,
    ) -> bool {
        use sa_analysis::real_save::{self, COMMON_RATES, ShiftOrigin};
        let warn = Color32::from_rgb(230, 180, 60);
        egui::Grid::new("save_real_grid")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label("Shift, Hz");
                ui.add(
                    crate::ui_kit::NumDrag::new(&mut r.params.shift_hz)
                        .speed(1.0)
                        .range(-1e9..=1e9)
                        .max_decimals(3),
                )
                .on_hover_text("A component at f Hz in the I/Q is at f + Shift in the real file");
                ui.end_row();
                ui.label("Sample rate, Hz");
                ui.horizontal(|ui| {
                    ui.add(
                        crate::ui_kit::NumDrag::new(&mut r.params.sample_rate)
                            .speed(10.0)
                            .range(1.0..=1e9)
                            .max_decimals(3),
                    );
                    egui::ComboBox::from_id_salt("save_real_sr")
                        .selected_text("Common")
                        .show_ui(ui, |ui| {
                            let doc = format!("{} (document)", fmt_rate(doc_sr));
                            if ui
                                .selectable_label(r.params.sample_rate == doc_sr, doc)
                                .clicked()
                            {
                                r.params.sample_rate = doc_sr;
                            }
                            for f in COMMON_RATES {
                                if ui
                                    .selectable_label(r.params.sample_rate == f, fmt_rate(f))
                                    .clicked()
                                {
                                    r.params.sample_rate = f;
                                }
                            }
                        });
                });
                ui.end_row();
                ui.label("Scale");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut r.keep, false, "Peak");
                    ui.add_enabled(
                        !r.keep,
                        crate::ui_kit::NumDrag::new(&mut r.peak_db)
                            .range(-60.0..=0.0)
                            .speed(0.1)
                            .max_decimals(1)
                            .suffix(" dBFS"),
                    );
                    ui.radio_value(&mut r.keep, true, "Keep level");
                });
                ui.end_row();
            });
        if ui
            .small_button("Defaults")
            .on_hover_text("Shift and sample rate as proposed for this signal")
            .clicked()
        {
            r.params.shift_hz = r.defaults.params.shift_hz;
            r.params.sample_rate = r.defaults.params.sample_rate;
        }
        let d = r.defaults.params;
        ui.label(
            RichText::new(match r.defaults.origin {
                ShiftOrigin::SourceCarrier => format!(
                    "Default shift: the carrier of the source signal, {} Hz",
                    fmt_rate(d.shift_hz)
                ),
                ShiftOrigin::QuarterRate => format!(
                    "Default shift: the band centred at {} Hz (a quarter of {} Hz)",
                    fmt_rate(d.sample_rate / 4.0),
                    fmt_rate(d.sample_rate)
                ),
            })
            .weak(),
        );
        let p = r.params();
        if let Some((lo, hi)) = r.defaults.band {
            ui.label(
                RichText::new(format!(
                    "Occupied band (99 %): {}…{} Hz → {}…{} Hz in the real file",
                    fmt_rate(lo),
                    fmt_rate(hi),
                    fmt_rate(lo + p.shift_hz),
                    fmt_rate(hi + p.shift_hz)
                ))
                .weak(),
            );
        }
        for w in real_save::warnings(r.defaults.band, &p) {
            ui.label(RichText::new(w).color(warn));
        }
        if r.keep && format.is_integer() {
            ui.label(
                RichText::new("16-bit: a level above full scale is lowered so that nothing clips")
                    .weak(),
            );
        }
        match real_save::check(&p) {
            Ok(()) => true,
            Err(e) => {
                ui.label(RichText::new(e).color(warn));
                false
            }
        }
    }

    /// The segment dialog (U-7) of the first file waiting for one.
    fn segment_modal(&mut self, ctx: &egui::Context) {
        let Some(d) = self.segment_dialogs.front_mut() else {
            return;
        };
        if let Some(out) = d.show(ctx) {
            self.segment_outcome(out);
        }
    }

    /// Open or Cancel of the front segment dialog: it goes, the next one (if any) shows.
    /// "Load full file" (U-18, no segment) loads the whole file whatever its size.
    fn segment_outcome(&mut self, out: crate::segment_dialog::SegmentOutcome) {
        self.segment_dialogs.pop_front();
        if let crate::segment_dialog::SegmentOutcome::Open {
            path,
            source,
            segment,
            opts,
        } = out
        {
            let o = opts.with_segment(match segment {
                Some(seg) => loader::SegmentAsk::Use(seg),
                None => loader::SegmentAsk::Whole,
            });
            self.start_load_with(path, source, o);
        }
    }

    fn channel_modal(&mut self, ctx: &egui::Context) {
        let Some(p) = &mut self.channel_prompt else {
            return;
        };
        let mut choice: Option<Option<ChannelSelection>> = None;
        egui::Modal::new(Id::unique("channel_prompt")).show(ctx, |ui| {
            ui.set_width(360.0);
            let name = Self::file_name(&p.path);
            if p.format.channels == 2 {
                ui.heading("This file is stereo");
                ui.label(&name);
                ui.add_space(8.0);
                if ui.button("Load channel L").clicked() {
                    choice = Some(Some(ChannelSelection::LEFT));
                }
                if ui.button("Load channel R").clicked() {
                    choice = Some(Some(ChannelSelection::RIGHT));
                }
                if ui.button("Load all samples as I/Q").clicked() {
                    choice = Some(Some(ChannelSelection::IQ));
                }
            } else {
                ui.heading(format!("This file has {} channels", p.format.channels));
                ui.label(&name);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label("Channel:");
                    egui::ComboBox::from_id_salt("channel_pick")
                        .selected_text((p.channel + 1).to_string())
                        .show_ui(ui, |ui| {
                            for c in 0..p.format.channels {
                                ui.selectable_value(&mut p.channel, c, (c + 1).to_string());
                            }
                        });
                    if ui.button("Load channel").clicked() {
                        choice = Some(Some(ChannelSelection::Single(p.channel)));
                    }
                });
                if ui.button("Load channels 1/2 as I/Q").clicked() {
                    choice = Some(Some(ChannelSelection::IQ));
                }
            }
            ui.separator();
            if ui.button("Cancel").clicked() {
                choice = Some(None);
            }
        });
        if let Some(c) = choice {
            let p = self.channel_prompt.take().expect("prompt is open");
            if let Some(sel) = c {
                self.start_load_with(p.path, LoadSource::Wav(sel), p.opts);
            }
        }
    }

    /// Correction of BR (SA help item10_10): Existent Baud Rate, Required Baud Rate, "Max
    /// delta change: +/- 30%", Yes / Cancel. Yes resamples the record so that the existent
    /// rate becomes the required one (C-4).
    fn correct_br_modal(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.correct_br else {
            return;
        };
        let mut done: Option<bool> = None;
        let check = correct_br_check(&d.existent, &d.required);
        egui::Modal::new(Id::unique("correct_br")).show(ctx, |ui| {
            ui.set_width(300.0);
            ui.heading("Correction of BR");
            ui.add_space(6.0);
            // Wide enough for a value `nnnnnnnnnn.nn` (U-15).
            let font = egui::TextStyle::Body.resolve(ui.style());
            let w =
                crate::ui_kit::text_field_width(ui, &font, crate::ui_kit::FREQ_FIELD_CHARS, true)
                    .max(110.0);
            egui::Grid::new("correct_br_grid")
                .num_columns(2)
                .show(ui, |ui| {
                    ui.label("Existent Baud Rate");
                    ui.add(egui::TextEdit::singleline(&mut d.existent).desired_width(w));
                    ui.end_row();
                    ui.label("Required Baud Rate");
                    ui.add(egui::TextEdit::singleline(&mut d.required).desired_width(w));
                    ui.end_row();
                });
            ui.label(
                RichText::new("Max delta change: +/- 30%").color(Color32::from_rgb(60, 200, 90)),
            );
            if let Err(m) = &check {
                ui.label(RichText::new(m).color(Color32::from_rgb(230, 180, 60)));
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(check.is_ok(), egui::Button::new("Yes"))
                    .clicked()
                {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        if let Some(ok) = done {
            let d = self.correct_br.take().expect("dialog is open");
            if ok && let Ok((m, n)) = check {
                let mut op = Operation::new(OpKind::CorrectBr);
                op.params.br_measured = Some(m);
                op.params.br_nominal = Some(n);
                self.start_op(d.doc, op, OpenAs::Sonogram);
            }
        }
    }

    /// Help › Markers and mouse, Tools › Signal info.
    fn help_windows(&mut self, ctx: &egui::Context) {
        // Registered windows: ⌘W closes them, Export image saves them.
        let keys_id = Id::unique("keyboard_shortcuts");
        if self.mdi.take_close(keys_id) {
            self.show_shortcuts = false;
        }
        if self.show_shortcuts
            && let Some(r) = commands::shortcuts_window(ctx, keys_id, &mut self.show_shortcuts)
        {
            self.mdi.note(keys_id, "Keyboard Shortcuts", r);
        }
        if self.show_mouse_help {
            let r = egui::Modal::new(Id::unique("mouse_help")).show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.heading("Markers and mouse");
                ui.label(crate::markers::HINT);
                ui.label(
                    "Every plot: wheel / two-finger scroll pans along X · Cmd/Ctrl + wheel or \
                     pinch zooms X · Alt/Option + wheel zooms Y (sonogram: frequency) · the red \
                     ✕ button: full view · right click: popup menu · Info \
                     overlay: click Br or Sc to edit · floating labels: drag with the left \
                     button, right click removes",
                );
                ui.add_space(8.0);
                ui.button("OK").clicked()
            });
            if r.inner || r.backdrop_response.clicked() {
                self.show_mouse_help = false;
            }
            // F1 in this modal (the shortcuts are off while it is open): its guide section.
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F1)) {
                self.show_mouse_help = false;
                self.help.open_topic(crate::help::Topic::Markers);
            }
        }
        let info_id = Id::unique("signal_info_window");
        if self.mdi.take_close(info_id) {
            self.show_signal_info = false;
        }
        if self.show_signal_info {
            let mut open = true;
            let mut content = None;
            egui::Window::new("Signal info")
                .id(info_id)
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    match self.active.and_then(|id| self.graph.get(id)) {
                        Some(node) => {
                            let details = self
                                .views
                                .get(&node.id)
                                .map(|v| v.details.clone())
                                .unwrap_or_default();
                            let open = self.metadata_open;
                            let dc = sa_analysis::ops::removed_dc(&node.op);
                            info_grid(ui, node.id, &node.signal.info, &details, dc, open);
                        }
                        None => {
                            ui.label("No signal window");
                        }
                    }
                    content = Some(ui.min_rect());
                });
            if let Some(r) = content {
                self.mdi.note(info_id, "Signal info", r);
            }
            if self.info_on_top && self.screenshot.is_some() {
                ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, info_id));
            }
            self.show_signal_info = open;
        }
    }

    fn message_modals(&mut self, ctx: &egui::Context) {
        if let Some(msg) = self.errors.first() {
            let mut ok = false;
            egui::Modal::new(Id::unique("error")).show(ctx, |ui| {
                ui.set_max_width(480.0);
                ui.heading("Error");
                ui.label(msg);
                ui.add_space(8.0);
                ok = ui.button("OK").clicked();
            });
            if ok {
                self.errors.remove(0);
            }
        } else if self.show_about {
            let r = egui::Modal::new(Id::unique("about")).show(ctx, |ui| {
                ui.heading("Signals Analyzer");
                ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                ui.label("Offline analysis of recorded radio signals.");
                ui.label("A cross-platform re-implementation inspired by Signals Analyzer.");
                ui.label(format!("License: {}", env!("CARGO_PKG_LICENSE")));
                ui.add_space(8.0);
                ui.button("OK").clicked()
            });
            if r.inner || r.backdrop_response.clicked() {
                self.show_about = false;
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F1)) {
                self.show_about = false;
                self.help.open_topic(crate::help::Topic::About);
            }
        }
    }

    fn handle_drops(&mut self, ui: &egui::Ui) {
        let dropped: Vec<PathBuf> = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        for p in dropped {
            self.open_wav(p);
        }
    }
}

/// Widest name of a running job in the status bar (longer names are cut short, the whole
/// name is the tooltip).
const STATUS_JOB_W: f32 = 220.0;

/// Results of the ISD corrector (also reopened from a file with Signals Analyzer metadata)
/// are re-timed and matched-filtered: clock recovery and RRC off, the constellation known,
/// demodulated at once.
/// The mode of a document's WaveForm (U-30): lag for the ACF's output and documents derived
/// from it (`SignalParams::lag`; the op name covers ACF documents of older saved files).
fn wave_mode_of(node: &sa_core::DocNode) -> WaveMode {
    if node.params.lag || node.op.name == OpKind::Acf.name() {
        WaveMode::Lag
    } else {
        WaveMode::Signal
    }
}

fn apply_demod_hints(pp: &mut PhasePlaneWin, op: &sa_core::OpRecord) {
    let hints = sa_analysis::ops::demod_hints(op);
    pp.hints = hints.clone();
    if hints.clock_off {
        pp.params.clock_recovery = false;
    }
    if hints.rrc_off {
        pp.params.rrc = None;
    }
    if let Some(k) = hints
        .constellation
        .as_deref()
        .and_then(sa_analysis::phaseplane::ConstellationKind::parse)
    {
        pp.params.kind = k;
    }
    if hints != sa_core::DemodHints::default() {
        pp.dirty = true;
    }
}

/// PhasePlane › LoadFile: the demodulator settings of the window carry over to the newly
/// loaded document (`fresh` holds its carrier, Br and n-Ary), except the ones the previous
/// document's demodulation hints forced (an ISD output: clock recovery and RRC off). When the
/// new document has no such hint, those go back to their defaults; a document with hints gets
/// them from [`apply_demod_hints`] afterwards.
fn load_doc_params(
    old: &sa_analysis::phaseplane::DemodParams,
    old_hints: &sa_core::DemodHints,
    fresh: &sa_analysis::phaseplane::DemodParams,
    new_op: &sa_core::OpRecord,
) -> sa_analysis::phaseplane::DemodParams {
    let defaults = sa_analysis::phaseplane::DemodParams::default();
    let new_hints = sa_analysis::ops::demod_hints(new_op);
    let mut p = sa_analysis::phaseplane::DemodParams {
        carrier: fresh.carrier,
        br: fresh.br,
        n_ary: fresh.n_ary,
        ..*old
    };
    if old_hints.clock_off && !new_hints.clock_off {
        p.clock_recovery = defaults.clock_recovery;
    }
    if old_hints.rrc_off && !new_hints.rrc_off {
        p.rrc = defaults.rrc;
    }
    p
}

/// A job of `kind` for window `w` is running and not cancelled (the window's current run).
fn live_win_job(jobs: &[PendingJob], w: u64, kind: WinJob) -> bool {
    jobs.iter()
        .any(|j| j.win == Some((w, kind)) && !j.handle.is_cancel_requested())
}

/// Status bar bookkeeping of a module window drawn on `layer`: it is the hovered target when
/// its layer is under the pointer, the top target when it is the topmost layer.
fn status_target(
    layer: Option<egui::LayerId>,
    (under, top): (Option<egui::LayerId>, Option<egui::LayerId>),
    target: StatusTarget,
    (hovered, top_win): (&mut Option<StatusTarget>, &mut Option<StatusTarget>),
) {
    let Some(layer) = layer else {
        return;
    };
    if Some(layer) == under {
        *hovered = Some(target);
    }
    if Some(layer) == top {
        *top_win = Some(target);
    }
}

/// Windows › CloseAllWindows: "the full reset of the current session and reset all inner
/// variables, include Br and Sc" (SA help item97_7), and the window placements.
fn reset_session(shared: &mut Shared, mdi: &mut crate::mdi::Mdi) {
    *shared = Shared::default();
    mdi.reset();
}

/// The Correction of BR dialog's gate: both rates > 0 and the change within ±30 %.
/// `(Existent, Required)` texts of the Correction of BR dialog for the session's Br `br`: at
/// least two decimals (U-16), a measured Br with all its precision up to 6 decimals, so the
/// correction resamples by the measured value, not a rounded one.
fn correct_br_prefill(br: f64) -> (String, String) {
    let num = |v: f64| crate::plot_util::fmt_freq_upto(v, 6);
    (num(br), num(sa_analysis::measure::nearest_standard_br(br)))
}

fn correct_br_check(existent: &str, required: &str) -> Result<(f64, f64), String> {
    let parse = crate::info_overlay::parse_value;
    match (parse(existent), parse(required)) {
        (Some(m), Some(n)) if m > 0.0 && n > 0.0 => {
            if (n / m - 1.0).abs() <= CORRECT_BR_MAX_DELTA + 1e-12 {
                Ok((m, n))
            } else {
                Err(format!(
                    "the change is {:+.1} %, more than ±30 %",
                    (n / m - 1.0) * 100.0
                ))
            }
        }
        _ => Err("enter both baud rates (> 0)".to_string()),
    }
}

/// `BitPerSample` of the status bar: the bits of the source format (`PCM 16-bit` → 16,
/// `RAW f32 LE` → 32); derived signals are kept as 32-bit float.
fn bits_per_sample(info: &sa_core::SignalInfo) -> String {
    let digits = |s: &str| -> Option<u32> {
        let start = s.find(|c: char| c.is_ascii_digit())?;
        let tail = &s[start..];
        let end = tail
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(tail.len());
        tail[..end].parse().ok()
    };
    match info.source_format.as_deref().and_then(digits) {
        Some(b) => b.to_string(),
        None => "32 (float)".to_string(),
    }
}

/// Egui id of a document window.
fn doc_window_id(id: DocId) -> Id {
    Id::unique(("doc", id.0))
}

/// Egui id of the separate WaveForm window of a document.
fn wave_window_id(id: DocId) -> Id {
    Id::unique(("wave", id.0))
}

/// Target of the WF back icon (U-24; SA's `<==`, spec §4.2): walk up from `id` through the
/// documents made by WF functions (`wf_made`: LPF / RRC / HPF / Copy from a WF window; a
/// sonogram's Copy V is not one)
/// to the signal before the WF processing. `None` when `id` itself is not WF-made.
fn wf_back_target(
    graph: &sa_core::DocGraph,
    wf_made: &std::collections::HashSet<DocId>,
    id: DocId,
) -> Option<DocId> {
    let mut cur = id;
    while wf_made.contains(&cur)
        && let Some(n) = graph.get(cur)
        && ["lowpass", "rrc", "highpass", "copy"].contains(&n.op.name.as_str())
        && let Some(p) = graph.live_parent(cur)
    {
        cur = p;
    }
    (cur != id).then_some(cur)
}

/// Last part of a derived title (`"a.wav ▸ Filter … ▸ Shift +10 Hz"` → `"Shift +10 Hz"`).
pub(crate) fn short_title(title: &str) -> &str {
    title.rsplit(TITLE_SEP).next().unwrap_or(title)
}

/// File-name-safe version of a title.
fn sanitize(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '+') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let t = t
        .trim_end_matches(".wav")
        .trim_end_matches(".WAV")
        .to_string();
    if t.is_empty() { "signal".into() } else { t }
}

/// The files Save As writes for `path` in `format` (a SigMF pair is two).
fn save_targets(path: &Path, format: SaveFormat) -> Vec<PathBuf> {
    if format == SaveFormat::Sigmf {
        let (m, d) = sa_io::sigmf::output_paths(path);
        vec![m, d]
    } else {
        vec![path.to_path_buf()]
    }
}

fn info_grid(
    ui: &mut egui::Ui,
    id: DocId,
    info: &sa_core::SignalInfo,
    details: &[(String, String)],
    dc: Option<sa_dsp::dc::DcOffset>,
    metadata_open: bool,
) {
    egui::Grid::new(("grid", id.0))
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            let mut row = |k: &str, v: String| {
                ui.label(k);
                ui.label(v);
                ui.end_row();
            };
            row("Source", info.source.clone());
            if let Some(p) = &info.source_path {
                row("Path", p.display().to_string());
            }
            row(
                "Format",
                info.source_format.clone().unwrap_or_else(|| "-".into()),
            );
            row("Sample rate", format!("{} Hz", info.sample_rate));
            row("Samples", info.len.to_string());
            row("Duration", format!("{:.6} s", info.duration_secs()));
            row(
                "Type",
                match info.kind {
                    SignalKind::Real => "REAL".into(),
                    SignalKind::Complex => "I/Q (complex)".into(),
                },
            );
            // U-1: the DC offset removed by this document (Remove DC offset, or Open file
            // with "Remove DC offset").
            if let Some(dc) = dc {
                row("DC offset removed", crate::info_overlay::dc_text(&dc));
            }
            for (k, v) in details {
                if !k.starts_with(loader::METADATA_KEY) {
                    row(k, v.clone());
                }
            }
        });
    // Extension keys of the file (SigMF `vrt:…`, `tracker:…`), collapsed by default.
    let meta: Vec<(&str, &String)> = details
        .iter()
        .filter_map(|(k, v)| k.strip_prefix(loader::METADATA_KEY).map(|k| (k, v)))
        .collect();
    if !meta.is_empty() {
        egui::CollapsingHeader::new(format!("Metadata ({})", meta.len()))
            .id_salt(("metadata", id.0))
            .default_open(metadata_open)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .min_scrolled_height(240.0)
                    .show(ui, |ui| {
                        egui::Grid::new(("metadata_grid", id.0))
                            .num_columns(2)
                            .striped(true)
                            .show(ui, |ui| {
                                for (k, v) in meta {
                                    ui.label(k);
                                    ui.label(v.as_str());
                                    ui.end_row();
                                }
                            });
                    });
            });
    }
}

impl eframe::App for SaApp {
    /// The tour signals of this process are removed at exit (X-1).
    fn on_exit(&mut self) {
        crate::tour::cleanup();
    }

    /// Runs every frame, also when the window is occluded or minimized (eframe then skips
    /// `ui`). Screenshot mode asks for the UI to run and paint anyway — a terminal or another
    /// window covering the new window must not stall the screenshot.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.screenshot.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
        // Busy indicator (U-38): while the window is minimized or covered eframe skips `ui`,
        // where jobs are polled. Keep checking here, and when a job has finished run one
        // full frame so that its result is taken and a long job's chime / attention request
        // is not delayed until the window is shown again.
        if !self.jobs.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(250));
            if self.jobs.iter().any(|j| j.handle.is_finished()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
                ctx.request_repaint();
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // U-17: a spectrum sees the H markers of this frame before a finished job delivers
        // its result, otherwise the first zoom goes to the band of the previous frame.
        for sp in &mut self.spectra {
            if let Some(node) = self.graph.get(sp.doc) {
                sp.sync_h(node.selection.freq);
            }
        }
        self.poll_jobs();
        self.sweep_pending_steps();
        self.handle_drops(ui);
        let ctx = ui.ctx().clone();
        // Keyboard commands (X-2), on the windows of the last frame.
        self.mdi.begin_frame();
        // The stacking requested in the last frame, before any window is shown (the owners
        // of windows opened last frame first).
        self.update_tints();
        self.mdi.apply_z_order(&ctx);
        // Floating windows need native OS windows; screenshot mode shows them docked (G-10).
        self.mdi.multi_viewport = self.screenshot.is_none() && !ctx.embed_viewports();
        self.mdi.float_input = Some(commands::dispatch_floating);
        // A modal dialog of the main window (last frame) or a tour owning the keyboard: the
        // floating windows take no shortcuts and their content is disabled.
        self.mdi.float_blocked =
            ctx.memory(|m| m.top_modal_layer()).is_some() || self.tour_owns_keyboard(&ctx);
        // Widgets register their tour anchors only while a tour runs (X-1).
        crate::tour::set_active(&ctx, self.tour.is_some());
        // The tour callout owns the keyboard while the pointer is over it (X-1).
        let pressed = if self.tour_owns_keyboard(&ctx) {
            Vec::new()
        } else {
            commands::dispatch(&ctx)
        };
        if !pressed.is_empty() {
            let env = self.cmd_env();
            for c in pressed {
                if env.check(c).is_ok() {
                    self.run_command(&ctx, c);
                }
            }
        }

        egui::Panel::top("menu_bar").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::bottom("status_bar").show(ui, |ui| self.status_bar(ui));
        if self.show_history {
            egui::Panel::left("history")
                .resizable(true)
                .default_size(260.0)
                .size_range(80.0..=900.0)
                .show(ui, |ui| self.history_panel(ui));
        }
        if self.player.as_ref().is_some_and(|(_, p)| p.is_finished()) {
            self.player = None;
            self.play_req = None;
        }
        // Moving the markers of the playing window stops playback (T-2).
        if let Some((d, sel)) = self.play_req
            && self.graph.get(d).map(|n| n.selection) != Some(sel)
        {
            self.stop_playback();
        }
        egui::CentralPanel::default().show(ui, |ui| {
            self.doc_area = ui.max_rect();
            if self.graph.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "File › Open file... ({}) or drop files here",
                            crate::commands::shortcut_text(
                                ui.ctx(),
                                crate::commands::Command::OpenFile
                            )
                        ))
                        .size(18.0)
                        .weak(),
                    );
                });
            }
            if ui.input(|i| !i.raw.hovered_files.is_empty()) {
                ui.painter()
                    .rect_filled(ui.max_rect(), 0.0, Color32::from_black_alpha(140));
                ui.painter().text(
                    ui.max_rect().center(),
                    egui::Align2::CENTER_CENTER,
                    "Drop to open",
                    egui::FontId::proportional(28.0),
                    Color32::WHITE,
                );
            }
        });
        self.update_tints();
        self.doc_windows(&ctx);
        // Shortcuts pressed in floating windows (their keyboard input is their own).
        let float_cmds = commands::take_floating(&ctx);
        if !float_cmds.is_empty() && !self.mdi.float_blocked {
            let env = self.cmd_env();
            for c in float_cmds {
                if env.check(c).is_ok() {
                    self.run_command(&ctx, c);
                }
            }
        }
        self.startup_arrange(&ctx);
        self.poll_pending_bits();
        self.track_edits(&ctx);
        self.channel_modal(&ctx);
        self.segment_modal(&ctx);
        if let Some(a) = self.explorer.ui(&ctx) {
            // Segment… (U-7) and the "Remove DC offset" check box (U-1) at the moment of
            // Ok go with this open only.
            let opts = loader::LoadOptions::default()
                .with_segment(if self.explorer.take_segment_request() {
                    loader::SegmentAsk::Ask
                } else {
                    loader::SegmentAsk::Auto
                })
                .with_remove_dc(self.explorer.remove_dc);
            match a {
                crate::explorer::ExplorerAction::OpenHeader(p) => self.open_wav_with(p, opts),
                crate::explorer::ExplorerAction::OpenData(p, f) => {
                    self.start_load_with(p, LoadSource::Raw(f), opts)
                }
                crate::explorer::ExplorerAction::OpenAid { path, join_parts } => self
                    .start_load_with(
                        path,
                        LoadSource::Aid {
                            join_parts,
                            sample_rate: None,
                        },
                        opts,
                    ),
                crate::explorer::ExplorerAction::OpenSigmf {
                    path,
                    recording,
                    channel,
                } => self.start_load_with(path, LoadSource::Sigmf { recording, channel }, opts),
                crate::explorer::ExplorerAction::Recent(a) => self.recent_action(a),
            }
        }
        // A click on a column header of the explorer (U-40): remember the order.
        if self.explorer.sort != self.settings.explorer_sort {
            self.settings.explorer_sort = self.explorer.sort;
            if self.persist_settings {
                self.settings.save();
            }
        }
        // The explorer's Recent ▾ shows the same list (copied only when it changed).
        if self.explorer.recent != self.settings.recent {
            self.explorer.recent = self.settings.recent.clone();
        }
        self.recent_missing_modal(&ctx);
        self.save_modal(&ctx);
        self.correct_br_modal(&ctx);
        let busy = self.jobs.iter().any(|j| j.label.starts_with(GENERATING));
        if let Some(a) = self.generator.show(&ctx, busy) {
            self.generator_action(a);
        }
        self.help_windows(&ctx);
        self.help_frame(&ctx);
        self.confirm_open_modal(&ctx);
        self.session_prompt_modal(&ctx);
        self.message_modals(&ctx);
        self.sync_remembered_filters(&ctx);
        // Exports (E-4): CSV asked for by the windows, images of a window.
        self.csv_exports(&ctx);
        if let Some(id) = self.mdi.take_export() {
            self.export_image(&ctx, id);
        }
        {
            let wins = self.mdi.windows().to_vec();
            self.image_export.update(&ctx, |id| {
                wins.iter().find(|w| w.id == id).map(|w| w.content)
            });
        }
        for r in self.image_export.take_results() {
            match r {
                Ok(p) => self.status_msg = Some(format!("Saved {}", p.display())),
                Err(e) => self.errors.push(format!("Export image: {e}")),
            }
        }
        // The busy indicator over the windows (U-38).
        self.busy_frame(&ctx);
        // Help ▸ Tours: the callout over everything, on this frame's windows (X-1).
        self.tour_frame(&ctx);

        let computing = self.views.values().any(|v| v.sono.is_computing())
            || self.spectra.iter().any(|s| s.computing)
            || self
                .phaseplanes
                .iter()
                .any(|w| w.playing || !w.is_settled())
            || self
                .harmonics
                .iter()
                .any(|h| !h.is_settled() || h.is_computing())
            || self.aofs.iter_mut().any(|w| !w.is_settled())
            || self.multitones.iter_mut().any(|w| !w.is_settled())
            || self.fsks.iter_mut().any(|w| !w.is_settled())
            || self.ofdms.iter_mut().any(|w| !w.is_settled());
        let waves_busy = self
            .views
            .values_mut()
            .any(|v| v.wave.as_mut().is_some_and(|w| !w.is_settled()));
        if !self.jobs.is_empty() || computing || waves_busy || self.player.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if let Some(shot) = &mut self.screenshot {
            let settled = !self.views.is_empty()
                && self.views.values_mut().all(|v| {
                    let sono_ok = v.body != OpenAs::Sonogram || v.sono.is_settled();
                    let wave_ok = v.wave.as_mut().is_none_or(|w| w.is_settled());
                    sono_ok && wave_ok
                })
                && self
                    .spectra
                    .iter()
                    .all(|s| s.is_settled() && s.result.is_some())
                && self.phaseplanes.iter().all(|w| w.is_settled())
                && self.harmonics.iter().all(|h| h.is_settled())
                && self.aofs.iter_mut().all(|w| w.is_settled())
                && self.multitones.iter_mut().all(|w| w.is_settled())
                && self.fsks.iter_mut().all(|w| w.is_settled())
                && self.bitwins.iter_mut().all(|w| w.is_settled())
                && self.ofdms.iter_mut().all(|w| w.is_settled())
                && !self.startup_bits;
            // A file that failed to open never arrives: with an error shown and no job left the
            // screenshot is taken at once (it shows the error).
            // The missing-source dialog of `--session` waits for the user: shown as it is.
            let asking = self.session_prompt.is_some();
            // A tour (`--tour`): until its steps are done and its windows are settled.
            let touring = self
                .tour
                .as_ref()
                .is_some_and(|t| t.busy() || (!self.views.is_empty() && !settled));
            let loading = !self.jobs.is_empty()
                || self.startup_layout.is_some()
                || self.layout_wait > 0
                || self.explorer.busy()
                || touring
                || (self.graph.len() < shot.expected_docs() && self.errors.is_empty() && !asking);
            if let Some(p) = &self.startup_export
                && let Some(top) = self.mdi.top(&ctx)
                && let Some(w) = self.mdi.windows().iter().find(|w| w.id == top)
            {
                shot.set_window_export(p.clone(), w.content, ctx.pixels_per_point());
            }
            shot.update(&ctx, loading, settled, !self.errors.is_empty() || asking);
        }
    }
}

/// Tooltip of a palette in Options ▸ Default palette (U-35).
fn palette_tip(p: sa_render::Palette) -> &'static str {
    use sa_render::Palette;
    match p {
        Palette::Sa => "SA's sonogram colours: dark blue → blue → cyan → yellow → red",
        Palette::Grayscale => "Black → white",
        Palette::Viridis => "Perceptually uniform: dark violet → green → yellow",
        Palette::Inferno => "Perceptually uniform: black → red → pale yellow",
        Palette::Green => "Black → green (phosphor screen)",
        Palette::SaVmwRed => "SA's VMW colours of an amplitude: black → red → light orange",
        Palette::SaVmwPhase => {
            "SA's VMW colours of a phase-detector output: blue → violet → yellow"
        }
        Palette::Bipolar => {
            "Blue for negative, dark at zero, red for positive (phase increment / decrement in \
             the VMW of a phase-detector output, FSK with a zero crossing). The VMW centres its \
             levels on zero when the values cross it; elsewhere Bottom is blue, Top red"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// U-16: the dialog opens with the measured Br in full and the default as SA shows it.
    #[test]
    fn correction_of_br_prefill_keeps_precision() {
        let (e, r) = correct_br_prefill(1199.90139);
        assert_eq!(e, "1199.90139");
        assert_eq!(r, "1200.00");
        assert_eq!(correct_br_check(&e, &r), Ok((1199.90139, 1200.0)));
        let (e, _) = correct_br_prefill(crate::info_overlay::DEFAULT_BR);
        assert_eq!(e, "33.33");
        assert_eq!(correct_br_prefill(2400.0).0, "2400.00");
    }

    #[test]
    fn correction_of_br_gate_is_30_percent() {
        assert_eq!(correct_br_check("2373", "2400"), Ok((2373.0, 2400.0)));
        assert_eq!(correct_br_check("1000", "1300"), Ok((1000.0, 1300.0)));
        assert_eq!(correct_br_check("1000", "700"), Ok((1000.0, 700.0)));
        assert!(correct_br_check("1000", "1301").is_err());
        assert!(correct_br_check("1000", "699").is_err());
        assert!(correct_br_check("33,33", "50").is_err());
        assert_eq!(correct_br_check("33,33", "40"), Ok((33.33, 40.0)));
        assert!(correct_br_check("", "40").is_err());
        assert!(correct_br_check("0", "40").is_err());
        assert!(correct_br_check("-5", "-5").is_err());
    }

    #[test]
    fn close_all_windows_resets_br_sc_and_placements() {
        let mut shared = Shared::default();
        shared.set_br(1200.0);
        shared.set_sc(1800.0);
        let mut mdi = crate::mdi::Mdi::new_maximized();
        let id = Id::unique("w");
        mdi.toggle(id);
        assert!(mdi.is_maximized(id));
        reset_session(&mut shared, &mut mdi);
        assert_eq!(shared, Shared::default());
        assert_eq!(shared.br, crate::info_overlay::DEFAULT_BR);
        assert!(!mdi.is_maximized(id));
        assert!(mdi.open_maximized);
    }

    /// One Br / Sc for the whole session, and the global last measurement wins (SA): a
    /// document with its own ADP Br 1200 / carrier 1700, the session measures Br 1199.9 and
    /// Sc 1800 → WaveForm (LPF), PhasePlane (BR, Carrier) and FSK dem (BR) open with the
    /// session's values. Nothing measured → 33.33 (and the H-marker carrier); CloseAllWindows
    /// resets to that.
    #[test]
    fn measured_br_reaches_modules_at_open_and_close_all_resets_it() {
        use crate::fsk_view::FskWin;
        use crate::info_overlay::DEFAULT_BR;
        let s = sa_core::Signal::new(vec![0.0f32; 8000].into(), 8000.0, "t");
        let mut p = sa_core::SignalParams::default();
        p.set_baud_rate(Some(1200.0), sa_core::ParamSource::Adp);
        p.set_carrier(Some(1700.0), sa_core::ParamSource::Adp);
        let open = |shared: &Shared| {
            let mut wf = WaveView::new(1, &s, WaveMode::Signal);
            wf.set_doc_params(&p, shared);
            let pp = PhasePlaneWin::new(
                2,
                DocId(1),
                "t".into(),
                Selection::default(),
                &p,
                shared,
                1500.0,
            );
            let fsk = FskWin::new(
                3,
                DocId(1),
                "t",
                s.clone(),
                Selection::default(),
                &p,
                shared,
                2,
                Some((-1.0, 1.0)),
            );
            (
                wf.lpf_cutoff(),
                pp.params.br,
                pp.params.carrier,
                fsk.params.br,
            )
        };
        let mut shared = Shared::default();
        let mut mdi = crate::mdi::Mdi::new_maximized();
        assert_eq!(
            open(&shared),
            (DEFAULT_BR, DEFAULT_BR, 1500.0, DEFAULT_BR),
            "nothing measured: 33.33, carrier from the H markers (the document's are not used)"
        );
        shared.set_br(1199.9);
        shared.set_sc(1800.0);
        assert_eq!(open(&shared), (1199.9, 1199.9, 1800.0, 1199.9));
        // push_shared_to_doc: the session's values overwrite the document's (Session source).
        let mut q = p;
        assert!(shared.apply_to(&mut q, true));
        assert_eq!(q.baud_rate.unwrap().value, 1199.9);
        assert_eq!(q.baud_rate.unwrap().source, sa_core::ParamSource::Session);
        assert_eq!(q.carrier.unwrap().value, 1800.0);
        // The last measurement wins.
        shared.set_br(2400.0);
        assert_eq!(open(&shared).0, 2400.0);
        reset_session(&mut shared, &mut mdi);
        assert_eq!(
            open(&shared),
            (DEFAULT_BR, DEFAULT_BR, 1500.0, DEFAULT_BR),
            "CloseAllWindows resets Br / Sc"
        );
    }

    /// Reviewer blocker of 562571b: an ISD corrector output (complex at baseband, carrier =
    /// residual 0.02 Hz, Br = its re-timing clock, both `Derived`) keeps them although the
    /// session measured Sc 1800 / Br 1199.9: PhasePlane opens with 0.02 / 2400 and the
    /// document's parameters are not changed (no spreading to derived documents / Save As).
    #[test]
    fn isd_output_keeps_its_carrier_and_br_against_the_session() {
        let mut shared = Shared::default();
        shared.set_br(1199.9);
        shared.set_sc(1800.0);
        let mut doc = sa_core::SignalParams::default();
        doc.set_baud_rate(Some(2400.0), sa_core::ParamSource::Derived);
        doc.set_carrier(Some(0.02), sa_core::ParamSource::Derived);
        doc.n_ary = Some(4);
        let before = doc;
        // push_shared_to_doc
        assert!(!shared.apply_to(&mut doc, true));
        assert_eq!(doc, before);
        let op = sa_core::OpRecord::new(
            sa_analysis::OpKind::IsdCorrect.name(),
            serde_json::json!({"isd": {"kind": "psk"}}),
        );
        let mut pp = PhasePlaneWin::new(
            1,
            DocId(1),
            "isd".into(),
            Selection::default(),
            &doc,
            &shared,
            1500.0,
        );
        apply_demod_hints(&mut pp, &op);
        assert_eq!((pp.params.carrier, pp.params.br), (0.02, 2400.0));
        assert!(!pp.params.clock_recovery && pp.params.rrc.is_none());
        assert!(pp.dirty);
        // An ordinary document (ADP values) still takes the session's.
        let mut other = sa_core::SignalParams::default();
        other.set_baud_rate(Some(1200.0), sa_core::ParamSource::Adp);
        other.set_carrier(Some(1700.0), sa_core::ParamSource::Adp);
        let pp = PhasePlaneWin::new(
            2,
            DocId(2),
            "o".into(),
            Selection::default(),
            &other,
            &shared,
            1500.0,
        );
        assert_eq!((pp.params.carrier, pp.params.br), (1800.0, 1199.9));
    }

    /// Review of ad1a669: PhasePlane opened on a QAM-16 ISD corrector output opens as QAM-16
    /// (the op's hint), and on a Copy of it (no hint; `n_ary` is copied into every derived
    /// document) not as PSK-16: the output keeps the parent's n-Ary, never the QAM order.
    #[test]
    fn copy_of_a_qam_isd_output_is_not_psk16() {
        use sa_analysis::isd::{IsdParams, IsdSession};
        use sa_analysis::phaseplane::ConstellationKind;
        let g = sa_gen::ShapedParams {
            constellation: sa_gen::Constellation::Qam16,
            pulse: sa_gen::Pulse::rrc(0.35),
            sample_rate: 8000.0,
            carrier: 1800.0,
            baud: 1200.0,
            len: 16_000,
            amp: 0.3,
            complex: false,
            seed: 11,
        };
        let sig = sa_core::Signal::new(
            sa_gen::add_awgn(&sa_gen::shaped(&g), 30.0, 12),
            8000.0,
            "qam16",
        );
        let mut parent = sa_core::SignalParams::default();
        parent.set_baud_rate(Some(1200.0), sa_core::ParamSource::Adp);
        parent.set_carrier(Some(1800.0), sa_core::ParamSource::Adp);
        let ip = IsdParams {
            carrier: 1800.0,
            br: 1200.0,
            kind: ConstellationKind::Qam16,
            n_ary: 16,
            rrc: Some(0.35),
            ..IsdParams::default()
        };
        let mut ses =
            IsdSession::new(&sig, &Selection::default(), &ip, &sa_dsp::no_progress).unwrap();
        ses.step();
        let ses = Box::new(ses);
        let h = sa_jobs::spawn("isd out", move |ctx| {
            loader::run_isd_output(DocId(1), "qam16".into(), None, parent, false, ses, ctx)
        });
        let Some(sa_jobs::JobOutcome::Done(Ok(loader::JobResult::Loaded(l)))) = h.join() else {
            panic!("no ISD output document");
        };
        assert_eq!(l.params.n_ary, None, "the parent's n-Ary, not 16");
        let shared = Shared::default();
        let open = |p: &sa_core::SignalParams, op: &sa_core::OpRecord| {
            let mut pp = PhasePlaneWin::new(
                1,
                DocId(2),
                "d".into(),
                Selection::default(),
                p,
                &shared,
                1500.0,
            );
            apply_demod_hints(&mut pp, op);
            (pp.params.kind, pp.params.n_ary)
        };
        assert_eq!(open(&l.params, &l.op).0, ConstellationKind::Qam16);
        let copy = sa_analysis::Operation::new(sa_analysis::OpKind::Copy)
            .apply(
                &l.signal,
                &Selection::default().with_time(0, l.signal.samples.len() / 2),
                &l.params,
                &sa_dsp::no_progress,
            )
            .unwrap();
        assert_eq!(copy.params.n_ary, None);
        let (kind, n) = open(&copy.params, &copy.record);
        assert!(
            !(kind == ConstellationKind::Psk && n == 16),
            "a Copy of a QAM-16 ISD output opens as PSK-16"
        );
    }

    /// PhasePlane › LoadFile after an ISD output: the ordinary document gets clock recovery
    /// and RRC back; the user's other settings (PLL, roll-off of a hint-free window…) carry
    /// over, and another ISD output keeps them off.
    #[test]
    fn load_file_undoes_isd_hints() {
        use sa_analysis::phaseplane::{DemodParams, PllSpeed};
        let shared = Shared::default();
        let isd_op = sa_core::OpRecord::new(
            sa_analysis::OpKind::IsdCorrect.name(),
            serde_json::json!({"isd": {"kind": "psk"}}),
        );
        let plain_op = sa_core::OpRecord::new("open_file", serde_json::Value::Null);
        let open = |op: &sa_core::OpRecord| {
            let mut pp = PhasePlaneWin::new(
                1,
                DocId(1),
                "a".into(),
                Selection::default(),
                &sa_core::SignalParams::default(),
                &shared,
                1500.0,
            );
            apply_demod_hints(&mut pp, op);
            pp
        };
        let mut isd = open(&isd_op);
        isd.params.pll = PllSpeed::Slow;
        assert!(!isd.params.clock_recovery && isd.params.rrc.is_none());
        let fresh = DemodParams {
            carrier: 1700.0,
            br: 1200.0,
            n_ary: 2,
            ..DemodParams::default()
        };
        // ISD output → ordinary document.
        let p = load_doc_params(&isd.params, &isd.hints, &fresh, &plain_op);
        assert!(p.clock_recovery);
        assert_eq!(p.rrc, DemodParams::default().rrc);
        assert_eq!((p.carrier, p.br, p.n_ary), (1700.0, 1200.0, 2));
        assert_eq!(p.pll, PllSpeed::Slow, "other settings carry over");
        // ISD output → ISD output: still off (also after apply_demod_hints).
        let p = load_doc_params(&isd.params, &isd.hints, &fresh, &isd_op);
        assert!(!p.clock_recovery && p.rrc.is_none());
        // Ordinary → ordinary: the user's own choices are kept.
        let mut plain = open(&plain_op);
        plain.params.clock_recovery = false;
        plain.params.rrc = Some(0.2);
        let p = load_doc_params(&plain.params, &plain.hints, &fresh, &plain_op);
        assert!(!p.clock_recovery);
        assert_eq!(p.rrc, Some(0.2));
    }

    /// Break, then a parameter edit: the late end of the cancelled run does not count as the
    /// end of the new one (the PhasePlane label stays `Break` while the new run is going).
    #[test]
    fn superseded_run_is_not_the_live_one() {
        let job = |win| {
            let handle = sa_jobs::spawn("t", |ctx| {
                while !ctx.is_cancelled() {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Err(sa_jobs::Cancelled)
            });
            PendingJob {
                label: "t".into(),
                handle,
                audio: false,
                spectrum: None,
                follow: None,
                win: Some((win, WinJob::Demod)),
            }
        };
        let old = job(1);
        old.handle.cancel(); // Break
        let mut jobs = vec![job(1)]; // the new run (the old one has just ended)
        assert!(live_win_job(&jobs, 1, WinJob::Demod));
        assert!(!live_win_job(&jobs, 2, WinJob::Demod), "other window");
        assert!(!live_win_job(&jobs, 1, WinJob::Isd), "other kind");
        jobs.push(old);
        jobs[0].handle.cancel(); // Break again: no live run
        assert!(!live_win_job(&jobs, 1, WinJob::Demod));
        for j in jobs {
            let _ = j.handle.join();
        }
    }

    #[test]
    fn status_bar_bits_per_sample() {
        let mut info = sa_core::Signal::new(vec![0.0f32; 4].into(), 8000.0, "x").info;
        assert_eq!(bits_per_sample(&info), "32 (float)");
        for (fmt, bits) in [
            ("PCM 16-bit", "16"),
            ("IEEE float 32-bit", "32"),
            ("PCM 24-bit (extensible)", "24"),
            ("RAW f32 LE I/Q", "32"),
            ("RAW u8", "8"),
        ] {
            info.source_format = Some(fmt.into());
            assert_eq!(bits_per_sample(&info), bits, "{fmt}");
        }
    }
}

#[cfg(test)]
mod wf_back_tests {
    use super::*;
    use sa_core::{DocGraph, OpRecord, Signal};

    #[test]
    fn back_walks_only_wf_made_filters() {
        let s = || Signal::new(vec![0.0f32; 16].into(), 8000.0, "t");
        let op = |n: &str| OpRecord::new(n, serde_json::Value::Null);
        let mut g = DocGraph::default();
        let root = g.insert(None, op("open_file"), s(), Default::default(), "a");
        // A sonogram Copy V (not WF-made), then WF: LPF, HPF, Copy, and an ACF.
        let copy_v = g.insert(Some(root), op("copy"), s(), Default::default(), "b");
        let lpf = g.insert(Some(copy_v), op("lowpass"), s(), Default::default(), "c");
        let hpf = g.insert(Some(lpf), op("highpass"), s(), Default::default(), "d");
        let cp = g.insert(Some(hpf), op("copy"), s(), Default::default(), "e");
        let acf = g.insert(Some(cp), op("acf"), s(), Default::default(), "f");
        let wf: std::collections::HashSet<DocId> = [lpf, hpf, cp, acf].into();
        assert_eq!(
            wf_back_target(&g, &wf, cp),
            Some(copy_v),
            "stops at the sonogram Copy V"
        );
        assert_eq!(wf_back_target(&g, &wf, lpf), Some(copy_v));
        assert_eq!(wf_back_target(&g, &wf, copy_v), None, "not WF-made");
        assert_eq!(wf_back_target(&g, &wf, root), None);
        assert_eq!(wf_back_target(&g, &wf, acf), None, "ACF is not a filter");
        // A closed parent ends the walk at the last live document.
        g.remove(lpf);
        assert_eq!(wf_back_target(&g, &wf, cp), Some(hpf));
    }
}

/// Adds a `Note` row to a document's details unless the same note is already there (a Redo
/// or Reopen must not repeat it).
fn push_note(details: &mut Vec<(String, String)>, text: String) {
    if !details.iter().any(|(k, v)| k == "Note" && *v == text) {
        details.push(("Note".to_string(), text));
    }
}
