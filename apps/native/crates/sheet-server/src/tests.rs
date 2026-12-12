use std::io::{Read, Write};
use std::net::TcpStream;

use serde_json::{Value, json};

#[test]
fn concurrent_screenshots_share_one_draw_until_any_input_changes() {
    use crate::screenshots::{Screenshots, View};
    use sheet_render::{Captured, ImageFormat};
    use std::sync::{Arc, Barrier, atomic::{AtomicUsize, Ordering}};

    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let id = db.create("Shared").expect("design").id;
    let (_, doc) = db.current_design(&id).expect("snapshot");
    let cache = Screenshots::default();
    let barrier = Barrier::new(8);
    let count = AtomicUsize::new(0);
    let draw = |_: &View| {
        count.fetch_add(1, Ordering::Relaxed);
        Ok(Captured { width: 1, height: 1, format: ImageFormat::Png, bytes: vec![1] })
    };
    let get = |db: &sheet_db::Db, doc: &Arc<sheet_model::Document>, args| {
        cache.get_or_draw(db, doc, View::from_args(&args), draw).unwrap_or_else(|e| panic!("{}", e.0))
    };
    let connections = (0..8).map(|_| sheet_db::Db::open_worker(&path).expect("worker")).collect::<Vec<_>>();
    std::thread::scope(|scope| {
        let threads: Vec<_> = connections.into_iter().map(|worker| {
            let (get, barrier, doc) = (&get, &barrier, &doc);
            scope.spawn(move || {
                barrier.wait();
                get(&worker, doc, json!({}))
            })
        }).collect();
        let frames: Vec<_> = threads.into_iter().map(|t| t.join().expect("shot")).collect();
        assert!(frames.iter().all(|f| Arc::ptr_eq(&frames[0], f)));
    });
    assert_eq!(count.load(Ordering::Relaxed), 1);
    get(&db, &doc, json!({"pixelRatio": 1, "width": 1440}));
    assert_eq!(count.load(Ordering::Relaxed), 1);
    get(&db, &doc, json!({"pixelRatio": 2}));
    get(&db, &doc, json!({"width": 720}));
    get(&db, &doc, json!({"rootId": "card"}));
    assert_eq!(count.load(Ordering::Relaxed), 4);
    db.create_asset(Some(&id), "red.png", "image/png", b"test").expect("asset");
    get(&db, &doc, json!({}));
    get(&db, &Arc::new((*doc).clone()), json!({}));
    assert_eq!(count.load(Ordering::Relaxed), 6);
    for _ in 0..2 {
        let error = cache.get_or_draw(&db, &doc, View::from_args(&json!({"rootId": "failure"})), |_| {
            Err(crate::tools::ToolError("retry".into()))
        });
        assert!(error.is_err());
    }
    get(&db, &doc, json!({"rootId": "failure"}));
    assert_eq!(count.load(Ordering::Relaxed), 7);
    let large = |_: &View| { Ok(Captured { width: 600, height: 600, format: ImageFormat::Png, bytes: vec![0; 1_048_577] }) };
    let _ = cache.get_or_draw(&db, &doc, View::from_args(&json!({"rootId": "big"})), large);
    get(&db, &doc, json!({"rootId": "big"}));
    assert_eq!(count.load(Ordering::Relaxed), 8);
    for _ in 0..2 {
        let missing = View::from_args(&json!({"rootId": "missing image"}));
        let shot = cache.get_or_draw(&db, &doc, missing, |view| {
            assert!(sheet_render::Images::default().get("asset:missing").is_none());
            draw(view)
        });
        assert!(shot.is_ok(), "draw a placeholder");
    }
    assert_eq!(count.load(Ordering::Relaxed), 10, "a placeholder must be retried");

    // Four later completions must not evict a draw that's still running.
    let slow = json!({"width": 800});
    let first = cache.get_or_draw(&db, &doc, View::from_args(&slow), |view| {
        for width in 801..=804 {
            get(&db, &doc, json!({"width": width}));
        }
        draw(view)
    }).unwrap_or_else(|e| panic!("{}", e.0));
    assert!(Arc::ptr_eq(&first, &get(&db, &doc, slow)));
    assert_eq!(count.load(Ordering::Relaxed), 15);
    // Retention for completed results is still limited to four views.
    get(&db, &doc, json!({"width": 801}));
    assert_eq!(count.load(Ordering::Relaxed), 16);
}

#[test]
fn bottom_anchored_frame_keeps_the_flow_height_on_an_incremental_edit() {
    use crate::canvas_layout::{Boxes, PageCache};
    use sheet_model::{Operation, Transaction, html::Target, ops::NodePatch};

    let db = sheet_db::Db::in_memory().expect("db");
    let id = db.create("Mixed flow").expect("design").id;
    let blank = db.get(&id).expect("design").document;
    let html = "<main style='position:static;height:1200px'></main>\
                <div style='position:absolute;left:0;bottom:0;width:100px;height:calc(10% + 10px)'>Before</div>";
    let plan = blank.import_html(html, Target::Append { parent: None }).expect("import");
    let frame = &plan.roots[1];
    db.apply(&id, 0, &Transaction::new("Import", plan.operations), "agent").expect("import");
    let (_, before) = db.current_design(&id).expect("before");
    let text = before.index().children(frame)[0].clone();
    let cache = PageCache::default();
    let original = Boxes::new(&before, &db, &cache).page(&None).clone();
    // The second layout pass must resolve 10% against 1,200 px, not the default 900 px.
    assert_eq!(original.rect(frame).expect("anchored frame")[3], 130.0);
    let agent = crate::Agent { session: "s".into(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let ctx = crate::tools::Ctx { db: &db, screenshots: &Default::default(), agent: &agent, presence: &Default::default(), pages: &cache };
    let patch = Operation::NodePatch { id: text, patch: NodePatch::Text { text: "After".into() } };
    ctx.apply_ops(&id, None, 1, "Text", vec![patch]).unwrap_or_else(|e| panic!("{}", e.0));
    let (_, after) = db.current_design(&id).expect("after");
    let warm = Boxes::new(&after, &db, &cache).page(&None).clone();
    let cold = Boxes::new(&after, &db, &PageCache::default()).page(&None).clone();
    for node in after.nodes.keys() {
        assert_eq!(warm.rect(node), cold.rect(node), "geometry of {node}");
    }

    let images = sheet_render::Images::default();
    let (styled, layout) = sheet_render::lay_out(&before, &None, &images);
    assert!(sheet_render::relayout_root(&after, &None, &images, &styled, &layout, frame).is_none());
}

#[test]
fn incremental_geometry_matches_a_cold_read_and_falls_back_when_frames_interact() {
    use crate::canvas_layout::{Boxes, PageCache};
    use sheet_model::{Node, Operation, Transaction, html::Target, ops::NodePatch};

    for (css, independent) in [
        ("", true),
        ("<style>main:first-child { width:90px }</style>", false),
        ("<style>main { container-type:inline-size } @container (min-width:20px) { p { height:30px } }</style>", false),
    ] {
        let db = sheet_db::Db::in_memory().expect("db");
        let id = db.create("Multiple frames").expect("design").id;
        let blank = db.get(&id).expect("read design").document;
        let body = "<main style='width:140px'><p>Short</p><div style='height:40px'>Details</div></main>".repeat(3);
        let plan = blank.import_html(&format!("{css}{body}"), Target::Append { parent: None }).expect("import");
        let middle = plan.roots[1].clone();
        db.apply(&id, 0, &Transaction::new("Import", plan.operations), "agent").expect("write");
        let (_, doc) = db.current_design(&id).expect("read");
        let index = doc.index();
        let children = index.children(&middle);
        let paragraph = &children[0];
        let text = &index.children(paragraph)[0];
        assert!(matches!(doc.nodes.get(text), Some(Node::Text(_))));
        let pages = PageCache::default();
        let agent = crate::Agent { session: "s".into(), kind: crate::AgentKind::Other, name: "Agent".into() };
        let ctx = crate::tools::Ctx { db: &db, screenshots: &Default::default(), agent: &agent, presence: &Default::default(), pages: &pages };
        let initial = Boxes::new(&doc, &db, &pages).page(&None).clone();
        let patch = |id: &str, key: &str, value: &str| Operation::NodePatch {
            id: id.to_owned(),
            patch: NodePatch::Element { tag: None, attributes: Default::default(), styles: [(key.to_owned(), Some(value.to_owned()))].into() },
        };
        let mut revision = 1;
        for (ops, eligible) in [
            (vec![Operation::NodePatch { id: text.clone(), patch: NodePatch::Text { text: "Long enough to wrap ".repeat(10) } }], independent),
            (vec![patch(paragraph, "display", "none")], independent),
            (vec![patch(&middle, "width", "180px"), patch(&plan.roots[2], "top", "88px")], false),
            (vec![patch(&middle, "position", "static")], false),
        ] {
            ctx.apply_ops(&id, None, revision, "Patch", ops).unwrap_or_else(|e| panic!("{}", e.0));
            revision += 1;
            let (_, updated) = db.current_design(&id).expect("updated");
            let live = Boxes::new(&updated, &db, &pages).page(&None).clone();
            let fresh = Boxes::new(&updated, &db, &PageCache::default()).page(&None).clone();
            assert_eq!(live.patched, eligible, "revision {revision} with {css}");
            assert_eq!(live.sizes, fresh.sizes);
            for node in updated.nodes.keys() {
                assert_eq!(live.rect(node), fresh.rect(node), "{node} at revision {revision}");
            }
            if revision == 3 {
                assert!(live.rect(paragraph).is_none(), "a hidden box disappeared");
                assert!(initial.rect(paragraph).is_some(), "an earlier reader still sees its own revision");
            }
        }
    }
}

#[test]
fn concurrent_geometry_reads_share_work_until_the_revision_or_assets_change() {
    use crate::canvas_layout::Boxes;
    use sheet_db::Db;
    use sheet_model::{Operation, Transaction, html::Target};
    use std::sync::{Arc, Barrier};

    let dir = tempfile::tempdir().expect("benchmark directory");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("open");
    let id = db.create("Layout").expect("design").id;
    let blank = db.get(&id).expect("design").document;
    let plan = blank.import_html("<div style='width:120px;height:80px'></div>", Target::Append { parent: None }).expect("import");
    let root = plan.roots[0].clone();
    db.apply(&id, 0, &Transaction::new("Frame", plan.operations), "agent").expect("write");
    let (_, doc) = db.current_design(&id).expect("current");
    let pages = crate::canvas_layout::PageCache::default();
    let start = Barrier::new(4);
    let connections = (0..4).map(|_| Db::open_worker(&path).expect("worker")).collect::<Vec<_>>();
    let views = std::thread::scope(|scope| {
        let readers: Vec<_> = connections.into_iter().map(|worker| {
            let (start, id, pages) = (&start, &id, &pages);
            scope.spawn(move || {
                start.wait();
                let (_, snapshot) = worker.current_design(id).expect("current");
                Boxes::new(&snapshot, &worker, pages).page(&None).clone()
            })
        }).collect();
        readers.into_iter().map(|reader| reader.join().expect("reader")).collect::<Vec<_>>()
    });
    let first = &views[0];
    assert!(views.iter().all(|v| Arc::ptr_eq(v, first)));
    assert_eq!(first.rect(&root).expect("frame")[2], 120.0);
    db.create_asset(Some(&id), "a.png", "image/png", b"image").expect("asset");
    let after_asset = Boxes::new(&doc, &db, &pages).page(&None).clone();
    assert!(!Arc::ptr_eq(&after_asset, first));
    let resize = Transaction::new("Page", vec![Operation::PageResize { width: 800.0, height: 600.0 }]);
    db.apply(&id, 1, &resize, "agent").expect("edit");
    let (_, updated) = db.current_design(&id).expect("read");
    assert!(!Arc::ptr_eq(&after_asset, Boxes::new(&updated, &db, &pages).page(&None)));
}

#[test]
fn badges_ignore_claims_but_notice_tool_changes_expiry_and_disconnects() {
    use crate::presence::*;
    let presence = Presence::default();
    let mut badges = vec![];
    let agent = Agent { name: "Codex".into(), kind: AgentKind::Codex, session: "1".into() };
    presence.touch("d", &agent, "writeHtml", &["one".into()], 0, true);
    assert!(presence.refresh_badges("d", 0, &mut badges));
    presence.touch("d", &agent, "writeHtml", &["two".into()], 100, true);
    assert!(!presence.refresh_badges("d", 100, &mut badges));
    assert_eq!(presence.in_design("d", 100)[0].node_ids, ["two"]);
    presence.touch("d", &agent, "setText", &[], 200, true);
    assert!(presence.refresh_badges("d", 200, &mut badges));
    assert!(presence.refresh_badges("d", IDLE_MS + 200, &mut badges));
    assert!(badges.is_empty());
}

#[test]
fn disconnects_reuse_the_first_free_label_without_renaming_active_sessions() {
    use crate::{AgentKind, Sessions};
    let mut sessions = Sessions::default();
    for i in 0..128 {
        sessions.add(&i.to_string(), AgentKind::Codex);
    }
    sessions.add("other", AgentKind::Claude);
    sessions.remove("3");
    sessions.remove("0");
    sessions.remove("0");
    sessions.add("a", AgentKind::Codex);
    sessions.add("b", AgentKind::Codex);
    assert_eq!(sessions.active["a"].1.name, "Codex");
    assert_eq!(sessions.active["b"].1.name, "Codex 4");
    assert_eq!(sessions.active["127"].1.name, "Codex 128");
    assert_eq!(sessions.active["other"].1.name, "Claude");
    let names: std::collections::HashSet<_> = sessions.active.values().map(|(_, a)| &a.name).collect();
    assert_eq!(names.len(), 129);
    for id in sessions.active.keys().cloned().collect::<Vec<_>>() {
        sessions.remove(&id);
    }
    assert!(sessions.labels.values().all(|n| n.last == 0 && n.free.is_empty()));
}

#[test]
fn racing_sessions_have_one_cas_winner_and_idempotent_retries() {
    let dir = tempfile::tempdir().expect("test directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("db"), Default::default()).expect("server");
    let sessions: Vec<_> = (0..8).map(|_| {
        post(addr, None, &json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"codex"}}})).0
    }).collect();
    let design = call(addr, &sessions[0], "createDesign", json!({"name":"Race"})).0["id"].clone();
    let (frame, err) = call(addr, &sessions[0], "createFrame", json!({"designId": design, "width": 300, "height": 200}));
    assert!(!err);
    let id = &frame["frameId"];
    let revision = frame["revision"].as_i64().expect("revision");
    let args = |i: usize| json!({
        "designId": design, "expectedRevision": revision,
        "transaction": {"id": format!("tx-{i}"), "label": "Resize", "operations": [{
            "type": "node.patch", "id": id, "patch": {"kind": "element", "styles": {"width": format!("{}px", 301 + i)}}
        }]},
    });
    let go = std::sync::Barrier::new(sessions.len());
    let replies = std::thread::scope(|scope| {
        let requests: Vec<_> = sessions.iter().enumerate().map(|(i, sid)| {
            let (go, args) = (&go, args(i));
            scope.spawn(move || {
                go.wait();
                call(addr, sid, "applyWebTransaction", args)
            })
        }).collect();
        requests.into_iter().map(|r| r.join().expect("writer")).collect::<Vec<_>>()
    });
    let mut winner = None;
    for (i, (reply, err)) in replies.iter().enumerate() {
        assert!(!err, "{reply}");
        assert_eq!(reply["revision"], revision + 1);
        if reply["applied"] == true {
            assert!(winner.replace(i).is_none(), "two sessions saved the same revision");
        } else {
            assert_eq!(reply["reason"], "stale");
        }
    }
    let i = winner.expect("a successful write");
    let (retry, err) = call(addr, &sessions[i], "applyWebTransaction", args(i));
    assert!(!err && retry["duplicate"] == true && retry["revision"] == revision + 1);
    for sid in &sessions {
        let (read, err) = call(addr, sid, "getWebDocument", json!({"designId": design, "rootId": id}));
        assert!(!err && read["revision"] == revision + 1);
        assert_eq!(read["document"]["nodes"][id.as_str().expect("frame id")]["styles"]["width"], format!("{}px", 301 + i));
    }
}

