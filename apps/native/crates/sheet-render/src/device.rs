//! Native mockups. The frame's CSS, layout, hit testing and exported artwork stay unchanged.

use rune::{Color, El, Icon, TextStyle, el, icon, text};
use sheet_css::paint::Image;
use sheet_model::frames::{DEVICE_ATTRIBUTE, DeviceFrame, Hardware, status::Bar};

use crate::{Paint, color, css_geom, paint};

fn ink(hex: &str) -> Color {
    rune::color::hex(hex).unwrap_or(Color::BLACK)
}

impl Paint<'_> {
    /// The editor and shared viewer use the same presentation, including for cached frame pixels.
    pub fn with_device(&self, id: &str, rect: [f32; 4], clips: bool, content: El, guide: Option<Color>) -> El {
        let Some((device, overlay)) = self.device_overlay(id, rect) else { return content };
        wrap(device, rect, clips, content, overlay, guide)
    }

    /// Show the same cutout and icons on the agent's logical screen without changing its crop.
    pub(crate) fn preview_screen(&self, id: &str, rect: [f32; 4], content: El) -> El {
        let Some((_, overlay)) = self.device_overlay(id, rect) else { return content };
        content.child(overlay)
    }

    fn device_overlay(&self, id: &str, [_, _, w, h]: [f32; 4]) -> Option<(DeviceFrame, El)> {
        let node = self.doc.element(id)?;
        let device = DeviceFrame::by_id(node.attributes.get(DEVICE_ATTRIBUTE)?)?;
        let k = device.scale(w.into(), h.into()) as f32;
        if k <= 0. { return None; }
        let bar = device.status_bar(&node.attributes);
        Some((device, self.system_bar(device, id, w, k, bar)))
    }

    fn system_bar(&self, device: DeviceFrame, id: &str, w: f32, k: f32, bar: Bar<'_>) -> El {
        let width = w / k;
        let (cy, clock, edge) = match device.hardware {
            Hardware::Island(_) => (29., 71., 32.),
            Hardware::Notch => (device.safe_top / 2., 53., 17.),
            Hardware::Classic => (10., width / 2., 8.),
            Hardware::Duo => (24., 51., 56.),
            Hardware::OpenDuo => (18., 49., 24.),
            Hardware::Pixel => (32., 48., 32.),
            Hardware::PixelFold => (24., 76., 24.),
        };
        let tone = |x: f32| match bar.tone {
            "light" => Color::WHITE,
            "dark" => Color::BLACK,
            _ => {
                let Some(&i) = self.layout.by_node.get(id) else { return Color::BLACK };
                let [left, top, ..] = self.layout.boxes[i].rect;
                let bg = self.backdrop(i, left + x * k, top + cy * k, Color::WHITE);
                if bg.luminance() < 0.179 { Color::WHITE } else { Color::BLACK }
            }
        };
        let (size, weight) = match device.hardware {
            Hardware::Classic => (13., 600.),
            Hardware::Pixel | Hardware::PixelFold => (15., 550.),
            _ => (17., 600.),
        };
        let time = text(bar.time).key("device-time").nowrap().color(tone(clock))
            .font(TextStyle::new(size * k, weight).lh(20. * k).tracking(-0.3 * k));
        let end = width - edge;
        let height = device.safe_top * k;
        el().key("device-status-bar").absolute(0., 0.).size(w, height).inert().a11y_hidden()
            .child(el().absolute((clock - 36.) * k, (cy - 10.) * k).size(72. * k, 20. * k).center().child(time))
            .child(indicators(device, &bar, tone(end - 38.), end, cy, k))
            .children(cutout(device, w, k))
    }

    // Sample the painted header under each group, including nested full-bleed backgrounds.
    // For photographic backgrounds the inspector also offers explicit light and dark ink.
    fn backdrop(&self, i: usize, x: f32, y: f32, mut bg: Color) -> Color {
        let b = &self.layout.boxes[i];
        let [left, top, w, h] = b.rect;
        let s = &self.styled.nodes[b.styled].style;
        if b.anonymous || !s.visible || s.opacity <= 0. || x < left || x >= left + w || y < top || y >= top + h {
            return bg;
        }
        let under = bg;
        if let Some(fill) = s.box_color() {
            bg = bg.mix(color(fill), fill.a);
        }
        for image in s.background_images().iter().rev() {
            if let Image::Linear { direction, stops, .. } = image {
                let (dx, dy, line) = css_geom::linear_gradient_line(*direction, w, h);
                let t = 0.5 + ((x - left - w * 0.5) * dx + (y - top - h * 0.5) * dy) / line;
                let ramp = paint::gradient_stops(stops, s.color, line);
                if let Some(&(_, fill)) = css_geom::cut_stops(&ramp, t, t).first() {
                    bg = bg.mix(color(fill), fill.a);
                }
            }
        }
        for &c in paint::in_paint_order(self.layout, self.styled, &b.children).iter() {
            bg = self.backdrop(c, x, y, bg);
        }
        under.mix(bg, s.opacity)
    }
}

