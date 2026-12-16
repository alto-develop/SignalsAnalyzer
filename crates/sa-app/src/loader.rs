//! Background file loading through `sa-jobs` (the UI thread never decodes).

use std::ops::ControlFlow;
use std::path::PathBuf;

use sa_analysis::measure::{self, AdpParams, AdpResult, FreqMeasurement};
use sa_analysis::ops::TITLE_SEP;
use sa_analysis::{OpError, OpKind, Operation};
use sa_core::{DocId, OpRecord, Samples, Selection, Signal, SignalParams};
use sa_dsp::spectrum::{
    DEFAULT_MIN_PROMINENCE_DB, PeakRanking, PowerSpectrum, SpectralPeak, WelchParams,
};
use sa_io::{
    ChannelSelection, Endianness, RawFile, RawFormat, SampleType, WavFile, WavFormat,
    WavSampleFormat,
};
use sa_jobs::{Cancelled, JobContext};
use serde_json::json;

use sa_session::Recipe;

use crate::overview::{self, Overview};
use crate::plot_util::Pyramid;

/// Which view a new document window opens with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpenAs {
    /// The sonogram (default).
    #[default]
    Sonogram,
    /// The WaveForm view (results of WF functions, G-3).
    Wave,
    /// The ACF (lag) view.
    Lag,
}

/// How to decode a file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoadSource {
    /// WAV with a channel selection.
    Wav(ChannelSelection),
    /// Headerless samples ("Open As Data").
    Raw(RawFormat),
    /// A SigMF recording (F-11): recording `recording` of an archive (0 for a pair), channel
    /// `channel` (0-based).
    Sigmf { recording: usize, channel: u16 },
}

/// Whether a file opens whole or as a segment (U-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SegmentAsk {
    /// Whole, unless its data is over [`sa_io::LARGE_FILE_BYTES`]: then the segment dialog.
    #[default]
    Auto,
    /// Always the segment dialog (Segment… of the Open file explorer).
    Ask,
    /// Whole, whatever the size (a generated signal, already in memory).
    Whole,
    /// Only this segment.
    Use(sa_io::Segment),
}

/// How to open a file: options carried from the Open file explorer (or the command line)
/// through the header probe, the channel question and the segment dialog to the load job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LoadOptions {
    /// Whole file or a segment (U-7).
    pub segment: SegmentAsk,
    /// Remove the DC offset after reading (U-1, Open file dialog).
    pub remove_dc: bool,
}

impl LoadOptions {
    /// These options with `segment`.
    pub fn with_segment(self, segment: SegmentAsk) -> LoadOptions {
        LoadOptions { segment, ..self }
    }

    /// These options with `remove_dc`.
    pub fn with_remove_dc(self, remove_dc: bool) -> LoadOptions {
        LoadOptions { remove_dc, ..self }
    }
}

/// Prefix of the info-panel lines that go into the collapsible "Metadata" section (SigMF
/// extension keys): `"Metadata\u{1f}tracker:doppler"`.
pub const METADATA_KEY: &str = "Metadata\u{1f}";

/// Result of a background job.
#[derive(Debug)]
pub enum JobResult {
    /// WAV header parsed; the UI decides which channel(s) to load (with `opts`).
    Probed {
        path: PathBuf,
        format: WavFormat,
        opts: LoadOptions,
    },
    /// A raw file (by extension, or forced by `--raw`): the guessed RAW format (sidecar or
    /// SDR file-name hints) and the hints themselves, for the "Open As Data" dialog (F-3, F-9).
    ProbedRaw {
        path: PathBuf,
        format: RawFormat,
        hints: sa_io::RawHints,
        /// The format comes from a WAV header (forced with `--raw` / `--data-start` /
        /// `--prescale`).
        wav: bool,
    },
    /// The file is large (or Segment… asked): the segment dialog picks what to read (U-7).
    NeedsSegment {
        path: PathBuf,
        source: LoadSource,
        extent: sa_io::Extent,
        /// The other options of the open, kept for the load after the dialog.
        opts: LoadOptions,
    },
    /// Signal decoded, or produced by an operation (`Loaded::parent` set).
    Loaded(Box<Loaded>),
    /// A file was written (Save As).
    Saved(PathBuf),
    /// Playback buffer ready (mono, at the device rate). `generation` identifies the
    /// request (stale results are dropped); `truncated` if it was cut to 10 minutes.
    Audio {
        doc: DocId,
        generation: u64,
        buf: Vec<f32>,
        truncated: bool,
        device: crate::audio::DeviceConfig,
    },
    /// A spectrum for the Spectrum window `win` (request number `request`) with its peak lists
    /// ranked by prominence and by level.
    Spectrum {
        win: u64,
        request: u64,
        spec: PowerSpectrum,
        peaks: SpectrumPeaks,
    },
    /// Peak lists of the current spectrum of the Spectrum window `win` (request `request`)
    /// picked again inside `band` (U-17).
    SpectrumPeaks {
        win: u64,
        request: u64,
        band: Option<(f64, f64)>,
        peaks: SpectrumPeaks,
    },
    /// Measurement of Freq of document `doc`.
    Measured { doc: DocId, m: FreqMeasurement },
    /// ADP of document `doc`.
    Adp { doc: DocId, r: AdpResult },
    /// PhasePlane demodulation for window `win` (request `request`).
    Demod {
        win: u64,
        request: u64,
        result: Box<sa_analysis::phaseplane::DemodResult>,
    },
    /// High-resolution spectrum of a PhasePlane window (P-1).
    PpSpectrum { win: u64, spec: PowerSpectrum },
    /// The (q) signal of the Harmonics window `win` (request `request`).
    Involution {
        win: u64,
        request: u64,
        q: Box<sa_analysis::involution::InvolutionSignal>,
        overview: Overview,
        /// The significant lines of the same X^N (`None` if that analysis failed).
        lines: Option<crate::harmonics_view::HarmLines>,
    },
    /// Measurement of Freq in the Harmonics window `win` (H-3): the line `f_w` (Hz of the
    /// (q) signal of request `q_request`) and the real carrier computed from that signal.
    QMeasured {
        win: u64,
        q_request: u64,
        f_w: f64,
        carrier: f64,
    },
    /// Tools › X^N: suggest n-Ary of document `doc`.
    HarmonicsAuto {
        doc: DocId,
        auto: Box<sa_analysis::involution::AutoHarmonics>,
    },
    /// ISD corrector session after a Step / Auto (P-32).
    Isd {
        win: u64,
        session: Box<sa_analysis::isd::IsdSession>,
        view: Box<IsdView>,
    },
    /// File ▸ Open Session…: the session read and its sources checked (E-5).
    SessionChecked {
        path: PathBuf,
        session: Box<sa_session::Session>,
        status: Vec<sa_session::SourceStatus>,
    },
    /// File ▸ Save Session… written.
    SessionSaved(PathBuf),
    /// Documents recomputed for Undo / Redo / Reopen / a session (X-3, E-5), parents first.
    Reopened {
        docs: Vec<(DocId, Signal, Overview)>,
        /// Annotations (F-11) of the recomputed documents that are SigMF files; the other
        /// documents get theirs from their parent.
        annotations: std::collections::HashMap<DocId, std::sync::Arc<sa_core::AnnotationSet>>,
        failed: Vec<(DocId, String)>,
        /// The documents asked for (failures of other ids are ancestors).
        wanted: Vec<DocId>,
        purpose: ReopenPurpose,
    },
    /// Locate… of the missing-source dialog: the located file checked against the saved
    /// fingerprint of source `index`.
    LocatedChecked {
        index: usize,
        path: PathBuf,
        status: sa_session::SourceStatus,
    },
    /// CCF of the fragment `frag` of document `doc` (overlay of its WF window).
    Ccf {
        doc: DocId,
        frag: (usize, usize),
        values: std::sync::Arc<[f32]>,
        pyr: Pyramid,
    },
}

/// Why documents are recomputed (messages, and what follows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReopenPurpose {
    /// Undo of a close, Redo of an operation, History ▸ Reopen: the pending undo step with
    /// this token (see `History::begin`).
    Step(u64),
    /// File ▸ Open Session…: then the active window of the session.
    Session { active: Option<DocId> },
}

/// Inputs of [`run_reopen`]: the history's records (live and closed documents), the sources
/// and what to read for each, the signals in memory (live documents, kept copies) and the
/// documents wanted.
#[derive(Debug, Clone)]
pub struct ReopenInput {
    pub nodes: Vec<sa_session::NodeRecord>,
    pub sources: Vec<sa_session::SourceRecord>,
    pub choices: Vec<sa_session::SourceChoice>,
    pub available: std::collections::HashMap<u64, Signal>,
    pub wanted: Vec<DocId>,
    pub purpose: ReopenPurpose,
}

/// Label prefix of the reopen jobs (the app rolls back pending undo steps when no such job is
/// left without having reported).
pub const REOPENING: &str = "Reopening";

