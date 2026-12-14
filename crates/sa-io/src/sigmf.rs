//! SigMF recordings (F-11): reading `.sigmf-meta` + `.sigmf-data` pairs and `.sigmf` archives,
//! writing pairs (Save As).
//!
//! SigMF (<https://github.com/sigmf/SigMF>, spec v1.x) stores a recording as a JSON metadata
//! file (`global`, `captures`, `annotations`) next to a headerless binary data file. Every
//! SigMF datatype maps to a [`RawFormat`] (`c`/`r` → I/Q or real, `f32`/`i16`/`u8`… →
//! [`SampleType`], `_le`/`_be` → byte order, `core:num_channels` → interleaved channels), so
//! the samples are decoded by the same memory-mapped RAW reader as "Open As Data" (integers
//! scaled to ±1, unsigned types offset binary) and previewed by the same strided reader.
//!
//! * Opening the `.sigmf-meta` or the `.sigmf-data` of a pair opens the pair
//!   ([`is_sigmf`], [`Recording::open`]). A non-conforming dataset (`core:dataset`) is read
//!   from the named file next to the metadata.
//! * A `.sigmf` archive is a tar file of one or more recordings (`<dir>/<name>.sigmf-meta` +
//!   `<dir>/<name>.sigmf-data`). Its members are found with a minimal ustar / GNU / pax reader
//!   (headers only — the data is never copied: the archive itself is mapped and the
//!   recording's bytes are a region of it). The first recording opens by default; the others
//!   are listed ([`Recording::others`]).
//! * Malformed metadata (no `core:datatype`, an unknown datatype, no / invalid
//!   `core:sample_rate`, a data size that is not a whole number of samples…) fails with an
//!   [`Error::InvalidSigmf`] that says what is wrong.
//! * Extension keys (`vrt:rx_gain`, `tracker:doppler`…) are kept for the file info; Signals
//!   Analyzer's own document metadata is the `sa:meta` object of the `sa` extension
//!   namespace (declared in `core:extensions`, as the SigMF extension rules require).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use sa_core::{Samples, Signal};
use serde_json::{Map, Value, json};

use crate::decode::OutBuf;
use crate::error::{Error, Result};
use crate::raw::{MAX_CHANNELS, RawFile, RawFormat};
use crate::sample::{Endianness, SampleType};
use crate::segment::{Extent, Segment};

/// Extension of the metadata file of a pair.
pub const META_EXT: &str = "sigmf-meta";
/// Extension of the data file of a pair.
pub const DATA_EXT: &str = "sigmf-data";
/// Extension of an archive.
pub const ARCHIVE_EXT: &str = "sigmf";
/// `core:version` written by [`write_sigmf`].
pub const WRITE_VERSION: &str = "1.2.0";
/// Extension namespace of Signals Analyzer's document metadata (`sa:meta`).
pub const SA_NAMESPACE: &str = "sa";
/// Key of Signals Analyzer's document metadata in `global`.
pub const SA_META_KEY: &str = "sa:meta";
/// Largest metadata file read (annotations can be many, but not gigabytes).
pub const MAX_META_BYTES: u64 = 64 << 20;
/// Most tar members scanned in an archive.
const MAX_TAR_MEMBERS: usize = 100_000;

fn invalid(msg: impl Into<String>) -> Error {
    Error::InvalidSigmf(msg.into())
}

/// `e` with `prefix: ` in front of a SigMF message.
fn prefixed(e: Error, prefix: &str) -> Error {
    match e {
        Error::InvalidSigmf(m) => Error::InvalidSigmf(format!("{prefix}: {m}")),
        e => e,
    }
}

/// Lower-case extension of `path`.
fn ext(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// `true` if `path` is a SigMF recording: a `.sigmf-meta`, a `.sigmf` archive, or a
/// `.sigmf-data` whose `.sigmf-meta` exists next to it (a data file without metadata is
/// headerless data, opened with Use options).
pub fn is_sigmf(path: &Path) -> bool {
    match ext(path).as_str() {
        META_EXT | ARCHIVE_EXT => true,
        DATA_EXT => path.with_extension(META_EXT).is_file(),
        _ => false,
    }
}

/// `true` if the extension is a SigMF one (`.sigmf-meta`, `.sigmf-data`, `.sigmf`).
pub fn has_sigmf_extension(path: &Path) -> bool {
    matches!(ext(path).as_str(), META_EXT | DATA_EXT | ARCHIVE_EXT)
}

/// The files that make up the recording at `path`: both files of a pair (whichever was
/// given) and the data file named by `core:dataset` of a non-conforming dataset, else `path`
/// itself. Save As refuses to write over any of them (G-2). Reads the metadata file (at most
/// [`MAX_META_BYTES`]) when it exists.
pub fn companion_paths(path: &Path) -> Vec<PathBuf> {
    match ext(path).as_str() {
        META_EXT | DATA_EXT => {
            let meta = path.with_extension(META_EXT);
            let mut v = vec![meta.clone(), path.with_extension(DATA_EXT)];
            if let Some(d) = dataset_of(&meta) {
                v.push(meta.with_file_name(d));
            }
            v
        }
        _ => vec![path.to_path_buf()],
    }
}

/// `global.core:dataset` of the metadata file `meta`, if any (also when the rest of the
/// metadata is invalid).
fn dataset_of(meta: &Path) -> Option<String> {
    if std::fs::metadata(meta).ok()?.len() > MAX_META_BYTES {
        return None;
    }
    let v: Value = serde_json::from_str(&std::fs::read_to_string(meta).ok()?).ok()?;
    v.get("global")?
        .get("core:dataset")?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// A SigMF `core:datatype`: sample encoding, byte order and real / complex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Datatype {
    pub sample_type: SampleType,
    pub endianness: Endianness,
    /// `c…` (interleaved I/Q) rather than `r…`.
    pub complex: bool,
}

impl Datatype {
    /// Parse `cf32_le`, `ri16_be`, `cu8`… (all SigMF v1.x types: `f64`, `f32`, `i32`, `i16`,
    /// `i8`, `u32`, `u16`, `u8`, complex or real). Multi-byte types need `_le` / `_be`; 8-bit
    /// types have none (a suffix is tolerated).
    pub fn parse(s: &str) -> Result<Datatype> {
        let bad = |why: &str| invalid(format!("core:datatype '{s}': {why}"));
        let l = s.trim().to_ascii_lowercase();
        let (body, endian) = match l.rsplit_once('_') {
            Some((b, "le")) => (b, Some(Endianness::Little)),
            Some((b, "be")) => (b, Some(Endianness::Big)),
            Some(_) => return Err(bad("unknown byte order (expected _le or _be)")),
            None => (l.as_str(), None),
        };
        let complex = match body.as_bytes().first() {
            Some(b'c') => true,
            Some(b'r') => false,
            _ => return Err(bad("must start with 'c' (complex) or 'r' (real)")),
        };
        let sample_type = match &body[1..] {
            "f64" => SampleType::F64,
            "f32" => SampleType::F32,
            "i32" => SampleType::I32,
            "i16" => SampleType::I16,
            "i8" => SampleType::I8,
            "u32" => SampleType::U32,
            "u16" => SampleType::U16,
            "u8" => SampleType::U8,
            _ => {
                return Err(bad(
                    "unknown sample type (f64, f32, i32, i16, i8, u32, u16, u8)",
                ));
            }
        };
        let endianness = match (sample_type.bytes(), endian) {
            (1, e) => e.unwrap_or_default(),
            (_, Some(e)) => e,
            (_, None) => return Err(bad("no byte order (_le or _be)")),
        };
        Ok(Datatype {
            sample_type,
            endianness,
            complex,
        })
    }

    /// Canonical name, e.g. `cf32_le`, `ru8`.
    pub fn name(&self) -> String {
        let mut s = format!(
            "{}{}",
            if self.complex { 'c' } else { 'r' },
            self.sample_type.name()
        );
        if self.sample_type.bytes() > 1 {
            s.push_str(match self.endianness {
                Endianness::Little => "_le",
                Endianness::Big => "_be",
            });
        }
        s
    }

    /// Bytes of one sample of one channel (an I/Q pair for complex types).
    pub fn sample_bytes(&self) -> usize {
        self.sample_type.bytes() * if self.complex { 2 } else { 1 }
    }
}

impl std::fmt::Display for Datatype {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name())
    }
}

/// A `captures` segment.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Capture {
    /// `core:sample_start`: first sample of the segment.
    pub sample_start: u64,
    /// `core:global_index`.
    pub global_index: Option<u64>,
    /// `core:header_bytes` (non-conforming datasets).
    pub header_bytes: u64,
    /// `core:frequency`: centre frequency, Hz.
    pub frequency: Option<f64>,
    /// `core:datetime` (ISO 8601).
    pub datetime: Option<String>,
    /// Other keys (extensions), `key = value`.
    pub extra: Vec<(String, String)>,
}

/// An `annotations` entry.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Annotation {
    /// `core:sample_start`.
    pub sample_start: u64,
    /// `core:sample_count` (`None`: to the end of the recording).
    pub sample_count: Option<u64>,
    /// `core:freq_lower_edge`, Hz (RF, like `core:frequency`).
    pub freq_lower_edge: Option<f64>,
    /// `core:freq_upper_edge`, Hz.
    pub freq_upper_edge: Option<f64>,
    /// `core:label`.
    pub label: Option<String>,
    /// `core:comment`.
    pub comment: Option<String>,
}

