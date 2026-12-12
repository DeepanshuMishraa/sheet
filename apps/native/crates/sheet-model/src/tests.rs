use super::*;
use crate::ops::NodePatch;

fn sample() -> Document {
    let json = r#"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "a":{"kind":"element","id":"a","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"10px"}},
        "b":{"kind":"element","id":"b","parentId":"a","order":2,"namespace":"html","tag":"span","attributes":{},"styles":{}},
        "t":{"kind":"text","id":"t","parentId":"b","order":1,"text":"hi"}
      },
      "roots":["a"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},
      "metadata":{"createdAt":1,"updatedAt":2}
    }"#;
    match Document::parse(json) {
        Ok(d) => d,
        Err(e) => panic!("sample parses: {e}"),
    }
}

#[test]
fn rejects_a_missing_parent() {
    let json = r#"{"model":"web","schemaVersion":3,"id":"d","name":"D","nodes":{
      "x":{"kind":"text","id":"x","parentId":"nope","order":1,"text":""}},"roots":[]}"#;
    assert!(matches!(Document::parse(json), Err(ParseError::BrokenTree { .. })));
}

#[test]
fn undo_restores_the_original_subtree_after_a_patch_and_delete() {
    let doc = sample();
    let tx = Transaction::new("Patch and delete", vec![
        Operation::NodePatch {
            id: "a".into(),
            patch: NodePatch::Element {
                tag: None,
                attributes: BTreeMap::new(),
                styles: [("width".into(), None), ("color".into(), Some("red".into()))].into(),
            },
        },
        Operation::NodeDelete { id: "a".into() },
    ]);
    let Ok(res) = doc.apply(&tx) else { panic!("delete applies") };
    assert!(res.document.nodes.is_empty());
    assert!(res.document.roots.is_empty());
    let Ok(back) = res.document.apply(&res.inverse) else { panic!("inverse applies") };
    assert_eq!(back.document.nodes, doc.nodes);
    assert_eq!(back.document.roots, doc.roots);
}

fn texts(doc: &Document) -> Vec<String> {
    let mut v: Vec<String> = doc.nodes.values().filter_map(|n| if let Node::Text(t) = n { Some(t.text.clone()) } else { None }).collect();
    v.sort();
    v
}

mod components {
    use super::*;
    use crate::{Component, Override};

    fn el(id: &str, parent: Option<&str>, tag: &str) -> Node {
        Node::Element(ElementNode { id: id.into(), parent_id: parent.map(Into::into), order: 1.0, namespace: Namespace::Html, tag: tag.into(), attributes: Default::default(), styles: Default::default() })
    }
    fn text(id: &str, parent: &str, t: &str) -> Node {
        Node::Text(TextNode { id: id.into(), parent_id: Some(parent.into()), order: 1.0, text: t.into() })
    }
    fn run(doc: &Document, ops: Vec<Operation>) -> crate::TransactionResult {
        match doc.apply(&Transaction::new("t", ops)) {
            Ok(r) => r,
            Err(e) => panic!("{e}"),
        }
    }

    /// A design with a page frame `f`, and a `Button` component (div > "Go").
    fn with_button() -> Document {
        let doc = Document::empty("d", "D", 0.0);
        let doc = run(&doc, vec![Operation::NodeInsert { node: el("f", None, "div") }]).document;
        run(&doc, vec![Operation::ComponentDefine {
            component: Component { id: "c".into(), name: "Button".into(), template_root_ids: vec!["t".into()], stylesheet_id: None, description: None, props: Vec::new() },
            template: vec![el("t", None, "button"), text("tt", "t", "Go")],
            stylesheet: None,
        }])
        .document
    }

