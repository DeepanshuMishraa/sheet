use std::sync::Arc;

use super::*;

fn doc() -> Document {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "f":{"kind":"element","id":"f","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},
             "styles":{"position":"absolute","left":"100px","top":"50px","width":"200px","height":"120px","background":"#ff0000"}},
        "b":{"kind":"element","id":"b","parentId":"f","order":1,"namespace":"html","tag":"div","attributes":{},
             "styles":{"width":"40px","height":"40px","background":"#0000ff"}},
        "p":{"kind":"element","id":"p","parentId":null,"order":2,"namespace":"html","tag":"div",
             "attributes":{"data-sheet-page":"Two"},"styles":{"width":"300px","height":"200px","overflow":"hidden","background":"#00ff00"}}
      },
      "roots":["f","p"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},
      "metadata":{"createdAt":1,"updatedAt":2}
    }"##;
    match Document::parse(json) {
        Ok(d) => d,
        Err(e) => panic!("sample parses: {e}"),
    }
}

fn no_images() -> &'static Images {
    static I: std::sync::OnceLock<Images> = std::sync::OnceLock::new();
    I.get_or_init(Images::default)
}

fn opts(root: Option<&str>, ratio: f32) -> CaptureOptions<'_> {
    CaptureOptions { root, width: 1440.0, pixel_ratio: ratio, format: ImageFormat::Png, images: no_images() }
}

fn decode(c: &Captured) -> image::RgbaImage {
    match image::load_from_memory(&c.bytes) {
        Ok(i) => i.to_rgba8(),
        Err(e) => panic!("capture decodes: {e}"),
    }
}

fn near(p: &image::Rgba<u8>, want: [u8; 3]) -> bool {
    p.0[..3].iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 8)
}

/// GPU tests skip on machines without an adapter, as Rune's own do.
fn capture_or_skip(doc: Document, o: &CaptureOptions<'_>) -> Option<Captured> {
    match capture(Arc::new(doc), o) {
        Ok(c) => Some(c),
        Err(CaptureError::Gpu(e)) if std::env::var("RUNE_ALLOW_NO_GPU").is_ok() => {
            eprintln!("skipping: no GPU ({e})");
            None
        }
        Err(e) => panic!("capture: {e}"),
    }
}

#[test]
fn capture_and_cache_pngs_preserve_all_four_channels() {
    let raw: Vec<u8> = (0..4 * 127 * 9).map(|i| (i * 31 + i / 7) as u8).collect();
    let pixels = rune::Pixels::from_rgba(127, 9, raw.clone());
    let live = capture::encode(&raw, 127, 9, ImageFormat::Png).expect("live PNG");
    let saved = capture::encode_png(&pixels).expect("thumbnail PNG");
    for png in [live, saved] {
        let image = image::load_from_memory(&png).expect("decode").into_rgba8();
        assert_eq!(image.dimensions(), (127, 9));
        assert_eq!(image.into_raw(), raw);
    }
}

fn thumbnail_or_skip(sample: Document, size: (f32, f32)) -> Option<Vec<u8>> {
    let (styled, layout) = lay_out(&sample, &None, no_images());
    match thumbnail(Arc::new(sample), styled, layout, size, 8.0, 1.0, no_images()) {
        Ok(Some(px)) => Some(px.rgba()),
        Ok(None) => panic!("expected visible artwork"),
        Err(CaptureError::Gpu(_)) if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() => None,
        Err(e) => panic!("thumbnail: {e}"),
    }
}

#[test]
fn thumbnails_keep_stage_transparency_and_fit_the_artwork() {
    // The 200 × 120 frame fills a matching tile, with no band at either edge.
    let Some(cover) = thumbnail_or_skip(doc(), (100.0, 60.0)) else { return };
    assert_eq!(&cover[..4], &[0, 0, 255, 255]);
    assert_eq!(&cover[cover.len() - 4..], &[255, 0, 0, 255]);

    let framed = thumbnail_or_skip(doc(), (100.0, 100.0)).expect("square tile");
    assert_eq!(framed[3], 0, "unset stage must not add a black mat");
    let mut sample = doc();
    sample.metadata.stage_colors.get_or_insert_with(Default::default)
        .insert("main".into(), "rgba(255, 0, 0, 0.5)".into());
    let tinted = thumbnail_or_skip(sample, (100.0, 100.0)).expect("tinted stage");
    assert_eq!(&tinted[..3], &[255, 0, 0], "straight-alpha red");
    assert!(tinted[3].abs_diff(128) <= 1);
}

