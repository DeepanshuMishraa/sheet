//! Owned canvas fixtures for the native lens compositor and PNG exporter.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use image::ImageEncoder;
use rune::compose::{Compositor, Frame};
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
use rune::{Env, Runtime, wgpu};
use sheet_model::{Document, ElementNode, Namespace, Node, Operation, Transaction};
use sheet_render::{CaptureOptions, ImageFormat};

use crate::{App, ThemeChoice, lens::GlassCompositor, view};

const VIEWPORT: (u32, u32) = (1024, 720);
const ARTBOARD: (u32, u32) = (840, 520);
const FRAME: &str = "glass-benchmark";
const LENSES: usize = 20;
const PAN: [f32; 2] = [48.0, 44.0];

fn element(
    id: impl Into<String>,
    parent: Option<&str>,
    order: f64,
    tag: &str,
    attributes: BTreeMap<String, String>,
    styles: BTreeMap<String, String>,
) -> Node {
    Node::Element(ElementNode {
        id: id.into(),
        parent_id: parent.map(str::to_owned),
        order,
        namespace: Namespace::Html,
        tag: tag.into(),
        attributes,
        styles,
    })
}

fn px(value: usize) -> String {
    format!("{value}px")
}

fn backdrop() -> String {
    // A smooth color field with enough high-frequency detail to show refraction and frost.
    // Every pixel is generated here, so the fixture requires no assets or network.
    let (w, h) = ARTBOARD;
    let image = image::RgbImage::from_fn(w, h, |x, y| {
        let stripes = if (x / 16 + y / 22) % 2 == 0 { 62 } else { 0 };
        let weave = ((x + 2 * y) % 19) as u8;
        image::Rgb([
            30 + (x * 130 / w) as u8 + stripes,
            34 + (y * 145 / h) as u8 + weave,
            92 + ((w - x) * 80 / w) as u8 + stripes,
        ])
    });
    let mut raw = Vec::new();
    image::codecs::png::PngEncoder::new(&mut raw)
        .write_image(image.as_raw(), w, h, image::ExtendedColorType::Rgb8)
        .expect("make fixture backdrop");
    format!("data:image/png;base64,{}", sheet_db::b64::encode(&raw))
}

fn fixture(doc: &Document, image: &str, glass: bool) -> Document {
    let artboard = element(
        FRAME,
        None,
        0.0,
        "div",
        [("data-name".into(), "Glass study".into())].into(),
        [
            ("position".into(), "absolute".into()),
            ("left".into(), "24px".into()),
            ("top".into(), "16px".into()),
            ("width".into(), px(ARTBOARD.0 as usize)),
            ("height".into(), px(ARTBOARD.1 as usize)),
            ("background".into(), "#182c4f".into()),
            ("overflow".into(), "hidden".into()),
        ]
        .into(),
    );
    let photo = element(
        "texture",
        Some(FRAME),
        0.0,
        "img",
        [("src".into(), image.into())].into(),
        [
            ("position".into(), "absolute".into()),
            ("left".into(), "0px".into()),
            ("top".into(), "0px".into()),
            ("width".into(), "100%".into()),
            ("height".into(), "100%".into()),
        ]
        .into(),
    );
    let mut ops = vec![
        Operation::NodeInsert { node: artboard },
        Operation::NodeInsert { node: photo },
    ];
    for i in 0..LENSES {
        let mut styles: BTreeMap<String, String> = [
            ("position".into(), "absolute".into()),
            ("left".into(), px(42 + i % 5 * 154)),
            ("top".into(), px(35 + i / 5 * 116)),
            ("width".into(), "132px".into()),
            ("height".into(), "86px".into()),
            (
                "border-radius".into(),
                if i % 2 == 0 { "18px" } else { "43px" }.into(),
            ),
        ]
        .into();
        if glass {
            styles.extend([
                ("--glass".into(), "regular".into()),
                ("--glass-frost".into(), "0.48".into()),
                ("--glass-tint".into(), "#e9f5ff40".into()),
                ("--glass-depth".into(), "12px".into()),
                ("--glass-refraction".into(), "0.8".into()),
                ("--glass-rim".into(), "0.62".into()),
            ]);
        }
        let node = element(
            format!("lens-{i}"),
            Some(FRAME),
            i as f64 + 1.0,
            "div",
            Default::default(),
            styles,
        );
        ops.push(Operation::NodeInsert { node });
    }
    doc.apply(&Transaction::new("Make glass test fixture", ops))
        .expect("valid fixture")
        .document
}

fn runtime(scale: u32, image: &str, glass: bool) -> Runtime<App> {
    let mut app = App::init_at(":memory:".into(), true);
    app.theme_choice = ThemeChoice::Light;
    let db = app.db.as_ref().expect("database");
    let design = db.create("Glass test fixture").expect("create design");
    let source = db.get(&design.id).expect("get empty doc");
    let doc = fixture(&source.document, image, glass);
    db.save(&design.id, &doc, source.summary.revision)
        .expect("save fixture");
    app.open(&design.id);
    if let Some(ed) = app.editor_mut() {
        ed.left_open = false;
        ed.right_open = false;
        ed.select(None);
    }
    let mut rt = Runtime::new(
        app,
        view,
        (VIEWPORT.0 as f32, VIEWPORT.1 as f32),
        Env::new(false, scale as f32),
    );
    rt.frame(0.0);
    pan(&mut rt, PAN);
    rt.frame(1.0);
    rt
}

