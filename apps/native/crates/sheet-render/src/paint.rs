//! Laid-out boxes → Rune elements: the design drawn the way a browser draws its HTML and CSS.

use rune::{Align, Color, El, LineCap, Shadow, Shape, el, rich};
use sheet_css::cascade::{Source, StyledTree};
use sheet_css::color::{ColorValue, parse_color};
use sheet_css::length::Length;
use sheet_css::paint::{Image, Stop, Transform};
use sheet_css::style::{BorderStyle, ComputedStyle, Position, TextAlign};
use sheet_layout::{Content, LaidBox, Layout, TextRun};
use sheet_model::Document;

use crate::text_host::{color, spans, style};

pub struct Paint<'a> {
    pub layout: &'a Layout,
    pub styled: &'a StyledTree,
    pub doc: &'a Document,
    /// Pixels for boxes whose content is drawn elsewhere (shaders), by node id.
    pub media: &'a dyn Media,
    pub images: &'a crate::Images,
}

/// What a box draws that is not CSS: a shader's current frame.
pub trait Media {
    fn shader(&self, node: &str) -> Option<rune::Pixels>;
}

/// No media: shader boxes draw as their CSS alone.
pub struct NoMedia;

impl Media for NoMedia {
    fn shader(&self, _: &str) -> Option<rune::Pixels> {
        None
    }
}

fn radius(l: Length, w: f32, h: f32) -> f32 {
    l.resolve(w.min(h)).unwrap_or(0.0).max(0.0).min(w.min(h) / 2.0)
}

fn corners(s: &ComputedStyle, w: f32, h: f32) -> [f32; 4] {
    s.radius.map(|r| radius(r, w, h))
}

/// Stops resolved to 0..=1 along a gradient line `line` points long.
fn stops(list: &[Stop], current: sheet_css::Rgba, line: f32) -> Vec<(f32, Color)> {
    let n = list.len();
    if n == 0 {
        return Vec::new();
    }
    let mut at: Vec<Option<f32>> = list.iter().map(|s| s.at.map(|a| a.resolve(line))).collect();
    if at[0].is_none() {
        at[0] = Some(0.0);
    }
    if at[n - 1].is_none() {
        at[n - 1] = Some(1.0);
    }
    // Spread unpositioned stops evenly between their positioned neighbours.
    let mut i = 0;
    while i < n {
        if at[i].is_some() {
            i += 1;
            continue;
        }
        let start = i - 1;
        let mut end = i;
        while at[end].is_none() {
            end += 1;
        }
        let (a, b) = (at[start].unwrap_or(0.0), at[end].unwrap_or(1.0));
        for (k, slot) in at.iter_mut().enumerate().take(end).skip(i) {
            *slot = Some(a + (b - a) * (k - start) as f32 / (end - start) as f32);
        }
        i = end;
    }
    let mut last = 0.0f32;
    list.iter()
        .zip(at)
        .take(16)
        .map(|(s, t)| {
            let t = t.unwrap_or(0.0).clamp(0.0, 1.0).max(last);
            last = t;
            (t, color(s.color.resolve(current)))
        })
        .collect()
}

