//! F-11: SigMF annotations placed on a document's axes (`Recording::annotation_set`): absolute
//! RF edges → baseband Hz from the centre, sample indices → seconds, clipping, several
//! captures with their own centre, missing fields, segments, hostile metadata.

use std::path::{Path, PathBuf};

use sa_io::Segment;
use sa_io::sigmf::Recording;
use serde_json::{Value, json};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sa-f11-ann-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A `cf32_le` recording of `frames` frames at `sr` with these captures and annotations.
fn open(d: &Path, sr: f64, frames: usize, captures: Value, anns: Value) -> Recording {
    let meta = json!({
        "global": {"core:datatype": "cf32_le", "core:sample_rate": sr, "core:version": "1.2.0"},
        "captures": captures,
        "annotations": anns,
    });
    std::fs::write(d.join("a.sigmf-meta"), meta.to_string()).unwrap();
    std::fs::write(d.join("a.sigmf-data"), vec![0u8; frames * 8]).unwrap();
    Recording::open(&d.join("a.sigmf-meta"), 0).unwrap()
}

const CAP: fn() -> Value = || json!([{"core:sample_start": 0, "core:frequency": 11086500.0}]);

#[test]
fn absolute_edges_become_hz_from_the_centre() {
    let d = tmp("abs");
    let r = open(
        &d,
        12800.0,
        38400,
        CAP(),
        json!([{"core:sample_start": 0, "core:sample_count": 38400,
                "core:freq_lower_edge": 11086750.0, "core:freq_upper_edge": 11089050.0,
                "core:label": "WEFAX", "core:comment": "c"}]),
    );
    let s = r.annotation_set(None);
    assert_eq!(s.len(), 1);
    let a = &s.items()[0];
    assert_eq!((a.f_lo, a.f_hi), (Some(250.0), Some(2550.0)));
    assert_eq!(a.centre, Some(11086500.0));
    assert_eq!((a.t0, a.t1), (0.0, 3.0));
    assert_eq!(
        (a.number, a.label.as_deref(), a.comment.as_deref()),
        (1, Some("WEFAX"), Some("c"))
    );
    assert_eq!(a.width_hz(), Some(2300.0));
    assert!(s.notes.is_empty() && s.dropped == 0);
}

#[test]
fn sample_to_time_clipping_and_missing_fields() {
    let d = tmp("time");
    // 1000 frames at 1000 Hz = 1 s.
    let r = open(
        &d,
        1000.0,
        1000,
        CAP(),
        json!([
            {"core:sample_start": 100, "core:sample_count": 200, "core:label": "a"},
            // No count: to the end of the data.
            {"core:sample_start": 500, "core:label": "b"},
            // Count past the end: clipped.
            {"core:sample_start": 900, "core:sample_count": 5000},
            // Wholly past the end: dropped.
            {"core:sample_start": 1000, "core:sample_count": 10},
            {"core:sample_start": 4000000000u64},
            // Zero length inside: kept as an instant.
            {"core:sample_start": 250, "core:sample_count": 0},
            // Huge count: saturates, clipped.
            {"core:sample_start": 10, "core:sample_count": u64::MAX},
        ]),
    );
    let s = r.annotation_set(None);
    let by = |n: usize| s.items().iter().find(|a| a.number == n).cloned();
    // Sorted by start: 10(7th in file → number after sort), see numbers below.
    let nums: Vec<(usize, f64, f64)> = s.items().iter().map(|a| (a.number, a.t0, a.t1)).collect();
    assert_eq!(s.len(), 5, "{nums:?}");
    assert_eq!(s.dropped, 2);
    // Numbers are the positions in the sorted list of the file (as Info prints them).
    let a = r
        .meta
        .annotations
        .iter()
        .position(|a| a.sample_start == 100)
        .unwrap()
        + 1;
    assert_eq!(by(a).map(|a| (a.t0, a.t1)), Some((0.1, 0.3)));
    let b = r
        .meta
        .annotations
        .iter()
        .position(|a| a.sample_start == 500)
        .unwrap()
        + 1;
    assert_eq!(
        by(b).map(|a| (a.t0, a.t1)),
        Some((0.5, 1.0)),
        "no count: to the end"
    );
    let c = r
        .meta
        .annotations
        .iter()
        .position(|a| a.sample_start == 900)
        .unwrap()
        + 1;
    assert_eq!(by(c).map(|a| (a.t0, a.t1)), Some((0.9, 1.0)), "clipped");
    let e = r
        .meta
        .annotations
        .iter()
        .position(|a| a.sample_start == 250)
        .unwrap()
        + 1;
    assert_eq!(by(e).map(|a| (a.t0, a.t1)), Some((0.25, 0.25)));
    let h = r
        .meta
        .annotations
        .iter()
        .position(|a| a.sample_start == 10)
        .unwrap()
        + 1;
    assert_eq!(by(h).map(|a| (a.t0, a.t1)), Some((0.01, 1.0)));
    // Without edges the band is open on both sides.
    let x = by(a).unwrap();
    assert_eq!((x.f_lo, x.f_hi), (None, None));
    assert!(
        s.items()
            .iter()
            .all(|a| a.t0 >= 0.0 && a.t1 <= 1.0 && a.t0 <= a.t1)
    );
}

