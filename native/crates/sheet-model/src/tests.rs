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