fn background_layer(img: &Image, s: &ComputedStyle, w: f32, h: f32, size: Option<&String>, images: &crate::Images) -> Option<El> {
    let base = el().absolute(0.0, 0.0).size(w, h).corners(corners(s, w, h));
    // A layer tiled by `background-size` (grid paper, dots) repeats its first tile.
    let tile = size.and_then(|sz| {
        let parts: Vec<f32> = sz.split_whitespace().filter_map(|p| p.trim_end_matches("px").parse().ok()).collect();
        match parts.as_slice() {
            [a] => Some((*a, *a)),
            [a, b] => Some((*a, *b)),
            _ => None,
        }
    });
    match img {
        Image::Linear { angle, stops: st, .. } => {
            // The gradient line: as long as the box's projection onto the angle.
            let line = |bw: f32, bh: f32| (bw * angle.sin()).abs() + (bh * angle.cos()).abs();
            match tile {
                Some((tw, th)) if tw >= 2.0 && th >= 2.0 && (w / tw) * (h / th) <= 4_000.0 => {
                    let st = stops(st, s.color, line(tw, th));
                    if st.is_empty() {
                        return None;
                    }
                    let mut layer = base.clip_corners(corners(s, w, h));
                    let (cols, rows) = ((w / tw).ceil() as i32, (h / th).ceil() as i32);
                    for r in 0..rows {
                        for c in 0..cols {
                            layer = layer.child(el().absolute(c as f32 * tw, r as f32 * th).size(tw, th).linear_gradient(*angle, &st));
                        }
                    }
                    Some(layer)
                }
                _ => {
                    let st = stops(st, s.color, line(w, h));
                    if st.is_empty() { None } else { Some(base.linear_gradient(*angle, st)) }
                }
            }
        }
        Image::Radial { center, circle, stops: st } => {
            // `farthest-corner`, as CSS defaults.
            let (cx, cy) = (center[0] * w, center[1] * h);
            let fx = cx.max(w - cx);
            let fy = cy.max(h - cy);
            let r: [f32; 2] = if *circle {
                let d = (fx * fx + fy * fy).sqrt();
                [d, d]
            } else {
                [fx * std::f32::consts::SQRT_2, fy * std::f32::consts::SQRT_2]
            };
            let st = stops(st, s.color, r[0]);
            if st.is_empty() {
                return None;
            }
            Some(base.radial_gradient(*center, r, st))
        }
        Image::Conic { stops: st, .. } => {
            let st = stops(st, s.color, w.max(h));
            st.first().map(|(_, c)| base.fill(*c))
        }
        Image::Url(src) => {
            let (px, natural) = images.get(src)?;
            let layer = base.clip_corners(corners(s, w, h));
            Some(match size.map(|z| z.trim()) {
                Some("cover") => layer.child(el().size(w, h).pixels_fit(&px, rune::SurfaceFit::Fill)),
                Some("contain") => layer.child(el().size(w, h).pixels_fit(&px, rune::SurfaceFit::Fit)),
                _ => match tile {
                    Some((tw, th)) => layer.pixels_wrap(&px, [0.0, 0.0, tw, th], rune::PixelsWrap::Repeat),
                    // `auto`: the image at its own size, repeated, as CSS draws it.
                    None => layer.pixels_wrap(&px, [0.0, 0.0, natural.0, natural.1], rune::PixelsWrap::Repeat),
                },
            })
        }
    }
}

/// Where an image of `natural` size lands in a `w`×`h` box under `object-fit`.
fn fitted(fit: sheet_css::style::ObjectFit, natural: (f32, f32), w: f32, h: f32) -> [f32; 4] {
    use sheet_css::style::ObjectFit;
    let (nw, nh) = (natural.0.max(1.0), natural.1.max(1.0));
    let k = match fit {
        ObjectFit::Fill => return [0.0, 0.0, w, h],
        ObjectFit::Contain => (w / nw).min(h / nh),
        ObjectFit::Cover => (w / nw).max(h / nh),
        ObjectFit::None => 1.0,
        ObjectFit::ScaleDown => (w / nw).min(h / nh).min(1.0),
    };
    let (dw, dh) = (nw * k, nh * k);
    [(w - dw) / 2.0, (h - dh) / 2.0, dw, dh]
}

fn svg_paint(value: Option<&String>, inherited: Option<Color>, current: sheet_css::Rgba) -> Option<Color> {
    match value.map(|v| v.trim()) {
        None => inherited,
        Some("none") | Some("transparent") => None,
        Some(v) if v.starts_with("url(") => inherited,
        Some(v) => parse_color(v).map(|c| match c {
            ColorValue::Current => color(current),
            ColorValue::Rgba(c) => color(c),
        }),
    }
}

