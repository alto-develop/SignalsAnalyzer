//! Small widgets shared by the SA-style module windows (WaveForm/VMW, PhasePlane, FSK/MFSK
//! dem): classic scroll bars, numeric fields that commit on Enter, compact tool buttons and
//! the `TS` digit read-out of VMW. The global measured values (Br, Sc) that modules copy
//! **only when they open** (spec §3.3) and the `Info` overlay drawing live in
//! [`crate::info_overlay`].

use eframe::egui::{self, Color32, Rect, Sense, Stroke, Vec2};

/// Thickness of the scroll bars, points.
pub const BAR: f32 = 14.0;
/// Shortest scroll-bar thumb, points (U-6).
pub const THUMB_MIN: f32 = 18.0;

/// Arrow colours of the scroll bars.
const THUMB: Color32 = Color32::from_gray(120);
const THUMB_HOT: Color32 = Color32::from_gray(160);
/// The thumb (U-6): light green with a dark green outline and grip marks, visible on the dark
/// and the light theme.
const THUMB_FILL: Color32 = Color32::from_rgb(150, 214, 140);
const THUMB_FILL_HOT: Color32 = Color32::from_rgb(178, 236, 166);
const THUMB_LINE: Color32 = Color32::from_rgb(34, 100, 40);

/// A drawing colour designed for a dark background, made readable on a plot that follows the
/// theme (egui_plot plots are white in the light theme, U-12): unchanged in the dark theme;
/// in the light theme a light colour is darkened (same hue) to a luma of at most 120, and
/// alpha is raised to at least 70 so faint overlays (eye traces) stay visible on white.
pub fn plot_ink(visuals: &egui::Visuals, c: Color32) -> Color32 {
    if visuals.dark_mode {
        return c;
    }
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let luma = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
    let k = if luma > 120.0 { 120.0 / luma } else { 1.0 };
    let f = |v: u8| (v as f32 * k).round() as u8;
    Color32::from_rgba_unmultiplied(f(r), f(g), f(b), a.max(70))
}

/// Characters a frequency / sample-rate value field shows without scrolling (U-15): the form
/// `nnnnnnnnnn.nn` with a sign, e.g. `-1234567890.12`.
pub const FREQ_FIELD_CHARS: usize = 14;

/// Room for the text cursor and rounding at the end of a field, points.
const FIELD_CURSOR_PAD: f32 = 4.0;

/// Width, points, a single-line `TextEdit` needs to show `chars` digits of `font` without
/// scrolling (U-15), from the font's glyph width (exact for a monospace font; digits are
/// tabular in the proportional one too). `framed`: add the frame's inner margin of a default
/// `TextEdit` (a field drawn with `Frame::NONE` passes `false`).
pub fn text_field_width(ui: &egui::Ui, font: &egui::FontId, chars: usize, framed: bool) -> f32 {
    let glyph = ui.fonts_mut(|f| f.glyph_width(font, '0'));
    // A font without digits (never in practice): a typical monospace advance.
    let glyph = if glyph > 0.0 { glyph } else { 0.6 * font.size };
    let margin = if framed {
        2.0 * ui.spacing().button_padding.x
    } else {
        0.0
    };
    (chars as f32 * glyph + FIELD_CURSOR_PAD + margin).ceil()
}

/// Colour of error text (U-12): egui's `error_fg_color` is pure red, below 4.5:1 on both
/// themes' window colours. A light red on the dark theme, a dark red on the light theme:
/// both above 4.5:1 (WCAG AA for normal text).
pub fn error_text(visuals: &egui::Visuals) -> Color32 {
    if visuals.dark_mode {
        Color32::from_rgb(255, 128, 128)
    } else {
        Color32::from_rgb(200, 0, 0)
    }
}

/// Colour of in-text links (U-12): egui's light-theme link blue is 2.9:1 on its window
/// colour; a darker blue there, egui's own on the dark theme.
pub fn link_text(visuals: &egui::Visuals) -> Color32 {
    if visuals.dark_mode {
        visuals.hyperlink_color
    } else {
        Color32::from_rgb(0, 90, 200)
    }
}

/// Track colour of a scroll bar for the theme.
pub fn track_color(visuals: &egui::Visuals) -> Color32 {
    if visuals.dark_mode {
        Color32::from_gray(48)
    } else {
        Color32::from_gray(196)
    }
}

/// Paint a scroll-bar thumb (U-6): light green fill (lighter when `hot`), outline, and three
/// grip marks across the middle when it is long enough.
pub fn paint_thumb(p: &egui::Painter, thumb: Rect, horizontal: bool, hot: bool) {
    let fill = if hot { THUMB_FILL_HOT } else { THUMB_FILL };
    p.rect_filled(thumb, 3.0, fill);
    p.rect_stroke(
        thumb,
        3.0,
        Stroke::new(1.0, THUMB_LINE),
        egui::StrokeKind::Inside,
    );
    let along = if horizontal {
        thumb.width()
    } else {
        thumb.height()
    };
    if along < 12.0 {
        return;
    }
    let c = thumb.center();
    let grip = Stroke::new(1.0, THUMB_LINE);
    for k in [-3.0f32, 0.0, 3.0] {
        if horizontal {
            let h = (thumb.height() * 0.28).max(2.0);
            p.line_segment(
                [egui::pos2(c.x + k, c.y - h), egui::pos2(c.x + k, c.y + h)],
                grip,
            );
        } else {
            let h = (thumb.width() * 0.28).max(2.0);
            p.line_segment(
                [egui::pos2(c.x - h, c.y + k), egui::pos2(c.x + h, c.y + k)],
                grip,
            );
        }
    }
}

