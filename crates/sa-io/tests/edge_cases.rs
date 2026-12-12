//! Edge cases for the WAV/RAW readers and the WAV writer (F-1, F-2, F-3, F-4, E-1).

use std::ops::ControlFlow;
use std::path::PathBuf;

use sa_core::{Complex32, Samples, SignalKind};
use sa_io::wav::{PROGRESS_BLOCK, parse_wav};
use sa_io::{
    ChannelSelection, Endianness, Error, RawFile, RawFormat, SampleType, WavFile, WavSampleFormat,
    decode_raw, write_wav, write_wav_file,
};

// ---------------------------------------------------------------------------------------------
// Helpers: hand-built RIFF files.

const KS_TAIL: [u8; 14] = [
    0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

fn fmt16(tag: u16, channels: u16, sr: u32, block_align: u16, bits: u16) -> Vec<u8> {
    let mut f = Vec::new();
    f.extend_from_slice(&tag.to_le_bytes());
    f.extend_from_slice(&channels.to_le_bytes());
    f.extend_from_slice(&sr.to_le_bytes());
    f.extend_from_slice(&(sr.wrapping_mul(u32::from(block_align))).to_le_bytes());
    f.extend_from_slice(&block_align.to_le_bytes());
    f.extend_from_slice(&bits.to_le_bytes());
    f
}

fn fmt_pcm(tag: u16, channels: u16, sr: u32, bits: u16) -> Vec<u8> {
    fmt16(tag, channels, sr, channels * bits.div_ceil(8), bits)
}

fn fmt_ext(
    sub: u16,
    channels: u16,
    sr: u32,
    bits: u16,
    valid: u16,
    guid_tail: &[u8; 14],
) -> Vec<u8> {
    let mut f = fmt_pcm(0xFFFE, channels, sr, bits);
    f.extend_from_slice(&22u16.to_le_bytes());
    f.extend_from_slice(&valid.to_le_bytes());
    f.extend_from_slice(&3u32.to_le_bytes());
    f.extend_from_slice(&sub.to_le_bytes());
    f.extend_from_slice(guid_tail);
    f
}

/// Chunk with an explicit declared size (may differ from the body length) and optional pad.
fn chunk(id: &[u8; 4], declared: u32, body: &[u8], pad: bool) -> Vec<u8> {
    let mut c = id.to_vec();
    c.extend_from_slice(&declared.to_le_bytes());
    c.extend_from_slice(body);
    if pad && body.len() % 2 == 1 {
        c.push(0);
    }
    c
}

fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = chunks.concat();
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(&body);
    out
}

fn wav(fmt: &[u8], data: &[u8]) -> Vec<u8> {
    riff(&[
        chunk(b"fmt ", fmt.len() as u32, fmt, true),
        chunk(b"data", data.len() as u32, data, true),
    ])
}

fn real(w: &WavFile, c: u16) -> Vec<f32> {
    w.read(ChannelSelection::Single(c))
        .unwrap()
        .as_real()
        .unwrap()
        .to_vec()
}

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sa-io-edge-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

// ---------------------------------------------------------------------------------------------
// WAV structure edge cases.

#[test]
fn zero_length_data_chunk() {
    for (bits, ch) in [(8u16, 1u16), (16, 2), (24, 1), (32, 2)] {
        let w = WavFile::from_bytes(wav(&fmt_pcm(1, ch, 8000, bits), &[])).unwrap();
        assert_eq!(w.format().frames, 0);
        assert_eq!(w.format().duration_secs(), 0.0);
        assert!(!w.format().truncated);
        assert!(w.read(ChannelSelection::LEFT).unwrap().is_empty());
        let mut calls = Vec::new();
        let sig = w
            .read_signal_with_progress(ChannelSelection::LEFT, &mut |f| {
                calls.push(f);
                ControlFlow::Continue(())
            })
            .unwrap();
        assert_eq!(sig.info.len, 0);
        assert_eq!(calls, vec![1.0]);
        if ch == 2 {
            let s = w.read_signal(ChannelSelection::IQ).unwrap();
            assert_eq!(s.info.len, 0);
            // An empty I/Q selection is still reported as complex (F-4).
            assert_eq!(s.info.kind, SignalKind::Complex, "{bits}-bit empty I/Q");
        }
    }
}

