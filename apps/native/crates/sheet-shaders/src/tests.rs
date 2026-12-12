use serde_json::json;

use super::*;

#[test]
fn the_registry_has_all_nineteen() {
    assert_eq!(all().len(), 19);
    assert!(get("mesh-gradient").is_some());
    assert!(vertex_source().contains("v_objectUV"));
}

#[test]
fn params_are_clamped_defaulted_and_filtered() {
    let Some(s) = get("mesh-gradient") else { panic!("mesh-gradient") };
    let p = s.parse_params(&json!({ "speed": 99, "distortion": "x", "bogus": 1, "colors": ["#fff", "", 3] }));
    assert_eq!(p.get("speed"), Some(&ParamValue::Number(4.0)));
    assert_eq!(p.get("distortion"), Some(&ParamValue::Number(0.8)));
    assert_eq!(p.get("colors"), Some(&ParamValue::Colors(vec!["#fff".into()])));
    assert!(p.get("bogus").is_none());
    assert!(p.to_json_string().starts_with("{\"speed\":4"));
}

#[test]
fn choices_map_to_their_uniform_values() {
    let Some(s) = get("dot-grid") else { panic!("dot-grid") };
    let p = s.parse_params(&json!({ "shape": "square" }));
    let shape = s.params.iter().find(|p| p.key == "shape").and_then(|p| p.uniform.clone()).unwrap_or_default();
    let u = s.uniforms(&p);
    assert!(matches!(u.get(&shape), Some(Uniform::Float(_))));
    assert!(u.contains_key("u_fit"), "sizing constants come along");
}

#[test]
fn every_shader_rewrites_with_a_shared_block() {
    for s in all() {
        let r = match glsl::rewrite(vertex_source(), &s.fragment) {
            Ok(r) => r,
            Err(e) => panic!("{}: {e}", s.name),
        };
        assert!(r.block.member("u_resolution").is_some(), "{}", s.name);
        assert!(r.samples_noise || !s.noise, "{}", s.name);
        assert!(!r.fragment.contains("uniform float u_"), "{}: loose uniforms left", s.name);
        assert_eq!(r.block.size % 16, 0);
    }
}

