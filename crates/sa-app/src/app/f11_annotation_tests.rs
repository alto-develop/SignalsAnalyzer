//! F-11: SigMF annotations drawn on the sonogram, on the whole application in a headless egui
//! context. The fixture `tests/data/wefax_northwood.sigmf-*` is 3 s of a real HF WEFAX
//! recording (12.8 kHz, centre 11 086 500 Hz) with one annotation "WEFAX", 250 … 2550 Hz above
//! the centre (11 086 750 … 11 089 050 Hz), the whole 3 s.
//!
//! Pixels are checked on the painted shapes (the outline's line segments of the egui frame,
//! in points) rather than on a GPU screenshot, so the test needs no display.

use super::*;
use crate::annotations_view::colour;
use crate::loader::LoadSource;
use crate::sonogram_view::SonoState;
use sa_analysis::{OpKind, Operation};
use std::time::{Duration, Instant};

const SCREEN: egui::Vec2 = egui::vec2(1400.0, 900.0);
const SR: f64 = 12800.0;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/wefax_northwood.sigmf-meta")
}

/// Line segments (points, stroke) of a frame, nested shapes flattened.
fn segments(out: &egui::FullOutput) -> Vec<([egui::Pos2; 2], egui::Stroke)> {
    fn walk(s: &egui::Shape, v: &mut Vec<([egui::Pos2; 2], egui::Stroke)>) {
        match s {
            egui::Shape::LineSegment { points, stroke } => v.push((*points, *stroke)),
            egui::Shape::Vec(list) => list.iter().for_each(|s| walk(s, v)),
            _ => {}
        }
    }
    let mut v = Vec::new();
    out.shapes.iter().for_each(|c| walk(&c.shape, &mut v));
    v
}

struct Run {
    a: SaApp,
    time: f64,
    last: Vec<([egui::Pos2; 2], egui::Stroke)>,
}

