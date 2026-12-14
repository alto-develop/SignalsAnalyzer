// Release builds on Windows are GUI-subsystem executables: no console window behind the app.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]
//! Signals Analyzer desktop application.

mod annotations_view;
mod aof_view;
mod app;
mod audio;
mod bits_view;
mod color_strip;
mod commands;
mod explorer;
mod export;
mod fsk_view;
mod gen_dialog;
mod harmonics_view;
mod help;
mod hist_panel;
mod history;
mod icon_style;
mod info_overlay;
mod loader;
mod markers;
mod mdi;
mod ofdm_view;
mod overview;
mod phaseplane_view;
mod plot_cursor;
mod plot_util;
mod results;
mod sa_icons;
mod scales;
mod screenshot;
mod segment_dialog;
mod settings;
mod sonogram_view;
mod spectrum_view;
mod tour;
mod ui_kit;
mod view_state;
mod vmw_view;
mod wave_view;

use std::path::PathBuf;
use std::time::Duration;

use clap::Parser;

/// Signals Analyzer: offline analysis of recorded radio signals.
#[derive(Debug, Parser)]
#[command(name = "signals-analyzer", version)]
struct Args {
    /// Files to open.
    files: Vec<PathBuf>,
    /// Screenshot mode: open the files, wait for the sonograms, save a PNG and exit.
    #[arg(long, value_name = "PNG")]
    screenshot: Option<PathBuf>,
    /// Window size (logical points) as WIDTHxHEIGHT.
    #[arg(long, value_name = "WxH", value_parser = parse_size)]
    size: Option<(f32, f32)>,
    /// Place V markers at A:B seconds (screenshot mode).
    #[arg(long, value_name = "A:B", value_parser = parse_pair, allow_hyphen_values = true)]
    select_time: Option<(f64, f64)>,
    /// Place H markers at LO:HI Hz (screenshot mode).
    #[arg(long, value_name = "LO:HI", value_parser = parse_pair, allow_hyphen_values = true)]
    select_freq: Option<(f64, f64)>,
    /// Initial SizeFFT.
    #[arg(long)]
    fft: Option<usize>,
    /// Initial Shear (samples).
    #[arg(long)]
    hop: Option<usize>,
    /// Initial WinF: kaiser, hann, hamming, blackman, blackman-harris, flattop, triangular, rect.
    #[arg(long)]
    win: Option<String>,
    /// Kaiser β for --win kaiser.
    #[arg(long, default_value_t = 8.0)]
    beta: f64,
    /// Initial palette: sa, gray, viridis, inferno, green.
    #[arg(long)]
    palette: Option<String>,
    /// Initial Image (dynamic range, dB).
    #[arg(long)]
    image: Option<f32>,
    /// Fixed Top level in SA's dB (0 = silence; default: automatic levels from the visible
    /// sonogram).
    #[arg(long, allow_negative_numbers = true)]
    top: Option<f32>,
    /// Load stereo files given on the command line as I/Q without asking (RAW: interleaved
    /// I/Q).
    #[arg(long)]
    iq: bool,
    /// Open the files as headerless data of this format without the dialog: u8, i8, i16, i24,
    /// i32, f32, f64 (real; with --iq: I/Q) or cf32, cf64, cs16, cs8, cu8 (I/Q). Files with a
    /// raw extension (.cf32, .cs16, .cu8, .raw, .iq, .bin…) are detected anyway; SDR file-name
    /// hints (`_48000SPS`, `_10845000HZ`, `_14485kHz`) prefill format and rate.
    #[arg(long, value_name = "FORMAT", value_parser = parse_raw)]
    raw: Option<(sa_io::SampleType, bool)>,
    /// Sample rate (Hz) of RAW files given on the command line (overrides file-name hints).
    #[arg(long, value_name = "HZ")]
    sr: Option<f64>,
    /// SA's "Data start": bytes skipped at the start of the command-line files, which are
    /// read as data (a WAV: from its header's format).
    #[arg(long, value_name = "BYTES")]
    data_start: Option<u64>,
    /// SA's pre-scaler: gain applied when the command-line files are read as data.
    #[arg(long, value_name = "X")]
    prescale: Option<f32>,
    /// Show the waveform strip.
    #[arg(long)]
    waveform: bool,
    /// Turn ALC on.
    #[arg(long)]
    alc: bool,
    /// Turn HRes on (SA 6.1.2.0: sharpening along frequency).
    #[arg(long)]
    hres: bool,
    /// Draw stretched sonograms blocky (nearest) instead of bicubic.
    #[arg(long)]
    no_interp: bool,
    /// Initial time zoom A:B seconds.
    #[arg(long, value_name = "A:B", value_parser = parse_pair, allow_hyphen_values = true)]
    view_time: Option<(f64, f64)>,
    /// Initial frequency zoom LO:HI Hz.
    #[arg(long, value_name = "LO:HI", value_parser = parse_pair, allow_hyphen_values = true)]
    view_freq: Option<(f64, f64)>,
    /// Apply an operation to the first file after loading (e.g. `filter`, `resample`); the
    /// result opens in a new window. Uses --select-time / --select-freq as the markers.
    #[arg(long, value_name = "NAME")]
    op: Option<String>,
    /// Operation parameter KEY=VALUE (e.g. `sr=8061.58`, `hz=-100`); repeatable.
    #[arg(long = "op-arg", value_name = "KEY=VALUE")]
    op_args: Vec<String>,
    /// Screenshot mode: open a window on the target document (the --op result, or the first
    /// file): spectrum, wf, acf, ccf, phaseplane, harmonics. Repeatable.
    #[arg(long = "open", value_name = "WINDOW")]
    open: Vec<String>,
    /// Screenshot mode: run a measurement on the target document: freq (Measurement of
    /// Freq), adp. Repeatable.
    #[arg(long = "measure", value_name = "WHAT")]
    measure: Vec<String>,
    /// PhasePlane setting KEY=VALUE for --open phaseplane (fc, br, n, kind, display=points|
    /// transitions|trajectory|angles|eye, relative=1, pll, rrc, clock=off, offset, mode=
    /// spectrum, bits=1, isd=am|xn|both (Run to convergence), isd_steps=N (press Auto N times),
    /// isd_blocks, start_after_isd=1 (press Start after the ISD job), isd_degree, isd_before=1, then_n=N: re-demodulate with
    /// n-Ary N after the first result, life=0|1, nonstop=0|1, run=1: press Start, the Carrier /
    /// BR fields end on the tracked values; use life=0). Also the settings of the M5 windows: wfhist lo/hi;
    /// aof block/step; fsk2/mfsk br, levels, lo, hi, threshold, map=apco25, format, pos,
    /// display=levels|eye|trace|hist, bpp (bits per pixel), pd=1 (press "Phase detector on
    /// the selection" when the input is not a phase-detector output); vmw (the VMW mode of the WF
    /// window) period (ms), detune, step, rows, start, align=1; bits width, pattern, errors;
    /// ofdm tab=findct|adp|calck|channels, auto=findct|adp|channels, min_br, max_br,
    /// symbols, klist=1, autocorrect=1, bin, relative=1, each, start_plus, symbol,
    /// matrix=amp|phase|rel; harmonics n (N), fc (carrier field), br (the session's Br).
    /// Repeatable.
    #[arg(long = "demod", value_name = "KEY=VALUE")]
    demod: Vec<String>,
    /// V markers A:B seconds on the --op result.
    #[arg(long, value_name = "A:B", value_parser = parse_pair, allow_hyphen_values = true)]
    derived_select_time: Option<(f64, f64)>,
    /// H markers LO:HI Hz on the --op result.
    #[arg(long, value_name = "LO:HI", value_parser = parse_pair, allow_hyphen_values = true)]
    derived_select_freq: Option<(f64, f64)>,
    /// Kept for compatibility: every new window opens maximized inside the main window.
    #[arg(long, hide = true)]
    maximize: bool,
    /// Screenshot mode: also show `popup` (the popup menu of the target window; with
    /// `--open harmonics` of the Harmonics window), `presets` (the R / S preset list),
    /// `open` (the Open file explorer with the first file selected and previewed; RAW options
    /// such as --raw / --sr / --data-start switch its Use options on) or
    /// `generator` (the File › Generate signal… dialog), `history` (the History panel),
    /// `info` (the Signal info window), `metadata` (Signal info with its Metadata section
    /// expanded), `info-overlay` (Options › Info by default on for this run: the Info overlay
    /// of the sonogram, Harmonics and WF windows),
    /// `shortcuts` (Help › Keyboard Shortcuts), `help` (Help › User Guide, at
    /// `--help-section`) or `menu-file` / `menu-windows` / `menu-tools` /
    /// `menu-tools-sonogram` / `menu-tools-toolbar` / `menu-help` / `menu-help-tours` (that
    /// menu of the menu bar, with its shortcuts). Repeatable.
    #[arg(long = "show", value_name = "WHAT")]
    show: Vec<String>,
    /// Open a generated signal (File › Generate signal… › Open) with these `sa gen`
    /// arguments, e.g. `--generate "psk --order 4 --baud 1200 --freq 1800 --pulse rrc"`
    /// (whitespace-separated, no quoting).
    #[arg(long, value_name = "SA GEN ARGS", allow_hyphen_values = true)]
    generate: Option<String>,
    /// Screenshot mode: also save the content of the topmost window (as File › Export
    /// image…) to this PNG or PDF file.
    #[arg(long, value_name = "PNG|PDF")]
    export_window: Option<PathBuf>,
    /// Open a saved session (File ▸ Open Session…, E-5).
    #[arg(long, value_name = "FILE")]
    session: Option<PathBuf>,
    /// Screenshot mode: arrange the windows once the files are open, as the Windows menu
    /// does: cascade, tile, tile-h (Tile horizontally), tile-v (Tile vertically), minimize
    /// (Minimize all).
    #[arg(long, value_name = "LAYOUT")]
    layout: Option<String>,
    /// New windows open `maximized` (the default) or `cascaded` (Options ▸ New windows; in
    /// screenshot mode the remembered option is not used).
    #[arg(long, value_name = "MODE")]
    new_windows: Option<String>,
    /// `light` or `dark` theme for this run instead of Options ▸ Theme (the remembered
    /// choice is not changed).
    #[arg(long, value_name = "THEME")]
    theme: Option<String>,
    /// Options ▸ Bright icons on for this run (not remembered).
    #[arg(long)]
    bright_icons: bool,
    /// Hide SigMF annotations for this run (Options ▸ Show annotations is not changed).
    #[arg(long)]
    no_annotations: bool,
    /// Section of Help ▸ User Guide shown by `--show help`: its anchor (e.g. `phaseplane`,
    /// `ofdm-analysis`) as in the guide's links.
    #[arg(long, value_name = "SLUG")]
    help_section: Option<String>,
    /// Start a tour of Help ▸ Tours: first-steps, psk, fsk, ofdm.
    #[arg(long, value_name = "NAME")]
    tour: Option<String>,
    /// With --tour: show this step (1-based); the steps before it are done for you ("Do it
    /// for me").
    #[arg(long, value_name = "N", default_value_t = 1)]
    tour_step: usize,
    /// Screenshot timeout in seconds.
    #[arg(long, default_value_t = 30.0)]
    timeout: f64,
}

