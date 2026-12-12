//! Tester's edge tests of G-10 (SA cascading windows, GitHub issue #5): arrangement geometry
//! with 0, 1, 2, 7 and 30 windows over normal, offset, tiny, empty and huge areas (finite, no
//! negative sizes, inside the area, no overlaps where the cells allow); real windows in a
//! headless egui context through Minimize all / Restore all cycles, Cascade after Maximize,
//! Tile of 30 windows with a minimum size; saved placements restored into small / degenerate
//! areas; colours of many files. `sa-app` is a binary crate: the module is included by path.

#[allow(dead_code)]
#[path = "../src/icon_style.rs"]
mod icon_style;
#[allow(dead_code, missing_debug_implementations)]
#[path = "../src/mdi.rs"]
mod mdi;

use eframe::egui::{self, Id, Rect, RichText, Vec2, pos2, vec2};
use mdi::{
    FILE_PALETTE, FileColors, ICON_W, Mdi, cascade_rect, cascade_rects, clamp_into, file_color,
    icon_rects, tile_rects, tile_rects_min, tile_strips,
};

const EPS: f32 = 0.01;

fn finite(r: &Rect) -> bool {
    [r.min.x, r.min.y, r.max.x, r.max.y]
        .iter()
        .all(|v| v.is_finite())
}

fn inside(r: &Rect, a: &Rect) -> bool {
    r.min.x >= a.min.x - EPS
        && r.min.y >= a.min.y - EPS
        && r.max.x <= a.max.x + EPS
        && r.max.y <= a.max.y + EPS
}

fn areas() -> Vec<(&'static str, Rect)> {
    vec![
        (
            "normal",
            Rect::from_min_size(pos2(0.0, 20.0), vec2(1200.0, 800.0)),
        ),
        (
            "offset-negative",
            Rect::from_min_size(pos2(-500.0, -300.0), vec2(1000.0, 600.0)),
        ),
        (
            "small",
            Rect::from_min_size(pos2(0.0, 20.0), vec2(300.0, 200.0)),
        ),
        (
            "tiny",
            Rect::from_min_size(pos2(5.0, 5.0), vec2(20.0, 10.0)),
        ),
        ("1x1", Rect::from_min_size(pos2(0.0, 0.0), vec2(1.0, 1.0))),
        (
            "empty",
            Rect::from_min_size(pos2(10.0, 10.0), vec2(0.0, 0.0)),
        ),
        (
            "huge",
            Rect::from_min_size(pos2(0.0, 0.0), vec2(1.0e6, 1.0e6)),
        ),
        (
            "very-wide",
            Rect::from_min_size(pos2(0.0, 20.0), vec2(8000.0, 120.0)),
        ),
    ]
}

const COUNTS: [usize; 5] = [0, 1, 2, 7, 30];

/// Every arrangement function: `n` rectangles, finite, non-negative sizes. Collects all
/// failures before asserting so one run shows the whole picture.
#[test]
fn arrangement_basic_invariants_all_areas() {
    let mut fails = Vec::new();
    for (name, area) in areas() {
        for n in COUNTS {
            let layouts: Vec<(&str, Vec<Rect>)> = vec![
                ("tile", tile_rects(n, area)),
                ("tile_min", tile_rects_min(n, area, vec2(200.0, 150.0))),
                ("tile_h", tile_strips(n, area, true, Vec2::ZERO)),
                ("tile_v", tile_strips(n, area, false, Vec2::ZERO)),
                ("tile_h_min", tile_strips(n, area, true, vec2(200.0, 150.0))),
                (
                    "tile_v_min",
                    tile_strips(n, area, false, vec2(200.0, 150.0)),
                ),
                ("cascade", cascade_rects(n, area)),
                ("icons", icon_rects(n, area)),
            ];
            for (lay, rs) in layouts {
                if rs.len() != n {
                    fails.push(format!("{name} n={n} {lay}: {} rects", rs.len()));
                }
                for r in &rs {
                    if !finite(r) {
                        fails.push(format!("{name} n={n} {lay}: non-finite {r:?}"));
                    } else if r.width() < -EPS || r.height() < -EPS {
                        fails.push(format!("{name} n={n} {lay}: negative size {r:?}"));
                        break;
                    }
                }
            }
        }
    }
    assert!(
        fails.is_empty(),
        "{} failures:\n{}",
        fails.len(),
        fails.join("\n")
    );
}