/// Thumb length and offset along a track of `tlen` points for a page `frac` of the whole and
/// a position `u` in `[0, 1]`: at least [`THUMB_MIN`] (or the track), always inside it.
pub fn thumb_span(tlen: f32, frac: f64, u: f64) -> (f32, f32) {
    let tlen = tlen.max(1.0);
    let frac = if frac.is_finite() {
        frac.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let th = (frac as f32 * tlen).max(THUMB_MIN).min(tlen);
    let u = if u.is_finite() {
        u.clamp(0.0, 1.0)
    } else {
        0.0
    };
    (th, u as f32 * (tlen - th).max(0.0))
}

/// A classic scroll bar with arrow buttons drawn into `rect` (horizontal when `horizontal`):
/// `pos` is the start of the visible page in `[0, total − page]`. The arrows step by 1/10
/// page, a click on the track pages, the thumb can be dragged. Returns `true` when `pos`
/// changed.
pub fn scroll_bar_at(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    rect: Rect,
    horizontal: bool,
    pos: &mut f64,
    page: f64,
    total: f64,
) -> bool {
    let id = egui::Id::unique(id);
    let max = (total - page).max(0.0);
    let old = *pos;
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, track_color(ui.visuals()));
    let along = |r: Rect| if horizontal { r.width() } else { r.height() };
    let a = BAR.min(along(rect) / 3.0);
    let (b1, b2, track) = if horizontal {
        (
            Rect::from_min_size(rect.min, Vec2::new(a, rect.height())),
            Rect::from_min_size(
                egui::pos2(rect.right() - a, rect.top()),
                Vec2::new(a, rect.height()),
            ),
            Rect::from_min_max(
                egui::pos2(rect.left() + a, rect.top()),
                egui::pos2(rect.right() - a, rect.bottom()),
            ),
        )
    } else {
        (
            Rect::from_min_size(rect.min, Vec2::new(rect.width(), a)),
            Rect::from_min_size(
                egui::pos2(rect.left(), rect.bottom() - a),
                Vec2::new(rect.width(), a),
            ),
            Rect::from_min_max(
                egui::pos2(rect.left(), rect.top() + a),
                egui::pos2(rect.right(), rect.bottom() - a),
            ),
        )
    };
    let step = (page / 10.0).max(total * 1e-6).max(1e-12);
    for (k, r) in [(0, b1), (1, b2)] {
        let resp = ui.interact(r, id.with(("arrow", k)), Sense::click());
        let c = if resp.hovered() { THUMB_HOT } else { THUMB };
        let cpt = r.center();
        let s = 3.5;
        let tri = match (horizontal, k) {
            (true, 0) => vec![
                cpt + Vec2::new(-s, 0.0),
                cpt + Vec2::new(s, -s),
                cpt + Vec2::new(s, s),
            ],
            (true, _) => vec![
                cpt + Vec2::new(s, 0.0),
                cpt + Vec2::new(-s, -s),
                cpt + Vec2::new(-s, s),
            ],
            (false, 0) => vec![
                cpt + Vec2::new(0.0, -s),
                cpt + Vec2::new(-s, s),
                cpt + Vec2::new(s, s),
            ],
            (false, _) => vec![
                cpt + Vec2::new(0.0, s),
                cpt + Vec2::new(-s, -s),
                cpt + Vec2::new(s, -s),
            ],
        };
        p.add(egui::Shape::convex_polygon(tri, c, Stroke::NONE));
        if resp.clicked() {
            *pos += if k == 0 { -step } else { step };
        }
    }
    let tlen = along(track).max(1.0);
    let frac = if total > 0.0 {
        (page / total).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let u = if max > 0.0 { *pos / max } else { 0.0 };
    let (th, t0) = thumb_span(tlen, frac, u);
    let free = (tlen - th).max(0.0);
    let thumb = if horizontal {
        Rect::from_min_size(
            egui::pos2(track.left() + t0, track.top() + 2.0),
            Vec2::new(th, track.height() - 4.0),
        )
    } else {
        Rect::from_min_size(
            egui::pos2(track.left() + 2.0, track.top() + t0),
            Vec2::new(track.width() - 4.0, th),
        )
    };
    let tr = ui.interact(track, id.with("track"), Sense::click_and_drag());
    let hot = tr.hovered() || tr.dragged();
    paint_thumb(&p, thumb, horizontal, hot);
    let coord = |q: egui::Pos2| if horizontal { q.x } else { q.y };
    // The grabbed point is where the button went down: `drag_started` comes only once the
    // pointer is past egui's drag threshold, so the current position would make the thumb
    // trail the pointer (or jump when the pointer has already left the thumb).
    if tr.drag_started()
        && let Some(q) = ui
            .input(|i| i.pointer.press_origin())
            .or(tr.interact_pointer_pos())
    {
        let grab = if thumb.contains(q) {
            coord(q) - coord(thumb.min)
        } else {
            th / 2.0
        };
        ui.data_mut(|d| d.insert_temp(id.with("grab"), grab));
    }
    if tr.dragged()
        && let Some(q) = tr.interact_pointer_pos()
    {
        let grab: f32 = ui.data(|d| d.get_temp(id.with("grab"))).unwrap_or(th / 2.0);
        let start = if horizontal {
            track.left()
        } else {
            track.top()
        };
        let u = if free > 0.0 {
            ((coord(q) - grab - start) / free).clamp(0.0, 1.0)
        } else {
            0.0
        };
        *pos = f64::from(u) * max;
    } else if tr.clicked()
        && let Some(q) = tr.interact_pointer_pos()
        && !thumb.contains(q)
    {
        // A click on the track (not on the thumb) pages.
        *pos += if coord(q) < coord(thumb.min) {
            -page
        } else {
            page
        };
    }
    *pos = pos.clamp(0.0, max);
    *pos != old
}

/// What [`scroll_row`] drew.
pub struct ScrollRow<R> {
    /// The value returned by the row's contents.
    #[cfg_attr(not(test), allow(dead_code))]
    pub inner: R,
    /// The visible part of the row (the viewport of the icons).
    pub row: Rect,
    /// The scroll bar under the row, when the row does not fit.
    pub bar: Option<Rect>,
}

/// Overflow, points, above which a hidden row scroll bar appears (U-22); a shown bar stays
/// until the row fits again, so a width at the boundary does not make it blink.
const ROW_OVERFLOW_SHOW: f32 = 1.0;

/// A one-row toolbar that scrolls sideways when it does not fit the width (U-22, GitHub
/// issue #16). The row's contents are drawn by `add`; egui's floating scroll bar (dark, over
/// the bottom of the icons) is never shown: when the row is wider than the space, the classic
/// [`scroll_bar_at`] bar (arrows, light-green thumb, track per theme) is placed **below** the
/// row and takes [`BAR`] points of height; a row that fits takes no extra space. A sideways
/// wheel / trackpad swipe (or Shift + wheel) over the row still scrolls it, as before.
pub fn scroll_row<R>(
    ui: &mut egui::Ui,
    id: egui::Id,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> ScrollRow<R> {
    let pending_key = id.with("row_bar_pending");
    let shown_key = id.with("row_bar_shown");
    let pending: Option<(egui::Id, f32)> = ui.data_mut(|d| {
        let p = d.get_temp(pending_key);
        d.remove::<(egui::Id, f32)>(pending_key);
        p
    });
    let was_shown: bool = ui.data(|d| d.get_temp(shown_key)).unwrap_or(false);
    let mut area = egui::ScrollArea::horizontal()
        .id_salt(id)
        .auto_shrink([false, true])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    if let Some((area_id, x)) = pending {
        // A move by our bar wins over a running fling or a smooth-scroll animation: egui 0.37
        // keeps the fling velocity and the animation target private, so the area's state is
        // reset to the default (velocity 0, no target; the rest is derived again in this
        // frame, the bar of the area is hidden) before the new offset is set. macOS momentum
        // wheel events that still arrive after the click scroll on from there, as with any
        // scroll bar.
        egui::scroll_area::State::default().store(ui.ctx(), area_id);
        area = area.horizontal_scroll_offset(x);
    }
    // The scope's rectangle is what the row takes in the layout (`inner_rect` is the whole
    // space offered to the area).
    let scoped = ui.scope(|ui| area.show(ui, add));
    let out = scoped.inner;
    let row = scoped.response.rect;
    let page = out.inner_rect.width();
    let total = out.content_size.x;
    let over = total - page;
    let show = over > ROW_OVERFLOW_SHOW || (was_shown && over > 0.0);
    ui.data_mut(|d| d.insert_temp(shown_key, show));
    let bar = show.then(|| {
        let (space, _) = ui.allocate_exact_size(Vec2::new(page, BAR), Sense::hover());
        let rect = Rect::from_min_size(egui::pos2(row.left(), space.top()), Vec2::new(page, BAR));
        let mut pos = f64::from(out.state.clamped_offset().x);
        if scroll_bar_at(
            ui,
            id.with("row_bar"),
            rect,
            true,
            &mut pos,
            f64::from(page),
            f64::from(total),
        ) {
            // Applied by the scroll area in the next frame.
            ui.data_mut(|d| d.insert_temp(pending_key, (out.id, pos as f32)));
            ui.ctx().request_repaint();
        }
        rect
    });
    ScrollRow {
        inner: out.inner,
        row,
        bar,
    }
}

// Bright icons colours (U-12) live in `icon_style` (self-contained: `mdi.rs` and its
// integration tests use them too).
pub use crate::icon_style::{
    bright_icons, button_fill, button_outline, icon_ink, icon_width, set_bright_icons,
};

/// A compact tool button of a module's lower toolbar (face per [`button_fill`], U-12).
/// Its rectangle is the tour anchor `tool:<text>` (X-1).
pub fn tool(ui: &mut egui::Ui, enabled: bool, text: &str, tip: &str) -> egui::Response {
    let bright = bright_icons(ui.ctx());
    let mut label = egui::RichText::new(text).monospace();
    if bright && enabled {
        label = label.color(ui.visuals().strong_text_color());
    }
    let mut button = egui::Button::new(label);
    if bright {
        // A fixed face; hovering still shows the hovered frame.
        button = button
            .fill(button_fill(ui.visuals(), false, true))
            .stroke(button_outline(ui.visuals(), true));
    }
    let r = ui
        .add_enabled(enabled, button.min_size(Vec2::new(26.0, 20.0)))
        .on_hover_text(tip)
        .on_disabled_hover_text(tip);
    if crate::tour::active(ui.ctx()) {
        crate::tour::anchor(ui, &format!("tool:{text}"), r.rect);
    }
    r
}

/// Numeric text field that commits when Enter is pressed (and, unless `enter_only`, when it
/// loses focus); a value that does not parse is reverted. Accepts `,` as the decimal mark.
/// Returns `true` when `value` changed.
pub fn num_field(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    value: &mut f64,
    fmt: impl Fn(f64) -> String,
    width: f32,
    enter_only: bool,
) -> (bool, egui::Response) {
    num_field_with(ui, id, value, fmt, parse_num, width, enter_only, true)
}

/// [`num_field`] with its own parser and an optional frame.
#[allow(clippy::too_many_arguments)]
pub fn num_field_with(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    value: &mut f64,
    fmt: impl Fn(f64) -> String,
    parse: impl Fn(&str) -> Option<f64>,
    width: f32,
    enter_only: bool,
    frame: bool,
) -> (bool, egui::Response) {
    let id = egui::Id::unique(id);
    let mut text: String = ui
        .data_mut(|d| d.get_temp::<String>(id.with("txt")))
        .unwrap_or_else(|| fmt(*value));
    // Never cut the value off: widen the field to its text (e.g. "12000.00367").
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let text_w = ui
        .painter()
        .layout_no_wrap(text.clone(), font, egui::Color32::WHITE)
        .size()
        .x;
    let width = width.max(text_w + 2.0 * ui.spacing().button_padding.x + 4.0);
    let mut te = egui::TextEdit::singleline(&mut text)
        .id(id)
        .desired_width(width)
        .font(egui::TextStyle::Monospace);
    if !frame {
        te = te.frame(egui::Frame::NONE);
    }
    let r = ui.add(te);
    let mut changed = false;
    let seed_id = id.with("seed");
    if r.has_focus() {
        // Focus gained: a plain-number display that rounds the value is replaced by the value
        // with full precision (`{}` round-trips an f64); other forms (VMW's TS
        // `S:mmm.uuu.nnn`) stay as they are. The text is the seed. Leaving the field
        // without editing commits nothing, so the rounded display never rounds the stored
        // value (U-16).
        if ui.data_mut(|d| d.get_temp::<String>(seed_id)).is_none() {
            let shown = fmt(*value);
            let seed = if text == shown {
                if parse_num(&shown).is_some() && parse(&shown) != Some(*value) {
                    text = full_precision(*value);
                }
                text.clone()
            } else {
                // Typed into on the very frame it got the focus: the typing commits.
                shown
            };
            ui.data_mut(|d| d.insert_temp(seed_id, seed));
        }
        ui.data_mut(|d| d.insert_temp(id.with("txt"), text.clone()));
    } else {
        let seed = ui.data_mut(|d| d.get_temp::<String>(seed_id));
        if r.lost_focus()
            && (!enter_only || ui.input(|i| i.key_pressed(egui::Key::Enter)))
            // Esc reverts the edit.
            && !ui.input(|i| i.key_pressed(egui::Key::Escape))
            // Only text that was edited in this focus commits (egui may report the focus
            // loss on a second frame too, when the field shows the rounded display again).
            && seed.is_some_and(|s| s.trim() != text.trim())
            && let Some(v) = parse(&text)
            && v != *value
        {
            *value = v;
            changed = true;
        }
        ui.data_mut(|d| {
            d.remove::<String>(id.with("txt"));
            d.remove::<String>(seed_id);
        });
    }
    (changed, r)
}

/// `v` with every digit it has: Rust's shortest text that parses back to the same `f64`.
fn full_precision(v: f64) -> String {
    format!("{v}")
}

/// An editable combo in one control (SA's `LPF` box): a text field (Enter or focus loss
/// commits) and a ▼ button that opens `list`, where the caller sets `value` from presets.
/// Returns `true` when `value` changed.
pub fn edit_combo(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    value: &mut f64,
    fmt: impl Fn(f64) -> String,
    width: f32,
    list: impl FnOnce(&mut egui::Ui, &mut f64),
) -> (bool, egui::Response) {
    let before = *value;
    let stroke = ui.visuals().widgets.inactive.bg_stroke;
    let out = egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(stroke)
        .corner_radius(2.0)
        .inner_margin(egui::Margin::symmetric(3, 0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (_, r) = num_field_with(ui, id, value, &fmt, parse_num, width, false, false);
                ui.menu_button(egui::RichText::new("▼").size(10.0), |ui| list(ui, value));
                r
            })
            .inner
        });
    (*value != before, out.inner)
}

