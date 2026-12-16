//! Tester's tests of U-12 (Options ▸ Theme and Bright icons): settings.json round trips and
//! robustness, `--theme` / `--bright-icons` never written back, colour invariants of the
//! toolbar icons, `plot_ink` and the error text for every theme × Bright icons combination,
//! and switching the theme at runtime with every window type open (headless egui).

use super::*;
use crate::icon_style::{bright_icons, button_fill, icon_ink};
use crate::loader::LoadSource;
use crate::settings::{Settings, ThemeChoice};
use crate::ui_kit::plot_ink;
use egui::epaint::{ColorMode, Shape};
use egui::{Color32, Pos2};
use std::path::Path;
use std::time::{Duration, Instant};

// ===================================================================== colour helpers

fn luma(c: Color32) -> f32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32
}

/// WCAG 2 relative luminance of an opaque colour.
fn rel_lum(c: Color32) -> f64 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    let lin = |v: u8| {
        let c = v as f64 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// `c` (any alpha) composited over the opaque `bg`.
fn over(c: Color32, bg: Color32) -> Color32 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let t = a as f32 / 255.0;
    let m = |x: u8, y: u8| (x as f32 * t + y as f32 * (1.0 - t)).round() as u8;
    Color32::from_rgb(m(r, bg.r()), m(g, bg.g()), m(b, bg.b()))
}

/// WCAG 2 contrast ratio of `fg` (composited over `bg`) against `bg`.
fn contrast(fg: Color32, bg: Color32) -> f64 {
    let (a, b) = (rel_lum(over(fg, bg)), rel_lum(bg));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Hue angle in degrees of an opaque colour (None for greys).
fn hue(c: Color32) -> Option<f32> {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    let (r, g, b) = (r as f32, g as f32, b as f32);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let d = mx - mn;
    if d < 1.0 {
        return None;
    }
    let h = if mx == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if mx == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    Some(h)
}

fn hue_diff(a: f32, b: f32) -> f32 {
    let d = (a - b).abs() % 360.0;
    d.min(360.0 - d)
}

fn visuals(dark: bool) -> egui::Visuals {
    if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    }
}

/// The colours the toolbar icons are designed in (`sa_icons.rs`), with the background each
/// is drawn on: `None` = the button face, `Some(c)` = on top of the icon part designed in
/// `c` (the OFDM grid cells sit on its blue frame).
fn icon_parts(dark: bool) -> Vec<(&'static str, Color32, Option<Color32>)> {
    let ofdm_frame = Color32::from_rgb(40, 80, 200);
    let (strong, weak) = if dark { (190, 160) } else { (70, 105) };
    let mut v = vec![
        ("BLUE", Color32::from_rgb(70, 130, 255), None),
        ("RED", Color32::from_rgb(235, 55, 50), None),
        ("NAVY", Color32::from_rgb(70, 90, 210), None),
        (
            "RED×0.7 (Play waves)",
            Color32::from_rgb(235, 55, 50).gamma_multiply(0.7),
            None,
        ),
        ("OFDM frame", ofdm_frame, None),
        ("Invert green", Color32::from_rgb(60, 190, 120), None),
        ("grey strong", Color32::from_gray(strong), None),
        ("grey weak", Color32::from_gray(weak), None),
    ];
    for (name, c) in [
        ("OFDM cell red", Color32::from_rgb(230, 70, 60)),
        ("OFDM cell green", Color32::from_rgb(70, 200, 90)),
        ("OFDM cell yellow", Color32::from_rgb(250, 210, 60)),
        ("OFDM cell sky", Color32::from_rgb(90, 200, 255)),
        ("OFDM cell orange", Color32::from_rgb(250, 150, 50)),
        ("OFDM cell violet", Color32::from_rgb(200, 120, 255)),
    ] {
        // The cells sit on the button face inside the frame outline (the filled frame
        // under them was changed after this test found the red cell at 1.7:1).
        v.push((name, c, None));
    }
    v
}

// ===================================================================== settings.json

