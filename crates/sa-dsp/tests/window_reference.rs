//! S-4 (WinF): every window against an independent reference.
//!
//! * Coefficients are recomputed here from textbook formulas in `f64` (periodic / DFT-even
//!   form, `scipy.signal.get_window(..., fftbins=True)`), with an independent I0 (numerical
//!   integration of `I0(x) = 1/π ∫₀^π e^{x cos θ} dθ`, not the power series used by the crate).
//! * A few scipy reference values are hard-coded.
//! * Coherent gain, ENBW, worst-case scalloping loss and peak side-lobe level are checked
//!   against the published values (Harris 1978; MATLAB `flattopwin`).

use std::f64::consts::PI;

use sa_dsp::{Window, WindowKind, bessel_i0};

/// I0 by composite Simpson integration of `1/π ∫₀^π exp(x cos θ) dθ` (independent of the
/// crate's power series).
fn i0_integral(x: f64) -> f64 {
    let m = 20_000; // even
    let h = PI / m as f64;
    let f = |t: f64| (x * t.cos()).exp();
    let mut s = f(0.0) + f(PI);
    for k in 1..m {
        let w = if k % 2 == 1 { 4.0 } else { 2.0 };
        s += w * f(k as f64 * h);
    }
    s * h / 3.0 / PI
}

fn cosine_sum(a: &[f64], n: usize, i: usize) -> f64 {
    let x = i as f64 / n as f64;
    a.iter()
        .enumerate()
        .map(|(k, &ak)| (-1f64).powi(k as i32) * ak * (2.0 * PI * k as f64 * x).cos())
        .sum()
}

/// Textbook periodic window of length `n`.
fn reference(kind: WindowKind, n: usize) -> Vec<f64> {
    (0..n)
        .map(|i| match kind {
            WindowKind::Rectangular => 1.0,
            WindowKind::Triangular => 1.0 - (2.0 * i as f64 / n as f64 - 1.0).abs(),
            WindowKind::Hann => 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos(),
            WindowKind::Hamming => 0.54 - 0.46 * (2.0 * PI * i as f64 / n as f64).cos(),
            WindowKind::Blackman => cosine_sum(&[0.42, 0.5, 0.08], n, i),
            WindowKind::BlackmanHarris => cosine_sum(&[0.35875, 0.48829, 0.14128, 0.01168], n, i),
            WindowKind::FlatTop => cosine_sum(
                &[
                    0.21557895,
                    0.41663158,
                    0.277263158,
                    0.083578947,
                    0.006947368,
                ],
                n,
                i,
            ),
            WindowKind::Kaiser { beta } => {
                // Periodic Kaiser = first n points of the symmetric window of length n + 1.
                let m = n as f64; // (n + 1) - 1
                let r = 2.0 * i as f64 / m - 1.0;
                i0_integral(beta * (1.0 - r * r).max(0.0).sqrt()) / i0_integral(beta)
            }
        })
        .collect()
}

const KINDS: [WindowKind; 9] = [
    WindowKind::Rectangular,
    WindowKind::Hann,
    WindowKind::Hamming,
    WindowKind::Blackman,
    WindowKind::BlackmanHarris,
    WindowKind::FlatTop,
    WindowKind::Kaiser { beta: 8.0 },
    WindowKind::Kaiser { beta: 2.5 },
    WindowKind::Kaiser { beta: 14.0 },
];

#[test]
fn bessel_i0_matches_independent_integral() {
    for x in [0.0, 0.1, 0.5, 1.0, 2.5, 5.0, 8.0, 12.0, 20.0, 30.0] {
        let a = bessel_i0(x);
        let b = i0_integral(x);
        assert!((a - b).abs() <= 1e-12 * b, "I0({x}): {a} vs {b}");
    }
}

#[test]
fn coefficients_match_textbook_formulas() {
    for kind in KINDS {
        for n in [16usize, 17, 64, 1000, 1024, 4096] {
            let w = Window::new(kind, n);
            let r = reference(kind, n);
            assert_eq!(w.len(), n);
            for (i, (&a, &b)) in w.coeffs.iter().zip(&r).enumerate() {
                assert!((a - b).abs() < 1e-12, "{kind:?} N={n} [{i}]: {a} vs {b}");
            }
            // Periodic form: w[i] == w[n - i].
            for i in 1..n / 2 {
                assert!(
                    (w.coeffs[i] - w.coeffs[n - i]).abs() < 1e-12,
                    "{kind:?} N={n}"
                );
            }
            // Coherent gain and ENBW from the definition.
            let s: f64 = r.iter().sum();
            let s2: f64 = r.iter().map(|v| v * v).sum();
            assert!((w.coherent_gain - s / n as f64).abs() < 1e-12);
            assert!((w.enbw_bins - n as f64 * s2 / (s * s)).abs() < 1e-9);
            assert!((w.sum() - s).abs() < 1e-9 * n as f64);
            let f = w.coeffs_f32();
            assert!(
                f.iter()
                    .zip(&w.coeffs)
                    .all(|(&a, &b)| (f64::from(a) - b).abs() < 1e-7)
            );
        }
    }
}

