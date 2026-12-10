//! The light window's material (macOS). Rune offers only the sidebar, popover and glass
//! materials; in light the sidebar goes pale grey and glass is clear. Light wears AppKit's
//! full-screen UI material instead, as one `NSVisualEffectView` behind the window's
//! transparent content view, so Rune's view (and its own material views) draw over it.
//! Dark keeps Rune's sidebar material and hides this one.

use std::sync::atomic::{AtomicBool, Ordering};

/// Whether the screen on show wants the light material, set as the view is built.
static LIGHT: AtomicBool = AtomicBool::new(false);

/// Records whether the window's screen is light (the native view shows) or dark (Rune's
/// sidebar material carries it).
pub(crate) fn want_light(light: bool) {
    LIGHT.store(light, Ordering::Relaxed);
}

/// The installed light material, kept in step with the window from the one frame-drawn hook
/// (`window_haptics::install`; Rune keeps a single `on_frame_drawn`).
#[cfg(target_os = "macos")]
#[derive(Default)]
pub(crate) struct Material {
    /// The installed view and the window number it lives in, so a new window gets its own.
    installed: Option<(isize, objc2::rc::Retained<objc2_app_kit::NSVisualEffectView>)>,
}

#[cfg(target_os = "macos")]
impl Material {
    /// Shows the material in light and hides it in dark, installing it in `window` first.
    pub(crate) fn sync(&mut self, window: &objc2_app_kit::NSWindow, number: isize) {
        let light = LIGHT.load(Ordering::Relaxed);
        if let Some((n, view)) = self.installed.as_ref() {
            if *n == number {
                if view.isHidden() == light {
                    view.setHidden(!light);
                }
                return;
            }
            view.removeFromSuperview();
        }
        self.installed = sheet_appkit::material_behind_content(window, objc2_app_kit::NSVisualEffectMaterial::FullScreenUI).map(|view| {
            view.setHidden(!light);
            (number, view)
        });
    }
}
