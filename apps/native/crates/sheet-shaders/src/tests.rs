use rune::render::Gpu;
use serde_json::json;

use super::*;

/// Every shader compiles and draws something that is not empty, on a real GPU.
#[test]
fn every_shader_draws() {
    let gpu = match Gpu::try_new(Gpu::instance(), None) {
        Ok(g) => g,
        Err(e) if std::env::var("RUNE_ALLOW_NO_GPU").is_ok() => return eprintln!("skipping: no GPU ({e})"),
        Err(e) => panic!("{e}"),
    };
    let mut r = Renderer::new(&gpu);
    assert!(!all().is_empty());
    for s in all() {
        let frame = match r.render(s, &s.defaults(), (160.0, 120.0), 1.0, 4.0) {
            Ok(f) => f,
            Err(e) => panic!("{e}"),
        };
        assert_eq!((frame.width, frame.height), (160, 120));
        let lit = frame.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0 && (p[0] > 8 || p[1] > 8 || p[2] > 8)).count();
        assert!(lit > 100, "{} drew {lit} lit pixels", s.name);
    }
}

/// `SHEET_SHADER_SHEET=out.png cargo test -p sheet-shaders contact_sheet -- --ignored` draws
/// every shader at its defaults, five to a row, for checking them by eye.
#[test]
#[ignore]
fn contact_sheet() {
    let Ok(path) = std::env::var("SHEET_SHADER_SHEET") else { return };
    let Ok(gpu) = Gpu::try_new(Gpu::instance(), None) else { return };
    let mut r = Renderer::new(&gpu);
    let (w, h, cols) = (240u32, 180u32, 5u32);
    let rows = (all().len() as u32).div_ceil(cols);
    let mut sheet = image::RgbaImage::from_pixel(w * cols, h * rows, image::Rgba([255, 255, 255, 255]));
    for (i, s) in all().iter().enumerate() {
        let Ok(f) = r.render(s, &s.defaults(), (w as f32, h as f32), 1.0, 4.0) else { continue };
        let Some(img) = image::RgbaImage::from_raw(f.width, f.height, f.rgba) else { continue };
        image::imageops::overlay(&mut sheet, &img, ((i as u32 % cols) * w) as i64, ((i as u32 / cols) * h) as i64);
    }
    let _ = sheet.save(path);
}

#[test]
fn hiding_releases_the_renderer_and_restore_retries_without_a_new_plan() {
    use std::time::{Duration, Instant};
    fn wait_for(description: &str, mut ready: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ready() {
            assert!(start.elapsed() < Duration::from_secs(10), "{description}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    if Gpu::try_new(Gpu::instance(), None).is_err() && std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() {
        return;
    }
    let player = Player::spawn();
    assert!(player.set_jobs(Vec::new()).is_empty());
    assert!(!player.probe().0);
    // On Wayland the window can still report itself shown while occluded.
    player.observe_window(|| true);
    let shader = get("mesh-gradient").expect("shader");
    let frames = player.set_jobs(vec![Job {
        key: JobKey::Node("live".into()), shader,
        params: shader.parse_params(&json!({"speed": 1.0})),
        size: (40.0, 30.0), scale: 1.0, still: false,
    }]);
    let generation = || frames.nodes["live"].signature().1;
    wait_for("initial frame", || generation() > 0);
    let first = player.probe().1;
    assert!(first.renderer.upgrade().is_some());

    player.set_live_visibility(false);
    wait_for("release the original renderer", || first.renderer.upgrade().is_none());
    let paused = generation();
    player.refresh_visibility();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(generation(), paused);
    assert_eq!(player.probe().1.attempts, first.attempts);

    player.fail_next_gpu_start();
    player.set_live_visibility(true);
    wait_for("resume without a new job or focus event", || generation() > paused);
    let restored = player.probe().1;
    assert!(restored.attempts >= first.attempts + 2);
    assert!(restored.renderer.upgrade().is_some());
    assert!(!restored.renderer.ptr_eq(&first.renderer));
    player.set_jobs(Vec::new());
    wait_for("retire the empty player", || !player.probe().0 && restored.renderer.upgrade().is_none());
}

/// Supply the same visibility signal as the native window and count published
/// pixel generations. Running this separately leaves the timing suites alone.
#[test]
#[ignore = "requires a GPU, see LATENCY.md"]
fn bench_player_visibility() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let visible = Arc::new(AtomicBool::new(true));
    let player = Player::spawn();
    let (send, hidden) = std::sync::mpsc::sync_channel(1);
    player.observe_window({
        let visible = visible.clone();
        move || {
            let shown = visible.load(Ordering::Acquire);
            if !shown {
                let _ = send.try_send(());
            }
            shown
        }
    });
    let shader = get("mesh-gradient").expect("registered shader");
    let frames = player.set_jobs(vec![Job {
        key: JobKey::Node("live".into()),
        shader,
        params: shader.parse_params(&json!({ "speed": 1.0 })),
        size: (640.0, 360.0),
        scale: 1.0,
        still: false,
    }]);
    let generation = || frames.nodes["live"].signature().1;
    let wait_for_frame = |before| {
        let start = Instant::now();
        while generation() == before {
            assert!(start.elapsed() < Duration::from_secs(15), "no live frame, check GPU availability");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let sample = || {
        let before = generation();
        std::thread::sleep(Duration::from_secs(2));
        generation() - before
    };
    wait_for_frame(generation());
    let running = sample();
    visible.store(false, Ordering::Release);
    player.refresh_visibility();
    hidden.recv_timeout(Duration::from_secs(5)).expect("minimize");
    let paused = sample();
    let last = generation();
    let start = Instant::now();
    visible.store(true, Ordering::Release);
    player.refresh_visibility();
    wait_for_frame(last);
    let resume_us = start.elapsed().as_micros();
    let restored = sample();
    assert!(running > 0 && restored > 0);
    assert_eq!(paused, 0);
    println!("visibility,{running},{paused},{restored},{resume_us}");
}
