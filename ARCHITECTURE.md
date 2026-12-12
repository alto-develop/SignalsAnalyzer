# Architecture and stack

Requirements are described in [REQUIREMENTS.md](REQUIREMENTS.md). Target platforms: macOS (Apple Silicon) first, then Linux and Windows from the same codebase. The interface is English only.

## 1. Decision

**Rust (core and UI) + egui/eframe + wgpu (GPU rendering).**

| Layer | Technology | Why |
|---|---|---|
| Language | **Rust** (stable) | C++-level performance, safe multithreading (heavy DSP runs in parallel with the UI), one language for all platforms, easy cross-compilation. |
| UI | **egui + eframe** | Immediate-mode UI suits SA's dense "instrument panel" interface well: dozens of fields, sliders and live plots. Multi-viewport gives real separate OS windows (G‑3, G‑8). Works the same on macOS, Linux and Windows. Proven in similar tasks (Rerun, a visualizer for large data sets). |
| Graphics | **wgpu** (Metal / Vulkan / DX12) | The sonogram, constellation, VMW raster and OFDM maps are drawn by shaders from GPU textures. On the CPU such rendering cannot give smooth zoom on gigabyte recordings. |
| Simple plots | **egui_plot** | Spectrum, WF, histograms, ACF/CCF. |
| Native integration | **muda** (macOS menu), **rfd** (file dialogs), drag-and-drop via winit | The program must look like a regular Mac application on the Mac. |

### Alternatives considered
| Option | Why not chosen |
|---|---|
| Swift + SwiftUI/Metal | Best option for the Mac only. Linux and Windows would have to be rewritten from scratch. |
| C++ + Qt 6 | Mature stack, good MDI. Downsides: heavy build and deployment, LGPL/commercial license, manual memory management in multithreaded DSP, and plots would still have to be written by hand (QCustomPlot is GPL). Kept as a fallback option. |
| Tauri + web (WebGL/WebGPU) | The UI is quick to build, but passing large arrays between the core and the web side is hard. Constellation and sonogram animations on hundreds of MB hit the IPC limit. Two languages in the project. |
| C++ + Dear ImGui (like SDR++) | Essentially the same approach as egui, only without Rust's multithreading guarantees. |

## 2. Structure (cargo workspace)

```
signals-analyzer/
├─ crates/
│  ├─ sa-core/      # data model: Signal, Selection(V/H), Params(Br, Fc), document graph
│  ├─ sa-io/        # load/save: WAV/RAW/I/Q/MP3/SigMF, mmap, working copies
│  ├─ sa-dsp/       # pure math without UI: FFT, filters, resampler, detectors, correlations
│  ├─ sa-analysis/  # SA modules: Involution, PhasePlane+ISD, AOF, FSK2/MFSK, Count freqs, OFDM (CT, ADP, K)
│  ├─ sa-gen/       # test signal generator (OCG counterpart)
│  ├─ sa-jobs/      # job scheduler: progress, cancellation, result cache
│  ├─ sa-session/   # sessions (.sasession) and the replayable operation graph
│  ├─ sa-render/    # wgpu shaders: sonogram (tiles/LOD), constellation (density), VMW raster
│  ├─ sa-app/       # egui application: windows, panels, menus, hotkeys
│  └─ sa-cli/       # headless CLI: the same operations from the command line (tests, batch processing)
├─ assets/          # application icon, screenshots
├─ docs/            # USER_GUIDE.md (also embedded as the in-app help), CLI.md
└─ scripts/         # test.sh (test tiers)
```

**Main rule:** `sa-dsp` and `sa-analysis` know nothing about the UI. That way every algorithm can be tested, benchmarked, called from the CLI, and later exposed to Python via PyO3.

## 3. Key architectural decisions

### 3.1 Data and large files (F‑8)
- The source is opened **read-only** via `memmap2`. Derived signals are written to a working directory (`~/Library/Caches/...`, and its equivalents on Linux and Windows). This is rule G‑2.
- Internal sample format: `f32` (real) or `Complex<f32>` (I/Q). For OFDM resampling and Br measurement, intermediate computations are done in `f64`.
- **Document graph (G‑3, X‑3):** every window is a node with data, a parent and an operation record (`op + params`). This gives undo, "show history", session saving (E‑5) and reproducible analysis.

### 3.2 Sonogram on gigabytes
- The spectrogram is computed in **tiles** along time and stored in a pyramid of levels of detail (LOD, like maps). On zoom only the visible tiles are computed. Finished tiles are cached on disk.
- Changing Image/ALC/palette is only a shader parameter, with no FFT recomputation. Changing SizeFFT, Shift or WinF recomputes the tiles in the background while the old image stays on screen.
- Implemented in M1 (`sa-analysis::sonogram`): tiles in a 2-D grid — LOD in time (max-pooling of columns) and in frequency (max-pooling of bins down to screen resolution, bands of 2048 bins for large SizeFFT), in-memory LRU cache with a limit.
- Deferred: on-disk tile cache; building coarse LOD levels from finer ones (currently each level is computed from the FFT anew).

