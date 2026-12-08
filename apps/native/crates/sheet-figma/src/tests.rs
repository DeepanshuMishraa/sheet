use std::collections::BTreeMap;
use std::io::{Cursor, Write};

use flate2::{Compression, write::DeflateEncoder};
use serde_json::json;
use sheet_model::{Document, Transaction};

use super::*;

#[test]
fn figma_file_and_clipboard_share_the_kiwi_mapper() {
    let canvas = design_canvas();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("canvas.fig", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&canvas).unwrap();
    zip.start_file("images/example", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"\x89PNG\r\n\x1a\n").unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let file = from_fig(&archive).expect("local file");
    assert_eq!(file.images().next().map(|(name, _)| name), Some("example"));

    let doc = Document::empty("design", "Design", 1.0);
    let plan = file
        .plan(&doc, Placement::Pages, &BTreeMap::new())
        .expect("file plan");
    let root = plan.roots[0].clone();
    let result = doc
        .apply(&Transaction::new("Figma file", plan.operations))
        .expect("file transaction");
    // An empty design takes the first Figma page as Page 1, with its layers at the origin.
    let pages = result.document.pages();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].name, "Screens");
    assert_eq!(result.document.visible_roots(&None), vec![root.clone()]);
    assert_eq!(result.document.layer_name(&root), "Landing");
    let frame = result.document.element(&root).expect("landing frame");
    assert_eq!(
        (frame.styles["left"].as_str(), frame.styles["top"].as_str()),
        ("0px", "0px")
    );

    // A design with layers keeps them and gets the Figma page as a new page.
    let plan = file
        .plan(&result.document, Placement::Pages, &BTreeMap::new())
        .expect("second file plan");
    let page = plan.roots[0].clone();
    let again = result
        .document
        .apply(&Transaction::new("Figma file", plan.operations))
        .expect("second file transaction");
    assert_eq!(again.document.pages()[1].name, "Screens");
    let frame = again.document.ordered_children(Some(&page))[0];
    assert_eq!(again.document.layer_name(frame.id()), "Landing");

    let clipboard = format!(
        "<span><!--(figma){}(/figma)--></span>",
        STANDARD.encode(&canvas)
    );
    assert!(is_clipboard(&clipboard));
    let paste = from_clipboard(&clipboard).expect("clipboard selection");
    let plan = paste
        .plan(
            &doc,
            Placement::Selection {
                page: None,
                origin: [50.0, 72.0],
            },
            &BTreeMap::new(),
        )
        .expect("paste plan");
    assert_eq!(plan.layer_count, 1);
    let root = plan.roots[0].clone();
    let tx = doc
        .apply(&Transaction::new("Paste Figma", plan.operations))
        .expect("paste transaction");
    assert_eq!(tx.document.pages().len(), 1);
    assert_eq!(tx.document.element(&root).unwrap().styles["left"], "50px");
    assert_eq!(tx.document.layer_name(&root), "Landing");
    assert!(
        tx.document
            .apply(&tx.inverse)
            .unwrap()
            .document
            .nodes
            .is_empty()
    );
}

#[test]
fn rest_import_maps_flex_rich_text_vectors_and_asset_references() {
    let source = json!({"document": {
        "id": "0:0", "type": "DOCUMENT", "children": [{
            "id": "0:1", "type": "CANVAS", "name": "Designs", "children": [{
                "id": "1:1", "type": "FRAME", "name": "Card",
                "layoutMode": "VERTICAL", "layoutSizingVertical": "HUG", "layoutSizingHorizontal": "FIXED",
                "size": {"x": 256, "y": 144}, "itemSpacing": 12, "paddingTop": 20,
                "fills": [{"type":"IMAGE", "scaleMode":"FIT", "imageRef":"image"}],
                "children": [{
                    "id": "1:2", "type":"TEXT", "name":"Heading", "characters":"A🧪C",
                    "layoutAlign": "STRETCH", "size": {"x": 100, "y": 30},
                    "characterStyleOverrides": [0, 1, 1, 0],
                    "style": {"fontFamily":"Inter","fontSize":18,"fontWeight":500},
                    "styleOverrideTable":{"1":{"fontWeight":700}},
                    "fills":[{"type":"SOLID", "color":{"r":1.0,"g":0,"b":0}}]
                },{
                    "id": "1:3", "type":"VECTOR", "name":"Icon", "size":{"x":16,"y":16},
                    "layoutPositioning": "ABSOLUTE", "relativeTransform":[[1,0,14],[0,1,20]],
                    "fillGeometry":[{"path":"M 0 0 L 16 16 L 16 0 Z","windingRule":"EVENODD"}],
                    "fills":[{"type":"SOLID","color":{"r":0,"g":0,"b":1}}]
                }]
            }]
        }]
    }});
    let doc = Document::empty("sample", "Sample", 1.0);
    let import = from_rest(&source).unwrap();
    let sources = BTreeMap::from([("image".into(), "/api/asset/test".into())]);
    let plan = import.plan(&doc, Placement::Pages, &sources).unwrap();
    assert_eq!((plan.layer_count, plan.flex_count), (3, 1));
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    let tx = doc
        .apply(&Transaction::new("Import Figma", plan.operations))
        .unwrap();
    let card = tx
        .document
        .nodes
        .values()
        .filter_map(|node| node.as_element())
        .find(|node| {
            node.attributes
                .get("data-name")
                .is_some_and(|name| name == "Card")
        })
        .unwrap();
    assert_eq!(card.styles["display"], "flex");
    assert_eq!(card.styles["height"], "max-content");
    assert_eq!(card.styles["background-image"], "url(/api/asset/test)");
    let html = tx.document.portable_node_html(&card.id);
    assert!(html.contains("<path"));
    assert!(html.contains("fill-rule=\"evenodd\""));
    assert!(html.contains("🧪</span>C"));
    assert!(
        tx.document
            .apply(&tx.inverse)
            .unwrap()
            .document
            .nodes
            .is_empty()
    );
}

