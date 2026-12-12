//! The `auxi` chunk of SDR WAV recordings (F-9): centre frequency, start time and the
//! recorder's identity.
//!
//! SDR Console / SDR-Radio.com write `auxi` as UTF-16LE XML (`<SDR-XML-Root><Definition
//! RadioCenterFreq="4500000" SampleRate="250000" UTC="11-12-2026 20:44:33" …/>`). The parser is
//! tolerant on purpose: UTF-16LE/BE (with or without BOM), UTF-8 or ASCII text, trailing NULs,
//! a chunk cut in the middle, broken XML, unknown attributes — it never panics and returns
//! whatever attributes could be read, or `None` if there is no `<Definition` / known attribute.
//!
//! TODO(F-9): the classic SpectraVue / HDSDR binary `auxi` (two `SYSTEMTIME`s, centre
//! frequency, …) is not parsed: its layout could not be checked against a real file. Such a
//! chunk is listed in [`crate::WavFormat::chunks`] but yields no [`AuxiInfo`].

/// Largest `auxi` payload that is parsed, bytes (a crafted file cannot make the loader copy
/// more).
pub const MAX_AUXI: usize = 1 << 20;

/// What an `auxi` chunk tells about the recording. Every field is optional.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AuxiInfo {
    /// `RadioCenterFreq`: RF centre (tuning) frequency, Hz.
    pub center_hz: Option<f64>,
    /// `SampleRate`, Hz. The WAV `fmt ` chunk wins when they disagree.
    pub sample_rate: Option<f64>,
    /// `BitsPerSample`.
    pub bits_per_sample: Option<u32>,
    /// Start time as ISO 8601 UTC (`2026-12-11T20:44:33Z`), from `UTC` / `CurrentTimeUTC`, else
    /// from `UTCSeconds`.
    pub start_utc: Option<String>,
    /// `UTCSeconds`: Unix time of the start.
    pub utc_seconds: Option<i64>,
    /// `RadioModel`, e.g. `SDRPlay RSP1`.
    pub radio_model: Option<String>,
    /// `SoftwareName`, e.g. `SDR Console`.
    pub software_name: Option<String>,
    /// `SoftwareVersion`.
    pub software_version: Option<String>,
    /// `Filename` the recorder gave the file.
    pub filename: Option<String>,
}

impl AuxiInfo {
    /// `true` if no field was found.
    pub fn is_empty(&self) -> bool {
        *self == AuxiInfo::default()
    }

    /// `"SDR Console Version 3.2 build 2731"`-style recorder description.
    pub fn recorder(&self) -> Option<String> {
        match (&self.software_name, &self.software_version) {
            (Some(n), Some(v)) => Some(format!("{n} {v}")),
            (Some(n), None) => Some(n.clone()),
            (None, Some(v)) => Some(v.clone()),
            (None, None) => None,
        }
    }
}

