# Sheet, native

Sheet rebuilt in Rust on [Rune](https://github.com/anomalyco/rune): no webview, no Node, no
Tauri. It reads and writes the same SQLite file as the TypeScript desktop app, so both open
the same designs.

```sh
bun run dev:native          # the app (or: cargo run --manifest-path native/Cargo.toml -p sheet)
bun run test:native         # every crate's tests
cargo run -p sheet-mcp      # the MCP server alone, for agents while the window is closed
```

Headless (Rune's tooling, debug builds):

```sh
target/debug/sheet --snap home.png --settle --size 1440x900
SHEET_SCENE_DESIGN="Crypto Profile Card" target/debug/sheet --snap editor.png --scene editor --settle
target/debug/sheet --script drag.json --scene editor --snap after.png --at 2
```

`SHEET_DATA_DIR` points the app and server at another database folder (use a copy when
scripting edits). Headless runs never start the server.

## Crates

| Crate | What it does |
| --- | --- |
| `crates/sheet-model` | The web document (nodes, stylesheets, pages, frames) with the TS JSON shape; typed transactions with inverses; HTML/CSS export |
| `crates/sheet-css` | Our CSS engine: values (colours, lengths, `calc()`, gradients, shadows, transforms), selectors with specificity, the cascade with `!important`, custom properties and `var()`, media queries, a UA sheet, computed styles |
| `crates/sheet-layout` | CSS layout on Taffy: block, flex, grid, absolute, two-pass `calc()`, replaced elements, and an inline formatting context that turns text and inline elements into styled paragraphs |
| `crates/sheet-db` | The SQLite schema the TS server migrated; designs, versions, comments, assets; compare-and-swap saves; an idempotent transaction log |
| `crates/sheet-server` | MCP over Streamable HTTP on `127.0.0.1:4100` with the TS tool manifest, agent sessions and presence, `/ready`, `/api/asset/:id` |
| `apps/sheet` | The Rune app: design browser with live thumbnails, editor with layers, canvas, inspector, undo/redo; starts the server and reloads when agents write |

The canvas is drawn by `apps/sheet/src/paint.rs`: every laid-out box becomes a Rune element
with fills, per-side borders, radii, shadows, gradients (tiled when `background-size` asks),
opacity layers, clipping, transforms, blur, inline SVG as vector shapes, and rich text.

## Parity with the TS app

Done: opening every stored design, the design browser (search, new, duplicate, archive,
restore, delete for good), pages, layers tree, selection that goes one level deeper per click,
moving and resizing frames (eight handles, Shift keeps the ratio), adding frames, inline-style
inspector and text editing, branches (create, switch, edit, apply to Main, close), undo and
redo through inverses, dark and light themes, agents editing live over MCP with avatars.

MCP tools ported: getUsage, listDesigns, getWebDocument, getWebHTML, getWebCSS,
applyWebTransaction (dry run, verbose, stale and duplicate handling), exportDesign (html, json),
createDesign, renameDesign, deleteDesign, listVersions, listPages, createPage,
listFramePresets, createFrame, listComments, resolveComment, listAgents, finishWork,
listAssets, listBranches, createBranch, proposeBranch, reopenBranch, compareBranch,
applyBranch, closeBranch (with `draftId` on applyWebTransaction, listPages, createPage and
createFrame).

Not yet: icons and shaders (their tools and panels), conflict-by-conflict branch review in the editor,
screenshots and PNG/JPG export, components and instances (kept intact, not editable),
on-canvas text editing, comments, history, export and assets panels, the
settings window, images (drawn as placeholders), web fonts bundled as woff2, container
queries, `display: inline` boxes with padding inside text, and stdio MCP.
