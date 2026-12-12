//! `sa-io` — loading and saving signals for Signals Analyzer.
//!
//! * [`wav`]: WAV reader with its own RIFF chunk parser (PCM 8u/16/24/32, IEEE float 32/64,
//!   `WAVE_FORMAT_EXTENSIBLE`), robust to unknown chunks, odd-size padding and malformed input
//!   (F-1, F-2 info only).
//! * [`auxi`]: the SDR `auxi` chunk of WAV recordings (centre frequency, start time; F-9);
//!   RF64/BW64 (`ds64`, > 4 GiB) is handled by [`wav`] (F-8).
//! * [`raw`]: "Open As Data" reader for headerless sample streams (F-3).
//! * [`hints`]: raw-file detection and SDR file-name hints (`.cf32`, `_48000SPS`, `_14485kHz`).
//! * [`probe`]: content-based file detection, SA's "Use options" ([`DataOptions`]) and
//!   bounded strided reads for the Open file explorer preview.
//! * [`sigmf`]: SigMF recordings (`.sigmf-meta` + `.sigmf-data` pairs, `.sigmf` archives):
//!   metadata, decoding through the RAW reader, Save As SigMF (F-11).
//! * [`segment`]: segments of large files (U-7): [`Segment`] (frames `[start, start + len)`)
//!   read straight from their position by `WavFile` / `RawFile` / `sigmf::Recording`
//!   `read_segment_with_progress`, and the [`Extent`] of a file's sample data.
//! * [`writer`]: WAV/RAW writers used by Save As (E-1) and `sa-gen`.
//!
//! Source files are opened **read-only** through a memory map and never written (G-2).

pub mod auxi;
mod decode;
pub mod error;
pub mod hints;
pub mod probe;
pub mod raw;
pub mod sample;
pub mod segment;
pub mod sigmf;
mod source;
pub mod wav;
pub mod writer;

pub use auxi::AuxiInfo;
pub use error::{Error, Result};
pub use hints::{
    RawHints, guess_raw_format, has_raw_extension, has_riff_header, looks_raw, not_wav_hint,
    parse_raw_kind,
};
pub use probe::{
    ChannelPick, DataOptions, DataOverrides, FileProbe, GuessSource, ProbeKind, ReadPlan,
    StridedRead, forced_data_format, read_strided, wav_as_data,
};
pub use raw::{
    MAX_CHANNELS, RawFile, RawFormat, decode_raw, read_sidecar, read_sidecar_meta, sidecar_path,
    write_sidecar, write_sidecar_meta,
};
pub use sample::{Endianness, SampleType};
pub use segment::{DECODED_BUDGET_BYTES, Extent, LARGE_FILE_BYTES, Segment};
pub use wav::{ChannelSelection, Ds64, MAX_SA_META, WavFile, WavFormat};
pub use writer::{
    HZ_SCALE_INTEGER_MSG, WavSampleFormat, check_hz_scale_format, is_integer, meta_is_hz_scale,
    same_file, write_raw, write_wav, write_wav_file, write_wav_file_meta, write_wav_meta,
};
