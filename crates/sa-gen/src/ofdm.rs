//! OFDM test signals (GEN-1, OFDM part) and a pseudo-OFDM (MT-63-like, no cyclic prefix)
//! generator for the OFDM module (M6).
//!
//! # OFDM with a cyclic prefix
//! The modem works at the formation rate `Fd`: every OFDM symbol is `LS = LU + LG` samples,
//! the IFFT of size `LU` (subcarrier spacing `Shift = Fd/LU`) preceded by its last `LG`
//! samples (the cyclic prefix, CP). The symbol rate is `Br = Fd/LS`, `K = LG/LU`.
//!
//! [`ofdm`] evaluates that signal **in continuous time** at any output rate `sr`: sample `n`
//! sits at `u = n·Fd/sr` formation samples, in symbol `k = ⌊u/LS⌋` at position
//! `m = u − k·LS − LG ∈ [−LG, LU)` of the useful part, and its value is
//! `Σ_c X[k][c]·e^{j2π·b_c·m/LU}` (`b_c` the FFT bin of channel `c`). The CP is therefore an
//! exact copy for `m < 0`. At `sr = Fd` this is exactly the IFFT modem's output; at other
//! rates it is the ideal (rectangular-symbol) analog signal sampled at `sr`, which is the
//! situation of a real record whose SR differs from Fd (the transitions between symbols are
//! not band-limited, so a small part of their energy aliases — like a modem without output
//! filtering). A frequency offset is applied on top as `e^{j2π·offset·n/sr}` (absolute time,
//! like a receiver LO error). Real output is the real part.
//!
//! Per-channel modulation ([`OfdmModulation`]): BPSK, QPSK, 8-PSK, 16-QAM (absolute) or
//! DBPSK, DQPSK, π/4-DQPSK (differential per channel, the phase of every channel starting
//! at 0). Pilots are channels carrying the constant value `pilot_boost·(1 + 0j)` in every
//! symbol; `sync_every = N` makes every N-th symbol (k ≡ 0 mod N) a known pattern on all
//! data channels (a fixed random QPSK point per channel) — a service symbol for the
//! Each / Start+ display (O-32).
//!
//! The presets reproduce the reference signals of REQUIREMENTS §14 synthetically:
//! [`OfdmParams::windrm`], [`OfdmParams::mil39`], [`OfdmParams::cis12`], [`OfdmParams::drm`],
//! [`OfdmParams::test2`].
//!
//! # Pseudo-OFDM
//! [`pseudo_ofdm`]: `N` tones with spacing `dF`, each DBPSK keyed at `Br` with a half-sine
//! envelope per symbol (all tones keyed synchronously, no cyclic prefix), like MT-63.

use std::f64::consts::{PI, TAU};

use num_complex::Complex64;
use sa_core::{Complex32, Samples};

use crate::progress::{Cancelled, Ticker, uncancelled};
use crate::{Constellation, Rng};

/// Modulation of the data channels of [`ofdm`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfdmModulation {
    /// BPSK (absolute).
    Bpsk,
    /// QPSK (absolute), points at π/4 + k·π/2.
    Qpsk,
    /// 8-PSK (absolute).
    Psk8,
    /// Square 16-QAM, unit mean power.
    Qam16,
    /// Differential BPSK: phase steps {0, π}.
    Dbpsk,
    /// Differential QPSK: phase steps {0, π/2, π, 3π/2}.
    Dqpsk,
    /// π/4-DQPSK: phase steps {±π/4, ±3π/4}.
    Pi4Dqpsk,
}

