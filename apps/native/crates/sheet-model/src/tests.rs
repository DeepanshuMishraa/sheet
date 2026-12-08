use super::*;
use crate::ops::NodePatch;

#[test]
fn mobile_screen_designation_round_trips_and_leaves_exports_as_markup() {
    use crate::frames::{DeviceFrame, FrameSpec, IPHONE_18_PRO, frame_node_with_device};

    let Some(preset) = IPHONE_18_PRO.device() else { panic!("default phone preset has a device") };
    let screen = frame_node_with_device(FrameSpec {
        parent: None, order: 1.0, name: "Home", width: IPHONE_18_PRO.width, height: IPHONE_18_PRO.height,
        left: 80.0, top: 80.0,
    }, Some(preset));
    let id = screen.id().to_owned();
    let doc = Document::empty("mobile", "Mobile", 1.0)
        .apply(&Transaction::new("Add mobile screen", vec![Operation::NodeInsert { node: screen }]))
        .expect("insert mobile screen").document;
    let reloaded = Document::parse(&serde_json::to_string(&doc).expect("encode")).expect("reload");
    assert_eq!(reloaded.nodes.get(&id).and_then(DeviceFrame::of), Some(preset));
    let (left, top) = reloaded.free_frame_spot_with_outset(None, preset.outset);
    assert_eq!((left, top), (572.0, 80.0));
    let html = reloaded.to_page();
    assert!(html.contains("width:402px") && html.contains("height:874px"));
    assert!(!html.contains(crate::frames::DEVICE_ATTRIBUTE));
    assert!(!reloaded.to_tailwind_page().contains(crate::frames::DEVICE_ATTRIBUTE));
}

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
fn round_trips_the_ts_shape() {
    let doc = sample();
    let again = match Document::parse(&doc.to_json()) {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(doc, again);
}

#[test]
fn html_export_preserves_the_page_stage_color() {
    let doc = sample();
    let tx = Transaction::new("Paint stage", vec![Operation::PageSetStage {
        page_id: None,
        color: Some("#e2cfac".into()),
    }]);
    let doc = doc.apply(&tx).expect("stage change").document;
    let html = doc.to_page();
    assert!(html.contains("background:#e2cfac}"));
    assert!(html.contains("<span>hi</span>"));
    assert!(!html.contains("data-sheet-node"));
}

#[test]
fn portable_node_html_is_one_subtree_without_ids() {
    let doc = sample();
    assert_eq!(doc.portable_node_html("b"), "<span>hi</span>");
    assert!(doc.node_html("b").contains("data-sheet-node=\"b\""));
}

#[test]
fn rejects_a_missing_parent() {
    let json = r#"{"model":"web","schemaVersion":3,"id":"d","name":"D","nodes":{
      "x":{"kind":"text","id":"x","parentId":"nope","order":1,"text":""}},"roots":[]}"#;
    assert!(matches!(Document::parse(json), Err(ParseError::BrokenTree { .. })));
}

#[test]
fn delete_then_inverse_restores_the_subtree() {
    let doc = sample();
    let tx = Transaction::new("Delete", vec![Operation::NodeDelete { id: "a".into() }]);
    let Ok(res) = doc.apply(&tx) else { panic!("delete applies") };
    assert!(res.document.nodes.is_empty());
    assert!(res.document.roots.is_empty());
    let Ok(back) = res.document.apply(&res.inverse) else { panic!("inverse applies") };
    assert_eq!(back.document.nodes, doc.nodes);
    assert_eq!(back.document.roots, doc.roots);
}

#[test]
fn patch_inverse_restores_removed_styles() {
    let doc = sample();
    let mut styles = BTreeMap::new();
    styles.insert("width".into(), None);
    styles.insert("color".into(), Some("red".into()));
    let tx = Transaction::new("Patch", vec![Operation::NodePatch {
        id: "a".into(),
        patch: NodePatch::Element { tag: None, attributes: BTreeMap::new(), styles },
    }]);
    let Ok(res) = doc.apply(&tx) else { panic!("patch applies") };
    assert_eq!(res.document.element("a").map(|e| e.styles.len()), Some(1));
    let Ok(back) = res.document.apply(&res.inverse) else { panic!("inverse applies") };
    assert_eq!(back.document.element("a"), doc.element("a"));
}

#[test]
fn move_into_own_subtree_is_refused_and_changes_nothing() {
    let doc = sample();
    let tx = Transaction::new("Move", vec![Operation::NodeMove { id: "a".into(), parent_id: Some("b".into()), order: 1.0 }]);
    assert!(matches!(doc.apply(&tx), Err(ApplyError::BadParent { .. })));
}

