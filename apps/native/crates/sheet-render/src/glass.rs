//! Composites a lens where the box painter put an effect slot, in painter order.

use rune::render::{EffectPhase, EffectSite, Renderer};
use rune::{El, Runtime, effect, wgpu};
use rune_fx::{Fx, FxFrame, FxOptions, FxRenderer, FxSlot, LensParams, Shape, rgb};
use sheet_css::glass::Material;

const CANVAS: u32 = 0x5347_0000;
const GROUP_MASK: u32 = 0xffff;

/// A glass layer filling its parent, outside the canvas: the inspector previews presets with it.
pub fn preview(glass: Material, radius: f32) -> El {
    layer(glass, [radius; 4], None)
}

pub(crate) fn layer(glass: Material, corners: [f32; 4], group: Option<usize>) -> El {
    let lane = |n: f32, max: u32| (n.clamp(0.0, 1.0) * max as f32).round() as u32;
    let tint =
        (lane(glass.tint.r, 255) << 16) | (lane(glass.tint.g, 255) << 8) | lane(glass.tint.b, 255);
    let optics = (lane(glass.frost, 63) << 18)
        | (lane(glass.rim, 63) << 12)
        | (lane(glass.shadow, 63) << 6)
        | lane(glass.tint.a, 63);
    // Rune carries exactly four floats per effect slot. These two 24-bit integers are exact
    // in f32 and avoid process-global IDs or parameter tables tied to the document lifetime.
    let group = group
        .and_then(|i| u16::try_from(i).ok())
        .and_then(|i| i.checked_add(1))
        .unwrap_or(0);
    effect(CANVAS | u32::from(group))
        .effect_data([optics as f32, tint as f32, glass.depth, glass.refraction])
        .effect_backdrop(true)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .corners(corners)
}

fn lens([optics, tint, depth, refraction]: [f32; 4]) -> LensParams {
    let optics = optics as u32;
    let lane = |shift: u32| ((optics >> shift) & 63) as f32 / 63.0;
    LensParams {
        bevel: depth,
        depth: depth * refraction,
        dispersion: refraction * 0.1,
        magnification: 1.0 + refraction * 0.035,
        frost: lane(18),
        rim: lane(12) * 2.0,
        shadow: lane(6) * 0.6,
        tint: rgb(tint as u32),
        veil: lane(0),
        ..Default::default()
    }
}

pub struct Compositing<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub encoder: &'a mut wgpu::CommandEncoder,
    pub target: &'a wgpu::TextureView,
    pub size: (u32, u32),
    pub format: wgpu::TextureFormat,
}

fn shape(slot: &rune::compose::EffectSlot<'_>) -> Shape {
    let [x, y, w, h] = slot.rect.map(|v| v / slot.scale);
    let radius = slot
        .instance
        .radii
        .iter()
        .map(|v| v.abs())
        .fold(0.0, f32::max)
        / slot.scale;
    Shape::rounded(x, y, w, h, radius)
}

fn near(first: Shape, second: Shape) -> bool {
    let a = first.rect;
    let b = second.rect;
    let dx = (a.x - b.x - b.w).max(b.x - a.x - a.w).max(0.0);
    let dy = (a.y - b.y - b.h).max(b.y - a.y - a.h).max(0.0);
    dx.hypot(dy) <= 8.0
}

#[derive(Default)]
pub struct GlassPass(Option<FxRenderer>);

impl GlassPass {
    pub fn draw<S: 'static>(
        &mut self,
        frame: Compositing<'_>,
        ui: &mut Renderer,
        rt: &mut Runtime<S>,
        extra_lens: impl Fn(u32, [f32; 4]) -> Option<LensParams>,
    ) {
        let Compositing {
            device,
            queue,
            encoder,
            target,
            size,
            format,
        } = frame;
        let mut at = Vec::new();
        let mut layers = Vec::new();
        let mut placements = Vec::new();
        let mut slots = rt.effect_slots().filter(|slot| slot.scale > 0.0).peekable();
        while let Some(slot) = slots.next() {
            let canvas = slot.mark & !GROUP_MASK == CANVAS;
            let params = if canvas {
                Some(lens(slot.data))
            } else {
                extra_lens(slot.mark, slot.data)
            };
            let Some(mut params) = params else { continue };
            let outline = shape(&slot);
            // Join consecutive siblings with the same optics and clipping. The union is drawn
            // at the first sibling's slot, under both siblings' content.
            if canvas
                && slot.mark & GROUP_MASK != 0
                && let Some(other) = slots.peek()
                && other.index == slot.index + 1
                && slot.mark == other.mark
                && slot.data == other.data
                && slot.scale == other.scale
                && slot.instance.clip == other.instance.clip
                && slot.instance.fade == other.instance.fade
                && near(outline, shape(other))
            {
                params.second = Some(shape(other));
                params.union_k = 20.0;
                slots.next();
            }
            at.push(slot.index);
            layers.push(Fx::lens(params).on(outline));
            placements.push(
                FxSlot::default()
                    .scale(slot.scale)
                    .clip(slot.instance.clip, slot.instance.fade),
            );
        }
        drop(slots);

        let clear = rt.clear_color();
        ui.set_fade_stops(rt.fade_stops());
        ui.prepare(device, queue, &mut rt.text.atlas, &rt.instances, size);
        if layers.is_empty() {
            ui.draw(encoder, target, clear);
            return;
        }
        let fx = self.0.get_or_insert_with(|| {
            let mut fx = FxRenderer::new(device, format, FxOptions { dither: true });
            fx.add_format(device, wgpu::TextureFormat::Rgba16Float);
            fx
        });
        fx.set_srgb_blend(rt.srgb_blend());
        fx.prepare_with_encoder(
            device,
            queue,
            encoder,
            &FxFrame {
                viewport: [size.0, size.1],
                scale: 1.0,
                layers: &layers,
                backdrop: None,
                sources: &[],
            },
            &placements,
        );
        ui.draw_with_backdrop(
            encoder,
            target,
            clear,
            &mut |phase, site: &EffectSite<'_>| {
                let Ok(k) = at.binary_search(&site.index) else {
                    return;
                };
                match phase {
                    EffectPhase::Backdrop(enc) => {
                        if let Some(backdrop) = site.backdrop {
                            fx.blur_backdrop(device, queue, enc, backdrop, k);
                        }
                    }
                    EffectPhase::Draw(pass) => fx.draw_layer_in(pass, site.format, site.origin, k),
                }
            },
        );
    }
}