/// Recompute documents (replay of their recipes, E-5 / X-3) and their overviews. Always
/// reports (also when stopped: nothing back, every wanted document "cancelled"), so a pending
/// undo step is settled.
pub fn run_reopen(input: ReopenInput, ctx: &JobContext) -> JobBody {
    let progress = job_progress(ctx, 0.9);
    let wanted: Vec<u64> = input.wanted.iter().map(|d| d.0).collect();
    let cancelled = |input: &ReopenInput| -> JobBody {
        Ok(Ok(JobResult::Reopened {
            docs: Vec::new(),
            annotations: Default::default(),
            failed: input
                .wanted
                .iter()
                .map(|d| (*d, "cancelled".to_string()))
                .collect(),
            wanted: input.wanted.clone(),
            purpose: input.purpose,
        }))
    };
    let Ok(out) = sa_session::replay(
        &input.nodes,
        &input.sources,
        &input.choices,
        &input.available,
        &wanted,
        &progress,
    ) else {
        return cancelled(&input);
    };
    let mut docs = Vec::with_capacity(out.nodes.len());
    let mut annotations = std::collections::HashMap::new();
    for n in out.nodes {
        if ctx.is_cancelled() {
            return cancelled(&input);
        }
        if let Some(set) = reopen_annotations(&input, n.id) {
            annotations.insert(DocId(n.id), set);
        }
        let ov = overview::compute(
            &n.signal.samples,
            n.signal.info.sample_rate,
            overview::DEFAULT_BUCKETS,
        );
        docs.push((DocId(n.id), n.signal, ov));
    }
    Ok(Ok(JobResult::Reopened {
        docs,
        annotations,
        failed: out
            .failed
            .into_iter()
            .map(|(id, m)| (DocId(id), m))
            .collect(),
        wanted: input.wanted,
        purpose: input.purpose,
    }))
}

/// The annotations (F-11) of node `id` when it is a SigMF file (or a segment of one) read from
/// a source: placed on the document's axes from the file's metadata (only the metadata is
/// read). `None` for every other node: results of operations get theirs from the parent.
fn reopen_annotations(
    input: &ReopenInput,
    id: u64,
) -> Option<std::sync::Arc<sa_core::AnnotationSet>> {
    let node = input.nodes.iter().find(|n| n.id == id)?;
    let sa_session::Recipe::Open { source, .. } = &node.recipe else {
        return None;
    };
    let src = input.sources.get(*source)?;
    let sa_session::OpenSpec::Sigmf { recording, .. } = &src.open else {
        return None;
    };
    let path = match input.choices.get(*source)? {
        sa_session::SourceChoice::Use(p) => p,
        sa_session::SourceChoice::Skip => return None,
    };
    let rec = sa_io::sigmf::Recording::open(path, *recording).ok()?;
    let set = rec.annotation_set(src.segment);
    (!set.is_empty()).then(|| std::sync::Arc::new(set))
}

/// File ▸ Open Session…: read the session and check its sources' fingerprints (reads ≤ 2 MiB
/// per source).
pub fn run_session_check(path: PathBuf, _ctx: &JobContext) -> JobBody {
    match sa_session::Session::load(&path) {
        Ok(s) => {
            let status = s.check_sources();
            Ok(Ok(JobResult::SessionChecked {
                path,
                session: Box::new(s),
                status,
            }))
        }
        Err(e) => Ok(Err(format!("{}: {e}", path.display()))),
    }
}

/// File ▸ Save Session…: fingerprint the sources (a source that cannot be read now keeps
/// the fingerprint it had), then write the file.
pub fn run_session_save(path: PathBuf, mut s: sa_session::Session, ctx: &JobContext) -> JobBody {
    for src in &mut s.sources {
        ctx.check()?;
        if let Ok(f) = src.fingerprint_now(&src.path) {
            src.fingerprint = Some(f);
        }
    }
    match s.save(&path) {
        Ok(()) => Ok(Ok(JobResult::SessionSaved(path))),
        Err(e) => Ok(Err(format!("{}: {e}", path.display()))),
    }
}

/// A decoded signal ready to become a document.
#[derive(Debug)]
pub struct Loaded {
    pub signal: Signal,
    pub overview: Overview,
    pub op: OpRecord,
    pub title: String,
    /// Extra lines for the info panel (codec, chunks, ...).
    pub details: Vec<(String, String)>,
    /// Parent document for results of operations (G-3).
    pub parent: Option<DocId>,
    /// Signal parameters (G-5), propagated from the parent.
    pub params: SignalParams,
    /// Initial view of the window.
    pub open_as: OpenAs,
    /// How to recompute the document (X-3 Redo / Reopen, E-5 sessions); `None` for a file
    /// (see `source`).
    pub recipe: Option<Recipe>,
    /// The file and how it was opened, for a document read from a file.
    pub source: Option<SourceSpec>,
    /// Insert under this (previously allocated) id: Redo, Reopen, session restore.
    pub reuse_id: Option<DocId>,
    /// Annotations of the file (SigMF) placed on the document's axes (F-11); results of
    /// operations get theirs from the parent in `add_document`.
    pub annotations: Option<std::sync::Arc<sa_core::AnnotationSet>>,
}

/// A source file and how it was opened (E-5).
#[derive(Debug, Clone, PartialEq)]
pub struct SourceSpec {
    pub path: PathBuf,
    pub open: sa_session::OpenSpec,
    /// Only this segment was read (U-7); `None`: the whole file.
    pub segment: Option<sa_io::Segment>,
    /// The DC offset was removed after reading (U-1, "Remove DC offset" of Open file).
    pub remove_dc: bool,
}

/// Value of a finished job; `Err` is a user-facing error message.
pub type JobValue = Result<JobResult, String>;

/// Return type of a job closure: `Err(Cancelled)` on cancellation.
pub type JobBody = Result<JobValue, Cancelled>;

/// Parse a WAV header. A SigMF recording opens at once by its metadata (channel 1 / the first
/// recording of an archive; the others are listed in the file info). `opts` (segment, Remove
/// DC offset) travel with the result to the load (a raw file goes back to the explorer, where
/// they are chosen again).
pub fn probe(path: PathBuf, force_raw: bool, opts: LoadOptions, ctx: &JobContext) -> JobBody {
    if !force_raw && sa_io::sigmf::is_sigmf(&path) {
        return load_with(
            path,
            LoadSource::Sigmf {
                recording: 0,
                channel: 0,
            },
            opts,
            ctx,
        );
    }
    if force_raw || sa_io::looks_raw(&path) {
        let hints = sa_io::RawHints::from_path(&path);
        // A WAV that cannot be read as data (compressed codec) is an error, never a byte-0
        // guess.
        let (format, wav) = match sa_io::forced_data_format(&path) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e.to_string())),
        };
        return Ok(Ok(JobResult::ProbedRaw {
            path,
            format,
            hints,
            wav,
        }));
    }
    Ok(WavFile::open(&path)
        .map(|w| JobResult::Probed {
            path: path.clone(),
            format: w.format().clone(),
            opts,
        })
        .map_err(|e| {
            let hint = if sa_io::not_wav_hint(&path) {
                " — use File ▸ Open file... with Use options to read it as data"
            } else {
                ""
            };
            format!("{}: {e}{hint}", path.display())
        }))
}

/// Decode a file and compute its overview; a file with more than
/// [`sa_io::LARGE_FILE_BYTES`] of data asks for a segment first (U-7).
#[cfg(test)]
pub fn load(path: PathBuf, source: LoadSource, ctx: &JobContext) -> JobBody {
    load_with(path, source, LoadOptions::default(), ctx)
}

/// How `source` is recorded in a session.
pub fn open_spec(source: LoadSource) -> sa_session::OpenSpec {
    match source {
        LoadSource::Wav(sel) => sa_session::OpenSpec::wav(sel),
        LoadSource::Raw(f) => sa_session::OpenSpec::raw(&f),
        LoadSource::Sigmf { recording, channel } => {
            sa_session::OpenSpec::Sigmf { recording, channel }
        }
    }
}

/// Window title of a segment: `name [00:10:00.000 + 00:05:00.000]`.
pub fn segment_title(name: &str, seg: sa_io::Segment, sample_rate: f64) -> String {
    format!("{name} [{}]", seg.label(sample_rate))
}

/// Info-panel lines of a segment: where it is in the file (the time axes of the window start
/// at 0 at the segment's start). `file_frames`: the length of the whole file, when known.
pub fn segment_details(
    seg: sa_io::Segment,
    sample_rate: f64,
    file_frames: Option<u64>,
) -> Vec<(String, String)> {
    use sa_io::segment::hms;
    let sr = sample_rate;
    let place = match file_frames {
        Some(n) => format!(
            "{} … {} of {} (samples {} … {} of {n})",
            hms(seg.start_secs(sr)),
            hms(seg.end() as f64 / sr),
            hms(n as f64 / sr),
            seg.start,
            seg.end(),
        ),
        None => format!(
            "{} … {} (samples {} … {})",
            hms(seg.start_secs(sr)),
            hms(seg.end() as f64 / sr),
            seg.start,
            seg.end(),
        ),
    };
    vec![
        ("Segment".to_string(), place),
        (
            "Segment offset".to_string(),
            format!(
                "{} s (time 0 of this window is {} in the file)",
                seg.start_secs(sr),
                hms(seg.start_secs(sr))
            ),
        ),
    ]
}

