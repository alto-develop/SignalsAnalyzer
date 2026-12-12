//! F-8 / F-9 through the `sa` CLI: RF64 + `auxi` info and preview of the SDR Console fixtures
//! (`crates/sa-io/tests/data`), and the scanner file-name hint (`<centre>kHz_<rate>Hz`) with the
//! precedence rules: explicit `--raw-sr` and a `.sigmf-meta` win over the name.

use std::path::{Path, PathBuf};
use std::process::Command;

fn sa(args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_sa"))
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("failed to run sa");
    (
        o.status.success(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn ok(args: &[&str]) -> String {
    let (good, out, err) = sa(args);
    assert!(good, "sa {}: {out}{err}", args.join(" "));
    out
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../sa-io/tests/data")
        .join(name)
}

fn tmp(tag: &str) -> PathBuf {
    let base = std::env::var_os("SA_TEST_TMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let d = base.join(format!("sa-f8-cli-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn info_of_rf64_fixtures() {
    let p = fixture("sdrconsole_rtl_4500kHz_250k.rf64.wav");
    let t = ok(&["info", s(&p)]);
    for want in [
        "Sample rate: 250000 Hz",
        "Frames: 25000",
        "Chunks: ds64, fmt , auxi, data, LIST",
        "Container: RF64 (ds64 data size 200000 bytes; sampleCount 50000 ignored, 25000 frames",
        "Centre frequency (auxi): 4.5 MHz (4500000 Hz)",
        "Date/time (auxi): 2026-12-11T20:44:33Z",
        "Radio (auxi): RTL Dongle USB - R820T",
        "Recorder (auxi): SDR Console Version 3.2 build 2731",
        "Bits per sample: 32",
    ] {
        assert!(t.contains(want), "missing {want:?} in:\n{t}");
    }
    // Not normalised: the statistics report the raw level (about +-128 for the 8-bit RTL-SDR).
    assert!(t.contains("127.6"), "{t}");
    let p = fixture("sdrconsole_rsp1_3620kHz_500k.rf64.wav");
    let t = ok(&["info", s(&p)]);
    assert!(
        t.contains("Centre frequency (auxi): 3.62 MHz (3620000 Hz)"),
        "{t}"
    );
    assert!(t.contains("Radio (auxi): SDRPlay RSP1"), "{t}");
    assert!(t.contains("1292.9"), "{t}");
}

#[test]
fn preview_of_rf64_fixtures() {
    for (name, centre, rate) in [
        (
            "sdrconsole_rtl_4500kHz_250k.rf64.wav",
            "4.5 MHz",
            "250000 Hz",
        ),
        (
            "sdrconsole_rsp1_3620kHz_500k.rf64.wav",
            "3.62 MHz",
            "500000 Hz",
        ),
    ] {
        let p = fixture(name);
        let t = ok(&["preview", s(&p)]);
        assert!(t.contains(&format!("centre {centre}")), "{t}");
        assert!(
            t.contains("2026-12-11T20:44:33Z") || t.contains("2026-12-11T20:49:51Z"),
            "{t}"
        );
        assert!(t.contains(rate), "{t}");
        assert!(t.contains("Frames: 25000"), "{t}");
        assert!(t.contains("Centre frequency = "), "{t}");
    }
}

fn write_cf32(path: &Path, frames: usize) {
    let mut b = Vec::new();
    for i in 0..frames {
        let ph = 2.0 * std::f32::consts::PI * 0.05 * i as f32;
        b.extend_from_slice(&ph.cos().to_le_bytes());
        b.extend_from_slice(&ph.sin().to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

#[test]
fn scanner_name_hint_and_precedence() {
    let d = tmp("name");
    let p = d.join("hard_neg_FT8_40m_7074kHz_12800Hz_20261212_093451_SNR9.0.cf32");
    write_cf32(&p, 4096);
    let t = ok(&["info", s(&p)]);
    assert!(t.contains("Sample rate: 12800 Hz"), "{t}");
    assert!(
        t.contains("Centre frequency (file name): 7074000 Hz"),
        "{t}"
    );
    // Explicit options win over the name.
    let t = ok(&["info", s(&p), "--raw-sr", "8000"]);
    assert!(t.contains("Sample rate: 8000 Hz"), "{t}");
    let t = ok(&["preview", s(&p)]);
    assert!(t.contains("12800 Hz (file name)"), "{t}");
    assert!(t.contains("centre 7074000 Hz"), "{t}");

    // A .sigmf-meta next to the data wins over the name.
    let stem = "wefax_Northwood_11086_11086kHz_12800Hz_20261212_100108_SNR8.7";
    let data = d.join(format!("{stem}.sigmf-data"));
    let meta = d.join(format!("{stem}.sigmf-meta"));
    write_cf32(&data, 4096);
    std::fs::write(
        &meta,
        r#"{"global": {"core:datatype": "cf32_le", "core:sample_rate": 10000.0,
            "core:version": "1.0.0"},
           "captures": [{"core:sample_start": 0, "core:frequency": 11086000.0}],
           "annotations": []}"#,
    )
    .unwrap();
    let t = ok(&["info", s(&data)]);
    assert!(t.contains("10000 Hz"), "{t}");
    assert!(!t.contains("12800 Hz"), "{t}");
    // Without the meta the name is used again.
    std::fs::remove_file(&meta).unwrap();
    let t = ok(&["info", s(&data)]);
    assert!(t.contains("Sample rate: 12800 Hz"), "{t}");
    std::fs::remove_dir_all(&d).unwrap();
}
