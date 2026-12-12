//! File detection, "Use options" and bounded strided reads for the Open file explorer (F-1,
//! F-3, F-9; SA 6.1.1.3 / 6.1.1.5 own loader).
//!
//! * [`FileProbe::probe`] decides what a file is **by its content** (SA: "if wav file has txt
//!   extension … it will be identified as wav"): a RIFF/RF64 header → WAV with its header
//!   info; anything else → data, with the format guessed from a Save As sidecar, the SDR
//!   extension / file-name hints, or SA's default (int16, 8000 Hz).
//! * [`DataOptions`] is SA's "Use options" panel (Bits, Channels `All - I/Q` / `Ch - N`,
//!   Data start, Freq rate, pre-scaler) and maps to a [`RawFormat`].
//! * [`read_strided`] reads a preview of a file of any size: one chunk per preview column,
//!   spread over the whole file, never more than [`ReadPlan::budget_bytes`] (plus one chunk
//!   of rounding) — a multi-gigabyte record previews as fast as a small one. Files whose
//!   data fit in the budget are read completely.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use sa_core::Samples;

use crate::error::{Error, Result};
use crate::hints::{RawHints, has_raw_extension, has_riff_header};
use crate::raw::{MAX_CHANNELS, RawFormat, decode_raw, read_sidecar};
use crate::sample::{Endianness, SampleType};
use crate::sigmf::{self, Recording};
use crate::wav::{TAG_PCM, WavFile, WavFormat};

/// Where the format of a data file came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuessSource {
    /// The `.json` sidecar written by Save As.
    Sidecar,
    /// The SDR extension and / or file-name tokens (`.cf32`, `_48000SPS`).
    FileName,
    /// Nothing known: SA's default (int16 LE, 8000 Hz).
    Default,
}

impl GuessSource {
    /// Label shown after the guessed values.
    pub fn label(self) -> &'static str {
        match self {
            GuessSource::Sidecar => "sidecar",
            GuessSource::FileName => "file name",
            GuessSource::Default => "default",
        }
    }
}

/// What a file is.
#[derive(Debug, Clone, PartialEq)]
pub enum ProbeKind {
    /// A WAV container (by its RIFF header, whatever the extension).
    Wav(WavFormat),
    /// A SigMF recording (`.sigmf-meta` / `.sigmf-data` pair or `.sigmf` archive; F-11):
    /// opened by its metadata, like a WAV by its header. The first recording of an archive.
    Sigmf(Box<Recording>),
    /// Headerless data with the guessed format.
    Data {
        /// Guessed format (sidecar, else file-name hints applied to SA's default).
        guess: RawFormat,
        /// Where the type came from.
        type_source: GuessSource,
        /// Where the sample rate came from.
        rate_source: GuessSource,
        /// What the file name told (centre frequency is informational).
        hints: RawHints,
    },
}

/// Result of [`FileProbe::probe`]: the file's size, kind and a note for the user.
#[derive(Debug, Clone, PartialEq)]
pub struct FileProbe {
    /// The file.
    pub path: PathBuf,
    /// Size in bytes.
    pub file_len: u64,
    /// What it is.
    pub kind: ProbeKind,
    /// A remark (damaged header, no RIFF header on a non-data extension…).
    pub note: Option<String>,
}

impl FileProbe {
    /// Identify `path` from its first bytes (a WAV header is parsed through a read-only map;
    /// the sample data is never touched).
    pub fn probe(path: &Path) -> Result<FileProbe> {
        let file_len = std::fs::metadata(path)?.len();
        let mut note = None;
        if sigmf::is_sigmf(path) {
            match Recording::open(path, 0) {
                Ok(r) => {
                    return Ok(FileProbe {
                        path: path.to_path_buf(),
                        file_len,
                        kind: ProbeKind::Sigmf(Box::new(r)),
                        note: None,
                    });
                }
                // A data file with broken metadata is still data; metadata or an archive is
                // nothing else.
                Err(e) if path.extension().is_some_and(|x| x == sigmf::DATA_EXT) => {
                    note = Some(format!("{e}: read as data"));
                }
                Err(e) => return Err(e),
            }
        }
        if has_riff_header(path) {
            match WavFile::open(path) {
                Ok(w) => {
                    return Ok(FileProbe {
                        path: path.to_path_buf(),
                        file_len,
                        kind: ProbeKind::Wav(w.format().clone()),
                        note: None,
                    });
                }
                Err(e) => note = Some(format!("Damaged WAV header ({e}): read as data")),
            }
        } else if !has_raw_extension(path) {
            note = Some("No WAV header: read as data — check Use options".into());
        }
        let hints = RawHints::from_path(path);
        let (guess, type_source, rate_source) = match read_sidecar(path) {
            Some(f) => (f, GuessSource::Sidecar, GuessSource::Sidecar),
            None => {
                let src = |known: bool| {
                    if known {
                        GuessSource::FileName
                    } else {
                        GuessSource::Default
                    }
                };
                (
                    hints.apply(RawFormat::default()),
                    src(hints.sample_type.is_some()),
                    src(hints.sample_rate.is_some()),
                )
            }
        };
        Ok(FileProbe {
            path: path.to_path_buf(),
            file_len,
            kind: ProbeKind::Data {
                guess,
                type_source,
                rate_source,
                hints,
            },
            note,
        })
    }

    /// Probe recording `recording` (0-based) of the SigMF file `path` (an archive may hold
    /// several; a pair has only recording 0).
    pub fn probe_sigmf(path: &Path, recording: usize) -> Result<FileProbe> {
        let file_len = std::fs::metadata(path)?.len();
        let r = Recording::open(path, recording)?;
        Ok(FileProbe {
            path: path.to_path_buf(),
            file_len,
            kind: ProbeKind::Sigmf(Box::new(r)),
            note: None,
        })
    }