/// [`load`] with the options `opts`:
///
/// * `segment` (U-7): whole, a segment, or ask for one;
/// * `remove_dc` (U-1): subtract the exact mean after reading ("Remove DC offset" of the
///   Open file dialog) — of the segment only when a segment is read. The open record then
///   carries `remove_dc: true` and the removed offset (`dc`, [`sa_analysis::ops::DC_KEY`]);
///   sessions and Reopen read the file the same way (`Recipe::Open::remove_dc`, the source's
///   segment first, then the DC removal).
pub fn load_with(
    path: PathBuf,
    source: LoadSource,
    opts: LoadOptions,
    ctx: &JobContext,
) -> JobBody {
    let open = open_spec(source);
    let remove_dc = opts.remove_dc;
    let ask = opts.segment;
    let segment = match ask {
        SegmentAsk::Use(seg) => Some(seg),
        SegmentAsk::Whole => None,
        SegmentAsk::Auto | SegmentAsk::Ask => {
            let extent = match sa_session::replay::source_extent(&path, &open) {
                Ok(e) => e,
                Err(e) => return Ok(Err(e)),
            };
            if ask == SegmentAsk::Ask || extent.is_large() {
                return Ok(Ok(JobResult::NeedsSegment {
                    path,
                    source,
                    extent,
                    opts,
                }));
            }
            None
        }
    };
    // The segment as read (clamped); the whole file is no segment.
    let (segment, extent) = match segment {
        Some(seg) => match sa_session::replay::source_extent(&path, &open) {
            Ok(e) => {
                let seg = seg.clamp(e.frames);
                if seg.len == 0 {
                    return Ok(Err(format!(
                        "{}: the segment is empty or past the end of the file",
                        path.display()
                    )));
                }
                if seg.is_whole(e.frames) {
                    (None, None)
                } else {
                    (Some(seg), Some(e))
                }
            }
            Err(e) => return Ok(Err(e)),
        },
        None => (None, None),
    };
    let spec = SourceSpec {
        remove_dc,
        path: std::path::absolute(&path).unwrap_or_else(|_| path.clone()),
        open,
        segment,
    };
    // Decoding is ~90 % of the work; the overview the rest.
    let mut progress = |f: f32| {
        ctx.set_progress(0.9 * f);
        if ctx.is_cancelled() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let mut annotations = None;
    let res = match source {
        LoadSource::Wav(sel) => WavFile::open(&path).and_then(|w| {
            let f = w.format();
            let mut details = vec![
                (
                    "Codec".to_string(),
                    format!("{} (format tag 0x{:04X})", f.codec, f.raw_format_tag),
                ),
                ("Channels in file".into(), f.channels.to_string()),
                ("Bits per sample".into(), f.bits_per_sample.to_string()),
                ("Chunks".into(), f.chunks.join(", ")),
            ];
            // SDR recordings (F-9): the `auxi` chunk's centre frequency, time and recorder.
            if f.rf64 {
                details.push(("Container".into(), "RF64".into()));
            }
            if let Some(c) = f.center_hz() {
                details.push(("Centre frequency".into(), sa_io::sigmf::hz_text(c)));
            }
            if let Some(t) = f.start_utc() {
                details.push(("Date/time".into(), t.to_string()));
            }
            if let Some(a) = &f.auxi {
                if let Some(m) = &a.radio_model {
                    details.push(("Radio".into(), m.clone()));
                }
                if let Some(r) = a.recorder() {
                    details.push(("Recorder".into(), r));
                }
            }
            let sig = w.read_segment_with_progress(sel, segment, &mut progress)?;
            let sel_json = match sel {
                ChannelSelection::Single(c) => json!({"channel": c}),
                ChannelSelection::Iq { i, q } => json!({"iq": [i, q]}),
            };
            let mut open_params = json!({"path": path, "selection": sel_json});
            if let (Some(c), Some(o)) = (f.center_hz(), open_params.as_object_mut()) {
                o.insert("frequency".into(), json!(c));
            }
            let meta = f.sa_meta.clone();
            Ok((sig, OpRecord::new("open_wav", open_params), details, meta))
        }),
        LoadSource::Raw(fmt) => RawFile::open(&path, fmt).and_then(|r| {
            let mut details = vec![("File size".to_string(), format!("{} bytes", r.file_len()))];
            if let Some(c) = sa_io::RawHints::from_path(&path).center_hz {
                details.push((
                    "Centre frequency (file name)".to_string(),
                    format!("{c} Hz"),
                ));
            }
            let sig = r.read_segment_with_progress(segment, &mut progress)?;
            let meta = sa_io::read_sidecar_meta(&path);
            Ok((
                sig,
                OpRecord::new(
                    "open_raw",
                    json!({
                        "path": path,
                        "sample_type": fmt.sample_type.name(),
                        "endianness": match fmt.endianness {
                            Endianness::Little => "little",
                            Endianness::Big => "big",
                        },
                        "interleaved_iq": fmt.interleaved_iq,
                        "sample_rate": fmt.sample_rate,
                        "data_start": fmt.data_start,
                        "data_len": fmt.data_len,
                        "channels": fmt.channels,
                        "channel": fmt.channel,
                        "prescale": fmt.prescale,
                    }),
                ),
                details,
                meta,
            ))
        }),
        LoadSource::Sigmf { recording, channel } => sa_io::sigmf::Recording::open(&path, recording)
            .and_then(|r| {
                let details = sigmf_details(&r, channel);
                let sig = r.read_segment_with_progress(channel, segment, &mut progress)?;
                let set = r.annotation_set(segment);
                if !set.is_empty() {
                    annotations = Some(std::sync::Arc::new(set));
                }
                let op = OpRecord::new(
                    "open_sigmf",
                    json!({
                        "path": path,
                        "recording": recording,
                        "channel": channel,
                        "datatype": r.meta.datatype.name(),
                        "sample_rate": r.meta.sample_rate,
                        "frequency": r.meta.centre_frequency(),
                    }),
                );
                Ok((sig, op, details, r.meta.sa_meta.clone()))
            }),
    };
    let (mut signal, mut op, mut details, meta) = match res {
        Ok(v) => v,
        Err(sa_io::Error::Cancelled) => return Err(Cancelled),
        Err(e) => return Ok(Err(format!("{}: {e}", path.display()))),
    };
    ctx.check()?;
    if remove_dc {
        // Decoding reported 0…0.9; the two DC passes 0.9…0.98, cancellable.
        let dc_progress = |f: f32| {
            ctx.set_progress(0.9 + 0.08 * f);
            if ctx.is_cancelled() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let (y, dc) =
            sa_dsp::dc::remove_dc(&signal.samples, &dc_progress).map_err(|_| Cancelled)?;
        signal.samples = y;
        if let Some(obj) = op.params.as_object_mut() {
            obj.insert("remove_dc".into(), json!(true));
            obj.insert(sa_analysis::ops::DC_KEY.into(), json!(dc.to_vec()));
        }
    }
    let overview = overview::compute(
        &signal.samples,
        signal.info.sample_rate,
        overview::DEFAULT_BUCKETS,
    );
    let mut title = signal.info.source.clone();
    if let (Some(seg), Some(ext)) = (segment, extent) {
        title = segment_title(&title, seg, ext.sample_rate);
        details.splice(
            0..0,
            segment_details(seg, ext.sample_rate, Some(ext.frames)),
        );
        if let Some(obj) = op.params.as_object_mut() {
            obj.insert(
                "segment".into(),
                json!({"start": seg.start, "len": seg.len, "sample_rate": ext.sample_rate}),
            );
        }
    }
    if remove_dc {
        title.push_str(" (DC removed)");
    }
    // Signals Analyzer metadata (Save As): restore the parameters and keep the operation and
    // demodulation hints in the open record (G-5).
    let mut params = SignalParams::default();
    if let Some(m) = meta.as_deref().and_then(sa_core::DocMeta::parse) {
        params = m.params;
        // The ISD corrector's Br / residual carrier stay intrinsic (files written before the
        // `Derived` source have them as Measured / Manual).
        sa_analysis::ops::mark_intrinsic(&m.op.name, &mut params);
        details.push((
            "Saved from".to_string(),
            format!("{} ({})", m.op.name, m.writer),
        ));
        if let Some(obj) = op.params.as_object_mut()
            && let Ok(v) = serde_json::to_value(&m)
        {
            obj.insert("meta".into(), v);
        }
    }
    // The DC removal takes away the absolute level of a frequency trace (as the Remove DC
    // offset operation and HPF do): its values are no longer absolute Hz.
    if remove_dc {
        params.hz_scale = false;
    }
    // A SigMF recording's RF centre (captures[0] core:frequency) follows the document.
    if matches!(op.name.as_str(), "open_sigmf" | "open_wav")
        && let Some(f) = op.params.get("frequency").and_then(|f| f.as_f64())
    {
        params.rf_centre = Some(f);
    }
    Ok(Ok(JobResult::Loaded(Box::new(Loaded {
        signal,
        overview,
        op,
        title,
        details,
        parent: None,
        params,
        open_as: OpenAs::Sonogram,
        recipe: None,
        source: Some(spec),
        reuse_id: None,
        annotations,
    }))))
}

/// Info-panel lines of a SigMF recording: the metadata summary, which channel / recording is
/// shown, and the extension keys (under [`METADATA_KEY`]).
fn sigmf_details(r: &sa_io::sigmf::Recording, channel: u16) -> Vec<(String, String)> {
    // Sample rate and samples are rows of the info panel already.
    let mut d: Vec<(String, String)> = r
        .info_lines(50)
        .into_iter()
        .filter(|(k, _)| k != "Sample rate" && k != "Samples")
        .collect();
    if r.meta.num_channels > 1 {
        d.insert(
            0,
            (
                "Channel".to_string(),
                format!(
                    "{} of {} (core:num_channels; another channel: File ▸ Open file..., \
                     Channel under the info box)",
                    channel + 1,
                    r.meta.num_channels
                ),
            ),
        );
    }
    d.extend(
        r.extension_lines()
            .into_iter()
            .map(|(k, v)| (format!("{METADATA_KEY}{k}"), v)),
    );
    d
}

/// Progress callback for `sa-dsp` that forwards to a job (scaled to `[0, scale]`) and
/// requests cancellation when the job is stopped.
pub(crate) fn job_progress(
    ctx: &JobContext,
    scale: f32,
) -> impl Fn(f32) -> ControlFlow<()> + Sync + '_ {
    move |f| {
        ctx.set_progress(scale * f);
        if ctx.is_cancelled() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }
}

/// Input of an operation job: a snapshot of the parent document (samples are shared, never
/// copied or modified).
#[derive(Debug, Clone)]
pub struct OpInput {
    pub parent: DocId,
    pub parent_title: String,
    pub signal: Signal,
    pub selection: Selection,
    pub params: SignalParams,
    /// View of the result window (ACF results always open as the lag view).
    pub open_as: OpenAs,
}

/// Run a signal-preparation operation in the background (G-3, G-6).
pub fn run_op(op: Operation, input: OpInput, ctx: &JobContext) -> JobBody {
    let progress = job_progress(ctx, 0.95);
    let d = match op.apply(&input.signal, &input.selection, &input.params, &progress) {
        Ok(d) => d,
        Err(OpError::Cancelled) => return Err(Cancelled),
        Err(OpError::Invalid(m)) => return Ok(Err(format!("{}: {m}", op.kind.label()))),
    };
    ctx.check()?;
    let overview = overview::compute(
        &d.signal.samples,
        d.signal.info.sample_rate,
        overview::DEFAULT_BUCKETS,
    );
    let details = vec![
        ("Operation".to_string(), d.record.name.clone()),
        ("Parameters".to_string(), d.record.params.to_string()),
        ("Derived from".to_string(), input.parent_title.clone()),
    ];
    Ok(Ok(JobResult::Loaded(Box::new(Loaded {
        title: derived_title(&input.parent_title, &d.label, &op),
        signal: d.signal,
        overview,
        op: d.record,
        details,
        parent: Some(input.parent),
        params: d.params,
        open_as: if op.kind == OpKind::Acf {
            OpenAs::Lag
        } else {
            input.open_as
        },
        recipe: Some(Recipe::Op {
            operation: op,
            selection: input.selection,
            params: input.params,
        }),
        source: None,
        reuse_id: None,
        annotations: None,
    }))))
}

/// SA's window-title suffix of R / S results (SA shot article448_2): `(r_<SR>)` for Resample,
/// `(s_<±Δf>)` for Shift, `(du)` for the double half-wave detector; empty for other
/// operations.
pub fn sa_title_suffix(op: &Operation) -> String {
    let n = |v: f64| crate::info_overlay::num(v, 6);
    match op.kind {
        OpKind::Resample => op
            .params
            .sr
            .map_or(String::new(), |v| format!("(r_{})", n(v))),
        OpKind::Shift => op.params.hz.map_or(String::new(), |v| {
            format!("(s_{}{})", if v >= 0.0 { "+" } else { "" }, n(v))
        }),
        // SA's `(du<n>)` (shot of 6.2.1.2); no counter here.
        OpKind::DoubleHalfWave => "(du)".into(),
        _ => String::new(),
    }
}

/// Title of a derived document: SA's suffix appended directly for R / S
/// (`<parent>(r_11333334)`), else `<parent> ▸ <label>`.
pub fn derived_title(parent: &str, label: &str, op: &Operation) -> String {
    let suffix = sa_title_suffix(op);
    if suffix.is_empty() {
        format!("{parent}{TITLE_SEP}{label}")
    } else {
        format!("{parent}{suffix}")
    }
}

fn op_err(what: &str, e: OpError) -> Result<JobValue, Cancelled> {
    match e {
        OpError::Cancelled => Err(Cancelled),
        OpError::Invalid(m) => Ok(Err(format!("{what}: {m}"))),
    }
}

/// Peak lists of a spectrum, computed in the job (they scan the whole spectrum).
#[derive(Debug, Clone, Default)]
pub struct SpectrumPeaks {
    /// By prominence (at least the default minimum prominence).
    pub prominence: Vec<SpectralPeak>,
    /// By level (all local maxima).
    pub level: Vec<SpectralPeak>,
}

/// Longest peak list kept per ranking.
pub const MAX_PEAKS: usize = 50;

/// SP-1 spectrum of a selection for a Spectrum window, with its peak lists in the H band.
pub fn run_spectrum(
    win: u64,
    request: u64,
    signal: Signal,
    sel: Selection,
    params: WelchParams,
    ctx: &JobContext,
) -> JobBody {
    let progress = job_progress(ctx, 0.9);
    let spec = match measure::spectrum(&signal, &sel, &params, &progress) {
        Ok(s) => s,
        Err(e) => return op_err("Spectrum", e),
    };
    ctx.check()?;
    let peaks = spectrum_peaks(&spec, sel.freq);
    Ok(Ok(JobResult::Spectrum {
        win,
        request,
        spec,
        peaks,
    }))
}

/// The peak lists of `spec` inside `band` (`None`: the whole spectrum).
pub fn spectrum_peaks(spec: &PowerSpectrum, band: Option<(f64, f64)>) -> SpectrumPeaks {
    SpectrumPeaks {
        prominence: spec.peaks_by(
            MAX_PEAKS,
            band,
            None,
            PeakRanking::Prominence,
            DEFAULT_MIN_PROMINENCE_DB,
        ),
        level: spec.peaks_by(MAX_PEAKS, band, None, PeakRanking::Level, f64::NEG_INFINITY),
    }
}

/// U-17: the peak lists of an already computed spectrum picked again inside `band` (the H
/// markers moved); no new FFT.
pub fn run_spectrum_peaks(
    win: u64,
    request: u64,
    spec: std::sync::Arc<PowerSpectrum>,
    band: Option<(f64, f64)>,
    ctx: &JobContext,
) -> JobBody {
    ctx.check()?;
    let peaks = spectrum_peaks(&spec, band);
    ctx.check()?;
    Ok(Ok(JobResult::SpectrumPeaks {
        win,
        request,
        band,
        peaks,
    }))
}

/// C-3 Measurement of Freq.
pub fn run_measure(doc: DocId, signal: Signal, sel: Selection, ctx: &JobContext) -> JobBody {
    let progress = job_progress(ctx, 1.0);
    match measure::measure_freq(&signal, &sel, &progress) {
        Ok(m) => Ok(Ok(JobResult::Measured { doc, m })),
        Err(e) => op_err("Measurement of Freq", e),
    }
}

/// B-2 ADP (`hz_scale`: the document is a phase-detector output, values in Hz).
pub fn run_adp(
    doc: DocId,
    signal: Signal,
    sel: Selection,
    hz_scale: bool,
    ctx: &JobContext,
) -> JobBody {
    let progress = job_progress(ctx, 1.0);
    let p = AdpParams {
        hz_scale,
        ..AdpParams::default()
    };
    match measure::adp(&signal, &sel, &p, &progress) {
        Ok(r) => Ok(Ok(JobResult::Adp { doc, r })),
        Err(e) => op_err("ADP", e),
    }
}

/// T-22 CCF for the WF overlay (W-7): the registry operation, plus a min/max pyramid.
pub fn run_ccf(doc: DocId, signal: Signal, sel: Selection, ctx: &JobContext) -> JobBody {
    let progress = job_progress(ctx, 0.95);
    let op = Operation::new(OpKind::Ccf);
    let d = match op.apply(&signal, &sel, &SignalParams::default(), &progress) {
        Ok(d) => d,
        Err(e) => return op_err("CCF", e),
    };
    ctx.check()?;
    let frag = sel
        .time_clamped(signal.info.len)
        .unwrap_or((0, signal.info.len));
    // The CCF is always real; keep its shared buffer (no copy).
    let values: std::sync::Arc<[f32]> = match d.signal.samples {
        sa_core::Samples::Real(v) => v,
        sa_core::Samples::Complex(_) => std::sync::Arc::from(Vec::new()),
    };
    let pyr = Pyramid::build(values.len(), |i| values[i]);
    Ok(Ok(JobResult::Ccf {
        doc,
        frag,
        values,
        pyr,
    }))
}

/// Display data of an ISD session, computed in the job.
#[derive(Debug, Clone, Default)]
pub struct IsdView {
    /// Corrected constellation.
    pub after: Vec<sa_core::Complex32>,
    /// Spectrum of y^N of the corrected signal and its expected lines (Hz).
    pub spectrum: Option<(PowerSpectrum, [f64; 3])>,
}

/// Demodulate for a PhasePlane window, writing the running carrier / BR estimates to `live`
/// (the window's tracked `Carrier` / `BR` fields read it once per frame). With `corrected`
/// (the ISD corrector is on, `Corr-ON`) the corrected signal is demodulated instead
/// ([`sa_analysis::isd::IsdSession::demodulate_corrected`]).
#[allow(clippy::too_many_arguments)]
pub fn run_demod(
    win: u64,
    request: u64,
    signal: Signal,
    sel: Selection,
    params: sa_analysis::phaseplane::DemodParams,
    live: crate::phaseplane_view::LiveTrack,
    corrected: Option<Box<sa_analysis::isd::IsdSession>>,
    ctx: &JobContext,
) -> JobBody {
    let progress = job_progress(ctx, 1.0);
    let mut on_track = |t| {
        if let Ok(mut g) = live.lock() {
            *g = Some(t);
        }
    };
    let r = match &corrected {
        Some(ses) => ses.demodulate_corrected(&params, &progress, &mut on_track),
        None => sa_analysis::phaseplane::demodulate_tracked(
            &signal,
            &sel,
            &params,
            &progress,
            &mut on_track,
        ),
    };
    match r {
        Ok(r) => Ok(Ok(JobResult::Demod {
            win,
            request,
            result: Box::new(r),
        })),
        Err(e) => op_err("PhasePlane", e),
    }
}

/// High-resolution spectrum of the V fragment for a PhasePlane window (P-1).
pub fn run_pp_spectrum(win: u64, signal: Signal, sel: Selection, ctx: &JobContext) -> JobBody {
    let progress = job_progress(ctx, 1.0);
    let n = sel
        .time_clamped(signal.info.len)
        .map_or(signal.info.len, |(a, b)| b - a);
    let p = WelchParams {
        fft_size: n.next_power_of_two().clamp(1024, 1 << 16),
        zero_pad: 2,
        ..WelchParams::default()
    };
    match measure::spectrum(&signal, &sel, &p, &progress) {
        Ok(spec) => Ok(Ok(JobResult::PpSpectrum { win, spec })),
        Err(e) => op_err("Spectrum", e),
    }
}

/// H-1: the (q) signal of the Harmonics window (X^N relative to `carrier`) and its overview,
/// plus the significant lines of X^N (`sa harmonics --n N [--br BR]`), with `br` the
/// session's Br for their sidelines and the band centre.
#[allow(clippy::too_many_arguments)]
pub fn run_involution(
    win: u64,
    request: u64,
    signal: Signal,
    sel: Selection,
    n: u32,
    carrier: f64,
    normalize: sa_dsp::involution::Normalize,
    br: Option<f64>,
    ctx: &JobContext,
) -> JobBody {
    let progress = job_progress(ctx, 0.95);
    let p = sa_analysis::involution::HarmonicsParams {
        n,
        normalize,
        br,
        ..sa_analysis::involution::HarmonicsParams::default()
    };
    let (q, lines) = match sa_analysis::involution::involution_signal_and_lines(
        &signal, &sel, carrier, &p, &progress,
    ) {
        Ok(v) => v,
        Err(e) => return op_err("Harmonics", e),
    };
    let lines = lines.map(|r| crate::harmonics_view::HarmLines::from_result(&r));
    ctx.check()?;
    let overview = overview::compute(
        &q.signal.samples,
        q.signal.info.sample_rate,
        overview::DEFAULT_BUCKETS,
    );
    Ok(Ok(JobResult::Involution {
        win,
        request,
        q: Box::new(q),
        overview,
        lines,
    }))
}

/// H-3: Measurement of Freq in the (q) window; the line is converted to the real carrier
/// with the job's own (q) signal (`fc + f/N`), so a later Stⁿ cannot change the result.
pub fn run_q_measure(
    win: u64,
    q_request: u64,
    q: std::sync::Arc<sa_analysis::involution::InvolutionSignal>,
    sel: Selection,
    ctx: &JobContext,
) -> JobBody {
    let progress = job_progress(ctx, 1.0);
    match measure::measure_freq(&q.signal, &sel, &progress) {
        Ok(m) => Ok(Ok(JobResult::QMeasured {
            win,
            q_request,
            f_w: m.line.freq,
            carrier: q.carrier_of(m.line.freq),
        })),
        Err(e) => op_err("Measurement of Freq", e),
    }
}

/// Tools › X^N: suggest n-Ary (the automatic search of the involution module).
pub fn run_harmonics_auto(
    doc: DocId,
    signal: Signal,
    sel: Selection,
    br: Option<f64>,
    ctx: &JobContext,
) -> JobBody {
    let progress = job_progress(ctx, 1.0);
    match sa_analysis::involution::auto_with(&signal, &sel, br, &progress) {
        Ok(mut a) => {
            a.result = None;
            Ok(Ok(JobResult::HarmonicsAuto {
                doc,
                auto: Box::new(a),
            }))
        }
        Err(e) => op_err("X^N auto", e),
    }
}

/// File › Demo…: a generated test signal (sa-gen) as a new document.
pub fn run_demo(kind: DemoKind, ctx: &JobContext) -> JobBody {
    ctx.set_progress(0.1);
    let sr = sa_gen::demo::DEMO_SR;
    let samples = kind.samples();
    ctx.check()?;
    let signal = Signal::new(samples, sr, format!("Demo: {}", kind.label()));
    let overview = overview::compute(&signal.samples, sr, overview::DEFAULT_BUCKETS);
    Ok(Ok(JobResult::Loaded(Box::new(Loaded {
        title: format!("Demo — {}", kind.label()),
        signal,
        overview,
        op: OpRecord::new(sa_session::DEMO_OP, json!({ "kind": kind.label() })),
        details: vec![("Generated".into(), kind.label().into())],
        parent: None,
        params: SignalParams::default(),
        open_as: OpenAs::Sonogram,
        recipe: Some(Recipe::Demo {
            name: kind.label().to_string(),
        }),
        source: None,
        reuse_id: None,
        annotations: None,
    }))))
}

/// Demo signals of File › Demo… (the synthesis is in `sa-gen`, so sessions replay them from
/// the CLI too).
pub use sa_gen::demo::DemoKind;

/// What an ISD job does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IsdTask {
    /// Prepare a new session (P-31 parameters).
    New(sa_analysis::isd::IsdParams),
    /// New session and one Step.
    NewStep(sa_analysis::isd::IsdParams),
    /// New session and Auto.
    NewAuto(sa_analysis::isd::IsdParams, usize),
    /// One Step.
    Step,
    /// Steps until converged (at most this many).
    Auto(usize),
}

