//! D-31 GMSK / MSK / GFSK helper: modulation index `h`, shift and Gaussian B·T of a binary
//! CP-FSK signal from its phase-detector output (Hz) and Br.
//!
//! # Method
//! 1. Symbol timing (the FSK-2 demodulator's auto phase, [`super::demod::symbol_timing`]) and
//!    initial hard decisions `a_k = ±1` at the symbol centres against the midpoint of the two
//!    modes of their histogram.
//! 2. A model of the frequency `m(t) = Σ a_k·g((t − t_k)/T − τ)` is built with the frequency
//!    pulse `g` of rectangular FSK or of a Gaussian filter with B·T
//!    (`g = ½[erf((u+½)/(√2σ)) − erf((u−½)/(√2σ))]`, `σ = √ln2/(2π·BT)`), passed through the
//!    same low-pass as the data (when the phase detector applied one), and fitted to the data
//!    by least squares: the amplitude is the peak deviation `A` (linear), `τ` (coarse ±0.5,
//!    then ±0.06 symbol) and B·T (0.12…3, golden-section search on a log scale) are searched;
//!    a constant offset (the centre frequency) is fitted together with the amplitude.
//!    Decisions and fit then alternate (up to 3 times): every `a_k` is flipped when the
//!    flipped model fits its samples better — the hard-decision errors of narrow Gaussian
//!    pulses (ISI) would otherwise bias `h` low.
//! 3. `h = 2·A/Br` (A from the better-fitting model), shift `= h·Br`. The signal is reported
//!    as Gaussian-shaped when the Gaussian model lowers the RMS residual by more than 10 % and
//!    its B·T is below 1 (a larger B·T is just the band limit of a rectangular FSK).
//!
//! Targets: h ±0.03 and B·T ±15 % for GMSK/GFSK B·T 0.2…0.5 at Es/N0 ≥ 20 dB; at lower SNR
//! the label says "low confidence" (fit residual ≥ 30 % of the deviation). Only binary
//! signals: a rectangular-pulse signal with ≥ 3 levels at the symbol centres is an error.

use serde::{Deserialize, Serialize};

use super::demod::{cubic_at, symbol_timing};

/// Result of the shape analysis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FskShape {
    /// Modulation index h = shift / Br.
    pub h: f64,
    /// Shift (distance between the two tones), Hz.
    pub shift_hz: f64,
    /// Peak deviation from the centre, Hz.
    pub deviation_hz: f64,
    /// Centre frequency, Hz.
    pub centre_hz: f64,
    /// Gaussian B·T, if the Gaussian model fits better.
    pub bt: Option<f64>,
    /// Best B·T of the Gaussian model (also when rectangular is preferred).
    pub bt_fit: f64,
    /// RMS residual of the rectangular model, Hz.
    pub rect_rms_hz: f64,
    /// RMS residual of the best Gaussian model, Hz.
    pub gauss_rms_hz: f64,
    /// Symbols used.
    pub symbols: usize,
    /// Confidence 0…1 from the fit residual relative to the deviation (< 0.4: the label says
    /// "low confidence").
    pub confidence: f64,
    /// Classification, e.g. `"MSK (h = 0.5)"`, `"GFSK h ≈ 0.65, BT ≈ 0.5"`.
    pub label: String,
}

/// Abramowitz–Stegun 7.1.26 (|error| < 1.5e-7).
fn erf(x: f64) -> f64 {
    let s = x.signum();
    let x = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * x);
    let y = 1.0
        - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736) * t
            + 0.254_829_592)
            * t
            * (-x * x).exp();
    s * y
}

/// Frequency pulse (unit plateau): `bt = None` → rectangle of one symbol.
pub fn freq_pulse(u: f64, bt: Option<f64>) -> f64 {
    match bt {
        None => {
            if (-0.5..0.5).contains(&u) {
                1.0
            } else {
                0.0
            }
        }
        Some(bt) => {
            let sigma = 2f64.ln().sqrt() / (std::f64::consts::TAU * bt.max(1e-3));
            let c = 2f64.sqrt() * sigma;
            0.5 * (erf((u + 0.5) / c) - erf((u - 0.5) / c))
        }
    }
}