    /// `true` for a WAV file.
    pub fn is_wav(&self) -> bool {
        matches!(self.kind, ProbeKind::Wav(_))
    }

    /// `true` if the file opens by its own description (WAV header, SigMF metadata) rather
    /// than as data with a format to check.
    pub fn opens_by_header(&self) -> bool {
        matches!(self.kind, ProbeKind::Wav(_) | ProbeKind::Sigmf(_))
    }

    /// The file whose bytes [`FileProbe::default_format`] reads: the `.sigmf-data` of a SigMF
    /// pair (also when the `.sigmf-meta` was chosen), else the file itself.
    pub fn data_path(&self) -> &Path {
        match &self.kind {
            ProbeKind::Sigmf(r) => &r.data_path,
            _ => &self.path,
        }
    }

    /// SA shows standard records (WAV, format tag 1, 16 bit, mono) in white and everything
    /// else in yellow, as "potentially problem" records that need attention.
    pub fn is_standard(&self) -> bool {
        match &self.kind {
            ProbeKind::Wav(f) => {
                f.format_tag == TAG_PCM && f.bits_per_sample == 16 && f.channels == 1
            }
            ProbeKind::Data { .. } | ProbeKind::Sigmf(_) => false,
        }
    }

    /// The format the file is previewed and opened with when Use options is off: the WAV
    /// header (two channels as `All - I/Q`, like SA's default), or the guessed data format.
    /// `None` for compressed WAV codecs (they cannot be read as data).
    pub fn default_format(&self) -> Option<RawFormat> {
        match &self.kind {
            ProbeKind::Wav(f) => wav_as_data(f),
            ProbeKind::Data { guess, .. } => Some(*guess),
            ProbeKind::Sigmf(r) => Some(r.format(0)),
        }
    }

    /// One-line description of the detected format (explorer status / CLI `preview`).
    pub fn format_line(&self) -> String {
        match &self.kind {
            ProbeKind::Wav(f) => {
                let sr = f.exact_sample_rate.unwrap_or(f64::from(f.sample_rate));
                let mut s = format!(
                    "WAV {}, {} ch, {} Hz, {}",
                    f.short_description(),
                    f.channels,
                    num(sr),
                    hms(f.duration_secs())
                );
                if f.channels == 2 {
                    s.push_str(", stereo (I/Q or one channel)");
                }
                if f.truncated {
                    s.push_str(", truncated");
                }
                if let Some(c) = f.center_hz() {
                    s.push_str(&format!(", centre {}", sigmf::hz_text(c)));
                }
                if let Some(t) = f.start_utc() {
                    s.push_str(&format!(", {t}"));
                }
                s
            }
            ProbeKind::Sigmf(r) => {
                let m = &r.meta;
                let mut s = format!(
                    "{}, {} Hz, {}",
                    r.short_description(0),
                    num(m.sample_rate),
                    hms(r.duration_secs())
                );
                if m.num_channels > 1 {
                    s.push_str(&format!(", {} channels (opens channel 1)", m.num_channels));
                }
                if let Some(c) = m.centre_frequency() {
                    s.push_str(&format!(", centre {}", sigmf::hz_text(c)));
                }
                if r.archive_names.len() > 1 {
                    s.push_str(&format!(
                        ", {} recordings in the archive (opens the first)",
                        r.archive_names.len()
                    ));
                }
                s
            }
            ProbeKind::Data {
                guess,
                type_source,
                rate_source,
                hints,
            } => {
                let frames = guess.frames_in(self.file_len);
                let mut s = format!(
                    "{} ({}), {} Hz ({}), {}",
                    guess.short_description(),
                    type_source.label(),
                    num(guess.sample_rate),
                    rate_source.label(),
                    hms(frames as f64 / guess.sample_rate)
                );
                if let Some(c) = hints.center_hz {
                    s.push_str(&format!(", centre {} Hz", num(c)));
                }
                s
            }
        }
    }

    /// SA's "express data of file" box: `Wave tag = 1`, `Channels = 2`, `Freq rate = …`,
    /// `Bits per sample = 16`, `Data size = …` (data files: the guessed format).
    pub fn express_lines(&self) -> Vec<String> {
        match &self.kind {
            ProbeKind::Wav(f) => {
                let mut v = vec![
                    format!("Wave tag = {}", f.raw_format_tag),
                    format!("Channels = {}", f.channels),
                    format!("Freq rate = {}", f.sample_rate),
                    format!("Bits per sample = {}", f.bits_per_sample),
                    format!("Data size = {}", f.data_len),
                ];
                if f.format_tag != f.raw_format_tag {
                    v.push(format!("Sub-format = {} ({})", f.format_tag, f.codec));
                }
                if f.rf64 {
                    v.push("RF64".to_string());
                }
                if let Some(c) = f.center_hz() {
                    v.push(format!("Centre frequency = {}", sigmf::hz_text(c)));
                }
                if let Some(t) = f.start_utc() {
                    v.push(format!("Date/time = {t}"));
                }
                if let Some(m) = f.auxi.as_ref().and_then(|a| a.radio_model.as_deref()) {
                    v.push(format!("Radio = {m}"));
                }
                v
            }
            ProbeKind::Sigmf(r) => {
                let mut v = vec![format!(
                    "SigMF {}",
                    r.meta.version.as_deref().unwrap_or("?")
                )];
                v.extend(
                    r.info_lines(3)
                        .into_iter()
                        .filter(|(k, _)| k != "SigMF version")
                        .map(|(k, s)| {
                            if k.is_empty() {
                                s
                            } else {
                                format!("{k} = {s}")
                            }
                        }),
                );
                v.push(format!("Data size = {}", r.data_len));
                v
            }
            ProbeKind::Data {
                guess,
                type_source,
                rate_source,
                hints,
            } => {
                let mut v = vec![
                    "Data (no WAV header)".to_string(),
                    format!(
                        "Type = {}{} ({})",
                        guess.sample_type,
                        if guess.interleaved_iq { " I/Q" } else { "" },
                        type_source.label()
                    ),
                    format!(
                        "Freq rate = {} ({})",
                        num(guess.sample_rate),
                        rate_source.label()
                    ),
                    format!("Data size = {}", self.file_len),
                ];
                if let Some(c) = hints.center_hz {
                    v.push(format!("Centre = {} Hz", num(c)));
                }
                v
            }
        }
    }
}