fn disconnect(addr: std::net::SocketAddr, session: &str) {
    assert_eq!(mcp_http(addr, "DELETE", Some(session), "").0, 200);
}

#[test]
fn unknown_http_sessions_require_reinitialization_before_any_tool_runs() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("open");
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).expect("server");
    let init = json!({"id":1, "method":"initialize", "params":{"clientInfo":{"name":"codex"}}});
    let first = post(addr, None, &init).0;
    assert!(!first.is_empty());
    let read = json!({"id":2, "method":"tools/call", "params":{"name":"listDesigns"}});
    let write = json!({"id":3, "method":"tools/call", "params":{
        "name":"createDesign", "arguments":{"name":"Session test"}
    }});
    assert_eq!(post(addr, None, &read).1["result"]["isError"], false);
    assert_eq!(post(addr, Some(&first), &read).1["result"]["isError"], false);
    assert_eq!(mcp_http(addr, "GET", Some(&first), "").0, 405);
    disconnect(addr, &first);

    for sid in [first.as_str(), "unknown"] {
        for body in [&read, &write, &json!([read, write])] {
            let (status, opened, reply) = mcp_http(addr, "POST", Some(sid), &body.to_string());
            assert_eq!(status, 404, "{reply}");
            assert!(opened.is_empty());
            assert!(reply["error"]["message"].as_str().is_some_and(|m| m.contains("initialize")));
        }
        for method in ["GET", "DELETE"] {
            assert_eq!(mcp_http(addr, method, Some(sid), "").0, 404);
        }
    }
    assert!(db.list(sheet_db::Listing::Active).expect("designs").is_empty());
    let (fresh, batch) = post(addr, None, &json!([init, {
        "id":4, "method":"tools/call", "params":{"name":"listAgents", "arguments":{"designId":"x"}}
    }]));
    assert!(!fresh.is_empty() && fresh != first);
    let agents: Value = serde_json::from_str(batch[1]["result"]["content"][0]["text"].as_str().expect("agents")).expect("JSON");
    assert_eq!(agents["you"], "Codex");
    assert_eq!(post(addr, Some(&fresh), &write).1["result"]["isError"], false);
    assert_eq!(db.list(sheet_db::Listing::Active).expect("designs").len(), 1);
}

#[test]
fn reused_display_names_do_not_inherit_comment_edits_or_reactions() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("open");
    let design = db.create("Review").expect("design").id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).expect("server");
    let init = || post(addr, None, &json!({"id":1, "method":"initialize", "params":{"clientInfo":{"name":"codex"}}})).0;
    let first = init();
    let (root, failed) = call(addr, &first, "createComment", json!({
        "designId": design, "body": "Original", "anchor": {"kind":"canvas", "pageId":null, "at":[20,40]}
    }));
    assert!(!failed, "{root}");
    let thread = root["id"].as_str().expect("thread");
    let root_id = root["messages"][0]["id"].as_str().expect("root message");
    let (reply, failed) = call(addr, &first, "replyToComment", json!({
        "designId":design, "commentId":thread, "body":"Reply"
    }));
    assert!(!failed, "{reply}");
    assert_eq!(reply["message"]["author"], "Codex");
    let reply_id = reply["message"]["id"].as_str().expect("reply");
    let edit = |sid: &str, id: &str, body: &str| call(addr, sid, "editCommentMessage", json!({
        "designId":design, "commentId":thread, "messageId":id, "body":body
    })).1;
    let react = |sid: &str, agree: bool| call(addr, sid, "reactToComment", json!({
        "designId":design, "commentId":thread, "messageId":reply_id, "agree":agree
    })).1;
    let legacy = db.reply_to_comment(&design, thread, "Codex", "Legacy").expect("old client");
    assert!(edit(&first, &legacy.id, "Overwrite"));
    assert!(!edit(&first, root_id, "Edited"));
    assert!(!react(&first, true));
    disconnect(addr, &first);
    let next = init();
    assert_ne!(first, next);
    assert!(edit(&next, root_id, "Overwrite"));
    assert!(edit(&next, reply_id, "Overwrite"));
    assert!(edit(&first, reply_id, "Expired"));
    assert!(react(&first, false));
    assert!(react("unregistered", true));
    assert!(!react(&next, false));
    let replies = || db.comment(&design, thread).expect("thread").messages;
    assert_eq!(replies()[1].agreements, ["Codex"]);
    assert!(!react(&next, true));
    assert_eq!(replies()[1].agreements, ["Codex", "Codex"]);
    assert!(!react(&next, false));
    let messages = replies();
    assert_eq!(messages[0].body, "Edited");
    assert_eq!(messages[1].body, "Reply");
    assert_eq!(messages[2].body, "Legacy");
    assert_eq!(messages[1].agreements, ["Codex"]);
    assert!(messages.iter().all(|m| m.author == "Codex"));
    let events = db.comment_activity(&design, thread).expect("activity");
    assert!(events.iter().all(|e| e.author == "Codex"));
}

