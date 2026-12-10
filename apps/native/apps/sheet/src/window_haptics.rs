use std::time::{Duration, Instant};

const TICK_DISTANCE: f64 = 24.0;
const TICK_INTERVAL: Duration = Duration::from_millis(60);

type Size = (f64, f64);

#[derive(Default)]
struct ResizeFeedback {
    size: Option<Size>,
    last_tick: Option<(Size, Instant)>,
}

impl ResizeFeedback {
    fn should_tick(&mut self, size: Size, live_resize: bool, now: Instant) -> bool {
        let previous = self.size.replace(size);
        if !live_resize {
            self.last_tick = None;
            return false;
        }
        if previous.is_none() || previous == Some(size) {
            return false;
        }
        if let Some(((width, height), at)) = self.last_tick {
            let distance = (size.0 - width).abs().max((size.1 - height).abs());
            if distance < TICK_DISTANCE || now.duration_since(at) < TICK_INTERVAL {
                return false;
            }
        }
        self.last_tick = Some((size, now));
        true
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn install(app: rune::App<crate::App>) -> rune::App<crate::App> {
    use std::{cell::OnceCell, rc::Rc};

    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSHapticFeedbackPattern};

    // Rune refreshes this handle if it recreates the native window.
    let window = Rc::new(OnceCell::<rune::WindowHandle>::new());
    let created_window = Rc::clone(&window);
    let mut feedback = ResizeFeedback::default();
    // Rune keeps one frame-drawn hook, so the light window material rides on this one.
    let mut material = crate::window_material::Material::default();
    app.on_window(move |handle| {
        created_window.get_or_init(|| handle.clone());
    })
    // Rune draws synchronously during AppKit's window resize, including on the CPU renderer.
    .on_frame_drawn(move |_| {
        let Some(number) = window.get().and_then(rune::WindowHandle::window_number) else {
            return;
        };
        let Some(main_thread) = MainThreadMarker::new() else {
            return;
        };
        let Some(window) =
            NSApplication::sharedApplication(main_thread).windowWithWindowNumber(number as isize)
        else {
            return;
        };
        material.sync(&window, number as isize);
        let size = window.frame().size;
        if feedback.should_tick(
            (size.width, size.height),
            window.inLiveResize(),
            Instant::now(),
        ) {
            crate::widgets::play(NSHapticFeedbackPattern::LevelChange);
        }
    })
}

#[cfg(test)]
#[test]
fn resize_ticks_require_live_movement_and_are_spaced_out() {
    let mut feedback = ResizeFeedback::default();
    let start = Instant::now();
    let later = start + TICK_INTERVAL;

    assert!(!feedback.should_tick((1000.0, 700.0), false, start));
    assert!(!feedback.should_tick((1000.0, 700.0), true, start));
    assert!(feedback.should_tick((1001.0, 700.0), true, start));
    assert!(!feedback.should_tick((1030.0, 700.0), true, start));
    assert!(!feedback.should_tick((1030.0, 700.0), true, later));
    assert!(!feedback.should_tick((1010.0, 700.0), true, later));
    assert!(feedback.should_tick((1010.0, 725.0), true, later));
    assert!(!feedback.should_tick((1200.0, 800.0), false, later));
    assert!(feedback.should_tick((1199.0, 800.0), true, later));
}
