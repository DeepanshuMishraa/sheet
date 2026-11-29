use super::*;

#[test]
fn both_libraries_unpack() {
    assert_eq!(count(Library::Hugeicons), 6990);
    assert_eq!(count(Library::Lucide), 2100);
}

#[test]
fn search_is_shortest_first_and_ignores_case_and_dashes() {
    let found = search("Arrow-Right", Some(Library::Lucide), 5);
    assert_eq!(found.first().map(|m| m.name.as_str()), Some("ArrowRight"));
    assert!(found.windows(2).all(|w| w[0].name.len() <= w[1].name.len()));
    assert!(search("heart", None, 100).iter().any(|m| m.library == Library::Hugeicons));
    assert!(search("zzzznothing", None, 10).is_empty());
}

#[test]
fn an_icon_becomes_an_svg_with_its_shapes() {
    let opts = Options { parent: Some("frame".into()), order: 2048.0, size: Some(32.0), color: Some("#f00".into()), stroke_width: None, at: Some((10.0, 20.0)) };
    let Some(nodes) = nodes(Library::Lucide, "heart", &opts) else { panic!("lucide has a heart") };
    let Node::Element(svg) = &nodes[0] else { panic!("svg first") };
    assert_eq!((svg.tag.as_str(), svg.namespace), ("svg", Namespace::Svg));
    assert_eq!(svg.parent_id.as_deref(), Some("frame"));
    assert_eq!(svg.attributes.get("data-icon-name").map(String::as_str), Some("Heart"));
    assert_eq!(svg.attributes.get("stroke-width").map(String::as_str), Some("2"));
    assert_eq!(svg.styles.get("width").map(String::as_str), Some("32px"));
    assert_eq!(svg.styles.get("left").map(String::as_str), Some("10px"));
    assert!(nodes.len() > 1);
    assert!(nodes[1..].iter().all(|n| n.parent_id() == Some(svg.id.as_str())));
    assert!(is_icon(Some(&nodes[0])));
    assert_eq!(info(Some(&nodes[0])), Some((Library::Lucide, "Heart".into())));
    assert!(super::nodes(Library::Lucide, "not-an-icon-at-all", &opts).is_none());
}

#[test]
fn style_patches_only_what_is_asked() {
    assert_eq!(style_operation("x", &Style::default()), None);
    let Some(Operation::NodePatch { patch: NodePatch::Element { attributes, styles, .. }, .. }) = style_operation("x", &Style { size: Some(20.0), stroke_width: Some(1.25), color: None }) else {
        panic!("a patch")
    };
    assert_eq!(styles.get("height"), Some(&Some("20px".to_owned())));
    assert!(!styles.contains_key("color"));
    assert_eq!(attributes.get("stroke-width"), Some(&Some("1.25".to_owned())));
}
