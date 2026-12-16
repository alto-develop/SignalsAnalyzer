//! `sa` — headless command-line interface to Signals Analyzer operations.

mod fsk_cmd;
mod ofdm_cmd;
mod session_cmd;

use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use sa_core::Samples;
use sa_io::{
    ChannelSelection, Endianness, RawFile, RawFormat, SampleType, WavFile, WavSampleFormat,
};

#[derive(Debug, Parser)]
#[command(name = "sa", version, about = "Signals Analyzer command-line tools")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print format information, duration, sample rate and peak/RMS per channel.
    Info(InfoArgs),
    /// Quick preview of a whole file, as in the app's Open file explorer: the detected format
    /// (WAV header, or the guessed data format), a bounded strided read (multi-GB files read
    /// at most --budget-mb), the envelope peak, the strongest line and optionally the quick
    /// sonogram as a PNG. RAW options (--type, --raw-sr, --data-start, --prescale…) are SA's
    /// "Use options".
    Preview(PreviewArgs),
    /// Signal generator (GEN-1, the OCG equivalent): a test signal into a WAV or RAW file;
    /// the app's File ▸ Generate signal… dialog has the same settings.
    Gen(GenArgs),
    /// Render a sonogram PNG (same STFT and palettes as the app).
    Sonogram(SonogramArgs),
    /// Apply an operation (same as the app's toolbars) and save the result. Operations:
    /// filter, remove_band, remove_rect, shift_down, shift_down_inv, invert, iq_to_real,
    /// limiter, derivative, copy, resample, shift; envelope, mfsk_clock, acf, ccf,
    /// correct_br (--param measured=… --param nominal=…), lowpass / highpass
    /// (--param fc=… [--param cycles=…]), rrc (--param br=… [--param alpha=…]: the WF RRC
    /// filter, zero-phase), phase_detector, isd_correct, double_half_wave
    /// (alias dhw: full-wave rectifier of a real detector output, for the clock line).
    Op(OpArgs),
    /// Measurements on the selection: Measurement of Freq (freq), ADP baud rate (adp), averaged
    /// spectrum with peak list (spectrum).
    Measure(MeasureArgs),
    /// Involution / Harmonics (H-1…H-3): spectrum of the selection raised to the power N, the
    /// carrier from its line N·Fc, the sidelines N·Fc ± Br; --auto suggests n-Ary.
    Harmonics(HarmonicsArgs),
    /// Demodulators: PhasePlane (P-10…P-24) PSK or QAM with carrier PLL, clock recovery and
    /// RRC; FSK-2 (D-1…D-4) and universal MFSK (D-10…D-14) on a discriminator output (phase
    /// detector) with auto phase sync. Writes the bit stream (E-3).
    Demod(DemodArgs),
    /// AOF — approximation by one frequency (A-1…A-4): points, histogram tones and spacing,
    /// recommended block length.
    Aof(fsk_cmd::AofArgs),
    /// Count freqs (D-22): grid size N (4…400) of an MFSK discriminator output between two
    /// markers on the extreme channels (Δf when the file is in Hz).
    CountFreqs(fsk_cmd::CountFreqsArgs),
    /// GMSK / MSK / GFSK helper (D-31): modulation index h, shift and B·T from a
    /// phase-detector output and Br.
    FskParams(fsk_cmd::FskParamsArgs),
    /// Bit stream viewer (D-30): raster with suggested row widths, sync word search.
    #[command(subcommand)]
    Bits(fsk_cmd::BitsCmd),
    /// OFDM module (M6): find-ct, adp, k-list, calc, channels, pseudo.
    #[command(subcommand)]
    Ofdm(ofdm_cmd::OfdmCmd),
    /// Sessions (E-5): `info` lists the sources, documents and windows of a .sasession file;
    /// `replay` re-runs its operation chain and writes the derived signals.
    #[command(subcommand)]
    Session(session_cmd::SessionCmd),
}

#[derive(Debug, Args)]
struct HarmonicsArgs {
    /// Input file (WAV, or any file with --raw).
    file: PathBuf,
    #[command(flatten)]
    raw: RawArgs,
    /// WAV channel to load (0 = L); ignored with --iq.
    #[arg(long, default_value_t = 0)]
    channel: u16,
    /// Power N.
    #[arg(long, default_value_t = 4)]
    n: u32,
    /// Try N = 2, 3, 4, 6, 8, 12, 16 and suggest n-Ary (smallest N with a clear line).
    #[arg(long)]
    auto: bool,
    /// Known Br (Bd, e.g. from `sa measure adp`): spacing of the sidelines N·Fc ± Br listed
    /// for every line, and the cyclic frequency of the band centre. Default: the measured
    /// sidelines.
    #[arg(long)]
    br: Option<f64>,
    /// Amplitude normalization before powering: magnitude (z^N/|z|^(N−1)), phase, none.
    #[arg(long, default_value = "magnitude")]
    normalize: String,
    /// V markers: time interval A:B in seconds.
    #[arg(long = "t", value_name = "A:B", value_parser = parse_pair, allow_hyphen_values = true)]
    time: Option<(f64, f64)>,
    /// H markers: frequency band LO:HI in Hz.
    #[arg(long = "f", value_name = "LO:HI", value_parser = parse_pair, allow_hyphen_values = true)]
    freq: Option<(f64, f64)>,
    /// The app's Harmonics window `(q)`: raise the selection to the power N relative to this
    /// carrier (Hz); a line at f of the original appears at N·(f − carrier).
    #[arg(long, value_name = "HZ", allow_negative_numbers = true)]
    q_carrier: Option<f64>,
    /// With --q-carrier: Measurement of Freq of the line in this band of the (q) signal
    /// (LO:HI, Hz of the (q) window); prints the real carrier carrier + f/N.
    #[arg(long, value_name = "LO:HI", value_parser = parse_pair, allow_hyphen_values = true)]
    q_line: Option<(f64, f64)>,
    /// With --q-carrier: write the (q) signal (complex) as a stereo float WAV.
    #[arg(long, value_name = "WAV")]
    q_out: Option<PathBuf>,
    /// Print the result as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum DemodKind {
    /// n-ary PSK (--n-ary).
    Psk,
    /// QAM (--qam 16|32|64).
    Qam,
    /// FSK-2 on a discriminator output (--lo/--hi on the two levels, --threshold).
    Fsk2,
    /// Universal MFSK (--levels, --lo/--hi on the extreme levels).
    Mfsk,
}

#[derive(Debug, Args)]
struct DemodArgs {
    /// PSK or QAM.
    #[arg(value_enum)]
    kind: DemodKind,
    /// Input file (WAV, or any file with --raw).
    file: PathBuf,
    #[command(flatten)]
    raw: RawArgs,
    /// WAV channel to load (0 = L); ignored with --iq.
    #[arg(long, default_value_t = 0)]
    channel: u16,
    /// Carrier in Hz (PSK/QAM).
    #[arg(long, allow_negative_numbers = true)]
    fc: Option<f64>,
    /// Symbol rate in Bd (FSK/MFSK: default the file's Br).
    #[arg(long)]
    br: Option<f64>,
    #[command(flatten)]
    fsk: fsk_cmd::FskDemodOpts,
    /// n-Ary of PSK (1 = carrier PLL off).
    #[arg(long = "n-ary", default_value_t = 4)]
    n_ary: u32,
    /// QAM order: 16, 32 or 64.
    #[arg(long, default_value_t = 16)]
    qam: u32,
    /// Matched RRC roll-off α, or "off".
    #[arg(long, default_value = "0.35")]
    rrc: String,
    /// PLL speed: slow, medium, fast.
    #[arg(long, default_value = "medium")]
    pll: String,
    /// Switch the clock (symbol timing) recovery off.
    #[arg(long)]
    no_clock: bool,
    /// Manual clock phase (symbols) — the timing when --no-clock.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    clock_phase: f64,
    /// Exact phase tune, degrees.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    phase: f64,
    /// Offset mode (OQPSK): off, on, auto.
    #[arg(long, default_value = "off")]
    offset: String,
    /// Switch the coarse carrier acquisition (AFC) off.
    #[arg(long)]
    no_afc: bool,
    /// V markers: time interval A:B in seconds.
    #[arg(long = "t", value_name = "A:B", value_parser = parse_pair, allow_hyphen_values = true)]
    time: Option<(f64, f64)>,
    /// Write the bit stream to this file.
    #[arg(long, value_name = "FILE")]
    bits: Option<PathBuf>,
    /// Bit stream format: bin (0/1 text), bytes (packed), hex (x-separated), symbols (code map).
    #[arg(long, default_value = "bin")]
    bits_format: String,
    /// Differential decoding (PSK): bits and code-map symbols from the phase steps.
    #[arg(long)]
    differential: bool,
    /// π/4-DQPSK: decide on 8 PSK points, dibits from the phase steps (implies differential).
    #[arg(long)]
    pi4_dqpsk: bool,
    /// Swap I and Q before the bit mapping (the other OQPSK lock state).
    #[arg(long)]
    swap_iq: bool,
    /// PSK/QAM: ISD corrector first, then demodulate the corrected signal (the PhasePlane's
    /// Auto ×N, then Start with Corr-ON). KEY=VALUE, repeatable: mode=am|xn|both (default
    /// xn), degree=N (4), steps=N single Auto steps (5), blocks=N (30), taps=N (21),
    /// improved=0|1 (1), training=N symbols (20000); `auto` (or degree=auto): try the
    /// degrees 4, 8 and 12 with `steps` steps each and keep the best MER.
    #[arg(long = "isd", value_name = "KEY=VALUE")]
    isd: Vec<String>,
    /// Print the result as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum MeasureKind {
    /// Precise frequency of the strongest line in the H band (C-3).
    Freq,
    /// Automatic definition of the symbol rate Br (B-2).
    Adp,
    /// Averaged power spectrum and its peaks (SP-1, SP-2).
    Spectrum,
}

#[derive(Debug, Args)]
struct MeasureArgs {
    /// What to measure.
    #[arg(value_enum)]
    what: MeasureKind,
    /// Input file (WAV, or any file with --raw).
    file: PathBuf,
    #[command(flatten)]
    raw: RawArgs,
    /// WAV channel to load (0 = L); ignored with --iq.
    #[arg(long, default_value_t = 0)]
    channel: u16,
    /// V markers: time interval A:B in seconds.
    #[arg(long = "t", value_name = "A:B", value_parser = parse_pair, allow_hyphen_values = true)]
    time: Option<(f64, f64)>,
    /// H markers: frequency band LO:HI in Hz.
    #[arg(long = "f", value_name = "LO:HI", value_parser = parse_pair, allow_hyphen_values = true)]
    freq: Option<(f64, f64)>,
    /// Spectrum: segment (FFT) size, a power of two up to 1048576.
    #[arg(long, default_value_t = 16384)]
    fft: usize,
    /// Spectrum: zero-padding factor (power of two).
    #[arg(long, default_value_t = 1)]
    zero_pad: usize,
    /// Spectrum: window (kaiser, hann, hamming, blackman, blackman-harris, flattop, rect).
    #[arg(long, default_value = "blackman-harris")]
    win: String,
    /// Kaiser β.
    #[arg(long, default_value_t = 8.0)]
    beta: f64,
    /// Spectrum: overlap of the segments (0…0.95).
    #[arg(long, default_value_t = 0.5)]
    overlap: f64,
    /// Spectrum: averaging, mean or max (max-hold).
    #[arg(long, default_value = "mean")]
    avg: String,
    /// Spectrum: number of peaks to list (in the H band if given).
    #[arg(long, default_value_t = 10)]
    peaks: usize,
    /// Spectrum: rank the peaks by prominence (lines first, ≥ 6 dB) or by level.
    #[arg(long, default_value = "prominence")]
    rank: String,
    /// Spectrum: also write the spectrum as CSV (freq_hz,level_db).
    #[arg(long, value_name = "CSV")]
    csv: Option<PathBuf>,
    /// ADP: lowest / highest Br to consider, LO:HI Bd.
    #[arg(long, value_name = "LO:HI", value_parser = parse_pair)]
    br_range: Option<(f64, f64)>,
    /// Print the result as JSON.
    #[arg(long)]
    json: bool,
    /// Output: text, json, or csv (freq: one row; adp: the candidates; spectrum: the peaks).
    #[arg(long = "format", value_enum, default_value_t = TableFormat::Text)]
    out_format: TableFormat,
}

#[derive(Debug, Args)]
struct OpArgs {
    /// Operation name.
    name: String,
    /// Input file (WAV, or any file with --raw).
    file: PathBuf,
    #[command(flatten)]
    raw: RawArgs,
    #[command(flatten)]
    seg: SegArgs,
    /// WAV channel to load (0 = L); ignored with --iq.
    #[arg(long, default_value_t = 0)]
    channel: u16,
    /// V markers: time interval A:B in seconds.
    #[arg(long = "t", value_name = "A:B", value_parser = parse_pair, allow_hyphen_values = true)]
    time: Option<(f64, f64)>,
    /// H markers: frequency band LO:HI in Hz.
    #[arg(long = "f", value_name = "LO:HI", value_parser = parse_pair, allow_hyphen_values = true)]
    freq: Option<(f64, f64)>,
    /// Resample: target sample rate in Hz (fractional allowed).
    #[arg(long, allow_negative_numbers = true)]
    sr: Option<f64>,
    /// Shift spectrum: Δf in Hz (fractional, may be negative).
    #[arg(long, allow_negative_numbers = true)]
    hz: Option<f64>,
    /// Shift band down: guard between 0 Hz and the band, Hz.
    #[arg(long)]
    guard: Option<f64>,
    /// Band filters: transition (edge) width in Hz.
    #[arg(long)]
    transition: Option<f64>,
    /// Limiter: clip threshold (omit for the ideal limiter).
    #[arg(long)]
    threshold: Option<f64>,
    /// Further parameters as KEY=VALUE (atten, cutoff, fade, scale_by_sr, ...).
    #[arg(long = "param", value_name = "KEY=VALUE")]
    params: Vec<String>,
    /// Parameters as positional KEY=VALUE after the file (e.g. `mode=am degree=8 taps=21`
    /// for isd-correct; br=… carrier=… if not measured).
    #[arg(value_name = "KEY=VALUE")]
    kv: Vec<String>,
    /// Output format: wav-f32 (default, lossless), wav-pcm16, raw-f32, raw-i16, sigmf
    /// (I/Q → stereo WAV or interleaved RAW / cf32_le SigMF).
    #[arg(long, value_enum, default_value_t = SaveFormat::WavF32)]
    format: SaveFormat,
    /// Output file.
    #[arg(short, long)]
    output: PathBuf,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SaveFormat {
    /// WAV, 32-bit float.
    WavF32,
    /// WAV, 16-bit PCM.
    WavPcm16,
    /// Headerless little-endian float32.
    RawF32,
    /// Headerless little-endian int16.
    RawI16,
    /// SigMF pair: .sigmf-meta + .sigmf-data (cf32_le / rf32_le).
    Sigmf,
}

/// Output of the commands that print a result table (E-4): `text` (default), `json` (same as
/// `--json`) or `csv` — the table the app's "Export CSV…" writes (header row, `.` decimal
/// point; see `sa_analysis::export`), printed to stdout. One scheme for every command:
/// `measure freq|adp|spectrum`, `aof` (`--table points|histogram|tones`), `count-freqs`,
/// `ofdm find-ct`, `ofdm channels`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub(crate) enum TableFormat {
    /// Human-readable text.
    #[default]
    Text,
    /// JSON (as --json).
    Json,
    /// CSV of the result table.
    Csv,
}