impl OfdmModulation {
    /// Parse a name (`bpsk`, `qpsk`, `psk8`, `qam16`, `dbpsk`, `dqpsk`, `pi4dqpsk`).
    pub fn parse(s: &str) -> Option<OfdmModulation> {
        Some(
            match s
                .trim()
                .to_ascii_lowercase()
                .replace(['-', '_', '/'], "")
                .as_str()
            {
                "bpsk" => OfdmModulation::Bpsk,
                "qpsk" => OfdmModulation::Qpsk,
                "psk8" | "8psk" => OfdmModulation::Psk8,
                "qam16" | "16qam" => OfdmModulation::Qam16,
                "dbpsk" | "dpsk" => OfdmModulation::Dbpsk,
                "dqpsk" => OfdmModulation::Dqpsk,
                "pi4dqpsk" | "π4dqpsk" => OfdmModulation::Pi4Dqpsk,
                _ => return None,
            },
        )
    }

    /// All modulations (UI order).
    pub const ALL: [OfdmModulation; 7] = [
        OfdmModulation::Bpsk,
        OfdmModulation::Qpsk,
        OfdmModulation::Psk8,
        OfdmModulation::Qam16,
        OfdmModulation::Dbpsk,
        OfdmModulation::Dqpsk,
        OfdmModulation::Pi4Dqpsk,
    ];

    /// CLI name (accepted by [`OfdmModulation::parse`]).
    pub fn name(self) -> &'static str {
        match self {
            OfdmModulation::Bpsk => "bpsk",
            OfdmModulation::Qpsk => "qpsk",
            OfdmModulation::Psk8 => "psk8",
            OfdmModulation::Qam16 => "qam16",
            OfdmModulation::Dbpsk => "dbpsk",
            OfdmModulation::Dqpsk => "dqpsk",
            OfdmModulation::Pi4Dqpsk => "pi4dqpsk",
        }
    }

    /// UI label.
    pub fn label(self) -> &'static str {
        match self {
            OfdmModulation::Bpsk => "BPSK",
            OfdmModulation::Qpsk => "QPSK",
            OfdmModulation::Psk8 => "8-PSK",
            OfdmModulation::Qam16 => "QAM-16",
            OfdmModulation::Dbpsk => "DBPSK",
            OfdmModulation::Dqpsk => "DQPSK",
            OfdmModulation::Pi4Dqpsk => "π/4-DQPSK",
        }
    }

    /// Differential modulation.
    pub fn is_differential(self) -> bool {
        matches!(
            self,
            OfdmModulation::Dbpsk | OfdmModulation::Dqpsk | OfdmModulation::Pi4Dqpsk
        )
    }
}

/// Parameters of [`ofdm`]. See the module docs for the signal model.
#[derive(Debug, Clone, PartialEq)]
pub struct OfdmParams {
    /// Formation rate Fd (Hz): the modem's sample rate.
    pub fd: f64,
    /// Useful symbol length LU (IFFT size), samples at Fd.
    pub lu: usize,
    /// Guard interval (cyclic prefix) LG, samples at Fd.
    pub lg: usize,
    /// Number of channels.
    pub channels: usize,
    /// FFT bin of channel 0 (frequency `first_bin·Shift`; negative bins for complex output).
    pub first_bin: i64,
    /// Data modulation.
    pub modulation: OfdmModulation,
    /// Channels (0-based) carrying a constant pilot.
    pub pilots: Vec<usize>,
    /// Amplitude of the pilots relative to the data channels.
    pub pilot_boost: f64,
    /// Every N-th symbol is a known service symbol on the data channels (0 = none).
    pub sync_every: usize,
    /// Frequency offset of the whole signal, Hz.
    pub offset_hz: f64,
    /// Output sample rate, Hz (may differ from `fd`, fractional).
    pub sample_rate: f64,
    /// Number of OFDM symbols.
    pub symbols: usize,
    /// RMS of the output.
    pub amp: f64,
    /// Complex (I/Q) output instead of real.
    pub complex: bool,
    /// Seed of the data.
    pub seed: u64,
}

impl OfdmParams {
    /// Subcarrier spacing `Shift = Fd/LU`, Hz.
    pub fn shift(&self) -> f64 {
        self.fd / self.lu as f64
    }

