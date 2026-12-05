use sheet_model::Document;

use crate::cascade::{Env, StyledTree};
use crate::color::Rgba;
use crate::length::Length;
use crate::style::{Display, FlexDirection};

fn doc() -> Document {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "card":{"kind":"element","id":"card","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{"class":"card big"},"styles":{"padding":"8px 12px"}},
        "title":{"kind":"element","id":"title","parentId":"card","order":1,"namespace":"html","tag":"h2","attributes":{},"styles":{}},
        "t":{"kind":"text","id":"t","parentId":"title","order":1,"text":"Hello"},
        "btn":{"kind":"element","id":"btn","parentId":"card","order":2,"namespace":"html","tag":"button","attributes":{"class":"btn"},"styles":{"color":"red"}}
      },
      "roots":["card"],
      "stylesheets":{"s":{"id":"s","name":"Main","order":1,"ruleOrder":["r1","r2","r3","r4"],"rules":{
        "r1":{"id":"r1","selector":":root","declarations":{"--accent":"#38bdf8","--pad":"4px","font-family":"\"JetBrains Mono\", monospace"},"conditions":[],"order":1},
        "r2":{"id":"r2","selector":".card","declarations":{"display":"flex","flex-direction":"column","background-color":"var(--accent)","width":"calc(100% - 2 * var(--pad))"},"conditions":[],"order":2},
        "r3":{"id":"r3","selector":".card > .btn","declarations":{"color":"blue !important","padding":"var(--missing, 3px)"},"conditions":[],"order":3},
        "r4":{"id":"r4","selector":".big h2","declarations":{"font-size":"2em"},"conditions":[{"kind":"media","query":"(min-width: 2000px)"}],"order":4}
      }}},
      "stylesheetOrder":["s"],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    match Document::parse(json) {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    }
}

fn styled() -> StyledTree {
    let d = doc();
    StyledTree::build(&d, &d.roots, Env { viewport: (1440.0, 900.0) })
}

#[test]
fn cascade_vars_and_inheritance() {
    let t = styled();
    let card = &t.nodes[t.by_id["card"]].style;
    assert_eq!(card.display, Display::Flex);
    assert_eq!(card.flex_direction, FlexDirection::Column);
    assert_eq!(card.background_color.to_hex(), "#38bdf8");
    assert_eq!(card.width, Length::Calc { px: -8.0, pct: 100.0 });
    assert_eq!(card.padding.left, Length::px(12.0));
    assert_eq!(card.font_family, "\"JetBrains Mono\", monospace");

    let title = &t.nodes[t.by_id["title"]].style;
    // The media rule does not apply at 1440 px, so the UA heading size wins.
    assert_eq!(title.font_size, 24.0);
    assert_eq!(title.font_weight, 700.0);

    let btn = &t.nodes[t.by_id["btn"]].style;
    // `!important` in a sheet beats a normal inline declaration.
    assert_eq!(btn.color, Rgba::rgb8(0, 0, 255));
    assert_eq!(btn.padding.top, Length::px(3.0));
}

#[test]
fn each_node_records_the_variables_its_winning_declarations_use() {
    let t = styled();
    let names = |id: &str| t.nodes[t.by_id[id]].uses.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(names("card"), vec!["accent", "pad"]);
    // `padding` from `.card > .btn` names `--missing` (its fallback applies).
    assert_eq!(names("btn"), vec!["missing"]);
    assert!(names("title").is_empty() && names("t").is_empty());
}

#[test]
fn real_designs_style_without_panicking() {
    let path = std::env::var("SHEET_TEST_DB_DUMP").ok();
    let Some(path) = path else { return };
    let Ok(json) = std::fs::read_to_string(&path) else { return };
    let Ok(d) = Document::parse(&json) else { panic!("dump parses") };
    let t = StyledTree::build(&d, &d.roots, Env { viewport: (1440.0, 900.0) });
    assert!(t.nodes.len() > 1);
}

