# Sheet, native

Sheet in Rust on [Rune](https://github.com/anomalyco/rune): no webview, no Node, no Tauri.
The TypeScript app this replaced is gone; the SQLite file and the document JSON keep its
shape, so databases it wrote open unchanged.

```sh
cargo run -p sheet          # the app
cargo test --workspace      # every crate's tests
scripts/bundle-macos.sh 1.2.0  # Sheet.app and a DMG from the release build
cargo run -p sheet-server --bin sheet-mcp            # the MCP server alone, for agents while the window is closed
cargo run -p sheet-server --bin sheet-mcp -- --stdio # MCP over stdio, for clients that spawn it
```

From the extracted Linux release, run `./Sheet/install-desktop.sh` to add Sheet and its icon to your app menu.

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
| `crates/sheet-server` | MCP over Streamable HTTP on `127.0.0.1:4100` and over stdio, with 45 tools (HTML, JSX and TSX in; HTML and React out, with Tailwind or CSS; selection and tree reads), agent sessions and presence, `/ready`, `/api/asset/:id` |
| `apps/sheet` | The Rune app: design browser with live thumbnails, editor with layers, canvas, inspector, undo/redo; starts the server and reloads when agents write |

The canvas is drawn by `crates/sheet-render/src/paint.rs`: every laid-out box becomes a Rune element
with fills, per-side borders, radii, shadows, gradients (tiled when `background-size` asks),
opacity layers, clipping, transforms, blur, inline SVG as vector shapes, rich text with horizontally padded
inline boxes (badges, chips), and live shader frames. Inline boxes
use the text line height and do not draw top or bottom padding. `@container` rules apply after a first
layout measures each query container.

## What the app does

The design browser (search, new, duplicate, archive, restore, delete for good); pages (add,
rename, page colour); the layers tree with drag to nest or reorder; selection one level deeper
per click; moving and resizing (eight handles, Shift keeps the ratio); the frame size list;
inspector and on-canvas text editing; copy, paste, duplicate, group, restack; components and
instances; images and the Assets tab; Icons and Shaders tabs; branches with conflict-by-conflict
review; undo and redo through inverses; comments, history and export panels; hand-off links;
settings (appearance, accents, agents, shortcuts, updates); a Motion section for `transition`
and `animation` (menus for property, easing, keyframes and repeat, drag-to-scrub times,
animation presets saved as `@keyframes`, and Play to watch it on the canvas, a transition
playing to its `:hover` look and back, whether the motion is inline, class CSS or Tailwind);
a CSS list that shows the rules styling the selection, `:hover` looks and keyframes included;
agents editing live over MCP with avatars.

MCP: 45 tools over HTTP and stdio.

