//! WAV reader with its own RIFF chunk parser.
//!
//! Supported for decoding: PCM unsigned 8-bit, signed 16/24/32-bit, IEEE float 32/64-bit, both
//! as plain `WAVE_FORMAT_PCM`/`WAVE_FORMAT_IEEE_FLOAT` and as `WAVE_FORMAT_EXTENSIBLE`.
//! Other codecs (A-law, µ-law, ADPCM, MP3...) are parsed far enough to report their name, and
//! decoding them returns [`Error::UnsupportedFormat`].
//!
//! The parser never panics or loops on malformed input: every chunk advances the cursor by at
//! least 8 bytes and all reads are bounds-checked. A `data` chunk whose declared size exceeds
//! the file (truncated or still-recording files) is clamped to the available bytes.
//!
//! RF64 / BW64 (F-8, > 4 GiB): the `ds64` chunk gives the 64-bit `data` size, used when the
//! `data` size field is `0xFFFFFFFF`; chunk sizes are handled as `u64` and clamped to the file
//! length. `ds64.sampleCount` is never trusted (SDR Console writes channels x frames there):
//! the frame count is `data size / block align`. The `auxi` chunk (SDR Console /
//! SDR-Radio.com XML: centre frequency, start time) is parsed by [`crate::auxi`].

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sa_core::{Complex32, Samples, Signal, SignalInfo};

use crate::auxi::{AuxiInfo, MAX_AUXI, parse_auxi};
use crate::error::{Error, Result};
use crate::sample::{Endianness, SampleType};
use crate::segment::{Extent, Segment};
use crate::source::SourceBytes;

/// `WAVE_FORMAT_PCM`.
pub const TAG_PCM: u16 = 0x0001;
/// `WAVE_FORMAT_IEEE_FLOAT`.
pub const TAG_IEEE_FLOAT: u16 = 0x0003;
/// `WAVE_FORMAT_EXTENSIBLE`.
pub const TAG_EXTENSIBLE: u16 = 0xFFFE;

/// Tail shared by all `KSDATAFORMAT_SUBTYPE_*` GUIDs that wrap a classic format tag
/// (`XXXXXXXX-0000-0010-8000-00AA00389B71`, bytes 2..16 in file order).
const KSDATAFORMAT_TAIL: [u8; 14] = [
    0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

/// Human-readable codec name for a WAV format tag.
pub fn codec_name(tag: u16) -> String {
    let name = match tag {
        0x0001 => "PCM",
        0x0002 => "Microsoft ADPCM",
        0x0003 => "IEEE float",
        0x0006 => "A-law",
        0x0007 => "µ-law",
        0x0011 => "IMA ADPCM",
        0x0022 => "DSP Group TrueSpeech",
        0x0031 => "GSM 6.10",
        0x0040 => "G.721 ADPCM",
        0x0050 => "MPEG",
        0x0055 => "MPEG Layer 3",
        0x0092 => "Dolby AC3 SPDIF",
        0xFFFE => "Extensible",
        _ => return format!("Unknown (0x{tag:04X})"),
    };
    name.to_string()
}

/// Number of frames decoded between progress callbacks.
pub const PROGRESS_BLOCK: u64 = 1 << 20;

/// Decode frames `[start, end)` of `data` (frames of `frame_bytes` bytes) with `decode`, directly
/// into a single exactly-sized `Arc<[T]>` allocation (the iterator is `TrustedLen`, so `collect`
/// does not go through an intermediate `Vec`).
///
/// `progress` is called with the completed fraction after every [`PROGRESS_BLOCK`] frames and
/// once at the end with `1.0`. Returning `ControlFlow::Break` stops decoding (the rest of the
/// buffer is filled with defaults and dropped) and yields [`Error::Cancelled`].
pub(crate) fn collect_frames<T: Default>(
    data: &[u8],
    frame_bytes: usize,
    (start, end): (usize, usize),
    progress: &mut dyn FnMut(f32) -> ControlFlow<()>,
    decode: impl Fn(&[u8]) -> T,
) -> Result<Arc<[T]>> {
    let total = end - start;
    let block = PROGRESS_BLOCK as usize;
    let mut cancelled = false;
    let out: Arc<[T]> = (start..end)
        .map(|f| {
            let k = f - start;
            if k > 0 && k % block == 0 && !cancelled {
                cancelled = progress(k as f32 / total as f32).is_break();
            }
            if cancelled {
                return T::default();
            }
            let p = f * frame_bytes;
            decode(&data[p..p + frame_bytes])
        })
        .collect();
    if cancelled || progress(1.0).is_break() {
        return Err(Error::Cancelled);
    }
    Ok(out)
}

/// Largest Signals Analyzer metadata (`saOP` chunk / RAW sidecar `"meta"`) that is read or
/// written, bytes: a corrupt or crafted file cannot make the loader allocate more.
pub const MAX_SA_META: usize = 1 << 20;

/// The 64-bit sizes of an RF64 `ds64` chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ds64 {
    /// Size of the whole file minus 8, as declared.
    pub riff_size: u64,
    /// Size of the `data` chunk in bytes, as declared.
    pub data_size: u64,
    /// `sampleCount` as declared. Informational only: some writers store the number of values
    /// (channels x frames) instead of frames, so it is never used to size the data.
    pub sample_count: u64,
}