/// A WAV's sample data described as a [`RawFormat`] (Use options prefill; preview): data
/// chunk offset and length, sample type, rate, channels; two channels as I/Q (SA's
/// `All - I/Q` default). `None` for compressed codecs.
pub fn wav_as_data(f: &WavFormat) -> Option<RawFormat> {
    let t = f.sample_type?;
    let channels = f.channels.clamp(1, MAX_CHANNELS);
    let opts = DataOptions {
        sample_type: t,
        endianness: Endianness::Little,
        channels,
        pick: if channels == 2 {
            ChannelPick::AllIq
        } else {
            ChannelPick::Ch(0)
        },
        sample_rate: f.exact_sample_rate.unwrap_or(f64::from(f.sample_rate)),
        data_start: f.data_offset as u64,
        data_len: Some(f.data_len as u64),
        prescale: 1.0,
    };
    if f.channels > MAX_CHANNELS {
        return None;
    }
    // Only plain interleaved frames (block align = channels × sample size) read as data.
    let fmt = opts.to_format();
    (usize::from(f.block_align) == fmt.frame_bytes()).then_some(fmt)
}

/// SA's channel choice: all channels as I/Q (`All - I/Q`), or one channel (`Ch - N`); for
/// multi-channel I/Q data (SigMF `core:num_channels`) also another I/Q pair (`I/Q - K`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChannelPick {
    /// Channel pairs (1,2), (3,4)… as I/Q; the first pair is read. With an odd number of
    /// channels this is channel 1.
    AllIq,
    /// I/Q pair `k` (0-based: channels `2k+1`, `2k+2`); pair 0 is `AllIq`.
    IqPair(u16),
    /// One channel, 0-based.
    Ch(u16),
}

impl ChannelPick {
    /// SA's label: `All - I/Q`, `I/Q - 2`, `Ch - 1`, `Ch - 2`…
    pub fn label(self) -> String {
        match self {
            ChannelPick::AllIq => "All - I/Q".into(),
            ChannelPick::IqPair(k) => format!("I/Q - {}", k + 1),
            ChannelPick::Ch(c) => format!("Ch - {}", c + 1),
        }
    }
}

/// SA's "Use options" (6.1.1.5): how to interpret the selected file as data.
///
/// The pre-scaler goes back to 1 whenever the channel, the data format or the file changes
/// (SA: "Pre-scaler is dumped in an initial state, every time at change of the channel, data
/// format, or the record") — see [`DataOptions::set_keep_prescale`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DataOptions {
    /// Bits: sample encoding.
    pub sample_type: SampleType,
    /// `A` = little-endian (default), `B` = big-endian (SA's 24A/24B, 32A/32B).
    pub endianness: Endianness,
    /// Channels in the file (1–16; an SDR I/Q file is 2 channels).
    pub channels: u16,
    /// Channel(s) to read.
    pub pick: ChannelPick,
    /// Freq rate, Hz.
    pub sample_rate: f64,
    /// Data start, bytes from the beginning of the file.
    pub data_start: u64,
    /// Data length in bytes (`None`: to the end of the file).
    pub data_len: Option<u64>,
    /// Pre-scaler (gain applied at loading).
    pub prescale: f32,
}

impl Default for DataOptions {
    fn default() -> Self {
        DataOptions::from_format(&RawFormat::default()).expect("the default format fits")
    }
}

impl DataOptions {
    /// Options describing `f` (an I/Q stream becomes two channels, `All - I/Q`; I/Q channel
    /// `k` of a multi-channel stream `I/Q - k+1`). An error if the options cannot describe
    /// it: more than [`MAX_CHANNELS`] interleaved values per frame (e.g. 9 I/Q channels),
    /// never silently another layout.
    pub fn from_format(f: &RawFormat) -> Result<DataOptions> {
        let (channels, pick) = if f.interleaved_iq {
            let n = u32::from(f.channels.max(1)) * 2;
            if n > u32::from(MAX_CHANNELS) {
                return Err(Error::InvalidParameter(format!(
                    "{} I/Q channels are {n} interleaved values per frame; Use options read at \
                     most {MAX_CHANNELS}",
                    f.channels
                )));
            }
            let n = n as u16;
            if f.channel == 0 {
                (n, ChannelPick::AllIq)
            } else {
                (n, ChannelPick::IqPair(f.channel.min(n / 2 - 1)))
            }
        } else {
            (f.channels.max(1), ChannelPick::Ch(f.channel))
        };
        Ok(DataOptions {
            sample_type: f.sample_type,
            endianness: f.endianness,
            channels,
            pick,
            sample_rate: f.sample_rate,
            data_start: f.data_start,
            data_len: f.data_len,
            prescale: f.prescale,
        })
    }

