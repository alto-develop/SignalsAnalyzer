//! Annotations of a recording through operations, and a sanity measurement (F-11).
//!
//! * [`derive_for_op`]: which operations keep a document's annotations, and how they move.
//!   Annotations are stored in seconds and baseband Hz ([`sa_core::AnnotationSet`]), so an
//!   operation is exact when it keeps the time scale and the frequency axis (up to a shift).
//! * [`band_contrast`]: the mean power inside an annotation's band against the mean power just
//!   outside it, from an averaged spectrum — the "is something really there" check of
//!   `sa info`.

use sa_core::{AnnotationSet, OpRecord, Samples};
use sa_dsp::spectrum::{Averaging, WelchParams, welch};
use sa_dsp::{WindowKind, progress::no_progress};

/// How an operation treats the annotations of its source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Carry {
    /// Dropped: the result is not a spectrum of the same time and frequency axes (detectors,
    /// correlations, mirrored or scaled spectra, band-only shifts, I/Q → Real…).
    Drop,
    /// Kept as they are (whole-signal filters, Resample: time is in seconds, frequencies are
    /// physical; a band above the new Nyquist frequency is clipped when drawn).
    Keep,
    /// Kept, time counted from this many seconds into the source (Copy fragment).
    Fragment(f64),
    /// Kept, every frequency moved by this many Hz (Shift spectrum). A complex band moved
    /// past ±Nyquist is clipped, not wrapped.
    Shift(f64),
}

/// What happens to the annotations of the document `op` was applied to (`source_sr`: its
/// sample rate; the record's `time` of a Copy is in its samples).
pub fn carry_for_op(op: &OpRecord, source_sr: f64) -> Carry {
    let num = |k: &str| op.params.get(k).and_then(|v| v.as_f64());
    match op.name.as_str() {
        "filter" | "remove_band" | "remove_rect" | "limiter" | "lowpass" | "highpass" | "rrc"
        | "remove_dc" | "resample" => Carry::Keep,
        "copy" => {
            let start = op
                .params
                .get("time")
                .and_then(|t| t.get(0))
                .and_then(|v| v.as_f64());
            match start {
                Some(s) if source_sr > 0.0 && s >= 0.0 => Carry::Fragment(s / source_sr),
                _ => Carry::Drop,
            }
        }
        "shift" => num("hz").map_or(Carry::Drop, Carry::Shift),
        _ => Carry::Drop,
    }
}

/// The annotations of a result made by `op` from a document holding `source`: `None` when the
/// operation does not keep them. `duration`: the result's duration, seconds.
pub fn derive_for_op(
    source: &AnnotationSet,
    op: &OpRecord,
    source_sr: f64,
    duration: f64,
) -> Option<AnnotationSet> {
    let (origin, df) = match carry_for_op(op, source_sr) {
        Carry::Drop => return None,
        Carry::Keep => (0.0, 0.0),
        Carry::Fragment(t) => (t, 0.0),
        Carry::Shift(hz) => (0.0, hz),
    };
    (duration.is_finite() && duration >= 0.0 && df.is_finite())
        .then(|| source.derive(origin, duration, df))
}

/// Mean power inside a band against the mean power just outside it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandContrast {
    /// Mean power inside the band, dB (re full scale, as the Spectrum window).
    pub inside_db: f64,
    /// Mean power of the bands of the same width above and below it, dB.
    pub outside_db: f64,
}

impl BandContrast {
    /// `inside_db - outside_db`.
    pub fn contrast_db(&self) -> f64 {
        self.inside_db - self.outside_db
    }
}

/// Most samples [`band_contrast`] looks at (the start of the range).
pub const CONTRAST_MAX_SAMPLES: usize = 1 << 20;