/// Parsed SigMF metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct Meta {
    pub datatype: Datatype,
    /// `core:sample_rate`, Hz.
    pub sample_rate: f64,
    /// `core:version`.
    pub version: Option<String>,
    /// `core:num_channels` (default 1).
    pub num_channels: u16,
    /// `core:offset`: index of the first sample in the original stream.
    pub offset: Option<u64>,
    pub description: Option<String>,
    pub author: Option<String>,
    pub hw: Option<String>,
    pub recorder: Option<String>,
    pub license: Option<String>,
    /// `core:sha512` of the data file (not verified).
    pub sha512: Option<String>,
    /// `core:trailing_bytes`: bytes at the end of the data file that are not samples.
    pub trailing_bytes: u64,
    /// `core:dataset`: data file name of a non-conforming dataset.
    pub dataset: Option<String>,
    /// `core:metadata_only`: there is no data file.
    pub metadata_only: bool,
    /// `captures`, sorted by `core:sample_start`.
    pub captures: Vec<Capture>,
    /// `annotations`, sorted by `core:sample_start`.
    pub annotations: Vec<Annotation>,
    /// Non-core `global` keys (extension namespaces such as `vrt:`, `tracker:`), sorted by
    /// key; `sa:meta` is not among them.
    pub extensions: Vec<(String, String)>,
    /// Signals Analyzer document metadata (`sa:meta`), JSON text.
    pub sa_meta: Option<String>,
    /// Remarks about the file (missing `core:version`, unsupported features…).
    pub notes: Vec<String>,
}

/// Value as display text: strings without quotes, the rest as JSON.
fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

fn get_u64(o: &Map<String, Value>, key: &str) -> Result<Option<u64>> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_u64() {
            Some(x) => Ok(Some(x)),
            // `1000.0` written by some tools.
            None => match v.as_f64() {
                Some(f) if f >= 0.0 && f.fract() == 0.0 && f < 1.8e19 => Ok(Some(f as u64)),
                _ => Err(invalid(format!(
                    "{key} must be a non-negative integer, got {v}"
                ))),
            },
        },
    }
}

fn get_f64(o: &Map<String, Value>, key: &str) -> Result<Option<f64>> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|f| f.is_finite())
            .map(Some)
            .ok_or_else(|| invalid(format!("{key} must be a number, got {v}"))),
    }
}

fn get_str(o: &Map<String, Value>, key: &str) -> Option<String> {
    o.get(key).and_then(|v| match v {
        Value::Null => None,
        v => Some(value_text(v)),
    })
}

impl Meta {
    /// Parse the text of a `.sigmf-meta` file.
    pub fn parse(text: &str) -> Result<Meta> {
        let root: Value = serde_json::from_str(text)
            .map_err(|e| invalid(format!("metadata is not valid JSON: {e}")))?;
        let global = root
            .get("global")
            .and_then(Value::as_object)
            .ok_or_else(|| invalid("no \"global\" object in the metadata"))?;
        let datatype = match global.get("core:datatype") {
            Some(Value::String(s)) => Datatype::parse(s)?,
            Some(v) => return Err(invalid(format!("core:datatype must be a string, got {v}"))),
            None => return Err(invalid("core:datatype is missing")),
        };
        let sample_rate = get_f64(global, "core:sample_rate")?.ok_or_else(|| {
            invalid(
                "core:sample_rate is missing — open the .sigmf-data with Use options and enter \
                 the rate",
            )
        })?;
        if sample_rate <= 0.0 {
            return Err(invalid(format!(
                "core:sample_rate must be positive, got {sample_rate}"
            )));
        }
        let num_channels = get_u64(global, "core:num_channels")?.unwrap_or(1);
        if !(1..=u64::from(MAX_CHANNELS)).contains(&num_channels) {
            return Err(invalid(format!(
                "core:num_channels must be 1…{MAX_CHANNELS}, got {num_channels}"
            )));
        }
        let mut notes = Vec::new();
        let version = get_str(global, "core:version");
        match version.as_deref() {
            None => notes.push("core:version is missing".to_string()),
            Some(v) if !v.starts_with("1.") => {
                notes.push(format!("SigMF version {v}: only 1.x is known"))
            }
            _ => {}
        }
        let mut extensions = Vec::new();
        let mut sa_meta = None;
        for (k, v) in global {
            if k == SA_META_KEY {
                if v.is_object() {
                    sa_meta = Some(v.to_string());
                }
            } else if !k.starts_with("core:") {
                extensions.push((k.clone(), value_text(v)));
            }
        }
        extensions.sort_by(|a, b| a.0.cmp(&b.0));

        let mut captures = Vec::new();
        match root.get("captures") {
            None => notes.push("\"captures\" is missing".to_string()),
            Some(Value::Array(a)) => {
                for (i, c) in a.iter().enumerate() {
                    let o = c
                        .as_object()
                        .ok_or_else(|| invalid(format!("captures[{i}] is not an object")))?;
                    captures.push(Capture {
                        sample_start: get_u64(o, "core:sample_start")?.unwrap_or(0),
                        global_index: get_u64(o, "core:global_index")?,
                        header_bytes: get_u64(o, "core:header_bytes")?.unwrap_or(0),
                        frequency: get_f64(o, "core:frequency")?,
                        datetime: get_str(o, "core:datetime"),
                        extra: o
                            .iter()
                            .filter(|(k, _)| !k.starts_with("core:"))
                            .map(|(k, v)| (k.clone(), value_text(v)))
                            .collect(),
                    });
                }
            }
            Some(_) => return Err(invalid("\"captures\" must be an array")),
        }
        captures.sort_by_key(|c| c.sample_start);
        let mut annotations = Vec::new();
        match root.get("annotations") {
            None => {}
            Some(Value::Array(a)) => {
                for (i, c) in a.iter().enumerate() {
                    let o = c
                        .as_object()
                        .ok_or_else(|| invalid(format!("annotations[{i}] is not an object")))?;
                    annotations.push(Annotation {
                        sample_start: get_u64(o, "core:sample_start")?.unwrap_or(0),
                        sample_count: get_u64(o, "core:sample_count")?,
                        freq_lower_edge: get_f64(o, "core:freq_lower_edge")?,
                        freq_upper_edge: get_f64(o, "core:freq_upper_edge")?,
                        label: get_str(o, "core:label"),
                        comment: get_str(o, "core:comment"),
                    });
                }
            }
            Some(_) => return Err(invalid("\"annotations\" must be an array")),
        }
        annotations.sort_by_key(|a| a.sample_start);
        if captures.iter().skip(1).any(|c| c.header_bytes > 0) {
            notes.push(
                "core:header_bytes inside the data: the captures are read as separate \
                 segments; the explorer preview and Use options read the headers as samples"
                    .into(),
            );
        }
        Ok(Meta {
            datatype,
            sample_rate,
            version,
            num_channels: num_channels as u16,
            offset: get_u64(global, "core:offset")?,
            description: get_str(global, "core:description"),
            author: get_str(global, "core:author"),
            hw: get_str(global, "core:hw"),
            recorder: get_str(global, "core:recorder"),
            license: get_str(global, "core:license"),
            sha512: get_str(global, "core:sha512"),
            trailing_bytes: get_u64(global, "core:trailing_bytes")?.unwrap_or(0),
            dataset: get_str(global, "core:dataset"),
            metadata_only: global
                .get("core:metadata_only")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            captures,
            annotations,
            extensions,
            sa_meta,
            notes,
        })
    }

    /// Bytes of one frame (all channels).
    pub fn frame_bytes(&self) -> usize {
        self.datatype.sample_bytes() * usize::from(self.num_channels)
    }

    /// Centre frequency of the first capture (`captures[0].core:frequency`), Hz.
    pub fn centre_frequency(&self) -> Option<f64> {
        self.captures.first().and_then(|c| c.frequency)
    }
}

// ----------------------------------------------------------------------------------------------
// Minimal tar reader (ustar, GNU long names, pax `path` / `size`).

/// A regular file in a tar archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TarMember {
    /// Path inside the archive.
    pub name: String,
    /// Offset of the member's data in the archive, bytes.
    pub offset: u64,
    /// Size, bytes.
    pub size: u64,
}

/// NUL-terminated string field.
fn tar_str(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// Octal (or GNU base-256) number field.
fn tar_num(b: &[u8]) -> Option<u64> {
    if b.first().is_some_and(|&c| c & 0x80 != 0) {
        // Base-256: big-endian, first byte's high bit is the flag.
        let mut v: u64 = u64::from(b[0] & 0x7F);
        for &c in &b[1..] {
            v = v.checked_mul(256)?.checked_add(u64::from(c))?;
        }
        return Some(v);
    }
    let s = tar_str(b);
    let s = s.trim_matches(|c: char| c == ' ' || c == '\0');
    if s.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(s, 8).ok()
}

/// Records `"<len> key=value\n"` of a pax extended header.
fn pax_records(data: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        let Some(sp) = rest.iter().position(|&c| c == b' ') else {
            break;
        };
        let Some(len) = std::str::from_utf8(&rest[..sp])
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
        else {
            break;
        };
        if len <= sp + 1 || len > rest.len() {
            break;
        }
        let rec = &rest[sp + 1..len];
        let rec = rec.strip_suffix(b"\n").unwrap_or(rec);
        if let Some(eq) = rec.iter().position(|&c| c == b'=') {
            out.push((
                String::from_utf8_lossy(&rec[..eq]).into_owned(),
                String::from_utf8_lossy(&rec[eq + 1..]).into_owned(),
            ));
        }
        rest = &rest[len..];
    }
    out
}

