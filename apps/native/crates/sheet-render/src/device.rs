//! Editor-only device hardware. Everything is drawn in logical screen points
//! so it stays sharp at canvas zoom and never becomes part of the design.

use rune::{Color, El, el};
use sheet_model::frames::{DeviceFrame, DeviceKind::{self, *}};

fn ink(hex: &str) -> Color {
    rune::color::hex(hex).unwrap_or(Color::BLACK)
}

/// The screen may have been resized away from its original aspect ratio.
/// Keep details at a uniform scale, anchored to the appropriate screen edge.
struct Shell {
    kind: DeviceKind,
    w: f32,
    h: f32,
    k: f32,
    radii: [f32; 4],
    side: f32,
    top: f32,
    bottom: f32,
}

impl Shell {
    fn part(&self, x: f32, y: f32, w: f32, h: f32, r: f32) -> El {
        let k = self.k;
        el().absolute(x * k, y * k).size(w * k, h * k).radius(r * k).a11y_hidden().inert()
    }

    fn camera(&self, x: f32, y: f32, d: f32) -> El {
        self.part(x - d / 2., y - d / 2., d, d, d / 2.)
            .fill(ink("#050508")).border(0.7 * self.k, ink("#24252b"))
            .child(self.part(d * 0.26, d * 0.26, d * 0.48, d * 0.48, d * 0.24)
                .gradient(ink("#151527"), ink("#212938")))
            .child(self.part(d * 0.44, d * 0.32, d * 0.17, d * 0.17, d * 0.1).fill(ink("#485678")))
    }

    fn rim(&self, pad: f32, vertical: f32, bevel: f32) -> El {
        let rect = self.part(-pad, -vertical, self.w + 2. * pad, self.h + 2. * vertical, 0.);
        rect.corners(self.radii.map(|r| (r + bevel) * self.k)).continuous_corners()
    }

    fn mobile(&self, mut body: El) -> El {
        let (w, h, k) = (self.w, self.h, self.k);
        let lip = self.side - 4.;
        let vertical = match self.kind {
            HomeButton | Surface => self.top,
            _ => lip,
        };
        let buttons: &[(bool, f32, f32)] = match self.kind {
            Pixel | PixelFold => &[(true, 0.28, 72.), (true, 0.43, 110.)],
            Duo | DuoOpen => &[(true, 0.28, 92.)],
            IPad | IPadMini => &[(true, 0.05, 44.), (true, 0.095, 44.)],
            Surface | PixelTablet => &[],
            _ => &[(false, 0.19, 38.), (false, 0.28, 60.), (false, 0.38, 60.), (true, 0.30, 94.)],
        };
        for &(right, pos, len) in buttons {
            let x = if right { w + lip - 1. } else { -lip - 4. };
            body = body.child(self.part(x, h * pos, 5., len, 2.5)
                .gradient(ink("#c1c4cb"), ink("#555962")).border(0.7 * k, ink("#30333b")));
        }
        let bevel = match self.kind {
            HomeButton => 60.,
            Surface => 14.,
            _ => lip,
        };
        let metal = self.rim(lip, vertical, bevel).key("device-bezel")
            .linear_gradient(122_f32.to_radians(), [
                (0., ink("#676c78")), (0.12, ink("#eceef0")), (0.32, ink("#646976")),
                (0.61, ink("#30333e")), (0.87, ink("#9fa4af")), (1., ink("#555966")),
            ]).border(k, ink("#757983"));
        let edge = if matches!(self.kind, IPad | IPadMini | Surface | PixelTablet) { 4. } else { 6. };
        body = body.child(metal).child(self.rim(lip - edge, vertical - edge, bevel - edge)
            .fill(ink(if self.kind == PixelTablet { "#e5e2dc" } else { "#09090b" }))
            .border(1.3 * k, ink("#202125")));
        match self.kind {
            HomeButton => body
                .child(self.part(w / 2. - 30., h + 10., 60., 60., 30.).key("device-home")
                    .fill(ink("#101114")).border(2. * k, ink("#55575c")))
                .child(self.part(w / 2. - 30., -44., 60., 7., 4.).fill(ink("#232427")))
                .child(self.camera(w / 2. - 54., -41., 12.)),
            IPad => body.child(self.camera(w + lip / 2., h / 2., 11.)),
            IPadMini | PixelTablet | Surface => body.child(self.camera(w / 2., -vertical / 2., 11.)),
            Duo => body.child(self.part(-lip - 3., 0., 4., h, 2.)
                .linear_gradient(90_f32.to_radians(), [(0., ink("#383943")), (0.48, ink("#979ca6")), (1., ink("#26282c"))])),
            DuoOpen | PixelFold => {
                let x = w / 2.;
                for y in [-vertical, h] {
                    body = body.child(self.part(x - 4., y, 8., vertical, 2.)
                        .linear_gradient(90_f32.to_radians(), [(0., ink("#737985")), (0.45, ink("#08090b")), (1., ink("#505560"))]));
                }
                body
            }
            _ => body,
        }
    }