    #[test]
    fn instances_follow_their_template_and_keep_overrides() {
        let doc = with_button();
        let r = run(&doc, vec![
            Operation::InstanceCreate { id: Some("i1".into()), root_id: None, component_id: "c".into(), parent_id: Some("f".into()), order: 1.0, props: Default::default(), slots: Default::default() },
            Operation::InstanceCreate { id: Some("i2".into()), root_id: None, component_id: "c".into(), parent_id: Some("f".into()), order: 2.0, props: Default::default(), slots: Default::default() },
        ]);
        let doc = r.document;
        assert_eq!(texts(&doc), vec!["Go", "Go", "Go"]);
        let live_text = doc.instances["i1"].bindings.iter().find(|(_, t)| t.as_str() == "tt").map(|(l, _)| l.clone()).unwrap_or_default();

        // A bound node refuses a direct patch; an override diverges it.
        assert!(matches!(doc.apply(&Transaction::new("x", vec![Operation::NodePatch { id: live_text.clone(), patch: NodePatch::Text { text: "No".into() } }])), Err(ApplyError::BoundToComponent { .. })));
        let doc = run(&doc, vec![Operation::InstanceSetOverride { instance_id: "i1".into(), id: live_text.clone(), value: Override::Text { text: "Buy".into() } }]).document;

        // Editing the template reaches the other instance, not the overridden text.
        let edited = run(&doc, vec![Operation::NodePatch { id: "tt".into(), patch: NodePatch::Text { text: "Start".into() } }]);
        assert_eq!(texts(&edited.document), vec!["Buy", "Start", "Start"]);
        // Undo puts every copy back.
        let undone = run(&edited.document, edited.inverse.operations.clone()).document;
        assert_eq!(texts(&undone), vec!["Buy", "Go", "Go"]);

        // A template insert appears in each instance.
        let added = run(&doc, vec![Operation::NodeInsert { node: text("t2", "t", "!") }]).document;
        assert_eq!(texts(&added).iter().filter(|t| t.as_str() == "!").count(), 3);
    }

    #[test]
    fn a_component_with_instances_cannot_be_deleted_and_undo_redefines_it() {
        let doc = with_button();
        let instance = |parent_id| Operation::InstanceCreate {
            id: None, root_id: None, component_id: "c".into(), parent_id, order: 9.0, props: Default::default(), slots: Default::default(),
        };
        assert!(doc.apply(&Transaction::new("Self-reference", vec![instance(Some("t".into()))])).is_err());
        let used = run(&doc, vec![instance(None)]).document;
        assert!(used.apply(&Transaction::new("x", vec![Operation::ComponentDelete { id: "c".into() }])).is_err());
        let gone = run(&doc, vec![Operation::ComponentDelete { id: "c".into() }]);
        assert!(gone.document.components.is_empty() && !gone.document.nodes.contains_key("t"));
        let back = run(&gone.document, gone.inverse.operations.clone()).document;
        assert_eq!(back.components, doc.components);
        assert_eq!(back.roots, vec!["f".to_owned()]);
    }

    mod props {
        use super::*;
        use crate::components::{PropDef, PropKind, PropValue};

        fn def(name: &str, kind: PropKind) -> PropDef {
            PropDef { name: name.into(), kind }
        }
        fn create(id: &str, props: &[(&str, PropValue)]) -> Operation {
            Operation::InstanceCreate {
                id: Some(id.into()),
                root_id: Some(format!("{id}-root")),
                component_id: "c".into(),
                parent_id: Some("f".into()),
                order: 1.0,
                props: props.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect(),
                slots: Default::default(),
            }
        }
        fn live_of(doc: &Document, inst: &str, template: &str) -> NodeId {
            doc.instances[inst].bindings.iter().find(|(_, t)| t.as_str() == template).map(|(l, _)| l.clone()).unwrap_or_default()
        }
        fn text_of(doc: &Document, id: &str) -> String {
            match doc.nodes.get(id) {
                Some(Node::Text(t)) => t.text.clone(),
                other => panic!("{id} is not text: {other:?}"),
            }
        }

