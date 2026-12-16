//! Annotations of a recording on the plots (F-11): SigMF `annotations` as labelled rectangles
//! (time span × frequency band) on the sonogram and as shaded bands on the Spectrum.
//!
//! The annotations live in the document's own units (seconds, baseband Hz;
//! [`sa_core::AnnotationSet`]), so drawing follows the plot's scale, zoom and scroll through
//! the same time / frequency ranges as the sonogram. Only the annotations that overlap the
//! visible time range are visited (two binary searches), at most [`MAX_DRAWN`] of them.
//!
//! Options ▸ Show annotations (on by default, remembered in settings.json) switches them in
//! every window at once ([`set_show_annotations`] / [`show_annotations`]).
//!
//! Annotations whose band lies wholly outside the visible frequency range are not drawn (no
//! edge arrows); a band that reaches past the range is clipped and its outline stays open on
//! that side.

use eframe::egui::{self, Align2, Color32, FontId, Id, Pos2, Rect, Stroke, pos2, vec2};
use sa_core::{Annotation, AnnotationSet, BandClip, PALETTE_LEN};

/// Most annotations drawn in one plot per frame.
pub const MAX_DRAWN: usize = 400;
/// Most annotation labels laid out per frame (the rest are outlines only).
const MAX_LABELS: usize = 150;
/// Narrowest rectangle (points) that gets a label.
const LABEL_MIN_W: f32 = 24.0;

/// The palette: saturated colours that differ from the usual colour maps and stay readable
/// with the dark halo that outlines and labels get (the sonogram plot is dark in both themes).
pub const PALETTE: [Color32; PALETTE_LEN] = [
    Color32::from_rgb(80, 255, 80),
    Color32::from_rgb(255, 170, 0),
    Color32::from_rgb(255, 90, 255),
    Color32::from_rgb(0, 230, 230),
    Color32::from_rgb(255, 235, 0),
    Color32::from_rgb(255, 120, 120),
    Color32::from_rgb(130, 160, 255),
    Color32::from_rgb(200, 255, 120),
];

/// Colour of palette entry `i` (cycles).
pub fn colour(i: u8) -> Color32 {
    PALETTE[usize::from(i) % PALETTE_LEN]
}

fn show_id() -> Id {
    Id::unique("sa_show_annotations")
}

/// Options ▸ Show annotations: the app sets it from the settings; the plots read it every
/// frame through [`show_annotations`].
pub fn set_show_annotations(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(show_id(), on));
}

/// Whether annotations are drawn (on unless switched off).
pub fn show_annotations(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(show_id())).unwrap_or(true)
}

/// Frequency in Hz as `1234.5 Hz`.
fn hz(v: f64) -> String {
    crate::plot_util::fmt_hz(v, 2)
}

/// Signed relative frequency, `+250 Hz`.
fn rel(v: f64) -> String {
    format!("{} Hz", crate::plot_util::fmt_freq_signed(v, 2))
}

/// Tooltip lines of an annotation: label, comment, time span, edges (absolute and relative to
/// the centre) and width.
pub fn tooltip_lines(a: &Annotation) -> Vec<String> {
    let mut v = Vec::new();
    v.push(match a.label.as_deref().filter(|l| !l.is_empty()) {
        Some(l) => format!("Annotation {}: {l}", a.number),
        None => format!("Annotation {}", a.number),
    });
    if let Some(c) = a.comment.as_deref().filter(|c| !c.is_empty()) {
        v.push(c.to_string());
    }
    v.push(format!(
        "Time: {:.4} … {:.4} s (duration {:.4} s)",
        a.t0,
        a.t1,
        a.duration()
    ));
    let edge = |name: &str, f: Option<f64>, abs: Option<f64>| match (f, abs) {
        (Some(f), Some(abs)) => format!("{name} edge: {} ({} from the centre)", hz(abs), rel(f)),
        (Some(f), None) => format!("{name} edge: {} from the centre", rel(f)),
        (None, _) => format!("{name} edge: open"),
    };
    v.push(edge("Lower", a.f_lo, a.abs_lo()));
    v.push(edge("Upper", a.f_hi, a.abs_hi()));
    match a.width_hz() {
        Some(w) => v.push(format!("Width: {}", hz(w))),
        None => v.push("Width: open band".to_string()),
    }
    if a.centre.is_none() && (a.f_lo.is_some() || a.f_hi.is_some()) {
        v.push("No centre frequency in the file: edges taken as baseband Hz".to_string());
    }
    if a.swapped {
        v.push("The file had the edges the wrong way round (swapped)".to_string());
    }
    v
}