#[test]
fn http_workers_require_a_file_but_stdio_supports_memory() {
    let error = crate::spawn("127.0.0.1:0", ":memory:".into(), Default::default()).expect_err("private db");
    assert!(matches!(error, crate::ServeError::Db(_)));
    assert!(error.to_string().contains("SHEET_SQLITE_PATH"));
    assert!(sheet_db::Db::open_worker(std::path::Path::new(":memory:")).is_err());

    let input = b"{\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"listDesigns\"}}\n";
    let mut output = Vec::new();
    crate::serve_stdio(":memory:".into(), Default::default(), &input[..], &mut output).expect("stdio");
    let response: Value = serde_json::from_slice(&output).expect("response");
    assert_eq!(response["result"]["isError"], false);
}

#[test]
fn a_request_finishing_after_disconnect_cannot_revive_presence() {
    let shared = crate::Shared::new(Default::default(), Default::default());
    let register = |sid| shared.sessions.lock().expect("sessions").add(sid, crate::AgentKind::Codex);
    let first = register("one");
    shared.company(&first, "design", "listPages", &[]);
    assert_eq!(shared.presence.in_design("design", sheet_db::now_ms()).len(), 1);
    shared.disconnect("one");
    let other = register("two");
    shared.company(&other, "design", "listPages", &[]);
    // A wait already in progress still has its Arc<Agent> at this point.
    assert!(shared.company(&first, "design", "waitForComments", &[]).is_none());
    let current = shared.presence.in_design("design", sheet_db::now_ms());
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].agent.session, "two");
}

#[test]
fn closing_a_session_releases_presence_and_keeps_other_agent_names_unique() {
    let dir = tempfile::tempdir().expect("test directory");
    let presence = crate::Presence::default();
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("db"), presence.clone()).expect("server");
    let init = || post(addr, None, &json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"codex"}}})).0;
    let first = init();
    let second = init();
    let design = call(addr, &first, "createDesign", json!({"name":"File"})).0["id"].as_str().expect("design").to_owned();
    let visit = |session: &str| assert!(!call(addr, session, "listPages", json!({"designId": design})).1);
    visit(&first);
    visit(&second);
    disconnect(addr, &first);
    assert_eq!(presence.in_design(&design, sheet_db::now_ms()).len(), 1);
    visit(&init());
    let agents = presence.in_design(&design, sheet_db::now_ms());
    assert_eq!(agents.len(), 2);
    assert_ne!(agents[0].agent.name, agents[1].agent.name);
    assert_eq!(agents[0].agent.session, second);
}

#[test]
fn presence_distinguishes_vs_code_from_github_copilot() {
    use crate::AgentKind;

    assert_eq!(AgentKind::from_client("vscode"), AgentKind::VsCode);
    assert_eq!(AgentKind::from_client("VS Code"), AgentKind::VsCode);
    assert_eq!(AgentKind::from_client("Visual Studio Code"), AgentKind::VsCode);
    assert_eq!(AgentKind::from_client("vscode-copilot"), AgentKind::Copilot);
}

fn post(addr: std::net::SocketAddr, session: Option<&str>, body: &Value) -> (String, Value) {
    let (_, opened, reply) = mcp_http(addr, "POST", session, &body.to_string());
    (opened, reply)
}

fn mcp_http(addr: std::net::SocketAddr, method: &str, session: Option<&str>, body: &str) -> (u16, String, Value) {
    let mut s = TcpStream::connect(addr).expect("connect");
    let sid = session.map(|s| format!("Mcp-Session-Id: {s}\r\n")).unwrap_or_default();
    write!(s, "{method} /mcp HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n{sid}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("send");
    let mut raw = String::new();
    s.read_to_string(&mut raw).expect("receive");
    let (head, payload) = raw.split_once("\r\n\r\n").expect("HTTP response");
    let status = head.split_ascii_whitespace().nth(1).expect("status").parse().expect("HTTP status");
    let session = head.lines().find_map(|l| l.strip_prefix("Mcp-Session-Id: ").or_else(|| l.strip_prefix("mcp-session-id: "))).unwrap_or("").to_owned();
    (status, session, serde_json::from_str(payload).unwrap_or(Value::Null))
}

fn call(addr: std::net::SocketAddr, sid: &str, name: &str, args: Value) -> (Value, bool) {
    let (_, r) = post(addr, Some(sid), &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } }));
    let text = r.pointer("/result/content/0/text").and_then(Value::as_str).unwrap_or("").to_owned();
    let is_error = r.pointer("/result/isError").and_then(Value::as_bool).unwrap_or(true);
    (serde_json::from_str(&text).unwrap_or(Value::String(text)), is_error)
}

