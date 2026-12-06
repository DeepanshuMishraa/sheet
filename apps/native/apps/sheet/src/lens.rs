//! Liquid glass inside the window (macOS). Native `NSGlassEffectView` only sees what is behind
//! the window, so chrome floating over Sheet's own content (the canvas toolbar, menus, the
//! palette, slider and segmented knobs) is drawn here instead: each `El::effect(LENS)` slot
//! becomes a rune-fx lens that refracts, frosts and rims what Rune drew beneath it.
//!
//! An element opts in with [`glass_layer`] as its first child; the slot's data says how frosted
//! the glass is, how much it leans toward its own shade (so text on it stays readable) and
//! which grey that shade is. Other platforms never mount a slot and keep their flat chrome.

use rune::compose::{Compositor, DeviceKey, Frame};
use rune::render::{EffectPhase, EffectSite, KIND_EFFECT};
use rune::wgpu;
use rune::{El, effect};
use rune_fx::{Fx, FxFrame, FxLayer, FxOptions, FxRenderer, FxSlot, LensParams, Shape, rgb};

use crate::App;

/// The effect mark every glass slot carries.
pub const LENS: u32 = 0x4c45;

/// How a piece of chrome wears its glass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass {
    /// 0 clear (the backdrop refracts sharp) to 1 frosted.
    pub frost: f32,
    /// 0..1: how far the body leans toward its shade, so labels read over busy content.
    pub veil: f32,
    /// The grey the body leans toward: 1 white (light appearance) down to a smoked grey in
    /// dark. Each role has its own, so a knob reads lighter than the track under it and a menu
    /// stays dark enough for its text.
    pub shade: f32,
    /// The rim's width in points: thicker glass bends more at its edge.
    pub bevel: f32,
}

impl Glass {
    /// Toolbars and pills over the canvas: clear enough to see the design bend through.
    pub fn chrome(dark: bool) -> Glass {
        if dark { Glass { frost: 0.4, veil: 0.62, shade: 0.2, bevel: 12.0 } } else { Glass { frost: 0.35, veil: 0.62, shade: 1.0, bevel: 12.0 } }
    }

    /// Menus, the palette and dialogs: frosted, with more veil, as text sits on them.
    pub fn panel(dark: bool) -> Glass {
        if dark { Glass { frost: 0.9, veil: 0.84, shade: 0.16, bevel: 10.0 } } else { Glass { frost: 0.85, veil: 0.82, shade: 1.0, bevel: 10.0 } }
    }

    /// Small knobs (segmented, slider): a drop of glass, lighter than the well it sits in.
    pub fn knob(dark: bool) -> Glass {
        if dark { Glass { frost: 0.3, veil: 0.7, shade: 0.34, bevel: 8.0 } } else { Glass { frost: 0.15, veil: 0.7, shade: 1.0, bevel: 8.0 } }
    }

    /// A knob while it is held: a clear drop with a deep rim, so the track bends through it.
    pub fn drop(dark: bool) -> Glass {
        if dark { Glass { frost: 0.0, veil: 0.08, shade: 0.5, bevel: 10.0 } } else { Glass { frost: 0.0, veil: 0.06, shade: 1.0, bevel: 10.0 } }
    }
}

/// Whether in-window glass is drawn: macOS only.
pub const ON: bool = cfg!(target_os = "macos");

/// The glass slot to put first inside an element: it fills the element's box (and corner
/// radius) and draws the lens there, under the element's other children.
pub fn glass_layer(g: Glass, radius: f32) -> El {
    effect(LENS).effect_data([g.frost, g.veil, g.shade, g.bevel]).effect_backdrop(true).absolute(0.0, 0.0).w_full().h_full().radius(radius)
}

/// The lens for one slot. No lens shadow and no multiplicative tint: both read as a grey,
/// dirty glass. The body leans toward its shade through `veil` only, and the bevel bends
/// shallowly so it never drags the shadow around the element into the rim. Smoked glass gets
/// a quieter rim: a bright one on a dark body reads as a white outline, not light on glass.
fn lens(d: [f32; 4], shape: Shape) -> FxLayer {
    let shade = d[2].clamp(0.0, 1.0);
    let g = (shade * 255.0).round() as u32;
    let rim = if shade > 0.5 { 1.4 } else { 0.55 };
    Fx::lens(LensParams {
        bevel: d[3].max(2.0),
        depth: d[3].max(2.0) * 0.5,
        dispersion: 0.06,
        magnification: 1.0,
        frost: d[0].clamp(0.0, 1.0),
        shadow: 0.0,
        rim,
        tint: rgb((g << 16) | (g << 8) | g),
        tint_amount: 0.0,
        veil: d[1].clamp(0.0, 1.0),
        ..Default::default()
    })
    .on(shape)
}

struct Cache {
    device_key: DeviceKey,
    format: wgpu::TextureFormat,
    fx: FxRenderer,
}

/// Draws the frame as Rune would, then a lens at each glass slot.
#[derive(Default)]
pub struct GlassCompositor {
    cache: Option<Cache>,
}

impl Compositor<App> for GlassCompositor {
    fn animating(&self) -> bool {
        false
    }

    fn release_gpu(&mut self) {
        self.cache = None;
    }

    fn render(&mut self, f: &mut Frame<'_, App>) {
        let (device, queue, size) = (f.device, f.queue, f.size);
        let mut at: Vec<u32> = Vec::new();
        let mut layers: Vec<FxLayer> = Vec::new();
        let mut placements: Vec<FxSlot> = Vec::new();
        for (n, i) in f.rt.instances.iter().enumerate() {
            if i.params[1] != KIND_EFFECT || f.rt.marks.get(n).copied() != Some(LENS) {
                continue;
            }
            let k = i.params[3];
            if k <= 0.0 {
                continue;
            }
            let [x, y, w, h] = i.rect.map(|v| v / k);
            let r = i.radii.iter().fold(0.0f32, |a, v| a.max(v.abs())) / k;
            at.push(n as u32);
            layers.push(lens(i.uv, Shape::rounded(x, y, w, h, r)));
            placements.push(FxSlot::default().scale(k).clip(i.clip, i.fade));
        }
        let device_key = f.device_key();
        if self.cache.as_ref().is_none_or(|c| c.device_key != device_key || c.format != f.format) {
            let mut fx = FxRenderer::new(device, f.format, FxOptions { dither: true });
            fx.add_format(device, wgpu::TextureFormat::Rgba16Float);
            self.cache = Some(Cache { device_key, format: f.format, fx });
        }
        let clear = f.rt.clear_color();
        f.ui.prepare(device, queue, &mut f.rt.text.atlas, &f.rt.instances, size);
        let Some(cache) = self.cache.as_mut() else {
            f.ui.draw_with(f.encoder, f.target, clear, &mut |_, _| {});
            return;
        };
        let fx = &mut cache.fx;
        fx.set_srgb_blend(f.srgb_blend());
        fx.prepare_with_encoder(device, queue, f.encoder, &FxFrame { viewport: [size.0, size.1], scale: 1.0, layers: &layers, backdrop: None, sources: &[] }, &placements);
        f.ui.draw_with_backdrop(f.encoder, f.target, clear, &mut |phase, s: &EffectSite<'_>| {
            let Some(k) = at.iter().position(|n| *n == s.index) else { return };
            match phase {
                EffectPhase::Backdrop(enc) => {
                    if let Some(bd) = s.backdrop {
                        fx.blur_backdrop(device, queue, enc, bd, k);
                    }
                }
                EffectPhase::Draw(pass) => fx.draw_layer_in(pass, s.format, s.origin, k),
            }
        });
    }
}
