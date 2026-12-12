//! Tester's tests of U-15 (wide value field 24 and frequency fields) and U-16 (frequency
//! read-outs with 2-3 decimals; number fields never round a value left without editing), on
//! the whole application in a headless egui context and on the shared number field. What is
//! shown is read back from egui's output shapes (text galleys and their positions), so the
//! checks do not reuse the code's own formatting or layout.

use super::*;
use crate::loader::LoadSource;
use crate::sonogram_view::{SonoState, rs_preset_text, rs_presets};
use crate::ui_kit::harness::Harness;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, pos2};
use std::time::{Duration, Instant};

const SR: f64 = 8000.0;
/// A measured Br with more decimals than any read-out shows (the GitHub issue's example).
const BR: f64 = 1199.90139;
/// A carrier with more decimals than the Carrier field shows.
const FC: f64 = 1_800.004_567;

// ------------------------------------------------------------------------------- harness

struct Run {
    a: SaApp,
    time: f64,
    screen: egui::Vec2,
}

impl Run {
    fn new(screen: egui::Vec2) -> Run {
        Run {
            a: SaApp::with_context(egui::Context::default(), None, Default::default()),
            time: 0.0,
            screen,
        }
    }

    fn frame_out(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.time += 0.03;
        let ctx = self.a.ctx.clone();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut f = eframe::Frame::_new_kittest();
        ctx.run_ui(input, |ui| eframe::App::ui(&mut self.a, ui, &mut f))
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.frame_out(events).drop_without_applying_deltas();
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.frame(Vec::new());
        }
    }

    /// One frame; the texts it painted with their rectangles.
    fn shot(&mut self) -> Vec<(String, Rect)> {
        let out = self.frame_out(Vec::new());
        let t = texts(&out);
        out.drop_without_applying_deltas();
        t
    }

    fn click(&mut self, p: Pos2) {
        self.time += 1.0;
        self.frame(vec![Event::PointerMoved(p)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        self.frames(2);
    }

    fn hover(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
        self.frames(1);
    }

    fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
        }
        self.frames(1);
    }

    fn pump(&mut self, what: &str, done: impl Fn(&SaApp) -> bool) {
        let t0 = Instant::now();
        loop {
            self.a.poll_jobs();
            self.frame(Vec::new());
            if done(&self.a) && self.a.jobs.is_empty() {
                return;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(90),
                "{what}: timed out; errors {:?}",
                self.a.errors
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn open(&mut self, path: &Path) -> DocId {
        let n = self.a.graph.len();
        self.a
            .start_load(path.to_path_buf(), LoadSource::Wav(ChannelSelection::LEFT));
        self.pump("open", |a| a.graph.len() == n + 1);
        self.frames(3);
        *self.a.graph.ids().last().unwrap()
    }

    fn raise(&mut self, id: egui::Id) {
        let ctx = self.a.ctx.clone();
        self.a.mdi.activate(&ctx, id);
        self.frames(3);
    }

    /// Rectangle of the widget `id` in the last frame.
    fn rect_of(&self, id: egui::Id) -> Rect {
        self.a
            .ctx
            .read_response(id)
            .unwrap_or_else(|| panic!("widget {id:?} not shown"))
            .rect
    }

    /// The text a focused number field shows (its edit buffer).
    fn edit_text(&self, id: egui::Id) -> Option<String> {
        self.a
            .ctx
            .data_mut(|d| d.get_temp::<String>(id.with("txt")))
    }
}

fn flatten(s: &Shape, out: &mut Vec<(String, Rect)>) {
    match s {
        Shape::Vec(v) => v.iter().for_each(|s| flatten(s, out)),
        Shape::Text(t) => out.push((
            t.galley.text().to_string(),
            Rect::from_min_size(t.pos, t.galley.size()),
        )),
        _ => {}
    }
}

fn texts(out: &egui::FullOutput) -> Vec<(String, Rect)> {
    let mut v = Vec::new();
    for c in &out.shapes {
        flatten(&c.shape, &mut v);
    }
    v
}

fn find<'a>(t: &'a [(String, Rect)], s: &str) -> Option<&'a Rect> {
    t.iter().find(|(x, _)| x == s).map(|(_, r)| r)
}

/// A number token `-0.0…0` (a negative zero read-out) anywhere in `s`.
fn has_negative_zero(s: &str) -> bool {
    let b = s.as_bytes();
    for (i, w) in b.windows(3).enumerate() {
        if w == b"-0." && (i == 0 || !b[i - 1].is_ascii_digit()) {
            let rest = &b[i + 3..];
            let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
            if digits > 0 && rest[..digits].iter().all(|c| *c == b'0') {
                return true;
            }
        }
    }
    false
}

