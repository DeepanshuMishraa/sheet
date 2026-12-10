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

#[cfg(target_os = "macos")]
pub(crate) fn install(app: rune::App<crate::App>) -> rune::App<crate::App> {
    use std::{cell::OnceCell, cell::RefCell, rc::Rc};

    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSApplication, NSVisualEffectMaterial, NSVisualEffectView};

    // Rune refreshes this handle if it recreates the native window.
    let window = Rc::new(OnceCell::<rune::WindowHandle>::new());
    let created_window = Rc::clone(&window);
    // The installed view and the window number it lives in, so a new window gets its own.
    let installed: RefCell<Option<(isize, Retained<NSVisualEffectView>)>> = RefCell::new(None);
    app.on_window(move |handle| {
        created_window.get_or_init(|| handle.clone());
    })
    .on_frame_drawn(move |_| {
        let Some(number) = window.get().and_then(rune::WindowHandle::window_number) else {
            return;
        };
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let light = LIGHT.load(Ordering::Relaxed);
        let mut slot = installed.borrow_mut();
        if let Some((n, view)) = slot.as_ref() {
            if *n == number as isize {
                if view.isHidden() == light {
                    view.setHidden(!light);
                }
                return;
            }
            view.removeFromSuperview();
        }
        let Some(ns_window) = NSApplication::sharedApplication(mtm).windowWithWindowNumber(number as isize) else {
            return;
        };
        let Some(view) = sheet_appkit::material_behind_content(&ns_window, NSVisualEffectMaterial::FullScreenUI) else { return };
        view.setHidden(!light);
        *slot = Some((number as isize, view));
    })
}
