//! Offscreen captures: a page or one node rendered by Rune's GPU renderer with no window, read
//! back and encoded as PNG or JPG. The same paint code draws the editor canvas, so a capture
//! shows what the person sees.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
use rune::{Color, Cx, El, Runtime, el};
use sheet_css::StyledTree;
use sheet_css::color::parse_color;
use sheet_layout::Layout;
use sheet_model::Document;

use crate::paint::{Paint, content_bounds};
use crate::text_host::color;
use crate::{lay_out_in, page_box, page_of};

/// The largest side a capture may have, in device pixels: GPUs refuse bigger textures.
pub const MAX_SIDE: u32 = 8_192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}

impl ImageFormat {
    pub fn mime(self) -> &'static str {
        match self {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
        }
    }
}

#[derive(Clone)]
pub struct CaptureOptions<'a> {
    /// A node to capture alone; `None` captures Page 1.
    pub root: Option<&'a str>,
    /// The viewport width Page 1 lays out in, in CSS px.
    pub width: f32,
    /// Device pixels per CSS px.
    pub pixel_ratio: f32,
    pub format: ImageFormat,
    /// Where `<img>` and `url()` images come from; captures load remote ones inline.
    pub images: &'a crate::Images,
}

#[derive(Clone, Debug)]
pub struct Captured {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub format: ImageFormat,
}

#[derive(Debug)]
pub enum CaptureError {
    MissingNode(String),
    /// The node exists but lays out to nothing (hidden, or zero-sized).
    NotDrawn(String),
    TooLarge { width: u32, height: u32 },
    Gpu(String),
    Encode(String),
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::MissingNode(id) => write!(f, "Web node \"{id}\" does not exist. Read the tree with getWebDocument for current ids. Nothing was rendered."),
            CaptureError::NotDrawn(id) => write!(f, "Web node \"{id}\" is not drawn (hidden, display: none, or zero-sized), so there is nothing to capture. Nothing was rendered."),
            CaptureError::TooLarge { width, height } => write!(f, "The image would be {width}×{height} pixels, over the {MAX_SIDE}px limit per side. Use a smaller width, pixelRatio, or a rootId. Nothing was rendered."),
            CaptureError::Gpu(e) => write!(f, "No GPU was available to render the capture ({e}). The design is untouched; retry, or read it with getWebDocument."),
            CaptureError::Encode(e) => write!(f, "The capture rendered but could not be encoded ({e}). The design is untouched."),
        }
    }
}

impl std::error::Error for CaptureError {}

struct Scene {
    doc: Rc<Document>,
    styled: StyledTree,
    layout: Layout,
    /// Isolate a mobile screen from other canvas layers in its design.
    screen: Option<usize>,
    /// The region captured, in page CSS px.
    region: [f32; 4],
    background: Color,
    /// Each shader box's still frame, rendered before the scene is drawn.
    shaders: Frames,
    images: crate::Images,
}

/// Pixels by node id.
#[derive(Default)]
pub struct Frames(pub HashMap<String, rune::Pixels>);

impl crate::Media for Frames {
    fn shader(&self, node: &str) -> Option<rune::Pixels> {
        self.0.get(node).cloned()
    }
}

/// Renders every shader box laid out in `layout` once, at `scale` device pixels per px.
pub fn shader_stills(gpu: &Gpu, doc: &Document, styled: &StyledTree, layout: &Layout, scale: f32) -> Frames {
    shader_stills_at(gpu, doc, styled, layout, scale.max(2.0))
}

/// Page 1 of `doc` (already laid out as `styled`/`layout`) fitted into a `size` box with
/// `pad` CSS px around it, drawn once at `ratio` device pixels per px: an image the file list
/// shows in place of thousands of live elements. `None` when the page draws nothing.
pub fn thumbnail(doc: Rc<Document>, styled: StyledTree, layout: Layout, size: (f32, f32), pad: f32, ratio: f32, images: &crate::Images) -> Result<Option<rune::Pixels>, CaptureError> {
    let Some(b) = content_bounds(&layout) else { return Ok(None) };
    let (w, h) = size;
    let k = ((w - pad * 2.0) / b[2].max(1.0)).min((h - pad * 2.0) / b[3].max(1.0)).min(1.0);
    // The page's own coordinates that land at the thumbnail's top-left corner, at scale `k`.
    let region = [b[0] - ((w - b[2] * k) / 2.0) / k, b[1] - ((h - b[3] * k) / 2.0) / k, w / k, h / k];
    let stage = doc.stage_color(&None).and_then(parse_color).map(|c| color(c.resolve(sheet_css::Rgba::BLACK)));
    let gpu = gpu()?;
    let shaders = shader_stills_at(&gpu, &doc, &styled, &layout, (k * ratio).clamp(0.25, 2.0));
    let scene = Scene { doc, styled, layout, screen: None, region, background: stage.unwrap_or(Color::TRANSPARENT), shaders, images: images.clone() };
    let (pw, ph) = ((w * ratio).ceil() as u32, (h * ratio).ceil() as u32);
    // The scene lays out at page size and the device scale shrinks it into the thumbnail.
    let mut rt = Runtime::new(scene, view, (region[2], region[3]), rune::Env::new(false, k * ratio));
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let target = Offscreen::new(&gpu.device, pw.max(1), ph.max(1));
    rt.frame(0.0);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
    Ok(Some(rune::Pixels::from_rgba(pw.max(1), ph.max(1), target.read(&gpu.device))))
}