/// Run an ISD task; the session travels into the job and back.
pub fn run_isd(
    win: u64,
    signal: Signal,
    sel: Selection,
    session: Option<Box<sa_analysis::isd::IsdSession>>,
    task: IsdTask,
    ctx: &JobContext,
) -> JobBody {
    use sa_analysis::isd::IsdSession;
    let progress = job_progress(ctx, 0.9);
    let mut ses = match (task, session) {
        (IsdTask::New(p) | IsdTask::NewStep(p) | IsdTask::NewAuto(p, _), _) => {
            match IsdSession::new(&signal, &sel, &p, &progress) {
                Ok(s) => Box::new(s),
                Err(e) => return op_err("ISD corrector", e),
            }
        }
        (_, Some(s)) => s,
        (_, None) => return Ok(Err("ISD corrector: no session".into())),
    };
    match task {
        IsdTask::New(_) => {}
        IsdTask::Step | IsdTask::NewStep(_) => match ses.step_with(&progress) {
            // Stop between iterations: keep the iterations done.
            Ok(_) | Err(OpError::Cancelled) => {}
            Err(e) => return op_err("ISD corrector", e),
        },
        IsdTask::Auto(n) | IsdTask::NewAuto(_, n) => match ses.auto(n, &progress) {
            Ok(()) | Err(OpError::Cancelled) => {}
            Err(e) => return op_err("ISD corrector", e),
        },
    }
    // AM mode shows the envelope with the clock line, X^N mode the X^N spectrum.
    let view = IsdView {
        after: ses.constellation(sa_analysis::isd::MAX_SHOWN),
        spectrum: ses.mode_spectrum().ok(),
    };
    Ok(Ok(JobResult::Isd {
        win,
        session: ses,
        view: Box::new(view),
    }))
}