#[test]
fn thumbnails_focus_a_separate_frame_but_keep_overlapping_layers_together() {
    let size = (100.0, 60.0);
    let Some(cover) = thumbnail_or_skip(doc(), size) else { return };
    let mut page = doc();
    let mut sibling = page.element("f").expect("frame").clone();
    sibling.id = "second".into();
    sibling.order = 3.0;
    sibling.styles.insert("left".into(), "800px".into());
    page.roots.push(sibling.id.clone());
    page.nodes.insert(sibling.id.clone(), sheet_model::Node::Element(sibling.clone()));
    assert_eq!(thumbnail_or_skip(page.clone(), size).expect("two frames"), cover);

    sibling.id = "overlay".into();
    sibling.styles.insert("left".into(), "130px".into());
    sibling.styles.insert("background".into(), "lime".into());
    page.roots.push(sibling.id.clone());
    page.nodes.insert(sibling.id.clone(), sheet_model::Node::Element(sibling));
    let overview = thumbnail_or_skip(page, size).expect("overlapping artwork");
    assert_eq!(overview[3], 0, "the wider page is fitted with margins");
    assert!(overview.chunks_exact(4).any(|p| p == [0, 255, 0, 255]), "overlay remains visible");
}

#[test]
fn independent_draws_read_back_their_own_pixels() {
    let Some(reference) = capture_or_skip(doc(), &opts(Some("b"), 1.0)) else { return };
    let blue = decode(&reference);
    let start = std::sync::Barrier::new(8);
    std::thread::scope(|threads| {
        for i in 0..8 {
            let (start, blue) = (&start, &blue);
            threads.spawn(move || {
                let mut sample = doc();
                let color = [17 + i * 20, 48 + i * 17, 255 - i * 11];
                let Some(sheet_model::Node::Element(node)) = sample.nodes.get_mut("b") else { panic!("box") };
                node.styles.insert("background".into(), format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2]));
                start.wait();
                let shot = capture(Arc::new(sample), &opts(Some("b"), 1.0)).expect("concurrent capture");
                let image = decode(&shot);
                assert_eq!(image.dimensions(), blue.dimensions());
                assert!(image.pixels().all(|pixel| near(pixel, color)));
            });
        }
    });
}

#[test]
fn page_one_crops_to_its_content() {
    let Some(c) = capture_or_skip(doc(), &opts(None, 1.0)) else { return };
    assert_eq!((c.width, c.height), (200, 120));
    let img = decode(&c);
    assert!(near(img.get_pixel(150, 100), [255, 0, 0]), "frame is red: {:?}", img.get_pixel(150, 100));
    assert!(near(img.get_pixel(10, 10), [0, 0, 255]), "child is blue: {:?}", img.get_pixel(10, 10));
}

#[test]
fn a_node_captures_alone_at_the_pixel_ratio() {
    let Some(c) = capture_or_skip(doc(), &opts(Some("b"), 2.0)) else { return };
    assert_eq!((c.width, c.height), (80, 80));
    assert!(near(decode(&c).get_pixel(40, 40), [0, 0, 255]));
}

#[test]
fn a_bounded_page_captures_its_own_box() {
    let Some(c) = capture_or_skip(doc(), &opts(Some("p"), 1.0)) else { return };
    assert_eq!((c.width, c.height), (300, 200));
    assert!(near(decode(&c).get_pixel(150, 100), [0, 255, 0]));
}

#[test]
fn conic_gradient_draws_angled_stops_in_the_export() {
    let mut d = doc();
    let Some(sheet_model::Node::Element(node)) = d.nodes.get_mut("b") else { panic!("missing test node") };
    node.styles.insert(
        "background".into(),
        "conic-gradient(from 180deg at 25% 50%, red 0deg 90deg, blue 25% 1turn)".into(),
    );
    let Some(captured) = capture_or_skip(d, &opts(Some("b"), 1.0)) else { return };
    let img = decode(&captured);
    assert!(near(img.get_pixel(5, 30), [255, 0, 0]));
    assert!(near(img.get_pixel(5, 10), [0, 0, 255]));
    assert!(near(img.get_pixel(15, 30), [0, 0, 255]));
}

#[test]
fn svg_drop_shadow_draws_the_shape_and_keeps_the_clear_corners() {
    let mut d = doc();
    let svg = sheet_model::ElementNode {
        id: "svg".into(), parent_id: Some("f".into()), order: 2.0, namespace: sheet_model::Namespace::Svg, tag: "svg".into(),
        attributes: [("viewBox".to_owned(), "0 0 100 100".to_owned())].into(),
        styles: [
            ("width", "100px"), ("height", "100px"), ("position", "absolute"), ("left", "60px"), ("top", "10px"),
            ("color", "#0000ff"), ("filter", "drop-shadow(32px 0 2px #00ff00)"),
        ].into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect(),
    };
    let circle = sheet_model::ElementNode {
        id: "circle".into(), parent_id: Some("svg".into()), order: 1.0, namespace: sheet_model::Namespace::Svg, tag: "circle".into(),
        attributes: [("cx", "25"), ("cy", "30"), ("r", "16"), ("fill", "currentColor")]
            .into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect(),
        styles: Default::default(),
    };
    d.nodes.insert(svg.id.clone(), sheet_model::Node::Element(svg));
    d.nodes.insert(circle.id.clone(), sheet_model::Node::Element(circle));
    let Some(captured) = capture_or_skip(d, &opts(Some("f"), 1.0)) else { return };
    let img = decode(&captured);
    assert!(near(img.get_pixel(85, 40), [0, 0, 255]), "the circle uses currentColor");
    assert!(near(img.get_pixel(117, 40), [0, 255, 0]), "the offset circle casts a green shadow: {:?}", img.get_pixel(117, 40));
    assert!(near(img.get_pixel(132, 62), [255, 0, 0]), "the corner outside the shadow stays red");
}