fn pan(rt: &mut Runtime<App>, at: [f32; 2]) {
    rt.update(|app, tx| {
        let ed = app.editor_mut().expect("editor visible");
        ed.set_camera(at, 1.0);
        tx.live_only();
    });
}

struct Target<'a> {
    gpu: &'a Gpu,
    renderer: Renderer,
    output: Offscreen,
    glass: GlassCompositor,
}

impl<'a> Target<'a> {
    fn new(gpu: &'a Gpu, scale: u32) -> Self {
        Self {
            gpu,
            renderer: Renderer::new(&gpu.device, OFFSCREEN_FORMAT),
            output: Offscreen::new(&gpu.device, VIEWPORT.0 * scale, VIEWPORT.1 * scale),
            glass: GlassCompositor::default(),
        }
    }

    fn draw(
        &mut self,
        rt: &mut Runtime<App>,
        dt: f64,
        update_ms: f64,
        readback: bool,
    ) -> wgpu::SubmissionIndex {
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        let size = (self.output.width, self.output.height);
        let mut encoder = device.create_command_encoder(&Default::default());
        self.renderer.upload_images(device, queue, &mut rt.images);
        self.renderer
            .prepare_surfaces(device, queue, &rt.surfaces, size);
        self.glass.render(&mut Frame {
            device,
            queue,
            encoder: &mut encoder,
            target: &self.output.view,
            format: OFFSCREEN_FORMAT,
            size,
            dt,
            update_ms,
            rt,
            ui: &mut self.renderer,
        });
        if readback {
            self.output.copy(&mut encoder);
        }
        self.renderer.submit(queue, encoder)
    }
}

fn gpu() -> Option<Gpu> {
    match Gpu::try_new(Gpu::instance(), None) {
        Ok(gpu) => Some(gpu),
        Err(error) if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() => {
            eprintln!("Glass test skipped: {error}");
            None
        }
        Err(error) => panic!("GPU: {error}"),
    }
}

fn canvas_lenses(rt: &Runtime<App>) -> usize {
    rt.effect_slots()
        .filter(|s| s.mark != crate::lens::LENS)
        .count()
}

#[test]
fn glass_canvas_png_equivalence() {
    let Some(gpu) = gpu() else { return };
    let image = backdrop();
    for scale in [1, 3] {
        let mut rt = runtime(scale, &image, true);
        let mut target = Target::new(&gpu, scale);
        // Draw twice to settle memoized elements and decoded images before reading back.
        target.draw(&mut rt, 0.0, 0.0, false);
        rt.frame(1.016);
        assert_eq!(canvas_lenses(&rt), LENSES);
        target.draw(&mut rt, 0.016, 0.0, true);
        let window = target.output.read(&gpu.device);
        let ed = rt.state.editor().expect("editor");
        let [x, y, w, h] = ed.displayed_rect(FRAME).expect("frame rect");
        assert_eq!((w as u32, h as u32), ARTBOARD);
        let left = ((ed.viewport[0] + ed.pan[0] + x) * scale as f32).round() as u32;
        let top = ((ed.viewport[1] + ed.pan[1] + y) * scale as f32).round() as u32;
        assert!(left + ARTBOARD.0 * scale <= target.output.width);
        assert!(top + ARTBOARD.1 * scale <= target.output.height);

        let capture = sheet_render::capture(
            Rc::clone(&ed.doc),
            &CaptureOptions {
                root: Some(FRAME),
                width: sheet_render::page_box(&ed.doc, &None).0,
                pixel_ratio: scale as f32,
                format: ImageFormat::Png,
                images: &ed.images,
            },
        )
        .expect("export PNG");
        let mut differing = 0usize;
        let mut max_channel_delta = 0;
        let mut total_delta = 0u64;
        let mut more_than_one = 0usize;
        let exported = image::load_from_memory(&capture.bytes)
            .expect("read PNG")
            .into_rgba8();
        assert_eq!(
            exported.dimensions(),
            (ARTBOARD.0 * scale, ARTBOARD.1 * scale)
        );
        let mut without_glass = (*ed.doc).clone();
        for i in 0..LENSES {
            if let Some(Node::Element(lens)) = without_glass.nodes.get_mut(&format!("lens-{i}")) {
                lens.styles.remove("--glass");
            }
        }
        let baseline = sheet_render::capture(
            Rc::new(without_glass),
            &CaptureOptions {
                root: Some(FRAME),
                width: sheet_render::page_box(&ed.doc, &None).0,
                pixel_ratio: scale as f32,
                format: ImageFormat::Png,
                images: &ed.images,
            },
        )
        .expect("PNG control without glass");
        let baseline = image::load_from_memory(&baseline.bytes)
            .expect("read control PNG")
            .into_rgba8();
        for i in 0..LENSES {
            let x = (42 + i as u32 % 5 * 154 + 66) * scale;
            let y = (35 + i as u32 / 5 * 116 + 43) * scale;
            assert_ne!(
                exported.get_pixel(x, y),
                baseline.get_pixel(x, y),
                "lens {i} must affect its backdrop"
            );
        }
        for (x, y, rgba) in exported.enumerate_pixels() {
            let start = 4 * ((top + y) * target.output.width + left + x) as usize;
            let delta = rgba
                .0
                .into_iter()
                .zip(&window[start..start + 4])
                .map(|(a, b)| a.abs_diff(*b))
                .fold(0, u8::max);
            differing += usize::from(delta != 0);
            more_than_one += usize::from(delta > 1);
            max_channel_delta = max_channel_delta.max(delta);
            total_delta += u64::from(delta);
        }
        let pixels = u64::from(exported.width()) * u64::from(exported.height());
        println!(
            "{scale}× glass PNG parity: {differing}/{pixels} different pixels, {more_than_one} differ by more than one, max channel delta {max_channel_delta}, mean of pixel maxima {:.5}",
            total_delta as f64 / pixels as f64
        );
        // Rune seeds its frost grain in output pixels. The export's origin is the artboard,
        // so quantization can differ slightly from the editor even when the lenses agree.
        assert!(
            max_channel_delta <= 3 && total_delta * 2 <= pixels,
            "native artboard and capture at {scale}× drift beyond the frost-grain tolerance"
        );
    }
}