#[test]
fn malformed_inputs_report_recovery() {
    let broken = from_clipboard("<!--(figma)nope(/figma)-->").err().unwrap();
    assert!(broken.contains("Figma"));
    assert!(from_fig(b"fig-kiwi").is_err());
    assert!(from_rest(&json!({"nodes": {"1:5":null}})).is_err());
    assert!(file_link("https://www.figma.com/design/ABcd19/Foo?node-id=1-4").is_ok());
    assert!(file_link("https://www.figma.com.fake/design/ABcd19").is_err());
    assert!(file_link("https://www.figma.com/design/ABcd19/Foo?node-id=..").is_err());
}

// Our own three-layer document using a schema embedded in the same binary wire
// format as a Figma canvas. Tags are intentionally distinct from the shipped schema.
fn design_canvas() -> Vec<u8> {
    let mut schema = vec![6];
    definition(
        &mut schema,
        "GUID",
        1,
        &[("sessionID", -4, 0, 1), ("localID", -4, 0, 2)],
    );
    definition(
        &mut schema,
        "ParentIndex",
        1,
        &[("guid", 0, 0, 1), ("position", -6, 0, 2)],
    );
    definition(
        &mut schema,
        "NodeType",
        0,
        &[
            ("DOCUMENT", 0, 0, 0),
            ("CANVAS", 0, 0, 1),
            ("FRAME", 0, 0, 2),
        ],
    );
    definition(
        &mut schema,
        "Vector",
        1,
        &[("x", -5, 0, 1), ("y", -5, 0, 2)],
    );
    definition(
        &mut schema,
        "Node",
        2,
        &[
            ("guid", 0, 0, 6),
            ("type", 2, 0, 7),
            ("name", -6, 0, 8),
            ("parentIndex", 1, 0, 9),
            ("size", 3, 0, 10),
        ],
    );
    definition(&mut schema, "Message", 2, &[("nodeChanges", 4, 1, 1)]);

    let mut message = vec![1, 3]; // nodeChanges array, three records
    for (index, name) in ["Document", "Screens", "Landing"].iter().enumerate() {
        let index = index as u8;
        message.extend([6, 0, index, 7, index, 8]); // guid, type, name tag
        c_string(&mut message, name);
        if index > 0 {
            message.extend([9, 0, index - 1]); // parentIndex → GUID, position
            c_string(&mut message, "!");
        }
        if index == 2 {
            message.push(10); // vector size as two Kiwi floats
            message.extend(180.0f32.to_bits().rotate_right(23).to_le_bytes());
            message.extend(120.0f32.to_bits().rotate_right(23).to_le_bytes());
        }
        message.push(0);
    }
    message.push(0);
    let mut canvas = b"fig-kiwi".to_vec();
    canvas.extend(106u32.to_le_bytes());
    for chunk in [schema, message] {
        let mut deflate = DeflateEncoder::new(Vec::new(), Compression::default());
        deflate.write_all(&chunk).unwrap();
        let compressed = deflate.finish().unwrap();
        canvas.extend((compressed.len() as u32).to_le_bytes());
        canvas.extend(compressed);
    }
    canvas
}

fn definition(out: &mut Vec<u8>, name: &str, kind: u8, fields: &[(&str, i8, u8, u8)]) {
    c_string(out, name);
    out.extend([kind, fields.len() as u8]);
    for (name, ty, array, tag) in fields {
        c_string(out, name);
        out.extend([((ty << 1) ^ (ty >> 7)) as u8, *array, *tag]);
    }
}

fn c_string(out: &mut Vec<u8>, text: &str) {
    out.extend(text.as_bytes());
    out.push(0);
}