#[test]
fn one_frame_files() {
    let w = WavFile::from_bytes(wav(&fmt_pcm(1, 1, 8000, 16), &(-32768i16).to_le_bytes())).unwrap();
    assert_eq!(w.format().frames, 1);
    assert_eq!(real(&w, 0), vec![-1.0]);
    assert_eq!(w.read_signal(ChannelSelection::LEFT).unwrap().info.len, 1);

    // Stereo 24-bit single frame: L = max, R = min.
    let data = [0xFF, 0xFF, 0x7F, 0x00, 0x00, 0x80];
    let w = WavFile::from_bytes(wav(&fmt_pcm(1, 2, 8000, 24), &data)).unwrap();
    assert_eq!(w.format().frames, 1);
    let iq = w.read(ChannelSelection::IQ).unwrap();
    assert_eq!(
        iq.as_complex().unwrap(),
        &[Complex32::new(8_388_607.0 / 8_388_608.0, -1.0)]
    );
    // A partial frame only (3 of 6 bytes) → 0 frames, no panic.
    let w = WavFile::from_bytes(wav(&fmt_pcm(1, 2, 8000, 24), &data[..3])).unwrap();
    assert_eq!(w.format().frames, 0);
    assert!(w.read(ChannelSelection::IQ).unwrap().is_empty());
}

#[test]
fn odd_data_size_with_pad_then_trailing_chunk() {
    // 3 bytes of 8-bit PCM + pad byte + LIST chunk after data.
    let bytes = riff(&[
        chunk(b"fmt ", 16, &fmt_pcm(1, 1, 8000, 8), true),
        chunk(b"data", 3, &[0, 128, 255], true),
        chunk(b"LIST", 4, b"INFO", true),
    ]);
    let w = WavFile::from_bytes(bytes).unwrap();
    assert_eq!(w.format().chunks, vec!["fmt ", "data", "LIST"]);
    assert_eq!(w.format().frames, 3);
    assert_eq!(real(&w, 0), vec![-1.0, 0.0, 127.0 / 128.0]);

    // Writer that forgot the pad byte, data is the last chunk: still fine.
    let bytes = riff(&[
        chunk(b"fmt ", 16, &fmt_pcm(1, 1, 8000, 8), true),
        chunk(b"data", 3, &[0, 128, 255], false),
    ]);
    let w = WavFile::from_bytes(bytes).unwrap();
    assert_eq!(w.format().frames, 3);
    assert!(!w.format().truncated);

    // 24-bit mono, 3 frames = 9 bytes (odd) + pad, then a junk chunk.
    let mut d = Vec::new();
    for x in [1i32 << 22, -(1 << 22), 0] {
        d.extend_from_slice(&x.to_le_bytes()[..3]);
    }
    let bytes = riff(&[
        chunk(b"fmt ", 16, &fmt_pcm(1, 1, 8000, 24), true),
        chunk(b"data", 9, &d, true),
        chunk(b"junk", 1, &[9], true),
    ]);
    let w = WavFile::from_bytes(bytes).unwrap();
    assert_eq!(real(&w, 0), vec![0.5, -0.5, 0.0]);
    assert_eq!(w.format().chunks, vec!["fmt ", "data", "junk"]);
}