/// List the regular files of the tar archive `r` (`len` bytes). Headers are checked
/// (checksum); a member that runs past the end of the archive is an error.
pub fn tar_members<R: Read + Seek>(r: &mut R, len: u64) -> Result<Vec<TarMember>> {
    let not_tar = |why: String| invalid(format!("not a valid SigMF archive (tar): {why}"));
    let mut out = Vec::new();
    let mut pos = 0u64;
    let mut long_name: Option<String> = None;
    let mut pax: Vec<(String, String)> = Vec::new();
    let mut hdr = [0u8; 512];
    loop {
        if pos + 512 > len {
            if out.is_empty() && pos == 0 {
                return Err(not_tar("shorter than one header".into()));
            }
            break; // Missing end-of-archive blocks: tolerated.
        }
        r.seek(SeekFrom::Start(pos))?;
        r.read_exact(&mut hdr)?;
        if hdr.iter().all(|&c| c == 0) {
            break;
        }
        let stored = tar_num(&hdr[148..156])
            .ok_or_else(|| not_tar(format!("bad header checksum field at byte {pos}")))?;
        let sum: u64 = hdr
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                if (148..156).contains(&i) {
                    32
                } else {
                    u64::from(c)
                }
            })
            .sum();
        if sum != stored {
            return Err(not_tar(format!("header checksum mismatch at byte {pos}")));
        }
        let mut size = tar_num(&hdr[124..136])
            .ok_or_else(|| not_tar(format!("bad size field at byte {pos}")))?;
        let flag = hdr[156];
        let data = pos + 512;
        // pax size overrides the header (> 8 GiB members).
        if matches!(flag, b'0' | 0 | b'7')
            && let Some(s) = pax
                .iter()
                .rev()
                .find(|(k, _)| k == "size")
                .and_then(|(_, v)| v.parse().ok())
        {
            size = s;
        }
        if data.checked_add(size).is_none_or(|e| e > len) {
            return Err(not_tar(format!(
                "member at byte {pos} ({size} bytes) runs past the end of the file"
            )));
        }
        match flag {
            b'L' | b'x' => {
                if size > 1 << 20 {
                    return Err(not_tar(format!("extended header of {size} bytes")));
                }
                let mut buf = vec![0u8; size as usize];
                r.seek(SeekFrom::Start(data))?;
                r.read_exact(&mut buf)?;
                if flag == b'L' {
                    long_name = Some(tar_str(&buf));
                } else {
                    pax = pax_records(&buf);
                }
            }
            b'0' | 0 | b'7' => {
                let mut name = tar_str(&hdr[0..100]);
                if &hdr[257..262] == b"ustar" {
                    let prefix = tar_str(&hdr[345..500]);
                    if !prefix.is_empty() {
                        name = format!("{prefix}/{name}");
                    }
                }
                if let Some(n) = long_name.take() {
                    name = n;
                }
                if let Some((_, p)) = pax.iter().rev().find(|(k, _)| k == "path") {
                    name = p.clone();
                }
                pax.clear();
                out.push(TarMember {
                    name,
                    offset: data,
                    size,
                });
                if out.len() > MAX_TAR_MEMBERS {
                    return Err(not_tar(format!("more than {MAX_TAR_MEMBERS} members")));
                }
            }
            _ => {
                // Directories, links, global pax headers…: skipped.
                long_name = None;
                if flag != b'g' {
                    pax.clear();
                }
            }
        }
        pos = data + size.div_ceil(512) * 512;
    }
    Ok(out)
}

/// A recording of an archive: its metadata and data members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntry {
    /// Recording name (file name of the members without extension).
    pub name: String,
    pub meta: TarMember,
    pub data: TarMember,
}

/// The recordings of a `.sigmf` archive (a metadata member with its data member), in archive
/// order.
pub fn archive_recordings(path: &Path) -> Result<Vec<ArchiveEntry>> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let members = tar_members(&mut f, len)?;
    // Data members by name (the first of duplicates, as in archive order).
    let mut data: std::collections::HashMap<&str, &TarMember> = std::collections::HashMap::new();
    for m in &members {
        if m.name.ends_with(&format!(".{DATA_EXT}")) {
            data.entry(m.name.as_str()).or_insert(m);
        }
    }
    let mut out = Vec::new();
    for m in &members {
        let Some(stem) = m.name.strip_suffix(&format!(".{META_EXT}")) else {
            continue;
        };
        let data_name = format!("{stem}.{DATA_EXT}");
        if let Some(d) = data.get(data_name.as_str()) {
            out.push(ArchiveEntry {
                name: stem.rsplit('/').next().unwrap_or(stem).to_string(),
                meta: m.clone(),
                data: (*d).clone(),
            });
        }
    }
    if out.is_empty() {
        return Err(invalid(format!(
            "{}: no recording (.sigmf-meta with its .sigmf-data) in the archive",
            path.display()
        )));
    }
    Ok(out)
}

// ----------------------------------------------------------------------------------------------
// Recordings.

/// An opened SigMF recording: metadata and where its samples are.
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    /// The file that was opened (a `.sigmf-meta`, `.sigmf-data` or `.sigmf`).
    pub path: PathBuf,
    /// Recording name (`<name>.sigmf-meta`).
    pub name: String,
    pub meta: Meta,
    /// File holding the samples: the `.sigmf-data`, or the archive.
    pub data_path: PathBuf,
    /// First byte of the samples in `data_path` (archive member offset + first capture's
    /// `core:header_bytes`).
    pub data_start: u64,
    /// Bytes of samples (`core:trailing_bytes` excluded).
    pub data_len: u64,
    /// Index of the recording in its archive (0 for a pair).
    pub index: usize,
    /// Names of all recordings of the archive (empty for a pair).
    pub archive_names: Vec<String>,
    /// Byte ranges `(start, len)` of the capture segments in `data_path` when later
    /// captures have `core:header_bytes` (the headers sit between the segments); empty when
    /// the samples are one contiguous range.
    pub segments: Vec<(u64, u64)>,
}

/// Read a metadata text of at most [`MAX_META_BYTES`] bytes.
fn read_meta_text(r: &mut impl Read, len: u64, what: &Path) -> Result<String> {
    if len > MAX_META_BYTES {
        return Err(invalid(format!(
            "{}: metadata of {len} bytes is too large (limit {MAX_META_BYTES})",
            what.display()
        )));
    }
    let mut buf = Vec::with_capacity(len as usize);
    r.take(len).read_to_end(&mut buf)?;
    String::from_utf8(buf)
        .map_err(|_| invalid(format!("{}: metadata is not UTF-8", what.display())))
}