/// Inside the area: every layout for areas large enough to hold a cell of the gap (≥ 100 ×
/// 100 points); no overlaps for Tile / Tile h / Tile v without a minimum size (each window
/// has its own cell).
#[test]
fn arrangement_inside_and_no_overlap_reasonable_areas() {
    let mut fails = Vec::new();
    for (name, area) in areas() {
        if area.width() < 100.0 || area.height() < 100.0 {
            continue;
        }
        for n in COUNTS {
            for (lay, rs, check_overlap) in [
                ("tile", tile_rects(n, area), true),
                ("tile_h", tile_strips(n, area, true, Vec2::ZERO), true),
                ("tile_v", tile_strips(n, area, false, Vec2::ZERO), true),
                (
                    "tile_min",
                    tile_rects_min(n, area, vec2(200.0, 150.0)),
                    false,
                ),
                (
                    "tile_h_min",
                    tile_strips(n, area, true, vec2(200.0, 150.0)),
                    false,
                ),
                ("cascade", cascade_rects(n, area), false),
            ] {
                for (i, a) in rs.iter().enumerate() {
                    if !inside(a, &area) {
                        fails.push(format!("{name} n={n} {lay}: {a:?} outside {area:?}"));
                    }
                    if check_overlap && a.width() > 0.0 && a.height() > 0.0 {
                        for b in &rs[i + 1..] {
                            if a.intersects(*b) {
                                fails.push(format!("{name} n={n} {lay}: {a:?} ∩ {b:?}"));
                            }
                        }
                    }
                }
            }
            // Minimized bars: left edge in the area, never above it.
            for r in icon_rects(n, area) {
                if r.min.x < area.min.x - EPS || r.min.y < area.min.y - EPS {
                    fails.push(format!("{name} n={n} icons: {r:?} outside {area:?}"));
                }
            }
        }
    }
    assert!(
        fails.is_empty(),
        "{} failures:\n{}",
        fails.len(),
        fails.join("\n")
    );
}

/// Tiny and empty areas (a main window shrunk to almost nothing): every layout must still lie
/// inside the area (a rectangle larger than the area is what `fixed_rect` would get).
#[test]
fn arrangement_inside_tiny_areas() {
    let mut fails = Vec::new();
    for (name, area) in areas() {
        if area.width() >= 100.0 && area.height() >= 100.0 {
            continue;
        }
        for n in COUNTS {
            for (lay, rs) in [
                ("tile", tile_rects(n, area)),
                ("tile_h", tile_strips(n, area, true, Vec2::ZERO)),
                ("tile_v", tile_strips(n, area, false, Vec2::ZERO)),
                ("tile_min", tile_rects_min(n, area, vec2(200.0, 150.0))),
                ("cascade", cascade_rects(n, area)),
                ("icons", icon_rects(n, area)),
            ] {
                for r in &rs {
                    let size_ok = r.width() >= -EPS && r.height() >= -EPS;
                    let in_x = r.min.x >= area.min.x - EPS && r.max.x <= area.max.x + EPS;
                    // Icons have a placeholder height (1 point) and may sit at the bottom.
                    let in_y = lay == "icons"
                        || (r.min.y >= area.min.y - EPS && r.max.y <= area.max.y + EPS);
                    if !(size_ok && in_x && in_y) {
                        fails.push(format!("{name} n={n} {lay}: {r:?} vs area {area:?}"));
                        break;
                    }
                }
            }
        }
    }
    assert!(
        fails.is_empty(),
        "{} failures:\n{}",
        fails.len(),
        fails.join("\n")
    );
}