/// G-2: the screenshot / `--export-window` files must not be one of the opened source files.
fn check_outputs(files: &[PathBuf], outputs: &[&std::path::Path]) -> Result<(), String> {
    for o in outputs {
        if let Some(src) = files.iter().find(|f| sa_io::same_file(o, f)) {
            return Err(format!(
                "refusing to overwrite the source file {} (sources are never modified)",
                src.display()
            ));
        }
    }
    Ok(())
}

fn parse_size(s: &str) -> Result<(f32, f32), String> {
    let (w, h) = s
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("expected WxH, got '{s}'"))?;
    let w: f32 = w.parse().map_err(|_| format!("bad width '{w}'"))?;
    let h: f32 = h.parse().map_err(|_| format!("bad height '{h}'"))?;
    if !(w >= 320.0 && h >= 240.0 && w.is_finite() && h.is_finite()) {
        return Err("size must be at least 320x240".into());
    }
    Ok((w, h))
}

fn parse_raw(s: &str) -> Result<(sa_io::SampleType, bool), String> {
    sa_io::parse_raw_kind(s).ok_or_else(|| {
        format!("unknown raw format '{s}' (u8, i8, i16, i24, i32, f32, f64, cf32, cs16, cs8, cu8)")
    })
}

fn parse_pair(s: &str) -> Result<(f64, f64), String> {
    let (a, b) = s
        .split_once(':')
        .ok_or_else(|| format!("expected A:B, got '{s}'"))?;
    let a: f64 = a.trim().parse().map_err(|_| format!("bad number '{a}'"))?;
    let b: f64 = b.trim().parse().map_err(|_| format!("bad number '{b}'"))?;
    if !(a.is_finite() && b.is_finite()) {
        return Err(format!("bad range '{s}'"));
    }
    Ok((a, b))
}

