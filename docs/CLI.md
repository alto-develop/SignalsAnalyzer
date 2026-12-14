# `sa` command-line reference

`sa` is the command-line companion of the desktop application. It uses the same analysis
code as the app (the same operations, measurements, demodulators and OFDM module), so a
result from the CLI matches the result from the corresponding window. It never modifies its
input files, and it refuses to write an output over an input.

Every subcommand has `--help` with the full list of options:

```sh
sa --help
sa demod --help
```

The examples below build on each other: run them in order in an empty directory and every
command has its input. All input signals are synthetic and made with `sa gen`.

## Contents

* [Common options](#common-options)
* [Files: info, preview, raw I/Q](#files-info-preview-raw-iq)
* [Generator](#generator)
* [Sonogram](#sonogram)
* [Operations](#operations)
* [Measurements: Br and carrier](#measurements-br-and-carrier)
* [PSK/QAM: Harmonics, PhasePlane, ISD](#pskqam-harmonics-phaseplane-isd)
* [FSK/MFSK](#fskmfsk)
* [Bit streams](#bit-streams)
* [OFDM](#ofdm)
* [CSV and JSON output](#csv-and-json-output)
* [Sessions](#sessions)

## Common options

| Option | Meaning |
|---|---|
| `--t A:B` | V markers: the time interval in seconds |
| `--f LO:HI` | H markers: the frequency band in Hz |
| `--channel N` | WAV channel to load (0 = L) |
| `--iq` | Load a stereo WAV as I/Q (RAW: interleaved I/Q) |
| `--raw` | Read the file as headerless samples (SA's "Use options"); implied by `--type` and by a raw extension |
| `--type T` | RAW sample type: `u8 i8 i16 u16 i24 i32 u32 f32 f64`, or the I/Q types `cf32 cf64 cs16 cs8 cu8` (imply `--iq`) |
| `--raw-sr HZ` | RAW sample rate (default: from the file name or the sidecar, else 8000) |
| `--endian little\|big` | RAW byte order |
| `--data-start BYTES`, `--prescale X` | SA's Data start and pre-scaler |
| `--raw-channels N`, `--raw-channel K` | Multi-channel RAW data: number of channels, channel to load |
| `--recording K` | SigMF archive (`.sigmf`): the recording to read, 1-based (default 1) |
| `--start S`, `--duration S` | `sa info`, `sa sonogram`, `sa op`: read only this segment, in seconds (without `--duration`: to the end of the file, at most 600 MB of decoded samples, with a note). Without either option the whole file is read, whatever its size; there is no 300 MB limit and no segment dialog in the CLI |
| `--json` | Print the result as JSON (most analysis commands) |
| `--format text\|json\|csv` | Output format of the result tables (see [CSV and JSON output](#csv-and-json-output)) |

Raw files are recognised by their extension (`.cf32 .cs16 .cs8 .cu8 .raw .iq .bin .dat .pcm
.sigmf-data`). The format and the sample rate are taken from a Save As sidecar
(`<file>.json`) or from SDR file-name hints (`_48000SPS`, `2.4Msps`, `_10845000HZ`,
`_14485kHz`, gqrx names) unless given explicitly. Other files without a RIFF header are
refused with a hint to use `--raw`.

## Files: info, preview, raw I/Q, SigMF

```sh
sa gen qpsk --freq 1800 --baud 600 --dur 10 --amp 0.3 --add-tone 3000:0.1 --snr 25 -o q.wav
sa info q.wav                     # format, chunks, duration, peak / RMS per channel
sa preview q.wav -o p.png         # the explorer's quick preview (bounded, strided read)
```

`sa preview` reads at most `--budget-mb` of the file (multi-GB recordings preview at once)
and prints the detected format, the envelope peak and the strongest line; `-o` writes the
quick sonogram as a PNG.

Raw I/Q recordings:

```sh
sa gen qpsk --complex --sr 48000 --freq 5000 --baud 2400 --dur 2 --format raw-i16 -o rec.cs16
sa info rec.cs16 --type i16 --iq --raw-sr 48000
sa gen qpsk --complex --sr 48000 --freq 5000 --baud 2400 --dur 2 --format raw-f32 -o rec_48000SPS.cf32
sa info rec_48000SPS.cf32         # rate from the file name (and the sidecar written by gen)
```

A file name such as `SDRuno_20251021_071515Z_14485kHz.wav_10845000HZ_48000SPS.cf32` gives
the sample rate (48000) and the centre frequency (the last frequency token, 10845000 Hz); a
`kHz` / `MHz` token is never taken as the sample rate.

SigMF recordings are read by their metadata — every command accepts the `.sigmf-meta`, the
`.sigmf-data` (when its `.sigmf-meta` is next to it) or a `.sigmf` archive:

```sh
sa gen qpsk --complex --sr 48000 --freq 5000 --baud 2400 --dur 2 --format sigmf -o rec.sigmf-meta
sa info rec.sigmf-data            # datatype, rate, centre frequency, date, annotations, extension keys
sa sonogram rec.sigmf-meta -o s.png
sa info set.sigmf --recording 2   # the second recording of an archive
sa info multi.sigmf-meta --channel 1   # channel 2 of a multi-channel recording (0-based)
```

`sa info` of a SigMF file lists the annotations and, for each with both frequency edges, its band
relative to the centre, the width and a sanity check: the mean power in the band against the mean
power of the neighbouring bands of the same width (`in-band +10.0 dB vs outside`, from an averaged
spectrum of the annotated time span of channel 1, at most its first 2^20 samples; at most 50
annotations). The application draws the annotations on the sonogram and the Spectrum
(`signals-analyzer --no-annotations` hides them).

All SigMF datatypes are read (`cf64 cf32 ci32 ci16 ci8 cu32 cu16 cu8` and the real `r…`
types, `_le` / `_be`); integers are scaled to ±1, unsigned types are offset binary. Invalid
metadata (no `core:datatype` or `core:sample_rate`, an unknown datatype, a data size that is
not a whole number of samples) stops with a message saying what is wrong. Data options
(`--type`, `--raw`…) read a `.sigmf-data` as plain RAW instead.

## Generator

`sa gen KIND` writes a test signal (the app's **File ▸ Generate signal...** dialog has the
same settings). Kinds: `tone noise psk qam bpsk qpsk psk8 qam16 pi4-dqpsk msk gmsk fsk c4fm
gfsk ofdm pseudo-ofdm`. Useful options: `--sr`, `--freq`, `--baud`, `--dur`, `--snr` (full-band
SNR, not Es/N0), `--amp`, `--complex`, `--order`, `--pulse rect|rrc|gauss` with `--alpha` /
`--bt`, `--shift`, `--levels`, `--h`, `--multipath`, `--oqpsk`, `--doppler`, `--add-tone
FREQ:AMP`, `--seed`, `--format pcm16|f32|raw-f32|raw-i16|sigmf`. OFDM: `--preset
windrm|mil39|cis12|drm|test2` with overrides (`--channels`, `--lu`, `--lg`, `--fd`,
`--first-bin`, `--modulation`, `--pilots`, `--pilot-boost`, `--sync-every`, `--offset`,
`--at-fd`).

```sh
sa gen bpsk --sr 8000 --freq 1800 --baud 300 --dur 5 --snr 20 -o bpsk.wav
sa gen qam16 --pulse rrc --freq 1800 --baud 1200 --dur 8 --snr 25 --multipath -o mp.wav
sa gen c4fm --sr 48000 --freq 12000 --dur 3 -o c4fm.wav
sa gen gfsk --h 0.65 --bt 0.5 --freq 1500 --baud 500 --dur 3 -o gfsk.wav
sa gen ofdm --preset windrm --sr 8000 --dur 20 --snr 25 --format f32 -o w.wav
```

## Sonogram

```sh
sa sonogram q.wav -o q.png --fft 1024 --hop 256 --win kaiser --image 50 --palette sa
```

Windows: `kaiser` (with `--beta`), `hann`, `hamming`, `blackman`, `blackman-harris`,
`flattop`, `triangular`, `rect`. Palettes: `sa`, `gray`, `viridis`, `inferno`, `green`. Levels are on SA's
scale `20·log10(|X|/N + 1)` (0 dB = silence, ≈ 96 dB = 16-bit range; `--scale dbfs` for 0 dBFS =
full-scale tone). Top and the range (`--image`) are automatic, as in the app's colour control,
unless `--top DB` / `--image DB` are given. `--hres` applies SA's HRes (sharpening along
frequency).

## Operations

`sa op NAME FILE -o OUT` applies one of the app's operations and writes the result (with the
operation recorded in the file's metadata). `--format wav-f32|wav-pcm16|raw-f32|raw-i16|sigmf`
chooses the output (a frequency trace in Hz, such as `phase-detector` output, is refused in
`wav-pcm16` / `raw-i16`: use a float format): `sigmf` writes `OUT.sigmf-meta` + `OUT.sigmf-data` (`cf32_le` / `rf32_le`,
SigMF 1.2.0, the operation in the `sa:meta` extension key; for a SigMF source, the RF centre frequency (`captures[0] core:frequency`) follows the operations: kept by Copy, the filters, Remove rectangle, Limiter, Derivative, Resample, LPF / HPF / RRC; moved by Shift, Shift band down, Shift & resample and I/Q → Real (an RF component stays at its RF); dropped by the inversions, Correction of BR and the detectors). Operations: `filter`, `remove_band`,
`remove_rect`, `shift_down`, `shift_down_inv`, `invert`, `iq_to_real`, `limiter`,
`derivative`, `copy`, `resample`, `shift`; `envelope`, `mfsk_clock`, `acf`, `ccf`,
`correct_br`, `shift_resample`, `lowpass` / `highpass` (`--param fc=...`, `--param cycles=...`),
`rrc` (the WaveForm RRC filter: zero-phase root-raised-cosine matched filter, `--param br=...`
(default: the document's Br), `--param alpha=...` (0.05…1, default 0.5)),
`phase_detector`, `isd_correct`, `double_half_wave` (alias `dhw`), `remove_dc` (alias `dc`).
Dashes and underscores are
interchangeable. Further parameters are given as `--param KEY=VALUE` or as bare `KEY=VALUE`
arguments.

```sh
sa op filter q.wav --f 1500:2100 -o filtered.wav
sa op resample q.wav --sr 8061.58 -o r.wav          # fractional SR, kept in the saSR chunk
sa op envelope q.wav --f 1200:2400 -o env.wav
sa op correct-br q.wav --param measured=2373 --param nominal=2400 -o c.wav
```

`shift --hz DF` shifts the spectrum, `shift_down` / `shift_down_inv` move the H band down to
just above 0 Hz. `shift_resample` makes the H band fill the whole axis: real input → real
at SR = 2·⌈Δf⌉ with the band at 0…Δf, I/Q → I/Q at SR = ⌈Δf⌉ with the lower marker at −SR/2:

```sh
sa op shift-resample q.wav --f 1500:2100 -o band.wav      # real, 1200 Hz, band 0…600 Hz
```

`dc` (Remove DC offset) subtracts the exact mean of the whole record (a compensated `f64`
sum; I and Q separately with `--iq`). Only 0 Hz changes. The removed offset is printed in the
`Op:` line as `"dc": [mean]` or `"dc": [I, Q]`:

```sh
sa op dc rec.wav -o rec_nodc.wav
sa op dc iq.wav --iq -o iq_nodc.wav
```

## Measurements: Br and carrier

`sa measure freq|adp|spectrum FILE`:

```sh
sa measure adp q.wav --f 1200:2400                  # Br from both clock detectors
sa measure adp q.wav --f 1200:2400 --t 1:9 --json
sa measure freq env.wav --f 580:620                 # clock line of the envelope -> Br
sa measure spectrum env.wav --fft 65536 --avg max --peaks 5 --csv s.csv
```

`measure spectrum` options: `--fft` (up to 1048576), `--zero-pad`, `--win`, `--overlap`,
`--avg mean|max`, `--peaks N`, `--csv FILE` (the whole spectrum as `freq_hz,level_db`).
`measure adp` takes `--br-range LO:HI` to limit the candidates.

## PSK/QAM: Harmonics, PhasePlane, ISD

```sh
sa harmonics q.wav --auto --f 1000:2600             # X^N: n-Ary, Fc, Br from the sidelines
sa demod psk q.wav --fc 1800 --br 600 --n-ary 4 --bits b.txt --bits-format hex --differential
sa demod qam mp.wav --fc 1800 --br 1200 --qam 16 --isd mode=am
```

`sa harmonics` also takes `--n N` (a single power) and `--q-carrier HZ` (the app's Harmonics
window "(q)" signal).

`sa demod psk|qam` options: `--fc`, `--br`, `--n-ary` (1 = carrier PLL off), `--qam
16|32|64`, `--rrc ALPHA|off`, `--pll slow|medium|fast`, `--no-clock`, `--clock-phase`,
`--phase` (exact phase tune, degrees), `--offset off|on|auto` (OQPSK), `--no-afc`, `--pi4-dqpsk`,
`--differential`, `--swap-iq`, `--bits FILE` with `--bits-format bin|bytes|hex|symbols`.

`--isd KEY=VALUE` runs the ISD corrector first and then demodulates the corrected signal (the
PhasePlane's Auto ×N, then Start with Corr-ON). Keys: `mode=am|xn|both` (default `xn`),
`degree=N` (4), `steps=N` (5), `blocks=N` (30), `taps=N` (21), `improved=0|1` (1),
`training=N` symbols (20000).

The corrector can also write its output as a new file. The output is I/Q at 8 samples per
symbol and already re-timed, so demodulate it with clock sync and RRC off:

```sh
sa op isd-correct mp.wav -o eq.wav mode=am br=1200 carrier=1800 constellation=qam16
sa demod qam eq.wav --iq --fc 0 --br 1200 --rrc off --no-clock
```

## FSK/MFSK

A typical MFSK chain: copy the fragment, move the band down, resample, measure Br, run the
phase detector, count the frequencies and demodulate.

```sh
sa gen fsk --sr 24000 --freq 9000 --levels 8 --shift 100 --baud 100 --dur 12 --snr 20 -o m.wav
sa op copy m.wav --t 1:11 -o c1.wav
sa op shift_down c1.wav --f 8500:9500 -o c2.wav
sa op resample c2.wav --sr 4000 -o c3.wav
sa measure adp c3.wav --f 0:1200
sa op phase-detector c3.wav --f 0:1200 br=100 -o pd.wav   # output in Hz, LPF 1.5·Br
sa count-freqs pd.wav --lo 200 --hi 900                   # grid size N and Δf
sa demod mfsk pd.wav --levels 8 --lo 200 --hi 900 --bits b8.txt --bits-format symbols
```

The phase detector switches on its automatic LPF when Br is known (`br=`, or the file's
metadata): Gaussian, −6 dB at 1.5·Br for MFSK, at Br for n-Ary 2. `fc=...` sets the cut-off,
`lpf=off` disables it.

FSK-2 (`--threshold`, `--invert`, `--differential` are optional):

```sh
sa gen fsk --sr 8000 --freq 1800 --levels 2 --shift 300 --baud 100 --dur 10 --snr 20 -o f2.wav
sa op phase-detector f2.wav --f 1550:2050 br=100 -o pd2.wav
sa demod fsk2 pd2.wav --lo 1650 --hi 1950
sa demod fsk2 pd2.wav --lo 1650 --hi 1950 --threshold 1800 --invert --differential --bits f2bits.txt
```

C4FM with the APCO-25 bit map, and the double half-wave detector (`--rectify`: decisions on
the folded levels |x − centre|):

```sh
sa op phase-detector c4fm.wav --f 9000:15000 br=4800 -o c4fm_pd.wav
sa demod mfsk c4fm_pd.wav --levels 4 --lo 10200 --hi 13800 --map apco25 --bits d.txt
sa demod fsk2 c4fm_pd.wav --rectify --rect-centre 12000 --lo 600 --hi 1800
```

Count freqs snaps each marker to the nearest line of the histogram within 25 % of that
line's spacing (a weak extreme channel outside the strong lines counts too) and prints the
snapped values (`markers snapped to the lines: …`; JSON `markers` and `markers_given`). A
marker with no line near it is an error that names the marker, its value and the nearest
line; a histogram without distinct lines (a noisy discriminator output) says so. Peaks
weaker than 10 % of the median line are not lines (only weak lines between channels). When
the only occupied channels are split pairs at both ends (`0, 1, N−2, N−1`) it warns
`looks like FSK-2 with split tones (shift X Hz)` (JSON `split_fsk2_shift`, else null).

AOF (approximation by one frequency): points, the tones and their spacing, the recommended
block length. `--block` and `--step` set L and S in samples, `--hist` prints the histogram.
The quality threshold of the histogram is adaptive: 0.8, relaxed to 0.7, 0.6, 0.5 while fewer
than a quarter of the blocks reach it (wide-band MFSK, blocks near the symbol length); the
`Quality:` line (JSON `min_quality`, `auto_quality`, `quality`) shows the value used.
`--min-quality Q` sets a fixed threshold:

```sh
sa aof f2.wav --f 1400:2200 --t 0.5:4.5
sa aof f2.wav --f 1400:2200 --t 0.5:4.5 --block 11 --step 3 --hist --json
sa aof f2.wav --f 1400:2200 --min-quality 0.9            # fixed threshold
```

`count-freqs --from-aof` does AOF and Count freqs in one step on the recording (real or
I/Q): AOF in the `--f` band, the phase detector on the same band and fragment (`--t`), and
Count freqs of its output with AOF's extreme tones as the markers (snapped to the lines). The
report has AOF's tones, spacing and grid, the phase detector's LPF and the Count freqs grid
N and Δf. Br (`--br`, else the file's) sets AOF's block (⅓ symbol) and the LPF; without it
the LPF follows an upper bound of Br from AOF's minimum element, printed as `Br ≤ … Bd`.
The default 2 ms block limits that bound, so when the element is shorter than 3 blocks AOF
is rerun once with a block of ⅓ the element; the rerun is used only when it is not
block-limited itself. `--json` gives the bound as `phase_detector.lpf_br_upper_bound` and
the block as `lpf_br_block` (`phase_detector.br` is the given Br, else null). The phase
detector gets AOF's N-ary only when the AOF grid has exactly as many channels as tones.
When AOF finds exactly 2 tones the report is `FSK-2, shift X Hz: no grid to count` (exit 0;
`--json`: `{ok: true, aof, fsk2: {tones, shift}, count_freqs: null}`).
`--block` and `--min-quality` are AOF's; `--json` prints
`{ok, aof, phase_detector, count_freqs}`, `--format csv` the grid:

```sh
sa count-freqs m.wav --from-aof --f 8500:9500 --t 1:11 --br 100
sa count-freqs m.wav --from-aof --f 8500:9500 --json
```

GMSK / MSK / GFSK helper: the modulation index h, the shift and B·T from a phase-detector
output (binary FSK only):

```sh
sa gen gmsk --sr 8000 --freq 1500 --baud 500 --bt 0.3 --dur 5 --snr 30 -o gmsk.wav
sa op phase-detector gmsk.wav --f 1000:2000 br=500 -o gmsk_pd.wav
sa fsk-params gmsk_pd.wav --br 500
```

## Bit streams

```sh
sa bits view b.txt --width 120
sa bits view b.txt --width 120 --pattern 0x5575F5 --format hex
sa bits search b.txt --pattern 0x5575F5 --errors 1
```

`bits view` prints the raster with suggested row widths; `--pattern` highlights a sync word.
`bits search` finds a sync word with an error tolerance. The input format (`--format
text|hex|bytes`) is guessed if not given.

## OFDM

```sh
sa ofdm find-ct w.wav --f 200:2900                  # correlation triangle: LU, LG, LS, Br, K
sa ofdm find-ct w.wav --f 200:2900 --min-br 10 --max-br 250 --symbols 40 --json
sa ofdm adp w.wav --lu 171 --lg 42 --ls 213 --shift-out opt.wav
sa ofdm k-list w.wav --br 37.4957 --shift 46.869 --resample 1 -o fd.wav
sa ofdm channels fd.wav --lu 172 --lg 43 --bin 20 --relative
sa ofdm channels fd.wav --lu 172 --lg 43 --bin 20 --relative --auto
sa ofdm calc --shift 200 --br 120 --n 12
```

* `find-ct`: the 2-D LS/LU search of the correlation triangle, results sorted by Am.
* `adp`: the exact Br, fractional LU, frequency offset, the channel count and whether the
  triangle is positive; `--shift-out` writes the signal shifted to the optimal position.
* `k-list`: the List of K with the Magic K references; `--resample N -o FILE` resamples the
  signal to the Fd of row N (Fd = LS·Br).
* `channels`: the channel analysis at Fd (pilots, model A/B/C, modulation per channel);
  `--auto` finds the pilots.
* `calc`: the Shift / Br / K calculator.

Pseudo-OFDM (multi-tone signals without a cyclic prefix, such as MT63):

```sh
sa gen pseudo-ofdm --sr 8000 --freq 500 --tones 64 --shift 15.625 --baud 10 --dur 10 --format f32 -o mt63.wav
sa ofdm pseudo mt63.wav --f 300:1700 --min-br 3 --max-br 40
```

## CSV and JSON output

`--format text|json|csv` prints the table that the app's **Export CSV...** button writes
(byte-identical): `measure freq|adp|spectrum`, `aof` (`--table points|histogram|tones`),
`count-freqs`, `ofdm find-ct` and `ofdm channels`. CSV is RFC 4180 with LF line ends, UTF-8
without BOM, a dot as the decimal separator.

```sh
sa measure adp q.wav --f 1200:2400 --format csv > adp.csv
sa ofdm find-ct w.wav --f 200:2900 --format csv > ct.csv
sa aof f2.wav --f 1400:2200 --t 0.5:4.5 --table tones --format csv
```

**Exit status.** Every command exits with 1 when it fails, whatever the output format: with
`--json` (or `--format json`) the JSON is still printed on stdout when the command has one for
the failure (`sa count-freqs` prints `"ok": false` and the `error`), and the message goes to
stderr. A result that is valid but empty (ADP without a clock line, Find CT without a
triangle) is not a failure and exits with 0.

## Sessions

`sa session info FILE.sasession` lists the sources (with their fingerprint check), the
documents with their operations and the windows of a session saved by the app. `sa session
replay` re-runs the operation chain from the sources and writes the derived signals (32-bit
float WAV with the operation in the `saOP` metadata) to a directory. See `sa session --help`.
