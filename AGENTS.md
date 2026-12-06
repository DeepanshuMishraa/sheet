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
apps/native/apps/sheet          The Rune app: design browser, editor, panels, settings
apps/native/crates/sheet-model  Web document, pages, frames, components, typed transactions + inverses, merge, diff, export
apps/native/crates/sheet-css    CSS values, selectors, cascade, computed styles
apps/native/crates/sheet-layout CSS layout on Taffy; inline formatting
apps/native/crates/sheet-render Painting laid-out boxes as Rune elements; offscreen PNG/JPG captures
apps/native/crates/sheet-db     SQLite schema, designs, branches (drafts), versions, comments, assets, transaction log
apps/native/crates/sheet-server MCP over Streamable HTTP (127.0.0.1:4100) and stdio; presence; /ready, /api/asset/:id, /api/handoff/:token
apps/native/crates/sheet-icons  Hugeicons and Lucide data, search, svg nodes
apps/native/crates/sheet-shaders Paper shaders: GLSL → WGSL via naga, GPU renderer, live player
apps/native/crates/sheet-setup  Writes MCP config for Claude Code, Codex, Cursor, opencode, VS Code, …
apps/site                       The website (Vite + React, Cloudflare)
skills/sheet-design-guide       The agent skill; copy changes to ~/.agents/skills and ~/.claude/skills
```

See `apps/native/README.md` for crate details and headless snapshot tooling.

---

## Commands

Rust commands run from `apps/native`; the site has its own `package.json`.

| Command | Purpose |
|---------|---------|
| `cargo run -p sheet` | The app; starts the MCP server |
| `cargo run -p sheet-server --bin sheet-mcp` | MCP server alone on `127.0.0.1:4100` |
| `cargo run -p sheet-server --bin sheet-mcp -- --stdio` | MCP over stdio |
| `cargo test --workspace` | Every crate's tests |
| `cargo check --workspace` | Typecheck |
| `cargo build --release -p sheet -p sheet-server` | Release `sheet` and `sheet-mcp` |
| `scripts/bundle-macos.sh <version>` | `Sheet.app` + DMG |
| `bun install && bun run dev` (in `apps/site`) | The website |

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
- Run `cargo test --workspace` before claiming done.

## Commits

Conventional Commits with scopes: `feat(native): …`, `fix(server): …`, `chore(…): …`.

## Where to Change What

| Goal | Start here |
|------|------------|
| Node types, document shape | `apps/native/crates/sheet-model/src/lib.rs` |
| Transactions, inverses | `apps/native/crates/sheet-model/src/ops.rs` |
| Branch merge | `apps/native/crates/sheet-model/src/merge.rs`, `apps/native/crates/sheet-db/src/branches.rs` |
| Pages, frames | `apps/native/crates/sheet-model/src/pages.rs`, `frames.rs` |
| Editor state and actions | `apps/native/apps/sheet/src/editor.rs` |
| Editor views | `apps/native/apps/sheet/src/editor_view.rs`, `panels.rs` |
| Settings | `apps/native/apps/sheet/src/settings.rs` |
| MCP tools | `apps/native/crates/sheet-server/src/tools.rs` (+ `tools.json`) |
| Hand-off links | `apps/native/crates/sheet-server/src/handoff.rs` |
| Schema | `apps/native/crates/sheet-db/src/lib.rs` |

## Git worktrees and terminal testing

- Use Clove when you need to create or manage a Git worktree. Read `clove guide`
  for the installed version. Initialize an unconfigured repo with `clove init`
  from its primary checkout when you first need a worktree. Review the setup it
  proposes. Use `clove new <branch>` and pass `--base <ref>` when the task
  specifies a starting point. Work in the directory Clove returns.
- Reuse an existing task worktree when one is already assigned. Use Clove to
  list and remove its own worktrees with `clove ls` and `clove rm <name>`. If
  Clove is unavailable or the agent host provisions its own checkout, use the
  host's worktree workflow.
- Use Rex Terminal and the `rex` skill for CLI and TUI testing, test suites,
  build checks, dev servers, and terminal actions such as opening tabs,
  splitting panes, or reading output. Load the skill before running tests.
  If the agent cannot discover it, run `rex __internal skill`.
- Run tests with `rex run -c <checkout> --wait -- <command>` so you get the
  command's exit status. Keep long-running programs in a Rex pane and read
  output with `rex capture` when needed. Use the shell directly when Rex is
  unavailable and report that fallback.
