//! F-8 / F-9: RF64 / BW64 (`ds64`, > 4 GiB) and the SDR `auxi` chunk.
//!
//! * fixtures: short derivatives of two real SDR Console 3.2 recordings (`tests/data/`): RTL-SDR
//!   8-bit (250 kHz, centre 4.5 MHz) and SDRplay RSP1 14-bit (500 kHz, centre 3.62 MHz). They keep
//!   the real header layout (ds64, 18-byte float `fmt `, UTF-16 XML `auxi`, `data` size field
//!   0xFFFFFFFF, trailing LIST/INFO chunk after the data, `ds64.sampleCount` = channels x frames)
//!   with sizes made consistent. The expected sample values were read independently with numpy
//!   (`np.frombuffer(..., '<f4')`); the data is not normalised (about +-128 and +-1400).
//! * a sparse file whose `data` chunk is larger than 4 GiB: sizes and offsets must be `u64`;
//! * edge cases of the `ds64` / `auxi` handling and every sample format inside RF64.

use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;

use sa_core::Complex32;
use sa_io::{ChannelSelection, FileProbe, SampleType, WavFile, wav_as_data};

// ---------------------------------------------------------------------------------------------
// Builders.

fn fmt(tag: u16, channels: u16, sr: u32, bits: u16, cb_size: bool) -> Vec<u8> {
    let ba = channels * bits.div_ceil(8);
    let mut f = Vec::new();
    f.extend_from_slice(&tag.to_le_bytes());
    f.extend_from_slice(&channels.to_le_bytes());
    f.extend_from_slice(&sr.to_le_bytes());
    f.extend_from_slice(&(sr * u32::from(ba)).to_le_bytes());
    f.extend_from_slice(&ba.to_le_bytes());
    f.extend_from_slice(&bits.to_le_bytes());
    if cb_size {
        f.extend_from_slice(&0u16.to_le_bytes());
    }
    f
}

/// A chunk with the declared size `declared`, padded to an even length.
fn chunk(id: &[u8; 4], declared: u32, body: &[u8]) -> Vec<u8> {
    let mut c = id.to_vec();
    c.extend_from_slice(&declared.to_le_bytes());
    c.extend_from_slice(body);
    if body.len() % 2 == 1 {
        c.push(0);
    }
    c
}

fn ds64(riff: u64, data: u64, count: u64, table: &[(&[u8; 4], u64)]) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [riff, data, count] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&(table.len() as u32).to_le_bytes());
    for (id, size) in table {
        b.extend_from_slice(*id);
        b.extend_from_slice(&size.to_le_bytes());
    }
    chunk(b"ds64", b.len() as u32, &b)
}