/// An SVG attribute, or the same-named inline style, which wins.
fn svg_attr<'b>(doc: &'b Document, styled: &'b StyledTree, i: usize, name: &str) -> Option<&'b String> {
    let node = &styled.nodes[i];
    let id = node.node_id()?;
    doc.element(id).and_then(|e| e.styles.get(name)).or_else(|| node.attributes.get(name))
}

fn num(v: Option<&String>) -> f32 {
    v.and_then(|x| x.trim().trim_end_matches("px").parse().ok()).unwrap_or(0.0)
}

#[derive(Clone, Copy)]
struct SvgInherit {
    fill: Option<Color>,
    stroke: Option<Color>,
    width: f32,
    opacity: f32,
    round: bool,
}

/// An SVG basic shape (`path`, `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon`) as
/// path data, its attributes read through `a`.
pub fn shape_d<'v>(tag: &str, a: &dyn Fn(&str) -> Option<&'v String>) -> Option<String> {
    match tag {
        "path" => a("d").cloned(),
        "rect" => {
            let (x, y, w, h) = (num(a("x")), num(a("y")), num(a("width")), num(a("height")));
            let r = num(a("rx")).max(num(a("ry")));
            if r > 0.0 {
                let r = r.min(w / 2.0).min(h / 2.0);
                Some(format!("M{} {}h{}a{r} {r} 0 0 1 {r} {r}v{}a{r} {r} 0 0 1 -{r} {r}h-{}a{r} {r} 0 0 1 -{r} -{r}v-{}a{r} {r} 0 0 1 {r} -{r}z", x + r, y, w - 2.0 * r, h - 2.0 * r, w - 2.0 * r, h - 2.0 * r))
            } else {
                Some(format!("M{x} {y}h{w}v{h}h-{w}z"))
            }
        }
        "circle" | "ellipse" => {
            let (cx, cy) = (num(a("cx")), num(a("cy")));
            let (rx, ry) = if tag == "circle" { (num(a("r")), num(a("r"))) } else { (num(a("rx")), num(a("ry"))) };
            Some(format!("M{} {cy}a{rx} {ry} 0 1 0 {} 0a{rx} {ry} 0 1 0 -{} 0z", cx - rx, 2.0 * rx, 2.0 * rx))
        }
        "line" => Some(format!("M{} {}L{} {}", num(a("x1")), num(a("y1")), num(a("x2")), num(a("y2")))),
        "polyline" | "polygon" => a("points").map(|pts| {
            let n: Vec<&str> = pts.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).collect();
            let mut d = String::new();
            for (k, pair) in n.chunks(2).enumerate() {
                if pair.len() == 2 {
                    d.push_str(&format!("{}{} {}", if k == 0 { "M" } else { "L" }, pair[0], pair[1]));
                }
            }
            if tag == "polygon" {
                d.push('z');
            }
            d
        }),
        _ => None,
    }
}

fn svg_shape(p: &Paint<'_>, i: usize, inh: SvgInherit, mut shape: Shape) -> Shape {
    let node = &p.styled.nodes[i];
    let current = node.style.color;
    let fill = svg_paint(svg_attr(p.doc, p.styled, i, "fill"), inh.fill, current);
    let stroke = svg_paint(svg_attr(p.doc, p.styled, i, "stroke"), inh.stroke, current);
    let width = svg_attr(p.doc, p.styled, i, "stroke-width").and_then(|w| w.trim_end_matches("px").parse().ok()).unwrap_or(inh.width);
    let opacity = inh.opacity * svg_attr(p.doc, p.styled, i, "opacity").and_then(|o| o.parse::<f32>().ok()).unwrap_or(1.0);
    let round = svg_attr(p.doc, p.styled, i, "stroke-linecap").map(|c| c == "round").unwrap_or(inh.round);
    let here = SvgInherit { fill, stroke, width, opacity, round };
    let a = |k: &str| svg_attr(p.doc, p.styled, i, k);
    let d = node.tag().and_then(|tag| shape_d(tag, &a));
    if let Some(d) = d {
        let closed_ok = node.tag() != Some("line") && node.tag() != Some("polyline");
        if let Some(f) = here.fill.filter(|_| closed_ok || node.tag() == Some("polyline")) {
            shape = shape.fill_svg(&d, f.alpha(f.a * opacity));
        }
        if let Some(s) = here.stroke
            && width > 0.0
        {
            shape = shape.stroke_svg(&d, width, if round { LineCap::Round } else { LineCap::Butt }, s.alpha(s.a * opacity));
        }
    }
    for &c in &node.children {
        if matches!(p.styled.nodes[c].source, Source::Element { .. }) {
            shape = svg_shape(p, c, here, shape);
        }
    }
    shape
}

