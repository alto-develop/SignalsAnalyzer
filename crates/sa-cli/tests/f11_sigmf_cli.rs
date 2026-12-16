//! F-11 tester suite: SigMF through the `sa` CLI (the same loader as the app).
//!
//! * golden: a tone in every `core:datatype` (and with noise at several SNRs) measured with
//!   `sa measure freq` — frequency within the C-3 target (0.1 Hz), amplitude within the
//!   quantisation;
//! * `--channel` of a multi-channel recording, `--recording` of an archive (info, preview,
//!   measure, sonogram);
//! * `sa op … --format sigmf` round trip (rate, kind, centre frequency of a copy, `sa:meta`
//!   history), chains SigMF → SigMF, `sa gen --format sigmf`;
//! * the overwrite guard (G-2) for every file of the source recording;
//! * sessions (E-5) with a SigMF source: `OpenSpec::Sigmf` replayed sample-identically, the
//!   source fingerprint;
//! * malformed recordings: an error exit, never a panic.
//!
//! Temporary files go to `$SA_TEST_TMP` when set, else the system temp directory.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sa_analysis::{OpKind, Operation};
use sa_core::{OpRecord, Samples, Selection, SignalParams};
use sa_io::sigmf::Recording;
use sa_session::{NodeRecord, OpenSpec, Recipe, Session, SourceRecord};
use serde_json::{Value, json};

fn sa(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sa"))
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("failed to run sa")
}