/// G-2: an output file (`--csv`, `--matrix`…) must not be the source file.
pub(crate) fn guard_output(out: &std::path::Path, src: &std::path::Path) -> Result<()> {
    if sa_io::same_file(out, src) {
        bail!(
            "refusing to overwrite the source file {} (sources are never modified)",
            src.display()
        );
    }
    Ok(())
}

/// Print a CSV table to `out`.
pub(crate) fn print_csv(out: &mut impl Write, t: &sa_analysis::export::Table) -> Result<()> {
    out.write_all(t.to_csv().as_bytes())?;
    Ok(())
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

#[derive(Debug, Args)]
struct SonogramArgs {
    /// Input file (WAV, or any file with --raw).
    file: PathBuf,
    #[command(flatten)]
    raw: RawArgs,
    #[command(flatten)]
    seg: SegArgs,
    /// WAV channel to load (0 = L); ignored with --iq.
    #[arg(long, default_value_t = 0)]
    channel: u16,
    /// SizeFFT (power of two, 16..65536).
    #[arg(long, default_value_t = 1024)]
    fft: usize,
    /// Shear (step between FFT blocks in samples); default = SizeFFT.
    #[arg(long)]
    hop: Option<usize>,
    /// WinF: kaiser, hann, hamming, blackman, blackman-harris, flattop, triangular, rect.
    #[arg(long, default_value = "kaiser")]
    win: String,
    /// Kaiser β.
    #[arg(long, default_value_t = 8.0)]
    beta: f64,
    /// Image: dynamic range (Top − Bottom) in dB. Default: automatic with the SA scale (as the
    /// app's colour control: the noise floor 6 dB above Bottom, 30–120 dB), 50 dB with dBFS.
    #[arg(long)]
    image: Option<f32>,
    /// Level at the top of the palette, in dB of `--scale`. Default: the automatic level of
    /// the app's sonogram (Top = 99.5th percentile + 5 dB, at least median + 35 dB), so weak
    /// recordings are not drawn black. Give a value to fix it. For a Filter result (Signals
    /// Analyzer metadata) the level comes from the kept band, as in the app.
    #[arg(long, allow_negative_numbers = true)]
    top: Option<f32>,
    /// Level scale: `sa` — SA's 20·log10(|X|/N + 1) on the 16-bit scale (0 dB = silence,
    /// ≈ 96 dB = 16-bit range), as the app; `dbfs` — 0 dBFS = full-scale tone.
    #[arg(long, default_value = "sa")]
    scale: String,
    /// ALC: normalize every FFT block by its strongest component.
    #[arg(long)]
    alc: bool,
    /// HRes (SA 6.1.2.0): SA's sharpening (unsharp mask) along frequency — narrower traces,
    /// darker floor; each column is rescaled to its strongest signal (do not measure levels).
    #[arg(long)]
    hres: bool,
    /// Palette: sa, gray, viridis, inferno, green.
    #[arg(long, default_value = "sa")]
    palette: String,
    /// Maximum image width; FFT columns are max-pooled to fit.
    #[arg(long, default_value_t = 2048)]
    max_width: usize,
    /// Maximum image height; bins are max-pooled to fit.
    #[arg(long, default_value_t = 2048)]
    max_height: usize,
    /// Output PNG.
    #[arg(short, long)]
    output: PathBuf,
}

#[derive(Debug, Args)]
struct InfoArgs {
    /// Input file (WAV, or any file with --raw).
    file: PathBuf,
    #[command(flatten)]
    raw: RawArgs,
    #[command(flatten)]
    seg: SegArgs,
}

/// Read only a segment of the input (U-7): straight from its position in the file, the rest
/// is never read. Time 0 of the result is the segment's start.
#[derive(Debug, Clone, Copy, Default, Args)]
struct SegArgs {
    /// Start of the segment, seconds from the start of the file.
    #[arg(long, value_name = "SECONDS")]
    start: Option<f64>,
    /// Duration of the segment, seconds (default: to the end of the file).
    #[arg(long, value_name = "SECONDS")]
    duration: Option<f64>,
}

impl SegArgs {
    /// `true` if a segment is asked for.
    fn is_set(&self) -> bool {
        self.start.is_some() || self.duration.is_some()
    }

    /// The segment at `sample_rate` (`None`: the whole file).
    fn segment(&self, sample_rate: f64) -> Result<Option<sa_io::Segment>> {
        if !self.is_set() {
            return Ok(None);
        }
        let start = self.start.unwrap_or(0.0);
        if !(start.is_finite() && start >= 0.0) {
            bail!("--start must be 0 or more seconds, got {start}");
        }
        let len = match self.duration {
            Some(d) if !(d.is_finite() && d > 0.0) => {
                bail!("--duration must be a positive number of seconds, got {d}")
            }
            Some(d) => sa_io::Segment::from_secs(0.0, d, sample_rate).len.max(1),
            None => u64::MAX,
        };
        Ok(Some(sa_io::Segment::new(
            sa_io::Segment::from_secs(start, 0.0, sample_rate).start,
            len,
        )))
    }
}

#[derive(Debug, Args)]
struct PreviewArgs {
    /// Input file (WAV, or any file as data).
    file: PathBuf,
    #[command(flatten)]
    raw: RawArgs,
    /// Preview columns.
    #[arg(long, default_value_t = 512)]
    columns: usize,
    /// Most bytes read, in MiB (files whose data fit are read completely).
    #[arg(long = "budget-mb", default_value_t = 16)]
    budget_mb: u64,
    /// FFT size of the quick sonogram.
    #[arg(long, default_value_t = 512)]
    fft: usize,
    /// Write the quick sonogram (automatic level) to this PNG.
    #[arg(short, long)]
    output: Option<PathBuf>,
}

#[derive(Debug, Clone, Args)]
struct RawArgs {
    /// Read the file as headerless samples ("Open As Data"). Implied by --type and by a raw
    /// extension (.cf32, .cs16, .cs8, .cu8, .raw, .iq, .bin…); other files without a RIFF
    /// header are refused with a hint to use --raw. SDR file-name hints (`_48000SPS`,
    /// `_10845000HZ`, `_14485kHz`, gqrx) fill in the format and the sample rate unless given
    /// explicitly.
    #[arg(long)]
    raw: bool,
    /// RAW sample type: u8, i8, i16, i24, i32, f32, f64, or an SDR I/Q type cf32, cf64, cs16,
    /// cs8, cu8 (implies --iq).
    #[arg(long = "type", value_name = "TYPE", value_parser = parse_sample_type)]
    sample_type: Option<(SampleType, bool)>,
    /// RAW byte order (default: little, or the sidecar's).
    #[arg(long, value_enum)]
    endian: Option<Endian>,
    /// RAW samples are interleaved I/Q (WAV: load channels L/R as I/Q).
    #[arg(long, conflicts_with = "no_iq")]
    iq: bool,
    /// WAV: load one channel (--channel) even if the file's metadata says it holds I/Q (as
    /// written by Save As / `sa gen --complex`).
    #[arg(long)]
    no_iq: bool,
    /// RAW sample rate in Hz (default: from the file name or the sidecar, else 8000).
    #[arg(long = "raw-sr", value_name = "HZ", allow_negative_numbers = true)]
    raw_sr: Option<f64>,
    /// SA's "Data start": bytes skipped at the start of the file (implies --raw; a WAV is
    /// then read as data with its header's format).
    #[arg(long = "data-start", value_name = "BYTES")]
    data_start: Option<u64>,
    /// SA's pre-scaler: gain applied while reading as data (implies --raw).
    #[arg(long, value_name = "X")]
    prescale: Option<f32>,
    /// Interleaved channels in a data file, 1–16 (implies --raw; with --iq each channel is an
    /// I/Q pair).
    #[arg(long = "raw-channels", value_name = "N")]
    raw_channels: Option<u16>,
    /// Channel to read from a multi-channel data file, 1-based (SA's `Ch - N`).
    #[arg(long = "raw-channel", value_name = "K")]
    raw_channel: Option<u16>,
    /// SigMF archive (.sigmf): recording to read, 1-based (default: the first).
    #[arg(long, value_name = "K", default_value_t = 1)]
    recording: usize,
    /// Read only this segment (`--start` / `--duration` of the commands that have them).
    #[arg(skip)]
    seg: SegArgs,
}

impl RawArgs {
    /// These options reading only the segment `seg` (U-7).
    fn with_segment(&self, seg: &SegArgs) -> RawArgs {
        RawArgs {
            seg: *seg,
            ..self.clone()
        }
    }

    /// The segment to read at `sample_rate` (clamped to `frames`); an empty one (past the
    /// end) is an error.
    ///
    /// Without `--duration` the segment runs to the end of the file, but at most
    /// [`sa_io::DECODED_BUDGET_BYTES`] of decoded samples (as the app's default segment); a
    /// note on stderr says so.
    fn segment(&self, e: &sa_io::Extent) -> Result<Option<sa_io::Segment>> {
        let (sample_rate, frames) = (e.sample_rate, e.frames);
        let Some(seg) = self.seg.segment(sample_rate)? else {
            return Ok(None);
        };
        let mut c = seg.clamp(frames);
        if c.len == 0 {
            bail!(
                "the segment starts at {} s, after the end of the file ({} s)",
                seg.start_secs(sample_rate),
                frames as f64 / sample_rate
            );
        }
        let max = e.max_frames(sa_io::DECODED_BUDGET_BYTES);
        if self.seg.duration.is_none() && c.len > max {
            c.len = max;
            static NOTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !NOTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                eprintln!(
                    "note: no --duration: reading {:.3} s from --start ({} MB of samples in \
                     memory at most); give --duration to read more",
                    c.duration_secs(sample_rate),
                    sa_io::DECODED_BUDGET_BYTES / 1_000_000
                );
            }
        }
        Ok(Some(c))
    }

    /// `true` if explicit data options force reading the file as headerless data.
    fn forced_raw(&self) -> bool {
        self.raw
            || self.sample_type.is_some()
            || self.data_start.is_some()
            || self.prescale.is_some()
            || self.raw_channels.is_some()
            || self.raw_channel.is_some()
    }

    /// `true` if `file` is read as headerless data (a `.sigmf-data` with its metadata is
    /// SigMF unless data options are given).
    fn is_raw(&self, file: &std::path::Path) -> bool {
        self.forced_raw() || (sa_io::looks_raw(file) && !sa_io::sigmf::is_sigmf(file))
    }

    /// `true` if `file` is read as a SigMF recording (by its metadata).
    fn is_sigmf(&self, file: &std::path::Path) -> bool {
        !self.forced_raw() && sa_io::sigmf::is_sigmf(file)
    }

    /// 0-based index of the SigMF archive recording.
    fn recording_index(&self) -> Result<usize> {
        if self.recording == 0 {
            bail!("--recording is 1-based");
        }
        Ok(self.recording - 1)
    }
}