#[test]
fn agent_builds_separate_mobile_screens_and_exports_only_the_screen() {
    use sheet_model::frames::DEVICE_ATTRIBUTE;

    let dir = std::env::temp_dir().join(sheet_model::new_id("sheet-mobile-test"));
    let addr = crate::spawn("127.0.0.1:0", dir.join("sheet.db"), crate::Presence::default()).expect("server starts");
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "codex" }, "capabilities": {} } }));
    let tool = |name, args| {
        let (result, err) = call(addr, &sid, name, args);
        assert!(!err, "{name}: {result}");
        result
    };
    let created = tool("createDesign", json!({ "name": "Mobile screens" }));
    let design = created["id"].as_str().expect("design id");
    let today = tool("createFrame", json!({ "designId": design, "preset": "iPhone 18 Pro", "name": "Today" }));
    let activity = tool("createFrame", json!({ "designId": design, "preset": "iphone 18 pro", "name": "Activity" }));
    let first = today["frameId"].as_str().expect("Today screen");
    let second = activity["frameId"].as_str().expect("Activity screen");
    for screen in [&today, &activity] {
        assert_eq!(screen["width"], 402.0);
        assert_eq!(screen["height"], 874.0);
        assert_eq!(screen["device"]["id"], "iphone-18-pro");
        assert_eq!(screen["device"]["safeArea"]["top"], 62.0);
        assert_eq!(screen["device"]["safeArea"]["bottom"], 34.0);
    }
    assert_ne!(first, second);
    tool("writeHtml", json!({
        "designId": design, "parentId": first,
        "html": "<main data-name='Today content' style='position:absolute;left:-5px;top:-5px;width:412px;height:884px;box-sizing:border-box;padding:90px 24px;background:#ff4000'>Today</main>"
    }));
    tool("writeHtml", json!({
        "designId": design, "parentId": second,
        "html": "<main data-name=\"Activity content\">Activity</main>"
    }));
    let desktop = tool("createFrame", json!({ "designId": design, "preset": "MacBook Air", "name": "Desktop" }));
    let plain = tool("createFrame", json!({ "designId": design, "width": 402, "height": 874, "left": 80, "top": 80, "name": "Untyped portrait" }));
    let plain_id = plain["frameId"].as_str().expect("untyped frame");
    tool("writeHtml", json!({
        "designId": design, "parentId": plain_id,
        "html": "<div style='width:100%;height:100%;background:#0000ff'></div>"
    }));
    let result = tool("getWebDocument", json!({ "designId": design }));
    let nodes = result["document"]["nodes"].as_object().expect("persisted nodes");
    assert_eq!(nodes[first]["styles"]["left"], "80px");
    assert_eq!(nodes[second]["styles"]["left"], "572px");
    assert_eq!(nodes[first]["styles"]["top"], nodes[second]["styles"]["top"]);
    for (id, name) in [(first, "Today content"), (second, "Activity content")] {
        assert!(nodes[id]["parentId"].is_null());
        assert_eq!(nodes[id]["attributes"][DEVICE_ATTRIBUTE], "iphone-18-pro");
        assert!(nodes.values().any(|node| node["parentId"] == id && node["attributes"]["data-name"] == name));
    }
    for frame in [&desktop, &plain] {
        assert!(frame["device"].is_null());
        let id = frame["frameId"].as_str().expect("regular frame");
        assert!(nodes[id]["attributes"][DEVICE_ATTRIBUTE].is_null());
    }

    for format in ["html", "tsx", "jsx"] {
        let output = tool("exportDesign", json!({ "designId": design, "format": format, "rootId": first }));
        let data = output["data"].as_str().expect("markup");
        assert!(data.contains("Today") && !data.contains(DEVICE_ATTRIBUTE), "{format}: {data}");
    }
    let json_export = tool("exportDesign", json!({ "designId": design, "format": "json" }));
    let saved = sheet_model::Document::parse(json_export["data"].as_str().expect("JSON")).expect("authored document");
    assert_eq!(saved.nodes.len(), nodes.len(), "chrome never becomes export nodes");

    let png = dir.join("today.png");
    let (export, err) = call(addr, &sid, "exportDesign", json!({
        "designId": design, "format": "png", "rootId": first, "path": png, "pixelRatio": 3
    }));
    if err && std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() && export.to_string().contains("No GPU") {
        let _ = std::fs::remove_dir_all(dir);
        return;
    }
    assert!(!err, "{export}");
    assert_eq!((export["width"].as_u64(), export["height"].as_u64()), (Some(1206), Some(2622)));
    let pixels = image::open(&png).expect("exported PNG").to_rgba8();
    assert_eq!(pixels.dimensions(), (1206, 2622));
    for (x, y) in [(0, 0), (603, 60), (1205, 2621)] {
        let [r, g, b, a] = pixels.get_pixel(x, y).0;
        assert!(r > 245 && g.abs_diff(64) < 8 && b < 8 && a == 255, "screen content at ({x}, {y}): {r}, {g}, {b}, {a}");
    }
    let jpg = dir.join("activity.jpg");
    let output = tool("exportDesign", json!({ "designId": design, "format": "jpg", "rootId": second, "path": jpg }));
    assert_eq!((output["width"].as_u64(), output["height"].as_u64()), (Some(402), Some(874)));
    assert_eq!(image::image_dimensions(&jpg).expect("exported JPEG"), (402, 874));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn agent_session_creates_a_frame_and_patches_it() {
    let dir = std::env::temp_dir().join(sheet_model::new_id("sheet-test"));
    let path = dir.join("sheet.db");
    let Ok(addr) = crate::spawn("127.0.0.1:0", path, crate::Presence::default()) else { panic!("server starts") };

    let (sid, init) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "claude-code" }, "capabilities": {} } }));
    assert!(!sid.is_empty(), "initialize answers with a session id");
    assert_eq!(init.pointer("/result/serverInfo/name").and_then(Value::as_str), Some("sheet"));

    let (_, list) = post(addr, Some(&sid), &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }));
    let names: Vec<&str> = list.pointer("/result/tools").and_then(Value::as_array).map(|t| t.iter().filter_map(|x| x.get("name").and_then(Value::as_str)).collect()).unwrap_or_default();
    assert!(names.contains(&"applyWebTransaction") && names.contains(&"createFrame"));

    let (created, err) = call(addr, &sid, "createDesign", json!({ "name": "From an agent" }));
    assert!(!err, "{created}");
    let design = created["id"].as_str().unwrap_or("").to_owned();

    let (frame, err) = call(addr, &sid, "createFrame", json!({ "designId": design, "preset": "iPhone 16" }));
    assert!(!err, "{frame}");
    assert_eq!(frame["width"], json!(393.0));
    let frame_id = frame["frameId"].as_str().unwrap_or("").to_owned();
    let revision = frame["revision"].as_i64().unwrap_or(-1);

    let tx = json!({ "id": "tx-1", "label": "Tint", "operations": [{ "type": "node.patch", "id": frame_id, "patch": { "kind": "element", "styles": { "background": "#111" } } }] });
    let (applied, err) = call(addr, &sid, "applyWebTransaction", json!({ "designId": design, "expectedRevision": revision, "transaction": tx }));
    assert!(!err, "{applied}");
    assert_eq!(applied["applied"], json!(true));

    // The same id again is a no-op that reports where it landed.
    let (again, _) = call(addr, &sid, "applyWebTransaction", json!({ "designId": design, "expectedRevision": revision, "transaction": tx }));
    assert_eq!(again["duplicate"], json!(true));

    // A write at an old revision is stale, not an overwrite.
    let tx2 = json!({ "id": "tx-2", "label": "Late", "operations": [{ "type": "node.delete", "id": frame_id }] });
    let (stale, _) = call(addr, &sid, "applyWebTransaction", json!({ "designId": design, "expectedRevision": revision, "transaction": tx2 }));
    assert_eq!(stale["reason"], json!("stale"));

    let (html, _) = call(addr, &sid, "getWebHTML", json!({ "designId": design }));
    assert!(html["html"].as_str().unwrap_or("").contains("background:#111"));

    let (refused, err) = call(addr, &sid, "deleteDesign", json!({ "designId": design }));
    assert!(err, "archiving needs confirmed: true ({refused})");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn branch_conflict_needs_a_resolution_before_it_applies() {
    let dir = std::env::temp_dir().join(sheet_model::new_id("sheet-test"));
    let Ok(addr) = crate::spawn("127.0.0.1:0", dir.join("sheet.db"), crate::Presence::default()) else { panic!("server starts") };
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "codex" } } }));
    let (d, _) = call(addr, &sid, "createDesign", json!({ "name": "Branchy" }));
    let design = d["id"].as_str().unwrap_or("").to_owned();
    let (f, _) = call(addr, &sid, "createFrame", json!({ "designId": design }));
    let frame = f["frameId"].as_str().unwrap_or("").to_owned();

    let (b, err) = call(addr, &sid, "createBranch", json!({ "designId": design, "name": "Dark" }));
    assert!(!err, "{b}");
    let draft = b["id"].as_str().unwrap_or("").to_owned();
    let tint = |id: &str, colour: &str| json!({ "id": id, "label": "Tint", "operations": [{ "type": "node.patch", "id": frame, "patch": { "kind": "element", "styles": { "background": colour } } }] });

    let (on_branch, err) = call(addr, &sid, "applyWebTransaction", json!({ "designId": design, "draftId": draft, "expectedRevision": 0, "transaction": tint("b1", "#000") }));
    assert!(!err && on_branch["applied"] == json!(true), "{on_branch}");
    let main_rev = f["revision"].as_i64().unwrap_or(-1);
    let (on_main, _) = call(addr, &sid, "applyWebTransaction", json!({ "designId": design, "expectedRevision": main_rev, "transaction": tint("m1", "#f00") }));
    assert_eq!(on_main["applied"], json!(true));

    let (branch_read, err) = call(addr, &sid, "getWebDocument", json!({ "designId": design, "draftId": draft }));
    assert!(!err && branch_read["revision"] == 1, "{branch_read}");
    let (branch_export, err) = call(addr, &sid, "exportDesign", json!({ "designId": design, "draftId": draft, "format": "html" }));
    assert!(!err && branch_export["data"].as_str().is_some_and(|html| html.contains("background:#000")), "{branch_export}");
    let (main_export, err) = call(addr, &sid, "exportDesign", json!({ "designId": design, "format": "html" }));
    assert!(!err && main_export["data"].as_str().is_some_and(|html| html.contains("background:#f00")), "{main_export}");
    let (_, err) = call(addr, &sid, "exportDesign", json!({ "designId": design, "draftId": "missing", "format": "html" }));
    assert!(err);

    let (cmp, _) = call(addr, &sid, "compareBranch", json!({ "designId": design, "draftId": draft }));
    let conflict = format!("node:{frame}:styles.background");
    assert_eq!(cmp["unresolved"], json!([conflict]));
    let args = |res: Value| json!({ "designId": design, "draftId": draft, "expectedMainRevision": cmp["mainRevision"], "expectedDraftRevision": 1, "resolutions": res });
    let (blocked, _) = call(addr, &sid, "applyBranch", args(json!({})));
    assert_eq!(blocked["applied"], json!(false));
    let (done, err) = call(addr, &sid, "applyBranch", args(json!({ conflict.clone(): "draft" })));
    assert!(!err && done["applied"] == json!(true), "{done}");
    let (html, _) = call(addr, &sid, "getWebHTML", json!({ "designId": design }));
    assert!(html["html"].as_str().unwrap_or("").contains("background:#000"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn screenshots_and_image_exports_render_the_design() {
    let dir = std::env::temp_dir().join(sheet_model::new_id("sheet-test"));
    let Ok(addr) = crate::spawn("127.0.0.1:0", dir.join("sheet.db"), crate::Presence::default()) else { panic!("server starts") };
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "codex" }, "capabilities": {} } }));
    let (created, _) = call(addr, &sid, "createDesign", json!({ "name": "Shot Me" }));
    let design = created["id"].as_str().unwrap_or("").to_owned();
    let (frame, err) = call(addr, &sid, "createFrame", json!({ "designId": design, "width": 320, "height": 200 }));
    assert!(!err, "{frame}");
    let frame_id = frame["frameId"].as_str().unwrap_or("").to_owned();

    let (_, r) = post(addr, Some(&sid), &json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "getWebScreenshot", "arguments": { "designId": design, "rootId": frame_id, "pixelRatio": 2 } } }));
    assert_eq!(r.pointer("/result/isError"), Some(&json!(false)), "{r}");
    assert_eq!(r.pointer("/result/content/0/type").and_then(Value::as_str), Some("image"));
    let png = r.pointer("/result/content/0/data").and_then(Value::as_str).and_then(crate::base64_decode).unwrap_or_default();
    assert_eq!(&png[1..4], b"PNG");
    let meta: Value = serde_json::from_str(r.pointer("/result/content/1/text").and_then(Value::as_str).unwrap_or("")).unwrap_or(Value::Null);
    assert_eq!((meta["width"].as_u64(), meta["height"].as_u64()), (Some(640), Some(400)));

    // Image exports come back as an image block, never as base64 text the model must read.
    let (_, r) = post(addr, Some(&sid), &json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "exportDesign", "arguments": { "designId": design, "format": "jpg" } } }));
    assert_eq!(r.pointer("/result/content/0/type").and_then(Value::as_str), Some("image"), "{r}");
    assert_eq!(r.pointer("/result/content/0/mimeType").and_then(Value::as_str), Some("image/jpeg"));
    let jpg = r.pointer("/result/content/0/data").and_then(Value::as_str).and_then(crate::base64_decode).unwrap_or_default();
    assert_eq!(jpg[..2], [0xFF, 0xD8]);
    let meta: Value = serde_json::from_str(r.pointer("/result/content/1/text").and_then(Value::as_str).unwrap_or("")).unwrap_or(Value::Null);
    assert_eq!(meta["filename"], json!("shot-me.jpg"));

    let (html, _) = call(addr, &sid, "exportDesign", json!({ "designId": design, "format": "html" }));
    assert_eq!((html["filename"].as_str(), html["encoding"].as_str()), (Some("shot-me.html"), Some("utf8")));

    // With a path the file lands on disk and only its metadata comes back.
    let out = dir.join("out.png");
    let (saved, err) = call(addr, &sid, "exportDesign", json!({ "designId": design, "format": "png", "path": out.display().to_string() }));
    assert!(!err && saved.get("data").is_none(), "{saved}");
    assert_eq!(std::fs::read(&out).unwrap_or_default().get(1..4), Some(&b"PNG"[..]));
    let (relative, err) = call(addr, &sid, "exportDesign", json!({ "designId": design, "format": "html", "path": "out.html" }));
    assert!(err, "relative paths are refused ({relative})");

    let (missing, err) = call(addr, &sid, "getWebScreenshot", json!({ "designId": design, "rootId": "nope" }));
    assert!(err, "{missing}");
}

