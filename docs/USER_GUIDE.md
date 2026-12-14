# Signals Analyzer user guide

This guide describes the desktop application `signals-analyzer`. The same operations are
available from the command line, see [CLI.md](CLI.md). The original program's help
remains the reference for the method; this guide covers how this re-implementation works and
where it differs.

Shortcuts are written for macOS. On Linux and Windows, ⌘ is Ctrl and ⌥ is Alt.

## Contents

1. [Basic rules](#basic-rules)
2. [Opening files](#opening-files)
3. [The sonogram window](#the-sonogram-window)
4. [Signal preparation](#signal-preparation)
5. [Measuring Br and the carrier](#measuring-br-and-the-carrier)
6. [PSK/QAM analysis](#pskqam-analysis)
7. [FSK/MFSK analysis](#fskmfsk-analysis)
8. [OFDM analysis](#ofdm-analysis)
9. [Signal generator](#signal-generator)
10. [Saving, sessions and undo](#saving-sessions-and-undo)
11. [Export](#export)
12. [Keyboard shortcuts](#keyboard-shortcuts)
13. [Help and tours](#help-and-tours)
14. [Screenshot mode](#screenshot-mode)
15. [Known limitations](#known-limitations)

## Basic rules

* **Source files are never modified.** They are opened read-only, and saving over a source
  file is refused (this also applies to CSV, image and screenshot outputs).
* **Every operation opens a new window.** The result is a new document titled with its
  provenance, for example `q.wav ▸ Filter 1500–2100 Hz`, so you can compare "before" and
  "after" side by side. **Tools ▸ History** shows the document graph; click a node to focus
  its window.
* **Long operations run in the background.** The status bar shows progress and a **Stop**
  button; the interface stays responsive.
* **Markers are the input.** The V markers (time) and H markers (frequency) of the active
  window are the input of every function. Buttons that need markers are disabled until you
  set them, and their tooltip says what is missing.
* **Measured parameters propagate.** Br, the carrier and n-Ary measured in one window are
  passed on to the derived documents and to PhasePlane, the demodulators and the OFDM module.

## Opening files

### The Open file explorer

**File ▸ Open file...** (⌘O) is SA's own explorer (SA 6.1.1.3 and later; there is no separate
"Open As Data"). It has:

* the folder tree and a file list with the detected type, and a fast search;
* the header information of the selected file ("express data": white for 16-bit mono PCM,
  yellow otherwise);
* a **quick preview** of the whole file: the envelope and a small sonogram with an automatic
  level, for the selected file and, with **Auto preview**, for the file under the pointer.

The preview runs in a cancellable job and reads at most 16 MiB in strided chunks, so
multi-gigabyte recordings preview at once. The last folder is remembered.

**Use options** reads the file as raw data:

* **Bits**: 8u / 8s / 16 / 16u / 24 / 32 / 32u / float 32 / float 64, with presets cf32,
  cs16, cs8, cu8;
* **byte order** A / B;
* **Channels**: `All - I/Q`, `I/Q - K` (pair K of multi-channel I/Q data) or `Ch - N`;
* **Data start** (bytes to skip), **Freq rate** (sample rate) and the **pre-scaler** (gain).

Every change updates the preview.

**Remove DC offset** (off by default, not remembered between runs) opens the record with its
DC offset removed: the exact mean of the whole record (of the segment, when only a segment is
opened) is subtracted (of I and Q separately for
I/Q). Only 0 Hz changes: there is no filter, no transient and no phase shift. The window
title ends with "(DC removed)", and the Info overlay and Signal info show the removed offset.
NaN / Inf samples are left out of the mean and kept as they are. The file itself is not
modified; Reopen and sessions read it the same way.

### WAV files

WAV files are read with the program's own RIFF parser: PCM 8/16/24/32-bit, float 32/64 and
WAVE_FORMAT_EXTENSIBLE. Stereo files load channel L, or both channels as I/Q.

### SigMF recordings

[SigMF](https://github.com/sigmf/SigMF) recordings open by their metadata, without any
question: choose (or drop, or give on the command line) the `.sigmf-meta`, the `.sigmf-data`
or a `.sigmf` archive.

* The sample rate, real / I/Q and the sample format come from `core:datatype` and
  `core:sample_rate`. Every SigMF datatype is read (`cf32_le`, `ci16_le`, `cu8`, `rf64_be`…);
  integers are scaled to ±1, unsigned types are offset binary. The data is memory-mapped and
  previewed in a fraction of a second whatever its size.
* The explorer's info box shows the SigMF version, datatype, sample rate, samples, centre
  frequency (`captures[0] core:frequency`), date / time, description, author and the number of
  annotations.
* **Signal info** (Tools ▸ Signal info, or hover the path in the status bar) lists the same,
  each capture of a multi-capture recording, the annotations (time span, band relative to the
  centre, label, comment) and, in the collapsed **Metadata** section, every extension key of
  the file (`tracker:doppler`, `vrt:rx_gain`…).
* **Annotations** (`core:label`, `core:comment`, `core:sample_start` / `core:sample_count`,
  `core:freq_lower_edge` / `core:freq_upper_edge`) are drawn on the plots, as dataset tools
  show them. On the **sonogram** each is an outlined, translucent rectangle (time span × frequency
  band) with its label at the top left; every distinct label has its own colour. Hover a rectangle
  for the label, comment, start / stop time, lower / upper edge (absolute RF and relative to the
  centre) and the width. On the **Spectrum** each annotation that overlaps the spectrum's time
  fragment (all of them for the whole signal) is a shaded band between its edges, with the label.
  The edges are absolute RF Hz; the plots use Hz from the centre, so the capture's
  `core:frequency` is subtracted (with several captures, the one that covers the annotation's
  start). A missing edge leaves the band open on that side, a missing `core:sample_count` runs to
  the end, a count past the end is clipped, edges the wrong way round are swapped. Annotations
  outside the visible range are not drawn; a band that reaches past the view is clipped and its
  outline is open on that side. **Options ▸ Show annotations** (on by default, remembered) hides
  them; `--no-annotations` hides them for one run. `sa info` prints each annotation's band, width
  and the mean power in the band against the neighbouring bands ("in-band +10.0 dB vs outside").

  *After operations:* a window made by **Copy** (the fragment's own time starts at 0; annotations
  outside it are gone), **Remove DC offset**, the band filters (Filter, Remove band, Remove
  rectangle), Limiter, LPF / HPF / RRC and **Resample** keeps them exactly (they are stored in
  seconds and Hz); **Shift spectrum** keeps them and moves them with the signal. Every other
  operation (Shift band down, Shift & resample, I/Q → Real, the inversions, detectors,
  correlations, Derivative, Correction of BR, ISD…) makes a window without annotations, since
  the axes no longer mean the same. An opened segment ("Open a segment") keeps the annotations
  that overlap it, with their times counted from the segment's start; a restored session reads
  them from the file again. In a real (`r…`) recording the edges are Hz from the capture's centre too
  (a centre of 0 uses them as given), drawn on the 0 … sample rate / 2 axis. A complex band moved past
  half the sample rate by a shift is clipped, not wrapped.
* A multi-channel recording (`core:num_channels` > 1) and an archive with several recordings
  show a **Channel** / **Recording** picker under the info box: the preview follows it and
  Ok opens that channel / recording by its metadata (centre frequency, annotations and the
  session entry are kept). Dropped files and command-line files open channel 1 of the first
  recording; the others are listed in Signal info (`sa ... --recording K --channel N` on the
  command line).
* **Use options** read the samples as plain data instead (prefilled from the metadata; I/Q
  channel K of a multi-channel recording is `I/Q - K`). They describe at most 16 interleaved
  values per frame, so a recording with more than 8 I/Q channels opens only through the
  picker.
* Invalid metadata (missing `core:datatype` / `core:sample_rate`, an unknown datatype, a data
  file whose size is not a whole number of samples) is reported with what is wrong; a
  `.sigmf-data` with broken metadata can still be read with Use options.

The sonogram's frequency axis stays baseband (relative to the centre); the RF centre
frequency is shown in the file info.

### Raw and SDR files

Files with a raw extension (`.cf32 .cs16 .cs8 .cu8 .raw .iq .bin .dat .pcm`, and a
`.sigmf-data` without its `.sigmf-meta`) that are dropped on the window or given on the command line open the explorer with **Use
options** switched on. Other files without a RIFF header are refused, with a hint to use
Use options (or `sa ... --raw` on the command line).

The options are prefilled from:

* a Save As sidecar (`<file>.json`), or
* the file name: `_48000SPS`, `2.4Msps`, `_10845000HZ`, `_14485kHz` and gqrx names. The last
  frequency token is taken as the centre frequency and shown in Info. A `kHz` / `MHz` token
  is never taken as the sample rate.

On the command line, `--raw cf32 --sr 48000` (and optionally `--data-start BYTES`,
`--prescale X`) opens a raw file without the explorer:

```sh
signals-analyzer rec_48000SPS.cf32               # explorer with Use options prefilled
signals-analyzer --raw cf32 --sr 48000 rec.bin   # opens directly
```

### Large files: open a segment

A file with more than **300 MB** of sample data (WAV, raw / SDR, SigMF) does not load whole.
The **Open a segment** dialog asks which part to read:

* **Start, s** and **Duration, s**, each with an `hh:mm:ss.mmm` read-out, and the end time.
* **Start / Previous / Next / End** move the segment by one duration. Next and End stop with
  the segment ending at the end of the file; Previous and Start stop at the beginning.
* The bar shows the whole file with the segment highlighted. Click or drag on it to move the
  segment.
* The default is the first segment of the largest duration whose samples take at most 600 MB
  of memory once decoded (4 bytes per real sample, 8 per I/Q sample; rounded down to whole
  seconds), so a `cu8` and a `cf32` recording get the same duration. The size line shows both
  the bytes read from the file and the memory (`file 148 MB, in memory 592 MB`). A longer
  segment is allowed, with a warning.
* **Load full file** reads the whole file instead of a segment (it opens as a plain window,
  as a small file would). Ticking it disables Start / Duration, the buttons and the bar. Next
  to the box is the memory the whole file needs once decoded; when that is more than 600 MB a
  warning says so in orange (`Needs 3.20 GB of memory; the program may become slow or run out
  of memory.`), and when it is more than 3/4 of the computer's physical memory (the samples
  are not all a window needs) the warning is red and stronger (the box stays usable). The box is off every time the dialog opens, so a huge
  file is never loaded whole by accident. Loading shows progress and can be stopped like any
  other open. (The physical memory is known on macOS and Linux; on Windows only the 600 MB
  warning is shown.)

Only the segment is read, straight from its position in the file; the rest of the file is never
read. For a smaller file, the **Segment…** button of the Open file explorer opens the same
dialog.

The window title shows the segment, e.g. `rec.cf32 [00:10:00.000 + 00:05:00.000]`. The time
axes start at 0 at the segment's start; Info shows where the segment is in the file
(**Segment**, **Segment offset**). Sessions, Undo of a close and History ▸ Reopen read the same
segment again. The session's fingerprint of the source also covers the segment: it hashes
the decoded samples of the segment's first and last 2^17 (131072) samples and its length, so a
change in the middle of a long segment is not noticed (as with the first / last MiB of the
file). An older version of the program ignores the segment and replays the whole file.
A file loaded with **Load full file** is saved without a segment, so sessions, Undo of a close
and History ▸ Reopen read the whole file again, whatever its size, without asking for a
segment (the dialog only appears when you open a file).

On the command line, `sa info`, `sa sonogram` and `sa op` take `--start SECONDS` and
`--duration SECONDS` (default: to the end of the file, but at most 600 MB of decoded samples, with a note).
Without `--start` and `--duration` the CLI reads the whole file, whatever its size:

```sh
sa info rec.sigmf-meta --start 600 --duration 300      # statistics of the segment
sa sonogram rec.cf32 --raw-sr 2.4e6 --start 60 --duration 10 -o seg.png
```

## The sonogram window

### Upper toolbar

`SizeFFT · Shear · Image · WinF · Fl · Fu · ALC · HRes · Info · Waveform`

| Control | Meaning |
|---|---|
| **SizeFFT** | FFT size (default 1024) |
| **Shear** | Step between FFT blocks; quick choices Size, Size/2, Size/4, Size/8 |
| **Image** | Dynamic range shown below **Top**; this combo also holds the automatic level and the Top value |
| **WinF** | Window. First SA's six, in SA's order: Kaiser 8, Kaiser 6, Kaiser 4, Hamming, Triangular, None (rectangular); then ours: Hann, Blackman, Blackman-Harris, Flat-top. With a Kaiser selected, **Kaiser b** sets any β (the combo then shows "Kaiser, b=…"). Symmetric (positions i/(N−1)) as in SA |
| **Fl / Fu** | Lower / upper frequency of the view (highlighted when not the full band) |
| **ALC** | Automatic level control |
| **HRes** | High-resolution sonogram (SA 6.1.2.0), SA's method: an unsharp mask along frequency (kernel `L·x − neighbours`, `L = (round(pixels per bin) + 1)·18` pixels) on every displayed column — narrower traces, a darker, flatter floor. Each column is rescaled to its strongest signal, so do not measure levels with HRes on. Off by default. CLI: `sa sonogram --hres` |
| **Info** | The Info overlay (⌘I); off by default (Options ▸ Info by default) |
| **Waveform** | The Waveform strip under the sonogram (off by default; see [Waveform strip](#waveform-strip)) |

Image, Top, ALC and the palette only change the shader. SizeFFT, Shear and WinF recompute the
sonogram tiles in the background while the old image stays visible.

The sonogram is max-pooled in time and in frequency to the screen resolution, so short bursts
and narrow lines stay visible even at SizeFFT 65536; zooming in shows the full resolution.
Areas without data (before the start or after the end of the file) are black, as in SA.

**Levels (SA's scale).** The sonogram shows SA's level `20·log10(|X|/N + 1)` of the FFT of
16-bit samples: 0 dB is digital silence, the 16-bit range is ≈ 96 dB (a full-scale tone reads
≈ 77 dB with Kaiser 8, 84 dB without a window). The cursor readout uses the same dB.

**Colour control.** A narrow strip at the right of every sonogram: a dB axis, the histogram
of the visible levels, and two lines — Bottom (blue, first palette colour) and Top (orange,
last colour), linear in dB between. Drag a line to move it, between them to move both,
elsewhere to scroll the axis; the wheel zooms the axis. **Auto** (or a double-click) sets
automatic levels; right-click chooses the palette (SA, Gray, Viridis, Inferno, Green) and the
smooth (bicubic) drawing of stretched images. With ALC Top is the column peak (0 dB) and only
the range changes.

**Automatic level.** By default the display level is automatic: Top = the 99.5th percentile
of the visible sonogram + 5 dB, at least median + 35 dB, and the range (Image) such that the
noise floor sits 6 dB above Bottom (30–120 dB); after choosing an Image value only Top is
automatic (kept below median + Image − 6 dB). It is recomputed when the view, SizeFFT, Shear,
WinF or Image change (not on every frame). The bottom of the palette is Top − Image.

**Time scale.** As in SA every FFT column is one pixel (one point): on open and after each
Shear / SizeFFT change the window shows `width × Shear` samples from its left edge. A larger
Shear fits more signal into the window; a smaller one makes the signal wider than the window
and the scroll bar under it moves through the file. A signal shorter than the window is drawn
from the left edge. Pinch or ⌘ + wheel still zooms time freely.

**Interpolation.** Where the image is stretched (few bins or columns on many pixels) it is
drawn with bicubic interpolation instead of blocks (display only, no level outside its
neighbours); where it is compressed every pixel keeps the maximum, so narrow lines never
disappear. For a Filter result the statistics come only from the
kept band (otherwise the stop band would be the median and the pass band would saturate).
Typing a Top value switches the automatic level off (`--top DB` on the command line).
`sa sonogram` uses the same automatic level unless `--top` is given.

### Waveform strip

The **Waveform** check box (right of HRes, before Info; also View ▸ Waveform strip) shows the signal's
samples in a strip under the sonogram's time scale:

* **Same time axis.** The strip shows exactly the sonogram's time span and moves with it: the
  scroll bar, the zoom buttons, the wheel (scroll pans, pinch or ⌘ + wheel zooms around the
  pointer — in the strip too) and the full view.
* **Shared V markers.** Left-drag in the strip sets new V markers, also when it starts on a
  marker line (the strip has no triangles: move a single marker by its ▼ triangle in the
  sonogram); the sonogram shows the same markers (and the strip the sonogram's). Each drag is
  one Undo step. A double-click in the strip turns the window's markers off and back on, as in
  the sonogram. Middle-drag pans; scrolling keeps the markers on screen as in the sonogram.
  Right-click a marker to fix / free it (red).
* **Drawing.** The real samples: min/max-decimated per pixel column when zoomed out (spikes
  stay visible), the samples joined by lines when zoomed in, and past 4 points per sample the
  band-limited reconstruction (see below). A real signal is drawn around zero. An I/Q signal
  is drawn by default as its envelope **|I+jQ|** from the zero line at the bottom; right-click
  the strip for **I and Q** (blue and orange).
* **Height.** Drag the strip's top edge (40–400 points, default 100).
* The read-out in the sonogram's lower-left corner shows the time, the sample number and its
  value under the pointer.

Sessions remember the check box, the height and the I/Q choice of every window.

**Sinc interpolation in time plots (U-9).** The WF window, the Waveform strip, the FSK
demodulator's trace and the OFDM review plot draw the signal between its samples by the
Whittaker–Shannon reconstruction once one sample is 4 points wide or more: a Kaiser-windowed
sinc of ±32 samples; the line passes through every sample (a tone below 0.4 × the sample rate is drawn to
better than 0.1 % of its amplitude). For |I+jQ| I and Q are interpolated first. At the
start and end the record is mirrored, so the line does not ring towards zero there. This is only a display: the
measurements and the data are unchanged.

### Info overlay

The semi-transparent block in the upper-right corner shows:

* **Fu, Fc, Fl, dF**: the H markers (upper, centre, lower, width);
* **t1, t2, dT, S**: the V markers (`dT` as `MM:SS.mmm.uuu`);
* **Br**: the last Measurement of Freq / ADP / any Br measurement in a working window
  (33.33 by default, as in SA; a measured Br with up to three decimals);
* **Sc**: the last Measurement of Freq in the Harmonics window (the window's Fc until
  measured);
* **DC**: only for a record whose DC offset was removed (Remove DC offset, or Open file with
  Remove DC offset): the removed offset in the units of the samples (full scale = 1 for a
  recording, Hz for a frequency trace such as the phase detector's output), e.g.
  `DC = -0.0123`, or `DC = I -0.01, Q +0.02` for I/Q.

Frequencies and rates are shown with at least two decimals (Fu, Fc, Fl, dF, Sc: `1771.50`),
quantities that are usually below 100 Hz with three (S; Br up to three: `33.33`, `1199.901`). The same rule holds
for the other frequency read-outs of the GUI (cursor read-outs, Spectrum peak list,
Count freqs, AOF, PhasePlane, FSK / MFSK dem, OFDM); values that are measured more precisely
(Measurement of Freq, ADP, Hz/bin, ENBW, OFDM Br / Fd) keep their decimals. The `sa` command
line keeps its own formats.

Br and Sc are session-wide, as in SA: modules take them as defaults when they open, and
**Windows ▸ CloseAllWindows** resets them. The overlay is off by default: tick **Info** in a
window (sonogram, Harmonics, WF) to show it. **Options ▸ Info by default** On turns it on in
every sonogram window and in new Harmonics and WF windows (ACF, CCF and phase-detector results
included); the choice is remembered between runs. Opening a session restores each window's
own Info state and does not change Options ▸ Info by default.

### Mouse and trackpad

| Action | Effect |
|---|---|
| Drag a marker's triangle: ▼ at the top of the plot (V), ▶ at its left edge (H) | Move only that marker (resize cursor on the triangle). As in SA a marker is **not** grabbed by its line inside the plot: a press on a line works like a press on the empty plot (the cursor stays a crosshair) |
| Left-drag in an empty area | The dragged time × frequency rectangle sets the V and the H markers in one motion. An axis moved 3 points or less keeps its markers: a flat drag sets only V, a thin vertical one only H, a click nothing; small and narrow rectangles set both |
| Shift + left-drag or right-drag in the sonogram; left-drag on the frequency axis | New H markers (frequency); the V markers stay |
| ⌘/Ctrl + left-drag | The same V × H rectangle |
| Left-drag on the time scale (axis) | Between the two V markers: moves both (they stay inside the signal); on a V marker: moves only that one; elsewhere: new V markers |
| Left-drag on the frequency scale | The same for the H markers |
| Left-drag in the top band of the plot (the ▼ triangles of the V markers), in its left band (the ▶ triangles of the H markers) or its right band (10 points each) | On a triangle moves that marker, between that axis's two markers moves both. Anywhere else in a band the press is a plain press in the plot (rectangle / new markers), so a selection can start at the very edge of the plot (e.g. at t = 0) |
| Right click on a V marker (its line, its ▼ triangle or its place on the time scale) | Fixes the marker (red line and triangle; one per window; no popup). A fixed marker keeps its time while you scroll and never moves by a drag (also with Shift or ⌘): a drag on its triangle, between the triangles or on the time scale moves the other marker; a rectangle drag still sets the H markers (its V side starts at the fixed marker) and a vertical drag sets only the H markers. Right-click it again to free it. Scrolled off screen it is shown as a red mark at the window edge: right-click the mark to free it, and it returns to the place on the screen where it was fixed |
| Double-click in the plot | **This window's** markers off; a second double-click in the same window shows them again. The same in every window with markers: sonogram and Harmonics (V/H), WF (V markers; the H markers stay), Spectrum (Fl/Fu). Other windows keep theirs. A clear is one Undo step (⌘Z) for the V/H markers. The WF and the sonogram of one document share the markers (a clear in one is seen in the other), but each remembers what it hid and brings it back on its own double-click |
| Double-click on a scale (time or frequency axis) | Full view (as the ✕ button) |
| Wheel, two-finger scroll (vertical or horizontal) | Pan time |
| ⌘/Ctrl + wheel, pinch | Zoom time around the pointer |
| ⌥/Alt + wheel or pinch | Zoom frequency around the pointer |
| Middle-drag | Pan time |
| Right click elsewhere (no drag) | Popup menu: Save as ▸, Wave Form module, Measurement of Freq, Auto define params, Correction of BR |
| Scroll bar under the sonogram | Drag or click to move through the file |

The same scheme is shown in **Help ▸ Markers and mouse**.

**Markers stay on screen when scrolling** (as in SA; **Options ▸ Markers stay on screen when
scrolling**, on by default and remembered). When you scroll the time axis — scroll bar, wheel
or two-finger scroll, middle-drag, in the sonogram or its Waveform strip — the V markers keep
their place on the screen and the signal slides under them: t1 and t2 change, dT stays. So you
can browse the record and compare burst widths at a glance. At the ends of the record the pair
stops (dT kept). Zooming never moves the markers. A **fixed** (red) marker keeps its time while
the other one rides with the screen, so dT grows as you scroll: mark the edge of one pulse, fix
it, scroll to the next pulse and drag the other marker there for a long, accurate dT. Marker
moves caused by scrolling are not Undo steps. The sonogram and its WF window share the markers:
scrolling one window moves them once, and a marker fixed in the WF window also keeps its time
when the sonogram scrolls (and the other way round). With the option off the markers keep their times and
ride with the signal. (The sonogram's H markers do not move: its frequency axis has no
scrolling.) The **Spectrum** window does the same with its **Fl / Fu** markers: scrolling the
frequency axis (wheel or two-finger scroll, middle-drag) moves both by the scrolled Δf, so they
keep their place on the screen and dF; at the ends of the spectrum the pair stops (dF kept);
zooming, ✕ and a double-click on the scale (full view), Zoom to H and Zoom to markers do not
move them. The Spectrum's Fl / Fu belong to that window only (not to the document, not in
Undo), so no other window moves with them. They do follow the sonogram's **H markers** one way
(U-17): a Spectrum window opens with Fl / Fu on the H markers, and whenever the H markers change
(drag, new selection, Undo / Redo) Fl / Fu jump to them; H markers turned off leave Fl / Fu
where they are, and a pair hidden by a double-click stays hidden with the new values. A new
pair wholly outside the visible range scrolls the spectrum to it. **Zoom to H** and the **peak
list** use the latest H markers too: once the H markers stop moving, the peaks are picked again
from the computed spectrum (no new FFT); the "H" hint above the list shows the band.

**Every plot works the same way** (sonogram, Harmonics, WF, Spectrum, AOF, FSK demodulator,
OFDM triangle and review):

* scroll (wheel or two fingers, vertical or horizontal) pans along X; pinch or ⌘/Ctrl + wheel
  zooms X around the pointer; ⌥/Alt + wheel zooms Y where the plot has a Y zoom (sonogram:
  frequency, WF: vertical scale, AOF: frequency);
* panning stays inside the signal. Only the sonogram can show a little black area past the
  ends of the record, as in SA;
* a double-click on a scale gives the full view, a double-click in the plot hides that
  window's markers (again: shows them);
* the red ✕ button (**Zoom: full reset**) next to the zoom buttons gives the full view.
* Exceptions: VMW keeps its X axis (one period per row), so any scroll moves through the
  file; the FSK level display zooms by octaves of bits per pixel (halving or doubling).

**Windows made by an operation** open with the time span of the window they came from when
the result has the same duration (a resampled result: the same seconds); the frequency zoom is
kept only when the operation does not move frequencies (filters, Copy, Resample, limiter,
derivative) and the band still fits. A source showing its whole record gives a result showing
its whole record. Lag results (ACF / CCF), Redo, Reopen and sessions open with their own view.

They also open with the **sonogram settings** of the window they came from: SizeFFT, Shear,
WinF (and Kaiser β), Image / Top / ALC, the automatic level, the palette, HRes and smooth
drawing — also the Harmonics (X^N) window. SizeFFT and Shear are taken over in samples, as
in the source: Size/k stays Size/k and SizeFFT 1024 stays 1024. A burst looked at with Shear
Size/16 and copied with the V markers shows at the same stretch in the new window (SA's time
scale with the inherited Shear when the duration differs); a result with a different sample
rate (X^N, Resample, I/Q → Real) therefore shows the signal stretched by that rate ratio. A
short result gets a smaller SizeFFT that fits it (at most a quarter of its length, at least
64), so a short burst still has several columns; Shear stays Size/k when that still holds,
otherwise it shows as a number of samples. A fixed Top is kept only by operations that keep the levels (Copy, filters, band
keep / remove, shifts, Resample, I/Q → Real, Shift & resample, Correction of BR); X^N, detectors, the
derivative and the limiter open with the automatic level. Results made from the WF window,
PhasePlane, OFDM or a demodulator take the settings of the document's sonogram window. Info,
the Waveform strip and the band Edge follow their own defaults. Redo, Reopen and sessions
bring back each window's own saved settings; ACF / CCF results keep their own.

Scroll-bar handles are light green with an outline and grip marks (at least 18 points long);
window frames are 4 points wide in the colour of their file.

The mouse cursor follows one rule in every plot window: a crosshair where a click or drag
sets markers (also over a marker line inside the plot), a resize cursor on a marker's
triangle or near it on a scale, a grab hand between two markers on a scale, a hand on clickable items (OFDM channels and
matrix cells, PhasePlane carrier peaks), a "not allowed" sign on a locked (red) marker.

### Lower toolbar

The lower toolbar has SA's functions in SA's order. The tooltip of each button reads
"N. name", and a disabled button says what it needs.

| # | Button | # | Button |
|---|---|---|---|
| 1 | Zoom to the H band (and V interval) | 14 | Ph: PhasePlane |
| 2 | Zoom: step back | 15 | ACF |
| 3 | Zoom: full reset | 16 | AOF |
| 4 | Process indicator | – | CCF, OFDM |
| 5 | Stop (cancels the running jobs and the sonogram) | 17 | Phase detector (FreqDet) |
| 6 | ▶ Play V | 18 | Hard limiter |
| 7 | ■ Stop playback | 19 | I/Q → Real |
| 8 | Filter (keep the H band) | 20 | Shift band down (direct translation) |
| 9 | Remove V × H rectangle | 21 | Shift band down with inversion |
| 10 | Remove H band | – | In-band inversion |
| – | Double half-wave detector | 22 | Copy V fragment |
| 11 | Quadrature amplitude detector (AmpDet) | 23 | R: Resample |
| 12 | Modified amplitude detector (ModAmpDet, MFSK clock) | 24 | Value field: the new SR for 23, Δf for 25 (fractional; wide enough for `-nnnnnnnnnn.nn` and for the list values, up to 16 characters) |
| – | dT (derivative) | 25 | S: Shift spectrum |
| – | Spectrum of the V fragment (not in SA) | – | After 25: Shift & resample to H band (step + R), Remove DC offset ("DC" struck through, ⇧⌘D) |
| 13 | xⁿ: Harmonics | | |

The **Spectrum** button (a spectrum trace between two red V ticks, left of 13) is not an SA
function: it opens the Spectrum window of the fragment between the V markers, the same as
Tools ▸ Spectrum.

The functions that SA's panel does not have are in the **Tools** menu: Spectrum, X^N: suggest
n-Ary, Edge, Waveform strip, Palette, Signal info, History, Open bit stream..., and the
submenus **Tools ▸ Sonogram** and **Tools ▸ Lower toolbar** (every toolbar function with its
SA number and shortcut).

### Windows

Every result opens in a new window inside the main window, as in SA's cascading window
system. A window's title bar has, from left to right: the **collapse** triangle (minimize to
the title bar), the title, **Pop out**, **Maximize / Restore** and **Close**;
double-clicking the title toggles Maximize. A maximized window fills the main window and
follows its size. Right-click the title bar for Help on this window, Export image..., Pop
out / Dock and Close. Several PhasePlane windows can be open at the same time.

**Options ▸ New windows** chooses how a new window opens: **Maximized** (the default; Restore
gives its cascaded place) or **Cascaded** (normal size, cascaded over the others as in SA).
The choice is remembered between runs.

**Options ▸ Show scales** (on by default) shows the time / lag and amplitude scales of the
WaveForm, ACF and CCF windows (see [WaveForm window](#waveform-window)); off, these plots have
no scales, as before. The sonogram, Harmonics and the egui plot windows (Spectrum, AOF, FSK,
OFDM) always have theirs. Remembered between runs.

**Options ▸ Show annotations** (on by default, remembered) draws the annotations of a SigMF
file on the sonogram and the Spectrum windows (see SigMF recordings).

**Options ▸ Theme** switches the look of every window at once: **System** (the default,
follows the light / dark setting of the operating system), **Light** or **Dark**. **Options ▸
Bright icons** gives the toolbar buttons of every window a brighter face and brighter,
slightly bolder drawings, in both themes (off by default). Both are remembered between runs.
Started with `--theme light|dark`, the program uses that theme for this run only; the
remembered choice does not change unless you pick one in the menu.

The **Windows** menu arranges the windows of the main window:

| Item | What it does |
|---|---|
| Cascade | Overlapping windows, each title bar visible, the topmost stays on top |
| Tile | A grid (with many windows, cells stay at least the windows' minimum size and the rest are stacked on them) |
| Tile horizontally | Wide windows one above the other (up to 3 per column) |
| Tile vertically | Tall windows side by side (up to 3 per row) |
| Arrange icons | Lines the minimized (collapsed) windows up along the bottom |
| Minimize all / Restore all | Collapses every window to its title bar (lined up along the bottom) / brings minimized and maximized windows back to their normal size and place |
| Pop out / Dock window | Docks the floating window you used last, else floats the topmost window |
| Dock all floating windows | Puts every floating window back into the main window |
| CloseAllWindows | SA's full reset: closes every window and resets Br and Sc |

Below the commands the menu lists the open windows (with the colour of their file); click
one to bring it to the front.

**Floating windows.** The Pop out button moves a window into its own window, which you can put
on another monitor, resize, maximize with the operating system's controls, and so on. It works
exactly like inside the main window (sonogram, markers, menus, shortcuts). Its **Dock** button
puts it back into the main window at its previous place. Closing the floating window closes
the window (a closed signal window comes back with Undo or History ▸ Reopen). Export image...
docks the window first; Maximize / Restore active window maximizes its own window. While a
dialog of the main window is open, floating windows are disabled. Sessions remember which
windows float and where (a position on a monitor that is no longer attached is brought back
near the main window's monitor). Where the system
offers no separate windows, and in screenshot mode, floating windows are shown docked.

**Colours per file.** Every opened file gets its own colour (a colour-blind-friendly palette
of 7): the frame and title bar of its window and of every window made from it (operations,
WF, Spectrum, Harmonics, PhasePlane, AOF, FSK dem, bit viewers, OFDM) are drawn in it, and the
History panel shows it next to each entry. A file keeps its colour while the session lasts
(also through Undo and Save / Open Session); a new file gets the colour used least by the
other open files. **Options ▸ Colour windows by file** turns the colours off.

## Signal preparation

Every operation runs in the background and opens its result in a new window; the source
window is never changed. The lower toolbar shows short labels; the table uses the full names.

| Operation | Toolbar | What it does | Needs |
|---|---|---|---|
| Filter | 8 | Keep the H band: steep zero-phase FIR, edges outside the band, ≥ 90 dB stop band | H |
| Remove band | 10 | Cut the H band (same filter) | H |
| Remove rectangle | 9 | Cut the H band between the V markers only (5 ms crossfades) | V + H |
| Shift band down | 20 | Move the H band to just above 0 Hz (guard: 5 % of the bandwidth) | H |
| Shift band down (inv.) | 21 | The same with spectrum inversion | H |
| Invert spectrum | in-band inversion | Mirror inside the H band, or the whole spectrum without H markers | – |
| I/Q → Real | 19 | Complex at SR → real at 2·SR, f → f + SR/2 | I/Q |
| Limiter | 18 | Ideal (hard) limiter | – |
| Derivative | dT | Sample-to-sample derivative | – |
| Copy fragment | 22 | The V fragment, sample-exact | V |
| Resample | 23 + value | Fractional target SR (e.g. 8061.58); polyphase windowed sinc, ≥ 90 dB | – |
| Shift spectrum | 25 + value | Shift by a fractional Δf (real signals via the analytic signal) | – |
| Shift & resample to H band | step + R icon (⇧⌘R) | The H band fills the whole axis of the result, lower marker at the bottom edge: real → 0…Δf at SR = 2·Δf, I/Q → −Δf/2…Δf/2 at SR = Δf (SR rounded up to whole Hz) | H |
| Remove DC offset | "DC" icon at the end of the lower toolbar, or Tools ▸ Lower toolbar (⇧⌘D) | Subtract the exact mean of the whole record (I and Q separately); only 0 Hz changes, no filter, no transient. Info shows the removed offset | – |
| Play | 6 / 7 | Play the V fragment or the whole file on the default audio device; any other action stops it | – |

**Edge** (Tools ▸ Edge) sets the transition width of the band operations. The default, *auto*,
is 2 × the sonogram bin width (`2·SR/SizeFFT`); the tooltip shows the resulting filter length.

Results larger than 2³¹ samples or half of the physical memory are refused with a message.

## Measuring Br and the carrier

| Function | Where | Result |
|---|---|---|
| Envelope (quadrature amplitude detector) | 11 | \|z\| of the analytic signal of the H band (the whole band without H), V fragment or whole record, mean removed. Its spectrum shows a line at Br for PSK/QAM |
| MFSK clock (modified amplitude detector) | 12 | \|d/dt\| of the smoothed instantaneous frequency: a line at Br also for constant-envelope FSK/MFSK/GMSK |
| ACF | 15 | Normalized autocorrelation of the V fragment: lag (ms) with a peak list (refined lag, 1/lag); **Peak** sets the V markers on the nearest peaks |
| CCF | CCF | Normalized cross-correlation of the V fragment with the whole record, drawn over the signal in the WaveForm window with the fragment in yellow |
| Spectrum | Tools ▸ Spectrum, or the Spectrum button of the lower toolbar | Averaged spectrum of the V fragment (whole signal without V markers): SizeFFT up to 2²⁰, zero-padding, WinF, overlap, mean or max-hold, dB or linear; Fl/Fu markers and a peak list. Fl/Fu start on the source's H markers and follow every change of them (U-17; one way: moving Fl/Fu does not move H, H off keeps Fl/Fu; I/Q: the same frequencies, negative ones included); Zoom to H and the peak list use the latest H markers; Fl/Fu stay on screen when you scroll, as the V markers. Right-click → Measurement of Freq of the Fl–Fu range |
| Auto define params (ADP) | popup menu | Br from both clock detectors (harmonic consistency), refined; confidence and candidates; **Set as Br** |
| Measurement of Freq | popup menu | The strongest line in V × H, better than 0.01 Hz on clean tones, with SNR and accuracy; **Set as Br / Set as Carrier / Copy** |
| Correction of BR | popup menu | Resample so that the document's Br becomes the nominal one (SR unchanged, all frequencies × nominal/measured) |

Every window has a **Params bar** with the current **Br** and **Carrier** and their source
(measured, ADP or manual). Typing a value makes it manual. Derived windows inherit the
parameters, and the History panel shows them.

### WaveForm window

Open it with the popup menu → **Wave Form module**. It is a min/max-decimated time plot (I, Q
and |z| for I/Q signals) with:

* left-drag to set the V markers (shared with the sonogram), with the F/G/D/E readout; a
  marker is moved by its ▼ triangle in the top band (a drag on its line below starts a new
  pair), and a drag between the triangles moves both markers;
* right-click a marker to fix it (red): it keeps its time while you scroll (Markers stay on
  screen when scrolling, see the sonogram's mouse section) and a left drag moves the other one;
  right-click again to free it (off screen: right-click its red mark at the edge);
* Zoom to V, Full, Auto Y or Scale / Offset, Full screen; the red ✕ shows the whole signal
  (vertical scale 1);
* the wheel as in every plot: scroll pans, pinch or ⌘ + wheel zooms at the pointer,
  ⌥ + wheel changes the vertical scale; a double-click hides this window's V markers (again: shows them);
* the filter of the top toolbar, `LPF [value] <== RRC [α] [slider]` as in SA 6.2.1.4: the
  arrow button is the **filter switch**, it points at the active filter (`<==` = LPF,
  `==>` = RRC), toggles it, and the other side is greyed; a click on the `LPF` or `RRC`
  caption selects that filter (nothing changes when it is already active). **LPF**: the value is the cut-off (with cycles in its list). **RRC**: the value is the
  symbol rate Br (both copied from the global Br when the window opens) and α (0.05…1,
  default 0.5) is set with the field or the slider. **▶LPF** / **▶RRC** in the lower toolbar
  runs the active filter into a new window; the RRC is a zero-phase root-raised-cosine
  matched filter (−3 dB at Br/2, nothing above (1 + α)·Br/2, DC gain 1): the signal is not
  shifted in time, the markers stay on the same symbols, and a phase-detector output keeps
  its Hz scale. The RRC is 16 symbols long, 4/α symbols for α below 0.2 (a small α has long
  tails: the filter is slower and its transients at the ends of the record longer). It needs
  at most 4096 samples per symbol: a lower Br is refused ("Br too low for this sample rate:
  resample (decimate) first"). The filter type, α and both values are kept in sessions;
* the **back** icon (↩) next to ▶LPF / ▶RRC: *Back to the signal before the filter* — raises
  the window of the signal before the WF processing (LPF / RRC / HPF / Copy made here; every
  filter opened a new window, nothing is undone); **HPF** / DC block (popup ▸ More);
* Copy fragment, ACF, CCF, a quick **Freq** of the V fragment (zero crossings), Measurement
  of Freq, Spectrum, Save As.

Results of the WF functions open as WF windows; **Sonogram** switches the view.

**Peak** (ACF window, or a CCF drawn over the signal). It is not easy to put a marker exactly
on a correlation peak, so **Peak** in the lower toolbar moves each V marker to the nearest
peak of the ACF (of the CCF curve when a CCF is shown): the highest local maximum within
±12 pixels of the marker (at least ±3 samples when zoomed far in). A fixed (red) marker and,
in the ACF, a marker at lag 0 stay where they are. Holding **Shift** while releasing a
marker you drag does the same for that marker. The marker sits on the peak's sample, but the
peak's lag is refined between samples with a parabola through the three samples around it;
Info (`lag1`, `lag2`, `dlag` with 4 or more decimals, `S` = 1/dlag), the lower read-out
right after Peak and the **ACF peaks** list (lag and 1/lag) show the refined value
(e.g. `106.6669 ms`), and VMW opened from this window takes the refined Δt as its line time
T (`As time` too). Moving the marker by hand drops its refinement.

**Scales.** Under the plot is the time scale (labelled as the sonogram's: `2.5 s`; once a tick
reaches a minute the whole scale reads m:ss, `0:55`, `1:00`, `1:02.5`),
left of it the amplitude scale in the signal's units, in Hz after the phase detector. Both
follow scrolling and zooming, the vertical scale (▲▼ / ▼▲, ⌥ + wheel) and the right scroll
bar's offset; a value on a scale is the value the cursor read-out shows at that place. In the
**ACF** window (lag mode) the lower scale is the lag in ms (s from 10 s on) and the left one the
correlation value. A **CCF** drawn over the signal keeps its own ±1 range (I/Q: 0…1): its
correlation values are labelled inside the plot at the right edge in the CCF colour, the left
scale stays the signal's, and the cursor read-out adds `CCF` with the curve scale's value at the
pointer. The time scale works the V markers like the band of the ▼ triangles:
a drag on a marker moves it, between the markers moves both, elsewhere sets a new pair (a red,
fixed marker stays and the other one moves); a right click on a marker fixes / frees it. A
double-click on either scale shows the full view; the wheel over a scale works as over the
plot. **Options ▸ Show scales** (on by default, remembered between runs) hides the scales in
every WF, ACF and CCF window at once; the plot then fills their space as before.

## PSK/QAM analysis

### Harmonics (X^N)

Toolbar 13 (⇧⌘X), needs V × H. The window shows the spectrum of the selection raised to the
power N (normalized as `z^N/|z|^(N−1)` by default) with a marker at N·Fc:

* ◀ / ▶ change N; the Carrier field has ±1 / ±0.1 / ±0.01 Hz steps; click in the plot to
  move the marker;
* **Measurement of Freq** of the line (the result is divided by N), **Set as Carrier**,
  **Set n-Ary**, **PhasePlane**.

The (q) window is a sonogram with the usual time scale under it and the frequency scale left
of it (always shown; Options ▸ Show scales does not hide them). It is complex and its axis
is relative to the Carrier field: a component at f of the signal appears at N·(f − Carrier),
so 0 Hz is the Carrier field and every offset is N times larger (as in SA). The Info overlay shows each marker also as the original frequency
(`100.00 → 1800.00` = Carrier + f/N), the cursor read-out adds it as well, and Measurement of Freq
gives the real carrier. Any N (odd too) can be set with ◀ / ▶.

The automatic search (Tools ▸ X^N: suggest n-Ary) tries N = 2, 3, 4, 6, 8, 12, 16 and suggests the smallest N with a clear line (a weak
line at N = 4 hints at QAM). The sidelines N·Fc ± Br give Br. A pair of lines without a
centre line at X² is reported as MSK/GMSK-like (carrier = the centre, Br = the spacing). For
PSK-16 the comb of lines is almost flat; the carrier line is chosen with the spectral centroid
of the signal.

The search does not take every clear line (H-4). Strong tones of the plain spectrum (a CW
tone, a pilot) are subtracted before the signal is raised to the power N, and a clear line is
rejected when:

1. it lies at k·Br (also folded at the sample rate, sr ± k·Br with k ≤ 8): a clock line, e.g. the X²
   line at Br of an 8-PSK. A carrier at a multiple of Br/N puts the carrier line there too
   (PSK-8 at 1800 Hz, 2400 Bd: X⁸ line 14400 Hz = 6·Br), so the line is kept when it holds
   a large share of the power of z^N, or when the envelope |z|² has no line there, X^{2N}
   has a line at the same carrier and the carrier is at the centre of the clock feature
   (within 0.2·Br/N; 0.4·Br/N with a clear X^{2N} line). The X^{2N} line counts only if it
   is not a clock line itself (2k·Br in X^{2N} is the same clock evidence as k·Br in X^N):
   at a clock multiple it needs a large share or 2 dB over its ±Br neighbours. Without a
   line in X^{2N} the line must be a local maximum of its comb (2 dB over both ±Br
   neighbours). A line of X⁴, X⁸, … that lies beyond N/2 times the reach of the envelope
   |z|² (the width of the selected band; below 2·Br for an RRC pulse, whose envelope has
   no harmonic at 2·Br) cannot be a clock line and is kept, at most medium, when its
   carrier is the comb line nearest the clock-feature centre (QPSK at 1800 Hz, 1200 Bd
   through multipath: X⁴ 7200 Hz = 6·Br). A line folded at the sample
   rate counts as a clock line only when the record is aliased (the envelope shows the
   folded pattern of rect pulses at a few samples per symbol, a line of 13 dB); at 8000 Hz, 1200 Bd every
   multiple of 400 Hz is a folded multiple, so RRC PSK-8 there is not affected. The clock
   line at Br itself is never taken, unless it holds a large share of the power of z^N
   (BPSK with Fc = Br/2). A line of a higher order Br/N from a carrier rejected as a clock
   line is the next line of the same comb and is rejected too. Br is the one given
   (session Br, `--br`), else the order's sidelines or one found at a lower order;
2. its carrier f/N is a tone of the plain spectrum, unless the line is at the centre with
   symmetric ±Br sidelines or survived the tone's removal with a clear line in X^{2N} (a
   residual carrier);
3. its carrier is outside the occupied band centre ± Br/2 (± 0.25·Br with a given Br that
   the signal confirms; without a Br ± 0.25 of the occupied bandwidth);
4. a comparable line (not a clock line) lies closer than about Br/2: a comb of lines from
   periodic data (test patterns, preambles) or FSK, not a carrier line with its sidelines.
   A line other than the strongest of its order is taken only with symmetric ±Br sidelines.
   PSK-3 / PSK-6 lines need a line at the same carrier in X⁶ / X¹².

The smallest N with a line that passes is suggested, with a confidence: **high** (the
order's strongest line by 6 dB, or 6 dB over its ±Br neighbours, not one of several
comparable lines, symmetric ±Br sidelines, the carrier at the clock-feature centre and a
line at the same carrier in X^{2N}), **medium** (sidelines or centre), **low** (neither).
A line picked from a flat comb (several comparable lines, e.g. through multipath) is at
most medium, with or without a given Br.
A line at a clock multiple is at most medium: treat it as a hint and check it with
PhasePlane. The status bar and `sa harmonics --auto` give the reasons (tones removed, each
rejected line with its rule); if no line passes, no n-Ary is suggested. Giving Br (ADP first)
makes the rules sharper.

Known limits of the suggestion (generated test signals):
- Rect pulses that alias weakly are not detected as aliased (8-PSK at 24000 Hz, 1800 Bd,
  1875 Hz: "6 @ 2200, medium" from an aliased X⁶ line at ≈ 13 samples per symbol; through
  multipath also at 5–7 samples per symbol, e.g. 9600 Hz, 1800 Bd, 1133 Hz: "4 @ 1950,
  medium").
- Rect QPSK at 8000 Hz, 1800 Bd, 1550 Hz through multipath (2.2·Br of a rect pulse wider
  than the band): with the H band 300–3300 Hz mostly "8 @ 1550, medium" (the right carrier,
  the n-Ary twice too high: X⁴ lost its line to the clock rule) or a wrong low BPSK; on the
  whole record mostly no suggestion. Check the n-Ary with PhasePlane.
- 2400 Bd in a 300–3300 Hz band at 11025 Hz: 2·Br lies outside the band, the pulse shape
  cannot be told and a line at a clock multiple needs X^{2N} or a dominant line; carriers at
  multiples of Br/N (e.g. 8-PSK at 1500 or 2100 Hz) then give no suggestion.
- QPSK through multipath may carry the note "weak line: probably QAM" (its X⁴ line holds
  little of the power of z⁴).

### PhasePlane

Toolbar 14 (⌘P), needs V × H; several PhasePlane windows can be open.

**Settings.** Mode *Spectrum* or *Phase plane*. Br, Carrier and n-Ary are bound to the Params
bar of the document. Modulation: PSK (n-Ary 1…32; 1 = carrier PLL off), π/4-DQPSK, or
QAM-16/32/64 (QAM-32 cross has no usable X⁴ line: enter its carrier to within a few Hz).
PLL Slow / Medium / Quick; RRC α; clock sync and a manual clock phase; exact phase tune;
Offset off / OQPSK / auto (with confidence); AFC; **NonStop** (continuous: loop the display, demodulate in two passes) with **AutoReset** (reset the generators and PLL before each pass).

**Displays.** Points (density heatmap), Transitions, Trajectory, Angles (with histogram and
peak list), Eye (I and Q); Absolute or Relative; ▶ Start / ■ Stop with speed, delay (tail
length), brightness and Erase.

**Side panel.** Carrier and clock lock lamps (referenced to the constellation's noise
baseline, so dense QAM never reads "locked" on noise), S/N, MER, EVM, the final Fc and Br, and
warnings (for example a real signal whose carrier is too close to 0 Hz).

**Bits.** 0/1, bytes, HEX with `x`, or the code map (32 symbols, 64 for QAM-64); differential
decoding (phase steps); Swap I/Q (the other OQPSK lock state); Copy / Save.... The signal
selector loads another window's document.

### ISD corrector

A panel inside PhasePlane: a blind, fractionally spaced equalizer.

* Criterion: AM and/or X^N, degree; **Improved** (decision-directed after convergence);
  blocks, taps.
* **Step / Auto / Stop / Reset**; a convergence plot (MER and cost per step); the X^N
  spectrum of the corrected signal with the expected lines; Before / After constellation.
* **Save as new document**: I/Q at 8 samples per symbol, carrier = the residual offset.
  PhasePlane opens it with clock sync and RRC off, because it is already re-timed.

The corrector keeps the best taps (never worse than uncorrected). Changed taps or blocks apply
to the next Step; a changed carrier, Br, RRC or constellation needs Reset.

## FSK/MFSK analysis

### Phase detector

Toolbar 17 (⇧⌘P), needs H. Output: the instantaneous frequency of the H band in **Hz**.

* Exact phase difference about the band centre: linear over the whole band; soft band edges,
  so keyed signals do not ring.
* At low SNR, clicks are held and the output is limited to the band ±25 %.
* A V fragment is processed with margins as long as the filters' reach.
* **A Br stored in the document** (Params bar, ADP, a saved file's metadata, or `br=`)
  **switches on the automatic LPF**: Gaussian, −6 dB at 1.5·Br for MFSK, or at Br when the
  document's n-Ary is 2 (no overshoot). `fc=...` sets the cut-off, `lpf=off` disables it.
* For FSK the lowest implementation loss comes from a tight H band: the tones ± Br/2 (the
  demodulator shows this tip).

The result opens as a WF window whose values are marked as Hz (kept by Copy, LPF, Resample
and in saved files).

### WF window: Sum and Count freqs

* **Sum** shows the level histogram (green on a Hz scale, light blue otherwise) with two H
  markers (Shift-drag or right-drag sets them, a marker is moved by its ▶ triangle at the left
  edge; right-click a marker's triangle to fix it, one at a time), Hz/px zoom
  0.5…0.01 and a pan slider.
* **Count freqs** gives the grid size N (4…400) and Δf, draws the fitted grid and allows −/+
  correction. When another grid fits about as well it says **Ambiguous** and lists the
  alternatives (more lines or a longer fragment are needed). "Weak lines between channels: N
  may be 2N−1" is shown when weak peaks sit on the midlines of the grid; "looks like FSK-2
  with split tones (shift X Hz)" when the only channels are two close pairs at both ends (an
  FSK-2 whose tones each show as two lines: not an N-tone grid). Moving a marker or the
  V fragment clears the result.
* The markers need not be exactly on the lines: each one snaps to the nearest line within a
  quarter of the line spacing (also to a weak extreme channel outside the strong lines), and
  the label shows "markers snapped to the lines: a / b" when they moved. Markers taken from
  AOF's extreme tones therefore work even though the phase detector shows the lines a few Hz
  elsewhere. A marker with no line near it gives "marker 1 (…) is not on a line … (nearest
  line …)"; a histogram without distinct lines (a noisy phase-detector output: narrow the H
  band or give Br for the LPF) says so.
* **Set n-Ary** writes n-Ary and Shift.
* **FSK-2 / MFSK** send the V fragment to a demodulator (the histogram markers become its
  level markers); **VMW** opens the raster.

### FSK-2 / MFSK demodulator

* Br (Enter), levels 2…256.
* **Auto phase sync** (default): the clock line of the transitions with a coarse Br search
  ±2 %; bursts and idle runs are timed segment by segment; "Clock line weak: check Br" when it
  is not clear. Or a coarse phase slider, plus a fine phase.
* Integrate-and-dump decisions. Default: the central half symbol for FSK-2, a point sample for
  MFSK (the window would average in the transitions of close levels; C4FM gains from 0.5 at low
  SNR). The level display always shows point samples, that is the true levels.
* **Double half-wave detector**: the centre c is frozen at the middle of the markers when it
  is switched on and can be edited; the markers then sit on the folded levels.
* The signal plot shows the zero-beat lines (boundaries), the decision instants, the
  extreme-level markers (red), the inner level lines (blue) and the decision line (yellow), all
  draggable; an eye diagram and the histogram of the values at the sync instants (C4FM shows its
  four levels).
* Bits: Natural / Gray / APCO-25 / custom map, Invert, Differential; 0/1, bytes, HEX `x` or
  code map; an inversion check (run lengths); Copy / Save / **Bit viewer**.
* Level display: scroll moves through the symbols, pinch or ⌘ + wheel zooms by octaves of bits
  per pixel around the pointer; the red ✕ goes back to the automatic X scale (all symbols).
* **Moving the levels in the level display** (as in SA):
  * a ▶ marker at the left edge moves the lowest / highest level; the inner level lines (the
    short blue dashes at the left edge, or anywhere along the line) and the FSK-2 decision line
    move one by one. The pointer shows a vertical double arrow over them;
  * a press in the left marker strip (or in the level-number column on the right) **between the
    two ▶**, not on a line, grabs **all levels** (hand cursor) and moves them together, keeping
    their spacing;
  * while you drag, the scale stays as it was at the press, so the line stays under the
    pointer; it cannot leave the visible range. After the release the scale stays while the
    lines fit, otherwise the display fits the lines again (drag to the edge, release, drag
    again to go further). ▲▼ / ▼▲ and the full view also re-fit it;
  * lines keep their order and at least 6 points between neighbours (with many levels, half
    the mean spacing of the levels over the display, at least 1 point; repeated drags do
    not shrink it). Lines on top of each other are pulled apart by the
    direction: dragging up takes the topmost, dragging down the lowest; the decision line wins
    over a level line it sits on;
  * a click without moving changes nothing;
  * moving a ▶ marker scales the inner lines between the markers proportionally (equally
    spaced lines stay equally spaced); lines that reach the least gap pack against the
    marker, which stops when all have. A decision line you have dragged stays between the
    markers and moves only when a marker pushes it; the automatic one (midway between the
    markers) follows them. Lines all on one value (an old session) are pulled out of
    the stack one by one, also when no result can be computed;
  * the demodulation (bits, text) is updated when you release the mouse;
  * the lines in the signal trace plot follow the same rules (its vertical range stays as it
    was at the press until the release);
  * **Equal spacing** next to the level count (also in More ▾) puts the inner lines back to
    equal spacing between the markers.

### AOF

Toolbar 16, needs V × H. L and S (samples), Start / Stop / progress; a time × frequency scatter
(low-quality blocks in grey); a histogram with the tones, their spacing and the recommended L
(⅓ of the shortest element; *Use L = ...*); Set n-Ary / Set Shift.

*min quality* and **Auto** (on by default): blocks below the quality are left out of the
histogram. With Auto the threshold starts at the min quality (0.8) and is relaxed to 0.7, 0.6,
0.5 while fewer than a quarter of the blocks reach it — on wide-band MFSK, or with blocks near
the symbol length, only a few % of the blocks reach 0.8 and the histogram would miss most
tones. The toolbar shows the value used ("used q ≥ 0.50 (auto, relaxed)" in orange when it was
relaxed; the tooltip has the fractions). Auto off: the min quality is a fixed value. Sessions
saved before keep their fixed value.

### VMW

Rows of length T (the V-marker Δt; after **Peak** in WaveForm with a CCF, the refined Δt
between the peaks), coarse (log) and fine regulators, *by angle* ◀ ▶ (30° …
0.1° steps), stroboscopic step 1…1000, row height 2…10 px, γ / offset / contrast, a start
slider and the wheel. Right-drag along a slanted feature corrects T. **Auto align** measures the
period (FFT autocorrelation in the background, with Stop); a repeating sync word of 5 % of a
frame is enough, with about 1e-7 relative accuracy.

### Bit viewer

Opened from PhasePlane, the demodulators, or **Tools ▸ Open bit stream...**:

* rows of adjustable width with suggested widths (FFT autocorrelation pooled over the
  multiples of a period, computed in the background, block-wise in O(max period) memory;
  frames up to 16 384 bits);
* sync word search (0/1 or `0x...`, error tolerance, inverted; background job);
* Invert / Differential (the periods are recomputed);
* the file format is guessed or chosen (0/1, HEX with `x` / `0x`, bytes).

## OFDM analysis

The **OFDM** toolbar button (⇧⌘O) opens the OFDM window on the V × H selection. It has four
tabs:

* **Find CT**: MinBr / MaxBr (or LS in samples), Symbols (red below 40), Find CT / Stop. The
  2-D LS/LU search of the correlation triangle fills a results table (sortable by Am or K;
  double-click opens the channel analysis) and a triangle map (auto-scaled, positive part only,
  a yellow LU marker on the rising side: click or drag to move it, ←/→ step it). Stepping by
  counts and by symbols, the Symbols slider and a stability readout; a review monitor (1024
  samples with a start slider, the cyclic prefix of every symbol shaded).
* **ADP**: block size and iterations; the exact Br, the number of channels, the frequency
  offset, LU / LG / LS (fractional LU), Shift and K. **Set Params** writes Br, Shift and LU/LG
  into the document; **Shift to the optimal position** makes a new document; **Use virtual
  shift**.
* **Calculator K**: the List of K with the Magic K matches highlighted, the reference table,
  the Shift / Br / K calculator, and **Resample to Fd = LS·Br** (a new document in which Find
  CT and ADP are repeated and Br before / after is compared).
* **Channels**: the FFT spectrum of the current symbol with the channel strip (click: channel,
  double-click: lowest channel); the constellation of the channel (absolute or relative, Each /
  Start+); virtual shift; Sync to pilot; Auto (pilot and service-symbol detection); the
  modulation per channel and model A / B / C; the channels × symbols matrix.
  * **Keys** (the pointer over the tab): ←/→ select the previous / next channel (the red
    cursor), Home/End the lowest / highest one. While a control has the keyboard focus (a
    text field, or the Symbol slider focused with Tab) the keys go to that control instead;
    Esc releases the focus. When zoomed in, the view scrolls to keep the selected channel
    visible, however it was selected; a new analysis over the same bins keeps the zoom.
  * **Zoom**: pinch or ⌘/Ctrl + wheel zooms the channels around the pointer, scroll pans
    (never past the first or last bin). The spectrum and the matrix (its channel axis is
    vertical) zoom together. The scroll bar under the channel strip moves the view; the red ✕
    or a double-click on the channel strip shows all channels.
  * **Bin numbers** appear under the channel strip when they fit; zoom in when they are
    hidden.

Pseudo-OFDM (multi-tone signals such as MT63) is analysed with `sa ofdm pseudo`. All heavy
work runs in background jobs.

## Signal generator

**File ▸ Generate signal...** (⇧⌘N) opens the generator dialog; **File ▸ Demo...** opens
ready-made 20 s, 8000 Hz test signals. The dialog has the same settings as `sa gen` (every
control is a CLI flag, and the equivalent command is shown in the dialog):

* PSK-N and QAM-16/32/64 with rectangular, RRC (α) or Gaussian (B·T) pulses, plus OQPSK,
  multipath and Doppler; π/4-DQPSK;
* MSK / GMSK (B·T), FSK / MFSK-N (shift, levels), GFSK (h, B·T), C4FM;
* OFDM with a cyclic prefix (N channels, spacing Fd/LU, Br = Fd/(LU+LG), pilots, service
  symbols, offset), with the presets `windrm`, `mil39`, `cis12`, `drm` and `test2`;
  pseudo-OFDM;
* tones and noise; any signal with added tones and white Gaussian noise at a given SNR (the
  full-band SNR, not Es/N0).

Generation runs as a background job; the result records `op = generate` with its parameters.

## Saving, sessions and undo

### Save As

Right-click the sonogram → **Save as ▸ WaveFile / DataFile** (⇧⌘S): WAV float32 / PCM16, RAW
float32 / int16, or SigMF; I/Q as stereo WAV, interleaved RAW or `cf32_le` SigMF.

* **Frequency traces (Hz)** — the phase detector's output and its Copy / LPF — hold values in
  Hz, which an integer format would clip to ±1. For such a document PCM16 and int16 are
  disabled (the tooltip says why); save it as float32 WAV / RAW or SigMF.

* **SigMF** writes `<name>.sigmf-meta` + `<name>.sigmf-data` (`cf32_le` for I/Q, `rf32_le` for
  real; `core:version` 1.2.0, `core:recorder` "Signals Analyzer"). The document's metadata
  goes into the `sa:meta` key of the `sa` extension namespace. For a document made from a
  SigMF recording, the RF centre frequency (`captures[0] core:frequency`) follows the operations: kept by Copy, the filters, Remove rectangle, Limiter, Derivative, Resample, LPF / HPF; moved by Shift, Shift band down, Shift & resample and I/Q → Real (an RF component stays at its RF); dropped by the inversions, Correction of BR and the detectors. Neither file may be a file of an open recording.

* A fractional sample rate is kept exactly: WAV files get an extra `saSR` chunk (read back by
  this program; the header holds the rounded rate), RAW files a `<file>.json` sidecar that the
  explorer's Use options is prefilled from.
* **The document's metadata is kept**: WAV files get an `saOP` chunk (JSON: the operation, Br /
  carrier / n-Ary with their sources, demodulation hints), RAW files a `"meta"` entry in the
  sidecar. Reopening restores the parameters, and a reopened ISD output opens PhasePlane with
  clock sync and RRC off.
* Saving over a source file is refused.

### Sessions

**File ▸ Save Session...** (⌥⌘S) and **Open Session...** (⌥⌘O) store and restore a
`.sasession` file (JSON, no samples): the sources (absolute path, how they were opened, and a
fingerprint), the operation graph with its parameters, the markers, the window layout and the
session's Br / Sc. Opening a session re-runs the operation chain in the background (cancellable,
with progress); missing sources are reported in a dialog. `sa session info` / `sa session
replay` do the same on the command line.

### Undo and redo

**Tools ▸ Undo** (⌘Z) / **Redo** (⇧⌘Z) cover the operation graph (new windows, reopen), closing
windows (one or a branch), moving the V/H markers and the sonogram settings (SizeFFT, Shear,
WinF, Image and so on). Br, Sc, the carrier and n-Ary are not undone: they are written by the
program (measurements, ADP) and tied to the session-wide Br / Sc.

## Export

* **Images**: **File ▸ Export image...** (⇧⌘E) or the window title menu saves the content of
  a window as PNG or single-page PDF.
* **Tables**: the **Export CSV...** buttons write result tables (Measurement of Freq, ADP,
  Spectrum peaks, AOF, Count freqs, OFDM Find CT and Channels) as CSV: RFC 4180 with LF line
  ends, UTF-8 without BOM, a dot as the decimal separator, ±∞ as `inf` / `-inf`. `sa ...
  --format csv` writes exactly the same bytes.
* **Bit streams**: from PhasePlane, the FSK/MFSK demodulators and the bit viewer (0/1, bytes,
  HEX with `x`, or code-map symbols).

## Keyboard shortcuts

**Help ▸ Keyboard Shortcuts** (⌘/) lists all of them. Shortcuts do not fire while a text field
has focus or a modal dialog is open.

| Shortcut | Command | Shortcut | Command |
|---|---|---|---|
| ⌘O | Open file... | ⌘= | 1. Zoom to markers |
| ⇧⌘N | Generate signal... | ⌘- | 2. Zoom: step back |
| ⌥⌘O / ⌥⌘S | Open / Save Session... | ⌘0 | 3. Zoom: full reset |
| ⇧⌘S | Save as WaveFile... | Space | 6 / 7. Play / Stop |
| ⇧⌘E | Export image... | ⌘F | 8. Filter |
| ⌘W / ⌥⌘W | Close window / CloseAllWindows | ⇧⌘X | 13. Harmonics |
| ⌘\` / ⇧⌘\` | Next / previous window | ⌘P | 14. PhasePlane |
| ⇧⌘M | Maximize / Restore | ⇧⌘A | 15. ACF |
| ⌘Z / ⇧⌘Z | Undo / Redo | ⇧⌘O | OFDM |
| ⌘I | Info overlay | ⇧⌘P | 17. Phase detector |
| ⌘L | ALC | ⌘D | 20. Shift band down |
| ⌘/ | Keyboard Shortcuts | ⇧⌘C | 22. Copy V fragment |
| ⌘Q | Exit | ⌘R | 23. Resample |
| F1 or ? | Help on this window | ⇧⌘R | Shift & resample to H band |
| | | ⇧⌘D | Remove DC offset |

SA's own keys stay inside their windows: Enter sets Br, Space stops a demonstration, ←/→
move the OFDM marker, and on the OFDM Channels tab ←/→ and Home/End select channels.

## Help and tours

### User Guide

**Help ▸ User Guide...** shows this guide in a window: the contents on the left (every
section), the chapter on the right, and a **Search** field that keeps only the sections
containing all the words typed and highlights them. Links between sections work; **◀ Back**
returns to the section shown before. The guide is built into the program, so it always
matches the version you run.

**Context help**: **F1** (or **?**) opens the guide at the section about the topmost window,
and every module window has **Help on this window** in the popup menu of its title bar
(sonogram, WaveForm, PhasePlane, Harmonics, FSK dem, OFDM, AOF, Spectrum, Open file, Signal
Generator...).

### Tours

SA's **Demo** menu replayed clips that drove the interface. **Help ▸ Tours** runs guided tours
instead, on a test signal the tour generates when it starts (written to the temporary folder;
no files are needed):

| Tour | What it shows |
|---|---|
| First steps | Open the generated file, read the sonogram, V and H markers, the Info overlay, zoom |
| PSK/QAM analysis | Envelope and ADP for Br, X^4 for the carrier, PhasePlane and Start, the ISD corrector on a multipath QAM-16 |
| FSK/MFSK analysis | Copy, Shift band down, Resample, ADP, the phase detector, WF Sum and Count freqs, the MFSK demodulator |
| OFDM with a cyclic prefix | Find CT, the triangle with the largest Am, ADP, List of K, Channels |

Every step shows a callout next to the control it is about and highlights it. Do the step in
the window yourself (the tour notices it and shows **Done**), or press **Do it for me**: the
tour sets the markers, presses the toolbar function, opens the module or presses Start for
you. **Next**, **Back**, **Skip** and **Exit** move through the tour; **Esc** ends it. The
windows stay open when the tour ends, so you can continue from there. While the pointer is
over the callout, the keyboard shortcuts (Space too) do not reach the application.

## Screenshot mode

For visual checks and documentation the app can render a window, save a PNG and exit:

```sh
signals-analyzer --screenshot out.png --size 1400x900 [options] files...
```

| Option | Meaning |
|---|---|
| `--size WxH` | Window size in logical points |
| `--iq`, `--raw cf32 --sr 48000`, `--data-start`, `--prescale` | How to read the files |
| `--fft`, `--hop`, `--win`, `--beta`, `--palette`, `--image`, `--top`, `--alc`, `--hres`, `--no-interp`, `--waveform` | Sonogram settings (`--top` in SA's dB, 0 = silence) |
| `--view-time A:B`, `--view-freq LO:HI` | Initial zoom |
| `--select-time A:B`, `--select-freq LO:HI` | V and H markers |
| `--op NAME --op-arg KEY=VALUE` | Apply an operation to the first file (with the `--select-*` markers) |
| `--derived-select-time`, `--derived-select-freq` | Markers on the `--op` result |
| `--open WINDOW` | spectrum, wf, acf, ccf, phaseplane, harmonics, wfhist, aof, fsk2, mfsk, vmw, bits, ofdm |
| `--measure freq\|adp` | Run a measurement |
| `--demod KEY=VALUE` | Settings of the opened window, e.g. `fc=1800`, `br=1200`, `n=4`, `display=eye`, `relative=1`, `isd=am`; OFDM `tab=findct\|adp\|calck\|channels`, `auto=findct\|adp\|channels` (see `signals-analyzer --help`) |
| `--show WHAT` | Also show `popup`, `presets`, `open` (the explorer), `generator`, `history`, `info` (Signal info), `metadata` (Signal info with Metadata expanded), `info-overlay` (Options ▸ Info by default On for this run: the Info overlay in every window), `shortcuts`, `help` (the User Guide) or a menu (`menu-file`, `menu-tools`, `menu-help-tours`...) |
| `--help-section SLUG` | The section of `--show help`: its anchor, e.g. `phaseplane` or `ofdm-analysis` |
| `--tour NAME --tour-step N` | Start a tour (`first-steps`, `psk`, `fsk`, `ofdm`) and show step N; the steps before it are done with "Do it for me" |
| `--generate "SA GEN ARGS"` | Open a generated signal, e.g. `--generate "psk --order 4 --baud 1200 --freq 1800"` |
| `--export-window FILE` | Also export the topmost window as PNG or PDF |
| `--session FILE` | Open a saved session |
| `--layout cascade\|tile\|tile-h\|tile-v\|minimize` | Arrange the windows with the Windows menu command once the files are open |
| `--new-windows maximized\|cascaded` | How new windows open (Options ▸ New windows) |
| `--theme light\|dark` | Theme for this run instead of Options ▸ Theme |
| `--bright-icons` | Options ▸ Bright icons on for this run |
| `--timeout S` | Timeout in seconds (default 30) |

`--open` and `--measure` act on the `--op` result (with the `--derived-select-*` markers) or,
without `--op`, on the file.

The program waits until the files are loaded and the visible sonogram tiles are computed (or
the timeout expires), saves the PNG in physical pixels and quits. Stereo files load channel L,
or I/Q with `--iq`. The explorer is never shown in screenshot mode unless `--show open` is
given. A file that fails to open is shot at once with the error. A watchdog thread exits the
process 15 s after the timeout if no frame could be rendered, so it never hangs.

Exit codes: 0 = saved, 1 = the PNG could not be written, 3 = no frame was rendered.

Example (the main window with an Info overlay on a generated QPSK signal):

```sh
sa gen qpsk --freq 1800 --baud 600 --dur 10 --snr 25 -o qpsk.wav
signals-analyzer --screenshot shot.png --size 1400x900 --show info-overlay \
    --select-time 2:6 --select-freq 1400:2200 qpsk.wav
```

## Known limitations

* **HRes** uses SA's unsharp mask on SA's levels of the displayed (max-pooled) column instead of SA's colour indices after its gamma table; with more than 4096 displayed bins (deep frequency zoom at a large SizeFFT) the column is processed in bands of 2048 bins, each rescaled to its own maximum.
* **PLL Hard** (undocumented in SA 6.2.6.3) is not offered; PhasePlane has Slow / Medium /
  Quick.
* **Double-click** in a plot hides that window's markers (a second one brings them back)
  instead of SA's "combine markers".
* The WF window has no time scale, so dragging on a scale (both markers at once) is only in the
  sonogram, Harmonics and Spectrum windows.
* **PhasePlane AFC**: with about 5 Hz/s carrier drift plus a large carrier error, PSK-8/16 can
  rarely (4 of 72 runs) lock exactly Br/M off with both lamps green; see the `phaseplane`
  module documentation.
* **GMSK/MSK/GFSK helper** (`fsk-params`) handles binary FSK only (a rectangular-pulse signal
  with 3 or more levels is an error). Below about 20 dB Es/N0 the label says "low confidence".
  GMSK B·T 0.2 at 20 dB without LPF reads about 0.165 (−18 %).
* **Count freqs** at 10 dB in-band SNR with 128 or more lines can still pick a wrong grid
  without an "Ambiguous" flag (2 of 108 cases in the test matrix); at 15 dB and above, none.
* **AOF**: the frequencies of the extreme tones are biased by up to about 2 Hz with very short
  blocks (L ≈ ⅓ symbol); the spacing stays within ±1 Hz.
* **Phase detector LPF**: the default is 1.5·Br for MFSK and Br for n-Ary 2 (Gaussian) instead
  of SA's ≈ 0.6·Br. The lower cut-off leaves inter-symbol interference on MFSK with large level
  jumps and gains nothing for FSK-2 with integrate-and-dump decisions (measured, see
  `sa_analysis::fsk::AUTO_LPF_BR_FACTOR`).