/// SA's `TS` field text in VMW's lower row: `S:mmm.uuu.nnn` (`0:125.666.666`).
pub fn ts_field_text(t: f64) -> String {
    let ns = (t.max(0.0) * 1e9).round() as u64;
    format!(
        "{}:{:03}.{:03}.{:03}",
        ns / 1_000_000_000,
        (ns / 1_000_000) % 1000,
        (ns / 1000) % 1000,
        ns % 1000
    )
}

/// Parse [`ts_field_text`] (`S:mmm.uuu.nnn`; a short group counts from the left, "5" =
/// 500) or plain seconds.
pub fn parse_ts(s: &str) -> Option<f64> {
    let s = s.trim();
    let Some((sec, rest)) = s.split_once(':') else {
        return parse_num(s).filter(|v| *v > 0.0);
    };
    let sec: u64 = sec.trim().parse().ok()?;
    let mut ns = sec as f64 * 1e9;
    let mut scale = 1e6;
    for g in rest.split('.') {
        let g = g.trim();
        if g.is_empty() || g.len() > 3 || scale < 1.0 {
            return None;
        }
        let v: u64 = g.parse().ok()?;
        ns += v as f64 * 10f64.powi(3 - g.len() as i32) * scale;
        scale /= 1000.0;
    }
    Some(ns * 1e-9).filter(|v| *v > 0.0)
}