    /// Symbol length `LS = LU + LG`, samples at Fd.
    pub fn ls(&self) -> usize {
        self.lu + self.lg
    }

    /// OFDM symbol rate `Br = Fd/LS`, Bd.
    pub fn br(&self) -> f64 {
        self.fd / self.ls() as f64
    }

    /// `K = LG/LU`.
    pub fn k(&self) -> f64 {
        self.lg as f64 / self.lu as f64
    }

    /// Nominal frequency of channel `c` (without the offset), Hz.
    pub fn channel_freq(&self, c: usize) -> f64 {
        (self.first_bin + c as i64) as f64 * self.shift()
    }

    /// Output length in samples at `sample_rate`.
    pub fn len(&self) -> usize {
        (self.symbols as f64 * self.ls() as f64 * self.sample_rate / self.fd).floor() as usize
    }

    /// No output samples.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Number of symbols for `secs` seconds.
    pub fn with_duration(mut self, secs: f64) -> Self {
        self.symbols = (secs * self.br()).floor().max(1.0) as usize;
        self
    }

    fn base(fd: f64, lu: usize, lg: usize, channels: usize, first_bin: i64) -> OfdmParams {
        OfdmParams {
            fd,
            lu,
            lg,
            channels,
            first_bin,
            modulation: OfdmModulation::Qpsk,
            pilots: Vec::new(),
            pilot_boost: 1.0,
            sync_every: 0,
            offset_hz: 0.0,
            sample_rate: fd,
            symbols: 400,
            amp: 0.25,
            complex: false,
            seed: 1,
        }
    }

    /// WinDRM-like: Br 37.495728 Bd, LU 172 / LG 43 (K = 1/4) at Fd = 215·Br ≈ 8061.58 Hz,
    /// Shift ≈ 46.87 Hz, 51 QPSK channels (328…2672 Hz) with 3 boosted pilots; output at
    /// `sr` (a record at 8000 Hz is the usual case).
    pub fn windrm(sr: f64) -> OfdmParams {
        let mut p = OfdmParams::base(37.495728 * 215.0, 172, 43, 51, 7);
        p.pilots = vec![8, 25, 42];
        p.pilot_boost = 2f64.sqrt();
        p.sample_rate = sr;
        p
    }

    /// MIL-188-110B-39-like: Br 43.298284 Bd, LS 162, K = 17/64 (LU 128, LG 34),
    /// Fd = 162·Br ≈ 7014.32 Hz, Shift ≈ 54.80 Hz, 39 DQPSK tones (548…2630 Hz).
    pub fn mil39(sr: f64) -> OfdmParams {
        let mut p = OfdmParams::base(43.298284 * 162.0, 128, 34, 39, 10);
        p.modulation = OfdmModulation::Dqpsk;
        p.sample_rate = sr;
        p
    }

    /// CIS-12-like: Fd 7200 Hz, LU 36 / LG 24 (K = 2/3), Shift 200 Hz, Br 120 Bd,
    /// 12 DQPSK channels (800…3000 Hz).
    pub fn cis12(sr: f64) -> OfdmParams {
        let mut p = OfdmParams::base(7200.0, 36, 24, 12, 4);
        p.modulation = OfdmModulation::Dqpsk;
        p.sample_rate = sr;
        p
    }

    /// DRM-like (robustness mode A): Fd 12000 Hz, LU 288 / LG 32 (K = 1/9), Shift 41.67 Hz,
    /// Br 37.5 Bd, 101 16-QAM channels (917…5083 Hz) with 3 boosted continuous pilots and a
    /// service symbol every 15 symbols.
    pub fn drm(sr: f64) -> OfdmParams {
        let mut p = OfdmParams::base(12000.0, 288, 32, 101, 22);
        p.modulation = OfdmModulation::Qam16;
        p.pilots = vec![17, 50, 83];
        p.pilot_boost = 2f64.sqrt();
        p.sync_every = 15;
        p.sample_rate = sr;
        p
    }