/// `s` is a fixed-point number with exactly `dec` decimals.
fn has_decimals(s: &str, dec: usize) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    match s.split_once('.') {
        Some((i, f)) => {
            !i.is_empty()
                && i.bytes().all(|c| c.is_ascii_digit())
                && f.len() == dec
                && f.bytes().all(|c| c.is_ascii_digit())
        }
        None => false,
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sa-u1516t-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// QPSK 1200 Bd on 1800 Hz, 8 kHz, `len` samples, 30 dB SNR.
fn qpsk_wav(d: &Path, len: usize) -> PathBuf {
    let p = sa_gen::ShapedParams {
        constellation: sa_gen::Constellation::Qpsk,
        pulse: sa_gen::Pulse::rrc(0.35),
        sample_rate: SR,
        carrier: 1800.0,
        baud: 1200.0,
        len,
        amp: 0.3,
        complex: false,
        seed: 11,
    };
    let x = sa_gen::add_awgn(&sa_gen::shaped(&p), 30.0, 12);
    let path = d.join("qpsk.wav");
    sa_io::write_wav_file_meta(&path, &x, SR, sa_io::WavSampleFormat::Float32, None).unwrap();
    path
}

// --------------------------------------------------- number fields (ui_kit::num_field_with)

/// Two plain-number fields side by side (A rounds to 2 decimals, B to 3); returns the
/// harness and draws them with `a` / `b`.
struct Two {
    h: Harness,
    a: f64,
    b: f64,
    ra: Rect,
    rb: Rect,
    changed: (bool, bool),
}

impl Two {
    fn new(a: f64, b: f64) -> Two {
        let mut t = Two {
            h: Harness::new(),
            a,
            b,
            ra: Rect::NOTHING,
            rb: Rect::NOTHING,
            changed: (false, false),
        };
        t.frame(Vec::new());
        t
    }

    fn draw(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (ca, ra) = crate::ui_kit::num_field(
                ui,
                "t_a",
                &mut self.a,
                |v| crate::plot_util::fmt_freq(v, 2),
                80.0,
                false,
            );
            let (cb, rb) = crate::ui_kit::num_field(
                ui,
                "t_b",
                &mut self.b,
                |v| crate::plot_util::fmt_freq(v, 3),
                80.0,
                false,
            );
            self.changed.0 |= ca;
            self.changed.1 |= cb;
            self.ra = ra.rect;
            self.rb = rb.rect;
        });
    }

    fn frame(&mut self, ev: Vec<Event>) {
        let mut h = std::mem::replace(&mut self.h, Harness::new());
        h.frame(ev, &mut |ui| self.draw(ui));
        self.h = h;
    }

    fn click(&mut self, p: Pos2) {
        let mut h = std::mem::replace(&mut self.h, Harness::new());
        h.click(p, PointerButton::Primary, &mut |ui| self.draw(ui));
        self.h = h;
        self.frame(Vec::new());
    }

    fn key(&mut self, k: Key) {
        let mut h = std::mem::replace(&mut self.h, Harness::new());
        h.key(k, &mut |ui| self.draw(ui));
        self.h = h;
        self.frame(Vec::new());
    }

    fn shown(&self, name: &str) -> Option<String> {
        self.h
            .ctx
            .data_mut(|d| d.get_temp::<String>(egui::Id::unique(name).with("txt")))
    }

    fn focused(&self, name: &str) -> bool {
        self.h.ctx.memory(|m| m.has_focus(egui::Id::unique(name)))
    }
}

/// Tab after an edit commits it and moves the focus to the next field, which then shows its
/// value with every digit; Tab out of that one without typing changes nothing.
#[test]
fn tab_commits_an_edit_and_unedited_tab_keeps_the_value() {
    let mut t = Two::new(BR, 33.333_333);
    t.click(t.ra.center());
    assert_eq!(
        t.shown("t_a").as_deref(),
        Some("1199.90139"),
        "full value on focus"
    );
    t.key(Key::End);
    t.key(Key::Backspace);
    t.key(Key::Tab);
    assert_eq!(t.a, 1199.9013, "Tab committed the edit");
    assert!(t.changed.0);
    assert!(t.focused("t_b"), "Tab moved the focus to the next field");
    assert_eq!(
        t.shown("t_b").as_deref(),
        Some("33.333333"),
        "the field reached by Tab shows every digit"
    );
    // Tab out of B without typing.
    t.key(Key::Tab);
    t.frame(Vec::new());
    assert!(!t.focused("t_b"));
    assert_eq!(
        t.b, 33.333_333,
        "unedited field left by Tab keeps its value"
    );
    assert!(!t.changed.1);
}

/// A value changed by the program while the field has the focus (e.g. a measurement) is not
/// overwritten by the field's stale text when the user leaves without typing.
#[test]
fn external_change_while_focused_survives_leaving_unedited() {
    for leave in ["click", "enter", "escape", "tab"] {
        let mut t = Two::new(BR, 1.0);
        t.click(t.ra.center());
        assert!(t.focused("t_a"), "{leave}");
        t.a = 2_400.123_456;
        t.frame(Vec::new());
        match leave {
            "click" => t.click(Harness::nowhere()),
            "enter" => t.key(Key::Enter),
            "escape" => t.key(Key::Escape),
            _ => t.key(Key::Tab),
        }
        t.frame(Vec::new());
        assert!(!t.focused("t_a"), "{leave}");
        assert_eq!(t.a, 2_400.123_456, "{leave}: external value kept");
        assert!(!t.changed.0, "{leave}");
        // The display follows the new value.
        assert_eq!(t.shown("t_a"), None, "{leave}");
    }
}