#[test]
fn several_captures_use_their_own_centre() {
    let d = tmp("caps");
    let r = open(
        &d,
        1000.0,
        1000,
        json!([
            {"core:sample_start": 0, "core:frequency": 100e6},
            {"core:sample_start": 400, "core:frequency": 101e6},
            // No frequency of its own: the previous capture's carries on.
            {"core:sample_start": 800}
        ]),
        json!([
            {"core:sample_start": 10, "core:sample_count": 10,
             "core:freq_lower_edge": 100.0e6 + 100.0, "core:freq_upper_edge": 100.0e6 + 200.0},
            {"core:sample_start": 500, "core:sample_count": 10,
             "core:freq_lower_edge": 101.0e6 + 100.0, "core:freq_upper_edge": 101.0e6 + 200.0},
            {"core:sample_start": 900, "core:sample_count": 10,
             "core:freq_lower_edge": 101.0e6 - 50.0, "core:freq_upper_edge": 101.0e6 + 50.0},
        ]),
    );
    let s = r.annotation_set(None);
    let e: Vec<_> = s
        .items()
        .iter()
        .map(|a| (a.f_lo, a.f_hi, a.centre))
        .collect();
    assert_eq!(e[0], (Some(100.0), Some(200.0), Some(100e6)));
    assert_eq!(e[1], (Some(100.0), Some(200.0), Some(101e6)));
    assert_eq!(e[2], (Some(-50.0), Some(50.0), Some(101e6)));
    // An annotation before the first capture takes the first capture's centre.
    assert_eq!(r.centre_at(0), Some(100e6));
    assert_eq!(r.centre_at(399), Some(100e6));
    assert_eq!(r.centre_at(400), Some(101e6));
    assert_eq!(r.centre_at(u64::MAX), Some(101e6));
}

#[test]
fn edges_swapped_one_sided_and_without_centre() {
    let d = tmp("edges");
    let r = open(
        &d,
        1000.0,
        100,
        json!([{"core:sample_start": 0, "core:frequency": 1000.0}]),
        json!([
            {"core:sample_start": 0, "core:freq_lower_edge": 1300.0, "core:freq_upper_edge": 1100.0},
            {"core:sample_start": 1, "core:freq_lower_edge": 1100.0},
            {"core:sample_start": 2, "core:freq_upper_edge": 900.0},
        ]),
    );
    let s = r.annotation_set(None);
    let a = &s.items()[0];
    assert_eq!(
        (a.f_lo, a.f_hi, a.swapped),
        (Some(100.0), Some(300.0), true)
    );
    assert_eq!((s.items()[1].f_lo, s.items()[1].f_hi), (Some(100.0), None));
    assert_eq!((s.items()[2].f_lo, s.items()[2].f_hi), (None, Some(-100.0)));
    assert!(
        s.notes.iter().any(|n| n.contains("swapped")),
        "{:?}",
        s.notes
    );
    // No core:frequency anywhere: edges are baseband Hz, with a note.
    let r = open(
        &d,
        1000.0,
        100,
        json!([{"core:sample_start": 0}]),
        json!([{"core:sample_start": 0, "core:freq_lower_edge": 100.0, "core:freq_upper_edge": 200.0}]),
    );
    let s = r.annotation_set(None);
    assert_eq!(
        (s.items()[0].f_lo, s.items()[0].f_hi, s.items()[0].centre),
        (Some(100.0), Some(200.0), None)
    );
    assert!(
        s.notes.iter().any(|n| n.contains("no core:frequency")),
        "{:?}",
        s.notes
    );
    // No captures at all.
    let r = open(
        &d,
        1000.0,
        100,
        json!([]),
        json!([{"core:sample_start": 0}]),
    );
    assert_eq!(r.annotation_set(None).len(), 1);
}