/// Save the ISD result as a new document (P-33, G-3).
pub fn run_isd_output(
    parent: DocId,
    parent_title: String,
    source_path: Option<PathBuf>,
    parent_params: SignalParams,
    session: Box<sa_analysis::isd::IsdSession>,
    ctx: &JobContext,
) -> JobBody {
    let progress = job_progress(ctx, 0.95);
    let (y, sr, df) = match session.output(&progress) {
        Ok(v) => v,
        Err(e) => return op_err("ISD corrector", e),
    };
    let p = session.params();
    let last = session.history().last().copied();
    let label = format!(
        "ISD corrector {} ({} taps), MER {:.1} → {:.1} dB",
        p.mode_label(),
        p.taps,
        session.mer_before(),
        last.map_or(f64::NAN, |l| l.mer_db)
    );
    let mut signal = Signal::new(y, sr, label.clone());
    signal.info.source_path = source_path;
    let overview = overview::compute(&signal.samples, sr, overview::DEFAULT_BUCKETS);
    // Br (the re-timing clock) and the residual carrier are intrinsic to the output: the
    // session's Br / Sc never replace them.
    let mut params = parent_params;
    params.set_carrier(Some(df), sa_core::ParamSource::Derived);
    params.set_baud_rate(Some(p.br), sa_core::ParamSource::Derived);
    let op = OpRecord::new(
        OpKind::IsdCorrect.name(),
        json!({
            "isd": p,
            "time": [session.range().0, session.range().1],
            "steps_run": session.history().len(),
            "mer_before_db": session.mer_before(),
            "mer_after_db": last.map(|l| l.mer_db),
            "residual_carrier_hz": df,
            "taps_out": session.taps().iter().map(|t| [t.re, t.im]).collect::<Vec<_>>(),
        }),
    );
    let details = vec![
        ("Operation".to_string(), op.name.clone()),
        ("Parameters".to_string(), op.params.to_string()),
        ("Derived from".to_string(), parent_title.clone()),
    ];
    Ok(Ok(JobResult::Loaded(Box::new(Loaded {
        title: format!("{parent_title}{TITLE_SEP}{label}"),
        signal,
        overview,
        op,
        details,
        parent: Some(parent),
        params,
        open_as: OpenAs::Sonogram,
        recipe: Some(Recipe::Unavailable {
            reason: "ISD corrector output (an interactive session): run the ISD corrector \
                     again in PhasePlane"
                .into(),
        }),
        source: None,
        reuse_id: None,
        annotations: None,
    }))))
}

/// File formats of Save As (E-1, C-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SaveFormat {
    /// WAV 32-bit float (lossless).
    #[default]
    WavF32,
    /// WAV 16-bit PCM.
    WavPcm16,
    /// RAW little-endian float32.
    RawF32,
    /// RAW little-endian int16.
    RawI16,
    /// SigMF pair (`.sigmf-meta` + `.sigmf-data`, `cf32_le` / `rf32_le`; F-11).
    Sigmf,
}

