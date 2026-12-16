//! Annotations of a recording placed on a document's axes (F-11): labelled rectangles
//! (time span × frequency band) as dataset tools (SigMF `annotations`) draw them.
//!
//! An [`Annotation`] is stored in the **document's own units**: seconds from the start of the
//! document and baseband Hz relative to the centre (the axis of the sonogram and spectrum),
//! so drawing needs no sample rate. SigMF stores absolute RF edges and sample indices;
//! `sa_io::sigmf::Recording::annotation_set` converts them. The RF frequency of baseband 0 Hz
//! is kept in [`Annotation::centre`], so the absolute edges stay available for tooltips and
//! stay right after operations that move the frequency axis ([`AnnotationSet::derive`]).
//!
//! An [`AnnotationSet`] is immutable and shared (`Arc`) between the document's windows. It is
//! indexed by start time with a running maximum of the end times, so the annotations
//! overlapping a time span are found by two binary searches and iterated without allocation
//! ([`AnnotationSet::overlapping`]): a file with 100 000 annotations costs nothing per frame.

/// Number of colours the annotation palette cycles through.
pub const PALETTE_LEN: usize = 8;

/// One annotation in the document's coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    /// 1-based position in the recording's list (sorted by start, as the file info lists
    /// them: "Annotation 3").
    pub number: usize,
    /// Start, seconds from the start of the document (clipped to the document).
    pub t0: f64,
    /// End, seconds (`t0 <= t1 <= duration`). A zero-length annotation has `t1 == t0`.
    pub t1: f64,
    /// Lower edge, Hz relative to the centre; `None`: open towards the bottom of the band.
    pub f_lo: Option<f64>,
    /// Upper edge, Hz relative to the centre; `None`: open towards the top of the band.
    /// With both edges, `f_lo <= f_hi`.
    pub f_hi: Option<f64>,
    /// RF frequency of 0 Hz of the document's axis, Hz, when the recording has one: the
    /// absolute edge is `centre + f`. `None`: the edges were taken as baseband values.
    pub centre: Option<f64>,
    /// `core:label`.
    pub label: Option<String>,
    /// `core:comment`.
    pub comment: Option<String>,
    /// Palette index (`< PALETTE_LEN`): one colour per distinct label.
    pub colour: u8,
    /// The file gave the edges the wrong way round and they were swapped.
    pub swapped: bool,
}

impl Annotation {
    /// Absolute (RF) lower edge, Hz: `None` without an edge or a centre.
    pub fn abs_lo(&self) -> Option<f64> {
        Some(self.f_lo? + self.centre?)
    }

    /// Absolute (RF) upper edge, Hz.
    pub fn abs_hi(&self) -> Option<f64> {
        Some(self.f_hi? + self.centre?)
    }

    /// Band width, Hz (`None` unless both edges are set).
    pub fn width_hz(&self) -> Option<f64> {
        Some(self.f_hi? - self.f_lo?)
    }

    /// Duration, seconds.
    pub fn duration(&self) -> f64 {
        self.t1 - self.t0
    }

    /// Text shown for the annotation: the label, else the comment, else empty.
    pub fn title(&self) -> &str {
        self.label
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(self.comment.as_deref())
            .unwrap_or("")
    }

    /// The band clipped to the visible range `[lo, hi]`; `None` if it lies wholly outside.
    /// A missing edge is the edge of the range.
    pub fn clip_band(&self, lo: f64, hi: f64) -> Option<BandClip> {
        let a = self.f_lo.unwrap_or(f64::NEG_INFINITY);
        let b = self.f_hi.unwrap_or(f64::INFINITY);
        if b < lo || a > hi || lo > hi {
            return None;
        }
        Some(BandClip {
            lo: a.max(lo),
            hi: b.min(hi),
            below: a < lo,
            above: b > hi,
        })
    }
}

/// An annotation's band clipped to a visible frequency range ([`Annotation::clip_band`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandClip {
    /// Lower edge inside the range.
    pub lo: f64,
    /// Upper edge inside the range.
    pub hi: f64,
    /// The real lower edge is below the range (or open): the band continues down.
    pub below: bool,
    /// The real upper edge is above the range (or open): the band continues up.
    pub above: bool,
}

/// The annotations of a document, sorted by start time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnnotationSet {
    items: Vec<Annotation>,
    /// `max_end[i]` = the largest `t1` of `items[..=i]` (non-decreasing).
    max_end: Vec<f64>,
    /// Annotations of the file that lie outside this document (not kept).
    pub dropped: usize,
    /// Remarks about the file's annotations (swapped edges, no centre frequency…).
    pub notes: Vec<String>,
}

impl AnnotationSet {
    /// A set of `items` (sorted here by start time; the sort is stable).
    pub fn new(mut items: Vec<Annotation>, dropped: usize, notes: Vec<String>) -> AnnotationSet {
        items.sort_by(|a, b| a.t0.total_cmp(&b.t0));
        let mut m = f64::NEG_INFINITY;
        let max_end = items
            .iter()
            .map(|a| {
                m = m.max(a.t1);
                m
            })
            .collect();
        AnnotationSet {
            items,
            max_end,
            dropped,
            notes,
        }
    }

    /// Number of annotations.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// `true` without annotations.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// All annotations, by start time.
    pub fn items(&self) -> &[Annotation] {
        &self.items
    }