#[test]
fn a_data_theme_subtree_reads_its_mode_values() {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "light":{"kind":"element","id":"light","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"background-color":"var(--bg)"}},
        "dark":{"kind":"element","id":"dark","parentId":null,"order":2,"namespace":"html","tag":"div","attributes":{"data-theme":"dark"},"styles":{}},
        "card":{"kind":"element","id":"card","parentId":"dark","order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"background-color":"var(--bg)"}}
      },
      "roots":["light","dark"],
      "stylesheets":{"s":{"id":"s","name":"theme","order":1,"ruleOrder":["r1","r2"],"rules":{
        "r1":{"id":"r1","selector":":root","declarations":{"--bg":"#ffffff"},"conditions":[],"order":1},
        "r2":{"id":"r2","selector":"[data-theme=\"dark\"]","declarations":{"--bg":"#000000"},"conditions":[],"order":2}
      }}},
      "stylesheetOrder":["s"],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    let d = match Document::parse(json) {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let t = StyledTree::build(&d, &d.roots, Env { viewport: (1440.0, 900.0) });
    assert_eq!(t.nodes[t.by_id["light"]].style.background_color.to_hex(), "#ffffff");
    assert_eq!(t.nodes[t.by_id["card"]].style.background_color.to_hex(), "#000000");
}

#[test]
fn filter_reads_blur_brightness_and_drop_shadows_together() {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "a":{"kind":"element","id":"a","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"filter":"blur(4px) brightness(120%) drop-shadow(0 2px 4px #000)"}},
        "b":{"kind":"element","id":"b","parentId":null,"order":2,"namespace":"html","tag":"div","attributes":{},"styles":{"filter":"brightness(0.5)"}}
      },
      "roots":["a","b"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    let d = match Document::parse(json) {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let t = StyledTree::build(&d, &d.roots, Env { viewport: (1440.0, 900.0) });
    let a = &t.nodes[t.by_id["a"]].style;
    assert_eq!((a.filter_blur, a.brightness, a.drop_shadows.len()), (4.0, 1.2, 1));
    assert_eq!(t.nodes[t.by_id["b"]].style.brightness, 0.5);
}

#[test]
fn tailwind_variants_breakpoints_dark_mode_and_preflight_cascade() {
    let html = r#"<div class="p-2 md:p-10 hover:p-1 space-y-3 bg-white dark:bg-black"><h2 class="font-bold">A</h2><p>B</p></div><div data-theme="dark"><p class="bg-white dark:bg-black">C</p></div>"#;
    let empty = Document::empty("d", "D", 0.0);
    let plan = match empty.import_html(html, sheet_model::html::Target::Append { parent: None }) {
        Ok(p) => p,
        Err(e) => panic!("{e}"),
    };
    let d = match empty.apply(&sheet_model::Transaction::new("Import", plan.operations)) {
        Ok(r) => r.document,
        Err(e) => panic!("{e:?}"),
    };
    let el = |tag: &str, nth: usize| d.nodes.values().filter_map(|n| n.as_element()).filter(|e| e.tag == tag).nth(nth).map(|e| e.id.clone()).unwrap_or_default();
    let style = |t: &StyledTree, id: &str| t.nodes[t.by_id[id]].style.clone();
    let wide = StyledTree::build(&d, &d.roots, Env { viewport: (1440.0, 900.0) });
    let narrow = StyledTree::build(&d, &d.roots, Env { viewport: (400.0, 900.0) });
    let card = plan.roots[0].clone();
    assert_eq!(style(&wide, &card).padding.top, Length::px(40.0), "md:p-10 beats the inline p-2 at 1440px");
    assert_eq!(style(&narrow, &card).padding.top, Length::px(8.0));
    assert_eq!(style(&wide, &card).background_color.to_hex(), "#ffffff");
    let (h2, ps) = (el("h2", 0), [el("p", 0), el("p", 1)]);
    assert_eq!(style(&wide, &h2).margin.top, Length::px(0.0), "preflight resets heading margins");
    assert_eq!(style(&wide, &h2).font_weight, 700.0);
    let tops: Vec<Length> = ps.iter().map(|p| style(&wide, p).margin.top).collect();
    assert!(tops.contains(&Length::px(12.0)), "space-y-3 spaces the second child: {tops:?}");
    let dark_p = ps.iter().find(|p| d.nodes.get(p.as_str()).and_then(|n| n.parent_id()).is_some_and(|parent| parent != card)).cloned().unwrap_or_default();
    assert_eq!(style(&wide, &dark_p).background_color.to_hex(), "#000000", "dark: follows data-theme");
}

#[test]
fn container_rules_apply_from_the_nearest_container_once_it_is_measured() {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "wide":{"kind":"element","id":"wide","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{"class":"wrap"},"styles":{}},
        "a":{"kind":"element","id":"a","parentId":"wide","order":1,"namespace":"html","tag":"p","attributes":{"class":"item"},"styles":{}},
        "narrow":{"kind":"element","id":"narrow","parentId":null,"order":2,"namespace":"html","tag":"div","attributes":{"class":"wrap"},"styles":{}},
        "b":{"kind":"element","id":"b","parentId":"narrow","order":1,"namespace":"html","tag":"p","attributes":{"class":"item"},"styles":{}},
        "loose":{"kind":"element","id":"loose","parentId":null,"order":3,"namespace":"html","tag":"p","attributes":{"class":"item"},"styles":{}}
      },
      "roots":["wide","narrow","loose"],
      "stylesheets":{"s":{"id":"s","name":"Main","order":1,"ruleOrder":["r1","r2","r3"],"rules":{
        "r1":{"id":"r1","selector":".wrap","declarations":{"container":"card / inline-size"},"conditions":[],"order":1},
        "r2":{"id":"r2","selector":".item","declarations":{"color":"red"},"conditions":[{"kind":"container","query":"(min-width: 400px)"}],"order":2},
        "r3":{"id":"r3","selector":".item","declarations":{"font-size":"30px"},"conditions":[{"kind":"container","query":"nav (min-width: 1px)"}],"order":3}
      }}},
      "stylesheetOrder":["s"],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    let d = match Document::parse(json) {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let env = Env { viewport: (1440.0, 900.0) };
    let first = StyledTree::build(&d, &d.roots, env);
    assert!(first.container_queries);
    let red = |t: &StyledTree, id: &str| t.nodes[t.by_id[id]].style.color == Rgba::rgb8(255, 0, 0);
    assert!(!red(&first, "a"), "unmeasured containers apply no @container rule");
    let sizes = first.container_sizes(|id| match id {
        "wide" => Some((600.0, 100.0)),
        "narrow" => Some((300.0, 100.0)),
        _ => None,
    });
    assert_eq!(sizes.len(), 2, "only the containers are measured");
    let second = StyledTree::build_in(&d, &d.roots, env, &sizes);
    assert!(red(&second, "a"), "a 600px container passes (min-width: 400px)");
    assert!(!red(&second, "b"), "a 300px container does not");
    assert!(!red(&second, "loose"), "outside any container, nothing applies");
    assert_ne!(second.nodes[second.by_id["a"]].style.font_size, 30.0, "a query for `nav` skips containers named `card`");
}

#[test]
fn hover_rules_stay_off_the_still_canvas_but_give_the_hover_look_when_asked() {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "card":{"kind":"element","id":"card","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{"class":"card"},"styles":{"opacity":"0.8"}},
        "label":{"kind":"element","id":"label","parentId":"card","order":1,"namespace":"html","tag":"p","attributes":{"class":"label"},"styles":{}}
      },
      "roots":["card"],
      "stylesheets":{"s":{"id":"s","name":"Main","order":1,"ruleOrder":["r1","r2","r3"],"rules":{
        "r1":{"id":"r1","selector":".card:hover","declarations":{"transform":"scale(1.05)"},"conditions":[],"order":1},
        "r2":{"id":"r2","selector":".card:hover .label","declarations":{"color":"red"},"conditions":[],"order":2},
        "r3":{"id":"r3","selector":"from","declarations":{"opacity":"0"},"conditions":[{"kind":"keyframes","name":"fade"}],"order":3}
      }}},
      "stylesheetOrder":["s"],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    let d = match Document::parse(json) {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let env = Env { viewport: (1440.0, 900.0) };
    let still = StyledTree::build(&d, &d.roots, env);
    assert_eq!(still.nodes[still.by_id["card"]].style.opacity, 0.8, "a keyframe block styles no element");
    let (rest, hover) = StyledTree::hover_declarations(&d, &None, env, "card", &Default::default());
    assert_eq!(rest.get("transform"), None, "the canvas is still");
    assert_eq!(hover.get("transform").map(String::as_str), Some("scale(1.05)"));
    assert_eq!(hover.get("opacity").map(String::as_str), Some("0.8"));
    let (_, label_hover) = StyledTree::hover_declarations(&d, &None, env, "label", &Default::default());
    assert_eq!(label_hover.get("color").map(String::as_str), Some("red"), "hovering a child hovers its ancestors too");
}


#[test]
fn scope_hover_and_root_order_match_between_css_list_and_canvas() {
    let base = Document::empty("d", "D", 0.0);
    let html = "<style>:root > div:first-child{opacity:.4} body:hover > div:first-child{opacity:.9}</style><div>First</div><div>Second</div>";
    let import = base.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let mut doc = base.apply(&sheet_model::Transaction::new("Fixture", import.operations)).unwrap().document;
    let roots = doc.ordered_roots();
    doc.roots.reverse();
    let env = Env { viewport: (1440.0, 900.0) };
    let (rest, hover) = StyledTree::hover_declarations(&doc, &None, env, &roots[0], &Default::default());
    assert_eq!(rest["opacity"], ".4");
    assert_eq!(hover["opacity"], ".9");
    let matched = crate::rules::rules_for(&doc, env.viewport, &roots[0]);
    assert!(matched.iter().any(|r| r.state == crate::rules::State::Rest));
    assert!(matched.iter().any(|r| r.state == crate::rules::State::Hover));
    assert!(crate::rules::rules_for(&doc, env.viewport, &roots[1]).is_empty());
}

#[test]
fn composed_tailwind_transforms_respect_cascade_and_reset_inherited_slots() {
    let doc = Document::empty("d", "D", 0.0);
    let html = r#"<div class="translate-x-4 lg:translate-x-8 md:translate-x-6">
      <div id="child" class="rotate-3 hover:scale-105"></div>
      <div id="inline" class="rotate-3 hover:scale-105" style="transform:translateY(9px)"></div>
    </div>"#;
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&sheet_model::Transaction::new("Fixture", import.operations)).unwrap().document;
    let tree = StyledTree::build(&doc, &doc.roots, Env { viewport: (1200.0, 900.0) });
    let transforms = |name: &str| {
        let node = tree.nodes.iter().find(|node| node.attributes.get("id").is_some_and(|id| id == name)).unwrap();
        &node.style.transforms
    };
    use crate::paint::Transform;
    assert!(matches!(transforms("child")[0], Transform::Translate(x, _) if x.fixed() == Some(0.0)));
    assert!(matches!(transforms("inline").as_slice(), [Transform::Translate(_, y)] if y.fixed() == Some(9.0)));
    let root = &tree.nodes[tree.by_id[&import.roots[0]]].style.transforms;
    assert!(matches!(root[0], Transform::Translate(x, _) if x.fixed() == Some(32.0)));
}

#[test]
fn explicit_tailwind_transform_priority_applies_with_and_without_variants() {
    let doc = Document::empty("d", "D", 0.0);
    let html = r#"<div class="!translate-x-4" style="transform:translateY(9px)"></div>
      <div class="translate-x-4! translate-x-8 hover:scale-105" style="transform:translateY(9px)"></div>"#;
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&sheet_model::Transaction::new("Fixture", import.operations)).unwrap().document;
    let tree = StyledTree::build(&doc, &doc.roots, Env { viewport: (1200.0, 900.0) });
    for id in &import.roots {
        let transforms = &tree.nodes[tree.by_id[id]].style.transforms;
        assert!(matches!(transforms[0], crate::paint::Transform::Translate(x, _) if x.fixed() == Some(16.0)));
    }
}
