//! Inline content as one paragraph: text with styled byte ranges, ready for a shaper.

use sheet_css::color::Rgba;
use sheet_css::style::{ComputedStyle, TextAlign, TextTransform, WhiteSpace};

#[derive(Clone, Debug, PartialEq)]
pub struct TextBase {
    pub size: f32,
    pub weight: f32,
    pub family: String,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub italic: bool,
    pub color: Rgba,
}

impl TextBase {
    pub fn from_style(s: &ComputedStyle) -> TextBase {
        TextBase {
            size: s.font_size,
            weight: s.font_weight,
            family: s.font_family.clone(),
            line_height: s.line_height_px(),
            letter_spacing: s.letter_spacing,
            italic: s.italic,
            color: s.color,
        }
    }
}

/// A byte range styled unlike the paragraph's base.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextSpan {
    pub start: usize,
    pub end: usize,
    pub size: Option<f32>,
    pub weight: Option<f32>,
    pub color: Option<Rgba>,
    pub italic: bool,
    pub underline: Option<Rgba>,
    pub background: Option<Rgba>,
    pub mono: bool,
    /// The node the range came from, for hit testing text back to its layer.
    pub node: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub text: String,
    pub base: TextBase,
    pub spans: Vec<TextSpan>,
    pub align: TextAlign,
    pub wrap: bool,
    pub ellipsis: bool,
    pub line_clamp: Option<u32>,
    pub underline: bool,
    pub line_through: bool,
}

impl TextRun {
    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }
}

pub fn transform(text: &str, t: TextTransform) -> String {
    match t {
        TextTransform::None => text.to_owned(),
        TextTransform::Upper => text.to_uppercase(),
        TextTransform::Lower => text.to_lowercase(),
        TextTransform::Capitalize => {
            let mut out = String::with_capacity(text.len());
            let mut start = true;
            for c in text.chars() {
                if start && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                    start = false;
                } else {
                    out.push(c);
                    if c.is_whitespace() {
                        start = true;
                    }
                }
            }
            out
        }
    }
}

/// Builds a paragraph piece by piece, collapsing white space across pieces as CSS does.
pub struct RunBuilder {
    run: TextRun,
    pending_space: bool,
    base_style: ComputedStyle,
}

fn is_mono(family: &str) -> bool {
    let f = family.to_ascii_lowercase();
    f.starts_with("monospace") || f.starts_with("ui-monospace") || f.contains("mono\"") || f.contains("mono'") || f.contains("courier") || f.contains("menlo")
}

impl RunBuilder {
    pub fn new(container: &ComputedStyle) -> RunBuilder {
        RunBuilder {
            run: TextRun {
                text: String::new(),
                base: TextBase::from_style(container),
                spans: Vec::new(),
                align: container.text_align,
                wrap: !matches!(container.white_space, WhiteSpace::NoWrap | WhiteSpace::Pre),
                ellipsis: container.text_overflow_ellipsis,
                line_clamp: container.line_clamp,
                underline: container.underline,
                line_through: container.line_through,
            },
            pending_space: false,
            base_style: container.clone(),
        }
    }

    /// Appends `text` as styled by `style` (the text's parent element), from `node`.
    pub fn push(&mut self, text: &str, style: &ComputedStyle, node: Option<&str>) {
        let text = transform(text, style.text_transform);
        let start = self.run.text.len();
        match style.white_space {
            WhiteSpace::Pre | WhiteSpace::PreWrap => {
                if self.pending_space {
                    self.run.text.push(' ');
                    self.pending_space = false;
                }
                self.run.text.push_str(&text);
            }
            ws => {
                let keep_newlines = ws == WhiteSpace::PreLine;
                for c in text.chars() {
                    if keep_newlines && c == '\n' {
                        self.pending_space = false;
                        self.run.text.push('\n');
                    } else if c.is_whitespace() {
                        if !self.run.text.is_empty() && !self.run.text.ends_with('\n') {
                            self.pending_space = true;
                        }
                    } else {
                        if self.pending_space {
                            self.run.text.push(' ');
                            self.pending_space = false;
                        }
                        self.run.text.push(c);
                    }
                }
            }
        }
        let end = self.run.text.len();
        if end > start {
            self.span(start, end, style, node);
        }
    }

    /// A forced break (`<br>`).
    pub fn line_break(&mut self) {
        self.pending_space = false;
        self.run.text.push('\n');
    }

    fn span(&mut self, start: usize, end: usize, s: &ComputedStyle, node: Option<&str>) {
        let b = &self.base_style;
        let mut span = TextSpan { start, end, node: node.map(str::to_owned), ..Default::default() };
        let mut differs = node.is_some();
        if (s.font_size - b.font_size).abs() > 0.01 {
            span.size = Some(s.font_size);
            differs = true;
        }
        if (s.font_weight - b.font_weight).abs() > 0.5 {
            span.weight = Some(s.font_weight);
            differs = true;
        }
        if s.color != b.color {
            span.color = Some(s.color);
            differs = true;
        }
        if s.italic != b.italic {
            span.italic = s.italic;
            differs = true;
        }
        if s.underline && !b.underline {
            span.underline = Some(s.color);
            differs = true;
        }
        if s.background_color.is_visible() {
            span.background = Some(s.background_color);
            differs = true;
        }
        if s.font_family != b.font_family && is_mono(&s.font_family) && !is_mono(&b.font_family) {
            span.mono = true;
            differs = true;
        }
        if differs {
            self.run.spans.push(span);
        }
    }

    pub fn finish(mut self) -> TextRun {
        // Trailing collapsible space hangs and takes no room.
        self.pending_space = false;
        if !matches!(self.base_style.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap) {
            while self.run.text.ends_with(' ') {
                self.run.text.pop();
            }
            let len = self.run.text.len();
            for s in &mut self.run.spans {
                s.end = s.end.min(len);
                s.start = s.start.min(s.end);
            }
            self.run.spans.retain(|s| s.end > s.start);
        }
        self.run
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapses_white_space_across_pieces() {
        let base = ComputedStyle::root();
        let mut bold = base.inherit();
        bold.font_weight = 700.0;
        let mut b = RunBuilder::new(&base);
        b.push("  Hello  \n ", &base, None);
        b.push(" world", &bold, Some("b"));
        b.push("!  ", &base, None);
        let run = b.finish();
        assert_eq!(run.text, "Hello world!");
        assert_eq!(run.spans.len(), 1);
        assert_eq!(&run.text[run.spans[0].start..run.spans[0].end], " world");
        assert_eq!(run.spans[0].weight, Some(700.0));
    }

    #[test]
    fn transforms_case() {
        assert_eq!(transform("hello there", TextTransform::Capitalize), "Hello There");
        assert_eq!(transform("ab", TextTransform::Upper), "AB");
    }
}