    /// test2.wav-like (OCG): 30 π/4-DQPSK channels, Shift 80 Hz, Br 66.67 Bd, LU 80 / LG 16 at
    /// SR = Fd = 6400 Hz (channels 400…2720 Hz).
    pub fn test2() -> OfdmParams {
        let mut p = OfdmParams::base(6400.0, 80, 16, 30, 5);
        p.modulation = OfdmModulation::Pi4Dqpsk;
        p
    }
}

/// Fixed QPSK pattern of the service symbols (one point per channel).
fn sync_pattern(channels: usize) -> Vec<Complex64> {
    let mut rng = Rng::new(0x0051_C0FD);
    (0..channels)
        .map(|_| {
            let (re, im) = Constellation::Qpsk.point((rng.next_u64() % 4) as u32);
            Complex64::new(re, im)
        })
        .collect()
}

/// Transmitted values `X[k][c]` of every symbol and channel (pilots and service symbols
/// included), unscaled: data have unit mean power, pilots `pilot_boost`.
pub fn ofdm_data(p: &OfdmParams) -> Vec<Vec<Complex64>> {
    let mut rng = Rng::new(p.seed);
    let sync = sync_pattern(p.channels);
    let qam_scale = 1.0 / (10f64.sqrt() / (3.0 * 2f64.sqrt())); // 16-QAM → unit power
    let mut state = vec![Complex64::new(1.0, 0.0); p.channels];
    (0..p.symbols)
        .map(|k| {
            let is_sync = p.sync_every > 0 && k % p.sync_every == 0;
            (0..p.channels)
                .map(|c| {
                    if p.pilots.contains(&c) {
                        return Complex64::new(p.pilot_boost, 0.0);
                    }
                    if is_sync {
                        state[c] = sync[c];
                        return sync[c];
                    }
                    let r = rng.next_u64();
                    let pt = |cst: Constellation, s: u64| {
                        let (re, im) = cst.point(s as u32);
                        Complex64::new(re, im)
                    };
                    match p.modulation {
                        OfdmModulation::Bpsk => pt(Constellation::Bpsk, r % 2),
                        OfdmModulation::Qpsk => pt(Constellation::Qpsk, r % 4),
                        OfdmModulation::Psk8 => pt(Constellation::Psk8, r % 8),
                        OfdmModulation::Qam16 => pt(Constellation::Qam16, r % 16) * qam_scale,
                        OfdmModulation::Dbpsk
                        | OfdmModulation::Dqpsk
                        | OfdmModulation::Pi4Dqpsk => {
                            let step = match p.modulation {
                                OfdmModulation::Dbpsk => PI * (r % 2) as f64,
                                OfdmModulation::Dqpsk => PI / 2.0 * (r % 4) as f64,
                                _ => (2.0 * (r % 4) as f64 + 1.0) * PI / 4.0,
                            };
                            let v = state[c] * Complex64::from_polar(1.0, step);
                            state[c] = v / v.norm();
                            state[c]
                        }
                    }
                })
                .collect()
        })
        .collect()
}

/// Generate the OFDM signal of `p` (see the module docs).
///
/// # Panics
/// If `lu`, `fd` or `sample_rate` is zero / not finite.
pub fn ofdm(p: &OfdmParams) -> Samples {
    uncancelled(ofdm_impl(p, &Ticker::none()))
}

