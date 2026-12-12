//! Raw-file detection and SDR file-name hints (F-3, F-9).
//!
//! SDR programs write headerless I/Q files whose format is only given by the extension
//! (`.cf32`, `.cs16`, `.cs8`, `.cu8`…) and whose sample rate / centre frequency are encoded in
//! the file name, e.g.
//!
//! * SDRuno / SA exports: `SDRuno_20251021_071515Z_14485kHz.wav_10845000HZ_48000SPS.cf32`
//! * SDR# / HDSDR: `SDRSharp_20200101_120000Z_14070000Hz_IQ.wav`, `HDSDR_…_7100kHz_RF.wav`
//! * gqrx: `gqrx_20200101_120000_145000000_2400000_fc.raw`
//! * generic: `capture_2.4Msps_100MHz.cu8`
//!
//! [`looks_raw`] decides whether a file should be opened as data — only by its raw extension;
//! a file with another extension and no RIFF header is reported as "not a WAV file" with a hint
//! to use "Open As Data" / `--raw` (nothing is silently decoded as noise) — and
//! [`RawHints::from_path`] extracts what the name tells; the app uses them to prefill the "Open
//! As Data" dialog, and the CLI / screenshot mode applies them without a dialog.
//!
//! Hints are conservative:
//! * a sample rate only comes from an explicit rate token (`SPS`, `sps`, `S/s` with an SI
//!   prefix) or a gqrx name, and must be within [`SR_RANGE`];
//! * `Hz` / `kHz` / `MHz` / `GHz` tokens are always the *centre* frequency, never the sample rate
//!   (`rec_48kHz.cs16` gives centre 48 kHz and no rate — the dialog / `--raw-sr` decides); the
//!   centre must be within [`CENTER_RANGE`] and is informational only;
//! * one narrow exception, the scanner naming `<station>_<centre>kHz_<rate>Hz_<date>_…`
//!   (`hard_neg_FT8_40m_7074kHz_12800Hz_20261212_093451_SNR9.0.cf64`): a `<n>kHz` / `<n>MHz`
//!   segment *immediately* followed (one `_`) by a plain `<n>Hz` segment of 1000 Hz up to (not
//!   including) 10 MHz is centre + sample rate ([`scanner_pair`]). It only applies when the name
//!   has no explicit rate token (`SPS`, gqrx), so every other style keeps its meaning
//!   (`SDRSharp_…_14070000Hz_IQ.wav`, `…_14485kHz.wav_10845000HZ_48000SPS.cf32`).
//!
//! A `.sigmf-meta` next to the data and the user's explicit options (`--raw-sr`, Use options)
//! always win over all name hints; this module only supplies defaults.

use std::io::Read;
use std::path::Path;

use crate::raw::RawFormat;
use crate::sample::SampleType;

/// File extensions that are always opened as headerless data.
pub const RAW_EXTENSIONS: [&str; 14] = [
    "cf32",
    "fc32",
    "cf64",
    "cs16",
    "sc16",
    "cs8",
    "sc8",
    "cu8",
    "raw",
    "iq",
    "bin",
    "dat",
    "pcm",
    "sigmf-data",
];

/// Sample type and I/Q flag implied by a raw format name: SDR names (`cf32`/`fc32`, `cf64`,
/// `cs16`/`sc16`, `cs8`/`sc8`, `cu8`) are interleaved I/Q; plain sample types (`u8` … `f64`)
/// are `(type, false)`.
pub fn parse_raw_kind(s: &str) -> Option<(SampleType, bool)> {
    let s = s.trim().to_ascii_lowercase();
    Some(match s.as_str() {
        "cf32" | "fc32" => (SampleType::F32, true),
        "cf64" | "fc64" => (SampleType::F64, true),
        "cs16" | "sc16" => (SampleType::I16, true),
        "cs8" | "sc8" => (SampleType::I8, true),
        "cu8" => (SampleType::U8, true),
        _ => (SampleType::parse(&s)?, false),
    })
}

/// Lower-case extension of `path` (`"sigmf-data"` included).
fn extension(path: &Path) -> Option<String> {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
}

/// `true` if the extension is one of [`RAW_EXTENSIONS`].
pub fn has_raw_extension(path: &Path) -> bool {
    extension(path).is_some_and(|e| RAW_EXTENSIONS.contains(&e.as_str()))
}

