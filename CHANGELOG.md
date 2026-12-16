# Changelog

All notable changes to Signals Analyzer. Versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- **RF64 / BW64 WAV and the `auxi` chunk** (F-8, F-9). Recordings above 4 GiB (SDR Console, SDR-Radio.com) open: the `ds64` chunk gives the real data size (also when the `data` size field is 0xFFFFFFFF), the frame count comes from the data size and the block alignment (SDR Console writes `ds64` sampleCount as channels × frames, which is ignored), and a `LIST` chunk after the data is no longer read as samples. The `auxi` chunk (UTF-16 XML of SDR Console) gives the centre frequency, start time (UTC), radio model and program: they appear in `sa info`, `sa preview` and the Info panel. Float32 samples are shown as stored (RTL-SDR raw ±128, SDRplay raw ±1400). The classic binary `auxi` of SpectraVue / HDSDR is not decoded yet.
- **Scanner file names** (F-9): in a raw file name a `<n>kHz` or `<n>MHz` token directly followed by `_<n>Hz` (1 kHz to below 10 MHz) is the centre frequency and the sample rate, e.g. `…_7074kHz_12800Hz_…cf32` (centre 7.074 MHz, 12.8 kHz). Other names are read as before (a lone `Hz` / `kHz` token is the centre); a `.sigmf-meta` next to the data and `--raw-sr` win over the name.
- **SigMF annotations drawn on the plots** (F-11). The annotations of an opened `.sigmf-meta` are outlined, labelled rectangles (time span × frequency band, translucent fill, one colour per label, label at the top left) on the sonogram, with a hover tooltip (label, comment, start / stop, lower / upper edge absolute and from the centre, width), and shaded bands with the label on the Spectrum for the annotations that overlap its time fragment. Absolute RF edges become Hz from the centre with the capture that covers the annotation's start; missing edges leave the band open, a missing `core:sample_count` runs to the end, counts past the end are clipped, swapped edges are swapped. Copy, Remove DC offset, the band filters, Limiter, LPF / HPF / RRC and Resample keep them exactly, Shift spectrum moves them with the signal, every other operation makes a window without them; an opened segment keeps those that overlap it. **Options ▸ Show annotations** (on by default, remembered) and `--no-annotations`. `sa info` prints each annotation's band and width and the mean power in the band against the neighbouring bands (`in-band +10.0 dB vs outside`). Thousands of annotations cost nothing per frame (only the visible ones are visited, at most 400 drawn).

### Changed
- A WAV with an `auxi` centre of 0 Hz shows no centre (0 means "not set").

## [0.6.0] - 2026-12-11