        /// Button (button > "Go") with label, size and loud props.
        fn button_with_props() -> Document {
            let doc = with_button();
            run(&doc, vec![Operation::ComponentSetProps {
                id: "c".into(),
                props: vec![
                    def("label", PropKind::Text { target: "tt".into() }),
                    def("size", PropKind::Variant { options: vec!["sm".into(), "lg".into()], default: "sm".into() }),
                    def("loud", PropKind::Boolean { default: false, target: None }),
                ],
            }])
            .document
        }

        #[test]
        fn props_drive_text_and_variant_attributes_and_undo() {
            let doc = button_with_props();
            let made = run(&doc, vec![create("i", &[("label", PropValue::Text("Buy".into())), ("size", PropValue::Text("lg".into()))])]);
            let doc = made.document;
            assert_eq!(Document::parse(&doc.to_json()).expect("reload props"), doc);
            let root = doc.element("i-root").expect("root");
            assert_eq!(root.attributes.get("data-size").map(String::as_str), Some("lg"));
            assert_eq!(root.attributes.get("data-loud").map(String::as_str), Some("false"));
            assert_eq!(text_of(&doc, &live_of(&doc, "i", "tt")), "Buy");

            let invalid = Operation::InstanceSetProps {
                instance_id: "i".into(),
                props: [("size".into(), Some(PropValue::Text("xl".into())))].into(),
            };
            assert!(doc.apply(&Transaction::new("Unknown variant", vec![invalid])).is_err());
            let set = run(&doc, vec![Operation::InstanceSetProps { instance_id: "i".into(), props: [("label".to_owned(), None), ("loud".to_owned(), Some(PropValue::Bool(true)))].into() }]);
            assert_eq!(text_of(&set.document, &live_of(&set.document, "i", "tt")), "Go", "an unset text prop follows the template");
            assert_eq!(set.document.element("i-root").and_then(|e| e.attributes.get("data-loud")).map(String::as_str), Some("true"));
            let back = run(&set.document, set.inverse.operations.clone()).document;
            assert_eq!(back.nodes, doc.nodes);
            assert_eq!(back.instances, doc.instances);
        }

        /// Card (section > body > "Body") with a `content` slot on body.
        fn card() -> Document {
            let doc = Document::empty("d", "D", 0.0);
            let doc = run(&doc, vec![Operation::NodeInsert { node: el("f", None, "div") }]).document;
            run(&doc, vec![Operation::ComponentDefine {
                component: Component {
                    id: "c".into(),
                    name: "Card".into(),
                    template_root_ids: vec!["t".into()],
                    stylesheet_id: None,
                    description: None,
                    props: vec![def("content", PropKind::Slot { target: "body".into() })],
                },
                template: vec![el("t", None, "section"), el("body", Some("t"), "div"), text("dflt", "body", "Body")],
                stylesheet: None,
            }])
            .document
        }

        #[test]
        fn slot_content_belongs_to_the_instance() {
            let doc = run(&card(), vec![create("i", &[])]).document;
            let body = live_of(&doc, "i", "body");
            let kids: Vec<NodeId> = doc.index().children(&body).to_vec();
            assert_eq!(kids.len(), 1);
            assert!(!doc.bound_index().contains_key(&kids[0]), "default content is copied, not bound");
            assert!(doc.accepts_children(&body) && !doc.accepts_children("i-root"));

            // Free layers: insert, patch and delete inside the slot; undo is exact.
            let added = run(&doc, vec![
                Operation::NodeInsert { node: text("mine", &body, "Mine") },
                Operation::NodePatch { id: kids[0].clone(), patch: NodePatch::Text { text: "Edited".into() } },
            ]);
            assert_eq!(text_of(&added.document, "mine"), "Mine");
            assert_eq!(run(&added.document, added.inverse.operations.clone()).document.nodes, doc.nodes);

            // Editing the template's default content does not reach existing instances.
            let template_edit = run(&doc, vec![Operation::NodeInsert { node: text("d2", "body", "More") }]).document;
            assert_eq!(template_edit.index().children(&body).len(), 1);

            // Deleting the instance and undoing brings the slot content back.
            let gone = run(&added.document, vec![Operation::InstanceDelete { id: "i".into() }]);
            let back = run(&gone.document, gone.inverse.operations.clone()).document;
            assert_eq!(back.nodes, added.document.nodes);
        }
    }
}