impl Recording {
    /// Open the recording at `path` (either file of a pair, or an archive; `index` selects the
    /// recording of an archive and must be 0 for a pair). Reads the metadata only; the
    /// samples are decoded by [`Recording::read_signal_with_progress`] through a read-only map.
    pub fn open(path: &Path, index: usize) -> Result<Recording> {
        let e = ext(path);
        if e == ARCHIVE_EXT {
            return Self::open_archive(path, index);
        }
        if index > 0 {
            return Err(Error::InvalidParameter(format!(
                "recording {} does not exist: {} is not an archive",
                index + 1,
                path.display()
            )));
        }
        let meta_path = match e.as_str() {
            META_EXT => path.to_path_buf(),
            DATA_EXT => path.with_extension(META_EXT),
            _ => {
                return Err(invalid(format!(
                    "{}: not a SigMF file (.sigmf-meta, .sigmf-data or .sigmf)",
                    path.display()
                )));
            }
        };
        let mut f = File::open(&meta_path).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                invalid(format!("metadata file {} not found", meta_path.display()))
            } else {
                Error::Io(err)
            }
        })?;
        let len = f.metadata()?.len();
        let text = read_meta_text(&mut f, len, &meta_path)?;
        let meta = Meta::parse(&text).map_err(|e| prefixed(e, &meta_path.display().to_string()))?;
        if meta.metadata_only {
            return Err(invalid(format!(
                "{}: metadata only (core:metadata_only), the recording has no samples",
                meta_path.display()
            )));
        }
        let data_path = match &meta.dataset {
            Some(d) if !d.is_empty() => meta_path.with_file_name(d),
            _ => meta_path.with_extension(DATA_EXT),
        };
        let data_len = match std::fs::metadata(&data_path) {
            Ok(m) => m.len(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(invalid(format!(
                    "data file {} not found",
                    data_path.display()
                )));
            }
            Err(err) => return Err(err.into()),
        };
        let name = meta_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self::finish(path, name, meta, data_path, 0, data_len, 0, Vec::new())
    }

    fn open_archive(path: &Path, index: usize) -> Result<Recording> {
        let entries = archive_recordings(path)?;
        let names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
        let Some(entry) = entries.get(index) else {
            return Err(Error::InvalidParameter(format!(
                "recording {} does not exist: the archive has {}",
                index + 1,
                entries.len()
            )));
        };
        let mut f = File::open(path)?;
        f.seek(SeekFrom::Start(entry.meta.offset))?;
        let text = read_meta_text(&mut f, entry.meta.size, path)?;
        let meta = Meta::parse(&text)
            .map_err(|e| prefixed(e, &format!("{} ({})", path.display(), entry.meta.name)))?;
        Self::finish(
            path,
            entry.name.clone(),
            meta,
            path.to_path_buf(),
            entry.data.offset,
            entry.data.size,
            index,
            names,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        path: &Path,
        name: String,
        meta: Meta,
        data_path: PathBuf,
        start: u64,
        len: u64,
        index: usize,
        archive_names: Vec<String>,
    ) -> Result<Recording> {
        // Headers are not samples: the sample count and the size check leave all of them
        // out. The first is skipped by `data_start`; later ones split the data into segments.
        let header = meta.captures.first().map_or(0, |c| c.header_bytes);
        let headers = meta
            .captures
            .iter()
            .fold(0u64, |a, c| a.saturating_add(c.header_bytes));
        let skip = headers.saturating_add(meta.trailing_bytes);
        if skip > len {
            return Err(invalid(format!(
                "{}: data of {len} bytes is shorter than its header / trailing bytes ({skip})",
                data_path.display()
            )));
        }
        let data_len = len - skip;
        let fb = meta.frame_bytes() as u64;
        if !data_len.is_multiple_of(fb) {
            return Err(invalid(format!(
                "{}: data size {data_len} bytes is not a multiple of the sample size {fb} \
                 bytes ({}{}) — the data file is truncated or the datatype is wrong",
                data_path.display(),
                meta.datatype,
                if meta.num_channels > 1 {
                    format!(" × {} channels", meta.num_channels)
                } else {
                    String::new()
                }
            )));
        }
        let segments = if meta.captures.iter().skip(1).any(|c| c.header_bytes > 0) {
            capture_segments(&meta, start, data_len).map_err(|why| {
                invalid(format!(
                    "{}: captures do not fit the data ({why})",
                    data_path.display()
                ))
            })?
        } else {
            Vec::new()
        };
        Ok(Recording {
            path: path.to_path_buf(),
            name,
            meta,
            data_path,
            data_start: start + header,
            data_len,
            index,
            archive_names,
            segments,
        })
    }

    /// `true` if the recording comes from an archive.
    pub fn is_archive(&self) -> bool {
        !self.archive_names.is_empty()
    }

    /// Number of samples (frames) per channel.
    ///
    /// With capture headers inside the data ([`Recording::segments`]) only the frames of the
    /// captures count: frames before the first capture's `core:sample_start` are not read.
    pub fn frames(&self) -> u64 {
        let fb = self.meta.frame_bytes() as u64;
        if self.segments.is_empty() {
            self.data_len / fb
        } else {
            self.segments.iter().map(|&(_, l)| l / fb).sum()
        }
    }

    /// Duration in seconds.
    pub fn duration_secs(&self) -> f64 {
        self.frames() as f64 / self.meta.sample_rate
    }

    /// The [`RawFormat`] that reads channel `channel` (0-based) from [`Recording::data_path`].
    pub fn format(&self, channel: u16) -> RawFormat {
        RawFormat {
            sample_type: self.meta.datatype.sample_type,
            endianness: self.meta.datatype.endianness,
            interleaved_iq: self.meta.datatype.complex,
            sample_rate: self.meta.sample_rate,
            data_start: self.data_start,
            data_len: Some(self.data_len),
            channels: self.meta.num_channels,
            channel,
            prescale: 1.0,
        }
    }

    /// Short description of the format, e.g. `"SigMF ci16_le"`, `"SigMF cf32_le ch 2/4"`.
    pub fn short_description(&self, channel: u16) -> String {
        let mut s = format!("SigMF {}", self.meta.datatype);
        if self.meta.num_channels > 1 {
            s.push_str(&format!(" ch {}/{}", channel + 1, self.meta.num_channels));
        }
        s
    }

    /// Decode channel `channel` into a [`Signal`] (memory-mapped, block-wise progress;
    /// `Break` aborts with [`Error::Cancelled`]).
    pub fn read_signal_with_progress(
        &self,
        channel: u16,
        progress: &mut dyn FnMut(f32) -> ControlFlow<()>,
    ) -> Result<Signal> {
        self.read_segment_with_progress(channel, None, progress)
    }

    /// The sample data: frames, frame size (all channels) and rate (U-7).
    pub fn extent(&self) -> Extent {
        Extent {
            frames: self.frames(),
            frame_bytes: self.meta.frame_bytes() as u64,
            decoded_frame_bytes: if self.meta.datatype.complex { 8 } else { 4 },
            sample_rate: self.meta.sample_rate,
        }
    }

    /// Like [`Recording::read_signal_with_progress`], reading only the frames of `segment`
    /// (clamped to the recording; `None`: all) straight from their position in the data file
    /// (U-7). With capture headers inside the data, only the captures the segment touches are
    /// read.
    pub fn read_segment_with_progress(
        &self,
        channel: u16,
        segment: Option<Segment>,
        progress: &mut dyn FnMut(f32) -> ControlFlow<()>,
    ) -> Result<Signal> {
        if channel >= self.meta.num_channels {
            return Err(Error::ChannelOutOfRange {
                channel,
                channels: self.meta.num_channels,
            });
        }
        let seg = segment.map(|s| s.clamp(self.frames()));
        let mut sig = if self.segments.is_empty() {
            RawFile::open(&self.data_path, self.format(channel))?
                .read_segment_with_progress(seg, progress)?
        } else {
            self.read_segments(channel, seg, progress)?
        };
        sig.info.source = self.name.clone();
        sig.info.source_path = Some(self.path.clone());
        sig.info.source_format = Some(self.short_description(channel));
        Ok(sig)
    }

    /// Decode the capture segments (the parts of them inside `seg`, all with `None`) one by
    /// one and concatenate them (headers between them skipped).
    fn read_segments(
        &self,
        channel: u16,
        seg: Option<Segment>,
        progress: &mut dyn FnMut(f32) -> ControlFlow<()>,
    ) -> Result<Signal> {
        let fb = self.meta.frame_bytes() as u64;
        let want = seg.unwrap_or(Segment::new(0, self.frames()));
        // (byte start, byte len, frames of it to read) of every capture touched.
        let mut reads = Vec::with_capacity(self.segments.len());
        let mut f0 = 0u64;
        for &(s, l) in &self.segments {
            let f1 = f0 + l / fb;
            let (a, b) = (want.start.max(f0), want.end().min(f1));
            if a < b {
                reads.push((s, l, Segment::new(a - f0, b - a)));
            }
            f0 = f1;
        }
        // One allocation for the result, each capture decoded into its place (no copies).
        let n: usize = reads.iter().map(|r| r.2.len as usize).sum();
        let samples = if self.meta.datatype.complex {
            let mut a: std::sync::Arc<[sa_core::Complex32]> =
                std::iter::repeat_n(sa_core::Complex32::default(), n).collect();
            let v = std::sync::Arc::get_mut(&mut a).expect("new Arc is unique");
            self.fill_parts(channel, &reads, OutBuf::Complex(v), progress)?;
            Samples::Complex(a)
        } else {
            let mut a: std::sync::Arc<[f32]> = std::iter::repeat_n(0f32, n).collect();
            let v = std::sync::Arc::get_mut(&mut a).expect("new Arc is unique");
            self.fill_parts(channel, &reads, OutBuf::Real(v), progress)?;
            Samples::Real(a)
        };
        Ok(Signal::new(
            samples,
            self.meta.sample_rate,
            self.name.clone(),
        ))
    }

    /// Decode the parts `reads` (capture byte start, byte length, frames of it) one after the
    /// other into `out`.
    fn fill_parts(
        &self,
        channel: u16,
        reads: &[(u64, u64, Segment)],
        mut out: OutBuf<'_>,
        progress: &mut dyn FnMut(f32) -> ControlFlow<()>,
    ) -> Result<()> {
        let total = reads.iter().map(|r| r.2.len).sum::<u64>().max(1) as f32;
        let mut done = 0usize;
        for &(s, l, part) in reads {
            let fmt = RawFormat {
                data_start: s,
                data_len: Some(l),
                ..self.format(channel)
            };
            fmt.validate()?;
            let raw = RawFile::open(&self.data_path, fmt)?;
            let bytes = raw.segment_bytes(part);
            let k = part.len as usize;
            let base = done as f32 / total;
            let w = k as f32 / total;
            let sub = match &mut out {
                OutBuf::Real(v) => OutBuf::Real(&mut v[done..done + k]),
                OutBuf::Complex(v) => OutBuf::Complex(&mut v[done..done + k]),
            };
            crate::decode::decode_into(bytes, &fmt, sub, &mut |f| progress(base + w * f))?;
            done += k;
        }
        if reads.is_empty() && progress(1.0).is_break() {
            return Err(Error::Cancelled);
        }
        Ok(())
    }

    /// [`Recording::read_signal_with_progress`] without progress.
    pub fn read_signal(&self, channel: u16) -> Result<Signal> {
        self.read_signal_with_progress(channel, &mut |_| ControlFlow::Continue(()))
    }

    /// The file info: datatype, rate, centre frequency, date, description… and the
    /// annotations (at most `max_list` of the captures and of the annotations are listed).
    pub fn info_lines(&self, max_list: usize) -> Vec<(String, String)> {
        let m = &self.meta;
        let mut v: Vec<(String, String)> = Vec::new();
        let mut push = |k: &str, s: String| v.push((k.to_string(), s));
        if self.is_archive() {
            push(
                "Recording",
                format!(
                    "{} ({} of {} in the archive)",
                    self.name,
                    self.index + 1,
                    self.archive_names.len()
                ),
            );
            if self.archive_names.len() > 1 {
                let others: Vec<&str> = self
                    .archive_names
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != self.index)
                    .map(|(_, n)| n.as_str())
                    .collect();
                push("Other recordings", others.join(", "));
            }
        }
        push("Datatype", datatype_text(&m.datatype));
        push("Sample rate", format!("{} Hz", num(m.sample_rate)));
        if m.num_channels > 1 {
            push("Channels", m.num_channels.to_string());
        }
        push("Samples", self.frames().to_string());
        if let Some(f) = m.centre_frequency() {
            push("Centre frequency", hz_text(f));
        }
        if let Some(d) = m.captures.first().and_then(|c| c.datetime.clone()) {
            push("Date/time", d);
        }
        for (k, s) in [
            ("Description", &m.description),
            ("Author", &m.author),
            ("Hardware", &m.hw),
            ("Recorder", &m.recorder),
            ("License", &m.license),
        ] {
            if let Some(s) = s {
                push(k, s.clone());
            }
        }
        if let Some(o) = m.offset {
            push("Offset (core:offset)", o.to_string());
        }
        if let Some(g) = m.captures.first().and_then(|c| c.global_index) {
            push("Global index", g.to_string());
        }
        push(
            "SigMF version",
            m.version.clone().unwrap_or_else(|| "?".into()),
        );
        if m.captures.len() > 1 {
            push("Captures", m.captures.len().to_string());
            for (i, c) in m.captures.iter().enumerate().take(max_list) {
                let mut s = format!(
                    "from {:.6} s (sample {})",
                    c.sample_start as f64 / m.sample_rate,
                    c.sample_start
                );
                if let Some(f) = c.frequency {
                    s.push_str(&format!(", {}", hz_text(f)));
                }
                if let Some(d) = &c.datetime {
                    s.push_str(&format!(", {d}"));
                }
                push(&format!("Capture {}", i + 1), s);
            }
        }
        push("Annotations", m.annotations.len().to_string());
        for (i, a) in m.annotations.iter().enumerate().take(max_list) {
            push(&format!("Annotation {}", i + 1), self.annotation_text(a));
        }
        if m.annotations.len() > max_list {
            push("", format!("… {} more", m.annotations.len() - max_list));
        }
        for n in &m.notes {
            push("Note", n.clone());
        }
        v
    }

    /// One annotation: time span, frequency band (relative to the centre when known),
    /// label and comment.
    pub fn annotation_text(&self, a: &Annotation) -> String {
        let sr = self.meta.sample_rate;
        let t0 = a.sample_start as f64 / sr;
        let mut s = match a.sample_count {
            Some(n) => format!(
                "{t0:.6} … {:.6} s",
                a.sample_start.saturating_add(n) as f64 / sr
            ),
            None => format!("from {t0:.6} s"),
        };
        if let (Some(lo), Some(hi)) = (a.freq_lower_edge, a.freq_upper_edge) {
            match self.meta.centre_frequency() {
                Some(c) => s.push_str(&format!(
                    ", {} … {} Hz from the centre (width {} Hz)",
                    num(lo - c),
                    num(hi - c),
                    num((hi - lo).abs())
                )),
                None => s.push_str(&format!(", {} … {} Hz", num(lo), num(hi))),
            }
        }
        if let Some(l) = &a.label {
            s.push_str(&format!(", \"{l}\""));
        }
        if let Some(c) = &a.comment {
            s.push_str(&format!(" — {c}"));
        }
        s
    }

    /// RF centre frequency that applies to the annotation starting at sample `sample`: the
    /// capture segment that covers it (the last capture starting at or before it; before the
    /// first capture, the first one). A capture without `core:frequency` carries the
    /// previous capture's forward (the first capture with one, when none precedes).
    pub fn centre_at(&self, sample: u64) -> Option<f64> {
        let caps = &self.meta.captures;
        let k = caps
            .partition_point(|c| c.sample_start <= sample)
            .saturating_sub(1);
        caps.get(..=k.min(caps.len().saturating_sub(1)))
            .and_then(|s| s.iter().rev().find_map(|c| c.frequency))
            .or_else(|| caps.iter().find_map(|c| c.frequency))
    }

    /// The annotations as drawn on the document's axes (F-11): seconds from the start of the
    /// document and baseband Hz relative to the centre ([`sa_core::AnnotationSet`]).
    ///
    /// * `window`: the frames of the recording the document holds (`None`: all). Time 0 is
    ///   the window's start; spans are clipped to it and annotations wholly outside are
    ///   dropped (counted in [`sa_core::AnnotationSet::dropped`]).
    /// * A missing `core:sample_count` runs to the end of the data; a count past the end is
    ///   clipped; start and count are sample indices of the SigMF stream (when capture
    ///   headers split the data, the first capture's `core:sample_start` is time 0).
    /// * Frequency edges are absolute RF Hz; the centre is the capture that covers the
    ///   annotation's start ([`Recording::centre_at`]). Without any `core:frequency` the
    ///   edges are taken as baseband Hz (a note says so). Edges the wrong way round are
    ///   swapped. A missing edge leaves the band open on that side (both missing: the whole
    ///   band).
    /// * Real (`r…`) data: the same rule (edges relative to the capture's centre); the
    ///   document's axis is 0 … sample rate / 2, so only the part of the band above 0 is
    ///   visible. With a centre of 0 (a real baseband recording) the edges are used as given.
    ///   A note is added when a real recording has a non-zero centre.
    /// * Labels get palette colours by first appearance (`label`, else `comment`).
    pub fn annotation_set(&self, window: Option<Segment>) -> sa_core::AnnotationSet {
        use sa_core::{Annotation as Placed, PALETTE_LEN};
        let sr = self.meta.sample_rate;
        let total = self.frames();
        let origin = if self.segments.is_empty() {
            0
        } else {
            self.meta.captures.first().map_or(0, |c| c.sample_start)
        };
        let win = window.map_or(Segment::new(0, total), |w| w.clamp(total));
        let (w0, w1) = (
            origin.saturating_add(win.start),
            origin.saturating_add(win.end()),
        );
        let end_of_data = origin.saturating_add(total);
        let sec = |from: u64, to: u64| to.saturating_sub(from) as f64 / sr;
        let mut items = Vec::new();
        let mut dropped = 0;
        let mut notes = Vec::new();
        let (mut swapped, mut no_centre) = (0usize, 0usize);
        let mut palette: Vec<&str> = Vec::new();
        for (i, a) in self.meta.annotations.iter().enumerate() {
            let s = a.sample_start;
            let e = match a.sample_count {
                Some(n) => s.saturating_add(n),
                None => end_of_data,
            };
            let inside = if s == e {
                s >= w0 && s <= w1
            } else {
                s < w1 && e > w0
            };
            if !inside {
                dropped += 1;
                continue;
            }
            let (c0, c1) = (s.clamp(w0, w1), e.clamp(w0, w1));
            let centre = self.centre_at(s);
            let rel = |f: f64| f - centre.unwrap_or(0.0);
            let (mut f_lo, mut f_hi) = (a.freq_lower_edge.map(rel), a.freq_upper_edge.map(rel));
            let mut sw = false;
            if let (Some(l), Some(h)) = (f_lo, f_hi)
                && l > h
            {
                (f_lo, f_hi) = (Some(h), Some(l));
                sw = true;
                swapped += 1;
            }
            if centre.is_none() && (f_lo.is_some() || f_hi.is_some()) {
                no_centre += 1;
            }
            let key = a
                .label
                .as_deref()
                .filter(|l| !l.is_empty())
                .or(a.comment.as_deref())
                .unwrap_or("");
            let colour = match palette.iter().position(|k| *k == key) {
                Some(p) => p,
                None => {
                    palette.push(key);
                    palette.len() - 1
                }
            } % PALETTE_LEN;
            items.push(Placed {
                number: i + 1,
                t0: sec(w0, c0),
                t1: sec(w0, c1),
                f_lo,
                f_hi,
                centre,
                label: a.label.clone(),
                comment: a.comment.clone(),
                colour: colour as u8,
                swapped: sw,
            });
        }
        if swapped > 0 {
            notes.push(format!(
                "{swapped} annotation(s) had core:freq_lower_edge above core:freq_upper_edge: swapped"
            ));
        }
        let real_off_centre = !self.meta.datatype.complex
            && items.iter().any(|a| {
                a.centre.is_some_and(|c| c != 0.0) && (a.f_lo.is_some() || a.f_hi.is_some())
            });
        if real_off_centre {
            notes.push(
                "real (r…) recording with a centre frequency: annotation edges are Hz from the \
                 centre, as for I/Q, and drawn on the 0 … sample rate / 2 axis (a band below \
                 the centre is clipped)"
                    .to_string(),
            );
        }
        if no_centre > 0 {
            notes.push(format!(
                "{no_centre} annotation(s) have frequency edges but the recording has no \
                 core:frequency: the edges are taken as Hz from the centre"
            ));
        }
        sa_core::AnnotationSet::new(items, dropped, notes)
    }

    /// Extension keys (namespaced, e.g. `tracker:doppler`) of `global` and of the first
    /// capture (`captures[0] vrt:frac_frequency`), for the Metadata section of the file info.
    pub fn extension_lines(&self) -> Vec<(String, String)> {
        let mut v = self.meta.extensions.clone();
        if let Some(c) = self.meta.captures.first() {
            for (k, s) in &c.extra {
                v.push((format!("captures[0] {k}"), s.clone()));
            }
        }
        v
    }
}