#[test]
fn operations_use_the_ts_json_tags() {
    let op = Operation::NodeMove { id: "a".into(), parent_id: None, order: 3.0 };
    let json = serde_json::to_string(&op).unwrap_or_default();
    assert_eq!(json, r#"{"type":"node.move","id":"a","parentId":null,"order":3.0}"#);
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
    fn texts(doc: &Document) -> Vec<String> {
        let mut v: Vec<String> = doc.nodes.values().filter_map(|n| if let Node::Text(t) = n { Some(t.text.clone()) } else { None }).collect();
        v.sort();
        v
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
    fn templates_stay_off_the_page() {
        let doc = with_button();
        assert_eq!(doc.roots, vec!["f".to_owned()]);
        assert_eq!(doc.template_owner("tt").as_deref(), Some("c"));
        assert_eq!(doc.template_owner("f"), None);
    }

    #[test]
    fn a_supplied_instance_root_can_be_placed_in_the_creating_transaction() {
        let doc = with_button();
        let op: Operation = serde_json::from_value(serde_json::json!({
            "type": "instance.create", "id": "i", "rootId": "button",
            "componentId": "c", "parentId": "f", "order": 1.0
        })).expect("instance create with a stable root");
        let place = Operation::InstanceSetOverride {
            instance_id: "i".into(),
            id: "button".into(),
            value: Override::CustomProperties { properties: [("left".into(), Some("20px".into()))].into() },
        };
        let made = run(&doc, vec![op.clone(), place]);
        assert_eq!(made.document.instances["i"].root_id, "button");
        assert_eq!(made.document.element("button").expect("root").styles["left"], "20px");
        assert_eq!(run(&made.document, made.inverse.operations).document.nodes, doc.nodes);

        let duplicate = Operation::InstanceCreate { id: Some("other".into()), root_id: Some("button".into()), component_id: "c".into(), parent_id: None, order: 2.0, props: Default::default(), slots: Default::default() };
        assert!(made.document.apply(&Transaction::new("Duplicate root", vec![duplicate])).is_err());
    }

    #[test]
    fn a_whole_instance_can_move_and_undo_without_changing_its_bindings() {
        let result = run(&with_button(), vec![
            Operation::InstanceCreate { id: Some("i".into()), root_id: None, component_id: "c".into(), parent_id: Some("f".into()), order: 1.0, props: Default::default(), slots: Default::default() },
        ]);
        let doc = result.document;
        let instance = &doc.instances["i"];
        let root = &instance.root_id;
        let child = instance.bindings.keys().find(|id| *id != root).expect("bound child");
        let move_to = |id: &str, parent_id: Option<String>| Operation::NodeMove { id: id.into(), parent_id, order: 2.0 };

        let moved = run(&doc, vec![move_to(root, None)]);
        assert_eq!(moved.document.nodes[root].parent_id(), None);
        assert_eq!(moved.document.nodes[child].parent_id(), Some(root.as_str()));
        assert_eq!(moved.document.instances["i"], *instance);
        let undone = run(&moved.document, moved.inverse.operations);
        assert_eq!(undone.document.nodes[root], doc.nodes[root]);
        assert_eq!(undone.document.instances["i"], *instance);

        let invalid = Transaction::new("Move child", vec![move_to(child, None)]);
        assert!(matches!(doc.apply(&invalid), Err(ApplyError::BoundToComponent { .. })));
        let invalid = Transaction::new("Move into instance", vec![move_to("f", Some(root.clone()))]);
        assert!(matches!(doc.apply(&invalid), Err(ApplyError::BoundToComponent { .. })));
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
    fn deleting_an_instance_undoes_exactly() {
        let doc = with_button();
        let doc = run(&doc, vec![Operation::InstanceCreate { id: Some("i".into()), root_id: None, component_id: "c".into(), parent_id: Some("f".into()), order: 1.0, props: Default::default(), slots: Default::default() }]).document;
        let gone = run(&doc, vec![Operation::InstanceDelete { id: "i".into() }]);
        assert!(gone.document.instances.is_empty());
        assert_eq!(texts(&gone.document), vec!["Go"]);
        let back = run(&gone.document, gone.inverse.operations.clone()).document;
        assert_eq!(back.instances, doc.instances);
        assert_eq!(back.nodes.len(), doc.nodes.len());
    }

    #[test]
    fn a_component_with_instances_cannot_be_deleted_and_undo_redefines_it() {
        let doc = with_button();
        let used = run(&doc, vec![Operation::InstanceCreate { id: None, root_id: None, component_id: "c".into(), parent_id: None, order: 9.0, props: Default::default(), slots: Default::default() }]).document;
        assert!(used.apply(&Transaction::new("x", vec![Operation::ComponentDelete { id: "c".into() }])).is_err());
        let gone = run(&doc, vec![Operation::ComponentDelete { id: "c".into() }]);
        assert!(gone.document.components.is_empty() && !gone.document.nodes.contains_key("t"));
        let back = run(&gone.document, gone.inverse.operations.clone()).document;
        assert_eq!(back.components, doc.components);
        assert_eq!(back.roots, vec!["f".to_owned()]);
    }

    #[test]
    fn renaming_a_component_undoes_and_refuses_blank_names() {
        let doc = with_button();
        let before = doc.components["c"].name.clone();
        let renamed = run(&doc, vec![Operation::ComponentRename { id: "c".into(), name: "  Primary button ".into() }]);
        assert_eq!(renamed.document.components["c"].name, "Primary button");
        let back = run(&renamed.document, renamed.inverse.operations.clone()).document;
        assert_eq!(back.components["c"].name, before);
        assert!(doc.apply(&Transaction::new("x", vec![Operation::ComponentRename { id: "c".into(), name: " ".into() }])).is_err());
        assert!(doc.apply(&Transaction::new("x", vec![Operation::ComponentRename { id: "nope".into(), name: "A".into() }])).is_err());
    }

    #[test]
    fn nesting_a_component_in_itself_is_refused() {
        let doc = with_button();
        assert!(doc.apply(&Transaction::new("x", vec![Operation::InstanceCreate { id: None, root_id: None, component_id: "c".into(), parent_id: Some("t".into()), order: 2.0, props: Default::default(), slots: Default::default() }])).is_err());
    }

    #[test]
    fn components_round_trip_the_ts_json() {
        let doc = with_button();
        let doc = run(&doc, vec![Operation::InstanceCreate { id: Some("i".into()), root_id: None, component_id: "c".into(), parent_id: Some("f".into()), order: 1.0, props: Default::default(), slots: Default::default() }]).document;
        let json = doc.to_json();
        assert!(json.contains("\"templateRootIds\":[\"t\"]") && json.contains("\"componentId\":\"c\""));
        let Ok(again) = Document::parse(&json) else { panic!("parses") };
        assert_eq!(again, doc);
        let op: Operation = match serde_json::from_str(r#"{"type":"instance.setOverride","instanceId":"i","id":"x","override":{"kind":"custom-properties","properties":{"--c":"red","--d":null}}}"#) {
            Ok(o) => o,
            Err(e) => panic!("{e}"),
        };
        assert!(matches!(op, Operation::InstanceSetOverride { value: Override::CustomProperties { .. }, .. }));
        let legacy = serde_json::json!({"kind":"attributes","attributes":{"aria-label":"Open"}});
        let attributes: Override = serde_json::from_value(legacy.clone()).expect("legacy attribute override");
        assert_eq!(serde_json::to_value(attributes).expect("serialize legacy override"), legacy);
        let placed = serde_json::json!({"kind":"attributes","attributes":{"aria-label":"Open"},"properties":{"font-size":"34px"}});
        let attributes: Override = serde_json::from_value(placed.clone()).expect("attribute override with styles");
        assert_eq!(serde_json::to_value(attributes).expect("serialize attribute override with styles"), placed);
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
            let root = doc.element("i-root").expect("root");
            assert_eq!(root.attributes.get("data-size").map(String::as_str), Some("lg"));
            assert_eq!(root.attributes.get("data-loud").map(String::as_str), Some("false"));
            assert_eq!(text_of(&doc, &live_of(&doc, "i", "tt")), "Buy");

            let set = run(&doc, vec![Operation::InstanceSetProps { instance_id: "i".into(), props: [("label".to_owned(), None), ("loud".to_owned(), Some(PropValue::Bool(true)))].into() }]);
            assert_eq!(text_of(&set.document, &live_of(&set.document, "i", "tt")), "Go", "an unset text prop follows the template");
            assert_eq!(set.document.element("i-root").and_then(|e| e.attributes.get("data-loud")).map(String::as_str), Some("true"));
            let back = run(&set.document, set.inverse.operations.clone()).document;
            assert_eq!(back.nodes, doc.nodes);
            assert_eq!(back.instances, doc.instances);
        }

        #[test]
        fn bad_prop_values_and_definitions_are_refused() {
            let doc = run(&button_with_props(), vec![create("i", &[])]).document;
            let bad = |p: &str, v: PropValue| doc.apply(&Transaction::new("x", vec![Operation::InstanceSetProps { instance_id: "i".into(), props: [(p.to_owned(), Some(v))].into() }])).is_err();
            assert!(bad("size", PropValue::Text("xl".into())));
            assert!(bad("loud", PropValue::Text("yes".into())));
            assert!(bad("label", PropValue::Bool(true)));
            assert!(bad("nope", PropValue::Text("x".into())));
            let define = |props: Vec<PropDef>| doc.apply(&Transaction::new("x", vec![Operation::ComponentSetProps { id: "c".into(), props }])).is_err();
            assert!(define(vec![def("children", PropKind::Text { target: "tt".into() })]), "reserved name");
            assert!(define(vec![def("label", PropKind::Text { target: "t".into() })]), "a text prop needs a text node");
            assert!(define(vec![def("label", PropKind::Text { target: "f".into() })]), "targets stay in the template");
            assert!(define(vec![def("size", PropKind::Variant { options: vec!["a".into()], default: "b".into() })]), "default among options");
        }

        #[test]
        fn template_edits_reach_instances_without_losing_props() {
            let doc = run(&button_with_props(), vec![create("i", &[("label", PropValue::Text("Buy".into()))]), create("j", &[])]).document;
            let edited = run(&doc, vec![
                Operation::NodePatch { id: "tt".into(), patch: NodePatch::Text { text: "Start".into() } },
                Operation::NodePatch { id: "t".into(), patch: NodePatch::Element { tag: None, attributes: Default::default(), styles: [("color".to_owned(), Some("red".to_owned()))].into() } },
            ])
            .document;
            assert_eq!(text_of(&edited, &live_of(&edited, "i", "tt")), "Buy");
            assert_eq!(text_of(&edited, &live_of(&edited, "j", "tt")), "Start");
            let root = edited.element("i-root").expect("root");
            assert_eq!(root.styles.get("color").map(String::as_str), Some("red"));
            assert_eq!(root.attributes.get("data-size").map(String::as_str), Some("sm"), "a template patch keeps variant attributes");
        }

        #[test]
        fn a_boolean_prop_hides_its_target() {
            let doc = with_button();
            let doc = run(&doc, vec![
                Operation::NodeInsert { node: el("icon", Some("t"), "span") },
                Operation::ComponentSetProps { id: "c".into(), props: vec![def("icon", PropKind::Boolean { default: true, target: Some("icon".into()) })] },
            ])
            .document;
            let doc = run(&doc, vec![create("i", &[("icon", PropValue::Bool(false))])]).document;
            let icon = live_of(&doc, "i", "icon");
            assert_eq!(doc.element(&icon).and_then(|e| e.styles.get("display")).map(String::as_str), Some("none"));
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

        #[test]
        fn an_instance_can_be_created_with_slot_content() {
            let doc = card();
            let op = Operation::InstanceCreate {
                id: Some("i".into()),
                root_id: Some("i-root".into()),
                component_id: "c".into(),
                parent_id: Some("f".into()),
                order: 1.0,
                props: Default::default(),
                slots: [("content".to_owned(), vec![el("p", None, "p"), text("pt", "p", "Hello")])].into(),
            };
            let made = run(&doc, vec![op]);
            let body = live_of(&made.document, "i", "body");
            assert_eq!(made.document.index().children(&body), ["p".to_owned()]);
            assert_eq!(text_of(&made.document, "pt"), "Hello");
            assert!(!made.document.nodes.values().any(|n| matches!(n, Node::Text(t) if t.text == "Body" && t.id != "dflt")));
            assert_eq!(run(&made.document, made.inverse.operations.clone()).document.nodes, doc.nodes);
        }

        #[test]
        fn adding_a_slot_frees_existing_content_and_undo_binds_it_again() {
            let mut doc = card();
            doc = run(&doc, vec![Operation::ComponentSetProps { id: "c".into(), props: Vec::new() }]).document;
            doc = run(&doc, vec![create("i", &[])]).document;
            let body = live_of(&doc, "i", "body");
            assert!(!doc.accepts_children(&body));
            let slotted = run(&doc, vec![Operation::ComponentSetProps { id: "c".into(), props: vec![def("content", PropKind::Slot { target: "body".into() })] }]);
            assert!(slotted.document.accepts_children(&body));
            assert_eq!(slotted.document.instances["i"].bindings.len(), 2, "root and body stay bound");
            let undone = run(&slotted.document, slotted.inverse.operations.clone()).document;
            assert_eq!(undone.instances, doc.instances);
        }

        #[test]
        fn props_round_trip_json() {
            let doc = run(&button_with_props(), vec![create("i", &[("loud", PropValue::Bool(true)), ("label", PropValue::Text("Hi".into()))])]).document;
            let json = doc.to_json();
            assert!(json.contains(r#""kind":"variant""#) && json.contains(r#""loud":true"#));
            assert_eq!(Document::parse(&json).expect("parses"), doc);
        }
    }
}

#[test]
fn layer_moves_nest_reorder_and_refuse_cycles() {
    use crate::pages::DropZone;
    let doc = sample();
    // `a` into its own child `b` would be a cycle; onto itself too.
    assert_eq!(doc.plan_layer_move("a", Some(("b", DropZone::Inside)), &None), None);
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
    fn the_first_variable_makes_a_theme_root_rule_and_undo_removes_it() {
        let doc = sample();
        let ops = doc.variable_ops(&set(&[("ink", Some(" #111113 ")), ("gap", Some("16px"))])).unwrap_or_default();
        let (doc2, inverse) = apply(&doc, ops);
        assert_eq!(doc2.variables(), [("gap".to_owned(), "16px".to_owned()), ("ink".to_owned(), "#111113".to_owned())].into_iter().collect());
        let sheet = doc2.ordered_stylesheets()[0];
        assert_eq!((sheet.name.as_str(), sheet.ordered_rules()[0].selector.as_str()), ("theme", ":root"));
        // A second call reuses that rule instead of making another sheet.
        let (doc3, _) = apply(&doc2, doc2.variable_ops(&set(&[("line", Some("#ddd"))])).unwrap_or_default());
        assert_eq!(doc3.stylesheets.len(), 1);
        assert_eq!(doc3.variables().len(), 3);
        let (back, _) = apply(&doc2, inverse.operations);
        assert!(back.variables().is_empty() && back.stylesheets.is_empty());
    }

    #[test]
    fn modes_override_existing_variables_after_root_and_stay_out_of_the_base() {
        let (doc, _) = apply(&sample(), sample().variable_ops(&set(&[("bg", Some("#fff")), ("text", Some("#111"))])).unwrap_or_default());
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
    fn edits_and_deletes_land_where_the_variable_is_declared() {
        let (doc, _) = apply(&sample(), sample().variable_ops(&set(&[("ink", Some("#111"))])).unwrap_or_default());
        let (doc, _) = apply(&doc, doc.variable_ops(&set(&[("ink", Some("#222"))])).unwrap_or_default());
        assert_eq!(doc.variables().get("ink").map(String::as_str), Some("#222"));
        let (doc, _) = apply(&doc, doc.variable_ops(&set(&[("ink", None)])).unwrap_or_default());
        assert!(doc.variables().is_empty());
        assert_eq!(doc.variable_ops(&set(&[("ink", None)])), Err(VariableError::Missing { name: "ink".into() }));
        assert!(matches!(doc.variable_ops(&set(&[("--ink", Some("#000"))])), Err(VariableError::BadName { .. })));
        assert!(matches!(doc.variable_ops(&set(&[("ink", Some("red; color: blue"))])), Err(VariableError::BadValue { .. })));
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

mod html_import {
    use super::*;
    use crate::components::{PropDef, PropKind};
    use crate::html::{Target, decode, parse_declarations};

    fn import(doc: &Document, html: &str, target: Target<'_>) -> (Document, crate::html::Import) {
        let plan = match doc.import_html(html, target) {
            Ok(p) => p,
            Err(e) => panic!("{e}"),
        };
        match doc.apply(&Transaction::new("Import", plan.operations.clone())) {
            Ok(r) => (r.document, plan),
            Err(e) => panic!("{e}"),
        }
    }
    fn texts(doc: &Document) -> Vec<String> {
        let mut v: Vec<String> = doc.nodes.values().filter_map(|n| if let Node::Text(t) = n { Some(t.text.clone()) } else { None }).collect();
        v.sort();
        v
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
            <img src="a.png" alt="A">
          </div></body></html>"#;
        let (doc, plan) = import(&Document::empty("d", "D", 0.0), html, Target::Append { parent: None });
        assert_eq!(plan.roots.len(), 1);
        let root = doc.element(&plan.roots[0]).expect("root element");
        assert_eq!(root.tag, "div");
        assert_eq!(root.attributes.get("class").map(String::as_str), Some("card"));
        assert!(!root.attributes.contains_key("onclick"));
        assert_eq!(root.styles.get("background").map(String::as_str), Some("url('a;b.png')"));
        assert_eq!(root.styles.get("position").map(String::as_str), Some("absolute"), "a top-level element becomes a placed frame");
        assert_eq!(texts(&doc), vec!["Hi & bye", "One ", "two"]);
        let sheet = doc.stylesheets.values().next().expect("import stylesheet");
        assert_eq!(sheet.rules.len(), 2);
        assert!(sheet.rules.values().any(|r| r.conditions == vec![Condition::Media { query: "(max-width: 600px)".into() }]));
        assert!(plan.warnings.iter().any(|w| w.contains("font-face")) && plan.warnings.iter().any(|w| w.contains("onclick")));
        assert_eq!(doc.ordered_roots(), plan.roots);
    }

    #[test]
    fn svg_keeps_its_case_and_namespace() {
        let (doc, plan) = import(&Document::empty("d", "D", 0.0), r#"<svg viewBox="0 0 24 24" width="24"><linearGradient id="g"/><path d="M0 0L1 1"/></svg>"#, Target::Append { parent: None });
        let svg = doc.element(&plan.roots[0]).expect("svg");
        assert_eq!((svg.namespace, svg.attributes.get("viewBox").map(String::as_str)), (Namespace::Svg, Some("0 0 24 24")));
        assert!(doc.nodes.values().any(|n| matches!(n, Node::Element(e) if e.tag == "linearGradient" && e.namespace == Namespace::Svg)));
    }

    #[test]
    fn replace_keeps_the_place_and_undo_restores() {
        let before = sample();
        let plan = before.import_html("<section><span>new</span></section>", Target::Replace { id: "b" }).expect("plan");
        let done = before.apply(&Transaction::new("Replace", plan.operations.clone())).expect("applies");
        assert!(!done.document.nodes.contains_key("b"));
        assert_eq!(done.document.nodes.get(&plan.roots[0]).and_then(Node::parent_id), Some("a"));
        let undone = done.document.apply(&done.inverse).expect("undo").document;
        assert_eq!(undone.nodes, before.nodes);
        assert!(before.import_html("<i>x</i>", Target::Append { parent: Some("t") }).is_err(), "text nodes hold no children");
    }

    #[test]
    fn component_tags_become_instances_with_props_and_slot_content() {
        let mut doc = Document::empty("d", "D", 0.0);
        let el = |id: &str, parent: Option<&str>, tag: &str| Node::Element(ElementNode { id: id.into(), parent_id: parent.map(Into::into), order: 1.0, namespace: Namespace::Html, tag: tag.into(), attributes: Default::default(), styles: Default::default() });
        let text = |id: &str, parent: &str, t: &str| Node::Text(TextNode { id: id.into(), parent_id: Some(parent.into()), order: 1.0, text: t.into() });
        let define = |id: &str, name: &str, props: Vec<PropDef>, template: Vec<Node>| Operation::ComponentDefine {
            component: Component { id: id.into(), name: name.into(), template_root_ids: vec![template[0].id().to_owned()], stylesheet_id: None, description: None, props },
            template,
            stylesheet: None,
        };
        doc = doc
            .apply(&Transaction::new("defs", vec![
                define("btn", "Button", vec![PropDef { name: "label".into(), kind: PropKind::Text { target: "bt".into() } }, PropDef { name: "size".into(), kind: PropKind::Variant { options: vec!["sm".into(), "lg".into()], default: "sm".into() } }], vec![el("b", None, "button"), text("bt", "b", "Go")]),
                define("card", "Pricing card", vec![PropDef { name: "children".into(), kind: PropKind::Slot { target: "body".into() } }], vec![el("c", None, "section"), el("body", Some("c"), "div")]),
            ]))
            .expect("components")
            .document;
        let html = r#"<PricingCard style="left: 10px; top: 20px; position: absolute"><Button label="Buy" size="lg"></Button><p>Per month</p></PricingCard>"#;
        let (doc, plan) = import(&doc, html, Target::Append { parent: None });
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        assert_eq!(doc.instances.len(), 2);
        let card = doc.instance_rooted_at(&plan.roots[0]).expect("card instance");
        let root = doc.element(&card.root_id).expect("card root");
        assert_eq!(root.styles.get("left").map(String::as_str), Some("10px"));
        let slot = format!("{}-body", card.root_id);
        let kids = doc.index().children(&slot).to_vec();
        assert_eq!(kids.len(), 2, "button and paragraph sit in the slot");
        let button = doc.instance_rooted_at(&kids.iter().find(|k| doc.instance_rooted_at(k).is_some()).cloned().unwrap_or_default()).expect("button").clone();
        assert_eq!(button.props.get("size"), Some(&crate::PropValue::Text("lg".into())));
        assert!(texts(&doc).contains(&"Buy".to_owned()) && texts(&doc).contains(&"Per month".to_owned()));
    }

    #[test]
    fn helpers_decode_and_split_declarations() {
        assert_eq!(decode("a &lt;b&gt; &#169; &#x2192; &bogus; & c"), "a <b> © → &bogus; & c");
        let d = parse_declarations("color: red; background: url(\"a;b\"); --Brand: #fff; : x; y:");
        assert_eq!(d.len(), 3);
        assert_eq!(d.get("--Brand").map(String::as_str), Some("#fff"));
    }

    #[test]
    fn react_export_writes_components_with_props_and_instances_as_tags() {
        use crate::code::Styling;
        use crate::tailwind::classes as tailwind;
        let mut doc = Document::empty("d", "Pricing page", 0.0);
        let el = |id: &str, parent: Option<&str>, tag: &str| Node::Element(ElementNode { id: id.into(), parent_id: parent.map(Into::into), order: 1.0, namespace: Namespace::Html, tag: tag.into(), attributes: Default::default(), styles: [("display".to_owned(), "flex".to_owned())].into() });
        doc = doc
            .apply(&Transaction::new("defs", vec![Operation::ComponentDefine {
                component: Component {
                    id: "btn".into(),
                    name: "Primary button".into(),
                    template_root_ids: vec!["b".into()],
                    stylesheet_id: None,
                    description: None,
                    props: vec![
                        PropDef { name: "label".into(), kind: PropKind::Text { target: "bt".into() } },
                        PropDef { name: "size".into(), kind: PropKind::Variant { options: vec!["sm".into(), "lg".into()], default: "sm".into() } },
                        PropDef { name: "children".into(), kind: PropKind::Slot { target: "icon".into() } },
                    ],
                },
                template: vec![el("b", None, "button"), Node::Text(TextNode { id: "bt".into(), parent_id: Some("b".into()), order: 1.0, text: "Go".into() }), el("icon", Some("b"), "span")],
                stylesheet: None,
            }]))
            .expect("component")
            .document;
        let (doc, plan) = import(&doc, r#"<main style="width: 800px"><PrimaryButton label="Buy {now}" size="lg"><i>*</i></PrimaryButton></main>"#, Target::Append { parent: None });
        let tsx = doc.to_react(Some(&plan.roots[0]), Styling::Inline, crate::code::Lang::Tsx).expect("export");
        assert!(tsx.contains("export function PrimaryButton({ label, size = \"sm\", children, style }: PrimaryButtonProps)"), "{tsx}");
        assert!(tsx.contains("size?: \"sm\" | \"lg\";") && tsx.contains("children?: ReactNode;"), "{tsx}");
        assert!(tsx.contains("data-size={size}") && tsx.contains("{label}") && tsx.contains("label ??= \"Go\";"), "{tsx}");
        assert!(tsx.contains("<PrimaryButton label=\"Buy {now}\" size=\"lg\">"), "{tsx}");
        assert!(tsx.contains("<i style={{ display: \"flex\" }} />") || tsx.contains("<i>"), "slot content is the instance's children: {tsx}");
        assert!(tsx.contains("export default function Main()"), "{tsx}");
        let tw = doc.to_react(Some(&plan.roots[0]), Styling::Tailwind, crate::code::Lang::Tsx).expect("tailwind export");
        assert!(tw.contains("<main className=\"w-[800px]\">"), "the frame's canvas spot is left out: {tw}");
        let classes = tailwind(&[("gap".to_owned(), "8px".to_owned()), ("color".to_owned(), "var(--ink)".to_owned()), ("padding".to_owned(), "4px 8px".to_owned())].into());
        assert_eq!(classes, "py-1 px-2 text-[var(--ink)] gap-2");
    }

    #[test]
    fn tailwind_motion_utilities_set_their_styles_and_animate_brings_its_keyframes() {
        let html = r#"<div class="animate-bounce delay-150 hover:-translate-y-1 hover:rotate-3"></div>"#;
        let (doc, plan) = import(&Document::empty("d", "D", 0.0), html, Target::Append { parent: None });
        let root = doc.element(&plan.roots[0]).expect("div");
        assert_eq!(root.styles.get("animation").map(String::as_str), Some("bounce 1s infinite"));
        assert_eq!(root.styles.get("transition-delay").map(String::as_str), Some("150ms"));
        let rules: Vec<&StyleRule> = doc.stylesheets.values().flat_map(|s| s.rules.values()).collect();
        assert!(rules.iter().any(|r| r.selector.contains("hover:-translate-y-1") && r.declarations.get("--sheet-tw-transform-1").is_some_and(|t| t == "-4px !important")));
        assert!(rules.iter().any(|r| r.declarations.get("--sheet-tw-transform-2").is_some_and(|t| t == "3deg !important")));
        let bounce: Vec<&&StyleRule> = rules.iter().filter(|r| r.conditions == vec![Condition::Keyframes { name: "bounce".into(), definition: None }]).collect();
        assert_eq!(bounce.len(), 2, "0%, 100% and 50%");
        assert!(doc.to_css().contains("@keyframes bounce{"), "{}", doc.to_css());
    }

    #[test]
    fn responsive_transform_rules_stay_in_breakpoint_order_across_imports() {
        let (doc, _) = import(&Document::empty("d", "D", 0.0), r#"<div class="lg:translate-x-8"></div>"#, Target::Append { parent: None });
        let (doc, _) = import(&doc, r#"<div class="lg:translate-x-8 md:translate-x-4"></div>"#, Target::Append { parent: None });
        let sheet = doc.stylesheets.values().find(|s| s.name == crate::tailwind::STYLESHEET).unwrap();
        let rules: Vec<_> = sheet.ordered_rules().into_iter().filter_map(|rule| match rule.conditions.as_slice() {
            [Condition::Media { query }] => Some(query.as_str()),
            _ => None,
        }).collect();
        assert_eq!(rules, ["(min-width: 768px)", "(min-width: 1024px)"]);
    }

    #[test]
    fn tailwind_classes_become_styles_and_variant_rules_and_export_back() {
        use crate::code::{Lang, Styling};
        let html = r#"<style>.card { color: red }</style><section class="card flex flex-col gap-4 p-6 bg-white hover:bg-blue-50 md:p-10 dark:bg-slate-900" style="width: 400px"><h2 class="text-xl font-bold">Studio</h2></section>"#;
        let (doc, plan) = import(&Document::empty("d", "D", 0.0), html, Target::Append { parent: None });
        let root = doc.element(&plan.roots[0]).expect("section");
        assert_eq!(root.styles.get("padding").map(String::as_str), Some("24px"));
        assert_eq!(root.styles.get("width").map(String::as_str), Some("400px"), "inline style still wins");
        assert_eq!(root.attributes.get("class").map(String::as_str), Some("card hover:bg-blue-50 md:p-10 dark:bg-slate-900"));
        assert!(root.attributes.contains_key(crate::tailwind::MARK));
        let sheet = |name: &str| doc.stylesheets.values().find(|s| s.name == name).expect(name);
        assert_eq!(sheet(crate::tailwind::STYLESHEET).rules.len(), 3);
        assert!(sheet(crate::tailwind::BASE_STYLESHEET).order < sheet(crate::html::IMPORT_STYLESHEET).order);
        // A second import does not repeat rules.
        let (again, _) = import(&doc, r#"<a class="hover:bg-blue-50 px-2">x</a>"#, Target::Append { parent: None });
        assert_eq!(again.stylesheets.values().find(|s| s.name == crate::tailwind::STYLESHEET).map(|s| s.rules.len()), Some(3));

        let tw = doc.to_react(Some(&plan.roots[0]), Styling::Tailwind, Lang::Jsx).expect("export");
        assert!(tw.contains("className=\"card hover:bg-blue-50 md:p-10 dark:bg-slate-900 flex flex-col p-6 bg-white gap-4 w-[400px]\""), "{tw}");
        assert!(tw.contains("text-xl font-bold") && !tw.contains("data-tailwind") && !tw.contains("import type") && !tw.contains("class~="), "{tw}");
        let page = doc.to_tailwind_page();
        assert!(page.contains("cdn.tailwindcss.com") && page.contains("class=\"text-xl font-bold\"") && !page.contains("style=\""), "{page}");
        // Exported classes read back to the same styles.
        let (back, plan) = import(&Document::empty("d", "D", 0.0), &format!("<section class=\"{}\"></section>", crate::tailwind::classes(&root.styles)), Target::Append { parent: None });
        let mut want = root.styles.clone();
        let mut got = back.element(&plan.roots[0]).expect("section").styles.clone();
        for s in [&mut want, &mut got] {
            for k in ["position", "left", "top"] {
                s.remove(k);
            }
        }
        assert_eq!(got, want);
    }

    #[test]
    fn text_whitespace_collapses_like_css() {
        let (doc, _) = import(&Document::empty("d", "D", 0.0), "<p>\n    Hello\n    world\n</p>", Target::Append { parent: None });
        assert_eq!(texts(&doc), vec!["Hello world"]);
    }
}

mod tailwind_classes {
    use std::collections::{BTreeMap, HashSet};

    use crate::Condition;
    use crate::tailwind::{classes, read};

    fn styles(class: &str) -> BTreeMap<String, String> {
        read(class, &HashSet::new()).styles
    }

    fn pairs(p: &[(&str, &str)]) -> BTreeMap<String, String> {
        p.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn utilities_read_as_css() {
        assert_eq!(styles("flex flex-col gap-4 p-6"), pairs(&[("display", "flex"), ("flex-direction", "column"), ("gap", "16px"), ("padding", "24px")]));
        assert_eq!(styles("px-2.5 -mt-1 w-1/2 max-w-md h-screen"), pairs(&[("padding-left", "10px"), ("padding-right", "10px"), ("margin-top", "-4px"), ("width", "50%"), ("max-width", "448px"), ("height", "100vh")]));
        assert_eq!(styles("text-sm font-semibold text-gray-900 tracking-tight"), pairs(&[("font-size", "14px"), ("line-height", "20px"), ("font-weight", "600"), ("color", "#111827"), ("letter-spacing", "-0.025em")]));
        assert_eq!(styles("bg-blue-500/50 rounded-xl border border-black/10"), pairs(&[("background", "rgba(59, 130, 246, 0.5)"), ("border-radius", "12px"), ("border-width", "1px"), ("border-color", "rgba(0, 0, 0, 0.1)")]));
        assert_eq!(styles("bg-[var(--accent)] text-(--ink) text-[13px] w-[812px] [mix-blend-mode:multiply]"), pairs(&[("background", "var(--accent)"), ("color", "var(--ink)"), ("font-size", "13px"), ("width", "812px"), ("mix-blend-mode", "multiply")]));
        assert_eq!(styles("grid grid-cols-3 col-span-2 shadow-md"), pairs(&[("display", "grid"), ("grid-template-columns", "repeat(3, minmax(0, 1fr))"), ("grid-column", "span 2 / span 2"), ("box-shadow", "0 4px 6px -1px rgba(0, 0, 0, 0.1), 0 2px 4px -2px rgba(0, 0, 0, 0.1)")]));
        assert_eq!(styles("bg-gradient-to-r from-indigo-500 to-pink-500"), pairs(&[("background", "linear-gradient(to right, #6366f1, #ec4899)")]));
        assert_eq!(styles("grid-cols-[1fr_2fr]"), pairs(&[("grid-template-columns", "1fr 2fr")]));
    }

    #[test]
    fn variants_become_rules_and_unknown_classes_stay() {
        let defined: HashSet<String> = ["card".to_owned()].into_iter().collect();
        let c = read("card hover:bg-blue-600 md:p-8 dark:text-white space-y-2 my-thing", &defined);
        assert_eq!(c.keep, vec!["card", "hover:bg-blue-600", "md:p-8", "dark:text-white", "space-y-2", "my-thing"]);
        assert!(c.styles.is_empty());
        assert_eq!(c.rules[0].0, "[class~=\"hover:bg-blue-600\"]:hover");
        assert_eq!(c.rules[0].1.get("background").map(String::as_str), Some("#2563eb !important"));
        assert_eq!(c.rules[1].2, vec![Condition::Media { query: "(min-width: 768px)".into() }]);
        assert!(c.rules[2].0.starts_with("[data-theme=\"dark\"]"));
        assert_eq!(c.rules[3].0, "[class~=\"space-y-2\"] > * + *");
    }

    #[test]
    fn styles_write_back_as_the_same_utilities() {
        for class in [
            "flex flex-col items-center gap-4 p-6",
            "text-sm font-semibold text-gray-900",
            "w-full max-w-md rounded-xl bg-white shadow-md",
            "px-4 py-2 border border-zinc-200",
            "bg-[var(--accent)] text-[var(--ink)] w-[812px]",
            "absolute -top-2 left-1/2 z-10 opacity-50",
            "truncate leading-tight tracking-wide",
        ] {
            let s = styles(class);
            let back = classes(&s);
            assert_eq!(styles(&back), s, "{class} → {back}");
        }
        assert_eq!(classes(&pairs(&[("padding", "16px 24px")])), "py-4 px-6");
        assert_eq!(classes(&pairs(&[("font-size", "var(--size-lg)")])), "text-[length:var(--size-lg)]");
        assert_eq!(styles("text-[length:var(--size-lg)]"), pairs(&[("font-size", "var(--size-lg)")]));
    }
}

mod jsx_import {
    use super::*;
    use crate::code::{Lang, Styling};
    use crate::components::PropKind;
    use crate::html::Target;

    fn import(doc: &Document, src: &str) -> (Document, crate::html::Import) {
        let plan = match doc.import_jsx(src, Target::Append { parent: None }) {
            Ok(p) => p,
            Err(e) => panic!("{e}"),
        };
        match doc.apply(&Transaction::new("Import", plan.operations.clone())) {
            Ok(r) => (r.document, plan),
            Err(e) => panic!("{e}"),
        }
    }

    const PRICING: &str = r#"
import type { ReactNode } from "react";

type PlanProps = {
  name?: string;
  tier?: "free" | "pro";
  featured?: boolean;
  href?: string;
  children?: ReactNode;
};

export function Plan({ name, tier = "free", featured = false, href, children }: PlanProps) {
  name ??= "Starter";
  return (
    <article data-tier={tier} className="flex flex-col gap-2 rounded-xl p-6 hover:shadow-lg">
      <h3 className="text-lg font-semibold">{name}</h3>
      {featured && (<span className="badge">Popular</span>)}
      <div className="body">{children}</div>
      <a href={href}>Choose {name}</a>
    </article>
  );
}

export function Plans() {
  return (
    <section className="plans" style={{ display: "grid", gap: 24, width: 960 }}>
      <Plan name="Studio" tier="pro" featured>
        <p>Everything, for teams. Don't wait.</p>
      </Plan>
      <Plan />
    </section>
  );
}
"#;

    #[test]
    fn a_tsx_module_becomes_components_with_props_and_a_frame() {
        let (doc, plan) = import(&Document::empty("d", "D", 0.0), PRICING);
        let c = doc.components.values().find(|c| c.name == "Plan").expect("Plan component");
        let kinds: Vec<(&str, &PropKind)> = c.props.iter().map(|p| (p.name.as_str(), &p.kind)).collect();
        assert!(matches!(kinds.iter().find(|(n, _)| *n == "tier"), Some((_, PropKind::Variant { options, default })) if options == &vec!["free".to_owned(), "pro".to_owned()] && default == "free"), "{kinds:?}");
        assert!(matches!(kinds.iter().find(|(n, _)| *n == "name"), Some((_, PropKind::Text { .. }))), "{kinds:?}");
        assert!(matches!(kinds.iter().find(|(n, _)| *n == "featured"), Some((_, PropKind::Boolean { target: Some(_), default: false }))), "{kinds:?}");
        assert!(matches!(kinds.iter().find(|(n, _)| *n == "href"), Some((_, PropKind::Attribute { attribute, .. })) if attribute == "href"), "{kinds:?}");
        assert!(matches!(kinds.iter().find(|(n, _)| *n == "children"), Some((_, PropKind::Slot { .. }))), "{kinds:?}");
        assert_eq!(doc.instances.len(), 2);
        let frame = doc.element(&plan.roots[0]).expect("frame");
        assert_eq!(frame.attributes.get(crate::NAME_ATTRIBUTE).map(String::as_str), Some("Plans"));
        assert_eq!(frame.styles.get("gap").map(String::as_str), Some("24px"));
        assert_eq!(frame.attributes.get("class").map(String::as_str), Some("plans"));
        let texts: Vec<&str> = doc.nodes.values().filter_map(|n| if let Node::Text(t) = n { Some(t.text.as_str()) } else { None }).collect();
        assert!(texts.contains(&"Everything, for teams. Don't wait."), "{texts:?}");
        assert!(texts.contains(&"Starter"), "the template shows the default: {texts:?}");
        let template = doc.element(&c.template_root_ids[0]).expect("template root");
        assert_eq!(template.styles.get("padding").map(String::as_str), Some("24px"), "Tailwind in a template");
    }

    #[test]
    fn exported_react_reads_back_as_the_same_design() {
        let (doc, plan) = import(&Document::empty("d", "D", 0.0), PRICING);
        for (styling, lang) in [(Styling::Inline, Lang::Tsx), (Styling::Tailwind, Lang::Jsx), (Styling::Tailwind, Lang::Tsx)] {
            let first = doc.to_react(Some(&plan.roots[0]), styling, lang).expect("export");
            let (again, plan2) = import(&Document::empty("d", "D", 0.0), &first);
            let second = again.to_react(Some(&plan2.roots[0]), styling, lang).expect("export again");
            assert_eq!(first, second, "{styling:?} {lang:?}");
        }
        // The whole page, with several frames, unwraps the canvas wrapper.
        let (two, _) = import(&doc, "export default function More() { return <div style={{ width: 200 }}>More</div>; }");
        let all = two.to_react(None, Styling::Inline, Lang::Tsx).expect("page");
        assert!(all.contains(crate::code::CANVAS_ATTRIBUTE), "{all}");
        let (back, plan3) = import(&Document::empty("d", "D", 0.0), &all);
        assert_eq!(plan3.roots.len(), 2);
        assert_eq!(back.to_react(None, Styling::Inline, Lang::Tsx).expect("page again"), all);
    }

    #[test]
    fn bare_jsx_and_logic_import_with_warnings() {
        let (doc, plan) = import(&Document::empty("d", "D", 0.0), "<div className=\"p-4\">{items.map(i => <p>{i}</p>)}<b>Hi</b></div>");
        assert_eq!(plan.roots.len(), 1);
        assert!(plan.warnings.iter().any(|w| w.contains("logic")), "{:?}", plan.warnings);
        assert!(doc.nodes.values().any(|n| matches!(n, Node::Text(t) if t.text == "Hi")));
        assert!(crate::jsx::looks_like_jsx("export default function A() {}") && !crate::jsx::looks_like_jsx("<div class=\"a\">x</div>"));
    }
}


#[test]
fn composed_tailwind_motion_keeps_generated_keyframes_and_distinct_authored_blocks() {
    let doc = Document::empty("d", "D", 0.0);
    let html = "<style>@keyframes fade{from{opacity:0}} @keyframes fade{to{opacity:1}}</style><div class='translate-x-4 rotate-45 animate-spin'></div>";
    let import = doc.import_html(html, crate::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&Transaction::new("Motion import", import.operations)).unwrap().document;
    let root = doc.visible_roots(&None).pop().unwrap();
    assert_eq!(doc.element(&root).unwrap().styles["transform"], "translateX(16px) rotate(45deg)");
    let css = doc.css_without_tailwind();
    assert_eq!(css.matches("@keyframes fade{").count(), 2);
    assert!(css.contains("@keyframes spin{"));
}

#[test]
fn prototype_interactions_follow_transactions_and_html_id_remapping() {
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
    assert!(added.document.apply(&Transaction::new("Duplicate", vec![Operation::InteractionAdd {
        id: "b".into(), interaction: item.clone(),
    }])).is_err());
    let mut changed = item.clone();
    changed.trigger = Trigger::Focus;
    let updated = added.document.apply(&Transaction::new("Change trigger", vec![Operation::InteractionUpdate {
        id: "b".into(), interaction: changed.clone(),
    }])).expect("update trigger");
    assert_eq!(updated.document.interactions("b"), [changed]);
    let removed = updated.document.apply(&Transaction::new("Remove interaction", vec![Operation::InteractionRemove {
        id: "b".into(), interaction_id: item.id.clone(),
    }])).expect("remove trigger");
    assert!(removed.document.interactions("b").is_empty());
    assert_eq!(removed.document.apply(&removed.inverse).expect("undo delete").document.interactions("b"), updated.document.interactions("b"));

    let html = added.document.to_page();
    assert!(html.contains("data-sheet-play-id=\"a\"") && html.contains("IntersectionObserver"));
    for lang in [crate::code::Lang::Jsx, crate::code::Lang::Tsx] {
        let react = added.document.to_react(None, crate::code::Styling::Inline, lang).expect("export React");
        assert!(react.contains("mountSheetPrototype") && react.contains("data-sheet-play-id=\"b\""));
        assert!(react.contains("useSheetEffect") && react.contains("toggleClass"));
    }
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
    fn export_presets_round_trip_and_stay_out_of_html() {
        use crate::export_presets::{self, ExportPreset, PresetFormat, Scale};
        let first = ExportPreset::after(None);
        let second = ExportPreset::after(Some(&first));
        assert_eq!(second.label(), "2× PNG");
        assert_eq!(second.file_name("card"), "card@2x.png");
        let value = export_presets::serialize(&[first.clone(), second.clone()]);
        assert_eq!(export_presets::parse(value.as_deref()), Ok(vec![first.clone(), second]));
        assert_eq!(export_presets::serialize(&[]), None);
        assert!(export_presets::parse(Some(r#"[{"scale":9,"format":"png"}]"#)).is_err(), "9× is out of range");
        assert!(export_presets::parse(Some("not json")).is_err());
        assert_eq!(Scale::new(3).map(Scale::next), Scale::new(1));
        assert_eq!(Scale::new(4), None, "capture stops at 3×");
        assert_eq!(PresetFormat::Pdf.next(), PresetFormat::Png);
        assert_eq!(export_presets::duplicate_names(&[first.clone(), first], "a"), vec!["a.png".to_owned()]);

        let doc = Document::empty("d", "D", 0.0);
        let import = doc.import_html(r#"<div id="x">Hi</div>"#, crate::html::Target::Append { parent: None }).unwrap();
        let mut doc = doc.apply(&Transaction::new("Fixture", import.operations)).unwrap().document;
        let id = doc.nodes.keys().find(|id| doc.element(id).is_some()).cloned().unwrap();
        if let Some(Node::Element(e)) = doc.nodes.get_mut(&id) {
            e.attributes.insert(export_presets::ATTRIBUTE.into(), "[]".into());
        }
        assert!(!doc.to_html().contains(export_presets::ATTRIBUTE));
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
fn invalid_export_suffixes_are_rejected_from_stored_presets() {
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