#[test]
fn layer_moves_nest_reorder_and_refuse_cycles() {
    use crate::pages::DropZone;
    let doc = sample();
    // `a` into its own child `b` would be a cycle; onto itself too.
    assert_eq!(doc.plan_layer_move("a", Some(("b", DropZone::Inside)), &None), None);
    let cycle = Operation::NodeMove { id: "a".into(), parent_id: Some("b".into()), order: 1.0 };
    assert!(matches!(doc.apply(&Transaction::new("Cycle", vec![cycle])), Err(ApplyError::BadParent { .. })));
    assert_eq!(doc.plan_layer_move("a", Some(("a", DropZone::After)), &None), None);
    // `b` before `a` lands at the top level, ordered ahead of it.
    let (parent, order) = doc.plan_layer_move("b", Some(("a", DropZone::Before)), &None).expect("before");
    assert_eq!(parent, None);
    assert!(order < 1.0);
    // `b` dropped on empty space goes to the end of the page.
    let (parent, order) = doc.plan_layer_move("b", None, &None).expect("top level");
    assert_eq!(parent, None);
    assert!(order > 1.0);
    // Text cannot hold children.
    assert_eq!(doc.plan_layer_move("a", Some(("t", DropZone::Inside)), &None), None);
    let tx = Transaction::new("Move layer", vec![Operation::NodeMove { id: "b".into(), parent_id: parent, order }]);
    let moved = doc.apply(&tx).expect("move applies").document;
    assert_eq!(moved.ordered_roots(), vec!["a".to_owned(), "b".to_owned()]);
}

mod variables {
    use super::*;
    use crate::variables::{VariableError, rename_references};
    use std::collections::BTreeMap;