impl SaveFormat {
    pub const ALL: [SaveFormat; 5] = [
        SaveFormat::WavF32,
        SaveFormat::WavPcm16,
        SaveFormat::RawF32,
        SaveFormat::RawI16,
        SaveFormat::Sigmf,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SaveFormat::WavF32 => "WAV, 32-bit float",
            SaveFormat::WavPcm16 => "WAV, 16-bit PCM",
            SaveFormat::RawF32 => "RAW, 32-bit float (little-endian)",
            SaveFormat::RawI16 => "RAW, 16-bit signed (little-endian)",
            SaveFormat::Sigmf => "SigMF, 32-bit float (.sigmf-meta + .sigmf-data)",
        }
    }

    /// `true` for the integer formats (16-bit PCM WAV, int16 RAW): they clamp to ±1, so a
    /// document in Hz (`SignalParams::hz_scale`) cannot be saved in them.
    pub fn is_integer(self) -> bool {
        matches!(self, SaveFormat::WavPcm16 | SaveFormat::RawI16)
    }

    pub fn extension(self) -> &'static str {
        match self {
            SaveFormat::WavF32 | SaveFormat::WavPcm16 => "wav",
            SaveFormat::RawF32 | SaveFormat::RawI16 => "raw",
            SaveFormat::Sigmf => "sigmf-meta",
        }
    }
}

/// Write a signal (E-1): real → mono, I/Q → stereo WAV (L = I, R = Q) / interleaved RAW.
pub fn save(
    path: PathBuf,
    samples: Samples,
    sample_rate: f64,
    format: SaveFormat,
    meta: Option<String>,
    ctx: &JobContext,
) -> JobBody {
    ctx.check()?;
    Ok(write_signal(&path, &samples, sample_rate, format, meta.as_deref()).map(JobResult::Saved))
}