    /// The [`RawFormat`] these options read.
    pub fn to_format(&self) -> RawFormat {
        let n = self.channels.clamp(1, MAX_CHANNELS);
        let (channels, channel, iq) = match self.pick {
            ChannelPick::AllIq if n.is_multiple_of(2) => (n / 2, 0, true),
            ChannelPick::AllIq => (n, 0, false),
            ChannelPick::IqPair(k) if n.is_multiple_of(2) => (n / 2, k.min(n / 2 - 1), true),
            ChannelPick::IqPair(_) => (n, 0, false),
            ChannelPick::Ch(c) => (n, c.min(n - 1), false),
        };
        RawFormat {
            sample_type: self.sample_type,
            endianness: self.endianness,
            interleaved_iq: iq,
            sample_rate: self.sample_rate,
            data_start: self.data_start,
            data_len: self.data_len,
            channels,
            channel,
            prescale: self.prescale,
        }
    }

    /// The channel choices for the current channel count: `All - I/Q`, `I/Q - 2` … (an even
    /// count of 4 or more), `Ch - 1` … `Ch - N`.
    pub fn channel_choices(&self) -> Vec<ChannelPick> {
        let n = self.channels.clamp(1, MAX_CHANNELS);
        let pairs = if n.is_multiple_of(2) { n / 2 } else { 0 };
        std::iter::once(ChannelPick::AllIq)
            .chain((1..pairs).map(ChannelPick::IqPair))
            .chain((0..n).map(ChannelPick::Ch))
            .collect()
    }

    /// Bring the pick back into range after the channel count changed (`Ch - N` past the
    /// last channel → the last one, an I/Q pair that no longer exists → `All - I/Q`).
    pub fn fix_pick(&mut self) {
        let n = self.channels.clamp(1, MAX_CHANNELS);
        match self.pick {
            ChannelPick::Ch(c) if c >= n => self.pick = ChannelPick::Ch(n - 1),
            ChannelPick::IqPair(k) if n % 2 == 1 || k >= n / 2 => self.pick = ChannelPick::AllIq,
            _ => {}
        }
    }

    /// Apply `new` and reset the pre-scaler to 1 if the channel, the data format (type,
    /// byte order, channels, data start) changed — SA's rule.
    pub fn set_keep_prescale(&mut self, new: DataOptions) {
        let reset = new.sample_type != self.sample_type
            || new.endianness != self.endianness
            || new.channels != self.channels
            || new.pick != self.pick
            || new.data_start != self.data_start;
        *self = new;
        if reset {
            self.prescale = 1.0;
        }
    }
}

/// Command-line format options (`--type`/`--raw`, `--iq`, `--endian`, `--sr`,
/// `--data-start`, `--prescale`, `--raw-channels`, `--raw-channel`) applied to a base format
/// through [`DataOptions`], so a stereo WAV stays two channels: `--type i16` alone reads
/// `Ch - 1`, never L and R interleaved as one stream.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DataOverrides {
    /// Sample type and whether the type name implies I/Q (`cf32`…).
    pub sample_type: Option<(SampleType, bool)>,
    /// Interleaved I/Q (`--iq`).
    pub iq: bool,
    pub endianness: Option<Endianness>,
    pub sample_rate: Option<f64>,
    pub data_start: Option<u64>,
    pub prescale: Option<f32>,
    /// Channels in the file.
    pub channels: Option<u16>,
    /// Channel to read, **1-based** (SA's `Ch - N`).
    pub channel: Option<u16>,
}

impl DataOverrides {
    /// `base` with the overrides. `base_is_wav`: the base comes from a WAV header, whose
    /// channel count is real and kept; a guessed data layout is replaced by an explicit type.
    /// An error if `base` cannot be described by Use options ([`DataOptions::from_format`]).
    pub fn apply(&self, base: &RawFormat, base_is_wav: bool) -> Result<RawFormat> {
        let mut o = DataOptions::from_format(base)?;
        if let Some((t, iq_kind)) = self.sample_type {
            o.sample_type = t;
            if !base_is_wav {
                // The type describes the whole stream: one channel unless I/Q.
                o.channels = 1;
                o.pick = ChannelPick::Ch(0);
            }
            if iq_kind || self.iq {
                o.pick = ChannelPick::AllIq;
                if o.channels % 2 == 1 {
                    o.channels = (o.channels + 1).min(MAX_CHANNELS);
                }
            } else if matches!(o.pick, ChannelPick::AllIq | ChannelPick::IqPair(_)) {
                o.pick = ChannelPick::Ch(0);
            }
        } else if self.iq {
            o.pick = ChannelPick::AllIq;
            if o.channels % 2 == 1 {
                o.channels = (o.channels + 1).min(MAX_CHANNELS);
            }
        }
        if let Some(n) = self.channels {
            o.channels = n;
            match o.pick {
                ChannelPick::Ch(c) if c >= n => o.pick = ChannelPick::Ch(0),
                ChannelPick::IqPair(k) if n % 2 == 1 || k >= n / 2 => o.pick = ChannelPick::AllIq,
                _ => {}
            }
        }
        if let Some(k) = self.channel {
            o.pick = ChannelPick::Ch(k.saturating_sub(1));
        }
        if let Some(e) = self.endianness {
            o.endianness = e;
        }
        if let Some(sr) = self.sample_rate {
            o.sample_rate = sr;
        }
        if let Some(d) = self.data_start {
            o.data_start = d;
            o.data_len = None;
        }
        if let Some(g) = self.prescale {
            o.prescale = g;
        }
        let mut f = o.to_format();
        // `to_format` clamps; an out-of-range explicit channel must still be reported.
        if let ChannelPick::Ch(c) = o.pick
            && c >= f.channels
        {
            f.channel = c;
        }
        if let Some(n) = self.channels
            && !(1..=MAX_CHANNELS).contains(&n)
        {
            f.channels = n;
        }
        Ok(f)
    }
}