fn shader_stills_at(gpu: &Gpu, doc: &Document, styled: &StyledTree, layout: &Layout, scale: f32) -> Frames {
    let mut out = Frames::default();
    let mut renderer: Option<sheet_shaders::Renderer> = None;
    for b in layout.boxes.iter().filter(|b| !b.anonymous) {
        let Some(id) = styled.nodes[b.styled].node_id() else { continue };
        let Some((shader, params)) = sheet_shaders::info(doc.nodes.get(id)) else { continue };
        let r = renderer.get_or_insert_with(|| sheet_shaders::Renderer::new(gpu));
        // A shader that cannot draw leaves its box as plain CSS, as the TS editor does.
        if let Ok(f) = r.render(shader, &params, (b.rect[2], b.rect[3]), scale, sheet_shaders::STILL_SECONDS) {
            out.0.insert(id.to_owned(), rune::Pixels::from_rgba(f.width, f.height, f.rgba));
        }
    }
    out
}

fn view(s: &Scene, _: &mut Cx<Scene>) -> El {
    let paint = Paint { layout: &s.layout, styled: &s.styled, doc: &s.doc, media: &s.shaders, images: &s.images, skip: None };
    let world = match s.screen {
        Some(i) => el().child(paint.boxed(i, [0.0, 0.0], &|_| None).unwrap_or_else(el)),
        None => paint.world(None, &|_| None),
    }.absolute(-s.region[0], -s.region[1]);
    el().size(s.region[2], s.region[3]).fill(s.background).clip_rounded(0.0).child(world)
}

thread_local! {
    /// One GPU per thread: creating a device costs far more than a render.
    static GPU: RefCell<Option<Rc<Gpu>>> = const { RefCell::new(None) };
}

fn gpu() -> Result<Rc<Gpu>, CaptureError> {
    GPU.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(g) = slot.as_ref() {
            return Ok(g.clone());
        }
        let g = Rc::new(Gpu::try_new(Gpu::instance(), None).map_err(CaptureError::Gpu)?);
        *slot = Some(g.clone());
        Ok(g)
    })
}

/// The region and background a capture of `opts.root` shows, with the layout it comes from.
fn scene(doc: Rc<Document>, opts: &CaptureOptions<'_>) -> Result<Scene, CaptureError> {
    let page = match opts.root {
        Some(id) if !doc.nodes.contains_key(id) => return Err(CaptureError::MissingNode(id.to_owned())),
        Some(id) => page_of(&doc, id),
        None => None,
    };
    let size = match &page {
        None => (opts.width, page_box(&doc, &None).1),
        Some(_) => page_box(&doc, &page),
    };
    let (styled, layout) = lay_out_in(&doc, &page, size, opts.images);
    let screen = opts.root
        .filter(|id| doc.nodes.get(*id).and_then(sheet_model::frames::DeviceFrame::of).is_some())
        .and_then(|id| layout.by_node.get(id).copied());
    let stage = doc.stage_color(&page).and_then(parse_color).map(|c| color(c.resolve(sheet_css::Rgba::BLACK)));
    let region = match opts.root {
        Some(id) => layout
            .boxes
            .iter()
            .find(|b| !b.anonymous && styled.nodes[b.styled].node_id() == Some(id))
            .map(|b| b.rect)
            .filter(|r| r[2] > 0.0 && r[3] > 0.0)
            .ok_or_else(|| CaptureError::NotDrawn(id.to_owned()))?,
        None => content_bounds(&layout).unwrap_or([0.0, 0.0, size.0, size.1]),
    };
    let background = if screen.is_some() { Color::TRANSPARENT } else { stage.unwrap_or(Color::WHITE) };
    Ok(Scene { doc, styled, layout, screen, region, background, shaders: Frames::default(), images: opts.images.clone() })
}

/// Renders `opts.root` (or Page 1) of `doc` to an encoded image.
pub fn capture(doc: Rc<Document>, opts: &CaptureOptions<'_>) -> Result<Captured, CaptureError> {
    let ratio = opts.pixel_ratio.clamp(1.0, 3.0);
    let mut scene = scene(doc, opts)?;
    let (w, h) = (scene.region[2], scene.region[3]);
    let (pw, ph) = ((w * ratio).ceil() as u32, (h * ratio).ceil() as u32);
    if pw > MAX_SIDE || ph > MAX_SIDE {
        return Err(CaptureError::TooLarge { width: pw, height: ph });
    }
    let (pw, ph) = (pw.max(1), ph.max(1));
    let gpu = gpu()?;
    scene.shaders = shader_stills(&gpu, &scene.doc, &scene.styled, &scene.layout, ratio);
    let mut rt = Runtime::new(scene, view, (w, h), rune::Env::new(false, ratio));
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let target = Offscreen::new(&gpu.device, pw, ph);
    rt.frame(0.0);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
    let rgba = target.read(&gpu.device);
    encode(&rgba, pw, ph, opts.format).map(|bytes| Captured { bytes, width: pw, height: ph, format: opts.format })
}

fn encode(rgba: &[u8], w: u32, h: u32, format: ImageFormat) -> Result<Vec<u8>, CaptureError> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    let err = |e: image::ImageError| CaptureError::Encode(e.to_string());
    match format {
        ImageFormat::Png => image::codecs::png::PngEncoder::new(&mut out).write_image(rgba, w, h, image::ExtendedColorType::Rgba8).map_err(err)?,
        ImageFormat::Jpeg => {
            // JPG has no alpha: flatten over white, as a browser export does.
            let rgb: Vec<u8> = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| {
                    let a = p[3] as u32;
                    let over = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
                    [over(p[0]), over(p[1]), over(p[2])]
                })
                .collect();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).write_image(&rgb, w, h, image::ExtendedColorType::Rgb8).map_err(err)?
        }
    }
    Ok(out)
}