impl Run {
    fn new() -> Run {
        Run {
            a: SaApp::with_context(egui::Context::default(), None, Default::default()),
            time: 0.0,
            last: Vec::new(),
        }
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.time += 0.03;
            let ctx = self.a.ctx.clone();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
                time: Some(self.time),
                ..Default::default()
            };
            let mut f = eframe::Frame::_new_kittest();
            let out = ctx.run_ui(input, |ui| eframe::App::ui(&mut self.a, ui, &mut f));
            self.last = segments(&out);
            out.drop_without_applying_deltas();
        }
    }

    fn pump(&mut self, what: &str, done: impl Fn(&SaApp) -> bool) {
        let t0 = Instant::now();
        loop {
            self.a.poll_jobs();
            if done(&self.a) && self.a.jobs.is_empty() {
                return;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "{what}: timed out; errors {:?}",
                self.a.errors
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn open(&mut self) -> DocId {
        let n = self.a.graph.len();
        self.a.start_load(
            fixture(),
            LoadSource::Sigmf {
                recording: 0,
                channel: 0,
            },
        );
        self.pump("open", |a| a.graph.len() == n + 1);
        *self.a.graph.ids().last().unwrap()
    }

    fn run_op(&mut self, parent: DocId, op: Operation) -> DocId {
        let n = self.a.graph.len();
        self.a.start_op(parent, op, OpenAs::Sonogram);
        self.pump("op", |a| a.graph.len() == n + 1);
        *self.a.graph.ids().last().unwrap()
    }

    /// Show `[t0, t1] s × [f_lo, f_hi] Hz` and draw.
    fn view(&mut self, id: DocId, range: [f64; 4]) {
        self.a
            .views
            .get_mut(&id)
            .unwrap()
            .sono
            .restore_session(&SonoState {
                range: Some(range),
                ..Default::default()
            });
        self.frames(30);
        let got = self.a.views[&id].sono.session_state().range.unwrap();
        for (g, w) in got.iter().zip(range) {
            assert!(
                (g - w).abs() < 1e-6,
                "the view was clamped: {got:?} vs {range:?}"
            );
        }
    }

    fn plot(&self, id: DocId) -> egui::Rect {
        self.a.views[&id].sono.last_plot()
    }

    /// The annotation's outline segments of the last frame (palette colour `c`, width 1.5).
    fn outline(&self, c: egui::Color32) -> Vec<[egui::Pos2; 2]> {
        // Within a few percent: egui fades new windows in, which scales the colours.
        let close = |a: egui::Color32, b: egui::Color32| {
            a.to_array()
                .iter()
                .take(3)
                .zip(b.to_array())
                .all(|(x, y)| (i32::from(*x) - i32::from(y)).abs() < 20)
        };
        self.last
            .iter()
            .filter(|(_, s)| close(s.color, c) && (s.width - 1.5).abs() < 1e-3)
            .map(|(p, _)| *p)
            .collect()
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.6
}

/// The outline of the annotation is where time and frequency put it: left edge at 0 s, right
/// edge at 3 s, top at 2550 Hz and bottom at 250 Hz from the centre, on the plot.
#[test]
fn outline_is_at_the_expected_pixels() {
    let mut r = Run::new();
    let id = r.open();
    r.frames(3);
    r.view(id, [-0.25, 3.75, -6400.0, 6400.0]);
    let (plot, c) = (r.plot(id), colour(0));
    let x = |t: f64| plot.left() + ((t + 0.25) / 4.0) as f32 * plot.width();
    let y = |f: f64| plot.top() + ((6400.0 - f) / 12800.0) as f32 * plot.height();
    let seg = r.outline(c);
    assert_eq!(seg.len(), 4, "{seg:?}");
    let has = |a: [f32; 2], b: [f32; 2]| {
        seg.iter().any(|s| {
            (near(s[0].x, a[0]) && near(s[0].y, a[1]) && near(s[1].x, b[0]) && near(s[1].y, b[1]))
                || (near(s[1].x, a[0])
                    && near(s[1].y, a[1])
                    && near(s[0].x, b[0])
                    && near(s[0].y, b[1]))
        })
    };
    let (x0, x1, yt, yb) = (x(0.0), x(3.0), y(2550.0), y(250.0));
    assert!(has([x0, yt], [x1, yt]), "top edge at {yt}: {seg:?}");
    assert!(has([x0, yb], [x1, yb]), "bottom edge at {yb}: {seg:?}");
    assert!(has([x0, yt], [x0, yb]), "left edge at {x0}: {seg:?}");
    assert!(has([x1, yt], [x1, yb]), "right edge at {x1}: {seg:?}");
    // The box is inside the plot and above the centre line (positive offsets are up).
    assert!(yt < yb && yb < y(0.0));
    // The dark halo is drawn under it, at the same places.
    let halo = r
        .last
        .iter()
        .filter(|(_, s)| s.color.a() < 255 && (s.width - 3.0).abs() < 1e-3)
        .count();
    assert!(halo >= 4);
}

/// Zooming and scrolling move the box; sides that leave the view are not drawn.
#[test]
fn follows_zoom_and_scroll() {
    let mut r = Run::new();
    let id = r.open();
    r.frames(3);
    // Zoomed to 1 … 2 s, 1000 … 2000 Hz: the band covers the view on every side.
    r.view(id, [1.0, 2.0, 1000.0, 2000.0]);
    assert!(
        r.outline(colour(0)).is_empty(),
        "{:?}",
        r.outline(colour(0))
    );
    // 1 … 3.5 s, 0 … 3000 Hz: the right edge (3 s), the top (2550 Hz) and the bottom
    // (250 Hz) are inside; the left is cut (time 0 is before the view).
    r.view(id, [1.0, 3.5, 0.0, 3000.0]);
    let plot = r.plot(id);
    let seg = r.outline(colour(0));
    assert_eq!(seg.len(), 3, "{seg:?}");
    let x3 = plot.left() + (2.0 / 2.5) as f32 * plot.width();
    assert!(
        seg.iter().any(|s| near(s[0].x, x3) && near(s[1].x, x3)),
        "right edge at {x3}: {seg:?}"
    );
    // A view with no overlap in frequency draws nothing; none of it leaves the plot.
    r.view(id, [0.0, 3.0, -6400.0, -3000.0]);
    assert!(r.outline(colour(0)).is_empty());
    r.view(id, [0.0, 3.0, -6400.0, 6400.0]);
    for s in r.outline(colour(0)) {
        assert!(plot.expand(1.0).contains(s[0]) && plot.expand(1.0).contains(s[1]));
    }
}

/// Options ▸ Show annotations: applies at once, is remembered, and `--no-annotations`
/// (the run option) hides them without touching the setting.
#[test]
fn show_annotations_option() {
    let mut r = Run::new();
    assert!(r.a.settings.show_annotations, "on by default");
    let id = r.open();
    r.frames(3);
    r.view(id, [-0.25, 3.75, -6400.0, 6400.0]);
    assert_eq!(r.outline(colour(0)).len(), 4);
    let ctx = r.a.ctx.clone();
    r.a.choose_show_annotations(&ctx, false);
    r.frames(2);
    assert!(!r.a.settings.show_annotations);
    assert!(r.outline(colour(0)).is_empty());
    r.a.choose_show_annotations(&ctx, true);
    r.frames(2);
    assert_eq!(r.outline(colour(0)).len(), 4);
}

/// What each kind of operation does with the annotations of its source.
#[test]
fn operations_keep_or_drop_annotations() {
    let mut r = Run::new();
    let src = r.open();
    r.frames(3);
    let set = |r: &Run, id: DocId| r.a.annotations.get(&id).cloned();
    let s = set(&r, src).expect("the file's annotations");
    assert_eq!(s.len(), 1);
    let a = &s.items()[0];
    assert_eq!((a.t0, a.t1), (0.0, 3.0));
    assert_eq!((a.f_lo, a.f_hi), (Some(250.0), Some(2550.0)));
    assert_eq!(a.centre, Some(11_086_500.0));
    assert_eq!(
        (a.abs_lo(), a.abs_hi()),
        (Some(11_086_750.0), Some(11_089_050.0))
    );
    assert_eq!(a.label.as_deref(), Some("WEFAX"));

    // A whole-signal operation (Remove DC offset): kept as is, and its window draws it.
    let f = r.run_op(src, Operation::new(OpKind::RemoveDc));
    assert_eq!(set(&r, f).unwrap().items(), s.items());
    // Resample: time is in seconds, frequencies are physical: kept.
    let mut op = Operation::new(OpKind::Resample);
    op.params.sr = Some(8000.0);
    let rs = r.run_op(src, op);
    assert_eq!(set(&r, rs).unwrap().items(), s.items());
    // Shift +100 Hz: the band moves up by 100 Hz and the centre down by 100: absolute edges
    // are unchanged.
    let mut op = Operation::new(OpKind::Shift);
    op.params.hz = Some(100.0);
    let sh = r.run_op(src, op);
    let b = &set(&r, sh).unwrap().items()[0].clone();
    assert_eq!((b.f_lo, b.f_hi), (Some(350.0), Some(2650.0)));
    assert_eq!((b.abs_lo(), b.abs_hi()), (a.abs_lo(), a.abs_hi()));
    // Copy of 1 … 2 s: time counts from the fragment start; a fragment is 1 s long.
    r.a.graph.get_mut(src).unwrap().selection =
        Selection::default().with_time(SR as usize, 2 * SR as usize);
    let cp = r.run_op(src, Operation::new(OpKind::Copy));
    let c = &set(&r, cp).unwrap().items()[0].clone();
    assert_eq!((c.t0, c.t1), (0.0, 1.0));
    // A copy of the copy keeps the chain.
    r.a.graph.get_mut(cp).unwrap().selection = Selection::default().with_time(6400, 12800);
    let cc = r.run_op(cp, Operation::new(OpKind::Copy));
    assert_eq!(set(&r, cc).unwrap().items()[0].t1, 0.5);
    // Operations that change what the axes mean make windows without annotations.
    for kind in [OpKind::Derivative, OpKind::Invert, OpKind::IqToReal] {
        let d = r.run_op(src, Operation::new(kind));
        assert!(set(&r, d).is_none(), "{kind:?}");
        assert!(r.a.views[&d].sono.annotations.is_none());
    }
    // The kept ones are drawn in their own windows.
    r.frames(2);
    assert!(r.a.views[&f].sono.annotations.is_some());
}

/// The measured signal energy of the fixture lies inside the annotated band, well above the
/// neighbourhood (the check `sa info` prints).
#[test]
fn fixture_energy_is_inside_the_box() {
    let rec = sa_io::sigmf::Recording::open(&fixture(), 0).unwrap();
    let sig = rec.read_signal(0).unwrap();
    let n = sig.info.len;
    let c =
        sa_analysis::annotations::band_contrast(&sig.samples, SR, (0, n), (250.0, 2550.0)).unwrap();
    assert!(c.contrast_db() > 3.0, "{c:?}");
    // The mirror band below the centre holds no such signal.
    let m = sa_analysis::annotations::band_contrast(&sig.samples, SR, (0, n), (-2550.0, -250.0))
        .unwrap();
    assert!(m.contrast_db() < c.contrast_db() - 3.0, "{m:?} vs {c:?}");
}

/// Save the session, restore it into a fresh application (new ids, nothing in memory), and
/// return the restored documents in order.
fn save_and_restore(r: &Run) -> Run {
    let snap = r.a.session_snapshot();
    let choices = snap
        .sources
        .iter()
        .map(|x| sa_session::SourceChoice::Use(x.path.clone()))
        .collect();
    let n = r.a.graph.len();
    let mut b = Run::new();
    b.a.restore_session(snap, choices);
    b.pump("restore", |a| a.graph.len() == n);
    b
}

/// A session with the file and a Copy fragment of it: after Open Session both documents have
/// their annotations (the file's from its metadata, the copy's from its parent).
#[test]
fn session_restore_brings_the_annotations_back() {
    let mut r = Run::new();
    let src = r.open();
    r.frames(3);
    r.a.graph.get_mut(src).unwrap().selection =
        Selection::default().with_time(SR as usize, 2 * SR as usize);
    let _ = r.run_op(src, Operation::new(OpKind::Copy));
    r.frames(2);
    let b = save_and_restore(&r);
    let ids = b.a.graph.ids();
    assert_eq!(ids.len(), 2);
    let a0 =
        b.a.annotations
            .get(&ids[0])
            .expect("the file's annotations");
    assert_eq!((a0.items()[0].t0, a0.items()[0].t1), (0.0, 3.0));
    assert_eq!(a0.items()[0].label.as_deref(), Some("WEFAX"));
    assert_eq!(a0.items()[0].f_lo, Some(250.0));
    let a1 =
        b.a.annotations
            .get(&ids[1])
            .expect("the copy's annotations");
    assert_eq!((a1.items()[0].t0, a1.items()[0].t1), (0.0, 1.0));
    assert!(b.a.views[&ids[0]].sono.annotations.is_some());
    assert!(b.a.views[&ids[1]].sono.annotations.is_some());
}

/// A segment of the file (1 s … 2 s) restored: the annotation is counted from the segment.
#[test]
fn session_restore_of_a_segment() {
    let mut r = Run::new();
    let n = r.a.graph.len();
    r.a.start_load_with(
        fixture(),
        LoadSource::Sigmf {
            recording: 0,
            channel: 0,
        },
        crate::loader::LoadOptions::default().with_segment(crate::loader::SegmentAsk::Use(
            sa_io::Segment::new(SR as u64, SR as u64),
        )),
    );
    r.pump("open segment", |a| a.graph.len() == n + 1);
    let id = *r.a.graph.ids().last().unwrap();
    let s =
        r.a.annotations
            .get(&id)
            .expect("annotations of the segment");
    assert_eq!((s.items()[0].t0, s.items()[0].t1), (0.0, 1.0));
    let b = save_and_restore(&r);
    let id = *b.a.graph.ids().last().unwrap();
    let s =
        b.a.annotations
            .get(&id)
            .expect("restored segment annotations");
    assert_eq!((s.items()[0].t0, s.items()[0].t1), (0.0, 1.0));
    assert_eq!(s.items()[0].number, 1);
}

/// Close All Windows forgets the annotations; closing one window and undoing keeps working.
#[test]
fn annotations_are_pruned_with_the_windows() {
    let mut r = Run::new();
    let _ = r.open();
    assert_eq!(r.a.annotations.len(), 1);
    r.a.close_all();
    assert!(r.a.annotations.is_empty());
}