    /// The island, notch or camera is above the artwork. Foldable screens
    /// stay continuous across the hinge, including for hit testing.
    fn cutout(&self) -> Option<El> {
        let (w, k) = (self.w, self.k);
        let (width, height) = match self.kind {
            Island => {
                let (d, h) = (94., 30.);
                return Some(self.part((w - d) / 2., 12., d, h, h / 2.).key("device-island")
                    .fill(ink("#050506")).child(self.camera(d - h / 2., h / 2., 12.)));
            }
            Pixel => return Some(self.camera(w / 2., 23., 22.).key("device-camera")),
            PixelFold => return Some(self.camera(w - 35., 32., 24.).key("device-camera")),
            Duo => return Some(self.camera(w - 48., 48., 36.).key("device-camera")),
            DuoOpen => return Some(self.camera(w * 0.702, 48., 32.).key("device-camera")),
            Notch => (160., 32.),
            MacBookAir | MacBookPro => (154., 30.),
            _ => return None,
        };
        let phone = self.kind == Notch;
        let r = if phone { 20. } else { 8. } * k;
        Some(self.part((w - width) / 2., -1., width, height + 1., 0.)
            .key("device-notch").corners([0., 0., r, r]).fill(ink("#080809"))
            .child(self.camera(if phone { 30. } else { width / 2. }, height * 0.45, 10.)))
    }

    fn laptop(&self, body: El) -> El {
        let (w, h, k, lip) = (self.w, self.h, self.k, self.top);
        let air = self.kind == MacBookAir;
        let base = if air { 38. } else { 56. };
        let depth = self.bottom - base - 7.;
        let shell = self.part(-lip, -lip, w + 2. * lip, h + lip + base + 2., 0.)
            .key("device-bezel").corners([38. * k, 38. * k, 8. * k, 8. * k])
            .fill(ink("#080809")).border(4. * k, ink("#72757b"));
        let metal = if air { ("#ebedf0", "#969ba3", "#5a5c62") } else { ("#86868d", "#515157", "#2a2a2f") };
        let mut body = body.child(shell)
            .child(self.part(-lip + 5., h + 12., w + lip * 2. - 10., base - 12., 0.)
                .gradient(ink("#1a1b1f"), ink("#080809")));
        for x in [0., w - 105.] {
            body = body.child(self.part(x, h + self.bottom - 12., 105., 12., 6.).fill(ink("#404044")));
        }
        body.child(self.part(-self.side, h + base, w + 2. * self.side, depth, 0.)
            .key("device-base").corners([2. * k, 2. * k, depth * 0.55 * k, depth * 0.55 * k])
            .linear_gradient(180_f32.to_radians(), [(0., ink(metal.0)), (0.08, ink(metal.1)), (0.65, ink(metal.1)),
                (0.92, ink(metal.2)), (1., ink(metal.1))]))
            .child(self.part(w * 0.405, h + base, w * 0.19, depth * 0.37, 0.)
                .corners([0., 0., 18. * k, 18. * k]).gradient(ink(metal.2), ink(metal.0)))
    }

    fn display(&self, body: El) -> El {
        let (w, h, k, lip) = (self.w, self.h, self.k, self.side);
        let imac = self.kind == IMac;
        let chin = if imac { 238. } else { 0. };
        let foot = w / 4.;
        let y = h + lip + chin;
        let leg = self.bottom - lip - chin;
        let (shade, light, edge) = if imac { ("#859bb9", "#c2d5ee", "#a9bedb") } else { ("#83858a", "#dedee0", "#b8b9bb") };
        body.child(self.part((w - foot) / 2., y - 2., foot, leg + 2., 3.).key("device-stand")
            .linear_gradient(180_f32.to_radians(), [(0., ink(shade)), (0.5, ink(light)), (0.82, ink(edge)),
                (0.87, ink(shade)), (0.92, ink(light)), (1., ink(shade))]))
            .child(self.part(-lip, -lip, w + lip * 2., h + lip * 2. + chin, lip * 0.6)
                .key("device-bezel").continuous_corners()
                .fill(ink(if imac { "#edeef1" } else { "#101013" })).border(2. * k, ink("#7f838b")))
            .children(imac.then(|| self.part(-lip, h + lip, w + 2. * lip, chin, 0.)
                .corners([0., 0., 35. * k, 35. * k]).gradient(ink(edge), ink(light))))
            .child(self.camera(w / 2., -lip / 2., lip * 0.35))
    }