/// Parsed header of a WAV file.
#[derive(Debug, Clone, PartialEq)]
pub struct WavFormat {
    /// Format tag as stored in the `fmt ` chunk.
    pub raw_format_tag: u16,
    /// Effective format tag: the sub-format for `WAVE_FORMAT_EXTENSIBLE`, otherwise
    /// `raw_format_tag`.
    pub format_tag: u16,
    /// Codec name of `format_tag`.
    pub codec: String,
    /// `true` if the header used `WAVE_FORMAT_EXTENSIBLE`.
    pub extensible: bool,
    /// Number of interleaved channels.
    pub channels: u16,
    /// Sample rate in Hz (the integer header field).
    pub sample_rate: u32,
    /// Exact (fractional) sample rate from a Signals Analyzer `saSR` chunk, if present and
    /// consistent with the header (rounds to within 1 Hz of `sample_rate`).
    pub exact_sample_rate: Option<f64>,
    /// Bits per sample (container size) from the header.
    pub bits_per_sample: u16,
    /// Valid bits per sample (extensible only).
    pub valid_bits: Option<u16>,
    /// Speaker channel mask (extensible only).
    pub channel_mask: Option<u32>,
    /// Bytes per frame.
    pub block_align: u16,
    /// Number of complete frames in the `data` chunk.
    pub frames: u64,
    /// Decodable sample encoding, `None` for unsupported codecs.
    pub sample_type: Option<SampleType>,
    /// Byte offset of the sample data in the file.
    pub data_offset: usize,
    /// Length of the sample data in bytes (after clamping to the file size).
    pub data_len: usize,
    /// `true` if the `data` chunk was shorter than declared in its header.
    pub truncated: bool,
    /// `true` if the `data` chunk declared size 0 but sample bytes follow (a recording that
    /// was never finalized); the data is then taken to run to the end of the file.
    pub data_size_unknown: bool,
    /// IDs of all chunks in file order (e.g. `["fmt ", "auxi", "data"]`).
    pub chunks: Vec<String>,
    /// Signals Analyzer metadata (`saOP` chunk, UTF-8 JSON), if present and at most
    /// [`MAX_SA_META`] bytes (larger chunks are ignored).
    pub sa_meta: Option<String>,
    /// `true` for an `RF64` / `BW64` container.
    pub rf64: bool,
    /// The `ds64` chunk of an RF64 file, if present and complete.
    pub ds64: Option<Ds64>,
    /// What the `auxi` chunk (SDR Console / SDR-Radio.com XML) tells: centre frequency, start
    /// time, recorder. `None` without an `auxi` chunk or if its payload is not understood.
    pub auxi: Option<Box<AuxiInfo>>,
}

impl WavFormat {
    /// RF centre frequency in Hz from the `auxi` chunk.
    pub fn center_hz(&self) -> Option<f64> {
        self.auxi.as_ref().and_then(|a| a.center_hz)
    }

    /// Start time (ISO 8601 UTC) from the `auxi` chunk.
    pub fn start_utc(&self) -> Option<&str> {
        self.auxi.as_ref().and_then(|a| a.start_utc.as_deref())
    }

    /// `true` if `ds64.sampleCount` differs from the frame count derived from the data size
    /// (the frame count wins; SDR Console files do this).
    pub fn sample_count_mismatch(&self) -> bool {
        self.ds64.is_some_and(|d| d.sample_count != self.frames)
    }

    /// Duration in seconds.
    pub fn duration_secs(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.frames as f64 / f64::from(self.sample_rate)
        }
    }

    /// Short format description for the status bar, e.g. `"PCM 24-bit"`, `"IEEE float 32-bit"`.
    pub fn short_description(&self) -> String {
        let bits = self.valid_bits.unwrap_or(self.bits_per_sample);
        let mut s = format!("{} {bits}-bit", self.codec);
        if self.extensible {
            s.push_str(" (extensible)");
        }
        s
    }

    /// Error to return when this format cannot be decoded.
    fn unsupported(&self) -> Error {
        Error::UnsupportedFormat {
            tag: self.format_tag,
            codec: self.codec.clone(),
            bits: self.bits_per_sample,
        }
    }
}