#[test]
fn jpeg_encodes() {
    let o = CaptureOptions { format: ImageFormat::Jpeg, ..opts(Some("f"), 1.0) };
    let Some(c) = capture_or_skip(doc(), &o) else { return };
    assert_eq!(&c.bytes[..2], &[0xFF, 0xD8]);
}

#[test]
fn a_missing_node_is_an_error_not_an_image() {
    assert!(matches!(capture(Arc::new(doc()), &opts(Some("nope"), 1.0)), Err(CaptureError::MissingNode(_))));
}

#[test]
fn page_of_walks_to_the_page_node() {
    let d = doc();
    assert_eq!(page_of(&d, "b"), None);
    assert_eq!(page_of(&d, "p"), Some("p".to_owned()));
}

#[test]
fn a_shader_box_captures_its_frame() {
    let mut d = doc();
    let Some(shader) = sheet_shaders::get("static-radial-gradient") else { panic!("registry") };
    let node = sheet_shaders::node(shader, &sheet_shaders::Options { parent: Some("f".into()), order: 9.0, width: Some(100.0), height: Some(80.0), params: serde_json::Value::Null, at: Some((60.0, 20.0)) });
    let id = node.id().to_owned();
    d.nodes.insert(id.clone(), node);
    let Some(c) = capture_or_skip(d, &opts(Some(&id), 1.0)) else { return };
    let img = decode(&c);
    // Its default is cyan to white on black: the middle is bright and not the frame's red.
    let mid = img.get_pixel(50, 40);
    assert!(!near(mid, [255, 0, 0]) && mid.0[1] > 120, "{mid:?}");
}

fn red_png_data_url() -> String {
    let img = image::RgbaImage::from_pixel(4, 2, image::Rgba([255, 0, 0, 255]));
    let mut bytes = Vec::new();
    let _ = image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png);
    format!("data:image/png;base64,{}", sheet_db::b64::encode(&bytes))
}

#[test]
fn images_size_their_box_and_draw() {
    let mut d = doc();
    let src = red_png_data_url();
    d.nodes.insert("img".into(), sheet_model::Node::Element(sheet_model::ElementNode {
        id: "img".into(), parent_id: Some("f".into()), order: 5.0, namespace: sheet_model::Namespace::Html, tag: "img".into(),
        attributes: [("src".to_owned(), src)].into(), styles: [("width".to_owned(), "80px".to_owned())].into(),
    }));
    let Some(c) = capture_or_skip(d, &opts(Some("img"), 1.0)) else { return };
    // 4×2 natural size: an 80px width gives a 40px height.
    assert_eq!((c.width, c.height), (80, 40));
    assert!(near(decode(&c).get_pixel(40, 20), [255, 0, 0]));
}

#[test]
fn asset_sources_name_their_ids() {
    assert_eq!(images::asset_id("/api/asset/asset_1?x=1"), Some("asset_1"));
    assert_eq!(images::asset_id("asset:abc"), Some("abc"));
    assert_eq!(images::asset_id("https://x/y.png"), None);
    let assets: AssetSource = std::sync::Arc::new(|id: &str| (id == "a").then(Vec::new));
    let store = Images::new(assets, false);
    assert!(store.get("/api/asset/a").is_none(), "empty bytes do not decode");
    assert!(store.error("/api/asset/a").is_some_and(|e| e.contains("decode")));
    assert!(store.get("/api/asset/missing").is_none());
}

#[test]
fn an_asynchronous_store_decodes_off_the_caller_and_previews_at_their_size() {
    let img = image::RgbaImage::from_pixel(400, 100, image::Rgba([0, 0, 255, 255]));
    let mut png = Vec::new();
    let _ = image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png);
    let assets: AssetSource = std::sync::Arc::new(move |id: &str| (id == "wide").then(|| png.clone()));
    let store = Images::new(assets, true);
    let ((full, thumb), awaited) = Images::awaiting(|| (store.get("/api/asset/wide"), store.thumb("/api/asset/wide", 40)));
    assert!(full.is_none() && thumb.is_none(), "nothing decodes on the caller's thread");
    assert!(awaited, "the caller learns it asked for images still loading");
    let start = std::time::Instant::now();
    while store.generation() < 2 {
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "the decoders never finished");
        std::thread::yield_now();
    }
    let Some((px, natural)) = store.get("/api/asset/wide") else { panic!("the image did not arrive") };
    assert_eq!(natural, (400.0, 100.0));
    assert_eq!(px.size(), (400, 100));
    let Some(small) = store.thumb("/api/asset/wide", 40) else { panic!("the preview did not arrive") };
    assert_eq!(small.size(), (40, 10), "a preview fits its side and keeps its shape");
    store.forget("/api/asset/wide");
    assert!(store.is_empty(), "forgetting an image drops its previews too");
}