/// Decode the chunk bytes to text: BOM, else UTF-16LE when every other byte of the start is
/// NUL (ASCII in UTF-16LE), else UTF-8 (lossy). NULs and a BOM are removed.
fn decode_text(b: &[u8]) -> String {
    let b = &b[..b.len().min(MAX_AUXI)];
    let utf16 = |bytes: &[u8], le: bool| {
        // An odd trailing byte (truncated chunk) is dropped.
        let (pairs, _) = bytes.as_chunks::<2>();
        let units: Vec<u16> = pairs
            .iter()
            .map(|&p| {
                if le {
                    u16::from_le_bytes(p)
                } else {
                    u16::from_be_bytes(p)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    let s = if let Some(r) = b.strip_prefix(&[0xFF, 0xFE]) {
        utf16(r, true)
    } else if let Some(r) = b.strip_prefix(&[0xFE, 0xFF]) {
        utf16(r, false)
    } else if let Some(r) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(r).into_owned()
    } else {
        let head = &b[..b.len().min(64)];
        let nul_odd = head.len() >= 4
            && head
                .as_chunks::<2>()
                .0
                .iter()
                .all(|p| p[0] != 0 && p[1] == 0 && p[0].is_ascii());
        let nul_even = head.len() >= 4
            && head
                .as_chunks::<2>()
                .0
                .iter()
                .all(|p| p[0] == 0 && p[1] != 0 && p[1].is_ascii());
        if nul_odd {
            utf16(b, true)
        } else if nul_even {
            utf16(b, false)
        } else {
            String::from_utf8_lossy(b).into_owned()
        }
    };
    s.chars().filter(|&c| c != '\0').collect()
}

fn unescape(v: &str) -> String {
    if !v.contains('&') {
        return v.to_string();
    }
    v.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Attributes `name="value"` / `name='value'` found in `text`, in order. Anything that is not
/// an attribute is skipped; an unterminated value ends the scan.
fn attributes(text: &str) -> Vec<(&str, String)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'=' {
            // Name: the identifier characters before '=' (spaces tolerated).
            let mut e = i;
            while e > 0 && b[e - 1] == b' ' {
                e -= 1;
            }
            let mut s = e;
            while s > 0 && (b[s - 1].is_ascii_alphanumeric() || matches!(b[s - 1], b'_' | b'-')) {
                s -= 1;
            }
            let mut v = i + 1;
            while v < b.len() && b[v] == b' ' {
                v += 1;
            }
            if s < e && v < b.len() && (b[v] == b'"' || b[v] == b'\'') {
                let q = b[v];
                match b[v + 1..].iter().position(|&c| c == q) {
                    Some(len) => {
                        // Quote bytes are ASCII, so all indices are char boundaries.
                        out.push((&text[s..e], unescape(&text[v + 1..v + 1 + len])));
                        i = v + 1 + len + 1;
                        continue;
                    }
                    None => break,
                }
            }
        }
        i += 1;
    }
    out
}

/// Days since 1970-01-01 → (year, month, day) (proleptic Gregorian; H. Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// ISO 8601 UTC text of a Unix time (years 0000..=9999 only, else `None`).
pub fn iso_from_unix(secs: i64) -> Option<String> {
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    (0..=9999).contains(&y).then(|| {
        format!(
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
            t / 3600,
            t / 60 % 60,
            t % 60
        )
    })
}

/// `dd-mm-yyyy hh:mm:ss` (SDR Console; `/` and `.` also accepted as date separators, and
/// `yyyy-mm-dd`) → ISO 8601. `None` if any field is out of range.
pub fn iso_from_sdr_time(s: &str) -> Option<String> {
    let s = s.trim();
    let (date, time) = s.split_once([' ', 'T'])?;
    let num = |p: &str| p.trim().parse::<u32>().ok();
    let mut d = date.split(['-', '/', '.']);
    let (a, b, c) = (num(d.next()?)?, num(d.next()?)?, num(d.next()?)?);
    if d.next().is_some() {
        return None;
    }
    let (day, month, year) = if a > 31 { (c, b, a) } else { (a, b, c) };
    let time = time.trim_end_matches('Z');
    let time = time.split('.').next()?;
    let mut t = time.split(':');
    let (hh, mm) = (num(t.next()?)?, num(t.next()?)?);
    let ss = t.next().map_or(Some(0), num)?;
    let days_in = |m: u32| match m {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    ((1..=12).contains(&month)
        && (1..=days_in(month)).contains(&day)
        && year <= 9999
        && hh < 24
        && mm < 60
        && ss < 61)
        .then(|| {
            format!(
                "{year:04}-{month:02}-{day:02}T{hh:02}:{mm:02}:{:02}Z",
                ss.min(59)
            )
        })
}

fn finite_nonneg(v: &str) -> Option<f64> {
    v.trim()
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite() && *x >= 0.0)
}

fn text(v: String) -> Option<String> {
    let v = v.trim().to_string();
    (!v.is_empty()).then_some(v)
}

/// Parse the payload of an `auxi` chunk (see the module docs). Returns `None` if nothing
/// recognisable was found (binary payloads, empty or garbled chunks).
pub fn parse_auxi(payload: &[u8]) -> Option<AuxiInfo> {
    let text_all = decode_text(payload);
    // The attributes of <Definition …>; without that element (broken XML) all attributes.
    let scan = match text_all.find("<Definition") {
        Some(p) => &text_all[p..],
        None => &text_all[..],
    };
    let mut info = AuxiInfo::default();
    let mut utc = None;
    let mut current_utc = None;
    for (k, v) in attributes(scan) {
        match k {
            // 0 means "not set" (a recorder without a tuner), not a centre of 0 Hz.
            "RadioCenterFreq" => {
                info.center_hz = info.center_hz.or(finite_nonneg(&v).filter(|x| *x > 0.0));
            }
            "SampleRate" => {
                info.sample_rate = info.sample_rate.or(finite_nonneg(&v).filter(|x| *x > 0.0));
            }
            "BitsPerSample" => {
                info.bits_per_sample = info.bits_per_sample.or(v.trim().parse().ok())
            }
            "UTC" => utc = utc.or(iso_from_sdr_time(&v)),
            "CurrentTimeUTC" => current_utc = current_utc.or(iso_from_sdr_time(&v)),
            "UTCSeconds" => info.utc_seconds = info.utc_seconds.or(v.trim().parse().ok()),
            "RadioModel" => info.radio_model = info.radio_model.take().or(text(v)),
            "SoftwareName" => info.software_name = info.software_name.take().or(text(v)),
            "SoftwareVersion" => info.software_version = info.software_version.take().or(text(v)),
            "Filename" => info.filename = info.filename.take().or(text(v)),
            _ => {}
        }
    }
    info.start_utc = utc
        .or(current_utc)
        .or_else(|| info.utc_seconds.and_then(iso_from_unix));
    (!info.is_empty()).then_some(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0"?><SDR-XML-Root Description="Saved recording data"><Definition CurrentTimeUTC="11-12-2026 20:44:33" Filename="a b.wav" RadioModel="SDRPlay RSP1" SoftwareName="SDR Console" SoftwareVersion="Version 3.2 build 2731" UTC="11-12-2026 20:44:33" BitsPerSample="32" RadioCenterFreq="4500000" SampleRate="250000" UTCSeconds="1797021873" Unknown="x"/></SDR-XML-Root>"#;

    fn utf16le(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn check(a: &AuxiInfo) {
        assert_eq!(a.center_hz, Some(4_500_000.0));
        assert_eq!(a.sample_rate, Some(250_000.0));
        assert_eq!(a.bits_per_sample, Some(32));
        assert_eq!(a.start_utc.as_deref(), Some("2026-12-11T20:44:33Z"));
        assert_eq!(a.utc_seconds, Some(1_797_021_873));
        assert_eq!(a.radio_model.as_deref(), Some("SDRPlay RSP1"));
        assert_eq!(a.recorder().unwrap(), "SDR Console Version 3.2 build 2731");
        assert_eq!(a.filename.as_deref(), Some("a b.wav"));
    }

    #[test]
    fn encodings() {
        let mut le = utf16le(XML);
        le.extend_from_slice(&[0, 0]); // trailing NUL as written by SDR Console
        check(&parse_auxi(&le).unwrap());
        let mut bom = vec![0xFF, 0xFE];
        bom.extend(utf16le(XML));
        check(&parse_auxi(&bom).unwrap());
        let mut be = vec![0xFE, 0xFF];
        be.extend(XML.encode_utf16().flat_map(u16::to_be_bytes));
        check(&parse_auxi(&be).unwrap());
        check(&parse_auxi(XML.as_bytes()).unwrap());
        let mut u8bom = vec![0xEF, 0xBB, 0xBF];
        u8bom.extend_from_slice(XML.as_bytes());
        check(&parse_auxi(&u8bom).unwrap());
    }

    #[test]
    fn utc_seconds_alone_and_bad_values() {
        let a =
            parse_auxi(br#"<Definition UTCSeconds="1797021873" RadioCenterFreq="-5"/>"#).unwrap();
        assert_eq!(a.start_utc.as_deref(), Some("2026-12-11T20:44:33Z"));
        assert_eq!(a.center_hz, None);
        let a = parse_auxi(br#"<Definition UTC="31-02-2026 20:44:33" RadioCenterFreq="nan"/>"#);
        assert!(a.is_none());
        let a = parse_auxi(br#"<Definition RadioCenterFreq="1.5e6" SampleRate="0"/>"#).unwrap();
        assert_eq!((a.center_hz, a.sample_rate), (Some(1.5e6), None));
        let a =
            parse_auxi(br#"<Definition RadioCenterFreq="0" UTCSeconds="1797021873"/>"#).unwrap();
        assert_eq!(a.center_hz, None);
        assert_eq!(iso_from_unix(0).unwrap(), "1970-01-01T00:00:00Z");
        assert_eq!(iso_from_unix(951_782_400).unwrap(), "2000-02-29T00:00:00Z");
        assert_eq!(iso_from_sdr_time("29-02-2100 00:00:00"), None);
    }

    #[test]
    fn tolerant_of_garbage() {
        // Truncated in the middle of a value / of the UTF-16 stream (odd length).
        let le = utf16le(XML);
        for cut in [1, 2, 7, 100, 200, 301, le.len() - 3, le.len() - 1] {
            let _ = parse_auxi(&le[..cut]);
        }
        let a = parse_auxi(&le[..le.len() - 1]).unwrap();
        assert_eq!(a.center_hz, Some(4_500_000.0));
        // Broken XML without <Definition: attributes still found.
        let a = parse_auxi(b"junk RadioCenterFreq='7100000' <<<").unwrap();
        assert_eq!(a.center_hz, Some(7_100_000.0));
        // Binary payloads and empty chunks.
        assert!(parse_auxi(&[]).is_none());
        assert!(parse_auxi(&[0u8; 164]).is_none());
        assert!(parse_auxi(&[0xFF; 164]).is_none());
        // Entities, unterminated value, unicode.
        let a = parse_auxi("<Definition Filename=\"a&amp;b é\" RadioModel=\"x".as_bytes()).unwrap();
        assert_eq!(a.filename.as_deref(), Some("a&b é"));
        assert_eq!(a.radio_model, None);
        // Pseudo-random bytes never panic.
        let mut s = 0x9E37_79B9u32;
        for n in 0..300 {
            let v: Vec<u8> = (0..n)
                .map(|_| {
                    s ^= s << 13;
                    s ^= s >> 17;
                    s ^= s << 5;
                    (s >> 11) as u8
                })
                .collect();
            let _ = parse_auxi(&v);
        }
    }
}
