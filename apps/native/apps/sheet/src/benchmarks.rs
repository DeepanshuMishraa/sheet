//! Repeatable editor workload, including the Rune frame following each action.

use std::fmt::Write;
use std::time::Instant;

use sheet_db::{Applied, Db};
use sheet_model::{Node, Operation, Transaction, html::Target, ops::NodePatch};

use crate::{App, editor::LeftTab};

fn fixture(db: &Db, frames: usize) -> (String, String, String) {
    let design = db.create("Catalog").expect("create design");
    let doc = db.get(&design.id).expect("read design").document;
    let mut html = String::from(
        "<style>main{display:grid;grid-template-columns:repeat(3,1fr);gap:8px}
         article{background:#efefef;padding:8px}h2{font-size:16px}</style>",
    );
    for frame in 0..frames {
        html.push_str("<main style='width:960px;height:800px;overflow:hidden'>");
        for card in 0..24 {
            write!(
                html,
                "<article><h2>Item {frame}-{card}</h2><p>In stock · {card} units</p></article>"
            )
            .expect("card");
        }
        html.push_str("</main>");
    }
    let plan = doc
        .import_html(&html, Target::Append { parent: None })
        .expect("import");
    let root = plan.roots[0].clone();
    let tx = Transaction::new("Catalog", plan.operations);
    let Applied::Applied { document, .. } = db.apply(&design.id, 0, &tx, "fixture").expect("seed")
    else {
        panic!("fixture was not saved");
    };
    let text = document
        .nodes
        .values()
        .find_map(|n| match n {
            Node::Text(t) if t.text == "Item 0-0" => Some(t.id.clone()),
            _ => None,
        })
        .expect("text target");
    assert_eq!(document.node_count(), frames * 121);
    (design.id, root, text)
}

#[test]
#[ignore = "release benchmark, see LATENCY.md"]
fn editor_latency() {
    let setting = |key, fallback| {
        std::env::var(key).map_or(fallback, |v| v.parse::<usize>().expect("positive integer"))
    };
    let frames = setting("SHEET_BENCH_FRAMES", 24);
    let samples = setting("SHEET_BENCH_SAMPLES", 100);
    assert!((1..=40).contains(&frames) && (1..=1000).contains(&samples));
    let dir = tempfile::tempdir().expect("benchmark database");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    let agent = Db::open(&path).expect("agent connection");
    let (id, root, text) = fixture(&agent, frames);
    let (other, ..) = fixture(&agent, 1);
    app.open(&other);
    app.open(&id);
    let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
    rt.frame(1.0 / 60.0);
    let mut revision = 1;
    let mut log = String::new();
    for i in 0..samples + 8 {
        let mut step = |name: &str, action: &dyn Fn(&mut App)| {
            let start = Instant::now();
            rt.update(|app, _| action(app));
            let action_us = start.elapsed().as_micros();
            rt.frame(1.0 / 60.0);
            let frame_us = start.elapsed().as_micros();
            if i >= 8 {
                writeln!(log, "{name},{action_us},{frame_us}").expect("sample");
            }
        };
        step("select", &|a| {
            a.with_editor(|e, _| e.select(Some(root.clone())))
        });
        step("resize", &|a| {
            a.with_editor(|e, _| {
                e.begin_resize([1, 1]);
                let delta = if i % 2 == 0 { 10.0 } else { -10.0 };
                e.preview_resize([delta, delta], false);
            })
        });
        step("save", &|a| {
            a.with_editor(|e, db| {
                e.end_resize(db, false);
                assert_eq!(e.revision(), revision + 1);
            })
        });
        revision += 1;
        let tx = Transaction::new(
            "Agent edit",
            vec![Operation::NodePatch {
                id: text.clone(),
                patch: NodePatch::Text {
                    text: format!("Changed {i}"),
                },
            }],
        );
        assert!(matches!(
            agent.apply(&id, revision, &tx, "agent"),
            Ok(Applied::Applied { .. })
        ));
        revision += 1;
        step("reload", &|a| {
            a.with_editor(|e, db| {
                assert!(e.reload(db));
                assert_eq!(e.revision(), revision);
            })
        });
        step("assets", &|a| {
            a.with_editor(|e, db| {
                e.refresh_assets(db);
                e.set_left(LeftTab::Assets);
            })
        });
        step("layers", &|a| {
            a.with_editor(|e, _| {
                e.set_left(LeftTab::Layers);
                e.select(None);
            })
        });
        step("leave", &|a| a.open(&other));
        step("return", &|a| a.open(&id));
    }
    println!("action,action_us,through_frame_us\n{log}");
}