#[test]
fn concurrent_image_misses_queue_one_decode_and_wake_once() {
    use std::sync::{Barrier, atomic::{AtomicUsize, Ordering}, mpsc};
    let calls = Arc::new(AtomicUsize::new(0));
    let reads = calls.clone();
    let store = Images::new(Arc::new(move |_| {
        reads.fetch_add(1, Ordering::Relaxed);
        None
    }), true);
    let (ready, rx) = mpsc::channel();
    store.on_ready(move || { let _ = ready.send(()); });
    let start = Barrier::new(12);
    std::thread::scope(|threads| {
        for _ in 0..12 {
            threads.spawn(|| {
                start.wait();
                assert!(store.get("asset:missing").is_none());
            });
        }
    });
    rx.recv_timeout(std::time::Duration::from_secs(5)).expect("image resolved");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(store.generation(), 1);
    let tile = store.for_thumbnail();
    assert_eq!(tile.generation(), store.generation());
    let src = red_png_data_url();
    assert!(tile.get(&src).is_some());
    assert_eq!(tile.len(), 1);
    assert_eq!(store.len(), 1, "a tile's embedded originals stay out of the window cache");
    assert!(store.error("asset:missing").is_some());
    assert!(rx.try_recv().is_err());
}

#[test]
fn remote_tiles_share_a_download_without_filling_the_editor_cache() {
    use std::io::{BufRead, BufReader, Write};
    use std::time::Duration;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("loopback");
    let url = format!("http://{}/icon.png", listener.local_addr().expect("address"));
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().expect("request");
        socket.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
        for header in BufReader::new(&socket).lines() {
            if header.expect("header").is_empty() { break }
        }
        let png = sheet_db::b64::decode(red_png_data_url().split_once(',').expect("base64").1).expect("png");
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", png.len()).expect("headers");
        socket.write_all(&png).expect("image");
    });
    let editor = Images::new(Arc::new(|_| None), true);
    let batch = editor.thumbnail_batch();
    let (send, receive) = std::sync::mpsc::channel();
    editor.on_ready(move || { let _ = send.send(()); });
    let (first, waiting) = Images::awaiting(|| batch.for_thumbnail().get(&url));
    assert!(first.is_none() && waiting);
    receive.recv_timeout(Duration::from_secs(10)).expect("batch wakes window");
    let (_, size) = batch.for_thumbnail().get(&url).expect("another tile reuses the download");
    server.join().expect("remote fixture");
    assert_eq!(size, (4.0, 2.0));
    assert_eq!(batch.generation(), 1);
    assert_eq!(editor.generation(), 0);
    assert!(editor.is_empty());
}

#[test]
fn a_sweep_keeps_only_the_images_the_new_screen_uses() {
    let store = Images::default();
    let red = red_png_data_url();
    let other = red.replacen("data:image/png", "data:image/png;x=1", 1);
    assert!(store.get(&red).is_some() && store.get(&other).is_some());
    assert_eq!(store.len(), 2);
    let kept = store.sweep(|| store.get(&red).is_some());
    assert!(kept);
    assert_eq!(store.len(), 1, "the image the screen no longer shows is dropped");
    assert!(store.get(&other).is_some(), "a dropped image decodes again on use");
}

#[test]
fn bundled_fonts_register_under_their_css_names() {
    for (file, family) in [(&include_bytes!("../fonts/inter-latin.ttf")[..], "Inter"), (&include_bytes!("../fonts/paper-mono.ttf")[..], "Paper Mono"), (&include_bytes!("../fonts/playfair-display-latin.ttf")[..], "Playfair Display")] {
        let names = rune::text::add_font(file.to_vec());
        assert!(names.iter().any(|n| n == family), "{family}: {names:?}");
    }
}


#[test]
fn relaying_out_one_free_root_matches_a_full_layout() {
    let before = doc();
    let (styled, layout) = lay_out(&before, &None, no_images());
    // Resize the free frame; its child keeps its own box.
    let mut after = before.clone();
    if let Some(sheet_model::Node::Element(e)) = after.nodes.get_mut("f") {
        e.styles.insert("width".into(), "260px".into());
        e.styles.insert("left".into(), "120px".into());
    }
    let Some((st, lay)) = relayout_root(&after, &None, no_images(), &styled, &layout, "f") else { panic!("an absolute root relays out alone") };
    let (_, full) = lay_out(&after, &None, no_images());
    for id in ["f", "b"] {
        let (Some(&a), Some(&b)) = (lay.by_node.get(id), full.by_node.get(id)) else { panic!("{id} is laid out") };
        assert_eq!(lay.boxes[a].rect, full.boxes[b].rect, "{id}");
        assert_eq!(st.nodes[lay.boxes[a].styled].node_id(), Some(id));
    }
    assert_eq!(lay.boxes[0].children.len(), layout.boxes[0].children.len(), "one root replaced, none added");
    // A root in normal flow depends on its siblings: the caller lays the page out instead.
    let (styled2, layout2) = lay_out(&before, &Some("p".into()), no_images());
    let flow = layout2.boxes.first().and_then(|r| r.children.first()).and_then(|&c| styled2.nodes[layout2.boxes[c].styled].node_id().map(str::to_owned));
    if let Some(flow) = flow {
        assert!(relayout_root(&before, &Some("p".into()), no_images(), &styled2, &layout2, &flow).is_none());
    }
}