/// Largest number of symbols used by the fit.
pub const MAX_FIT_SYMBOLS: usize = 1000;

/// Pulse lookup table: `g(u)` for `u ∈ [−half, half]` at 256 points per symbol.
struct PulseTable {
    half: f64,
    v: Vec<f64>,
}

const TABLE_PPS: f64 = 256.0;

impl PulseTable {
    fn new(bt: Option<f64>) -> PulseTable {
        let half = match bt {
            None => 0.5,
            Some(bt) => {
                (0.5 + 7.0 * 2f64.ln().sqrt() / (std::f64::consts::TAU * bt.max(1e-3))).ceil()
            }
        };
        let n = (2.0 * half * TABLE_PPS) as usize + 2;
        let v = (0..n)
            .map(|i| freq_pulse(i as f64 / TABLE_PPS - half, bt))
            .collect();
        PulseTable { half, v }
    }

    fn at(&self, u: f64) -> f64 {
        let x = (u + self.half) * TABLE_PPS;
        if x < 0.0 || x >= (self.v.len() - 1) as f64 {
            return 0.0;
        }
        let i = x as usize;
        let f = x - i as f64;
        self.v[i] * (1.0 - f) + self.v[i + 1] * f
    }
}

/// Model fit `(τ, amplitude, offset, RMS)`.
type Fit = (f64, f64, f64, f64);

struct Problem<'a> {
    y: &'a [f64],
    inst: &'a [f64],
    a0: f64,
    sps: f64,
    sr: f64,
    lpf: Option<(f64, u32)>,
    i0: usize,
    i1: usize,
}