fn tmp(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("sa-u12x-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Every combination of the four remembered options round-trips through settings.json
/// (written atomically, no temporary file left), and the theme is stored lowercase.
#[test]
fn settings_every_combination_round_trips() {
    let d = tmp("combos");
    let f = d.join("settings.json");
    let mut n = 0;
    for (theme, _) in ThemeChoice::ALL {
        for bright_icons in [false, true] {
            for new_windows_maximized in [false, true] {
                for file_colors in [false, true] {
                    let s = Settings {
                        new_windows_maximized,
                        file_colors,
                        theme,
                        bright_icons,
                        markers_on_screen: true,
                        info_default: false,
                        show_scales: true,
                        show_annotations: true,
                    };
                    s.save_to(&f).unwrap();
                    assert_eq!(Settings::load_from(&f), s);
                    let text = std::fs::read_to_string(&f).unwrap();
                    let name = format!("{theme:?}").to_lowercase();
                    assert!(text.contains(&format!("\"theme\": \"{name}\"")), "{text}");
                    assert!(
                        text.contains(&format!("\"bright_icons\": {bright_icons}")),
                        "{text}"
                    );
                    n += 1;
                }
            }
        }
    }
    assert_eq!(n, 24);
    let left: Vec<_> = std::fs::read_dir(&d)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 1, "temporary files left: {left:?}");
    let _ = std::fs::remove_dir_all(&d);
}

/// An unknown or mis-cased theme name falls back to System and keeps the other options; the
/// next save writes "system" (the newer file's choice is not kept).
#[test]
fn settings_corrupt_theme_value_falls_back_to_system() {
    let d = tmp("corrupt");
    let f = d.join("settings.json");
    for bad in [
        "sepia",
        "",
        "DARK",
        "Dark",
        " dark",
        "light ",
        "system2",
        "dark\u{0}",
    ] {
        let json = serde_json::json!({
            "new_windows_maximized": false,
            "file_colors": false,
            "theme": bad,
            "bright_icons": true,
        });
        std::fs::write(&f, json.to_string()).unwrap();
        let s = Settings::load_from(&f);
        assert_eq!(
            s,
            Settings {
                new_windows_maximized: false,
                file_colors: false,
                theme: ThemeChoice::System,
                bright_icons: true,
                markers_on_screen: true,
                info_default: false,
                show_scales: true,
                show_annotations: true,
            },
            "theme {bad:?}"
        );
        s.save_to(&f).unwrap();
        assert!(std::fs::read_to_string(&f).unwrap().contains("\"system\""));
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// A value of the wrong type (theme not a string, bright_icons not a bool) is a serde error
/// for the whole file, so today every option falls back to its default — documented here,
/// not changed. Broken JSON, an empty file, a non-object and a directory behave the same.
/// None of them panics.
#[test]
fn settings_wrong_types_fall_back_to_defaults_for_the_whole_file() {
    let d = tmp("types");
    let f = d.join("settings.json");
    let others = r#""new_windows_maximized": false, "file_colors": false"#;
    for body in [
        format!(r#"{{{others}, "theme": 1}}"#),
        format!(r#"{{{others}, "theme": null}}"#),
        format!(r#"{{{others}, "theme": true}}"#),
        format!(r#"{{{others}, "theme": ["dark"]}}"#),
        format!(r#"{{{others}, "theme": "dark", "bright_icons": "yes"}}"#),
        format!(r#"{{{others}, "theme": "dark", "bright_icons": 1}}"#),
        format!(r#"{{{others}, "theme": "dark", "bright_icons": null}}"#),
        format!(r#"{{{others}, "theme": "dark""#),
        String::new(),
        "[]".into(),
        "\"dark\"".into(),
        "\u{feff}{\"theme\": \"dark\"}".into(),
    ] {
        std::fs::write(&f, &body).unwrap();
        assert_eq!(Settings::load_from(&f), Settings::default(), "{body:?}");
    }
    // serde's externally tagged form of a unit variant is accepted as that variant.
    std::fs::write(&f, format!(r#"{{{others}, "theme": {{"dark": null}}}}"#)).unwrap();
    assert_eq!(Settings::load_from(&f).theme, ThemeChoice::Dark);
    // Not valid UTF-8.
    std::fs::write(&f, b"{\"theme\": \"d\xffark\"}").unwrap();
    assert_eq!(Settings::load_from(&f), Settings::default());
    // A directory where the file should be.
    let dir_as_file = d.join("dir.json");
    std::fs::create_dir_all(&dir_as_file).unwrap();
    assert_eq!(Settings::load_from(&dir_as_file), Settings::default());
    assert!(Settings::default().save_to(&dir_as_file).is_err());
    let _ = std::fs::remove_dir_all(&d);
}

/// A settings.json of a newer version with extra fields loads its known options; the extra
/// fields are dropped on the next save (documented behaviour).
#[test]
fn settings_unknown_fields_are_ignored() {
    let d = tmp("extra");
    let f = d.join("settings.json");
    std::fs::write(
        &f,
        r#"{
            "zoom": 1.25,
            "theme": "dark",
            "accent": {"r": 1, "g": 2, "b": 3},
            "bright_icons": true,
            "recent": ["a.wav", "b.wav"],
            "new_windows_maximized": false,
            "file_colors": true,
            "theme_contrast": "high"
        }"#,
    )
    .unwrap();
    let s = Settings::load_from(&f);
    assert_eq!(
        s,
        Settings {
            new_windows_maximized: false,
            file_colors: true,
            theme: ThemeChoice::Dark,
            bright_icons: true,
            markers_on_screen: true,
            info_default: false,
            show_scales: true,
            show_annotations: true,
        }
    );
    s.save_to(&f).unwrap();
    let text = std::fs::read_to_string(&f).unwrap();
    assert!(!text.contains("zoom"), "extra fields are not kept: {text}");
    assert_eq!(Settings::load_from(&f), s);
    let _ = std::fs::remove_dir_all(&d);
}

// ===================================================================== --theme / --bright-icons

const SCREEN: egui::Vec2 = egui::vec2(1400.0, 900.0);

/// A headless app with its own clock.
struct Run {
    a: SaApp,
    time: f64,
}

impl Run {
    fn new(opts: StartupOptions) -> Run {
        Run {
            a: SaApp::with_context(egui::Context::default(), None, opts),
            time: 0.0,
        }
    }

    fn frame_out(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.time += 0.03;
        let ctx = self.a.ctx.clone();
        ctx.enable_accesskit();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, SCREEN)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut f = eframe::Frame::_new_kittest();
        ctx.run_ui(input, |ui| eframe::App::ui(&mut self.a, ui, &mut f))
    }

    /// One frame; returns the AccessKit tree.
    fn frame(&mut self, events: Vec<egui::Event>) -> egui::accesskit::TreeUpdate {
        let mut out = self.frame_out(events);
        let upd = out
            .platform_output
            .accesskit_update
            .take()
            .expect("accesskit update");
        out.drop_without_applying_deltas();
        upd
    }

    fn frames(&mut self, n: usize) -> egui::accesskit::TreeUpdate {
        let mut upd = self.frame(Vec::new());
        for _ in 1..n {
            upd = self.frame(Vec::new());
        }
        upd
    }

    fn click_at(&mut self, p: Pos2) -> egui::accesskit::TreeUpdate {
        self.time += 1.0;
        let btn = |pressed| egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        self.frame(vec![egui::Event::PointerMoved(p)]);
        self.frame(vec![btn(true)]);
        self.frame(vec![btn(false)]);
        self.frames(2)
    }

    /// Click the widget labelled `label` in `upd`.
    fn click(
        &mut self,
        upd: &egui::accesskit::TreeUpdate,
        label: &str,
    ) -> egui::accesskit::TreeUpdate {
        let p = upd
            .nodes
            .iter()
            .find_map(|(_, n)| {
                (n.label() == Some(label)).then(|| {
                    let b = n.bounds()?;
                    Some(egui::pos2(
                        ((b.x0 + b.x1) / 2.0) as f32,
                        ((b.y0 + b.y1) / 2.0) as f32,
                    ))
                })?
            })
            .unwrap_or_else(|| {
                let seen: Vec<_> = upd.nodes.iter().filter_map(|(_, n)| n.label()).collect();
                panic!("no widget {label:?}: {seen:?}")
            });
        self.click_at(p)
    }

    /// Options ▸ `item` (an item of the Options menu itself).
    fn options_item(&mut self, item: &str) {
        let upd = self.frames(2);
        let upd = self.click(&upd, "Options");
        self.click(&upd, item);
    }

    /// Options ▸ New windows ▸ `item`.
    fn options_sub(&mut self, sub: &str, item: &str) {
        let upd = self.frames(2);
        let upd = self.click(&upd, "Options");
        let upd = self.click(&upd, sub);
        self.click(&upd, item);
    }

    /// The remembered options as the app would write them (through settings.json).
    fn saved(&self, f: &Path) -> Settings {
        self.a.settings.save_to(f).unwrap();
        Settings::load_from(f)
    }

    fn preference(&self) -> egui::ThemePreference {
        self.a.ctx.options(|o| o.theme_preference)
    }

    /// Run the job loop until `done` and no job is left (60 s limit).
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

    fn open(&mut self, path: &Path) -> DocId {
        let n = self.a.graph.len();
        self.a
            .start_load(path.to_path_buf(), LoadSource::Wav(ChannelSelection::LEFT));
        self.pump("open", |a| a.graph.len() == n + 1);
        *self.a.graph.ids().last().unwrap()
    }

    /// Frames and jobs until nothing is pending (or `n` rounds).
    fn settle(&mut self, n: usize) {
        for _ in 0..n {
            self.frame(Vec::new());
            self.a.poll_jobs();
            if self.a.jobs.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.frames(3);
    }
}

/// `--theme light` with a remembered Dark theme: the app shows Light, and after the user
/// changes other options through the Options menu the remembered theme is still Dark.
/// (In unit tests settings.json is not read, so the remembered options are put in place the
/// way `with_context` loads them; the menu is driven by clicks.)
#[test]
fn theme_flag_never_overwrites_the_saved_theme() {
    let d = tmp("flag");
    let f = d.join("settings.json");
    for (flag, saved) in [
        (egui::Theme::Light, ThemeChoice::Dark),
        (egui::Theme::Dark, ThemeChoice::Light),
        (egui::Theme::Light, ThemeChoice::System),
    ] {
        let mut r = Run::new(StartupOptions {
            theme: Some(flag),
            ..Default::default()
        });
        r.a.settings.theme = saved;
        r.frames(2);
        assert_eq!(r.a.ctx.theme(), flag);
        r.options_item("Colour windows by file");
        assert!(!r.a.file_colors_on, "the click took effect");
        r.options_sub("New windows", "Cascaded");
        assert!(!r.a.settings.new_windows_maximized, "the click took effect");
        r.options_item("Bright icons");
        assert!(bright_icons(&r.a.ctx));
        let s = r.saved(&f);
        assert_eq!(
            s.theme, saved,
            "--theme {flag:?} overwrote the saved {saved:?}"
        );
        assert!(!s.file_colors && !s.new_windows_maximized && s.bright_icons);
        assert_eq!(r.a.ctx.theme(), flag, "--theme still applies to this run");
        assert_eq!(r.preference(), egui::ThemePreference::from(flag));
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// `--bright-icons` turns them on for this run only: changing other options (and the
/// theme) saves `bright_icons: false`.
#[test]
fn bright_icons_flag_is_not_saved() {
    let d = tmp("bright");
    let f = d.join("settings.json");
    let mut r = Run::new(StartupOptions {
        bright_icons: true,
        ..Default::default()
    });
    r.frames(2);
    assert!(bright_icons(&r.a.ctx));
    r.options_item("Colour windows by file");
    r.options_sub("Theme", "Dark");
    let s = r.saved(&f);
    assert!(
        !s.bright_icons,
        "--bright-icons was written to settings.json"
    );
    assert_eq!(s.theme, ThemeChoice::Dark);
    assert!(!s.file_colors);
    assert!(bright_icons(&r.a.ctx), "still on for this run");
    // Without the flag and with bright icons remembered, the run has them on.
    let mut r = Run::new(Default::default());
    r.a.settings.bright_icons = true;
    r.options_item("Colour windows by file");
    assert!(
        r.saved(&f).bright_icons,
        "a remembered option survives other changes"
    );
    let _ = std::fs::remove_dir_all(&d);
}

// ===================================================================== visual invariants

const MIN_ICON_CONTRAST: f64 = 3.0; // WCAG 2.1 SC 1.4.11 (non-text contrast)
const MIN_ICON_LUMA: f32 = 30.0;
const MIN_DISABLED_LUMA: f32 = 25.0;
const MIN_TEXT_CONTRAST: f64 = 4.5; // WCAG 2.1 SC 1.4.3 (normal text, AA)

/// Every enabled icon colour, in every theme × Bright icons combination, normal and hovered:
/// at least `MIN_ICON_LUMA` luma apart from the face it is drawn on; with Bright icons also
/// at least 3:1 WCAG contrast; Bright icons never lower the contrast of a colour.
#[test]
fn icon_colours_stand_out_from_the_button_face() {
    let mut fails = Vec::new();
    let mut table = String::new();
    for dark in [true, false] {
        let v = visuals(dark);
        for hovered in [false, true] {
            for bright in [false, true] {
                let face = button_fill(&v, hovered, bright);
                for (name, c, on) in icon_parts(dark) {
                    let ink = icon_ink(c, dark, true, bright);
                    let bg = match on {
                        None => face,
                        Some(base) => over(icon_ink(base, dark, true, bright), face),
                    };
                    let fg = over(ink, bg);
                    let dl = (luma(fg) - luma(bg)).abs();
                    let cr = contrast(ink, bg);
                    table += &format!(
                        "dark {dark:5} hov {hovered:5} bright {bright:5} {name:22} \
                         ink {:?} on {:?}: Δluma {dl:5.1} contrast {cr:4.2}\n",
                        fg.to_array(),
                        bg.to_array()
                    );
                    if dl < MIN_ICON_LUMA {
                        fails.push(format!(
                            "dark {dark} hovered {hovered} bright {bright} {name}: Δluma {dl:.1}"
                        ));
                    }
                    if bright && cr < MIN_ICON_CONTRAST {
                        fails.push(format!(
                            "dark {dark} hovered {hovered} bright {bright} {name}: contrast \
                             {cr:.2} < {MIN_ICON_CONTRAST}"
                        ));
                    }
                    if bright {
                        let plain_bg = match on {
                            None => button_fill(&v, hovered, false),
                            Some(base) => over(base, button_fill(&v, hovered, false)),
                        };
                        let plain = contrast(c, plain_bg);
                        if cr + 0.05 < plain && cr < MIN_ICON_CONTRAST {
                            fails.push(format!(
                                "dark {dark} hovered {hovered} {name}: Bright icons lower \
                                 the contrast {plain:.2} → {cr:.2}"
                            ));
                        }
                    }
                }
            }
        }
    }
    println!("{table}");
    assert!(fails.is_empty(), "{fails:#?}\n{table}");
}

/// The disabled grey is a grey, `MIN_DISABLED_LUMA` apart from the face (normal and
/// Bright), and apart from the enabled neutral grey icons.
#[test]
fn disabled_grey_stands_apart() {
    for dark in [true, false] {
        let v = visuals(dark);
        for bright in [false, true] {
            let face = button_fill(&v, false, bright);
            for (name, c, _) in icon_parts(dark) {
                let off = icon_ink(c, dark, false, bright);
                assert!(hue(off).is_none(), "{name}: disabled is not grey: {off:?}");
                let dl = (luma(over(off, face)) - luma(face)).abs();
                assert!(
                    dl >= MIN_DISABLED_LUMA,
                    "dark {dark} bright {bright} {name}: disabled Δluma {dl:.1} on {face:?}"
                );
            }
            let (strong, _) = if dark { (190, 160) } else { (70, 105) };
            let off = icon_ink(Color32::BLACK, dark, false, bright);
            let on = icon_ink(Color32::from_gray(strong), dark, true, bright);
            assert!(
                (luma(on) - luma(off)).abs() >= MIN_DISABLED_LUMA,
                "dark {dark} bright {bright}: disabled {off:?} vs enabled grey {on:?}"
            );
        }
    }
}

/// The MDI title-bar buttons (theme foreground through `icon_ink` on `button_fill`) and the
/// text tool buttons (`ui_kit::tool`: strong text on the bright face) are readable.
#[test]
fn title_bar_and_text_tool_buttons_are_readable() {
    for dark in [true, false] {
        let v = visuals(dark);
        for bright in [false, true] {
            for hovered in [false, true] {
                let w = if hovered {
                    &v.widgets.hovered
                } else {
                    &v.widgets.inactive
                };
                let face = if bright || hovered {
                    button_fill(&v, hovered, bright)
                } else {
                    v.panel_fill
                };
                let ink = icon_ink(w.fg_stroke.color, dark, true, bright);
                let cr = contrast(ink, face);
                assert!(
                    cr >= MIN_ICON_CONTRAST,
                    "title bar dark {dark} bright {bright} hovered {hovered}: {ink:?} on \
                     {face:?} {cr:.2}"
                );
            }
            if bright {
                let face = button_fill(&v, false, true);
                let cr = contrast(v.strong_text_color(), face);
                assert!(
                    cr >= MIN_TEXT_CONTRAST,
                    "tool text dark {dark}: {cr:.2} on {face:?}"
                );
            }
        }
    }
}

/// `icon_ink` of a translucent colour equals `icon_ink` of the opaque colour with the same
/// alpha: Bright icons treat the colour, not its premultiplied channels.
#[test]
fn icon_ink_keeps_translucent_colours() {
    let red = Color32::from_rgb(235, 55, 50);
    for dark in [true, false] {
        for bright in [false, true] {
            let opaque = icon_ink(red, dark, true, bright).to_srgba_unmultiplied();
            let half =
                icon_ink(red.gamma_multiply(0.7), dark, true, bright).to_srgba_unmultiplied();
            for i in 0..3 {
                assert!(
                    (opaque[i] as i32 - half[i] as i32).abs() <= 3,
                    "dark {dark} bright {bright}: opaque {opaque:?} vs ×0.7 {half:?} \
                     (unmultiplied)"
                );
            }
        }
    }
}

/// Every plot colour the windows pass through `plot_ink`, and a sweep of the RGB cube:
/// unchanged in the dark theme; on the light theme's white plot luma ≤ 120 (+0.5 for
/// rounding), hue kept (±3° when the colour has chroma), alpha ≥ 70 and never lowered, and
/// the opaque ones at least 3:1 against the plot background.
#[test]
fn plot_ink_on_white_keeps_hue_and_dark_enough() {
    let (dv, lv) = (egui::Visuals::dark(), egui::Visuals::light());
    let used = [
        ("spectrum trace", Color32::from_rgb(90, 200, 255)),
        ("spectrum peaks", Color32::YELLOW),
        ("spectrum Fl/Fu", Color32::from_rgb(255, 110, 255)),
        ("AOF good", Color32::from_rgb(110, 220, 255)),
        (
            "AOF tone",
            Color32::from_rgba_unmultiplied(250, 210, 60, 90),
        ),
        ("FSK trace", Color32::from_rgb(110, 220, 120)),
        (
            "FSK eye",
            Color32::from_rgba_unmultiplied(110, 220, 120, 60),
        ),
        ("FSK zero", Color32::WHITE),
        ("PP eye", Color32::from_rgba_unmultiplied(80, 230, 80, 40)),
        ("OFDM cyan", Color32::from_rgb(110, 210, 255)),
        ("OFDM yellow", Color32::from_rgb(250, 210, 50)),
    ];
    let mut cube = Vec::new();
    for r in (0..=255).step_by(15) {
        for g in (0..=255).step_by(15) {
            for b in (0..=255).step_by(15) {
                for a in [255u8, 128, 40] {
                    cube.push(("cube", Color32::from_rgba_unmultiplied(r, g, b, a)));
                }
            }
        }
    }
    let bg = lv.extreme_bg_color;
    let mut max_luma = 0.0f32;
    let mut max_hue = 0.0f32;
    let mut report = String::new();
    for (name, c) in used.iter().copied().chain(cube) {
        assert_eq!(plot_ink(&dv, c), c, "{name}: dark theme changed {c:?}");
        let l = plot_ink(&lv, c);
        let [r0, g0, b0, a0] = c.to_srgba_unmultiplied();
        let [_, _, _, a1] = l.to_srgba_unmultiplied();
        let [r1, g1, b1, _] = l.to_srgba_unmultiplied();
        let ol = Color32::from_rgb(r1, g1, b1);
        let oc = Color32::from_rgb(r0, g0, b0);
        let lu = luma(ol);
        max_luma = max_luma.max(lu);
        // Rounding: ½ per channel, plus the premultiplied 8-bit storage of Color32 (up to
        // ½·255/alpha per unmultiplied channel).
        let tol = 0.5 + 0.5 * 255.0 / a1 as f32;
        let tol = if a1 == 255 { 0.5 } else { tol };
        assert!(lu <= 120.0 + tol, "{name} {c:?} → {l:?}: luma {lu}");
        assert!(
            a1 >= 70 && a1 as u16 + 1 >= a0 as u16,
            "{name} {c:?} → {l:?}: alpha"
        );
        let chroma = r0.max(g0).max(b0) - r0.min(g0).min(b0);
        // Hue only where Color32's premultiplied 8-bit storage keeps it (translucent cube
        // colours lose hue precision in the storage alone).
        if chroma >= 30 && (name != "cube" || a0 == 255) {
            let (h0, h1) = (hue(oc).unwrap(), hue(ol).expect("became grey"));
            let dh = hue_diff(h0, h1);
            max_hue = max_hue.max(dh);
            assert!(dh <= 3.0, "{name} {c:?} → {l:?}: hue {h0:.1}° → {h1:.1}°");
        }
        if name != "cube" {
            let cr_opaque = contrast(ol, bg);
            let cr_eff = contrast(l, bg);
            report += &format!(
                "{name:16} {:?} → {:?}: luma {lu:5.1}, contrast opaque {cr_opaque:4.2}, \
                 with alpha {cr_eff:4.2}\n",
                c.to_srgba_unmultiplied(),
                l.to_srgba_unmultiplied()
            );
            assert!(cr_opaque >= 3.0, "{name}: {cr_opaque:.2} on {bg:?}");
        }
    }
    println!("{report}max luma {max_luma:.2}, max hue shift {max_hue:.2}°");
}

/// The error text colour (`error_fg_color`, used by the Spectrum, Harmonics, PhasePlane
/// and Results windows) is readable on the window and panel colours of both themes: WCAG AA
/// for normal text (4.5:1; the labels are 11–14 pt).
#[test]
fn error_text_is_readable_in_both_themes() {
    let mut fails = Vec::new();
    for dark in [true, false] {
        let v = visuals(dark);
        for (bg_name, bg) in [("window", v.window_fill), ("panel", v.panel_fill)] {
            // The colour the error labels use (`ui_kit::error_text`; egui's own
            // `error_fg_color` is pure red: 4.31 / 3.76).
            let err = crate::ui_kit::error_text(&v);
            let cr = contrast(err, bg);
            println!("dark {dark} error {err:?} on {bg_name} {bg:?}: {cr:.2}");
            if cr < MIN_TEXT_CONTRAST {
                fails.push(format!("dark {dark} on {bg_name}: {cr:.2}"));
            }
        }
    }
    // For comparison: the colour used before U-12 on the dark theme.
    println!(
        "before U-12 (LIGHT_RED) on dark window: {:.2}",
        contrast(Color32::LIGHT_RED, egui::Visuals::dark().window_fill)
    );
    assert!(
        fails.is_empty(),
        "error text below {MIN_TEXT_CONTRAST}:1: {fails:?}"
    );
}

// ===================================================================== switching at runtime

/// Colours of lines, meshes and bands (what egui_plot draws curves with; not rectangles:
/// toolbar icons fill rectangles with some of the same colours).
fn line_colours(s: &Shape, out: &mut Vec<Color32>) {
    match s {
        Shape::Vec(v) => v.iter().for_each(|s| line_colours(s, out)),
        Shape::Path(p) => {
            if let ColorMode::Solid(c) = p.stroke.color {
                out.push(c);
            }
        }
        Shape::LineSegment { stroke, .. } => out.push(stroke.color),
        Shape::Mesh(m) => out.extend(m.vertices.iter().map(|v| v.color)),
        Shape::Band(b) => {
            out.push(b.fill);
            out.push(b.stroke.color);
        }
        _ => {}
    }
}

fn rect_fills(s: &Shape, out: &mut Vec<Color32>) {
    match s {
        Shape::Vec(v) => v.iter().for_each(|s| rect_fills(s, out)),
        Shape::Rect(r) => out.push(r.fill),
        _ => {}
    }
}

fn qpsk_wav(d: &Path, name: &str) -> std::path::PathBuf {
    let sr = 8000.0;
    let p = sa_gen::ShapedParams {
        constellation: sa_gen::Constellation::Qpsk,
        pulse: sa_gen::Pulse::rrc(0.35),
        sample_rate: sr,
        carrier: 1800.0,
        baud: 600.0,
        len: 32_000,
        amp: 0.3,
        complex: false,
        seed: 7,
    };
    let x = sa_gen::add_awgn(&sa_gen::shaped(&p), 25.0, 8);
    let path = d.join(name);
    sa_io::write_wav_file_meta(&path, &x, sr, sa_io::WavSampleFormat::Float32, None).unwrap();
    path
}

/// With every window type open (sonogram, WF, Spectrum, PhasePlane, Harmonics, AOF, FSK,
/// OFDM, Explorer, History, Signal info), the theme and Bright icons are switched many
/// times. Nothing panics, and in the very first frame after each switch the window fills,
/// the Spectrum trace and the toolbar faces are those of the new theme.
#[test]
fn runtime_switching_with_every_window_open() {
    let d = tmp("runtime");
    let wav = qpsk_wav(&d, "qpsk.wav");
    let mut r = Run::new(Default::default());
    r.a.mdi.open_maximized = false;
    let doc = r.open(&wav);
    r.frames(3);
    r.a.graph.get_mut(doc).unwrap().selection = Selection::default()
        .with_time(4000, 28_000)
        .with_freq(1200.0, 2400.0);
    r.a.focus = Some(doc);
    for action in [
        ViewAction::Spectrum,
        ViewAction::PhasePlane,
        ViewAction::OpenWave,
        ViewAction::Harmonics,
        ViewAction::Aof,
        ViewAction::FskDemod {
            levels: 2,
            markers: None,
        },
        ViewAction::Ofdm,
    ] {
        r.a.handle_action(doc, action);
        r.settle(400);
    }
    r.a.show_history = true;
    r.a.show_signal_info = true;
    r.a.explorer.show();
    r.settle(400);
    assert!(!r.a.spectra.is_empty() && !r.a.phaseplanes.is_empty());
    assert!(!r.a.harmonics.is_empty() && !r.a.aofs.is_empty());
    assert!(!r.a.fsks.is_empty() && !r.a.ofdms.is_empty());
    let has_spectrum = r.a.spectra.last().unwrap().result.is_some();
    assert!(has_spectrum, "spectrum computed");
    // Windows cascaded: every one is drawn (also those behind others).
    let ctx = r.a.ctx.clone();
    r.a.run_command(&ctx, Command::Cascade);
    r.settle(50);

    let trace = Color32::from_rgb(90, 200, 255);
    let mut fails = Vec::new();
    let mut faces = Vec::new();
    let seq = [
        (ThemeChoice::Light, false),
        (ThemeChoice::Dark, true),
        (ThemeChoice::Light, true),
        (ThemeChoice::Dark, false),
        (ThemeChoice::System, false),
        (ThemeChoice::Light, false),
        (ThemeChoice::Light, true),
        (ThemeChoice::Dark, true),
        (ThemeChoice::Dark, false),
        (ThemeChoice::Light, false),
    ];
    for (round, (choice, bright)) in seq.into_iter().enumerate() {
        r.a.choose_theme(&ctx, choice);
        r.a.choose_bright_icons(&ctx, bright);
        let out = r.frame_out(Vec::new());
        let dark = ctx.global_style().visuals.dark_mode;
        assert_eq!(r.a.settings.theme, choice);
        assert_eq!(r.a.settings.bright_icons, bright);
        if choice != ThemeChoice::System {
            assert_eq!(dark, choice == ThemeChoice::Dark, "round {round}: visuals");
        }
        let v = visuals(dark);
        let mut cols = Vec::new();
        let mut fills = Vec::new();
        for cs in &out.shapes {
            line_colours(&cs.shape, &mut cols);
            rect_fills(&cs.shape, &mut fills);
        }
        out.drop_without_applying_deltas();
        let tag = format!("round {round} {choice:?} bright {bright} (dark {dark})");
        if !fills.contains(&v.window_fill) {
            fails.push(format!("{tag}: no window fill {:?}", v.window_fill));
        }
        let other = visuals(!dark).window_fill;
        if fills.contains(&other) {
            fails.push(format!("{tag}: window fill of the other theme {other:?}"));
        }
        let want = plot_ink(&v, trace);
        let stale = plot_ink(&visuals(!dark), trace);
        if !cols.contains(&want) {
            fails.push(format!("{tag}: no spectrum trace in {want:?}"));
        }
        if cols.contains(&stale) {
            fails.push(format!("{tag}: spectrum trace still in {stale:?}"));
        }
        // The bright face of the dark theme (the light one is white, as the plots): far
        // more rectangles of that colour with Bright icons than without.
        if dark {
            let face = button_fill(&v, false, true);
            let n = fills.iter().filter(|c| **c == face).count();
            faces.push((bright, n));
        }
        // A few more frames with the pointer moving over the windows (hover colours).
        for k in 0..4 {
            let p = egui::pos2(100.0 + 300.0 * k as f32, 60.0 + 200.0 * k as f32);
            r.frame(vec![egui::Event::PointerMoved(p)]);
        }
    }
    let on = faces.iter().filter(|f| f.0).map(|f| f.1).min().unwrap();
    let off = faces.iter().filter(|f| !f.0).map(|f| f.1).max().unwrap();
    println!("bright dark faces per frame: {faces:?}");
    if on < off + 10 {
        fails.push(format!("bright faces not drawn at once: {faces:?}"));
    }
    assert!(r.a.errors.is_empty(), "errors: {:?}", r.a.errors);
    let _ = std::fs::remove_dir_all(&d);
    assert!(fails.is_empty(), "{fails:#?}");
}