#[test]
fn container_queries_resize_children_from_their_containers_laid_out_width() {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "wide":{"kind":"element","id":"wide","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{"class":"wrap"},"styles":{"width":"600px","padding":"0 50px"}},
        "a":{"kind":"element","id":"a","parentId":"wide","order":1,"namespace":"html","tag":"div","attributes":{"class":"item"},"styles":{"height":"10px"}},
        "narrow":{"kind":"element","id":"narrow","parentId":null,"order":2,"namespace":"html","tag":"div","attributes":{"class":"wrap"},"styles":{"width":"300px"}},
        "b":{"kind":"element","id":"b","parentId":"narrow","order":1,"namespace":"html","tag":"div","attributes":{"class":"item"},"styles":{"height":"10px"}}
      },
      "roots":["wide","narrow"],
      "stylesheets":{"s":{"id":"s","name":"Main","order":1,"ruleOrder":["r1","r2","r3"],"rules":{
        "r1":{"id":"r1","selector":".wrap","declarations":{"container-type":"inline-size","box-sizing":"border-box"},"conditions":[],"order":1},
        "r2":{"id":"r2","selector":".item","declarations":{"width":"100px"},"conditions":[],"order":2},
        "r3":{"id":"r3","selector":".item","declarations":{"width":"250px"},"conditions":[{"kind":"container","query":"(width >= 500px)"}],"order":3}
      }}},
      "stylesheetOrder":["s"],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    let d = match Document::parse(json) {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let (_, layout) = lay_out_in(&d, &None, (1440.0, 900.0), no_images());
    let width = |id: &str| layout.by_node.get(id).map(|&b| layout.boxes[b].rect[2]);
    assert_eq!(width("a"), Some(250.0), "600px less 100px of padding leaves a 500px content box, which matches");
    assert_eq!(width("b"), Some(100.0), "a 300px container keeps the base width");
}

#[test]
fn nested_container_queries_use_resolved_sizes_and_container_font_units() {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "outer":{"kind":"element","id":"outer","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"1000px","height":"500px","container":"parent / size"}},
        "inner":{"kind":"element","id":"inner","parentId":"outer","order":1,"namespace":"html","tag":"div","attributes":{"class":"inner"},"styles":{"container":"child / size","container-type":"inline-size !important","box-sizing":"border-box","padding":"0 10%","border":"20px none","font-size":"32px"}},
        "leaf":{"kind":"element","id":"leaf","parentId":"inner","order":1,"namespace":"html","tag":"div","attributes":{"class":"leaf"},"styles":{"width":"10px","height":"10px"}}
      },
      "roots":["outer"],
      "stylesheets":{"s":{"id":"s","name":"Main","order":1,"ruleOrder":["init","grow","match","em","axis"],"rules":{
        "init":{"id":"init","selector":".inner","declarations":{"width":"300px"},"conditions":[],"order":1},
        "grow":{"id":"grow","selector":".inner","declarations":{"width":"600px"},"conditions":[{"kind":"container","query":"parent (width >= 800px)"}],"order":2},
        "match":{"id":"match","selector":".leaf","declarations":{"width":"250px !important"},"conditions":[{"kind":"container","query":"child (width >= 400px) and (width < 450px)"}],"order":3},
        "em":{"id":"em","selector":".leaf","declarations":{"width":"300px !important"},"conditions":[{"kind":"container","query":"child (width >= 15em)"}],"order":4},
        "axis":{"id":"axis","selector":".leaf","declarations":{"width":"350px !important"},"conditions":[{"kind":"container","query":"not (height >= 400px)"}],"order":5}
      }}},
      "stylesheetOrder":["s"],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    let doc = Document::parse(json).expect("container query fixture");
    let viewport = (1440.0, 900.0);
    let (styled, layout) = lay_out_in(&doc, &None, viewport, no_images());
    let sizes = container_sizes(&styled, &layout);
    assert_eq!(sizes["inner"].0, 400.0);
    assert_eq!(layout.boxes[layout.by_node["leaf"]].rect[2], 250.0);
    let ids = ["leaf".to_owned()].into_iter().collect();
    let captured = StyledTree::matched_declarations(&doc, &None, Env { viewport }, &ids, &sizes);
    assert_eq!(captured["leaf"]["width"], "250px !important");
}

#[test]
fn an_inline_elements_horizontal_padding_takes_room_in_its_line() {
    let page = |pad: &str| {
        let json = format!(r##"{{
          "model":"web","schemaVersion":3,"id":"d","name":"Doc",
          "nodes":{{
            "p":{{"kind":"element","id":"p","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{{}},"styles":{{"position":"absolute","left":"0px","top":"0px"}}}},
            "t1":{{"kind":"text","id":"t1","parentId":"p","order":1,"text":"Status "}},
            "chip":{{"kind":"element","id":"chip","parentId":"p","order":2,"namespace":"html","tag":"span","attributes":{{}},"styles":{{"padding":"2px {pad}","border-radius":"999px","background":"#eeeeee"}}}},
            "t2":{{"kind":"text","id":"t2","parentId":"chip","order":1,"text":"Live"}}
          }},
          "roots":["p"],"stylesheets":{{}},"stylesheetOrder":[],"components":{{}},"instances":{{}},
          "metadata":{{"createdAt":0,"updatedAt":0}}
        }}"##);
        match Document::parse(&json) {
            Ok(d) => d,
            Err(e) => panic!("{e}"),
        }
    };
    let width = |d: &Document| {
        let (_, layout) = lay_out(d, &None, no_images());
        layout.by_node.get("p").map(|&b| layout.boxes[b].rect[2]).unwrap_or_default()
    };
    let (tight, padded) = (width(&page("0px")), width(&page("10px")));
    assert!((padded - tight - 20.0).abs() < 1.0, "10px each side adds 20px: {tight} then {padded}");
}

#[test]
fn an_inherited_container_shorthand_uses_the_nearest_ancestor() {
    let doc = Document::empty("d", "D", 0.0);
    let html = r#"<style>@container card (min-width:600px){.leaf{width:250px}}</style>
      <div style="width:800px;container:card / inline-size">
        <div style="width:400px;container:inherit">
          <div class="leaf" style="height:10px"></div>
        </div>
      </div>"#;
    let width = |html: &str| {
        let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
        let doc = doc.apply(&sheet_model::Transaction::new("Fixture", import.operations)).unwrap().document;
        let (styled, layout) = lay_out(&doc, &None, no_images());
        let leaf = styled.nodes.iter().find(|node| node.attributes.get("class").is_some_and(|value| value == "leaf")).unwrap();
        layout.boxes[layout.by_node[leaf.node_id().unwrap()]].rect[2]
    };
    assert_eq!(width(&html.replace(";container:inherit", "")), 250.0);
    assert_eq!(width(html), 400.0);
}

#[test]
fn a_nested_inline_box_keeps_one_outer_ring_across_the_text() {
    let doc = Document::empty("d", "D", 0.0);
    let html = r#"<p><span style="border:2px solid red;padding:0 8px;border-radius:6px">Status <span style="padding:0 4px">Live</span> Now</span></p>"#;
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&sheet_model::Transaction::new("Fixture", import.operations)).unwrap().document;
    let (_, layout) = lay_out(&doc, &None, no_images());
    let b = layout.boxes.iter().find(|b| matches!(&b.content, sheet_layout::Content::Text(run) if run.text.contains("Live"))).unwrap();
    let sheet_layout::Content::Text(run) = &b.content else { unreachable!() };
    let rings = crate::text_host::nested_borders(run, b.rect[2] + 0.5);
    assert_eq!(rings.len(), 1);
    let ([_, _, width, _], radius, _, stroke) = rings[0];
    assert!(width > 100.0, "continuous border width: {width}");
    assert_eq!(radius, [6.0; 4]);
    assert_eq!(stroke, 2.0);
}

#[test]
fn a_root_without_vertical_insets_needs_its_preceding_sibling() {
    let blank = Document::empty("d", "Flow", 0.0);
    let html = "<section style='position:static;height:60px'></section>\
                <article style='position:absolute;left:0;top:0;width:100px;height:80px'>Hi</article>";
    let plan = blank.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let root = &plan.roots[1];
    let mut doc = blank.apply(&sheet_model::Transaction::new("fixture", plan.operations)).expect("apply").document;
    let (styled, layout) = lay_out(&doc, &None, no_images());
    assert!(relayout_root(&doc, &None, no_images(), &styled, &layout, root).is_some());

    let Some(sheet_model::Node::Element(el)) = doc.nodes.get_mut(root) else { panic!("frame") };
    el.styles.remove("top");
    assert!(relayout_root(&doc, &None, no_images(), &styled, &layout, root).is_none());
    let (styled, layout) = lay_out(&doc, &None, no_images());
    assert_eq!(layout.boxes[layout.by_node[root]].rect[1], 60.0);
    assert!(relayout_root(&doc, &None, no_images(), &styled, &layout, root).is_none());
}

#[test]
fn repeated_middle_frame_edits_share_unchanged_boxes_and_match_full_layout() {
    let blank = Document::empty("d", "Three frames", 0.0);
    let html = "<main style='position:absolute;left:20px;top:30px;width:200px;height:140px'><p>Hello</p></main>".repeat(3);
    let plan = blank.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("plan");
    let (first, middle, last) = (&plan.roots[0], &plan.roots[1], &plan.roots[2]);
    let mut doc = blank.apply(&sheet_model::Transaction::new("fixture", plan.operations)).expect("apply").document;
    let (mut styled, mut layout) = lay_out(&doc, &None, no_images());
    for width in ["300px", "100px", "40px"] {
        let Some(sheet_model::Node::Element(frame)) = doc.nodes.get_mut(middle) else { panic!("middle") };
        frame.styles.insert("width".into(), width.into());
        let (next, fresh) = relayout_root(&doc, &None, no_images(), &styled, &layout, middle).expect("free frame");
        let (full, reference) = lay_out(&doc, &None, no_images());
        assert!(Rc::ptr_eq(&next.by_id, &styled.by_id));
        assert!(Rc::ptr_eq(&fresh.by_node, &layout.by_node));
        for id in [first, last] {
            assert!(Rc::ptr_eq(&next.nodes[next.by_id[id]], &styled.nodes[styled.by_id[id]]));
            assert!(Rc::ptr_eq(&fresh.boxes[fresh.by_node[id]], &layout.boxes[layout.by_node[id]]));
        }
        assert_eq!(full.by_id, next.by_id);
        assert_eq!(reference.by_node, fresh.by_node);
        for (a, b) in full.nodes.iter().zip(&next.nodes) {
            assert_eq!((a.parent, &a.children), (b.parent, &b.children));
        }
        for (a, b) in reference.boxes.iter().zip(&fresh.boxes) {
            assert_eq!((a.styled, &a.children, a.rect), (b.styled, &b.children, b.rect));
        }
        (styled, layout) = (next, fresh);
    }
}

#[test]
fn a_root_splice_removes_hidden_boxes_and_keeps_other_roots() {
    let mut before = doc();
    let Some(sheet_model::Node::Element(other)) = before.nodes.get_mut("p") else { panic!("fixture page") };
    other.attributes.remove("data-sheet-page");
    let (styled, layout) = lay_out(&before, &None, no_images());
    let mut after = before.clone();
    let Some(sheet_model::Node::Element(child)) = after.nodes.get_mut("b") else { panic!("fixture child") };
    child.styles.insert("display".into(), "none".into());
    let (sampled_styled, sampled) = relayout_root(&after, &None, no_images(), &styled, &layout, "f").unwrap();
    assert!(layout.by_node.contains_key("b"));
    assert!(!sampled.by_node.contains_key("b"));
    // The splice renumbers boxes in preorder, so the other root keeps its box, not its index.
    let (old, new) = (&layout.boxes[layout.by_node["p"]], &sampled.boxes[sampled.by_node["p"]]);
    assert_eq!(new.rect, old.rect);
    assert_eq!(sampled_styled.nodes[new.styled].node_id(), Some("p"));
}

#[test]
fn coincident_nested_spans_keep_their_own_rings_and_padding() {
    let doc = Document::empty("d", "D", 0.0);
    let html = r#"<p><span style="border:2px solid red;padding:0 8px"><span style="border:2px solid red;padding:0 4px">Live</span></span></p>"#;
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&sheet_model::Transaction::new("Fixture", import.operations)).unwrap().document;
    let (_, layout) = lay_out(&doc, &None, no_images());
    let b = layout.boxes.iter().find(|b| matches!(&b.content, sheet_layout::Content::Text(run) if run.text == "Live")).unwrap();
    let sheet_layout::Content::Text(run) = &b.content else { unreachable!() };
    let rings = crate::text_host::nested_borders(run, b.rect[2] + 0.5);
    assert_eq!(rings.len(), 2);
    let [outer, inner] = [rings[0].0, rings[1].0];
    assert_eq!(inner[0] - outer[0], 8.0);
    assert_eq!(outer[2] - inner[2], 16.0);
}