#[test]
fn every_listed_tool_is_served() {
    let tools: Value = serde_json::from_str(include_str!("tools.json")).unwrap_or(Value::Null);
    let tools = tools.as_array().cloned().unwrap_or_default();
    assert!(tools.len() > 30, "tools.json parses");
    let db = sheet_db::Db::in_memory().unwrap_or_else(|e| panic!("db: {e}"));
    let agent = crate::Agent { session: "s".into(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let presence = crate::Presence::default();
    let ctx = crate::tools::Ctx { db: &db, screenshots: &Default::default(), pages: &Default::default(), agent: &agent, presence: &presence };
    for tool in &tools {
        let name = tool["name"].as_str().unwrap_or("");
        assert!(tool["inputSchema"]["type"] == json!("object"), "{name} has an object schema");
        if let Err(e) = ctx.call(name, &json!({})) {
            assert!(!e.0.starts_with("There is no tool"), "{name} is listed but not served");
        }
    }
}

#[test]
fn subtree_reads_and_branch_commits() {
    let dir = std::env::temp_dir().join(sheet_model::new_id("sheet-test"));
    let Ok(addr) = crate::spawn("127.0.0.1:0", dir.join("sheet.db"), crate::Presence::default()) else { panic!("server starts") };
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "codex" } } }));
    let (d, _) = call(addr, &sid, "createDesign", json!({ "name": "Parts" }));
    let design = d["id"].as_str().unwrap_or("").to_owned();
    let (a, _) = call(addr, &sid, "createFrame", json!({ "designId": design, "name": "A" }));
    let (b, _) = call(addr, &sid, "createFrame", json!({ "designId": design, "name": "B" }));
    let (a, b) = (a["frameId"].as_str().unwrap_or("").to_owned(), b["frameId"].as_str().unwrap_or("").to_owned());

    let (part, err) = call(addr, &sid, "getWebDocument", json!({ "designId": design, "rootId": a }));
    assert!(!err, "{part}");
    assert_eq!(part["document"]["roots"], json!([a]));
    assert!(part["document"]["nodes"].get(&a).is_some() && part["document"]["nodes"].get(&b).is_none());
    let (_, err) = call(addr, &sid, "getWebDocument", json!({ "designId": design, "rootId": "missing" }));
    assert!(err);

    let (br, _) = call(addr, &sid, "createBranch", json!({ "designId": design, "name": "Try" }));
    let draft = br["id"].as_str().unwrap_or("").to_owned();
    let tx = json!({ "id": "t1", "label": "Tint", "operations": [{ "type": "node.patch", "id": a, "patch": { "kind": "element", "styles": { "background": "#123" } } }] });
    let (_, err) = call(addr, &sid, "applyWebTransaction", json!({ "designId": design, "draftId": draft, "expectedRevision": 0, "transaction": tx }));
    assert!(!err);
    let (commit, err) = call(addr, &sid, "commitVersion", json!({ "designId": design, "draftId": draft, "message": "Tinted A" }));
    assert!(!err && commit["committed"] == json!(true), "{commit}");
    let (again, _) = call(addr, &sid, "commitVersion", json!({ "designId": design, "draftId": draft, "message": "Again" }));
    assert_eq!(again["committed"], json!(false));
    let (versions, err) = call(addr, &sid, "listVersions", json!({ "designId": design, "draftId": draft }));
    assert!(!err, "{versions}");
    assert_eq!(versions.as_array().map(|v| v.iter().map(|x| x["message"].clone()).collect::<Vec<_>>()), Some(vec![json!("Tinted A")]));
    let (main, _) = call(addr, &sid, "listVersions", json!({ "designId": design }));
    assert!(main.as_array().is_some_and(|v| v.iter().all(|x| x["message"] != json!("Tinted A"))), "{main}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn agents_set_theme_tokens_and_insert_svg_icons() {
    let dir = std::env::temp_dir().join(sheet_model::new_id("sheet-test"));
    let Ok(addr) = crate::spawn("127.0.0.1:0", dir.join("sheet.db"), crate::Presence::default()) else { panic!("server starts") };
    let (sid, init) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "claude-code" } } }));
    assert!(init.pointer("/result/instructions").and_then(Value::as_str).is_some_and(|s| s.contains("setVariables")), "agents are told to make tokens");
    let (d, _) = call(addr, &sid, "createDesign", json!({ "name": "Tokens" }));
    let design = d["id"].as_str().unwrap_or("").to_owned();

    let (set, err) = call(addr, &sid, "setVariables", json!({ "designId": design, "variables": { "--ink": "#111113", "text": "var(--ink)", "radius": "12px", "weight": 600 } }));
    assert!(!err && set["applied"] == json!(true), "{set}");
    assert_eq!(set["variables"]["text"], json!("var(--ink)"));
    assert_eq!(set["variables"]["weight"], json!("600"));
    let (renamed, err) = call(addr, &sid, "setVariables", json!({ "designId": design, "rename": { "ink": "fg" }, "variables": { "radius": null } }));
    assert!(!err, "{renamed}");
    assert_eq!(renamed["variables"], json!({ "fg": "#111113", "text": "var(--fg)", "weight": "600" }));
    let (listed, _) = call(addr, &sid, "listVariables", json!({ "designId": design }));
    assert_eq!(listed["variables"], renamed["variables"]);
    let (bad, err) = call(addr, &sid, "setVariables", json!({ "designId": design, "variables": { "x": "red; color: blue" } }));
    assert!(err, "{bad}");

    let (dark, err) = call(addr, &sid, "setVariables", json!({ "designId": design, "variables": { "bg": "#fff" }, "modes": { "dark": { "bg": "#000" } } }));
    assert!(!err && dark["modes"]["dark"]["bg"] == json!("#000") && dark["variables"]["bg"] == json!("#fff"), "{dark}");
    let (listed, _) = call(addr, &sid, "listVariables", json!({ "designId": design }));
    assert_eq!(listed["modes"], dark["modes"]);
    let (dropped, err) = call(addr, &sid, "setVariables", json!({ "designId": design, "deleteModes": ["dark"] }));
    assert!(!err && dropped["modes"] == json!({}), "{dropped}");

    let (frame, _) = call(addr, &sid, "createFrame", json!({ "designId": design }));
    let frame = frame["frameId"].as_str().unwrap_or("").to_owned();
    let svg = r#"<svg viewBox="0 0 16 16" fill="currentColor"><path d="M0 0h16v16H0z"/></svg>"#;
    let (icon, err) = call(addr, &sid, "insertSvg", json!({ "designId": design, "svg": svg, "name": "Logo", "parentId": frame, "size": 32 }));
    assert!(!err, "{icon}");
    let id = icon["nodeId"].as_str().unwrap_or("").to_owned();
    let (doc, _) = call(addr, &sid, "getWebDocument", json!({ "designId": design, "rootId": id }));
    assert_eq!(doc["document"]["nodes"][&id]["attributes"]["data-icon-library"], json!("svg"));
    assert_eq!(doc["document"]["nodes"][&id]["styles"]["width"], json!("32px"));
    let (refused, err) = call(addr, &sid, "insertSvg", json!({ "designId": design, "svg": "<svg><script>alert(1)</script></svg>", "parentId": frame }));
    assert!(err && refused.as_str().is_some_and(|s| s.contains("<script>")), "{refused}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn base64_round_trips() {
    for n in 0..8 {
        let bytes: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
        assert_eq!(crate::base64_decode(&crate::base64_encode(&bytes)), Some(bytes));
    }
    assert_eq!(crate::base64_encode(b"Man"), "TWFu");
    assert_eq!(crate::base64_encode(b"Ma"), "TWE=");
}

#[test]
fn icons_search_insert_and_restyle() {
    let dir = std::env::temp_dir().join(sheet_model::new_id("sheet-test"));
    let Ok(addr) = crate::spawn("127.0.0.1:0", dir.join("sheet.db"), crate::Presence::default()) else { panic!("server starts") };
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "cursor" }, "capabilities": {} } }));
    let (found, err) = call(addr, &sid, "searchIcons", json!({ "query": "heart", "library": "lucide", "limit": 3 }));
    assert!(!err, "{found}");
    assert_eq!(found[0], json!({ "library": "lucide", "name": "Heart" }));

    let (created, _) = call(addr, &sid, "createDesign", json!({ "name": "Icons" }));
    let design = created["id"].as_str().unwrap_or("").to_owned();
    // No frame yet: the icon is its own top-level object.
    let (loose, err) = call(addr, &sid, "insertIcon", json!({ "designId": design, "library": "lucide", "name": "heart" }));
    assert!(!err, "{loose}");
    let (frame, _) = call(addr, &sid, "createFrame", json!({ "designId": design }));
    let frame_id = frame["frameId"].as_str().unwrap_or("").to_owned();
    // Two top-level objects now, so Page 1 needs a parent named.
    let (refused, err) = call(addr, &sid, "insertIcon", json!({ "designId": design, "library": "hugeicons", "name": "home-01" }));
    assert!(err && refused.as_str().is_some_and(|m| m.contains("Pass parentId")), "{refused}");
    let (placed, err) = call(addr, &sid, "insertIcon", json!({ "designId": design, "library": "hugeicons", "name": "home-01", "parentId": frame_id, "size": 32, "color": "#f00" }));
    assert!(!err, "{placed}");
    let icon = placed["nodeId"].as_str().unwrap_or("").to_owned();

    let (styled, err) = call(addr, &sid, "styleIcon", json!({ "designId": design, "nodeId": icon, "strokeWidth": 3 }));
    assert!(!err, "{styled}");
    let (doc, _) = call(addr, &sid, "getWebDocument", json!({ "designId": design }));
    let node = doc.pointer(&format!("/document/nodes/{icon}")).cloned().unwrap_or(Value::Null);
    assert_eq!(node.pointer("/attributes/stroke-width"), Some(&json!("3")), "{node}");
    assert_eq!(node.pointer("/parentId"), Some(&json!(frame_id)));

    let (missing, err) = call(addr, &sid, "insertIcon", json!({ "designId": design, "library": "lucide", "name": "hart", "parentId": frame_id }));
    assert!(err && missing.as_str().is_some_and(|m| m.contains("Try:")), "{missing}");
    let (not_icon, err) = call(addr, &sid, "styleIcon", json!({ "designId": design, "nodeId": frame_id, "size": 10 }));
    assert!(err, "{not_icon}");
}

#[test]
fn shaders_list_insert_restyle_and_render() {
    let dir = std::env::temp_dir().join(sheet_model::new_id("sheet-test"));
    let Ok(addr) = crate::spawn("127.0.0.1:0", dir.join("sheet.db"), crate::Presence::default()) else { panic!("server starts") };
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "claude-code" }, "capabilities": {} } }));
    let (list, err) = call(addr, &sid, "listShaders", json!({}));
    assert!(!err && list.as_array().map(Vec::len) == Some(19), "{list}");
    assert_eq!(list[0].pointer("/params/speed/kind"), Some(&json!("number")));

    let (created, _) = call(addr, &sid, "createDesign", json!({ "name": "Shaders" }));
    let design = created["id"].as_str().unwrap_or("").to_owned();
    let (ins, err) = call(addr, &sid, "insertShader", json!({ "designId": design, "shader": "swirl", "width": 200, "height": 150, "params": { "bandCount": 99, "nope": 1 } }));
    assert!(!err, "{ins}");
    let id = ins["nodeId"].as_str().unwrap_or("").to_owned();
    let (doc, _) = call(addr, &sid, "getWebDocument", json!({ "designId": design }));
    let params: Value = serde_json::from_str(doc.pointer(&format!("/document/nodes/{id}/attributes/data-shader-params")).and_then(Value::as_str).unwrap_or("{}")).unwrap_or(Value::Null);
    assert_eq!(params["bandCount"], json!(15.0), "clamped: {params}");
    assert!(params.get("nope").is_none());
    assert_eq!(doc.pointer(&format!("/document/nodes/{id}/styles/position")), Some(&json!("absolute")));

    let (styled, err) = call(addr, &sid, "styleShader", json!({ "designId": design, "nodeId": id, "params": { "twist": 0.9 }, "height": 100 }));
    assert!(!err, "{styled}");
    let (bad, err) = call(addr, &sid, "insertShader", json!({ "designId": design, "shader": "plasma" }));
    assert!(err && bad.as_str().is_some_and(|m| m.contains("mesh-gradient")), "{bad}");

    // The screenshot draws the shader's still frame, not an empty box.
    let (_, r) = post(addr, Some(&sid), &json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": "getWebScreenshot", "arguments": { "designId": design, "rootId": id } } }));
    assert_eq!(r.pointer("/result/isError"), Some(&json!(false)), "{r}");
    let png = r.pointer("/result/content/0/data").and_then(Value::as_str).and_then(crate::base64_decode).unwrap_or_default();
    let img = image::load_from_memory(&png).map(|i| i.to_rgba8()).unwrap_or_default();
    assert_eq!(img.dimensions(), (200, 100));
    let colours: std::collections::HashSet<[u8; 3]> = img.pixels().map(|p| [p.0[0] / 32, p.0[1] / 32, p.0[2] / 32]).collect();
    assert!(colours.len() > 3, "a swirl has bands of colour, got {colours:?}");
}