/// Structural properties: tile of 1 = the area minus half the gap; Tile h columns ≤ 3 rows;
/// cascade: every title bar offset, wraps after 8; icons of 30 windows in rows upwards.
#[test]
fn arrangement_structure() {
    let area = Rect::from_min_size(pos2(0.0, 20.0), vec2(1200.0, 800.0));
    let one = tile_rects(1, area)[0];
    assert_eq!(one, area.shrink(2.0));
    for horizontal in [true, false] {
        assert_eq!(
            tile_strips(1, area, horizontal, Vec2::ZERO)[0],
            area.shrink(2.0)
        );
    }
    // 2 windows: Tile h → one above the other, full width; Tile v → side by side, full height.
    let h = tile_strips(2, area, true, Vec2::ZERO);
    assert!(h[0].bottom() <= h[1].top() && (h[0].width() - h[1].width()).abs() < EPS);
    let v = tile_strips(2, area, false, Vec2::ZERO);
    assert!(v[0].right() <= v[1].left() && (v[0].height() - v[1].height()).abs() < EPS);
    // 30 windows: Tile h has 10 columns of 3 (each column 3 rows).
    let h = tile_strips(30, area, true, Vec2::ZERO);
    let mut lefts: Vec<i32> = h.iter().map(|r| r.left().round() as i32).collect();
    lefts.sort_unstable();
    lefts.dedup();
    assert_eq!(lefts.len(), 10, "{lefts:?}");
    // Cascade of 30: 8 positions repeat; each step offsets the title bar.
    let c = cascade_rects(30, area);
    assert_eq!(c[0], c[8]);
    assert_eq!(c[7], cascade_rect(7, area));
    for k in 1..8 {
        assert!(
            c[k].top() - c[k - 1].top() > 15.0,
            "{k}: {:?}",
            &c[k - 1..=k]
        );
    }
    // 30 icons in a 1200-wide area: 5 per row, 6 rows upwards; no two overlap.
    let ic = icon_rects(30, area);
    let mut tops: Vec<i32> = ic.iter().map(|r| r.top().round() as i32).collect();
    tops.sort_unstable();
    tops.dedup();
    assert_eq!(tops.len(), 6);
    assert!(ic.iter().all(|r| (r.width() - ICON_W).abs() < EPS));
}

/// `clamp_into` with degenerate areas: never NaN, result inside (or at the area's corner).
#[test]
fn clamp_into_degenerate() {
    for (name, area) in areas() {
        for r in [
            Rect::from_min_size(pos2(-1.0e5, -1.0e5), vec2(10.0, 10.0)),
            Rect::from_min_size(pos2(1.0e5, 1.0e5), vec2(3000.0, 2000.0)),
            Rect::from_min_size(pos2(3.0, 4.0), vec2(0.0, 0.0)),
        ] {
            let c = clamp_into(r, area);
            assert!(finite(&c), "{name}: {c:?}");
            assert!(inside(&c, &area), "{name}: {r:?} → {c:?} not in {area:?}");
        }
    }
}

// ---------------------------------------------------------------------------------------
// Real windows in a headless egui context.

const SCREEN: Rect = Rect {
    min: egui::Pos2 { x: 0.0, y: 0.0 },
    max: egui::Pos2 {
        x: 1600.0,
        y: 1000.0,
    },
};

struct Multi {
    ctx: egui::Context,
    mdi: Mdi,
    ids: Vec<Id>,
    open: Vec<bool>,
    min: [f32; 2],
    rects: Vec<Option<Rect>>,
    /// The content leaves this many points free at the bottom (like a toolbar row that does
    /// not take the whole height).
    slack: f32,
}

impl Multi {
    fn new(n: usize, maximized: bool) -> Self {
        let mut mdi = Mdi::default();
        mdi.open_maximized = maximized;
        Multi {
            ctx: egui::Context::default(),
            mdi,
            ids: (0..n).map(|k| Id::unique(("g10-multi", k))).collect(),
            open: vec![true; n],
            min: [160.0, 100.0],
            rects: vec![None; n],
            slack: 0.0,
        }
    }