/// Write `samples` to `path` in `format` with the Signals Analyzer metadata `meta` (WAV saOP
/// chunk / RAW sidecar / SigMF `sa:meta`); returns the file written (SigMF: the
/// `.sigmf-meta`); the error is a user-facing message.
fn write_signal(
    path: &std::path::Path,
    samples: &Samples,
    sample_rate: f64,
    format: SaveFormat,
    meta: Option<&str>,
) -> Result<PathBuf, String> {
    // Readers open the file as I/Q when its metadata says so.
    let meta = meta.map(|m| sa_core::DocMeta::with_iq(m, matches!(samples, Samples::Complex(_))));
    let meta = meta.as_deref();
    let r = match format {
        SaveFormat::WavF32 => {
            sa_io::write_wav_file_meta(path, samples, sample_rate, WavSampleFormat::Float32, meta)
        }
        SaveFormat::WavPcm16 => {
            sa_io::write_wav_file_meta(path, samples, sample_rate, WavSampleFormat::Pcm16, meta)
        }
        SaveFormat::RawF32 | SaveFormat::RawI16 => (|| {
            use std::io::Write;
            let t = if format == SaveFormat::RawF32 {
                SampleType::F32
            } else {
                SampleType::I16
            };
            // An hz_scale trace (Hz values) is refused in int16 before the file is created.
            sa_io::check_hz_scale_format(meta, t)?;
            let mut w = std::io::BufWriter::new(std::fs::File::create(path)?);
            sa_io::write_raw(&mut w, samples, t, Endianness::Little)?;
            w.flush()?;
            // Sidecar with the exact SR and format; Open As Data prefills from it.
            sa_io::write_sidecar_meta(
                path,
                &RawFormat {
                    sample_type: t,
                    endianness: Endianness::Little,
                    interleaved_iq: matches!(samples, Samples::Complex(_)),
                    sample_rate,
                    ..RawFormat::default()
                },
                meta,
            )
        })(),
        SaveFormat::Sigmf => {
            // The RF centre of the document (kept / moved by its operations, F-11).
            let frequency = meta
                .and_then(sa_core::DocMeta::parse)
                .and_then(|m| m.params.rf_centre);
            let opts = sa_io::sigmf::WriteOptions {
                frequency,
                sa_meta: meta,
                ..Default::default()
            };
            sa_io::sigmf::write_sigmf(path, samples, sample_rate, &opts).map(|_| ())
        }
    };
    let written = if format == SaveFormat::Sigmf {
        sa_io::sigmf::output_paths(path).0
    } else {
        path.to_path_buf()
    };
    r.map(|()| written)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Where File › Generate signal… puts the generated signal (GEN-2).
#[derive(Debug, Clone, PartialEq)]
pub enum GenTarget {
    /// A new document window without a file.
    Open,
    /// Write the file, then open it.
    Save { path: PathBuf, format: SaveFormat },
}

/// File › Generate signal… (GEN-1, GEN-2): synthesize `spec` (the same `sa_gen::generate` as
/// `sa gen`) and open it as a new document, or save it with its settings in the file's
/// metadata and open the file.
pub fn run_generate(spec: sa_gen::GenSpec, target: GenTarget, ctx: &JobContext) -> JobBody {
    let progress = job_progress(ctx, if target == GenTarget::Open { 0.9 } else { 0.7 });
    let g = match sa_gen::generate(&spec, &progress) {
        Ok(g) => g,
        Err(sa_gen::GenError::Cancelled) => return Err(Cancelled),
        Err(e) => return Ok(Err(format!("Generate signal: {e}"))),
    };
    let op = OpRecord::new(sa_gen::spec::GENERATE_OP, spec.op_params());
    let title = spec.title();
    let cli = spec.cli_line();
    match target {
        GenTarget::Open => {
            ctx.check()?;
            let signal = Signal::new(g.samples, g.sample_rate, title.clone());
            let overview =
                overview::compute(&signal.samples, g.sample_rate, overview::DEFAULT_BUCKETS);
            Ok(Ok(JobResult::Loaded(Box::new(Loaded {
                title,
                signal,
                overview,
                op,
                details: vec![
                    ("Generated".into(), spec.kind.label().into()),
                    ("Command".into(), cli),
                ],
                parent: None,
                params: SignalParams::default(),
                open_as: OpenAs::Sonogram,
                recipe: Some(Recipe::Generate {
                    spec: Box::new(spec.clone()),
                }),
                source: None,
                reuse_id: None,
                annotations: None,
            }))))
        }
        GenTarget::Save { path, format } => {
            ctx.check()?;
            let clipped = if matches!(format, SaveFormat::WavPcm16 | SaveFormat::RawI16) {
                pcm16_clip_count(&g.samples)
            } else {
                0
            };
            let meta = sa_analysis::ops::doc_meta(&op, &SignalParams::default()).to_json();
            let path = match write_signal(&path, &g.samples, g.sample_rate, format, Some(&meta)) {
                Ok(p) => p,
                Err(e) => return Ok(Err(e)),
            };
            let complex = matches!(g.samples, Samples::Complex(_));
            drop(g);
            let source = match format {
                SaveFormat::WavF32 | SaveFormat::WavPcm16 => LoadSource::Wav(if complex {
                    ChannelSelection::IQ
                } else {
                    ChannelSelection::Single(0)
                }),
                SaveFormat::RawF32 | SaveFormat::RawI16 => {
                    LoadSource::Raw(sa_io::guess_raw_format(&path))
                }
                SaveFormat::Sigmf => LoadSource::Sigmf {
                    recording: 0,
                    channel: 0,
                },
            };
            // Already in memory: whole, whatever the size.
            let opts = LoadOptions::default().with_segment(SegmentAsk::Whole);
            let mut r = load_with(path, source, opts, ctx)?;
            if let Ok(JobResult::Loaded(l)) = &mut r {
                l.details.push(("Command".into(), cli));
                if clipped > 0 {
                    l.details.push((
                        "Clipped (16-bit)".into(),
                        format!("{clipped} sample values; lower the amplitude"),
                    ));
                }
            }
            Ok(r)
        }
    }
}

/// Number of sample components (I and Q counted separately) that clip when quantized to
/// 16 bits (same rounding as the writers).
pub fn pcm16_clip_count(s: &Samples) -> usize {
    let clips = |v: f32| {
        let q = (f64::from(v) * 32768.0).round();
        !(-32768.0..=32767.0).contains(&q)
    };
    match s {
        Samples::Real(v) => v.iter().filter(|&&x| clips(x)).count(),
        Samples::Complex(v) => v
            .iter()
            .map(|c| usize::from(clips(c.re)) + usize::from(clips(c.im)))
            .sum(),
    }
}

/// Prepare the playback buffer (T-2): query the output device, then resample.
pub fn prepare_audio(
    doc: DocId,
    generation: u64,
    samples: Samples,
    range: (usize, usize),
    sample_rate: f64,
    ctx: &JobContext,
) -> JobBody {
    let device = match crate::audio::device_config() {
        Ok(d) => d,
        Err(e) => return Ok(Err(format!("Play: {e}"))),
    };
    ctx.check()?;
    let progress = job_progress(ctx, 1.0);
    let (buf, truncated) =
        crate::audio::prepare(&samples, range, sample_rate, device.rate(), &progress)
            .map_err(|_| Cancelled)?;
    Ok(Ok(JobResult::Audio {
        doc,
        generation,
        buf,
        truncated,
        device,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// E-1: Save As of a trace in Hz (`hz_scale`) refuses the integer formats (no file left
    /// behind), keeps float formats working; a normal document still saves as PCM16.
    #[test]
    fn save_as_hz_scale_refuses_integer_formats() {
        let dir = std::env::temp_dir().join(format!("sa-app-hzsave-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s: Samples = (0..50)
            .map(|i| 1500.0 + 10.0 * i as f32)
            .collect::<Vec<f32>>()
            .into();
        let mut params = sa_core::SignalParams {
            hz_scale: true,
            ..Default::default()
        };
        let op = sa_core::OpRecord::new("phase_detector", serde_json::json!({}));
        let meta = sa_analysis::ops::doc_meta(&op, &params).to_json();
        for (i, f) in SaveFormat::ALL.into_iter().enumerate() {
            let path = dir.join(format!("hz{i}.{}", f.extension()));
            let r = write_signal(&path, &s, 8000.0, f, Some(&meta));
            if f.is_integer() {
                let e = r.unwrap_err();
                assert!(e.contains("32-bit float"), "{f:?}: {e}");
                assert!(!path.exists(), "{f:?}: file written");
                assert!(!sa_io::sidecar_path(&path).exists(), "{f:?}");
            } else {
                r.unwrap_or_else(|e| panic!("{f:?}: {e}"));
            }
        }
        // SaveFormat::ALL[0] = WavF32: the Hz values come back exactly.
        let w = sa_io::WavFile::open(dir.join("hz0.wav")).unwrap();
        assert_eq!(w.read(sa_io::ChannelSelection::LEFT).unwrap(), s);
        drop(w);
        params.hz_scale = false;
        let meta = sa_analysis::ops::doc_meta(&op, &params).to_json();
        let p16 = dir.join("normal.wav");
        write_signal(&p16, &s, 8000.0, SaveFormat::WavPcm16, Some(&meta)).unwrap();
        assert!(p16.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// UI-1: SA's title suffixes of the R / S results.
    #[test]
    fn r_and_s_title_suffixes() {
        let mut r = Operation::new(OpKind::Resample);
        r.params.sr = Some(11_333_334.0);
        assert_eq!(sa_title_suffix(&r), "(r_11333334)");
        assert_eq!(derived_title("a.wav", "Resample", &r), "a.wav(r_11333334)");
        r.params.sr = Some(7777.77);
        assert_eq!(sa_title_suffix(&r), "(r_7777.77)");
        let mut s = Operation::new(OpKind::Shift);
        s.params.hz = Some(-250.5);
        assert_eq!(sa_title_suffix(&s), "(s_-250.5)");
        s.params.hz = Some(100.0);
        assert_eq!(derived_title("a.wav(q)", "Shift", &s), "a.wav(q)(s_+100)");
        let d = Operation::new(OpKind::DoubleHalfWave);
        assert_eq!(
            derived_title("a.wav", "Double half-wave detector", &d),
            "a.wav(du)"
        );
        let f = Operation::new(OpKind::Filter);
        assert_eq!(sa_title_suffix(&f), "");
        assert_eq!(
            derived_title("a.wav", "Filter 1–2 Hz", &f),
            "a.wav ▸ Filter 1–2 Hz"
        );
    }

    /// File › Demo… produces a document.
    #[test]
    fn demo_signals() {
        for k in DemoKind::ALL {
            let mut h = sa_jobs::spawn("demo", move |ctx| run_demo(k, ctx));
            let out = loop {
                if let Some(o) = h.take_result() {
                    break o;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            match out {
                sa_jobs::JobOutcome::Done(Ok(JobResult::Loaded(l))) => {
                    assert_eq!(l.signal.info.sample_rate, 8000.0);
                    assert_eq!(l.signal.info.len, 160_000);
                    assert!(l.parent.is_none());
                }
                o => panic!("{k:?}: {o:?}"),
            }
        }
    }

    /// E-1 / G-5: an ISD output saved as WAV (and RAW) reopens with its Br / carrier and the
    /// demodulation hints (clock recovery and RRC off, constellation) of the ISD document. The
    /// file here is a legacy one (Br ADP, carrier Measured): reopened, both are intrinsic
    /// (`Derived`), so the session's Br / Sc never replace them.
    #[test]
    fn save_as_keeps_metadata_for_reopening() {
        let dir = std::env::temp_dir().join(format!("sa-app-meta-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut params = SignalParams::default();
        params.set_baud_rate(Some(1200.0), sa_core::ParamSource::Adp);
        params.set_carrier(Some(0.02), sa_core::ParamSource::Measured);
        let op = OpRecord::new(
            OpKind::IsdCorrect.name(),
            json!({"isd": {"kind": "qam16", "taps": 21}}),
        );
        let meta = sa_analysis::ops::doc_meta(&op, &params).to_json();
        let x: Samples = (0..800)
            .map(|i| sa_core::Complex32::new((i as f32).sin(), 0.0))
            .collect::<Vec<_>>()
            .into();
        for (name, fmt, src) in [
            (
                "isd.wav",
                SaveFormat::WavF32,
                LoadSource::Wav(ChannelSelection::IQ),
            ),
            (
                "isd.raw",
                SaveFormat::RawF32,
                LoadSource::Raw(RawFormat {
                    sample_type: SampleType::F32,
                    endianness: Endianness::Little,
                    interleaved_iq: true,
                    sample_rate: 9600.0,
                    ..RawFormat::default()
                }),
            ),
            (
                "isd.sigmf-meta",
                SaveFormat::Sigmf,
                LoadSource::Sigmf {
                    recording: 0,
                    channel: 0,
                },
            ),
        ] {
            let path = dir.join(name);
            let (p2, x2, m2) = (path.clone(), x.clone(), Some(meta.clone()));
            let h = sa_jobs::spawn("save", move |ctx| save(p2, x2, 9600.0, fmt, m2, ctx));
            assert!(matches!(h.join(), Some(sa_jobs::JobOutcome::Done(Ok(_)))));
            let p3 = path.clone();
            let h = sa_jobs::spawn("load", move |ctx| load(p3, src, ctx));
            let Some(sa_jobs::JobOutcome::Done(Ok(JobResult::Loaded(l)))) = h.join() else {
                panic!("{name}: load failed");
            };
            let mut want = params;
            want.set_baud_rate(Some(1200.0), sa_core::ParamSource::Derived);
            want.set_carrier(Some(0.02), sa_core::ParamSource::Derived);
            assert_eq!(l.params, want, "{name}");
            let hints = sa_analysis::ops::demod_hints(&l.op);
            assert!(hints.clock_off && hints.rrc_off, "{name}: {hints:?}");
            assert_eq!(hints.constellation.as_deref(), Some("qam16"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// U-1: a frequency trace (phase detector output saved with its Hz scale) opened with
    /// "Remove DC offset" loses the Hz scale, as with the Remove DC offset operation; opened
    /// plainly it keeps it.
    #[test]
    fn remove_dc_on_open_drops_hz_scale() {
        let dir = std::env::temp_dir().join(format!("sa-app-dc-hz-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let params = SignalParams {
            hz_scale: true,
            ..SignalParams::default()
        };
        let op = OpRecord::new(OpKind::PhaseDetector.name(), json!({"band": [1000, 2000]}));
        let meta = sa_analysis::ops::doc_meta(&op, &params).to_json();
        // A trace around 1500 Hz.
        let x: Samples = (0..4000)
            .map(|i| 1500.0 + 100.0 * (i as f32 * 0.01).sin())
            .collect::<Vec<f32>>()
            .into();
        let path = dir.join("pd.wav");
        sa_io::write_wav_file_meta(
            &path,
            &x,
            8000.0,
            sa_io::WavSampleFormat::Float32,
            Some(&meta),
        )
        .unwrap();
        let src = LoadSource::Wav(ChannelSelection::LEFT);
        let run = |dc: bool| {
            let p = path.clone();
            let opts = LoadOptions::default().with_remove_dc(dc);
            let h = sa_jobs::spawn("load", move |ctx| load_with(p, src, opts, ctx));
            let Some(sa_jobs::JobOutcome::Done(Ok(JobResult::Loaded(l)))) = h.join() else {
                panic!("load failed");
            };
            l
        };
        let plain = run(false);
        assert!(plain.params.hz_scale);
        assert_eq!(plain.signal.samples, x);
        let l = run(true);
        assert!(!l.params.hz_scale, "Hz scale kept after removing DC");
        let dc = sa_analysis::ops::removed_dc(&l.op).unwrap();
        let want = sa_dsp::dc::dc_offset(&x, &sa_dsp::no_progress).unwrap();
        assert_eq!(dc, want);
        assert!((dc.i - 1500.0).abs() < 10.0, "{dc:?}");
        assert!(l.title.ends_with("(DC removed)"), "{}", l.title);
        assert!(l.source.as_ref().unwrap().remove_dc);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// F-11: a SigMF pair opens by its metadata (also from the .sigmf-data) with the centre
    /// frequency, the extension keys under "Metadata" and a session spec; Save As SigMF of
    /// the opened recording keeps the centre frequency and the op history.
    #[test]
    fn sigmf_opens_by_metadata_and_saves() {
        let dir = std::env::temp_dir().join(format!("sa-app-sigmf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let meta = dir.join("rec_2.00Msps.sigmf-meta");
        std::fs::write(
            &meta,
            r#"{"global": {"core:datatype": "ci16_le", "core:sample_rate": 48000,
                "core:version": "1.0.0", "core:description": "Probe", "tracker:doppler": -54.5},
               "captures": [{"core:sample_start": 0, "core:frequency": 8428190000,
                "core:datetime": "2026-01-01T00:00:00Z", "vrt:frac_frequency": 0.002}],
               "annotations": [{"core:sample_start": 10, "core:sample_count": 20,
                "core:label": "burst"}]}"#,
        )
        .unwrap();
        let mut data = Vec::new();
        for i in 0..1000i16 {
            data.extend_from_slice(&(i * 16).to_le_bytes());
            data.extend_from_slice(&(-i * 16).to_le_bytes());
        }
        let data_path = meta.with_extension("sigmf-data");
        std::fs::write(&data_path, &data).unwrap();
        let p = data_path.clone();
        let h = sa_jobs::spawn("probe", move |ctx| {
            probe(p, false, LoadOptions::default(), ctx)
        });
        let Some(sa_jobs::JobOutcome::Done(Ok(JobResult::Loaded(l)))) = h.join() else {
            panic!("probe of a .sigmf-data did not load it");
        };
        assert_eq!(l.signal.info.sample_rate, 48000.0);
        assert_eq!(l.signal.samples.len(), 1000);
        assert_eq!(l.title, "rec_2.00Msps");
        assert_eq!(l.op.name, "open_sigmf");
        assert_eq!(l.op.params["frequency"], 8428190000.0);
        let get = |k: &str| {
            l.details
                .iter()
                .find(|(a, _)| a == k)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(
            get("Centre frequency").as_deref(),
            Some("8428.19 MHz (8428190000 Hz)")
        );
        assert_eq!(get("Description").as_deref(), Some("Probe"));
        assert!(get("Annotation 1").unwrap().contains("burst"));
        assert_eq!(
            get(&format!("{METADATA_KEY}tracker:doppler")).as_deref(),
            Some("-54.5")
        );
        assert!(get(&format!("{METADATA_KEY}captures[0] vrt:frac_frequency")).is_some());
        assert!(
            get("Sample rate").is_none(),
            "no duplicate of the info rows"
        );
        assert_eq!(
            l.source.as_ref().map(|s| s.open.clone()),
            Some(sa_session::OpenSpec::Sigmf {
                recording: 0,
                channel: 0
            })
        );
        // Save As SigMF of the opened recording.
        let docmeta = sa_analysis::ops::doc_meta(&l.op, &l.params).to_json();
        let out = dir.join("copy");
        let (o2, x2) = (out.clone(), l.signal.samples.clone());
        let h = sa_jobs::spawn("save", move |ctx| {
            save(o2, x2, 48000.0, SaveFormat::Sigmf, Some(docmeta), ctx)
        });
        let Some(sa_jobs::JobOutcome::Done(Ok(JobResult::Saved(written)))) = h.join() else {
            panic!("save failed");
        };
        assert_eq!(written, dir.join("copy.sigmf-meta"));
        let rec = sa_io::sigmf::Recording::open(&written, 0).unwrap();
        assert_eq!(rec.meta.centre_frequency(), Some(8428190000.0));
        assert_eq!(rec.meta.datatype.name(), "cf32_le");
        assert_eq!(rec.read_signal(0).unwrap().samples, l.signal.samples);
        let m = sa_core::DocMeta::parse(rec.meta.sa_meta.as_deref().unwrap()).unwrap();
        assert_eq!(m.op.name, "open_sigmf");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// F-11: complex channel 2 of a multi-channel SigMF opens by its metadata (the picker's
    /// LoadSource), with its session spec.
    #[test]
    fn sigmf_complex_channel_2() {
        let dir = std::env::temp_dir().join(format!("sa-app-sigmf-ch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let meta = dir.join("two.sigmf-meta");
        std::fs::write(
            &meta,
            r#"{"global": {"core:datatype": "cf32_le", "core:sample_rate": 1000,
                "core:num_channels": 2, "core:version": "1.2.0"},
               "captures": [{"core:sample_start": 0, "core:frequency": 1e6}]}"#,
        )
        .unwrap();
        let mut data = Vec::new();
        for i in 0..100 {
            for v in [i as f32, 0.5, -(i as f32), -0.5] {
                data.extend_from_slice(&(v * 0.001).to_le_bytes());
            }
        }
        std::fs::write(meta.with_extension("sigmf-data"), &data).unwrap();
        let src = LoadSource::Sigmf {
            recording: 0,
            channel: 1,
        };
        let p = meta.clone();
        let h = sa_jobs::spawn("load", move |ctx| load(p, src, ctx));
        let Some(sa_jobs::JobOutcome::Done(Ok(JobResult::Loaded(l)))) = h.join() else {
            panic!("load failed");
        };
        let v = l.signal.samples.as_complex().unwrap();
        assert_eq!(v.len(), 100);
        assert_eq!(v[3], sa_core::Complex32::new(-0.003, -0.0005));
        assert_eq!(
            l.signal.info.source_format.as_deref(),
            Some("SigMF cf32_le ch 2/2")
        );
        assert!(
            l.details
                .iter()
                .any(|(k, v)| k == "Channel" && v.starts_with("2 of 2"))
        );
        assert_eq!(
            l.source.unwrap().open,
            sa_session::OpenSpec::Sigmf {
                recording: 0,
                channel: 1
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Round 2 (minor 2): 50 Save As / open cycles keep the metadata the same size and the
    /// parameters and hints unchanged (no nesting of the reopened file's metadata).
    #[test]
    fn metadata_does_not_grow_over_save_open_cycles() {
        let dir = std::env::temp_dir().join(format!("sa-app-meta50-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut params = SignalParams::default();
        params.set_baud_rate(Some(1200.0), sa_core::ParamSource::Derived);
        params.set_carrier(Some(0.02), sa_core::ParamSource::Derived);
        let mut op = OpRecord::new(OpKind::IsdCorrect.name(), json!({"isd": {"kind": "qam16"}}));
        let x: Samples = vec![sa_core::Complex32::new(0.1, 0.2); 64].into();
        let mut first_len = None;
        for cycle in 0..50 {
            let meta = sa_analysis::ops::doc_meta(&op, &params).to_json();
            let len = *first_len.get_or_insert(meta.len());
            assert_eq!(meta.len(), len, "cycle {cycle}: metadata grew");
            let path = dir.join("c.wav");
            let (p2, x2) = (path.clone(), x.clone());
            let h = sa_jobs::spawn("save", move |ctx| {
                save(p2, x2, 9600.0, SaveFormat::WavF32, Some(meta), ctx)
            });
            assert!(matches!(h.join(), Some(sa_jobs::JobOutcome::Done(Ok(_)))));
            let h = sa_jobs::spawn("load", move |ctx| {
                load(path, LoadSource::Wav(ChannelSelection::IQ), ctx)
            });
            let Some(sa_jobs::JobOutcome::Done(Ok(JobResult::Loaded(l)))) = h.join() else {
                panic!("cycle {cycle}: load failed");
            };
            assert_eq!(l.params, params);
            let hints = sa_analysis::ops::demod_hints(&l.op);
            assert!(hints.clock_off && hints.rrc_off);
            op = l.op;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// U-7: Segment… (Ask) returns the file's extent for the dialog; a chosen segment loads
    /// only those samples, with the segment in the title, the info lines, the op record and
    /// the source spec (sessions); the whole file chosen as a segment is no segment; a segment
    /// past the end is an error; a small file opens whole without asking.
    #[test]
    fn segment_load() {
        let dir = std::env::temp_dir().join(format!("sa-app-u7-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("seg.wav");
        let x: Samples = (0..48_000)
            .map(|i| ((i % 100) as f32) / 100.0)
            .collect::<Vec<_>>()
            .into();
        sa_io::write_wav_file(&path, &x, 8000.0, WavSampleFormat::Float32).unwrap();
        let run = |ask: SegmentAsk| {
            let p = path.clone();
            let h = sa_jobs::spawn("load", move |ctx| {
                let opts = LoadOptions::default().with_segment(ask);
                load_with(p, LoadSource::Wav(ChannelSelection::LEFT), opts, ctx)
            });
            match h.join() {
                Some(sa_jobs::JobOutcome::Done(r)) => r,
                o => panic!("{o:?}"),
            }
        };
        let Ok(JobResult::NeedsSegment {
            extent,
            source,
            opts,
            ..
        }) = run(SegmentAsk::Ask)
        else {
            panic!("Ask must open the dialog");
        };
        assert_eq!(extent.frames, 48_000);
        assert_eq!(extent.decoded_frame_bytes, 4);
        assert_eq!(opts.segment, SegmentAsk::Ask);
        assert_eq!(extent.sample_rate, 8000.0);
        assert_eq!(source, LoadSource::Wav(ChannelSelection::LEFT));
        let Ok(JobResult::Loaded(whole)) = run(SegmentAsk::Auto) else {
            panic!("a small file opens whole");
        };
        assert_eq!(whole.signal.samples.len(), 48_000);
        assert_eq!(whole.source.as_ref().unwrap().segment, None);

        let seg = sa_io::Segment::new(8000, 16_000);
        let Ok(JobResult::Loaded(l)) = run(SegmentAsk::Use(seg)) else {
            panic!("segment load failed");
        };
        assert_eq!(
            l.signal.samples.as_real().unwrap(),
            &x.as_real().unwrap()[8000..24_000]
        );
        assert_eq!(l.title, "seg.wav [00:00:01.000 + 00:00:02.000]");
        assert!(
            l.details
                .iter()
                .any(|(k, v)| k == "Segment offset" && v.starts_with("1 s")),
            "{:?}",
            l.details
        );
        assert!(l.details.iter().any(|(k, _)| k == "Segment"));
        assert_eq!(l.op.params["segment"]["start"], 8000);
        assert_eq!(l.source.as_ref().unwrap().segment, Some(seg));
        // Clamped at the end; the whole file is no segment.
        let Ok(JobResult::Loaded(l)) = run(SegmentAsk::Use(sa_io::Segment::new(40_000, 1 << 30)))
        else {
            panic!()
        };
        assert_eq!(l.signal.samples.len(), 8000);
        assert_eq!(
            l.source.as_ref().unwrap().segment,
            Some(sa_io::Segment::new(40_000, 8000))
        );
        let Ok(JobResult::Loaded(l)) = run(SegmentAsk::Use(sa_io::Segment::new(0, 48_000))) else {
            panic!()
        };
        assert_eq!(l.source.as_ref().unwrap().segment, None);
        assert_eq!(l.title, "seg.wav");
        let Err(e) = run(SegmentAsk::Use(sa_io::Segment::new(50_000, 10))) else {
            panic!("past the end must fail")
        };
        assert!(e.contains("past the end"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