#[test]
fn svg_export_draws_boxes_borders_gradients_and_wrapped_text_as_vectors() {
    let doc = Document::empty("d", "D", 0.0);
    let html = r#"<div style="position:absolute;left:0;top:0;width:240px;padding:12px;background:linear-gradient(90deg,#ff0000,#0000ff);border:2px solid #00ff00;border-radius:8px"><p style="margin:0;font-size:16px;color:#111111">A headline long enough to wrap onto a second line &amp; more</p></div>"#;
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&sheet_model::Transaction::new("Fixture", import.operations)).unwrap().document;
    let out = crate::vector::svg(Arc::new(doc), &opts(None, 1.0)).unwrap();
    assert!(out.svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""), "{}", out.svg);
    assert!(out.svg.contains("<linearGradient"), "the gradient is a vector gradient");
    assert!(out.svg.contains("stroke=\"#00ff00\""), "the border is a stroke");
    assert!(out.svg.matches("<text ").count() >= 2, "the paragraph wraps into lines: {}", out.svg);
    assert!(out.svg.contains("&amp; more"), "text is escaped");
    assert!(out.width > 200.0 && out.height > 0.0);
}

#[test]
fn svg_export_of_a_missing_node_says_so() {
    let err = crate::vector::svg(Arc::new(doc()), &opts(Some("nope"), 1.0)).unwrap_err();
    assert!(matches!(err, CaptureError::MissingNode(_)));
}