/// Format for reading `path` as data when the user forces it (`--raw`, `--data-start`,
/// `--prescale`): a WAV from its header (an error for codecs that cannot be read as data —
/// never a byte-0 guess), anything else the sidecar / file-name guess. Also returns whether
/// the file is a WAV.
pub fn forced_data_format(path: &Path) -> Result<(RawFormat, bool)> {
    let probe = FileProbe::probe(path)?;
    match (&probe.kind, probe.default_format()) {
        (ProbeKind::Wav(f), None) => Err(Error::InvalidParameter(format!(
            "{}: {} cannot be read as data",
            path.display(),
            f.short_description()
        ))),
        // The format of a SigMF pair describes its .sigmf-data, not the metadata.
        (ProbeKind::Sigmf(r), _) if !crate::writer::same_file(&r.data_path, path) => {
            Err(Error::InvalidParameter(format!(
                "{}: SigMF metadata — to read the samples as data, open {}",
                path.display(),
                r.data_path.display()
            )))
        }
        (_, Some(fmt)) => Ok((fmt, probe.is_wav())),
        (ProbeKind::Data { guess, .. }, None) => Ok((*guess, false)),
        (ProbeKind::Sigmf(r), None) => Ok((r.format(0), false)),
    }
}

/// How much of a file a preview reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadPlan {
    /// Preview columns (chunks spread over the file).
    pub columns: usize,
    /// Smallest chunk in frames (one FFT of the quick sonogram).
    pub min_frames: usize,
    /// Most bytes read; files whose data fit are read completely.
    pub budget_bytes: u64,
}

impl Default for ReadPlan {
    /// 512 columns, 512-frame minimum chunks, 16 MiB.
    fn default() -> Self {
        ReadPlan {
            columns: 512,
            min_frames: 512,
            budget_bytes: 16 << 20,
        }
    }
}

/// Chunks of a file read by [`read_strided`].
#[derive(Debug, Clone)]
pub struct StridedRead {
    /// One decoded chunk per preview column, in file order.
    pub chunks: Vec<Samples>,
    /// First frame of each chunk.
    pub starts: Vec<u64>,
    /// Frames in the file (with the format used).
    pub total_frames: u64,
    /// Bytes actually read from the file.
    pub bytes_read: u64,
    /// `true` if every frame was read (the data fit in the budget).
    pub whole: bool,
}

/// Read a bounded preview of `path` as data with `fmt`: column `c` covers frames
/// `[c·T/C, (c+1)·T/C)`; if all data fit in `plan.budget_bytes` every frame is read,
/// otherwise each column reads `max(min_frames, budget / C)` frames from the start of its span
/// (positional reads — the file is never mapped or read as a whole). `cancel` is polled before
/// every chunk; returns [`Error::Cancelled`] when it says so.
///
/// The number of columns `C` is `plan.columns`, reduced so that every column has at least
/// `min_frames` frames (short files get fewer, full-length columns: one quick-sonogram FFT
/// never sees a zero-padded fragment) and so that `C · min_frames` frames fit in the budget.
/// Bytes read never exceed `budget_bytes`, except when a single `min_frames` chunk is larger
/// than the budget (then exactly one chunk is read).
pub fn read_strided(
    path: &Path,
    fmt: &RawFormat,
    plan: &ReadPlan,
    cancel: &dyn Fn() -> bool,
) -> Result<StridedRead> {
    fmt.validate()?;
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let (data_start, _) = fmt.data_region(file_len);
    let fb = fmt.frame_bytes() as u64;
    let total = fmt.frames_in(file_len);
    let mut out = StridedRead {
        chunks: Vec::new(),
        starts: Vec::new(),
        total_frames: total,
        bytes_read: 0,
        whole: true,
    };
    if total == 0 {
        return Ok(out);
    }
    let min_frames = plan.min_frames.max(1) as u64;
    let cols = (plan.columns.max(1) as u64)
        .min(total / min_frames)
        .min(plan.budget_bytes / (min_frames * fb))
        .max(1);
    out.whole = total * fb <= plan.budget_bytes;
    let per_col = if out.whole {
        u64::MAX
    } else {
        (plan.budget_bytes / cols / fb).max(min_frames)
    };
    let mut buf = Vec::new();
    for c in 0..cols {
        if cancel() {
            return Err(Error::Cancelled);
        }
        let s = c * total / cols;
        let e = (c + 1) * total / cols;
        let n = (e - s).min(per_col);
        buf.resize((n * fb) as usize, 0);
        file.seek(SeekFrom::Start(data_start + s * fb))?;
        file.read_exact(&mut buf)?;
        out.bytes_read += buf.len() as u64;
        out.chunks.push(decode_raw(&buf, fmt)?);
        out.starts.push(s);
    }
    if !out.whole {
        out.whole = per_col >= total.div_ceil(cols);
    }
    Ok(out)
}

