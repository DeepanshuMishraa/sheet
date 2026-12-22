//! Vector exports: SVG drawn from the same layout the canvas paints, and PDF.
//!
//! The SVG keeps boxes, borders, radii, shadows, gradients, inline SVG, images and text as
//! vector elements tuned for clean SVG 1.1 import (including pasting into Figma): native `<rect>`
//! primitives, `#rrggbb` + `*-opacity` colours, layer `id` names, single `<text>` blocks with
//! `<tspan>` lines, `<feDropShadow>` filters, resolved `currentColor` on inline SVGs, and still
//! frames for shaders. Blur filters, `conic-gradient`, and `inset` shadows have no SVG 1.1
//! equivalent; [`VectorExport::notes`] reports when any are skipped.
//!
//! The PDF is one page holding the capture as a JPEG at the chosen scale: exact pixels, no
//! editable vectors.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;

use sheet_css::Rgba;
use sheet_css::paint::Image;
use sheet_css::style::{BackgroundRepeat, Border, BorderStyle, ComputedStyle, ObjectFit};
use sheet_layout::{Content, TextRun};
use sheet_model::Document;

use crate::capture::{CaptureError, CaptureOptions, ImageFormat, Scene, encode, gpu, scene_for_roots, surface_stills};
use crate::paint::{BoxTransform, corners, fitted, gradient_stops_all, in_paint_order, tile_size};

/// An SVG document, with what it could not draw as vectors.
#[derive(Clone, Debug)]
pub struct VectorExport {
    pub svg: String,
    pub width: f32,
    pub height: f32,
    /// One line per kind of thing left out or flattened, for the export panel or toast to show.
    pub notes: Vec<String>,
}

/// Options specific to vector SVG export (selection copy vs. full-page file export).
#[derive(Clone, Copy, Debug)]
pub struct SvgOptions<'a> {
    /// Node ids to include. Empty falls back to `CaptureOptions::root` (or Page 1).
    pub roots: &'a [&'a str],
    /// Whether to draw the page's stage background `<rect>`. Set `false` for selection copy.
    pub include_stage_background: bool,
}

impl Default for SvgOptions<'_> {
    fn default() -> Self {
        Self { roots: &[], include_stage_background: true }
    }
}

/// `opts.root` (or Page 1) as an SVG. `opts.format` and `opts.pixel_ratio` only affect the
/// images embedded in it.
pub fn svg(doc: Arc<Document>, opts: &CaptureOptions<'_>) -> Result<VectorExport, CaptureError> {
    svg_with(doc, opts, &SvgOptions::default())
}

/// Exports one or more selected nodes (or the page when `svg_opts.roots` is empty) as an SVG.
pub fn svg_with(
    doc: Arc<Document>,
    opts: &CaptureOptions<'_>,
    svg_opts: &SvgOptions<'_>,
) -> Result<VectorExport, CaptureError> {
    let (mut scene, explicit_roots) = scene_for_roots(doc, opts, svg_opts.roots, svg_opts.include_stage_background)?;
    let [rx, ry, w, h] = scene.region;
    if w <= 0.0 || h <= 0.0 {
        let label = svg_opts.roots.first().copied().or(opts.root).unwrap_or("Page 1");
        return Err(CaptureError::NotDrawn(label.to_owned()));
    }
    let has_shaders = scene.layout.boxes.iter().any(|b| {
        !b.anonymous && scene.styled.nodes[b.styled].attributes.contains_key(sheet_shaders::NAME_ATTRIBUTE)
    });
    if has_shaders && let Ok(adapter) = gpu() {
        let ratio = opts.pixel_ratio.clamp(1.0, 3.0).max(2.0);
        scene.shaders = surface_stills(&adapter, &scene.doc, &scene.styled, &scene.layout, ratio, None, Some(scene.region));
    }
    let mut out = Writer {
        scene: &scene,
        images: opts.images,
        defs: String::new(),
        body: String::new(),
        next_id: 0,
        used_ids: HashSet::new(),
        notes: Vec::new(),
    };
    let bg = scene.background;
    if svg_opts.include_stage_background && bg.a > 0.001 {
        let encode_srgb = |linear: f32| {
            if linear <= 0.0031308 { linear * 12.92 } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 }
        };
        let stage = Rgba { r: encode_srgb(bg.r), g: encode_srgb(bg.g), b: encode_srgb(bg.b), a: bg.a };
        let _ = write!(out.body, r#"<rect width="{}" height="{}"{}/>"#, num(w), num(h), fill_attrs(stage));
    }
    let roots: Vec<usize> = if !explicit_roots.is_empty() {
        explicit_roots
    } else {
        top_boxes(&scene)
    };
    let shifted = rx.abs() > 0.005 || ry.abs() > 0.005;
    if shifted {
        let _ = write!(out.body, r#"<g transform="translate({} {})">"#, num(-rx), num(-ry));
    }
    for &i in in_paint_order(&scene.layout, &scene.styled, &roots).iter() {
        out.boxed(i);
    }
    if shifted {
        out.body.push_str("</g>");
    }
    let mut svg = String::new();
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#,
        w = num(w),
        h = num(h)
    );
    if !out.defs.is_empty() {
        let _ = write!(svg, "<defs>{}</defs>", out.defs);
    }
    svg.push_str(&out.body);
    svg.push_str("</svg>");
    let mut notes = out.notes;
    notes.sort();
    notes.dedup();
    Ok(VectorExport { svg, width: w, height: h, notes })
}