/// Esc after an edit reverts it whatever the field (plain, Enter-only, VMW's TS form), and the
/// field shows the stored value again.
#[test]
fn escape_after_an_edit_reverts() {
    for enter_only in [false, true] {
        let mut h = Harness::new();
        let mut v = BR;
        let rect = std::cell::Cell::new(Rect::NOTHING);
        let mut changed = false;
        let mut f = |ui: &mut egui::Ui| {
            let (c, r) = crate::ui_kit::num_field(
                ui,
                "esc",
                &mut v,
                |x| format!("{x:.5}"),
                96.0,
                enter_only,
            );
            changed |= c;
            rect.set(r.rect);
        };
        h.frame(Vec::new(), &mut f);
        h.click(rect.get().center(), PointerButton::Primary, &mut f);
        h.key(Key::End, &mut f);
        h.type_text("77", &mut f);
        h.key(Key::Escape, &mut f);
        h.frame(Vec::new(), &mut f);
        // Clicking somewhere afterwards does not commit the edit late.
        h.click(Harness::nowhere(), PointerButton::Primary, &mut f);
        h.frame(Vec::new(), &mut f);
        assert_eq!(v, BR, "enter_only {enter_only}");
        assert!(!changed, "enter_only {enter_only}");
        let shown = h
            .ctx
            .data_mut(|d| d.get_temp::<String>(egui::Id::unique("esc").with("txt")));
        assert_eq!(shown, None, "edit buffer dropped");
    }
}

/// An Enter-only field (FSK BR, VMW TS): a click elsewhere after an edit does not commit (D-1),
/// Enter does; Enter without an edit keeps every digit.
#[test]
fn enter_only_field_commits_on_enter_only() {
    let mut h = Harness::new();
    let full = 1_199.901_391_234;
    let mut v = full;
    let rect = std::cell::Cell::new(Rect::NOTHING);
    let mut f = |ui: &mut egui::Ui| {
        let (_, r) = crate::ui_kit::num_field(ui, "eo", &mut v, |x| format!("{x:.5}"), 96.0, true);
        rect.set(r.rect);
    };
    h.frame(Vec::new(), &mut f);
    let at = rect.get().center();
    // Enter without typing.
    h.click(at, PointerButton::Primary, &mut f);
    h.key(Key::Enter, &mut f);
    h.frame(Vec::new(), &mut f);
    // Edit and click away: not committed.
    h.click(at, PointerButton::Primary, &mut f);
    h.key(Key::End, &mut f);
    h.key(Key::Backspace, &mut f);
    h.click(Harness::nowhere(), PointerButton::Primary, &mut f);
    h.frame(Vec::new(), &mut f);
    assert_eq!(v, full);
    // Edit and Enter: committed.
    let mut f = |ui: &mut egui::Ui| {
        let (_, r) = crate::ui_kit::num_field(ui, "eo", &mut v, |x| format!("{x:.5}"), 96.0, true);
        rect.set(r.rect);
    };
    h.click(at, PointerButton::Primary, &mut f);
    h.key(Key::End, &mut f);
    h.key(Key::Backspace, &mut f);
    h.key(Key::Enter, &mut f);
    h.frame(Vec::new(), &mut f);
    assert_eq!(v, 1199.90139123);
}

/// WaveForm's LPF box (`edit_combo`) rounds its display to 3 decimals: a Br picked from the
/// list keeps every digit when the field is clicked in and out.
#[test]
fn edit_combo_unedited_keeps_full_precision() {
    let mut h = Harness::new();
    let mut v = BR;
    let rect = std::cell::Cell::new(Rect::NOTHING);
    let mut changed = false;
    let mut f = |ui: &mut egui::Ui| {
        let (c, r) = crate::ui_kit::edit_combo(
            ui,
            "lpf_t",
            &mut v,
            |x| crate::plot_util::trim_num(x, 3),
            54.0,
            |_, _| {},
        );
        changed |= c;
        rect.set(r.rect);
    };
    h.frame(Vec::new(), &mut f);
    h.click(rect.get().center(), PointerButton::Primary, &mut f);
    h.key(Key::Enter, &mut f);
    h.click(rect.get().center(), PointerButton::Primary, &mut f);
    h.click(Harness::nowhere(), PointerButton::Primary, &mut f);
    h.frame(Vec::new(), &mut f);
    assert_eq!(v, BR);
    assert!(!changed);
}

/// The generator's / explorer's fields: a value with more digits than `{}` would round-trip
/// (they show `v.to_string()` / 6 decimals) is not touched by click in / out.
#[test]
fn explorer_rate_field_unedited_keeps_full_precision() {
    let mut h = Harness::new();
    let full = 2_048_000.123_456_789;
    let mut v = full;
    let rect = std::cell::Cell::new(Rect::NOTHING);
    let mut f = |ui: &mut egui::Ui| {
        let (_, r) = crate::ui_kit::num_field(
            ui,
            "explorer_rate_t",
            &mut v,
            |v| crate::info_overlay::num(v, 6),
            110.0,
            false,
        );
        rect.set(r.rect);
    };
    h.frame(Vec::new(), &mut f);
    for k in [Key::Enter, Key::Escape, Key::Tab] {
        h.click(rect.get().center(), PointerButton::Primary, &mut f);
        h.key(k, &mut f);
        h.frame(Vec::new(), &mut f);
    }
    assert_eq!(v, full);
}