#[test]
fn stdio_keeps_one_session_and_answers_line_by_line() {
    let dir = std::env::temp_dir().join(sheet_model::new_id("sheet-test"));
    let _ = std::fs::create_dir_all(&dir);
    let input = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "claude-code" }, "capabilities": {} } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "createDesign", "arguments": { "name": "Over stdio" } } }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "listAgents", "arguments": { "designId": "x" } } }),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    let mut out = Vec::new();
    let served = crate::serve_stdio(dir.join("sheet.db"), crate::Presence::default(), input.as_bytes(), &mut out);
    assert!(served.is_ok());
    let replies: Vec<Value> = String::from_utf8_lossy(&out).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    assert_eq!(replies.len(), 3, "the notification gets no reply");
    assert_eq!(replies[0].pointer("/result/serverInfo/name"), Some(&json!("sheet")));
    assert_eq!(replies[1].pointer("/result/isError"), Some(&json!(false)), "{}", replies[1]);
    let you: Value = serde_json::from_str(replies[2].pointer("/result/content/0/text").and_then(Value::as_str).unwrap_or("{}")).unwrap_or(Value::Null);
    assert_eq!(you["you"], json!("Claude"), "the session from initialize names the agent: {you}");
}

#[test]
fn handoff_tokens_verify_typescript_signatures_and_expiry() {
    use hmac::Mac;

    let secret = "a-test-secret-of-plenty-of-characters";
    let (token, expires) = crate::handoff::create(secret, "design_1", Some("draft_1")).expect("create token");
    assert!(expires > sheet_db::now_ms());
    let claims = crate::handoff::read(secret, &token).expect("read token");
    assert_eq!(claims.design_id, "design_1");
    assert_eq!(claims.draft_id.as_deref(), Some("draft_1"));
    assert!(crate::handoff::read("another-secret-of-enough-length!!", &token).is_none());
    assert!(crate::handoff::read(secret, &format!("{token}xx")).is_none());

    let sign = |owner, expires_at| {
        let claims = json!({
            "designId": "design_1",
            "userId": owner,
            "expiresAt": expires_at,
            "nonce": "d36e8f92-5468-475f-93db-ec14b6c5b8ac",
        });
        let payload = sheet_db::b64::encode_url(claims.to_string().as_bytes());
        let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC key");
        mac.update(payload.as_bytes());
        let sig = sheet_db::b64::encode_url(&mac.finalize().into_bytes());
        format!("{payload}.{sig}")
    };
    assert!(crate::handoff::read(secret, &sign("local", expires / 1_000)).is_some());
    assert!(crate::handoff::read(secret, &sign("local", 1)).is_none());
    assert!(crate::handoff::read(secret, &sign("someone-else", expires / 1_000)).is_none());
}

#[test]
fn handoff_http_serves_only_assets_referenced_by_its_branch() {
    let dir = tempfile::tempdir().expect("data dir");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("database");
    let addr = crate::spawn("127.0.0.1:0", path, crate::Presence::default()).expect("server");
    let design = db.create("Handed off").expect("design").id;
    let asset = db.create_asset(None, "Referenced", "image/png", b"asset bytes").expect("asset");
    let other = db.create_asset(None, "Unreferenced", "image/png", b"private bytes").expect("asset");
    let branch = db.create_draft(&design, "Branch").expect("branch");
    let tx: sheet_model::Transaction = serde_json::from_value(json!({
        "id": "branch-asset", "label": "Insert image", "operations": [{
            "type": "node.insert", "node": {
                "id": "photo", "kind": "element", "namespace": "html", "tag": "img",
                "parentId": null, "order": 1, "attributes": {"src": format!("/api/asset/{asset}")}
            }
        }]
    })).expect("transaction");
    db.apply_draft_tx(&design, &branch.id, 0, &tx).expect("add branch asset");
    let (draft_doc, _) = crate::tools::load(&db, &design, Some(&branch.id)).unwrap_or_else(|e| panic!("{}", e.0));
    let read = crate::tools::design_images(&db, &draft_doc).asset_source();
    assert!(read(&other).is_none());
    assert_eq!(read(&asset).as_deref(), Some(b"asset bytes".as_slice()));
    let (_, main_doc) = db.current_design(&design).expect("main");
    assert!(crate::tools::design_images(&db, &main_doc).asset_source()(&asset).is_none());

    let get = |path: &str| {
        let mut stream = TcpStream::connect(addr).expect("connect");
        write!(stream, "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").expect("request");
        let mut raw = String::new();
        stream.read_to_string(&mut raw).expect("read");
        raw
    };
    assert!(get("/api/handoff/nope.nope").starts_with("HTTP/1.1 404"));
    assert!(!dir.path().join("handoff.key").exists());
    let key = crate::handoff::secret(dir.path()).expect("key");
    assert_eq!(key, crate::handoff::secret(dir.path()).expect("reopen key"));

    let (token, _) = crate::handoff::create(&key, &design, Some(&branch.id)).expect("branch token");
    let raw = get(&format!("/api/handoff/{token}"));
    let (head, body) = raw.split_once("\r\n\r\n").expect("headers");
    assert!(head.starts_with("HTTP/1.1 200"), "{raw}");
    let payload: Value = serde_json::from_str(body).expect("payload JSON");
    assert_eq!(payload["schema"], "sheet.design-handoff");
    assert_eq!(payload["design"]["name"], "Handed off");
    assert_eq!(payload["design"]["revision"], 1);
    assert_eq!(payload["assets"].as_array().expect("asset list").len(), 1);
    assert_eq!(payload["assets"][0]["url"], format!("http://{addr}/api/handoff/{token}/asset/{asset}"));

    let raw = get(&format!("/api/handoff/{token}/asset/{asset}"));
    assert!(raw.starts_with("HTTP/1.1 200") && raw.ends_with("asset bytes"), "{raw}");
    assert!(get(&format!("/api/handoff/{token}/asset/{other}")).starts_with("HTTP/1.1 404"));

    let (main, _) = crate::handoff::create(&key, &design, None).expect("main token");
    assert!(get(&format!("/api/handoff/{main}/asset/{asset}")).starts_with("HTTP/1.1 404"));
}

#[test]
fn agent_builds_with_html_reads_the_tree_edits_text_and_exports_react() {
    let dir = tempfile::tempdir().expect("data dir");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("database");
    let addr = crate::spawn("127.0.0.1:0", path, crate::Presence::default()).expect("server");
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "claude-code" } } }));
    let (d, _) = call(addr, &sid, "createDesign", json!({ "name": "Written" }));
    let design = d["id"].as_str().unwrap_or("").to_owned();

    let (none, err) = call(addr, &sid, "getSelection", json!({}));
    assert!(!err && none["open"] == json!(false), "{none}");

    let html = r#"<style>.card { padding: 24px; border-radius: 12px }</style>
        <section class="card" style="width: 320px; display: flex; flex-direction: column"><h2>Hello</h2><p>Body copy</p></section>"#;
    let (written, err) = call(addr, &sid, "writeHtml", json!({ "designId": design, "html": html }));
    assert!(!err && written["applied"] == json!(true), "{written}");
    assert_eq!(written["rules"], json!(1));
    let root = written["rootIds"][0].as_str().unwrap_or("").to_owned();

    let (tree, err) = call(addr, &sid, "getTreeSummary", json!({ "designId": design }));
    let outline = tree["outline"].as_str().unwrap_or("");
    assert!(!err && outline.contains("<section.card>") && outline.contains("\"Hello\""), "{tree}");

    let (styles, err) = call(addr, &sid, "getComputedStyles", json!({ "designId": design, "nodeIds": [root] }));
    assert!(!err, "{styles}");
    assert_eq!(styles.pointer(&format!("/nodes/{root}/styles/border-top-left-radius")).or_else(|| styles.pointer(&format!("/nodes/{root}/styles/border-radius"))), Some(&json!("12px")), "{styles}");

    let (doc, _) = call(addr, &sid, "getWebDocument", json!({ "designId": design }));
    let heading = doc["document"]["nodes"].as_object().and_then(|nodes| nodes.iter().find(|(_, n)| n["tag"] == json!("h2")).map(|(id, _)| id.clone())).unwrap_or_default();
    let (set, err) = call(addr, &sid, "setText", json!({ "designId": design, "nodeId": heading, "text": "Welcome" }));
    assert!(!err && set["applied"] == json!(true), "{set}");

    let (code, err) = call(addr, &sid, "exportCode", json!({ "designId": design, "rootId": root, "format": "tailwind" }));
    let code = code["code"].as_str().unwrap_or("");
    assert!(!err && code.contains("Welcome") && code.contains("className="), "{code}");

    db.set_editor_focus(&sheet_db::EditorFocus { design_id: design.clone(), draft_id: None, page_id: None, selection: vec![root.clone()] }).expect("focus");
    let (sel, err) = call(addr, &sid, "getSelection", json!({}));
    assert!(!err && sel["designId"] == json!(design) && sel["selection"][0]["id"] == json!(root), "{sel}");
    assert!(sel["selection"][0]["html"].as_str().is_some_and(|h| h.contains("Welcome")), "{sel}");
}