#[test]
fn huge_declared_sizes_on_small_file() {
    // data declared as u32::MAX, only 4 bytes present → clamped, flagged truncated.
    let bytes = riff(&[
        chunk(b"fmt ", 16, &fmt_pcm(1, 1, 8000, 16), true),
        chunk(b"data", u32::MAX, &[0, 0x40, 0, 0xC0], false),
    ]);
    let w = WavFile::from_bytes(bytes).unwrap();
    assert!(w.format().truncated);
    assert_eq!(w.format().frames, 2);
    assert_eq!(real(&w, 0), vec![0.5, -0.5]);

    // Unknown chunk before data declares u32::MAX → data never found → error, no hang.
    let bytes = riff(&[
        chunk(b"fmt ", 16, &fmt_pcm(1, 1, 8000, 16), true),
        chunk(b"junk", u32::MAX, &[1, 2, 3], false),
        chunk(b"data", 2, &[0, 0], true),
    ]);
    assert!(matches!(
        WavFile::from_bytes(bytes),
        Err(Error::InvalidWav(_))
    ));

    // fmt declares u32::MAX: body is clamped, but then there is no data chunk.
    let bytes = riff(&[chunk(b"fmt ", u32::MAX, &fmt_pcm(1, 1, 8000, 16), false)]);
    assert!(WavFile::from_bytes(bytes).is_err());

    // u32::MAX - 1 (even → pad arithmetic must not overflow) followed by nothing.
    let bytes = riff(&[
        chunk(b"fmt ", 16, &fmt_pcm(1, 1, 8000, 16), true),
        chunk(b"LIST", u32::MAX - 1, &[], false),
    ]);
    assert!(WavFile::from_bytes(bytes).is_err());

    // RIFF size field u32::MAX is ignored.
    let mut bytes = wav(&fmt_pcm(1, 1, 8000, 16), &[0, 0x40]);
    bytes[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(real(&WavFile::from_bytes(bytes).unwrap(), 0), vec![0.5]);
}

#[test]
fn only_fmt_chunk() {
    let bytes = riff(&[chunk(b"fmt ", 16, &fmt_pcm(1, 1, 8000, 16), true)]);
    let err = WavFile::from_bytes(bytes).unwrap_err();
    assert!(matches!(err, Error::InvalidWav(_)), "{err}");
    assert!(err.to_string().contains("data"), "{err}");
    // Only the RIFF/WAVE header, no chunks at all.
    assert!(WavFile::from_bytes(riff(&[])).is_err());
    // Trailing garbage shorter than a chunk header after fmt.
    let mut bytes = riff(&[chunk(b"fmt ", 16, &fmt_pcm(1, 1, 8000, 16), true)]);
    bytes.extend_from_slice(b"dat");
    assert!(WavFile::from_bytes(bytes).is_err());
}

#[test]
fn rf64_without_ds64_reads_when_sizes_are_real() {
    // F-8: RF64 is supported (see f8_rf64_auxi.rs); one without ds64 but with real chunk sizes
    // still reads, and the container is reported.
    let mut bytes = wav(&fmt_pcm(1, 1, 8000, 16), &[0, 0x40]);
    bytes[0..4].copy_from_slice(b"RF64");
    let w = WavFile::from_bytes(bytes).unwrap();
    assert!(w.format().rf64 && w.format().ds64.is_none());
    assert_eq!(real(&w, 0), vec![0.5]);
}

#[test]
fn extensible_valid_bits_variants() {
    // 12 valid bits in a 16-bit container: decoded by container size.
    let d = 0x4000i16.to_le_bytes();
    let w = WavFile::from_bytes(wav(&fmt_ext(1, 1, 8000, 16, 12, &KS_TAIL), &d)).unwrap();
    assert_eq!(w.format().valid_bits, Some(12));
    assert_eq!(w.format().sample_type, Some(SampleType::I16));
    assert_eq!(real(&w, 0), vec![0.5]);

    // valid bits 0 → treated as "not given".
    let w = WavFile::from_bytes(wav(&fmt_ext(1, 1, 8000, 16, 0, &KS_TAIL), &d)).unwrap();
    assert_eq!(w.format().valid_bits, None);
    assert_eq!(real(&w, 0), vec![0.5]);

    // Mismatched: valid bits (32) larger than the container (16). Must not panic; if accepted,
    // samples are decoded by the container size.
    match WavFile::from_bytes(wav(&fmt_ext(1, 1, 8000, 16, 32, &KS_TAIL), &d)) {
        Ok(w) => assert_eq!(real(&w, 0), vec![0.5]),
        Err(e) => assert!(matches!(e, Error::InvalidWav(_)), "{e}"),
    }

    // 24 valid bits in 32-bit float container (nonsense) → still float32 by container.
    let d = 0.25f32.to_le_bytes();
    let w = WavFile::from_bytes(wav(&fmt_ext(3, 1, 8000, 32, 24, &KS_TAIL), &d)).unwrap();
    assert_eq!(real(&w, 0), vec![0.25]);

    // Extensible 8-bit unsigned and 64-bit float.
    let w = WavFile::from_bytes(wav(&fmt_ext(1, 1, 8000, 8, 8, &KS_TAIL), &[64, 192])).unwrap();
    assert_eq!(real(&w, 0), vec![-0.5, 0.5]);
    let w = WavFile::from_bytes(wav(
        &fmt_ext(3, 1, 8000, 64, 64, &KS_TAIL),
        &(-0.125f64).to_le_bytes(),
    ))
    .unwrap();
    assert_eq!(real(&w, 0), vec![-0.125]);

    // Non-standard sub-format GUID → reported as unknown, decode errors.
    let mut tail = KS_TAIL;
    tail[13] ^= 0xFF;
    let w = WavFile::from_bytes(wav(&fmt_ext(1, 1, 8000, 16, 16, &tail), &[0, 0])).unwrap();
    assert_eq!(w.format().sample_type, None);
    assert!(matches!(
        w.read(ChannelSelection::LEFT),
        Err(Error::UnsupportedFormat { .. })
    ));

    // Extensible wrapping A-law → codec name from sub-format.
    let w = WavFile::from_bytes(wav(&fmt_ext(6, 1, 8000, 8, 8, &KS_TAIL), &[1, 2])).unwrap();
    assert_eq!(w.format().codec, "A-law");
    assert!(w.read(ChannelSelection::LEFT).is_err());
}

#[test]
fn compressed_wav_info_and_decode_error() {
    // (tag, bits, block_align, extra fmt bytes, expected codec substring)
    let cases: &[(u16, u16, u16, &[u8], &str)] = &[
        (0x0006, 8, 1, &[], "A-law"),
        (0x0007, 8, 1, &[], "law"),
        (0x0011, 4, 256, &[2, 0, 0xF9, 0x01], "IMA ADPCM"),
        (
            0x0002,
            4,
            256,
            &[32, 0, 0xF4, 0x01, 7, 0],
            "Microsoft ADPCM",
        ),
        (0x0031, 0, 65, &[2, 0, 0x40, 0x01], "GSM"),
        (
            0x0055,
            0,
            1,
            &[12, 0, 1, 0, 2, 0, 0, 0, 0x5A, 0x01, 1, 0, 0x71, 0x05],
            "Layer 3",
        ),
        (0x0050, 0, 1, &[], "MPEG"),
        (0xFFFF, 16, 2, &[], "0xFFFF"),
        (0x0003, 16, 2, &[], "IEEE float"), // float16: unsupported
        (0x0003, 24, 3, &[], "IEEE float"), // float24: unsupported
        (0x0001, 40, 5, &[], "PCM"),        // 40-bit PCM: unsupported
        (0x0001, 0, 1, &[], "PCM"),         // 0-bit PCM
    ];
    let dir = tmp_dir("compressed");
    for &(tag, bits, ba, extra, name) in cases {
        let mut f = fmt16(tag, 1, 8000, ba, bits);
        if !extra.is_empty() {
            f.extend_from_slice(extra);
        }
        let data = vec![0x55u8; 1000];
        let bytes = wav(&f, &data);
        let w = WavFile::from_bytes(bytes.clone())
            .unwrap_or_else(|e| panic!("tag 0x{tag:04X}: header must parse for info: {e}"));
        let fm = w.format();
        assert!(
            fm.codec.contains(name),
            "tag 0x{tag:04X}: codec {:?}",
            fm.codec
        );
        assert_eq!(fm.sample_type, None, "tag 0x{tag:04X}");
        assert_eq!(fm.frames, u64::from(1000 / ba), "tag 0x{tag:04X}");
        let sel = ChannelSelection::LEFT;
        let e = w.read(sel).unwrap_err();
        assert!(
            matches!(e, Error::UnsupportedFormat { tag: t, .. } if t == tag),
            "tag 0x{tag:04X}: {e}"
        );
        assert!(w.read_signal(sel).is_err());
        assert!(w.read_range(sel, 0, 10).is_err());
        assert!(w.read_channel_range(0, 0, 10).is_err());
        // Also through a real file path (info path used by the CLI/app).
        let p = dir.join(format!("c{tag:04x}_{bits}.wav"));
        std::fs::write(&p, &bytes).unwrap();
        let w = WavFile::open(&p).unwrap();
        assert!(w.read_signal(ChannelSelection::LEFT).is_err());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn iq_selection_channel_checks() {
    let w = WavFile::from_bytes(wav(&fmt_pcm(1, 2, 8000, 16), &[0; 8])).unwrap();
    for sel in [
        ChannelSelection::Iq { i: 5, q: 0 },
        ChannelSelection::Iq { i: 0, q: 2 },
        ChannelSelection::Single(2),
    ] {
        assert!(
            matches!(
                w.read(sel),
                Err(Error::ChannelOutOfRange { channels: 2, .. })
            ),
            "{sel:?}"
        );
    }
    // Swapped I/Q (R as I, L as Q) is a legal selection.
    let mut d = Vec::new();
    for v in [100i16, -200, 300, -400] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    let w = WavFile::from_bytes(wav(&fmt_pcm(1, 2, 8000, 16), &d)).unwrap();
    let s = w.read(ChannelSelection::Iq { i: 1, q: 0 }).unwrap();
    assert_eq!(
        s.as_complex().unwrap(),
        &[
            Complex32::new(-200.0 / 32768.0, 100.0 / 32768.0),
            Complex32::new(-400.0 / 32768.0, 300.0 / 32768.0)
        ]
    );
}

#[test]
fn blockwise_iq_read_across_progress_blocks() {
    // Stereo I/Q spanning more than one progress block: values continuous across the boundary.
    let n = PROGRESS_BLOCK as usize + 3;
    let mut d = Vec::with_capacity(n * 4);
    for k in 0..n {
        d.extend_from_slice(&((k % 32768) as i16).to_le_bytes());
        d.extend_from_slice(&(-((k % 32768) as i16)).to_le_bytes());
    }
    let w = WavFile::from_bytes(wav(&fmt_pcm(1, 2, 2_000_000, 16), &d)).unwrap();
    let mut calls = Vec::new();
    let s = w
        .read_signal_with_progress(ChannelSelection::IQ, &mut |f| {
            calls.push(f);
            ControlFlow::Continue(())
        })
        .unwrap();
    assert_eq!(s.info.len, n);
    assert_eq!(s.info.kind, SignalKind::Complex);
    assert_eq!(s.info.sample_rate, 2_000_000.0);
    assert_eq!(calls.len(), 2);
    assert!(calls.windows(2).all(|w| w[0] <= w[1]));
    let c = s.samples.as_complex().unwrap();
    for k in [
        0,
        PROGRESS_BLOCK as usize - 1,
        PROGRESS_BLOCK as usize,
        n - 1,
    ] {
        let x = (k % 32768) as f32 / 32768.0;
        assert_eq!(c[k], Complex32::new(x, -x), "frame {k}");
    }
    // Cancel after the first block.
    let mut seen = 0;
    let r = w.read_signal_with_progress(ChannelSelection::IQ, &mut |_| {
        seen += 1;
        ControlFlow::Break(())
    });
    assert!(matches!(r, Err(Error::Cancelled)));
    assert_eq!(seen, 1);
}

// ---------------------------------------------------------------------------------------------
// RAW (F-3).

fn raw_fmt(t: SampleType, e: Endianness, iq: bool) -> RawFormat {
    RawFormat {
        sample_type: t,
        endianness: e,
        interleaved_iq: iq,
        sample_rate: 48_000.0,
        ..RawFormat::default()
    }
}

#[test]
fn raw_iq_with_odd_sample_count() {
    // 5 i16 values interleaved as I/Q → 2 complete pairs, the lone 5th value is dropped.
    let mut b = Vec::new();
    for v in [16384i16, -16384, 8192, -8192, 32767] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    let s = decode_raw(&b, &raw_fmt(SampleType::I16, Endianness::Little, true)).unwrap();
    assert_eq!(
        s.as_complex().unwrap(),
        &[Complex32::new(0.5, -0.5), Complex32::new(0.25, -0.25)]
    );
    // Same through a file.
    let dir = tmp_dir("rawodd");
    let p = dir.join("odd.c16");
    std::fs::write(&p, &b).unwrap();
    let f = RawFile::open(&p, raw_fmt(SampleType::I16, Endianness::Little, true)).unwrap();
    assert_eq!(f.frames(), 2);
    assert_eq!(f.file_len(), 10);
    let sig = f.read_signal().unwrap();
    assert_eq!(sig.info.len, 2);
    assert_eq!(sig.info.kind, SignalKind::Complex);
    assert_eq!(f.read().unwrap(), sig.samples);
    drop(f); // Windows cannot delete a file with a live mapping.
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn raw_length_not_multiple_of_frame_size() {
    let bytes: Vec<u8> = (0..13u8).collect();
    for t in SampleType::ALL {
        for iq in [false, true] {
            for e in [Endianness::Little, Endianness::Big] {
                let fmt = raw_fmt(t, e, iq);
                let s = decode_raw(&bytes, &fmt).unwrap();
                assert_eq!(s.len(), 13 / fmt.frame_bytes(), "{t} iq={iq}");
                assert_eq!(s.kind() == SignalKind::Complex, iq);
            }
        }
    }
    // Shorter than one frame: empty signal, kind still matches the requested format.
    let s = decode_raw(
        &[1, 2, 3],
        &raw_fmt(SampleType::F32, Endianness::Little, true),
    )
    .unwrap();
    assert!(s.is_empty());
    assert_eq!(s.kind(), SignalKind::Complex);

    let dir = tmp_dir("rawlen");
    let p = dir.join("x.bin");
    std::fs::write(&p, &bytes).unwrap();
    let f = RawFile::open(&p, raw_fmt(SampleType::F64, Endianness::Big, false)).unwrap();
    assert_eq!(f.frames(), 1);
    assert_eq!(f.read_signal().unwrap().info.len, 1);
    assert_eq!(f.read_range(0, u64::MAX).unwrap().len(), 1);
    assert!(f.read_range(u64::MAX, u64::MAX).unwrap().is_empty());
    drop(f); // Shadowing would keep the mapping alive until the end of the test.
    let f = RawFile::open(&p, raw_fmt(SampleType::F64, Endianness::Big, true)).unwrap();
    assert_eq!(f.frames(), 0);
    let sig = f.read_signal().unwrap();
    assert_eq!(sig.info.len, 0);
    assert_eq!(
        sig.info.kind,
        SignalKind::Complex,
        "empty RAW I/Q signal kind"
    );
    drop(f); // Windows cannot delete a file with a live mapping.
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn raw_known_values_all_types_both_endians() {
    // Hand-encoded reference bytes (independent of sa-io's encoder).
    let cases: &[(SampleType, &[u8], &[u8], f32)] = &[
        (SampleType::U8, &[0xC0], &[0xC0], 0.5),
        (SampleType::I8, &[0xC0], &[0xC0], -0.5),
        (SampleType::I16, &[0x00, 0xA0], &[0xA0, 0x00], -0.75),
        (
            SampleType::I24,
            &[0x00, 0x00, 0x20],
            &[0x20, 0x00, 0x00],
            0.25,
        ),
        (SampleType::I32, &[0, 0, 0, 0xE0], &[0xE0, 0, 0, 0], -0.25),
        (
            SampleType::F32,
            &[0x00, 0x00, 0x80, 0x3E],
            &[0x3E, 0x80, 0x00, 0x00],
            0.25,
        ),
        (
            SampleType::F64,
            &[0, 0, 0, 0, 0, 0, 0xE8, 0xBF],
            &[0xBF, 0xE8, 0, 0, 0, 0, 0, 0],
            -0.75,
        ),
    ];
    for &(t, le, be, want) in cases {
        for (e, b) in [(Endianness::Little, le), (Endianness::Big, be)] {
            let s = decode_raw(b, &raw_fmt(t, e, false)).unwrap();
            assert_eq!(s.as_real().unwrap(), &[want], "{t} {e:?}");
            let mut two = b.to_vec();
            two.extend_from_slice(b);
            let s = decode_raw(&two, &raw_fmt(t, e, true)).unwrap();
            assert_eq!(
                s.as_complex().unwrap(),
                &[Complex32::new(want, want)],
                "{t} {e:?} I/Q"
            );
        }
    }
}

#[test]
fn raw_extreme_sample_rates() {
    for sr in [8000.0, 1.0, 0.5, 100e6, 2.4e9] {
        let fmt = RawFormat {
            sample_rate: sr,
            ..RawFormat::default()
        };
        let dir = tmp_dir("rawsr");
        let p = dir.join("x.raw");
        std::fs::write(&p, [0u8; 8]).unwrap();
        let sig = RawFile::open(&p, fmt).unwrap().read_signal().unwrap();
        assert_eq!(sig.info.sample_rate, sr);
        assert_eq!(sig.info.len, 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    let bad = RawFormat {
        sample_rate: -8000.0,
        ..RawFormat::default()
    };
    assert!(matches!(
        RawFile::open("/nonexistent/whatever", bad),
        Err(Error::InvalidParameter(_))
    ));
    assert!(matches!(
        RawFile::open("/nonexistent/whatever", RawFormat::default()),
        Err(Error::Io(_))
    ));
}

// ---------------------------------------------------------------------------------------------
// Writer (E-1).

#[test]
fn writer_extreme_sample_rates_do_not_panic() {
    // WAV byte-rate field = SR × block_align must not overflow (SR up to u32::MAX is accepted).
    let s: Samples = vec![Complex32::new(0.5, -0.5); 4].into();
    for sr in [8000.0, 100e6, 600e6, 1e9, f64::from(u32::MAX)] {
        for fmt in [WavSampleFormat::Pcm16, WavSampleFormat::Float32] {
            let r = std::panic::catch_unwind(|| {
                let mut buf = Vec::new();
                write_wav(&mut buf, &s, sr, fmt).map(|_| buf)
            });
            let r = r.unwrap_or_else(|_| panic!("write_wav panicked for SR {sr} {fmt:?}"));
            if let Ok(buf) = r {
                let w = WavFile::from_bytes(buf).unwrap();
                assert_eq!(f64::from(w.format().sample_rate), sr.round());
                assert_eq!(w.read(ChannelSelection::IQ).unwrap(), {
                    let back: Samples = vec![Complex32::new(0.5, -0.5); 4].into();
                    back
                });
            }
        }
    }
}

#[test]
fn writer_rounds_fractional_sample_rate() {
    let s: Samples = vec![0.0f32; 3].into();
    let mut buf = Vec::new();
    write_wav(&mut buf, &s, 44_099.6, WavSampleFormat::Pcm16).unwrap();
    assert_eq!(parse_wav(&buf).unwrap().sample_rate, 44_100);
}

#[test]
fn write_wav_file_overwrite_and_failed_write_keeps_old_file() {
    let dir = tmp_dir("atomic");
    let p = dir.join("out.wav");
    let a: Samples = vec![0.25f32; 10].into();
    let b: Samples = vec![-0.5f32; 20].into();
    write_wav_file(&p, &a, 8000.0, WavSampleFormat::Float32).unwrap();
    let old_bytes = std::fs::read(&p).unwrap();

    // A failing write (invalid SR) must leave the existing file byte-identical.
    assert!(write_wav_file(&p, &b, f64::NAN, WavSampleFormat::Float32).is_err());
    assert_eq!(std::fs::read(&p).unwrap(), old_bytes);
    assert!(!dir.join("out.wav.partial").exists());

    // Overwrite while the old file is memory-mapped by a reader: the reader keeps seeing the old
    // content (rename replaces the directory entry instead of truncating the mapped file).
    // Windows may refuse to replace a file that has a mapped view (ERROR_USER_MAPPED_FILE /
    // access denied; whether it does depends on the Windows version and on `fs::rename`
    // using POSIX rename semantics). Then the write must fail cleanly: the old file and the
    // reader are untouched, no temp file is left, and the overwrite succeeds once the map is
    // gone. Elsewhere the replace must succeed.
    let reader = WavFile::open(&p).unwrap();
    let replaced = match write_wav_file(&p, &b, 16000.0, WavSampleFormat::Pcm16) {
        Ok(()) => true,
        Err(e) if cfg!(windows) => {
            eprintln!("Windows refused to replace the mapped file: {e}");
            assert_eq!(std::fs::read(&p).unwrap(), old_bytes);
            assert!(!dir.join("out.wav.partial").exists());
            false
        }
        Err(e) => panic!("replacing a mapped file failed: {e}"),
    };
    assert_eq!(reader.read(ChannelSelection::LEFT).unwrap(), a);
    drop(reader);
    if !replaced {
        write_wav_file(&p, &b, 16000.0, WavSampleFormat::Pcm16).unwrap();
    }
    let w = WavFile::open(&p).unwrap();
    assert_eq!(w.format().sample_rate, 16000);
    assert_eq!(w.read(ChannelSelection::LEFT).unwrap(), b);
    drop(w); // Windows cannot delete a file with a live mapping.
    let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
    assert_eq!(entries.len(), 1, "no temp files left behind");

    // Writing into a missing directory fails cleanly.
    assert!(write_wav_file(dir.join("nope/x.wav"), &a, 8000.0, WavSampleFormat::Pcm16).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn writer_empty_complex_is_stereo() {
    let s: Samples = Vec::<Complex32>::new().into();
    let mut buf = Vec::new();
    write_wav(&mut buf, &s, 8000.0, WavSampleFormat::Float32).unwrap();
    let w = WavFile::from_bytes(buf).unwrap();
    assert_eq!(w.format().channels, 2);
    assert_eq!(w.format().frames, 0);
}