/// Parse a number typed by the user (`,` or `.` as the decimal mark).
pub fn parse_num(s: &str) -> Option<f64> {
    s.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

/// `TS` text of VMW: `SS:mmm.uuu.nnn` (seconds, ms, µs, ns), as in SA (`00:010.000.020`).
pub fn ts_text(t: f64) -> String {
    let ns = (t.max(0.0) * 1e9).round() as u64;
    format!(
        "{:02}:{:03}.{:03}.{:03}",
        ns / 1_000_000_000,
        (ns / 1_000_000) % 1000,
        (ns / 1000) % 1000,
        ns % 1000
    )
}

/// Place value (seconds) of character `k` of [`ts_text`], `None` for separators.
pub fn ts_place(text: &str, k: usize) -> Option<f64> {
    let c = text.as_bytes().get(k)?;
    if !c.is_ascii_digit() {
        return None;
    }
    // Digits after position k (separators excluded) give the power of ten in ns.
    let after = text.as_bytes()[k + 1..]
        .iter()
        .filter(|c| c.is_ascii_digit())
        .count();
    let ns = 10f64.powi(after as i32);
    // The two leading digits are seconds: their ns place is 1e9 · 10^(after−9).
    Some(ns * 1e-9)
}

/// The big `TS` read-out of VMW: a left click on a digit adds one unit of its place, a right
/// click subtracts one (help 6.0.5.21). Returns the new line time when clicked.
pub fn ts_digits(ui: &mut egui::Ui, t: f64, size: f32) -> Option<f64> {
    let text = ts_text(t);
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (k, ch) in text.chars().enumerate() {
            let rt = egui::RichText::new(ch.to_string())
                .monospace()
                .size(size)
                .color(ui.visuals().strong_text_color());
            match ts_place(&text, k) {
                Some(place) => {
                    let r = ui
                        .add(egui::Label::new(rt).sense(Sense::click()))
                        .on_hover_text("Left click: +1 in this digit, right click: −1");
                    if r.clicked() {
                        out = Some(t + place);
                    } else if r.secondary_clicked() {
                        out = Some((t - place).max(1e-9));
                    }
                }
                None => {
                    ui.label(rt);
                }
            }
        }
    });
    out
}