/// `true` if the file starts with a RIFF / RF64 / BW64 signature (WAV container).
/// Unreadable or shorter files return `false`.
pub fn has_riff_header(path: &Path) -> bool {
    let mut buf = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut buf))
        .is_ok()
        && matches!(&buf, b"RIFF" | b"RF64" | b"BW64")
}

/// `true` if `path` should be opened as headerless data: it has a raw extension. Any other
/// file is opened as WAV; when that fails and the file has no RIFF header, the error says to
/// open it as data explicitly (see [`not_wav_hint`]).
pub fn looks_raw(path: &Path) -> bool {
    has_raw_extension(path)
}

/// `true` if `path` is an existing file without a RIFF header — a WAV open error should then
/// suggest "Open As Data" / `--raw`.
pub fn not_wav_hint(path: &Path) -> bool {
    path.is_file() && !has_riff_header(path)
}

/// Accepted sample-rate hints (Hz).
pub const SR_RANGE: std::ops::RangeInclusive<f64> = 1.0..=1e10;
/// Accepted centre-frequency hints (Hz).
pub const CENTER_RANGE: std::ops::RangeInclusive<f64> = 0.0..=1e12;

/// What a raw file's extension and name tell about its format.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RawHints {
    /// Sample type from the extension.
    pub sample_type: Option<SampleType>,
    /// Interleaved I/Q (from the extension or a gqrx `fc` suffix).
    pub interleaved_iq: Option<bool>,
    /// Sample rate in Hz (`48000SPS`, `2.4Msps`, gqrx rate field).
    pub sample_rate: Option<f64>,
    /// Centre (tuning) frequency in Hz (`10845000HZ`, `14485kHz`); the last such token of the
    /// name wins (later tokens are added by later processing steps, e.g. a re-tuned export).
    pub center_hz: Option<f64>,
}

/// Parse `<number><unit>` (e.g. `48000SPS`, `2.4Msps`, `14485kHz`). Returns the value scaled by
/// the SI prefix and the unit without prefix in lower case (`"sps"`, `"hz"`).
fn number_with_unit(tok: &str) -> Option<(f64, String)> {
    let split = tok
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .filter(|&i| i > 0)?;
    let (num, unit) = tok.split_at(split);
    let v: f64 = num.parse().ok()?;
    let unit_l = unit.to_ascii_lowercase();
    let (scale, rest) = match unit.chars().next()? {
        'k' | 'K' if unit_l.len() > 1 => (1e3, &unit_l[1..]),
        'M' if unit_l.len() > 1 => (1e6, &unit_l[1..]),
        'm' if unit_l.len() > 1 && unit_l != "msps" => (1e6, &unit_l[1..]),
        'G' | 'g' if unit_l.len() > 1 => (1e9, &unit_l[1..]),
        _ => (1.0, unit_l.as_str()),
    };
    // "Msps" / "msps": mega samples per second (milli makes no sense here).
    let (scale, rest) = if unit_l == "msps" {
        (1e6, "sps")
    } else {
        (scale, rest)
    };
    (v.is_finite() && v > 0.0).then(|| (v * scale, rest.to_string()))
}

/// `true` if the byte at `i` is a decimal point inside a number (digits on both sides).
fn is_decimal_point(s: &str, i: usize) -> bool {
    let b = s.as_bytes();
    i > 0 && i + 1 < b.len() && b[i - 1].is_ascii_digit() && b[i + 1].is_ascii_digit()
}

/// Rate / frequency token after a prefix: leading letters (`sr12.5ksps`, `rate0.5SPS`) or
/// leading `xxx.` segments (`wav.48000SPS`). A decimal point between digits is never a
/// segment boundary, so `0.5SPS` is 0.5, never 5.
fn leading_fallback(
    tok: &str,
    known: &impl Fn(&str) -> Option<(f64, String)>,
) -> Option<(f64, String)> {
    // Letters before the number, e.g. "sr12.5ksps" → "12.5ksps".
    let digits = tok.find(|c: char| c.is_ascii_digit())?;
    if digits > 0
        && tok[..digits].chars().all(|c| c.is_ascii_alphabetic())
        && let Some(w) = trailing_stripped(&tok[digits..], known)
    {
        return Some(w);
    }
    // Segments after a non-decimal '.' (each also without its trailing ".ext" segments).
    tok.match_indices('.')
        .filter(|(i, _)| !is_decimal_point(tok, *i))
        .find_map(|(i, _)| trailing_stripped(&tok[i + 1..], known))
}