// Pixel dimensions follow the front-on Pixel 11 artwork in Google's Pixel for Business one-pager.
// iOS uses tightly spaced filled crescents, Android uses rounded strokes and a detached dot.
static IOS_WIFI: Icon = Icon::svg("device/ios-wifi", r#"<svg viewBox="0 0 18 18" fill="currentColor">
<path d="M.6 6.4Q.1 5.9.7 5.4A12.6 12.6 0 0 1 17.3 5.4Q17.9 5.9 17.4 6.4L16.3 7.5Q16 7.8 15.6 7.5A10 10 0 0 0 2.4 7.5Q2 7.8 1.7 7.5Z
M3.7 9.5Q3.3 9.1 3.8 8.7A8.3 8.3 0 0 1 14.2 8.7Q14.7 9.1 14.3 9.5L13 10.8Q12.7 11.1 12.3 10.8A5.6 5.6 0 0 0 5.7 10.8Q5.3 11.1 5 10.8Z
M6.9 12.7Q6.5 12.3 7 12A4 4 0 0 1 11 12Q11.5 12.3 11.1 12.7L9.5 14.5Q9 15 8.5 14.5Z"/></svg>"#);
static PIXEL_WIFI: Icon = Icon::svg("device/pixel-wifi", r#"<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round">
<path d="M2 7Q10 .7 18 7M5.5 10.6Q10 7.1 14.5 10.6"/><circle cx="10" cy="14.8" r="1.85" fill="currentColor" stroke="none"/></svg>"#);

fn indicators(device: DeviceFrame, bar: &Bar<'_>, fg: Color, end: f32, cy: f32, k: f32) -> El {
    let android = device.android();
    let (bw, bh, gap) = if android { (24., 13., 5.) } else { (25.3, 13.5, 7.) };
    let bx = end - 2.6 - bw;
    let mut group = el().key("device-indicators").absolute(0., (cy - 10.) * k).size(end * k, 20. * k);
    let cell = el().absolute(bx * k, (10. - bh / 2.) * k).size(bw * k, bh * k)
        .fill(fg.alpha(0.35)).clip_rounded(4. * k)
        .child(el().absolute(0., 0.).size(bw * k * f32::from(bar.battery) / 100., bh * k).fill(fg));
    group = group.child(cell).child(el().absolute((end - 1.7) * k, 7.3 * k).size(1.7 * k, 5.4 * k)
        .radius(0.85 * k).fill(fg.alpha(if android { 1. } else { 0.4 })));
    let mut right = bx - gap;
    if bar.wifi {
        let (wifi, side) = if android { (&PIXEL_WIFI, 20.) } else { (&IOS_WIFI, 18.) };
        group = group.child(icon(wifi, side * k).color(fg).absolute((right - side) * k, (10. - side / 2.) * k));
        right -= side + gap;
    }
    let (heights, step, width) = if android { ([7., 9., 11., 13.], 4.9, 2.6) } else { ([4.7, 7., 9.7, 12.3], 5.3, 3.3) };
    for (i, h) in heights.into_iter().enumerate() {
        let x = right - width - (3 - i) as f32 * step;
        let tint = if i < usize::from(bar.signal) { fg } else { fg.alpha(0.28) };
        group = group.child(el().absolute(x * k, (16.2 - h) * k).size(width * k, h * k)
            .radius(if android { 1.3 * k } else { k }).fill(tint));
    }
    group
}

fn cutout(device: DeviceFrame, w: f32, k: f32) -> Option<El> {
    let lens = |x: f32, y: f32, d: f32| {
        el().absolute(x - d * 0.5, y - d * 0.5).size(d, d).radius(d * 0.5).fill(ink("#060608"))
            .child(el().absolute(d * 0.25, d * 0.25).size(d * 0.5, d * 0.5).radius(d * 0.25)
                .fill(ink("#10131e")).border(0.7 * k, ink("#191b25"))
                .child(el().absolute(d * 0.22, d * 0.12).size(d * 0.12, d * 0.12).radius(k).fill(ink("#343955"))))
    };
    Some(match device.hardware {
        Hardware::Pixel => lens(w * 0.5, 32. * k, 27. * k).key("device-camera"),
        Hardware::PixelFold => lens(26. * k, 24. * k, 21. * k).key("device-camera"),
        Hardware::Duo => lens(w - 26. * k, 24. * k, 23. * k).key("device-camera"),
        Hardware::Classic | Hardware::OpenDuo => return None,
        Hardware::Notch => el().key("device-notch").absolute(w * 0.5 - 82. * k, 0.)
            .size(164. * k, 32. * k).corners([0., 0., 18. * k, 18. * k]).fill(ink("#060608"))
            .child(lens(26. * k, 15. * k, 17. * k)),
        Hardware::Island(width) => {
            let width = f32::from(width);
            el().key("device-island").absolute((w - width * k) * 0.5, 12. * k)
                .size(width * k, 32. * k).radius(16. * k).fill(ink("#060608"))
                .child(lens((width - 16.) * k, 16. * k, 19. * k))
        }
    })
}

fn wrap(
    device: DeviceFrame, [x, y, w, h]: [f32; 4], clips: bool, content: El, overlay: El, guide: Option<Color>,
) -> El {
    let k = device.scale(w.into(), h.into()) as f32;
    let radius = device.corner_radius * k;
    let pixel = device.android();
    let classic = device.hardware == Hardware::Classic;
    let lip = if pixel { 20. } else { 17. } * k;
    let top = if classic { 62. * k } else { lip };
    let outer = if classic { 46. * k } else { radius + lip };
    let mut bezel = el().key("device-bezel").absolute(-lip, -top).size(w + lip * 2., h + top * 2.)
        .radius(outer).continuous_corners()
        .linear_gradient(115., [
            (0., ink("#65676a")), (0.18, ink("#292b30")), (0.54, ink("#141519")),
            (0.83, ink("#37383c")), (1., ink("#616265")),
        ])
        .border(k, ink("#67686c")).a11y_hidden();
    let rim = if pixel { 6. } else { 7. } * k;
    bezel = bezel.child(el().absolute(rim, rim).size(w + 2. * (lip - rim), h + 2. * (top - rim))
        .radius(outer - rim).continuous_corners().fill(ink("#070709")).border(k, ink("#25262b")));
    if classic {
        bezel = bezel.child(el().absolute(w * 0.5 + lip - 20. * k, h + top + 11. * k)
            .size(40. * k, 40. * k).radius(20. * k).border(2. * k, ink("#34353a")));
    }
    let buttons: &[_] = if pixel {
        &[(true, 248., 73.), (true, 364., 131.)]
    } else {
        &[(false, 170., 37.), (false, 232., 56.), (false, 301., 56.), (true, 257., 85.)]
    };
    let mut preview = el().absolute(x, y).size(w, h);
    for &(right, offset, height) in buttons {
        let left = if right { w + lip - k } else { -lip - 3. * k };
        preview = preview.child(el().absolute(left, offset * k).size(4. * k, height * k)
            .radius(2. * k).fill(ink("#2a2b30")).border(0.65 * k, ink("#484950")).a11y_hidden());
    }
    let content = content.absolute(0., 0.);
    let screen = if clips {
        el().key("device-screen-mask").absolute(0., 0.).size(w, h)
            .continuous_corners().clip_rounded(radius).child(content)
    } else {
        content
    };
    preview = preview.child(bezel).child(screen).child(overlay);
    if let Some(ink) = guide {
        let side = 18. * k;
        preview = preview.child(el().key("device-safe-area").absolute(side, device.safe_top * k)
            .size(w - 2. * side, h - (device.safe_top + device.safe_bottom) * k)
            .border_sides([k, 0., k, 0.], ink.alpha(0.6)).border_dash(5. * k, 4. * k).inert().a11y_hidden());
    }
    preview
}