pub(crate) fn ofdm_impl(p: &OfdmParams, t: &Ticker<'_>) -> Result<Samples, Cancelled> {
    assert!(
        p.lu > 0 && p.fd.is_finite() && p.fd > 0.0,
        "bad OFDM parameters"
    );
    assert!(
        p.sample_rate.is_finite() && p.sample_rate > 0.0,
        "bad sample rate"
    );
    let data = ofdm_data(p);
    let n = p.len();
    let ls = p.ls() as f64;
    let lu = p.lu as f64;
    let lg = p.lg as f64;
    let exact = (p.fd - p.sample_rate).abs() <= 1e-12 * p.fd;
    let ratio = p.fd / p.sample_rate;
    let u = |i: usize| -> f64 { if exact { i as f64 } else { i as f64 * ratio } };
    let sym = |i: usize| -> usize { (u(i) / ls).floor() as usize };
    // Scale to the requested RMS.
    let pw: f64 = (0..p.channels)
        .map(|c| {
            if p.pilots.contains(&c) {
                p.pilot_boost * p.pilot_boost
            } else {
                1.0
            }
        })
        .sum::<f64>()
        .max(1e-30);
    let scale = p.amp
        / if p.complex {
            pw.sqrt()
        } else {
            (pw / 2.0).sqrt()
        };
    let mut out = vec![Complex64::new(0.0, 0.0); n];
    let mut i0 = 0usize;
    for (k, xs) in data.iter().enumerate() {
        if i0 >= n {
            break;
        }
        t.report(i0)?;
        let mut i1 = ((k + 1) as f64 * ls / ratio).ceil() as usize;
        while i1 > i0 && sym(i1 - 1) > k {
            i1 -= 1;
        }
        while i1 < n && sym(i1) <= k {
            i1 += 1;
        }
        let i1 = i1.min(n);
        if i1 <= i0 {
            continue;
        }
        let m0 = u(i0) - k as f64 * ls - lg;
        for (c, x) in xs.iter().enumerate() {
            let b = (p.first_bin + c as i64) as f64;
            let w = TAU * b / lu;
            let mut ph = Complex64::from_polar(1.0, w * m0) * x * scale;
            let step = Complex64::from_polar(1.0, w * ratio);
            for (j, o) in out[i0..i1].iter_mut().enumerate() {
                if j % 256 == 0 && j > 0 {
                    // Re-anchor the recursion (keeps f64 rounding negligible).
                    let m = u(i0 + j) - k as f64 * ls - lg;
                    ph = Complex64::from_polar(1.0, w * m) * x * scale;
                }
                *o += ph;
                ph *= step;
            }
        }
        i0 = i1;
    }
    if p.offset_hz != 0.0 {
        for (i, o) in out.iter_mut().enumerate() {
            *o *=
                Complex64::from_polar(1.0, TAU * (i as f64 * p.offset_hz / p.sample_rate).fract());
        }
    }
    Ok(if p.complex {
        out.iter()
            .map(|v| Complex32::new(v.re as f32, v.im as f32))
            .collect::<Vec<_>>()
            .into()
    } else {
        out.iter().map(|v| v.re as f32).collect::<Vec<f32>>().into()
    })
}

/// Parameters of [`pseudo_ofdm`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PseudoOfdmParams {
    /// Sample rate, Hz.
    pub sample_rate: f64,
    /// Number of tones N.
    pub tones: usize,
    /// Tone spacing dF, Hz.
    pub spacing: f64,
    /// Frequency of the lowest tone, Hz.
    pub first_freq: f64,
    /// Symbol rate Br, Bd.
    pub baud: f64,
    /// Length in samples.
    pub len: usize,
    /// RMS of the output.
    pub amp: f64,
    /// Complex output.
    pub complex: bool,
    /// Data seed.
    pub seed: u64,
}

impl PseudoOfdmParams {
    /// MT-63-1000-like: 64 tones spaced 15.625 Hz from 500 Hz, 10 Bd, at 8000 Hz.
    pub fn mt63_like(secs: f64) -> PseudoOfdmParams {
        PseudoOfdmParams {
            sample_rate: 8000.0,
            tones: 64,
            spacing: 15.625,
            first_freq: 500.0,
            baud: 10.0,
            len: (secs * 8000.0) as usize,
            amp: 0.25,
            complex: false,
            seed: 7,
        }
    }
}