/// Compact number: integers without decimals, else up to 6 significant decimals.
fn num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.0}")
    } else {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// `hh:mm:ss.s` (or `mm:ss.s` below an hour).
fn hms(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "?".into();
    }
    let h = (secs / 3600.0).floor();
    let m = ((secs - h * 3600.0) / 60.0).floor();
    let s = secs - h * 3600.0 - m * 60.0;
    if h > 0.0 {
        format!("{h:.0}:{m:02.0}:{s:04.1}")
    } else {
        format!("{m:02.0}:{s:04.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writer::{WavSampleFormat, write_wav_file};
    use sa_core::Complex32;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sa-io-probe-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Multi-channel I/Q in Use options: I/Q channel k is `I/Q - k+1` and reads the same
    /// layout back; more than 8 I/Q channels cannot be described and are refused.
    #[test]
    fn multi_channel_iq_options() {
        let f = RawFormat {
            sample_type: SampleType::F32,
            interleaved_iq: true,
            channels: 3,
            channel: 2,
            ..RawFormat::default()
        };
        let o = DataOptions::from_format(&f).unwrap();
        assert_eq!((o.channels, o.pick), (6, ChannelPick::IqPair(2)));
        assert_eq!(o.pick.label(), "I/Q - 3");
        assert_eq!(o.to_format(), f);
        assert_eq!(
            o.channel_choices(),
            vec![
                ChannelPick::AllIq,
                ChannelPick::IqPair(1),
                ChannelPick::IqPair(2),
                ChannelPick::Ch(0),
                ChannelPick::Ch(1),
                ChannelPick::Ch(2),
                ChannelPick::Ch(3),
                ChannelPick::Ch(4),
                ChannelPick::Ch(5),
            ]
        );
        let mut fewer = DataOptions { channels: 4, ..o };
        fewer.fix_pick();
        assert_eq!(fewer.pick, ChannelPick::AllIq);
        let nine = RawFormat {
            channels: 9,
            channel: 0,
            ..f
        };
        let e = DataOptions::from_format(&nine).unwrap_err().to_string();
        assert!(e.contains("18 interleaved values"), "{e}");
        assert!(DataOverrides::default().apply(&nine, false).is_err());
        let eight = RawFormat {
            channels: 8,
            channel: 7,
            ..f
        };
        assert_eq!(DataOptions::from_format(&eight).unwrap().to_format(), eight);
    }

    /// F-11: a SigMF pair probes as SigMF from either file; its format reads the
    /// .sigmf-data; forcing "data" on the metadata is refused, on the data file allowed.
    #[test]
    fn sigmf_pair_probe() {
        let d = tmp("sigmf");
        let meta = d.join("r.sigmf-meta");
        std::fs::write(
            &meta,
            r#"{"global": {"core:datatype": "cf32_le", "core:sample_rate": 1000,
                "core:version": "1.2.0"},
               "captures": [{"core:sample_start": 0, "core:frequency": 1e8}]}"#,
        )
        .unwrap();
        let data = d.join("r.sigmf-data");
        std::fs::write(&data, [0u8; 8 * 600]).unwrap();
        for p in [&meta, &data] {
            let pr = FileProbe::probe(p).unwrap();
            assert!(matches!(pr.kind, ProbeKind::Sigmf(_)), "{p:?}");
            assert!(pr.opens_by_header() && !pr.is_wav() && !pr.is_standard());
            assert_eq!(pr.data_path(), data.as_path());
            let f = pr.default_format().unwrap();
            assert!(f.interleaved_iq);
            assert_eq!(f.sample_type, SampleType::F32);
            assert_eq!(f.frames_in(8 * 600), 600);
            assert!(pr.format_line().starts_with("SigMF cf32_le, 1000 Hz"));
            assert!(pr.format_line().contains("centre 100 MHz"));
            assert!(pr.express_lines().contains(&"SigMF 1.2.0".to_string()));
            let r = read_strided(pr.data_path(), &f, &ReadPlan::default(), &|| false).unwrap();
            assert_eq!(r.total_frames, 600);
        }
        assert!(forced_data_format(&meta).is_err());
        assert!(forced_data_format(&data).unwrap().0.interleaved_iq);
        // Broken metadata: the data file is still data, the metadata file an error.
        std::fs::write(&meta, "{").unwrap();
        let pr = FileProbe::probe(&data).unwrap();
        assert!(matches!(pr.kind, ProbeKind::Data { .. }));
        assert!(pr.note.unwrap().contains("not valid JSON"));
        assert!(FileProbe::probe(&meta).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn wav_detected_by_content_whatever_the_extension() {
        let d = tmp("ext");
        let s = Samples::Real(vec![0.25f32; 4000].into());
        let p = d.join("record.txt");
        write_wav_file(&p, &s, 11025.0, WavSampleFormat::Pcm16).unwrap();
        let pr = FileProbe::probe(&p).unwrap();
        let ProbeKind::Wav(f) = &pr.kind else {
            panic!("not detected as WAV: {pr:?}")
        };
        assert_eq!(f.sample_rate, 11025);
        assert!(pr.is_standard(), "16-bit PCM mono is SA's standard record");
        assert!(
            pr.format_line()
                .starts_with("WAV PCM 16-bit, 1 ch, 11025 Hz")
        );
        assert!(pr.express_lines().contains(&"Wave tag = 1".to_string()));
        let fmt = pr.default_format().unwrap();
        assert_eq!(fmt.data_start, f.data_offset as u64);
        assert_eq!(fmt.data_len, Some(8000));
        assert_eq!(fmt.sample_type, SampleType::I16);
        assert!(!fmt.interleaved_iq);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn stereo_wav_defaults_to_all_iq() {
        let d = tmp("stereo");
        let v: Vec<Complex32> = (0..1000)
            .map(|i| Complex32::new(i as f32 * 1e-4, 0.1))
            .collect();
        let s = Samples::Complex(v.into());
        let p = d.join("iq.wav");
        write_wav_file(&p, &s, 48000.0, WavSampleFormat::Float32).unwrap();
        let pr = FileProbe::probe(&p).unwrap();
        assert!(!pr.is_standard());
        let fmt = pr.default_format().unwrap();
        assert!(fmt.interleaved_iq);
        assert_eq!((fmt.channels, fmt.channel), (1, 0));
        assert_eq!(fmt.sample_type, SampleType::F32);
        assert_eq!(fmt.frames_in(pr.file_len), 1000);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn data_guess_sources() {
        let d = tmp("guess");
        // SDR name: type from the extension, rate from the name.
        let p = d.join("SDRuno_20251021_071515Z_14485kHz.wav_10845000HZ_48000SPS.cf32");
        std::fs::write(&p, [0u8; 64]).unwrap();
        let pr = FileProbe::probe(&p).unwrap();
        let ProbeKind::Data {
            guess,
            type_source,
            rate_source,
            ..
        } = pr.kind.clone()
        else {
            panic!()
        };
        assert_eq!(guess.sample_type, SampleType::F32);
        assert!(guess.interleaved_iq);
        assert_eq!(guess.sample_rate, 48000.0);
        assert_eq!(type_source, GuessSource::FileName);
        assert_eq!(rate_source, GuessSource::FileName);
        assert!(pr.note.is_none());
        let line = pr.format_line();
        assert!(line.contains("RAW f32 LE I/Q (file name)"), "{line}");
        assert!(line.contains("48000 Hz (file name)"), "{line}");
        assert!(line.contains("centre 10845000 Hz"), "{line}");
        // Extension only: the rate is SA's default.
        let p = d.join("capture.cs16");
        std::fs::write(&p, [0u8; 64]).unwrap();
        let ProbeKind::Data {
            guess, rate_source, ..
        } = FileProbe::probe(&p).unwrap().kind
        else {
            panic!()
        };
        assert_eq!(
            (guess.sample_type, guess.interleaved_iq),
            (SampleType::I16, true)
        );
        assert_eq!(rate_source, GuessSource::Default);
        // No WAV header on a non-data extension: data with a note.
        let p = d.join("unknown.xyz");
        std::fs::write(&p, [1u8; 64]).unwrap();
        let pr = FileProbe::probe(&p).unwrap();
        assert!(pr.note.is_some());
        assert_eq!(pr.default_format(), Some(RawFormat::default()));
        // A sidecar wins over the name.
        let p = d.join("x_96000SPS.cu8");
        std::fs::write(&p, [0u8; 64]).unwrap();
        let side = RawFormat {
            sample_type: SampleType::I24,
            endianness: Endianness::Big,
            sample_rate: 22050.0,
            ..RawFormat::default()
        };
        crate::raw::write_sidecar(&p, &side).unwrap();
        let ProbeKind::Data {
            guess, type_source, ..
        } = FileProbe::probe(&p).unwrap().kind
        else {
            panic!()
        };
        assert_eq!(guess, side);
        assert_eq!(type_source, GuessSource::Sidecar);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn options_round_trip_and_channel_mapping() {
        let cf32 = RawFormat {
            sample_type: SampleType::F32,
            interleaved_iq: true,
            sample_rate: 48000.0,
            ..RawFormat::default()
        };
        let o = DataOptions::from_format(&cf32).unwrap();
        assert_eq!((o.channels, o.pick), (2, ChannelPick::AllIq));
        assert_eq!(o.to_format(), cf32);
        // Ch - 2 of the same file: the Q values as a real signal.
        let q = DataOptions {
            pick: ChannelPick::Ch(1),
            ..o
        }
        .to_format();
        assert_eq!((q.channels, q.channel, q.interleaved_iq), (2, 1, false));
        // 4 channels, All - I/Q: pairs, the first read.
        let f = DataOptions { channels: 4, ..o }.to_format();
        assert_eq!((f.channels, f.channel, f.interleaved_iq), (2, 0, true));
        assert_eq!(f.frame_bytes(), 16);
        // Odd channel count: All - I/Q is channel 1.
        let f = DataOptions { channels: 3, ..o }.to_format();
        assert_eq!((f.channels, f.channel, f.interleaved_iq), (3, 0, false));
        assert_eq!(
            o.channel_choices()
                .iter()
                .map(|c| c.label())
                .collect::<Vec<_>>(),
            ["All - I/Q", "Ch - 1", "Ch - 2"]
        );
    }

    #[test]
    fn overrides_keep_stereo_wav_channels() {
        let stereo = RawFormat {
            interleaved_iq: true,
            sample_rate: 8000.0,
            data_start: 44,
            data_len: Some(32000),
            ..RawFormat::default()
        };
        // --type i16 on a stereo WAV: channel 1 of 2, not L/R as one stream.
        let f = DataOverrides {
            sample_type: Some((SampleType::I16, false)),
            ..Default::default()
        }
        .apply(&stereo, true)
        .unwrap();
        assert_eq!((f.channels, f.channel, f.interleaved_iq), (2, 0, false));
        assert_eq!(f.frames_in(32044), 8000);
        // --raw-channel 2 alone: R.
        let f = DataOverrides {
            channel: Some(2),
            ..Default::default()
        }
        .apply(&stereo, true)
        .unwrap();
        assert_eq!((f.channels, f.channel, f.interleaved_iq), (2, 1, false));
        assert!(f.validate().is_ok());
        // Out of range is reported, not clamped.
        let f = DataOverrides {
            channel: Some(3),
            ..Default::default()
        }
        .apply(&stereo, true)
        .unwrap();
        assert!(f.validate().is_err());
        // cs16 on a guessed mono data file: I/Q.
        let f = DataOverrides {
            sample_type: Some((SampleType::I16, true)),
            ..Default::default()
        }
        .apply(&RawFormat::default(), false)
        .unwrap();
        assert!(f.interleaved_iq);
        assert_eq!((f.channels, f.channel), (1, 0));
        // f32 on a .cf32 guess: the whole stream as real values.
        let cf32 = RawFormat {
            sample_type: SampleType::F32,
            interleaved_iq: true,
            ..RawFormat::default()
        };
        let f = DataOverrides {
            sample_type: Some((SampleType::F32, false)),
            ..Default::default()
        }
        .apply(&cf32, false)
        .unwrap();
        assert_eq!((f.channels, f.interleaved_iq), (1, false));
        // 4 channels of I/Q pairs.
        let f = DataOverrides {
            sample_type: Some((SampleType::I16, false)),
            channels: Some(4),
            channel: Some(3),
            data_start: Some(10),
            prescale: Some(2.0),
            ..Default::default()
        }
        .apply(&RawFormat::default(), false)
        .unwrap();
        assert_eq!(
            (f.channels, f.channel, f.data_start, f.prescale),
            (4, 2, 10, 2.0)
        );
    }

    #[test]
    fn prescale_resets_on_format_or_channel_change() {
        let mut o = DataOptions {
            prescale: 8.0,
            ..DataOptions::default()
        };
        o.set_keep_prescale(DataOptions {
            sample_rate: 44100.0,
            ..o
        });
        assert_eq!(o.prescale, 8.0, "a rate change keeps the pre-scaler");
        o.set_keep_prescale(DataOptions {
            sample_type: SampleType::I24,
            ..o
        });
        assert_eq!(o.prescale, 1.0);
        o.prescale = 4.0;
        o.set_keep_prescale(DataOptions {
            pick: ChannelPick::Ch(0),
            channels: 2,
            ..o
        });
        assert_eq!(o.prescale, 1.0);
    }

    #[test]
    fn strided_read_is_bounded_on_a_huge_file() {
        let d = tmp("huge");
        let p = d.join("huge.cf32");
        // A sparse 4 GiB file: no disk space used, reads return zeros.
        let f = File::create(&p).unwrap();
        f.set_len(4 << 30).unwrap();
        drop(f);
        let fmt = RawFormat {
            sample_type: SampleType::F32,
            interleaved_iq: true,
            sample_rate: 1e6,
            ..RawFormat::default()
        };
        let plan = ReadPlan::default();
        let r = read_strided(&p, &fmt, &plan, &|| false).unwrap();
        assert!(!r.whole);
        assert_eq!(r.total_frames, (4u64 << 30) / 8);
        assert_eq!(r.chunks.len(), plan.columns);
        assert!(
            r.bytes_read <= plan.budget_bytes,
            "read {} bytes of a 4 GiB file",
            r.bytes_read
        );
        assert!(r.chunks.iter().all(|c| c.len() >= plan.min_frames));
        assert_eq!(*r.starts.last().unwrap(), 511 * r.total_frames / 512);
        // 16 channels of f32 I/Q (128-byte frames): still within the budget.
        let wide = RawFormat {
            channels: 16,
            ..fmt
        };
        let r = read_strided(&p, &wide, &plan, &|| false).unwrap();
        assert!(r.bytes_read <= plan.budget_bytes, "{}", r.bytes_read);
        assert!(r.chunks.iter().all(|c| c.len() >= plan.min_frames));
        // Short file: fewer, full-length columns.
        let short = d.join("short.cf32");
        std::fs::write(&short, vec![0u8; 8 * 3000]).unwrap();
        let r = read_strided(&short, &fmt, &plan, &|| false).unwrap();
        assert_eq!(r.chunks.len(), 3000 / plan.min_frames);
        assert!(r.chunks.iter().all(|c| c.len() >= plan.min_frames));
        // Cancellation is observed before reading.
        assert!(matches!(
            read_strided(&p, &fmt, &plan, &|| true),
            Err(Error::Cancelled)
        ));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn strided_read_small_file_reads_everything_with_options() {
        let d = tmp("small");
        let p = d.join("x.bin");
        // 10-byte junk header, then 4 channels of i16 BE: channel k holds the value k·1000.
        let mut bytes = vec![0xAAu8; 10];
        for _ in 0..3000 {
            for k in 0..4i16 {
                bytes.extend_from_slice(&(k * 1000).to_be_bytes());
            }
        }
        std::fs::write(&p, &bytes).unwrap();
        let mut fmt = RawFormat {
            endianness: Endianness::Big,
            data_start: 10,
            channels: 4,
            channel: 2,
            ..RawFormat::default()
        };
        let plan = ReadPlan {
            columns: 7,
            ..ReadPlan::default()
        };
        let r = read_strided(&p, &fmt, &plan, &|| false).unwrap();
        assert!(r.whole);
        assert_eq!(r.total_frames, 3000);
        assert_eq!(r.bytes_read, 3000 * 8);
        assert_eq!(r.chunks.iter().map(|c| c.len()).sum::<usize>(), 3000);
        let v = r.chunks[3].as_real().unwrap();
        assert!(v.iter().all(|&x| (x - 2000.0 / 32768.0).abs() < 1e-6));
        // Pre-scaler.
        fmt.prescale = 4.0;
        let r = read_strided(&p, &fmt, &plan, &|| false).unwrap();
        let v = r.chunks[0].as_real().unwrap();
        assert!((v[0] - 4.0 * 2000.0 / 32768.0).abs() < 1e-6);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