// ------------------------------------------------------------- workflows on the whole app

/// PhasePlane opened with a measured Br 1199.90139 and Sc 1800.004567: the demodulation uses
/// them; the fields show 3 / 2 decimals; clicking into a field shows every digit; leaving it
/// by a click elsewhere, Enter, Esc or Tab changes nothing and a new demodulation still uses
/// the full values. Typing a value and Tab commits it.
#[test]
fn phaseplane_br_and_carrier_keep_full_precision() {
    let d = tmp("pp");
    let mut r = Run::new(egui::vec2(1500.0, 950.0));
    let id = r.open(&qpsk_wav(&d, 16_000));
    r.a.shared.set_br(BR);
    r.a.shared.set_sc(FC);
    r.a.open_phaseplane(id);
    let w = r.a.phaseplanes.last().unwrap().id;
    r.raise(egui::Id::unique(("phaseplane", w)));
    fn pp(a: &SaApp, w: u64) -> &crate::phaseplane_view::PhasePlaneWin {
        a.phaseplanes.iter().find(|p| p.id == w).unwrap()
    }
    r.pump("demod", |a| pp(a, w).result.is_some());
    r.frames(3);
    let used = |a: &SaApp| {
        let p = &pp(a, w).result.as_ref().unwrap().params;
        (p.carrier, p.br)
    };
    assert_eq!(used(&r.a), (FC, BR), "demodulated with the full values");
    let br_id = egui::Id::unique(("pp_br", w));
    let fc_id = egui::Id::unique(("pp_fc", w));
    let sh = r.shot();
    assert!(find(&sh, "1199.901").is_some(), "BR field shows 3 decimals");
    assert!(
        find(&sh, "1800.00").is_some(),
        "Carrier field shows 2 decimals"
    );
    let br_field = r.rect_of(br_id);
    let fc_field = r.rect_of(fc_id);
    // A neutral spot: the "BR" label right of the field.
    let label = sh
        .iter()
        .filter(|(s, rr)| s == "BR" && (rr.center().y - br_field.center().y).abs() < 6.0)
        .map(|(_, rr)| rr.center())
        .next()
        .expect("BR label");
    for leave in ["click", "enter", "escape", "tab"] {
        for (field, id, full) in [
            (br_field, br_id, "1199.90139"),
            (fc_field, fc_id, "1800.004567"),
        ] {
            r.click(field.center());
            assert_eq!(
                r.edit_text(id).as_deref(),
                Some(full),
                "{leave}: focused field shows every digit"
            );
            match leave {
                "click" => r.click(label),
                "enter" => r.key(Key::Enter),
                "escape" => r.key(Key::Escape),
                _ => r.key(Key::Tab),
            }
            r.frames(2);
            // Tab may have moved the focus to another widget: drop it.
            r.a.ctx.memory_mut(|m| m.stop_text_input());
            r.frames(2);
            let p = &pp(&r.a, w).params;
            assert_eq!((p.carrier, p.br), (FC, BR), "{leave}: params unchanged");
        }
    }
    // Nothing left without editing made the shown result stale (no re-demodulation with a
    // rounded value is pending).
    assert!(
        pp(&r.a, w).result_is_current(),
        "result still of the full values"
    );
    assert_eq!(used(&r.a), (FC, BR));
    // An edit committed by Tab; Start demodulates with it.
    r.click(br_field.center());
    r.key(Key::End);
    r.key(Key::Backspace);
    r.key(Key::Tab);
    r.frames(2);
    assert_eq!(
        pp(&r.a, w).params.br,
        1199.9013,
        "Tab committed the typed BR"
    );
    assert_eq!(pp(&r.a, w).params.carrier, FC);
    r.a.phaseplanes
        .iter_mut()
        .find(|p| p.id == w)
        .unwrap()
        .press_start();
    r.pump("demod again", |a| pp(a, w).result_is_current());
    assert_eq!(used(&r.a), (FC, 1199.9013), "demodulated with the typed BR");
    let _ = std::fs::remove_dir_all(&d);
}

