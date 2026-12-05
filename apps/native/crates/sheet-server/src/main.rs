//! `sheet-mcp`: the server on its own, for agents when the window is closed.
//! `sheet-mcp --stdio` speaks MCP on stdin and stdout instead, for clients that start it.
//! `SHEET_MCP_ADDR` picks the address (default 127.0.0.1:4100); the database is the one the
//! app uses (`SHEET_DATA_DIR`, `SHEET_SQLITE_PATH`, or the OS app-data folder).

fn main() {
    if std::env::args().any(|a| a == "--stdio") {
        let path = sheet_db::default_path();
        eprintln!("[sheet-mcp] stdio ready, database {}", path.display());
        if let Err(e) = sheet_server::serve_stdio(path, sheet_server::Presence::default(), std::io::stdin().lock(), std::io::stdout().lock()) {
            eprintln!("[sheet-mcp] {e}");
            std::process::exit(1);
        }
        return;
    }
    let addr = std::env::var("SHEET_MCP_ADDR").unwrap_or_else(|_| sheet_server::DEFAULT_ADDR.into());
    let path = sheet_db::default_path();
    match sheet_server::spawn(&addr, path.clone(), sheet_server::Presence::default()) {
        Ok(bound) => {
            eprintln!("[sheet-mcp] MCP on http://{bound}/mcp, database {}", path.display());
            loop {
                std::thread::park();
            }
        }
        Err(e) => {
            eprintln!("[sheet-mcp] {e}");
            std::process::exit(1);
        }
    }
}