fn u16_at(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn u32_at(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn chunk_id(b: &[u8]) -> String {
    b.iter()
        .map(|&c| {
            if c.is_ascii_graphic() || c == b' ' {
                c as char
            } else {
                '?'
            }
        })
        .collect()
}

/// `true` if `b` starts with a plausible chunk header: a printable 4-character id and a size
/// that fits in the remaining bytes.
fn looks_like_chunk(b: &[u8]) -> bool {
    b.len() >= 8
        && b[..4]
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || c == b' ' || c == b'_')
        && (u32_at(b, 4) as usize) <= b.len() - 8
}

/// Parse the RIFF/WAVE header of `bytes`.
///
/// Succeeds for any structurally valid WAV, including unsupported codecs (then
/// [`WavFormat::sample_type`] is `None`).
pub fn parse_wav(bytes: &[u8]) -> Result<WavFormat> {
    if bytes.len() < 12 {
        return Err(Error::NotWav("file is shorter than a RIFF header".into()));
    }
    let rf64 = match &bytes[0..4] {
        b"RIFF" => false,
        b"RF64" | b"BW64" => true,
        _ => return Err(Error::NotWav("missing RIFF signature".into())),
    };
    if &bytes[8..12] != b"WAVE" {
        return Err(Error::NotWav("RIFF file is not of type WAVE".into()));
    }

    let mut fmt: Option<&[u8]> = None;
    let mut exact_sr: Option<f64> = None;
    let mut sa_meta: Option<String> = None;
    let mut data: Option<(usize, usize, bool)> = None;
    let mut chunks = Vec::new();
    let mut data_size_unknown = false;
    let mut ds64: Option<Ds64> = None;
    // `ds64` table: (chunk id, 64-bit size) of non-`data` chunks whose size field is 0xFFFFFFFF.
    let mut ds64_table: Vec<([u8; 4], u64)> = Vec::new();
    let mut auxi: Option<Box<AuxiInfo>> = None;
    // The RIFF size field is frequently wrong in the wild; walk the real file instead.
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let raw_size = u32_at(bytes, pos + 4);
        let body = pos + 8;
        let available = (bytes.len() - body) as u64;
        // RF64: a size field of 0xFFFFFFFF stands for the 64-bit size from `ds64`.
        let resolved = if rf64 && raw_size == u32::MAX {
            if id == b"data" {
                ds64.map(|d| d.data_size).filter(|&s| s > 0)
            } else {
                ds64_table
                    .iter()
                    .find(|(t, _)| t == id)
                    .map(|&(_, size)| size)
            }
        } else {
            None
        };
        let declared = resolved.unwrap_or(u64::from(raw_size));
        let len = declared.min(available) as usize;
        chunks.push(chunk_id(id));
        match id {
            b"fmt " if fmt.is_none() => fmt = Some(&bytes[body..body + len]),
            b"ds64" if rf64 && ds64.is_none() && len >= 28 => {
                let u64_at = |o: usize| {
                    u64::from_le_bytes(bytes[body + o..body + o + 8].try_into().expect("8 bytes"))
                };
                ds64 = Some(Ds64 {
                    riff_size: u64_at(0),
                    data_size: u64_at(8),
                    sample_count: u64_at(16),
                });
                let n = (u32_at(bytes, body + 24) as usize).min((len - 28) / 12);
                for i in 0..n {
                    let e = body + 28 + 12 * i;
                    ds64_table.push((
                        bytes[e..e + 4].try_into().expect("4 bytes"),
                        u64::from_le_bytes(bytes[e + 4..e + 12].try_into().expect("8 bytes")),
                    ));
                }
            }
            b"auxi" if auxi.is_none() => {
                auxi = parse_auxi(&bytes[body..body + len.min(MAX_AUXI)]).map(Box::new)
            }
            b"saSR" if len >= 8 => {
                let v = f64::from_le_bytes(bytes[body..body + 8].try_into().expect("8 bytes"));
                exact_sr = Some(v);
            }
            b"saOP" if len <= MAX_SA_META => {
                sa_meta = std::str::from_utf8(&bytes[body..body + len])
                    .ok()
                    .map(|t| t.trim_end_matches('\0').to_string());
            }
            b"data" if data.is_none() => {
                if declared == 0 && available > 0 && !looks_like_chunk(&bytes[body..]) {
                    // Size never filled in (recording still in progress or the recorder
                    // crashed): the samples run to the end of the file.
                    data = Some((body, available as usize, false));
                    data_size_unknown = true;
                    break;
                }
                // 0xFFFFFFFF without a usable `ds64` size (streamed, or RF64 with a missing /
                // truncated `ds64`) is clamped to the file and flagged truncated.
                data = Some((body, len, declared > available));
            }
            _ => {}
        }
        if declared > available {
            break;
        }
        // Chunks are word-aligned: odd sizes are followed by one pad byte.
        pos = body.saturating_add((declared + (declared & 1)) as usize);
    }

    let fmt = fmt.ok_or_else(|| Error::InvalidWav("missing 'fmt ' chunk".into()))?;
    let (data_offset, data_len, truncated) =
        data.ok_or_else(|| Error::InvalidWav("missing 'data' chunk".into()))?;
    if fmt.len() < 16 {
        return Err(Error::InvalidWav(format!(
            "'fmt ' chunk too short ({} bytes, need 16)",
            fmt.len()
        )));
    }

    let raw_format_tag = u16_at(fmt, 0);
    let channels = u16_at(fmt, 2);
    let sample_rate = u32_at(fmt, 4);
    let block_align = u16_at(fmt, 12);
    let bits_per_sample = u16_at(fmt, 14);

    let mut format_tag = raw_format_tag;
    let mut valid_bits = None;
    let mut channel_mask = None;
    let extensible = raw_format_tag == TAG_EXTENSIBLE;
    if extensible {
        if fmt.len() < 40 {
            return Err(Error::InvalidWav(format!(
                "WAVE_FORMAT_EXTENSIBLE 'fmt ' chunk too short ({} bytes, need 40)",
                fmt.len()
            )));
        }
        let vb = u16_at(fmt, 18);
        valid_bits = (vb != 0).then_some(vb);
        channel_mask = Some(u32_at(fmt, 20));
        let guid = &fmt[24..40];
        format_tag = if guid[2..16] == KSDATAFORMAT_TAIL {
            u16_at(guid, 0)
        } else {
            // Non-standard sub-format GUID: report as unknown.
            0
        };
    }

    if sample_rate == 0 {
        return Err(Error::InvalidWav("sample rate is 0".into()));
    }
    if channels == 0 {
        return Err(Error::InvalidWav("channel count is 0".into()));
    }
    if block_align == 0 {
        return Err(Error::InvalidWav("block align is 0".into()));
    }

    let sample_type = match (format_tag, bits_per_sample) {
        (TAG_PCM, 1..=8) => Some(SampleType::U8),
        (TAG_PCM, 9..=16) => Some(SampleType::I16),
        (TAG_PCM, 17..=24) => Some(SampleType::I24),
        (TAG_PCM, 25..=32) => Some(SampleType::I32),
        (TAG_IEEE_FLOAT, 32) => Some(SampleType::F32),
        (TAG_IEEE_FLOAT, 64) => Some(SampleType::F64),
        _ => None,
    };
    if let Some(t) = sample_type {
        let expected = usize::from(channels) * t.bytes();
        if usize::from(block_align) != expected {
            return Err(Error::InvalidWav(format!(
                "block align {block_align} does not match {channels} channel(s) x {} bytes",
                t.bytes()
            )));
        }
    }

    let frames = (data_len / usize::from(block_align)) as u64;
    let exact_sample_rate =
        exact_sr.filter(|v| v.is_finite() && *v > 0.0 && (v - f64::from(sample_rate)).abs() <= 1.0);
    Ok(WavFormat {
        raw_format_tag,
        format_tag,
        codec: codec_name(format_tag),
        extensible,
        channels,
        sample_rate,
        exact_sample_rate,
        sa_meta,
        bits_per_sample,
        valid_bits,
        channel_mask,
        block_align,
        frames,
        sample_type,
        data_offset,
        data_len,
        truncated,
        data_size_unknown,
        chunks,
        rf64,
        ds64,
        auxi,
    })
}