fn main() -> eframe::Result {
    let args = Args::parse();
    let window = match &args.win {
        Some(w) => match sa_dsp::WindowKind::parse(w, args.beta) {
            Some(k) => Some(k),
            None => {
                eprintln!("unknown window '{w}'");
                std::process::exit(2);
            }
        },
        None => None,
    };
    let palette = match &args.palette {
        Some(p) => match sa_render::Palette::parse(p) {
            Some(k) => Some(k),
            None => {
                eprintln!("unknown palette '{p}'");
                std::process::exit(2);
            }
        },
        None => None,
    };
    let op = match &args.op {
        Some(name) => {
            let mut kv = Vec::new();
            for a in &args.op_args {
                let Some((k, v)) = a.split_once('=') else {
                    eprintln!("expected KEY=VALUE, got '{a}'");
                    std::process::exit(2);
                };
                kv.push((k.to_string(), v.to_string()));
            }
            match sa_analysis::Operation::parse(name, &kv) {
                Ok(op) => Some(op),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(2);
                }
            }
        }
        None => None,
    };
    let mut open = Vec::new();
    for o in &args.open {
        open.push(match o.to_ascii_lowercase().as_str() {
            "spectrum" => app::StartupOpen::Spectrum,
            "wf" | "wave" | "waveform" => app::StartupOpen::Wave,
            "acf" => app::StartupOpen::Acf,
            "ccf" => app::StartupOpen::Ccf,
            "phaseplane" | "pp" => app::StartupOpen::PhasePlane,
            "harmonics" | "xn" => app::StartupOpen::Harmonics,
            "wfhist" | "sum" | "count" => app::StartupOpen::WaveHist,
            "aof" => app::StartupOpen::Aof,
            "fsk2" => app::StartupOpen::Fsk2,
            "mfsk" => app::StartupOpen::Mfsk,
            "vmw" => app::StartupOpen::Vmw,
            "bits" => app::StartupOpen::Bits,
            "ofdm" => app::StartupOpen::Ofdm,
            _ => {
                eprintln!(
                    "unknown window '{o}' (spectrum, wf, acf, ccf, phaseplane, harmonics, \
                     wfhist, aof, fsk2, mfsk, vmw, bits, ofdm)"
                );
                std::process::exit(2);
            }
        });
    }
    let _ = args.maximize;
    let (mut show_popup, mut show_presets, mut show_open, mut show_generator) =
        (false, false, false, false);
    let (mut show_shortcuts, mut show_menu) = (false, None);
    let mut show_history = false;
    let mut show_info = false;
    let mut show_metadata = false;
    let mut info_overlay = false;
    let mut show_help = None;
    for s in &args.show {
        let s = s.to_ascii_lowercase();
        let menu = s.strip_prefix("menu-").and_then(|m| {
            use commands::Menu;
            let m = m.strip_prefix("tools-").unwrap_or(m);
            Some(match m.strip_prefix("help-").unwrap_or(m) {
                "file" => Menu::File,
                "windows" => Menu::Windows,
                "tools" => Menu::Tools,
                "help" => Menu::Help,
                "sonogram" => Menu::Sonogram,
                "toolbar" | "lower-toolbar" => Menu::LowerToolbar,
                "tours" => Menu::Tours,
                _ => return None,
            })
        });
        match s.as_str() {
            "popup" | "menu" => show_popup = true,
            "presets" | "rs" => show_presets = true,
            "open" | "explorer" => show_open = true,
            "generator" | "gen" => show_generator = true,
            "history" => show_history = true,
            "info" => show_info = true,
            "metadata" => show_metadata = true,
            "info-overlay" | "overlay" => info_overlay = true,
            "shortcuts" | "keys" => show_shortcuts = true,
            "help" | "guide" => {
                show_help = Some(args.help_section.clone().unwrap_or_default());
            }
            _ if menu.is_some() => show_menu = menu,
            _ => {
                eprintln!(
                    "unknown --show '{s}' (popup, presets, open, generator, history, info, metadata, \
                     info-overlay, shortcuts, \
                     help, menu-file, menu-windows, menu-tools, menu-tools-sonogram, \
                     menu-tools-toolbar, menu-help, menu-help-tours)"
                );
                std::process::exit(2);
            }
        }
    }
    let layout = match args
        .layout
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None => None,
        Some("cascade") => Some(commands::Command::Cascade),
        Some("tile") => Some(commands::Command::Tile),
        Some("tile-h" | "tile-horizontally") => Some(commands::Command::TileHorizontally),
        Some("tile-v" | "tile-vertically") => Some(commands::Command::TileVertically),
        Some("minimize" | "minimize-all") => Some(commands::Command::MinimizeAll),
        Some(l) => {
            eprintln!("unknown --layout '{l}' (cascade, tile, tile-h, tile-v, minimize)");
            std::process::exit(2);
        }
    };
    let new_windows_cascaded = match args.new_windows.as_deref().map(str::to_ascii_lowercase) {
        None => false,
        Some(m) if m == "maximized" => false,
        Some(m) if m == "cascaded" => true,
        Some(m) => {
            eprintln!("unknown --new-windows '{m}' (maximized, cascaded)");
            std::process::exit(2);
        }
    };
    let theme = match args
        .theme
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None => None,
        Some("light") => Some(eframe::egui::Theme::Light),
        Some("dark") => Some(eframe::egui::Theme::Dark),
        Some(t) => {
            eprintln!("unknown --theme '{t}' (light, dark)");
            std::process::exit(2);
        }
    };
    let tour = match &args.tour {
        Some(name) => match tour::TourId::parse(name) {
            Some(t) => Some((t, args.tour_step.max(1) - 1)),
            None => {
                eprintln!("unknown tour '{name}' (first-steps, psk, fsk, ofdm)");
                std::process::exit(2);
            }
        },
        None => None,
    };
    let generate = match &args.generate {
        Some(g) => match sa_gen::GenSpec::parse_args(&g.split_whitespace().collect::<Vec<_>>()) {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("--generate: {e}");
                std::process::exit(2);
            }
        },
        None => None,
    };
    let mut measure = Vec::new();
    for m in &args.measure {
        measure.push(match m.to_ascii_lowercase().as_str() {
            "freq" => app::StartupMeasure::Freq,
            "adp" => app::StartupMeasure::Adp,
            _ => {
                eprintln!("unknown measurement '{m}' (freq, adp)");
                std::process::exit(2);
            }
        });
    }
    let view = sonogram_view::StartupView {
        fft_size: args.fft,
        hop: args.hop,
        window,
        palette,
        alc: args.alc,
        hres: args.hres,
        no_interp: args.no_interp,
        show_waveform: args.waveform,
        image_db: args.image,
        top_db: args.top,
        view_time: args.view_time,
        view_freq: args.view_freq,
    };
    let (w, h) = args.size.unwrap_or((1280.0, 800.0));
    let outputs: Vec<&std::path::Path> = args
        .screenshot
        .iter()
        .chain(args.export_window.iter())
        .map(|p| p.as_path())
        .collect();
    if let Err(e) = check_outputs(&args.files, &outputs) {
        eprintln!("{e}");
        std::process::exit(2);
    }
    let opts = app::StartupOptions {
        files: args.files,
        screenshot: args.screenshot.map(|path| screenshot::ScreenshotOptions {
            path,
            select_time: args.select_time,
            select_freq: args.select_freq,
            timeout: Duration::from_secs_f64(args.timeout.max(1.0)),
        }),
        view,
        iq: args.iq,
        raw: args.raw,
        show_popup,
        show_presets,
        show_open,
        data_start: args.data_start,
        prescale: args.prescale.filter(|v| v.is_finite() && *v > 0.0),
        show_generator,
        show_history,
        show_info,
        show_metadata,
        info_overlay,
        session: args.session,
        layout,
        new_windows_cascaded,
        theme,
        bright_icons: args.bright_icons,
        no_annotations: args.no_annotations,
        generate,
        show_shortcuts,
        show_menu,
        show_help,
        tour,
        export_window: args.export_window,
        raw_sr: args.sr.filter(|v| v.is_finite() && *v > 0.0),
        op,
        open,
        measure,
        derived_time: args.derived_select_time,
        derived_freq: args.derived_select_freq,
        demod: args
            .demod
            .iter()
            .filter_map(|kv| {
                kv.split_once('=')
                    .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
            })
            .collect(),
    };
    let shot = opts.screenshot.is_some();
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("Signals Analyzer")
        .with_inner_size([w, h])
        .with_min_inner_size([640.0, 400.0])
        .with_drag_and_drop(true)
        .with_icon(
            eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon/icon-256.png"))
                .expect("embedded app icon is a valid PNG"),
        );
    if shot {
        // Screenshot mode: visible, focused and on top, so the OS does not consider the window
        // occluded (the app also asks eframe to paint while hidden, see `SaApp::logic`).
        viewport = viewport
            .with_visible(true)
            .with_active(true)
            .with_always_on_top();
    }
    let options = eframe::NativeOptions {
        viewport,
        wgpu_options: wgpu_options(),
        ..Default::default()
    };
    let r = eframe::run_native(
        "Signals Analyzer",
        options,
        Box::new(|cc| Ok(Box::new(app::SaApp::new(cc, opts)))),
    );
    // Screenshot mode: non-zero when the PNG could not be saved.
    let code = screenshot::EXIT_CODE.load(std::sync::atomic::Ordering::Acquire);
    if r.is_ok() && code != 0 {
        std::process::exit(code);
    }
    r
}