/// The visible rectangle of an annotation on a sonogram plot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// Screen rectangle (at least 1 point wide).
    pub rect: Rect,
    /// The band continues above / below the visible range.
    pub clip: BandClip,
    /// The time span continues left of / right of the visible range.
    pub cut_left: bool,
    pub cut_right: bool,
}

/// The visible range of a sonogram plot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub plot: Rect,
    pub t0: f64,
    pub t1: f64,
    pub f_lo: f64,
    pub f_hi: f64,
}

impl View {
    fn x(&self, t: f64) -> f32 {
        let k = (t.clamp(self.t0, self.t1) - self.t0) / (self.t1 - self.t0);
        self.plot.left() + k as f32 * self.plot.width()
    }

    fn y(&self, f: f64) -> f32 {
        let k = (self.f_hi - f.clamp(self.f_lo, self.f_hi)) / (self.f_hi - self.f_lo);
        self.plot.top() + k as f32 * self.plot.height()
    }

    /// Where annotation `a` is on screen; `None` when it is outside the view.
    pub fn place(&self, a: &Annotation) -> Option<Placed> {
        if !(self.t1 > self.t0 && self.f_hi > self.f_lo) {
            return None;
        }
        if a.t1 < self.t0 || a.t0 > self.t1 {
            return None;
        }
        let clip = a.clip_band(self.f_lo, self.f_hi)?;
        let (x0, x1) = (self.x(a.t0), self.x(a.t1));
        let (y0, y1) = (self.y(clip.hi), self.y(clip.lo));
        let mut rect = Rect::from_min_max(pos2(x0, y0), pos2(x1.max(x0), y1.max(y0)));
        if rect.width() < 1.0 {
            // A zero-length (or sub-pixel) annotation is a line.
            rect.max.x = rect.min.x + 1.0;
        }
        Some(Placed {
            rect,
            clip,
            cut_left: a.t0 < self.t0,
            cut_right: a.t1 > self.t1,
        })
    }
}

/// Draw the annotations on a sonogram plot; returns the annotation under `hover` (the
/// topmost: the last drawn) with its rectangle.
pub fn paint_sonogram<'a>(
    painter: &egui::Painter,
    view: &View,
    set: &'a AnnotationSet,
    hover: Option<Pos2>,
) -> Option<(&'a Annotation, Rect)> {
    let painter = painter.with_clip_rect(view.plot);
    let halo = Stroke::new(3.0, Color32::from_black_alpha(170));
    let mut hit = None;
    let mut labels = 0;
    let mut drawn = 0;
    for a in set.overlapping(view.t0, view.t1) {
        if drawn >= MAX_DRAWN {
            break;
        }
        let Some(p) = view.place(a) else { continue };
        drawn += 1;
        let c = colour(a.colour);
        let r = p.rect;
        painter.rect_filled(r, 0.0, c.gamma_multiply(0.16));
        let sides = [
            (!p.clip.above, [r.left_top(), r.right_top()]),
            (!p.clip.below, [r.left_bottom(), r.right_bottom()]),
            (!p.cut_left, [r.left_top(), r.left_bottom()]),
            (!p.cut_right, [r.right_top(), r.right_bottom()]),
        ];
        for (on, seg) in sides {
            if on {
                painter.line_segment(seg, halo);
            }
        }
        for (on, seg) in sides {
            if on {
                painter.line_segment(seg, Stroke::new(1.5, c));
            }
        }
        if r.width() >= LABEL_MIN_W && r.height() >= 14.0 && labels < MAX_LABELS {
            let text = a.title();
            if !text.is_empty() {
                labels += 1;
                let g = painter.with_clip_rect(r.shrink(1.0).intersect(view.plot));
                let font = FontId::proportional(12.0);
                let at = pos2(r.left() + 4.0, r.top() + 2.0);
                g.text(
                    at + vec2(1.0, 1.0),
                    Align2::LEFT_TOP,
                    text,
                    font.clone(),
                    Color32::BLACK,
                );
                g.text(at, Align2::LEFT_TOP, text, font, c);
            }
        }
        if hover.is_some_and(|h| r.expand(2.0).contains(h)) {
            hit = Some((a, r));
        }
    }
    if let Some((a, r)) = hit {
        painter.rect_stroke(
            r,
            0.0,
            Stroke::new(2.5, colour(a.colour)),
            egui::StrokeKind::Inside,
        );
    }
    hit
}