#[test]
fn scipy_reference_values() {
    // scipy.signal.get_window('hann', 8)
    let hann8 = [
        0.0,
        0.146_446_609_406_726_24,
        0.5,
        0.853_553_390_593_273_8,
        1.0,
        0.853_553_390_593_273_8,
        0.5,
        0.146_446_609_406_726_24,
    ];
    // scipy.signal.get_window('hamming', 8)
    let hamming8 = [
        0.08,
        0.214_730_880_654_188_1,
        0.54,
        0.865_269_119_345_811_9,
        1.0,
        0.865_269_119_345_811_9,
        0.54,
        0.214_730_880_654_188_1,
    ];
    // scipy.signal.get_window('blackman', 8)
    let blackman8 = [
        0.0,
        0.066_446_609_406_726_2,
        0.34,
        0.773_553_390_593_273_8,
        1.0,
        0.773_553_390_593_273_8,
        0.34,
        0.066_446_609_406_726_2,
    ];
    for (kind, r) in [
        (WindowKind::Hann, hann8),
        (WindowKind::Hamming, hamming8),
        (WindowKind::Blackman, blackman8),
    ] {
        let w = Window::new(kind, 8);
        assert_eq!(w.coeffs.len(), r.len());
        for (i, (&c, want)) in w.coeffs.iter().zip(r).enumerate() {
            assert!(
                (c - want).abs() < 1e-15 + 1e-12,
                "{kind:?}[{i}] {c} vs {want}"
            );
        }
    }
    // Blackman-Harris endpoint a0 - a1 + a2 - a3 = 6.0e-5, centre = Σa = 1.0.
    let bh = Window::new(WindowKind::BlackmanHarris, 16);
    assert!((bh.coeffs[0] - 6.0e-5).abs() < 1e-15);
    assert!((bh.coeffs[8] - 1.0).abs() < 1e-15);
    // Flat-top: endpoint = a0 - a1 + a2 - a3 + a4 = -0.000421051 (negative, like MATLAB),
    // centre = Σa = 1.000000003.
    let ft = Window::new(WindowKind::FlatTop, 16);
    assert!(
        (ft.coeffs[0] - (-0.000_421_051)).abs() < 1e-9,
        "{}",
        ft.coeffs[0]
    );
    assert!((ft.coeffs[8] - 1.000_000_003).abs() < 1e-9);
    // Kaiser β = 8, N = 16 (scipy.signal.get_window(('kaiser', 8), 16)): edge 1/I0(8),
    // centre 1, and w[4] = I0(8·√0.75)/I0(8).
    let k = Window::new(WindowKind::Kaiser { beta: 8.0 }, 16);
    assert!(
        (k.coeffs[0] - 0.002_338_830_42).abs() < 1e-10,
        "{}",
        k.coeffs[0]
    );
    assert!((k.coeffs[8] - 1.0).abs() < 1e-15);
    let w4 = 8.0 * 0.75f64.sqrt();
    assert!((k.coeffs[4] - i0_integral(w4) / i0_integral(8.0)).abs() < 1e-12);
}

/// |W(e^{jω})| / W(0) at a frequency offset of `bins` bins (DTFT of the window).
fn response(w: &[f64], bins: f64) -> f64 {
    let n = w.len() as f64;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, &v) in w.iter().enumerate() {
        let ph = -2.0 * PI * bins * i as f64 / n;
        re += v * ph.cos();
        im += v * ph.sin();
    }
    (re * re + im * im).sqrt() / w.iter().sum::<f64>()
}

/// Highest side lobe (dB) outside the main lobe, scanning with 1/16-bin resolution.
fn peak_side_lobe_db(w: &[f64]) -> f64 {
    // Walk out of the main lobe: first local minimum.
    let step = 1.0 / 16.0;
    let mut x = step;
    let mut prev = response(w, 0.0);
    loop {
        let r = response(w, x);
        // Flat-top ripples inside its main lobe: only look for the null below −20 dB.
        if r > prev && prev < 0.1 {
            break;
        }
        prev = r;
        x += step;
        assert!(x < w.len() as f64 / 2.0, "no main-lobe null");
    }
    let mut best = 0.0f64;
    while x < 40.0 {
        best = best.max(response(w, x));
        x += step;
    }
    20.0 * best.log10()
}

