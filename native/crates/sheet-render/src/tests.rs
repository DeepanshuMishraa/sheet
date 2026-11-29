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

fn opts(root: Option<&str>, ratio: f32) -> CaptureOptions<'_> {
    CaptureOptions { root, width: 1440.0, pixel_ratio: ratio, format: ImageFormat::Png }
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