#[test]
#[ignore = "manual native GPU timing benchmark"]
fn glass_pan_benchmark() {
    let Some(gpu) = gpu() else { return };
    let image = backdrop();
    let adapter = gpu.adapter.get_info();
    const WARMUP: usize = 24;
    const SAMPLES: usize = 120;
    const BUDGET: f64 = 1000.0 / 60.0;
    println!(
        "{} ({:?}), {WARMUP} warm-up frames, {SAMPLES} measured frames per row",
        adapter.name, adapter.backend
    );
    println!(
        "Serial CPU/GPU completion: scale glass frame_px median_ms p95_ms max_ms mean_fps over_60hz_budget"
    );
    for scale in [1, 2] {
        for glass in [false, true] {
            let mut rt = runtime(scale, &image, glass);
            let mut target = Target::new(&gpu, scale);
            let mut timings = Vec::with_capacity(SAMPLES);
            for i in 0..WARMUP + SAMPLES {
                let start = Instant::now();
                submit_pan(&mut target, &mut rt, i);
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .expect("complete frame on GPU");
                let duration = start.elapsed().as_secs_f64() * 1000.0;
                if i >= WARMUP {
                    timings.push(duration);
                }
                if i == WARMUP {
                    assert_eq!(canvas_lenses(&rt), if glass { LENSES } else { 0 });
                }
            }
            timings.sort_by(f64::total_cmp);
            let avg = timings.iter().sum::<f64>() / SAMPLES as f64;
            let median = (timings[SAMPLES / 2 - 1] + timings[SAMPLES / 2]) / 2.0;
            let p95 = timings[(SAMPLES * 95).div_ceil(100) - 1];
            let worst = timings[SAMPLES - 1];
            let misses = timings.iter().filter(|&&ms| ms > BUDGET).count();
            println!(
                "{scale}× {:>5} {}x{} {median:.2} {p95:.2} {worst:.2} {:.1} {misses}/{SAMPLES}",
                if glass { LENSES } else { 0 },
                target.output.width,
                target.output.height,
                1000.0 / avg
            );
        }
    }
    println!(
        "Pipelined throughput, at most two submissions in flight: scale glass frame_px mean_fps"
    );
    for scale in [1, 2] {
        let mut rt = runtime(scale, &image, true);
        let mut target = Target::new(&gpu, scale);
        let mut pending = None;
        let mut started = Instant::now();
        for i in 0..WARMUP + SAMPLES {
            if i == WARMUP {
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .expect("drain warm-up frames");
                pending = None;
                started = Instant::now();
            }
            let next = submit_pan(&mut target, &mut rt, i);
            if let Some(previous) = pending.replace(next) {
                gpu.device
                    .poll(wgpu::PollType::Wait {
                        submission_index: Some(previous),
                        timeout: None,
                    })
                    .expect("complete oldest of the two queued frames");
            }
        }
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("complete final measured frame");
        let fps = SAMPLES as f64 / started.elapsed().as_secs_f64();
        println!(
            "{scale}× {LENSES:>5} {}x{} {fps:.1}",
            target.output.width, target.output.height
        );
    }
}

fn submit_pan(
    target: &mut Target<'_>,
    rt: &mut Runtime<App>,
    sample: usize,
) -> wgpu::SubmissionIndex {
    let phase = sample as f32 * 0.09;
    let start = Instant::now();
    pan(
        rt,
        [PAN[0] + 24.0 * phase.sin(), PAN[1] + 14.0 * phase.cos()],
    );
    rt.frame(2.0 + sample as f64 / 60.0);
    let update_ms = start.elapsed().as_secs_f64() * 1000.0;
    target.draw(rt, 1.0 / 60.0, update_ms, false)
}