/// `opts.root` (or Page 1) as a one-page PDF holding the capture as a JPEG. The page is the
/// region's size in points (1 CSS px = 0.75 pt).
pub fn pdf(doc: Arc<Document>, opts: &CaptureOptions<'_>) -> Result<Vec<u8>, CaptureError> {
    let shot = crate::capture::capture(doc, &CaptureOptions { format: ImageFormat::Jpeg, ..opts.clone() })?;
    let ratio = opts.pixel_ratio.clamp(1.0, 3.0);
    let (pw, ph) = (shot.width as f32 / ratio * 0.75, shot.height as f32 / ratio * 0.75);
    Ok(jpeg_pdf(&shot.bytes, shot.width, shot.height, pw, ph))
}

/// A minimal PDF 1.4 file: one page of `pw`×`ph` points showing a `w`×`h` JPEG.
fn jpeg_pdf(jpeg: &[u8], w: u32, h: u32, pw: f32, ph: f32) -> Vec<u8> {
    let content = format!("q {} 0 0 {} 0 0 cm /Im0 Do Q", num(pw), num(ph));
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    let mut object = |out: &mut Vec<u8>, head: String, stream: Option<&[u8]>| {
        offsets.push(out.len());
        out.extend_from_slice(head.as_bytes());
        if let Some(bytes) = stream {
            out.extend_from_slice(b"stream\n");
            out.extend_from_slice(bytes);
            out.extend_from_slice(b"\nendstream");
        }
        out.extend_from_slice(b"\nendobj\n");
    };
    object(&mut out, "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\n".into(), None);
    object(&mut out, "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\n".into(), None);
    object(
        &mut out,
        format!("3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>\n", num(pw), num(ph)),
        None,
    );
    object(
        &mut out,
        format!("4 0 obj\n<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\n", jpeg.len()),
        Some(jpeg),
    );
    object(&mut out, format!("5 0 obj\n<< /Length {} >>\n", content.len()), Some(content.as_bytes()));
    let xref = out.len();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1);
    for o in &offsets {
        let _ = writeln!(table, "{o:010} 00000 n ");
    }
    let _ = write!(table, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1);
    out.extend_from_slice(table.as_bytes());
    out
}

/// Boxes with no parent box: the page's top level.
fn top_boxes(scene: &Scene) -> Vec<usize> {
    let mut child = vec![false; scene.layout.boxes.len()];
    for b in &scene.layout.boxes {
        for &c in &b.children {
            if let Some(slot) = child.get_mut(c) {
                *slot = true;
            }
        }
    }
    (0..scene.layout.boxes.len()).filter(|&i| !child[i]).collect()
}

struct Writer<'a> {
    scene: &'a Scene,
    images: &'a crate::Images,
    defs: String,
    body: String,
    next_id: usize,
    used_ids: HashSet<String>,
    notes: Vec<String>,
}

