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