/// The GPU setup. On Windows the default backends are DirectX 12 with OpenGL as the fallback,
/// not Vulkan: several Intel integrated-graphics Vulkan drivers (`igvk64.dll`) crash the process
/// silently while wgpu enumerates adapters, before any window opens (GitHub issue #3).
/// `WGPU_BACKEND=vulkan|dx12|gl` still overrides the choice on every platform.
fn wgpu_options() -> egui_wgpu::WgpuConfiguration {
    let mut cfg = egui_wgpu::WgpuConfiguration::default();
    if let egui_wgpu::WgpuSetup::CreateNew(create) = &mut cfg.wgpu_setup {
        create.instance_descriptor.backends = default_backends();
    }
    cfg
}

/// [`wgpu_options`]' backends: `WGPU_BACKEND` if set, else the platform default.
fn default_backends() -> egui_wgpu::wgpu::Backends {
    use egui_wgpu::wgpu::Backends;
    Backends::from_env().unwrap_or(if cfg!(target_os = "windows") {
        Backends::DX12 | Backends::GL
    } else {
        Backends::PRIMARY | Backends::GL
    })
}

#[cfg(test)]
mod tests {

    /// Issue #3: no Vulkan by default on Windows (Intel `igvk64.dll` crashes at start-up).
    #[test]
    fn windows_backends_skip_vulkan() {
        use egui_wgpu::wgpu::Backends;
        if std::env::var_os("WGPU_BACKEND").is_some() {
            return;
        }
        let b = default_backends();
        if cfg!(target_os = "windows") {
            assert!(!b.contains(Backends::VULKAN) && b.contains(Backends::DX12));
        } else {
            assert!(b.contains(Backends::PRIMARY));
        }
        assert!(b.contains(Backends::GL));
    }
    use super::*;

