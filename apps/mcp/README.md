# `@sheet/mcp`

The local API server for the TypeScript editor.

| Route | Purpose |
|-------|---------|
| `POST` `/mcp` | `410`: MCP moved to the native server |
| `/api/rpc/*` | oRPC router for the desktop editor |
| `/api/asset/:id` | Image bytes from the asset table |
| `/api/canvas-events` | Live canvas/branch/agent events over SSE |
| `GET` `/ready`, `/health` | Liveness |

The native server handles MCP, handoff links, and offscreen image exports.
See [the native README](../../native/README.md).

## Run

```sh
bun run --cwd apps/mcp dev  # from the repository root
```

Set `SHEET_MCP_PORT` to change the API port (default 4100) or `SHEET_SQLITE_PATH`
to choose a database (default `./data/sheet.db`). `REDIS_URL` enables optional
realtime fan-out.

Compile a self-contained sidecar binary for the desktop app:

```sh
bun run build:server   # apps/mcp/dist/sheet-server
```

## Validate

```sh
bun run test apps/mcp
bunx tsc --noEmit
```