#[test]
fn agent_writes_html_edits_it_on_the_canvas_and_exports_react_with_tailwind() {
    let dir = tempfile::tempdir().expect("data dir");
    let path = dir.path().join("sheet.db");
    let addr = crate::spawn("127.0.0.1:0", path, crate::Presence::default()).expect("server");
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "claude-code" } } }));
    let (d, _) = call(addr, &sid, "createDesign", json!({ "name": "Code" }));
    let design = d["id"].as_str().unwrap_or("").to_owned();

    let html = r#"<section style="display:flex;width:960px"><h1 style="font-weight:700">Ship faster</h1></section>"#;
    let (written, err) = call(addr, &sid, "writeHtml", json!({ "designId": design, "html": html }));
    assert!(!err && written["applied"] == json!(true), "{written}");
    let root = written["rootIds"][0].as_str().unwrap_or("").to_owned();

    // A canvas edit (here through setText) shows up in the exported code.
    let (doc, _) = call(addr, &sid, "getWebDocument", json!({ "designId": design }));
    let heading = doc["document"]["nodes"].as_object().and_then(|nodes| nodes.iter().find(|(_, n)| n["tag"] == json!("h1")).and_then(|(_, n)| n["id"].as_str().map(str::to_owned))).unwrap_or_default();
    let heading_text = doc["document"]["nodes"].as_object().and_then(|nodes| nodes.iter().find(|(_, n)| n["parentId"] == json!(heading)).map(|(id, _)| id.clone())).unwrap_or_default();
    let (set, err) = call(addr, &sid, "setText", json!({ "designId": design, "nodeId": heading_text, "text": "Ship today" }));
    assert!(!err, "{set}");
    let (code, err) = call(addr, &sid, "exportDesign", json!({ "designId": design, "format": "jsx", "styling": "tailwind", "rootId": root }));
    let code = code["data"].as_str().unwrap_or("");
    assert!(!err && code.contains("Ship today") && code.contains("font-bold") && code.contains("className="), "{code}");
    let (page, err) = call(addr, &sid, "exportDesign", json!({ "designId": design, "format": "html", "styling": "tailwind" }));
    assert!(!err && page["data"].as_str().is_some_and(|p| p.contains("cdn.tailwindcss.com")), "{page}");
}

#[test]
fn computed_styles_measure_assets_before_matching_container_queries() {
    use std::io::Cursor;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).unwrap();
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(180, 60).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let asset = db.create_asset(None, "Wide", "image/png", png.get_ref()).unwrap();
    let design = db.create("Query images").unwrap().id;
    let addr = crate::spawn("127.0.0.1:0", path, crate::Presence::default()).unwrap();
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "cursor" }, "capabilities": {} } }));
    let html = format!(r#"<style>@container (min-width:150px){{.label{{color:red}}}}</style><div style="position:absolute;width:max-content;container-type:inline-size"><img src="/api/asset/{asset}"><div class="label" style="position:absolute">Label</div></div>"#);
    let (import, err) = call(addr, &sid, "writeHtml", json!({ "designId": design, "html": html }));
    assert!(!err, "{import}");
    let (doc, err) = call(addr, &sid, "getWebDocument", json!({ "designId": design }));
    assert!(!err, "{doc}");
    let nodes = doc["document"]["nodes"].as_object().unwrap();
    let (id, _) = nodes.iter().find(|(_, n)| n["attributes"]["class"] == "label").unwrap();
    let (style, err) = call(addr, &sid, "getComputedStyles", json!({ "designId": design, "nodeIds": [id] }));
    assert!(!err, "{style}");
    assert_eq!(style["nodes"][id]["styles"]["color"], "red");
}

#[test]
fn comment_tools_return_context_and_resolve_shared_proposals_on_apply() {
    use sheet_db::comments::{Anchor, NewComment};
    let temp = tempfile::tempdir().expect("temp");
    let path = temp.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let addr = crate::spawn("127.0.0.1:0", path, crate::Presence::default()).expect("server");
    let open_session = |client| post(addr, None, &json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": client } }
    })).0;
    let sid = open_session("claude");
    let other = open_session("codex");
    let tool = |name, args| {
        let (result, err) = call(addr, &sid, name, args);
        assert!(!err, "{name}: {result}");
        result
    };
    let created = tool("createDesign", json!({ "name": "Review" }));
    let design = created["id"].as_str().expect("design id");
    let frame = tool("createFrame", json!({ "designId": design, "name": "Landing", "width": 300, "height": 100 }));
    let node = frame["frameId"].as_str().expect("frame id");
    let designer = db.create_comment_thread(design, NewComment {
        anchor: Anchor::Node { node_id: node.into(), at: Some([0.5, 0.5]), fallback: None },
        label: "Landing", body: "Change background @claude", author: "user", assign: None, markup: Vec::new(),
    }).expect("designer note");
    let agent = tool("createComment", json!({
        "designId": design, "body": "Add a footer here", "anchor": { "kind": "canvas", "pageId": null, "at": [80, 225] },
        "markup": [{ "kind": "arrow", "from": [75, 200], "to": [80, 225] }]
    }));
    let note = agent["id"].as_str().expect("agent comment id");
    assert_eq!(agent["markup"][0]["kind"], "arrow");
    let (_, crop) = post(addr, Some(&sid), &json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
            "name": "getCommentContext", "arguments": { "designId": design, "commentId": note }
        }
    }));
    assert_eq!(crop["result"]["isError"], false);
    let picture = &crop["result"]["content"][1];
    if picture["type"] == "image" {
        let png = crate::base64_decode(picture["data"].as_str().expect("image block")).expect("base64");
        assert_eq!(image::load_from_memory(&png).expect("comment crop").width(), 200);
    } else {
        assert!(std::env::var_os("RUNE_ALLOW_NO_GPU").is_some(), "comment image missing: {crop}");
    }
    let mut notes = vec![designer.id.clone(), note.to_owned()];
    for offset in 0..3 {
        let extra = tool("createComment", json!({
            "designId": design, "body": format!("Check detail {offset}"), "anchor": { "kind": "canvas", "pageId": null, "at": [320 + offset * 80, 225] },
        }));
        notes.push(extra["id"].as_str().expect("extra pin ID").into());
    }
    let ids: Vec<_> = notes.iter().map(String::as_str).collect();
    db.assign_comments(design, &ids, "claude").expect("send pins together");
    let assigned = tool("waitForComments", json!({ "designId": design, "timeoutMs": 100 }));
    assert_eq!(assigned.as_array().map(Vec::len), Some(5));
    assert!(assigned[0]["status"]["batchId"].is_string());
    assert!(assigned.as_array().unwrap().iter().all(|c| c["status"]["batchId"] == assigned[0]["status"]["batchId"]));
    let (none, err) = call(addr, &other, "waitForComments", json!({ "designId": design, "timeoutMs": 100 }));
    assert!(!err, "{none}");
    assert_eq!(none, json!([]));
    let context = tool("getCommentContext", json!({ "designId": design, "commentId": designer.id, "includeImage": false }));
    assert!(context["nodes"][0]["html"].as_str().is_some_and(|html| html.contains("Landing")));
    assert!(context["computed"]["nodes"][node]["styles"].is_object());
    assert!(call(addr, &sid, "claimComment", json!({ "designId": design, "commentId": designer.id })).1, "claim the whole job");
    assert!(call(addr, &other, "claimComment", json!({ "designId": design, "commentIds": notes })).1, "return work to its assigned agent");
    let batch = tool("claimComment", json!({ "designId": design, "commentIds": notes }));
    assert_eq!(batch["claimed"].as_array().map(Vec::len), Some(5));
    assert_eq!(batch["claimed"][0]["status"]["kind"], "working");
    assert!(batch["claimed"][0]["status"]["session"].is_null());
    let reply = tool("replyToComment", json!({ "designId": design, "commentId": designer.id, "body": "The fix is in a draft." }));
    let message = reply["message"]["id"].as_str().expect("reply id");
    assert!(call(addr, &other, "editCommentMessage", json!({ "designId": design, "commentId": designer.id, "messageId": message, "body": "Not my reply." })).1);
    tool("editCommentMessage", json!({ "designId": design, "commentId": designer.id, "messageId": message, "body": "The background fix is in a draft." }));
    tool("reactToComment", json!({ "designId": design, "commentId": designer.id, "messageId": message }));
    let thread = db.comment(design, &designer.id).expect("edited thread");
    assert_eq!(thread.messages[1].body, "The background fix is in a draft.");
    assert!(thread.messages[1].edited_at.is_some());
    assert_eq!(thread.messages[1].agreements, ["Claude"]);
    let context = tool("getCommentContext", json!({ "designId": design, "commentId": designer.id, "includeImage": false, "includeActivity": true }));
    let activity = context["activity"].as_array().expect("activity");
    assert!(activity.iter().any(|a| a["event"]["kind"] == "edited" && a["event"]["previous"] == "The fix is in a draft."));
    assert!(activity.iter().any(|a| a["event"]["kind"] == "reaction"));
    assert!(activity.iter().all(|a| a["event"]["current"]["session"].is_null()));
    let draft = db.create_draft(design, "Landing review").expect("draft");
    let changed = tool("applyWebTransaction", json!({
        "designId": design, "draftId": draft.id, "expectedRevision": draft.revision,
        "transaction": { "id": "review-edit", "label": "Adjust background", "operations": [
            { "type": "node.patch", "id": node, "patch": { "kind": "element", "styles": { "background-color": "#eaeaea" } } }
        ]}
    }));
    assert_eq!(changed["applied"], true);
    assert!(call(addr, &sid, "proposeFix", json!({ "designId": design, "commentIds": [designer.id], "draftId": draft.id })).1);
    tool("proposeFix", json!({ "designId": design, "commentIds": notes, "draftId": draft.id }));
    let review = tool("listComments", json!({ "designId": design, "status": "proposed", "agent": "Claude" }));
    assert_eq!(review.as_array().map(Vec::len), Some(5));
    assert!(review.as_array().unwrap().iter().all(|c| c["status"]["branchId"] == draft.id));
    let no_match = tool("listComments", json!({ "designId": design, "status": "proposed", "agent": "Codex" }));
    assert_eq!(no_match, json!([]));
    assert!(call(addr, &sid, "resolveComment", json!({ "designId": design, "commentId": note })).1, "proposals resolve only when the branch is applied");
    let comparison = db.compare_draft(design, &draft.id).expect("compare");
    let applied = db.apply_draft(design, &draft.id, comparison.main_revision, comparison.draft.revision, &Default::default()).expect("apply");
    let sheet_db::branches::BranchApply::Applied { version_id, .. } = applied else { panic!("merged cleanly") };
    let resolved = tool("listComments", json!({ "designId": design, "status": "resolved", "pageId": null }));
    assert_eq!(resolved.as_array().map(Vec::len), Some(5));
    assert_eq!(resolved[0]["status"]["transactionIds"], json!(["review-edit"]));
    assert_eq!(resolved[0]["status"]["versionId"], version_id);
    assert!(resolved.as_array().unwrap().iter().any(|c| c["messages"].as_array().map(Vec::len) == Some(2)));
    tool("resolveComment", json!({ "designId": design, "commentId": note, "resolved": false }));
    assert_eq!(tool("listComments", json!({ "designId": design }))[0]["id"], note);
}