/// `known(cand)`, else `cand` without its trailing ".ext" segments, one by one (a decimal point
/// between digits is not a segment boundary).
fn trailing_stripped(
    cand: &str,
    known: &impl Fn(&str) -> Option<(f64, String)>,
) -> Option<(f64, String)> {
    let mut cand = cand;
    loop {
        if let Some(w) = known(cand) {
            return Some(w);
        }
        let cut = cand
            .rmatch_indices('.')
            .map(|(i, _)| i)
            .find(|&i| !is_decimal_point(cand, i))?;
        cand = &cand[..cut];
    }
}

/// Plain `<number>Hz` / `<number>kHz` / `<number>MHz` segment, whole (no extension, no prefix
/// letters): `(value in Hz, has an SI prefix)`.
fn whole_hz_segment(seg: &str) -> Option<(f64, bool)> {
    let (v, unit) = number_with_unit(seg)?;
    let prefixed = match seg.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.') {
        u if u.eq_ignore_ascii_case("hz") => false,
        u if u.eq_ignore_ascii_case("khz") || u.eq_ignore_ascii_case("mhz") => true,
        _ => return None,
    };
    (unit == "hz").then_some((v, prefixed))
}

/// The scanner naming `…_<centre>kHz_<rate>Hz_…`: a `kHz` / `MHz` segment immediately followed
/// by a plain `Hz` segment (the last segment may carry the file extension, `…_12800Hz.cf32`)
/// whose value is a plausible sample rate: at least 1000 Hz and below 10 MHz (a larger value in
/// Hz is far more likely a second frequency). Returns `(centre Hz, sample rate Hz)` of the first
/// such pair.
fn scanner_pair(name: &str) -> Option<(f64, f64)> {
    let segs: Vec<&str> = name.split('_').collect();
    segs.windows(2).find_map(|w| {
        let (centre, prefixed) = whole_hz_segment(w[0])?;
        if !prefixed || !CENTER_RANGE.contains(&centre) {
            return None;
        }
        // The rate segment, also without its trailing ".ext" segments.
        let mut cand = w[1];
        let rate = loop {
            if let Some((r, false)) = whole_hz_segment(cand) {
                break r;
            }
            cand = cand.rsplit_once('.')?.0;
        };
        (1000.0..10e6).contains(&rate).then_some((centre, rate))
    })
}

impl RawHints {
    /// Hints from the extension and the file name of `path`.
    pub fn from_path(path: &Path) -> RawHints {
        let mut h = RawHints::default();
        if let Some((t, iq)) = extension(path).as_deref().and_then(parse_raw_kind) {
            h.sample_type = Some(t);
            h.interleaved_iq = Some(iq);
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        h.parse_name(&name);
        h
    }

    fn parse_name(&mut self, name: &str) {
        let tokens: Vec<&str> = name
            .split(['_', ' ', '-'])
            .filter(|t| !t.is_empty())
            .collect();
        // gqrx: gqrx_DATE_TIME_FREQ_RATE_fc.raw
        if tokens
            .first()
            .is_some_and(|t| t.eq_ignore_ascii_case("gqrx"))
            && tokens.len() >= 6
        {
            let f = tokens[3]
                .parse::<f64>()
                .ok()
                .filter(|v| *v > 0.0 && CENTER_RANGE.contains(v));
            let r = tokens[4]
                .parse::<f64>()
                .ok()
                .filter(|v| SR_RANGE.contains(v));
            if f.is_some() && r.is_some() {
                self.center_hz = f;
                self.sample_rate = r;
                if tokens[5].to_ascii_lowercase().starts_with("fc") {
                    self.sample_type.get_or_insert(SampleType::F32);
                    self.interleaved_iq.get_or_insert(true);
                }
            }
        }
        for tok in tokens {
            // "14485kHz.wav", "2.4Msps.cu8", "wav.48000SPS" → the whole token, then without the
            // trailing ".ext" segments, then without leading "xxx." segments (decimal points
            // stay inside the number: "0.5SPS" is 0.5, never 5).
            let known = |c: &str| number_with_unit(c).filter(|(_, u)| u == "sps" || u == "hz");
            let mut found = None;
            let mut cand = tok;
            loop {
                if let Some(w) = known(cand) {
                    found = Some(w);
                    break;
                }
                match cand.rsplit_once('.') {
                    Some((head, _)) => cand = head,
                    None => break,
                }
            }
            if found.is_none() {
                found = leading_fallback(tok, &known);
            }
            if let Some((v, unit)) = found {
                match unit.as_str() {
                    "sps" | "s/s" if SR_RANGE.contains(&v) => self.sample_rate = Some(v),
                    "hz" if CENTER_RANGE.contains(&v) => self.center_hz = Some(v),
                    _ => {}
                }
            }
        }
        if self.sample_rate.is_none()
            && let Some((centre, rate)) = scanner_pair(name)
        {
            self.center_hz = Some(centre);
            self.sample_rate = Some(rate);
        }
    }

    /// `true` if nothing was found.
    pub fn is_empty(&self) -> bool {
        *self == RawHints::default()
    }

    /// `base` with the hinted fields replaced.
    pub fn apply(&self, base: RawFormat) -> RawFormat {
        RawFormat {
            sample_type: self.sample_type.unwrap_or(base.sample_type),
            interleaved_iq: self.interleaved_iq.unwrap_or(base.interleaved_iq),
            sample_rate: self.sample_rate.unwrap_or(base.sample_rate),
            ..base
        }
    }

    /// Human-readable summary, e.g. `"f32 I/Q, 48000 Hz, centre 10.845000 MHz"`.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(t) = self.sample_type {
            let iq = if self.interleaved_iq == Some(true) {
                " I/Q"
            } else {
                ""
            };
            parts.push(format!("{}{iq}", t.name()));
        }
        if let Some(sr) = self.sample_rate {
            parts.push(format!("{sr} Hz"));
        }
        if let Some(c) = self.center_hz {
            parts.push(format!("centre {:.6} MHz", c / 1e6));
        }
        parts.join(", ")
    }
}

