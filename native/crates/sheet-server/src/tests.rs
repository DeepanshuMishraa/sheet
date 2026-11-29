use std::io::{Read, Write};
use std::net::TcpStream;

use serde_json::{Value, json};

fn post(addr: std::net::SocketAddr, session: Option<&str>, body: &Value) -> (String, Value) {
    let body = body.to_string();
    let mut s = match TcpStream::connect(addr) {
        Ok(s) => s,
        Err(e) => panic!("connect: {e}"),
    };
    let sid = session.map(|s| format!("Mcp-Session-Id: {s}\r\n")).unwrap_or_default();
    let req = format!("POST /mcp HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n{sid}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let _ = s.write_all(req.as_bytes());
    let mut raw = String::new();
    let _ = s.read_to_string(&mut raw);
    let (head, payload) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let session = head.lines().find_map(|l| l.strip_prefix("Mcp-Session-Id: ").or_else(|| l.strip_prefix("mcp-session-id: "))).unwrap_or("").to_owned();
    (session, serde_json::from_str(payload).unwrap_or(Value::Null))
}

fn call(addr: std::net::SocketAddr, sid: &str, name: &str, args: Value) -> (Value, bool) {
    let (_, r) = post(addr, Some(sid), &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } }));
    let text = r.pointer("/result/content/0/text").and_then(Value::as_str).unwrap_or("").to_owned();
    let is_error = r.pointer("/result/isError").and_then(Value::as_bool).unwrap_or(true);
    (serde_json::from_str(&text).unwrap_or(Value::String(text)), is_error)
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

    let (jpg, err) = call(addr, &sid, "exportDesign", json!({ "designId": design, "format": "jpg" }));
    assert!(!err, "{jpg}");
    assert_eq!(jpg["filename"], json!("shot-me.jpg"));
    assert_eq!(jpg["encoding"], json!("base64"));
    assert_eq!(crate::base64_decode(jpg["data"].as_str().unwrap_or("")).unwrap_or_default()[..2], [0xFF, 0xD8]);

    let (html, _) = call(addr, &sid, "exportDesign", json!({ "designId": design, "format": "html" }));
    assert_eq!((html["filename"].as_str(), html["encoding"].as_str()), (Some("shot-me.html"), Some("utf8")));

    let (missing, err) = call(addr, &sid, "getWebScreenshot", json!({ "designId": design, "rootId": "nope" }));
    assert!(err, "{missing}");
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