/// Byte ranges of the capture segments: capture `i` starts after the headers of captures
/// `0..=i` at its `core:sample_start` and runs to the next capture's start (the last one to
/// the end of the `data_len` sample bytes).
fn capture_segments(
    meta: &Meta,
    start: u64,
    data_len: u64,
) -> std::result::Result<Vec<(u64, u64)>, String> {
    let fb = meta.frame_bytes() as u64;
    let frames = data_len / fb;
    let mut out = Vec::with_capacity(meta.captures.len());
    let mut headers = 0u64;
    for (i, c) in meta.captures.iter().enumerate() {
        headers = headers.saturating_add(c.header_bytes);
        let end = meta.captures.get(i + 1).map_or(frames, |n| n.sample_start);
        if c.sample_start > end || end > frames {
            return Err(format!(
                "capture {} covers samples {}…{end} of {frames}",
                i + 1,
                c.sample_start
            ));
        }
        let s = start
            .saturating_add(headers)
            .saturating_add(c.sample_start.saturating_mul(fb));
        out.push((s, (end - c.sample_start) * fb));
    }
    Ok(out)
}

/// `ci16_le (complex int16, little-endian)`.
pub fn datatype_text(d: &Datatype) -> String {
    let kind = match d.sample_type {
        SampleType::F32 | SampleType::F64 => format!("float{}", d.sample_type.bytes() * 8),
        SampleType::U8 | SampleType::U16 | SampleType::U32 => {
            format!("uint{}", d.sample_type.bytes() * 8)
        }
        t => format!("int{}", t.bytes() * 8),
    };
    let mut s = format!("{d} ({} {kind}", if d.complex { "complex" } else { "real" });
    if d.sample_type.bytes() > 1 {
        s.push_str(match d.endianness {
            Endianness::Little => ", little-endian",
            Endianness::Big => ", big-endian",
        });
    }
    s.push(')');
    s
}