/// Hover tooltip of an annotation at the pointer.
pub fn show_tooltip(ui: &egui::Ui, id: u64, a: &Annotation) {
    egui::Tooltip::always_open(
        ui.ctx().clone(),
        ui.layer_id(),
        Id::unique(("sa_annotation_tip", id)),
        egui::PopupAnchor::Pointer,
    )
    .show(|ui| {
        let lines = tooltip_lines(a);
        for (i, l) in lines.iter().enumerate() {
            if i == 0 {
                ui.label(egui::RichText::new(l).strong().color(colour(a.colour)));
            } else {
                ui.label(l);
            }
        }
    });
}

/// The annotations a Spectrum of the time span `span` (seconds) shows in the frequency range
/// `x` (Hz): those that overlap the span and the range, with their clipped band, at most
/// [`MAX_DRAWN`].
pub fn spectrum_bands<'a>(
    set: &'a AnnotationSet,
    span: (f64, f64),
    x: (f64, f64),
) -> impl Iterator<Item = (&'a Annotation, BandClip)> + 'a {
    set.overlapping(span.0, span.1)
        .filter_map(move |a| a.clip_band(x.0, x.1).map(|c| (a, c)))
        .take(MAX_DRAWN)
}

/// Shade colour of an annotation's band on the Spectrum plot (readable on the white plot of
/// the light theme too, as the other traces; U-12).
pub fn spectrum_colour(visuals: &egui::Visuals, a: &Annotation) -> Color32 {
    crate::ui_kit::plot_ink(visuals, colour(a.colour))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ann() -> Annotation {
        Annotation {
            number: 1,
            t0: 2.0,
            t1: 6.0,
            f_lo: Some(250.0),
            f_hi: Some(2550.0),
            centre: Some(11_086_500.0),
            label: Some("WEFAX".into()),
            comment: Some("Station".into()),
            colour: 0,
            swapped: false,
        }
    }

    fn view() -> View {
        // 10 s over 1000 px, +-3200 Hz over 640 px, top-left at (100, 50).
        View {
            plot: Rect::from_min_size(pos2(100.0, 50.0), vec2(1000.0, 640.0)),
            t0: 0.0,
            t1: 10.0,
            f_lo: -3200.0,
            f_hi: 3200.0,
        }
    }

    #[test]
    fn placement_follows_the_axes() {
        let p = view().place(&ann()).unwrap();
        // x: 2 s → 100 + 200, 6 s → 100 + 600; y: 2550 Hz → 50 + (3200-2550)/6400*640 = 115,
        // 250 Hz → 50 + 295 = 345.
        let r = p.rect;
        assert!((r.left() - 300.0).abs() < 1e-3, "{r:?}");
        assert!((r.right() - 700.0).abs() < 1e-3);
        assert!((r.top() - 115.0).abs() < 1e-3);
        assert!((r.bottom() - 345.0).abs() < 1e-3);
        assert!(!p.cut_left && !p.cut_right && !p.clip.above && !p.clip.below);
    }

    #[test]
    fn zoom_and_scroll_clip_the_rectangle() {
        let mut v = view();
        // Scrolled to 4 s … 8 s, zoomed to 1000 … 2000 Hz.
        v.t0 = 4.0;
        v.t1 = 8.0;
        v.f_lo = 1000.0;
        v.f_hi = 2000.0;
        let p = v.place(&ann()).unwrap();
        assert!(p.cut_left && !p.cut_right);
        // Band 250…2550 covers the view: both sides continue.
        assert!(p.clip.below && p.clip.above);
        assert_eq!((p.clip.lo, p.clip.hi), (1000.0, 2000.0));
        assert_eq!(p.rect.left(), 100.0);
        assert!((p.rect.right() - (100.0 + 500.0)).abs() < 1e-3);
        assert_eq!((p.rect.top(), p.rect.bottom()), (50.0, 690.0));
        // Outside in time or frequency: not placed.
        v.t0 = 7.0;
        v.t1 = 9.0;
        assert!(v.place(&ann()).is_none());
        let mut v = view();
        v.f_lo = 2600.0;
        v.f_hi = 3200.0;
        assert!(v.place(&ann()).is_none());
        // A degenerate view places nothing.
        v.f_hi = v.f_lo;
        assert!(v.place(&ann()).is_none());
    }

    /// Extreme values from hostile metadata give finite rectangles or nothing, never a panic.
    #[test]
    fn extreme_values_stay_finite() {
        let big = [1e308, -1e308, f64::MAX, f64::MIN_POSITIVE, 0.0, 5e-324];
        for &t in &big {
            for &f in &big {
                let mut a = ann();
                (a.t0, a.t1) = (t.min(1e308), t.max(t));
                (a.f_lo, a.f_hi) = (Some(f.min(-f)), Some(f.max(-f)));
                a.centre = Some(f);
                let _ = tooltip_lines(&a);
                for v in [
                    view(),
                    View {
                        t0: -1e300,
                        t1: 1e300,
                        f_lo: -1e300,
                        f_hi: 1e300,
                        ..view()
                    },
                ] {
                    if let Some(p) = v.place(&a) {
                        let r = p.rect;
                        assert!(
                            [r.left(), r.right(), r.top(), r.bottom()]
                                .iter()
                                .all(|x| x.is_finite()),
                            "{r:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn zero_length_annotation_is_a_line() {
        let mut a = ann();
        a.t1 = a.t0;
        let p = view().place(&a).unwrap();
        assert!(p.rect.width() >= 1.0);
    }

    #[test]
    fn tooltip_has_everything() {
        let t = tooltip_lines(&ann()).join("\n");
        assert!(t.contains("WEFAX") && t.contains("Station"), "{t}");
        assert!(t.contains("2.0000 … 6.0000 s"), "{t}");
        assert!(t.contains("11086750"), "{t}");
        assert!(t.contains("11089050"), "{t}");
        assert!(t.contains("+250"), "{t}");
        assert!(t.contains("+2550"), "{t}");
        assert!(t.contains("Width: 2300"), "{t}");
        let mut a = ann();
        a.f_lo = None;
        a.f_hi = None;
        a.centre = None;
        let t = tooltip_lines(&a).join("\n");
        assert!(t.contains("open") && !t.contains("NaN"), "{t}");
    }

    #[test]
    fn spectrum_shows_overlapping_bands_only() {
        let mut b = ann();
        b.number = 2;
        b.t0 = 8.0;
        b.t1 = 9.0;
        b.f_lo = Some(-100.0);
        b.f_hi = Some(100.0);
        let set = AnnotationSet::new(vec![ann(), b], 0, vec![]);
        let n = |span, x| spectrum_bands(&set, span, x).count();
        assert_eq!(n((0.0, 10.0), (-3200.0, 3200.0)), 2);
        assert_eq!(n((0.0, 1.0), (-3200.0, 3200.0)), 0);
        assert_eq!(n((7.0, 10.0), (-3200.0, 3200.0)), 1);
        assert_eq!(n((0.0, 10.0), (1000.0, 3000.0)), 1);
    }

    #[test]
    fn option_defaults_on() {
        let ctx = egui::Context::default();
        assert!(show_annotations(&ctx));
        set_show_annotations(&ctx, false);
        assert!(!show_annotations(&ctx));
    }

    #[test]
    fn many_annotations_are_capped_per_frame() {
        let items: Vec<Annotation> = (0..50_000)
            .map(|i| {
                let mut a = ann();
                a.number = i + 1;
                a.t0 = i as f64 * 1e-4;
                a.t1 = a.t0 + 0.5;
                a
            })
            .collect();
        let set = AnnotationSet::new(items, 0, vec![]);
        assert_eq!(
            spectrum_bands(&set, (0.0, 10.0), (-3200.0, 3200.0)).count(),
            MAX_DRAWN
        );
    }
}