/// FSK dem's BR field ({:.5}, Enter only): opened with Br 1199.901391234, Enter and a click
/// in / out without typing keep every digit; Enter after an edit commits.
#[test]
fn fsk_br_keeps_full_precision() {
    let p = sa_gen::FskParams {
        sample_rate: SR,
        carrier: 1500.0,
        shift: 400.0,
        levels: 2,
        baud: 200.0,
        len: 8000,
        amp: 0.5,
        complex: false,
        seed: 3,
    };
    let s = sa_core::Signal::new(sa_gen::fsk(&p), SR, "fsk");
    let full = 1_199.901_391_234;
    let mut sh = crate::info_overlay::Shared::default();
    sh.set_br(full);
    let params = sa_core::SignalParams::default();
    let sel = Selection::default();
    let mut w = crate::fsk_view::FskWin::new(1, DocId(1), "fsk", s, sel, &params, &sh, 2, None);
    assert_eq!(w.params.br, full);
    let mut h = Harness::new();
    let mut f = |ui: &mut egui::Ui| {
        w.ui(ui, &params, &sel);
    };
    for _ in 0..3 {
        h.frame(Vec::new(), &mut f);
    }
    let id = egui::Id::unique(("fsk_br", 1u64));
    let field = h.ctx.read_response(id).expect("FSK BR field").rect;
    h.click(field.center(), PointerButton::Primary, &mut f);
    h.frame(Vec::new(), &mut f);
    let txt = h.ctx.data_mut(|d| d.get_temp::<String>(id.with("txt")));
    assert_eq!(
        txt.as_deref(),
        Some("1199.901391234"),
        "every digit on focus"
    );
    h.key(Key::Enter, &mut f);
    h.frame(Vec::new(), &mut f);
    h.click(field.center(), PointerButton::Primary, &mut f);
    h.click(Harness::nowhere(), PointerButton::Primary, &mut f);
    h.frame(Vec::new(), &mut f);
    assert_eq!(w.params.br, full, "unedited Enter / click out");
    let mut f = |ui: &mut egui::Ui| {
        w.ui(ui, &params, &sel);
    };
    h.click(field.center(), PointerButton::Primary, &mut f);
    h.key(Key::End, &mut f);
    h.key(Key::Backspace, &mut f);
    h.key(Key::Enter, &mut f);
    h.frame(Vec::new(), &mut f);
    assert_eq!(w.params.br, 1199.90139123, "edit + Enter commits");
}

/// VMW TS field (S:mmm.uuu.nnn, Enter only): focus keeps the form (no plain number), Enter /
/// Esc / click out without typing keep the period to the last digit; a typed TS round-trips
/// to its text; a plain number typed is taken as seconds.
#[test]
fn vmw_ts_round_trip() {
    let s = sa_core::Signal::new(sa_gen::tone(SR, 16_000, 1000.0, 0.5, 0.0), SR, "t");
    let period = 0.125_666_666_666_666_68;
    let mut p = crate::vmw_view::VmwPanel::new(5, &s, 0, Some(period), 0.0);
    assert_eq!(p.period(), period);
    let mut h = Harness::new();
    let id = egui::Id::unique(("vmw_ts", 5u64));
    let mut f = |ui: &mut egui::Ui| {
        p.ui(ui, None, false);
    };
    for _ in 0..3 {
        h.frame(Vec::new(), &mut f);
    }
    let field = h.ctx.read_response(id).expect("TS field").rect;
    for k in [Key::Enter, Key::Escape, Key::Tab] {
        h.click(field.center(), PointerButton::Primary, &mut f);
        h.frame(Vec::new(), &mut f);
        let txt = h.ctx.data_mut(|d| d.get_temp::<String>(id.with("txt")));
        assert_eq!(txt.as_deref(), Some("0:125.666.667"), "{k:?}: form kept");
        h.key(k, &mut f);
        h.frame(Vec::new(), &mut f);
    }
    h.click(field.center(), PointerButton::Primary, &mut f);
    h.click(Harness::nowhere(), PointerButton::Primary, &mut f);
    h.frame(Vec::new(), &mut f);
    assert_eq!(p.period(), period, "unedited: period unchanged");
    // Type a new TS and Enter.
    let mut f = |ui: &mut egui::Ui| {
        p.ui(ui, None, false);
    };
    h.click(field.center(), PointerButton::Primary, &mut f);
    h.key(Key::End, &mut f);
    for _ in 0..20 {
        h.key(Key::Backspace, &mut f);
    }
    h.type_text("0:250.000.000", &mut f);
    h.key(Key::Enter, &mut f);
    h.frame(Vec::new(), &mut f);
    assert!((p.period() - 0.25).abs() < 1e-15, "{}", p.period());
    assert_eq!(crate::ui_kit::ts_field_text(p.period()), "0:250.000.000");
    // A plain number (seconds).
    let mut f = |ui: &mut egui::Ui| {
        p.ui(ui, None, false);
    };
    h.click(field.center(), PointerButton::Primary, &mut f);
    h.key(Key::End, &mut f);
    for _ in 0..20 {
        h.key(Key::Backspace, &mut f);
    }
    h.type_text("0.0333", &mut f);
    h.key(Key::Enter, &mut f);
    h.frame(Vec::new(), &mut f);
    assert!((p.period() - 0.0333).abs() < 1e-15, "{}", p.period());
    assert_eq!(crate::ui_kit::ts_field_text(p.period()), "0:033.300.000");
}

/// Correction of BR opens with the measured Br in full (up to 6 decimals) and the nearest
/// standard rate with 2 decimals, on the whole app.
#[test]
fn correction_of_br_dialog_prefill() {
    let d = tmp("cbr");
    let mut r = Run::new(egui::vec2(1400.0, 900.0));
    let id = r.open(&qpsk_wav(&d, 8000));
    for (br, want) in [
        (BR, ("1199.90139", "1200.00")),
        (1_199.901_391_234, ("1199.901391", "1200.00")),
        (2400.0, ("2400.00", "2400.00")),
    ] {
        r.a.shared.set_br(br);
        r.a.open_correct_br(id);
        let dlg = r.a.correct_br.as_ref().unwrap();
        assert_eq!((dlg.existent.as_str(), dlg.required.as_str()), want);
        r.frames(3);
        let sh = r.shot();
        assert!(
            find(&sh, want.0).is_some(),
            "{br}: Existent shown in full; texts {:?}",
            names(&sh)
        );
        r.a.correct_br = None;
        r.frames(1);
    }
    let _ = std::fs::remove_dir_all(&d);
}