/// Format for opening `path` as data without a dialog: the sidecar written by Save As if any,
/// else the defaults with the file-name hints applied.
pub fn guess_raw_format(path: &Path) -> RawFormat {
    crate::raw::read_sidecar(path)
        .unwrap_or_else(|| RawHints::from_path(path).apply(RawFormat::default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn sdruno_export_name() {
        let h = RawHints::from_path(Path::new(
            "/x/SDRuno_20251021_071515Z_14485kHz.wav_10845000HZ_48000SPS.cf32",
        ));
        assert_eq!(h.sample_type, Some(SampleType::F32));
        assert_eq!(h.interleaved_iq, Some(true));
        assert_eq!(h.sample_rate, Some(48000.0));
        // The later (re-tuned) frequency wins.
        assert_eq!(h.center_hz, Some(10_845_000.0));
        let h = RawHints::from_path(Path::new(
            "1762883761.528TS_20251111175601_50000SPS_9081000HZ.cf32_2.cf32",
        ));
        assert_eq!(h.sample_rate, Some(50000.0));
        assert_eq!(h.center_hz, Some(9_081_000.0));
        assert_eq!(h.sample_type, Some(SampleType::F32));
    }

    #[test]
    fn other_styles() {
        let h = RawHints::from_path(Path::new("SDRSharp_20200101_120000Z_14070000Hz_IQ.wav"));
        assert_eq!(h.center_hz, Some(14_070_000.0));
        assert_eq!(h.sample_type, None);
        let h = RawHints::from_path(Path::new("HDSDR_20200101_120000Z_7100kHz_RF.wav"));
        assert_eq!(h.center_hz, Some(7_100_000.0));
        let h = RawHints::from_path(Path::new("gqrx_20200101_120000_145000000_2400000_fc.raw"));
        assert_eq!(h.center_hz, Some(145e6));
        assert_eq!(h.sample_rate, Some(2.4e6));
        assert_eq!(h.sample_type, Some(SampleType::F32));
        assert_eq!(h.interleaved_iq, Some(true));
        let h = RawHints::from_path(Path::new("capture_2.4Msps_100MHz.cu8"));
        assert_eq!(h.sample_rate, Some(2.4e6));
        assert_eq!(h.center_hz, Some(100e6));
        assert_eq!(h.sample_type, Some(SampleType::U8));
        let h = RawHints::from_path(Path::new("rec_250ksps.cs16"));
        assert_eq!(h.sample_rate, Some(250e3));
        assert_eq!(h.sample_type, Some(SampleType::I16));
        assert!(RawHints::from_path(Path::new("plain.bin")).is_empty());
    }

    #[test]
    fn scanner_names_give_centre_and_rate() {
        let n = "wefax_DWD_Pinneberg_3855_3855kHz_12800Hz_20261211_234510_SNR18.4.cf32";
        let h = RawHints::from_path(Path::new(n));
        assert_eq!(h.center_hz, Some(3_855_000.0));
        assert_eq!(h.sample_rate, Some(12_800.0));
        assert_eq!(
            (h.sample_type, h.interleaved_iq),
            (Some(SampleType::F32), Some(true))
        );
        let n = "hard_neg_FT8_40m_7074kHz_12800Hz_20261212_093451_SNR9.0.cf64";
        let h = RawHints::from_path(Path::new(n));
        assert_eq!(h.center_hz, Some(7_074_000.0));
        assert_eq!(h.sample_rate, Some(12_800.0));
        assert_eq!(
            (h.sample_type, h.interleaved_iq),
            (Some(SampleType::F64), Some(true))
        );
        // Rate last (extension on it), MHz centre, lower-case units, directory in the path.
        let h = RawHints::from_path(Path::new("/d/x_7.074MHz_12800hz.cu8"));
        assert_eq!(
            (h.center_hz, h.sample_rate),
            (Some(7.074e6), Some(12_800.0))
        );
        // A real-valued `.f32` takes the name rule too (extension decides only the type).
        let h = RawHints::from_path(Path::new(
            "hard_neg_FT8_40m_7074kHz_12800Hz_20261212_093451_SNR9.0.f32",
        ));
        assert_eq!(
            (h.center_hz, h.sample_rate),
            (Some(7.074e6), Some(12_800.0))
        );
        assert_eq!(
            (h.sample_type, h.interleaved_iq),
            (Some(SampleType::F32), Some(false))
        );
    }

    #[test]
    fn scanner_rule_is_narrow() {
        // Unchanged: lone Hz / kHz tokens are centres, never rates.
        let h = RawHints::from_path(Path::new("SDRSharp_20200101_120000Z_14070000Hz_IQ.wav"));
        assert_eq!((h.center_hz, h.sample_rate), (Some(14_070_000.0), None));
        let h = RawHints::from_path(Path::new("HDSDR_20200101_120000Z_7100kHz_RF.wav"));
        assert_eq!((h.center_hz, h.sample_rate), (Some(7_100_000.0), None));
        let h = RawHints::from_path(Path::new("rec_48kHz.cs16"));
        assert_eq!((h.center_hz, h.sample_rate), (Some(48e3), None));
        // Hz first, then kHz: not the pattern (last Hz-type token is the centre as before).
        let h = RawHints::from_path(Path::new("x_12800Hz_7074kHz.cf32"));
        assert_eq!((h.center_hz, h.sample_rate), (Some(7_074_000.0), None));
        // Not immediately adjacent / other separators.
        let h = RawHints::from_path(Path::new("x_7074kHz_FT8_12800Hz.cf32"));
        assert_eq!((h.center_hz, h.sample_rate), (Some(12_800.0), None));
        let h = RawHints::from_path(Path::new("x_7074kHz-12800Hz.cf32"));
        assert_eq!((h.center_hz, h.sample_rate), (Some(12_800.0), None));
        // Rate below 1000 Hz, rate with an SI prefix, GHz centre, value that is a frequency.
        let h = RawHints::from_path(Path::new("x_7074kHz_800Hz.cf32"));
        assert_eq!((h.center_hz, h.sample_rate), (Some(800.0), None));
        let h = RawHints::from_path(Path::new("x_7074kHz_12.8kHz.cf32"));
        assert_eq!((h.center_hz, h.sample_rate), (Some(12_800.0), None));
        let h = RawHints::from_path(Path::new("x_7GHz_12800Hz.cf32"));
        assert_eq!((h.center_hz, h.sample_rate), (Some(12_800.0), None));
        let h = RawHints::from_path(Path::new("x_7100kHz_14070000Hz_IQ.wav"));
        assert_eq!((h.center_hz, h.sample_rate), (Some(14_070_000.0), None));
        // Documented consequence of the rule: a kHz token directly followed by an Hz token is
        // read as centre + rate, so a name that really means "48 kHz, 44.1 kHz" is taken so.
        let h = RawHints::from_path(Path::new("rec_48kHz_44100Hz.cf32"));
        assert_eq!(
            (h.center_hz, h.sample_rate),
            (Some(48_000.0), Some(44_100.0))
        );
        // The SDRuno style (".wav" glued to the kHz token) and an explicit rate token win.
        let h = RawHints::from_path(Path::new(
            "SDRuno_20251021_071515Z_14485kHz.wav_10845000HZ_48000SPS.cf32",
        ));
        assert_eq!(
            (h.center_hz, h.sample_rate),
            (Some(10_845_000.0), Some(48_000.0))
        );
        let h = RawHints::from_path(Path::new("x_7074kHz_12800Hz_48000SPS.cf32"));
        assert_eq!(
            (h.center_hz, h.sample_rate),
            (Some(12_800.0), Some(48_000.0))
        );
        let h = RawHints::from_path(Path::new("gqrx_20200101_120000_145000000_2400000_fc.raw"));
        assert_eq!((h.center_hz, h.sample_rate), (Some(145e6), Some(2.4e6)));
    }

    #[test]
    fn out_of_range_hints_are_ignored() {
        let h = RawHints::from_path(Path::new("x_0.5SPS.cf32"));
        assert_eq!(h.sample_rate, None);
        let h = RawHints::from_path(Path::new("x_20000000000SPS.cf32"));
        assert_eq!(h.sample_rate, None);
        let h = RawHints::from_path(Path::new("x_10GSPS.cf32"));
        assert_eq!(h.sample_rate, Some(1e10));
        let h = RawHints::from_path(Path::new("x_2000GHz.cf32"));
        assert_eq!(h.center_hz, None);
        let h = RawHints::from_path(Path::new("x_1000GHz.cf32"));
        assert_eq!(h.center_hz, Some(1e12));
        let h = RawHints::from_path(Path::new(&format!("x_{}SPS.cf32", "9".repeat(400))));
        assert_eq!(h.sample_rate, None);
        let h = RawHints::from_path(Path::new("gqrx_20200101_120000_145000000_0_fc.raw"));
        assert_eq!((h.center_hz, h.sample_rate), (None, None));
        // A decimal number is never split at its point.
        let h = RawHints::from_path(Path::new("x_rate0.5SPS.cf32"));
        assert_eq!(h.sample_rate, None);
        let h = RawHints::from_path(Path::new("x_sr12.5ksps.cf32"));
        assert_eq!(h.sample_rate, Some(12_500.0));
        let h = RawHints::from_path(Path::new("x_sr12.5ksps"));
        assert_eq!(h.sample_rate, Some(12_500.0));
        let h = RawHints::from_path(Path::new("x_fc145.5MHz.cs8"));
        assert_eq!(h.center_hz, Some(145.5e6));
        let h = RawHints::from_path(Path::new("x_wav.48000SPS.cs8"));
        assert_eq!(h.sample_rate, Some(48_000.0));
        let h = RawHints::from_path(Path::new("x_1.5.cs8"));
        assert_eq!((h.sample_rate, h.center_hz), (None, None));
        // A lone kHz value is the centre, never the rate.
        let h = RawHints::from_path(Path::new("rec_48kHz.cs16"));
        assert_eq!((h.center_hz, h.sample_rate), (Some(48e3), None));
    }

    #[test]
    fn apply_and_kinds() {
        let h = RawHints::from_path(Path::new("a_48000SPS.cs8"));
        let f = h.apply(RawFormat::default());
        assert_eq!(f.sample_type, SampleType::I8);
        assert!(f.interleaved_iq);
        assert_eq!(f.sample_rate, 48000.0);
        assert_eq!(parse_raw_kind("CF32"), Some((SampleType::F32, true)));
        assert_eq!(parse_raw_kind("i16"), Some((SampleType::I16, false)));
        assert_eq!(parse_raw_kind("nope"), None);
        assert!(h.describe().contains("48000 Hz"));
    }

    #[test]
    fn detection() {
        let dir = std::env::temp_dir().join(format!("sa_hints_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav: PathBuf = dir.join("x.dat.wav");
        std::fs::write(&wav, b"RIFF\0\0\0\0WAVE").unwrap();
        let noriff = dir.join("y.capture");
        std::fs::write(&noriff, [0u8; 64]).unwrap();
        // A broken .wav stays a (failing) WAV.
        let broken = dir.join("z.wav");
        std::fs::write(&broken, [0u8; 64]).unwrap();
        assert!(!looks_raw(&wav));
        // Unknown extension without RIFF: not decoded silently, the WAV error gets a hint.
        assert!(!looks_raw(&noriff));
        assert!(not_wav_hint(&noriff) && not_wav_hint(&broken) && !not_wav_hint(&wav));
        assert!(!looks_raw(&broken));
        assert!(looks_raw(Path::new("/nonexistent/a.cf32")));
        assert!(!looks_raw(Path::new("/nonexistent/a.wav")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