/// Mean power in `band` (Hz, baseband, `(lo, hi)`) of the samples `range` of `x` against the
/// mean power of the neighbouring bands of the same width just above and below it (a guard of
/// 5 % of the width, at least four bins, separates them), clipped to the spectrum. Uses one
/// averaged spectrum (Blackman-Harris, SizeFFT 4096 or less on short ranges, 50 % overlap) of
/// at most [`CONTRAST_MAX_SAMPLES`] samples. `None` if the range is too short, the band is
/// empty or outside the spectrum, or there is no spectrum outside it (the band covers it all).
pub fn band_contrast(
    x: &Samples,
    sr: f64,
    range: (usize, usize),
    band: (f64, f64),
) -> Option<BandContrast> {
    let (lo, hi) = (band.0.min(band.1), band.0.max(band.1));
    let (a, b) = (
        range.0,
        range.1.min(range.0.saturating_add(CONTRAST_MAX_SAMPLES)),
    );
    if !(lo.is_finite() && hi.is_finite() && hi > lo) || b.saturating_sub(a) < 64 {
        return None;
    }
    // The largest power of two up to 4096 that leaves at least 8 segments.
    let mut fft_size = 64;
    while fft_size < 4096 && fft_size * 16 <= b - a {
        fft_size *= 2;
    }
    let p = WelchParams {
        fft_size,
        window: WindowKind::BlackmanHarris,
        averaging: Averaging::Mean,
        ..WelchParams::default()
    };
    let s = welch(x, (a, b), sr, &p, &no_progress).ok()?;
    let w = hi - lo;
    // At least 4 bins: the main lobe of the Blackman-Harris window is ±4 segment bins wide.
    let guard = (0.05 * w).max(4.0 * s.df);
    let mean = |from: f64, to: f64| -> Option<(f64, usize)> {
        let (mut sum, mut n) = (0.0f64, 0usize);
        for (k, &d) in s.db.iter().enumerate() {
            let f = s.freq(k);
            if f >= from && f <= to {
                sum += 10f64.powf(f64::from(d) / 10.0);
                n += 1;
            }
        }
        (n > 0).then_some((sum, n))
    };
    let (si, ni) = mean(lo, hi)?;
    let below = mean(lo - guard - w, lo - guard);
    let above = mean(hi + guard, hi + guard + w);
    let (so, no) = [below, above]
        .into_iter()
        .flatten()
        .fold((0.0, 0usize), |(s, n), (a, b)| (s + a, n + b));
    if no == 0 {
        return None;
    }
    let db = |sum: f64, n: usize| 10.0 * (sum / n as f64).max(1e-30).log10();
    Some(BandContrast {
        inside_db: db(si, ni),
        outside_db: db(so, no),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sa_core::{Annotation, Complex32};
    use serde_json::json;

    fn one(f_lo: f64, f_hi: f64) -> AnnotationSet {
        AnnotationSet::new(
            vec![Annotation {
                number: 1,
                t0: 2.0,
                t1: 6.0,
                f_lo: Some(f_lo),
                f_hi: Some(f_hi),
                centre: Some(1e6),
                label: Some("x".into()),
                comment: None,
                colour: 0,
                swapped: false,
            }],
            0,
            vec![],
        )
    }

    #[test]
    fn operations_keep_or_drop() {
        let s = one(100.0, 200.0);
        let rec = |n: &str, p: serde_json::Value| OpRecord::new(n, p);
        // Whole-signal operations keep the annotation unchanged (Resample too: seconds / Hz).
        for n in ["filter", "remove_band", "lowpass", "resample", "remove_dc"] {
            let d = derive_for_op(&s, &rec(n, json!({})), 8000.0, 10.0).unwrap();
            assert_eq!(d.items(), s.items(), "{n}");
        }
        // Copy 1 s … 5 s of 8 kHz samples: time counted from the fragment start.
        let d = derive_for_op(
            &s,
            &rec("copy", json!({"time": [8000, 40000]})),
            8000.0,
            4.0,
        )
        .unwrap();
        assert_eq!((d.items()[0].t0, d.items()[0].t1), (1.0, 4.0));
        // A fragment with no overlap has none.
        let d = derive_for_op(
            &s,
            &rec("copy", json!({"time": [56000, 64000]})),
            8000.0,
            1.0,
        )
        .unwrap();
        assert!(d.is_empty() && d.dropped == 1);
        // Shift +50 Hz moves the band and the centre the other way (absolute edges kept).
        let d = derive_for_op(&s, &rec("shift", json!({"hz": 50.0})), 8000.0, 10.0).unwrap();
        let a = &d.items()[0];
        assert_eq!(
            (a.f_lo, a.f_hi, a.centre),
            (Some(150.0), Some(250.0), Some(1e6 - 50.0))
        );
        assert_eq!(a.abs_lo(), s.items()[0].abs_lo());
        // Everything else drops them.
        for n in [
            "invert",
            "iq_to_real",
            "shift_down",
            "shift_resample",
            "envelope",
            "acf",
            "correct_br",
            "derivative",
            "phase_detector",
            "open_wav",
        ] {
            assert!(
                derive_for_op(&s, &rec(n, json!({})), 8000.0, 10.0).is_none(),
                "{n}"
            );
        }
        // A copy without a usable range drops them.
        assert!(derive_for_op(&s, &rec("copy", json!({})), 8000.0, 1.0).is_none());
    }

    /// Complex noise with a band-limited component (a sum of tones) inside the band.
    fn tones(sr: f64, n: usize, f: &[f64], amp: f32, noise: f32) -> Samples {
        let mut seed = 12345u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f32 / (1u64 << 53) as f32 - 0.5
        };
        let v: Vec<Complex32> = (0..n)
            .map(|i| {
                let t = i as f64 / sr;
                let mut z = Complex32::new(noise * rnd(), noise * rnd());
                for &fr in f {
                    let ph = (std::f64::consts::TAU * fr * t) as f32;
                    z += Complex32::new(ph.cos(), ph.sin()) * amp;
                }
                z
            })
            .collect();
        Samples::Complex(v.into())
    }

    #[test]
    fn contrast_of_a_band_with_signal() {
        let x = tones(
            12800.0,
            40000,
            &[1000.0, 1400.0, 1800.0, 2200.0],
            0.05,
            0.02,
        );
        let c = band_contrast(&x, 12800.0, (0, 40000), (250.0, 2550.0)).unwrap();
        assert!(c.contrast_db() > 10.0, "{c:?}");
        // The same band in an empty place has no contrast.
        let c = band_contrast(&x, 12800.0, (0, 40000), (-3500.0, -1500.0)).unwrap();
        assert!(c.contrast_db().abs() < 1.5, "{c:?}");
    }

    #[test]
    fn contrast_none_cases() {
        let x = tones(8000.0, 20000, &[100.0], 0.1, 0.01);
        // Too short, empty band, outside the spectrum, covering all of it.
        assert!(band_contrast(&x, 8000.0, (0, 10), (0.0, 100.0)).is_none());
        assert!(band_contrast(&x, 8000.0, (0, 20000), (50.0, 50.0)).is_none());
        assert!(band_contrast(&x, 8000.0, (0, 20000), (5000.0, 6000.0)).is_none());
        assert!(band_contrast(&x, 8000.0, (0, 20000), (-4000.0, 4000.0)).is_none());
        assert!(band_contrast(&x, 8000.0, (0, 20000), (f64::NAN, 4.0)).is_none());
        // An inverted band is the same band.
        let a = band_contrast(&x, 8000.0, (0, 20000), (0.0, 400.0)).unwrap();
        let b = band_contrast(&x, 8000.0, (0, 20000), (400.0, 0.0)).unwrap();
        assert_eq!(a, b);
    }
}