impl Writer<'_> {
    fn id(&mut self, kind: &str) -> String {
        loop {
            self.next_id += 1;
            let candidate = format!("{kind}{}", self.next_id);
            if self.used_ids.insert(candidate.clone()) {
                return candidate;
            }
        }
    }

    fn layer_id(&mut self, node_id: &str) -> Option<String> {
        let raw = self.scene.doc.layer_name(node_id);
        let base = sanitize_svg_id(&raw);
        if base.is_empty() {
            return None;
        }
        if self.used_ids.insert(base.clone()) {
            return Some(base);
        }
        let mut suffix = 2usize;
        loop {
            let candidate = format!("{base}-{suffix}");
            if self.used_ids.insert(candidate.clone()) {
                return Some(candidate);
            }
            suffix += 1;
        }
    }

    fn boxed(&mut self, i: usize) {
        let scene = self.scene;
        let b = &scene.layout.boxes[i];
        let node = &scene.styled.nodes[b.styled];
        let s = &node.style;
        let [x, y, w, h] = b.rect;
        if let Content::Text(run) = &b.content {
            self.text(run, s, [x, y, w, h], None);
            return;
        }
        if !b.anonymous && (!s.visible || s.opacity <= 0.001) {
            return;
        }
        if b.anonymous {
            for &c in in_paint_order(&scene.layout, &scene.styled, &b.children).iter() {
                self.boxed(c);
            }
            return;
        }
        if s.filter_blur() > 0.0 || s.backdrop_blur() > 0.0 || (s.brightness() - 1.0).abs() > 0.001 {
            self.notes.push("Blur and brightness filters were left out (SVG viewers draw them differently).".into());
        }
        let layer_id = node.node_id().and_then(|id| self.layer_id(id));
        let drop_shadow_filter = self.drop_shadow_filter(s);
        let transform_attr = collapsed_transform(b.rect, s);
        let opacity_attr = (s.opacity < 0.999).then(|| format!(r#" opacity="{}""#, num(s.opacity)));
        let radii = corners(s, w, h);
        let clips = s.overflow_x != sheet_css::style::Overflow::Visible || s.overflow_y != sheet_css::style::Overflow::Visible;
        let has_children = !b.children.is_empty();
        let clip = (clips && (has_children || !matches!(b.content, Content::Box))).then(|| {
            let id = self.id("clip");
            let _ = write!(self.defs, r#"<clipPath id="{id}">{}</clipPath>"#, shape_element([x, y, w, h], radii, ""));
            id
        });
        let mut group_attrs = String::new();
        if let Some(id) = &layer_id {
            let _ = write!(group_attrs, r#" id="{}""#, xml(id));
        }
        if let Some(op) = &opacity_attr {
            group_attrs.push_str(op);
        }
        if let Some(tr) = &transform_attr {
            let _ = write!(group_attrs, r#" transform="{tr}""#);
        }
        if let Some(fid) = &drop_shadow_filter {
            let _ = write!(group_attrs, r#" filter="url(#{fid})""#);
        }
        // Single-leaf text box with no decorations: emit <text> directly with id/transform/opacity.
        let no_decor = !s.background_color.is_visible()
            && s.background_images().is_empty()
            && s.shadows().is_empty()
            && [s.border.top, s.border.right, s.border.bottom, s.border.left].iter().all(|side| side.used_width() <= 0.0 || !side.color.is_visible())
            && matches!(b.content, Content::Box);
        if no_decor && clip.is_none() && b.children.len() == 1 {
            let child = &scene.layout.boxes[b.children[0]];
            if let Content::Text(run) = &child.content {
                let child_node = &scene.styled.nodes[child.styled];
                self.text(run, &child_node.style, child.rect, Some(&group_attrs));
                return;
            }
        }
        let wrap_group = !group_attrs.is_empty() || has_children || clip.is_some();
        if wrap_group {
            let _ = write!(self.body, "<g{group_attrs}>");
        }
        self.decorate(s, [x, y, w, h], radii);
        if let Some(id) = &clip {
            let _ = write!(self.body, r#"<g clip-path="url(#{id})">"#);
        }
        if let Some(id) = node.node_id() {
            self.content(id, &b.content, s, [x, y, w, h], radii);
        }
        for &c in in_paint_order(&scene.layout, &scene.styled, &b.children).iter() {
            self.boxed(c);
        }
        if clip.is_some() {
            self.body.push_str("</g>");
        }
        if wrap_group {
            self.body.push_str("</g>");
        }
    }

    /// Combines CSS `filter: drop-shadow(...)` into a single `<filter>` using `<feDropShadow>`.
    fn drop_shadow_filter(&mut self, s: &ComputedStyle) -> Option<String> {
        let shadows: Vec<_> = s.drop_shadows().iter().filter(|sh| sh.color.resolve(s.color).is_visible()).collect();
        if shadows.is_empty() {
            return None;
        }
        let id = self.id("dshadow");
        let mut primitives = String::new();
        for sh in shadows.into_iter().rev() {
            let c = sh.color.resolve(s.color);
            let _ = write!(
                primitives,
                r#"<feDropShadow dx="{}" dy="{}" stdDeviation="{}" flood-color="{}" flood-opacity="{}"/>"#,
                num(sh.x), num(sh.y), num(sh.blur / 2.0), rgb_hex(c), num(c.a.clamp(0.0, 1.0))
            );
        }
        let _ = write!(
            self.defs,
            r#"<filter id="{id}" x="-50%" y="-50%" width="200%" height="200%" color-interpolation-filters="sRGB">{primitives}</filter>"#,
        );
        Some(id)
    }

    /// Shadows, background colour and images, and borders.
    fn decorate(&mut self, s: &ComputedStyle, rect: [f32; 4], radii: [f32; 4]) {
        if s.shadows().iter().any(|sh| sh.inset) {
            self.notes.push("Inset box shadows were left out (SVG has no native inset shadow).".into());
        }
        let outer_shadows: Vec<_> = s.shadows().iter().filter(|sh| !sh.inset && sh.color.resolve(s.color).is_visible()).collect();
        // Zero-spread outer box shadows attach as `<feDropShadow>` on the base shape when possible;
        // non-zero spread shadows still render via a spread-expanded blurred shape so spread is exact.
        let mut fe_shadows = Vec::new();
        for sh in outer_shadows.into_iter().rev() {
            let c = sh.color.resolve(s.color);
            if sh.spread.abs() < 0.01 && (s.background_color.is_visible() || !s.background_images().is_empty()) {
                fe_shadows.push((sh.x, sh.y, sh.blur, c));
            } else {
                let id = self.id("shadow");
                let _ = write!(
                    self.defs,
                    r#"<filter id="{id}" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="{}"/></filter>"#,
                    num(sh.blur / 2.0)
                );
                let [x, y, w, h] = rect;
                let grown = [x + sh.x - sh.spread, y + sh.y - sh.spread, (w + sh.spread * 2.0).max(0.0), (h + sh.spread * 2.0).max(0.0)];
                let grown_radii = radii.map(|r| if r > 0.0 { (r + sh.spread).max(0.0) } else { 0.0 });
                let attrs = format!(r#"{} filter="url(#{id})""#, fill_attrs(c));
                self.body.push_str(&shape_element(grown, grown_radii, &attrs));
            }
        }
        let box_shadow_filter = if fe_shadows.is_empty() {
            None
        } else {
            let id = self.id("shadow");
            let mut primitives = String::new();
            for (dx, dy, blur, c) in fe_shadows {
                let _ = write!(
                    primitives,
                    r#"<feDropShadow dx="{}" dy="{}" stdDeviation="{}" flood-color="{}" flood-opacity="{}"/>"#,
                    num(dx), num(dy), num(blur / 2.0), rgb_hex(c), num(c.a.clamp(0.0, 1.0))
                );
            }
            let _ = write!(
                self.defs,
                r#"<filter id="{id}" x="-50%" y="-50%" width="200%" height="200%" color-interpolation-filters="sRGB">{primitives}</filter>"#,
            );
            Some(id)
        };
        let mut filter_used = false;

        let sides = [s.border.top, s.border.right, s.border.bottom, s.border.left];
        let uniform_border = uniform_border_side(&sides);
        // Merge uniform opaque border onto the solid background shape to avoid extra Figma layers.
        let merge_border = uniform_border.filter(|side| {
            s.background_images().is_empty() && (!s.background_color.is_visible() || side.color.a >= 0.999)
        });

        if let Some(side) = merge_border {
            let bw = side.used_width();
            let [x, y, w, h] = rect;
            let inset = [x + bw / 2.0, y + bw / 2.0, (w - bw).max(0.0), (h - bw).max(0.0)];
            let inner = radii.map(|r| (r - bw / 2.0).max(0.0));
            let mut attrs = if s.background_color.is_visible() {
                fill_attrs(s.background_color)
            } else {
                String::from(r#" fill="none""#)
            };
            let _ = write!(attrs, r#"{} stroke-width="{}"{}"#, stroke_attrs(side.color), num(bw), border_dash(side));
            if let Some(fid) = &box_shadow_filter {
                let _ = write!(attrs, r#" filter="url(#{fid})""#);
            }
            self.body.push_str(&shape_element(inset, inner, &attrs));
            return;
        }

        if s.background_color.is_visible() {
            let mut attrs = fill_attrs(s.background_color);
            if let Some(fid) = &box_shadow_filter {
                let _ = write!(attrs, r#" filter="url(#{fid})""#);
                filter_used = true;
            }
            self.body.push_str(&shape_element(rect, radii, &attrs));
        }

        if let Some(fx) = s.effects.as_deref() {
            for (k, img) in fx.background_images.iter().enumerate().rev() {
                let bg_size = fx.background_size_for(k);
                let bg_repeat = fx.background_repeat_for(k);
                match self.gradient(img, s, rect) {
                    Some(fill) => {
                        let mut attrs = format!(r#" fill="{fill}""#);
                        if !filter_used && let Some(fid) = &box_shadow_filter {
                            let _ = write!(attrs, r#" filter="url(#{fid})""#);
                            filter_used = true;
                        }
                        self.body.push_str(&shape_element(rect, radii, &attrs));
                    }
                    None => {
                        if let Image::Url(src) = img {
                            self.background_image(src, rect, radii, bg_size.map(String::as_str), bg_repeat);
                        }
                    }
                }
            }
        }

        if let Some(side) = uniform_border {
            let bw = side.used_width();
            let [x, y, w, h] = rect;
            let inset = [x + bw / 2.0, y + bw / 2.0, (w - bw).max(0.0), (h - bw).max(0.0)];
            let inner = radii.map(|r| (r - bw / 2.0).max(0.0));
            let attrs = format!(r#" fill="none"{} stroke-width="{}"{}"#, stroke_attrs(side.color), num(bw), border_dash(side));
            self.body.push_str(&shape_element(inset, inner, &attrs));
        } else {
            let [x, y, w, h] = rect;
            let [top, right, bottom, left] = sides;
            for (side, x1, y1, x2, y2) in [
                (top, x, y + top.used_width() / 2.0, x + w, y + top.used_width() / 2.0),
                (right, x + w - right.used_width() / 2.0, y, x + w - right.used_width() / 2.0, y + h),
                (bottom, x, y + h - bottom.used_width() / 2.0, x + w, y + h - bottom.used_width() / 2.0),
                (left, x + left.used_width() / 2.0, y, x + left.used_width() / 2.0, y + h),
            ] {
                let sw = side.used_width();
                if sw > 0.0 && side.color.is_visible() {
                    let _ = write!(
                        self.body,
                        r#"<line x1="{}" y1="{}" x2="{}" y2="{}"{} stroke-width="{}"{}/>"#,
                        num(x1), num(y1), num(x2), num(y2), stroke_attrs(side.color), num(sw), border_dash(side)
                    );
                }
            }
        }
    }

    /// A gradient fill reference, or `None` for a `url()` image.
    fn gradient(&mut self, img: &Image, s: &ComputedStyle, [x, y, w, h]: [f32; 4]) -> Option<String> {
        let period = |list: &[sheet_css::paint::Stop], len: f32, repeating: bool| {
            if repeating { crate::paint::period(list, s.color, len) } else { None }
        };
        let stops = |stops: &[sheet_css::paint::Stop], len: f32, period: Option<f32>| {
            let mut out = String::new();
            let ramp = match period {
                Some(period) => crate::paint::repeated(stops, s.color, len, 0.0, period),
                None => gradient_stops_all(stops, s.color, len),
            };
            for (at, c) in ramp {
                let _ = write!(out, r#"<stop offset="{}" stop-color="{}" stop-opacity="{}"/>"#, num(at), rgb_hex(c), num(c.a.clamp(0.0, 1.0)));
            }
            out
        };
        match img {
            Image::Linear { angle, stops: list, repeating } => {
                let id = self.id("grad");
                let (dx, dy) = (angle.sin(), -angle.cos());
                let half = (w * dx.abs() + h * dy.abs()) / 2.0;
                let (cx, cy) = (x + w / 2.0, y + h / 2.0);
                let spread = if *repeating { r#" spreadMethod="repeat""# } else { "" };
                let period = period(list, half * 2.0, *repeating);
                let end = period.unwrap_or(half * 2.0) - half;
                let _ = write!(
                    self.defs,
                    r#"<linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}"{spread}>{}</linearGradient>"#,
                    num(cx - dx * half), num(cy - dy * half), num(cx + dx * end), num(cy + dy * end), stops(list, half * 2.0, period)
                );
                Some(format!("url(#{id})"))
            }
            Image::Radial { center, circle, stops: list, repeating } => {
                let id = self.id("grad");
                let (cx, cy) = (x + w * center[0], y + h * center[1]);
                let fx = (w * center[0]).max(w * (1.0 - center[0]));
                let fy = (h * center[1]).max(h * (1.0 - center[1]));
                let r = if *circle { (fx * fx + fy * fy).sqrt() } else { fx * std::f32::consts::SQRT_2 };
                let scale_y = if *circle || fx <= 0.0 { 1.0 } else { fy / fx };
                let spread = if *repeating { r#" spreadMethod="repeat""# } else { "" };
                let period = period(list, r, *repeating);
                let transform = if (scale_y - 1.0).abs() > 0.001 {
                    format!(r#" gradientTransform="translate({} {}) scale(1 {}) translate({} {})""#, num(cx), num(cy), num(scale_y), num(-cx), num(-cy))
                } else {
                    String::new()
                };
                let _ = write!(
                    self.defs,
                    r#"<radialGradient id="{id}" gradientUnits="userSpaceOnUse" cx="{}" cy="{}" r="{}"{transform}{spread}>{}</radialGradient>"#,
                    num(cx), num(cy), num(period.unwrap_or(r)), stops(list, r, period)
                );
                Some(format!("url(#{id})"))
            }
            Image::Conic { stops: list, .. } => {
                self.notes.push("Conic gradients were replaced by their first colour.".into());
                list.first().map(|stop| rgb_hex(stop.color.resolve(s.color)))
            }
            Image::Url(_) => None,
        }
    }

    fn background_image(&mut self, src: &str, [x, y, w, h]: [f32; 4], radii: [f32; 4], bg_size: Option<&str>, bg_repeat: BackgroundRepeat) {
        let Some((px, natural)) = self.images.get(src) else {
            self.notes.push("Images that were still loading or broken were left out.".into());
            return;
        };
        let (pw, ph) = px.size();
        let Ok(png) = encode(&px.rgba(), pw, ph, ImageFormat::Png) else {
            self.notes.push("An image could not be encoded and was left out.".into());
            return;
        };
        let b64 = sheet_db::b64::encode(&png);
        let (rep_x, rep_y) = bg_repeat.tiles();
        if (rep_x || rep_y) && let Some((tw, th)) = bg_size.and_then(|sz| tile_size(sz, w, h, Some(natural))).or(Some(natural))
            && tw >= 1.0 && th >= 1.0
        {
            let pat = self.id("pat");
            let pw_tile = if rep_x { tw } else { w.max(tw) };
            let ph_tile = if rep_y { th } else { h.max(th) };
            let _ = write!(
                self.defs,
                r#"<pattern id="{pat}" patternUnits="userSpaceOnUse" x="{}" y="{}" width="{}" height="{}"><image width="{}" height="{}" preserveAspectRatio="none" href="data:image/png;base64,{b64}"/></pattern>"#,
                num(x), num(y), num(pw_tile), num(ph_tile), num(tw), num(th)
            );
            let attrs = format!(r#" fill="url(#{pat})""#);
            self.body.push_str(&shape_element([x, y, w, h], radii, &attrs));
            return;
        }
        let fit = match bg_size.map(str::trim) {
            Some(s) if s.eq_ignore_ascii_case("contain") => ObjectFit::Contain,
            Some(s) if s.eq_ignore_ascii_case("fill") || s == "100% 100%" => ObjectFit::Fill,
            _ => ObjectFit::Cover,
        };
        let [dx, dy, iw, ih] = match bg_size.and_then(|sz| tile_size(sz, w, h, Some(natural))) {
            Some((tw, th)) => [0.0, 0.0, tw, th],
            None => fitted(fit, natural, w, h),
        };
        let clip = self.id("clip");
        let _ = write!(self.defs, r#"<clipPath id="{clip}">{}</clipPath>"#, shape_element([x, y, w, h], radii, ""));
        let _ = write!(
            self.body,
            r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" clip-path="url(#{clip})" href="data:image/png;base64,{b64}"/>"#,
            num(x + dx), num(y + dy), num(iw), num(ih)
        );
    }

    fn content(&mut self, id: &str, content: &Content, s: &ComputedStyle, rect: [f32; 4], radii: [f32; 4]) {
        let [x, y, w, h] = rect;
        match content {
            Content::Svg => {
                let inner = self.scene.doc.portable_node_html(id);
                let resolved = resolve_inline_svg(&inner, s.color, [x, y, w, h]);
                self.body.push_str(&resolved);
            }
            Content::Image { src } => {
                self.image(src, rect, radii, s.object_fit);
            }
            Content::Field(run) => {
                let pl = s.padding.left.fixed().unwrap_or(0.0) + s.border.left.used_width();
                let pt = s.padding.top.fixed().unwrap_or(0.0) + s.border.top.used_width();
                let pr = s.padding.right.fixed().unwrap_or(0.0) + s.border.right.used_width();
                let line = run.base.line_height;
                let top = if run.wrap { pt } else { ((h - line) / 2.0).max(0.0) };
                self.text(run, s, [x + pl, y + top, (w - pl - pr).max(0.0), line], None);
            }
            Content::Box | Content::Text(_) => {}
        }
        if self.scene.doc.element(id).is_some_and(|e| e.attributes.contains_key(sheet_shaders::NAME_ATTRIBUTE)) {
            if let Some(px) = self.scene.shaders.nodes.get(id) {
                let (pw, ph) = px.size();
                if let Ok(png) = encode(&px.rgba(), pw, ph, ImageFormat::Png) {
                    let clip = self.id("clip");
                    let _ = write!(self.defs, r#"<clipPath id="{clip}">{}</clipPath>"#, shape_element(rect, radii, ""));
                    let _ = write!(
                        self.body,
                        r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" clip-path="url(#{clip})" href="data:image/png;base64,{}"/>"#,
                        num(x), num(y), num(w), num(h), sheet_db::b64::encode(&png)
                    );
                } else {
                    self.notes.push("Shaders were left out; export PNG to see them.".into());
                }
            } else {
                self.notes.push("Shaders were left out; export PNG to see them.".into());
            }
        }
    }

    /// An `<image>` with the decoded pixels inlined as PNG, clipped to `rect`/`radii`.
    fn image(&mut self, src: &str, [x, y, w, h]: [f32; 4], radii: [f32; 4], fit: ObjectFit) {
        let Some((px, natural)) = self.images.get(src) else {
            self.notes.push("Images that were still loading or broken were left out.".into());
            return;
        };
        let (pw, ph) = px.size();
        let Ok(png) = encode(&px.rgba(), pw, ph, ImageFormat::Png) else {
            self.notes.push("An image could not be encoded and was left out.".into());
            return;
        };
        let clip = self.id("clip");
        let [dx, dy, iw, ih] = fitted(fit, natural, w, h);
        let _ = write!(self.defs, r#"<clipPath id="{clip}">{}</clipPath>"#, shape_element([x, y, w, h], radii, ""));
        let _ = write!(
            self.body,
            r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" clip-path="url(#{clip})" href="data:image/png;base64,{}"/>"#,
            num(x + dx), num(y + dy), num(iw), num(ih), sheet_db::b64::encode(&png)
        );
    }

    /// A text run broken into the lines Rune shapes: one `<text>` element per text block with
    /// `<tspan x="..." y="...">` lines so Figma imports it as a single editable multi-line text node.
    fn text(&mut self, run: &TextRun, s: &ComputedStyle, [x, y, w, _]: [f32; 4], extra_attrs: Option<&str>) {
        if run.is_blank() {
            return;
        }
        let lines: Vec<(std::ops::Range<usize>, f32, f32)> = crate::text_host::with_review_text(run, w, |layout, visible| {
            (0..visible)
                .filter_map(|i| layout.get(i))
                .map(|line| {
                    let m = line.metrics();
                    (line.text_range(), m.offset + m.indent, m.baseline)
                })
                .collect()
        });
        let non_empty: Vec<_> = lines
            .into_iter()
            .filter_map(|(range, left, baseline)| {
                let text = run.text.get(range.clone())?.trim_end_matches(['\n', '\r']);
                (!text.trim().is_empty()).then_some((range.start, range.start + text.len(), left, baseline))
            })
            .collect();
        if non_empty.is_empty() {
            return;
        }
        let base = &run.base;
        let family = xml(&clean_font_family(&base.family));
        let mut shadow = String::new();
        if let Some(sh) = s.text_shadows().first() {
            let c = sh.color.resolve(base.color);
            let id = self.id("tshadow");
            let _ = write!(
                self.defs,
                r#"<filter id="{id}" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dx="{}" dy="{}" stdDeviation="{}" flood-color="{}" flood-opacity="{}"/></filter>"#,
                num(sh.x), num(sh.y), num(sh.blur / 2.0), rgb_hex(c), num(c.a.clamp(0.0, 1.0))
            );
            shadow = format!(r#" filter="url(#{id})""#);
        }
        let extra = extra_attrs.unwrap_or("");
        let single_line = non_empty.len() == 1;
        let (first_left, first_baseline) = (non_empty[0].2, non_empty[0].3);
        let pos_attr = if single_line {
            format!(r#" x="{}" y="{}""#, num(x + first_left), num(y + first_baseline))
        } else {
            String::new()
        };
        let _ = write!(
            self.body,
            r#"<text{extra}{pos_attr}{} font-family="{family}" font-size="{}" font-weight="{}"{}{}{} xml:space="preserve"{shadow}{}>"#,
            if run.direction.is_rtl() { r#" direction="rtl" unicode-bidi="embed" text-anchor="end""# } else { "" },
            num(base.size),
            num(base.weight),
            if base.italic { r#" font-style="italic""# } else { "" },
            if base.letter_spacing.abs() > 0.001 { format!(r#" letter-spacing="{}""#, num(base.letter_spacing)) } else { String::new() },
            fill_attrs(base.color),
            decoration(run),
        );
        for (start, end, left, baseline) in non_empty {
            let mut at = start;
            let mut first_span_in_line = true;
            while at < end {
                let span = run.spans.iter().find(|sp| sp.start <= at && sp.end > at);
                let next = span.map_or_else(
                    || run.spans.iter().filter(|sp| sp.start > at).map(|sp| sp.start).min().unwrap_or(end),
                    |sp| sp.end,
                ).min(end);
                let next = if next <= at { end } else { next };
                let piece = run.text.get(at..next).unwrap_or("");
                let mut attrs = String::new();
                if !single_line && first_span_in_line {
                    let _ = write!(attrs, r#" x="{}" y="{}""#, num(x + left), num(y + baseline));
                }
                if let Some(sp) = span {
                    if let Some(c) = sp.color {
                        attrs.push_str(&fill_attrs(c));
                    }
                    if let Some(size) = sp.size {
                        let _ = write!(attrs, r#" font-size="{}""#, num(size));
                    }
                    if let Some(weight) = sp.weight {
                        let _ = write!(attrs, r#" font-weight="{}""#, num(weight));
                    }
                    if sp.italic {
                        attrs.push_str(r#" font-style="italic""#);
                    }
                    if let Some(family) = &sp.family {
                        let _ = write!(attrs, r#" font-family="{}""#, xml(&clean_font_family(family)));
                    }
                    if let Some(spacing) = sp.letter_spacing {
                        let _ = write!(attrs, r#" letter-spacing="{}""#, num(spacing));
                    }
                    if sp.underline.is_some() {
                        attrs.push_str(r#" text-decoration="underline""#);
                    }
                }
                if !attrs.is_empty() {
                    let _ = write!(self.body, "<tspan{attrs}>{}</tspan>", xml(piece));
                } else {
                    self.body.push_str(&xml(piece));
                }
                first_span_in_line = false;
                at = next;
            }
        }
        self.body.push_str("</text>");
    }
}

fn decoration(run: &TextRun) -> &'static str {
    match (run.underline, run.line_through) {
        (true, true) => r#" text-decoration="underline line-through""#,
        (true, false) => r#" text-decoration="underline""#,
        (false, true) => r#" text-decoration="line-through""#,
        (false, false) => "",
    }
}

fn uniform_border_side(sides: &[Border; 4]) -> Option<Border> {
    let first = sides[0];
    let w = first.used_width();
    if w <= 0.0 || !first.color.is_visible() {
        return None;
    }
    let same = sides[1..].iter().all(|s| {
        (s.used_width() - w).abs() < 0.01
            && s.style == first.style
            && (s.color.r - first.color.r).abs() < 0.002
            && (s.color.g - first.color.g).abs() < 0.002
            && (s.color.b - first.color.b).abs() < 0.002
            && (s.color.a - first.color.a).abs() < 0.002
    });
    same.then_some(first)
}

fn border_dash(side: Border) -> String {
    match side.style {
        BorderStyle::Dashed => format!(r#" stroke-dasharray="{} {}""#, num(side.width * 3.0), num(side.width * 3.0)),
        BorderStyle::Dotted => format!(r#" stroke-dasharray="{} {}""#, num(side.width), num(side.width)),
        _ => String::new(),
    }
}

/// Pre-multiplies `T(px, py) * M(a,b,c,d,e,f) * T(-px, -py)` into a single SVG transform string.
fn collapsed_transform(rect: [f32; 4], s: &ComputedStyle) -> Option<String> {
    if s.transforms().is_empty() {
        return None;
    }
    let t = BoxTransform::new(rect, s);
    let [px, py] = t.pivot;
    let [a, b, c, d, e, f] = t.matrix;
    let tx = a * (-px) + c * (-py) + e + px;
    let ty = b * (-px) + d * (-py) + f + py;
    let linear_id = (a - 1.0).abs() < 1e-4 && b.abs() < 1e-4 && c.abs() < 1e-4 && (d - 1.0).abs() < 1e-4;
    if linear_id {
        if tx.abs() < 0.005 && ty.abs() < 0.005 {
            None
        } else {
            Some(format!("translate({} {})", num(tx), num(ty)))
        }
    } else {
        Some(format!("matrix({} {} {} {} {} {})", num(a), num(b), num(c), num(d), num(tx), num(ty)))
    }
}

/// Positions a serialized inline `<svg>` in a single `<svg x y width height ...>` element and
/// resolves `currentColor` to the computed CSS `color`.
fn resolve_inline_svg(html: &str, current_color: Rgba, [x, y, w, h]: [f32; 4]) -> String {
    let Some(mut rest) = html.strip_prefix("<svg") else { return String::new() };
    let mut svg = format!(r#"<svg x="{}" y="{}" width="{}" height="{}" overflow="visible""#, num(x), num(y), num(w), num(h));
    let mut has_color_attr = false;
    loop {
        rest = rest.trim_start();
        if rest.starts_with('>') || rest.starts_with("/>") {
            if !has_color_attr {
                let _ = write!(svg, r#" color="{}""#, rgb_hex(current_color));
            }
            svg.push_str(rest);
            return replace_current_color(&svg, current_color);
        }
        let Some((name, value)) = rest.split_once("=\"") else { return String::new() };
        let Some(end) = value.find('"') else { return String::new() };
        let val = &value[..end];
        if name == "color" {
            has_color_attr = true;
        }
        if !matches!(name, "x" | "y" | "width" | "height" | "class" | "style") {
            let _ = write!(svg, r#" {name}="{val}""#);
        }
        rest = &value[end + 1..];
    }
}

fn replace_current_color(svg: &str, color: Rgba) -> String {
    let hex = rgb_hex(color);
    let mut out = String::with_capacity(svg.len());
    let bytes = svg.as_bytes();
    let needle = b"currentcolor";
    let mut i = 0;
    while i < bytes.len() {
        if i + needle.len() <= bytes.len()
            && bytes[i..i + needle.len()].eq_ignore_ascii_case(needle)
        {
            out.push_str(&hex);
            i += needle.len();
        } else {
            let ch = svg[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// Emits `<rect>` when all four corner radii match, otherwise `<path>`.
fn shape_element([x, y, w, h]: [f32; 4], radii: [f32; 4], attrs: &str) -> String {
    let max = (w.min(h) / 2.0).max(0.0);
    let [tl, tr, br, bl] = radii.map(|r| r.clamp(0.0, max));
    let uniform = (tl - tr).abs() < 0.01 && (tl - br).abs() < 0.01 && (tl - bl).abs() < 0.01;
    if uniform {
        let rx = if tl > 0.005 { format!(r#" rx="{}""#, num(tl)) } else { String::new() };
        format!(r#"<rect x="{}" y="{}" width="{}" height="{}"{rx}{attrs}/>"#, num(x), num(y), num(w), num(h))
    } else {
        format!(r#"<path d="{}"{attrs}/>"#, rounded_path([x, y, w, h], [tl, tr, br, bl]))
    }
}

/// A rectangle with per-corner radii (top-left, top-right, bottom-right, bottom-left) as path data.
fn rounded_path([x, y, w, h]: [f32; 4], r: [f32; 4]) -> String {
    let max = (w.min(h) / 2.0).max(0.0);
    let [tl, tr, br, bl] = r.map(|r| r.clamp(0.0, max));
    if tl + tr + br + bl <= 0.0 {
        return format!("M{} {}h{}v{}h{}Z", num(x), num(y), num(w), num(h), num(-w));
    }
    format!(
        "M{} {}H{}A{tr} {tr} 0 0 1 {} {}V{}A{br} {br} 0 0 1 {} {}H{}A{bl} {bl} 0 0 1 {} {}V{}A{tl} {tl} 0 0 1 {} {}Z",
        num(x + tl), num(y), num(x + w - tr), num(x + w), num(y + tr), num(y + h - br), num(x + w - br), num(y + h),
        num(x + bl), num(x), num(y + h - bl), num(y + tl), num(x + tl), num(y),
        tl = num(tl), tr = num(tr), br = num(br), bl = num(bl)
    )
}

fn fill_attrs(c: Rgba) -> String {
    let hex = rgb_hex(c);
    if c.a >= 0.999 {
        format!(r#" fill="{hex}""#)
    } else {
        format!(r#" fill="{hex}" fill-opacity="{}""#, num(c.a.clamp(0.0, 1.0)))
    }
}

fn stroke_attrs(c: Rgba) -> String {
    let hex = rgb_hex(c);
    if c.a >= 0.999 {
        format!(r#" stroke="{hex}""#)
    } else {
        format!(r#" stroke="{hex}" stroke-opacity="{}""#, num(c.a.clamp(0.0, 1.0)))
    }
}

fn rgb_hex(c: Rgba) -> String {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))
}

fn clean_font_family(family: &str) -> String {
    family
        .split(',')
        .map(|part| part.trim().trim_matches(|c| c == '"' || c == '\''))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn sanitize_svg_id(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut prev_space = false;
    for ch in trimmed.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '-' || ch == '.' {
            out.push(ch);
            prev_space = false;
        } else if !prev_space && !out.is_empty() {
            out.push(' ');
            prev_space = true;
        }
    }
    let out = out.trim().to_owned();
    if out.is_empty() {
        return String::new();
    }
    if out.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '-' || c == '.') {
        format!("layer-{out}")
    } else {
        out
    }
}

/// A number with at most two decimals and no trailing zeros.
fn num(v: f32) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let s = format!("{:.2}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_owned() }
}

fn xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}
