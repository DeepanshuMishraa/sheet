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

/// Driven by scripts/mcp-load.py against a private loopback server. Keep the
/// frame schedule independent of request completions, including missed deadlines.
#[test]
#[ignore = "run via mcp-load.py --editor-trace"]
fn editor_during_mcp() {
    use std::time::Duration;

    let Ok(trace) = std::env::var("SHEET_BENCH_TRACE") else {
        return;
    };
    let dir = tempfile::tempdir().expect("benchmark directory");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    let addr = sheet_server::spawn("127.0.0.1:0", path, app.presence.clone()).expect("server");
    eprintln!("http://{addr}/mcp");
    let receive = || {
        let mut line = String::new();
        assert!(std::io::stdin().read_line(&mut line).expect("driver") > 0);
        line.trim().to_owned()
    };
    let design = receive();
    let ticks: u32 = receive().parse().expect("tick count");
    app.open(&design);
    let root = app.editor().expect("open editor").doc.roots[0].clone();
    let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }

    let mut log = String::from("tick,delay_us,work_us,revision\n");
    eprintln!("editor ready");
    let epoch = Instant::now();
    let mut previous = 1;
    for i in 0..ticks {
        let due = Duration::from_secs_f64(f64::from(i) / 60.0);
        std::thread::sleep(due.saturating_sub(epoch.elapsed()));
        let start = epoch.elapsed();
        let mut revision = 0;
        rt.update(|app, tx| {
            crate::poll(app, start.as_secs_f64(), tx);
            app.with_editor(|ed, _| {
                revision = ed.revision();
                let angle = i as f32 * 0.05;
                ed.set_camera(
                    [70.0 * angle.cos(), 60.0 * angle.sin()],
                    0.8 + 0.1 * angle.sin(),
                );
                if i % 30 == 0 {
                    ed.select((i % 60 == 0).then(|| root.clone()));
                }
            });
        });
        rt.frame(1.0 / 60.0);
        let elapsed = epoch.elapsed();
        assert!(revision >= previous, "editor moved back a revision");
        previous = revision;
        writeln!(
            log,
            "{i},{},{},{revision}",
            (start - due).as_micros(),
            (elapsed - start).as_micros()
        )
        .expect("log frame");
    }
    let expected = receive().parse::<i64>().expect("final revision");
    rt.update(|app, tx| {
        crate::poll(app, epoch.elapsed().as_secs_f64() + 1.0, tx);
        assert_eq!(app.editor().expect("open").revision(), expected);
    });
    std::fs::write(trace, log).expect("write frame timings");
}
