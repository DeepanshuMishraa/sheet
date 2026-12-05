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

mod custom_svg {
    use crate::svg::{SvgError, custom_nodes, looks_like_svg, parse, preview};
    use crate::Options;
    use sheet_model::{Document, Node, Operation, Transaction};

    const HEART: &str = r##"<?xml version="1.0"?>
<!-- from a designer -->
<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="currentColor" onload="alert(1)">
  <title>Heart</title>
  <g style="stroke-width: 2; fill: none">
    <path d="M12 21 3 12a5 5 0 0 1 9-6 5 5 0 0 1 9 6z" stroke-linecap="round"/>
    <circle cx="12" cy="9" r="1" fill="url(#g)"/>
  </g>
  <defs><linearGradient id="g"><stop offset="0" stop-color="#f0f"/></linearGradient></defs>
</svg>"##;

    #[test]
    fn markup_becomes_an_icon_tree() {
        assert!(looks_like_svg(HEART) && looks_like_svg("<svg viewBox='0 0 1 1'/>"));
        assert!(!looks_like_svg("svg is great") && !looks_like_svg("<svgx>"));
        let root = match parse(HEART) {
            Ok(r) => r,
            Err(e) => panic!("{e}"),
        };
        assert!(!root.attributes.contains_key("onload") && !root.attributes.contains_key("xmlns"));
        assert_eq!(root.children.iter().map(|c| c.tag.as_str()).collect::<Vec<_>>(), vec!["g", "defs"], "title is dropped");
        assert_eq!(root.children[0].styles.get("stroke-width").map(String::as_str), Some("2"));

        let nodes = custom_nodes(&root, " Heart ", &Options { size: Some(48.0), ..Default::default() });
        let Some(Node::Element(svg)) = nodes.first().cloned() else { panic!("svg first") };
        assert_eq!((svg.attributes.get("data-icon-library").map(String::as_str), svg.attributes.get("data-icon-name").map(String::as_str)), (Some("svg"), Some("Heart")));
        assert_eq!((svg.styles.get("width").map(String::as_str), svg.styles.get("height").map(String::as_str)), (Some("48px"), Some("48px")));
        assert!(!svg.attributes.contains_key("width"), "size moves to styles");
        assert_eq!(nodes.len(), 7, "svg, g, path, circle, defs, linearGradient, stop");

        // It inserts into a document and previews with inherited paint.
        let mut doc = Document::empty("d", "D", 0.0);
        doc = match doc.apply(&Transaction::new("Insert", nodes.into_iter().map(|node| Operation::NodeInsert { node }).collect())) {
            Ok(r) => r.document,
            Err(e) => panic!("{e}"),
        };
        let (shapes, vb) = preview(&doc, &svg.id);
        assert_eq!(vb, (24.0, 24.0));
        assert_eq!(shapes.len(), 2);
        assert_eq!(shapes[0].1.get("stroke-width").map(String::as_str), Some("2"));
    }

    #[test]
    fn unsafe_or_broken_markup_is_refused() {
        assert_eq!(parse("  "), Err(SvgError::Empty));
        assert_eq!(parse("<div></div>"), Err(SvgError::NotSvg));
        assert_eq!(parse("<svg><script>alert(1)</script></svg>"), Err(SvgError::Unsupported { tag: "script".into() }));
        assert_eq!(parse("<svg><foreignObject/></svg>"), Err(SvgError::Unsupported { tag: "foreignObject".into() }));
        assert!(matches!(parse("<svg><path d='M0 0'></svg>"), Err(SvgError::Malformed { .. })));
        assert!(matches!(parse("<svg></svg><svg></svg>"), Err(SvgError::Malformed { .. })));
        let linked = match parse("<svg><path d='M0 0' fill='url(https://x.test/a.svg#p)' href='https://x.test'/></svg>") {
            Ok(r) => r,
            Err(e) => panic!("{e}"),
        };
        assert!(linked.children[0].attributes.get("fill").is_none() && linked.children[0].attributes.get("href").is_none());
    }
}
