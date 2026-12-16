//! `sa-analysis` — the SA analysis modules, built on `sa-dsp`, with no UI dependencies.
//!
//! * [`sonogram`]: tiled LOD sonogram model with a background worker and LRU tile cache (M1).
//! * [`levels`]: automatic display level (reference / Top) of the visible sonogram tiles.
//! * [`ops`]: registry of the signal-preparation operations (M2: T-3..T-5, T-13..T-21) shared
//!   by the app and `sa-cli`; each produces a new document node with `op + params` (G-3).
//!   M3 adds the detectors (T-6, T-7), ACF/CCF (T-10, T-22), Correction of BR (C-4) and the
//!   WaveForm filters (W-3, W-4).
//! * [`measure`]: Measurement of Freq (C-3), averaged spectrum (SP-1/SP-2) and ADP (B-2) on
//!   a document's V/H selection.
//!
//! * [`involution`]: Harmonics X^N — carrier line N·Fc, sidelines ±Br, suggested n-Ary (H-1…H-3).
//! * [`phaseplane`]: PSK/QAM demodulator (PLL, Gardner clock recovery, RRC, AFC, OQPSK),
//!   constellation data and the bit stream (P-10…P-25, E-3).
//! * [`isd`]: ISD corrector — blind fractionally spaced equalizer (P-30…P-35).
//!
//! * [`fsk`]: FSK/MFSK analysis (M5) — AOF, level histograms and Count freqs, FSK-2 / MFSK
//!   demodulators, GMSK/GFSK shape (h, B·T), VMW raster, bit stream viewer; the phase
//!   detector (T-12) is an operation of [`ops`].
//!
//! * [`ofdm`]: OFDM analysis (M6) — Find CT (correlation triangle, results list, triangle map,
//!   stepping / stability), ADP for OFDM (exact Br, offset, channels), Calculator K (List of
//!   K, Magic K, Shift/Br/K calculator, Fd), channel analysis (spectrum, constellations,
//!   pilots, sync to pilot, modulation ID, model A/B/C, matrix), pseudo-OFDM (O-1…O-36).
//!
//! * [`export`]: result tables as CSV (E-4), shared by the app and `sa … --format csv`.
//!
//! * [`preview`]: quick whole-file preview (envelope, quick sonogram, automatic level) of the
//!   Open file explorer.
//!
//! This crate must never depend on UI crates; every module is callable from `sa-cli`.

pub mod annotations;
pub mod export;
pub mod fsk;
pub mod hres_view;
pub mod involution;
pub mod isd;
pub mod levels;
pub mod measure;
pub mod ofdm;
pub mod ops;
pub mod phaseplane;
pub mod preview;
pub mod sonogram;

pub use ops::{Derived, Needs, OpError, OpKind, OpParams, Operation};
pub use sonogram::{Layout, SonogramModel, Tile, TileKey, ViewTiles};
