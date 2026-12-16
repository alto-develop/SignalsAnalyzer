//! `sa-core` — the Signals Analyzer data model.
//!
//! * [`Samples`] / [`Signal`] / [`SignalInfo`]: sample storage (`f32` real or `Complex<f32>` I/Q)
//!   shared cheaply via `Arc`.
//! * [`Selection`]: the V-marker (time) / H-marker (frequency) selection of a window (G-4).
//! * [`SignalParams`]: measured/ADP/manual parameters (Br, carrier, N-ary) that propagate
//!   between modules (G-5).
//! * [`DocGraph`]: every window is a document node with a parent and an [`OpRecord`]
//!   describing the operation that produced it (G-3).
//! * [`format`]: info fields A–G (M-2), `MM:SS.mmm.uuu` times, axis ticks and labels.

pub mod annotations;
pub mod doc;
pub mod format;
pub mod params;
pub mod samples;
pub mod selection;

pub use annotations::{Annotation, AnnotationSet, BandClip, PALETTE_LEN};
pub use doc::{DemodHints, DocGraph, DocId, DocMeta, DocNode, OpRecord};
pub use num_complex::Complex32;
pub use params::{OfdmInfo, Param, ParamSource, SignalParams};
pub use samples::{ComponentStats, Samples, Signal, SignalInfo, SignalKind};
pub use selection::Selection;