fn transform(css: &str) -> crate::paint::BoxTransform {
    let units = sheet_css::length::Units { em: 16.0, rem: 16.0, vw: 1000.0, vh: 1000.0 };
    crate::paint::BoxTransform::of([0.0, 0.0, 100.0, 50.0], &sheet_css::paint::parse_transforms(css, &units), [0.5, 0.5])
}

fn points_near(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
}

#[test]
fn skew_shears_points_about_the_origin() {
    let t = transform("skewX(45deg)");
    assert!(t.similarity().is_none(), "skew needs the affine path");
    // The bottom edge sits 25px below the centre, so it leans 25px right.
    assert!(points_near(t.project([0.0, 50.0]), [25.0, 50.0]));
    let back = t.unproject([25.0, 50.0]);
    assert!(back.is_some_and(|p| points_near(p, [0.0, 50.0])));
}

#[test]
fn non_uniform_scale_keeps_both_axes() {
    let t = transform("scale(2, 1)");
    assert!(t.similarity().is_none());
    assert!(points_near(t.project([100.0, 50.0]), [150.0, 50.0]));
}

#[test]
fn transform_lists_compose_in_css_order() {
    // Rotating first turns the later translate onto the y axis.
    let t = transform("rotate(90deg) translate(10px, 0)");
    assert!(points_near(t.project([50.0, 25.0]), [50.0, 35.0]));
    let s = t.similarity();
    assert!(s.is_some_and(|s| (s.scale - 1.0).abs() < 1e-5 && points_near(s.offset, [0.0, 10.0])));
}