#[test]
fn std140_offsets_align() {
    let r = match glsl::rewrite(vertex_source(), &get("mesh-gradient").map(|s| s.fragment.clone()).unwrap_or_default()) {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    for m in &r.block.members {
        let align = match m.ty {
            glsl::Ty::Vec2 => 8,
            glsl::Ty::Vec4 | glsl::Ty::Vec4Array(_) => 16,
            _ => 4,
        };
        assert_eq!(m.offset % align, 0, "{} at {}", m.name, m.offset);
    }
}

#[test]
fn a_node_carries_its_params_and_patches_merge() {
    let Some(s) = get("swirl") else { panic!("swirl") };
    let n = node(s, &Options { width: Some(200.0), params: json!({ "bandCount": 9 }), at: Some((5.0, 6.0)), ..Default::default() });
    let Some((shader, p)) = info(Some(&n)) else { panic!("a shader node") };
    assert_eq!(shader.name, "swirl");
    assert_eq!(p.number("bandCount"), 9.0);
    assert!(is_shader(Some(&n)));
    let Some(Operation::NodePatch { patch: NodePatch::Element { attributes, styles, .. }, .. }) = patch_operation(Some(&n), Some(&json!({ "twist": 0.5 })), None, Some(120.0)) else { panic!("a patch") };
    let merged: Value = serde_json::from_str(attributes.get(PARAMS_ATTRIBUTE).cloned().flatten().as_deref().unwrap_or("{}")).unwrap_or(Value::Null);
    assert_eq!((merged["bandCount"].as_f64(), merged["twist"].as_f64()), (Some(9.0), Some(0.5)));
    assert_eq!(styles.get("height"), Some(&Some("120px".to_owned())));
    assert!(patch_operation(Some(&n), None, None, None).is_none());
}

/// Every shader compiles and draws something that is not empty, on a real GPU.
#[test]
fn every_shader_draws() {
    let gpu = match Gpu::try_new(Gpu::instance(), None) {
        Ok(g) => g,
        Err(e) if std::env::var("RUNE_ALLOW_NO_GPU").is_ok() => return eprintln!("skipping: no GPU ({e})"),
        Err(e) => panic!("{e}"),
    };
    let mut r = Renderer::new(&gpu);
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

#[test]
fn a_reused_program_respects_the_current_definition_and_time_type() {
    let gpu = match Gpu::try_new(Gpu::instance(), None) {
        Ok(g) => g,
        Err(e) if std::env::var("RUNE_ALLOW_NO_GPU").is_ok() => return eprintln!("skipping: no GPU ({e})"),
        Err(e) => panic!("{e}"),
    };
    let mut renderer = Renderer::new(&gpu);
    let params = get("mesh-gradient").expect("shader").parse_params(&json!({"speed":1.0}));
    let mut shader = Shader {
        name: "fixture".into(), label: String::new(), description: String::new(),
        group: Group::Gradient, params: Vec::new(), constants: Default::default(), noise: false,
        fragment: "uniform float u_red;\nuniform vec4 u_time;\nout vec4 color;\n\
                   void main() { color = vec4(u_red, u_time.x, 0.0, 1.0); }".into(),
    };
    for red in [0, 0, 1, 1, 0] {
        shader.constants.insert("u_red".into(), json!(red));
        let frame = renderer.render(&shader, &params, (8.0, 8.0), 1.0, 1.0).expect("live draw");
        assert_eq!(&frame.rgba[..4], &[red * 255, 0, 0, 255]);
    }
    shader.fragment = "out vec4 color;\nvoid main() { color = vec4(0.0, 0.0, 1.0, 1.0); }".into();
    let frame = renderer.render(&shader, &params, (8.0, 8.0), 1.0, 1.0).expect("new fragment");
    assert_eq!(&frame.rgba[..4], &[0, 0, 255, 255]);
}

#[test]
fn reused_bindings_and_targets_match_fresh_draws() {
    let gpu = match Gpu::try_new(Gpu::instance(), None) {
        Ok(g) => g,
        Err(e) if std::env::var("RUNE_ALLOW_NO_GPU").is_ok() => return eprintln!("skipping: no GPU ({e})"),
        Err(e) => panic!("{e}"),
    };
    let shader = get("mesh-gradient").expect("registered shader");
    let base = shader.parse_params(&json!({ "speed": 1.0 }));
    let edited = shader.parse_params(&json!({ "speed": 0.6, "colors": ["#f00", "#0fc"] }));
    let mut live = Renderer::new(&gpu);
    let mut last = None;
    for (params, size, scale, t) in [
        (&base, (79.0, 38.0), 1.0, 0.0),
        (&base, (79.0, 38.0), 1.0, 1.0),
        (&edited, (79.0, 38.0), 1.0, 1.0),
        (&edited, (158.0, 76.0), 0.5, 1.0),
        (&edited, (81.0, 40.0), 1.5, 2.0),
        (&base, (79.0, 38.0), 1.0, 0.0),
    ] {
        let frame = live.render(shader, params, size, scale, t).expect("live draw");
        let cold = Renderer::new(&gpu).render(shader, params, size, scale, t).expect("cold draw");
        assert_eq!((frame.width, frame.height), (cold.width, cold.height));
        assert!(frame.rgba == cold.rgba, "stale uniforms or staging contents at {size:?}, {scale}x, t={t}");
        if t == 1.0 && params == &base {
            assert!(last.as_ref() != Some(&frame.rgba), "time changes the pixels");
        }
        last = Some(frame.rgba);
    }
}

use rune::render::Gpu;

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
fn document_ids_cannot_alias_gallery_pixels_across_plan_changes() {
    let player = Player::spawn();
    player.observe_window(|| false);
    let shader = get("mesh-gradient").expect("registered shader");
    let id = "gallery/mesh-gradient";
    let node = Job {
        key: JobKey::Node(id.into()), shader, params: shader.defaults(),
        size: (40.0, 30.0), scale: 1.0, still: true,
    };
    let tile = Job { key: JobKey::Gallery(&shader.name), ..node.clone() };
    let first = player.set_jobs(vec![node.clone(), tile.clone()]);
    let next = player.set_jobs(vec![tile, Job { size: (80.0, 60.0), ..node }]);
    let canvas = first.nodes[id].signature().0;
    let gallery = first.gallery[shader.name.as_str()].signature().0;
    assert_ne!(canvas, gallery);
    assert_eq!(next.nodes[id].signature().0, canvas);
    assert_eq!(next.gallery[shader.name.as_str()].signature().0, gallery);
}

#[test]
fn an_empty_window_never_spawns_a_worker() {
    let player = Player::spawn();
    assert!(player.set_jobs(Vec::new()).is_empty());
    assert!(!player.probe().0);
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

#[test]
fn the_player_defers_hidden_jobs_and_resumes_with_the_latest_plan() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let player = Player::spawn();
    let visible = Arc::new(AtomicBool::new(false));
    let (send, checks) = std::sync::mpsc::channel();
    player.observe_window({
        let visible = visible.clone();
        move || {
            let shown = visible.load(Ordering::Acquire);
            let _ = send.send(shown);
            shown
        }
    });
    let shader = get("mesh-gradient").expect("registered shader");
    let job = Job {
        key: JobKey::Node("mesh".into()),
        shader,
        params: shader.defaults(),
        size: (80.0, 60.0),
        scale: 1.0,
        still: true,
    };
    let pixels = player.set_jobs(vec![job.clone()]);
    assert!(!checks.recv_timeout(Duration::from_secs(5)).expect("visibility check"));
    let resized = player.set_jobs(vec![Job { size: (40.0, 30.0), ..job }]);
    player.refresh_visibility();
    assert!(!checks.recv_timeout(Duration::from_secs(5)).expect("recheck while minimized"));
    assert_eq!(pixels.nodes["mesh"].size().0, 0, "no draw while minimized");

    if Gpu::try_new(Gpu::instance(), None).is_err() {
        return;
    }
    visible.store(true, Ordering::Release);
    player.refresh_visibility();
    let started = Instant::now();
    while resized.nodes["mesh"].size().0 == 0 && started.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(resized.nodes["mesh"].size(), (40, 30));
    assert_eq!(pixels.nodes["mesh"].size(), (40, 30), "the view keeps its original pixel handle");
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

#[test]
fn the_player_fills_every_job() {
    if Gpu::try_new(Gpu::instance(), None).is_err() {
        return;
    }
    let player = Player::spawn();
    let jobs: Vec<Job> = all().iter().map(|s| Job { key: JobKey::Node(s.name.clone()), shader: s, params: s.defaults(), size: (104.0, 78.0), scale: 2.0, still: false }).collect();
    let px = player.set_jobs(jobs.clone()).nodes;
    let started = std::time::Instant::now();
    while px.values().any(|p| p.size().0 == 0) && started.elapsed().as_secs() < 20 {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let empty: Vec<&String> = px.iter().filter(|(_, p)| p.size().0 == 0).map(|(k, _)| k).collect();
    assert!(empty.is_empty(), "never drawn after {:?}: {empty:?}", started.elapsed());
    eprintln!("all drawn in {:?}", started.elapsed());
    // A second set with the same keys keeps the same pixels.
    let again = player.set_jobs(jobs).nodes;
    assert!(again.iter().all(|(k, p)| p.size() == px[k].size()));
}