impl Problem<'_> {
    /// Model `m(t) = Σ a_k·g((t − t_k)/T − τ)` (through the LPF).
    fn model(&self, tab: &PulseTable, amps: &[f64], tau: f64) -> Vec<f64> {
        let mut m = vec![0.0f64; self.y.len()];
        for (&tn, &ak) in self.inst.iter().zip(amps) {
            if ak == 0.0 {
                continue;
            }
            let c = tn + tau * self.sps - self.a0;
            let j0 = (c - tab.half * self.sps).floor().max(0.0) as usize;
            let j1 = ((c + tab.half * self.sps).ceil().max(0.0) as usize).min(m.len());
            for (j, mv) in m.iter_mut().enumerate().take(j1).skip(j0) {
                *mv += ak * tab.at((j as f64 - c) / self.sps);
            }
        }
        if let Some((fc, cycles)) = self.lpf {
            let s: Vec<f32> = m.iter().map(|&v| v as f32).collect();
            if let Ok(f) = sa_dsp::discriminator::gaussian_lowpass(
                &s,
                self.sr,
                fc,
                cycles,
                &sa_dsp::no_progress,
            ) {
                m = f.iter().map(|&v| f64::from(v)).collect();
            }
        }
        m
    }

    /// LS for `y ≈ off + A·m` over the interior: `(A, off, RMS)`.
    fn ls(&self, m: &[f64]) -> (f64, f64, f64) {
        let (mut sy, mut sm, mut smm, mut sym) = (0.0, 0.0, 0.0, 0.0);
        let cnt = (self.i1 - self.i0) as f64;
        for (&y, &mj) in self.y.iter().zip(m).take(self.i1).skip(self.i0) {
            sy += y;
            sm += mj;
            smm += mj * mj;
            sym += y * mj;
        }
        let den = cnt * smm - sm * sm;
        let amp = if den > 0.0 {
            (cnt * sym - sm * sy) / den
        } else {
            0.0
        };
        let off = (sy - amp * sm) / cnt;
        let mut r = 0.0;
        for (&y, &mj) in self.y.iter().zip(m).take(self.i1).skip(self.i0) {
            r += (y - off - amp * mj).powi(2);
        }
        (amp, off, (r / cnt).sqrt())
    }

    fn eval(&self, tab: &PulseTable, amps: &[f64], tau: f64) -> Fit {
        let m = self.model(tab, amps, tau);
        let (a, o, r) = self.ls(&m);
        (tau, a, o, r)
    }

    /// Best τ on a grid `±span` (step `step`), then parabolic refinement.
    fn best_tau(&self, tab: &PulseTable, amps: &[f64], centre: f64, span: f64, step: f64) -> Fit {
        let n = (span / step).round() as i64;
        let mut best = (0.0, 0.0, 0.0, f64::INFINITY);
        for i in -n..=n {
            let f = self.eval(tab, amps, centre + step * i as f64);
            if f.3 < best.3 {
                best = f;
            }
        }
        let t0 = best.0;
        let h = step / 2.0;
        let rm = self.eval(tab, amps, t0 - h).3;
        let rp = self.eval(tab, amps, t0 + h).3;
        let den = rm - 2.0 * best.3 + rp;
        if den > 0.0 {
            let dt = (h * 0.5 * (rm - rp) / den).clamp(-h, h);
            let f = self.eval(tab, amps, t0 + dt);
            if f.3 < best.3 {
                best = f;
            }
        }
        best
    }

    /// Re-decide every symbol given the fitted model (one coordinate-descent pass): flip
    /// `a_k` when the flipped model fits the samples around `t_k` better. Removes the
    /// hard-decision errors that inter-symbol interference of narrow Gaussian pulses causes.
    fn redecide(&self, tab: &PulseTable, amps: &mut [f64], fit: Fit) -> usize {
        let (tau, amp, off, _) = fit;
        if amp == 0.0 {
            return 0;
        }
        let mut m = self.model(tab, amps, tau);
        // Without an LPF the pulse is exact; with one the flip test uses the unfiltered
        // pulse as an approximation (the LPF is wide: ≥ Br).
        let mut flips = 0;
        for (k, a) in amps.iter_mut().enumerate() {
            let ak = *a;
            if ak == 0.0 {
                continue;
            }
            let c = self.inst[k] + tau * self.sps - self.a0;
            let j0 = (c - tab.half * self.sps).floor().max(self.i0 as f64) as usize;
            let j1 = ((c + tab.half * self.sps).ceil().max(0.0) as usize).min(self.i1);
            if j1 <= j0 {
                continue;
            }
            let mut delta = 0.0;
            for (j, (&y, &mj)) in self.y.iter().zip(&m).enumerate().take(j1).skip(j0) {
                let g = tab.at((j as f64 - c) / self.sps);
                let cur = y - off - amp * mj;
                let new = cur + amp * 2.0 * ak * g;
                delta += new * new - cur * cur;
            }
            if delta < 0.0 {
                *a = -ak;
                flips += 1;
                for (j, mj) in m.iter_mut().enumerate().take(j1).skip(j0) {
                    *mj -= 2.0 * ak * tab.at((j as f64 - c) / self.sps);
                }
            }
        }
        flips
    }
}

/// Decision line between the two strongest modes of the values `v` (their midpoint), or the
/// median.
fn two_mode_threshold(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let med = s.get(s.len() / 2).copied().unwrap_or(0.0);
    let (lo, hi) = (s[s.len() / 100], s[s.len() - 1 - s.len() / 100]);
    if hi.partial_cmp(&lo) != Some(std::cmp::Ordering::Greater) {
        return med;
    }
    let m = 0.15 * (hi - lo);
    let (lo, hi) = (lo - m, hi + m);
    let mut h = super::histogram::Histogram::new(lo, hi, 64);
    for &x in v {
        h.add(x, 1.0);
    }
    let mut pk = super::histogram::find_peaks(&h, (lo, hi), 1.5, 0.1);
    pk.sort_by(|a, b| b.mass.total_cmp(&a.mass));
    if pk.len() >= 2 {
        0.5 * (pk[0].pos + pk[1].pos)
    } else {
        med
    }
}

