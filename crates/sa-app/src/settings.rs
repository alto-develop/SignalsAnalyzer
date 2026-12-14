//! Options remembered between runs (`settings.json` in the configuration directory): how new
//! windows open and whether windows are coloured by source file (G-10), the theme and the
//! bright toolbar icons (U-12), markers that stay on screen when scrolling (U-13), Info by
//! default, Show scales (U-21). Unknown or missing fields take their defaults, so older and
//! newer files both load.

use std::path::{Path, PathBuf};

use eframe::egui;
use serde::{Deserialize, Serialize};

/// Options ▸ Theme (U-12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    /// Always light.
    Light,
    /// Always dark.
    Dark,
    /// Follow the system's light / dark setting (the default; also any unknown name, so a
    /// newer file's choice does not reset the other options).
    #[default]
    #[serde(other)]
    System,
}

impl ThemeChoice {
    /// Every choice in menu order with its label.
    pub const ALL: [(ThemeChoice, &'static str); 3] = [
        (ThemeChoice::System, "System"),
        (ThemeChoice::Light, "Light"),
        (ThemeChoice::Dark, "Dark"),
    ];

    /// The egui theme preference of this choice.
    pub fn preference(self) -> egui::ThemePreference {
        match self {
            ThemeChoice::System => egui::ThemePreference::System,
            ThemeChoice::Light => egui::ThemePreference::Light,
            ThemeChoice::Dark => egui::ThemePreference::Dark,
        }
    }
}

/// The remembered options.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Options ▸ New windows: Maximized (`true`, the default) or Cascaded.
    pub new_windows_maximized: bool,
    /// Options ▸ Colour windows by file (G-10).
    pub file_colors: bool,
    /// Options ▸ Theme (U-12).
    pub theme: ThemeChoice,
    /// Options ▸ Bright icons (U-12): brighter toolbar buttons.
    pub bright_icons: bool,
    /// Options ▸ Markers stay on screen when scrolling (U-13, SA's behaviour; on by default,
    /// also for a file written before U-13): panning the time axis keeps the V markers at
    /// their screen place. Off: they keep their times and ride with the signal.
    pub markers_on_screen: bool,
    /// Options ▸ Info by default: the Info overlay is on in new sonogram, Harmonics and WF
    /// windows. Off by default, also for a file written before this option.
    pub info_default: bool,
    /// Options ▸ Show scales (U-21): X / Y scales in the WF and ACF / CCF windows. On by
    /// default, also for a file written before this option.
    pub show_scales: bool,
    /// Options ▸ Show annotations (F-11): SigMF annotations drawn on the sonogram and
    /// spectrum. On by default, also for a file written before this option.
    pub show_annotations: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            new_windows_maximized: true,
            file_colors: true,
            theme: ThemeChoice::System,
            bright_icons: false,
            markers_on_screen: true,
            info_default: false,
            show_scales: true,
            show_annotations: true,
        }
    }
}

/// The program's configuration directory (macOS: `~/Library/Application Support/Signals
/// Analyzer`, Windows: `%APPDATA%\Signals Analyzer`, else `$XDG_CONFIG_HOME/signals-analyzer`
/// or `~/.config/signals-analyzer`).
pub fn config_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join("Library/Application Support/Signals Analyzer"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Signals Analyzer"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|c| c.join("signals-analyzer"))
    }
}

fn settings_file() -> Option<PathBuf> {
    config_dir().map(|d| d.join("settings.json"))
}

impl Settings {
    /// The remembered options (defaults if there are none or the file is broken).
    pub fn load() -> Settings {
        settings_file()
            .map(|f| Settings::load_from(&f))
            .unwrap_or_default()
    }

    /// The options in `path` (defaults if missing or broken).
    pub fn load_from(path: &Path) -> Settings {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Remember the options (errors are ignored: the options then apply to this run only).
    pub fn save(&self) {
        if let Some(f) = settings_file() {
            let _ = self.save_to(&f);
        }
    }

    /// Write the options to `path`, creating its directory. Atomic: written to a temporary
    /// file next to it and renamed, so a crash never leaves a half-written file.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension(format!("json.tmp{}", std::process::id()));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() {
        let dir = std::env::temp_dir().join(format!("sa-settings-{}", std::process::id()));
        let f = dir.join("sub").join("settings.json");
        assert_eq!(Settings::load_from(&f), Settings::default());
        let s = Settings {
            new_windows_maximized: false,
            file_colors: false,
            theme: ThemeChoice::Dark,
            bright_icons: true,
            markers_on_screen: false,
            info_default: true,
            show_scales: false,
            show_annotations: false,
        };
        s.save_to(&f).unwrap();
        assert_eq!(Settings::load_from(&f), s);
        // Saving again replaces the file; no temporary file is left behind.
        s.save_to(&f).unwrap();
        let names: Vec<_> = std::fs::read_dir(f.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("settings.json")]);
        // Missing fields take their defaults, unknown ones are ignored; broken files too.
        std::fs::write(&f, r#"{"file_colors": false, "future": 1}"#).unwrap();
        assert_eq!(
            Settings::load_from(&f),
            Settings {
                new_windows_maximized: true,
                file_colors: false,
                ..Settings::default()
            }
        );
        std::fs::write(&f, "not json").unwrap();
        assert_eq!(Settings::load_from(&f), Settings::default());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(Settings::default().new_windows_maximized);
    }