    fn frame(&mut self, area: Rect) {
        let input = egui::RawInput {
            screen_rect: Some(SCREEN),
            ..Default::default()
        };
        let Multi {
            ctx,
            mdi,
            ids,
            open,
            min,
            rects,
            slack,
        } = self;
        let slack = *slack;
        let out = ctx.run_ui(input, |ui| {
            mdi.begin_frame();
            for (k, id) in ids.iter().enumerate() {
                let default = Rect::from_min_size(
                    pos2(30.0 + 25.0 * k as f32, 60.0 + 20.0 * k as f32),
                    vec2(420.0, 280.0),
                );
                let r = mdi.show(
                    ui.ctx(),
                    *id,
                    RichText::new(format!("Signal {k}")),
                    &mut open[k],
                    default,
                    *min,
                    area,
                    false,
                    |ui| {
                        ui.allocate_space(ui.available_size() - vec2(0.0, slack));
                    },
                );
                rects[k] = r.map(|r| r.response.rect);
            }
        });
        out.drop_without_applying_deltas();
    }

    fn settle(&mut self, area: Rect) {
        for _ in 0..5 {
            self.frame(area);
        }
    }

    fn rect(&self, k: usize) -> Rect {
        self.rects[k].expect("window shown")
    }
}

fn near(a: Rect, b: Rect, tol: f32) -> bool {
    (a.min - b.min).length() <= tol && (a.max - b.max).length() <= tol
}

/// 7 windows: three Minimize all → Restore all cycles give back each window's rectangle;
/// the minimized bars sit along the bottom inside the area and do not overlap.
#[test]
fn minimize_restore_cycles_preserve_rects() {
    let area = Rect::from_min_max(pos2(0.0, 30.0), pos2(1600.0, 960.0));
    let mut m = Multi::new(7, false);
    m.settle(area);
    let r0: Vec<Rect> = (0..7).map(|k| m.rect(k)).collect();
    for cycle in 0..3 {
        let ids = m.mdi.arrangeable(&m.ctx);
        assert_eq!(ids.len(), 7);
        m.mdi.minimize_all(&ids, area);
        m.settle(area);
        for k in 0..7 {
            let r = m.rect(k);
            assert!(m.mdi.is_collapsed(m.ids[k]));
            assert!(r.height() <= mdi::ICON_H, "cycle {cycle} k {k}: {r:?}");
            assert!(
                r.bottom() <= area.bottom() + 1.0 && r.top() >= area.top(),
                "{r:?}"
            );
            for j in k + 1..7 {
                assert!(!r.intersects(m.rect(j)), "bars {k} {j} overlap");
            }
        }
        // Arrange icons again (idempotent).
        m.mdi.arrange_icons(&ids, area);
        m.settle(area);
        let ids = m.mdi.arrangeable(&m.ctx);
        m.mdi.restore_all(&ids);
        m.settle(area);
        for (k, &before) in r0.iter().enumerate() {
            assert!(
                near(m.rect(k), before, 2.0),
                "cycle {cycle} k {k}: {:?} vs {before:?}",
                m.rect(k)
            );
            assert!(!m.mdi.is_collapsed(m.ids[k]));
        }
    }
    // Minimize all with one maximized: Restore all gives it back its normal rectangle (not
    // maximized).
    m.mdi.toggle(m.ids[3]);
    m.settle(area);
    assert!(near(m.rect(3), area.shrink(1.0), 2.0));
    let ids = m.mdi.arrangeable(&m.ctx);
    m.mdi.minimize_all(&ids, area);
    m.settle(area);
    m.mdi.restore_all(&ids);
    m.settle(area);
    assert!(!m.mdi.is_maximized(m.ids[3]));
    assert!(
        near(m.rect(3), r0[3], 2.0),
        "{:?} vs {:?}",
        m.rect(3),
        r0[3]
    );
    // Individual expand after Minimize all returns that window only.
    m.mdi.minimize_all(&ids, area);
    m.settle(area);
    m.mdi.toggle_collapse(m.ids[5]);
    m.settle(area);
    assert!(near(m.rect(5), r0[5], 2.0));
    assert!(m.mdi.is_collapsed(m.ids[4]));
}