/// Run `sa`, assert success, return stdout.
fn ok(args: &[&str]) -> String {
    let o = sa(args);
    assert!(
        o.status.success(),
        "sa {}: {}{}",
        args.join(" "),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

/// Run `sa`, assert a clean failure (not a panic), return stderr.
fn fails(args: &[&str]) -> String {
    let o = sa(args);
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(!o.status.success(), "sa {} succeeded", args.join(" "));
    assert_ne!(
        o.status.code(),
        Some(101),
        "sa {} panicked: {err}",
        args.join(" ")
    );
    assert!(!err.contains("panicked"), "sa {}: {err}", args.join(" "));
    err
}

fn tmp(tag: &str) -> PathBuf {
    let base = std::env::var_os("SA_TEST_TMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let d = base.join(format!("sa-f11-cli-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// Deterministic Gaussian noise (xorshift + Box–Muller).
struct Rng(u64);
impl Rng {
    fn u(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f64 {
        (-2.0 * self.u().ln()).sqrt() * (2.0 * std::f64::consts::PI * self.u()).cos()
    }
}

const TYPES: [&str; 8] = ["f64", "f32", "i32", "i16", "i8", "u32", "u16", "u8"];

fn bytes_of(t: &str) -> usize {
    match t {
        "f64" => 8,
        "f32" | "i32" | "u32" => 4,
        "i16" | "u16" => 2,
        _ => 1,
    }
}

/// Encode `v` (≈ [-1, 1)) as the reader scales it back.
fn enc1(t: &str, big: bool, v: f64, out: &mut Vec<u8>) {
    macro_rules! put {
        ($x:expr) => {{
            let x = $x;
            if big {
                out.extend_from_slice(&x.to_be_bytes())
            } else {
                out.extend_from_slice(&x.to_le_bytes())
            }
        }};
    }
    let q = |scale: f64, off: f64, lo: f64, hi: f64| (v * scale + off).round().clamp(lo, hi);
    match t {
        "f64" => put!(v),
        "f32" => put!(v as f32),
        "i32" => put!(q(2_147_483_648.0, 0.0, -2_147_483_648.0, 2_147_483_647.0) as i32),
        "i16" => put!(q(32768.0, 0.0, -32768.0, 32767.0) as i16),
        "i8" => out.push(q(128.0, 0.0, -128.0, 127.0) as i8 as u8),
        "u32" => put!(q(2_147_483_648.0, 2_147_483_648.0, 0.0, 4_294_967_295.0) as u32),
        "u16" => put!(q(32768.0, 32768.0, 0.0, 65535.0) as u16),
        "u8" => out.push(q(128.0, 128.0, 0.0, 255.0) as u8),
        _ => unreachable!(),
    }
}

/// Channel `c`: `(I, Q)` per sample.
type Chan = Vec<(f64, f64)>;

fn tone(
    n: usize,
    sr: f64,
    f: f64,
    amp: f64,
    snr_db: Option<f64>,
    complex: bool,
    seed: u64,
) -> Chan {
    let mut rng = Rng(seed | 1);
    // SNR over the full band: tone power amp² (complex) or amp²/2 (real).
    let p = if complex { amp * amp } else { amp * amp / 2.0 };
    let sigma = snr_db.map_or(0.0, |s| {
        let pn = p / 10f64.powf(s / 10.0);
        if complex {
            (pn / 2.0).sqrt()
        } else {
            pn.sqrt()
        }
    });
    (0..n)
        .map(|k| {
            let w = 2.0 * std::f64::consts::PI * f * k as f64 / sr + 0.1;
            (
                amp * w.cos() + sigma * rng.gauss(),
                amp * w.sin() + sigma * rng.gauss(),
            )
        })
        .collect()
}

fn encode(t: &str, big: bool, complex: bool, chans: &[Chan]) -> Vec<u8> {
    let mut out = Vec::new();
    for k in 0..chans[0].len() {
        for ch in chans {
            enc1(t, big, ch[k].0, &mut out);
            if complex {
                enc1(t, big, ch[k].1, &mut out);
            }
        }
    }
    out
}

/// Write `<dir>/<name>.sigmf-meta` + `.sigmf-data`; returns the meta path.
fn write_pair(dir: &Path, name: &str, global: Value, captures: Value, data: &[u8]) -> PathBuf {
    let mut g = json!({"core:version": "1.0.0"});
    for (k, v) in global.as_object().unwrap() {
        g[k] = v.clone();
    }
    let m = dir.join(format!("{name}.sigmf-meta"));
    std::fs::write(
        &m,
        json!({"global": g, "captures": captures, "annotations": [
            {"core:sample_start": 100, "core:sample_count": 200, "core:label": "burst",
             "core:freq_lower_edge": 8428.18e6, "core:freq_upper_edge": 8428.2e6}
        ]})
        .to_string(),
    )
    .unwrap();
    std::fs::write(dir.join(format!("{name}.sigmf-data")), data).unwrap();
    m
}

/// `sa measure freq --json` → (freq, amp).
fn measure(file: &Path, extra: &[&str]) -> (f64, f64) {
    let mut args = vec!["measure", "freq", s(file), "--json"];
    args.extend_from_slice(extra);
    let v: Value = serde_json::from_str(&ok(&args)).unwrap();
    (
        v["line"]["freq"].as_f64().unwrap(),
        v["line"]["amp"].as_f64().unwrap(),
    )
}

// ---------------------------------------------------------------------------------------------

/// Golden: a 1234.5 Hz tone of amplitude 0.5 at 48 kHz in every datatype (complex and real,
/// both byte orders) → `sa measure freq` within 0.1 Hz (C-3 target) and the amplitude within
/// 1 % (2 % for 8-bit types).
#[test]
fn golden_measure_freq_every_datatype() {
    let d = tmp("measure");
    let (sr, f0, amp) = (48_000.0, 1234.5, 0.5);
    let mut worst_f: f64 = 0.0;
    let mut worst_a: f64 = 0.0;
    let mut n = 0;
    for complex in [true, false] {
        let x = tone(48_000, sr, f0, amp, None, complex, 1);
        for t in TYPES {
            for big in [false, true] {
                if bytes_of(t) == 1 && big {
                    continue;
                }
                let dt = format!(
                    "{}{t}{}",
                    if complex { 'c' } else { 'r' },
                    if bytes_of(t) == 1 {
                        ""
                    } else if big {
                        "_be"
                    } else {
                        "_le"
                    }
                );
                let m = write_pair(
                    &d,
                    &dt,
                    json!({"core:datatype": dt, "core:sample_rate": sr}),
                    json!([{"core:sample_start": 0, "core:frequency": 14.07e6}]),
                    &encode(t, big, complex, std::slice::from_ref(&x)),
                );
                let (f, a) = measure(&m, &[]);
                let fe = (f - f0).abs();
                let ae = (a / amp - 1.0).abs();
                eprintln!("{dt:8} freq err {fe:.3e} Hz, amp err {:.3e} %", ae * 100.0);
                assert!(fe <= 0.1, "{dt}: {f} Hz");
                assert!(
                    ae <= if bytes_of(t) == 1 { 0.02 } else { 0.01 },
                    "{dt}: amp {a}"
                );
                worst_f = worst_f.max(fe);
                worst_a = worst_a.max(ae);
                n += 1;
            }
        }
    }
    assert_eq!(n, 28);
    eprintln!(
        "worst: freq {worst_f:.3e} Hz, amp {:.3e} %",
        worst_a * 100.0
    );
}

/// Golden with noise: ci16_le / cu8 / rf32_be at SNR 30, 10, 0 dB (full band): frequency
/// within 0.1 Hz, amplitude within 5 %.
#[test]
fn golden_measure_freq_with_noise() {
    let d = tmp("noise");
    let (sr, f0, amp) = (48_000.0, -3210.25, 0.3);
    for (dt, t, big, complex) in [
        ("ci16_le", "i16", false, true),
        ("cu8", "u8", false, true),
        ("rf32_be", "f32", true, false),
    ] {
        // A real signal cannot carry a negative frequency: use |f0|.
        let f = if complex { f0 } else { -f0 };
        for snr in [30.0, 10.0, 0.0] {
            let x = tone(96_000, sr, f, amp, Some(snr), complex, 7 + snr as u64);
            let name = format!("{dt}_{snr}");
            let m = write_pair(
                &d,
                &name,
                json!({"core:datatype": dt, "core:sample_rate": sr}),
                json!([{"core:sample_start": 0}]),
                &encode(t, big, complex, std::slice::from_ref(&x)),
            );
            let (fm, a) = measure(&m, &[]);
            let fe = (fm - f).abs();
            let ae = (a / amp - 1.0).abs();
            eprintln!(
                "{dt:8} SNR {snr:4} dB: freq err {fe:.3e} Hz, amp err {:.2} %",
                ae * 100.0
            );
            assert!(fe <= 0.1, "{name}: {fm} Hz");
            assert!(ae <= 0.05, "{name}: amp {a}");
        }
    }
}

/// `--channel` of a 3-channel ci16_be recording measures that channel's tone; a channel past
/// the last one is an error.
#[test]
fn multi_channel_channel_flag() {
    let d = tmp("chan");
    let sr = 16_000.0;
    let chans: Vec<Chan> = (0..3)
        .map(|c| {
            tone(
                16_000,
                sr,
                1000.0 + 1111.0 * c as f64,
                0.2 + 0.1 * c as f64,
                None,
                true,
                3,
            )
        })
        .collect();
    let m = write_pair(
        &d,
        "mc",
        json!({"core:datatype": "ci16_be", "core:sample_rate": sr, "core:num_channels": 3}),
        json!([{"core:sample_start": 0}]),
        &encode("i16", true, true, &chans),
    );
    for c in 0..3 {
        let (f, a) = measure(&m, &["--channel", &c.to_string()]);
        let want = 1000.0 + 1111.0 * c as f64;
        assert!((f - want).abs() <= 0.1, "channel {c}: {f}");
        assert!(
            (a - (0.2 + 0.1 * c as f64)).abs() < 0.002,
            "channel {c}: {a}"
        );
    }
    let e = fails(&["measure", "freq", s(&m), "--channel", "3"]);
    assert!(e.contains("channel"), "{e}");
    let info = ok(&["info", s(&m)]);
    assert!(info.contains("Channels: 3"), "{info}");
    assert_eq!(info.matches("  channel ").count(), 6, "{info}");
}

/// Two recordings in a `.sigmf` archive made with the system tar.
fn make_archive(d: &Path, fmt: &str) -> Option<PathBuf> {
    let sub = d.join("arc");
    std::fs::create_dir_all(&sub).unwrap();
    let a = tone(20_000, 2e6, 150_000.0, 0.25, None, true, 5);
    let b = tone(44_100, 44_100.0, 2_500.0, 0.6, None, false, 5);
    write_pair(
        &sub,
        "first",
        json!({"core:datatype": "ci16_le", "core:sample_rate": 2e6, "vrt:rx_gain": 42}),
        json!([{"core:sample_start": 0, "core:frequency": 8428.19e6, "core:datetime": "2026-05-26T12:08:46Z"}]),
        &encode("i16", false, true, &[a]),
    );
    write_pair(
        &sub,
        "second",
        json!({"core:datatype": "rf32_be", "core:sample_rate": 44_100.0}),
        json!([{"core:sample_start": 0, "core:frequency": 7.1e6}]),
        &encode("f32", true, false, &[b]),
    );
    let ar = d.join(format!("two_{fmt}.sigmf"));
    let o = Command::new("tar")
        .env("COPYFILE_DISABLE", "1")
        .arg(format!("--format={fmt}"))
        .arg("-cf")
        .arg(&ar)
        .arg("-C")
        .arg(d)
        .args([
            "arc/first.sigmf-meta",
            "arc/first.sigmf-data",
            "arc/second.sigmf-meta",
            "arc/second.sigmf-data",
        ])
        .output()
        .ok()?;
    o.status.success().then_some(ar)
}

/// `info`, `preview`, `measure`, `sonogram` with `--recording` on an archive (ustar and pax).
#[test]
fn archive_recording_flag() {
    let d = tmp("archive");
    let mut done = 0;
    for fmt in ["ustar", "pax"] {
        let Some(ar) = make_archive(&d, fmt) else {
            eprintln!("tar --format={fmt} unavailable");
            continue;
        };
        let a = s(&ar);
        let t = ok(&["info", a]);
        assert!(t.contains("Format: SigMF ci16_le"), "{t}");
        assert!(
            t.contains("Recording: first (1 of 2 in the archive)"),
            "{t}"
        );
        assert!(t.contains("Other recordings: second"), "{t}");
        assert!(
            t.contains("Centre frequency: 8428.19 MHz (8428190000 Hz)"),
            "{t}"
        );
        assert!(t.contains("Sample rate: 2000000 Hz"), "{t}");
        assert!(t.contains("Samples: 20000"), "{t}");
        assert!(t.contains("vrt:rx_gain = 42"), "{t}");
        assert!(t.contains("Annotation 1: "), "{t}");
        assert!(t.contains("\"burst\""), "{t}");
        let t = ok(&["info", a, "--recording", "2"]);
        assert!(t.contains("Format: SigMF rf32_be"), "{t}");
        assert!(
            t.contains("Recording: second (2 of 2 in the archive)"),
            "{t}"
        );
        assert!(t.contains("Samples: 44100"), "{t}");
        assert!(t.contains("Centre frequency: 7.1 MHz"), "{t}");
        let e = fails(&["info", a, "--recording", "3"]);
        assert!(e.contains("recording 3"), "{e}");
        fails(&["info", a, "--recording", "0"]);
        let (f, _) = measure(&ar, &[]);
        assert!((f - 150_000.0).abs() <= 0.1, "{f}");
        let (f, amp) = measure(&ar, &["--recording", "2"]);
        assert!(
            (f - 2500.0).abs() <= 0.1 && (amp - 0.6).abs() < 0.006,
            "{f} {amp}"
        );
        let png = d.join(format!("son_{fmt}.png"));
        ok(&["sonogram", a, "--recording", "2", "-o", s(&png)]);
        assert!(std::fs::metadata(&png).unwrap().len() > 0);
        let t = ok(&["preview", a]);
        assert!(t.contains("Frames: 20000"), "{t}");
        done += 1;
    }
    assert!(done > 0, "no archive could be made");
}

/// `sa preview --recording 2` previews the second recording of the archive (the flag is
/// accepted by `preview`, so it must not be silently ignored).
#[test]
fn preview_honours_recording_flag() {
    let d = tmp("preview");
    let Some(ar) = make_archive(&d, "ustar") else {
        eprintln!("no tar: skipped");
        return;
    };
    let t = ok(&["preview", s(&ar), "--recording", "2"]);
    assert!(
        t.contains("Frames: 44100") && t.contains("44100 Hz"),
        "preview --recording 2 shows the first recording:\n{t}"
    );
}

/// `sa op copy --format sigmf`: rate (fractional), kind, centre frequency and the samples of
/// the source are kept; `sa:meta` holds the operation; `--t` copies a part.
#[test]
fn op_copy_sigmf_round_trip() {
    let d = tmp("opcopy");
    let sr = 1_999_999.5;
    let x = tone(50_000, sr, 123_456.0, 0.4, Some(20.0), true, 9);
    let src = write_pair(
        &d,
        "src",
        json!({"core:datatype": "ci16_le", "core:sample_rate": sr, "core:description": "orig"}),
        json!([{"core:sample_start": 0, "core:frequency": 8428.19e6}]),
        &encode("i16", false, true, &[x]),
    );
    let before = std::fs::read(d.join("src.sigmf-data")).unwrap();
    let out = d.join("copy");
    let t = ok(&[
        "op",
        "copy",
        s(&src),
        "--t",
        "0:10",
        "--format",
        "sigmf",
        "-o",
        s(&out),
    ]);
    assert!(t.contains("Wrote 50000 I/Q samples"), "{t}");
    let r = Recording::open(&d.join("copy.sigmf-meta"), 0).unwrap();
    assert_eq!(r.meta.datatype.name(), "cf32_le");
    assert_eq!(r.meta.sample_rate, sr);
    assert_eq!(r.meta.version.as_deref(), Some("1.2.0"));
    assert_eq!(r.meta.recorder.as_deref(), Some("Signals Analyzer"));
    let src_sig = Recording::open(&src, 0).unwrap().read_signal(0).unwrap();
    let got = r.read_signal(0).unwrap();
    assert_eq!(got.samples, src_sig.samples, "copy is not sample-exact");
    let m: Value = serde_json::from_str(r.meta.sa_meta.as_deref().expect("no sa:meta")).unwrap();
    assert_eq!(m["op"]["name"], "copy", "{m}");
    assert_eq!(m["iq"], true, "{m}");
    assert_eq!(std::fs::read(d.join("src.sigmf-data")).unwrap(), before);
    // Re-measured from the copy: the same tone.
    let (f, _) = measure(&d.join("copy.sigmf-meta"), &[]);
    assert!((f - 123_456.0).abs() <= 0.1, "{f}");
    // Part of it.
    let part = d.join("part.sigmf-meta");
    ok(&[
        "op",
        "copy",
        s(&src),
        "--t",
        "0.01:0.02",
        "--format",
        "sigmf",
        "-o",
        s(&part),
    ]);
    let r = Recording::open(&part, 0).unwrap();
    assert!(
        (r.frames() as f64 - 0.01 * sr).abs() <= 2.0,
        "{}",
        r.frames()
    );
    // Centre frequency: a copy of a SigMF recording is the same RF band.
    let r = Recording::open(&d.join("copy.sigmf-meta"), 0).unwrap();
    assert_eq!(
        r.meta.centre_frequency(),
        Some(8428.19e6),
        "centre frequency lost by `sa op copy --format sigmf`"
    );
}

/// A chain SigMF → shift → SigMF → resample → SigMF: each output reads back with the right
/// rate and kind, the operation of each step is in `sa:meta`, and Signals Analyzer
/// parameters (Br) carry over from the source's `sa:meta` (G-5).
#[test]
fn op_chain_sigmf_to_sigmf() {
    let d = tmp("chain");
    let sr = 48_000.0;
    let x = tone(48_000, sr, 5_000.0, 0.5, Some(30.0), true, 2);
    let src = write_pair(
        &d,
        "src",
        json!({
            "core:datatype": "cf32_le", "core:sample_rate": sr,
            "core:extensions": [{"name": "sa", "version": "1.0.0", "optional": true}],
            "sa:meta": {"writer": "test", "op": {"name": "copy", "params": {}},
                         "params": {"baud_rate": {"value": 1200.0, "source": "Manual"}}}
        }),
        json!([{"core:sample_start": 0, "core:frequency": 433.92e6}]),
        &encode("f32", false, true, &[x]),
    );
    let sh = d.join("shifted");
    ok(&[
        "op",
        "shift",
        s(&src),
        "--hz",
        "-4000",
        "--format",
        "sigmf",
        "-o",
        s(&sh),
    ]);
    let (f, _) = measure(&d.join("shifted.sigmf-meta"), &[]);
    assert!((f - 1000.0).abs() <= 0.1, "{f}");
    let rs = d.join("rs");
    ok(&[
        "op",
        "resample",
        s(&d.join("shifted.sigmf-meta")),
        "--sr",
        "8000",
        "--format",
        "sigmf",
        "-o",
        s(&rs),
    ]);
    let r = Recording::open(&d.join("rs.sigmf-meta"), 0).unwrap();
    assert_eq!(r.meta.sample_rate, 8000.0);
    assert!(r.meta.datatype.complex);
    let m: Value = serde_json::from_str(r.meta.sa_meta.as_deref().unwrap()).unwrap();
    assert_eq!(m["op"]["name"], "resample", "{m}");
    let (f, _) = measure(&d.join("rs.sigmf-meta"), &[]);
    assert!((f - 1000.0).abs() <= 0.1, "{f}");
    let r = Recording::open(&d.join("shifted.sigmf-meta"), 0).unwrap();
    let m: Value = serde_json::from_str(r.meta.sa_meta.as_deref().unwrap()).unwrap();
    assert_eq!(m["op"]["name"], "shift", "{m}");
    let br = &m["params"]["baud_rate"];
    assert!(
        br.is_object() && br["value"].as_f64() == Some(1200.0),
        "Br of the source's sa:meta did not carry over: {m}"
    );
    // A real WAV → SigMF: rf32_le, no centre frequency.
    let wav = d.join("w.wav");
    ok(&[
        "gen",
        "tone",
        "--freq",
        "700",
        "--sr",
        "8000",
        "-o",
        s(&wav),
    ]);
    ok(&[
        "op",
        "copy",
        s(&wav),
        "--t",
        "0:10",
        "--format",
        "sigmf",
        "-o",
        s(&d.join("w")),
    ]);
    let r = Recording::open(&d.join("w.sigmf-meta"), 0).unwrap();
    assert_eq!(r.meta.datatype.name(), "rf32_le");
    assert_eq!(r.meta.centre_frequency(), None);
}

/// `sa gen --format sigmf` writes a pair that measures back to the generated tone; the same
/// pair is readable through its `.sigmf-data`.
#[test]
fn gen_sigmf_measures_back() {
    let d = tmp("gen");
    for (complex, f0) in [(false, 1500.25), (true, -2750.5)] {
        let out = d.join(format!("g{complex}"));
        let fs = f0.to_string();
        let mut args = vec![
            "gen",
            "tone",
            "--freq",
            fs.as_str(),
            "--sr",
            "8000",
            "--amp",
            "0.3",
            "--format",
            "sigmf",
            "-o",
            s(&out),
        ];
        if complex {
            args.push("--complex");
        }
        ok(&args);
        let data = d.join(format!("g{complex}.sigmf-data"));
        let (f, a) = measure(&data, &[]);
        assert!((f - f0).abs() <= 0.1, "{f}");
        assert!((a - 0.3).abs() < 0.003, "{a}");
        let r = Recording::open(&data, 0).unwrap();
        assert_eq!(r.meta.datatype.complex, complex);
        let m: Value = serde_json::from_str(r.meta.sa_meta.as_deref().unwrap()).unwrap();
        assert_eq!(m["op"]["name"], "generate");
    }
}

/// G-2: `sa op` refuses every output that would write over a file of the source recording
/// (the meta, the data, a non-conforming dataset), in every output format and whichever file
/// of the pair is given; the source stays byte-identical.
#[test]
fn overwrite_guard_protects_the_source() {
    let d = tmp("guard");
    let x = tone(1000, 8000.0, 1000.0, 0.5, None, true, 4);
    let src = write_pair(
        &d,
        "p",
        json!({"core:datatype": "ci16_le", "core:sample_rate": 8000.0}),
        json!([{"core:sample_start": 0}]),
        &encode("i16", false, true, std::slice::from_ref(&x)),
    );
    // Non-conforming dataset next to it.
    std::fs::write(d.join("cap.bin"), encode("i16", false, true, &[x])).unwrap();
    let ncd = d.join("n.sigmf-meta");
    std::fs::write(
        &ncd,
        json!({"global": {"core:datatype": "ci16_le", "core:sample_rate": 8000.0,
               "core:version": "1.2.0", "core:dataset": "cap.bin"}, "captures": []})
        .to_string(),
    )
    .unwrap();
    let files = [
        d.join("p.sigmf-meta"),
        d.join("p.sigmf-data"),
        d.join("cap.bin"),
        ncd.clone(),
    ];
    let snap = |fs: &[PathBuf]| {
        fs.iter()
            .map(|f| std::fs::read(f).unwrap())
            .collect::<Vec<_>>()
    };
    let before = snap(&files);
    let pdata = d.join("p.sigmf-data");
    let sub = d.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let cases: Vec<(PathBuf, Vec<String>)> = vec![
        (src.clone(), vec![s(&d.join("p")).into(), "sigmf".into()]),
        (
            src.clone(),
            vec![s(&d.join("p.sigmf-meta")).into(), "sigmf".into()],
        ),
        (
            src.clone(),
            vec![s(&d.join("p.sigmf-data")).into(), "sigmf".into()],
        ),
        (
            src.clone(),
            vec![s(&d.join("p.sigmf")).into(), "sigmf".into()],
        ),
        (
            src.clone(),
            vec![format!("{}/../p", s(&sub)), "sigmf".into()],
        ),
        (pdata.clone(), vec![s(&d.join("p")).into(), "sigmf".into()]),
        (
            src.clone(),
            vec![s(&d.join("p.sigmf-data")).into(), "wav-f32".into()],
        ),
        (
            src.clone(),
            vec![s(&d.join("p.sigmf-meta")).into(), "raw-f32".into()],
        ),
        (
            pdata.clone(),
            vec![s(&d.join("p.sigmf-meta")).into(), "raw-i16".into()],
        ),
        (
            ncd.clone(),
            vec![s(&d.join("cap.bin")).into(), "raw-f32".into()],
        ),
        (ncd.clone(), vec![s(&d.join("n")).into(), "sigmf".into()]),
    ];
    for (source, o) in &cases {
        let e = fails(&[
            "op",
            "copy",
            s(source),
            "--t",
            "0:10",
            "--format",
            &o[1],
            "-o",
            &o[0],
        ]);
        assert!(
            e.contains("refusing to overwrite"),
            "{} -> {o:?}: {e}",
            source.display()
        );
        assert_eq!(
            snap(&files),
            before,
            "{} -> {o:?}: source modified",
            source.display()
        );
    }
    // A different name next to it is fine.
    ok(&[
        "op",
        "copy",
        s(&src),
        "--t",
        "0:10",
        "--format",
        "sigmf",
        "-o",
        s(&d.join("q")),
    ]);
    assert_eq!(snap(&files), before);
}

/// A session whose sources are SigMF (recording 2 / channel of an archive, a pair given by
/// its `.sigmf-data`) replays sample-identically to running the operation directly.
#[test]
fn session_replay_sigmf_sources() {
    let d = tmp("session");
    let Some(ar) = make_archive(&d, "pax") else {
        eprintln!("no tar: skipped");
        return;
    };
    let chans: Vec<Chan> = (0..2)
        .map(|c| {
            tone(
                8000,
                8000.0,
                600.0 + 900.0 * c as f64,
                0.4,
                Some(25.0),
                true,
                11 + c,
            )
        })
        .collect();
    write_pair(
        &d,
        "mc",
        json!({"core:datatype": "ci16_le", "core:sample_rate": 8000.0, "core:num_channels": 2}),
        json!([{"core:sample_start": 0, "core:frequency": 145.8e6}]),
        &encode("i16", false, true, &chans),
    );
    let pdata = d.join("mc.sigmf-data");
    let shift = {
        let mut o = Operation::new(OpKind::Shift);
        o.params.hz = Some(-250.5);
        o
    };
    let sel = Selection::default();
    let node = |id: u64, parent: Option<u64>, src: Option<usize>| NodeRecord {
        id,
        parent,
        title: format!("doc{id}"),
        op: OpRecord::new(
            if src.is_some() { "open_sigmf" } else { "shift" },
            json!({}),
        ),
        recipe: match src {
            Some(source) => Recipe::Open {
                source,
                remove_dc: false,
            },
            None => Recipe::Op {
                operation: shift,
                selection: sel,
                params: SignalParams::default(),
            },
        },
        params: SignalParams::default(),
        selection: sel,
        open: true,
        view: Value::Null,
    };
    let mut ses = Session::new();
    ses.sources.push(SourceRecord {
        path: ar.clone(),
        open: OpenSpec::Sigmf {
            recording: 1,
            channel: 0,
        },
        fingerprint: None,
        segment: None,
    });
    ses.sources.push(SourceRecord {
        path: pdata.clone(),
        open: OpenSpec::Sigmf {
            recording: 0,
            channel: 1,
        },
        fingerprint: None,
        segment: None,
    });
    ses.fingerprint_sources();
    ses.nodes = vec![
        node(0, None, Some(0)),
        node(1, Some(0), None),
        node(2, None, Some(1)),
        node(3, Some(2), None),
    ];
    let f = d.join("s.sasession");
    ses.save(&f).unwrap();
    let info = ok(&["session", "info", s(&f)]);
    assert!(info.contains("OK"), "{info}");
    let out = d.join("out");
    ok(&["session", "replay", s(&f), "--out", s(&out), "--all"]);
    let direct = |p: &Path, rec: usize, ch: u16| {
        let x = Recording::open(p, rec).unwrap().read_signal(ch).unwrap();
        let y = shift
            .apply(&x, &sel, &SignalParams::default(), &sa_dsp::no_progress)
            .unwrap()
            .signal;
        (x, y)
    };
    let read_wav = |p: &Path| {
        let w = sa_io::WavFile::open(p).unwrap();
        w.read_signal(sa_io::ChannelSelection::IQ)
            .or_else(|_| w.read_signal(sa_io::ChannelSelection::LEFT))
            .unwrap()
    };
    let (x0, y0) = direct(&ar, 1, 0);
    let (x1, y1) = direct(&pdata, 0, 1);
    let written: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let find = |id: u64| {
        let n = written
            .iter()
            .find(|n| n.starts_with(&format!("{id:03}_")))
            .unwrap_or_else(|| panic!("#{id} not written: {written:?}"));
        out.join(n)
    };
    for (id, want) in [(0, &x0), (1, &y0), (2, &x1), (3, &y1)] {
        let got = read_wav(&find(id));
        assert_eq!(got.info.sample_rate, want.info.sample_rate, "#{id}");
        let (g, w): (Vec<f32>, Vec<f32>) = match (&got.samples, &want.samples) {
            (Samples::Complex(a), Samples::Complex(b)) => (
                a.iter().flat_map(|z| [z.re, z.im]).collect(),
                b.iter().flat_map(|z| [z.re, z.im]).collect(),
            ),
            (Samples::Real(a), Samples::Real(b)) => (a.to_vec(), b.to_vec()),
            (a, b) => panic!("#{id}: kind {:?} vs {:?}", a.kind(), b.kind()),
        };
        assert_eq!(g, w, "#{id} not sample-identical");
    }
}

/// The session fingerprint of a SigMF pair source detects a changed recording: the samples
/// in the `.sigmf-data` replaced (same size) while the session refers to the `.sigmf-meta`.
#[test]
fn session_fingerprint_detects_changed_sigmf_data() {
    let d = tmp("finger");
    let x = tone(4000, 8000.0, 1000.0, 0.5, None, true, 1);
    let pair = write_pair(
        &d,
        "p",
        json!({"core:datatype": "ci16_le", "core:sample_rate": 8000.0}),
        json!([{"core:sample_start": 0}]),
        &encode("i16", false, true, &[x]),
    );
    let mut ses = Session::new();
    ses.sources.push(SourceRecord {
        path: pair.clone(),
        open: OpenSpec::Sigmf {
            recording: 0,
            channel: 0,
        },
        fingerprint: None,
        segment: None,
    });
    ses.fingerprint_sources();
    ses.nodes = vec![NodeRecord {
        id: 0,
        parent: None,
        title: "p".into(),
        op: OpRecord::new("open_sigmf", json!({})),
        recipe: Recipe::Open {
            source: 0,
            remove_dc: false,
        },
        params: SignalParams::default(),
        selection: Selection::default(),
        open: true,
        view: Value::Null,
    }];
    let f = d.join("s.sasession");
    ses.save(&f).unwrap();
    // Another recording of the same size in the data file.
    let y = tone(4000, 8000.0, 2000.0, 0.5, None, true, 1);
    std::fs::write(d.join("p.sigmf-data"), encode("i16", false, true, &[y])).unwrap();
    let info = ok(&["session", "info", s(&f)]);
    let o = sa(&[
        "session",
        "replay",
        s(&f),
        "--out",
        s(&d.join("out")),
        "--all",
    ]);
    assert!(
        !o.status.success() || info.contains("CHANGED") || info.contains("differs"),
        "the changed .sigmf-data of a session source went unnoticed:\n{info}"
    );
}

/// Malformed recordings through the CLI: an error exit with a message, never a panic.
#[test]
fn malformed_recordings_fail_cleanly() {
    let d = tmp("bad");
    let good = json!({"global": {"core:datatype": "ci16_le", "core:sample_rate": 8000.0,
                      "core:version": "1.2.0"}, "captures": [{"core:sample_start": 0}]});
    let cases: Vec<(String, Vec<u8>, &str)> = vec![
        ("{".into(), vec![0; 8], "not valid JSON"),
        (json!({"global": {"core:sample_rate": 1}}).to_string(), vec![0; 8], "core:datatype is missing"),
        (json!({"global": {"core:datatype": "ci12_le", "core:sample_rate": 1}}).to_string(), vec![0; 8], "unknown sample type"),
        (json!({"global": {"core:datatype": "ci16_le"}}).to_string(), vec![0; 8], "core:sample_rate"),
        (good.to_string(), vec![0; 7], "not a multiple"),
        (json!({"global": {"core:datatype": "ci16_le", "core:sample_rate": 1, "core:num_channels": 99}}).to_string(), vec![0; 8], "core:num_channels"),
    ];
    for (i, (meta, data, want)) in cases.iter().enumerate() {
        let m = d.join(format!("b{i}.sigmf-meta"));
        std::fs::write(&m, meta).unwrap();
        std::fs::write(d.join(format!("b{i}.sigmf-data")), data).unwrap();
        for cmd in [
            vec!["info", s(&m)],
            vec!["measure", "freq", s(&m)],
            vec![
                "op",
                "copy",
                s(&m),
                "--t",
                "0:1",
                "--format",
                "sigmf",
                "-o",
                s(&d.join("o")),
            ],
            vec!["sonogram", s(&m), "-o", s(&d.join("o.png"))],
        ] {
            let e = fails(&cmd);
            assert!(e.contains(want), "{cmd:?}: {e}");
        }
        // The explorer preview reads a .sigmf-data with broken metadata as data.
        let o = sa(&["preview", s(&d.join(format!("b{i}.sigmf-data")))]);
        assert_ne!(o.status.code(), Some(101));
    }
    // Missing data file.
    let m = d.join("nodata.sigmf-meta");
    std::fs::write(&m, good.to_string()).unwrap();
    let e = fails(&["info", s(&m)]);
    assert!(e.contains("not found"), "{e}");
}

/// `sa info` statistics of a recording whose later captures have `core:header_bytes`: the
/// header bytes are not samples (the decoded signal leaves them out, so must the peak / RMS).
#[test]
fn info_statistics_skip_capture_headers() {
    let d = tmp("hdrstats");
    let segs: Vec<Chan> = (0..3)
        .map(|i| tone(1000, 8000.0, 500.0 + 300.0 * i as f64, 0.3, None, true, 1))
        .collect();
    let mut data = Vec::new();
    for s in &segs {
        data.extend([0x7Fu8; 16]); // i16 0x7F7F ≈ 0.996 if decoded as samples
        data.extend(encode("i16", false, true, std::slice::from_ref(s)));
    }
    let m = d.join("h.sigmf-meta");
    std::fs::write(
        &m,
        json!({"global": {"core:datatype": "ci16_le", "core:sample_rate": 8000.0, "core:version": "1.2.0"},
               "captures": [
                   {"core:sample_start": 0, "core:header_bytes": 16},
                   {"core:sample_start": 1000, "core:header_bytes": 16},
                   {"core:sample_start": 2000, "core:header_bytes": 16}]})
        .to_string(),
    )
    .unwrap();
    std::fs::write(d.join("h.sigmf-data"), &data).unwrap();
    // The decoded signal (measure) is right.
    let (_, a) = measure(&m, &["--t", "0:0.125"]);
    assert!((a - 0.3).abs() < 0.003, "{a}");
    let t = ok(&["info", s(&m)]);
    assert!(t.contains("Samples: 3000"), "{t}");
    let peaks: Vec<f64> = t
        .lines()
        .filter(|l| l.trim_start().starts_with("channel 1"))
        .map(|l| {
            l.split("peak ")
                .nth(1)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .parse()
                .unwrap()
        })
        .collect();
    assert_eq!(peaks.len(), 2, "{t}");
    assert!(
        peaks.iter().all(|&p| p <= 0.301),
        "sa info statistics include the capture header bytes as samples: peaks {peaks:?}\n{t}"
    );
}

/// F-11: `sa info` of the WEFAX fixture prints the annotation's band relative to the centre,
/// its width and the in-band power against the neighbourhood.
#[test]
fn info_prints_annotation_band_and_contrast() {
    let f = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../sa-app/tests/data/wefax_northwood.sigmf-meta");
    let t = ok(&["info", s(&f)]);
    assert!(
        t.contains("250 … 2550 Hz from the centre (width 2300 Hz)"),
        "{t}"
    );
    let line = t
        .lines()
        .find(|l| l.contains("Annotation 1:") && l.contains("in-band"))
        .unwrap_or_else(|| panic!("{t}"));
    assert!(line.contains("width 2300 Hz"), "{line}");
    let db: f64 = line
        .split("in-band ")
        .nth(1)
        .and_then(|r| r.split(" dB").next())
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| panic!("{line}"));
    assert!(db > 3.0, "{line}");
}