/// Number of clear modes (prominence ≥ 20 % of the highest) of the values `v`.
fn modes(v: &[f64]) -> usize {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    if s.len() < 20 {
        return 0;
    }
    let (lo, hi) = (s[s.len() / 200], s[s.len() - 1 - s.len() / 200]);
    if hi.partial_cmp(&lo) != Some(std::cmp::Ordering::Greater) {
        return 1;
    }
    // Margins, so that the extreme modes are interior local maxima.
    let m = 0.15 * (hi - lo);
    let (lo, hi) = (lo - m, hi + m);
    let mut h = super::histogram::Histogram::new(lo, hi, 64);
    for &x in v {
        h.add(x, 1.0);
    }
    super::histogram::find_peaks(&h, (lo, hi), 1.5, 0.2).len()
}

/// Estimate h and B·T of the binary FSK whose phase-detector output (Hz) is `x[range]`.
/// `lpf`: the Gaussian low-pass `(cut-off Hz, passes)` the phase detector applied, if any
/// ([`super::recorded_lpf`]).
pub fn fsk_shape(
    x: &[f32],
    range: (usize, usize),
    sr: f64,
    br: f64,
    lpf: Option<(f64, u32)>,
) -> Result<FskShape, String> {
    if !(br > 0.0 && br * 2.0 < sr) {
        return Err("enter a valid Br first".into());
    }
    let sps = sr / br;
    let (a, b) = range;
    let max_len = ((MAX_FIT_SYMBOLS as f64 + 8.0) * sps) as usize;
    let b = b.min(a + max_len).min(x.len());
    if b <= a || ((b - a) as f64) < 40.0 * sps {
        return Err("the fragment is too short (at least 40 symbols are needed)".into());
    }
    let frag = &x[a..b];
    let centre = frag.iter().map(|&v| f64::from(v)).sum::<f64>() / frag.len() as f64;
    if !centre.is_finite() {
        return Err("the signal has no finite values".into());
    }
    let t = symbol_timing(x, (a, b), sr, br);
    // Decision instants (centres), extended by two symbols beyond the fragment.
    let inst = super::demod::decision_instants(
        &t,
        br,
        sr,
        0.0,
        (
            a.saturating_sub((2.0 * sps) as usize),
            b + (2.0 * sps) as usize,
        ),
    );
    let inside = |n: f64| n >= a as f64 && n < b as f64;
    let vals: Vec<f64> = inst
        .iter()
        .filter(|&&n| inside(n))
        .map(|&n| f64::from(cubic_at(x, n)))
        .collect();
    if vals.len() < 20 {
        return Err("too few symbols".into());
    }
    // Initial hard decisions at the midpoint of the two histogram modes (not the mean: an
    // unbalanced stream or ISI shifts the mean).
    let thr = two_mode_threshold(&vals);
    let mut amps: Vec<f64> = inst
        .iter()
        .map(|&n| {
            if inside(n) {
                if f64::from(cubic_at(x, n)) > thr {
                    1.0
                } else {
                    -1.0
                }
            } else {
                0.0
            }
        })
        .collect();
    let y: Vec<f64> = frag.iter().map(|&v| f64::from(v) - centre).collect();
    // Interior samples (3 symbols in from both ends).
    let pr = Problem {
        y: &y,
        inst: &inst,
        a0: a as f64,
        sps,
        sr,
        lpf,
        i0: (3.0 * sps) as usize,
        i1: y.len() - (3.0 * sps) as usize,
    };
    // Coarse timing τ (±0.5 symbol) with a mid B·T, then iterate decisions ↔ fit.
    let mid = PulseTable::new(Some(0.5));
    let mut tau = pr.best_tau(&mid, &amps, 0.0, 0.5, 0.05).0;
    let mut flips_total = 0usize;
    let fit_bt = |amps: &mut Vec<f64>, tau0: f64| -> (f64, Fit) {
        let tab_at = |lbt: f64| PulseTable::new(Some(lbt.exp()));
        let fit_of = |lbt: f64, amps: &[f64]| pr.best_tau(&tab_at(lbt), amps, tau0, 0.06, 0.02);
        let (mut lo, mut hi) = (0.12f64.ln(), 3.0f64.ln());
        let g = 0.618_033_988_749_895;
        let mut c = hi - g * (hi - lo);
        let mut d = lo + g * (hi - lo);
        let (mut fc, mut fd) = (fit_of(c, amps), fit_of(d, amps));
        for _ in 0..16 {
            if fc.3 < fd.3 {
                hi = d;
                d = c;
                fd = fc;
                c = hi - g * (hi - lo);
                fc = fit_of(c, amps);
            } else {
                lo = c;
                c = d;
                fc = fd;
                d = lo + g * (hi - lo);
                fd = fit_of(d, amps);
            }
        }
        if fc.3 < fd.3 {
            (c.exp(), fc)
        } else {
            (d.exp(), fd)
        }
    };
    let (mut bt_fit, mut gbest) = fit_bt(&mut amps, tau);
    for _ in 0..3 {
        let tab = PulseTable::new(Some(bt_fit));
        let f = pr.redecide(&tab, &mut amps, gbest);
        flips_total += f;
        if f == 0 {
            break;
        }
        tau = gbest.0;
        let r = fit_bt(&mut amps, tau);
        bt_fit = r.0;
        gbest = r.1;
    }
    let rect = pr.best_tau(&PulseTable::new(None), &amps, gbest.0, 0.1, 0.02);
    let rect_rms = rect.3;
    // B·T ≥ 1 is a band-limited rectangle rather than Gaussian shaping; its amplitude is
    // still taken from the better-fitting model.
    let gaussian = gbest.3 < 0.9 * rect_rms && bt_fit < 1.0;
    let amp = if gbest.3 < rect_rms { gbest.1 } else { rect.1 };
    let dev = amp.abs();
    let h = 2.0 * dev / br;
    if !gaussian && modes(&vals) >= 3 {
        return Err(format!(
            "binary FSK only: the values at the symbol centres show {} levels (use Count freqs \
             and the MFSK demodulator)",
            modes(&vals)
        ));
    }
    // Confidence: the fit residual relative to the deviation (noise / wrong decisions).
    let best_rms = gbest.3.min(rect_rms);
    let confidence = (1.0 - best_rms / dev.max(1e-12) / 0.5).clamp(0.0, 1.0);
    let low = confidence < 0.4;
    let near_half = (h - 0.5).abs() <= 0.03;
    let mut label = match (gaussian, near_half) {
        (true, true) => format!("GMSK (h = 0.5), BT ≈ {bt_fit:.2}"),
        (true, false) => format!("GFSK h ≈ {h:.3}, BT ≈ {bt_fit:.2}"),
        (false, true) => "MSK (h = 0.5)".to_string(),
        (false, false) => format!("FSK h ≈ {h:.3} (shift {:.2} Hz)", h * br),
    };
    if low {
        label.push_str(" — low confidence (noisy: check with a longer / cleaner fragment)");
    }
    let _ = flips_total;
    Ok(FskShape {
        h,
        shift_hz: h * br,
        deviation_hz: dev,
        centre_hz: centre + gbest.2,
        bt: gaussian.then_some(bt_fit),
        bt_fit,
        rect_rms_hz: rect_rms,
        gauss_rms_hz: gbest.3,
        symbols: vals.len(),
        confidence,
        label,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erf_and_pulse() {
        assert!((erf(1.0) - 0.842_700_79).abs() < 2e-7);
        assert!((erf(-0.5) + 0.520_499_88).abs() < 2e-7);
        assert_eq!(freq_pulse(0.2, None), 1.0);
        assert_eq!(freq_pulse(0.6, None), 0.0);
        // Gaussian pulse integrates to 1.
        let s: f64 = (-4000..4000)
            .map(|i| freq_pulse(i as f64 / 1000.0, Some(0.3)) / 1000.0)
            .sum();
        assert!((s - 1.0).abs() < 1e-4, "{s}");
    }
}