#[test]
fn play_browser_serves_a_read_only_scoped_frame_with_live_revision() {
    fn get_bytes(addr: std::net::SocketAddr, path: &str) -> Vec<u8> {
        let mut socket = TcpStream::connect(addr).expect("server connection");
        socket.set_read_timeout(Some(std::time::Duration::from_secs(15))).expect("read timeout");
        write!(socket, "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").expect("request");
        let mut response = Vec::new();
        socket.read_to_end(&mut response).expect("response");
        response
    }

    fn get(addr: std::net::SocketAddr, path: &str) -> String {
        String::from_utf8(get_bytes(addr, path)).expect("text response")
    }

    let dir = tempfile::tempdir().expect("database directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), crate::Presence::default()).expect("server starts");
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "codex" }, "capabilities": {} } }));
    let tool = |name, args| {
        let (value, error) = call(addr, &sid, name, args);
        assert!(!error, "{name}: {value}");
        value
    };
    let created = tool("createDesign", json!({ "name": "Play test" }));
    let design = created["id"].as_str().expect("design id");
    let mut frames = Vec::new();
    for label in ["First frame", "Destination frame", "Private notes"] {
        let result = tool("createFrame", json!({ "designId": design, "name": label, "width": 400, "height": 220 }));
        frames.push(result["frameId"].as_str().expect("frame id").to_owned());
    }
    for (id, text) in frames.iter().zip(["A screen to play", "Another screen", "Scoped out"]) {
        tool("writeHtml", json!({ "designId": design, "parentId": id, "html": format!("<button>{text}</button>") }));
    }
    let material = tool("insertShader", json!({
        "designId": design, "parentId": frames[0], "shader": "swirl", "width": 80, "height": 64
    }));
    let material = material["nodeId"].as_str().expect("material node id");
    let saved = tool("setInteractions", json!({
        "designId": design, "nodeId": frames[0], "interactions": [{
            "id": "next", "trigger": { "kind": "click" },
            "action": { "kind": "navigate", "frame": frames[1] }
        }]
    }));
    assert_eq!(tool("getPlayState", json!({ "designId": design }))["playing"], false);
    let url = crate::play::url(addr, dir.path(), design, None, &frames[0]).expect("local link");
    let path = &url[url.find("/api/play/").expect("play path")..];
    let shell = get(addr, path);
    assert!(shell.starts_with("HTTP/1.1 200") && shell.contains("allow-scripts") && shell.contains("/revision"));
    let frame = get(addr, &format!("{path}/frame"));
    assert!(frame.starts_with("HTTP/1.1 200") && frame.contains("A screen to play") && frame.contains("Another screen"));
    assert!(!frame.contains("Scoped out") && frame.contains("data-sheet-play-frame"));
    assert!(frame.contains("data-sheet-play-still"));
    let compare = get(addr, &format!("{path}/compare?device=phone"));
    assert!(compare.starts_with("HTTP/1.1 200") && compare.contains("--width:402px") && compare.contains("const comparing = true"));
    let phone = get(addr, &format!("{path}/frame?device=phone"));
    assert!(phone.contains("data-sheet-play-size=\"402,874\"") && phone.contains("width:402px !important"));
    let private = sheet_db::b64::encode_url(frames[2].as_bytes());
    assert!(get(addr, &format!("{path}/native?frame={private}")).starts_with("HTTP/1.1 404"));
    assert!(get(addr, &format!("{path}/still/{private}")).starts_with("HTTP/1.1 404"));

    let png = |body: &[u8]| {
        let split = body.windows(4).position(|part| part == b"\r\n\r\n").expect("HTTP header ends");
        image::load_from_memory(&body[split + 4..]).expect("valid Play PNG")
    };
    let native = get_bytes(addr, &format!("{path}/native?device=phone"));
    if native.starts_with(b"HTTP/1.1 200") {
        let image = png(&native);
        assert_eq!((image.width(), image.height()), (402, 874));
        let material = sheet_db::b64::encode_url(material.as_bytes());
        let still = get_bytes(addr, &format!("{path}/still/{material}?device=phone"));
        assert!(still.starts_with(b"HTTP/1.1 200"), "the scoped material renders");
        let image = png(&still);
        assert_eq!((image.width(), image.height()), (80, 64));
    } else {
        assert!(native.starts_with(b"HTTP/1.1 422"), "only a renderer failure is allowed on headless hardware");
    }

    let revision = get(addr, &format!("{path}/revision"));
    assert!(revision.ends_with(&saved["revision"].to_string()));

    use std::io::{BufRead, BufReader};
    let mut stream = TcpStream::connect(addr).expect("event stream connection");
    stream.set_read_timeout(Some(std::time::Duration::from_secs(8))).expect("event stream timeout");
    write!(stream, "GET {path}/events HTTP/1.1\r\nHost: {addr}\r\n\r\n").expect("event stream request");
    let mut stream = BufReader::new(stream);
    let next_event = |stream: &mut BufReader<TcpStream>| -> i64 {
        loop {
            let mut line = String::new();
            assert!(stream.read_line(&mut line).expect("event stream response") > 0);
            if let Some(data) = line.strip_prefix("data: ") {
                return data.trim().parse().expect("event data is a revision");
            }
        }
    };
    assert_eq!(next_event(&mut stream), saved["revision"].as_i64().expect("initial revision"));
    let edited = tool("writeHtml", json!({ "designId": design, "parentId": frames[0], "html": "<p>Live edit</p>" }));
    assert_eq!(next_event(&mut stream), edited["revision"].as_i64().expect("updated revision"));
    assert_ne!(get(addr, &format!("{path}/revision")), revision);
    assert!(get(addr, &format!("{path}/frame")).contains("Live edit"));
    let bad_path = format!("{path}bad");
    assert!(get(addr, &bad_path).starts_with("HTTP/1.1 404"));
}

mod benchmarks;

#[test]
fn browser_capture_accepts_only_the_extension_and_imports_typed_layers() {
    let dir = tempfile::tempdir().expect("temp");
    let path = dir.path().join("capture.db");
    let addr = crate::spawn("127.0.0.1:0", path.clone(), crate::Presence::default()).expect("server");
    let db = sheet_db::Db::open(&path).expect("database");
    let send = |origin: &str, body: &Value| {
        let body = body.to_string();
        let mut s = TcpStream::connect(addr).expect("connection");
        write!(s, "POST /api/capture HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("write");
        let mut raw = String::new();
        s.read_to_string(&mut raw).expect("response");
        let (head, body) = raw.split_once("\r\n\r\n").expect("HTTP");
        (head.split_whitespace().nth(1).expect("code").to_owned(), serde_json::from_str::<Value>(body).expect("json"))
    };
    let mut capture = json!({"name":"Fixture","width":400,"height":200,"layers":[
        {"name":"box","x":10,"y":20,"width":300,"height":120,"styles":{"border-left-width":"2px","background-image":"url(https://example.org)"},"raster":false},
        {"name":"label","parent":0,"x":32,"y":45,"width":60,"height":18,"styles":{"color":"red","position":"fixed"},"text":"Hello","raster":false}
    ]});
    for origin in ["https://example.org", "null", "chrome-extension://other", "http://localhost"] {
        assert_eq!(send(origin, &capture).0, "403");
    }
    capture["layers"][1]["parent"] = json!(1);
    assert_eq!(send(crate::capture::ORIGIN, &capture).0, "400");
    assert!(db.list(sheet_db::Listing::Active).expect("list").is_empty());
    capture["layers"][1]["parent"] = json!(0);
    let (status, result) = send(crate::capture::ORIGIN, &capture);
    assert_eq!(status, "200", "{result}");
    let doc = db.get(result["designId"].as_str().expect("id")).expect("design").document;
    let html = doc.to_html();
    assert!(!html.contains("example.org") && !html.contains("fixed"));
    assert!(html.contains("Hello"));
    let label = doc.nodes.keys().find(|id| doc.layer_name(id) == "label").expect("label");
    let styles = &doc.element(label).expect("element").styles;
    assert_eq!(styles["left"], "20px");
    assert_eq!(styles["top"], "25px");
    assert_eq!(styles["width"], "max-content");
    assert_eq!(styles["min-width"], "60px");
    assert_eq!(styles["color"], "red");
}

#[test]
#[ignore = "requires Chrome or SHEET_CHROME"]
fn chrome_captures_a_rendered_page_into_one_frame() {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("fixture");
    let url = format!("http://{}/", server.server_addr());
    let fixture = std::thread::spawn(move || {
        let request = server.recv_timeout(std::time::Duration::from_secs(12)).expect("request").expect("navigation");
        let html = r#"<title>Fixture</title><style>body{margin:0}main{background:#124578;height:1200px;color:white}footer{background:red}</style>
            <main>Editable <b>heading</b><input value="private"><input type="submit" value="Search"><svg width="24" height="24"><circle cx="12" cy="12" r="10"/></svg></main>
            <footer>Below fold</footer>"#;
        let header = tiny_http::Header::from_bytes("Content-Type", "text/html").expect("header");
        request.respond(tiny_http::Response::from_string(html).with_header(header)).expect("fixture");
    });
    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Canvas").expect("design");
    let args = json!({"designId":design.id,"url":url,"width":640,"height":480,"fullPage":true});
    let result = crate::capture::capture(&db, &args).unwrap_or_else(|e| panic!("{}", e.0));
    fixture.join().expect("fixture");
    assert_eq!(result["images"], 1);
    assert_eq!(result["textRuns"], 4);
    assert_eq!(result["revision"], design.revision + 1);
    let doc = db.get(&design.id).expect("design").document;
    assert_eq!(doc.roots.len(), 1);
    let html = doc.to_html();
    assert!(html.contains("Editable") && html.contains("heading") && html.contains("Below fold") && html.contains("Search"));
    assert!(html.contains("/api/asset/") && !html.contains("private"));
}