/// Compact number: integers without decimals, else up to 6 decimals.
fn num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.0}")
    } else {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// `8428.19 MHz (8428190000 Hz)`, `14.07 kHz (14070 Hz)`, `500 Hz`.
pub fn hz_text(f: f64) -> String {
    let (div, unit) = if f.abs() >= 1e6 {
        (1e6, "MHz")
    } else if f.abs() >= 1e3 {
        (1e3, "kHz")
    } else {
        return format!("{} Hz", num(f));
    };
    format!("{} {unit} ({} Hz)", num(f / div), num(f))
}

// ----------------------------------------------------------------------------------------------
// Writing.

/// What [`write_sigmf`] puts in the metadata besides the format.
#[derive(Debug, Clone, Copy, Default)]
pub struct WriteOptions<'a> {
    /// `captures[0].core:frequency`, Hz.
    pub frequency: Option<f64>,
    /// `captures[0].core:datetime` (ISO 8601).
    pub datetime: Option<&'a str>,
    /// `core:description`.
    pub description: Option<&'a str>,
    /// Signals Analyzer document metadata (JSON object text) stored as `sa:meta`.
    pub sa_meta: Option<&'a str>,
}

/// The metadata and data paths written for `path`: a SigMF extension is replaced
/// (`x.sigmf-meta`, `x.sigmf-data`, `x.sigmf` → `x`), any other name gets the extensions
/// appended (`rec_2.00Msps` → `rec_2.00Msps.sigmf-meta`).
pub fn output_paths(path: &Path) -> (PathBuf, PathBuf) {
    let base = if has_sigmf_extension(path) {
        path.with_extension("")
    } else {
        path.to_path_buf()
    };
    let with = |e: &str| {
        let mut n = base.file_name().unwrap_or_default().to_os_string();
        n.push(".");
        n.push(e);
        base.with_file_name(n)
    };
    (with(META_EXT), with(DATA_EXT))
}

/// The metadata JSON text for `samples` written as `cf32_le` / `rf32_le`.
pub fn meta_json(complex: bool, sample_rate: f64, opts: &WriteOptions<'_>) -> String {
    let mut global = Map::new();
    global.insert(
        "core:datatype".into(),
        json!(if complex { "cf32_le" } else { "rf32_le" }),
    );
    global.insert("core:sample_rate".into(), json!(sample_rate));
    global.insert("core:version".into(), json!(WRITE_VERSION));
    global.insert("core:num_channels".into(), json!(1));
    global.insert("core:recorder".into(), json!("Signals Analyzer"));
    if let Some(d) = opts.description {
        global.insert("core:description".into(), json!(d));
    }
    let sa = opts
        .sa_meta
        .filter(|m| m.len() <= crate::wav::MAX_SA_META)
        .and_then(|m| serde_json::from_str::<Value>(m).ok())
        .filter(Value::is_object);
    if let Some(sa) = sa {
        global.insert(
            "core:extensions".into(),
            json!([{"name": SA_NAMESPACE, "version": "1.0.0", "optional": true}]),
        );
        global.insert(SA_META_KEY.into(), sa);
    }
    let mut cap = Map::new();
    cap.insert("core:sample_start".into(), json!(0));
    if let Some(f) = opts.frequency.filter(|f| f.is_finite()) {
        cap.insert("core:frequency".into(), json!(f));
    }
    if let Some(d) = opts.datetime {
        cap.insert("core:datetime".into(), json!(d));
    }
    let root = json!({
        "global": Value::Object(global),
        "captures": [Value::Object(cap)],
        "annotations": [],
    });
    let mut s = serde_json::to_string_pretty(&root).unwrap_or_default();
    s.push('\n');
    s
}