/// Which channel(s) of a WAV file to load (F-4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelSelection {
    /// A single channel (0 = L, 1 = R, ...) as a real signal.
    Single(u16),
    /// Two channels combined into a complex I/Q signal.
    Iq {
        /// Channel used as I (real part).
        i: u16,
        /// Channel used as Q (imaginary part).
        q: u16,
    },
}

impl ChannelSelection {
    /// Channel L (0).
    pub const LEFT: ChannelSelection = ChannelSelection::Single(0);
    /// Channel R (1).
    pub const RIGHT: ChannelSelection = ChannelSelection::Single(1);
    /// L as I, R as Q.
    pub const IQ: ChannelSelection = ChannelSelection::Iq { i: 0, q: 1 };

    /// Description for titles/info, e.g. `"channel L"`, `"I/Q (L/R)"`.
    pub fn describe(self) -> String {
        fn ch(c: u16) -> String {
            match c {
                0 => "L".into(),
                1 => "R".into(),
                n => format!("{}", n + 1),
            }
        }
        match self {
            ChannelSelection::Single(c) => format!("channel {}", ch(c)),
            ChannelSelection::Iq { i, q } => format!("I/Q ({}/{})", ch(i), ch(q)),
        }
    }
}

/// An opened WAV file (read-only memory map) with its parsed header.
#[derive(Debug)]
pub struct WavFile {
    bytes: SourceBytes,
    format: WavFormat,
    path: Option<PathBuf>,
}

impl WavFile {
    /// Open and parse a WAV file read-only.
    pub fn open(path: impl AsRef<Path>) -> Result<WavFile> {
        let path = path.as_ref();
        let bytes = SourceBytes::open(path)?;
        let format = parse_wav(bytes.bytes())?;
        Ok(WavFile {
            bytes,
            format,
            path: Some(path.to_path_buf()),
        })
    }