fn svg(p: &Paint<'_>, b: &LaidBox) -> El {
    let node = &p.styled.nodes[b.styled];
    let (w, h) = (b.rect[2], b.rect[3]);
    let vb: Vec<f32> = node
        .attributes
        .get("viewBox")
        .map(|v| v.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|x| x.parse().ok()).collect())
        .unwrap_or_default();
    let (vw, vh) = if vb.len() == 4 && vb[2] > 0.0 && vb[3] > 0.0 { (vb[2], vb[3]) } else { (w.max(1.0), h.max(1.0)) };
    let root = SvgInherit {
        fill: Some(Color::BLACK),
        stroke: None,
        width: 1.0,
        opacity: 1.0,
        round: false,
    };
    let shape = svg_shape(p, b.styled, root, Shape::new().view_box(vw, vh));
    el().size(w, h).shape(shape)
}

fn text_el(run: &TextRun, w: f32, h: f32) -> El {
    let mut sp = spans(run);
    if run.underline {
        let mut s = rune::text::Span::new(0, run.text.len());
        s.underline = Some(color(run.base.color));
        sp.push(s);
    }
    let mut t = rich(run.text.clone(), sp).font(style(run)).color(color(run.base.color)).w(w + 0.5).h(h);
    t = match run.align {
        TextAlign::Center => t.align(Align::Center),
        TextAlign::End => t.align(Align::End),
        TextAlign::Justify => t.justify(),
        TextAlign::Start => t,
    };
    if !run.wrap {
        t = t.truncate();
    } else if let Some(n) = run.line_clamp {
        t = t.max_lines(n as usize);
    }
    t
}

