# Sheet, native

Sheet rebuilt in Rust on [Rune](https://github.com/anomalyco/rune): no webview, no Node, no
Tauri. It reads and writes the same SQLite file as the TypeScript desktop app, so both open
the same designs.

```sh
bun run dev:native          # the app (or: cargo run --manifest-path native/Cargo.toml -p sheet)
bun run test:native         # every crate's tests
cargo run -p sheet-server --bin sheet-mcp            # the MCP server alone, for agents while the window is closed
cargo run -p sheet-server --bin sheet-mcp -- --stdio # MCP over stdio, for clients that spawn it
```

Headless (Rune's tooling, debug builds):

```sh
target/debug/sheet --snap home.png --settle --size 1440x900
SHEET_SCENE_DESIGN="Crypto Profile Card" target/debug/sheet --snap editor.png --scene editor --settle
target/debug/sheet --script drag.json --scene editor --snap after.png --at 2
```

`SHEET_DATA_DIR` points the app and server at another database folder (use a copy when
scripting edits). Headless runs never start the server. Add `--realtime` when a snapshot
should show live shaders: their frames come from a thread on the wall clock.

## Crates

| Crate | What it does |
| --- | --- |
| `crates/sheet-model` | The web document (nodes, stylesheets, pages, frames) with the TS JSON shape; typed transactions with inverses; HTML/CSS export |
| `crates/sheet-css` | Our CSS engine: values (colours, lengths, `calc()`, gradients, shadows, transforms), selectors with specificity, the cascade with `!important`, custom properties and `var()`, media queries, a UA sheet, computed styles |
| `crates/sheet-layout` | CSS layout on Taffy: block, flex, grid, absolute, two-pass `calc()`, replaced elements, and an inline formatting context that turns text and inline elements into styled paragraphs |
| `crates/sheet-db` | The SQLite schema the TS server migrated; designs, versions, comments, assets; compare-and-swap saves; an idempotent transaction log |
| `crates/sheet-render` | Laid-out boxes painted as Rune elements (canvas, thumbnails, icon previews), and offscreen PNG/JPG captures of a page or node on the GPU |
| `crates/sheet-icons` | Hugeicons (6,990) and Lucide (2,100) as compressed data: search, the svg nodes an icon becomes, restyling |
| `crates/sheet-shaders` | The 19 Paper shaders: params and uniforms, GLSL rewritten and translated to WGSL by naga, a GPU renderer and a live player thread |
| `crates/sheet-server` | MCP over Streamable HTTP on `127.0.0.1:4100` and over stdio, with all 34 tools of the TS manifest, agent sessions and presence, `/ready`, `/api/asset/:id` |
| `apps/sheet` | The Rune app: design browser with live thumbnails, editor with layers, canvas, inspector, undo/redo; starts the server and reloads when agents write |

The canvas is drawn by `crates/sheet-render/src/paint.rs`: every laid-out box becomes a Rune element
with fills, per-side borders, radii, shadows, gradients (tiled when `background-size` asks),
opacity layers, clipping, transforms, blur, inline SVG as vector shapes, rich text, and live
shader frames.

## Parity with the TS app

Done: opening every stored design, the design browser (search, new, duplicate, archive,
restore, delete for good), pages, layers tree, selection that goes one level deeper per click,
moving and resizing frames (eight handles, Shift keeps the ratio), adding frames, inline-style
inspector and text editing, branches (create, switch, edit, apply to Main, close), undo and
redo through inverses, dark and light themes, agents editing live over MCP with avatars,
the Icons tab (search, both libraries, insert), the Shaders tab (every shader live, insert),
shaders animating on the canvas, and screenshots and PNG/JPG export rendered offscreen.

MCP: all 34 tools of the TS manifest, over HTTP and stdio. The TS MCP server is gone;
`apps/mcp` keeps only the TS editor's API and answers `/mcp` with `410`.

Not yet: conflict-by-conflict branch review in the editor, components and instances (kept
intact, not editable),
on-canvas text editing, comments, history, export and assets panels, the
settings window, images (drawn as placeholders), web fonts bundled as woff2, container
queries, `display: inline` boxes with padding inside text, shaders in the design browser's
thumbnails, and the editor's "Connect an agent" installer.