    fn apply(doc: &Document, ops: Vec<Operation>) -> (Document, crate::Transaction) {
        match doc.apply(&Transaction::new("vars", ops)) {
            Ok(r) => (r.document, r.inverse),
            Err(e) => panic!("{e}"),
        }
    }
    fn set(pairs: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), v.map(str::to_owned))).collect()
    }

    #[test]
    fn modes_override_existing_variables_after_root_and_stay_out_of_the_base() {
        let base = sample();
        assert!(matches!(base.variable_ops(&set(&[("ink", Some("red; color: blue"))])), Err(VariableError::BadValue { .. })));
        let (doc, undo) = apply(&base, base.variable_ops(&set(&[("bg", Some("#fff")), ("text", Some("#111"))])).expect("define variables"));
        assert!(apply(&doc, undo.operations).0.stylesheets.is_empty());
        assert_eq!(doc.mode_variable_ops("dark", &set(&[("nope", Some("#000"))])), Err(VariableError::Missing { name: "nope".into() }));
        let (dark, inverse) = apply(&doc, doc.mode_variable_ops("dark", &set(&[("bg", Some("#000"))])).unwrap_or_default());
        assert_eq!(dark.modes(), vec!["dark".to_owned()]);
        assert_eq!(dark.mode_variables("dark").get("bg").map(String::as_str), Some("#000"));
        assert_eq!(dark.variables().get("bg").map(String::as_str), Some("#fff"), "the mode does not leak into the base");
        let sheet = dark.ordered_stylesheets()[0];
        let selectors: Vec<&str> = sheet.ordered_rules().iter().map(|r| r.selector.as_str()).collect();
        assert_eq!(selectors, vec![":root", "[data-theme=\"dark\"]"]);

        // Base edits stay on :root; a second mode value patches the same rule.
        let (dark, _) = apply(&dark, dark.variable_ops(&set(&[("bg", Some("#fafafa"))])).unwrap_or_default());
        let (dark, _) = apply(&dark, dark.mode_variable_ops("dark", &set(&[("text", Some("#eee"))])).unwrap_or_default());
        assert_eq!((dark.variables()["bg"].as_str(), dark.mode_variables("dark").len()), ("#fafafa", 2));
        let (dark, _) = apply(&dark, dark.mode_variable_ops("dark", &set(&[("text", None)])).unwrap_or_default());
        assert_eq!(dark.mode_variables("dark").len(), 1);

        let (gone, _) = apply(&dark, dark.delete_mode_ops("dark").unwrap_or_default());
        assert!(gone.modes().is_empty() && gone.variables().len() == 2);
        assert_eq!(gone.delete_mode_ops("dark"), Err(VariableError::MissingMode { mode: "dark".into() }));
        let (back, _) = apply(&dark, inverse.operations);
        assert!(back.modes().is_empty());
    }

    #[test]
    fn renaming_moves_the_declaration_and_every_reference() {
        let doc = sample();
        let (doc, _) = apply(&doc, doc.variable_ops(&set(&[("ink", Some("#111")), ("ink-2", Some("#222")), ("text", Some("var(--ink)"))])).unwrap_or_default());
        let mut styles = BTreeMap::new();
        styles.insert("color".to_owned(), Some("var(--ink, black)".to_owned()));
        styles.insert("border-color".to_owned(), Some("var(--ink-2)".to_owned()));
        let (doc, _) = apply(&doc, vec![Operation::NodePatch { id: "a".into(), patch: NodePatch::Element { tag: None, attributes: BTreeMap::new(), styles } }]);
        let (renamed, inverse) = apply(&doc, doc.rename_variable_ops("ink", "fg").unwrap_or_default());
        let vars = renamed.variables();
        assert_eq!((vars.get("fg").map(String::as_str), vars.get("ink")), (Some("#111"), None));
        assert_eq!(vars.get("text").map(String::as_str), Some("var(--fg)"));
        let a = renamed.element("a").map(|e| e.styles.clone()).unwrap_or_default();
        assert_eq!(a.get("color").map(String::as_str), Some("var(--fg, black)"));
        assert_eq!(a.get("border-color").map(String::as_str), Some("var(--ink-2)"), "another variable is untouched");
        let (back, _) = apply(&renamed, inverse.operations);
        assert_eq!(back.variables(), doc.variables());
        assert_eq!(doc.rename_variable_ops("ink", "ink-2"), Err(VariableError::Exists { name: "ink-2".into() }));
        assert_eq!(rename_references("calc(var(--ink) + var(--inkwell))", "ink", "fg").as_deref(), Some("calc(var(--fg) + var(--inkwell))"));
    }
}