/// New windows open maximized (the default option); Cascade then gives every window its
/// cascade rectangle; Maximize / Restore one after the cascade returns to its cascade place.
#[test]
fn cascade_after_maximize() {
    let area = Rect::from_min_max(pos2(0.0, 30.0), pos2(1600.0, 960.0));
    let mut m = Multi::new(7, true);
    m.settle(area);
    for k in 0..7 {
        assert!(m.mdi.is_maximized(m.ids[k]));
        assert!(near(m.rect(k), area.shrink(1.0), 2.0));
    }
    let ids = m.mdi.arrangeable(&m.ctx);
    m.mdi.cascade(&ids, area);
    m.settle(area);
    let c = cascade_rects(7, area);
    for (k, id) in ids.iter().enumerate() {
        let i = m.ids.iter().position(|x| x == id).unwrap();
        assert!(!m.mdi.is_maximized(*id));
        assert!(
            near(m.rect(i), c[k], 2.0),
            "{k}: {:?} vs {:?}",
            m.rect(i),
            c[k]
        );
    }
    let last = *ids.last().unwrap();
    let li = m.ids.iter().position(|x| *x == last).unwrap();
    // The topmost (last) window after Cascade is on top.
    assert_eq!(m.mdi.top(&m.ctx), Some(last));
    m.mdi.toggle(last);
    m.settle(area);
    assert!(near(m.rect(li), area.shrink(1.0), 2.0));
    m.mdi.toggle(last);
    m.settle(area);
    assert!(
        near(m.rect(li), c[6], 2.0),
        "{:?} vs {:?}",
        m.rect(li),
        c[6]
    );
    // Cascade twice: same result (idempotent).
    let ids2 = m.mdi.arrangeable(&m.ctx);
    m.mdi.cascade(&ids2, area);
    m.settle(area);
    for (k, id) in ids2.iter().enumerate() {
        let i = m.ids.iter().position(|x| x == id).unwrap();
        assert!(near(m.rect(i), c[k], 2.0));
    }
}

/// 30 real windows with a minimum size: Tile / Tile h / Tile v keep every window inside the
/// area and at least its minimum size; nothing NaN.
#[test]
fn tile_30_real_windows() {
    let area = Rect::from_min_max(pos2(0.0, 30.0), pos2(1600.0, 960.0));
    let mut m = Multi::new(30, true);
    m.min = [240.0, 160.0];
    m.settle(area);
    for which in 0..3 {
        let ids = m.mdi.arrangeable(&m.ctx);
        assert_eq!(ids.len(), 30);
        match which {
            0 => m.mdi.tile(&ids, area),
            1 => m.mdi.tile_strips(&ids, area, true),
            _ => m.mdi.tile_strips(&ids, area, false),
        }
        m.settle(area);
        for k in 0..30 {
            let r = m.rect(k);
            assert!(finite(&r));
            assert!(
                r.min.x >= area.min.x - 1.0
                    && r.min.y >= area.min.y - 1.0
                    && r.max.x <= area.max.x + 1.0
                    && r.max.y <= area.max.y + 1.0,
                "layout {which} k {k}: {r:?}"
            );
            assert!(
                r.width() >= m.min[0] - 1.0 && r.height() >= m.min[1] - 1.0,
                "layout {which} k {k}: {r:?}"
            );
        }
    }
}

/// The main window shrinks after an arrangement: a maximized window follows, Dock all /
/// a restored placement keep the window inside the new area; a later Tile uses it.
#[test]
fn area_shrinks_after_arrangement() {
    let big = Rect::from_min_max(pos2(0.0, 30.0), pos2(1600.0, 960.0));
    let small = Rect::from_min_max(pos2(0.0, 30.0), pos2(500.0, 400.0));
    let mut m = Multi::new(2, false);
    m.settle(big);
    let ids = m.mdi.arrangeable(&m.ctx);
    m.mdi.tile(&ids, big);
    m.settle(big);
    m.settle(small);
    m.mdi.tile(&ids, small);
    m.settle(small);
    for k in 0..2 {
        let r = m.rect(k);
        assert!(
            r.max.x <= small.max.x + 1.0 && r.max.y <= small.max.y + 1.0,
            "{k}: {r:?} in {small:?}"
        );
    }
}

