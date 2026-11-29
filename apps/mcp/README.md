# `@sheet/mcp`

The Sheet local server. One Bun process serves everything over SQLite:

| Route | Purpose |
|-------|---------|
| `POST` `/mcp` | `410`: MCP moved to the native server |
| `/api/rpc/*` | oRPC router for the desktop editor |
| `/api/asset/:id` | Image bytes from the asset table |
| `/api/handoff/:token` | Agent handoff payloads (+ `/asset/:id`) |
| `/api/canvas-events` | Live canvas/branch/agent events over SSE |
| `GET` `/ready`, `/health` | Liveness |

MCP is no longer served here. The native server (`native/crates/sheet-server`)
has every tool over HTTP on `127.0.0.1:4100` and over stdio; see
`native/README.md`. This process keeps the TS editor's API.

## Run

```sh
bun run dev              # server on :4100 (SHEET_MCP_PORT)
```

For agents, run the native app or `cargo run -p sheet-server --bin sheet-mcp`
(`--stdio` for clients that spawn a process).

Environment: `SHEET_SQLITE_PATH` (default `./data/sheet.db`,
`:memory:` for tests), `SHEET_HANDOFF_SECRET` (handoffs only),
`REDIS_URL` (optional realtime fan-out).

Compile a self-contained sidecar binary for the desktop app:

```sh
bun run build:server   # apps/mcp/dist/sheet-server
```

## Validate

```sh
bun run test apps/mcp
bunx tsc --noEmit
```
