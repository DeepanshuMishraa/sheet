# Repository Guidelines

Sheet is an infinite-canvas design tool. People arrange web-native nodes (real
elements and authored CSS) on a canvas; local MCP clients and hand-off consumers
mutate the same document through typed transactions. Designs have version
history, branches, and one-way exports.

It is one native app in Rust on [Rune](https://github.com/anomalyco/rune): no
webview, no Node, no accounts, no hosted services. One SQLite file, one
loopback MCP server the app starts.

**Stack:** Rust · Rune · Taffy · wgpu · naga · SQLite (rusqlite)

---

## Project Structure

```
native/apps/sheet          The Rune app: design browser, editor, panels, settings
native/crates/sheet-model  Web document, pages, frames, components, typed transactions + inverses, merge, diff, export
native/crates/sheet-css    CSS values, selectors, cascade, computed styles
native/crates/sheet-layout CSS layout on Taffy; inline formatting
native/crates/sheet-render Painting laid-out boxes as Rune elements; offscreen PNG/JPG captures
native/crates/sheet-db     SQLite schema, designs, branches (drafts), versions, comments, assets, transaction log
native/crates/sheet-server MCP over Streamable HTTP (127.0.0.1:4100) and stdio; presence; /ready, /api/asset/:id, /api/handoff/:token
native/crates/sheet-icons  Hugeicons and Lucide data, search, svg nodes
native/crates/sheet-shaders Paper shaders: GLSL → WGSL via naga, GPU renderer, live player
native/crates/sheet-setup  Writes MCP config for Claude Code, Codex, Cursor, opencode, VS Code, …
apps/site                  The website (Vite + React, Cloudflare)
skills/sheet-design-guide  The agent skill; copy changes to ~/.agents/skills and ~/.claude/skills
```

See `native/README.md` for crate details and headless snapshot tooling.

---

## Commands

| Command | Purpose |
|---------|---------|
| `bun run dev` | The app (`cargo run -p sheet`); starts the MCP server |
| `bun run dev:mcp` | MCP server alone on `127.0.0.1:4100` |
| `bun run dev:stdio` | MCP over stdio |
| `bun run test` | `cargo test --workspace` |
| `bun run check` | `cargo check --workspace` |
| `bun run build` | Release `sheet` and `sheet-mcp` |
| `native/scripts/bundle-macos.sh <version>` | `Sheet.app` + DMG |
| `bun run dev:site` | The website |

`SHEET_DATA_DIR` points the app and server at another database folder (use a
copy when scripting edits). Headless: `target/debug/sheet --snap out.png --scene editor --settle`.

Releases: publishing a GitHub release runs `.github/workflows/release.yml`,
which builds macOS (DMG), Windows (zip) and Linux (tar.gz).

---

## Canvas Invariants

1. **The `Document` in `sheet-model` is the only writable source of truth**, normalized by node id, with the JSON shape the database stores.
2. **No code-node escape hatch.** HTML is an interchange format, never the stored model.
3. **All mutations are `Transaction`s of `Operation`s** with stable ids, applied by the same engine for the editor, MCP tools and branches. Every apply yields an inverse (undo).
4. **Saves are compare-and-swap on revision** and logged idempotently in `canvas_transaction`.
5. **Pointer previews are live-only**; commit one transaction on release.
6. **Exports are one-way** (HTML, JSON, PNG, JPG).
7. **Branches are drafts** (`active` → `proposed` → `applied` | `closed`). Pull requests are not a Sheet feature.
8. **Deleting a design archives it.** Hard delete only from the Archived view.
9. **Destructive MCP actions need confirmation** (`confirmed: true`).

### Pages and frames

- Page 1 has no node; its name and stage colour live in `metadata.pageOneName` / `metadata.stageColors` (`page.setName`, `page.setStage`).
- Added pages are open (`page_node(.., open: true)`); `createPage` makes bounded ones.
- Frames are free-positioned boxes from `FRAME_PRESET_GROUPS` (`sheet-model/src/frames.rs`).
- Layer moves go through `Document::plan_layer_move` (before / inside / after; refuses cycles).

---

## Coding Style

- Rust 2024, `#![forbid(unsafe_code)]` where present, no `unwrap` on fallible paths in app code; errors as values with messages that say what to do next.
- Match neighbouring code; keep crates acyclic (`sheet-model` imports no db, render or app code).
- Tests live in each crate's `tests.rs`; add one for new model or server behavior.
- Run `bun run test` before claiming done.

## Commits

Conventional Commits with scopes: `feat(native): …`, `fix(server): …`, `chore(…): …`.

## Where to Change What

| Goal | Start here |
|------|------------|
| Node types, document shape | `native/crates/sheet-model/src/lib.rs` |
| Transactions, inverses | `native/crates/sheet-model/src/ops.rs` |
| Branch merge | `native/crates/sheet-model/src/merge.rs`, `native/crates/sheet-db/src/branches.rs` |
| Pages, frames | `native/crates/sheet-model/src/pages.rs`, `frames.rs` |
| Editor state and actions | `native/apps/sheet/src/editor.rs` |
| Editor views | `native/apps/sheet/src/editor_view.rs`, `panels.rs` |
| Settings | `native/apps/sheet/src/settings.rs` |
| MCP tools | `native/crates/sheet-server/src/tools.rs` (+ `tools.json`) |
| Hand-off links | `native/crates/sheet-server/src/handoff.rs` |
| Schema | `native/crates/sheet-db/src/lib.rs` |