#[test]
fn a_segment_shifts_and_clips_the_annotations() {
    let d = tmp("seg");
    let r = open(
        &d,
        1000.0,
        1000,
        CAP(),
        json!([
            {"core:sample_start": 0, "core:sample_count": 300, "core:label": "early"},
            {"core:sample_start": 400, "core:sample_count": 200, "core:label": "mid"},
            {"core:sample_start": 800, "core:sample_count": 100, "core:label": "late"},
        ]),
    );
    // Frames 350 … 850 (0.35 s … 0.85 s) become 0 … 0.5 s.
    let s = r.annotation_set(Some(Segment::new(350, 500)));
    let l: Vec<_> = s
        .items()
        .iter()
        .map(|a| {
            (
                a.label.clone().unwrap(),
                (a.t0 * 1e6).round() / 1e6,
                (a.t1 * 1e6).round() / 1e6,
            )
        })
        .collect();
    assert_eq!(
        l,
        vec![
            ("mid".to_string(), 0.05, 0.25),
            ("late".to_string(), 0.45, 0.5)
        ]
    );
    assert_eq!(s.dropped, 1);
    // An empty or out-of-range segment holds none.
    assert!(r.annotation_set(Some(Segment::new(5000, 10))).is_empty());
}

#[test]
fn labels_get_one_colour_each() {
    let d = tmp("col");
    let r = open(
        &d,
        1000.0,
        100,
        CAP(),
        json!([
            {"core:sample_start": 0, "core:label": "a"},
            {"core:sample_start": 1, "core:label": "b"},
            {"core:sample_start": 2, "core:label": "a"},
            {"core:sample_start": 3, "core:comment": "only a comment"},
            {"core:sample_start": 4},
        ]),
    );
    let c: Vec<u8> = r
        .annotation_set(None)
        .items()
        .iter()
        .map(|a| a.colour)
        .collect();
    assert_eq!(c, vec![0, 1, 0, 2, 3]);
    // More labels than palette entries wrap around.
    let many: Vec<Value> = (0..20)
        .map(|i| json!({"core:sample_start": i, "core:label": format!("l{i}")}))
        .collect();
    let r = open(&d, 1000.0, 100, CAP(), Value::Array(many));
    let s = r.annotation_set(None);
    assert!(
        s.items()
            .iter()
            .all(|a| (a.colour as usize) < sa_core::PALETTE_LEN)
    );
}