impl Paint<'_> {
    /// Paint order among siblings: in-flow boxes, then positioned ones by `z-index`.
    fn ordered(&self, kids: &[usize]) -> Vec<usize> {
        let mut out: Vec<(i32, usize, usize)> = kids
            .iter()
            .enumerate()
            .map(|(k, &c)| {
                let b = &self.layout.boxes[c];
                let s = &self.styled.nodes[b.styled].style;
                let tier = if b.anonymous || s.position == Position::Static { 0 } else { s.z_index.map(|z| if z < 0 { -1 } else { 1 + z }).unwrap_or(1) };
                (tier, k, c)
            })
            .collect();
        out.sort_by_key(|(tier, k, _)| (*tier, *k));
        out.into_iter().map(|(_, _, c)| c).collect()
    }

    pub fn boxed(&self, i: usize, parent: [f32; 2], live: &dyn Fn(&str) -> Option<El>) -> Option<El> {
        let b = &self.layout.boxes[i];
        let node = &self.styled.nodes[b.styled];
        let s = &node.style;
        let [x, y, w, h] = b.rect;
        let mut e = el().absolute(x - parent[0], y - parent[1]).size(w.max(0.0), h.max(0.0));
        if !b.anonymous
            && let Some(id) = node.node_id()
        {
            e = e.key(id.to_owned());
        }
        match &b.content {
            Content::Text(run) => return Some(e.child(text_el(run, w, h).absolute(0.0, 0.0))),
            _ if b.anonymous => {}
            _ => {
                if !s.visible || s.opacity <= 0.001 {
                    return None;
                }
                let radii = corners(s, w, h);
                if radii.iter().any(|r| *r > 0.0) {
                    e = e.corners(radii);
                }
                if s.background_color.is_visible() {
                    e = e.fill(color(s.background_color));
                }
                let widths = [s.border.top.used_width(), s.border.right.used_width(), s.border.bottom.used_width(), s.border.left.used_width()];
                if widths.iter().any(|w| *w > 0.0) {
                    let sides = [s.border.top, s.border.right, s.border.bottom, s.border.left];
                    let shown = sides.iter().find(|b| b.used_width() > 0.0 && b.color.is_visible());
                    if let Some(side) = shown {
                        e = e.border_sides(widths, color(side.color));
                        if matches!(side.style, BorderStyle::Dashed | BorderStyle::Dotted) {
                            let d = side.width.max(1.0);
                            e = if side.style == BorderStyle::Dotted { e.border_dash(d, d) } else { e.border_dash(d * 3.0, d * 3.0) };
                        }
                    }
                }
                for sh in &s.shadows {
                    e = e.box_shadow(Shadow { x: sh.x, y: sh.y, blur: sh.blur, spread: sh.spread, color: color(sh.color.resolve(s.color)), inset: sh.inset });
                }
                if s.opacity < 0.999 {
                    e = if b.children.is_empty() { e.opacity(s.opacity) } else { e.layer_opacity(s.opacity) };
                }
                if s.filter_blur > 0.0 {
                    e = e.blur(s.filter_blur);
                }
                if s.backdrop_blur > 0.0 {
                    e = e.backdrop_blur(s.backdrop_blur);
                }
                if s.overflow_x != sheet_css::style::Overflow::Visible || s.overflow_y != sheet_css::style::Overflow::Visible {
                    e = e.clip_corners(radii);
                }
                let mut dx = 0.0;
                let mut dy = 0.0;
                for t in &s.transforms {
                    match *t {
                        Transform::Translate(tx, ty) => {
                            dx += tx.resolve(w).unwrap_or(0.0);
                            dy += ty.resolve(h).unwrap_or(0.0);
                        }
                        Transform::Scale(sx, sy) => e = e.scale((sx + sy) / 2.0),
                        Transform::Rotate(r) => e = e.rotate(r),
                        Transform::Skew(..) => {}
                    }
                }
                if dx != 0.0 || dy != 0.0 {
                    e = e.offset(dx, dy);
                }
                if !s.transforms.is_empty() {
                    e = e.origin(s.transform_origin[0], s.transform_origin[1]);
                }
                for (k, img) in s.background_images.iter().enumerate().rev() {
                    if let Some(layer) = background_layer(img, s, w, h, s.background_size.get(k), self.images) {
                        e = e.child(layer);
                    }
                }
            }
        }
        if !b.anonymous
            && let Some(id) = node.node_id()
            && let Some(px) = self.media.shader(id)
        {
            e = e.child(el().absolute(0.0, 0.0).size(w, h).clip_corners(corners(s, w, h)).child(el().size(w, h).pixels_fit(&px, rune::SurfaceFit::Fill)));
        }
        match &b.content {
            Content::Svg => {
                e = e.child(svg(self, b).absolute(0.0, 0.0));
            }
            Content::Image { src } => {
                let frame = el().absolute(0.0, 0.0).size(w, h).clip_corners(corners(s, w, h));
                e = e.child(match self.images.get(src) {
                    Some((px, natural)) => {
                        let [x, y, dw, dh] = fitted(s.object_fit, natural, w, h);
                        frame.child(el().absolute(x, y).size(dw, dh).pixels(&px))
                    }
                    // Loading, or broken: a quiet box the image's size, as a browser leaves.
                    None => frame.fill(Color::BLACK.alpha(0.06)),
                });
            }
            Content::Field(run) => {
                let pl = s.padding.left.fixed().unwrap_or(0.0) + s.border.left.used_width();
                let pt = s.padding.top.fixed().unwrap_or(0.0) + s.border.top.used_width();
                let pr = s.padding.right.fixed().unwrap_or(0.0) + s.border.right.used_width();
                let inner_w = (w - pl - pr).max(0.0);
                let line = run.base.line_height;
                let top = if run.wrap { pt } else { ((h - line) / 2.0).max(0.0) };
                e = e.child(text_el(run, inner_w, line).absolute(pl, top));
            }
            _ => {}
        }
        for c in self.ordered(&b.children) {
            if let Some(child) = self.boxed(c, [x, y], live) {
                e = e.child(child);
            }
        }
        if !b.anonymous
            && let Some(id) = node.node_id()
            && let Some(wrapper) = live(id)
        {
            // The box being dragged rides a live offset so a move redraws nothing else.
            return Some(wrapper.child(e));
        }
        Some(e)
    }

    /// The page's top-level boxes in paint order, for drawing each one on its own (and
    /// rebuilding only the ones that changed).
    pub fn roots(&self) -> Vec<usize> {
        self.layout.boxes.first().map(|root| self.ordered(&root.children)).unwrap_or_default()
    }

    /// The whole page as one element of the page's laid-out size.
    pub fn world(&self, background: Option<Color>, live: &dyn Fn(&str) -> Option<El>) -> El {
        let Some(root) = self.layout.boxes.first() else { return el() };
        let mut world = el().size(self.layout.size.0, self.layout.size.1);
        if let Some(bg) = background {
            world = world.fill(bg);
        }
        for c in self.ordered(&root.children) {
            if let Some(child) = self.boxed(c, [0.0, 0.0], live) {
                world = world.child(child);
            }
        }
        world
    }
}

