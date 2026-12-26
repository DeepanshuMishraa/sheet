//! UI kits end to end: the server binary, which starts its own kit reader.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

#[test]
fn an_agent_lists_a_kit_and_places_its_jsx() {
    let dir = tempfile::tempdir().expect("directory");
    let mut server = Command::new(env!("CARGO_BIN_EXE_sheet-mcp"))
        .arg("--stdio")
        .env("SHEET_DATA_DIR", dir.path()).env_remove("SHEET_SQLITE_PATH")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().expect("server");
    let mut input = server.stdin.take().expect("stdin");
    let mut output = BufReader::new(server.stdout.take().expect("stdout"));
    {
        let mut id = 0;
        let mut request = |method: &str, params: Value| {
            id += 1;
            writeln!(input, "{}", json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})).expect("request");
            input.flush().expect("send request");
            let mut line = String::new();
            assert_ne!(output.read_line(&mut line).expect("read response"), 0, "no reply to {method}");
            let reply: Value = serde_json::from_str(&line).expect("JSON-RPC response");
            assert_eq!(reply["id"], id);
            reply
        };
        let init = request("initialize", json!({"clientInfo":{"name":"codex"}}));
        assert!(init["result"].is_object(), "{init}");
        let mut call = |tool: &str, args: Value| {
            let reply = request("tools/call", json!({"name":tool,"arguments":args}));
            let text = reply["result"]["content"][0]["text"].as_str().expect("MCP text block");
            if reply["result"]["isError"].as_bool().expect("MCP tool status") {
                Err(text.to_owned())
            } else {
                Ok(serde_json::from_str::<Value>(text).expect("tool result"))
            }
        };

        let kit = call("catalog", json!({"op":"listUiKits","kit":"shadcn","component":"button"})).expect("button catalog");
        let variants = &kit["props"]["variant"]["options"];
        assert!(variants.as_array().is_some_and(|v| v.contains(&json!("outline"))));

        let design = call("design", json!({"op":"createDesign","name":"Kit"})).expect("design");
        let design = design["id"].as_str().expect("design id");
        let card = call("insert", json!({
            "op":"insertUiKit","designId":design,
            "code":r#"<Card><CardHeader className="text-center sm:text-left"><CardTitle>Team</CardTitle></CardHeader><CardFooter><Button variant="outline">Invite</Button></CardFooter></Card>"#,
        })).expect("insert card");
        let button = call("insert", json!({
            "op":"insertUiKit","designId":design,"component":"button","props":{"variant":"destructive"},
        })).expect("insert button");
        let html = call("inspect", json!({"op":"getWebHTML","designId":design,"rootId":card["rootIds"][0]})).expect("inspect card");
        assert_eq!(card["instances"].as_array().map(Vec::len), Some(1), "{card}");
        assert!(card["namedIds"]["Card Title"].is_string());
        assert!(card["instances"][0]["component"].is_string(), "{card}");
        assert_eq!(button["instances"][0]["component"], card["instances"][0]["component"], "one Button in the design");
        assert!(html["html"].as_str().is_some_and(|h| h.contains("text-align:left") && !h.contains("text-align:center")), "{html}");

        for (extra, hint) in [
            (json!({"component":"button","props":{"variant":"nope"}}), "does not take variant"),
            (json!({"component":"buton"}), "listUiKits"),
            (json!({"code":"<Nothing />"}), "no <Nothing>"),
            (json!({"component":"button","parentId":"gone"}), "cannot hold layers"),
            (json!({}), "Pass `code`"),
        ] {
            let mut args = json!({"op":"insertUiKit","designId":design});
            args.as_object_mut().expect("arguments").extend(extra.as_object().expect("extra arguments").clone());
            let refusal = call("insert", args).expect_err("invalid kit insertion");
            assert!(refusal.contains(hint), "{refusal} should say {hint}");
        }
        call("catalog", json!({"op":"listComponents","designId":design})).expect("list components");
    }
    drop(input);
    assert!(server.wait().expect("server exit").success());
}