#[test]
fn paper_code_exports_keep_their_editable_structure() {
    use sheet_model::code::{Lang, Styling};
    use sheet_model::html::Target;
    let doc = Document::empty("paper", "Paper import", 1.0);
    let code = r#"
export default function Badge() {
    return <div layer-name="Badge" style={{ display: "flex", gap: 8, borderRadius: 16 }}>
        <svg width="16" height="16" viewBox="0 0 16 16"><path fill="currentColor" d="M2 2L14 8L2 14Z" /></svg>
        <span>Weekly report</span>
    </div>
}
"#;
    let plan = doc
        .import_jsx(code, Target::Append { parent: None })
        .unwrap();
    let root = plan.roots[0].clone();
    let tx = doc
        .apply(&Transaction::new("Import from Paper", plan.operations))
        .unwrap();
    assert_eq!(tx.document.layer_name(&root), "Badge");
    let html = tx.document.portable_node_html(&root);
    assert!(
        html.contains("display:flex") && html.contains("<path") && html.contains("Weekly report")
    );
    for styling in [Styling::Inline, Styling::Tailwind] {
        let react = tx
            .document
            .to_react(Some(&root), styling, Lang::Tsx)
            .unwrap();
        let plan = doc
            .import_jsx(&react, Target::Append { parent: None })
            .unwrap();
        let round_trip = doc
            .apply(&Transaction::new(
                "Reimport exported Paper design",
                plan.operations,
            ))
            .unwrap();
        let html = round_trip.document.portable_html();
        assert!(
            html.replace(' ', "").contains("display:flex")
                && html.contains("<path")
                && html.contains("Weekly report")
        );
    }
}

#[test]
fn figma_component_masters_can_be_reused_after_import() {
    let document = Document::empty("components", "Components", 1.0);
    let import = from_rest(&json!({"nodes":{"1:1": {"document":{
        "id":"1:1","type":"COMPONENT","name":"Status Pill","size":{"x":100,"y":40},"children":[
            {"id":"1:2","type":"TEXT","name":"Label","characters":"Open","size":{"x":55,"y":20}}
        ]
    }}, "2:1": {"document": {
        "id":"2:1", "type":"INSTANCE", "name":"Closed pill", "componentId":"1:1", "size":{"x":110,"y":40}, "children":[
            {"id":"I2:1;1:2","type":"TEXT","name":"Label","characters":"Closed","size":{"x":55,"y":20}}
        ]
    }}}}))
    .unwrap();
    let plan = import
        .plan(&document, Placement::Pages, &BTreeMap::new())
        .unwrap();
    let tx = document
        .apply(&Transaction::new("Figma components", plan.operations))
        .unwrap();
    let component = tx.document.components.values().next().unwrap();
    assert_eq!(component.name, "Status Pill");
    assert_eq!(tx.document.template_members().len(), 3);
    assert_eq!(tx.document.instances.len(), 2);
    let instance = tx
        .document
        .instances
        .values()
        .find(|instance| tx.document.layer_name(&instance.root_id) == "Closed pill")
        .unwrap();
    assert_eq!(instance.props["label"].as_text(), Some("Closed"));
    assert_eq!(
        tx.document.element(&instance.root_id).unwrap().styles["width"],
        "110px"
    );
    let undone = tx.document.apply(&tx.inverse).unwrap().document;
    assert!(undone.nodes.is_empty() && undone.components.is_empty());
}

#[test]
#[ignore = "downloads a Figma-authored fixture on demand; see the native README"]
fn figma_clipboard_reference_fixture() {
    let path = std::env::var("SHEET_TEST_FIGMA_CLIPBOARD")
        .expect("path to frame-with-r-g-b-rect.clipboard.html");
    let html = std::fs::read_to_string(path).expect("read the pinned clipboard fixture");
    let import = from_clipboard(&html).expect("decode Figma's clipboard payload");
    let doc = Document::empty("fixture", "Clipboard Fixture", 1.0);
    let plan = import
        .plan(
            &doc,
            Placement::Selection {
                page: None,
                origin: [0.0; 2],
            },
            &BTreeMap::new(),
        )
        .expect("plan Figma paste");
    let root = plan.roots[0].clone();
    let applied = doc
        .apply(&Transaction::new("Paste Figma fixture", plan.operations))
        .unwrap();
    assert_eq!(applied.document.ordered_children(Some(&root)).len(), 3);
    assert_eq!(applied.document.ordered_children(None).len(), 1);
    let html = applied.document.portable_node_html(&root);
    assert!(
        html.contains("#FF0000") && html.contains("#0000FF"),
        "{html}"
    );
}

#[test]
#[ignore = "downloads a Figma-authored fixture on demand; see the native README"]
fn figma_clipboard_component_reference_fixture() {
    let path = std::env::var("SHEET_TEST_FIGMA_COMPONENT")
        .expect("path to component-component-instance-blue.clipboard.html");
    let html = std::fs::read_to_string(path).expect("read the pinned component fixture");
    let import = from_clipboard(&html).expect("decode Figma's component clipboard payload");
    let doc = Document::empty("fixture", "Component fixture", 1.0);
    let plan = import
        .plan(
            &doc,
            Placement::Selection {
                page: None,
                origin: [0.0; 2],
            },
            &BTreeMap::new(),
        )
        .unwrap();
    let applied = doc
        .apply(&Transaction::new(
            "Paste component fixture",
            plan.operations,
        ))
        .unwrap();
    assert_eq!(applied.document.components.len(), 1, "{:?}", plan.warnings);
    assert_eq!(applied.document.instances.len(), 1, "{:?}", plan.warnings);
    assert_eq!(applied.document.ordered_roots().len(), 1);
}