/// A headless egui context driven by synthetic input, for the window tests.
#[cfg(test)]
pub mod harness {
    use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};

    /// Headless context.
    pub struct Harness {
        pub ctx: egui::Context,
        time: f64,
        /// Mouse cursor requested by the last frame.
        pub cursor: egui::CursorIcon,
    }

    impl Harness {
        pub fn new() -> Harness {
            Harness {
                ctx: egui::Context::default(),
                time: 0.0,
                cursor: egui::CursorIcon::Default,
            }
        }

        /// One frame with `events`; `f` draws the UI.
        pub fn frame(&mut self, events: Vec<Event>, f: &mut dyn FnMut(&mut egui::Ui)) {
            self.time += 0.05;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let out = self.ctx.run_ui(input, |ui| f(ui));
            self.cursor = out.platform_output.cursor_icon;
            out.drop_without_applying_deltas();
        }

        /// Click `button` at `pos` (move, press, release: three frames).
        pub fn click(
            &mut self,
            pos: Pos2,
            button: PointerButton,
            f: &mut dyn FnMut(&mut egui::Ui),
        ) {
            self.frame(vec![Event::PointerMoved(pos)], f);
            for pressed in [true, false] {
                self.frame(
                    vec![Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: Modifiers::NONE,
                    }],
                    f,
                );
            }
        }

        /// Type `text`.
        pub fn type_text(&mut self, text: &str, f: &mut dyn FnMut(&mut egui::Ui)) {
            self.frame(vec![Event::Text(text.into())], f);
        }

        /// Press and release a key.
        pub fn key(&mut self, key: egui::Key, f: &mut dyn FnMut(&mut egui::Ui)) {
            for pressed in [true, false] {
                self.frame(
                    vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                    f,
                );
            }
        }

        /// A point with no widget (to take the focus away).
        pub fn nowhere() -> Pos2 {
            pos2(1590.0, 990.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::harness::Harness;
    use super::*;
    use eframe::egui::PointerButton;

    /// U-15: a frequency field fits `-1234567890.12` (14 characters) of its font, monospace
    /// and proportional, framed or not, and grows with the number of characters.
    #[test]
    fn freq_field_fits_fourteen_chars() {
        let mut h = Harness::new();
        let mut checked = 0;
        h.frame(vec![], &mut |ui| {
            let value = "-1234567890.12";
            assert_eq!(value.chars().count(), FREQ_FIELD_CHARS);
            for font in [
                egui::FontId::monospace(13.0),
                egui::TextStyle::Body.resolve(ui.style()),
            ] {
                let text_w = ui
                    .painter()
                    .layout_no_wrap(value.into(), font.clone(), Color32::WHITE)
                    .size()
                    .x;
                let w = text_field_width(ui, &font, FREQ_FIELD_CHARS, false);
                assert!(w >= text_w + 1.0, "{font:?}: {w} < {text_w}");
                let framed = text_field_width(ui, &font, FREQ_FIELD_CHARS, true);
                assert!(framed > w, "{font:?}: framed {framed} <= {w}");
                assert!(text_field_width(ui, &font, FREQ_FIELD_CHARS + 2, false) > w);
                // A real width, not the fallback guess: 14 digits of a 13 pt font are wider
                // than the old 64 pt compact field and narrower than 14 em.
                assert!(w > 64.0 && w < 14.0 * font.size, "{font:?}: {w}");
                checked += 1;
            }
        });
        assert_eq!(checked, 2);
    }

    /// Enter commits; a focus loss commits only without `enter_only` (FSK BR: Enter only).
    #[test]
    fn num_field_commits_on_enter_and_focus_loss() {
        for (enter_only, by_enter, want) in [
            (true, true, 42.0),
            (true, false, 0.0),
            (false, false, 42.0),
            (false, true, 42.0),
        ] {
            let mut h = Harness::new();
            let mut v = 0.0;
            let rect = std::cell::Cell::new(Rect::NOTHING);
            let mut changed = false;
            let mut f = |ui: &mut egui::Ui| {
                let fmt = |x: f64| {
                    if x == 0.0 {
                        String::new()
                    } else {
                        x.to_string()
                    }
                };
                let (c, r) = num_field(ui, "nf", &mut v, fmt, 80.0, enter_only);
                changed |= c;
                rect.set(r.rect);
            };
            h.frame(Vec::new(), &mut f);
            let at = rect.get().center();
            h.click(at, PointerButton::Primary, &mut f);
            h.type_text("42", &mut f);
            if by_enter {
                h.key(egui::Key::Enter, &mut f);
            } else {
                h.click(Harness::nowhere(), PointerButton::Primary, &mut f);
            }
            h.frame(Vec::new(), &mut f);
            assert_eq!(v, want, "enter_only {enter_only}, by Enter {by_enter}");
            assert_eq!(changed, want != 0.0);
        }
    }

    /// U-16: leaving a field without editing (click away, Enter, Esc) never rounds the value
    /// to its display; on focus the field shows every digit; an edit still commits.
    #[test]
    fn num_field_unedited_keeps_full_precision() {
        for leave in ["click", "enter", "escape", "edit", "edit+escape"] {
            let mut h = Harness::new();
            let mut v = 33.333_333;
            let rect = std::cell::Cell::new(Rect::NOTHING);
            let mut changed = false;
            let mut f = |ui: &mut egui::Ui| {
                let fmt = |x: f64| format!("{x:.3}");
                let (c, r) = num_field(ui, "nfp", &mut v, fmt, 80.0, false);
                changed |= c;
                rect.set(r.rect);
            };
            h.frame(Vec::new(), &mut f);
            let at = rect.get().center();
            h.click(at, PointerButton::Primary, &mut f);
            h.frame(Vec::new(), &mut f);
            let shown = h
                .ctx
                .data_mut(|d| d.get_temp::<String>(egui::Id::unique("nfp").with("txt")));
            assert_eq!(shown.as_deref(), Some("33.333333"), "{leave}");
            match leave {
                "click" => h.click(Harness::nowhere(), PointerButton::Primary, &mut f),
                "enter" => h.key(egui::Key::Enter, &mut f),
                "escape" => h.key(egui::Key::Escape, &mut f),
                _ => {
                    h.key(egui::Key::End, &mut f);
                    h.key(egui::Key::Backspace, &mut f);
                    let k = if leave == "edit" {
                        egui::Key::Enter
                    } else {
                        egui::Key::Escape
                    };
                    h.key(k, &mut f);
                }
            }
            h.frame(Vec::new(), &mut f);
            if leave == "edit" {
                assert_eq!(v, 33.33333, "{leave}");
                assert!(changed, "{leave}");
            } else {
                assert_eq!(v, 33.333_333, "{leave}");
                assert!(!changed, "{leave}");
            }
        }
    }

    /// U-16: a display that is not a plain number (VMW's TS `S:mmm.uuu.nnn`) keeps its form
    /// on focus, and leaving it without editing keeps the period.
    #[test]
    fn num_field_keeps_non_numeric_display() {
        let mut h = Harness::new();
        let period = 0.125_666_666_666_666_68;
        let mut v = period;
        let rect = std::cell::Cell::new(Rect::NOTHING);
        let mut changed = false;
        let mut f = |ui: &mut egui::Ui| {
            let (c, r) =
                num_field_with(ui, "ts", &mut v, ts_field_text, parse_ts, 80.0, false, true);
            changed |= c;
            rect.set(r.rect);
        };
        h.frame(Vec::new(), &mut f);
        let at = rect.get().center();
        h.click(at, PointerButton::Primary, &mut f);
        h.frame(Vec::new(), &mut f);
        let shown = h
            .ctx
            .data_mut(|d| d.get_temp::<String>(egui::Id::unique("ts").with("txt")));
        assert_eq!(shown.as_deref(), Some("0:125.666.667"));
        h.click(Harness::nowhere(), PointerButton::Primary, &mut f);
        h.frame(Vec::new(), &mut f);
        assert_eq!(v, period);
        assert!(!changed);
    }

    /// A click on the thumb does not page; a click on the track does.
    #[test]
    fn thumb_click_does_not_page() {
        let mut h = Harness::new();
        let mut pos = 0.0;
        let rect = Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(400.0, BAR));
        let mut f = |ui: &mut egui::Ui| {
            scroll_bar_at(ui, "sb", rect, true, &mut pos, 10.0, 100.0);
        };
        h.frame(Vec::new(), &mut f);
        // Thumb at the left end of the track (pos 0): 10 % of 372 px.
        h.click(
            egui::pos2(100.0 + BAR + 5.0, 107.0),
            PointerButton::Primary,
            &mut f,
        );
        h.frame(Vec::new(), &mut f);
        assert_eq!(pos, 0.0, "thumb click");
        let mut f = |ui: &mut egui::Ui| {
            scroll_bar_at(ui, "sb", rect, true, &mut pos, 10.0, 100.0);
        };
        h.click(egui::pos2(400.0, 107.0), PointerButton::Primary, &mut f);
        assert_eq!(pos, 10.0, "track click pages");
    }

    /// U-6: the thumb is at least THUMB_MIN long and always inside the track.
    #[test]
    fn thumb_min_length_inside_the_track() {
        assert_eq!(thumb_span(400.0, 0.5, 0.0), (200.0, 0.0));
        assert_eq!(thumb_span(400.0, 0.5, 1.0), (200.0, 200.0));
        // A tiny page: 18 points, at the end the thumb ends at the track's end.
        let (th, off) = thumb_span(400.0, 1e-6, 1.0);
        assert_eq!(th, THUMB_MIN);
        assert_eq!(off + th, 400.0);
        // A track shorter than the minimum: the whole track.
        assert_eq!(thumb_span(10.0, 0.01, 0.5), (10.0, 0.0));
        assert_eq!(thumb_span(400.0, f64::NAN, f64::NAN), (400.0, 0.0));
    }

    #[test]
    fn ts_field_format() {
        assert_eq!(ts_field_text(0.125_666_666), "0:125.666.666");
        assert!((parse_ts("0:125.666.666").unwrap() - 0.125_666_666).abs() < 1e-15);
        assert!((parse_ts("1:5").unwrap() - 1.5).abs() < 1e-12);
        assert_eq!(parse_ts("0.25"), Some(0.25));
        assert_eq!(parse_ts("0:1234"), None);
        assert_eq!(parse_ts("0:000.000.000"), None);
    }

    #[test]
    fn ts_text_and_places() {
        let t = 0.010_000_020;
        let s = ts_text(t);
        assert_eq!(s, "00:010.000.020");
        // Last digit = 1 ns, the "1" of 010 = 1e-2 s, the second seconds digit = 1 s.
        assert_eq!(ts_place(&s, s.len() - 1), Some(1e-9));
        assert!((ts_place(&s, 4).unwrap() - 1e-2).abs() < 1e-15);
        assert!((ts_place(&s, 1).unwrap() - 1.0).abs() < 1e-12);
        assert_eq!(ts_place(&s, 2), None);
        assert_eq!(ts_text(0.125_666_666), "00:125.666.666");
    }

    #[test]
    fn numbers_accept_a_comma() {
        assert_eq!(parse_num(" 1199,90139 "), Some(1199.90139));
        assert_eq!(parse_num("x"), None);
    }

    fn luma(c: Color32) -> f32 {
        0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32
    }

    fn chroma(c: Color32) -> u8 {
        c.r().max(c.g()).max(c.b()) - c.r().min(c.g()).min(c.b())
    }

    /// U-12: Bright icons give a lighter button face and brighter drawing in both themes;
    /// off, the theme's own colours are used unchanged; disabled icons stay grey and differ
    /// from the face.
    #[test]
    fn bright_icons_change_the_button_colours() {
        let blue = Color32::from_rgb(70, 130, 255);
        for v in [egui::Visuals::dark(), egui::Visuals::light()] {
            let dark = v.dark_mode;
            for hovered in [false, true] {
                let plain = button_fill(&v, hovered, false);
                let bright = button_fill(&v, hovered, true);
                assert!(
                    luma(bright) > luma(plain) + 5.0,
                    "dark {dark} hovered {hovered}: {plain:?} → {bright:?}"
                );
            }
            assert_eq!(
                button_fill(&v, false, false),
                v.widgets.inactive.weak_bg_fill
            );
            assert_eq!(icon_ink(blue, dark, true, false), blue, "off: unchanged");
            let ink = icon_ink(blue, dark, true, true);
            assert_ne!(ink, blue);
            if dark {
                assert!(luma(ink) > luma(blue) + 10.0, "dark: lighter {ink:?}");
            } else {
                assert!(chroma(ink) >= chroma(blue), "light: as vivid {ink:?}");
                assert!(luma(ink) < luma(Color32::WHITE) - 60.0, "readable on white");
            }
            // Disabled: grey, clearly apart from the face with and without Bright icons.
            for bright in [false, true] {
                let off = icon_ink(blue, dark, false, bright);
                assert_eq!(chroma(off), 0);
                let face = button_fill(&v, false, bright);
                assert!(
                    (luma(off) - luma(face)).abs() > 25.0,
                    "dark {dark} bright {bright}: {off:?} on {face:?}"
                );
            }
            if dark {
                // With Bright icons also clearly apart from the enabled neutral grey.
                let off = icon_ink(blue, dark, false, true);
                let grey = icon_ink(Color32::from_gray(190), dark, true, true);
                assert!(luma(grey) - luma(off) > 50.0, "{off:?} vs {grey:?}");
            }
            let off = icon_ink(blue, dark, false, false);
            // Light theme: disabled is lighter than enabled ink (it used to be darker).
            if !dark {
                assert!(luma(off) > luma(blue));
            }
        }
        for v in [egui::Visuals::dark(), egui::Visuals::light()] {
            assert_eq!(button_outline(&v, false), Stroke::NONE);
            assert!(button_outline(&v, true).width > 0.0);
        }
        assert!(icon_width(1.6, true) > icon_width(1.6, false));
        assert_eq!(icon_width(1.6, false), 1.6);
        let ctx = egui::Context::default();
        assert!(!bright_icons(&ctx));
        set_bright_icons(&ctx, true);
        assert!(bright_icons(&ctx));
    }

    /// U-12: Bright icons never turn a coloured icon grey: every colour the icons use keeps
    /// its dominant channel and well over half its chroma, in both themes. (To reach 3:1 on
    /// the dark face, dark colours are lightened, which costs chroma: the OFDM frame navy,
    /// the darkest, keeps about 70 %.)
    #[test]
    fn bright_icons_keep_the_icon_colours() {
        for c in [
            Color32::from_rgb(70, 130, 255),
            Color32::from_rgb(235, 55, 50),
            Color32::from_rgb(70, 90, 210),
            Color32::from_rgb(40, 80, 200),
            Color32::from_rgb(230, 70, 60),
            Color32::from_rgb(70, 200, 90),
            Color32::from_rgb(250, 210, 60),
            Color32::from_rgb(90, 200, 255),
            Color32::from_rgb(250, 150, 50),
            Color32::from_rgb(200, 120, 255),
            Color32::from_rgb(60, 190, 120),
        ] {
            for dark in [true, false] {
                let b = icon_ink(c, dark, true, true);
                let top = |c: Color32| {
                    let v = [c.r(), c.g(), c.b()];
                    (0..3).max_by_key(|&i| v[i]).unwrap()
                };
                assert_eq!(top(b), top(c), "dark {dark}: {c:?} → {b:?}");
                assert!(
                    chroma(b) as f32 >= chroma(c) as f32 * 0.6,
                    "dark {dark}: {c:?} → {b:?} lost colour"
                );
            }
        }
    }

    /// U-12: plot colours designed for a dark plot stay as they are in the dark theme and
    /// become dark enough for the white plot of the light theme (same hue, faint overlays
    /// more opaque).
    #[test]
    fn plot_ink_is_readable_on_white() {
        let (dark, light) = (egui::Visuals::dark(), egui::Visuals::light());
        for c in [
            Color32::YELLOW,
            Color32::WHITE,
            Color32::from_rgb(90, 200, 255),
            Color32::from_rgb(255, 110, 255),
        ] {
            assert_eq!(plot_ink(&dark, c), c);
            let l = plot_ink(&light, c);
            assert!(luma(l) <= 121.0, "{c:?} → {l:?}");
            // Hue kept: the order of the channels does not change.
            let ord = |c: Color32| {
                let mut v = [(c.r(), 0), (c.g(), 1), (c.b(), 2)];
                v.sort();
                v.map(|x| x.1)
            };
            if chroma(c) > 0 {
                assert_eq!(ord(l)[2], ord(c)[2], "{c:?} → {l:?}");
            }
        }
        // Already dark colours stay; faint overlays get more opaque.
        let navy = Color32::from_rgb(40, 60, 120);
        assert_eq!(plot_ink(&light, navy), navy);
        let faint = Color32::from_rgba_unmultiplied(80, 230, 80, 40);
        assert!(plot_ink(&light, faint).a() >= 70);
    }

    /// A row of `n` 40-point buttons in a `w`-point-wide column at (100, 100), the U-22 row
    /// helper, then a label under it. Returns the helper's output (inner: the first button's
    /// rectangle) and the label's rectangle.
    fn u22_row(ui: &mut egui::Ui, w: f32, n: usize) -> (ScrollRow<Rect>, Rect) {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_size(
                    egui::pos2(100.0, 100.0),
                    egui::vec2(w, 300.0),
                ))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let out = scroll_row(&mut child, egui::Id::unique("u22_row"), |ui| {
            ui.horizontal(|ui| {
                let mut first = Rect::NOTHING;
                for k in 0..n {
                    let r = ui.add_sized([40.0, 24.0], egui::Button::new(format!("{k}")));
                    if k == 0 {
                        first = r.rect;
                    }
                }
                first
            })
            .inner
        });
        let next = child.label("next").rect;
        (out, next)
    }

    /// One frame of [`u22_row`]: (bar, row, first button, next widget).
    fn u22_frame(
        h: &mut Harness,
        events: Vec<egui::Event>,
        w: f32,
        n: usize,
    ) -> (Option<Rect>, Rect, Rect, Rect) {
        let mut got = None;
        h.frame(events, &mut |ui| {
            let (o, next) = u22_row(ui, w, n);
            got = Some((o.bar, o.row, o.inner, next));
        });
        got.unwrap()
    }

    /// U-22: a row that fits draws no scroll bar and takes no extra height.
    #[test]
    fn u22_row_that_fits_has_no_bar() {
        let mut h = Harness::new();
        for _ in 0..3 {
            let (bar, row, first, next) = u22_frame(&mut h, Vec::new(), 800.0, 10);
            assert!(bar.is_none());
            assert!((row.height() - 24.0).abs() < 0.5, "{row:?}");
            assert!(first.is_positive());
            // The next widget follows the row directly.
            assert!(next.top() - row.bottom() < 10.0, "{row:?} {next:?}");
        }
    }

    /// U-22: a row wider than the space gets the classic bar below the icons, as wide as the
    /// row, BAR points high; the next widget comes after the bar.
    #[test]
    fn u22_overflow_bar_is_below_the_icons() {
        let mut h = Harness::new();
        for _ in 0..3 {
            let (bar, row, first, next) = u22_frame(&mut h, Vec::new(), 300.0, 20);
            let bar = bar.expect("the row overflows: a bar is shown");
            assert!(
                bar.top() >= row.bottom(),
                "bar {bar:?} overlaps the row {row:?}"
            );
            assert!(
                bar.top() >= first.bottom(),
                "bar {bar:?} overlaps an icon {first:?}"
            );
            assert_eq!(bar.height(), BAR);
            assert!((bar.left() - row.left()).abs() < 0.5);
            assert!((bar.width() - row.width()).abs() < 0.5);
            assert!((row.width() - 300.0).abs() < 0.5, "{row:?}");
            assert!(next.top() >= bar.bottom(), "{next:?} under {bar:?}");
        }
    }

    /// U-22: an overflow at the boundary (under a point) shows no bar; the bar stays while
    /// the row still overflows once it was shown (no blinking at the boundary).
    #[test]
    fn u22_boundary_hysteresis() {
        let mut h = Harness::new();
        // Content width of 7 buttons: 7·40 + 6·spacing.
        let content = 7.0 * 40.0 + 6.0 * egui::Style::default().spacing.item_spacing.x;
        for _ in 0..3 {
            assert!(u22_frame(&mut h, Vec::new(), content - 0.5, 7).0.is_none());
        }
        for _ in 0..3 {
            assert!(u22_frame(&mut h, Vec::new(), content - 5.0, 7).0.is_some());
        }
        for _ in 0..3 {
            assert!(u22_frame(&mut h, Vec::new(), content - 0.5, 7).0.is_some());
        }
        for _ in 0..3 {
            assert!(u22_frame(&mut h, Vec::new(), content + 5.0, 7).0.is_none());
        }
    }

    /// U-22: the bar's arrow and the wheel scroll the row sideways.
    #[test]
    fn u22_bar_and_wheel_scroll_the_row() {
        let mut h = Harness::new();
        let (bar, _, first0, _) = u22_frame(&mut h, Vec::new(), 300.0, 20);
        let bar = bar.unwrap();
        let arrow = egui::pos2(bar.right() - BAR / 2.0, bar.center().y);
        let mut f = |ui: &mut egui::Ui| {
            u22_row(ui, 300.0, 20);
        };
        h.click(arrow, PointerButton::Primary, &mut f);
        let mut first1 = first0;
        for _ in 0..3 {
            first1 = u22_frame(&mut h, Vec::new(), 300.0, 20).2;
        }
        assert!(
            first1.left() < first0.left() - 1.0,
            "{first0:?} -> {first1:?}"
        );
        // A sideways wheel / trackpad swipe over the icons scrolls the row too.
        let p = egui::pos2(200.0, first1.center().y);
        let wheel = vec![
            egui::Event::PointerMoved(p),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(-120.0, 0.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        u22_frame(&mut h, wheel, 300.0, 20);
        let mut first2 = first1;
        for _ in 0..30 {
            first2 = u22_frame(&mut h, Vec::new(), 300.0, 20).2;
        }
        assert!(
            first2.left() < first1.left() - 1.0,
            "{first1:?} -> {first2:?}"
        );
    }

    /// U-22: the bar is drawn in the program's style: the track in the theme's colour and the
    /// light-green thumb, on the light and the dark theme.
    #[test]
    fn u22_bar_uses_the_themed_style() {
        for dark in [false, true] {
            let visuals = if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            };
            let ctx = egui::Context::default();
            ctx.set_visuals(visuals.clone());
            let mut bar = None;
            let mut shapes = Vec::new();
            for k in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 800.0),
                    )),
                    time: Some(0.05 * f64::from(k)),
                    ..Default::default()
                };
                let out = ctx.run_ui(input, |ui| {
                    bar = u22_row(ui, 300.0, 20).0.bar;
                });
                shapes = out.shapes.clone();
                out.drop_without_applying_deltas();
            }
            let bar = bar.unwrap();
            let fills: Vec<(Rect, Color32)> = shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Rect(r) => Some((r.rect, r.fill)),
                    _ => None,
                })
                .collect();
            assert!(
                fills
                    .iter()
                    .any(|&(r, c)| r == bar && c == track_color(&visuals)),
                "dark {dark}: no themed track at {bar:?}"
            );
            assert!(
                fills
                    .iter()
                    .any(|&(r, c)| bar.contains_rect(r) && c == THUMB_FILL),
                "dark {dark}: no light-green thumb"
            );
        }
    }

    /// U-22 review: a click on the bar's arrow while the row is still animating towards a
    /// smooth-scroll target is not lost (the bar's position wins, the animation stops).
    #[test]
    fn u22_bar_click_wins_over_a_running_scroll_animation() {
        let mut h = Harness::new();
        let kick = std::cell::Cell::new(false);
        let first = std::cell::Cell::new(Rect::NOTHING);
        let bar = std::cell::Cell::new(None);
        let mut f = |ui: &mut egui::Ui| {
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_size(
                        egui::pos2(100.0, 100.0),
                        egui::vec2(300.0, 300.0),
                    ))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            let out = scroll_row(&mut child, egui::Id::unique("u22_anim"), |ui| {
                if kick.replace(false) {
                    // A 2-second smooth scroll by 1000 points to the right.
                    ui.scroll_with_delta_animation(
                        Vec2::new(-1000.0, 0.0),
                        egui::style::ScrollAnimation::new(1000.0, egui::Rangef::new(2.0, 2.0)),
                    );
                }
                ui.horizontal(|ui| {
                    for k in 0..200 {
                        let r = ui.add_sized([40.0, 24.0], egui::Button::new(format!("{k}")));
                        if k == 0 {
                            first.set(r.rect);
                        }
                    }
                });
            });
            bar.set(out.bar);
        };
        h.frame(Vec::new(), &mut f);
        h.frame(Vec::new(), &mut f);
        let x0 = first.get().left();
        kick.set(true);
        h.frame(Vec::new(), &mut f);
        let b = bar.get().unwrap();
        let arrow = egui::pos2(b.right() - BAR / 2.0, b.center().y);
        h.click(arrow, PointerButton::Primary, &mut f);
        // Well past the end of the animation.
        for _ in 0..60 {
            h.frame(Vec::new(), &mut f);
        }
        let moved = x0 - first.get().left();
        assert!(moved > 1.0, "the click scrolled: {moved}");
        assert!(
            moved < 500.0,
            "the animation went on to its target after the click: {moved}"
        );
    }
}