### 3.3 Jobs and multithreading (G‑6, G‑7)
- `rayon` for parallel math. A separate job pool with `CancellationToken` and a progress channel (`crossbeam-channel`). The UI never waits for computations.
- Live modules (dynamic PhasePlane constellation, symbol-by-symbol OFDM) run as **streaming pipelines**: sample block → demodulator state (PLL etc.) → ring buffer of points → GPU.

### 3.4 Shared signal parameters (G‑5)
- Every node has `SignalParams { br, carrier, n_ary, … }` with the value's source (measured / ADP / manual). Modules subscribe to these parameters. Example: Measurement of Freq writes the carrier, and an open PhasePlane window sees it immediately.

### 3.5 DSP — own implementations and existing libraries
| Task | Solution |
|---|---|
| FFT | **rustfft / realfft** (SIMD NEON/AVX, MIT/Apache). FFTW is not used: GPL. |
| Windows, FIR/IIR, RRC, LPF/HPF | Own implementations in `sa-dsp` (this is not hard, and gives full control over accuracy). |
| Resampling with fractional SR (T‑19, O‑23) | Own polyphase resampler with a Farrow filter (no external resampling library), accuracy better than 0.01 Hz, tested on synthetic signals of known frequency. Implemented in M2 (`sa-dsp::resample`): windowed sinc, table of 1024 phases per sinc zero crossing + linear interpolation, output time from the index in f64. |
| Band operations (T‑3…T‑5, T‑15…T‑17, T‑20) | M2 (`sa-dsp::spectral`): mask-based FIR (raised-cosine edges) + Kaiser, zero-phase overlap-save in f64, rayon over blocks; for real signals via the analytic signal. |
| Playback (T‑2) | `cpal` (Apache‑2.0); Linux needs `libasound2-dev`. |
| ACF/CCF correlations | Via FFT. Implemented in M3 (`sa-dsp::correlate`): block `f64` FFTs, memory bounded by the block size. |
| Symbol-rate detectors, Measurement of Freq, ADP | M3: `sa-dsp::detect` (T‑6 envelope, T‑7 derivative of instantaneous frequency), `sa-dsp::measure::line` (BH window, LS refinement, zoom with decimation for long recordings), `sa-analysis::measure::adp` (both detectors, harmonic consistency, refinement). Welch / max‑hold spectrum — `sa-dsp::spectrum`. |
| PLL, symbol timing synchronization, demodulators, CT, ADP, ISD | Own algorithms. This is the essence of the product; there are no third-party equivalents. |
| X^N, PhasePlane, ISD (M4) | `sa-dsp::involution` (z^N with normalization), `sa-dsp::interp` (cubic Farrow), `fir::rrc_taps`; `sa-analysis::involution` (N·Fc line, ±Br sidebands, n‑Ary), `sa-analysis::phaseplane` (front end: mixer + FFT-based RRC + integer decimation to 8–16 samples/symbol, in blocks of 2²⁰; AFC on the x^M line choosing the center of the M·Fc + k·Br comb (amplitudes + decision-free estimate + a priori ±5 % Br), fallback — x^M at the symbol rate; Gardner + PI loop; 2nd-order DD‑PLL; AGC (decision-directed for QAM); lock indicators relative to the constellation noise floor, MER without lock — min(DD, M2M4); ≈4.7 M sym/s), `sa-analysis::isd` (blind T/2 FSE: CMA / X^N / MMA for QAM with CMA warm-up, then DD‑LMS; batch gradient descent with backtracking; stores only the training segment, output is built in streaming fashion; best taps by MER). Save As writes the document metadata (`saOP` in WAV, `meta` in the RAW sidecar). |
| FSK/MFSK (M5) | `sa-dsp::discriminator` (phase detector: exact phase difference around the band center in `f64`, soft band edges of ¼ width, click hold and limiting; Gaussian LPF without overshoot), `sa-analysis::fsk`: `aof` (least-squares single-tone fit = periodogram maximum: zero-padded FFT + golden-section search, block quality; histogram → tones, grid step, recommended L), `histogram` (histogram of "steady" samples, peaks with adaptive smoothing, Count freqs — the smallest grid N on which the significant peaks fall, + least-squares refinement and RMS threshold), `demod` (symbol timing synchronization on the Br line of the absolute derivative: blocks of 64 symbols, Br offset estimate via FFT of block sums, phase smoothing based on measured noise; decision by nearest level / threshold; bit mapping, APCO-25, inversion check), `shape` (h and BT by fitting a frequency-pulse model with the same LPF), `vmw` (O(pixels) raster, period from slope and automatically from line shift), `bitview` (period by autocorrelation, sync word search). |
| OFDM (M6) | `sa-analysis::ofdm`: `ct` (Find CT: LU candidates — peaks of \|ACF\| of the analytic signal, then an exact estimate of each (LS, LU) pair by convolving CP products `z[n]·z*[n+LU]` over K symbols and a moving sum of width LG → triangle, Am normalized to power; when LS is expensive, LS values are taken from the periodogram lines of the product; stability on symbol steps / change of symbol count), `adp` (LS refinement over blocks of 20–30 symbols: fractional convolution at 1/8 sample, peak = middle of the maximum plateau, linear regression over blocks, 2–3 iterations; fractional LU and frequency offset from the slope and intercept of the phase of the cross-spectrum of the CP and its copy; for real recordings a second pass after the shift), `kcalc` (List of K, Magic K, Shift/Br/K calculator, Fd = LS·Br), `channels` (symbol FFT with a window inside the CP, virtual shift, pilots and service symbols by coherence with rotation search, sync to pilot, pilot-based auto-tracking, modulation heuristic, A/B/C model, matrix), `pseudo` (OFDM without CP: spectrum comb, envelope Br). The `sa-gen::ofdm` generator computes a continuous OFDM signal at any SR (presets §14). |
| Generator (M7, GEN-1/GEN-2) | `sa-gen::spec`: `GenSpec` — a single test-signal description for the File ▸ Generate signal… dialog and for `sa gen`. Every dialog control is a CLI flag (`to_cli_args` / `parse_args`); the command is shown in the dialog and recorded in the document operation (`op = generate`, WAV/RAW metadata). `generate` — with progress and cancellation; in the application it runs as an `sa-jobs` job. |
| Commands and hotkeys (M7, X-2) | `sa-app::commands`: a single `COMMANDS` table (command → label, menu, key shortcuts, availability condition `Needs`). It generates the File menu (incl. Open/Save Session ⌥⌘O/⌥⌘S) / Windows / Help, Undo ⌘Z / Redo ⇧⌘Z at the top of Tools, and the Tools ▸ Sonogram submenu (zoom, Play/Stop, Info, ALC) and Tools ▸ Lower toolbar (lower panel functions with SA numbers); the menu bar matches SA: File / Windows / Options / Tools / Help; global key handling (exact modifier match, ⌘ = Ctrl on Linux/Windows; does not fire while a text field has focus or a modal dialog is open; Space — also with an open popup), button tooltips with the shortcut, and the Help ▸ Keyboard Shortcuts window. SA's keys (Enter — Br, Space — stop demo, ←/→ — OFDM marker) remain in the windows. Lower panel functions are invoked via `SonogramView::run_command` with the same check as the button. |
| Export (M7, E-4) | Tables: `sa-analysis::export` (`Table`, CSV RFC 4180, header, dot as decimal separator, `f64` in the shortest exact form) — the same bytes in the application ("Export CSV…" buttons) and in `sa … --format csv`. Images: `Mdi` registers windows (id, title, content area); File ▸ Export image… / the window title menu take a snapshot of the main window and crop the content area; `sa-render::image` writes PNG or a single-page PDF without new dependencies (IDAT from the PNG as a `/FlateDecode` stream with `/Predictor 15`). Files are never written over source files (G-2), including `--csv`, `--matrix` and `--export-window`. CSV: RFC 4180 with LF, UTF-8 without BOM, ±∞ as `inf`/`-inf`. PNG/PDF encoding runs in a separate thread. |
| Sessions, Undo / history (M7, E-5, X-3) | `sa-session`: `.sasession` format (JSON, `version` field, no samples): sources (absolute path, how it was opened — WAV channels or RAW Use options, fingerprint: size, mtime, FNV-1a of the first and last MiB), graph nodes with a `Recipe` (open / op with the parent's selection and parameters at the time of the operation / generate / demo / unavailable), parameters, markers, window state (application JSON), Br/Sc; `replay` recomputes nodes in dependency order (cancellable, with progress), the same for `sa session info/replay`. In `sa-app`: `history` (Undo/Redo: Created / Closed / Edit with edit merging, closed nodes with sample copies within a budget), `app/session.rs` (snapshot, restore via a reopen job, missing-sources dialog). |
| Help and tours (X-1) | `sa-app::help`: `docs/USER_GUIDE.md` embedded via `include_str!`, a small custom Markdown renderer (headings, lists, tables, code, links) without new dependencies; table of contents, section search with highlighting, links between sections (GitHub-style anchors), Back. Context help: F1 / ? and "Help on this window" in the window title menu open the section for the window kind (`Topic`). `sa-app::tour`: tours are a list of data steps (`Step { anchor, task }`); the signal is generated by `sa-gen` when the tour starts (WAV in a per-process subfolder of the temp folder, deleted on exit); `app/tours.rs` checks the step's task against the program state every frame and performs "Do it for me" through the same paths as the buttons. Anchors: widgets register a rectangle by name (`icon:<Icon>`, `tool:<label>`, only while a tour is running), otherwise the window from the MDI registry. Screenshot mode: `--show help`, `--tour NAME --tour-step N`. |