#[test]
fn collapsed_transforms_hit_nothing() {
    assert!(transform("scale(0)").unproject([50.0, 25.0]).is_none());
}

#[test]
fn css_matrix_reaches_raster_and_vector_exports() {
    let mut d = doc();
    let Some(sheet_model::Node::Element(node)) = d.nodes.get_mut("b") else { panic!("missing child") };
    node.styles.insert("transform".into(), "matrix(1, 0, .5, 1, 40, 10)".into());
    node.styles.insert("transform-origin".into(), "0 0".into());

    let options = opts(Some("f"), 1.0);
    let svg = crate::vector::svg(Arc::new(d.clone()), &options).expect("SVG export");
    assert!(svg.svg.contains("matrix(1 0 0.5 1 40 10)"));
    let Some(capture) = capture_or_skip(d.clone(), &options) else { return };
    let image = decode(&capture);
    assert!(near(image.get_pixel(10, 10), [255, 0, 0]), "the untransformed child is gone");
    assert!(near(image.get_pixel(65, 30), [0, 0, 255]), "the transformed child paints at its new location");

    let selection = opts(Some("b"), 1.0);
    let svg = crate::vector::svg(Arc::new(d.clone()), &selection).expect("SVG selection");
    assert_eq!((svg.width, svg.height), (60.0, 40.0));
    let Some(capture) = capture_or_skip(d, &selection) else { return };
    assert_eq!((capture.width, capture.height), (60, 40));
    assert!(near(decode(&capture).get_pixel(30, 20), [0, 0, 255]));
}

#[test]
fn percent_decoding_keeps_multibyte_text_whole() {
    // A `%` right before a multibyte character once sliced the str mid-character and panicked.
    assert_eq!(crate::images::percent_decode("a%é%41"), "a%é%41".replace("%41", "A").into_bytes());
    assert_eq!(crate::images::percent_decode("%"), b"%".to_vec());
    assert_eq!(crate::images::percent_decode("%E2%9C%93"), "✓".as_bytes().to_vec());
}

#[test]
fn a_preview_store_reuses_decoded_images_and_never_fetches_inline() {
    let red = red_png_data_url();
    let shared = Images::default();
    assert!(shared.get(&red).is_some());
    // The source is gone, but the decoded image is still shown.
    let preview = shared.preview();
    let unreadable = Images::new(std::sync::Arc::new(|_: &str| None), true);
    assert!(preview.get(&red).is_some(), "an image already decoded is reused");
    let ((got, awaited), external) = Images::external(|| Images::awaiting(|| unreadable.preview().get("https://127.0.0.1:9/x.png")));
    assert!(got.is_none() && awaited, "a remote image is left to the shared store's background fetch");
    assert!(external, "a URL is read from outside the database");
}

#[test]
fn retrying_reloads_only_images_that_failed() {
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = reads.clone();
    let red = red_png_data_url();
    let assets: AssetSource = std::sync::Arc::new(move |_: &str| {
        counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        None
    });
    let store = Images::new(assets, false);
    assert!(store.get(&red).is_some());
    assert!(store.get("/api/asset/gone").is_none());
    assert!(store.get("/api/asset/gone").is_none(), "a failure is remembered");
    assert_eq!(reads.load(std::sync::atomic::Ordering::Relaxed), 1);
    store.retry_failed();
    assert!(store.get("/api/asset/gone").is_none());
    assert_eq!(reads.load(std::sync::atomic::Ordering::Relaxed), 2, "a retried failure loads again");
    assert_eq!(store.len(), 2, "the decoded image stays");
}