#[test]
fn markup_and_style_blocks_become_nodes_and_rules() {
    let html = r#"<!doctype html><html><head><title>x</title><style>
        /* cards */ .card { padding: 4px; color: var(--ink) }
        @media (max-width: 600px) { .card { padding: 2px } }
        @font-face { font-family: X; src: url(x.woff) }
      </style></head><body>
      <div class="card" style="display:flex; gap: 8px; background: url('a;b.png')" onclick="x()">
        <h1>Hi &amp; bye</h1>
        <p>
          One <b>two</b>
        </p>
        <img src="a.png" alt="A"><svg viewBox="0 0 24 24"><linearGradient id="g"/></svg>
      </div></body></html>"#;
    let empty = Document::empty("d", "D", 0.0);
    let plan = empty.import_html(html, crate::html::Target::Append { parent: None }).expect("import");
    let doc = empty.apply(&Transaction::new("Import", plan.operations)).expect("apply").document;
    assert_eq!(plan.roots.len(), 1);
    let root = doc.element(&plan.roots[0]).expect("root element");
    assert_eq!(root.tag, "div");
    assert_eq!(root.attributes.get("class").map(String::as_str), Some("card"));
    assert!(!root.attributes.contains_key("onclick"));
    assert_eq!(root.styles.get("background").map(String::as_str), Some("url('a;b.png')"));
    assert_eq!(root.styles.get("position").map(String::as_str), Some("absolute"), "a top-level element becomes a placed frame");
    assert_eq!(texts(&doc), vec!["Hi & bye", "One ", "two"]);
    assert!(doc.nodes.values().any(|n| matches!(n, Node::Element(e) if e.tag == "linearGradient" && e.namespace == Namespace::Svg)));
    let sheet = doc.stylesheets.values().next().expect("import stylesheet");
    assert_eq!(sheet.rules.len(), 2);
    assert!(sheet.rules.values().any(|r| r.conditions == vec![Condition::Media { query: "(max-width: 600px)".into() }]));
    assert!(plan.warnings.iter().any(|w| w.contains("font-face")) && plan.warnings.iter().any(|w| w.contains("onclick")));
    assert_eq!(doc.ordered_roots(), plan.roots);
}

#[test]
fn prototype_links_follow_remapped_ids_after_html_export_and_import() {
    use crate::interactions::{Action, Interaction, Trigger};

    let doc = sample();
    let item = Interaction {
        id: "highlight".into(),
        trigger: Trigger::Click,
        action: Action::ToggleClass { target: "a".into(), class: "highlighted".into() },
    };
    let added = doc.apply(&Transaction::new("Wire prototype", vec![Operation::InteractionAdd {
        id: "b".into(), interaction: item.clone(),
    }])).expect("valid interaction");
    assert_eq!(added.document.interactions("b"), [item.clone()]);
    assert_eq!(added.document.apply(&added.inverse).expect("undo").document.interactions("b"), []);
    let html = added.document.to_page();
    let empty = Document::empty("imported", "Imported", 0.0);
    let imported = empty.import_html(&html, crate::html::Target::Append { parent: None }).expect("import exported prototype");
    let imported = empty.apply(&Transaction::new("Import prototype", imported.operations)).expect("apply imported prototype").document;
    let root = imported.ordered_roots().remove(0);
    let index = imported.index();
    let child = &index.children(&root)[0];
    assert_eq!(imported.interactions(child), [Interaction {
        action: Action::ToggleClass { target: root, class: "highlighted".into() }, ..item
    }]);
}

#[test]
fn prototype_actions_reject_handlers_and_nonweb_urls() {
    use crate::interactions::{Action, Interaction, Trigger};

    for action in [
        Action::SetAttribute { target: "b".into(), name: "onfocus".into(), value: Some("alert(1)".into()) },
        Action::OpenUrl { url: "javascript:alert(1)".into() },
        Action::Navigate { frame: "b".into(), transition: Default::default() },
    ] {
        let doc = sample();
        let interaction = Interaction { id: "unsafe".into(), trigger: Trigger::Click, action };
        assert!(doc.apply(&Transaction::new("Invalid prototype", vec![Operation::InteractionAdd {
            id: "a".into(), interaction,
        }])).is_err());
        assert!(doc.interactions("a").is_empty());
    }
}