    fn watch(&self, body: El) -> El {
        let (w, h, k) = (self.w, self.h, self.k);
        let ultra = self.kind == Ultra;
        let lip = self.side - if ultra { 22. } else { 14. };
        let strap = w * 0.90;
        let band = if ultra { ("#b74317", "#fc7731") } else { ("#32363c", "#555a65") };
        let mut body = body.child(self.part((w - strap) / 2., -self.top, strap, h + self.top + self.bottom, 24.)
            .key("device-band").continuous_corners()
            .linear_gradient(90_f32.to_radians(), [(0., ink(band.0)), (0.18, ink(band.1)), (0.82, ink(band.1)), (1., ink(band.0))]));
        let (light, mid, dark) = if ultra { ("#efe1cb", "#b8ad9f", "#6d665c") } else { ("#abaeb5", "#56585e", "#292b30") };
        if ultra {
            // The Ultra's corrugated sport band is visible above and below the case.
            for i in 0..4 {
                let gap = 10. + i as f32 * 13.;
                for y in [-self.top + gap, h + self.bottom - gap - 10.] {
                    body = body.child(self.part((w - strap) / 2. + 4., y, strap - 8., 10., 5.)
                        .gradient(ink("#ff924e"), ink("#e45d1c")));
                }
            }
            body = body.child(self.part(-lip - 5., h * 0.35, 10., 72., 4.).fill(ink("#fa6b23")))
                .child(self.part(w + lip - 10., h * 0.10, 23., h * 0.8, 10.).gradient(ink(light), ink(mid)));
        }
        let crown = self.side - lip;
        let mut dial = self.part(w + lip - 3., h * 0.20, crown + 3., 48., 5.)
            .key("device-crown").gradient(ink(light), ink(dark)).border(k, ink(dark));
        for n in 1..12 {
            dial = dial.child(self.part(1., n as f32 * 4., crown, 1.25, 0.5).fill(ink(dark).alpha(0.8)));
        }
        if ultra {
            dial = dial.child(self.part(crown - 2., 1., 3., 46., 1.).fill(ink("#ff762c")));
        }
        body.child(dial)
            .child(self.part(w + lip - 4., h * 0.56, if ultra { 20. } else { 8. }, 68., 5.).gradient(ink(light), ink(dark)))
            .child(self.rim(lip, lip, lip).key("device-bezel")
                .linear_gradient(135_f32.to_radians(), [(0., ink(light)), (0.2, ink(mid)), (0.48, ink(dark)), (0.8, ink(mid)), (1., ink(light))])
                .border(k, ink(mid)))
            .child(self.rim(10., 10., 10.).fill(ink("#08090b")).border(1.5 * k, ink(dark)))
    }
}

pub fn wrap(device: DeviceFrame, [x, y, w, h]: [f32; 4], clips: bool, content: El, guide: Option<Color>) -> El {
    let k = device.scale(w.into(), h.into()) as f32;
    if k <= 0. || !k.is_finite() { return content; }
    let [side, top, bottom] = device.outsets(device.preset.width, device.preset.height).map(|v| v as f32);
    let r = device.corner_radius;
    let radii = match device.kind {
        Duo => [8., r, r, 8.],
        MacBookAir | MacBookPro => [r, r, 0., 0.],
        _ => [r; 4],
    };
    let shell = Shell { kind: device.kind, w: w / k, h: h / k, k, radii, side, top, bottom };
    let body = el().absolute(x, y).size(w, h);
    let body = match device.kind {
        MacBookAir | MacBookPro => shell.laptop(body),
        IMac | StudioDisplay | Monitor => shell.display(body),
        Watch | Ultra => shell.watch(body),
        _ => shell.mobile(body),
    };
    let content = content.absolute(0., 0.);
    let screen = if clips {
        el().key("device-screen-mask").absolute(0., 0.).size(w, h)
            .continuous_corners().clip_corners(radii.map(|r| r * k)).child(content)
    } else {
        content
    };
    let mut preview = body.child(screen).children(shell.cutout());
    if let Some(ink) = guide && (device.safe_top > 0. || device.safe_bottom > 0.) {
        let side = 18. * k;
        let (top, bottom) = (device.safe_top * k, device.safe_bottom * k);
        preview = preview.child(el().key("device-safe-area").absolute(side, top)
            .size(w - 2. * side, h - top - bottom)
            .border_sides([k, 0., if bottom > 0. { k } else { 0. }, 0.], ink.alpha(0.6))
            .border_dash(5. * k, 4. * k).a11y_hidden().inert());
    }
    preview
}