### Added
- **Scales in the WaveForm and ACF / CCF windows** (U-21, GitHub issue #13). The WaveForm window has a time scale under the plot (labelled as the sonogram's time scale) and an amplitude scale left of it (in Hz after the phase detector); they follow scrolling, zooming, the vertical scale (▲▼ / ▼▲, ⌥ + wheel) and the right scroll bar's offset. In the ACF window the lower scale is the lag in ms and the left one the correlation value; a CCF drawn over a signal gets its own correlation labels at the right edge of the plot, in the CCF colour, and the cursor read-out adds the CCF value. The sonogram's frequency scale has fewer, better spaced labels (one per 64 points, as the new scales), and fine time grids (high sample rates, deep zoom) no longer show repeated labels. The time scale works the V markers like the band of the ▼ triangles (drag on a marker moves it, between the markers moves both, elsewhere sets a new pair; right click on a marker fixes it), a double-click on a scale shows the full view. **Options ▸ Show scales** (on by default, remembered) hides them in every such window. The Harmonics window keeps its time and frequency scales as before.
- **Peak: V markers on the nearest ACF / CCF peak** (U-23, GitHub issue #15). The WaveForm lower toolbar has a **Peak** button, enabled in the ACF window and when a CCF is drawn over the signal: each V marker jumps to the nearest peak of the correlation (the highest local maximum within ±12 pixels of it); a fixed (red) marker and a marker at lag 0 stay. Holding Shift while releasing a dragged marker snaps it the same way. The peak's lag is refined between samples (parabola through the three samples around it): Info (`dlag`, `S`), the ACF peak list and VMW opened from the window use the refined value (e.g. `106.6669 ms` instead of a whole number of samples), so a frame period measured on the ACF is no longer off by up to half a sample.
- **RRC filter in the WaveForm window** (U-24, GitHub issues #17, #18), as in SA 6.2.1.4. The `<==` button of the top toolbar is now the filter switch between LPF and RRC: its arrow points at the active filter (`<==` LPF, `==>` RRC), the other side is greyed, and a click on the `LPF` / `RRC` caption selects that filter. In RRC mode the value box is the symbol rate Br (the global Br by default) and α (0.05…1, default 0.5) is set with its field or slider; the run button in the lower toolbar becomes **▶RRC**. The RRC is a zero-phase root-raised-cosine matched filter (no time shift, DC gain 1; longer for α < 0.2; a Br below SR/4096 is refused) and opens its result in a new window like the LPF (Undo / Redo, sessions, `sa op rrc --param br=… --param alpha=…`). Filter type, Br and α are saved in sessions.
- **`sa count-freqs --from-aof`** (D-32): one command from the recording to the frequency grid. AOF runs in the `--f` band, the phase detector on the same band and fragment, and Count freqs on its output with AOF's extreme tones as the markers. The report has AOF's tones, spacing and grid, the phase detector's LPF and the Count freqs grid N and Δf (`--json`: `{ok, aof, phase_detector, count_freqs}`). Works on I/Q recordings too. Without Br the LPF follows an upper bound of Br from AOF's minimum element (`Br ≤ … Bd`, JSON `lpf_br_upper_bound`; AOF is rerun once with a shorter block when the 2 ms block limits it). When AOF finds exactly 2 tones the result is `FSK-2, shift X Hz: no grid to count` (exit 0).

### Changed
- **`<==` of the WaveForm window moved** (U-24, GitHub issue #18). Raising the window of the signal before the WF filters (formerly `<==` in the top toolbar, which is now the LPF / RRC switch as in SA) is the back icon (↩) next to ▶LPF / ▶RRC in the lower toolbar, tooltip "Back to the signal before the filter".
- **AOF quality threshold is adaptive** (D-32). The default min quality 0.8 dropped most blocks of real wide-band MFSK (a 17-tone modem: 3 % of the blocks, 5 of 17 tones). It is now relaxed to 0.7, 0.6, 0.5 while fewer than a quarter of the blocks reach it, on short fragments too (the 17-tone recording: 0.5, the full 17-line grid). The AOF window has an **Auto** check box next to min quality (on) and shows the value used ("used q ≥ 0.50 (auto, relaxed)"); `sa aof` prints a `Quality:` line and JSON `min_quality`, `auto_quality`, `quality`. `--min-quality Q` (or Auto off) is a fixed threshold, as before. Sessions saved before keep their fixed threshold.

### Fixed
- **Lower toolbar scroll bar below the icons** (U-22, GitHub issue #16). In a window too narrow for the sonogram's lower toolbar, the bar that scrolls the icons sideways appeared on hover as a black strip over the bottom of the icons. It is now the program's usual scroll bar (arrows, light-green thumb, light / dark theme colours), placed under the icons, and shown only while the icons do not fit; a wide window looks as before. A sideways wheel / trackpad swipe over the toolbar still scrolls it.
- **Count freqs with markers on AOF's extreme tones** (D-32). A marker a few Hz off a line now snaps to it (within a quarter of the line spacing; a weak bump of the transitions next to a strong line no longer shrinks that limit to nothing, and a weak extreme channel outside the strong lines is accepted; the snap never reaches past half-way to another peak, and the closer candidate wins), and Count freqs uses one floor for its lines (at least 10 % of the median line; an idle tone holding most of the time does not hide the other channels), so a weak bump of the transitions is no longer counted as a channel (it gave a grid of 16 instead of "fewer than 4" on a 2-line histogram). A grid whose only channels are split pairs at both ends gets the warning "looks like FSK-2 with split tones (shift X Hz)" (WF label, CLI, JSON `split_fsk2_shift`), and the snapped values are shown (WF label "markers snapped to the lines", CLI `markers snapped to the lines: …`, JSON `markers` / `markers_given`). When no line is near, the message names the marker, its value and the nearest line (`marker 1 (1403.15) is not on a line of the histogram (nearest line 1849.82, 446.67 away)`); a histogram without distinct lines says "no distinct lines" instead of blaming the marker.
- **`sa count-freqs --json` exits with 1 on failure** (D-32), as without `--json`; the JSON (`"ok": false`, `error`) is still printed. Every other `--json` command already failed with exit status 1; this is now covered by tests.
- **Idle tones in AOF and Count freqs** (D-32). An MFSK with one tone held 70–90 % of the time was reported by `--from-aof` as FSK-2 (AOF saw only the idle tone and one other), and Count freqs lost the rare channels: both dropped peaks below a fixed fraction of the strongest one. Both now take that floor (Count freqs 1 %, AOF 5 %) of the second peak when the strongest is over 4× it (AOF then adds only new peaks on the grid of the tones it already has); the Count freqs line floor follows the median line. A marker no longer snaps over a channel missing from the histogram onto the next line (it gave a confident grid of 14 instead of 16); it fails instead. Limit: each rare channel needs ≈ 25–35 symbols in the fragment (16 tones at 90 % idle: ≈ 6000 symbols).
- **AOF spacing at low SNR** (D-32): 4 noisy tones 100 Hz apart gave a spacing of 2.84 Hz (a grid of 107). A grid finer than a quarter of the closest tones is refitted with a wider tolerance, else no spacing is reported.
- **Count freqs: N, not 2N − 1, for stray lines between the channels** (D-32): when the odd channels of a grid of 2N − 1 hold few lines (at most a quarter as many) that sit off their channels, and N fits the other lines, the answer is N with 2N − 1 as the alternative. Odd channels that are only weak (tones sent less often) keep 2N − 1, with N listed as an alternative. A real 20-tone recording flipped between 20 and a 39 resting on one stray line with the markers moved by 0.05 Hz; it is now 20 for every offset.
- **Count freqs finds an extreme line just outside the markers' window** (D-32): a wide line beyond the markers' ±5 % (4 lines 170 Hz apart, σ 14 Hz, marker 20 Hz inside) gave "not on a line"; a second try searches ±25 % of the span. The snapping limit is unchanged, so a marker still never jumps to the next line.
- **Count freqs with a NaN sample** (D-32): one NaN in a float file made every histogram "no distinct lines"; non-finite samples are skipped.
- **`sa count-freqs --from-aof --json`** prints `{"ok": false, "error", "aof"}` when it fails before Count freqs runs (no tones, one tone only, bad band), as for the other failures.
- **X^N: suggest n-Ary no longer takes clock lines and tones for the carrier** (H-4). An 8-PSK at 1800 Hz, 2400 Bd was reported as "n-Ary 2, carrier 1200 Hz" (the X² clock line at Br), and a CW tone in the band was taken as the carrier. The automatic search (Tools ▸ X^N: suggest n-Ary, `sa harmonics --auto`) now subtracts strong tones of the plain spectrum before powering and rejects a line at k·Br (also folded at the sample rate when the record is aliased) unless the envelope has no line there, X^{2N} confirms the carrier with a line that is no clock line itself and the carrier is at the clock-feature centre, or the line lies beyond N/2 times the reach of the envelope |z|² (the band width, or 2·Br for an RRC pulse), where no clock line can be (the clock line at Br itself is never taken), a line whose carrier is a tone of the plain spectrum, a carrier outside the occupied band, and a line inside a dense comb of comparable lines (periodic data). It suggests the smallest N whose line passes (the 8-PSK: n-Ary 8, carrier 1800 Hz) with a confidence (high / medium / low; a line at a clock multiple, or one picked from a flat comb of comparable lines, is at most medium; in Fc sweeps of PSK-2/4/8 from 1500 to 2100 Hz and off-grid sweeps of PSK-4/8 and QAM-16 at 9600 to 44100 Hz no wrong suggestion is high) and lists the tones removed and every rejected line with the reason; when no line passes it says so instead of a wrong n-Ary. A pure tone gives no n-Ary ("only a tone"), and two clock lines are not taken for an MSK line pair. On labelled HF recordings: MIL-STD-188-110B and a Codan 1800 Bd 8-PSK now give n-Ary 8 at the right carrier, a 1200 Bd QPSK n-Ary 4 at its carrier (before: n-Ary 2 at 1597, 1466 and 1199 Hz).

## [0.5.0] - 2026-12-08

### Added
- **Spectrum button** (U-17, GitHub issue #8) in the sonogram's lower toolbar, left of 13 (xⁿ): opens the Spectrum window of the fragment between the V markers, the same as Tools ▸ Spectrum (which stays).
- **Spectrum Fl / Fu follow the H markers** (U-17): a Spectrum window opens with Fl / Fu on the source's H markers, and while it is open every change of the H markers (drag, new selection, Undo / Redo) moves Fl / Fu to them, so the spectrum shows the same band as the sonogram; a band outside the visible range scrolls the spectrum to it. Zoom to H and the peak list use the latest H markers too (the peaks are picked again from the computed spectrum once the H markers stop moving, no new FFT). One way only: Fl / Fu can still be moved in the spectrum (until the next H change) and never move the H markers; turning the H markers off leaves Fl / Fu where they are; a pair hidden by a double-click stays hidden with the new values. Sessions keep the saved Fl / Fu until the H markers change.
- **Load full file** (U-18, GitHub issue #6). The **Open a segment** dialog has a "Load full file" check box: ticked, Start / Duration and the bar are disabled and Open loads the whole file as a normal window (no segment). Next to it is the memory the whole file needs; over 600 MB an orange warning (`Needs 3.20 GB of memory; the program may become slow or run out of memory.`), over 3/4 of the computer's physical memory a stronger red one (macOS and Linux). Off every time the dialog opens. The load shows progress and can be stopped. Sessions, Undo of a close and History ▸ Reopen of such a window read the whole file again without asking. The CLI already reads whole files when `--start` / `--duration` are not given.
- **FSK-2 / MFSK demodulator: move all levels together** (U-20, as in SA). In the level display a press in the left marker strip (or the level-number column) between the two ▶ markers grabs all levels (hand cursor) and moves them together, keeping their spacing.
- **Equal spacing button next to the level count** of the FSK / MFSK demodulator (also still in More ▾): puts dragged inner level lines back to equal spacing.

### Fixed
- **FSK-2 / MFSK demodulator: dragging the ▶ markers no longer runs away** (U-20). The display re-scaled itself from the level lines on every frame of the drag, so an extreme marker flew off out of the window. The scale now stays as it was at the press until the release; the marker stays under the pointer and cannot leave the visible range. The demodulation runs once on the release instead of on every frame of the drag. The same in the signal trace plot, whose vertical range now stays put while a line is dragged. A click without moving no longer changes the lines.
- **FSK-2 / MFSK demodulator: level lines are grabbed the first time** (U-20). The line is chosen where the mouse was pressed (it was chosen only after the pointer had moved past the drag threshold); inner lines can be grabbed along their whole length, the ▶ markers by a larger target.
- **FSK-2 / MFSK demodulator: level lines can no longer collapse** (U-20). Lines keep their order and at least 6 points between neighbours (with many levels half their spacing); lines that are already on top of each other are pulled apart by the drag direction (up: the topmost, down: the lowest). Moving a ▶ marker scales the inner lines proportionally between the markers.

### Changed
- **Wider value field 24** (U-15, GitHub issue #11). The value field of the sonogram's lower toolbar (the new sample rate for R, the shift for S) shows a value such as `-1234567890.12` and the values of its list (up to 16 characters, e.g. `-4999999.999999`) without scrolling, also in the compact toolbar of a narrow window; its width follows the font. The Harmonics Carrier field and the Correction of BR fields are as wide.
- **Frequencies with two or three decimals** (U-16, GitHub issue #12). Frequency and rate read-outs no longer drop decimals: the Info overlay shows `Fc = 1771.50` instead of `1771.5`; quantities usually below 100 Hz (S = 1/dT, tone spacing) and precision values have three decimals, Br up to three (`33.33` by default as in SA, `1199.901` measured). Number fields (PhasePlane Carrier / BR, FSK BR, WaveForm LPF, Harmonics Carrier) show every digit while edited and no longer round the value when left without typing; Esc reverts an edit. Correction of BR opens with the measured Br in full (`1199.90139`, before `1199.9`). Covered: Info overlay, cursor read-outs, Spectrum, Count freqs, Harmonics, PhasePlane, FSK / MFSK dem, AOF, OFDM, WaveForm / VMW Info, Measurement of Freq label. Values already shown more precisely (Measurement of Freq, ADP, Hz/bin, ENBW, OFDM Br / Fd) are unchanged, and so are the `sa` CLI outputs.
- **Windows made by an operation keep the sonogram settings** (U-19, forum request). Copy fragment, filters, shifts, Resample, X^N / Harmonics, detectors and every other operation now open with the SizeFFT, Shear, WinF (Kaiser β), Image / Top / ALC, automatic level, palette, HRes and smooth-drawing settings of the window they came from, instead of the defaults: a burst viewed at Shear Size/16 and copied to a new window appears at the same stretch. SizeFFT and Shear are taken over in samples as in the source (Size/k stays Size/k), so a result with another sample rate (X^N, Resample, I/Q → Real) shows the signal stretched by that rate ratio; a short result gets a smaller SizeFFT that fits it.
  - SizeFFT is the source's SizeFFT, at most a quarter of the result's length (never below 64), so a short burst still has several columns; Shear stays Size/k when that still holds, otherwise it becomes an explicit Shear in samples.
  - A fixed Top is kept only by operations that keep the levels (Copy, filters, band keep / remove, shifts, Resample, I/Q ↔ Real, Shift & resample, Correction of BR); X^N, detectors, the derivative, the limiter… open with the automatic level (Image, ALC, palette, HRes, WinF still kept).
  - The time span of the source is still taken over when the result has the same duration (U-4); otherwise the result opens at SA's time scale (one FFT column per point) with the inherited Shear.
  - Results made from the WF window, PhasePlane, OFDM or a demodulator take the settings of the document's sonogram window. Info, the Waveform strip and the band-operation Edge are not taken over.
  - Redo, Reopen and sessions bring a window back with its own saved settings; ACF / CCF (Lag) results keep their own view.

## [0.4.0] - 2026-12-07

### Added
- **Markers stay on screen when scrolling** (U-13, as in SA). Scrolling the time axis (scroll bar, wheel / trackpad, middle-drag) keeps the V markers at their place on the screen: the signal slides under them, t1/t2 change and dT stays, so burst widths can be compared while browsing. Works in the sonogram and its Waveform strip, Harmonics, WF, ACF and CCF windows. Zooming does not move the markers; at the ends of the record the pair stops, keeping dT. Moves caused by scrolling are not Undo steps.
  - **Fixed marker:** right-click a V marker (its line or ▼ triangle, also on the time scale) to fix it: it turns red and keeps its time while you scroll, and a left drag moves the other marker. Mark the edge of one pulse, scroll to the next and set the other marker for a long, accurate dT. Right-click again to free it; a freed marker that is off screen (shown as a red mark at the window edge) returns to its place on the screen. Now in the sonogram too, not only in WF.
  - **Spectrum:** scrolling the frequency axis of a Spectrum window (wheel / trackpad, middle-drag) moves its Fl / Fu markers the same way: dF and their place on the screen stay, the pair stops at the ends of the spectrum; zooming and the full view do not move them.
  - **Option:** Options ▸ Markers stay on screen when scrolling (on by default, remembered). Off: the markers keep their times and move with the signal, as before.
- **Grab the markers at the top and right edges** (U-5 / U-13): the strip with the ▼ triangles at the top of the sonogram, Harmonics and WF plots works like the time scale (between the triangles: both V markers move; on a triangle: that one; elsewhere: a new pair), and the left (▶ triangles) and right edges of the sonogram plot like the frequency scale.

### Changed
- **Markers move only by their triangles** (U-13, as in SA: "you cannot move here, you must go to the triangles"). A single marker is moved by its ▼ (V, top of the plot) or ▶ (H, left edge) triangle or on a scale; a press on a marker line inside the plot now works like a press on the empty plot (a new rectangle / V / H pair) and the cursor there stays a crosshair. The same in the sonogram, Harmonics, WF (also the Sum / phase-detector H level lines: by their ▶ triangles) and Spectrum (Fl / Fu on the frequency scale); the Waveform strip has no triangles, so a drag there always sets a new V pair. Right-click on a line or a triangle still fixes / frees a V marker.
- **A fixed marker never moves by a drag**, also with Shift or ⌘ held.
- **Selections can start at the very edge of the sonogram again.** The 10-point edge bands act as scales only on a marker triangle or between the two markers of that axis; anywhere else a drag there draws a normal rectangle (for example from t = 0).
- **WF fixed marker after Reopen**: sessions save where the fixed WF marker was on screen, so a marker that is freed while off screen goes back to that place (older sessions: near the edge it left by). A wheel step that zooms and pans in the same frame now moves the WF markers by the pan part.
- **Remove DC offset** (U-1, GitHub issue #6). Subtracts the exact mean of the record. I/Q records have I and Q corrected separately. Only 0 Hz changes: no filter, no transient, no phase shift.
  - **Operation:** Tools ▸ Lower toolbar ▸ Remove DC offset (⇧⌘D) or the "DC" button at the end of the lower toolbar. The result opens in a new window, with Undo.
  - **Open file:** a "Remove DC offset" check box (off by default). Sessions and Reopen restore the same state.
  - **Info:** the Info overlay and Signal info show the removed offset, e.g. `DC = I -0.01, Q +0.02`.
  - **CLI:** `sa op dc`.
- **Large files: open a segment** (U-7, a step towards F-8). A file with more than 300 MB of sample data (WAV, raw / SDR, SigMF) opens through the **Open a segment** dialog instead of loading whole.
  - **Dialog:** Start and Duration in seconds with `hh:mm:ss.mmm` read-outs; Start / Previous / Next / End move by one duration; a bar of the whole file shows the segment (click or drag to move it). The default is the first segment of the largest duration that decodes into at most 600 MB of memory (cu8 and cf32 get the same duration); the size line shows the file bytes and the memory.
  - **Smaller files:** the **Segment…** button of the Open file explorer opens the same dialog.
  - **Reading:** only the segment is read, straight from its position in the file (also a channel, an I/Q pair, SigMF captures with headers inside the data).
  - **Window:** the title shows the segment (`name [00:10:00.000 + 00:05:00.000]`); time starts at 0; Info shows the segment's place and offset in the file.
  - **Sessions and Reopen** read the same segment; the source's fingerprint also hashes the segment's first and last 2^17 samples. Note: an older build opening such a session ignores the `segment` field and replays the whole file.
  - **CLI:** `--start` / `--duration` (seconds) for `sa info`, `sa sonogram` and `sa op`.
- **OFDM ▸ Channels: keys and zoom** (U-11, GitHub issue #6).
  - **Keys** (the pointer over the tab, no control focused, no modifier held): ←/→ select the previous / next channel, Home/End the lowest / highest one. A zoomed view scrolls to keep the selected channel visible, however it was selected (keys, click, matrix, modulation table); a new analysis over the same bins keeps the zoom.
  - **Zoom:** pinch or ⌘/Ctrl + wheel zooms the channels around the pointer, scroll pans (clamped); the spectrum and the channels × symbols matrix zoom together (over the matrix, the row under the pointer stays put). A scroll bar under the channel strip, a "show all channels" ✕ button, and a double-click on the channel strip shows all channels. A double-click in the spectrum still selects the lowest channel.
  - **Bin numbers** of the channels under the strip when they fit (hidden when they would overlap).
  - **Fix:** leaving an OFDM number field (LS, timing, backoff, Virtual shift, Calculator K and Find CT fields) with Esc or a click elsewhere no longer rounds its value to the digits shown; while edited, the field shows the full precision.
- **Options ▸ Theme and Bright icons** (U-12, GitHub issue #6). Theme: System (the default), Light or Dark, applied at once. Bright icons: brighter, slightly bolder toolbar buttons in every window, in both themes. Both are remembered in settings.json (older files load with System / off). `--theme light|dark` still wins for one run and is not remembered; `--bright-icons` does the same for Bright icons.
- **Waveform strip under the sonogram** (U-8, GitHub issue #6): a **Waveform** check box right of HRes, before Info (off by default) shows the samples under the sonogram on the same time axis, with the same scrolling and zoom.
  - **Markers:** drag in the strip to set or move the V markers, shared with the sonogram (one Undo step); a double-click turns the window's markers off / on.
  - **Drawing:** the real samples, min/max-decimated when zoomed out; I/Q as |I+jQ| by default, or I and Q (right-click). Drag the top edge to change the height.
  - **Sessions** keep the check box, the height and the I/Q choice. The strip replaces the old overview strip of View ▸ Waveform strip.
- **Sinc interpolation in time plots** (U-9): the WF, the Waveform strip, the FSK trace and the OFDM review draw the Whittaker–Shannon reconstruction (Kaiser-windowed sinc, ±32 samples, through every sample, mirrored at the ends of the record) when a sample is 4 points wide or more; |I+jQ| from the interpolated I and Q. Display only.
- **Zoom: full reset (✕)** in every window with a zoom (U-3): WF, Spectrum (replaces "Full"), AOF, FSK demodulator, OFDM triangle and review; the sonogram and Harmonics windows already had it.

### Changed
- **The Info overlay is off by default** in sonogram, Harmonics and WF windows (also ACF, CCF and phase-detector results); tick **Info** (⌘I) in a window to show it. **Options ▸ Info by default** On turns it on in every sonogram window and in new Harmonics and WF windows, and is now remembered between runs (`settings.json`; older files load as Off). Sessions still restore each window's own Info state and no longer change Info by default. Screenshot mode: `--show info-overlay` turns Info by default on for that run.
- **One wheel and trackpad behaviour in every plot** (U-10, GitHub issue #6): scroll (vertical or horizontal) pans along X, pinch or ⌘/Ctrl + wheel zooms X around the pointer, ⌥/Alt + wheel zooms Y where a plot has one. Panning stays inside the signal (the sonogram keeps SA's black area past the end). VMW keeps its X axis (the wheel moves through the file); the FSK level display zooms by octaves of bits per pixel. Before, the WF, Spectrum, AOF, FSK and OFDM plots each behaved differently.
- **Double-click in a plot hides that window's markers in every window with markers** (U-2): sonogram, Harmonics (q), WF (V markers) and Spectrum (Fl/Fu); a second double-click in the same window brings them back; other windows keep theirs; a clear is one Undo step. Before, only the sonogram did it. A **double-click on a scale** now gives the full view (the Spectrum, AOF and OFDM review plots used to reset on a double-click anywhere).
- **Drag on a scale** (U-5): between the two markers moves both, on a marker moves only that one, elsewhere starts a new pair. Time and frequency scales of the sonogram and Harmonics windows, and the frequency scale of the Spectrum window. Undo works as for any marker move.
- **One mouse-cursor rule in every plot window** (U-14): crosshair where a click or drag sets markers, resize on V / H marker and level lines (and while dragging one), grab between two markers on a scale (a drag moves both) and grabbing while moving a pair or panning, "not allowed" on a locked (red) marker, a pointing hand on clickable items. The sonogram and its Waveform strip use the same rule (grab on the top / right bands between the markers, "not allowed" on the fixed marker and its edge mark). Now also in the WF window (ACF, CCF, phase detector, Sum H markers, the top band between the triangles, the locked marker's edge mark), Spectrum (Fl/Fu and the frequency scale), FSK/MFSK levels and trace, VMW, OFDM (triangle, channel spectrum and strip, matrix) and PhasePlane (carrier peaks, angle markers).
- **Derived windows keep the view** (U-4): the result of an operation opens with the source window's time span when it has the same duration (a resampled result: the same seconds), and with its frequency zoom when the operation does not move frequencies.
- **More visible scroll bars and frames** (U-6): light green handle with an outline and grip marks, at least 18 points long; the sonogram's scroll bar is 16 points high; window frames are 4 points wide (still in the colour of their file).
- **Toolbar icons in the light theme** (U-12): the grey icons (⊘, stop playback, zoom back) are dark on the light face, and disabled icons are lighter than enabled ones (they used to be darker).
- **WinF in SA's order:** Kaiser 8, Kaiser 6, Kaiser 4, Hamming, Triangular, None, then Hann, Blackman, Blackman-Harris, Flat-top. "Kaiser b" still sets any β.
- **Minimum Rust version is now 1.95** (`rust-version` in `Cargo.toml`, README). egui / eframe 0.37 already required it; the old value 1.85 was wrong. The clippy lints that the new MSRV enables (`is_multiple_of`, `as_chunks`, collapsible `if let` chains) are fixed; no behaviour change.
- **Dependencies:** `url` 2.5.9 and `zbus_xml` 5.2.1 (with `zvariant` 5.15, `zbus_names` 4.3.5); the duplicate `quick-xml` 0.38 is dropped (0.41 is used).

### Fixed
- **Phase-detector traces are no longer saved as garbage in integer formats.** A document whose values are frequencies in Hz (phase-detector output and its Copy / LPF) used to be clamped to ±1 when saved as 16-bit PCM WAV or int16 RAW. Save As now disables those formats for such a document (float formats stay available), and `sa op --format wav-pcm16 | raw-i16` refuses with "This trace holds frequency in Hz … Save it as 32-bit float." The check sits in the shared writer layer (`sa-io`), so every path is covered; float export is unchanged.

## [0.3.1] - 2026-12-07

### Added
- **SA-style window management** (G-10, GitHub issue #5).
  - **Windows menu:** Cascade, Tile, Tile horizontally, Tile vertically, Arrange icons, Minimize all, Restore all, Pop out / Dock window, and a list of the open windows to bring one to the front.
  - **Options ▸ New windows:** Maximized (default) or Cascaded; remembered between runs.
  - **Floating windows:** the Pop out button in a window's title bar moves it into its own window (another monitor); Dock puts it back. Sessions remember floating windows and where they were.
  - **Colours per file:** every opened file and all windows made from it share a frame colour (colour-blind-friendly palette), also shown in the History panel. Options ▸ Colour windows by file turns it off.
  - **Screenshot mode:** `--layout cascade|tile|tile-h|tile-v|minimize`, `--new-windows`, `--theme light|dark`.

### Changed
- **Kaiser 4 / 6 / 8 in the sonogram** use SA's own I0 series (truncated after x^20, with SA's divisor), for bit-level agreement with SA (#4). The difference from the exact window is at most 6e-4 (0.006 dB).

### Fixed
- **A window no longer gets a few points shorter** each time it is restored after Maximize or Collapse.
- **A wide sonogram toolbar no longer widens its window** over a tiled neighbour: the Fl / Fu fields wrap to the next row.

## [0.3.0] - 2026-12-06

### Added
- **SigMF support** (F-11). Open `.sigmf-meta` / `.sigmf-data` pairs and `.sigmf` archives directly, with no parameter dialog.
  - **Datatypes:** every SigMF datatype (complex and real; f64, f32, i32, i16, i8, u32, u16, u8; little and big endian).
  - **Recordings and channels:** multi-channel recordings, with a Recording / Channel picker in the Open file window.
  - **Metadata shown:** centre frequency, date/time, description, author, captures, annotations, and every extension key (in a collapsible "Metadata" section).
  - **Save As SigMF:** writes `cf32_le` / `rf32_le` and keeps the operation history in the `sa:meta` namespace.
  - **RF centre frequency:** follows the operations. Copy, filters and resampling keep it; shifts move it; inversions drop it.
  - **CLI:** `sa info`, `sa preview`, `sa sonogram`, `sa op --format sigmf`, `sa gen --format sigmf`, `--recording`, `--channel`.
  - **Large files:** decoded in parallel (a 1.8 GB `ci16` recording opens in about 3.5 s).
- **Shift & resample to H band** (T-24). The band between the H markers fills the whole result, with the lower marker at the bottom edge. Real input gives a real result at SR = 2Δ; I/Q input gives I/Q at SR = Δ. Available as the last button of the lower toolbar, ⇧⌘R, and `sa op shift-resample`.
- **Colour control** at the right of every sonogram:
  - a dB scale with a histogram of the visible levels;
  - draggable Top / Bottom lines;
  - Auto (or double-click) for automatic levels;
  - a right-click palette menu: SA, Gray, Viridis, Inferno, Green.
- **Select both marker pairs in one drag.** A left-drag in the sonogram sets the V and H markers to the dragged time × frequency rectangle.
- **Odd X^N powers:**
  - PhasePlane ISD N from 1 to 32, as in SA;
  - n-Ary 3, 5, 6, 7;
  - automatic X^N search tries N = 2, 3, 4, 6, 8, 12, 16 (PSK-3 and PSK-6 are recognised).
- **Triangular window** in WinF.

### Changed
- **Sonogram levels use SA's scale:** 20·log10(|X|/N + 1) on the 16-bit scale, where 0 dB is silence and about 96 dB is 16-bit full scale. This applies to the display, the automatic levels, the cursor read-out, `sa sonogram` and `sa preview`. `sa sonogram --scale dbfs` gives the old scale.
- **Sonogram windows are symmetric**, as in SA.
- **HRes is SA's method:** a sharpening filter along frequency, computed in the background over the real neighbouring bins, with no edge brightening. (#4)
- **Smoother sonogram at low SizeFFT** (#1). A stretched sonogram is drawn with bicubic interpolation; when compressed, the maximum is kept.
- **Time scale as in SA:** one FFT column per screen point. Changing SizeFFT or Shear changes the visible time span, and the scroll bar moves through the signal. The area past the end of the signal is black.
- **SizeFFT and Shear lists match SA:**
  - SizeFFT 64 … 16384, plus 32768 / 65536;
  - Shear Size … Size/64.
- **Harmonics (q) window:** the Info overlay shows each value both on the X^N axis and as the original frequency (e.g. `Fc = 0 → 1750`), and the axis is labelled N·(f − carrier).
- **Explorer quick view** uses the SA level scale.

### Fixed
- **Windows: silent crash at start-up on some Intel integrated graphics** (#3). The Intel Vulkan driver (`igvk64.dll`) crashed while the GPU was being initialised. Windows now uses DirectX 12, with OpenGL as a fallback. Set `WGPU_BACKEND=vulkan` (or `dx12` / `gl`) to override.
- **Bright red sonogram after resampling up.** The automatic level is now taken from the original band. The fix also covers copies of the result and files saved and reopened.
- **X^N automatic search:**
  - QPSK with I/Q imbalance is no longer taken for BPSK at 0 Hz;
  - a genuine carrier at 0 Hz on I/Q with an echo channel is no longer rejected;
  - MSK with a tight H band is no longer reported as BPSK.
- **Sc in the Harmonics window** no longer shows 0 before the first measurement.
- **Undo** no longer records automatic level changes as edits.

## [0.2.0] and earlier

See the [GitHub releases](https://github.com/7ingsong/SignalsAnalyzer/releases).

[0.5.0]: https://github.com/7ingsong/SignalsAnalyzer/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/7ingsong/SignalsAnalyzer/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/7ingsong/SignalsAnalyzer/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/7ingsong/SignalsAnalyzer/compare/v0.2.0...v0.3.0