    /// U-13: Markers stay on screen when scrolling defaults to on, also for a settings.json
    /// written before U-13; off is remembered.
    #[test]
    fn markers_on_screen_defaults_on_and_round_trips() {
        assert!(Settings::default().markers_on_screen);
        let dir = std::env::temp_dir().join(format!("sa-settings-u13-{}", std::process::id()));
        let f = dir.join("settings.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&f, r#"{"file_colors": false, "bright_icons": true}"#).unwrap();
        let old = Settings::load_from(&f);
        assert!(old.markers_on_screen, "older files load as on");
        assert!(!old.file_colors && old.bright_icons);
        for on in [false, true] {
            let s = Settings {
                markers_on_screen: on,
                ..Settings::default()
            };
            s.save_to(&f).unwrap();
            assert_eq!(Settings::load_from(&f), s);
        }
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains(r#""markers_on_screen": true"#), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Info by default is off by default, also for a settings.json written before the
    /// option; on is remembered.
    #[test]
    fn info_default_off_and_round_trips() {
        assert!(!Settings::default().info_default);
        let dir = std::env::temp_dir().join(format!("sa-settings-info-{}", std::process::id()));
        let f = dir.join("settings.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &f,
            r#"{"file_colors": false, "markers_on_screen": false, "theme": "dark"}"#,
        )
        .unwrap();
        let old = Settings::load_from(&f);
        assert!(!old.info_default, "older files load as off");
        assert!(!old.file_colors && !old.markers_on_screen);
        assert_eq!(old.theme, ThemeChoice::Dark);
        for on in [true, false] {
            let s = Settings {
                info_default: on,
                ..Settings::default()
            };
            s.save_to(&f).unwrap();
            assert_eq!(Settings::load_from(&f), s);
            let text = std::fs::read_to_string(&f).unwrap();
            assert!(text.contains(&format!(r#""info_default": {on}"#)), "{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// U-21: Show scales is on by default, also for a settings.json written before the
    /// option; off is remembered.
    #[test]
    fn show_scales_defaults_on_and_round_trips() {
        assert!(Settings::default().show_scales);
        let dir = std::env::temp_dir().join(format!("sa-settings-u21-{}", std::process::id()));
        let f = dir.join("settings.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&f, r#"{"file_colors": false, "info_default": true}"#).unwrap();
        let old = Settings::load_from(&f);
        assert!(old.show_scales, "older files load as on");
        assert!(!old.file_colors && old.info_default);
        for on in [false, true] {
            let s = Settings {
                show_scales: on,
                ..Settings::default()
            };
            s.save_to(&f).unwrap();
            assert_eq!(Settings::load_from(&f), s);
            let text = std::fs::read_to_string(&f).unwrap();
            assert!(text.contains(&format!(r#""show_scales": {on}"#)), "{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// F-11: Show annotations is on by default (also for an older file) and off is remembered.
    #[test]
    fn show_annotations_defaults_on_and_round_trips() {
        assert!(Settings::default().show_annotations);
        let dir = std::env::temp_dir().join(format!("sa-settings-ann-{}", std::process::id()));
        let f = dir.join("settings.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&f, r#"{"show_scales": false}"#).unwrap();
        assert!(Settings::load_from(&f).show_annotations);
        let s = Settings {
            show_annotations: false,
            ..Settings::default()
        };
        s.save_to(&f).unwrap();
        assert!(!Settings::load_from(&f).show_annotations);
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains(r#""show_annotations": false"#), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// U-12: theme and bright icons round-trip; a settings.json written before U-12 (without
    /// them) loads with System / off and keeps its other options.
    #[test]
    fn theme_and_bright_icons_round_trip() {
        let dir = std::env::temp_dir().join(format!("sa-settings-u12-{}", std::process::id()));
        let f = dir.join("settings.json");
        for (theme, _) in ThemeChoice::ALL {
            for bright_icons in [false, true] {
                let s = Settings {
                    theme,
                    bright_icons,
                    ..Settings::default()
                };
                s.save_to(&f).unwrap();
                assert_eq!(Settings::load_from(&f), s);
            }
        }
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains(r#""theme": "dark""#), "{text}");
        std::fs::write(
            &f,
            r#"{"new_windows_maximized": false, "file_colors": false}"#,
        )
        .unwrap();
        let old = Settings::load_from(&f);
        assert_eq!(old.theme, ThemeChoice::System);
        assert!(!old.bright_icons);
        assert!(!old.new_windows_maximized && !old.file_colors);
        // A theme name of a newer version falls back to System; the other options stay.
        std::fs::write(&f, r#"{"theme": "sepia", "bright_icons": true}"#).unwrap();
        let newer = Settings::load_from(&f);
        assert_eq!(newer.theme, ThemeChoice::System);
        assert!(newer.bright_icons);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            ThemeChoice::Light.preference(),
            egui::ThemePreference::Light
        );
    }
}