#[test]
fn figures_of_merit_match_published_values() {
    let n = 4096;
    // (kind, CG, ENBW bins, scalloping loss dB at half-bin, peak side lobe dB, PSL tolerance)
    // Harris (1978) table I; flat-top: MATLAB flattopwin.
    let table: [(WindowKind, f64, f64, f64, f64, f64); 6] = [
        (WindowKind::Rectangular, 1.0, 1.0, 3.92, -13.26, 0.1),
        (WindowKind::Hann, 0.5, 1.5, 1.42, -31.47, 0.1),
        (WindowKind::Hamming, 0.54, 1.3628, 1.75, -42.68, 0.3),
        (WindowKind::Blackman, 0.42, 1.7268, 1.10, -58.11, 0.3),
        (
            WindowKind::BlackmanHarris,
            0.35875,
            2.0044,
            0.83,
            -92.0,
            0.5,
        ),
        (WindowKind::FlatTop, 0.215_578_95, 3.7702, 0.0, -93.0, 3.0),
    ];
    for (kind, cg, enbw, scallop, psl, psl_tol) in table {
        let w = Window::new(kind, n);
        assert!(
            (w.coherent_gain - cg).abs() < 1e-8,
            "{kind:?} CG {}",
            w.coherent_gain
        );
        assert!(
            (w.enbw_bins - enbw).abs() < 1e-3,
            "{kind:?} ENBW {}",
            w.enbw_bins
        );
        let sl = -20.0 * response(&w.coeffs, 0.5).log10();
        assert!((sl - scallop).abs() < 0.02, "{kind:?} scalloping {sl} dB");
        if kind != WindowKind::Rectangular {
            let p = peak_side_lobe_db(&w.coeffs);
            assert!(
                (p - psl).abs() < psl_tol,
                "{kind:?} PSL {p} dB (expected {psl})"
            );
        }
    }
    // Flat-top: amplitude flat to < 0.02 dB anywhere between bins.
    let ft = Window::new(WindowKind::FlatTop, n);
    for k in 0..=50 {
        let r = 20.0 * response(&ft.coeffs, k as f64 / 100.0).log10();
        assert!(
            r.abs() < 0.02,
            "flat-top at {} bins: {r} dB",
            k as f64 / 100.0
        );
    }
}

#[test]
fn kaiser_beta8_figures_of_merit() {
    let n = 4096;
    let w = Window::new(WindowKind::Kaiser { beta: 8.0 }, n);
    // Continuous-window closed forms (N → ∞):
    //   CG = sinh β / (β I0(β));  Σw²/N = ∫ I0²(β√(1−r²)) dr/2 / I0²(β) (numerical here).
    let i0b = i0_integral(8.0);
    let cg = 8f64.sinh() / (8.0 * i0b);
    assert!(
        (w.coherent_gain - cg).abs() < 2e-4,
        "CG {} vs {cg}",
        w.coherent_gain
    );
    let m = 200_000;
    let mut s2 = 0.0;
    for k in 0..m {
        let r = -1.0 + (k as f64 + 0.5) * 2.0 / m as f64;
        let v = bessel_i0(8.0 * (1.0 - r * r).sqrt()) / i0b;
        s2 += v * v;
    }
    let enbw_cont = (s2 / m as f64) / (cg * cg);
    assert!(
        (w.enbw_bins - enbw_cont).abs() < 1e-3,
        "ENBW {} vs {enbw_cont}",
        w.enbw_bins
    );
    // Published: β = 8 → ENBW ≈ 1.67 bins (between Harris' α=2.5 → 1.65 and α=3 → 1.80).
    assert!((w.enbw_bins - 1.67).abs() < 0.01, "ENBW {}", w.enbw_bins);
    // Peak side lobe for β = 8 is about −58 dB; scalloping ~1.0 dB at half bin.
    let p = peak_side_lobe_db(&w.coeffs);
    assert!(p < -57.0 && p > -62.0, "Kaiser 8 PSL {p}");
    let sl = -20.0 * response(&w.coeffs, 0.5).log10();
    assert!(sl > 1.1 && sl < 1.25, "Kaiser 8 scalloping {sl}");
    eprintln!(
        "Kaiser β=8 N=4096: CG {:.6} ENBW {:.4} bins PSL {p:.2} dB scalloping {sl:.3} dB",
        w.coherent_gain, w.enbw_bins
    );
}

#[test]
fn degenerate_lengths_do_not_panic() {
    for kind in KINDS {
        for n in [0usize, 1, 2, 3] {
            let w = Window::new(kind, n);
            assert_eq!(w.len(), n.max(1));
            assert!(w.coeffs.iter().all(|v| v.is_finite()), "{kind:?} N={n}");
            assert!(!w.enbw_bins.is_nan(), "{kind:?} N={n}");
        }
    }
}
