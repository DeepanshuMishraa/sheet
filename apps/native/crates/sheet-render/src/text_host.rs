//! Layout's text and image questions, answered by Rune's shaper.

use std::collections::HashMap;
use std::sync::Mutex;

use rune::text::Span;
use rune::{Color, Family, TextStyle};
use sheet_css::Rgba;
use sheet_layout::{Host, TextRun};

/// CSS colour (straight sRGB) → Rune colour (linear sRGB).
pub fn color(c: Rgba) -> Color {
    use rune::color::srgb_decode;
    Color { r: srgb_decode(c.r.clamp(0.0, 1.0)), g: srgb_decode(c.g.clamp(0.0, 1.0)), b: srgb_decode(c.b.clamp(0.0, 1.0)), a: c.a.clamp(0.0, 1.0) }
}

/// Families are `&'static str` in Rune; designs use a handful, so each name is leaked once.
fn intern(name: &str) -> &'static str {
    static NAMES: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);
    let mut guard = match NAMES.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(s) = map.get(name) {
        return s;
    }
    let leaked: &'static str = Box::leak(name.to_owned().into_boxed_str());
    map.insert(name.to_owned(), leaked);
    leaked
}

/// A CSS `font-family` list → Rune's family: generic names to Rune's slots, the rest by name.
pub fn family(css: &str) -> Family {
    let mut named = Vec::new();
    for part in css.split(',') {
        let p = part.trim().trim_matches(['"', '\'']).trim();
        match p.to_ascii_lowercase().as_str() {
            "" => {}
            "monospace" | "ui-monospace" | "sfmono-regular" | "menlo" | "monaco" | "consolas" => {
                return if named.is_empty() { Family::SystemMono } else { Family::Named(intern(&named.join(", "))) };
            }
            "sans-serif" | "system-ui" | "-apple-system" | "blinkmacsystemfont" | "ui-sans-serif" => {
                return if named.is_empty() { Family::Sans } else { Family::Named(intern(&named.join(", "))) };
            }
            _ => named.push(p.to_owned()),
        }
    }
    if named.is_empty() { Family::Sans } else { Family::Named(intern(&named.join(", "))) }
}

pub fn style(run: &TextRun) -> TextStyle {
    let b = &run.base;
    let mut s = TextStyle::new(b.size.max(1.0), b.weight).family(family(&b.family)).lh(b.line_height.max(1.0)).tracking(b.letter_spacing);
    if b.italic {
        s = s.italic();
    }
    s
}

pub fn spans(run: &TextRun) -> Vec<Span> {
    run.spans
        .iter()
        .map(|s| {
            let mut out = Span::new(s.start, s.end);
            out.size = s.size;
            out.weight = s.weight;
            out.color = s.color.map(color);
            out.italic = s.italic;
            out.mono = s.mono;
            out.underline = s.underline.map(color);
            out
        })
        .collect()
}

/// The boxed inline elements as Rune draws them, by byte range.
pub fn span_boxes(run: &TextRun) -> Vec<(std::ops::Range<usize>, rune::text::SpanBox)> {
    run.boxes
        .iter()
        .map(|b| {
            let mut sb = rune::text::SpanBox::new().pad_x(b.pad_left, b.pad_right).corners(b.radius);
            if let Some(bg) = b.background {
                sb = sb.bg(color(bg));
            }
            if let Some((c, w)) = b.border {
                sb = sb.border(color(c), w);
            }
            (b.start..b.end, sb)
        })
        .collect()
}

/// Zero-height slots as wide as each box's padding, at its edges, for measuring.
fn pad_slots(run: &TextRun) -> Vec<(usize, rune::text::InlineBox)> {
    let mut slots = Vec::new();
    for b in &run.boxes {
        if b.pad_left > 0.0 {
            slots.push((b.start, rune::text::InlineBox::new(b.pad_left, 0.0)));
        }
        if b.pad_right > 0.0 {
            slots.push((b.end, rune::text::InlineBox::new(b.pad_right, 0.0)));
        }
    }
    slots
}

/// Rune's measurement with no window: the same shaping the frame will draw with.
pub struct RuneHost<'a> {
    pub images: &'a dyn Fn(&str) -> Option<(f32, f32)>,
}

impl Host for RuneHost<'_> {
    fn measure_text(&mut self, run: &TextRun, max_width: Option<f32>) -> (f32, f32) {
        // A boxed inline element's horizontal padding is room in the line. Rune lays a
        // `SpanBox`'s padding out but measures only fixed slots, so each pad is measured as a
        // zero-height slot at the box's edge: the same width, in the same place.
        let slots = pad_slots(run);
        let (w, h) = if slots.is_empty() {
            rune::text::measure(&run.text, &spans(run), style(run), max_width)
        } else {
            rune::text::measure_inline(&run.text, &spans(run), &slots, style(run), max_width)
        };
        // A CSS line box is the line height even when the font's own extent is smaller.
        let lines = (h / style(run).line_px()).round().max(1.0);
        (w, h.max(lines * run.base.line_height))
    }
    fn image_size(&mut self, src: &str) -> Option<(f32, f32)> {
        (self.images)(src)
    }
}