/// Saved placements restored into small / degenerate areas: inside the area, never NaN; NaN
/// or non-positive saved sizes are ignored.
#[test]
fn restore_placement_edge_cases() {
    let id = Id::unique("g10-rp");
    let p = sa_session::Placement {
        rect: [900.0, 700.0, 1400.0, 900.0],
        maximized: false,
        collapsed: false,
        floating: None,
    };
    for (name, area) in areas() {
        let mut m = Mdi::default();
        m.restore_placement(id, &p, area);
        if let Some(q) = m.placement(id, area) {
            let r = Rect::from_min_size(
                pos2(area.min.x + q.rect[0], area.min.y + q.rect[1]),
                vec2(q.rect[2], q.rect[3]),
            );
            assert!(finite(&r), "{name}: {q:?}");
            // At least one point large, inside the area unless the area is smaller than that.
            if area.width() >= 1.0 && area.height() >= 1.0 {
                assert!(inside(&r, &area), "{name}: {r:?} not in {area:?}");
            }
        }
    }
    let area = Rect::from_min_size(pos2(0.0, 20.0), vec2(1200.0, 800.0));
    for bad in [
        [f32::NAN, 0.0, 100.0, 100.0],
        [0.0, 0.0, f32::INFINITY, 100.0],
        [0.0, 0.0, 0.0, 100.0],
        [0.0, 0.0, 100.0, -5.0],
    ] {
        let mut m = Mdi::default();
        m.restore_placement(
            id,
            &sa_session::Placement {
                rect: bad,
                maximized: true,
                collapsed: true,
                floating: Some([0.0, 0.0, 100.0, 100.0]),
            },
            area,
        );
        assert!(m.placement(id, area).is_none(), "{bad:?}");
        assert!(!m.any_floating(), "{bad:?}");
    }
    // Floating with a tiny / zero OS window size: not floating.
    for f in [[0.0, 0.0, 0.5, 100.0], [0.0, 0.0, 100.0, 0.0]] {
        let mut m = Mdi::default();
        m.restore_placement(
            id,
            &sa_session::Placement {
                floating: Some(f),
                ..p
            },
            area,
        );
        assert!(!m.any_floating(), "{f:?}");
    }
    // Collapsed + floating: floating wins (expanded); its placement keeps the floating rect.
    let mut m = Mdi::default();
    let cf = sa_session::Placement {
        rect: [10.0, 10.0, 300.0, 200.0],
        maximized: false,
        collapsed: true,
        floating: Some([50.0, 60.0, 700.0, 500.0]),
    };
    m.restore_placement(id, &cf, area);
    assert!(m.any_floating() && !m.is_collapsed(id));
    let q = m.placement(id, area).unwrap();
    assert_eq!(q.floating, cf.floating);
    assert!(!q.collapsed);
    // Maximized fixed-size window: never maximized.
    let mut m = Mdi::default();
    m.set_fixed_size(id, vec2(400.0, 400.0));
    m.restore_placement(
        id,
        &sa_session::Placement {
            maximized: true,
            ..cf
        },
        area,
    );
    assert!(!m.is_maximized(id));
}

/// Pop out / Dock with nothing or unknown windows; forget of a floating window; Dock all
/// twice. No panics, consistent state.
#[test]
fn float_commands_on_nothing() {
    let ctx = egui::Context::default();
    let mut m = Mdi::default();
    m.multi_viewport = true;
    let id = Id::unique("g10-none");
    assert_eq!(m.float_target(&ctx), None);
    m.toggle_float(&ctx, id);
    m.dock(id);
    m.dock_all();
    m.dock_all();
    assert!(!m.any_floating());
    m.restore_placement(
        id,
        &sa_session::Placement {
            rect: [0.0, 0.0, 300.0, 200.0],
            maximized: false,
            collapsed: false,
            floating: Some([10.0, 10.0, 300.0, 200.0]),
        },
        Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0)),
    );
    assert!(m.any_floating());
    m.forget(id);
    assert!(!m.any_floating());
    m.toggle_max(&ctx, id);
    m.activate(&ctx, id);
    m.reset();
    assert!(m.multi_viewport, "reset keeps the platform flag");
}

