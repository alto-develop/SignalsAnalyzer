//! M2 tester: G-6 cancellation and progress of the long M2 operations.
//!
//! Each operation runs on a signal large enough to take a while; the progress callback asks
//! to stop at the first report ≥ 20 %, and the time from that request to the return of the
//! call must be < 200 ms. Uncancelled runs must report monotonically non-decreasing progress
//! ending at 1.0.
//!
//! Debug builds allow 500 ms instead of 200 ms: the blocks are several times slower there
//! (`sa-dsp` at `opt-level = 1`) and a 2-core machine has been seen to take about 260 ms.
//! The tests of this file run one at a time ([`SERIAL`]): they share rayon's global pool,
//! where a worker waiting inside the cancelled call can pick up the other test's long jobs,
//! which adds seconds that say nothing about the cancellation granularity.

use std::ops::ControlFlow;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use sa_core::{Complex32, Samples};
use sa_dsp::Cancelled;
use sa_dsp::resample::{IQ_TO_REAL_CUTOFF, ResampleParams, iq_to_real, resample};
use sa_dsp::spectral::{BandSpec, filter_band, invert, remove_rect, shift, translate_down};

type Run<'a> = Box<dyn Fn(&(dyn Fn(f32) -> ControlFlow<()> + Sync)) -> Result<(), Cancelled> + 'a>;

/// Held by each test while it runs (see the module docs).
static SERIAL: Mutex<()> = Mutex::new(());

/// Longest allowed time from the cancel request to the return (see the module docs).
const MAX_LATENCY: Duration = Duration::from_millis(if cfg!(debug_assertions) { 500 } else { 200 });

fn big_real(n: usize) -> Samples {
    (0..n)
        .map(|i| ((i as f32) * 0.37).sin() * 0.3)
        .collect::<Vec<f32>>()
        .into()
}

fn big_complex(n: usize) -> Samples {
    (0..n)
        .map(|i| Complex32::from_polar(0.3, (i as f32) * 0.37))
        .collect::<Vec<Complex32>>()
        .into()
}

fn ops<'a>(r: &'a Samples, c: &'a Samples, cv: &'a [Complex32]) -> Vec<(&'static str, Run<'a>)> {
    let sr = 8000.0;
    let s = BandSpec::default();
    vec![
        (
            "filter real",
            Box::new(move |p| filter_band(r, sr, (1500.0, 2100.0), true, &s, p).map(drop)),
        ),
        (
            "remove band complex",
            Box::new(move |p| filter_band(c, sr, (-500.0, 700.0), false, &s, p).map(drop)),
        ),
        (
            "remove rect real",
            Box::new(move |p| {
                remove_rect(r, sr, (1000, r.len() - 1000), (1500.0, 2100.0), 40, &s, p).map(drop)
            }),
        ),
        (
            "shift real",
            Box::new(move |p| shift(r, sr, 123.4, &s, p).map(drop)),
        ),
        (
            "shift complex",
            Box::new(move |p| shift(c, sr, 123.4, &s, p).map(drop)),
        ),
        (
            "translate real",
            Box::new(move |p| translate_down(r, sr, (1500.0, 2100.0), 30.0, true, &s, p).map(drop)),
        ),
        (
            "invert band real",
            Box::new(move |p| invert(r, sr, Some((1500.0, 2100.0)), &s, p).map(drop)),
        ),
        (
            "resample real 8000→7014.32",
            Box::new(move |p| resample(r, sr, 7014.32, &ResampleParams::default(), p).map(drop)),
        ),
        (
            "resample complex 8000→1000",
            Box::new(move |p| resample(c, sr, 1000.0, &ResampleParams::default(), p).map(drop)),
        ),
        (
            "iq_to_real",
            Box::new(move |p| iq_to_real(cv, sr, IQ_TO_REAL_CUTOFF, p).map(drop)),
        ),
    ]
}

#[test]
fn g6_every_long_op_cancels_promptly() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let n = if cfg!(debug_assertions) {
        20_000_000
    } else {
        60_000_000
    };
    let r = big_real(n);
    let c = big_complex(n);
    let cv = c.as_complex().unwrap();
    let mut failures = Vec::new();
    for (name, run) in ops(&r, &c, cv) {
        // Full run for reference.
        let t = Instant::now();
        run(&|_| ControlFlow::Continue(())).unwrap();
        let full = t.elapsed();
        // Cancel at the first report ≥ 20 %.
        let asked: Mutex<Option<Instant>> = Mutex::new(None);
        let calls_after = Mutex::new(0usize);
        let cb = |f: f32| {
            let mut a = asked.lock().unwrap();
            if a.is_some() {
                *calls_after.lock().unwrap() += 1;
                return ControlFlow::Break(());
            }
            if f >= 0.2 {
                *a = Some(Instant::now());
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        };
        let t = Instant::now();
        let res = run(&cb);
        let end = Instant::now();
        let total = end - t;
        let latency = asked.lock().unwrap().map_or(Duration::ZERO, |a| end - a);
        println!(
            "{name}: full {:.0} ms; cancelled run {:.0} ms, stop latency {:.1} ms, result {:?}",
            full.as_secs_f64() * 1e3,
            total.as_secs_f64() * 1e3,
            latency.as_secs_f64() * 1e3,
            res.as_ref().err()
        );
        if res != Err(Cancelled) || latency > MAX_LATENCY {
            failures.push(format!("{name}: {res:?} latency {latency:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn g6_progress_is_monotonic_and_completes() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let n = 8_000_000;
    let r = big_real(n);
    let c = big_complex(n);
    let cv = c.as_complex().unwrap();
    let mut failures = Vec::new();
    for (name, run) in ops(&r, &c, cv) {
        let seen = Mutex::new(Vec::<f32>::new());
        run(&|f| {
            seen.lock().unwrap().push(f);
            ControlFlow::Continue(())
        })
        .unwrap();
        let v = seen.into_inner().unwrap();
        let back = v.windows(2).filter(|w| w[1] < w[0]).count();
        let last = v.last().copied().unwrap_or(f32::NAN);
        let in_range = v.iter().all(|f| (0.0..=1.0).contains(f));
        println!(
            "{name}: {} reports, {back} backward steps, last {last}, all in [0,1]: {in_range}",
            v.len()
        );
        if back > 0 || last != 1.0 || !in_range {
            failures.push(format!("{name}: {back} backward steps, last {last}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