    /// The annotations that overlap the time span `[t0, t1]` (touching counts), without
    /// allocating; `O(log n + k)` for `k` candidates.
    pub fn overlapping(&self, t0: f64, t1: f64) -> impl Iterator<Item = &Annotation> + '_ {
        let hi = self.items.partition_point(|a| a.t0 <= t1);
        let lo = self.max_end.partition_point(|&e| e < t0).min(hi);
        self.items[lo..hi].iter().filter(move |a| a.t1 >= t0)
    }

    /// The set for a document made from this one by an operation that keeps the time and
    /// frequency scales (copy, filters, resample, shifts…): time `t` becomes `t - time_origin`
    /// (a fragment starting at `time_origin` s), clipped to `[0, duration]`, annotations that
    /// end up outside are dropped (and counted); every frequency moves by `freq_move` Hz
    /// (Shift: `+hz`) and the RF centre by the opposite, so absolute edges do not change.
    pub fn derive(&self, time_origin: f64, duration: f64, freq_move: f64) -> AnnotationSet {
        let mut dropped = self.dropped;
        let mut items = Vec::with_capacity(self.items.len());
        for a in &self.items {
            let (t0, t1) = (a.t0 - time_origin, a.t1 - time_origin);
            // Wholly outside, or starting exactly at the end with a length (nothing of it
            // inside). A zero-length annotation at the very end stays.
            if t1 < 0.0 || t0 > duration || (t0 >= duration && t1 > t0) {
                dropped += 1;
                continue;
            }
            let mut b = a.clone();
            b.t0 = t0.max(0.0);
            b.t1 = t1.min(duration).max(b.t0);
            b.f_lo = a.f_lo.map(|f| f + freq_move);
            b.f_hi = a.f_hi.map(|f| f + freq_move);
            b.centre = a.centre.map(|c| c - freq_move);
            items.push(b);
        }
        AnnotationSet::new(items, dropped, self.notes.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ann(n: usize, t0: f64, t1: f64) -> Annotation {
        Annotation {
            number: n,
            t0,
            t1,
            f_lo: Some(100.0),
            f_hi: Some(200.0),
            centre: Some(1e6),
            label: Some(format!("a{n}")),
            comment: None,
            colour: 0,
            swapped: false,
        }
    }

    #[test]
    fn overlap_query_matches_brute_force() {
        // A long annotation early on must still be found by a late query.
        let mut v = vec![ann(1, 0.0, 100.0)];
        for i in 0..200 {
            v.push(ann(i + 2, i as f64, i as f64 + 0.5));
        }
        let s = AnnotationSet::new(v, 0, vec![]);
        for (a, b) in [
            (0.0, 0.1),
            (50.2, 50.3),
            (150.9, 151.0),
            (300.0, 400.0),
            (-5.0, -1.0),
        ] {
            let got: Vec<usize> = s.overlapping(a, b).map(|x| x.number).collect();
            let want: Vec<usize> = s
                .items()
                .iter()
                .filter(|x| x.t1 >= a && x.t0 <= b)
                .map(|x| x.number)
                .collect();
            assert_eq!(got, want, "{a}..{b}");
        }
        assert!(s.overlapping(300.0, 400.0).next().is_none());
    }

    #[test]
    fn clip_band_cases() {
        let a = ann(1, 0.0, 1.0);
        let c = a.clip_band(-500.0, 500.0).unwrap();
        assert_eq!((c.lo, c.hi, c.below, c.above), (100.0, 200.0, false, false));
        let c = a.clip_band(150.0, 500.0).unwrap();
        assert_eq!((c.lo, c.hi, c.below, c.above), (150.0, 200.0, true, false));
        let c = a.clip_band(0.0, 150.0).unwrap();
        assert_eq!((c.lo, c.hi, c.below, c.above), (100.0, 150.0, false, true));
        assert!(a.clip_band(300.0, 400.0).is_none());
        assert!(a.clip_band(-400.0, -300.0).is_none());
        // Open edges run to the range's edges.
        let mut o = ann(2, 0.0, 1.0);
        o.f_lo = None;
        o.f_hi = None;
        let c = o.clip_band(-10.0, 10.0).unwrap();
        assert_eq!((c.lo, c.hi, c.below, c.above), (-10.0, 10.0, true, true));
        // Touching the range counts.
        assert!(a.clip_band(200.0, 300.0).is_some());
    }

    #[test]
    fn absolute_edges_and_width() {
        let a = ann(1, 0.0, 1.0);
        assert_eq!(a.abs_lo(), Some(1_000_100.0));
        assert_eq!(a.abs_hi(), Some(1_000_200.0));
        assert_eq!(a.width_hz(), Some(100.0));
        assert_eq!(a.title(), "a1");
    }

    #[test]
    fn derive_fragment_and_shift_keep_absolute_edges() {
        let s = AnnotationSet::new(
            vec![ann(1, 1.0, 3.0), ann(2, 5.0, 6.0), ann(3, 9.0, 12.0)],
            0,
            vec![],
        );
        // Fragment 2 s … 8 s (origin 2, duration 6), shifted up by 50 Hz.
        let d = s.derive(2.0, 6.0, 50.0);
        assert_eq!(d.len(), 2);
        assert_eq!(d.dropped, 1);
        let a = &d.items()[0];
        assert_eq!((a.t0, a.t1), (0.0, 1.0), "clipped at the start");
        assert_eq!((a.f_lo, a.f_hi), (Some(150.0), Some(250.0)));
        assert_eq!(a.abs_lo(), s.items()[0].abs_lo());
        assert_eq!(a.abs_hi(), s.items()[0].abs_hi());
        assert_eq!(d.items()[1].number, 2);
        assert_eq!((d.items()[1].t0, d.items()[1].t1), (3.0, 4.0));
        // Clipped at the end.
        let e = s.derive(0.0, 10.0, 0.0);
        assert_eq!(e.len(), 3);
        assert_eq!(e.items()[2].t1, 10.0);
    }
}