/// Save As SigMF (E-1): write `<base>.sigmf-data` (`cf32_le` for I/Q, `rf32_le` for real) and
/// `<base>.sigmf-meta` (see [`output_paths`]). Returns the metadata path.
pub fn write_sigmf(
    path: &Path,
    samples: &Samples,
    sample_rate: f64,
    opts: &WriteOptions<'_>,
) -> Result<PathBuf> {
    if !(sample_rate.is_finite() && sample_rate > 0.0) {
        return Err(Error::InvalidParameter(format!(
            "sample rate must be a positive number, got {sample_rate}"
        )));
    }
    let (meta_path, data_path) = output_paths(path);
    let mut w = std::io::BufWriter::new(File::create(&data_path)?);
    crate::writer::write_raw(&mut w, samples, SampleType::F32, Endianness::Little)?;
    w.flush()?;
    drop(w);
    let complex = matches!(samples, Samples::Complex(_));
    std::fs::write(&meta_path, meta_json(complex, sample_rate, opts))?;
    Ok(meta_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sa_core::Complex32;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sa-io-sigmf-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn meta_text(datatype: &str, extra: &str) -> String {
        format!(
            r#"{{"global": {{"core:datatype": "{datatype}", "core:sample_rate": 48000,
                "core:version": "1.0.0"{extra}}},
               "captures": [{{"core:sample_start": 0, "core:frequency": 14070000}}],
               "annotations": []}}"#
        )
    }

    #[test]
    fn every_datatype_parses() {
        let types = ["f64", "f32", "i32", "i16", "i8", "u32", "u16", "u8"];
        for c in ["c", "r"] {
            for t in types {
                for e in ["_le", "_be"] {
                    let name = format!("{c}{t}{e}");
                    let d = Datatype::parse(&name).unwrap();
                    assert_eq!(d.complex, c == "c");
                    assert_eq!(d.sample_type.name(), t);
                    if d.sample_type.bytes() > 1 {
                        assert_eq!(d.name(), name);
                        assert_eq!(
                            d.endianness,
                            if e == "_le" {
                                Endianness::Little
                            } else {
                                Endianness::Big
                            }
                        );
                    }
                }
            }
            for t in ["i8", "u8"] {
                let d = Datatype::parse(&format!("{c}{t}")).unwrap();
                assert_eq!(d.name(), format!("{c}{t}"));
            }
        }
        for bad in ["cf32", "xf32_le", "ci24_le", "cf32_me", "", "c", "rf16_le"] {
            let e = Datatype::parse(bad).unwrap_err();
            assert!(e.to_string().contains("core:datatype"), "{bad}: {e}");
        }
    }

    #[test]
    fn meta_fields() {
        let m = Meta::parse(&meta_text(
            "ci16_le",
            r#", "core:description": "d", "core:author": "a", "core:hw": "h",
               "core:num_channels": 2, "core:offset": 5, "vrt:rx_gain": 60,
               "tracker:object_name": "x", "sa:meta": {"op": {"name": "copy", "params": {}}}"#,
        ))
        .unwrap();
        assert_eq!(m.datatype.name(), "ci16_le");
        assert_eq!(m.sample_rate, 48000.0);
        assert_eq!(m.num_channels, 2);
        assert_eq!(m.offset, Some(5));
        assert_eq!(m.centre_frequency(), Some(14_070_000.0));
        assert_eq!(m.description.as_deref(), Some("d"));
        assert_eq!(m.frame_bytes(), 8);
        assert_eq!(
            m.extensions,
            vec![
                ("tracker:object_name".to_string(), "x".to_string()),
                ("vrt:rx_gain".to_string(), "60".to_string()),
            ]
        );
        assert!(m.sa_meta.as_deref().unwrap().contains("copy"));
        assert!(m.notes.is_empty());
    }

    #[test]
    fn malformed_meta_fails_cleanly() {
        let cases = [
            ("{", "not valid JSON"),
            (r#"{"captures": []}"#, "global"),
            (
                r#"{"global": {"core:sample_rate": 1}}"#,
                "core:datatype is missing",
            ),
            (
                r#"{"global": {"core:datatype": "cf16_le", "core:sample_rate": 1}}"#,
                "unknown sample type",
            ),
            (
                r#"{"global": {"core:datatype": "cf32_le"}}"#,
                "core:sample_rate",
            ),
            (
                r#"{"global": {"core:datatype": "cf32_le", "core:sample_rate": -5}}"#,
                "positive",
            ),
            (
                r#"{"global": {"core:datatype": "cf32_le", "core:sample_rate": "x"}}"#,
                "must be a number",
            ),
            (
                r#"{"global": {"core:datatype": "cf32_le", "core:sample_rate": 1,
                    "core:num_channels": 0}}"#,
                "num_channels",
            ),
            (
                r#"{"global": {"core:datatype": "cf32_le", "core:sample_rate": 1},
                    "captures": {}}"#,
                "captures",
            ),
            (
                r#"{"global": {"core:datatype": "cf32_le", "core:sample_rate": 1},
                    "captures": [{"core:sample_start": -1}]}"#,
                "core:sample_start",
            ),
        ];
        for (text, want) in cases {
            let e = Meta::parse(text).unwrap_err().to_string();
            assert!(e.contains(want), "{text}: {e}");
            assert!(e.starts_with("invalid SigMF"), "{e}");
        }
        // Missing optional sections: notes, not errors.
        let m = Meta::parse(r#"{"global": {"core:datatype": "ru8", "core:sample_rate": 8000}}"#)
            .unwrap();
        assert!(m.captures.is_empty() && m.annotations.is_empty());
        assert_eq!(m.notes.len(), 2, "{:?}", m.notes);
    }

    /// Encode `v` as `t` / `e` (the same quantization as the RAW writer).
    fn enc(t: SampleType, e: Endianness, v: &[f32]) -> Vec<u8> {
        let mut b = Vec::new();
        for &x in v {
            t.encode(x, e, &mut b);
        }
        b
    }

    #[test]
    fn every_datatype_decodes() {
        let d = tmp("types");
        let vals = [0.5f32, -0.25, 0.75, -1.0, 0.0, 0.125];
        for c in [true, false] {
            for t in SampleType::ALL {
                if t == SampleType::I24 {
                    continue; // not a SigMF type
                }
                for e in [Endianness::Little, Endianness::Big] {
                    let dt = Datatype {
                        sample_type: t,
                        endianness: e,
                        complex: c,
                    };
                    let p = d.join(format!("x_{}.sigmf-meta", dt.name()));
                    std::fs::write(&p, meta_text(&dt.name(), "")).unwrap();
                    std::fs::write(p.with_extension(DATA_EXT), enc(t, e, &vals)).unwrap();
                    let r = Recording::open(&p, 0).unwrap();
                    let s = r.read_signal(0).unwrap();
                    let tol = if t.bytes() == 1 { 1.0 / 127.0 } else { 1e-4 };
                    let got: Vec<f32> = match &s.samples {
                        Samples::Complex(v) => {
                            assert!(c);
                            v.iter().flat_map(|z| [z.re, z.im]).collect()
                        }
                        Samples::Real(v) => {
                            assert!(!c);
                            v.to_vec()
                        }
                    };
                    assert_eq!(got.len(), vals.len(), "{dt}");
                    for (g, w) in got.iter().zip(vals) {
                        assert!((g - w).abs() <= tol, "{dt}: {g} vs {w}");
                    }
                }
            }
        }
        // Explicit known bytes: unsigned offset binary and big-endian scaling.
        let p = d.join("u.sigmf-meta");
        std::fs::write(&p, meta_text("cu16_be", "")).unwrap();
        std::fs::write(p.with_extension(DATA_EXT), [0x80, 0x00, 0xC0, 0x00]).unwrap();
        let s = Recording::open(&p, 0).unwrap().read_signal(0).unwrap();
        assert_eq!(s.samples.as_complex().unwrap(), &[Complex32::new(0.0, 0.5)]);
        let p = d.join("i.sigmf-meta");
        std::fs::write(&p, meta_text("ri32_le", "")).unwrap();
        std::fs::write(p.with_extension(DATA_EXT), [0, 0, 0, 0x40]).unwrap();
        let s = Recording::open(&p, 0).unwrap().read_signal(0).unwrap();
        assert_eq!(s.samples.as_real().unwrap(), &[0.5]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn data_file_finds_its_meta_and_info() {
        let d = tmp("pair");
        let p = d.join("rec_2.00Msps.sigmf-meta");
        std::fs::write(
            &p,
            meta_text("ci8", r#", "core:description": "Test", "vrt:rx_gain": 60"#),
        )
        .unwrap();
        let data = d.join("rec_2.00Msps.sigmf-data");
        std::fs::write(&data, [64u8, 192, 0, 64]).unwrap();
        assert!(is_sigmf(&p) && is_sigmf(&data));
        let r = Recording::open(&data, 0).unwrap();
        assert_eq!(r.name, "rec_2.00Msps");
        assert_eq!(r.data_path, data);
        assert_eq!(r.frames(), 2);
        let s = r.read_signal(0).unwrap();
        assert_eq!(s.info.source, "rec_2.00Msps");
        assert_eq!(s.info.source_format.as_deref(), Some("SigMF ci8"));
        assert_eq!(s.info.sample_rate, 48000.0);
        let info = r.info_lines(10);
        let get = |k: &str| info.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
        assert_eq!(
            get("Centre frequency").as_deref(),
            Some("14.07 MHz (14070000 Hz)")
        );
        assert_eq!(get("Description").as_deref(), Some("Test"));
        assert_eq!(get("Annotations").as_deref(), Some("0"));
        assert_eq!(get("SigMF version").as_deref(), Some("1.0.0"));
        assert_eq!(
            r.extension_lines(),
            vec![("vrt:rx_gain".to_string(), "60".to_string())]
        );
        // A data file without metadata is not SigMF; missing data is an error.
        let lone = d.join("lone.sigmf-data");
        std::fs::write(&lone, [0u8; 4]).unwrap();
        assert!(!is_sigmf(&lone));
        let m = d.join("nodata.sigmf-meta");
        std::fs::write(&m, meta_text("cf32_le", "")).unwrap();
        let e = Recording::open(&m, 0).unwrap_err().to_string();
        assert!(e.contains("data file") && e.contains("not found"), "{e}");
        assert!(
            Recording::open(&lone, 0)
                .unwrap_err()
                .to_string()
                .contains("not found")
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn data_size_not_a_multiple_of_the_sample_size() {
        let d = tmp("size");
        let p = d.join("x.sigmf-meta");
        std::fs::write(&p, meta_text("cf32_le", "")).unwrap();
        std::fs::write(p.with_extension(DATA_EXT), [0u8; 12]).unwrap();
        let e = Recording::open(&p, 0).unwrap_err().to_string();
        assert!(e.contains("not a multiple of the sample size 8"), "{e}");
        // trailing_bytes makes it valid.
        std::fs::write(&p, meta_text("cf32_le", r#", "core:trailing_bytes": 4"#)).unwrap();
        let r = Recording::open(&p, 0).unwrap();
        assert_eq!(r.frames(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Headers of all captures are left out of the sample count and the size check; only
    /// the first is skipped in the stream (the note says so).
    #[test]
    fn header_bytes_of_all_captures() {
        let d = tmp("hdr");
        let p = d.join("h.sigmf-meta");
        std::fs::write(
            &p,
            r#"{"global": {"core:datatype": "ri16_le", "core:sample_rate": 8000},
               "captures": [{"core:sample_start": 0, "core:header_bytes": 3},
                            {"core:sample_start": 2, "core:header_bytes": 5}]}"#,
        )
        .unwrap();
        // 3 header bytes, 2 samples, 5 header bytes, 2 samples.
        let mut b = vec![9u8; 3];
        b.extend(enc(SampleType::I16, Endianness::Little, &[0.5, -0.5]));
        b.extend([9u8; 5]);
        b.extend(enc(SampleType::I16, Endianness::Little, &[0.25, -0.25]));
        std::fs::write(p.with_extension(DATA_EXT), &b).unwrap();
        let r = Recording::open(&p, 0).unwrap();
        assert_eq!(r.frames(), 4);
        assert_eq!(r.data_start, 3);
        assert!(r.meta.notes.iter().any(|n| n.contains("header_bytes")));
        assert_eq!(r.segments, vec![(3, 4), (12, 4)]);
        let s = r.read_signal(0).unwrap();
        assert_eq!(s.samples.as_real().unwrap(), &[0.5, -0.5, 0.25, -0.25]);
        assert_eq!(s.info.len, 4);
        // A capture past the data is an error, not garbage.
        std::fs::write(
            &p,
            r#"{"global": {"core:datatype": "ri16_le", "core:sample_rate": 8000},
               "captures": [{"core:sample_start": 0, "core:header_bytes": 3},
                            {"core:sample_start": 9, "core:header_bytes": 5}]}"#,
        )
        .unwrap();
        let e = Recording::open(&p, 0).unwrap_err().to_string();
        assert!(e.contains("captures do not fit"), "{e}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A non-conforming dataset's data file is one of the recording's files (G-2 guard).
    #[test]
    fn companion_paths_include_the_dataset() {
        let d = tmp("ncd");
        let p = d.join("n.sigmf-meta");
        std::fs::write(&p, meta_text("ru8", r#", "core:dataset": "capture.bin""#)).unwrap();
        std::fs::write(d.join("capture.bin"), [128u8, 192]).unwrap();
        let r = Recording::open(&p, 0).unwrap();
        assert_eq!(r.data_path, d.join("capture.bin"));
        let c = companion_paths(&p);
        assert!(c.contains(&d.join("capture.bin")), "{c:?}");
        assert!(c.contains(&d.join("n.sigmf-data")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn annotation_text_does_not_overflow() {
        let d = tmp("ann");
        let p = d.join("a.sigmf-meta");
        std::fs::write(&p, meta_text("ru8", "")).unwrap();
        std::fs::write(p.with_extension(DATA_EXT), [0u8; 4]).unwrap();
        let r = Recording::open(&p, 0).unwrap();
        let a = Annotation {
            sample_start: u64::MAX - 1,
            sample_count: Some(u64::MAX),
            freq_lower_edge: Some(14_069_000.0),
            freq_upper_edge: Some(14_071_000.0),
            label: Some("x".into()),
            ..Default::default()
        };
        let t = r.annotation_text(&a);
        assert!(t.contains("-1000 … 1000 Hz from the centre"), "{t}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn multi_channel_reads_the_chosen_channel() {
        let d = tmp("multi");
        let p = d.join("m.sigmf-meta");
        std::fs::write(&p, meta_text("ri16_le", r#", "core:num_channels": 3"#)).unwrap();
        // 2 frames × 3 channels.
        let v: Vec<f32> = vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
        std::fs::write(
            p.with_extension(DATA_EXT),
            enc(SampleType::I16, Endianness::Little, &v),
        )
        .unwrap();
        let r = Recording::open(&p, 0).unwrap();
        assert_eq!(r.frames(), 2);
        for ch in 0..3u16 {
            let s = r.read_signal(ch).unwrap();
            let got = s.samples.as_real().unwrap();
            assert!((got[0] - v[ch as usize]).abs() < 1e-4);
            assert!((got[1] - v[3 + ch as usize]).abs() < 1e-4);
            assert_eq!(
                s.info.source_format.unwrap(),
                format!("SigMF ri16_le ch {}/3", ch + 1)
            );
        }
        assert!(matches!(
            r.read_signal(3),
            Err(Error::ChannelOutOfRange { channel: 3, .. })
        ));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn write_read_round_trip() {
        let d = tmp("rt");
        let c: Vec<Complex32> = (0..100)
            .map(|i| Complex32::new((i as f32 * 0.1).sin() * 0.5, (i as f32 * 0.1).cos() * 0.5))
            .collect();
        let r: Vec<f32> = (0..77).map(|i| (i as f32 * 0.3).sin() * 0.9).collect();
        let sa = r#"{"op":{"name":"copy","params":{}},"writer":"Signals Analyzer"}"#;
        for (samples, name) in [
            (Samples::Complex(c.into()), "c.sigmf-meta"),
            (Samples::Real(r.into()), "r_1.5k"),
        ] {
            let p = d.join(name);
            let opts = WriteOptions {
                frequency: Some(7.1e6),
                sa_meta: Some(sa),
                ..Default::default()
            };
            let meta = write_sigmf(&p, &samples, 12345.5, &opts).unwrap();
            assert_eq!(meta.extension().unwrap(), META_EXT);
            assert!(meta.with_extension(DATA_EXT).is_file());
            let rec = Recording::open(&meta, 0).unwrap();
            assert_eq!(rec.meta.version.as_deref(), Some(WRITE_VERSION));
            assert_eq!(rec.meta.recorder.as_deref(), Some("Signals Analyzer"));
            assert_eq!(rec.meta.sample_rate, 12345.5);
            assert_eq!(rec.meta.centre_frequency(), Some(7.1e6));
            assert_eq!(
                rec.meta.datatype.name(),
                if samples.kind() == sa_core::SignalKind::Complex {
                    "cf32_le"
                } else {
                    "rf32_le"
                }
            );
            let back: Value = serde_json::from_str(rec.meta.sa_meta.as_deref().unwrap()).unwrap();
            assert_eq!(back, serde_json::from_str::<Value>(sa).unwrap());
            assert!(rec.meta.extensions.is_empty(), "core:extensions is core");
            assert_eq!(rec.read_signal(0).unwrap().samples, samples);
        }
        assert!(d.join("r_1.5k.sigmf-meta").is_file());
        assert!(d.join("r_1.5k.sigmf-data").is_file());
        assert!(
            write_sigmf(
                &d.join("z"),
                &Samples::Real(vec![0.0].into()),
                0.0,
                &WriteOptions::default()
            )
            .is_err()
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn output_paths_and_companions() {
        let (m, d) = output_paths(Path::new("/a/x.sigmf"));
        assert_eq!(
            (m, d),
            (
                PathBuf::from("/a/x.sigmf-meta"),
                PathBuf::from("/a/x.sigmf-data")
            )
        );
        let (m, _) = output_paths(Path::new("/a/rec_8428.19MHz"));
        assert_eq!(m, PathBuf::from("/a/rec_8428.19MHz.sigmf-meta"));
        assert_eq!(
            companion_paths(Path::new("/a/x.sigmf-data")),
            vec![
                PathBuf::from("/a/x.sigmf-meta"),
                PathBuf::from("/a/x.sigmf-data")
            ]
        );
        assert_eq!(
            companion_paths(Path::new("/a/x.wav")),
            vec![PathBuf::from("/a/x.wav")]
        );
    }

    /// A ustar header for a regular file (or `flag`) of `size` bytes.
    pub(crate) fn tar_header(name: &str, size: u64, flag: u8) -> [u8; 512] {
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..108].copy_from_slice(b"0000644\0");
        h[108..116].copy_from_slice(b"0000000\0");
        h[116..124].copy_from_slice(b"0000000\0");
        h[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
        h[136..148].copy_from_slice(b"00000000000\0");
        h[156] = flag;
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|&c| u32::from(c)).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        h
    }

    pub(crate) fn tar_add(out: &mut Vec<u8>, name: &str, data: &[u8], flag: u8) {
        out.extend_from_slice(&tar_header(name, data.len() as u64, flag));
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }

    #[test]
    fn archive_with_two_recordings() {
        let d = tmp("tar");
        let p = d.join("set.sigmf");
        let mut tar = Vec::new();
        tar_add(&mut tar, "set/", &[], b'5');
        tar_add(
            &mut tar,
            "set/a.sigmf-meta",
            meta_text("ri8", "").as_bytes(),
            b'0',
        );
        tar_add(&mut tar, "set/a.sigmf-data", &[64, 192, 0], b'0');
        // A pax header renaming the next member (long names).
        let long = format!("set/{}.sigmf-meta", "b".repeat(120));
        let rec = format!("path={long}\n");
        let pax = format!("{} {rec}", rec.len() + 4);
        assert_eq!(pax.len(), rec.len() + 4);
        tar_add(&mut tar, "PaxHeaders/x", pax.as_bytes(), b'x');
        tar_add(&mut tar, "short", meta_text("cu8", "").as_bytes(), b'0');
        // GNU long name for its data.
        let long_data = format!("set/{}.sigmf-data\0", "b".repeat(120));
        tar_add(&mut tar, "././@LongLink", long_data.as_bytes(), b'L');
        tar_add(&mut tar, "short2", &[128, 255, 0, 128], b'0');
        tar.extend_from_slice(&[0u8; 1024]);
        std::fs::write(&p, &tar).unwrap();
        assert!(is_sigmf(&p));
        let list = archive_recordings(&p).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "a");
        assert_eq!(list[1].name, "b".repeat(120));
        let r = Recording::open(&p, 0).unwrap();
        assert!(r.is_archive());
        assert_eq!(r.data_path, p);
        assert_eq!(
            r.read_signal(0).unwrap().samples.as_real().unwrap(),
            &[0.5, -0.5, 0.0]
        );
        let info = r.info_lines(10);
        assert!(
            info.iter()
                .any(|(k, v)| k == "Recording" && v.contains("1 of 2"))
        );
        assert!(info.iter().any(|(k, _)| k == "Other recordings"));
        let r2 = Recording::open(&p, 1).unwrap();
        let s = r2.read_signal(0).unwrap();
        assert_eq!(
            s.samples.as_complex().unwrap(),
            &[
                Complex32::new(0.0, 127.0 / 128.0),
                Complex32::new(-1.0, 0.0)
            ]
        );
        assert!(Recording::open(&p, 2).is_err());
        // Not a tar / truncated / empty archives.
        std::fs::write(&p, vec![7u8; 2048]).unwrap();
        assert!(
            Recording::open(&p, 0)
                .unwrap_err()
                .to_string()
                .contains("checksum")
        );
        std::fs::write(&p, &tar[..1100]).unwrap();
        assert!(
            Recording::open(&p, 0)
                .unwrap_err()
                .to_string()
                .contains("past the end")
        );
        let mut only_dir = Vec::new();
        tar_add(&mut only_dir, "set/", &[], b'5');
        std::fs::write(&p, &only_dir).unwrap();
        assert!(
            Recording::open(&p, 0)
                .unwrap_err()
                .to_string()
                .contains("no recording")
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn tar_numbers() {
        assert_eq!(tar_num(b"00000000017\0"), Some(15));
        assert_eq!(tar_num(b"           \0"), Some(0));
        assert_eq!(tar_num(&[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0]), Some(512));
        assert_eq!(tar_num(b"9\0"), None);
        assert_eq!(
            pax_records(b"20 path=a/b.sigmf-x\n11 size=99\n"),
            vec![
                ("path".to_string(), "a/b.sigmf-x".to_string()),
                ("size".to_string(), "99".to_string())
            ]
        );
    }
}