/// Colours of 8+ files: the first 7 distinct, then each entry used once more before any is
/// used three times (the least used); closing a file frees its entry for the next new file
/// while the closed one keeps its own; out-of-range saved entries wrap.
#[test]
fn file_colors_many_files() {
    let mut c = FileColors::default();
    let mut open: Vec<u64> = Vec::new();
    for r in 0..21u64 {
        let e = c.assign(r, open.clone());
        open.push(r);
        assert_eq!(usize::from(e), (r as usize) % 7, "file {r}");
    }
    let mut uses = [0; 7];
    for r in &open {
        uses[usize::from(c.get(*r).unwrap())] += 1;
    }
    assert_eq!(uses, [3; 7]);
    // Close files 2 and 9 (both entry 2): the next new file takes entry 2.
    open.retain(|r| *r != 2 && *r != 9);
    assert_eq!(c.assign(100, open.clone()), 2);
    assert_eq!(c.get(2), Some(2), "closed file keeps its entry");
    // Reopening the closed one (Undo): the same entry, even though 2 is used again.
    assert_eq!(c.assign(2, open.clone()), 2);
    // Saved out-of-range entries.
    for (raw, want) in [(7u8, 0u8), (13, 6), (255, 255 % 7)] {
        c.set(500 + u64::from(raw), raw);
        assert_eq!(c.get(500 + u64::from(raw)), Some(want));
    }
    assert_eq!(file_color(255), FILE_PALETTE[255 % 7]);
    // Others including unknown roots and the root itself: ignored.
    let mut c = FileColors::default();
    assert_eq!(c.assign(1, [1, 2, 3]), 0);
}

/// A window whose content does not fill its whole height (the signal windows' content ends a
/// few points above the bottom): Maximize → Restore, Collapse → Expand and Minimize all →
/// Restore all must give back the same rectangle, not one a few points smaller every cycle.
#[test]
fn cycles_keep_rect_when_content_does_not_fill() {
    let area = Rect::from_min_max(pos2(0.0, 30.0), pos2(1600.0, 960.0));
    let mut m = Multi::new(1, false);
    m.slack = 6.0;
    m.settle(area);
    let r0 = m.rect(0);
    let id = m.ids[0];
    let mut seen = Vec::new();
    for _ in 0..3 {
        m.mdi.toggle(id);
        m.settle(area);
        m.mdi.toggle(id);
        m.settle(area);
        seen.push(("max/restore", m.rect(0)));
    }
    for _ in 0..3 {
        m.mdi.toggle_collapse(id);
        m.settle(area);
        m.mdi.toggle_collapse(id);
        m.settle(area);
        seen.push(("collapse/expand", m.rect(0)));
    }
    for _ in 0..3 {
        m.mdi.minimize_all(&[id], area);
        m.settle(area);
        m.mdi.restore_all(&[id]);
        m.settle(area);
        seen.push(("minimize/restore all", m.rect(0)));
    }
    let bad: Vec<_> = seen.iter().filter(|(_, r)| !near(*r, r0, 2.0)).collect();
    assert!(bad.is_empty(), "start {r0:?}; drifted: {bad:?}");
}

/// More windows than cells (a small main window): the windows stacked on a cell are offset
/// "like a cascade" (doc of `tile_rects_min`), so every title bar stays visible. When the
/// cell fills the whole area the offset must not be clamped away.
#[test]
fn stacked_tiles_keep_title_bars_visible() {
    let area = Rect::from_min_size(pos2(0.0, 30.0), vec2(640.0, 330.0));
    let min = vec2(480.0, 300.0);
    for (lay, r) in [
        ("tile", tile_rects_min(3, area, min)),
        ("tile_h", tile_strips(3, area, true, min)),
        ("tile_v", tile_strips(3, area, false, min)),
    ] {
        for k in 1..r.len() {
            let dy = r[k].top() - r[k - 1].top();
            assert!(
                dy >= 10.0,
                "{lay}: windows {} and {k} stacked {dy} pt apart: {r:?}",
                k - 1
            );
        }
    }
}
