use std::rc::Rc;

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
    match capture(Rc::new(doc), o) {
        Ok(c) => Some(c),
        Err(CaptureError::Gpu(e)) if std::env::var("RUNE_ALLOW_NO_GPU").is_ok() => {
            eprintln!("skipping: no GPU ({e})");
            None
        }
        Err(e) => panic!("capture: {e}"),
    }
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
    assert!(matches!(capture(Rc::new(doc()), &opts(Some("nope"), 1.0)), Err(CaptureError::MissingNode(_))));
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