    #[test]
    fn export_window_never_overwrites_a_source() {
        let d = std::env::temp_dir().join(format!("sa_app_g2_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("rec.wav");
        std::fs::write(&src, b"RIFF").unwrap();
        let files = vec![src.clone()];
        // The same file, also through another spelling of its path.
        let alias = d.join(".").join("rec.wav");
        assert!(check_outputs(&files, &[src.as_path()]).is_err());
        assert!(check_outputs(&files, &[alias.as_path()]).is_err());
        let out = d.join("w.png");
        assert!(check_outputs(&files, &[out.as_path()]).is_ok());
        let a = Args::try_parse_from([
            "signals-analyzer",
            "--screenshot",
            "s.png",
            "--export-window",
            "w.pdf",
            "x.wav",
        ])
        .unwrap();
        assert_eq!(a.export_window, Some(PathBuf::from("w.pdf")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn arg_parsers() {
        assert_eq!(parse_size("1400x900"), Ok((1400.0, 900.0)));
        assert!(parse_size("10x10").is_err());
        assert!(parse_size("abc").is_err());
        assert_eq!(parse_pair("1.5:2"), Ok((1.5, 2.0)));
        assert_eq!(parse_pair("-100:100"), Ok((-100.0, 100.0)));
        assert!(parse_pair("1").is_err());
        let a = Args::try_parse_from([
            "signals-analyzer",
            "--screenshot",
            "o.png",
            "--select-freq",
            "-500:500",
            "a.wav",
        ])
        .unwrap();
        assert_eq!(a.select_freq, Some((-500.0, 500.0)));
        assert_eq!(a.files, vec![PathBuf::from("a.wav")]);
        let a = Args::try_parse_from(["signals-analyzer", "--raw", "cf32", "--sr", "48000", "x"])
            .unwrap();
        assert_eq!(a.raw, Some((sa_io::SampleType::F32, true)));
        assert_eq!(a.sr, Some(48000.0));
        assert!(Args::try_parse_from(["signals-analyzer", "--raw", "zz", "x"]).is_err());
        let a = Args::try_parse_from([
            "signals-analyzer",
            "--data-start",
            "68",
            "--prescale",
            "4",
            "--show",
            "open",
            "x.wav",
        ])
        .unwrap();
        assert_eq!(a.data_start, Some(68));
        assert_eq!(a.prescale, Some(4.0));
        assert_eq!(a.show, ["open"]);
        assert_eq!(screenshot::exit_code(Some(&Ok(()))), 0);
        assert_eq!(
            screenshot::exit_code(Some(&Err("disk full".into()))),
            screenshot::EXIT_SAVE_FAILED
        );
        assert_eq!(screenshot::exit_code(None), screenshot::EXIT_SAVE_FAILED);
    }
}