// ------------------------------------------------------------------------------- read-outs

/// Info overlay on a sonogram: Fu / Fc / Fl / dF with 2 decimals, S with 3, Br 33.33 by
/// default and 1199.901 measured; Sc with 2.
#[test]
fn info_overlay_readouts_on_screen() {
    let d = tmp("info");
    let mut r = Run::new(egui::vec2(1400.0, 900.0));
    let id = r.open(&qpsk_wav(&d, 16_000));
    r.a.views.get_mut(&id).unwrap().sono.info_on = true;
    // dT = 4000 / 8000 = 0.5 s → S = 2.
    r.a.graph.get_mut(id).unwrap().selection = Selection::default()
        .with_time(1000, 5000)
        .with_freq(457.0, 3086.0);
    r.frames(3);
    let sh = r.shot();
    for v in ["3086.00", "1771.50", "457.00", "2629.00", "2.000", "33.33"] {
        assert!(
            find(&sh, v).is_some(),
            "{v} not shown; texts {:?}",
            names(&sh)
        );
    }
    r.a.shared.set_br(BR);
    r.a.shared.set_sc(1771.0);
    r.frames(2);
    let sh = r.shot();
    assert!(find(&sh, "1199.901").is_some(), "measured Br");
    assert!(find(&sh, "1771.00").is_some(), "Sc");
    r.a.shared.set_br(2400.0);
    r.frames(2);
    assert!(find(&r.shot(), "2400.00").is_some());
    // A band around 0 Hz (marker a hair below zero): never "-0.00".
    r.a.graph.get_mut(id).unwrap().selection = Selection::default()
        .with_time(1000, 5000)
        .with_freq(-0.001, 0.004);
    r.frames(2);
    let sh = r.shot();
    for (s, _) in &sh {
        assert!(!has_negative_zero(s), "negative zero shown: {s:?}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

fn names(sh: &[(String, Rect)]) -> Vec<&str> {
    sh.iter().map(|(s, _)| s.as_str()).collect()
}

/// Opens a sonogram with Info on, a measured Br 1199.90139 and Sc 1800.004567; returns the
/// run, the document and the screen positions of the Br and Sc values.
fn overlay_run(d: &Path) -> (Run, DocId, Pos2, Pos2) {
    let mut r = Run::new(egui::vec2(1400.0, 900.0));
    let id = r.open(&qpsk_wav(d, 16_000));
    r.a.views.get_mut(&id).unwrap().sono.info_on = true;
    r.a.shared.set_br(BR);
    r.a.shared.set_sc(FC);
    r.frames(3);
    let sh = r.shot();
    let br_at = find(&sh, "1199.901").expect("Br value shown").center();
    let sc_at = find(&sh, "1800.00").expect("Sc value shown").center();
    (r, id, br_at, sc_at)
}

/// Bug probe (U-16 "number fields never round a value left without editing"): the Info
/// overlay's Br value is editable in place; clicking it and pressing Enter without typing
/// must not round the session's Br to the 3 decimals shown.
#[test]
fn info_overlay_br_unedited_enter_keeps_full_precision() {
    let d = tmp("info-br");
    let (mut r, _, br_at, _) = overlay_run(&d);
    r.click(br_at);
    r.key(Key::Enter);
    r.frames(3);
    let br = r.a.shared.br;
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(br, BR, "Br rounded by an unedited overlay edit (Enter)");
}

/// Bug probe: the same for Sc (2 decimals shown), left by a click elsewhere in the plot.
#[test]
fn info_overlay_sc_unedited_click_away_keeps_full_precision() {
    let d = tmp("info-sc");
    let (mut r, id, _, sc_at) = overlay_run(&d);
    let plot = r.a.views[&id].sono.last_plot();
    r.click(sc_at);
    r.click(pos2(plot.left() + 40.0, plot.bottom() - 40.0));
    r.frames(3);
    let sc = r.a.shared.sc;
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(sc, Some(FC), "Sc rounded by an unedited overlay edit");
}

/// The overlay editor: Esc reverts (Br and Sc unchanged); a typed value commits.
#[test]
fn info_overlay_edit_escape_reverts_and_typing_commits() {
    let d = tmp("info-esc");
    let (mut r, _, br_at, _) = overlay_run(&d);
    r.click(br_at);
    r.key(Key::End);
    r.frame(vec![Event::Text("7".into())]);
    r.key(Key::Escape);
    r.frames(3);
    assert_eq!(r.a.shared.br, BR, "Esc reverts");
    r.click(br_at);
    r.key(Key::End);
    for _ in 0..12 {
        r.key(Key::Backspace);
    }
    r.frame(vec![Event::Text("2400".into())]);
    r.key(Key::Enter);
    r.frames(3);
    assert_eq!(r.a.shared.br, 2400.0, "typed Br committed");
    assert!(find(&r.shot(), "2400.00").is_some());
    let _ = std::fs::remove_dir_all(&d);
}

/// Sonogram cursor read-out: `f nnnn.nn Hz` with exactly 2 decimals, at several points.
#[test]
fn sonogram_cursor_readout() {
    let d = tmp("cur");
    let mut r = Run::new(egui::vec2(1400.0, 900.0));
    let id = r.open(&qpsk_wav(&d, 16_000));
    let plot = r.a.views[&id].sono.last_plot();
    let mut seen = 0;
    for (fx, fy) in [(0.5, 0.5), (0.2, 0.97), (0.8, 0.03), (0.3, 0.999)] {
        r.hover(pos2(
            plot.left() + fx * plot.width(),
            plot.top() + fy * plot.height(),
        ));
        let sh = r.shot();
        let ro = sh
            .iter()
            .map(|(s, _)| s)
            .find(|s| s.starts_with("t ") && s.contains("   f "))
            .unwrap_or_else(|| panic!("no read-out; {:?}", names(&sh)));
        let f = ro
            .split("   f ")
            .nth(1)
            .and_then(|x| x.split(" Hz").next())
            .unwrap();
        assert!(has_decimals(f, 2), "{ro}");
        assert!(!has_negative_zero(ro), "{ro}");
        let v: f64 = f.parse().unwrap();
        assert!((-1.0..=4001.0).contains(&v), "{ro}");
        seen += 1;
    }
    assert_eq!(seen, 4);
    let _ = std::fs::remove_dir_all(&d);
}

/// Spectrum window of two tones (1234.5 / 2000.25 Hz): the peak list shows the frequencies
/// with 3 decimals, within half a bin of the truth; Fl / Fu / dF of the markers 3 decimals.
#[test]
fn spectrum_peak_list_three_decimals() {
    let d = tmp("sp");
    let x = sa_gen::multitone(SR, 32_768, &[(1234.5, 0.4, 0.0), (2000.25, 0.2, 0.3)]);
    let path = d.join("tones.wav");
    sa_io::write_wav_file_meta(&path, &x, SR, sa_io::WavSampleFormat::Float32, None).unwrap();
    let mut r = Run::new(egui::vec2(1400.0, 900.0));
    let id = r.open(&path);
    r.a.open_spectrum(id);
    let w = r.a.spectra.last().unwrap().id;
    r.raise(egui::Id::unique(("spectrum", w)));
    r.frames(3);
    r.pump("spectrum", |a| a.jobs.is_empty());
    r.frames(5);
    let sh = r.shot();
    let nums: Vec<f64> = sh
        .iter()
        .filter(|(s, _)| has_decimals(s, 3))
        .filter_map(|(s, _)| s.parse().ok())
        .collect();
    for want in [1234.5, 2000.25] {
        assert!(
            nums.iter().any(|v| (v - want).abs() < 1.0),
            "{want} not in the peak list: {nums:?}; texts {:?}",
            names(&sh)
        );
    }
    for (s, _) in &sh {
        assert!(!has_negative_zero(s), "negative zero shown: {s:?}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// The read-out helpers on edge values: NaN / ∞ → `-`, never `-0.00` / `-0.000`, SDR-size
/// values exact, rounding at the last decimal.
#[test]
fn readout_helpers_edge_values() {
    use crate::plot_util::{fmt_freq, fmt_freq_signed, fmt_freq_upto, fmt_hz};
    for v in [-0.0, -1e-12, -0.004_999, -0.0004] {
        for dec in [0, 2, 3, 6] {
            for s in [
                fmt_freq(v, dec),
                fmt_freq_upto(v, dec),
                fmt_freq_signed(v, dec),
                fmt_hz(v, dec),
            ] {
                assert!(
                    !has_negative_zero(&s) && !s.starts_with('+'),
                    "{v} {dec}: {s}"
                );
            }
        }
    }
    for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(fmt_freq(v, 2), "-");
        assert_eq!(fmt_freq_upto(v, 3), "-");
        assert_eq!(fmt_freq_signed(v, 3), "-");
        assert_eq!(fmt_hz(v, 2), "-");
    }
    assert_eq!(fmt_freq(-0.005, 2), "-0.01");
    assert_eq!(fmt_freq(99_999_999.999_999, 6), "99999999.999999");
    assert_eq!(fmt_freq(-1_234_567_890.125, 2), "-1234567890.12");
    assert_eq!(fmt_freq_upto(1199.9, 3), "1199.90");
    assert_eq!(fmt_freq_upto(33.33, 3), "33.33");
    assert_eq!(fmt_freq_upto(1_199.901_39, 3), "1199.901");
    assert_eq!(fmt_freq_upto(1_199.999_9, 3), "1200.00");
    assert_eq!(fmt_freq_upto(0.1, 6), "0.10");
    assert_eq!(fmt_freq_signed(-0.004, 2), "0.00");
    assert_eq!(fmt_freq_signed(0.005_1, 2), "+0.01");
    // Info lines: Fu/Fc/Fl/dF ≥ 2 decimals, S 3, Br as SA; NaN-free on a degenerate band.
    let sh = crate::info_overlay::Shared::default();
    let l = crate::info_overlay::lines(
        &Selection::default().with_freq(-0.001, 0.001),
        SR,
        (-4000.0, 4000.0),
        &sh,
    );
    for (_, v) in &l {
        assert!(!has_negative_zero(v), "{v}");
    }
}

// ------------------------------------------------------------------------- U-15 field 24

/// Every text the ▼ list of field 24 can write for realistic sample rates (8 kHz audio …
/// 10 MHz SDR, H markers with 6 decimals, the field typed `-1234567890.12`) is shown whole
/// in field 24 of the app's lower toolbar, in a wide and in a narrow (compact) window: the
/// painted text lies inside the field, not scrolled. The ▼ list is at least as wide as the
/// field.
#[test]
fn field24_fits_presets_in_both_bars() {
    let d = tmp("f24");
    let srs = [
        8000.0,
        11_025.0,
        44_100.0,
        48_000.0,
        96_000.0,
        192_000.0,
        250_000.0,
        1_000_000.0,
        2_048_000.0,
        2_400_000.0,
        3_200_000.0,
        6_000_000.0,
        8_000_000.0,
        10_000_000.0,
        9_999_999.999_999,
    ];
    let mut texts_all: Vec<String> = vec!["-1234567890.12".into()];
    for sr in srs {
        // Real (0…SR/2) and complex (±SR/2) bands; markers with 6 decimals near the edges.
        for band in [
            (0.000_001, sr / 2.0 - 0.000_001),
            (-sr / 2.0 + 0.000_001, sr / 2.0 - 0.000_001),
            (-sr / 2.0 + 0.123_457, sr / 2.0 - 0.654_321),
            (1.000_001, 2.000_003),
        ] {
            for (_, v) in rs_presets(sr, Some(band)) {
                texts_all.extend(v.map(rs_preset_text));
            }
        }
    }
    texts_all.sort();
    texts_all.dedup();
    let longest = texts_all.iter().map(|s| s.chars().count()).max().unwrap();
    assert!(longest <= crate::sonogram_view::RS_FIELD_CHARS, "{longest}");
    let path = qpsk_wav(&d, 16_000);
    // Wide window (normal bar) and narrow window (compact bar).
    let mut widths = Vec::new();
    for screen in [egui::vec2(1900.0, 1000.0), egui::vec2(1000.0, 800.0)] {
        let mut r = Run::new(screen);
        let id = r.open(&path);
        let model = r.a.views[&id].sono.model_id();
        let fid = egui::Id::unique(("rs", model)).with("text");
        r.frames(3);
        let field = r.rect_of(fid);
        widths.push(field.width());
        for t in &texts_all {
            r.a.views
                .get_mut(&id)
                .unwrap()
                .sono
                .restore_session(&SonoState {
                    rs_text: Some(t.clone()),
                    ..Default::default()
                });
            r.frames(2);
            let sh = r.shot();
            let at = find(&sh, t).unwrap_or_else(|| panic!("{t} not painted"));
            assert!(
                at.left() >= field.left() - 0.5 && at.right() <= field.right() + 0.5,
                "screen {screen:?}: {t} painted at {at:?}, field {field:?}"
            );
        }
        // The ▼ list: open it and compare the popup's width with the field's.
        let sh = r.shot();
        let arrow = sh
            .iter()
            .filter(|(s, rr)| {
                s == "▼"
                    && (rr.center().y - field.center().y).abs() < 8.0
                    && rr.left() >= field.right() - 1.0
            })
            .map(|(_, rr)| rr.center())
            .min_by(|a, b| a.x.total_cmp(&b.x))
            .expect("▼ of field 24");
        r.click(arrow);
        r.frames(2);
        let out = r.frame_out(Vec::new());
        let popup = popup_rect_with(&out, "Freq Rate");
        out.drop_without_applying_deltas();
        let popup = popup.expect("▼ list open with Freq Rate");
        assert!(
            popup.width() >= field.width(),
            "screen {screen:?}: list {} narrower than field {}",
            popup.width(),
            field.width()
        );
    }
    assert!(
        widths[0] >= widths[1],
        "normal bar field {} narrower than compact {}",
        widths[0],
        widths[1]
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// The smallest filled rectangle (popup frame) containing the text `label`.
fn popup_rect_with(out: &egui::FullOutput, label: &str) -> Option<Rect> {
    let mut all = Vec::new();
    fn walk(s: &Shape, out: &mut Vec<Shape>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            s => out.push(s.clone()),
        }
    }
    for c in &out.shapes {
        walk(&c.shape, &mut all);
    }
    let t = all.iter().find_map(|s| match s {
        Shape::Text(t) if t.galley.text() == label => {
            Some(Rect::from_min_size(t.pos, t.galley.size()))
        }
        _ => None,
    })?;
    all.iter()
        .filter_map(|s| match s {
            Shape::Rect(r) if r.fill.a() > 0 && r.rect.contains_rect(t) => Some(r.rect),
            _ => None,
        })
        .filter(|r| r.width() < 600.0)
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        // Hovered / selectable backgrounds of the entry itself are not the list.
        .filter(|r| r.width() > t.width() + 8.0)
}