/// Pseudo-OFDM without a cyclic prefix (see the module docs).
pub fn pseudo_ofdm(p: &PseudoOfdmParams) -> Samples {
    uncancelled(pseudo_ofdm_impl(p, &Ticker::none()))
}

pub(crate) fn pseudo_ofdm_impl(p: &PseudoOfdmParams, t: &Ticker<'_>) -> Result<Samples, Cancelled> {
    let nsym = (p.len as f64 * p.baud / p.sample_rate).ceil() as usize + 1;
    let mut rng = Rng::new(p.seed);
    let mut bits = vec![vec![1.0f64; p.tones]; nsym];
    for k in 1..nsym {
        let (done, rest) = bits.split_at_mut(k);
        for (b, &prev) in rest[0].iter_mut().zip(&done[k - 1]) {
            let flip = rng.next_u64() % 2 == 1;
            *b = if flip { -prev } else { prev };
        }
    }
    // Half-sine envelope: mean power 1/2 per tone (complex), 1/4 (real).
    let pw = p.tones as f64 * if p.complex { 0.5 } else { 0.25 };
    let scale = p.amp / pw.sqrt();
    let out: Vec<Complex64> = (0..p.len)
        .map(|i| {
            t.tick(i)?;
            let tb = i as f64 * p.baud / p.sample_rate;
            let k = tb.floor() as usize;
            let env = (PI * tb.fract()).sin();
            let mut s = Complex64::new(0.0, 0.0);
            for (c, &b) in bits[k].iter().enumerate() {
                let f = p.first_freq + c as f64 * p.spacing;
                s += Complex64::from_polar(b, TAU * (i as f64 * f / p.sample_rate).fract());
            }
            Ok(s * env * scale)
        })
        .collect::<Result<_, Cancelled>>()?;
    Ok(if p.complex {
        out.iter()
            .map(|v| Complex32::new(v.re as f32, v.im as f32))
            .collect::<Vec<_>>()
            .into()
    } else {
        out.iter().map(|v| v.re as f32).collect::<Vec<f32>>().into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn as_c(s: &Samples) -> Vec<Complex64> {
        match s {
            Samples::Complex(v) => v
                .iter()
                .map(|z| Complex64::new(f64::from(z.re), f64::from(z.im)))
                .collect(),
            Samples::Real(v) => v
                .iter()
                .map(|&x| Complex64::new(f64::from(x), 0.0))
                .collect(),
        }
    }

    #[test]
    fn presets_match_the_reference_table() {
        let w = OfdmParams::windrm(8000.0);
        assert!((w.br() - 37.495728).abs() < 1e-9);
        assert_eq!((w.lu, w.lg, w.ls()), (172, 43, 215));
        assert!((w.k() - 0.25).abs() < 1e-12);
        let m = OfdmParams::mil39(8000.0);
        assert!((m.br() - 43.298284).abs() < 1e-9);
        assert_eq!(m.ls(), 162);
        assert_eq!(m.lg * 64, m.lu * 17);
        let c = OfdmParams::cis12(7200.0);
        assert_eq!((c.shift(), c.br(), c.lu, c.lg), (200.0, 120.0, 36, 24));
        let d = OfdmParams::drm(12000.0);
        assert!((d.shift() - 41.6667).abs() < 1e-3 && (d.k() - 1.0 / 9.0).abs() < 1e-12);
        let t = OfdmParams::test2();
        assert_eq!((t.shift(), t.lu, t.lg, t.channels), (80.0, 80, 16, 30));
        assert!((t.br() - 66.6667).abs() < 1e-3);
    }

    /// At sr = Fd the CP is an exact copy of the end of the useful part, and the FFT of the
    /// useful part returns the transmitted values.
    #[test]
    fn cyclic_prefix_and_fft_values_at_fd() {
        let mut p = OfdmParams::test2();
        p.complex = true;
        p.symbols = 6;
        let x = as_c(&ofdm(&p));
        assert_eq!(x.len(), 6 * 96);
        let data = ofdm_data(&p);
        let rms = (x.iter().map(|v| v.norm_sqr()).sum::<f64>() / x.len() as f64).sqrt();
        assert!((rms - p.amp).abs() < 0.05 * p.amp, "rms {rms}");
        for (k, row) in data.iter().enumerate().take(6) {
            let s = k * 96;
            for i in 0..16 {
                assert!((x[s + i] - x[s + i + 80]).norm() < 1e-6);
            }
            // DFT of bin first_bin + 3.
            let b = (p.first_bin + 3) as f64;
            let mut acc = Complex64::new(0.0, 0.0);
            for m in 0..80 {
                acc += x[s + 16 + m] * Complex64::from_polar(1.0, -TAU * b * m as f64 / 80.0);
            }
            let want = row[3];
            let got = acc / acc.norm() * want.norm();
            assert!((got - want).norm() < 1e-6, "symbol {k}: {got} vs {want}");
        }
        // π/4-DQPSK: consecutive symbols differ by an odd multiple of π/4.
        for k in 1..6 {
            let d = (data[k][0] * data[k - 1][0].conj()).arg();
            let q = d / (PI / 4.0);
            assert!((q - q.round()).abs() < 1e-9 && (q.round() as i64).rem_euclid(2) == 1);
        }
    }

    #[test]
    fn pilots_sync_and_offset() {
        let mut p = OfdmParams::drm(12000.0);
        p.symbols = 31;
        let d = ofdm_data(&p);
        for row in &d {
            assert_eq!(row[17], Complex64::new(p.pilot_boost, 0.0));
        }
        assert_eq!(d[0][3], d[15][3]);
        assert_eq!(d[15][40], d[30][40]);
        // Offset: a single-channel complex OFDM moves by exactly offset_hz.
        let mut q = OfdmParams::test2();
        q.channels = 1;
        q.complex = true;
        q.lg = 0;
        q.symbols = 1;
        q.offset_hz = 12.5;
        q.modulation = OfdmModulation::Bpsk;
        let x = as_c(&ofdm(&q));
        let f = (x[41] * x[40].conj()).arg() / TAU * 6400.0;
        assert!((f - (5.0 * 80.0 + 12.5)).abs() < 1e-3, "{f}");
    }

    /// At another sample rate the signal is the same continuous-time waveform: compare with
    /// the Fd version at coinciding instants (sr = Fd/2 hits every second formation sample).
    #[test]
    fn other_rate_samples_the_same_waveform() {
        let mut a = OfdmParams::cis12(7200.0);
        a.symbols = 10;
        a.complex = true;
        let mut b = a.clone();
        b.sample_rate = 3600.0;
        let xa = as_c(&ofdm(&a));
        let xb = as_c(&ofdm(&b));
        assert_eq!(xb.len(), xa.len() / 2);
        for (i, v) in xb.iter().enumerate() {
            assert!((v - xa[2 * i]).norm() < 1e-5, "sample {i}");
        }
        let mut c = a.clone();
        c.sample_rate = 8000.0;
        assert_eq!(
            ofdm(&c).len(),
            (10.0 * 60.0 * 8000.0 / 7200.0f64).floor() as usize
        );
    }

    #[test]
    fn pseudo_ofdm_power_and_envelope() {
        let p = PseudoOfdmParams::mt63_like(2.0);
        let x = pseudo_ofdm(&p);
        assert_eq!(x.len(), 16000);
        let Samples::Real(v) = &x else { panic!() };
        let rms = (v.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 16000.0).sqrt();
        assert!((rms - 0.25).abs() < 0.05, "{rms}");
        // Zero envelope at the symbol boundaries.
        assert!(v[800].abs() < 1e-6 && v[1600].abs() < 1e-6);
        assert!(OfdmModulation::parse("pi/4-dqpsk").is_some());
        assert_eq!(OfdmModulation::parse("QAM-16"), Some(OfdmModulation::Qam16));
    }
}