#[test]
fn deleting_page_one_promotes_the_next_page_and_deleting_a_page_removes_its_layers() {
    use crate::frames::{FrameSpec, PageSpec, frame_node, page_node};

    let page = |name: &str, order: f64| page_node(PageSpec { name, order, width: 1440.0, height: 900.0, background: None, open: true });
    let frame = |parent: Option<NodeId>, name: &str| frame_node(FrameSpec { parent, order: 1024.0, name, width: 100.0, height: 100.0, left: 0.0, top: 0.0 });
    let (cover, art) = (page("Cover", 2048.0), page("Art", 3072.0));
    let (cover_id, art_id) = (cover.id().to_owned(), art.id().to_owned());
    let blank = frame(None, "Blank");
    let hero = frame(Some(cover_id.clone()), "Hero");
    let (blank_id, hero_id) = (blank.id().to_owned(), hero.id().to_owned());
    let doc = Document::empty("p", "P", 1.0)
        .apply(&Transaction::new("Pages", [cover, art, blank, hero].into_iter().map(|node| Operation::NodeInsert { node }).collect()))
        .expect("insert pages").document;

    let ops = doc.plan_page_delete(&None).expect("page 1 can go while other pages exist");
    let doc = doc.apply(&Transaction::new("Delete page", ops)).expect("delete page 1").document;
    let names: Vec<_> = doc.pages().into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["Cover", "Art"]);
    assert!(!doc.nodes.contains_key(&blank_id) && !doc.nodes.contains_key(&cover_id));
    assert_eq!(doc.visible_roots(&None), vec![hero_id]);

    let ops = doc.plan_page_delete(&Some(art_id.clone())).expect("a page node can go");
    let doc = doc.apply(&Transaction::new("Delete page", ops)).expect("delete art").document;
    assert!(!doc.nodes.contains_key(&art_id));
    assert_eq!(doc.plan_page_delete(&None), None, "the last page stays");
}

#[test]
fn bounded_page_promotion_keeps_its_box_and_undo_restores_the_page() {
    use crate::frames::{PageSpec, page_node};
    let page = page_node(PageSpec { name: "Art", order: 1024.0, width: 800.0, height: 600.0, background: Some("#123456"), open: false });
    let id = page.id().to_owned();
    let doc = Document::empty("p", "P", 1.0)
        .apply(&Transaction::new("Page", vec![
            Operation::NodeInsert { node: page },
            Operation::PageSetStage { page_id: Some(id.clone()), color: Some("#777".into()) },
        ])).expect("page").document;
    let ops = doc.plan_page_delete(&None).expect("promotion");
    let out = doc.apply(&Transaction::new("Delete page", ops)).expect("promote");
    assert_eq!(out.document.visible_roots(&None), [id.clone()]);
    assert_eq!(out.document.element(&id).expect("retained box").styles, doc.element(&id).expect("page").styles);
    assert_eq!(out.document.stage_color(&None), Some("#777"));
    let undone = out.document.apply(&out.inverse).expect("undo").document;
    assert!(undone.is_page_node(&id));
    assert_eq!(undone.stage_color(&Some(id)), Some("#777"));
}

#[test]
fn stored_export_presets_reject_bad_scales_and_unsafe_filenames() {
    assert!(crate::export_presets::parse(Some("not json")).is_err());
    assert!(crate::export_presets::parse(Some(r#"[{"scale":9,"format":"png"}]"#)).is_err());
    for suffix in ["sub/folder", "sub\\folder", ":stream", "\0", "x?y"] {
        let raw = serde_json::json!([{ "scale": 1, "format": "png", "suffix": suffix }]).to_string();
        assert!(crate::export_presets::parse(Some(&raw)).is_err());
    }
    assert!(crate::export_presets::parse(Some(r#"[{"scale":1,"format":"png","suffix":"@2x"}]"#)).is_ok());
}

#[test]
fn comment_markup_caps_freehand_points_and_rejects_invalid_geometry() {
    use crate::annotations::Markup;
    assert!(Markup::Freehand { points: vec![[1.0, 1.0]; 512] }.valid());
    assert!(!Markup::Freehand { points: vec![[1.0, 1.0]; 513] }.valid());
    assert!(!Markup::Box { rect: [0.0, 0.0, 0.0, 1.0] }.valid());
    assert!(!Markup::Arrow { from: [f32::NAN, 1.0], to: [2.0, 3.0] }.valid());
}
