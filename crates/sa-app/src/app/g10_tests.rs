//! Tester's workflow / edge tests of G-10 (GitHub issue #5) on the whole application in a
//! headless egui context: the Windows menu commands with 0 and several windows, colours per
//! file with many files (palette wrap), closing / reopening / Undo / Redo, derived chains of
//! depth 5 and module windows, Save / Open Session with floating windows and colours (also
//! with colours off and old session files without the new fields), and settings.json edge
//! cases.

use super::*;
use crate::loader::LoadSource;
use sa_analysis::{OpKind, Operation};
use std::time::{Duration, Instant};

fn app() -> SaApp {
    SaApp::with_context(egui::Context::default(), None, Default::default())
}

const SCREEN: egui::Vec2 = egui::vec2(1400.0, 900.0);

/// One full frame of the app (no GPU).
fn frame(a: &mut SaApp) {
    let ctx = a.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..Default::default()
    };
    let mut f = eframe::Frame::_new_kittest();
    let out = ctx.run_ui(input, |ui| eframe::App::ui(a, ui, &mut f));
    out.drop_without_applying_deltas();
}

fn frames(a: &mut SaApp, n: usize) {
    for _ in 0..n {
        frame(a);
    }
}

/// Run the job loop until `done` (60 s limit).
fn pump(a: &mut SaApp, what: &str, done: impl Fn(&SaApp) -> bool) {
    let t0 = Instant::now();
    loop {
        a.poll_jobs();
        if done(a) && a.jobs.is_empty() {
            return;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "{what}: timed out; errors {:?}",
            a.errors
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sa-g10t-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A short QPSK recording from sa-gen (seed → distinct files).
fn wav(d: &Path, name: &str, seed: u64) -> PathBuf {
    let p = sa_gen::ShapedParams {
        constellation: sa_gen::Constellation::Qpsk,
        pulse: sa_gen::Pulse::rrc(0.35),
        sample_rate: 8000.0,
        carrier: 1800.0,
        baud: 1200.0,
        len: 8_000,
        amp: 0.3,
        complex: false,
        seed,
    };
    let x = sa_gen::add_awgn(&sa_gen::shaped(&p), 30.0, seed + 1);
    let path = d.join(name);
    sa_io::write_wav_file_meta(&path, &x, 8000.0, sa_io::WavSampleFormat::Float32, None).unwrap();
    path
}

fn open(a: &mut SaApp, path: &Path) -> DocId {
    let n = a.graph.len();
    a.start_load(path.to_path_buf(), LoadSource::Wav(ChannelSelection::LEFT));
    pump(a, "open", |a| a.graph.len() == n + 1);
    *a.graph.ids().last().unwrap()
}

fn run_op(a: &mut SaApp, parent: DocId, op: Operation) -> DocId {
    let n = a.graph.len();
    a.start_op(parent, op, OpenAs::Sonogram);
    pump(a, "op", |a| a.graph.len() == n + 1);
    *a.graph.ids().last().unwrap()
}

fn by_title(a: &SaApp, title: &str) -> DocId {
    a.graph
        .iter()
        .find(|n| n.title == title)
        .map(|n| n.id)
        .unwrap_or_else(|| panic!("no window '{title}'"))
}

fn save(a: &mut SaApp, path: &Path) {
    a.save_session(path.to_path_buf());
    pump(a, "save", |_| path.exists());
    assert!(a.errors.is_empty(), "{:?}", a.errors);
}

/// The Windows-menu commands.
fn windows_menu() -> Vec<Command> {
    commands::in_menu(Menu::Windows).map(|c| c.cmd).collect()
}

/// Docked windows shown in the last frame and their content rectangles.
fn docked(a: &SaApp) -> Vec<(Id, egui::Rect)> {
    a.mdi
        .windows()
        .iter()
        .filter(|w| w.managed && !w.floating)
        .map(|w| (w.id, w.content))
        .collect()
}

fn finite(r: egui::Rect) -> bool {
    [r.min.x, r.min.y, r.max.x, r.max.y]
        .iter()
        .all(|v| v.is_finite())
}

/// Windows menu with no window: every arrangement / window command is disabled with a
/// reason, CloseAllWindows stays enabled; running each anyway does nothing and never panics.
#[test]
fn windows_menu_with_no_windows() {
    let mut a = app();
    frames(&mut a, 3);
    assert!(a.mdi.windows().is_empty());
    let env = a.cmd_env();
    let mut enabled = Vec::new();
    for c in windows_menu() {
        if env.check(c).is_ok() {
            enabled.push(c);
        }
    }
    assert_eq!(
        enabled,
        vec![Command::CloseAllWindows],
        "enabled with 0 windows"
    );
    for c in [
        Command::Cascade,
        Command::Tile,
        Command::TileHorizontally,
        Command::TileVertically,
        Command::ArrangeIcons,
        Command::MinimizeAll,
        Command::RestoreAll,
        Command::FloatWindow,
    ] {
        assert_eq!(env.check(c), Err("no window".to_string()), "{c:?}");
    }
    assert_eq!(
        env.check(Command::DockAll),
        Err("no floating window".to_string())
    );
    assert!(env.check(Command::Maximize).is_err());
    // Forced (as a stale shortcut could): no panic, nothing appears.
    let ctx = a.ctx.clone();
    for c in windows_menu() {
        a.run_command(&ctx, c);
        frame(&mut a);
    }
    assert!(a.graph.is_empty() && a.mdi.windows().is_empty());
    assert!(!a.mdi.any_floating());
}

/// With documents open (maximized by default, as in the app): every Windows-menu command is
/// enabled except Dock all (nothing floats); each arrangement keeps every docked window
/// inside the MDI area with finite geometry; Tile / Tile h / Tile v do not overlap; Minimize
/// all → Restore all twice gives back the tiled rectangles; Cascade after Maximize restores.
#[test]
fn windows_menu_arrangements_on_documents() {
    let d = tmp("arrange");
    let mut a = app();
    for k in 0..4 {
        let p = wav(&d, &format!("f{k}.wav"), 10 + k);
        open(&mut a, &p);
    }
    frames(&mut a, 6);
    assert_eq!(docked(&a).len(), 4, "{:?}", a.mdi.windows());
    let env = a.cmd_env();
    for c in windows_menu() {
        let r = env.check(c);
        if c == Command::DockAll {
            assert!(r.is_err(), "{c:?}");
        } else {
            assert!(r.is_ok(), "{c:?}: {r:?}");
        }
    }
    // New windows opened maximized (default option).
    for id in a.graph.ids() {
        assert!(a.mdi.is_maximized(doc_window_id(id)), "{id}");
    }
    let ctx = a.ctx.clone();
    let area = a.doc_area;
    assert!(area.is_positive() && finite(area), "{area:?}");
    let tol = 2.0;
    let inside = |r: egui::Rect| {
        r.min.x >= area.min.x - tol
            && r.min.y >= area.min.y - tol
            && r.max.x <= area.max.x + tol
            && r.max.y <= area.max.y + tol
    };
    let mut tiled = Vec::new();
    for cmd in [
        Command::Cascade,
        Command::Tile,
        Command::TileHorizontally,
        Command::TileVertically,
    ] {
        a.run_command(&ctx, cmd);
        frames(&mut a, 6);
        let w = docked(&a);
        assert_eq!(w.len(), 4, "{cmd:?}");
        for (id, r) in &w {
            assert!(finite(*r), "{cmd:?}: {r:?}");
            assert!(inside(*r), "{cmd:?}: {r:?} outside {area:?}");
            assert!(!a.mdi.is_maximized(*id) && !a.mdi.is_collapsed(*id));
        }
        if cmd != Command::Cascade {
            for (i, (_, x)) in w.iter().enumerate() {
                for (_, y) in &w[i + 1..] {
                    assert!(
                        !x.shrink(1.0).intersects(y.shrink(1.0)),
                        "{cmd:?}: {x:?} overlaps {y:?}"
                    );
                }
            }
        }
        if cmd == Command::Tile {
            tiled = w.clone();
        }
    }
    a.run_command(&ctx, Command::Tile);
    frames(&mut a, 6);
    let before = docked(&a);
    assert_eq!(before.len(), tiled.len());
    // Drift is collected and asserted at the end (the other checks still run).
    let mut drift = Vec::new();
    for cycle in 0..2 {
        a.run_command(&ctx, Command::MinimizeAll);
        frames(&mut a, 6);
        for (id, r) in docked(&a) {
            assert!(a.mdi.is_collapsed(id), "cycle {cycle}");
            // Title bars along the bottom of the area.
            assert!(r.top() > area.center().y, "cycle {cycle}: bar {r:?}");
            assert!(inside(r), "cycle {cycle}: bar {r:?}");
        }
        a.run_command(&ctx, Command::RestoreAll);
        frames(&mut a, 6);
        let after = docked(&a);
        for (id, r) in &before {
            let back = after.iter().find(|(i, _)| i == id).unwrap().1;
            if (back.min - r.min).length() >= 2.0 || (back.max - r.max).length() >= 2.0 {
                drift.push(format!("cycle {cycle}: {back:?} vs tiled {r:?}"));
            }
        }
    }
    // Maximize the active window, then Cascade: none maximized, all inside, offset bars.
    a.run_command(&ctx, Command::Maximize);
    frames(&mut a, 4);
    assert!(
        a.graph
            .ids()
            .iter()
            .any(|i| a.mdi.is_maximized(doc_window_id(*i)))
    );
    a.run_command(&ctx, Command::Cascade);
    frames(&mut a, 6);
    let w = docked(&a);
    for (id, r) in &w {
        assert!(!a.mdi.is_maximized(*id) && inside(*r), "{r:?}");
    }
    let mut tops: Vec<f32> = w.iter().map(|(_, r)| r.top()).collect();
    tops.sort_by(f32::total_cmp);
    assert!(
        tops.windows(2).all(|p| p[1] - p[0] > 10.0),
        "cascade title bars not offset: {tops:?}"
    );
    // Arrange icons with nothing minimized: no change, no panic.
    a.run_command(&ctx, Command::ArrangeIcons);
    frames(&mut a, 3);
    assert!(
        a.graph
            .ids()
            .iter()
            .all(|i| !a.mdi.is_collapsed(doc_window_id(*i)))
    );
    // Numbered list source: every document window is registered with its title.
    for id in a.graph.ids() {
        assert!(a.mdi.windows().iter().any(|w| w.id == doc_window_id(id)));
    }
    let _ = std::fs::remove_dir_all(&d);
    assert!(
        drift.is_empty(),
        "Minimize all → Restore all does not give back the tiled rectangles:\n{}",
        drift.join("\n")
    );
}

/// Options ▸ New windows ▸ Cascaded: new documents open at normal size, cascaded (each at a
/// different place), none maximized.
#[test]
fn new_windows_cascaded() {
    let d = tmp("cascaded");
    let mut a = app();
    a.mdi.open_maximized = false;
    for k in 0..3 {
        let p = wav(&d, &format!("c{k}.wav"), 30 + k);
        open(&mut a, &p);
        frames(&mut a, 3);
    }
    frames(&mut a, 3);
    let w = docked(&a);
    assert_eq!(w.len(), 3);
    for (id, r) in &w {
        assert!(!a.mdi.is_maximized(*id));
        assert!(finite(*r));
    }
    let mut mins: Vec<egui::Pos2> = w.iter().map(|(_, r)| r.min).collect();
    mins.dedup_by(|x, y| (*x - *y).length() < 1.0);
    assert_eq!(
        mins.len(),
        3,
        "cascaded windows on top of each other: {w:?}"
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// 9 files: the first 7 get the 7 Okabe–Ito colours, 8 and 9 wrap to the least used ones;
/// each colour is used by at most 2 files. Closing a file (its colour stays assigned for the
/// session) and Undo give it the same colour; a new file after a close takes the least used
/// entry among the open files.
#[test]
fn colours_with_many_files_close_reopen_undo() {
    let d = tmp("colors9");
    let mut a = app();
    let mut roots = Vec::new();
    for k in 0..9 {
        let p = wav(&d, &format!("m{k}.wav"), 100 + k);
        roots.push(open(&mut a, &p));
    }
    a.update_tints();
    let entries: Vec<u8> = roots
        .iter()
        .map(|r| a.colors.get(r.0).expect("assigned"))
        .collect();
    assert_eq!(&entries[..7], &[0, 1, 2, 3, 4, 5, 6], "{entries:?}");
    assert_eq!(&entries[7..], &[0, 1], "{entries:?}");
    let mut uses = [0; 7];
    for e in &entries {
        uses[usize::from(*e)] += 1;
    }
    assert!(uses.iter().all(|u| *u >= 1 && *u <= 2), "{uses:?}");
    for (r, e) in roots.iter().zip(&entries) {
        assert_eq!(a.doc_color(*r), Some(crate::mdi::file_color(*e)));
        assert_eq!(
            a.mdi.tint(doc_window_id(*r)),
            Some(crate::mdi::file_color(*e))
        );
    }
    // Close file 3 (entry 3); undo → same colour.
    let r3 = roots[3];
    a.close_docs(&[r3], Some("close m3".into()));
    a.update_tints();
    assert!(!a.graph.contains(r3));
    assert!(a.undo());
    pump(&mut a, "undo close", |a| a.graph.contains(r3));
    a.update_tints();
    assert_eq!(a.colors.get(r3.0), Some(3));
    assert_eq!(
        a.mdi.tint(doc_window_id(r3)),
        Some(crate::mdi::file_color(3))
    );
    // Redo closes it again. Among the open files entry 3 is now unused (0, 1 twice, the rest
    // once): a new file takes it, as documented (least used by the other open files).
    assert!(a.redo());
    pump(&mut a, "redo close", |a| !a.graph.contains(r3));
    let p = wav(&d, "new.wav", 999);
    let n = open(&mut a, &p);
    a.update_tints();
    assert_eq!(a.colors.get(n.0), Some(3));
    // Undo the close of m3 is no longer the last step; the new file's colour is stable over
    // frames.
    frames(&mut a, 2);
    assert_eq!(a.colors.get(n.0), Some(3));
    assert_eq!(a.colors.get(r3.0), Some(3), "closed file keeps its entry");
    let _ = std::fs::remove_dir_all(&d);
}

/// A derived chain of depth 5 (Filter → Shift → Resample → Filter → Shift) and its module
/// windows (Spectrum, PhasePlane, Harmonics, WF) have the root file's colour; a second file's
/// chain another one; closing middle documents keeps the colour of the descendants (and of
/// the closed ones in History); Undo / Redo keep it; colours off removes all tints and back
/// on restores the same colours.
#[test]
fn colours_follow_a_depth_5_chain_and_module_windows() {
    let d = tmp("chain5");
    let mut a = app();
    let root = open(&mut a, &wav(&d, "root.wav", 1));
    let other = open(&mut a, &wav(&d, "other.wav", 2));
    let mut chain = vec![root];
    let ops = [
        OpKind::Filter,
        OpKind::Shift,
        OpKind::Resample,
        OpKind::Filter,
        OpKind::Shift,
    ];
    for (k, kind) in ops.iter().enumerate() {
        let parent = *chain.last().unwrap();
        a.graph.get_mut(parent).unwrap().selection = Selection::default().with_freq(1000.0, 2600.0);
        let mut op = Operation::new(*kind);
        match kind {
            OpKind::Shift => op.params.hz = Some(-100.0 - k as f64),
            OpKind::Resample => op.params.sr = Some(9600.0),
            _ => {}
        }
        chain.push(run_op(&mut a, parent, op));
    }
    assert_eq!(chain.len(), 6);
    let leaf = *chain.last().unwrap();
    a.open_spectrum(leaf);
    a.open_phaseplane(leaf);
    a.open_harmonics(leaf, None);
    a.open_wave(leaf);
    pump(&mut a, "module jobs", |_| true);
    frames(&mut a, 3);
    a.update_tints();
    let c_root = a.doc_color(root).expect("root colour");
    let c_other = a.doc_color(other).expect("other colour");
    assert_ne!(c_root, c_other);
    for id in &chain {
        assert_eq!(a.root_doc(*id), root, "{id}");
        assert_eq!(a.doc_color(*id), Some(c_root), "{id}");
        assert_eq!(a.mdi.tint(doc_window_id(*id)), Some(c_root), "{id}");
    }
    let win = |kind: &str, w: u64| Id::unique((kind, w));
    let sp = win("spectrum", a.spectra.last().unwrap().id);
    let pp = win("phaseplane", a.phaseplanes.last().unwrap().id);
    let hm = win("harmonics", a.harmonics.last().unwrap().id);
    for (name, id) in [("spectrum", sp), ("phaseplane", pp), ("harmonics", hm)] {
        assert_eq!(a.mdi.tint(id), Some(c_root), "{name}");
    }
    assert_eq!(a.mdi.tint(wave_window_id(leaf)), Some(c_root), "WF");
    // Close the 2nd and 4th documents of the chain (one Undo step each).
    a.close_docs(&[chain[2]], Some("close 2".into()));
    a.close_docs(&[chain[4]], Some("close 4".into()));
    a.update_tints();
    assert_eq!(a.root_doc(leaf), root);
    assert_eq!(a.doc_color(leaf), Some(c_root));
    assert_eq!(a.doc_color(chain[2]), Some(c_root), "closed doc (History)");
    assert_eq!(a.doc_color(chain[4]), Some(c_root), "closed doc (History)");
    // Close the root file itself: its descendants keep the colour.
    a.close_docs(&[root], Some("close root".into()));
    a.update_tints();
    assert_eq!(a.root_doc(leaf), root);
    assert_eq!(a.mdi.tint(doc_window_id(leaf)), Some(c_root));
    assert_eq!(a.mdi.tint(pp), Some(c_root));
    // Undo all three closes; colours unchanged.
    for _ in 0..3 {
        assert!(a.undo());
        pump(&mut a, "undo", |a| !a.history.busy());
    }
    a.update_tints();
    for id in &chain {
        assert!(a.graph.contains(*id), "{id} back");
        assert_eq!(a.mdi.tint(doc_window_id(*id)), Some(c_root), "{id}");
    }
    assert!(a.redo());
    pump(&mut a, "redo", |a| !a.history.busy());
    a.update_tints();
    assert_eq!(a.mdi.tint(doc_window_id(leaf)), Some(c_root));
    // Colours off and on again.
    a.file_colors_on = false;
    a.update_tints();
    for id in a.graph.ids() {
        assert_eq!(a.mdi.tint(doc_window_id(id)), None);
    }
    assert_eq!(a.mdi.tint(pp), None);
    assert_eq!(a.mdi.tint(wave_window_id(leaf)), None);
    a.file_colors_on = true;
    a.update_tints();
    assert_eq!(a.mdi.tint(doc_window_id(leaf)), Some(c_root));
    assert_eq!(a.mdi.tint(doc_window_id(other)), Some(c_other));
    assert_eq!(a.mdi.tint(sp), Some(c_root));
    // Closing a module window and opening another: coloured too.
    a.phaseplanes.clear();
    a.open_phaseplane(leaf);
    a.update_tints();
    let pp2 = win("phaseplane", a.phaseplanes.last().unwrap().id);
    assert_eq!(a.mdi.tint(pp2), Some(c_root));
    // A full frame with all of this does not panic.
    frames(&mut a, 3);
    let _ = std::fs::remove_dir_all(&d);
}

/// Remove `key` from every object of a JSON value (an "old" session file).
fn strip(v: &mut serde_json::Value, key: &str) -> usize {
    match v {
        serde_json::Value::Object(m) => {
            let mut n = usize::from(m.remove(key).is_some());
            for x in m.values_mut() {
                n += strip(x, key);
            }
            n
        }
        serde_json::Value::Array(a) => a.iter_mut().map(|x| strip(x, key)).sum(),
        _ => 0,
    }
}

/// Save / Open Session: floating + collapsed + colours round trip; a session saved with
/// colours off still carries the colours (restored when turned on); a session file without
/// the new fields (`color`, `floating`) loads docked with fresh colours.
#[test]
fn session_round_trip_floating_colours_and_old_files() {
    let d = tmp("sess");
    let mut a = app();
    let f1 = open(&mut a, &wav(&d, "s1.wav", 7));
    let f2 = open(&mut a, &wav(&d, "s2.wav", 8));
    let f3 = open(&mut a, &wav(&d, "s3.wav", 9));
    frames(&mut a, 4);
    // Non-default entries: 5, 2, 6.
    a.colors.set(f1.0, 5);
    a.colors.set(f2.0, 2);
    a.colors.set(f3.0, 6);
    a.tint_sig = None;
    a.update_tints();
    let area = a.doc_area;
    let fl = sa_session::Placement {
        rect: [30.0, 20.0, 500.0, 300.0],
        maximized: false,
        collapsed: false,
        floating: Some([-1200.0, 50.0, 640.0, 420.0]),
    };
    a.mdi.restore_placement(doc_window_id(f1), &fl, area);
    let col = sa_session::Placement {
        rect: [60.0, 40.0, 450.0, 280.0],
        maximized: false,
        collapsed: true,
        floating: None,
    };
    a.mdi.restore_placement(doc_window_id(f2), &col, area);
    frames(&mut a, 4);
    let env = a.cmd_env();
    assert!(env.check(Command::DockAll).is_ok(), "a window floats");
    let titles: Vec<String> = [f1, f2, f3]
        .iter()
        .map(|i| a.graph.get(*i).unwrap().title.clone())
        .collect();
    // Saved with colours OFF.
    a.file_colors_on = false;
    a.update_tints();
    let file = d.join("g10.sasession");
    save(&mut a, &file);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"floating\""), "floating not saved");
    assert!(text.contains("\"color\""), "colours not saved");

    let mut b = app();
    b.file_colors_on = false;
    b.open_session(file.clone());
    pump(&mut b, "restore", |b| b.graph.len() == 3);
    assert!(b.errors.is_empty(), "{:?}", b.errors);
    frames(&mut b, 4);
    let ids: Vec<DocId> = titles.iter().map(|t| by_title(&b, t)).collect();
    for id in &ids {
        assert_eq!(b.doc_color(*id), None, "colours off");
        assert_eq!(b.mdi.tint(doc_window_id(*id)), None);
    }
    b.file_colors_on = true;
    b.update_tints();
    for (id, e) in ids.iter().zip([5u8, 2, 6]) {
        assert_eq!(b.colors.get(id.0), Some(e), "{id}");
        assert_eq!(
            b.mdi.tint(doc_window_id(*id)),
            Some(crate::mdi::file_color(e))
        );
    }
    let p1 = b.mdi.placement(doc_window_id(ids[0]), b.doc_area).unwrap();
    assert_eq!(p1.floating, fl.floating);
    let p2 = b.mdi.placement(doc_window_id(ids[1]), b.doc_area).unwrap();
    assert!(p2.collapsed && p2.floating.is_none(), "{p2:?}");
    assert!(b.cmd_env().check(Command::DockAll).is_ok());
    // Dock all: nothing floats; the window is shown docked inside the area.
    let ctx = b.ctx.clone();
    b.run_command(&ctx, Command::DockAll);
    frames(&mut b, 4);
    assert!(!b.mdi.any_floating());
    assert!(b.cmd_env().check(Command::DockAll).is_err());
    let w = b
        .mdi
        .windows()
        .iter()
        .find(|w| w.id == doc_window_id(ids[0]))
        .expect("docked window shown")
        .clone();
    assert!(!w.floating);

    // An old session file: no "color", no "floating".
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(strip(&mut v, "color") >= 3);
    assert!(strip(&mut v, "floating") >= 1);
    let old = d.join("old.sasession");
    std::fs::write(&old, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    let mut c = app();
    c.open_session(old);
    pump(&mut c, "restore old", |c| c.graph.len() == 3);
    assert!(c.errors.is_empty(), "{:?}", c.errors);
    frames(&mut c, 4);
    c.update_tints();
    assert!(!c.mdi.any_floating());
    let ids: Vec<DocId> = titles.iter().map(|t| by_title(&c, t)).collect();
    let got: Vec<u8> = ids.iter().map(|i| c.colors.get(i.0).unwrap()).collect();
    let mut s = got.clone();
    s.sort_unstable();
    s.dedup();
    assert_eq!(s.len(), 3, "fresh distinct colours: {got:?}");
    let _ = std::fs::remove_dir_all(&d);
}

/// CloseAllWindows with floating, minimized and coloured windows: everything forgotten, the
/// options kept; the next file starts at palette entry 0.
#[test]
fn close_all_resets_floating_and_colours() {
    let d = tmp("closeall");
    let mut a = app();
    let f1 = open(&mut a, &wav(&d, "a.wav", 3));
    let _f2 = open(&mut a, &wav(&d, "b.wav", 4));
    frames(&mut a, 3);
    a.colors.set(f1.0, 4);
    a.tint_sig = None;
    let area = a.doc_area;
    a.mdi.restore_placement(
        doc_window_id(f1),
        &sa_session::Placement {
            rect: [10.0, 10.0, 400.0, 300.0],
            maximized: false,
            collapsed: false,
            floating: Some([100.0, 100.0, 400.0, 300.0]),
        },
        area,
    );
    let ctx = a.ctx.clone();
    a.run_command(&ctx, Command::MinimizeAll);
    frames(&mut a, 3);
    a.mdi.open_maximized = false;
    a.file_colors_on = false;
    a.run_command(&ctx, Command::CloseAllWindows);
    frames(&mut a, 3);
    assert!(a.graph.is_empty() && !a.mdi.any_floating());
    assert!(a.mdi.windows().is_empty());
    assert!(!a.mdi.open_maximized, "option kept");
    assert!(!a.file_colors_on, "option kept");
    a.file_colors_on = true;
    let n = open(&mut a, &wav(&d, "c.wav", 5));
    a.update_tints();
    assert_eq!(a.colors.get(n.0), Some(0));
    let _ = std::fs::remove_dir_all(&d);
}

/// settings.json: missing file, missing directory, empty file, broken JSON, wrong types, a
/// directory in place of the file, a read-only directory → defaults (or an error from
/// save_to), never a panic; the temporary file is never left behind.
#[test]
fn settings_file_edge_cases() {
    use crate::settings::Settings;
    let d = tmp("settings");
    let f = d.join("settings.json");
    assert_eq!(Settings::load_from(&f), Settings::default(), "missing");
    assert_eq!(
        Settings::load_from(&d.join("no/such/dir/settings.json")),
        Settings::default()
    );
    for bad in [
        "",
        "{",
        "null",
        "[]",
        "42",
        "\u{feff}{}",
        r#"{"file_colors": "yes"}"#,
        r#"{"new_windows_maximized": 1}"#,
    ] {
        std::fs::write(&f, bad).unwrap();
        assert_eq!(Settings::load_from(&f), Settings::default(), "{bad:?}");
    }
    // Binary garbage (invalid UTF-8).
    std::fs::write(&f, [0xff, 0xfe, 0x00, 0x7b]).unwrap();
    assert_eq!(Settings::load_from(&f), Settings::default());
    // A directory where the file should be: load → defaults, save → error.
    let dir_as_file = d.join("dirfile.json");
    std::fs::create_dir_all(&dir_as_file).unwrap();
    assert_eq!(Settings::load_from(&dir_as_file), Settings::default());
    let s = Settings {
        new_windows_maximized: false,
        file_colors: false,
        ..Settings::default()
    };
    assert!(s.save_to(&dir_as_file).is_err());
    // A read-only directory (Unix permissions): save fails cleanly, no temporary left, old
    // file intact.
    #[cfg(unix)]
    {
        let ro = d.join("ro");
        std::fs::create_dir_all(&ro).unwrap();
        let rf = ro.join("settings.json");
        Settings::default().save_to(&rf).unwrap();
        let mut perm = std::fs::metadata(&ro).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        perm.set_mode(0o555);
        std::fs::set_permissions(&ro, perm.clone()).unwrap();
        // Root (and some filesystems) ignore the mode: then there is nothing to test here.
        let probe = ro.join("probe");
        let enforced = std::fs::File::create(&probe).is_err();
        if enforced {
            let res = s.save_to(&rf);
            let names: Vec<_> = std::fs::read_dir(&ro)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            perm.set_mode(0o755);
            std::fs::set_permissions(&ro, perm).unwrap();
            assert!(res.is_err(), "save into a read-only dir succeeded?");
            assert_eq!(names, vec![std::ffi::OsString::from("settings.json")]);
            assert_eq!(Settings::load_from(&rf), Settings::default());
        } else {
            eprintln!("skipped: directory permissions are not enforced");
            perm.set_mode(0o755);
            std::fs::set_permissions(&ro, perm).unwrap();
        }
    }
    // Unicode / spaces in the path, nested new directories: round trip.
    let deep = d.join("Signals Analyzer ü").join("a").join("settings.json");
    s.save_to(&deep).unwrap();
    assert_eq!(Settings::load_from(&deep), s);
    // The written file is plain JSON with both fields.
    let text = std::fs::read_to_string(&deep).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["new_windows_maximized"], false);
    assert_eq!(v["file_colors"], false);
    // Tests never touch the real settings (persist off under cfg(test)).
    assert!(!app().persist_settings);
    let _ = std::fs::remove_dir_all(&d);
}

/// Maximize → Restore and Collapse → Expand cycles on a signal window (cascaded mode, so it
/// has a normal rectangle): its rectangle comes back each time, no drift.
#[test]
fn doc_window_cycles_keep_its_rect() {
    let d = tmp("cycles");
    let mut a = app();
    a.mdi.open_maximized = false;
    let id = open(&mut a, &wav(&d, "cy.wav", 77));
    frames(&mut a, 6);
    let wid = doc_window_id(id);
    let rect = |a: &SaApp| {
        a.mdi
            .windows()
            .iter()
            .find(|w| w.id == wid)
            .unwrap()
            .content
    };
    let r0 = rect(&a);
    let mut seen = Vec::new();
    for _ in 0..3 {
        a.mdi.toggle(wid);
        frames(&mut a, 6);
        a.mdi.toggle(wid);
        frames(&mut a, 6);
        seen.push(("max/restore", rect(&a)));
    }
    for _ in 0..3 {
        a.mdi.toggle_collapse(wid);
        frames(&mut a, 6);
        a.mdi.toggle_collapse(wid);
        frames(&mut a, 6);
        seen.push(("collapse/expand", rect(&a)));
    }
    let area = a.doc_area;
    for _ in 0..3 {
        a.mdi.minimize_all(&[wid], area);
        frames(&mut a, 6);
        a.mdi.restore_all(&[wid]);
        frames(&mut a, 6);
        seen.push(("minimize all/restore all", rect(&a)));
    }
    let bad: Vec<_> = seen
        .iter()
        .filter(|(_, r)| (r.min - r0.min).length() > 2.0 || (r.max - r0.max).length() > 2.0)
        .collect();
    assert!(bad.is_empty(), "start {r0:?}; drifted: {bad:?}");
    let _ = std::fs::remove_dir_all(&d);
}