/// Hostile metadata: extreme positions, counts, edges and centres, 100 000 annotations. Never
/// a panic, every placed value finite and inside the document, quick.
#[test]
fn hostile_metadata_never_panics() {
    let d = tmp("evil");
    let inf = 1e308;
    let anns = json!([
        {"core:sample_start": u64::MAX, "core:sample_count": u64::MAX},
        {"core:sample_start": 0, "core:sample_count": u64::MAX, "core:freq_lower_edge": -inf, "core:freq_upper_edge": inf},
        {"core:sample_start": 5, "core:freq_lower_edge": inf, "core:freq_upper_edge": -inf},
        {"core:sample_start": 5, "core:freq_lower_edge": 4.9e-324, "core:freq_upper_edge": 4.9e-324},
        {"core:sample_start": 7, "core:sample_count": 0, "core:label": "x\u{0}\n\"ü"},
        {"core:sample_start": 9007199254740993u64, "core:sample_count": 1},
    ]);
    for centre in [json!(1e308), json!(-1e308), json!(0.0), json!(null)] {
        let r = open(
            &d,
            1e-300,
            10,
            json!([{"core:sample_start": 0, "core:frequency": centre}]),
            anns.clone(),
        );
        for w in [
            None,
            Some(Segment::new(0, 0)),
            Some(Segment::new(3, u64::MAX)),
            Some(Segment::new(u64::MAX, 1)),
        ] {
            let s = r.annotation_set(w);
            for a in s.items() {
                assert!(a.t0.is_finite() && a.t1.is_finite() && 0.0 <= a.t0 && a.t0 <= a.t1);
                assert!(a.f_lo.is_none_or(|f| !f.is_nan()) && a.f_hi.is_none_or(|f| !f.is_nan()));
            }
            // Queries on any span, derivations by any amount.
            let _ = s.overlapping(f64::NEG_INFINITY, f64::INFINITY).count();
            let _ = s.derive(1e300, 1.0, f64::MAX);
            let _ = s.derive(-1e300, f64::MAX, -f64::MAX);
        }
    }
    let many: Vec<Value> = (0..100_000u64)
        .map(|i| json!({"core:sample_start": (i * 7919) % 20, "core:sample_count": 1 + i % 5,
                        "core:freq_lower_edge": (i % 100) as f64, "core:freq_upper_edge": (i % 100) as f64 + 10.0,
                        "core:label": format!("l{}", i % 50)}))
        .collect();
    let r = open(&d, 1000.0, 20, CAP(), Value::Array(many));
    let t = std::time::Instant::now();
    let s = r.annotation_set(None);
    assert_eq!(s.len(), 100_000);
    assert!(t.elapsed().as_secs_f64() < 5.0, "{:?}", t.elapsed());
    assert!(s.overlapping(0.0, 0.001).count() > 0);
}

/// The Info text gives the band relative to the centre and its width.
#[test]
fn annotation_text_has_band_and_width() {
    let d = tmp("txt");
    let r = open(
        &d,
        12800.0,
        100,
        CAP(),
        json!([{"core:sample_start": 0, "core:sample_count": 100, "core:freq_lower_edge": 11086750.0,
                "core:freq_upper_edge": 11089050.0, "core:label": "WEFAX"}]),
    );
    let t = r.annotation_text(&r.meta.annotations[0]);
    assert!(
        t.contains("250 … 2550 Hz from the centre (width 2300 Hz)"),
        "{t}"
    );
}

/// Real (`r…`) recordings: edges are Hz from the capture's centre as for I/Q; a centre of 0
/// uses them as given; a non-zero centre adds a note.
#[test]
fn real_data_annotations() {
    let d = tmp("real");
    let write = |centre: Value| {
        let meta = json!({
            "global": {"core:datatype": "rf32_le", "core:sample_rate": 8000.0, "core:version": "1.2.0"},
            "captures": [{"core:sample_start": 0, "core:frequency": centre}],
            "annotations": [{"core:sample_start": 0, "core:sample_count": 100,
                             "core:freq_lower_edge": 1000.0, "core:freq_upper_edge": 2000.0}],
        });
        std::fs::write(d.join("r.sigmf-meta"), meta.to_string()).unwrap();
        std::fs::write(d.join("r.sigmf-data"), vec![0u8; 400]).unwrap();
        Recording::open(&d.join("r.sigmf-meta"), 0)
            .unwrap()
            .annotation_set(None)
    };
    let s = write(json!(0.0));
    assert_eq!(
        (s.items()[0].f_lo, s.items()[0].f_hi),
        (Some(1000.0), Some(2000.0))
    );
    assert!(s.notes.is_empty(), "{:?}", s.notes);
    let s = write(json!(500.0));
    assert_eq!(
        (s.items()[0].f_lo, s.items()[0].f_hi),
        (Some(500.0), Some(1500.0))
    );
    assert!(s.notes.iter().any(|n| n.contains("real")), "{:?}", s.notes);
}