/// The bounds of everything drawn, for fitting the view and for thumbnails.
pub fn content_bounds(layout: &Layout) -> Option<[f32; 4]> {
    let root = layout.boxes.first()?;
    let mut out: Option<[f32; 4]> = None;
    for &c in &root.children {
        let r = layout.boxes[c].rect;
        if r[2] <= 0.0 || r[3] <= 0.0 {
            continue;
        }
        out = Some(match out {
            None => r,
            Some(o) => {
                let x0 = o[0].min(r[0]);
                let y0 = o[1].min(r[1]);
                let x1 = (o[0] + o[2]).max(r[0] + r[2]);
                let y1 = (o[1] + o[3]).max(r[1] + r[3]);
                [x0, y0, x1 - x0, y1 - y0]
            }
        });
    }
    out
}
/// An icon drawn from its shapes in a 24-unit view box at `size` points, stroked (and filled
/// where a shape asks) in `ink`, for the Icons panel's grid.
pub fn icon_el(shapes: &[(String, std::collections::BTreeMap<String, String>)], size: f32, stroke: f32, ink: Color) -> El {
    icon_el_in(shapes, (24.0, 24.0), size, stroke, ink)
}

/// `icon_el` for shapes drawn in a `view_box` other than 24 × 24 (icons made from SVG).
pub fn icon_el_in(shapes: &[(String, std::collections::BTreeMap<String, String>)], view_box: (f32, f32), size: f32, stroke: f32, ink: Color) -> El {
    let mut shape = Shape::new().view_box(view_box.0.max(1.0), view_box.1.max(1.0));
    for (tag, attrs) in shapes {
        let Some(d) = shape_d(tag, &|k| attrs.get(k)) else { continue };
        let fill = attrs.get("fill").map(String::as_str);
        if fill.is_some_and(|f| f != "none") {
            shape = shape.fill_svg(&d, ink);
        }
        if attrs.get("stroke").map(String::as_str) != Some("none") && !matches!(fill, Some(f) if f != "none" && !attrs.contains_key("stroke")) {
            let w = attrs.get("stroke-width").and_then(|w| w.parse().ok()).unwrap_or(stroke);
            shape = shape.stroke_svg(&d, w, LineCap::Round, ink);
        }
    }
    el().size(size, size).shape(shape)
}