fn rf64_file(sig: &[u8; 4], chunks: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = chunks.concat();
    let mut out = sig.to_vec();
    out.extend_from_slice(&u32::MAX.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(&body);
    out
}

fn list_chunk() -> Vec<u8> {
    chunk(b"LIST", 12, b"INFOIART\x00\x00\x00\x00")
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn iq(w: &WavFile) -> Vec<Complex32> {
    w.read(ChannelSelection::IQ)
        .unwrap()
        .as_complex()
        .unwrap()
        .to_vec()
}

fn real(w: &WavFile) -> Vec<f32> {
    w.read(ChannelSelection::LEFT)
        .unwrap()
        .as_real()
        .unwrap()
        .to_vec()
}

fn tmp_dir(tag: &str) -> PathBuf {
    let base = std::env::var_os("SA_TEST_TMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let d = base.join(format!("sa-io-f8-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

// ---------------------------------------------------------------------------------------------
// Fixtures (real SDR Console 3.2 files, shortened).

struct Expect {
    file: &'static str,
    sample_rate: u32,
    centre: f64,
    time: &'static str,
    utc_seconds: i64,
    radio: &'static str,
    first: [[f32; 2]; 3],
    last: [[f32; 2]; 2],
    peak: f32,
    rms: f64,
}

const FIXTURES: [Expect; 2] = [
    Expect {
        file: "sdrconsole_rtl_4500kHz_250k.rf64.wav",
        sample_rate: 250_000,
        centre: 4_500_000.0,
        time: "2026-12-11T20:44:33Z",
        utc_seconds: 1_797_021_873,
        radio: "RTL Dongle USB - R820T",
        first: [[-30.38, 55.64], [-54.38, -40.36], [-40.38, -1.36]],
        last: [[14.62, 20.64], [-14.38, -40.36]],
        peak: 127.64,
        rms: 35.09,
    },
    Expect {
        file: "sdrconsole_rsp1_3620kHz_500k.rf64.wav",
        sample_rate: 500_000,
        centre: 3_620_000.0,
        time: "2026-12-11T20:49:51Z",
        utc_seconds: 1_797_022_191,
        radio: "SDRPlay RSP1",
        first: [[-207.91, 592.65], [286.34, 380.36], [313.38, 197.03]],
        last: [[238.09, 38.15], [375.32, 12.90]],
        peak: 1292.90,
        rms: 273.31,
    },
];

/// Expected values come from numpy, rounded to 0.01 (levels are ~100..1000).
fn assert_close(got: (f32, f32), want: (f32, f32), file: &str, frame: usize) {
    assert!(
        (got.0 - want.0).abs() < 6e-3 && (got.1 - want.1).abs() < 6e-3,
        "{file} frame {frame}: {got:?} vs {want:?}"
    );
}

#[test]
fn sdr_console_fixtures() {
    for e in &FIXTURES {
        let w = WavFile::open(fixture(e.file)).unwrap();
        let f = w.format();
        assert!(f.rf64, "{}", e.file);
        assert_eq!(f.chunks, vec!["ds64", "fmt ", "auxi", "data", "LIST"]);
        // fmt: IEEE float, cbSize 0 (18 bytes), stereo float32.
        assert_eq!(
            (f.raw_format_tag, f.channels, f.bits_per_sample),
            (3, 2, 32)
        );
        assert_eq!(f.sample_type, Some(SampleType::F32));
        assert_eq!(f.sample_rate, e.sample_rate);
        // data size field is 0xFFFFFFFF: the size comes from ds64; the trailing LIST chunk
        // is not samples; the wrong sampleCount (channels x frames) is ignored.
        let d = f.ds64.unwrap();
        assert_eq!(d.data_size, 25_000 * 8);
        assert_eq!(d.sample_count, 50_000);
        assert!(f.sample_count_mismatch());
        assert_eq!((f.frames, f.data_len), (25_000, 200_000));
        assert!(!f.truncated && !f.data_size_unknown);
        // The LIST/INFO chunk (more than 300 bytes) after the data is not samples.
        let len = std::fs::metadata(fixture(e.file)).unwrap().len() as usize;
        assert!(len - (f.data_offset + f.data_len) > 300);
        // auxi.
        let a = f.auxi.as_ref().unwrap();
        assert_eq!(a.center_hz, Some(e.centre));
        assert_eq!(f.center_hz(), Some(e.centre));
        assert_eq!(a.sample_rate, Some(f64::from(e.sample_rate)));
        assert_eq!(a.bits_per_sample, Some(32));
        assert_eq!(a.start_utc.as_deref(), Some(e.time));
        assert_eq!(a.utc_seconds, Some(e.utc_seconds));
        assert_eq!(a.radio_model.as_deref(), Some(e.radio));
        assert_eq!(a.software_name.as_deref(), Some("SDR Console"));
        assert_eq!(
            a.software_version.as_deref(),
            Some("Version 3.2 build 2731")
        );
        assert!(a.filename.as_deref().unwrap().ends_with("MHz.wav"));
        // Samples: not normalised.
        let x = iq(&w);
        assert_eq!(x.len(), 25_000);
        for (i, v) in e.first.iter().enumerate() {
            assert_close((x[i].re, x[i].im), (v[0], v[1]), e.file, i);
        }
        for (i, v) in e.last.iter().enumerate() {
            let k = 25_000 - 2 + i;
            assert_close((x[k].re, x[k].im), (v[0], v[1]), e.file, k);
        }
        let peak = x
            .iter()
            .flat_map(|c| [c.re.abs(), c.im.abs()])
            .fold(0.0, f32::max);
        assert!((peak - e.peak).abs() < 6e-3, "{peak} vs {}", e.peak);
        let ss: f64 = x
            .iter()
            .map(|c| f64::from(c.re).powi(2) + f64::from(c.im).powi(2))
            .sum();
        let rms = (ss / 50_000.0).sqrt();
        assert!((rms - e.rms).abs() < 1e-3 * e.rms, "{rms} vs {}", e.rms);
        // Channel reads and ranges agree.
        let re = w.read_range(ChannelSelection::LEFT, 24_999, 100).unwrap();
        assert_close(
            (re.as_real().unwrap()[0], 0.0),
            (e.last[1][0], 0.0),
            e.file,
            24_999,
        );
    }
}

#[test]
fn fixtures_probe_shows_centre_and_time() {
    let p = FileProbe::probe(&fixture(FIXTURES[0].file)).unwrap();
    assert!(p.is_wav());
    let line = p.format_line();
    assert!(line.contains("250000 Hz"), "{line}");
    assert!(line.contains("centre 4.5 MHz (4500000 Hz)"), "{line}");
    assert!(line.contains("2026-12-11T20:44:33Z"), "{line}");
    let lines = p.express_lines().join("\n");
    assert!(lines.contains("Centre frequency = 4.5 MHz"), "{lines}");
    assert!(lines.contains("Radio = RTL Dongle USB - R820T"), "{lines}");
    assert!(lines.contains("Data size = 200000"), "{lines}");
    // Opened as data (preview / Use options): data offset and length from ds64.
    let fmt = wav_as_data(match &p.kind {
        sa_io::ProbeKind::Wav(f) => f,
        k => panic!("{k:?}"),
    })
    .unwrap();
    assert_eq!(fmt.frames_in(p.file_len), 25_000);
    assert!(fmt.interleaved_iq);
}

// ---------------------------------------------------------------------------------------------
// > 4 GiB.

/// A sparse RF64 file with 9 GiB of 16-bit mono data (4.8 billion frames, more than `u32::MAX`),
/// a LIST chunk after the data (its offset is above 4 GiB) and a few real samples at both ends.
#[test]
fn rf64_data_larger_than_4_gib_sparse_file() {
    const DATA: u64 = 9 << 30;
    let dir = tmp_dir("sparse");
    let path = dir.join("big.wav");
    let mut head = rf64_file(
        b"RF64",
        &[
            ds64(0, DATA, DATA / 2, &[]),
            chunk(b"fmt ", 16, &fmt(1, 1, 48_000, 16, false)),
        ],
    );
    head.extend_from_slice(b"data");
    head.extend_from_slice(&u32::MAX.to_le_bytes());
    let data_off = head.len() as u64;
    let list = list_chunk();
    {
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(&head).unwrap();
        f.write_all(&[0x00, 0x40, 0x00, 0xC0]).unwrap(); // +0.5, -0.5
        f.seek(SeekFrom::Start(data_off + DATA - 6)).unwrap();
        f.write_all(&[0x00, 0x20, 0x00, 0x60, 0x00, 0x80]).unwrap(); // 0.25, 0.75, -1.0
        f.write_all(&list).unwrap();
    }
    assert_eq!(
        std::fs::metadata(&path).unwrap().len(),
        data_off + DATA + list.len() as u64
    );

    let w = WavFile::open(&path).unwrap();
    let f = w.format();
    assert!(f.rf64 && !f.truncated);
    assert_eq!(f.chunks, vec!["ds64", "fmt ", "data", "LIST"]);
    assert_eq!(f.frames, DATA / 2);
    assert!(f.frames > u64::from(u32::MAX));
    assert_eq!(f.data_len as u64, DATA);
    assert_eq!(f.data_offset as u64, data_off);
    assert!(!f.sample_count_mismatch());
    let head = w.read_range(ChannelSelection::LEFT, 0, 2).unwrap();
    assert_eq!(head.as_real().unwrap(), &[0.5, -0.5]);
    let tail = w
        .read_range(ChannelSelection::LEFT, f.frames - 3, 10)
        .unwrap();
    assert_eq!(tail.as_real().unwrap(), &[0.25, 0.75, -1.0]);
    // A segment that starts beyond 4 G frames (U-7 path).
    let seg = w
        .read_range(ChannelSelection::LEFT, u64::from(u32::MAX) + 10, 4)
        .unwrap();
    assert_eq!(seg.len(), 4);
    // The probe (header only) and the data description use the same 64-bit numbers.
    let p = FileProbe::probe(&path).unwrap();
    let fmt = p.default_format().unwrap();
    assert_eq!(fmt.frames_in(p.file_len), DATA / 2);
    assert!(p.format_line().contains("WAV"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Declared 64-bit sizes far beyond the file (up to `u64::MAX`) on a tiny file: clamped, flagged
/// truncated, nothing overflows or panics.
#[test]
fn rf64_huge_declared_sizes_on_tiny_file() {
    for declared in [5u64 << 30, u64::from(u32::MAX) + 1, u64::MAX - 1, u64::MAX] {
        let bytes = rf64_file(
            b"RF64",
            &[
                ds64(declared, declared, declared, &[]),
                chunk(b"fmt ", 16, &fmt(1, 1, 8000, 16, false)),
                chunk(b"data", u32::MAX, &[0, 0x40, 0, 0xC0, 0, 0]),
            ],
        );
        let w = WavFile::from_bytes(bytes).unwrap();
        assert!(w.format().truncated, "{declared}");
        assert_eq!(w.format().frames, 3);
        assert_eq!(real(&w), vec![0.5, -0.5, 0.0]);
    }
    // A huge size in the ds64 table for a chunk before the data.
    let bytes = rf64_file(
        b"RF64",
        &[
            ds64(0, 4, 2, &[(b"junk", u64::MAX)]),
            chunk(b"fmt ", 16, &fmt(1, 1, 8000, 16, false)),
            chunk(b"junk", u32::MAX, &[1, 2, 3, 4]),
            chunk(b"data", u32::MAX, &[0, 0x40, 0, 0xC0]),
        ],
    );
    // The data chunk is behind the (clamped) junk chunk: not found, but no panic.
    assert!(WavFile::from_bytes(bytes).is_err());
}

// ---------------------------------------------------------------------------------------------
// ds64 handling.

fn pcm16_rf64(chunks: Vec<Vec<u8>>) -> Vec<u8> {
    let mut all = vec![chunk(b"fmt ", 16, &fmt(1, 1, 8000, 16, false))];
    all.extend(chunks);
    rf64_file(b"RF64", &all)
}

#[test]
fn ds64_sizes_table_and_signatures() {
    let data = [0u8, 0x40, 0, 0xC0, 0, 0x20];
    // dataSize from ds64, BW64 signature, a ds64 table entry for another chunk.
    for sig in [b"RF64", b"BW64"] {
        let bytes = rf64_file(
            sig,
            &[
                ds64(0, 6, 3, &[(b"junk", 5)]),
                chunk(b"fmt ", 16, &fmt(1, 1, 8000, 16, false)),
                chunk(b"junk", u32::MAX, &[1, 2, 3, 4, 5]),
                chunk(b"data", u32::MAX, &data),
                list_chunk(),
            ],
        );
        let w = WavFile::from_bytes(bytes).unwrap();
        assert_eq!(
            w.format().chunks,
            vec!["ds64", "fmt ", "junk", "data", "LIST"]
        );
        assert_eq!(w.format().frames, 3);
        assert!(!w.format().truncated);
        assert!(!w.format().sample_count_mismatch());
        assert_eq!(real(&w), vec![0.5, -0.5, 0.25]);
    }
    // ds64 dataSize shorter than the data present: only dataSize frames; the rest is no samples.
    let bytes = pcm16_rf64(vec![ds64(0, 4, 2, &[]), chunk(b"data", u32::MAX, &data)]);
    // (ds64 after fmt: still honoured because it precedes data)
    let w = WavFile::from_bytes(bytes).unwrap();
    assert_eq!(real(&w), vec![0.5, -0.5]);
    // dataSize not a multiple of the block align: whole frames only.
    let bytes = pcm16_rf64(vec![ds64(0, 5, 2, &[]), chunk(b"data", u32::MAX, &data)]);
    assert_eq!(WavFile::from_bytes(bytes).unwrap().format().frames, 2);
    // The data size field wins when it is not 0xFFFFFFFF, whatever ds64 says.
    let bytes = pcm16_rf64(vec![ds64(0, 2, 1, &[]), chunk(b"data", 6, &data)]);
    assert_eq!(WavFile::from_bytes(bytes).unwrap().format().frames, 3);
}

#[test]
fn ds64_truncated_missing_or_zero() {
    let data = [0u8, 0x40, 0, 0xC0];
    // truncated ds64 (20 bytes): ignored, data clamped to the file and flagged.
    let bytes = pcm16_rf64(vec![
        chunk(b"ds64", 20, &[0u8; 20]),
        chunk(b"data", u32::MAX, &data),
    ]);
    let w = WavFile::from_bytes(bytes).unwrap();
    assert!(w.format().ds64.is_none() && w.format().rf64);
    assert!(w.format().truncated);
    assert_eq!(real(&w), vec![0.5, -0.5]);
    // ds64 cut off by the end of the file in the middle of a table entry.
    let mut bytes = rf64_file(b"RF64", &[ds64(0, 4, 2, &[(b"junk", 5)])]);
    bytes.truncate(bytes.len() - 6);
    assert!(WavFile::from_bytes(bytes).is_err()); // no fmt / data: error, no panic
    // ds64 missing.
    let bytes = pcm16_rf64(vec![chunk(b"data", u32::MAX, &data)]);
    let w = WavFile::from_bytes(bytes).unwrap();
    assert!(w.format().ds64.is_none() && w.format().truncated);
    assert_eq!(real(&w), vec![0.5, -0.5]);
    // ds64 dataSize 0 with a 0xFFFFFFFF size field: same as missing.
    let bytes = pcm16_rf64(vec![ds64(0, 0, 0, &[]), chunk(b"data", u32::MAX, &data)]);
    assert_eq!(real(&WavFile::from_bytes(bytes).unwrap()), vec![0.5, -0.5]);
    // ds64 dataSize larger than the file (truncated recording): clamped to the file length.
    let bytes = pcm16_rf64(vec![
        ds64(0, 1 << 40, 1 << 39, &[]),
        chunk(b"data", u32::MAX, &data),
    ]);
    let w = WavFile::from_bytes(bytes).unwrap();
    assert!(w.format().truncated);
    assert_eq!(w.format().frames, 2);
    // Plain RIFF with a 0xFFFFFFFF data size (streamed): the existing clamp.
    let mut bytes = pcm16_rf64(vec![chunk(b"data", u32::MAX, &data)]);
    bytes[0..4].copy_from_slice(b"RIFF");
    let w = WavFile::from_bytes(bytes).unwrap();
    assert!(!w.format().rf64 && w.format().truncated);
    assert_eq!(real(&w), vec![0.5, -0.5]);
}

#[test]
fn odd_chunks_and_garbage_after_data() {
    // Odd-size auxi (ASCII XML) and odd-size data followed by a LIST: padding respected.
    let xml = br#"<Definition RadioCenterFreq="7100000"/>"#;
    assert_eq!(xml.len() % 2, 1);
    let bytes = rf64_file(
        b"RF64",
        &[
            ds64(0, 3, 3, &[]),
            chunk(b"fmt ", 16, &fmt(1, 1, 8000, 8, false)),
            chunk(b"auxi", xml.len() as u32, xml),
            chunk(b"data", u32::MAX, &[0, 128, 192]),
            list_chunk(),
        ],
    );
    let w = WavFile::from_bytes(bytes).unwrap();
    assert_eq!(
        w.format().chunks,
        vec!["ds64", "fmt ", "auxi", "data", "LIST"]
    );
    assert_eq!(w.format().center_hz(), Some(7_100_000.0));
    assert_eq!(real(&w), vec![-1.0, 0.0, 0.5]);

    // Garbage after the data (shorter than a chunk header, then a bogus chunk): never samples.
    for tail in [
        &b"xyz"[..],
        &[0xFF; 11][..],
        &b"LIST\xff\xff\xff\x7fjunk"[..],
        &[0u8; 64][..],
    ] {
        let mut bytes = pcm16_rf64(vec![
            ds64(0, 4, 2, &[]),
            chunk(b"data", u32::MAX, &[0, 0x40, 0, 0xC0]),
        ]);
        bytes.extend_from_slice(tail);
        let w = WavFile::from_bytes(bytes).unwrap();
        assert_eq!(real(&w), vec![0.5, -0.5], "tail {tail:?}");
        assert!(!w.format().truncated);
    }
}

#[test]
fn auxi_larger_than_the_file_or_garbled() {
    let xml = utf16(r#"<Definition RadioCenterFreq="7100000" UTC="01-02-2025 03:04:05"/>"#);
    // auxi declares more than the file holds: no data chunk behind it -> an error, no panic.
    let bytes = rf64_file(
        b"RF64",
        &[
            ds64(0, 4, 2, &[]),
            chunk(b"fmt ", 16, &fmt(1, 1, 8000, 16, false)),
            chunk(b"auxi", 0x7a4, &xml),
        ],
    );
    let err = WavFile::from_bytes(bytes).unwrap_err();
    assert!(err.to_string().contains("data"), "{err}");
    // Huge declared size, in the middle of the file.
    let bytes = pcm16_rf64(vec![
        chunk(b"auxi", u32::MAX, &xml),
        chunk(b"data", 4, &[0; 4]),
    ]);
    assert!(WavFile::from_bytes(bytes).is_err());
    // A valid auxi that is cut inside its XML: the file stays readable (data first), the
    // partial attributes are still used.
    let w = WavFile::from_bytes(rf64_file(
        b"RF64",
        &[
            chunk(b"fmt ", 16, &fmt(1, 1, 8000, 16, false)),
            chunk(b"data", 4, &[0, 0x40, 0, 0xC0]),
            chunk(b"auxi", 0x7a4, &xml[..60]),
        ],
    ))
    .unwrap();
    assert_eq!(w.format().center_hz(), None); // after the data: not read, no panic
    // Binary auxi (SpectraVue/HDSDR layout) and garbage: no AuxiInfo, still a valid WAV.
    for payload in [vec![0u8; 164], vec![0xFF; 7], vec![]] {
        let w = WavFile::from_bytes(rf64_file(
            b"RIFF",
            &[
                chunk(b"fmt ", 16, &fmt(1, 1, 8000, 16, false)),
                chunk(b"auxi", payload.len() as u32, &payload),
                chunk(b"data", 4, &[0, 0x40, 0, 0xC0]),
            ],
        ))
        .unwrap();
        assert!(w.format().auxi.is_none());
        assert_eq!(real(&w), vec![0.5, -0.5]);
    }
    // auxi before the data in a plain RIFF works too (any SDR program that writes it).
    let w = WavFile::from_bytes(rf64_file(
        b"RIFF",
        &[
            chunk(b"fmt ", 16, &fmt(1, 2, 48_000, 16, false)),
            chunk(b"auxi", xml.len() as u32, &xml),
            chunk(b"data", 4, &[0, 0x40, 0, 0xC0]),
        ],
    ))
    .unwrap();
    assert_eq!(w.format().center_hz(), Some(7_100_000.0));
    assert_eq!(w.format().start_utc(), Some("2025-02-01T03:04:05Z"));
    // The fmt chunk's rate wins when auxi disagrees.
    let xml = br#"<Definition SampleRate="96000" RadioCenterFreq="1"/>"#;
    let w = WavFile::from_bytes(rf64_file(
        b"RIFF",
        &[
            chunk(b"fmt ", 16, &fmt(1, 1, 48_000, 16, false)),
            chunk(b"auxi", xml.len() as u32, xml),
            chunk(b"data", 2, &[0, 0]),
        ],
    ))
    .unwrap();
    assert_eq!(w.format().sample_rate, 48_000);
    assert_eq!(
        w.format().auxi.as_ref().unwrap().sample_rate,
        Some(96_000.0)
    );
    assert_eq!(
        w.read_signal(ChannelSelection::LEFT)
            .unwrap()
            .info
            .sample_rate,
        48_000.0
    );
}

#[test]
fn every_sample_format_in_rf64() {
    // (tag, bits, data bytes, expected values), with an 18-byte fmt (cbSize 0) for floats.
    let f32b = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let f64b = |v: &[f64]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let cases: Vec<(u16, u16, Vec<u8>, Vec<f32>)> = vec![
        (1, 8, vec![0, 128, 192], vec![-1.0, 0.0, 0.5]),
        (
            1,
            16,
            vec![0, 0x40, 0, 0xC0, 0, 0x20],
            vec![0.5, -0.5, 0.25],
        ),
        (
            1,
            24,
            vec![0, 0, 0x40, 0, 0, 0xC0, 0, 0, 0x20],
            vec![0.5, -0.5, 0.25],
        ),
        (
            1,
            32,
            [1i32 << 30, -(1 << 30), 1 << 29]
                .iter()
                .flat_map(|x| x.to_le_bytes())
                .collect(),
            vec![0.5, -0.5, 0.25],
        ),
        (
            3,
            32,
            f32b(&[0.5, -127.25, 1400.5]),
            vec![0.5, -127.25, 1400.5],
        ),
        (
            3,
            64,
            f64b(&[0.5, -127.25, 1400.5]),
            vec![0.5, -127.25, 1400.5],
        ),
    ];
    for (tag, bits, data, want) in cases {
        for cb in [false, true] {
            if cb && tag == 1 {
                continue;
            }
            let bytes = rf64_file(
                b"RF64",
                &[
                    // wrong sampleCount (values, not frames) as SDR Console writes it
                    ds64(0, data.len() as u64, 2 * want.len() as u64, &[]),
                    chunk(
                        b"fmt ",
                        if cb { 18 } else { 16 },
                        &fmt(tag, 1, 8000, bits, cb),
                    ),
                    chunk(b"data", u32::MAX, &data),
                    list_chunk(),
                ],
            );
            let w = WavFile::from_bytes(bytes).unwrap();
            assert_eq!(w.format().frames, 3, "tag {tag} bits {bits}");
            assert!(!w.format().truncated);
            assert!(w.format().sample_count_mismatch());
            assert_eq!(real(&w), want, "tag {tag} bits {bits}");
        }
    }
    // Stereo float32 as I/Q.
    let data: Vec<u8> = [1.0f32, -2.0, 3.0, -4.0]
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    let bytes = rf64_file(
        b"RF64",
        &[
            ds64(0, 16, 4, &[]),
            chunk(b"fmt ", 18, &fmt(3, 2, 250_000, 32, true)),
            chunk(b"data", u32::MAX, &data),
        ],
    );
    let w = WavFile::from_bytes(bytes).unwrap();
    assert_eq!(
        iq(&w),
        vec![Complex32::new(1.0, -2.0), Complex32::new(3.0, -4.0)]
    );
}

#[test]
fn corrupted_rf64_never_panics() {
    let good = rf64_file(
        b"RF64",
        &[
            ds64(0, 8, 4, &[(b"junk", 3)]),
            chunk(b"fmt ", 18, &fmt(3, 2, 8000, 32, true)),
            chunk(b"auxi", 40, &utf16("<Definition UTC=\"1-1\"/>")),
            chunk(b"data", u32::MAX, &[0, 0, 0x80, 0x3f, 0, 0, 0, 0x40]),
            list_chunk(),
        ],
    );
    let mut s = 0x2545_F491u32;
    for _ in 0..4000 {
        let mut b = good.clone();
        for _ in 0..4 {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let i = s as usize % b.len();
            b[i] = (s >> 8) as u8;
        }
        b.truncate((s as usize >> 3) % (b.len() + 1));
        if let Ok(w) = WavFile::from_bytes(b) {
            let _ = w.read(ChannelSelection::IQ);
            let _ = w.read(ChannelSelection::LEFT);
        }
    }
}