/// Open the SigMF recording `file` (`--recording`).
fn open_sigmf(file: &std::path::Path, r: &RawArgs) -> Result<sa_io::sigmf::Recording> {
    sa_io::sigmf::Recording::open(file, r.recording_index()?)
        .with_context(|| format!("opening {}", file.display()))
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Endian {
    Little,
    Big,
}

fn parse_sample_type(s: &str) -> Result<(SampleType, bool), String> {
    sa_io::parse_raw_kind(s).ok_or_else(|| {
        format!("unknown sample type '{s}' (u8, i8, i16, u16, i24, i32, u32, f32, f64, cf32, cs16, cs8, cu8)")
    })
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum GenKind {
    /// Sine tone at --freq.
    Tone,
    /// White Gaussian noise with RMS --amp.
    Noise,
    /// PSK-N (--order N = 2…256, default 4) at carrier --freq and symbol rate --baud, pulse
    /// shape --pulse.
    Psk,
    /// QAM-16/32/64 (--order, default 16), pulse shape --pulse.
    Qam,
    /// BPSK at carrier --freq and symbol rate --baud.
    Bpsk,
    /// QPSK at carrier --freq and symbol rate --baud.
    Qpsk,
    /// 8-PSK (pulse shape --pulse).
    Psk8,
    /// 16-QAM (pulse shape --pulse).
    Qam16,
    /// π/4-DQPSK (pulse shape --pulse).
    Pi4Dqpsk,
    /// MSK at carrier --freq and bit rate --baud.
    Msk,
    /// GMSK with B·T --bt.
    Gmsk,
    /// Continuous-phase FSK/MFSK centred at --freq: --levels tones spaced by --shift Hz.
    Fsk,
    /// APCO-25-like C4FM at --freq: 4800 Bd, ±600/±1800 Hz, raised-cosine α 0.2.
    C4fm,
    /// Binary GFSK at --freq: index --h, Gaussian B·T --bt, --baud.
    Gfsk,
    /// OFDM with a cyclic prefix (--preset windrm|mil39|cis12|drm|test2 and overrides; output
    /// at --sr, or at the preset's Fd with --at-fd).
    Ofdm,
    /// Pseudo-OFDM without CP (MT-63-like): --tones tones spaced --shift Hz from --freq,
    /// DBPSK at --baud with a half-sine envelope.
    PseudoOfdm,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PulseKind {
    /// Rectangular pulses.
    Rect,
    /// Root-raised cosine (roll-off --alpha).
    Rrc,
    /// Gaussian-filtered rectangle (--bt).
    Gauss,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum OutFormat {
    /// WAV, 16-bit PCM.
    #[value(alias = "wav-pcm16")]
    Pcm16,
    /// WAV, 32-bit float.
    #[value(alias = "wav-f32")]
    F32,
    /// Headerless little-endian float32 (I/Q: interleaved, i.e. cf32) with a sidecar.
    #[value(alias = "cf32")]
    RawF32,
    /// Headerless little-endian int16 (I/Q: interleaved, i.e. cs16) with a sidecar.
    #[value(alias = "cs16")]
    RawI16,
    /// SigMF pair (.sigmf-meta + .sigmf-data, cf32_le / rf32_le).
    Sigmf,
}

#[derive(Debug, Args)]
struct GenArgs {
    /// Signal type.
    #[arg(value_enum)]
    kind: GenKind,
    /// Sample rate in Hz.
    #[arg(long, default_value_t = 8000.0, allow_negative_numbers = true)]
    sr: f64,
    /// Tone / carrier frequency in Hz (may be negative for complex output).
    #[arg(long, default_value_t = 1000.0, allow_negative_numbers = true)]
    freq: f64,
    /// Symbol rate in Bd (bpsk, qpsk).
    #[arg(long, default_value_t = 300.0, allow_negative_numbers = true)]
    baud: f64,
    /// Duration in seconds.
    #[arg(long, default_value_t = 1.0, allow_negative_numbers = true)]
    dur: f64,
    /// Add white Gaussian noise at this SNR in dB (signal power / noise power over the full
    /// band; may be negative).
    #[arg(long, allow_negative_numbers = true)]
    snr: Option<f64>,
    /// Amplitude (RMS for noise).
    #[arg(long, default_value_t = 0.5, allow_negative_numbers = true)]
    amp: f64,
    /// Generate complex I/Q (written as stereo L = I, R = Q, or interleaved I/Q RAW).
    #[arg(long)]
    complex: bool,
    /// Constellation order of psk (2…256, default 4) and qam (16, 32, 64; default 16).
    #[arg(long)]
    order: Option<u32>,
    /// Add a real (or, with --complex, complex) tone FREQ:AMP on top of the signal; repeatable.
    #[arg(long = "add-tone", value_name = "FREQ:AMP", value_parser = parse_tone, allow_hyphen_values = true)]
    add_tone: Vec<(f64, f64)>,
    /// Pulse shape for psk/qam/bpsk/qpsk/psk8/qam16/pi4-dqpsk.
    #[arg(long, value_enum, default_value_t = PulseKind::Rect)]
    pulse: PulseKind,
    /// RRC roll-off α.
    #[arg(long, default_value_t = 0.35)]
    alpha: f64,
    /// Gaussian B·T (gmsk, --pulse gauss).
    #[arg(long, default_value_t = 0.3)]
    bt: f64,
    /// FSK tone spacing in Hz.
    #[arg(long, default_value_t = 200.0)]
    shift: f64,
    /// FSK number of tones.
    #[arg(long, default_value_t = 2)]
    levels: u32,
    /// GFSK modulation index h.
    #[arg(long, default_value_t = 0.5)]
    h: f64,
    /// PSK/QAM through the multipath test channel [1, 0.4·e^{j0.7}, −0.2] (symbol-spaced).
    #[arg(long)]
    multipath: bool,
    /// Offset QPSK: Q delayed by half a symbol.
    #[arg(long)]
    oqpsk: bool,
    /// Linear carrier drift in Hz/s (Doppler).
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    doppler: f64,
    /// Random seed (noise, symbols).
    #[arg(long, default_value_t = 1)]
    seed: u64,
    #[command(flatten)]
    ofdm: ofdm_cmd::OfdmGenArgs,
    /// Output format: pcm16 / f32 (WAV) or raw-f32 / raw-i16 (headerless, I/Q interleaved,
    /// with a .json sidecar). The generator settings are stored in the file (saOP chunk /
    /// sidecar) and shown when it is opened.
    #[arg(long, value_enum, default_value_t = OutFormat::Pcm16)]
    format: OutFormat,
    /// Output file (WAV or RAW, see --format).
    #[arg(short, long)]
    output: PathBuf,
}

fn parse_tone(s: &str) -> Result<(f64, f64), String> {
    let (f, a) = s
        .split_once(':')
        .ok_or_else(|| format!("expected FREQ:AMP, got '{s}'"))?;
    let f: f64 = f
        .trim()
        .parse()
        .map_err(|_| format!("bad frequency '{f}'"))?;
    let a: f64 = a
        .trim()
        .parse()
        .map_err(|_| format!("bad amplitude '{a}'"))?;
    if !(f.is_finite() && a.is_finite()) {
        return Err(format!("bad tone '{s}'"));
    }
    Ok((f, a))
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut out = std::io::stdout().lock();
    run_command(cli.command, &mut out)
}

fn run_command(cmd: Command, out: &mut impl Write) -> Result<()> {
    match cmd {
        Command::Info(a) => info(&a, out),
        Command::Preview(a) => preview(&a, out),
        Command::Gen(a) => gen_signal(&a, out),
        Command::Sonogram(a) => sonogram(&a, out),
        Command::Op(a) => run_op(&a, out),
        Command::Measure(a) => run_measure(&a, out),
        Command::Harmonics(a) => run_harmonics(&a, out),
        Command::Demod(a) => run_demod(&a, out),
        Command::Aof(a) => fsk_cmd::run_aof(&a, out),
        Command::CountFreqs(a) => fsk_cmd::run_count_freqs(&a, out),
        Command::FskParams(a) => fsk_cmd::run_fsk_params(&a, out),
        Command::Bits(c) => fsk_cmd::run_bits(&c, out),
        Command::Ofdm(c) => ofdm_cmd::run(c, out),
        Command::Session(c) => session_cmd::run(&c, out),
    }
}

/// Selection from `--t` / `--f`.
fn cli_selection(
    sr: f64,
    time: Option<(f64, f64)>,
    freq: Option<(f64, f64)>,
) -> sa_core::Selection {
    let mut sel = sa_core::Selection::default();
    if let Some((t0, t1)) = time {
        let s = |t: f64| (t.max(0.0) * sr).round() as usize;
        sel = sel.with_time(s(t0), s(t1));
    }
    if let Some((lo, hi)) = freq {
        sel = sel.with_freq(lo, hi);
    }
    sel
}

fn op_error(what: &str, e: sa_analysis::OpError) -> anyhow::Error {
    match e {
        sa_analysis::OpError::Cancelled => anyhow::anyhow!("cancelled"),
        sa_analysis::OpError::Invalid(m) => anyhow::anyhow!("{what}: {m}"),
    }
}

fn run_measure(a: &MeasureArgs, out: &mut impl Write) -> Result<()> {
    use sa_analysis::measure;
    if let Some(csv) = &a.csv {
        guard_output(csv, &a.file)?;
    }
    // The document (signal and SA metadata): ADP needs `hz_scale` of a phase-detector output.
    let doc = fsk_cmd::load_doc(&a.file, &a.raw, a.channel)?;
    let hz_scale = doc.params.hz_scale;
    let sig = doc.signal;
    let sr = sig.info.sample_rate;
    let sel = cli_selection(sr, a.time, a.freq);
    let (r0, r1) = measure::selection_range(&sig, &sel);
    let span = format!(
        "{:.6}–{:.6} s ({} samples)",
        r0 as f64 / sr,
        r1 as f64 / sr,
        r1 - r0
    );
    let json = a.json || a.out_format == TableFormat::Json;
    let csv = a.out_format == TableFormat::Csv;
    match a.what {
        MeasureKind::Freq => {
            let m = measure::measure_freq(&sig, &sel, &sa_dsp::no_progress)
                .map_err(|e| op_error("Measurement of Freq", e))?;
            if csv {
                return print_csv(out, &sa_analysis::export::freq_table(&m, sr));
            }
            if json {
                writeln!(out, "{}", serde_json::to_string_pretty(&m)?)?;
                return Ok(());
            }
            let l = &m.line;
            writeln!(
                out,
                "Measurement of Freq: {:.6} Hz ± {:.6} Hz",
                l.freq, l.uncertainty_hz
            )?;
            writeln!(
                out,
                "  amplitude {:.6} ({:.2} dBFS), SNR {:.1} dB in {:.4} Hz",
                l.amp,
                20.0 * l.amp.max(1e-300).log10(),
                l.snr_db,
                l.noise_bw_hz
            )?;
            writeln!(
                out,
                "  band {:.3}–{:.3} Hz, {span}; analysed {:.6} s ({} samples, decimation {}, {:?} window)",
                m.band.0, m.band.1, l.duration_s, l.samples_used, l.decimation, l.window
            )?;
            if !l.status.is_ok() {
                writeln!(out, "  WARNING: {}", l.status.warning())?;
            }
        }
        MeasureKind::Adp => {
            let p = measure::AdpParams {
                min_br: a.br_range.map(|r| r.0.min(r.1)),
                max_br: a.br_range.map(|r| r.0.max(r.1)),
                hz_scale,
            };
            let r = measure::adp(&sig, &sel, &p, &sa_dsp::no_progress)
                .map_err(|e| op_error("ADP", e))?;
            if csv {
                return print_csv(out, &sa_analysis::export::adp_table(&r));
            }
            if json {
                writeln!(out, "{}", serde_json::to_string_pretty(&r)?)?;
                return Ok(());
            }
            match r.best {
                Some(b) => writeln!(
                    out,
                    "ADP: Br = {:.6} Bd{}, confidence {:.2} ({}{})",
                    b.br,
                    b.uncertainty
                        .map(|u| format!(" ± {u:.6}"))
                        .unwrap_or_default(),
                    r.confidence,
                    b.detector.name(),
                    if b.both { ", both detectors" } else { "" }
                )?,
                None => writeln!(out, "ADP: no clock line found (enter Br manually)")?,
            }
            writeln!(out, "  band {:.3}–{:.3} Hz, {span}", r.band.0, r.band.1)?;
            if !r.candidates.is_empty() {
                writeln!(out, "Candidates:")?;
            }
            for (i, c) in r.candidates.iter().enumerate() {
                writeln!(
                    out,
                    "  {}. {:.6} Bd  score {:.1} dB  prominence {:.1} dB  SNR {}  {}{}",
                    i + 1,
                    c.br,
                    c.score_db,
                    c.prominence_db,
                    c.snr_db
                        .map(|s| format!("{s:.1} dB"))
                        .unwrap_or_else(|| "-".into()),
                    c.detector.name(),
                    if c.both { " (both)" } else { "" }
                )?;
            }
        }
        MeasureKind::Spectrum => {
            let window = sa_dsp::WindowKind::parse(&a.win, a.beta)
                .with_context(|| format!("unknown window '{}'", a.win))?;
            let averaging = sa_dsp::spectrum::Averaging::parse(&a.avg)
                .with_context(|| format!("unknown averaging '{}' (mean, max)", a.avg))?;
            let p = sa_dsp::spectrum::WelchParams {
                fft_size: a.fft,
                zero_pad: a.zero_pad,
                window,
                overlap: a.overlap,
                averaging,
            };
            let s = measure::spectrum(&sig, &sel, &p, &sa_dsp::no_progress)
                .map_err(|e| op_error("Spectrum", e))?;
            let band = measure::selection_band(&sig, &sel).map_err(anyhow::Error::msg)?;
            let ranking = match a.rank.to_ascii_lowercase().as_str() {
                "prominence" | "prom" => sa_dsp::spectrum::PeakRanking::Prominence,
                "level" => sa_dsp::spectrum::PeakRanking::Level,
                r => bail!("unknown ranking '{r}' (prominence, level)"),
            };
            let peaks = match ranking {
                sa_dsp::spectrum::PeakRanking::Prominence => s.peaks(a.peaks, band, None),
                sa_dsp::spectrum::PeakRanking::Level => s.peaks_by(
                    a.peaks,
                    band,
                    None,
                    sa_dsp::spectrum::PeakRanking::Level,
                    f64::NEG_INFINITY,
                ),
            };
            if csv {
                print_csv(out, &sa_analysis::export::spectrum_peaks_table(&peaks))?;
            } else if json {
                let v = serde_json::json!({
                    "fft_len": s.fft_len,
                    "seg_len": s.seg_len,
                    "segments": s.segments,
                    "df_hz": s.df,
                    "enbw_hz": s.enbw_hz,
                    "averaging": s.averaging.name(),
                    "ranking": ranking.name(),
                    "peaks": peaks.iter().map(|p| serde_json::json!({
                        "freq_hz": p.freq, "level_db": p.level_db, "prominence_db": p.prominence_db
                    })).collect::<Vec<_>>(),
                });
                writeln!(out, "{}", serde_json::to_string_pretty(&v)?)?;
            } else {
                writeln!(
                    out,
                    "Spectrum ({}): {} segments of {} samples, FFT {}, {} window, {:.6} Hz/bin, \
                     ENBW {:.6} Hz; {span}",
                    s.averaging.name(),
                    s.segments,
                    s.seg_len,
                    s.fft_len,
                    window.name(),
                    s.df,
                    s.enbw_hz
                )?;
                writeln!(out, "Peaks:")?;
                for (i, p) in peaks.iter().enumerate() {
                    writeln!(
                        out,
                        "  {}. {:.4} Hz  {:.2} dB  (prominence {:.1} dB)",
                        i + 1,
                        p.freq,
                        p.level_db,
                        p.prominence_db
                    )?;
                }
            }
            if let Some(csv) = &a.csv {
                let mut w = std::io::BufWriter::new(
                    std::fs::File::create(csv)
                        .with_context(|| format!("writing {}", csv.display()))?,
                );
                writeln!(w, "freq_hz,level_db")?;
                for (k, v) in s.db.iter().enumerate() {
                    writeln!(w, "{},{}", s.freq(k), v)?;
                }
                w.flush()?;
            }
        }
    }
    Ok(())
}

fn run_harmonics(a: &HarmonicsArgs, out: &mut impl Write) -> Result<()> {
    use sa_analysis::involution::{self, HarmonicsParams};
    let sig = load_signal(&a.file, &a.raw, a.channel)?;
    let sel = cli_selection(sig.info.sample_rate, a.time, a.freq);
    let normalize = sa_dsp::involution::Normalize::parse(&a.normalize)
        .with_context(|| format!("bad --normalize '{}' (magnitude, phase, none)", a.normalize))?;
    if let Some(fc) = a.q_carrier {
        let q = involution::involution_signal(&sig, &sel, a.n, fc, normalize, &sa_dsp::no_progress)
            .map_err(|e| op_error("Harmonics", e))?;
        if let Some(p) = &a.q_out {
            sa_io::write_wav_file(
                p,
                &q.signal.samples,
                q.signal.info.sample_rate,
                WavSampleFormat::Float32,
            )
            .with_context(|| format!("writing {}", p.display()))?;
        }
        let line = match a.q_line {
            Some((lo, hi)) => {
                let qsel = sa_core::Selection::default().with_freq(lo, hi);
                let m = sa_analysis::measure::measure_freq(&q.signal, &qsel, &sa_dsp::no_progress)
                    .map_err(|e| op_error("Measurement of Freq", e))?;
                Some((
                    m.line.freq,
                    q.carrier_of(m.line.freq),
                    m.line.uncertainty_hz / f64::from(q.n),
                ))
            }
            None => None,
        };
        if a.json {
            let v = serde_json::json!({
                "n": q.n, "carrier": q.carrier, "sr": q.signal.info.sample_rate,
                "range": q.range, "band": q.band,
                "line": line.map(|(f, c, u)| serde_json::json!({"freq_q": f, "carrier": c, "uncertainty": u})),
            });
            writeln!(out, "{}", serde_json::to_string_pretty(&v)?)?;
        } else {
            writeln!(
                out,
                "(q) X^{} relative to {} Hz: {} samples at {:.3} Hz",
                q.n, q.carrier, q.signal.info.len, q.signal.info.sample_rate
            )?;
            if let Some((f, c, u)) = line {
                writeln!(out, "  line {f:.4} Hz of (q) → carrier {c:.6} ± {u:.6} Hz")?;
            }
        }
        return Ok(());
    }
    let print_line =
        |out: &mut dyn Write, n: u32, l: &Option<involution::HarmonicLine>| -> Result<()> {
            match l {
                Some(l) => writeln!(
                    out,
                    "  X^{n}: line {:.4} Hz → Fc {:.6} ± {:.6} Hz, SNR {:.1} dB, share {:.3}{}",
                    l.freq_n,
                    l.carrier,
                    l.uncertainty,
                    l.snr_db,
                    l.share,
                    if l.clear { "" } else { "  (no clear line)" }
                )?,
                None => writeln!(out, "  X^{n}: no line")?,
            }
            Ok(())
        };
    let br =
        a.br.filter(|b| b.is_finite() && *b >= sa_analysis::involution::MIN_BR);
    if a.br.is_some() && br.is_none() {
        bail!(
            "--br must be at least {} Bd",
            sa_analysis::involution::MIN_BR
        );
    }
    if a.auto {
        let r = involution::auto_with(&sig, &sel, br, &sa_dsp::no_progress)
            .map_err(|e| op_error("Harmonics", e))?;
        if a.json {
            let v = serde_json::json!({
                "n_ary": r.n_ary, "order": r.order, "carrier": r.carrier,
                "qam_hint": r.qam_hint,
                "msk_like": r.msk_like,
                "orders": r.orders,
                "br": r.result.as_ref().and_then(|x| x.br),
                "sidelines": r.result.as_ref().and_then(|x| x.sidelines),
                "advice": r.advice(),
                "confidence": r.confidence,
                "rejected": r.rejected,
                "tones": r.tones,
                "tone_only": r.tone_only,
                "reasons": r.reasons(),
            });
            writeln!(out, "{}", serde_json::to_string_pretty(&v)?)?;
            return Ok(());
        }
        for o in &r.orders {
            print_line(out, o.n, &o.line)?;
            print_candidates(
                out,
                o.n,
                &o.candidates,
                o.centre.filter(|_| o.centre_clock),
                o.br_used,
            )?;
        }
        match r.n_ary {
            Some(n) => writeln!(
                out,
                "Suggested n-Ary {n}{}, carrier {:.6} Hz",
                r.qam_note(),
                r.carrier.unwrap_or(f64::NAN)
            )?,
            None => writeln!(
                out,
                "No clear line for N = 2…16 (not PSK/QAM, or select the band)"
            )?,
        }
        if let Some(c) = r.confidence {
            writeln!(out, "Confidence: {}", c.label())?;
        }
        for reason in r.reasons() {
            writeln!(out, "  {reason}")?;
        }
        if let Some(br) = r.result.as_ref().and_then(|x| x.br) {
            writeln!(out, "Sidelines: Br = {br:.6} Bd")?;
        }
        if let Some(adv) = r.advice() {
            writeln!(out, "{adv}")?;
        }
        return Ok(());
    }
    let p = HarmonicsParams {
        n: a.n.max(1),
        normalize,
        br,
        ..HarmonicsParams::default()
    };
    let r = involution::harmonics(&sig, &sel, &p, &sa_dsp::no_progress)
        .map_err(|e| op_error("Harmonics", e))?;
    if a.json {
        writeln!(out, "{}", serde_json::to_string_pretty(&r)?)?;
        return Ok(());
    }
    writeln!(
        out,
        "Harmonics X^{}: band {:.3}–{:.3} Hz, {} samples, spectrum {:.4} Hz/bin",
        r.n,
        r.band.0,
        r.band.1,
        r.range.1 - r.range.0,
        r.spectrum.df
    )?;
    print_line(out, r.n, &r.line)?;
    if let (Some((lo, hi)), Some(br)) = (r.sidelines, r.br) {
        writeln!(out, "  sidelines {lo:.4} / {hi:.4} Hz → Br = {br:.6} Bd")?;
    }
    print_candidates(
        out,
        r.n,
        &r.candidates,
        r.centre.filter(|_| r.centre_clock),
        r.br_used,
    )?;
    if r.several_lines {
        writeln!(out, "  Several lines: the strongest may not be the carrier")?;
        if !r.centre_clock {
            writeln!(
                out,
                "  Give --br (e.g. from `sa measure adp`) to find the line at the band centre"
            )?;
        }
    }
    if let Some(c) = r.candidates.iter().find(|c| c.at_centre && !c.chosen) {
        writeln!(
            out,
            "  The line at the band centre gives Fc {:.4} Hz (not the chosen line)",
            c.carrier
        )?;
    }
    Ok(())
}

/// The significant lines of one order N (Harmonics candidates).
fn print_candidates(
    out: &mut dyn Write,
    n: u32,
    cands: &[sa_analysis::involution::LineCandidate],
    centre: Option<f64>,
    br: Option<f64>,
) -> Result<()> {
    if cands.is_empty() {
        return Ok(());
    }
    let mut head = format!("  X^{n} lines (strongest first");
    if let Some(b) = br {
        head.push_str(&format!("; sidelines N·Fc ± Br, Br {b:.3}"));
    }
    if let Some(c) = centre {
        head.push_str(&format!("; band centre {c:.1} Hz"));
    }
    writeln!(out, "{head}):")?;
    for (i, c) in cands.iter().enumerate() {
        let mut tags = Vec::new();
        if i == 0 {
            tags.push("strongest");
        }
        if c.chosen {
            tags.push("chosen");
        }
        if c.at_centre {
            tags.push("band centre");
        }
        if c.clear {
            tags.push("clear");
        }
        writeln!(
            out,
            "    {:>11.3} Hz → Fc {:>10.4} Hz  prominence {:5.1} dB, SNR {:5.1} dB{}{}",
            c.freq_n,
            c.carrier,
            c.prominence_db,
            c.snr_db,
            c.side_db
                .map(|(lo, hi)| format!(", sidelines −Br {lo:5.1} / +Br {hi:5.1} dB"))
                .unwrap_or_default(),
            if tags.is_empty() {
                String::new()
            } else {
                format!("  [{}]", tags.join(", "))
            }
        )?;
    }
    Ok(())
}

/// `--isd KEY=VALUE` of `sa demod`: the corrector's parameters (carrier, Br, constellation
/// and RRC from the demodulator) and the number of single Auto steps.
fn isd_args(
    kv: &[String],
    dp: &sa_analysis::phaseplane::DemodParams,
) -> Result<(sa_analysis::isd::IsdParams, usize, bool)> {
    let mut p = sa_analysis::isd::IsdParams {
        carrier: dp.carrier,
        br: dp.br,
        kind: dp.kind,
        n_ary: dp.n_ary,
        rrc: dp.rrc,
        am: false,
        xn: true,
        blocks: 30,
        ..sa_analysis::isd::IsdParams::default()
    };
    let mut steps = 5usize;
    let mut auto = false;
    for item in kv {
        if item.trim().eq_ignore_ascii_case("auto") {
            auto = true;
            continue;
        }
        let (k, v) = item
            .split_once('=')
            .with_context(|| format!("--isd expects KEY=VALUE or auto, got '{item}'"))?;
        let num = || {
            v.trim()
                .parse::<usize>()
                .with_context(|| format!("bad --isd {k}='{v}'"))
        };
        match k.trim() {
            "mode" => {
                (p.am, p.xn) = match v.trim().to_ascii_lowercase().as_str() {
                    "am" => (true, false),
                    "xn" | "x^n" => (false, true),
                    "both" | "am+xn" => (true, true),
                    m => bail!("bad --isd mode '{m}' (am, xn, both)"),
                }
            }
            "degree" | "n" if v.trim().eq_ignore_ascii_case("auto") => auto = true,
            "degree" | "n" => p.degree = num()? as u32,
            "steps" => steps = num()?,
            "blocks" => p.blocks = num()?,
            "taps" => p.taps = num()?,
            "training" => p.training = num()?,
            "improved" | "b" => p.improved = v.trim() != "0",
            other => bail!(
                "unknown --isd key '{other}' (mode, degree, steps, blocks, taps, improved, training)"
            ),
        }
    }
    if auto && !p.xn {
        bail!("--isd auto tries the X^N degrees: use mode=xn or mode=both");
    }
    Ok((p, steps, auto))
}

fn run_demod(a: &DemodArgs, out: &mut impl Write) -> Result<()> {
    use sa_analysis::phaseplane::{
        self, BitFormat, ConstellationKind, DemodParams, OffsetMode, PllSpeed,
    };
    if matches!(a.kind, DemodKind::Fsk2 | DemodKind::Mfsk) {
        let mut o = a.fsk.clone();
        o.br = a.br;
        o.clock_phase = a.clock_phase;
        o.manual_phase |= a.no_clock;
        return fsk_cmd::run_fsk_demod(
            &a.file,
            &a.raw,
            a.channel,
            matches!(a.kind, DemodKind::Fsk2),
            &o,
            a.time,
            a.bits.as_ref(),
            &a.bits_format,
            a.differential,
            a.json,
            out,
        );
    }
    let fc = a.fc.context("enter --fc (carrier)")?;
    let br = a.br.context("enter --br (symbol rate)")?;
    let sig = load_signal(&a.file, &a.raw, a.channel)?;
    let sel = cli_selection(sig.info.sample_rate, a.time, None);
    let kind = match a.kind {
        DemodKind::Psk if a.pi4_dqpsk => ConstellationKind::Pi4Dqpsk,
        DemodKind::Psk => ConstellationKind::Psk,
        DemodKind::Qam => match a.qam {
            16 => ConstellationKind::Qam16,
            32 => ConstellationKind::Qam32,
            64 => ConstellationKind::Qam64,
            q => bail!("--qam must be 16, 32 or 64, got {q}"),
        },
        DemodKind::Fsk2 | DemodKind::Mfsk => unreachable!("handled above"),
    };
    let rrc = match a.rrc.trim().to_ascii_lowercase().as_str() {
        "off" | "none" | "0" => None,
        v => Some(
            v.parse::<f64>()
                .with_context(|| format!("bad --rrc '{v}'"))?,
        ),
    };
    let pll = PllSpeed::parse(&a.pll)
        .with_context(|| format!("bad --pll '{}' (slow, medium, fast)", a.pll))?;
    let offset = match a.offset.to_ascii_lowercase().as_str() {
        "off" => OffsetMode::Off,
        "on" | "oqpsk" => OffsetMode::On,
        "auto" => OffsetMode::Auto,
        o => bail!("bad --offset '{o}' (off, on, auto)"),
    };
    let fmt = BitFormat::parse(&a.bits_format).with_context(|| {
        format!(
            "bad --bits-format '{}' (bin, bytes, hex, symbols)",
            a.bits_format
        )
    })?;
    let dp = DemodParams {
        carrier: fc,
        br,
        n_ary: a.n_ary,
        kind,
        rrc,
        pll,
        clock_recovery: !a.no_clock,
        timing_offset: a.clock_phase,
        phase_offset_deg: a.phase,
        offset,
        afc: !a.no_afc,
        trajectory_symbols: 0,
        ..DemodParams::default()
    };
    for w in dp.warnings(&sig) {
        eprintln!("warning: {w}");
    }
    let r = if a.isd.is_empty() {
        phaseplane::demodulate(&sig, &sel, &dp, &sa_dsp::no_progress)
            .map_err(|e| op_error("Demodulation", e))?
    } else {
        let (ip, steps, auto) = isd_args(&a.isd, &dp)?;
        let mut ses = sa_analysis::isd::IsdSession::new(&sig, &sel, &ip, &sa_dsp::no_progress)
            .map_err(|e| op_error("ISD corrector", e))?;
        if auto {
            let r = sa_analysis::isd::auto_degree(
                &ses,
                &sa_analysis::isd::AUTO_DEGREES,
                steps,
                &sa_dsp::no_progress,
            )
            .map_err(|e| op_error("ISD corrector", e))?;
            let tried: Vec<String> = r
                .trials
                .iter()
                .map(|t| format!("X^{} {:.2} dB", t.degree, t.best_mer))
                .collect();
            eprintln!(
                "ISD auto ({steps} steps per degree, MER before {:.2} dB): {} → X^{}",
                ses.mer_before(),
                tried.join(", "),
                r.degree
            );
            ses = r.session;
        } else {
            for _ in 0..steps {
                ses.step();
                if let Some(l) = ses.status_line() {
                    eprintln!("{l}");
                }
            }
        }
        if ses.history().is_empty() {
            phaseplane::demodulate(&sig, &sel, &dp, &sa_dsp::no_progress)
                .map_err(|e| op_error("Demodulation", e))?
        } else {
            eprintln!("Corr-ON: demodulating the corrected signal");
            ses.demodulate_corrected(&dp, &sa_dsp::no_progress, &mut |_| {})
                .map_err(|e| op_error("Demodulation", e))?
        }
    };
    let mut idx = r.indices();
    if a.swap_iq {
        idx = phaseplane::bits::swap_iq(&idx, &r.constellation);
    }
    let bits = phaseplane::bits::symbol_bits(&idx, &r.constellation, a.differential);
    if r.truncated {
        eprintln!(
            "warning: only the first {} of {} symbols are stored; the bit stream covers them \
             only (select a shorter fragment with --t)",
            r.symbols.len(),
            r.stats.symbols
        );
    }
    if let Some(path) = &a.bits {
        if sa_io::same_file(path, &a.file) {
            bail!("refusing to overwrite the source file {}", a.file.display());
        }
        let codes = phaseplane::bits::symbol_codes(&idx, &r.constellation, a.differential);
        let data = phaseplane::bits::format_for(&r.constellation, &bits, &codes, fmt);
        std::fs::write(path, data).with_context(|| format!("writing {}", path.display()))?;
    }
    let st = &r.stats;
    if a.json {
        let v = serde_json::json!({
            "constellation": r.constellation.describe(),
            "stats": st,
            "offset_detection": r.offset_detection,
            "offset": r.params.offset == OffsetMode::On,
            "range": r.range,
            "bits": bits.len(),
            "truncated": r.truncated,
            "warnings": dp.warnings(&sig),
            "hint": if a.isd.is_empty() { phaseplane::isd_hint(&r, true) } else { None },
            // SA's tracked Carrier / BR fields: entered → final values of the loops.
            "tracked": {
                "entered_carrier_hz": dp.carrier,
                "entered_br": dp.br,
                "carrier_hz": st.final_carrier_hz,
                "br": st.final_br,
                "carrier_delta_hz": st.final_carrier_hz - dp.carrier,
                "br_delta_ppm": (st.final_br / dp.br - 1.0) * 1e6,
            },
        });
        writeln!(out, "{}", serde_json::to_string_pretty(&v)?)?;
        return Ok(());
    }
    writeln!(
        out,
        "PhasePlane {}: {} symbols, MER {:.2} dB (EVM {:.2} %), S/N {:.2} dB",
        r.constellation.describe(),
        st.symbols,
        st.mer_db,
        st.evm_pct,
        st.snr_db
    )?;
    writeln!(
        out,
        "  carrier {} ({:.2}), clock {} ({:.1} dB)",
        if st.carrier_locked {
            "locked"
        } else {
            "NOT locked"
        },
        st.carrier_lock,
        if st.clock_locked {
            "locked"
        } else {
            "NOT locked"
        },
        st.clock_lock_db
    )?;
    writeln!(
        out,
        "  final Fc {:.4} Hz{}, Br {:.6} Bd",
        st.final_carrier_hz,
        st.afc_offset_hz
            .map(|f| format!(" (AFC {f:+.3} Hz)"))
            .unwrap_or_default(),
        st.final_br
    )?;
    writeln!(
        out,
        "  tracked: Carrier {:.2} -> {:.2} Hz ({:+.2} Hz), BR {:.2} -> {:.2} Bd ({:+.0} ppm)",
        dp.carrier,
        st.final_carrier_hz,
        st.final_carrier_hz - dp.carrier,
        dp.br,
        st.final_br,
        (st.final_br / dp.br - 1.0) * 1e6
    )?;
    // The PhasePlane's hint: the clock is known here (--br is entered).
    if let Some(h) = phaseplane::isd_hint(&r, true)
        && a.isd.is_empty()
    {
        writeln!(out, "  {h}; e.g. --isd mode=xn --isd auto")?;
    }
    if let Some(d) = r.offset_detection {
        writeln!(
            out,
            "  offset mode: {} (confidence {:.2}; MER {:.1} dB without / {:.1} dB with offset)",
            if d.offset { "OQPSK" } else { "none" },
            d.confidence,
            d.mer_normal_db,
            d.mer_offset_db
        )?;
    }
    if let Some(path) = &a.bits {
        writeln!(
            out,
            "Wrote {} bits ({}) to {}",
            bits.len(),
            fmt.name(),
            path.display()
        )?;
    }
    Ok(())
}

fn run_op(a: &OpArgs, out: &mut impl Write) -> Result<()> {
    use sa_analysis::{OpError, Operation};
    let mut kv: Vec<(String, String)> = Vec::new();
    for (k, v) in [
        ("sr", a.sr),
        ("hz", a.hz),
        ("guard", a.guard),
        ("transition", a.transition),
        ("threshold", a.threshold),
    ] {
        if let Some(v) = v {
            kv.push((k.into(), v.to_string()));
        }
    }
    for p in a.params.iter().chain(&a.kv) {
        let (k, v) = p
            .split_once('=')
            .with_context(|| format!("expected KEY=VALUE, got '{p}'"))?;
        kv.push((k.into(), v.into()));
    }
    let op = Operation::parse(&a.name, &kv).map_err(anyhow::Error::msg)?;
    guard_save(&a.output, a.format, &a.file)?;
    // Parameters (Br, Hz scale…) of a file written by Signals Analyzer carry over (G-5).
    let doc = fsk_cmd::load_doc(&a.file, &a.raw.with_segment(&a.seg), a.channel)?;
    let sig = doc.signal;
    let sel = cli_selection(sig.info.sample_rate, a.time, a.freq);
    let d = op
        .apply(&sig, &sel, &doc.params, &sa_dsp::no_progress)
        .map_err(|e| match e {
            OpError::Cancelled => anyhow::anyhow!("cancelled"),
            OpError::Invalid(m) => anyhow::anyhow!("{}: {m}", op.kind.name()),
        })?;
    let y = &d.signal;
    let mut meta = sa_analysis::ops::doc_meta(&d.record, &d.params);
    // The level band follows the chain (e.g. a Copy of an up-sampled file).
    meta.level_band = sa_analysis::levels::level_band_inherited(&d.record, doc.level_band);
    let meta = meta.to_json();
    save_signal(
        &a.output,
        &y.samples,
        y.info.sample_rate,
        a.format,
        Some(&meta),
    )?;
    writeln!(out, "{}", d.label)?;
    writeln!(
        out,
        "Wrote {} {} samples at {} Hz ({:.6} s) to {}",
        y.info.len,
        match y.info.kind {
            sa_core::SignalKind::Real => "real",
            sa_core::SignalKind::Complex => "I/Q",
        },
        y.info.sample_rate,
        y.info.duration_secs(),
        a.output.display()
    )?;
    let rate = y.info.sample_rate;
    if matches!(a.format, SaveFormat::WavF32 | SaveFormat::WavPcm16) && rate.fract() != 0.0 {
        writeln!(
            out,
            "Note: the WAV header stores {} Hz; the exact sample rate is {rate} Hz \
             (kept in the file's saSR chunk)",
            rate.round()
        )?;
    }
    writeln!(
        out,
        "Op: {}",
        serde_json::json!({"name": d.record.name, "params": d.record.params})
    )?;
    Ok(())
}

/// Save As (E-1): WAV (float32 / PCM16) or RAW (float32 / int16, little-endian);
/// complex signals as stereo WAV (L = I, R = Q) or interleaved I/Q RAW.
fn save_signal(
    path: &PathBuf,
    s: &Samples,
    sr: f64,
    f: SaveFormat,
    meta: Option<&str>,
) -> Result<()> {
    let ctx = || format!("writing {}", path.display());
    // Readers open the file as I/Q when its metadata says so.
    let meta = meta.map(|m| sa_core::DocMeta::with_iq(m, matches!(s, Samples::Complex(_))));
    let meta = meta.as_deref();
    match f {
        SaveFormat::WavF32 => {
            sa_io::write_wav_file_meta(path, s, sr, WavSampleFormat::Float32, meta)
                .with_context(ctx)
        }
        SaveFormat::WavPcm16 => {
            sa_io::write_wav_file_meta(path, s, sr, WavSampleFormat::Pcm16, meta).with_context(ctx)
        }
        SaveFormat::RawF32 | SaveFormat::RawI16 => {
            let t = if matches!(f, SaveFormat::RawF32) {
                SampleType::F32
            } else {
                SampleType::I16
            };
            // An hz_scale trace (Hz values) is refused in int16 before the file is created.
            sa_io::check_hz_scale_format(meta, t).with_context(ctx)?;
            let mut w = std::io::BufWriter::new(std::fs::File::create(path).with_context(ctx)?);
            sa_io::write_raw(&mut w, s, t, Endianness::Little).with_context(ctx)?;
            w.flush().with_context(ctx)?;
            // Sidecar with the exact SR and format, used by Open As Data.
            let fmt = RawFormat {
                sample_type: t,
                endianness: Endianness::Little,
                interleaved_iq: matches!(s, Samples::Complex(_)),
                sample_rate: sr,
                ..RawFormat::default()
            };
            sa_io::write_sidecar_meta(path, &fmt, meta).with_context(ctx)?;
            Ok(())
        }
        SaveFormat::Sigmf => {
            // The RF centre of the document (kept / moved by its operations, F-11).
            let frequency = meta
                .and_then(sa_core::DocMeta::parse)
                .and_then(|m| m.params.rf_centre);
            let opts = sa_io::sigmf::WriteOptions {
                frequency,
                sa_meta: meta,
                ..Default::default()
            };
            sa_io::sigmf::write_sigmf(path, s, sr, &opts).with_context(ctx)?;
            Ok(())
        }
    }
}

/// G-2 for Save As: none of the files written for `out` in `f` (both files of a SigMF pair)
/// may be one of the files of the source `src` (both files of a SigMF pair).
pub(crate) fn guard_save(
    out: &std::path::Path,
    f: SaveFormat,
    src: &std::path::Path,
) -> Result<()> {
    let targets = if matches!(f, SaveFormat::Sigmf) {
        let (m, d) = sa_io::sigmf::output_paths(out);
        vec![m, d]
    } else {
        vec![out.to_path_buf()]
    };
    for s in sa_io::sigmf::companion_paths(src) {
        for t in &targets {
            guard_output(t, &s)?;
        }
    }
    Ok(())
}

/// RAW format of `file`: a WAV from its header (an error for codecs that cannot be read as
/// data), else the sidecar or file-name hints; overridden by the explicit flags through SA's
/// Use options model (a stereo WAV stays two channels).
fn raw_format(file: &std::path::Path, r: &RawArgs) -> Result<RawFormat> {
    let (base, wav) =
        sa_io::forced_data_format(file).with_context(|| format!("opening {}", file.display()))?;
    let ov = sa_io::DataOverrides {
        sample_type: r.sample_type,
        iq: r.iq,
        endianness: r.endian.map(|e| match e {
            Endian::Little => Endianness::Little,
            Endian::Big => Endianness::Big,
        }),
        sample_rate: r.raw_sr,
        data_start: r.data_start,
        prescale: r.prescale,
        channels: r.raw_channels,
        channel: r.raw_channel,
    };
    let f = ov
        .apply(&base, wav)
        .with_context(|| format!("opening {}", file.display()))?;
    if r.raw_sr.is_none()
        && !wav
        && sa_io::read_sidecar(file).is_none()
        && sa_io::RawHints::from_path(file).sample_rate.is_none()
    {
        eprintln!(
            "note: {}: no sample rate given (--raw-sr) or found in the file name / sidecar; \
             using {} Hz",
            file.display(),
            f.sample_rate
        );
    }
    Ok(f)
}

/// Open a WAV file; when it has no RIFF header the error says how to read it as data.
fn open_wav(file: &std::path::Path) -> Result<WavFile> {
    WavFile::open(file).with_context(|| {
        if sa_io::not_wav_hint(file) {
            format!(
                "opening {}: not a WAV file — to read it as raw samples use --raw (or --type \
                 cf32/cs16/cu8/i16…) with --raw-sr",
                file.display()
            )
        } else {
            format!("opening {}", file.display())
        }
    })
}

/// A stereo WAV whose Signals Analyzer metadata says it holds I/Q.
fn wav_is_iq(w: &WavFile) -> bool {
    let f = w.format();
    f.channels >= 2
        && f.sa_meta
            .as_deref()
            .and_then(sa_core::DocMeta::parse)
            .is_some_and(|m| m.is_iq())
}

/// Load a signal: RAW with --raw/--type, else WAV channel `channel` (or I/Q with --iq, or
/// when the file's metadata says I/Q, unless --no-iq).
fn load_signal(file: &PathBuf, r: &RawArgs, channel: u16) -> Result<sa_core::Signal> {
    let go = &mut |_| std::ops::ControlFlow::Continue(());
    if r.is_sigmf(file) {
        // SigMF: `channel` is the channel of a multi-channel recording (0-based).
        let rec = open_sigmf(file, r)?;
        return read_sigmf(&rec, r, channel, file);
    }
    if r.is_raw(file) {
        let f = RawFile::open(file, raw_format(file, r)?)
            .with_context(|| format!("opening {}", file.display()))?;
        let e = f.extent();
        return Ok(f.read_segment_with_progress(r.segment(&e)?, go)?);
    }
    let w = open_wav(file)?;
    let sel = if r.iq || (!r.no_iq && wav_is_iq(&w)) {
        ChannelSelection::IQ
    } else {
        ChannelSelection::Single(channel)
    };
    let e = w.extent(sel);
    Ok(w.read_segment_with_progress(sel, r.segment(&e)?, go)?)
}

/// Read channel `channel` of a SigMF recording (only the segment of `r`, if any).
fn read_sigmf(
    rec: &sa_io::sigmf::Recording,
    r: &RawArgs,
    channel: u16,
    file: &std::path::Path,
) -> Result<sa_core::Signal> {
    let e = rec.extent();
    rec.read_segment_with_progress(channel, r.segment(&e)?, &mut |_| {
        std::ops::ControlFlow::Continue(())
    })
    .with_context(|| format!("reading {}", file.display()))
}

/// Max-pool groups of `factor` bins in every column (keeps narrow lines visible).
fn pool_bins(data: &[f32], bins: usize, factor: usize) -> (Vec<f32>, usize) {
    let out_bins = bins.div_ceil(factor);
    let cols = data.len() / bins.max(1);
    let mut out = Vec::with_capacity(cols * out_bins);
    for c in 0..cols {
        let col = &data[c * bins..(c + 1) * bins];
        out.extend(
            col.chunks(factor)
                .map(|g| g.iter().copied().fold(f32::NEG_INFINITY, f32::max)),
        );
    }
    (out, out_bins)
}

fn sonogram(a: &SonogramArgs, out: &mut impl Write) -> Result<()> {
    let window = sa_dsp::WindowKind::parse(&a.win, a.beta)
        .with_context(|| format!("unknown window '{}'", a.win))?;
    let palette = sa_render::Palette::parse(&a.palette)
        .with_context(|| format!("unknown palette '{}'", a.palette))?;
    let sa_scale = match a.scale.to_ascii_lowercase().as_str() {
        "sa" => true,
        "dbfs" => false,
        other => bail!("unknown scale '{other}' (sa, dbfs)"),
    };
    let params = sa_dsp::StftParams {
        fft_size: a.fft,
        hop: a.hop.unwrap_or(a.fft),
        window,
    };
    let doc = fsk_cmd::load_doc(&a.file, &a.raw.with_segment(&a.seg), a.channel)?;
    let sig = doc.signal;
    let stft = sa_dsp::Stft::new(params, sig.samples.kind())?;
    let cols = stft.n_columns(sig.samples.len());
    if cols == 0 {
        bail!("the signal is empty");
    }
    let pool = cols.div_ceil(a.max_width.max(1)).max(1);
    let factor = stft.n_bins().div_ceil(a.max_height.max(1)).max(1);
    let spec = stft.compute_all(&sig.samples, pool);
    let (data, bins) = if factor > 1 {
        pool_bins(&spec.data, spec.bins, factor)
    } else {
        (spec.data, spec.bins)
    };
    let k = sa_dsp::level::sa_level_k(&params, sig.samples.kind()) as f32;
    if let Some(t) = a.top
        && sa_scale
        && !a.alc
        && t < 0.0
    {
        eprintln!(
            "warning: --top {t} is below 0 dB, but on SA's scale (--scale sa) 0 dB is silence; \
             a dBFS value needs --scale dbfs"
        );
    }
    // Levels come from the plain picture (HRes distorts them), as in the app.
    let (top_db, range_db, auto) = match a.top {
        Some(t) => (t, a.image.unwrap_or(50.0), false),
        None if a.alc => (0.0, a.image.unwrap_or(50.0), false),
        None => {
            // A Filter / up-sampling result (or a child of one): the band saved with the
            // file (as the app, `levels::level_band_of_meta`).
            let band = doc.level_band;
            let (sr, n) = (sig.info.sample_rate, a.fft as f64);
            let complex = sig.samples.kind() == sa_core::SignalKind::Complex;
            let freq_of = |k: usize| {
                let b = (k * factor) as f64 + (factor as f64 - 1.0) / 2.0;
                if complex {
                    (b - n / 2.0) * sr / n
                } else {
                    b * sr / n
                }
            };
            if sa_scale {
                let keep: Vec<bool> = (0..bins)
                    .map(|i| band.is_none_or(|(lo, hi)| (lo..=hi).contains(&freq_of(i))))
                    .collect();
                let all = !keep.iter().any(|&x| x);
                let vals: Vec<f32> = data
                    .chunks(bins.max(1))
                    .flat_map(|col| {
                        col.iter()
                            .zip(&keep)
                            .filter(|(_, k)| all || **k)
                            .map(|(v, _)| *v)
                    })
                    .collect();
                let stride = vals.len().div_ceil(sa_analysis::levels::MAX_SAMPLES).max(1);
                let vals: Vec<f32> = vals
                    .into_iter()
                    .step_by(stride)
                    .filter(|v| v.is_finite())
                    .collect();
                match sa_analysis::levels::stats_sa(sa_analysis::levels::sa_values(vals, k)) {
                    Some(st) => {
                        let (top, range) = sa_analysis::levels::auto_levels(&st);
                        match a.image {
                            // A given range keeps the floor rule of the Image box.
                            Some(r) => (sa_analysis::levels::auto_top_db(&st, r), r, true),
                            None => (top, range, true),
                        }
                    }
                    None => (80.0, a.image.unwrap_or(80.0), true),
                }
            } else {
                let image = a.image.unwrap_or(50.0);
                (
                    sa_analysis::levels::auto_top_db_band(&data, bins, freq_of, band, image)
                        .unwrap_or(0.0),
                    image,
                    true,
                )
            }
        }
    };
    // HRes (SA's method) on the displayed columns: one image pixel per pooled bin.
    let (data, peaks) = if a.hres {
        let len = sa_dsp::hres::hres_kernel_bins(
            sa_dsp::hres::hres_kernel_px(bins as f64, bins as f64),
            1.0,
        );
        let mut d = data;
        let mut p = spec.peaks;
        let mut scratch = Vec::new();
        for (col, pk) in d.chunks_mut(bins.max(1)).zip(p.iter_mut()) {
            for v in col.iter_mut() {
                *v = sa_dsp::level::sa_level(*v, k);
            }
            let n = col.len();
            sa_dsp::hres::hres_view_column(col, len, 0..n, &mut scratch);
            *pk = sa_dsp::FLOOR_DB;
            for v in col.iter_mut() {
                *v = sa_dsp::level::dbfs_from_sa_level(*v, k);
                *pk = pk.max(*v);
            }
        }
        (d, p)
    } else {
        (data, spec.peaks)
    };
    let map = sa_render::LevelMap {
        top_db,
        range_db,
        alc: a.alc,
    };
    let img = sa_render::render_columns_scaled(
        &data,
        &peaks,
        bins,
        &map,
        palette,
        if sa_scale { k } else { 0.0 },
    );
    img.save_png(&a.output)
        .with_context(|| format!("writing {}", a.output.display()))?;
    writeln!(
        out,
        "Wrote {}x{} sonogram ({} FFT columns, {} per pixel; {} bins, {} per pixel; {} Hz/bin) to {}",
        img.width,
        img.height,
        cols,
        pool,
        stft.n_bins(),
        factor,
        sig.info.sample_rate / a.fft as f64,
        a.output.display()
    )?;
    if !a.alc {
        writeln!(
            out,
            "  Top {top_db:.1} {}{}, Image {range_db:.1} dB",
            if sa_scale { "dB (SA)" } else { "dBFS" },
            if auto { " (auto)" } else { "" },
        )?;
    }
    Ok(())
}

/// `sa preview`: the explorer's preview (probe → bounded strided read → envelope + quick
/// sonogram) without the UI.
fn preview(a: &PreviewArgs, out: &mut impl Write) -> Result<()> {
    // A SigMF archive: the recording of --recording.
    let probe = if a.raw.is_sigmf(&a.file) {
        sa_io::FileProbe::probe_sigmf(&a.file, a.raw.recording_index()?)
    } else {
        sa_io::FileProbe::probe(&a.file)
    }
    .with_context(|| format!("opening {}", a.file.display()))?;
    writeln!(out, "File: {}", a.file.display())?;
    writeln!(out, "Detected: {}", probe.format_line())?;
    if let Some(n) = &probe.note {
        writeln!(out, "Note: {n}")?;
    }
    for l in probe.express_lines() {
        writeln!(out, "  {l}")?;
    }
    let use_options = a.raw.raw
        || a.raw.sample_type.is_some()
        || a.raw.iq
        || a.raw.raw_sr.is_some()
        || a.raw.endian.is_some()
        || a.raw.data_start.is_some()
        || a.raw.prescale.is_some()
        || a.raw.raw_channels.is_some()
        || a.raw.raw_channel.is_some();
    let fmt = if use_options {
        let f = raw_format(&a.file, &a.raw)?;
        writeln!(
            out,
            "Use options: {}, {} Hz",
            f.short_description(),
            f.sample_rate
        )?;
        f
    } else {
        probe
            .default_format()
            .context("this codec cannot be read as data (no preview)")?
    };
    let plan = sa_io::ReadPlan {
        columns: a.columns.max(1),
        min_frames: a.fft.max(8),
        budget_bytes: a.budget_mb.max(1) << 20,
    };
    let t0 = std::time::Instant::now();
    // Use options read the given file; a SigMF pair's own format its .sigmf-data.
    let data_path = if use_options {
        a.file.as_path()
    } else {
        probe.data_path()
    };
    let read = sa_io::read_strided(data_path, &fmt, &plan, &|| false)
        .with_context(|| format!("reading {}", a.file.display()))?;
    let pv = sa_analysis::preview::compute(
        &read.chunks,
        read.total_frames,
        read.whole,
        fmt.sample_rate,
        &sa_analysis::preview::PreviewParams {
            fft_size: a.fft.max(8),
            ..Default::default()
        },
        &|| false,
    )
    .map_err(|_| anyhow::anyhow!("cancelled"))?;
    writeln!(
        out,
        "Read: {} bytes in {} columns ({}), {} ms",
        read.bytes_read,
        pv.cols,
        if read.whole {
            "whole file"
        } else {
            "decimated"
        },
        t0.elapsed().as_millis()
    )?;
    writeln!(
        out,
        "Frames: {} ({:.3} s, {})",
        pv.total_frames,
        pv.duration_secs(),
        if pv.kind == sa_core::SignalKind::Complex {
            "complex I/Q"
        } else {
            "real"
        }
    )?;
    writeln!(out, "Envelope peak: {:.6} ({})", pv.peak, dbfs(pv.peak))?;
    if let Some((f, db)) = pv.strongest() {
        writeln!(out, "Strongest line: {f:.1} Hz, {db:.1} dB (SA dB)")?;
    }
    writeln!(
        out,
        "Level (SA dB): floor {:.1} dB, top {:.1} dB",
        pv.floor_db, pv.top_db
    )?;
    if let Some(o) = &a.output
        && pv.cols > 0
    {
        let img = sa_render::render_columns_scaled(
            &pv.sono,
            &pv.peaks,
            pv.bins,
            &sa_render::LevelMap {
                top_db: pv.top_db,
                range_db: pv.range_db,
                alc: false,
            },
            sa_render::Palette::Sa,
            pv.level_k,
        );
        img.save_png(o)
            .with_context(|| format!("writing {}", o.display()))?;
        writeln!(
            out,
            "Wrote {}x{} preview to {}",
            img.width,
            img.height,
            o.display()
        )?;
    }
    Ok(())
}

fn dbfs(v: f32) -> String {
    if v > 0.0 {
        format!("{:.2} dBFS", 20.0 * f64::from(v).log10())
    } else {
        "-inf dBFS".into()
    }
}

fn print_stats(out: &mut impl Write, label: &str, s: &Samples) -> Result<()> {
    let st: Vec<(f32, f32)> = s
        .component_stats()
        .iter()
        .map(|c| (c.peak, c.rms))
        .collect();
    print_component_stats(out, label, &st)
}

/// Peak / RMS lines: one component (real) or two (I, Q).
fn print_component_stats(out: &mut impl Write, label: &str, st: &[(f32, f32)]) -> Result<()> {
    let labels: &[&str] = if st.len() == 2 { &[" I", " Q"] } else { &[""] };
    for (&(peak, rms), l) in st.iter().zip(labels) {
        writeln!(
            out,
            "  {label}{l}: peak {peak:.6} ({}), RMS {rms:.6} ({})",
            dbfs(peak),
            dbfs(rms)
        )?;
    }
    Ok(())
}

/// Peak and RMS of each component of channel `channel` of a SigMF recording, read in blocks
/// (a multi-GB recording is never decoded as a whole).
fn sigmf_channel_stats(rec: &sa_io::sigmf::Recording, channel: u16) -> Result<Vec<(f32, f32)>> {
    const BLOCK: u64 = 1 << 20;
    let comps = if rec.meta.datatype.complex { 2 } else { 1 };
    let (mut peak, mut sum) = (vec![0f32; comps], vec![0f64; comps]);
    // The capture segments (headers between them are not samples), or the whole data.
    let base = rec.format(channel);
    let formats: Vec<RawFormat> = if rec.segments.is_empty() {
        vec![base]
    } else {
        rec.segments
            .iter()
            .map(|&(s, l)| RawFormat {
                data_start: s,
                data_len: Some(l),
                ..base
            })
            .collect()
    };
    let mut total = 0u64;
    for fmt in formats {
        let f = RawFile::open(&rec.data_path, fmt)
            .with_context(|| format!("opening {}", rec.data_path.display()))?;
        let frames = f.frames();
        total += frames;
        let mut start = 0;
        while start < frames {
            match f.read_range(start, BLOCK)? {
                Samples::Real(v) => {
                    for &x in v.iter() {
                        peak[0] = peak[0].max(x.abs());
                        sum[0] += f64::from(x) * f64::from(x);
                    }
                }
                Samples::Complex(v) => {
                    for z in v.iter() {
                        peak[0] = peak[0].max(z.re.abs());
                        peak[1] = peak[1].max(z.im.abs());
                        sum[0] += f64::from(z.re) * f64::from(z.re);
                        sum[1] += f64::from(z.im) * f64::from(z.im);
                    }
                }
            }
            start += BLOCK;
        }
    }
    let n = total.max(1) as f64;
    Ok(peak
        .into_iter()
        .zip(sum)
        .map(|(p, s)| (p, (s / n).sqrt() as f32))
        .collect())
}

fn info(a: &InfoArgs, out: &mut impl Write) -> Result<()> {
    writeln!(out, "File: {}", a.file.display())?;
    if a.seg.is_set() {
        return info_segment(a, out);
    }
    if a.raw.is_sigmf(&a.file) {
        let rec = open_sigmf(&a.file, &a.raw)?;
        let m = &rec.meta;
        writeln!(out, "Format: SigMF {}", m.datatype)?;
        writeln!(
            out,
            "Kind: {}",
            if m.datatype.complex {
                "complex (I/Q)"
            } else {
                "real"
            }
        )?;
        writeln!(out, "Data file: {}", rec.data_path.display())?;
        writeln!(out, "Data size: {} bytes", rec.data_len)?;
        writeln!(out, "Duration: {:.6} s", rec.duration_secs())?;
        for (k, v) in rec.info_lines(usize::MAX) {
            if k.is_empty() {
                writeln!(out, "  {v}")?;
            } else {
                writeln!(out, "{k}: {v}")?;
            }
        }
        sigmf_annotation_checks(out, &rec)?;
        let ext = rec.extension_lines();
        if !ext.is_empty() {
            writeln!(out, "Metadata:")?;
            for (k, v) in ext {
                writeln!(out, "  {k} = {v}")?;
            }
        }
        writeln!(out, "Statistics:")?;
        for c in 0..m.num_channels {
            let st = sigmf_channel_stats(&rec, c)?;
            print_component_stats(out, &format!("channel {}", c + 1), &st)?;
        }
        return Ok(());
    }
    if a.raw.is_raw(&a.file) {
        let fmt = raw_format(&a.file, &a.raw)?;
        if let Some(c) = sa_io::RawHints::from_path(&a.file).center_hz {
            writeln!(out, "Centre frequency (file name): {c} Hz")?;
        }
        let f =
            RawFile::open(&a.file, fmt).with_context(|| format!("opening {}", a.file.display()))?;
        let frames = f.frames();
        writeln!(out, "Format: {}", fmt.short_description())?;
        writeln!(
            out,
            "Kind: {}",
            if fmt.interleaved_iq {
                "complex (I/Q)"
            } else {
                "real"
            }
        )?;
        writeln!(out, "File size: {} bytes", f.file_len())?;
        writeln!(out, "Sample rate: {} Hz", fmt.sample_rate)?;
        writeln!(out, "Samples: {frames}")?;
        writeln!(out, "Duration: {:.6} s", frames as f64 / fmt.sample_rate)?;
        writeln!(out, "Statistics:")?;
        print_stats(out, "data", &f.read()?)?;
        return Ok(());
    }

    let w = open_wav(&a.file)?;
    let f = w.format();
    writeln!(out, "Format: {}", f.short_description())?;
    writeln!(
        out,
        "Codec: {} (format tag 0x{:04X})",
        f.codec, f.raw_format_tag
    )?;
    if f.extensible {
        writeln!(
            out,
            "Extensible: sub-format 0x{:04X}, valid bits {}, channel mask 0x{:X}",
            f.format_tag,
            f.valid_bits.unwrap_or(f.bits_per_sample),
            f.channel_mask.unwrap_or(0)
        )?;
    }
    writeln!(out, "Channels: {}", f.channels)?;
    // A WAV is loaded as real (one channel) unless the user picks "Load all samples as I/Q"
    // or its metadata says I/Q.
    let iq = wav_is_iq(&w);
    if iq && !a.raw.no_iq {
        writeln!(
            out,
            "Kind: complex (I/Q, L = I, R = Q; from the file's metadata)"
        )?;
    } else {
        writeln!(
            out,
            "Kind: real{}",
            if f.channels >= 2 {
                " (stereo: can be loaded as complex I/Q)"
            } else {
                ""
            }
        )?;
    }
    writeln!(out, "Bits per sample: {}", f.bits_per_sample)?;
    writeln!(out, "Sample rate: {} Hz", f.sample_rate)?;
    writeln!(out, "Frames: {}", f.frames)?;
    writeln!(out, "Duration: {:.6} s", f.duration_secs())?;
    writeln!(out, "Chunks: {}", f.chunks.join(", "))?;
    if let Some(d) = &f.ds64 {
        writeln!(
            out,
            "Container: RF64 (ds64 data size {} bytes{})",
            d.data_size,
            if f.sample_count_mismatch() {
                format!(
                    "; sampleCount {} ignored, {} frames from the data size",
                    d.sample_count, f.frames
                )
            } else {
                String::new()
            }
        )?;
    } else if f.rf64 {
        writeln!(out, "Container: RF64 (no usable ds64 chunk)")?;
    }
    if let Some(a) = &f.auxi {
        if let Some(c) = a.center_hz {
            writeln!(out, "Centre frequency (auxi): {}", sa_io::sigmf::hz_text(c))?;
        }
        if let Some(t) = &a.start_utc {
            writeln!(out, "Date/time (auxi): {t}")?;
        }
        if let Some(m) = &a.radio_model {
            writeln!(out, "Radio (auxi): {m}")?;
        }
        if let Some(r) = a.recorder() {
            writeln!(out, "Recorder (auxi): {r}")?;
        }
        if let Some(sr) = a.sample_rate
            && (sr - f64::from(f.sample_rate)).abs() > 0.5
        {
            writeln!(
                out,
                "Warning: auxi sample rate {sr} Hz differs from the fmt chunk; using {} Hz",
                f.sample_rate
            )?;
        }
    }
    if f.truncated {
        writeln!(out, "Warning: data chunk is truncated")?;
    }
    if f.sample_type.is_none() {
        writeln!(
            out,
            "Statistics: not available (codec cannot be decoded yet)"
        )?;
        return Ok(());
    }
    writeln!(out, "Statistics:")?;
    for c in 0..f.channels {
        let s = w.read(ChannelSelection::Single(c))?;
        let label = ChannelSelection::Single(c).describe();
        print_stats(out, &label, &s)?;
    }
    Ok(())
}

/// Most annotations of a SigMF file whose in-band power `sa info` measures.
const MAX_ANNOTATION_CHECKS: usize = 50;

/// `sa info` of a SigMF file: for each annotation (F-11) the band as drawn on the plots
/// (relative to the centre, width) and a plain sanity check: the mean power inside the band
/// against the mean power of the neighbouring bands of the same width, from an averaged
/// spectrum of the annotated time span of channel 1 (at most its first 2^20 samples). Only for
/// annotations with both frequency edges; at most [`MAX_ANNOTATION_CHECKS`].
fn sigmf_annotation_checks(out: &mut impl Write, rec: &sa_io::sigmf::Recording) -> Result<()> {
    let set = rec.annotation_set(None);
    if set.is_empty() && set.dropped == 0 {
        return Ok(());
    }
    let sr = rec.meta.sample_rate;
    writeln!(out, "Annotation bands (relative to the centre):")?;
    for a in set.items().iter().take(MAX_ANNOTATION_CHECKS) {
        let mut line = format!("  Annotation {}:", a.number);
        let (Some(lo), Some(hi)) = (a.f_lo, a.f_hi) else {
            line.push_str(" no frequency band (not checked)");
            writeln!(out, "{line}")?;
            continue;
        };
        line.push_str(&format!(
            " {lo} … {hi} Hz, width {} Hz, {:.6} … {:.6} s",
            hi - lo,
            a.t0,
            a.t1
        ));
        let start = (a.t0 * sr).round().max(0.0) as u64;
        let len = ((a.t1 - a.t0) * sr).round().max(0.0) as u64;
        let len = len.min(sa_analysis::annotations::CONTRAST_MAX_SAMPLES as u64);
        if len < 64 {
            line.push_str("; in-band power not measured (the span has fewer than 64 samples)");
            writeln!(out, "{line}")?;
            continue;
        }
        let read =
            rec.read_segment_with_progress(0, Some(sa_io::Segment::new(start, len)), &mut |_| {
                std::ops::ControlFlow::Continue(())
            });
        match read {
            Err(e) => line.push_str(&format!("; in-band power not measured (reading the samples failed: {e})")),
            Ok(s) => match sa_analysis::annotations::band_contrast(&s.samples, sr, (0, s.info.len), (lo, hi)) {
                Some(c) => line.push_str(&format!(
                    "; in-band {:+.1} dB vs outside ({:.1} dB in the band, {:.1} dB around it)",
                    c.contrast_db(),
                    c.inside_db,
                    c.outside_db
                )),
                None => line.push_str(
                    "; in-band power not measured (the band is outside the spectrum or covers all of it)",
                ),
            },
        }
        writeln!(out, "{line}")?;
    }
    if set.len() > MAX_ANNOTATION_CHECKS {
        writeln!(out, "  … {} more", set.len() - MAX_ANNOTATION_CHECKS)?;
    }
    if set.dropped > 0 {
        writeln!(
            out,
            "  {} annotation(s) start after the last sample or end before the first: not listed",
            set.dropped
        )?;
    }
    for n in &set.notes {
        writeln!(out, "  Note: {n}")?;
    }
    Ok(())
}

/// `sa info --start / --duration` (U-7): the format, where the segment is, and the
/// statistics of the segment only (read straight from its position in the file).
fn info_segment(a: &InfoArgs, out: &mut impl Write) -> Result<()> {
    let raw = a.raw.with_segment(&a.seg);
    let go = &mut |_| std::ops::ControlFlow::Continue(());
    // Format line, extent, and the channels to report (label, samples).
    type Parts = Vec<(String, Samples)>;
    let (format, e, parts): (String, sa_io::Extent, Parts) = if raw.is_sigmf(&a.file) {
        let rec = open_sigmf(&a.file, &raw)?;
        let mut parts = Vec::new();
        for c in 0..rec.meta.num_channels {
            let s = read_sigmf(&rec, &raw, c, &a.file)?;
            parts.push((format!("channel {}", c + 1), s.samples));
        }
        (format!("SigMF {}", rec.meta.datatype), rec.extent(), parts)
    } else if raw.is_raw(&a.file) {
        let fmt = raw_format(&a.file, &raw)?;
        let f =
            RawFile::open(&a.file, fmt).with_context(|| format!("opening {}", a.file.display()))?;
        let e = f.extent();
        let s = f.read_segment_with_progress(raw.segment(&e)?, go)?;
        (fmt.short_description(), e, vec![("data".into(), s.samples)])
    } else {
        let w = open_wav(&a.file)?;
        let f = w.format();
        if f.sample_type.is_none() {
            bail!("{}: the codec cannot be decoded", a.file.display());
        }
        let e = w.extent(ChannelSelection::LEFT);
        let seg = raw.segment(&e)?;
        let mut parts = Vec::new();
        for c in 0..f.channels {
            let sel = ChannelSelection::Single(c);
            let s = w.read_segment_with_progress(sel, seg, go)?;
            parts.push((sel.describe(), s.samples));
        }
        (f.short_description(), e, parts)
    };
    let sr = e.sample_rate;
    let seg = raw.segment(&e)?.context("no segment")?;
    writeln!(out, "Format: {format}")?;
    writeln!(out, "Sample rate: {sr} Hz")?;
    writeln!(
        out,
        "File: {} samples, {:.6} s ({})",
        e.frames,
        e.duration_secs(),
        sa_io::segment::hms(e.duration_secs())
    )?;
    writeln!(out, "Segment: {}", seg.label(sr))?;
    writeln!(
        out,
        "Segment samples: {} … {} ({} samples, {:.6} s; time 0 = {} s in the file)",
        seg.start,
        seg.end(),
        seg.len,
        seg.duration_secs(sr),
        seg.start_secs(sr)
    )?;
    writeln!(out, "Statistics (segment):")?;
    for (label, s) in &parts {
        print_stats(out, label, s)?;
    }
    Ok(())
}

/// Number of sample components (I and Q counted separately) that clip when quantized to
/// 16-bit PCM (same rounding as the writer).
fn pcm16_clip_count(s: &Samples) -> usize {
    let clips = |v: f32| {
        let q = (f64::from(v) * 32768.0).round();
        !(-32768.0..=32767.0).contains(&q)
    };
    match s {
        Samples::Real(v) => v.iter().filter(|&&x| clips(x)).count(),
        Samples::Complex(v) => v
            .iter()
            .map(|c| usize::from(clips(c.re)) + usize::from(clips(c.im)))
            .sum(),
    }
}

impl GenArgs {
    /// The generator settings of these flags (the same [`sa_gen::GenSpec`] the app's Signal
    /// Generator dialog edits, GEN-2 CLI parity).
    fn spec(&self) -> Result<sa_gen::GenSpec> {
        let kind = sa_gen::GenKind::parse(
            self.kind
                .to_possible_value()
                .expect("no skipped kinds")
                .get_name(),
        )
        .expect("every CLI kind is a generator kind");
        let mut s = sa_gen::GenSpec::new(kind);
        s.sr = self.sr;
        s.dur = self.dur;
        s.freq = self.freq;
        s.baud = self.baud;
        s.amp = self.amp;
        s.complex = self.complex;
        s.snr = self.snr;
        s.seed = self.seed;
        s.order = self.order;
        s.pulse = match self.pulse {
            PulseKind::Rect => sa_gen::PulseKind::Rect,
            PulseKind::Rrc => sa_gen::PulseKind::Rrc,
            PulseKind::Gauss => sa_gen::PulseKind::Gauss,
        };
        s.alpha = self.alpha;
        s.bt = self.bt;
        s.shift = self.shift;
        s.levels = self.levels;
        s.h = self.h;
        s.multipath = self.multipath;
        s.oqpsk = self.oqpsk;
        s.doppler = self.doppler;
        s.add_tone = self.add_tone.clone();
        s.ofdm = self.ofdm.spec()?;
        Ok(s)
    }
}

fn gen_signal(a: &GenArgs, out: &mut impl Write) -> Result<()> {
    let spec = a.spec()?;
    let g = sa_gen::generate(&spec, &sa_gen::no_progress).map_err(|e| anyhow::anyhow!("{e}"))?;
    let (s, sr) = (g.samples, g.sample_rate);
    let fmt = match a.format {
        OutFormat::Pcm16 => SaveFormat::WavPcm16,
        OutFormat::F32 => SaveFormat::WavF32,
        OutFormat::RawF32 => SaveFormat::RawF32,
        OutFormat::RawI16 => SaveFormat::RawI16,
        OutFormat::Sigmf => SaveFormat::Sigmf,
    };
    if matches!(fmt, SaveFormat::WavPcm16 | SaveFormat::RawI16) {
        let clipped = pcm16_clip_count(&s);
        if clipped > 0 {
            eprintln!(
                "warning: {clipped} sample value(s) exceed the 16-bit PCM range and will be \
                 clipped; lower --amp, raise --snr or use --format f32"
            );
        }
    }
    // The settings go into the file (saOP chunk / sidecar), as the app's Save As does.
    let meta = sa_core::DocMeta {
        writer: format!("Signals Analyzer {}", env!("CARGO_PKG_VERSION")),
        op: sa_core::OpRecord::new(sa_gen::spec::GENERATE_OP, spec.op_params()),
        params: sa_core::SignalParams::default(),
        hints: sa_core::DemodHints::default(),
        iq: spec.complex,
        level_band: None,
    }
    .to_json();
    save_signal(&a.output, &s, sr, fmt, Some(&meta))?;
    writeln!(
        out,
        "Wrote {} samples ({:.3} s at {} Hz) to {}",
        s.len(),
        s.len() as f64 / sr,
        sr,
        a.output.display()
    )?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;

    /// Run the CLI with `args` and return its output.
    pub fn run(args: &[&str]) -> Result<String> {
        let cli = Cli::try_parse_from(std::iter::once("sa").chain(args.iter().copied()))?;
        let mut out = Vec::new();
        run_command(cli.command, &mut out)?;
        Ok(String::from_utf8(out)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Result<String> {
        let cli = Cli::try_parse_from(std::iter::once("sa").chain(args.iter().copied()))?;
        let mut out = Vec::new();
        run_command(cli.command, &mut out)?;
        Ok(String::from_utf8(out)?)
    }

    /// U-7: without --duration a segment runs to the end of the file but decodes at most the
    /// 600 MB budget; an explicit --duration is not capped; past the end is an error.
    #[test]
    fn segment_without_duration_is_capped_at_the_budget() {
        let cli = Cli::try_parse_from(["sa", "info", "x.cs16", "--start", "10"]).unwrap();
        let Command::Info(a) = cli.command else {
            panic!("not info")
        };
        let raw = a.raw.with_segment(&a.seg);
        // 1 hour of 2 MS/s I/Q: 8 bytes per frame in memory.
        let e = sa_io::Extent {
            frames: 7_200_000_000,
            frame_bytes: 4,
            decoded_frame_bytes: 8,
            sample_rate: 2e6,
        };
        let seg = raw.segment(&e).unwrap().unwrap();
        assert_eq!(seg, sa_io::Segment::new(20_000_000, 75_000_000));
        // A short tail: to the end.
        let short = sa_io::Extent {
            frames: 30_000_000,
            ..e
        };
        let seg = raw.segment(&short).unwrap().unwrap();
        assert_eq!(seg, sa_io::Segment::new(20_000_000, 10_000_000));
        // An explicit duration is read as asked.
        let raw = a.raw.with_segment(&SegArgs {
            start: Some(10.0),
            duration: Some(100.0),
        });
        let seg = raw.segment(&e).unwrap().unwrap();
        assert_eq!(seg.len, 200_000_000);
        let past = a.raw.with_segment(&SegArgs {
            start: Some(1e6),
            duration: None,
        });
        assert!(past.segment(&e).is_err());
    }

    #[test]
    fn negative_ranges_with_a_space_parse() {
        for args in [
            ["ofdm", "find-ct", "x.wav", "--f", "-6000:6000"],
            ["ofdm", "adp", "x.wav", "--f", "-6000:6000"],
            ["ofdm", "channels", "x.wav", "--t", "-1:5"],
            ["measure", "freq", "x.wav", "--f", "-500:500"],
        ] {
            let cli = Cli::try_parse_from(std::iter::once("sa").chain(args.iter().copied()));
            assert!(cli.is_ok(), "{args:?}: {:?}", cli.err());
        }
    }

    #[test]
    fn preview_and_data_options() {
        let dir = std::env::temp_dir().join(format!("sa-cli-preview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 6-byte junk header, then cf32 frames of a tone at +SR/4.
        let p = dir.join("x_8000SPS.dat");
        let mut bytes = vec![0x55u8; 6];
        for k in 0..16_000 {
            let ph = std::f64::consts::FRAC_PI_2 * k as f64;
            bytes.extend_from_slice(&(0.25 * ph.cos() as f32).to_le_bytes());
            bytes.extend_from_slice(&(0.25 * ph.sin() as f32).to_le_bytes());
        }
        std::fs::write(&p, &bytes).unwrap();
        let ps = p.to_str().unwrap();
        let png = dir.join("p.png");
        let text = run(&[
            "preview",
            ps,
            "--type",
            "cf32",
            "--data-start",
            "6",
            "--prescale",
            "2",
            "-o",
            png.to_str().unwrap(),
        ])
        .unwrap();
        assert!(
            text.contains("Use options: RAW f32 LE I/Q @6 ×2, 8000 Hz"),
            "{text}"
        );
        assert!(
            text.contains("Frames: 16000 (2.000 s, complex I/Q)"),
            "{text}"
        );
        assert!(text.contains("whole file"), "{text}");
        assert!(text.contains("Envelope peak: 0.5"), "{text}");
        assert!(text.contains("Strongest line: 2000.0 Hz"), "{text}");
        assert!(png.exists());
        // Without the data start the frames are misaligned: no clean line at 2000 Hz.
        let text = run(&["preview", ps, "--type", "cf32"]).unwrap();
        assert!(!text.contains("Strongest line: 2000.0 Hz"), "{text}");
        // Same options in `info`.
        let text = run(&["info", ps, "--type", "cf32", "--data-start", "6"]).unwrap();
        assert!(text.contains("Samples: 16000"), "{text}");
        // Channel 2 of 2 (Q) as a real signal.
        let text = run(&[
            "info",
            ps,
            "--type",
            "f32",
            "--data-start",
            "6",
            "--raw-channels",
            "2",
            "--raw-channel",
            "2",
        ])
        .unwrap();
        assert!(text.contains("Kind: real"), "{text}");
        assert!(text.contains("ch 2/2"), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn type_on_stereo_wav_keeps_channels() {
        let dir = std::env::temp_dir().join(format!("sa-cli-stwav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("st.wav");
        let v: Vec<sa_core::Complex32> = (0..8000)
            .map(|_| sa_core::Complex32::new(0.25, -0.5))
            .collect();
        sa_io::write_wav_file(
            &p,
            &Samples::Complex(v.into()),
            8000.0,
            WavSampleFormat::Pcm16,
        )
        .unwrap();
        let ps = p.to_str().unwrap();
        let text = run(&["info", ps, "--type", "i16"]).unwrap();
        assert!(text.contains("Duration: 1.000000 s"), "{text}");
        assert!(text.contains("ch 1/2"), "{text}");
        assert!(text.contains("peak 0.250000"), "{text}");
        let text = run(&["info", ps, "--raw-channel", "2"]).unwrap();
        assert!(text.contains("ch 2/2"), "{text}");
        assert!(text.contains("peak 0.500000"), "{text}");
        assert!(run(&["info", ps, "--raw-channel", "3"]).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn clip_count() {
        let s: Samples = vec![0.5f32, 1.0, -1.0, 0.9999, -1.2].into();
        assert_eq!(pcm16_clip_count(&s), 2); // 1.0 → 32768 and -1.2
        let c: Samples = vec![sa_core::Complex32::new(1.5, -1.5)].into();
        assert_eq!(pcm16_clip_count(&c), 2);
    }

    #[test]
    fn raw_sdr_file_detected_from_the_name() {
        let dir = std::env::temp_dir().join(format!("sa-cli-raw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 1000 complex f32 samples, no header; format and rate only in the name.
        let p = dir.join("SDRuno_20251021_071515Z_14485kHz.wav_10845000HZ_48000SPS.cf32");
        let bytes: Vec<u8> = (0..2000)
            .flat_map(|k| ((k as f32 * 0.01).sin() * 0.25).to_le_bytes())
            .collect();
        std::fs::write(&p, bytes).unwrap();
        let ps = p.to_str().unwrap();
        let text = run(&["info", ps]).unwrap();
        assert!(text.contains("Format: RAW f32 LE I/Q"), "{text}");
        assert!(text.contains("Sample rate: 48000 Hz"), "{text}");
        assert!(text.contains("Samples: 1000"), "{text}");
        assert!(
            text.contains("Centre frequency (file name): 10845000 Hz"),
            "{text}"
        );
        // Explicit flags win over the hints.
        let text = run(&["info", ps, "--type", "cs16", "--raw-sr", "1000"]).unwrap();
        assert!(text.contains("RAW i16 LE I/Q"), "{text}");
        assert!(text.contains("Sample rate: 1000 Hz"), "{text}");
        assert!(text.contains("Samples: 2000"), "{text}");
        // Operations take the same path.
        let out = dir.join("c.wav");
        run(&[
            "op",
            "copy",
            ps,
            "--t",
            "0:0.01",
            "-o",
            out.to_str().unwrap(),
        ])
        .unwrap();
        let text = run(&["info", out.to_str().unwrap()]).unwrap();
        assert!(text.contains("Sample rate: 48000 Hz"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// F-11: SigMF in `info`, `preview`, `op` (read and `--format sigmf`), `gen`; the source
    /// pair is never overwritten; archives pick a recording with `--recording`.
    #[test]
    fn sigmf_commands() {
        let dir = std::env::temp_dir().join(format!("sa-cli-sigmf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let g = dir.join("g.sigmf-meta");
        let gs = g.to_str().unwrap();
        run(&[
            "gen", "psk", "--order", "2", "--baud", "1200", "--freq", "1800", "--sr", "9600",
            "--dur", "0.5", "--format", "sigmf", "-o", gs,
        ])
        .unwrap();
        assert!(dir.join("g.sigmf-data").is_file());
        let data = dir.join("g.sigmf-data");
        let text = run(&["info", data.to_str().unwrap()]).unwrap();
        assert!(text.contains("Format: SigMF rf32_le"), "{text}");
        assert!(text.contains("Sample rate: 9600 Hz"), "{text}");
        assert!(text.contains("Samples: 4800"), "{text}");
        assert!(text.contains("SigMF version: 1.2.0"), "{text}");
        assert!(text.contains("Recorder: Signals Analyzer"), "{text}");
        let text = run(&["preview", gs]).unwrap();
        assert!(text.contains("Detected: SigMF rf32_le, 9600 Hz"), "{text}");
        assert!(text.contains("Frames: 4800"), "{text}");
        // An operation reads it; the output may not be the source pair.
        let e = run(&[
            "op",
            "copy",
            gs,
            "--format",
            "sigmf",
            "-o",
            data.to_str().unwrap(),
        ])
        .unwrap_err()
        .to_string();
        assert!(e.contains("refusing to overwrite"), "{e}");
        let e = run(&["op", "copy", gs, "-o", data.to_str().unwrap()])
            .unwrap_err()
            .to_string();
        assert!(e.contains("refusing to overwrite"), "{e}");
        let out = dir.join("c");
        run(&[
            "op",
            "copy",
            gs,
            "--t",
            "0:0.25",
            "--format",
            "sigmf",
            "-o",
            out.to_str().unwrap(),
        ])
        .unwrap();
        let text = run(&["info", dir.join("c.sigmf-meta").to_str().unwrap()]).unwrap();
        assert!(text.contains("Samples: 2400"), "{text}");
        // Forced data options read the .sigmf-data as RAW.
        let text = run(&[
            "info",
            data.to_str().unwrap(),
            "--type",
            "f32",
            "--raw-sr",
            "9600",
        ])
        .unwrap();
        assert!(text.contains("Format: RAW f32"), "{text}");
        // Malformed metadata: a clear error.
        std::fs::write(&g, r#"{"global": {"core:sample_rate": 1}}"#).unwrap();
        let e = format!("{:#}", run(&["info", gs]).unwrap_err());
        assert!(e.contains("core:datatype is missing"), "{e}");
        assert!(run(&["info", gs, "--recording", "2"]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gen_then_info() {
        let dir = std::env::temp_dir().join(format!("sa-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("bpsk.wav");
        let ps = p.to_str().unwrap();
        run(&[
            "gen", "bpsk", "--sr", "8000", "--freq", "1800", "--baud", "300", "--dur", "0.5",
            "--snr", "20", "-o", ps,
        ])
        .unwrap();
        let text = run(&["info", ps]).unwrap();
        assert!(text.contains("Format: PCM 16-bit"), "{text}");
        assert!(text.contains("Frames: 4000"), "{text}");
        assert!(text.contains("Duration: 0.500000 s"), "{text}");
        assert!(text.contains("channel L: peak"), "{text}");

        let p = dir.join("iq.wav");
        let ps = p.to_str().unwrap();
        run(&[
            "gen",
            "tone",
            "--complex",
            "--format",
            "f32",
            "--freq",
            "-500",
            "-o",
            ps,
        ])
        .unwrap();
        let text = run(&["info", ps]).unwrap();
        assert!(text.contains("Channels: 2"), "{text}");
        // The generator's metadata marks it I/Q (M7: reopens as I/Q); --no-iq: real stereo.
        assert!(text.contains("Kind: complex (I/Q"), "{text}");
        let t2 = run(&["info", ps, "--no-iq"]).unwrap();
        assert!(t2.contains("Kind: real (stereo"), "{t2}");
        assert!(text.contains("IEEE float 32-bit"), "{text}");
        assert!(text.contains("channel R: peak"), "{text}");

        // The same file read as RAW f32 I/Q: header bytes become samples, but it must decode.
        let text = run(&["info", ps, "--type", "f32", "--iq", "--raw-sr", "8000"]).unwrap();
        assert!(text.contains("Format: RAW f32 LE I/Q"), "{text}");
        assert!(text.contains("Kind: complex (I/Q)"), "{text}");
        assert!(text.contains("data I: peak"), "{text}");

        assert!(run(&["info", dir.join("missing.wav").to_str().unwrap()]).is_err());
        assert!(run(&["gen", "tone", "--sr", "0", "-o", ps]).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn gen_with_tones_then_sonogram() {
        let dir = std::env::temp_dir().join(format!("sa-cli-sono-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("qpsk_tone.wav");
        let ws = wav.to_str().unwrap();
        run(&[
            "gen",
            "qpsk",
            "--sr",
            "8000",
            "--freq",
            "1800",
            "--baud",
            "600",
            "--dur",
            "2",
            "--amp",
            "0.3",
            "--add-tone",
            "3000:0.2",
            "--snr",
            "30",
            "-o",
            ws,
        ])
        .unwrap();
        let png = dir.join("s.png");
        let ps = png.to_str().unwrap();
        let text = run(&[
            "sonogram",
            ws,
            "-o",
            ps,
            "--fft",
            "256",
            "--hop",
            "128",
            "--win",
            "hann",
            "--palette",
            "viridis",
            "--max-width",
            "50",
        ])
        .unwrap();
        // 1 + ceil((16000 − 256) / 128) = 124 columns → 3 per pixel → 42 px wide; 129 bins.
        assert!(
            text.contains("Wrote 42x129 sonogram (124 FFT columns, 3 per pixel"),
            "{text}"
        );
        let bytes = std::fs::read(&png).unwrap();
        assert_eq!(&bytes[1..4], b"PNG");
        let text = run(&["sonogram", ws, "-o", ps, "--max-height", "64", "--alc"]).unwrap();
        assert!(text.contains("x57 sonogram"), "{text}"); // 513 bins / 9 per pixel
        assert!(run(&["sonogram", ws, "-o", ps, "--win", "nope"]).is_err());
        assert!(run(&["sonogram", ws, "-o", ps, "--fft", "1000"]).is_err());
        assert!(run(&["gen", "tone", "--add-tone", "abc", "-o", ws]).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn op_command() {
        let dir = std::env::temp_dir().join(format!("sa-cli-op-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("in.wav");
        let ws = wav.to_str().unwrap();
        run(&[
            "gen",
            "tone",
            "--sr",
            "8000",
            "--freq",
            "1800",
            "--dur",
            "1",
            "--add-tone",
            "3000:0.2",
            "--format",
            "f32",
            "-o",
            ws,
        ])
        .unwrap();
        let before = std::fs::read(&wav).unwrap();
        let o = dir.join("f.wav");
        let os = o.to_str().unwrap();
        let text = run(&["op", "filter", ws, "--f", "1500:2100", "-o", os]).unwrap();
        assert!(text.contains("Filter 1500–2100 Hz"), "{text}");
        assert!(text.contains(r#""band":[1500.0,2100.0]"#), "{text}");
        let y = WavFile::open(&o)
            .unwrap()
            .read(ChannelSelection::LEFT)
            .unwrap();
        assert_eq!(y.len(), 8000);
        let t = sa_dsp::measure::tone(&y, 8000.0, 2900.0, 3100.0).unwrap();
        assert!(t.amp < 1e-4, "{}", t.amp);
        assert_eq!(std::fs::read(&wav).unwrap(), before, "source changed");

        let text = run(&["op", "resample", ws, "--sr", "8061.58", "-o", os]).unwrap();
        assert!(text.contains("at 8061.58 Hz"), "{text}");
        assert!(text.contains("header stores 8062 Hz"), "{text}");
        let raw = dir.join("c.raw");
        let rs = raw.to_str().unwrap();
        let text = run(&[
            "op", "copy", ws, "--t", "0.25:0.5", "--format", "raw-i16", "-o", rs,
        ])
        .unwrap();
        assert!(text.contains("Wrote 2000 real samples"), "{text}");
        assert_eq!(std::fs::metadata(&raw).unwrap().len(), 4000);
        assert_eq!(sa_io::read_sidecar(&raw).unwrap().sample_rate, 8000.0);
        let e = run(&["op", "limiter", ws, "-o", ws])
            .unwrap_err()
            .to_string();
        assert!(e.contains("refusing to overwrite"), "{e}");
        assert_eq!(std::fs::read(&wav).unwrap(), before, "source changed");
        let text = run(&["op", "shift", ws, "--hz", "-100.5", "-o", os]).unwrap();
        assert!(text.contains("Shift -100.5 Hz"), "{text}");
        let text = run(&["op", "limiter", ws, "--param", "threshold=0.1", "-o", os]).unwrap();
        assert!(text.contains("Limiter 0.1"), "{text}");
        // Errors: missing selection, unknown op / parameter, I/Q op on a real signal.
        let e = run(&["op", "filter", ws, "-o", os])
            .unwrap_err()
            .to_string();
        assert!(e.contains("H markers"), "{e}");
        assert!(run(&["op", "bogus", ws, "-o", os]).is_err());
        assert!(run(&["op", "shift", ws, "--param", "x=1", "-o", os]).is_err());
        assert!(run(&["op", "iq_to_real", ws, "-o", os]).is_err());
        // I/Q → Real on a stereo file loaded as I/Q: twice the SR, same amount of data.
        let iq = dir.join("iq.wav");
        let is = iq.to_str().unwrap();
        run(&[
            "gen",
            "tone",
            "--complex",
            "--sr",
            "1000",
            "--freq",
            "100",
            "--format",
            "f32",
            "-o",
            is,
        ])
        .unwrap();
        let text = run(&["op", "iq_to_real", is, "--iq", "-o", os]).unwrap();
        assert!(
            text.contains("Wrote 2000 real samples at 2000 Hz"),
            "{text}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn gen_shaped_and_cpm_kinds() {
        let dir = std::env::temp_dir().join(format!("sa-cli-gen2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.wav");
        let ps = p.to_str().unwrap();
        for args in [
            &["qpsk", "--pulse", "rrc", "--alpha", "0.25"][..],
            &["qam16"],
            &["psk8", "--pulse", "gauss"],
            &["msk"],
            &["gmsk", "--bt", "0.25"],
            &["fsk", "--levels", "8", "--shift", "100"],
        ] {
            let mut v = vec!["gen"];
            v.extend_from_slice(args);
            v.extend_from_slice(&["--baud", "250", "--dur", "0.25", "-o", ps]);
            let text = run(&v).unwrap();
            assert!(text.contains("Wrote 2000 samples"), "{args:?}: {text}");
        }
        assert!(run(&["gen", "msk", "--baud", "0", "-o", ps]).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bin_pooling() {
        let (d, b) = pool_bins(&[1.0, 5.0, 2.0, 0.0, 3.0, 4.0], 3, 2);
        assert_eq!((d, b), (vec![5.0, 2.0, 3.0, 4.0], 2));
    }
}