    /// Parse a WAV file from an in-memory buffer.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<WavFile> {
        let format = parse_wav(&bytes)?;
        Ok(WavFile {
            bytes: SourceBytes::Owned(bytes),
            format,
            path: None,
        })
    }

    /// Parsed header.
    pub fn format(&self) -> &WavFormat {
        &self.format
    }

    /// Path the file was opened from.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn check_channel(&self, c: u16) -> Result<()> {
        if c >= self.format.channels {
            return Err(Error::ChannelOutOfRange {
                channel: c,
                channels: self.format.channels,
            });
        }
        Ok(())
    }

    /// Decode `channel` for frames `[start, start + len)` (clamped to the file).
    pub fn read_channel_range(&self, channel: u16, start: u64, len: u64) -> Result<Vec<f32>> {
        self.check_channel(channel)?;
        let t = self.decodable_type()?;
        let dec = t.decoder(Endianness::Little);
        let (start, end) = self.clamp_range(start, len);
        let data = self.data();
        let ba = usize::from(self.format.block_align);
        let off = usize::from(channel) * t.bytes();
        Ok((start..end)
            .map(|f| {
                let p = f * ba + off;
                dec(&data[p..p + t.bytes()])
            })
            .collect())
    }

    /// Decode the selection for frames `[start, start + len)` (clamped to the file).
    pub fn read_range(&self, sel: ChannelSelection, start: u64, len: u64) -> Result<Samples> {
        self.read_range_with_progress(sel, start, len, &mut |_| ControlFlow::Continue(()))
    }

    fn decodable_type(&self) -> Result<SampleType> {
        self.format
            .sample_type
            .ok_or_else(|| self.format.unsupported())
    }

    /// Decode a range in one pass into a single allocation, reporting progress.
    fn read_range_with_progress(
        &self,
        sel: ChannelSelection,
        start: u64,
        len: u64,
        progress: &mut dyn FnMut(f32) -> ControlFlow<()>,
    ) -> Result<Samples> {
        let t = self.decodable_type()?;
        let dec = t.decoder(Endianness::Little);
        let n = t.bytes();
        let range = self.clamp_range(start, len);
        let data = self.data();
        let ba = usize::from(self.format.block_align);
        match sel {
            ChannelSelection::Single(c) => {
                self.check_channel(c)?;
                let off = usize::from(c) * n;
                let v = collect_frames(data, ba, range, progress, |fr| dec(&fr[off..off + n]))?;
                Ok(Samples::Real(v))
            }
            ChannelSelection::Iq { i, q } => {
                self.check_channel(i)?;
                self.check_channel(q)?;
                let (oi, oq) = (usize::from(i) * n, usize::from(q) * n);
                let v = collect_frames(data, ba, range, progress, |fr| {
                    Complex32::new(dec(&fr[oi..oi + n]), dec(&fr[oq..oq + n]))
                })?;
                Ok(Samples::Complex(v))
            }
        }
    }

    /// Decode the whole file for the given selection.
    ///
    /// TODO(F-8): for multi-gigabyte files decode lazily per range (tiles) instead of
    /// materializing everything in memory; [`WavFile::read_range`] is the building block.
    pub fn read(&self, sel: ChannelSelection) -> Result<Samples> {
        self.read_range(sel, 0, self.format.frames)
    }

    /// Decode into a [`Signal`] with metadata filled in (source path, format, description).
    pub fn read_signal(&self, sel: ChannelSelection) -> Result<Signal> {
        self.read_signal_with_progress(sel, &mut |_| ControlFlow::Continue(()))
    }

    /// Like [`WavFile::read_signal`], decoding in blocks of [`PROGRESS_BLOCK`] frames and
    /// calling `progress` with the completed fraction after each block. Returning
    /// `ControlFlow::Break` aborts with [`Error::Cancelled`].
    pub fn read_signal_with_progress(
        &self,
        sel: ChannelSelection,
        progress: &mut dyn FnMut(f32) -> ControlFlow<()>,
    ) -> Result<Signal> {
        self.read_segment_with_progress(sel, None, progress)
    }

    /// The sample data as `sel` reads it: frames, frame size (all channels), decoded size
    /// and rate (U-7).
    pub fn extent(&self, sel: ChannelSelection) -> Extent {
        Extent {
            frames: self.format.frames,
            frame_bytes: u64::from(self.format.block_align),
            decoded_frame_bytes: match sel {
                ChannelSelection::Single(_) => 4,
                ChannelSelection::Iq { .. } => 8,
            },
            sample_rate: self
                .format
                .exact_sample_rate
                .unwrap_or(f64::from(self.format.sample_rate)),
        }
    }

    /// Like [`WavFile::read_signal_with_progress`], reading only the frames of `segment`
    /// (clamped to the file; `None`: all) straight from their position in the file (U-7).
    pub fn read_segment_with_progress(
        &self,
        sel: ChannelSelection,
        segment: Option<Segment>,
        progress: &mut dyn FnMut(f32) -> ControlFlow<()>,
    ) -> Result<Signal> {
        let seg = segment.unwrap_or(Segment::new(0, self.format.frames));
        let samples = self.read_range_with_progress(sel, seg.start, seg.len, progress)?;
        let name = self
            .path
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "<memory>".into());
        let source = if self.format.channels > 1 {
            format!("{name}, {}", sel.describe())
        } else {
            name
        };
        Ok(Signal {
            info: SignalInfo {
                sample_rate: self
                    .format
                    .exact_sample_rate
                    .unwrap_or(f64::from(self.format.sample_rate)),
                len: samples.len(),
                kind: samples.kind(),
                source,
                source_path: self.path.clone(),
                source_format: Some(self.format.short_description()),
            },
            samples,
        })
    }

    fn data(&self) -> &[u8] {
        let f = &self.format;
        &self.bytes.bytes()[f.data_offset..f.data_offset + f.data_len]
    }

    fn clamp_range(&self, start: u64, len: u64) -> (usize, usize) {
        let frames = self.format.frames;
        let s = start.min(frames);
        let e = s.saturating_add(len).min(frames);
        (s as usize, e as usize)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Round 2 (minor 3): an `saOP` chunk larger than MAX_SA_META is ignored when read and
    /// not written.
    #[test]
    fn oversized_sa_meta_is_ignored() {
        let small = br#"{"a":1}"#;
        let w = WavFile::from_bytes(build_wav(
            &fmt_chunk(1, 1, 8000, 16),
            &[(b"saOP", small)],
            &[0, 0],
        ))
        .unwrap();
        assert_eq!(w.format().sa_meta.as_deref(), Some(r#"{"a":1}"#));
        let big = vec![b' '; MAX_SA_META + 1];
        let w = WavFile::from_bytes(build_wav(
            &fmt_chunk(1, 1, 8000, 16),
            &[(b"saOP", &big)],
            &[0, 0],
        ))
        .unwrap();
        assert_eq!(w.format().sa_meta, None);
        assert_eq!(w.format().chunks, vec!["fmt ", "saOP", "data"]);
        let mut out = Vec::new();
        let x: sa_core::Samples = vec![0.0f32; 4].into();
        let big = format!("\"{}\"", "x".repeat(MAX_SA_META));
        crate::write_wav_meta(
            &mut out,
            &x,
            8000.0,
            crate::WavSampleFormat::Pcm16,
            Some(&big),
        )
        .unwrap();
        let w = WavFile::from_bytes(out).unwrap();
        assert_eq!(w.format().chunks, vec!["fmt ", "data"]);
    }

    /// Build a WAV file from a raw `fmt ` body and data bytes, with optional extra chunks
    /// inserted before `data`.
    pub(crate) fn build_wav(fmt: &[u8], extra: &[(&[u8; 4], &[u8])], data: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(b"WAVE");
        let mut push = |id: &[u8; 4], b: &[u8]| {
            body.extend_from_slice(id);
            body.extend_from_slice(&(b.len() as u32).to_le_bytes());
            body.extend_from_slice(b);
            if b.len() % 2 == 1 {
                body.push(0);
            }
        };
        push(b"fmt ", fmt);
        for (id, b) in extra {
            push(id, b);
        }
        push(b"data", data);
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    pub(crate) fn fmt_chunk(tag: u16, channels: u16, sr: u32, bits: u16) -> Vec<u8> {
        let ba = channels * bits.div_ceil(8);
        let mut f = Vec::new();
        f.extend_from_slice(&tag.to_le_bytes());
        f.extend_from_slice(&channels.to_le_bytes());
        f.extend_from_slice(&sr.to_le_bytes());
        f.extend_from_slice(&(sr * u32::from(ba)).to_le_bytes());
        f.extend_from_slice(&ba.to_le_bytes());
        f.extend_from_slice(&bits.to_le_bytes());
        f
    }

    fn extensible_fmt(sub_tag: u16, channels: u16, sr: u32, bits: u16, valid: u16) -> Vec<u8> {
        let mut f = fmt_chunk(TAG_EXTENSIBLE, channels, sr, bits);
        f.extend_from_slice(&22u16.to_le_bytes());
        f.extend_from_slice(&valid.to_le_bytes());
        f.extend_from_slice(&3u32.to_le_bytes());
        f.extend_from_slice(&sub_tag.to_le_bytes());
        f.extend_from_slice(&KSDATAFORMAT_TAIL);
        f
    }

    fn mono(w: &WavFile) -> Vec<f32> {
        w.read(ChannelSelection::LEFT)
            .unwrap()
            .as_real()
            .unwrap()
            .to_vec()
    }

    #[test]
    fn pcm_u8() {
        let w =
            WavFile::from_bytes(build_wav(&fmt_chunk(1, 1, 8000, 8), &[], &[0, 128, 192])).unwrap();
        assert_eq!(w.format().sample_type, Some(SampleType::U8));
        assert_eq!(w.format().frames, 3);
        // Odd-sized data chunk gets padded: still 3 frames.
        assert_eq!(mono(&w), vec![-1.0, 0.0, 0.5]);
    }

    #[test]
    fn pcm_24_stereo_and_iq() {
        // Frame 0: L = +0.5, R = -0.5; frame 1: L = -1.0, R = 0.
        let data = [
            0x00, 0x00, 0x40, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00,
        ];
        let w = WavFile::from_bytes(build_wav(&fmt_chunk(1, 2, 48000, 24), &[], &data)).unwrap();
        let f = w.format();
        assert_eq!((f.channels, f.bits_per_sample, f.frames), (2, 24, 2));
        assert_eq!(f.short_description(), "PCM 24-bit");
        let l = w.read(ChannelSelection::LEFT).unwrap();
        assert_eq!(l.as_real().unwrap(), &[0.5, -1.0]);
        let r = w.read(ChannelSelection::RIGHT).unwrap();
        assert_eq!(r.as_real().unwrap(), &[-0.5, 0.0]);
        let iq = w.read(ChannelSelection::IQ).unwrap();
        assert_eq!(
            iq.as_complex().unwrap(),
            &[Complex32::new(0.5, -0.5), Complex32::new(-1.0, 0.0)]
        );
        assert!(matches!(
            w.read(ChannelSelection::Single(2)),
            Err(Error::ChannelOutOfRange {
                channel: 2,
                channels: 2
            })
        ));
    }

    #[test]
    fn pcm_32_int() {
        let mut data = Vec::new();
        data.extend_from_slice(&i32::MIN.to_le_bytes());
        data.extend_from_slice(&(1i32 << 30).to_le_bytes());
        let w = WavFile::from_bytes(build_wav(&fmt_chunk(1, 1, 8000, 32), &[], &data)).unwrap();
        assert_eq!(mono(&w), vec![-1.0, 0.5]);
    }

    #[test]
    fn float_64() {
        let mut data = Vec::new();
        data.extend_from_slice(&0.25f64.to_le_bytes());
        data.extend_from_slice(&(-0.75f64).to_le_bytes());
        let w = WavFile::from_bytes(build_wav(&fmt_chunk(3, 1, 8000, 64), &[], &data)).unwrap();
        assert_eq!(w.format().codec, "IEEE float");
        assert_eq!(mono(&w), vec![0.25, -0.75]);
    }

    #[test]
    fn extensible_float_and_pcm() {
        let mut data = Vec::new();
        for v in [0.1f32, -0.2, 0.3, -0.4] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let w = WavFile::from_bytes(build_wav(&extensible_fmt(3, 2, 96000, 32, 32), &[], &data))
            .unwrap();
        let f = w.format();
        assert!(f.extensible);
        assert_eq!(f.format_tag, TAG_IEEE_FLOAT);
        assert_eq!(f.channel_mask, Some(3));
        assert_eq!(f.sample_type, Some(SampleType::F32));
        assert_eq!(
            w.read(ChannelSelection::RIGHT).unwrap().as_real().unwrap(),
            &[-0.2, -0.4]
        );

        // 24 valid bits in a 32-bit container: decoded as 32-bit.
        let data = (1i32 << 30).to_le_bytes();
        let w = WavFile::from_bytes(build_wav(&extensible_fmt(1, 1, 8000, 32, 24), &[], &data))
            .unwrap();
        assert_eq!(w.format().valid_bits, Some(24));
        assert_eq!(w.format().short_description(), "PCM 24-bit (extensible)");
        assert_eq!(mono(&w), vec![0.5]);
    }

    #[test]
    fn skips_unknown_and_odd_chunks() {
        let data = 16384i16.to_le_bytes();
        let bytes = build_wav(
            &fmt_chunk(1, 1, 8000, 16),
            &[(b"LIST", b"abc"), (b"auxi", &[1, 2, 3, 4, 5, 6])],
            &data,
        );
        let w = WavFile::from_bytes(bytes).unwrap();
        assert_eq!(w.format().chunks, vec!["fmt ", "LIST", "auxi", "data"]);
        assert_eq!(mono(&w), vec![0.5]);
    }

    #[test]
    fn fmt_after_data_and_trailing_chunk() {
        let mut body = b"WAVE".to_vec();
        body.extend_from_slice(b"data");
        body.extend_from_slice(&2u32.to_le_bytes());
        body.extend_from_slice(&(-16384i16).to_le_bytes());
        body.extend_from_slice(b"fmt ");
        body.extend_from_slice(&16u32.to_le_bytes());
        body.extend_from_slice(&fmt_chunk(1, 1, 8000, 16));
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&0u32.to_le_bytes()); // wrong RIFF size: ignored
        bytes.extend_from_slice(&body);
        let w = WavFile::from_bytes(bytes).unwrap();
        assert_eq!(mono(&w), vec![-0.5]);
    }

    #[test]
    fn truncated_data_is_clamped() {
        let mut bytes = build_wav(&fmt_chunk(1, 1, 8000, 16), &[], &[0, 0, 0, 0x40, 0, 0]);
        bytes.truncate(bytes.len() - 3); // cut 1.5 samples
        let w = WavFile::from_bytes(bytes).unwrap();
        assert!(w.format().truncated);
        assert_eq!(w.format().frames, 1);
        assert_eq!(mono(&w), vec![0.0]);
    }

    #[test]
    fn unfinalized_data_size_runs_to_eof() {
        // Recorder wrote the header with data size 0 and then streamed samples.
        let mut bytes = build_wav(&fmt_chunk(1, 1, 8000, 16), &[], &[]);
        for v in [16384i16, -16384, 0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let w = WavFile::from_bytes(bytes).unwrap();
        assert!(w.format().data_size_unknown);
        assert!(!w.format().truncated);
        assert_eq!(mono(&w), vec![0.5, -0.5, 0.0]);

        // A genuine empty data chunk followed by a valid chunk stays empty.
        let mut bytes = build_wav(&fmt_chunk(1, 1, 8000, 16), &[], &[]);
        bytes.extend_from_slice(b"LIST\x04\0\0\0abcd");
        let w = WavFile::from_bytes(bytes).unwrap();
        assert!(!w.format().data_size_unknown);
        assert_eq!(w.format().frames, 0);
        assert_eq!(w.format().chunks, vec!["fmt ", "data", "LIST"]);
    }

    #[test]
    fn zero_sample_rate_rejected() {
        let r = WavFile::from_bytes(build_wav(&fmt_chunk(1, 1, 0, 16), &[], &[0, 0]));
        assert!(matches!(r, Err(Error::InvalidWav(_))));
    }

    #[test]
    fn unsupported_codec_reports_name() {
        let w = WavFile::from_bytes(build_wav(&fmt_chunk(6, 1, 8000, 8), &[], &[1, 2, 3])).unwrap();
        assert_eq!(w.format().codec, "A-law");
        assert_eq!(w.format().sample_type, None);
        let err = w.read(ChannelSelection::LEFT).unwrap_err();
        assert!(err.to_string().contains("A-law"), "{err}");
        let w =
            WavFile::from_bytes(build_wav(&fmt_chunk(0x1234, 1, 8000, 16), &[], &[0, 0])).unwrap();
        assert!(w.format().codec.contains("0x1234"));
        assert!(matches!(
            w.read(ChannelSelection::LEFT),
            Err(Error::UnsupportedFormat { tag: 0x1234, .. })
        ));
    }

    #[test]
    fn read_range_clamps() {
        let mut data = Vec::new();
        for i in 0..10i16 {
            data.extend_from_slice(&(i * 1000).to_le_bytes());
        }
        let w = WavFile::from_bytes(build_wav(&fmt_chunk(1, 1, 8000, 16), &[], &data)).unwrap();
        let r = w.read_range(ChannelSelection::LEFT, 8, 100).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(
            w.read_range(ChannelSelection::LEFT, 50, 5).unwrap().len(),
            0
        );
        assert_eq!(
            w.read_range(ChannelSelection::LEFT, u64::MAX, u64::MAX)
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn progress_and_cancel() {
        let n = PROGRESS_BLOCK as usize * 2 + 10;
        let data = vec![0u8; n * 2];
        let w = WavFile::from_bytes(build_wav(&fmt_chunk(1, 1, 8000, 16), &[], &data)).unwrap();
        let mut calls = Vec::new();
        let sig = w
            .read_signal_with_progress(ChannelSelection::LEFT, &mut |f| {
                calls.push(f);
                ControlFlow::Continue(())
            })
            .unwrap();
        assert_eq!(sig.info.len, n);
        assert_eq!(calls.len(), 3);
        assert_eq!(*calls.last().unwrap(), 1.0);
        let r =
            w.read_signal_with_progress(ChannelSelection::LEFT, &mut |_| ControlFlow::Break(()));
        assert!(matches!(r, Err(Error::Cancelled)));
        // Empty data: one callback with 1.0, empty signal.
        let w = WavFile::from_bytes(build_wav(&fmt_chunk(1, 1, 8000, 16), &[], &[])).unwrap();
        assert!(
            w.read_signal(ChannelSelection::IQ).is_err(),
            "mono has no R channel"
        );
        assert_eq!(w.read_signal(ChannelSelection::LEFT).unwrap().info.len, 0);
    }

    #[test]
    fn malformed_headers_error() {
        let good = build_wav(&fmt_chunk(1, 1, 8000, 16), &[], &[0, 0]);
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("empty", vec![]),
            ("short", b"RIFF".to_vec()),
            ("not riff", {
                let mut b = good.clone();
                b[0] = b'X';
                b
            }),
            ("not wave", {
                let mut b = good.clone();
                b[8] = b'X';
                b
            }),
            (
                "no data",
                build_wav(&fmt_chunk(1, 1, 8000, 16), &[], &[])[..36].to_vec(),
            ),
            ("no fmt", {
                let mut b = b"RIFF\0\0\0\0WAVEdata\x02\0\0\0".to_vec();
                b.extend_from_slice(&[0, 0]);
                b
            }),
            ("short fmt", build_wav(&[1, 0, 1, 0], &[], &[0, 0])),
            (
                "zero channels",
                build_wav(&fmt_chunk(1, 0, 8000, 16), &[], &[0, 0]),
            ),
            ("bad block align", {
                let mut f = fmt_chunk(1, 2, 8000, 16);
                f[12] = 3;
                build_wav(&f, &[], &[0; 6])
            }),
            (
                "short extensible",
                build_wav(&fmt_chunk(TAG_EXTENSIBLE, 1, 8000, 16), &[], &[0, 0]),
            ),
        ];
        for (name, bytes) in cases {
            assert!(WavFile::from_bytes(bytes).is_err(), "{name} should fail");
        }
    }

    #[test]
    fn fuzz_never_panics() {
        // Deterministic pseudo-random corruption of a valid file.
        let good = build_wav(
            &extensible_fmt(1, 2, 8000, 16, 16),
            &[(b"junk", &[7; 5])],
            &[1, 2, 3, 4, 5, 6, 7, 8],
        );
        let mut state = 0x1234_5678_u32;
        for _ in 0..5000 {
            let mut b = good.clone();
            for _ in 0..4 {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let idx = state as usize % b.len();
                b[idx] = (state >> 8) as u8;
            }
            let cut = (state as usize >> 3) % (b.len() + 1);
            b.truncate(cut);
            if let Ok(w) = WavFile::from_bytes(b) {
                let _ = w.read(ChannelSelection::IQ);
                let _ = w.read(ChannelSelection::LEFT);
            }
        }
    }
}
